//! Puts another system image into the `super` partition, which holds Android's own partitions.
use crate::{bad, gpt, holes, u32_at};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

const MAGIC: u32 = 0x414C_5030;
const GEOMETRY: u64 = 4096;
const TABLES: u64 = GEOMETRY + 2 * 4096;
const SECTOR: u64 = 512;
const ALIGN: u64 = 2048;
/// A generic system image brings its own versions of these.
const REPLACED: [&str; 3] = ["system_a", "system_ext_a", "product_a"];
/// Turns off the check that only accepts the original system image.
const VBMETA_FLAGS: u64 = 120;
const NO_VERIFICATION: u32 = 3;
/// Bytes copied between two progress reports.
const STEP: u64 = 32 << 20;

fn u64_at(b: &[u8], off: usize) -> io::Result<u64> {
    Ok(u64::from(u32_at(b, off)?) | u64::from(u32_at(b, off + 4)?) << 32)
}

/// Entries of one metadata table.
fn table(m: &[u8], header: usize, n: usize) -> io::Result<Vec<&[u8]>> {
    let at = 80 + 12 * n;
    let (off, count, size) = (u32_at(m, at)?, u32_at(m, at + 4)?, u32_at(m, at + 8)?);
    if size < 24 || count > 1024 {
        return Err(bad("unsupported partition table inside the Android disk"));
    }
    let start = header + off as usize;
    m.get(start..start + count as usize * size as usize)
        .map(|t| t.chunks_exact(size as usize).collect())
        .ok_or_else(|| bad("damaged partition table inside the Android disk"))
}

/// New metadata, byte ranges of `super` that are no longer used, and the place of the new system.
struct Plan {
    metadata: Vec<u8>,
    unused: Vec<(u64, u64)>,
    system: u64,
}

fn plan(m: &[u8], size: u64) -> io::Result<Plan> {
    let header = u32_at(m, 8)? as usize;
    if u32_at(m, 0)? != MAGIC || !(128..=4096).contains(&header) {
        return Err(bad("unsupported partition table inside the Android disk"));
    }
    let [parts, extents, groups, devices] = [0, 1, 2, 3].map(|n| table(m, header, n));
    let (parts, extents, groups, devices) = (parts?, extents?, groups?, devices?);
    let mut unused = Vec::new();
    let mut end = 0;
    let mut group = None;
    let mut list = Vec::new();
    for p in parts {
        let name = p[..36].split(|b| *b == 0).next().unwrap_or_default();
        let (first, count) = (u32_at(p, 40)? as usize, u32_at(p, 44)? as usize);
        let own = extents
            .get(first..first + count)
            .ok_or_else(|| bad("damaged partition table inside the Android disk"))?;
        let replaced = REPLACED.iter().any(|r| r.as_bytes() == name);
        if name == b"system_a" {
            group = Some(u32_at(p, 48)? as usize);
        }
        for e in own {
            if u32_at(e, 8)? != 0 {
                continue;
            }
            let (start, len) = (u64_at(e, 12)?, u64_at(e, 0)?);
            if replaced {
                unused.push((start * SECTOR, (start + len) * SECTOR));
            } else {
                end = end.max(start + len);
            }
        }
        let own = if replaced { Vec::new() } else { own.to_vec() };
        list.push((p, name == b"system_a", own));
    }
    let group = group
        .and_then(|g| groups.get(g))
        .ok_or_else(|| bad("this Android version has no replaceable system"))?;
    let device = devices.first().ok_or_else(|| bad("no space table"))?;
    let start = end.max(u64_at(device, 0)?).next_multiple_of(ALIGN);
    // The end of `super` holds copies of the tables.
    let limit = u64_at(device, 16)? / SECTOR - ALIGN;
    let sectors = size.div_ceil(4096) * 8;
    let most = u64_at(group, 40)?;
    if start + sectors > limit || (most != 0 && sectors * SECTOR > most) {
        return Err(bad(format!(
            "this system image is too large ({:.1} GB)",
            size as f64 / 1e9
        )));
    }

    let (mut new_parts, mut new_extents, mut count) = (Vec::new(), Vec::new(), 0u32);
    for (p, is_system, own) in list {
        let n = if is_system { 1 } else { own.len() as u32 };
        new_parts.extend(&p[..40]);
        new_parts.extend(count.to_le_bytes());
        new_parts.extend(n.to_le_bytes());
        new_parts.extend(&p[48..]);
        if is_system {
            new_extents.extend(sectors.to_le_bytes());
            new_extents.extend(0u32.to_le_bytes());
            new_extents.extend(start.to_le_bytes());
            new_extents.extend(0u32.to_le_bytes());
        }
        own.iter().for_each(|e| new_extents.extend(&e[..24]));
        count += n;
    }
    let mut head = m[..header].to_vec();
    let mut tables = Vec::new();
    let mut add = |n: usize, data: &[u8], size: usize| {
        let at = 80 + 12 * n;
        head[at..at + 4].copy_from_slice(&(tables.len() as u32).to_le_bytes());
        head[at + 4..at + 8].copy_from_slice(&((data.len() / size) as u32).to_le_bytes());
        head[at + 8..at + 12].copy_from_slice(&(size as u32).to_le_bytes());
        tables.extend(data);
    };
    add(0, &new_parts, u32_at(m, 88)? as usize);
    add(1, &new_extents, 24);
    add(2, &groups.concat(), u32_at(m, 112)? as usize);
    add(3, &devices.concat(), u32_at(m, 124)? as usize);
    head[44..48].copy_from_slice(&(tables.len() as u32).to_le_bytes());
    head[48..80].copy_from_slice(&Sha256::digest(&tables));
    head[12..44].fill(0);
    let sum = Sha256::digest(&head);
    head[12..44].copy_from_slice(&sum);
    head.extend(tables);
    Ok(Plan {
        metadata: head,
        unused,
        system: start * SECTOR,
    })
}

