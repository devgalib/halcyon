//! Virtual machine backends behind one interface, so the core and UI never depend on a VM monitor.
#[cfg(target_os = "linux")]
pub mod crosvm;
pub mod qemu;
#[cfg(target_os = "linux")]
pub mod secure;
mod sensors;
#[cfg(windows)]
pub mod windows;

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Everything a backend needs to start one Android instance.
#[derive(Clone, Debug)]
pub struct VmSpec {
    pub name: String,
    /// Instance directory for logs and disks.
    pub dir: PathBuf,
    /// Short-lived sockets; must be a directory where system services may create sockets.
    pub run_dir: PathBuf,
    /// Directory with the VM monitor and its libraries.
    pub tools: PathBuf,
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub cmdline: String,
    pub system_disk: PathBuf,
    pub data_disk: PathBuf,
    /// Whether this Android version needs its key storage on the host.
    pub host_keys: bool,
    /// Draw with the processor inside Android instead of using the host's GPU.
    pub software_graphics: bool,
    /// Guest address for adb over vsock.
    pub cid: u32,
    pub cpus: u32,
    pub memory_mib: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub fps: u32,
    pub network: bool,
    pub audio: bool,
    /// Keeps the full Android log on disk; off by default because it grows without limit.
    pub debug_log: bool,
    /// Where the screen goes; `None` runs without one.
    pub display: Option<Display>,
}

/// The two ways a machine can hand over its screen.
#[derive(Clone, Debug)]
pub enum Display {
    Wayland(PathBuf),
    /// Local port of our receiver.
    Vnc(u16),
}

impl VmSpec {
    pub fn touch_socket(&self) -> PathBuf {
        self.run_dir.join(format!("{}-touch.sock", self.name))
    }
    pub fn keyboard_socket(&self) -> PathBuf {
        self.run_dir.join(format!("{}-keys.sock", self.name))
    }
}

/// Resource control of a running machine, usable from another thread.
pub trait Control: Send {
    /// Asks the guest to lend this many MiB to the host; 0 gives everything back to the guest.
    fn balloon(&self, mib: u32) -> io::Result<()>;
    /// Lets the machine use only this many host processors; `None` lifts the limit.
    fn limit_cpus(&self, count: Option<usize>) -> io::Result<()>;
}

/// Receivers for touch and keyboard events in virtio-input format.
pub type InputPair = (Box<dyn Write + Send>, Box<dyn Write + Send>);

/// A running virtual machine. Dropping it stops the machine at once.
pub trait Vm: Send {
    fn is_running(&mut self) -> bool;
    /// Whether it ended because Android asked for a restart. Programs that restart it themselves say no.
    fn wants_restart(&mut self) -> bool {
        false
    }
    /// Stops immediately, like pulling the plug. Shut Android down first when possible.
    fn kill(&mut self) -> io::Result<()>;
    fn pause(&self) -> io::Result<()>;
    fn resume(&self) -> io::Result<()>;
    fn control(&self) -> Box<dyn Control>;
    /// Where input goes, unless the machine connects to the sockets in `VmSpec`.
    fn input(&self) -> Option<InputPair> {
        None
    }
    fn pid(&self) -> u32;
}

pub trait Backend {
    /// Boot settings this backend's virtual hardware needs.
    fn boot_settings(&self, spec: &VmSpec) -> Vec<(String, String)>;
    fn start(&self, spec: &VmSpec) -> io::Result<Box<dyn Vm>>;
}

/// Whether QEMU runs the machines: always outside Linux, and with `HALCYON_BACKEND=qemu`.
pub fn uses_qemu() -> bool {
    cfg!(not(target_os = "linux"))
        || std::env::var_os("HALCYON_BACKEND").is_some_and(|v| v == "qemu")
}

/// The backend for this PC.
pub fn default_backend() -> Box<dyn Backend> {
    #[cfg(target_os = "linux")]
    if !uses_qemu() {
        return Box::new(crosvm::Crosvm);
    }
    Box::new(qemu::Qemu)
}

/// Local port that leads to Android's debug port when QEMU runs the machine.
pub fn adb_port(cid: u32) -> u16 {
    20_000 + (cid % 20_000) as u16
}

/// Takes the per-instance lock. On Linux the machine inherits it, so it lasts exactly as long.
fn lock_instance(dir: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("lock"))?;
    f.try_lock().map_err(|_| {
        io::Error::new(
            io::ErrorKind::ResourceBusy,
            "this instance is already running",
        )
    })?;
    #[cfg(target_os = "linux")]
    rustix::io::fcntl_setfd(&f, rustix::io::FdFlags::empty())?;
    Ok(f)
}

/// Whether a machine currently holds this instance, started by us or by another process.
pub fn is_locked(dir: &Path) -> bool {
    File::open(dir.join("lock")).is_ok_and(|f| f.try_lock_shared().is_err())
}

/// Removes a leftover socket, and only a socket.
#[cfg(unix)]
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

/// Lets a process use only this many processors; `None` lifts the limit.
#[cfg(windows)]
use windows::limit_process;

#[cfg(target_os = "linux")]
fn limit_process(pid: u32, count: Option<usize>) -> io::Result<()> {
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
    for t in std::fs::read_dir(format!("/proc/{}/task", pid))? {
        let id = t?.file_name().to_str().and_then(|s| s.parse().ok());
        if let Some(id) = id.and_then(rustix::process::Pid::from_raw) {
            // Threads may end while we look at them.
            let _ = sched_setaffinity(Some(id), &set);
        }
    }
    Ok(())
}

/// Boot settings for the virtual hardware that both backends provide. The slots are PCI slots.
fn common_settings(spec: &VmSpec, system_slot: &str, data_slot: &str) -> Vec<(String, String)> {
    let disk = |slot| format!("pci0000:00/0000:00:{slot}.0");
    let apex = "androidboot.vendor.apex.";
    [
        // This list is split on spaces.
        (
            "androidboot.boot_devices".into(),
            format!("{}, {}", disk(system_slot), disk(data_slot)),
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

/// Lets this program and what it starts open as many files as the system allows. Programs started
/// from an app menu may open only 1024 at first, and a virtual machine needs more.
pub fn raise_file_limit() {
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{Resource, getrlimit, setrlimit};
        let mut limit = getrlimit(Resource::Nofile);
        limit.current = limit.maximum;
        if let Err(e) = setrlimit(Resource::Nofile, limit) {
            eprintln!("halcyon: could not raise the limit of open files: {e}");
        }
    }
}

/// A helper program. On Windows it gets no console window of its own.
pub fn helper(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[allow(unused_mut)]
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, windows::CREATE_NO_WINDOW);
    c
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use rustix::process::{Resource, getrlimit, setrlimit};

    #[test]
    fn file_limit_goes_to_the_maximum() {
        let mut limit = getrlimit(Resource::Nofile);
        limit.current = limit.maximum.map(|m| m.min(512));
        setrlimit(Resource::Nofile, limit).unwrap();
        super::raise_file_limit();
        assert_eq!(getrlimit(Resource::Nofile).current, limit.maximum);
    }
}
