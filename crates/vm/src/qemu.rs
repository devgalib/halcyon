//! Backend for QEMU: the only one on Windows, and usable on Linux for testing.
//!
//! QEMU connects back to sockets that we open on this PC, so nothing waits for strangers. The one
//! port QEMU opens itself is Android's debug port, and only for programs on this PC.
use crate::{Backend, Control, Display, Vm, VmSpec, adb_port, lock_instance, sensors};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SYSTEM_SLOT: &str = "10";
const DATA_SLOT: &str = "11";
/// Android expects twenty consoles; these two talk to its sensor service.
const CONSOLES: u32 = 20;
const SENSORS: u32 = 18;
const LOGCAT: u32 = 2;

pub struct Qemu;

/// The QEMU program: `HALCYON_QEMU`, the usual install folder, or the search path.
pub fn program() -> PathBuf {
    if let Some(p) = std::env::var_os("HALCYON_QEMU").filter(|p| !p.is_empty()) {
        return p.into();
    }
    let name = format!("qemu-system-x86_64{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join("qemu").join(&name))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| name.into())
}

fn accept(l: &TcpListener, child: &mut Child) -> io::Result<TcpStream> {
    l.set_nonblocking(true)?;
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        match l.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false)?;
                s.set_nodelay(true)?;
                return Ok(s);
            }
            Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(e),
            Err(_) => {}
        }
        if child.try_wait()?.is_some() || Instant::now() > end {
            return Err(io::Error::other("QEMU did not start; see vmm.log"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// QEMU's control connection (JSON lines).
struct Qmp {
    out: Mutex<TcpStream>,
    replies: Mutex<Receiver<bool>>,
}

impl Qmp {
    fn new(s: TcpStream) -> io::Result<Self> {
        let (tx, replies) = channel();
        let input = BufReader::new(s.try_clone()?);
        std::thread::Builder::new()
            .name("qmp".into())
            .spawn(move || {
                for line in input.lines().map_while(Result::ok) {
                    // The greeting and events are of no interest.
                    let ok = line.starts_with("{\"return\"");
                    if (ok || line.starts_with("{\"error\"")) && tx.send(ok).is_err() {
                        break;
                    }
                }
            })?;
        let me = Self {
            out: Mutex::new(s),
            replies: Mutex::new(replies),
        };
        me.run("{\"execute\":\"qmp_capabilities\"}")?;
        Ok(me)
    }

    /// Sends without waiting, for input. The reply is dropped by the next `run`.
    fn send(&self, line: &str) -> io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        out.write_all(line.as_bytes())?;
        out.write_all(b"\n")
    }

    fn run(&self, line: &str) -> io::Result<()> {
        let replies = self.replies.lock().unwrap_or_else(|e| e.into_inner());
        while replies.try_recv().is_ok() {}
        self.send(line)?;
        match replies.recv_timeout(Duration::from_secs(5)) {
            Ok(true) => Ok(()),
            Ok(false) => Err(io::Error::other(format!("QEMU refused {line}"))),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the virtual machine does not react",
            )),
        }
    }
}

/// Takes virtio-input events, as crosvm does, and turns them into QEMU commands.
struct InputPipe {
    qmp: Arc<Qmp>,
    size: (i32, i32),
    slot: i32,
    /// Finger ids by slot; -1 is up.
    ids: [i32; 16],
    text: String,
}

impl InputPipe {
    fn event(&mut self, kind: u16, code: u16, value: i32) {
        const EV_KEY: u16 = 1;
        const EV_ABS: u16 = 3;
        match (kind, code) {
            (EV_ABS, 47) => {
                self.slot = value.clamp(0, 9);
                let id = self.ids[self.slot as usize];
                if id >= 0 {
                    self.finger("update", id, "x", 0);
                }
            }
            (EV_ABS, 57) => {
                let (slot, old) = (self.slot, self.ids[self.slot as usize]);
                self.ids[slot as usize] = value;
                let (phase, id) = if value < 0 {
                    ("end", old)
                } else {
                    ("begin", value)
                };
                self.finger(phase, id, "x", 0);
            }
            (EV_ABS, 53 | 54) => {
                let (axis, max) = if code == 53 {
                    ("x", self.size.0)
                } else {
                    ("y", self.size.1)
                };
                let id = self.ids[self.slot as usize];
                let scaled = i64::from(value) * 0x7fff / i64::from((max - 1).max(1));
                self.finger("data", id, axis, scaled as i32);
            }
            (EV_KEY, 330) => {
                self.comma();
                let _ = write!(
                    self.text,
                    "{{\"type\":\"btn\",\"data\":{{\"down\":{},\"button\":\"touch\"}}}}",
                    value != 0
                );
            }
            (EV_KEY, _) => {
                self.comma();
                let _ = write!(
                    self.text,
                    "{{\"type\":\"key\",\"data\":{{\"down\":{},\"key\":{{\"type\":\"number\",\"data\":{}}}}}}}",
                    value != 0,
                    scancode(code)
                );
            }
            _ => {}
        }
    }

