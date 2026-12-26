//! Plays the guest's sound. The VM writes PCM into a ring file at playback speed; we follow it.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

const RATE: u32 = 48_000;
const RING: u64 = 1 << 20;
const FRAME: usize = 4;
const CHUNK: usize = 4096;
/// Marks bytes we already played. As sound it would be a full-scale click, which never occurs in practice.
const PLAYED: [u8; FRAME] = [0x00, 0x80, 0xFF, 0x7F];
/// About 170 ms; more than that is dropped so sound never lags behind the picture.
const QUEUE: usize = 8192;

/// Lock-free single producer, single consumer queue of stereo frames.
struct Queue {
    slots: Box<[AtomicU32]>,
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl Queue {
    fn new() -> Self {
        Self {
            slots: (0..QUEUE).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }
    fn push(&self, frame: [u8; FRAME]) {
        let head = self.head.load(Ordering::Relaxed);
        if head.wrapping_sub(self.tail.load(Ordering::Acquire)) < QUEUE {
            self.slots[head % QUEUE].store(u32::from_le_bytes(frame), Ordering::Relaxed);
            self.head.store(head.wrapping_add(1), Ordering::Release);
        }
    }
    fn len(&self) -> usize {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Relaxed))
    }
    fn pop(&self) -> Option<[f32; 2]> {
        let tail = self.tail.load(Ordering::Relaxed);
        if tail == self.head.load(Ordering::Acquire) {
            return None;
        }
        let b = self.slots[tail % QUEUE]
            .load(Ordering::Relaxed)
            .to_le_bytes();
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        let s = |a, b| f32::from(i16::from_le_bytes([a, b])) / 32768.0;
        Some([s(b[0], b[1]), s(b[2], b[3])])
    }
}

pub struct Audio {
    stop: Arc<AtomicBool>,
    pub muted: Arc<AtomicBool>,
    /// Frames received from the guest, for tests and the overlay.
    pub received: Arc<AtomicUsize>,
    _stream: Option<cpal::Stream>,
}

impl Audio {
    /// Starts following `dir`. The VM may create the file later.
    pub fn start(dir: PathBuf) -> Result<Self, String> {
        let queue = Arc::new(Queue::new());
        let muted = Arc::new(AtomicBool::new(false));
        let stream = open_output(queue.clone(), muted.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(AtomicUsize::new(0));
        let (s, r) = (stop.clone(), received.clone());
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || follow(&dir.join("stream-0.out"), &queue, &s, &r))
            .map_err(|e| e.to_string())?;
        if let Err(e) = &stream {
            eprintln!("sound output is unavailable: {e}");
        }
        Ok(Self {
            stop,
            muted,
            received,
            _stream: stream.ok(),
        })
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn open_output(queue: Arc<Queue>, muted: Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no sound device")?;
    let config = cpal::StreamConfig {
        channels: 2,
        sample_rate: RATE,
        buffer_size: cpal::BufferSize::Fixed(480),
    };
    let mut playing = false;
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                // A short cushion after silence prevents crackling.
                playing = if playing {
                    queue.len() > 0
                } else {
                    queue.len() > 1440
                };
                let gain = if muted.load(Ordering::Relaxed) {
                    0.0
                } else {
                    1.0
                };
                for frame in out.as_chunks_mut::<2>().0 {
                    let [l, r] = if playing {
                        queue.pop().unwrap_or_default()
                    } else {
                        [0.0; 2]
                    };
                    *frame = [l * gain, r * gain];
                }
            },
            |e| eprintln!("sound: {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn follow(path: &std::path::Path, queue: &Queue, stop: &AtomicBool, received: &AtomicUsize) {
    let file = loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        // Wait until the VM has sized the file, then claim it.
        if let Ok(f) = File::options().read(true).write(true).open(path)
            && f.metadata().is_ok_and(|m| m.len() >= RING)
        {
            break f;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut r = Ring {
        file,
        at: 0,
        buf: [0; CHUNK],
    };
    let mut idle = 0u32;
    if r.clear_all().is_err() {
        return;
    }
    while !stop.load(Ordering::Relaxed) {
        match r.read(|f| queue.push(f)) {
            Ok(0) => {
                idle = idle.saturating_add(1);
                // A new stream may begin anywhere; look for it, but rarely, to keep idle cost near zero.
                if idle % 16 == 0 {
                    let _ = r.find();
                }
                std::thread::sleep(Duration::from_millis(if idle > 200 { 12 } else { 4 }));
            }
            Ok(n) => {
                idle = 0;
                received.fetch_add(n, Ordering::Relaxed);
            }
            Err(_) => return,
        }
    }
}

struct Ring {
    file: File,
    at: u64,
    buf: [u8; CHUNK],
}

impl Ring {
    fn clear_all(&mut self) -> io::Result<()> {
        self.buf.as_chunks_mut::<FRAME>().0.fill(PLAYED);
        (0..RING)
            .step_by(CHUNK)
            .try_for_each(|o| self.file.write_all_at(&self.buf, o))
    }

    /// Takes new frames at the current position and marks them as played.
    fn read(&mut self, mut sink: impl FnMut([u8; FRAME])) -> io::Result<usize> {
        let room = CHUNK.min((RING - self.at) as usize);
        self.file.read_exact_at(&mut self.buf[..room], self.at)?;
        let frames = self.buf[..room].as_chunks_mut::<FRAME>().0;
        let n = frames
            .iter()
            .position(|f| *f == PLAYED)
            .unwrap_or(frames.len());
        for f in &mut frames[..n] {
            sink(*f);
            *f = PLAYED;
        }
        if n > 0 {
            self.file.write_all_at(&self.buf[..n * FRAME], self.at)?;
            self.at = (self.at + (n * FRAME) as u64) % RING;
        }
        Ok(n)
    }

    /// Looks for data written somewhere other than the expected position.
    fn find(&mut self) -> io::Result<()> {
        for o in (0..RING).step_by(CHUNK) {
            let mut first = [0u8; FRAME];
            self.file.read_exact_at(&mut first, o)?;
            if first != PLAYED {
                self.at = o;
                return Ok(());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_ring_across_the_wrap() {
        let path = std::env::temp_dir().join(format!("halcyon-ring-{}", std::process::id()));
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();
        file.set_len(RING).unwrap();
        let writer = file.try_clone().unwrap();
        let mut r = Ring {
            file,
            at: RING - 8,
            buf: [0; CHUNK],
        };
        r.clear_all().unwrap();
        writer.write_all_at(&[1; 8], RING - 8).unwrap();
        writer.write_all_at(&[2; 12], 0).unwrap();
        let mut got = Vec::new();
        while r.read(|f| got.push(f[0])).unwrap() > 0 {}
        assert_eq!(got, [1, 1, 2, 2, 2]);
        writer.write_all_at(&[3; 4], CHUNK as u64 * 5).unwrap();
        r.find().unwrap();
        assert_eq!(r.read(|_| ()).unwrap(), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn queue_drops_instead_of_lagging() {
        let q = Queue::new();
        (0..QUEUE + 10).for_each(|_| q.push([0, 64, 0, 192]));
        assert_eq!(q.len(), QUEUE);
        assert_eq!(q.pop(), Some([0.5, -0.5]));
    }
}
