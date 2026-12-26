//! Minimal GPT writer. Partitions are aligned to 1 MiB.
use crate::{bad, crc32};
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const SECTOR: u64 = 512;
const ALIGN: u64 = 1 << 20;
const LINUX_DATA: [u8; 16] = [
    0xAF, 0x3D, 0xC6, 0x0F, 0x83, 0x84, 0x72, 0x47, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4,
];

pub struct Partition {
    pub name: String,
    pub size: u64,
}

pub struct Layout {
    /// Byte offset of each partition, in input order.
    pub offsets: Vec<u64>,
    pub disk_size: u64,
}

pub fn layout(parts: &[Partition]) -> Layout {
    let mut at = ALIGN;
    let offsets = parts
        .iter()
        .map(|p| {
            let start = at;
            at += p.size.next_multiple_of(ALIGN);
            start
        })
        .collect();
    Layout {
        offsets,
        disk_size: at + ALIGN,
    }
}

/// Writes protective MBR plus both GPT copies. `seed` makes the disk's GUIDs unique.
pub fn write(dst: &mut (impl Write + Seek), parts: &[Partition], seed: u64) -> io::Result<Layout> {
    if parts.len() > 128 {
        return Err(bad("too many partitions"));
    }
    let l = layout(parts);
    let last = l.disk_size / SECTOR - 1;
    let guid = |i: u64| {
        let mut g = [0u8; 16];
        g[..8].copy_from_slice(&seed.to_le_bytes());
        g[8..].copy_from_slice(&(i + 1).to_be_bytes());
        g[7] = (g[7] & 0x0F) | 0x40;
        g[8] = 0x80;
        g
    };
    let mut entries = vec![0u8; 128 * 128];
    for (i, (p, off)) in parts.iter().zip(&l.offsets).enumerate() {
        let name: Vec<u16> = p.name.encode_utf16().collect();
        if name.len() > 36 || p.size == 0 {
            return Err(bad(format!("invalid partition {:?}", p.name)));
        }
        let e = &mut entries[i * 128..(i + 1) * 128];
        e[..16].copy_from_slice(&LINUX_DATA);
        e[16..32].copy_from_slice(&guid(i as u64 + 1));
        e[32..40].copy_from_slice(&(off / SECTOR).to_le_bytes());
        let end = off / SECTOR + p.size.div_ceil(SECTOR) - 1;
        e[40..48].copy_from_slice(&end.to_le_bytes());
        for (j, c) in name.iter().enumerate() {
            e[56 + j * 2..58 + j * 2].copy_from_slice(&c.to_le_bytes());
        }
    }
    let header = |this: u64, other: u64, table: u64| {
        let mut h = [0u8; SECTOR as usize];
        h[..8].copy_from_slice(b"EFI PART");
        h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        h[12..16].copy_from_slice(&92u32.to_le_bytes());
        h[24..32].copy_from_slice(&this.to_le_bytes());
        h[32..40].copy_from_slice(&other.to_le_bytes());
        h[40..48].copy_from_slice(&34u64.to_le_bytes());
        h[48..56].copy_from_slice(&(last - 33).to_le_bytes());
        h[56..72].copy_from_slice(&guid(0));
        h[72..80].copy_from_slice(&table.to_le_bytes());
        h[80..84].copy_from_slice(&128u32.to_le_bytes());
        h[84..88].copy_from_slice(&128u32.to_le_bytes());
        h[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
        let crc = crc32(&h[..92]);
        h[16..20].copy_from_slice(&crc.to_le_bytes());
        h
    };
    let mut mbr = [0u8; SECTOR as usize];
    mbr[446..462].copy_from_slice(&[
        0, 0, 2, 0, 0xEE, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF,
    ]);
    mbr[458..462].copy_from_slice(&u32::try_from(last).unwrap_or(u32::MAX).to_le_bytes());
    mbr[510..].copy_from_slice(&[0x55, 0xAA]);
    dst.seek(SeekFrom::Start(0))?;
    dst.write_all(&mbr)?;
    dst.write_all(&header(1, last, 2))?;
    dst.write_all(&entries)?;
    dst.seek(SeekFrom::Start((last - 32) * SECTOR))?;
    dst.write_all(&entries)?;
    dst.write_all(&header(last, 1, last - 32))?;
    Ok(l)
}

/// Byte offset and length of a partition on a disk that [`write`] made.
pub fn find(disk: &mut (impl Read + Seek), name: &str) -> io::Result<(u64, u64)> {
    let mut entries = vec![0u8; 128 * 128];
    disk.seek(SeekFrom::Start(2 * SECTOR))?;
    disk.read_exact(&mut entries)?;
    for e in entries.as_chunks::<128>().0 {
        let units = e[56..].as_chunks::<2>().0.iter();
        let found = units
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|c| *c != 0);
        if found.eq(name.encode_utf16()) {
            let [first, last] = [32, 40].map(|at| {
                e[at..at + 8]
                    .iter()
                    .rev()
                    .fold(0, |n, b| n << 8 | u64::from(*b))
            });
            if first > 0 && last >= first {
                return Ok((first * SECTOR, (last - first + 1) * SECTOR));
            }
        }
    }
    Err(bad(format!("the disk has no partition {name:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn headers_are_consistent() {
        let parts = [("a", 4096u64), ("b", (1 << 20) + 1)].map(|(n, size)| Partition {
            name: n.into(),
            size,
        });
        let mut c = Cursor::new(Vec::new());
        let l = write(&mut c, &parts, 7).unwrap();
        assert_eq!(find(&mut c, "b").unwrap(), (2 << 20, (1 << 20) + 512));
        assert!(find(&mut c, "c").is_err());
        let d = c.into_inner();
        assert_eq!(d.len() as u64, l.disk_size);
        assert_eq!(l.offsets, [1 << 20, 2 << 20]);
        for at in [512, d.len() - 512] {
            let mut h = d[at..at + 92].to_vec();
            let crc = u32::from_le_bytes(h[16..20].try_into().unwrap());
            h[16..20].fill(0);
            assert_eq!(crc32(&h), crc);
        }
    }
}
