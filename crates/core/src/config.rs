//! Instance settings, stored as `key = value` lines.
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Android version directory name, for example `android-17`.
    pub image: String,
    pub cpus: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub fps: u32,
    pub network: bool,
    pub audio: bool,
    pub clipboard: bool,
    /// Saves processor time and memory while the window is in the background.
    pub eco: bool,
    /// Switches off Android parts that only make sense on a real phone.
    pub lean: bool,
    /// Modern home screen, icons, wallpaper and apps in place of Android's plain ones.
    pub modern: bool,
    /// Draw with the PC's graphics card. Off is slower but works on every PC.
    pub gpu: bool,
    pub debug_log: bool,
    /// Unique per instance; also its vsock address.
    pub cid: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            image: "android-17".into(),
            cpus: 4,
            memory_mib: 3072,
            disk_gib: 16,
            width: 1080,
            height: 2400,
            dpi: 420,
            fps: 60,
            network: true,
            audio: true,
            clipboard: true,
            eco: true,
            lean: true,
            modern: true,
            gpu: true,
            debug_log: false,
            cid: 0,
        }
    }
}

impl Config {
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for (k, v) in [
            ("image", self.image.clone()),
            ("cpus", self.cpus.to_string()),
            ("memory_mib", self.memory_mib.to_string()),
            ("disk_gib", self.disk_gib.to_string()),
            ("width", self.width.to_string()),
            ("height", self.height.to_string()),
            ("dpi", self.dpi.to_string()),
            ("fps", self.fps.to_string()),
            ("network", self.network.to_string()),
            ("audio", self.audio.to_string()),
            ("clipboard", self.clipboard.to_string()),
            ("eco", self.eco.to_string()),
            ("lean", self.lean.to_string()),
            ("modern", self.modern.to_string()),
            ("gpu", self.gpu.to_string()),
            ("debug_log", self.debug_log.to_string()),
            ("cid", self.cid.to_string()),
        ] {
            let _ = writeln!(s, "{k} = {v}");
        }
        s
    }

    /// Changes one setting from text, checking its range.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let number = |min: u32, max: u32| {
            value
                .parse::<u32>()
                .ok()
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| format!("{key} must be a number from {min} to {max}, not {value:?}"))
        };
        let flag = || {
            value
                .parse::<bool>()
                .map_err(|_| format!("{key} must be true or false, not {value:?}"))
        };
        match key {
            "image" if valid_name(value) => self.image = value.into(),
            "image" => return Err(format!("invalid image name {value:?}")),
            "cpus" => self.cpus = number(1, 64)?,
            "memory_mib" => self.memory_mib = number(1536, 65536)?,
            "disk_gib" => self.disk_gib = number(4, 1024)?,
            "width" => self.width = number(320, 7680)?,
            "height" => self.height = number(320, 7680)?,
            "dpi" => self.dpi = number(80, 640)?,
            "fps" => self.fps = number(15, 240)?,
            "network" => self.network = flag()?,
            "audio" => self.audio = flag()?,
            "clipboard" => self.clipboard = flag()?,
            "eco" => self.eco = flag()?,
            "lean" => self.lean = flag()?,
            "modern" => self.modern = flag()?,
            "gpu" => self.gpu = flag()?,
            "debug_log" => self.debug_log = flag()?,
            "cid" => self.cid = number(3, u32::MAX - 1)?,
            _ => return Err(format!("unknown setting {key:?}")),
        }
        Ok(())
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c = Self::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected `key = value`", i + 1))?;
            c.set(k.trim(), v.trim())
                .map_err(|e| format!("line {}: {e}", i + 1))?;
        }
        Ok(c)
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        Self::parse(&std::fs::read_to_string(path)?)
            .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_atomic(path, self.to_text().as_bytes())
    }
}

/// Replaces a file so that a crash leaves either the old or the new content.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)
}

/// Names become directory and socket names, so keep them short and plain.
pub fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && !name.starts_with(['-', '.'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let c = Config {
            cid: 1001,
            fps: 120,
            audio: false,
            ..Config::default()
        };
        assert_eq!(Config::parse(&c.to_text()).unwrap(), c);
    }

    #[test]
    fn rejects_bad_values() {
        for t in [
            "cpus = 0",
            "fps = fast",
            "memory_mib = 100",
            "colour = red",
            "nonsense",
            "image = ../x",
        ] {
            assert!(Config::parse(t).is_err(), "{t}");
        }
    }

    #[test]
    fn names() {
        assert!(valid_name("My-phone_1"));
        for n in ["", "..", "a/b", "-x", "a b", &"x".repeat(33)] {
            assert!(!valid_name(n), "{n}");
        }
    }
}
