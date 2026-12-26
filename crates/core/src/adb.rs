//! Small adb client that talks straight to adbd inside the guest, without the adb program.
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const CNXN: u32 = u32::from_le_bytes(*b"CNXN");
const AUTH: u32 = u32::from_le_bytes(*b"AUTH");
const STLS: u32 = u32::from_le_bytes(*b"STLS");
const OPEN: u32 = u32::from_le_bytes(*b"OPEN");
const OKAY: u32 = u32::from_le_bytes(*b"OKAY");
const WRTE: u32 = u32::from_le_bytes(*b"WRTE");
const CLSE: u32 = u32::from_le_bytes(*b"CLSE");
const VERSION: u32 = 0x0100_0001;
const MAX_DATA: u32 = 256 * 1024;
#[cfg(target_os = "linux")]
const ADB_PORT: u32 = 5555;
const LOCAL_ID: u32 = 1;

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// One connection carrying one service. Open another for parallel work.
pub struct Adb {
    io: Box<dyn Stream>,
    max_data: usize,
}

pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: u8,
}

impl Output {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_owned()
    }
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

impl Adb {
    /// Connects to a running instance; `cid` is its number in the settings.
    pub fn connect(cid: u32, timeout: Duration) -> io::Result<Self> {
        // A frozen Android should be noticed soon, whatever the command.
        let first = timeout.min(Duration::from_secs(10));
        #[cfg(target_os = "linux")]
        if !halcyon_vm::uses_qemu() {
            let s = vsock::VsockStream::connect_with_cid_port(cid, ADB_PORT)?;
            let limit = |t| {
                s.set_read_timeout(Some(t))
                    .and(s.set_write_timeout(Some(t)))
            };
            limit(first)?;
            let adb = Self::handshake(Box::new(s.try_clone()?))?;
            limit(timeout)?;
            return Ok(adb);
        }
        let s = std::net::TcpStream::connect(("127.0.0.1", halcyon_vm::adb_port(cid)))?;
        s.set_nodelay(true)?;
        let limit = |t| {
            s.set_read_timeout(Some(t))
                .and(s.set_write_timeout(Some(t)))
        };
        limit(first)?;
        let adb = Self::handshake(Box::new(s.try_clone()?))?;
        limit(timeout)?;
        Ok(adb)
    }

