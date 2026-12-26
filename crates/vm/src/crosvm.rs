//! Linux backend: crosvm with KVM and gfxstream.
use crate::{
    Backend, Display, Vm, VmSpec, common_settings, lock_instance, remove_socket, secure, sensors,
};
use rustix::fs::{CWD, FileType, Mode, OFlags};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub struct Crosvm;

const SYSTEM_SLOT: &str = "10";
const DATA_SLOT: &str = "11";
/// Console indexes (`hvcN`) with a meaning; all others discard their output.
const HVC_KERNEL: u32 = 0;
const HVC_LOGCAT: u32 = 2;
const HVC_SENSOR_CONTROL: u32 = 18;
const HVC_LAST: u32 = 19;

impl Backend for Crosvm {
    fn boot_settings(&self, spec: &VmSpec) -> Vec<(String, String)> {
        common_settings(spec, SYSTEM_SLOT, DATA_SLOT)
    }

    fn start(&self, spec: &VmSpec) -> io::Result<Box<dyn Vm>> {
        // Closed by the kernel when the VM ends, so a crashed app never leaves a stale lock.
        let _lock = lock_instance(&spec.dir)?;
        std::fs::create_dir_all(&spec.run_dir)?;
        let control = spec.run_dir.join(format!("{}-ctl.sock", spec.name));
        remove_socket(&control)?;
        let sensors = [HVC_SENSOR_CONTROL, HVC_SENSOR_CONTROL + 1]
            .map(|n| ["in", "out"].map(|d| spec.dir.join(format!("hvc{n}.{d}"))));
        for path in sensors.iter().flatten() {
            ensure_fifo(path)?;
        }
        answer_sensors(&sensors)?;
        let net = spec.network.then(|| start_passt(spec)).transpose()?;
        let mut helpers = Helpers(Vec::new());
        let net = net.map(|(child, socket)| {
            helpers.0.push(child);
            socket
        });
        if spec.host_keys {
            helpers.0.push(secure::start(
                &spec.tools,
                &spec.dir,
                &spec.run_dir,
                &spec.name,
            )?);
        }
        // The program adds to these files; only the last start is of interest.
        for log in ["kernel.log", "logcat.log"] {
            File::create(spec.dir.join(log))?;
        }
        let mut cmd = command(spec, &control, net.as_deref());
        let log = File::create(spec.dir.join("vmm.log"))?;
        cmd.stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        let child = cmd.spawn().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not start the virtual machine: {e}"),
            )
        })?;
        Ok(Box::new(Running {
            child,
            helpers,
            control,
            tools: spec.tools.clone(),
        }))
    }
}

/// Opens a FIFO for reading and writing, so neither side ever waits for the other to appear.
pub(crate) fn open_fifo(p: &Path) -> io::Result<File> {
    Ok(rustix::fs::open(p, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?.into())
}

pub(crate) fn ensure_fifo(path: &Path) -> io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    Ok(rustix::fs::mknodat(
        CWD,
        path,
        FileType::Fifo,
        Mode::RUSR | Mode::WUSR,
        0,
    )?)
}

/// Android's sound output, inside the instance's `audio` folder.
pub const SOUND_FILE: &str = "stream-0.out";
/// crosvm writes sound onwards until this limit and then stays silent. The file is sparse and we
/// free what was played, so this costs nothing. It lasts for 66 days of sound without a restart.
pub const SOUND_BYTES: u64 = 1 << 40;

fn program(tools: &Path) -> PathBuf {
    tools.join("bin/x86_64-linux-gnu/crosvm")
}

fn base_command(tools: &Path) -> Command {
    let mut c = Command::new(program(tools));
    c.env("LD_LIBRARY_PATH", tools.join("lib64"));
    // The official wrapper preloads the system libdrm so that it matches the host's GPU driver.
    c.env("LD_PRELOAD", "libdrm.so.2");
    c
}

