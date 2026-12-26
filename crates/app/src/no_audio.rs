//! On Windows, QEMU plays the sound itself, so there is nothing to do here.
use std::sync::atomic::{AtomicBool, AtomicU64};

pub struct Audio {
    pub muted: AtomicBool,
    pub received: AtomicU64,
}
