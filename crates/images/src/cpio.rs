//! Adds one small file to an initramfs.

/// Appends a `newc` archive with one file. The kernel unpacks archives in order; later files win.
pub fn append(initrd: &mut Vec<u8>, path: &str, data: &[u8]) {
    let align = |v: &mut Vec<u8>| v.resize(v.len().next_multiple_of(4), 0);
    // An empty block ends the compressed archive before ours.
    align(initrd);
    initrd.extend([0; 4]);
    for (name, mode, data) in [(path, 0o100_644, data), ("TRAILER!!!", 0, &[][..])] {
        let fields = [
            0,
            mode,
            0,
            0,
            1,
            0,
            data.len(),
            0,
            0,
            0,
            0,
            name.len() + 1,
            0,
        ];
        initrd.extend(b"070701");
        for f in fields {
            initrd.extend(format!("{f:08x}").bytes());
        }
        initrd.extend(name.bytes());
        initrd.push(0);
        align(initrd);
        initrd.extend(data);
        align(initrd);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn is_aligned_and_complete() {
        let mut v = vec![1; 5];
        super::append(&mut v, "a/b.prop", b"x=1\n!");
        assert_eq!(&v[..18], b"\x01\x01\x01\x01\x01\0\0\0\0\0\0\0070701");
        assert_eq!(v.len() % 4, 0);
        let text = String::from_utf8_lossy(&v);
        assert!(
            text.contains("a/b.prop\0") && text.contains("x=1\n!") && text.contains("TRAILER!!!\0")
        );
        // Header (110) and name (9) end at an aligned position, where the data starts.
        assert_eq!(&v[12 + 120..12 + 124], b"x=1\n");
    }
}
