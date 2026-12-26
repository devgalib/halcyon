//! Control connections between our own windows and commands on this PC.
//!
//! Unix sockets where they exist. Windows uses a local TCP port; its number and a secret are in a
//! file that only the user can read.
use std::io;
use std::path::Path;

#[cfg(unix)]
mod imp {
    use super::*;
    pub use std::os::unix::net::{UnixListener as Listener, UnixStream as Stream};

    pub fn listen(path: &Path) -> io::Result<Listener> {
        crate::ipc::remove_leftover(path)?;
        Listener::bind(path)
    }
    pub fn accept(l: &Listener) -> io::Result<Stream> {
        l.accept().map(|(s, _)| s)
    }
    pub fn connect(path: &Path) -> io::Result<Stream> {
        Stream::connect(path)
    }
}

#[cfg(any(not(unix), test))]
#[cfg_attr(unix, allow(dead_code))]
mod tcp {
    use super::*;
    use std::hash::{BuildHasher, Hasher};
    use std::io::{Read, Write};
    pub use std::net::TcpStream as Stream;
    use std::time::Duration;

    pub struct Listener(std::net::TcpListener, String);

    /// 128 bits from the system's random source, through the standard library's hash seeds.
    fn secret() -> String {
        let part = || std::hash::RandomState::new().build_hasher().finish();
        format!("{:016x}{:016x}", part(), part())
    }

    pub fn listen(path: &Path) -> io::Result<Listener> {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let secret = secret();
        std::fs::write(path, format!("{} {secret}", l.local_addr()?.port()))?;
        Ok(Listener(l, secret))
    }

    pub fn accept(l: &Listener) -> io::Result<Stream> {
        loop {
            let (mut s, _) = l.0.accept()?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            let mut got = [0; 32];
            if s.read_exact(&mut got).is_ok() && got == l.1.as_bytes() {
                return Ok(s);
            }
        }
    }

    pub fn connect(path: &Path) -> io::Result<Stream> {
        let text = std::fs::read_to_string(path)?;
        let (port, secret) = text
            .split_once(' ')
            .and_then(|(p, s)| Some((p.parse::<u16>().ok()?, s)))
            .ok_or_else(|| io::Error::other("damaged connection file"))?;
        let mut s = Stream::connect(("127.0.0.1", port))?;
        s.write_all(secret.as_bytes())?;
        Ok(s)
    }

    #[cfg(test)]
    #[test]
    fn needs_the_secret() {
        let path = std::env::temp_dir().join(format!("halcyon-ipc-{}", std::process::id()));
        let l = listen(&path).unwrap();
        let port = l.0.local_addr().unwrap().port();
        let mut stranger = Stream::connect(("127.0.0.1", port)).unwrap();
        stranger.write_all(&[b'0'; 32]).unwrap();
        let mut friend = connect(&path).unwrap();
        friend.write_all(b"hi").unwrap();
        let mut got = [0; 2];
        accept(&l).unwrap().read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hi");
        std::fs::remove_file(path).unwrap();
    }
}

#[cfg(unix)]
pub use imp::*;
#[cfg(not(unix))]
pub use tcp::*;

/// Removes a leftover socket, and only a socket.
#[cfg(unix)]
fn remove_leftover(path: &Path) -> io::Result<()> {
    halcyon_vm::remove_socket(path)
}
