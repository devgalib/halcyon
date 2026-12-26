//! Runs Android's key storage on the host for Android versions that do not bring their own.
//!
//! The official `secure_env` program does the work. Its files hold the keys for the instance's encrypted
//! data, so they stay in the instance folder and must be copied with it.
use crate::crosvm::{ensure_fifo, open_fifo};
use crate::remove_socket;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Guest consoles for key master, gatekeeper, OEM lock and KeyMint.
pub const CONSOLES: [(u32, &str); 4] = [
    (3, "keymaster"),
    (4, "gatekeeper"),
    (10, "oemlock"),
    (11, "keymint"),
];

/// Folder with the keys, inside the instance folder.
pub const FOLDER: &str = "secure";

pub fn pipe(dir: &Path, hvc: u32, end: &str) -> PathBuf {
    dir.join(format!("hvc{hvc}.{end}"))
}

/// Starts the helper. Call this before starting the VM: crosvm waits until every pipe has a reader.
pub fn start(tools: &Path, instance: &Path, run_dir: &Path, name: &str) -> io::Result<Child> {
    let dir = instance.join(FOLDER);
    std::fs::create_dir_all(dir.join("instances/cvd-1/logs"))?;
    let config = dir.join("config.json");
    let quoted = |p: &Path| {
        p.display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    std::fs::write(
        &config,
        format!(
            "{{\"root_dir\":\"{0}\",\"instances\":{{\"1\":{{\"instance_dir\":\"{0}/instances/cvd-1\"}}}}}}",
            quoted(&dir)
        ),
    )?;

    let mut open: Vec<(String, OwnedFd)> = Vec::new();
    for (hvc, flag) in CONSOLES {
        for (end, side) in [("out", "in"), ("in", "out")] {
            let path = pipe(instance, hvc, end);
            ensure_fifo(&path)?;
            open.push((format!("{flag}_fd_{side}"), open_fifo(&path)?.into()));
        }
    }
    // Nothing uses these channels, but the program stops without them.
    for flag in ["kernel_events_fd", "weaver_fd_in", "weaver_fd_out"] {
        let path = dir.join(flag);
        ensure_fifo(&path)?;
        open.push((flag.into(), open_fifo(&path)?.into()));
    }
    let confirm = run_dir.join(format!("{name}-confirm.sock"));
    remove_socket(&confirm)?;
    open.push((
        "confui_server_fd".into(),
        UnixListener::bind(&confirm)?.into(),
    ));
    let (snapshot, other) = std::os::unix::net::UnixStream::pair()?;
    open.push(("snapshot_control_fd".into(), snapshot.into()));

    let log = File::create(instance.join("secure.log"))?;
    let mut cmd = Command::new(tools.join("bin/secure_env"));
    cmd.env("LD_LIBRARY_PATH", tools.join("lib64"))
        .env("CUTTLEFISH_CONFIG_FILE", &config)
        .env("CUTTLEFISH_INSTANCE", "1")
        .current_dir(&dir)
        .args(["-tpm_impl=in_memory", "-keymint_impl=software"])
        .args(["-gatekeeper_impl=software", "-oemlock_impl=software"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    for (flag, fd) in &open {
        rustix::io::fcntl_setfd(fd, rustix::io::FdFlags::empty())?;
        cmd.arg(format!("-{flag}={}", fd.as_raw_fd()));
    }
    let child = cmd.spawn().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("could not start Android's key storage: {e}"),
        )
    })?;
    // Keep one end of the snapshot channel open for the life of this process.
    std::mem::forget(other);
    Ok(child)
}