/// Copies the disk `from` to the empty file `to` with a system partition of `size` bytes in place
/// of the old one. Returns where in `to` the new system has to be written.
pub fn copy_without_system(
    from: &mut File,
    to: &mut File,
    size: u64,
    report: &mut dyn FnMut(u32) -> io::Result<()>,
) -> io::Result<u64> {
    let (start, len) = gpt::find(from, "super")?;
    let (vbmeta, _) = gpt::find(from, "vbmeta_a")?;
    let mut read = |at: u64, len: usize| -> io::Result<Vec<u8>> {
        let mut b = vec![0; len];
        from.seek(SeekFrom::Start(at))?;
        from.read_exact(&mut b)?;
        Ok(b)
    };
    let geometry = read(start + GEOMETRY, 52)?;
    let (max, slots) = (u32_at(&geometry, 40)? as usize, u32_at(&geometry, 44)?);
    if u32_at(&geometry, 0)? != 0x616C_4467 || !(4096..=1 << 20).contains(&max) || slots > 8 {
        return Err(bad("this Android disk has no partition table in `super`"));
    }
    let mut p = plan(&read(start + TABLES, max)?, size)?;
    if p.metadata.len() > max {
        return Err(bad("the partition table does not fit"));
    }

    let disk = from.metadata()?.len();
    holes::set_len(to, disk)?;
    p.unused.sort_unstable();
    let mut at = 0;
    let unused = p.unused.iter().map(|(a, b)| (start + a, start + b));
    for (end, next) in unused.chain([(disk, disk)]) {
        while at < end {
            let to_here = end.min(at + STEP);
            holes::copy_range(from, to, at, to_here)?;
            at = to_here;
            report((at * 100 / disk) as u32)?;
        }
        at = at.max(next);
    }

    p.metadata.resize(max, 0);
    let copies = u64::from(slots) * max as u64;
    for i in 0..u64::from(slots) {
        for base in [start + TABLES, start + len - copies] {
            to.seek(SeekFrom::Start(base + i * max as u64))?;
            to.write_all(&p.metadata)?;
        }
    }
    to.seek(SeekFrom::Start(vbmeta + VBMETA_FLAGS))?;
    to.write_all(&NO_VERIFICATION.to_be_bytes())?;
    Ok(start + p.system)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut t = Vec::new();
        let names = ["product_a", "system_a", "system_b", "vendor_a"];
        for (i, (n, count)) in names.iter().zip([1u32, 1, 0, 1]).enumerate() {
            let mut name = [0u8; 36];
            name[..n.len()].copy_from_slice(n.as_bytes());
            t.extend(name);
            for v in [1, [0, 1, 2, 2][i], count, 0] {
                t.extend(v.to_le_bytes());
            }
        }
        for (len, at) in [(2048u64, 2048u64), (4096, 4096), (100, 8192)] {
            t.extend(len.to_le_bytes());
            t.extend(0u32.to_le_bytes());
            t.extend(at.to_le_bytes());
            t.extend(0u32.to_le_bytes());
        }
        t.extend([0; 40]);
        t.extend((16u64 << 20).to_le_bytes());
        t.extend(2048u64.to_le_bytes());
        t.extend([0; 8]);
        t.extend((64u64 << 20).to_le_bytes());
        t.extend([0; 40]);
        let mut h = vec![0u8; 256];
        h[..4].copy_from_slice(&MAGIC.to_le_bytes());
        h[8..12].copy_from_slice(&256u32.to_le_bytes());
        for (i, v) in [0u32, 4, 52, 208, 3, 24, 280, 1, 48, 328, 1, 64]
            .iter()
            .enumerate()
        {
            h[80 + 4 * i..84 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        h.extend(t);
        h
    }

    #[test]
    fn system_moves_behind_the_kept_partitions() {
        let p = plan(&sample(), 5 << 20).unwrap();
        assert_eq!(p.system, 10240 * SECTOR);
        assert_eq!(p.unused, [(1 << 20, 2 << 20), (2 << 20, 4 << 20)]);
        let m = &p.metadata;
        let parts = table(m, 256, 0).unwrap();
        let range = |i: usize| (u32_at(parts[i], 40).unwrap(), u32_at(parts[i], 44).unwrap());
        assert_eq!(
            [range(0), range(1), range(2), range(3)],
            [(0, 0), (0, 1), (1, 0), (1, 1)]
        );
        let extents = table(m, 256, 1).unwrap();
        assert_eq!(u64_at(extents[0], 0).unwrap(), 10240);
        assert_eq!(u64_at(extents[1], 12).unwrap(), 8192);
        assert_eq!(Sha256::digest(&m[256..]).as_slice(), &m[48..80]);
        let mut head = m[..256].to_vec();
        head[12..44].fill(0);
        assert_eq!(Sha256::digest(&head).as_slice(), &m[12..44]);
        assert_eq!(table(m, 256, 3).unwrap().len(), 1);
    }

    #[test]
    fn refuses_what_does_not_fit() {
        assert!(plan(&sample(), 17 << 20).is_err());
        assert!(plan(&[0; 512], 1).is_err());
        assert!(plan(&sample()[..300], 1).is_err());
    }
}
