//! Guest screen transport: receives frames from the VM monitor and hands the newest one to the UI.
#[cfg(target_os = "linux")]
pub mod wayland;

#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

/// A frame living in shared memory.
#[cfg(target_os = "linux")]
pub struct ShmFrame {
    pub pool: Arc<wayland::Pool>,
    pub offset: usize,
    pub stride: usize,
}

/// A frame living in GPU memory; `fd` can be imported without copying.
#[cfg(target_os = "linux")]
pub struct DmabufFrame {
    pub fd: Arc<OwnedFd>,
    pub offset: u32,
    pub stride: u32,
    pub modifier: u64,
}

#[cfg(target_os = "linux")]
pub enum Pixels {
    Shm(ShmFrame),
    Dmabuf(DmabufFrame),
}

pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// DRM fourcc code.
    pub fourcc: u32,
    /// Increases by one with every frame the guest shows.
    pub serial: u64,
    #[cfg(target_os = "linux")]
    pub pixels: Pixels,
    /// Runs when the last user is done, which returns the buffer to the guest.
    _release: Release,
}

type Callback = Box<dyn FnOnce() + Send + Sync>;

struct Release(Option<Callback>);

impl Drop for Release {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

/// Holds only the newest frame, so a slow UI never delays the guest or builds up latency.
#[derive(Default)]
pub struct Latest(Mutex<Option<Arc<Frame>>>);

impl Latest {
    pub fn set(&self, frame: Option<Arc<Frame>>) {
        // Take the old frame out first: its release callback must not run under the lock.
        let old = std::mem::replace(
            &mut *self.0.lock().unwrap_or_else(|e| e.into_inner()),
            frame,
        );
        drop(old);
    }

    pub fn get(&self) -> Option<Arc<Frame>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
