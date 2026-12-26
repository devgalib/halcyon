//! Linux backend: crosvm with KVM and gfxstream.
use crate::{Backend, Vm, VmSpec, secure};
use rustix::fs::{CWD, FileType, Mode, OFlags};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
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
        let disk = |slot| format!("pci0000:00/0000:00:{slot}.0");
        let apex = "androidboot.vendor.apex.";
        [
            // This list is split on spaces.
            (
                "androidboot.boot_devices".into(),
                format!("{}, {}", disk(SYSTEM_SLOT), disk(DATA_SLOT)),
            ),
            ("androidboot.lcd_density".into(), spec.dpi.to_string()),
            (
                "androidboot.ddr_size".into(),
                format!("{}MB", spec.memory_mib),
            ),
            ("androidboot.hardware.gralloc".into(), "minigbm".into()),
            ("androidboot.hardware.hwcomposer".into(), "ranchu".into()),
            (
                "androidboot.hardware.hwcomposer.mode".into(),
                "client".into(),
            ),
            (
                "androidboot.hardware.hwcomposer.display_finder_mode".into(),
                "drm".into(),
            ),
            (
                "androidboot.hardware.hwcomposer.display_framebuffer_format".into(),
                "rgba".into(),
            ),
            ("androidboot.hardware.egl".into(), "angle".into()),
            (
                "androidboot.hardware.vulkan".into(),
                // SwiftShader inside Android, or the host's GPU.
                if spec.software_graphics {
                    "pastel"
                } else {
                    "ranchu"
                }
                .into(),
            ),
            (
                "androidboot.hardware.gltransport".into(),
                "virtio-gpu-asg".into(),
            ),
            ("androidboot.opengles.version".into(), "196609".into()),
            ("androidboot.cpuvulkan.version".into(), "0".into()),
            (
                format!("{apex}com.android.hardware.graphics.composer"),
                "com.android.hardware.graphics.composer.ranchu".into(),
            ),
            (
                format!("{apex}com.android.hardware.keymint"),
                "com.android.hardware.keymint.rust_nonsecure".into(),
            ),
            (
                format!("{apex}com.android.hardware.gatekeeper"),
                "com.android.hardware.gatekeeper.nonsecure".into(),
            ),
            (
                format!("{apex}com.google.emulated.camera.provider.hal"),
                "com.google.emulated.camera.provider.hal".into(),
            ),
            // The lights and Thread services abort without an address, even an unanswered one.
            ("androidboot.vsock_lights_cid".into(), "2".into()),
            ("androidboot.vsock_lights_port".into(), "6900".into()),
            ("androidboot.openthread_node_id".into(), "1".into()),
        ]
        .into()
    }

    fn start(&self, spec: &VmSpec) -> io::Result<Box<dyn Vm>> {
        // Closed by the kernel when the VM ends, so a crashed app never leaves a stale lock.
        let lock = lock_instance(&spec.dir)?;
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
        rustix::io::fcntl_setfd(&lock, rustix::io::FdFlags::empty())?;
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

/// Takes the per-instance lock, which the VM process inherits.
fn lock_instance(dir: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("lock"))?;
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).map_err(|_| {
        io::Error::new(
            io::ErrorKind::ResourceBusy,
            "this instance is already running",
        )
    })?;
    Ok(f)
}

/// Whether a VM currently holds this instance, started by us or by another process.
pub fn is_locked(dir: &Path) -> bool {
    File::open(dir.join("lock")).is_ok_and(|f| {
        rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockShared).is_err()
    })
}

/// Removes a leftover socket, and only a socket.
pub fn remove_socket(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::FileTypeExt;
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_socket() => std::fs::remove_file(path),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} exists and is not a socket", path.display()),
        )),
        Err(_) => Ok(()),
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
    if let Some(s) = &spec.display_socket {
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
        c.arg("--virtio-snd").arg(format!(
            "backend=file,playback_path={},playback_size=1048576",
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
        let (mut to_guest, mut from_guest) = (open_fifo(to_guest)?, open_fifo(from_guest)?);
        std::thread::Builder::new()
            .name("sensors".into())
            .spawn(move || {
                let mut head = [0u8; 8];
                while from_guest.read_exact(&mut head).is_ok() {
                    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
                    let mut body = vec![0u8; len.min(65536)];
                    if from_guest.read_exact(&mut body).is_err() {
                        break;
                    }
                    if body.starts_with(b"list-sensors") {
                        let mut reply = head[..4].to_vec();
                        reply.extend(1u32.to_le_bytes());
                        reply.push(b'0');
                        let _ = to_guest.write_all(&reply);
                    }
                }
            })?;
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
        use rustix::thread::{CpuSet, sched_getaffinity, sched_setaffinity};
        // Our own processors are the ones the machine started with.
        let all = sched_getaffinity(None)?;
        let mut set = CpuSet::new();
        // The last ones, so programs that prefer the first processors are disturbed less.
        (0..CpuSet::MAX_CPU)
            .rev()
            .filter(|n| all.is_set(*n))
            .take(count.unwrap_or(usize::MAX).max(1))
            .for_each(|n| set.set(n));
        for t in std::fs::read_dir(format!("/proc/{}/task", self.pid))? {
            let id = t?.file_name().to_str().and_then(|s| s.parse().ok());
            if let Some(id) = id.and_then(rustix::process::Pid::from_raw) {
                // Threads may end while we look at them.
                let _ = sched_setaffinity(Some(id), &set);
            }
        }
        Ok(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}