fn command(spec: &VmSpec, control: &Path, net: Option<&Path>) -> Command {
    let mut c = base_command(&spec.tools);
    let p = |p: &Path| p.display().to_string();
    // The child processes run as the user inside KVM; crosvm's own jail needs root-made directories.
    c.args(["--extended-status", "run", "--disable-sandbox", "--no-usb"]);
    c.arg("--name").arg(&spec.name);
    c.arg("--cpus").arg(format!("num-cores={}", spec.cpus));
    c.arg("--mem").arg(format!("size={}", spec.memory_mib));
    c.arg("--cid").arg(spec.cid.to_string());
    c.arg("-s").arg(control);
    c.arg("--balloon-page-reporting");
    c.arg("--block").arg(format!(
        "path={},ro=true,pci-address=00:{SYSTEM_SLOT}.0",
        p(&spec.system_disk)
    ));
    c.arg("--block").arg(format!(
        "path={},pci-address=00:{DATA_SLOT}.0",
        p(&spec.data_disk)
    ));
    c.arg("--gpu").arg(format!(
        "{},displays=[[mode=windowed[{},{}],dpi=[{d},{d}],refresh-rate={}]]{}",
        if spec.software_graphics {
            "backend=2d"
        } else {
            "backend=gfxstream,gles=false,vulkan=true,context-types=gfxstream-vulkan:gfxstream-composer"
        },
        spec.width, spec.height, spec.fps,
        // For developers: extra crosvm GPU options, starting with a comma.
        std::env::var("HALCYON_GPU_OPTIONS").unwrap_or_default(),
        d = spec.dpi
    ));
    if let Some(Display::Wayland(s)) = &spec.display {
        c.arg("--wayland-sock").arg(s);
        c.arg("--input").arg(format!(
            "multi-touch[path={},width={},height={},name=halcyon-touch]",
            p(&spec.touch_socket()),
            spec.width,
            spec.height
        ));
        c.arg("--input")
            .arg(format!("keyboard[path={}]", p(&spec.keyboard_socket())));
    }
    if let Some(s) = net {
        c.arg("--vhost-user")
            .arg(format!("type=net,socket={}", p(s)));
    }
    for hvc in HVC_KERNEL..=HVC_LAST {
        let sink = match hvc {
            HVC_KERNEL => format!(
                "type=file,path={},console=true",
                p(&spec.dir.join("kernel.log"))
            ),
            HVC_LOGCAT if spec.debug_log => {
                format!("type=file,path={}", p(&spec.dir.join("logcat.log")))
            }
            HVC_SENSOR_CONTROL.. => format!(
                "type=file,path={},input={}",
                p(&spec.dir.join(format!("hvc{hvc}.out"))),
                p(&spec.dir.join(format!("hvc{hvc}.in")))
            ),
            _ if spec.host_keys && secure::CONSOLES.iter().any(|(n, _)| *n == hvc) => format!(
                "type=file,path={},input={}",
                p(&secure::pipe(&spec.dir, hvc, "out")),
                p(&secure::pipe(&spec.dir, hvc, "in"))
            ),
            _ => "type=sink".into(),
        };
        c.arg("--serial")
            .arg(format!("hardware=virtio-console,num={},{sink}", hvc + 1));
    }
    if spec.audio {
        let dir = spec.dir.join("audio");
        let _ = std::fs::create_dir_all(&dir);
        // A new machine writes from the start again.
        let _ = std::fs::remove_file(dir.join(SOUND_FILE));
        c.arg("--virtio-snd").arg(format!(
            "backend=file,playback_path={},playback_size={SOUND_BYTES}",
            p(&dir)
        ));
    }
    c.arg("--initrd").arg(&spec.initrd);
    c.arg("--params").arg(&spec.cmdline);
    c.arg(&spec.kernel);
    c
}

