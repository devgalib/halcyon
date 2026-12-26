//! Reader for Android boot image header versions 3/4 and vendor boot version 4.
use crate::{bad, u32_at};
use std::io;

const PAGE: usize = 4096;

pub struct BootImage<'a> {
    pub kernel: &'a [u8],
    pub ramdisk: &'a [u8],
}

pub struct VendorBoot<'a> {
    pub ramdisk: &'a [u8],
    pub cmdline: String,
    pub bootconfig: &'a [u8],
}

fn slice(b: &[u8], off: usize, len: usize) -> io::Result<&[u8]> {
    off.checked_add(len)
        .and_then(|end| b.get(off..end))
        .ok_or_else(|| bad("boot image section lies outside the file"))
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_owned()
}

pub fn parse_boot(b: &[u8]) -> io::Result<BootImage<'_>> {
    if b.get(..8) != Some(b"ANDROID!") {
        return Err(bad("not an Android boot image"));
    }
    let version = u32_at(b, 40)?;
    if !(3..=4).contains(&version) {
        return Err(bad(format!("unsupported boot image version {version}")));
    }
    let (kernel_size, ramdisk_size) = (u32_at(b, 8)? as usize, u32_at(b, 12)? as usize);
    let ramdisk_off = PAGE + kernel_size.next_multiple_of(PAGE);
    Ok(BootImage {
        kernel: slice(b, PAGE, kernel_size)?,
        ramdisk: slice(b, ramdisk_off, ramdisk_size)?,
    })
}

pub fn parse_vendor_boot(b: &[u8]) -> io::Result<VendorBoot<'_>> {
    if b.get(..8) != Some(b"VNDRBOOT") {
        return Err(bad("not an Android vendor boot image"));
    }
    let version = u32_at(b, 8)?;
    if version != 4 {
        return Err(bad(format!("unsupported vendor boot version {version}")));
    }
    let page = u32_at(b, 12)? as usize;
    if !page.is_power_of_two() || !(2048..=65536).contains(&page) {
        return Err(bad("vendor boot page size is invalid"));
    }
    let ramdisk_size = u32_at(b, 24)? as usize;
    let cmdline = cstr(slice(b, 28, 2048)?);
    let header = u32_at(b, 2096)? as usize;
    let dtb = u32_at(b, 2100)? as usize;
    let table = u32_at(b, 2112)? as usize;
    let bootconfig = u32_at(b, 2124)? as usize;
    let ramdisk_off = header.next_multiple_of(page);
    let bootconfig_off = ramdisk_off
        + ramdisk_size.next_multiple_of(page)
        + dtb.next_multiple_of(page)
        + table.next_multiple_of(page);
    Ok(VendorBoot {
        ramdisk: slice(b, ramdisk_off, ramdisk_size)?,
        cmdline,
        bootconfig: slice(b, bootconfig_off, bootconfig)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sections() {
        let mut b = vec![0u8; PAGE * 3];
        b[..8].copy_from_slice(b"ANDROID!");
        b[8..12].copy_from_slice(&5u32.to_le_bytes());
        b[12..16].copy_from_slice(&3u32.to_le_bytes());
        b[40..44].copy_from_slice(&4u32.to_le_bytes());
        b[PAGE..PAGE + 5].copy_from_slice(b"KERNL");
        b[PAGE * 2..PAGE * 2 + 3].copy_from_slice(b"RAM");
        let i = parse_boot(&b).unwrap();
        assert_eq!((i.kernel, i.ramdisk), (&b"KERNL"[..], &b"RAM"[..]));
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        assert!(parse_boot(b"").is_err());
        assert!(parse_vendor_boot(b"VNDRBOOT").is_err());
        let mut b = vec![0u8; PAGE];
        b[..8].copy_from_slice(b"ANDROID!");
        b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        b[40..44].copy_from_slice(&4u32.to_le_bytes());
        assert!(parse_boot(&b).is_err());
    }
}
