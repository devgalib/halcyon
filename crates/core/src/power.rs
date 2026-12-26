//! Returns unused guest memory to the PC, and slows down instances in the background.
use crate::adb::Adb;
use crate::config::Config;
use crate::manager::boot_completed;
use halcyon_vm::Control;
use std::io;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Memory Android keeps at hand while the balloon is inflated.
const KEEP_MIB: u32 = 350;
/// Android settles down before its memory is trimmed.
const SETTLE: Duration = Duration::from_secs(25);
/// Switching windows briefly should not slow an instance down.
const ECO_DELAY: Duration = Duration::from_secs(10);

fn shell(cid: u32, command: &str) -> io::Result<String> {
    Ok(Adb::connect(cid, Duration::from_secs(10))?
        .shell(command)?
        .text())
}

/// Lets the guest give up memory that only holds caches. Returns how much was collected.
fn inflate(cid: u32, vm: &dyn Control) -> io::Result<u32> {
    let available = shell(cid, "grep MemAvailable /proc/meminfo")?
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0)
        / 1024;
    let take = available.saturating_sub(KEEP_MIB);
    vm.balloon(take)?;
    Ok(take)
}

/// Collects unused memory once. The guest may use it again afterwards.
pub fn trim(cid: u32, vm: &dyn Control) -> io::Result<()> {
    inflate(cid, vm)?;
    std::thread::sleep(Duration::from_secs(5));
    vm.balloon(0)
}

/// Manages one running instance. Send `true` when its window becomes active, `false` when it goes to the background.
pub fn manage(config: &Config, vm: Box<dyn Control>) -> Sender<bool> {
    let (tx, rx) = channel();
    let config = config.clone();
    std::thread::spawn(move || {
        while !boot_completed(config.cid) {
            std::thread::sleep(Duration::from_secs(1));
            if matches!(
                rx.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            ) {
                return;
            }
        }
        let (mut active, mut eco) = (true, false);
        let mut trim_due = true;
        loop {
            let wait = if trim_due {
                SETTLE
            } else if config.eco && !active && !eco {
                ECO_DELAY
            } else {
                Duration::from_secs(3600)
            };
            let result = match rx.recv_timeout(wait) {
                Ok(now_active) => {
                    active = now_active;
                    if active && eco {
                        eco = false;
                        vm.limit_cpus(None).and_then(|()| vm.balloon(0))
                    } else {
                        Ok(())
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if trim_due => {
                    trim_due = false;
                    trim(config.cid, &*vm)
                }
                Err(RecvTimeoutError::Timeout) if config.eco && !active && !eco => {
                    eco = true;
                    inflate(config.cid, &*vm)
                        .and_then(|_| vm.limit_cpus(Some((config.cpus as usize / 2).max(1))))
                }
                Err(RecvTimeoutError::Timeout) => Ok(()),
            };
            if let Err(e) = result {
                eprintln!("power saving: {e}");
            }
        }
    });
    tx
}
