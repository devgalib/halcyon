//! Disk files whose unused parts take no space.
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

/// Sets the size of an empty file without using disk space for it.
pub fn set_len(f: &File, len: u64) -> io::Result<()> {
    // Linux does this by itself; Windows has to be asked, or it would reserve everything.
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
        let mut returned = 0;
        // SAFETY: valid handle, no input or output buffers. Other file systems than NTFS may refuse.
        unsafe {
            DeviceIoControl(
                f.as_raw_handle(),
                FSCTL_SET_SPARSE,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            );
        }
    }
    f.set_len(len)
}

/// Copies a file into an empty one of the same size, leaving out blocks of zeros.
pub fn copy(from: &mut File, to: &mut File) -> io::Result<()> {
    write_at(from, to, 0)
}

/// Copies the bytes from `start` to `end` to the same place, leaving out blocks of zeros.
pub fn copy_range(from: &mut File, to: &mut File, start: u64, end: u64) -> io::Result<()> {
    from.seek(SeekFrom::Start(start))?;
    write_at(&mut from.take(end.saturating_sub(start)), to, start)
}

/// Writes everything from `from` to an unused part of `to`, leaving out blocks of zeros.
pub fn write_at(from: &mut impl Read, to: &mut File, mut at: u64) -> io::Result<()> {
    let mut block = vec![0; 1 << 20];
    loop {
        let n = from.read(&mut block)?;
        if n == 0 {
            return Ok(());
        }
        if block[..n].iter().any(|b| *b != 0) {
            to.seek(SeekFrom::Start(at))?;
            to.write_all(&block[..n])?;
        }
        at += n as u64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_exact() {
        let dir = std::env::temp_dir();
        let (a, b) = ["a", "b"]
            .map(|n| dir.join(format!("halcyon-holes-{n}-{}", std::process::id())))
            .into();
        let mut data = vec![0u8; 3 << 20];
        data[5] = 1;
        data[(2 << 20) + 7] = 2;
        std::fs::write(&a, &data).unwrap();
        let (mut from, mut to) = (File::open(&a).unwrap(), File::create(&b).unwrap());
        set_len(&to, data.len() as u64).unwrap();
        copy(&mut from, &mut to).unwrap();
        assert!(std::fs::read(&b).unwrap() == data);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }
}
