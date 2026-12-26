//! Linux boot configuration trailer, appended to the initramfs.

/// Encodes `params` (newline separated `key=value`) with the kernel's trailer.
pub fn trailer(params: &[u8], initrd_len: usize) -> Vec<u8> {
    let mut out = params.to_vec();
    out.push(0);
    // The kernel needs the total size aligned to 4 bytes; padding counts as config data.
    while (initrd_len + out.len()) % 4 != 0 {
        out.push(0);
    }
    let size = out.len() as u32;
    let sum = out.iter().fold(0u32, |a, b| a.wrapping_add(u32::from(*b)));
    out.extend(size.to_le_bytes());
    out.extend(sum.to_le_bytes());
    out.extend(b"#BOOTCONFIG\n");
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout_is_aligned_and_summed() {
        let t = super::trailer(b"a=b\n", 3);
        assert_eq!((3 + t.len()) % 4, 0);
        assert!(t.ends_with(b"#BOOTCONFIG\n"));
        let size = u32::from_le_bytes(t[t.len() - 20..t.len() - 16].try_into().unwrap()) as usize;
        assert_eq!(size, t.len() - 20);
        let sum = u32::from_le_bytes(t[t.len() - 16..t.len() - 12].try_into().unwrap());
        assert_eq!(sum, t[..size].iter().map(|b| u32::from(*b)).sum::<u32>());
    }
}