    pub fn handshake(io: Box<dyn Stream>) -> io::Result<Self> {
        let mut a = Self { io, max_data: 4096 };
        a.send(CNXN, VERSION, MAX_DATA, b"host::features=shell_v2,cmd")?;
        loop {
            let (cmd, _, max, _) = a.recv()?;
            match cmd {
                CNXN => {
                    a.max_data = max.min(MAX_DATA) as usize;
                    return Ok(a);
                }
                AUTH | STLS => {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "this Android image does not let Halcyon connect",
                    ));
                }
                _ => {}
            }
        }
    }

    fn send(&mut self, cmd: u32, arg0: u32, arg1: u32, data: &[u8]) -> io::Result<()> {
        let sum = data.iter().fold(0u32, |a, b| a.wrapping_add(u32::from(*b)));
        let mut msg = Vec::with_capacity(24 + data.len());
        for v in [cmd, arg0, arg1, data.len() as u32, sum, !cmd] {
            msg.extend(v.to_le_bytes());
        }
        msg.extend(data);
        self.io.write_all(&msg)
    }

    fn recv(&mut self) -> io::Result<(u32, u32, u32, Vec<u8>)> {
        let mut h = [0u8; 24];
        self.io.read_exact(&mut h).map_err(|e| match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                io::Error::new(io::ErrorKind::TimedOut, "Android did not answer in time")
            }
            _ => e,
        })?;
        let f = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        let (cmd, len) = (f(0), f(12));
        if f(20) != !cmd || len > MAX_DATA {
            return Err(bad("damaged adb message"));
        }
        let mut data = vec![0; len as usize];
        self.io.read_exact(&mut data)?;
        Ok((cmd, f(4), f(8), data))
    }

    pub fn open(mut self, service: &str) -> io::Result<Channel> {
        self.send(OPEN, LOCAL_ID, 0, format!("{service}\0").as_bytes())?;
        loop {
            let (cmd, remote, local, _) = self.recv()?;
            match cmd {
                OKAY if local == LOCAL_ID => {
                    return Ok(Channel {
                        adb: self,
                        remote,
                        inbox: Vec::new(),
                        pos: 0,
                        closed: false,
                    });
                }
                CLSE => return Err(io::Error::other(format!("Android refused `{service}`"))),
                _ => {}
            }
        }
    }

    /// Runs a shell command and collects its output.
    pub fn shell(self, command: &str) -> io::Result<Output> {
        let mut c = self.open(&format!("shell,v2,raw:{command}"))?;
        let mut out = Output {
            stdout: Vec::new(),
            stderr: Vec::new(),
            code: 255,
        };
        let mut head = [0u8; 5];
        loop {
            match c.read_exact(&mut head) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(out),
                Err(e) => return Err(e),
            }
            let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
            if len > MAX_DATA as usize {
                return Err(bad("damaged shell output"));
            }
            let mut data = vec![0; len];
            c.read_exact(&mut data)?;
            match head[0] {
                1 => out.stdout.extend(data),
                2 => out.stderr.extend(data),
                3 => {
                    out.code = data.first().copied().unwrap_or(255);
                    return Ok(out);
                }
                _ => {}
            }
        }
    }

    /// Runs a command and returns its raw output, for example a screenshot.
    pub fn exec(self, command: &str) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.open(&format!("exec:{command}"))?
            .read_to_end(&mut out)?;
        Ok(out)
    }

    /// Installs an APK. It is copied first: Android 14 can hang forever when a large one is streamed.
    pub fn install(cid: u32, timeout: Duration, apk: &Path) -> io::Result<()> {
        let mut magic = [0u8; 4];
        let read = std::fs::File::open(apk)?.read_exact(&mut magic);
        if read.is_err() || &magic != b"PK\x03\x04" {
            return Err(bad("this file is not an APK"));
        }
        // Several installations may run at once.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let copy = format!(
            "/data/local/tmp/halcyon-{}-{}.apk",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let sent = Self::connect(cid, timeout)?.push(apk, &copy);
        let out = Self::connect(cid, timeout)?.shell(&if sent.is_ok() {
            format!("pm install -r {copy} 2>&1; rm -f {copy}")
        } else {
            format!("rm -f {copy}")
        })?;
        sent?;
        if out.text().contains("Success") {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "Android rejected the app: {}",
                out.text()
            )))
        }
    }

    /// Copies a file into the guest.
    pub fn push(self, local: &Path, remote: &str) -> io::Result<()> {
        let mut file = std::fs::File::open(local)?;
        let mut c = self.open("sync:")?;
        let target = format!("{remote},{}", 0o100_644);
        c.write_all(&sync_packet(b"SEND", target.as_bytes()))?;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            c.write_all(&sync_packet(b"DATA", &buf[..n]))?;
        }
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as u32);
        let mut done = b"DONE".to_vec();
        done.extend(time.to_le_bytes());
        c.write_all(&done)?;
        let (id, len) = sync_header(&mut c)?;
        match &id {
            b"OKAY" => Ok(()),
            _ => Err(sync_error(&mut c, len)),
        }
    }

    /// Copies a file out of the guest.
    pub fn pull(self, remote: &str, local: &Path) -> io::Result<()> {
        let mut c = self.open("sync:")?;
        c.write_all(&sync_packet(b"RECV", remote.as_bytes()))?;
        let mut file = None;
        loop {
            let (id, len) = sync_header(&mut c)?;
            match &id {
                b"DATA" if len <= 64 * 1024 => {
                    let mut data = vec![0; len];
                    c.read_exact(&mut data)?;
                    // Created only once data arrives, so a failed copy never leaves an empty file.
                    let f = match &mut file {
                        Some(f) => f,
                        None => file.insert(std::fs::File::create_new(local)?),
                    };
                    f.write_all(&data)?;
                }
                b"DONE" => {
                    if file.is_none() {
                        std::fs::File::create_new(local)?;
                    }
                    return Ok(());
                }
                _ => return Err(sync_error(&mut c, len)),
            }
        }
    }
}

