//! Receives the screen from QEMU over its built-in VNC support, on this PC only.
//!
//! QEMU connects to us. Pixels come uncompressed, which is cheapest within one PC.
use crate::{Frame, Latest, Pixels, Release, Reused};
use std::io::{self, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

/// DRM code of 32-bit pixels stored as red, green, blue, unused.
/// We ask QEMU for blue first, but Android writes red first into a screen it declares blue-first.
pub const FOURCC_XB24: u32 = u32::from_le_bytes(*b"XB24");
const RESIZED: i32 = -223;

pub struct Server {
    pub latest: Arc<Latest>,
    pub port: u16,
}

impl Server {
    /// Waits for QEMU in the background; `notify` runs after each new frame.
    pub fn start(notify: impl Fn() + Send + 'static) -> io::Result<Self> {
        let l = TcpListener::bind(("127.0.0.1", 0))?;
        let port = l.local_addr()?.port();
        let latest = Arc::new(Latest::default());
        let out = latest.clone();
        std::thread::Builder::new()
            .name("screen".into())
            .spawn(move || {
                let result = l.accept().and_then(|(s, _)| {
                    s.set_nodelay(true)?;
                    receive(BufReader::with_capacity(1 << 20, s.try_clone()?), s, |f| {
                        out.set(Some(Arc::new(f)));
                        notify();
                    })
                });
                // The connection ends with the machine.
                if let Err(e) = result
                    && !matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset
                    )
                {
                    eprintln!("screen connection: {e}");
                }
            })?;
        Ok(Self { latest, port })
    }
}

fn bytes<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn skip(r: &mut impl Read, n: u64) -> io::Result<()> {
    io::copy(&mut r.take(n), &mut io::sink()).map(drop)
}

fn request(out: &mut TcpStream, incremental: bool, w: u16, h: u16) -> io::Result<()> {
    let mut m = [3, incremental.into(), 0, 0, 0, 0, 0, 0, 0, 0];
    m[6..8].copy_from_slice(&w.to_be_bytes());
    m[8..].copy_from_slice(&h.to_be_bytes());
    out.write_all(&m)
}

fn receive(mut r: impl Read, mut out: TcpStream, mut show: impl FnMut(Frame)) -> io::Result<()> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_owned());
    if !bytes::<12>(&mut r)?.starts_with(b"RFB 003.") {
        return Err(bad("unknown protocol"));
    }
    out.write_all(b"RFB 003.008\n")?;
    let [count] = bytes(&mut r)?;
    let mut kinds = vec![0; count.into()];
    r.read_exact(&mut kinds)?;
    if !kinds.contains(&1) {
        return Err(bad("QEMU asks for a password"));
    }
    out.write_all(&[1])?;
    if bytes(&mut r)? != [0u8; 4] {
        return Err(bad("connection refused"));
    }
    out.write_all(&[1])?;
    let head: [u8; 24] = bytes(&mut r)?;
    let be16 = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]);
    let be32 = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let (mut w, mut h) = (be16(&head), be16(&head[2..]));
    skip(&mut r, be32(&head[20..]).into())?;
    // 32 bits per pixel, little endian, blue first.
    out.write_all(&[
        0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0,
    ])?;
    let mut encodings = vec![2, 0, 0, 2];
    encodings.extend(0i32.to_be_bytes());
    encodings.extend(RESIZED.to_be_bytes());
    out.write_all(&encodings)?;
    request(&mut out, false, w, h)?;

    let mut screen = vec![0u8; usize::from(w) * usize::from(h) * 4];
    // Buffers the window is done with come back here instead of being allocated again.
    let (give, spare) = std::sync::mpsc::channel::<Vec<u8>>();
    let mut serial = 0;
    loop {
        match bytes::<1>(&mut r)? {
            [0] => {}
            // Bell.
            [2] => continue,
            // Clipboard text.
            [3] => {
                let b: [u8; 7] = bytes(&mut r)?;
                skip(&mut r, be32(&b[3..]).into())?;
                continue;
            }
            _ => return Err(bad("unknown message")),
        }
        let b: [u8; 3] = bytes(&mut r)?;
        let (mut changed, mut resized) = (false, false);
        for _ in 0..be16(&b[1..]) {
            let b: [u8; 12] = bytes(&mut r)?;
            let [x, y, rw, rh] = [0, 2, 4, 6].map(|i| usize::from(be16(&b[i..])));
            match be32(&b[8..]) as i32 {
                0 => {
                    let stride = usize::from(w) * 4;
                    if x + rw > w.into() || y + rh > h.into() {
                        return Err(bad("picture outside the screen"));
                    }
                    for line in screen.chunks_exact_mut(stride).skip(y).take(rh) {
                        r.read_exact(&mut line[x * 4..(x + rw) * 4])?;
                    }
                    changed = true;
                }
                RESIZED => {
                    (w, h) = (rw as u16, rh as u16);
                    screen = vec![0; rw * rh * 4];
                    resized = true;
                }
                _ => return Err(bad("unknown picture format")),
            }
        }
        request(&mut out, !resized, w, h)?;
        if changed {
            serial += 1;
            let mut copy = spare.try_recv().unwrap_or_default();
            copy.clear();
            copy.extend_from_slice(&screen);
            show(Frame {
                width: w.into(),
                height: h.into(),
                fourcc: FOURCC_XB24,
                serial,
                pixels: Pixels::Memory(Reused(copy, give.clone())),
                _release: Release(None),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_a_picture_and_follows_a_resize() {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = l.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let s = TcpStream::connect(addr).unwrap();
            let mut frames = Vec::new();
            let _ = receive(s.try_clone().unwrap(), s, |f| {
                frames.push((f.width, f.height, f.bytes().unwrap().0.to_vec()));
            });
            frames
        });
        let (mut s, _) = l.accept().unwrap();
        s.write_all(b"RFB 003.008\n").unwrap();
        bytes::<12>(&mut s).unwrap();
        s.write_all(&[1, 1]).unwrap();
        bytes::<1>(&mut s).unwrap();
        s.write_all(&[0; 4]).unwrap();
        bytes::<1>(&mut s).unwrap();
        let mut init = vec![0, 2, 0, 1];
        init.extend([0; 16]);
        init.extend([0, 0, 0, 1, b'x']);
        s.write_all(&init).unwrap();
        bytes::<{ 20 + 12 + 10 }>(&mut s).unwrap();
        let mut update = vec![0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0];
        update.extend([1, 2, 3, 4]);
        s.write_all(&update).unwrap();
        bytes::<10>(&mut s).unwrap();
        let mut resize = vec![0, 0, 0, 2, 0, 0, 0, 0, 0, 1, 0, 1];
        resize.extend(RESIZED.to_be_bytes());
        resize.extend([0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 9, 9, 9, 9]);
        s.write_all(&resize).unwrap();
        assert_eq!(bytes::<10>(&mut s).unwrap()[1], 0);
        drop(s);
        let frames = client.join().unwrap();
        assert_eq!(frames[0], (2, 1, vec![0, 0, 0, 0, 1, 2, 3, 4]));
        assert_eq!(frames[1], (1, 1, vec![9; 4]));
    }
}
