//! Turns extracted Android images into the files the VM boots from.
use crate::{bad, bootconfig, bootimg, gpt, sparse, u32_at};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Files shared read-only by every instance of one Android version.
pub struct Base {
    pub dir: PathBuf,
}

impl Base {
    pub fn kernel(&self) -> PathBuf {
        self.dir.join("kernel")
    }
    /// Combined vendor and generic ramdisk, without boot configuration.
    pub fn ramdisk(&self) -> PathBuf {
        self.dir.join("ramdisk")
    }
    pub fn disk(&self) -> PathBuf {
        self.dir.join("system.img")
    }
    pub fn cmdline(&self) -> io::Result<String> {
        fs::read_to_string(self.dir.join("cmdline"))
    }

    /// Writes this instance's initrd: shared ramdisk plus vendor and instance boot settings.
    pub fn write_initrd(&self, out: &Path, extra: &[(String, String)]) -> io::Result<()> {
        let mut initrd = fs::read(self.ramdisk())?;
        let mut conf = fs::read(self.dir.join("bootconfig"))?;
        if !conf.is_empty() && !conf.ends_with(b"\n") {
            conf.push(b'\n');
        }
        for (k, v) in extra {
            if v.contains(['"', '\n']) || k.contains(['=', '\n']) {
                return Err(bad(format!("invalid boot setting {k}")));
            }
            writeln!(conf, "{k}=\"{v}\"")?;
        }
        let t = bootconfig::trailer(&conf, initrd.len());
        initrd.extend(t);
        fs::write(out, initrd)
    }
}

const FLASHED: [(&str, &str); 8] = [
    ("boot_a", "boot.img"),
    ("init_boot_a", "init_boot.img"),
    ("vendor_boot_a", "vendor_boot.img"),
    ("vbmeta_a", "vbmeta.img"),
    ("vbmeta_system_a", "vbmeta_system.img"),
    ("vbmeta_vendor_dlkm_a", "vbmeta_vendor_dlkm.img"),
    ("vbmeta_system_dlkm_a", "vbmeta_system_dlkm.img"),
    ("super", "super.img"),
];

fn expanded_size(path: &Path) -> io::Result<(u64, bool)> {
    let mut f = File::open(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    let len = f.metadata()?.len();
    let mut head = [0u8; 28];
    if len >= 28 {
        f.read_exact(&mut head)?;
        if u32_at(&head, 0)? == sparse::MAGIC {
            return Ok((
                u64::from(u32_at(&head, 12)?) * u64::from(u32_at(&head, 16)?),
                true,
            ));
        }
    }
    Ok((len, false))
}

/// Builds the shared base from a directory of extracted `*.img` files.
pub fn prepare_base(images: &Path, out: &Path) -> io::Result<Base> {
    fs::create_dir_all(out)?;
    let base = Base { dir: out.into() };
    let boot = fs::read(images.join("boot.img"))?;
    let init_boot = fs::read(images.join("init_boot.img"))?;
    let vendor = fs::read(images.join("vendor_boot.img"))?;
    let vendor = bootimg::parse_vendor_boot(&vendor)?;
    fs::write(base.kernel(), bootimg::parse_boot(&boot)?.kernel)?;
    let mut ramdisk = vendor.ramdisk.to_vec();
    ramdisk.extend(bootimg::parse_boot(&init_boot)?.ramdisk);
    fs::write(base.ramdisk(), ramdisk)?;
    fs::write(out.join("bootconfig"), vendor.bootconfig)?;
    fs::write(out.join("cmdline"), &vendor.cmdline)?;

    let mut parts = Vec::new();
    let mut sources = Vec::new();
    for (name, file) in FLASHED {
        let path = images.join(file);
        let (size, is_sparse) = expanded_size(&path)?;
        parts.push(gpt::Partition {
            name: name.into(),
            size: size.next_multiple_of(4096),
        });
        sources.push((path, is_sparse));
    }
    // Build under a temporary name so an interrupted run never looks complete.
    let tmp = out.join("system.img.partial");
    let mut disk = File::create(&tmp)?;
    disk.set_len(gpt::layout(&parts).disk_size)?;
    let l = gpt::write(&mut disk, &parts, 0x4841_4C43_594F_4E00)?;
    for ((path, is_sparse), off) in sources.iter().zip(&l.offsets) {
        let mut src = io::BufReader::with_capacity(1 << 20, File::open(path)?);
        if *is_sparse {
            sparse::expand(&mut src, &mut disk, *off)?;
        } else {
            disk.seek(SeekFrom::Start(*off))?;
            io::copy(&mut src, &mut disk)?;
        }
    }
    disk.sync_all()?;
    fs::rename(tmp, base.disk())?;
    Ok(base)
}

/// Creates an instance's writable disk. Space is only used once the guest writes to it.
pub fn create_data_disk(path: &Path, data_size: u64, seed: u64) -> io::Result<()> {
    let parts = [
        ("misc", 1 << 20),
        ("frp", 1 << 20),
        ("metadata", 64 << 20),
        ("userdata", data_size),
    ]
    .map(|(name, size)| gpt::Partition {
        name: name.into(),
        size,
    });
    let mut disk = File::create_new(path)?;
    disk.set_len(gpt::layout(&parts).disk_size)?;
    gpt::write(&mut disk, &parts, seed)?;
    Ok(())
}
