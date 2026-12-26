//! Copies files from Android's Download folder to this PC.
use crate::adb::Adb;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FOLDER: &str = "/sdcard/Download";

/// Copies files that are not yet in `dir`. Returns how many. Never replaces a file.
pub fn fetch(cid: u32, dir: &Path) -> io::Result<usize> {
    let connect = || Adb::connect(cid, Duration::from_secs(120));
    let list = connect()?.shell(&format!(
        "cd {FOLDER} && for f in *; do [ -f \"$f\" ] && stat -c '%s %n' \"$f\"; done; true"
    ))?;
    if list.code != 0 {
        return Err(io::Error::other("Android's storage is not ready yet"));
    }
    let mut copied = 0;
    for line in list.text().lines() {
        let Some((size, name)) = line.split_once(' ') else {
            continue;
        };
        let Ok(size) = size.parse() else { continue };
        if let Some(target) = target(dir, &safe_name(name), size) {
            let part = dir.join(".copying");
            connect()?.pull(&format!("{FOLDER}/{name}"), &part)?;
            std::fs::rename(&part, target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

/// Android chooses the names, so keep only what is harmless on Linux and Windows.
fn safe_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    if clean.is_empty() {
        "file".into()
    } else {
        clean.into()
    }
}

/// A free name for this file, or `None` when a copy with this size is already there.
fn target(dir: &Path, name: &str, size: u64) -> Option<PathBuf> {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((s, e)) => (s, format!(".{e}")),
        None => (name, String::new()),
    };
    let mut path = dir.join(name);
    let mut n = 2;
    while let Ok(m) = path.symlink_metadata() {
        if m.len() == size {
            return None;
        }
        path = dir.join(format!("{stem} ({n}){extension}"));
        n += 1;
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder() {
        assert_eq!(safe_name("../../.bashrc"), "_.._.bashrc");
        assert_eq!(safe_name("..\\a:b.txt"), "_a_b.txt");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name("ছবি 1.png"), "ছবি 1.png");
    }

    #[test]
    fn existing_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("halcyon-shared-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(target(&dir, "a.txt", 3), Some(dir.join("a.txt")));
        std::fs::write(dir.join("a.txt"), "abc").unwrap();
        assert_eq!(target(&dir, "a.txt", 3), None);
        assert_eq!(target(&dir, "a.txt", 4), Some(dir.join("a (2).txt")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
