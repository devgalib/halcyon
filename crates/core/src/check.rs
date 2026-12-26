//! Checks whether this PC can run Android well, and says how to fix what is missing.
use crate::catalog::free_space;
use crate::manager::Manager;

pub struct Check {
    pub name: &'static str,
    /// `Some(true)`: fine. `Some(false)`: Android cannot run. `None`: works with limits.
    pub ok: Option<bool>,
    pub detail: String,
}

fn check(name: &'static str, ok: Option<bool>, detail: impl Into<String>) -> Check {
    Check {
        name,
        ok,
        detail: detail.into(),
    }
}

#[cfg(target_os = "linux")]
fn device(name: &'static str, path: &str, missing: &str) -> Check {
    match std::fs::File::options().read(true).write(true).open(path) {
        Ok(_) => check(name, Some(true), "Ready"),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => check(
            name,
            Some(false),
            format!(
                "No permission for {path}. Run `sudo usermod -aG kvm $USER`, then sign in again."
            ),
        ),
        Err(_) => check(name, Some(false), missing),
    }
}

fn has_program(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

pub fn run(m: &Manager) -> Vec<Check> {
    let mut v = Vec::new();
    #[cfg(target_os = "linux")]
    {
        v.push(device(
            "Virtualization",
            "/dev/kvm",
            "Turn on virtualization (AMD-V, SVM or Intel VT-x) in the BIOS settings, then restart.",
        ));
        v.push(device(
            "Guest connection",
            "/dev/vhost-vsock",
            "The kernel module vhost_vsock is missing. Run `sudo modprobe vhost_vsock`.",
        ));
        let render = std::fs::read_dir("/dev/dri")
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("renderD"));
        v.push(if render {
            check("Graphics card", Some(true), "Ready")
        } else {
            check(
                "Graphics card",
                None,
                "No GPU driver found. Android will be slow. Install your GPU's Vulkan driver.",
            )
        });
        v.push(if has_program("passt") {
            check("Internet for Android", Some(true), "Ready")
        } else {
            check(
                "Internet for Android",
                Some(false),
                "Install the package `passt`, or turn off Network in the instance settings.",
            )
        });
        v.push(if has_program("ffmpeg") {
            check("Screen recording", Some(true), "Ready")
        } else {
            check(
                "Screen recording",
                None,
                "Install `ffmpeg` to record the screen.",
            )
        });
    }
    #[cfg(windows)]
    {
        v.push(if halcyon_vm::windows::has_hypervisor() {
            check("Virtualization", Some(true), "Ready")
        } else {
            check(
                "Virtualization",
                Some(false),
                "In Windows features, turn on \"Windows Hypervisor Platform\". Also turn on virtualization in the BIOS.",
            )
        });
        let qemu = halcyon_vm::qemu::program();
        v.push(if qemu.is_file() || has_program("qemu-system-x86_64.exe") {
            check("QEMU", Some(true), "Ready")
        } else {
            check(
                "QEMU",
                Some(false),
                "Install QEMU for Windows from qemu.org into its usual folder.",
            )
        });
        v.push(if has_program("ffmpeg.exe") {
            check("Screen recording", Some(true), "Ready")
        } else {
            check(
                "Screen recording",
                None,
                "Install `ffmpeg` to record the screen.",
            )
        });
    }
    let ram = memory_mib();
    v.push(check(
        "Memory",
        if ram.0 >= 7000 { Some(true) } else { None },
        format!(
            "{:.1} GB, {:.1} GB available",
            ram.0 as f64 / 1024.0,
            ram.1 as f64 / 1024.0
        ),
    ));
    if let Ok(free) = free_space(m.root()) {
        let gb = free as f64 / 1e9;
        v.push(check(
            "Disk space",
            if gb > 10.0 { Some(true) } else { None },
            format!("{gb:.0} GB free in {}", m.root().display()),
        ));
    }
    v
}

/// Total and available memory of this PC in MiB.
#[cfg(target_os = "linux")]
pub fn memory_mib() -> (u64, u64) {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| {
        text.lines()
            .find_map(|l| {
                l.strip_prefix(k)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .unwrap_or(0)
            / 1024
    };
    (get("MemTotal:"), get("MemAvailable:"))
}

/// Total and available memory of this PC in MiB.
#[cfg(windows)]
pub fn memory_mib() -> (u64, u64) {
    halcyon_vm::windows::memory_mib()
}
