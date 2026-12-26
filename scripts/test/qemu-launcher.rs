//! Test helper: a Windows program that starts scripts/test/qemu-for-wine.sh under Wine and runs as
//! long as QEMU does. Needs QEMU_SCRIPT and QEMU_DONE (Linux paths; the second is a marker file).
use std::{env::var, path::PathBuf, process::Command, thread::sleep, time::Duration};

fn main() {
    let script = var("QEMU_SCRIPT").expect("QEMU_SCRIPT is not set");
    let done = PathBuf::from(format!("Z:{}", var("QEMU_DONE").expect("QEMU_DONE is not set")));
    assert!(!done.exists(), "remove the marker file first");
    Command::new("start.exe")
        .args(["/unix", &script])
        .args(std::env::args().skip(1))
        .spawn()
        .expect("start.exe");
    while !done.exists() {
        sleep(Duration::from_millis(100));
    }
}
