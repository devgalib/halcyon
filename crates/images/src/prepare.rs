//! Turns extracted Android images into the files the VM boots from.
use crate::{bad, bootconfig, bootimg, gpt, sparse, u32_at};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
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
    /// Whether this Android version expects its key storage service on the host.
    pub fn needs_host_keys(&self) -> bool {
        self.dir.join("host-keys").is_file()
    }
    pub fn cmdline(&self) -> io::Result<String> {
        fs::read_to_string(self.dir.join("cmdline"))
    }

    /// Writes this instance's initrd: shared ramdisk plus vendor and instance boot settings.
    pub fn write_initrd(&self, out: &Path, extra: &[(String, String)]) -> io::Result<()> {
        let mut initrd = fs::read(self.ramdisk())?;
        crate::cpio::append(&mut initrd, RAMDISK_PROPS, KEEP_NETWORK_NAME);
        let vendor = fs::read_to_string(self.dir.join("bootconfig"))?;
        let conf = bootconfig::merge(&vendor, extra).map_err(bad)?;
        let t = bootconfig::trailer(conf.as_bytes(), initrd.len());
        initrd.extend(t);
        fs::write(out, initrd)
    }
}

/// Android reads properties from this file before anything else.
const RAMDISK_PROPS: &str = "system/etc/ramdisk/build.prop";
/// Otherwise the image hides its network card to use an emulated Wi-Fi that we don't have.
const KEEP_NETWORK_NAME: &[u8] = b"ro.vendor.disable_rename_eth0=1\n";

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
        // Older Android versions have fewer verification partitions.
        if file.starts_with("vbmeta_") && !path.is_file() {
            continue;
        }
        let (size, is_sparse) = expanded_size(&path)?;
        parts.push(gpt::Partition {
            name: name.into(),
            size: size.next_multiple_of(4096),
        });
        sources.push((path, is_sparse));
    }
    // Newer versions bring a key storage service of their own.
    if !contains(
        &images.join("super.img"),
        b"com.android.hardware.keymint.rust_nonsecure",
    )? {
        fs::write(out.join("host-keys"), "")?;
    }

    // Build under a temporary name so an interrupted run never looks complete.
    let tmp = out.join("system.img.partial");
    let mut disk = File::create(&tmp)?;
    crate::holes::set_len(&disk, gpt::layout(&parts).disk_size)?;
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

/// Copies the base in `like` to `out`, without its system. Returns the unfinished disk and where in
/// it a system of `size` bytes has to be written; [`finish`] completes the base after that.
/// `report` gets the progress in percent and can stop the copy with an error.
pub fn prepare_like(
    like: &Path,
    out: &Path,
    size: u64,
    report: &mut dyn FnMut(u32) -> io::Result<()>,
) -> io::Result<(File, u64)> {
    fs::create_dir_all(out)?;
    for f in ["kernel", "ramdisk", "bootconfig", "cmdline", "host-keys"] {
        if f != "host-keys" || like.join(f).is_file() {
            fs::copy(like.join(f), out.join(f))?;
        }
    }
    let mut disk = File::create(out.join(UNFINISHED))?;
    let mut from = File::open(like.join("system.img"))?;
    let at = crate::super_disk::copy_without_system(&mut from, &mut disk, size, report)?;
    Ok((disk, at))
}

/// Marks the disk from [`prepare_like`] as complete.
pub fn finish(out: &Path, disk: File) -> io::Result<()> {
    disk.sync_all()?;
    drop(disk);
    fs::rename(out.join(UNFINISHED), out.join("system.img"))
}

const UNFINISHED: &str = "system.img.partial";

/// Whether a file contains `text`, also across read boundaries.
fn contains(path: &Path, text: &[u8]) -> io::Result<bool> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; 4 << 20];
    let mut kept = 0;
    loop {
        let n = f.read(&mut buf[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = kept + n;
        let first = text[0];
        let mut at = 0;
        while let Some(i) = buf[at..end].iter().position(|b| *b == first) {
            at += i;
            if buf[at..end].starts_with(text) {
                return Ok(true);
            }
            at += 1;
        }
        kept = (text.len() - 1).min(end);
        buf.copy_within(end - kept..end, 0);
    }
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
    crate::holes::set_len(&disk, gpt::layout(&parts).disk_size)?;
    gpt::write(&mut disk, &parts, seed)?;
    Ok(())
}
