//! Android sparse image expansion. Holes stay holes in the output file.
use crate::{bad, u16_at, u32_at};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const MAGIC: u32 = 0xED26_FF3A;

/// Expands `src` into `dst` starting at `base`; returns the expanded length.
/// `dst` must read as zeros in the target range.
pub fn expand(src: &mut impl Read, dst: &mut (impl Write + Seek), base: u64) -> io::Result<u64> {
    let mut head = [0u8; 28];
    src.read_exact(&mut head)?;
    if u32_at(&head, 0)? != MAGIC {
        return Err(bad("not an Android sparse image"));
    }
    let (file_hdr, chunk_hdr) = (u16_at(&head, 8)?, u16_at(&head, 10)?);
    let block = u64::from(u32_at(&head, 12)?);
    let (blocks, chunks) = (u64::from(u32_at(&head, 16)?), u32_at(&head, 20)?);
    if file_hdr != 28 || chunk_hdr != 12 || block == 0 || block % 4 != 0 {
        return Err(bad("unsupported sparse image header"));
    }
    let mut pos = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for _ in 0..chunks {
        let mut c = [0u8; 12];
        src.read_exact(&mut c)?;
        let len = u64::from(u32_at(&c, 4)?) * block;
        let kind = u16_at(&c, 0)?;
        if kind != 0xCAC4 && pos + len > blocks * block {
            return Err(bad("sparse image chunk exceeds the image size"));
        }
        match kind {
            0xCAC1 => {
                dst.seek(SeekFrom::Start(base + pos))?;
                if io::copy(&mut src.by_ref().take(len), dst)? != len {
                    return Err(bad("sparse image is truncated"));
                }
            }
            0xCAC2 => {
                let mut pat = [0u8; 4];
                src.read_exact(&mut pat)?;
                if pat != [0; 4] {
                    buf.as_chunks_mut::<4>().0.fill(pat);
                    dst.seek(SeekFrom::Start(base + pos))?;
                    let mut left = len;
                    while left > 0 {
                        let n = left.min(buf.len() as u64) as usize;
                        dst.write_all(&buf[..n])?;
                        left -= n as u64;
                    }
                }
            }
            0xCAC3 => {}
            0xCAC4 => {
                src.read_exact(&mut [0u8; 4])?;
                continue;
            }
            k => return Err(bad(format!("unknown sparse chunk type {k:#x}"))),
        }
        pos += len;
    }
    if pos != blocks * block {
        return Err(bad("sparse image chunks do not add up to its size"));
    }
    Ok(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn image(chunks: &[(u16, u32, &[u8])], blocks: u32) -> Vec<u8> {
        let mut v = MAGIC.to_le_bytes().to_vec();
        for x in [1u16, 0, 28, 12] {
            v.extend(x.to_le_bytes());
        }
        for x in [4u32, blocks, chunks.len() as u32, 0] {
            v.extend(x.to_le_bytes());
        }
        for (kind, n, data) in chunks {
            v.extend(kind.to_le_bytes());
            v.extend([0, 0]);
            v.extend(n.to_le_bytes());
            v.extend((12 + data.len() as u32).to_le_bytes());
            v.extend(*data);
        }
        v
    }

    #[test]
    fn expands_every_chunk_type() {
        let img = image(
            &[(0xCAC1, 1, b"abcd"), (0xCAC3, 1, b""), (0xCAC2, 1, b"wxyz")],
            3,
        );
        let mut out = Cursor::new(Vec::new());
        assert_eq!(expand(&mut &img[..], &mut out, 0).unwrap(), 12);
        assert_eq!(out.into_inner(), b"abcd\0\0\0\0wxyz");
    }

    #[test]
    fn rejects_overrun_and_truncation() {
        let img = image(&[(0xCAC1, 2, b"abcdefgh")], 1);
        assert!(expand(&mut &img[..], &mut Cursor::new(Vec::new()), 0).is_err());
        let img = image(&[(0xCAC1, 2, b"abcd")], 2);
        assert!(expand(&mut &img[..], &mut Cursor::new(Vec::new()), 0).is_err());
    }
}