    fn comma(&mut self) {
        if !self.text.is_empty() {
            self.text.push(',');
        }
    }

    fn finger(&mut self, phase: &str, id: i32, axis: &str, value: i32) {
        self.comma();
        let _ = write!(
            self.text,
            "{{\"type\":\"mtt\",\"data\":{{\"type\":\"{phase}\",\"slot\":{},\"tracking-id\":{id},\"axis\":\"{axis}\",\"value\":{value}}}}}",
            self.slot
        );
    }
}

impl Write for InputPipe {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.text.clear();
        for e in b.as_chunks::<8>().0 {
            self.event(
                u16::from_le_bytes([e[0], e[1]]),
                u16::from_le_bytes([e[2], e[3]]),
                i32::from_le_bytes([e[4], e[5], e[6], e[7]]),
            );
        }
        if !self.text.is_empty() {
            let line = format!(
                "{{\"execute\":\"input-send-event\",\"arguments\":{{\"events\":[{}]}}}}",
                self.text
            );
            self.qmp.send(&line)?;
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// PC keyboard code for a Linux key code. They agree up to 88; extended keys have the top bit set.
fn scancode(linux: u16) -> u16 {
    match linux {
        96 => 0x9c,  // keypad enter
        97 => 0x9d,  // right ctrl
        98 => 0xb5,  // keypad slash
        100 => 0xb8, // right alt
        102 => 0xc7, // home
        103 => 0xc8, // up
        104 => 0xc9, // page up
        105 => 0xcb, // left
        106 => 0xcd, // right
        107 => 0xcf, // end
        108 => 0xd0, // down
        109 => 0xd1, // page down
        110 => 0xd2, // insert
        111 => 0xd3, // delete
        113 => 0xa0, // mute
        114 => 0xae, // volume down
        115 => 0xb0, // volume up
        125 => 0xdb, // left meta
        126 => 0xdc, // right meta
        127 => 0xdd, // menu
        158 => 0xea, // back
        n => n,
    }
}

struct Remote {
    qmp: Arc<Qmp>,
    memory_mib: u32,
    pid: u32,
}

impl Control for Remote {
    fn balloon(&self, mib: u32) -> io::Result<()> {
        // QEMU wants what remains, not what is taken.
        let left = u64::from(self.memory_mib.saturating_sub(mib)) << 20;
        self.qmp.run(&format!(
            "{{\"execute\":\"balloon\",\"arguments\":{{\"value\":{left}}}}}"
        ))
    }
    fn limit_cpus(&self, count: Option<usize>) -> io::Result<()> {
        crate::limit_process(self.pid, count)
    }
}

struct Running {
    child: Child,
    qmp: Arc<Qmp>,
    spec: VmSpec,
    _lock: File,
    #[cfg(windows)]
    _job: crate::windows::Job,
}

impl Vm for Running {
    fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    fn kill(&mut self) -> io::Result<()> {
        if self.is_running() {
            self.child.kill()?;
        }
        self.child.wait().map(drop)
    }
    fn pause(&self) -> io::Result<()> {
        self.qmp.run("{\"execute\":\"stop\"}")
    }
    fn resume(&self) -> io::Result<()> {
        self.qmp.run("{\"execute\":\"cont\"}")
    }
    fn control(&self) -> Box<dyn Control> {
        Box::new(Remote {
            qmp: self.qmp.clone(),
            memory_mib: self.spec.memory_mib,
            pid: self.child.id(),
        })
    }
    fn input(&self) -> Option<crate::InputPair> {
        let pipe = || {
            Box::new(InputPipe {
                qmp: self.qmp.clone(),
                size: (self.spec.width as i32, self.spec.height as i32),
                slot: 0,
                ids: [-1; 16],
                text: String::with_capacity(1024),
            })
        };
        Some((pipe(), pipe()))
    }
    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

impl Backend for Qemu {
    fn boot_settings(&self, spec: &VmSpec) -> Vec<(String, String)> {
        let mut spec = spec.clone();
        spec.software_graphics = true;
        crate::common_settings(&spec, SYSTEM_SLOT, DATA_SLOT)
    }

    fn start(&self, spec: &VmSpec) -> io::Result<Box<dyn Vm>> {
        if spec.host_keys {
            return Err(io::Error::other(
                "this Android version needs a key storage program that only exists for Linux; use Android 17",
            ));
        }
        let lock = lock_instance(&spec.dir)?;
        let listen = || TcpListener::bind(("127.0.0.1", 0));
        let (control, sensors) = (listen()?, [listen()?, listen()?]);
        let port = |l: &TcpListener| l.local_addr().map(|a| a.port());
        let log = File::create(spec.dir.join("vmm.log"))?;
        let mut cmd = command(
            spec,
            port(&control)?,
            [port(&sensors[0])?, port(&sensors[1])?],
        );
        cmd.stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        let mut child = cmd.spawn().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "could not start {}; is QEMU installed? ({e})",
                    program().display()
                ),
            )
        })?;
        #[cfg(windows)]
        let job = crate::windows::Job::new(&child)?;
        let mut connect = || -> io::Result<Arc<Qmp>> {
            for l in &sensors {
                let s = accept(l, &mut child)?;
                let from = s.try_clone()?;
                std::thread::Builder::new()
                    .name("sensors".into())
                    .spawn(move || sensors::serve(from, s))?;
            }
            Ok(Arc::new(Qmp::new(accept(&control, &mut child)?)?))
        };
        match connect() {
            Ok(qmp) => Ok(Box::new(Running {
                child,
                qmp,
                spec: spec.clone(),
                _lock: lock,
                #[cfg(windows)]
                _job: job,
            })),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }
}

