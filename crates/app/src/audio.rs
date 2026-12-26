//! Plays the guest's sound. The VM writes PCM into a large sparse file at playback speed; we follow it.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use halcyon_vm::crosvm::{SOUND_BYTES, SOUND_FILE};
use rustix::fs::{FallocateFlags, SeekFrom, fallocate, seek};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

const RATE: u32 = 48_000;
/// How much is marked as "nothing here yet" in front of the VM: over a second of sound.
const AHEAD: u64 = 64 * CHUNK as u64;
/// Played sound is freed in pieces of this size.
const FREE: u64 = 16 * CHUNK as u64;
const FRAME: usize = 4;
const CHUNK: usize = 4096;
/// Marks a place where the VM has not written yet. As sound it would be a full-scale click, which never occurs in practice.
const EMPTY: [u8; FRAME] = [0x00, 0x80, 0xFF, 0x7F];
/// About 170 ms; more than that is dropped so sound never lags behind the picture.
const QUEUE: usize = 8192;

/// Sound collected before playing after silence. The VM delivers 21 ms at a time.
const CUSHION: usize = 2880;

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
            .spawn(move || follow(&dir.join(SOUND_FILE), &queue, &s, &r))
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
                    queue.len() > CUSHION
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
            && f.metadata().is_ok_and(|m| m.len() >= SOUND_BYTES)
        {
            break f;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let Ok(mut r) = Follower::new(file) else {
        return;
    };
    let mut idle = 0u32;
    while !stop.load(Ordering::Relaxed) {
        match r.read(|f| queue.push(f)) {
            Ok(0) => {
                idle = idle.saturating_add(1);
                if idle % 64 == 0 && r.catch_up().is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(if idle > 200 { 12 } else { 4 }));
            }
            Ok(n) => {
                idle = 0;
                received.fetch_add(n, Ordering::Relaxed);
            }
            Err(e) => {
                eprintln!("sound stopped: {e}");
                return;
            }
        }
    }
}

struct Follower {
    file: File,
    /// Next byte to play.
    at: u64,
    /// Everything before this is freed.
    freed: u64,
    /// Up to here, places without sound hold `EMPTY`.
    marked: u64,
    buf: [u8; CHUNK],
}

impl Follower {
    fn new(file: File) -> io::Result<Self> {
        let mut f = Self {
            file,
            at: 0,
            freed: 0,
            marked: 0,
            buf: [0; CHUNK],
        };
        f.mark()?;
        Ok(f)
    }

    fn mark(&mut self) -> io::Result<()> {
        self.buf.as_chunks_mut::<FRAME>().0.fill(EMPTY);
        while self.marked < (self.at + AHEAD).min(SOUND_BYTES) {
            self.file.write_all_at(&self.buf, self.marked)?;
            self.marked += CHUNK as u64;
        }
        Ok(())
    }

    /// Passes on new sound. Returns the number of frames.
    fn read(&mut self, mut sink: impl FnMut([u8; FRAME])) -> io::Result<usize> {
        let room = CHUNK.min((self.marked - self.at) as usize);
        self.file.read_exact_at(&mut self.buf[..room], self.at)?;
        let mut n = 0;
        for f in self.buf[..room].as_chunks::<FRAME>().0 {
            if *f == EMPTY {
                break;
            }
            sink(*f);
            n += 1;
        }
        self.at += (n * FRAME) as u64;
        if self.marked - self.at < AHEAD / 2 {
            self.catch_up()?;
            self.mark()?;
        }
        if self.at - self.freed >= FREE {
            let holes = FallocateFlags::PUNCH_HOLE | FallocateFlags::KEEP_SIZE;
            let end = self.at - self.at % CHUNK as u64;
            // Without this the file only grows, on file systems that cannot do it.
            let _ = fallocate(&self.file, holes, self.freed, end - self.freed);
            self.freed = end;
        }
        Ok(n)
    }

    /// If the VM got past our marks, for example while this PC was very busy, continue after it.
    fn catch_up(&mut self) -> io::Result<()> {
        let Ok(start) = seek(&self.file, SeekFrom::Data(self.marked)) else {
            return Ok(());
        };
        // The very last byte only gives the file its size.
        if start < SOUND_BYTES - CHUNK as u64 {
            self.at = seek(&self.file, SeekFrom::Hole(start))?;
            self.marked = self.at;
            self.mark()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_frees_and_recovers() {
        let path = std::env::temp_dir().join(format!("halcyon-sound-{}", std::process::id()));
        let file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(SOUND_BYTES + 1).unwrap();
        let vm = file.try_clone().unwrap();
        let mut r = Follower::new(file).unwrap();
        let mut got = 0;
        let mut all = |r: &mut Follower| {
            got = 0;
            while r.read(|f| got += usize::from(f == [7; 4])).unwrap() > 0 {}
            got
        };
        assert_eq!(all(&mut r), 0);
        // Pieces of an odd size, for much longer than the marked area.
        let mut at = 0;
        for _ in 0..1000 {
            vm.write_all_at(&[7; 1200], at).unwrap();
            at += 1200;
            assert_eq!(all(&mut r), 300);
        }
        assert!(r.freed > 1_000_000);
        // The VM ran far ahead while we slept: some sound is lost, but the next is heard.
        vm.write_all_at(&vec![7; 1 << 20], at).unwrap();
        at += 1 << 20;
        all(&mut r);
        r.catch_up().unwrap();
        at = at.next_multiple_of(CHUNK as u64);
        vm.write_all_at(&[7; 4000], at).unwrap();
        assert_eq!(all(&mut r), 1000);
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