fn sync_packet(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut p = id.to_vec();
    p.extend((data.len() as u32).to_le_bytes());
    p.extend(data);
    p
}

fn sync_header(c: &mut Channel) -> io::Result<([u8; 4], usize)> {
    let mut h = [0u8; 8];
    c.read_exact(&mut h)?;
    Ok((
        [h[0], h[1], h[2], h[3]],
        u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize,
    ))
}

fn sync_error(c: &mut Channel, len: usize) -> io::Error {
    let mut text = vec![0; len.min(4096)];
    let _ = c.read_exact(&mut text);
    io::Error::other(format!(
        "Android could not copy the file: {}",
        String::from_utf8_lossy(&text)
    ))
}

/// Byte stream to one Android service.
pub struct Channel {
    adb: Adb,
    remote: u32,
    inbox: Vec<u8>,
    pos: usize,
    closed: bool,
}

impl Channel {
    /// Handles one message; returns whether it acknowledged our last write.
    fn pump(&mut self) -> io::Result<bool> {
        let (cmd, _, local, data) = self.adb.recv()?;
        if local != LOCAL_ID {
            return Ok(false);
        }
        match cmd {
            OKAY => return Ok(true),
            WRTE => {
                self.adb.send(OKAY, LOCAL_ID, self.remote, &[])?;
                if self.pos == self.inbox.len() {
                    self.inbox = data;
                    self.pos = 0;
                } else {
                    self.inbox.extend(data);
                }
            }
            CLSE => self.closed = true,
            _ => {}
        }
        Ok(false)
    }
}

impl Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.inbox.len() && !self.closed {
            self.pump()?;
        }
        let n = buf.len().min(self.inbox.len() - self.pos);
        buf[..n].copy_from_slice(&self.inbox[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Write for Channel {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(self.adb.max_data);
        self.adb.send(WRTE, LOCAL_ID, self.remote, &buf[..n])?;
        while !self.pump()? {
            if self.closed {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Quotes one argument for Android's shell.
pub fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    /// Minimal adbd that accepts one shell command.
    fn fake_guest(io: UnixStream) {
        let mut g = Adb {
            io: Box::new(io),
            max_data: 4096,
        };
        assert_eq!(g.recv().unwrap().0, CNXN);
        g.send(CNXN, VERSION, 4096, b"device::").unwrap();
        let (cmd, id, _, service) = g.recv().unwrap();
        assert_eq!((cmd, &service[..]), (OPEN, &b"shell,v2,raw:id\0"[..]));
        g.send(OKAY, 9, id, &[]).unwrap();
        // One packet split over two messages.
        g.send(WRTE, 9, id, &[1, 5, 0, 0, 0, b'h', b'e']).unwrap();
        assert_eq!(g.recv().unwrap().0, OKAY);
        g.send(WRTE, 9, id, &[b'l', b'l', b'o', 3, 1, 0, 0, 0, 7])
            .unwrap();
        assert_eq!(g.recv().unwrap().0, OKAY);
        // The client may already have hung up after the exit code.
        let _ = g.send(CLSE, 9, id, &[]);
    }

    #[test]
    fn shell_reassembles_split_packets() {
        let (a, b) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(|| fake_guest(b));
        let out = Adb::handshake(Box::new(a)).unwrap().shell("id").unwrap();
        assert_eq!((out.text().as_str(), out.code), ("hello", 7));
        t.join().unwrap();
    }

    #[test]
    fn a_locked_image_is_recognized() {
        let (a, b) = UnixStream::pair().unwrap();
        let mut g = Adb {
            io: Box::new(b),
            max_data: 4096,
        };
        g.send(AUTH, 1, 0, &[0; 20]).unwrap();
        let e = Adb::handshake(Box::new(a)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("a'b; rm"), r"'a'\''b; rm'");
    }
}