/// Starts `passt`, which gives the guest internet access without root.
fn start_passt(spec: &VmSpec) -> io::Result<(Child, PathBuf)> {
    let socket = spec.run_dir.join(format!("{}-net.sock", spec.name));
    remove_socket(&socket)?;
    let log = File::create(spec.dir.join("network.log"))?;
    let mut child = Command::new("passt")
        .args(["--foreground", "--one-off", "--vhost-user", "--socket"])
        .arg(&socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not start networking; is `passt` installed? ({e})"),
            )
        })?;
    let end = Instant::now() + Duration::from_secs(3);
    while !socket.exists() {
        if child.try_wait()?.is_some() || Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other(format!(
                "networking did not start; see {}",
                spec.dir.join("network.log").display()
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok((child, socket))
}

/// Tells Android's sensor service that there are no sensors. Without an answer, boot never finishes.
///
/// Call this before starting the VM: crosvm waits until every pipe has a reader.
fn answer_sensors(pipes: &[[PathBuf; 2]; 2]) -> io::Result<()> {
    for [to_guest, from_guest] in pipes {
        let (to_guest, from_guest) = (open_fifo(to_guest)?, open_fifo(from_guest)?);
        std::thread::Builder::new()
            .name("sensors".into())
            .spawn(move || sensors::serve(from_guest, to_guest))?;
    }
    Ok(())
}

/// Programs that serve one VM and end with it.
struct Helpers(Vec<Child>);

impl Helpers {
    fn stop(&mut self) {
        for mut c in self.0.drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Helpers {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Running {
    child: Child,
    helpers: Helpers,
    control: PathBuf,
    tools: PathBuf,
}

impl Running {
    fn control(&self, args: &[&str]) -> io::Result<()> {
        control(&self.tools, &self.control, args)
    }
}

/// Sends a command to a running crosvm, for example `["stop"]`.
pub fn control(tools: &Path, socket: &Path, args: &[&str]) -> io::Result<()> {
    let mut child = base_command(tools)
        .args(args)
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    // A machine that hangs never answers.
    let end = Instant::now() + Duration::from_secs(5);
    while child.try_wait()?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the virtual machine does not react",
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    Err(io::Error::other(format!(
        "the virtual machine refused `{}`: {}",
        args.join(" "),
        text.lines().last().unwrap_or("no details")
    )))
}

/// Ends a machine that no longer reacts, like pulling the plug. Only touches the process that was
/// started with exactly this control socket.
pub fn kill(socket: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    for entry in std::fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let Ok(line) = std::fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        let args: Vec<&[u8]> = line.split(|b| *b == 0).collect();
        let ours = args[0].ends_with(b"/crosvm")
            && args.contains(&b"run".as_slice())
            && args
                .windows(2)
                .any(|w| w[0] == b"-s" && w[1] == socket.as_os_str().as_bytes());
        if let (true, Some(pid)) = (ours, rustix::process::Pid::from_raw(pid)) {
            rustix::process::kill_process(pid, rustix::process::Signal::KILL)?;
        }
    }
    Ok(())
}

impl Vm for Running {
    fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    fn wants_restart(&mut self) -> bool {
        const RESET: i32 = 32;
        matches!(self.child.try_wait(), Ok(Some(s)) if s.code() == Some(RESET))
    }
    fn kill(&mut self) -> io::Result<()> {
        if self.is_running() {
            let _ = self.control(&["stop"]);
            let end = Instant::now() + Duration::from_secs(3);
            while self.is_running() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            if self.is_running() {
                self.child.kill()?;
            }
            self.child.wait()?;
        }
        self.helpers.stop();
        Ok(())
    }
    fn pause(&self) -> io::Result<()> {
        self.control(&["suspend"])
    }
    fn resume(&self) -> io::Result<()> {
        self.control(&["resume"])
    }
    fn control(&self) -> Box<dyn crate::Control> {
        Box::new(Remote {
            tools: self.tools.clone(),
            socket: self.control.clone(),
            pid: self.child.id(),
        })
    }
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

struct Remote {
    tools: PathBuf,
    socket: PathBuf,
    pid: u32,
}

impl crate::Control for Remote {
    fn balloon(&self, mib: u32) -> io::Result<()> {
        let bytes = (u64::from(mib) << 20).to_string();
        control(&self.tools, &self.socket, &["balloon", &bytes])
    }

    fn limit_cpus(&self, count: Option<usize>) -> io::Result<()> {
        crate::limit_process(self.pid, count)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}
