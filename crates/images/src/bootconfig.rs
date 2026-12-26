//! Linux boot configuration trailer, appended to the initramfs.

/// Combines the image's own settings with ours. Ours win, because the kernel rejects the whole
/// configuration when a key appears twice.
pub fn merge(vendor: &str, ours: &[(String, String)]) -> Result<String, String> {
    let mut out = String::new();
    for line in vendor.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let key = line.split_once('=').map_or(line, |(k, _)| k).trim();
        if !ours.iter().any(|(k, _)| k == key) {
            out.push_str(line);
            out.push('\n');
        }
    }
    for (k, v) in ours {
        if v.contains(['"', '\n']) || k.contains(['=', '\n']) {
            return Err(format!("invalid boot setting {k}"));
        }
        out.push_str(&format!("{k}=\"{v}\"\n"));
    }
    Ok(out)
}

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
    fn our_settings_replace_the_vendors() {
        let ours = [("b".to_owned(), "2".to_owned())];
        assert_eq!(super::merge("a=1\nb=1", &ours).unwrap(), "a=1\nb=\"2\"\n");
        assert!(super::merge("", &[("k".into(), "a\nb=1".into())]).is_err());
    }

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
