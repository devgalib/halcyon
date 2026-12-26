//! Virtual machine backends behind one interface, so the core and UI never depend on a VM monitor.
#[cfg(target_os = "linux")]
pub mod crosvm;

use std::io;
use std::path::PathBuf;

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
    /// Display server socket; `None` runs without a screen.
    pub display_socket: Option<PathBuf>,
}

impl VmSpec {
    pub fn touch_socket(&self) -> PathBuf {
        self.run_dir.join(format!("{}-touch.sock", self.name))
    }
    pub fn keyboard_socket(&self) -> PathBuf {
        self.run_dir.join(format!("{}-keys.sock", self.name))
    }
}

/// A running virtual machine. Dropping it stops the machine at once.
pub trait Vm: Send {
    fn is_running(&mut self) -> bool;
    /// Stops immediately, like pulling the plug. Shut Android down first when possible.
    fn kill(&mut self) -> io::Result<()>;
    fn pause(&self) -> io::Result<()>;
    fn resume(&self) -> io::Result<()>;
    /// Asks the guest to give back this much memory to the host.
    fn set_balloon(&self, mib: u32) -> io::Result<()>;
    fn pid(&self) -> u32;
}

pub trait Backend {
    /// Boot settings this backend's virtual hardware needs.
    fn boot_settings(&self, spec: &VmSpec) -> Vec<(String, String)>;
    fn start(&self, spec: &VmSpec) -> io::Result<Box<dyn Vm>>;
}

/// The backend for this operating system.
#[cfg(target_os = "linux")]
pub fn default_backend() -> impl Backend {
    crosvm::Crosvm
}