const PID_FILE: &str = "vm.pid";

/// Ends a machine that no longer reacts, after checking that the process really is QEMU.
pub fn kill(instance: &Path) -> io::Result<()> {
    let text = std::fs::read_to_string(instance.join(PID_FILE))?;
    let pid: u32 = text
        .trim()
        .parse()
        .map_err(|_| io::Error::other("damaged process file"))?;
    #[cfg(windows)]
    let mut kill = {
        let mut c = Command::new("taskkill");
        c.args(["/F", "/FI", "IMAGENAME eq qemu-system-x86_64.exe", "/PID"]);
        c
    };
    #[cfg(not(windows))]
    let mut kill = {
        let line = std::fs::read(format!("/proc/{pid}/cmdline"))?;
        let file = instance.join(PID_FILE);
        if !String::from_utf8_lossy(&line).contains(&*file.to_string_lossy()) {
            return Ok(());
        }
        let mut c = Command::new("kill");
        c.arg("-9");
        c
    };
    kill.arg(pid.to_string()).output().map(drop)
}

/// Paths inside QEMU options need their commas doubled.
fn escaped(p: &Path) -> String {
    p.display().to_string().replace(',', ",,")
}

fn command(spec: &VmSpec, control: u16, sensors: [u16; 2]) -> Command {
    let mut c = Command::new(program());
    let (accel, cpu) = if cfg!(windows) {
        ("whpx", "max")
    } else {
        ("kvm", "host")
    };
    c.args(["-machine", "q35", "-accel", accel, "-cpu", cpu]);
    c.args(["-nodefaults", "-no-user-config", "-no-reboot"]);
    c.arg("-name").arg(&spec.name);
    c.arg("-pidfile").arg(spec.dir.join(PID_FILE));
    c.arg("-smp").arg(spec.cpus.to_string());
    c.arg("-m").arg(format!("{}M", spec.memory_mib));
    c.arg("-kernel").arg(&spec.kernel);
    c.arg("-initrd").arg(&spec.initrd);
    c.arg("-append")
        .arg(format!("console=hvc0 {}", spec.cmdline));
    c.arg("-qmp").arg(format!("tcp:127.0.0.1:{control}"));
    for (id, disk, slot, only_read) in [
        ("system", &spec.system_disk, SYSTEM_SLOT, "on"),
        ("data", &spec.data_disk, DATA_SLOT, "off"),
    ] {
        c.arg("-drive").arg(format!(
            "if=none,id={id},format=raw,read-only={only_read},discard=unmap,file={}",
            escaped(disk)
        ));
        c.arg("-device")
            .arg(format!("virtio-blk-pci,drive={id},addr=0x{slot}"));
    }
    c.arg("-device").arg(format!(
        "virtio-gpu-pci,xres={},yres={}",
        spec.width, spec.height
    ));
    match &spec.display {
        Some(Display::Vnc(port)) => c.arg("-vnc").arg(format!("127.0.0.1:{port},reverse=on")),
        _ => c.args(["-display", "none"]),
    };
    c.args(["-device", "virtio-multitouch-pci"]);
    c.args(["-device", "virtio-keyboard-pci"]);
    c.args(["-device", "virtio-balloon-pci,free-page-reporting=on"]);
    c.args(["-device", "virtio-rng-pci"]);
    // Without internet the guest can still be reached by us.
    let closed = if spec.network { "" } else { ",restrict=on" };
    c.arg("-netdev").arg(format!(
        "user,id=net,hostfwd=tcp:127.0.0.1:{}-:5555{closed}",
        adb_port(spec.cid)
    ));
    c.args(["-device", "virtio-net-pci,netdev=net,romfile="]);
    if spec.audio {
        let driver = if cfg!(windows) { "dsound" } else { "pipewire" };
        c.arg("-audiodev").arg(format!("{driver},id=sound"));
        c.args(["-device", "virtio-sound-pci,audiodev=sound,streams=1"]);
    }
    c.arg("-device")
        .arg(format!("virtio-serial-pci,max_ports={}", CONSOLES + 1));
    for n in 0..CONSOLES {
        let sink = match n {
            0 => format!("file,path={}", escaped(&spec.dir.join("kernel.log"))),
            LOGCAT if spec.debug_log => {
                format!("file,path={}", escaped(&spec.dir.join("logcat.log")))
            }
            SENSORS.. => format!(
                "socket,host=127.0.0.1,port={}",
                sensors[(n - SENSORS) as usize]
            ),
            _ => "null".into(),
        };
        let (kind, rest) = sink.split_once(',').unwrap_or((&sink, ""));
        let comma = if rest.is_empty() { "" } else { "," };
        c.arg("-chardev")
            .arg(format!("{kind},id=c{n}{comma}{rest}"));
        c.arg("-device").arg(format!("virtconsole,chardev=c{n}"));
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut c, CREATE_NO_WINDOW);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_touch_and_keys() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let s = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let mut qemu = l.accept().unwrap().0;
        writeln!(qemu, "{{\"QMP\": {{}}}}\n{{\"return\": {{}}}}").unwrap();
        let qmp = Arc::new(Qmp::new(s).unwrap());
        let mut pipe = InputPipe {
            qmp,
            size: (101, 201),
            slot: 0,
            ids: [-1; 16],
            text: String::new(),
        };
        let mut batch = Vec::new();
        for (kind, code, value) in [
            (3u16, 47u16, 0i32),
            (3, 57, 5),
            (3, 53, 100),
            (1, 30, 1),
            (0, 0, 0),
        ] {
            batch.extend(kind.to_le_bytes());
            batch.extend(code.to_le_bytes());
            batch.extend(value.to_le_bytes());
        }
        pipe.write_all(&batch).unwrap();
        let line = BufReader::new(qemu).lines().nth(1).unwrap().unwrap();
        assert!(
            line.contains("\"type\":\"begin\",\"slot\":0,\"tracking-id\":5"),
            "{line}"
        );
        assert!(line.contains("\"axis\":\"x\",\"value\":32767"), "{line}");
        assert!(line.contains("{\"type\":\"number\",\"data\":30}"), "{line}");
    }
}
