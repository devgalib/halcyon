//! Android versions that can be installed, and how to install them.
//!
//! Files come from Google's public Android build server, straight to the user's PC. Halcyon does not redistribute them.
use crate::manager::Manager;
use halcyon_images::prepare::{finish, prepare_base, prepare_like};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub struct Download {
    pub url: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub struct Version {
    pub id: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    /// Whether its graphics driver works with the current virtual machine program.
    pub gpu: bool,
    pub image: Download,
}

pub const VERSIONS: &[Version] = &[
    Version {
        id: "android-17",
        title: "Android 17 (API 37)",
        note: "Newest. 64-bit apps only.",
        gpu: true,
        image: Download {
            url: "https://ci.android.com/builds/submitted/17174557/aosp_cf_x86_64_only_phone-userdebug/latest/raw/aosp_cf_x86_64_only_phone-img-17174557.zip",
            file: "aosp_cf_x86_64_only_phone-img-17174557.zip",
            size: 1_382_687_685,
            sha256: "08fb01061d87741336e027e1e46cfb3c5244a484b62e07aa0550687937923d74",
        },
    },
    Version {
        id: "android-14",
        title: "Android 14 (API 34)",
        note: "Runs 32-bit and 64-bit apps, without GPU acceleration.",
        gpu: false,
        image: Download {
            url: "https://ci.android.com/builds/submitted/17174556/aosp_cf_x86_64_phone-userdebug/latest/raw/aosp_cf_x86_64_phone-img-17174556.zip",
            file: "aosp_cf_x86_64_phone-img-17174556.zip",
            size: 1_072_517_878,
            sha256: "69fe39e8c791fff4820c90f535822c50416c64dd008a60276a55497d13605537",
        },
    },
];

/// The virtual machine program. One copy serves every Android version.
pub const TOOLS: Download = Download {
    url: "https://ci.android.com/builds/submitted/17174557/aosp_cf_x86_64_only_phone-userdebug/latest/raw/cvd-host_package.tar.gz",
    file: "cvd-host_package.tar.gz",
    size: 934_332_700,
    sha256: "d8e5dfa563ff838e4ab42240f79dd20d3bb3a6740be9b3e8dded56f91aca4d51",
};

/// The part of the package that is used. The rest, over a gigabyte, is for other kinds of machines.
const TOOL_PROGRAMS: [&str; 2] = ["bin/x86_64-linux-gnu/crosvm", "bin/secure_env"];
const TOOL_LIBRARIES: [&str; 36] = [
    "libbase.so",
    "libcap.so",
    "libcppbor.so",
    "libcppcose_rkp.so",
    "libcrypto-host.so",
    "libc++.so",
    "libcutils.so",
    "libcuttlefish_command_util.so",
    "libcuttlefish_fs.so",
    "libcuttlefish_kernel_log_monitor_utils.so",
    "libcuttlefish_run_cvd_proto.so",
    "libcuttlefish_security.so",
    "libcuttlefish_transport.so",
    "libcuttlefish_utils_environment.so",
    "libcuttlefish_utils_result.so",
    "libcuttlefish_utils.so",
    "libfruit.so",
    "libgatekeeper.so",
    "libjsoncpp.so",
    "libkeymaster_messages.so",
    "libkeymaster_portable.so",
    "libkmr_cf_ffi.so",
    "liblog.so",
    "libminijail.so",
    "libprotobuf-cpp-full-6.33.5-absl20260526.so",
    "libpuresoftkeymasterdevice_host.so",
    "libsoft_attestation_cert.so",
    "libwayland_client.so",
    "libweaver_cf_ffi.so",
    "libz-host.so",
    "tpm2-tss2-esys.so",
    "tpm2-tss2-mu.so",
    "tpm2-tss2-rc.so",
    "tpm2-tss2-sys.so",
    "tpm2-tss2-tcti.so",
    "tpm2-tss2-util.so",
];

/// Room for the unpacked files, the finished image and some reserve.
const WORK_SPACE: u64 = 5 << 30;

pub fn version(id: &str) -> Option<&'static Version> {
    available().find(|v| v.id == id)
}

/// The versions this PC can run. Android 14 needs a key storage service that only exists for Linux.
pub fn available() -> impl Iterator<Item = &'static Version> {
    VERSIONS
        .iter()
        .filter(|v| cfg!(target_os = "linux") || v.id != "android-14")
}

pub fn tools_installed(m: &Manager) -> bool {
    cfg!(not(target_os = "linux")) || tools_dir(m).join("bin/x86_64-linux-gnu/crosvm").is_file()
}

pub fn tools_dir(m: &Manager) -> PathBuf {
    m.root().join("tools/crosvm")
}

fn fail(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

/// Reports the current step and its progress in percent; returns false to cancel.
pub type Progress<'a> = dyn FnMut(&str, u32) -> bool + 'a;

/// Installs a version from the catalog, downloading what is missing.
pub fn install(m: &Manager, id: &str, progress: &mut Progress) -> io::Result<()> {
    let v = version(id).ok_or_else(|| fail(format!("unknown Android version {id:?}")))?;
    if m.images().iter().any(|i| i == id) && tools_installed(m) {
        return Err(fail(format!("{} is already installed", v.title)));
    }
    let mut need = 0;
    if !tools_installed(m) {
        need += TOOLS.size * 2;
    }
    let have_image = m.images().iter().any(|i| i == id);
    if !have_image {
        need += v.image.size + WORK_SPACE;
    }
    check_space(m.root(), need)?;
    let dir = m.root().join("downloads");
    fs::create_dir_all(&dir)?;
    if !tools_installed(m) {
        let file = download(&TOOLS, &dir, progress)?;
        install_tools(m, &file, progress)?;
        fs::remove_file(file)?;
    }
    if !have_image {
        let file = download(&v.image, &dir, progress)?;
        import(m, id, &file, progress)?;
        fs::remove_file(file)?;
    }
    // Not needed for a working Android; the first start tries again.
    let _ = crate::look::apps(m, progress);
    Ok(())
}

fn check_space(dir: &Path, need: u64) -> io::Result<()> {
    let free = free_space(dir)?;
    if free < need {
        return Err(fail(format!(
            "not enough disk space: {:.1} GB needed, {:.1} GB free in {}",
            need as f64 / 1e9,
            free as f64 / 1e9,
            dir.display()
        )));
    }
    Ok(())
}

#[cfg(unix)]
pub fn free_space(dir: &Path) -> io::Result<u64> {
    let s = rustix::fs::statvfs(dir)?;
    Ok(s.f_bavail * s.f_frsize)
}

#[cfg(not(unix))]
pub fn free_space(dir: &Path) -> io::Result<u64> {
    halcyon_vm::windows::free_space(dir)
}

/// Downloads with `curl`, which Linux and Windows 10 and later provide. Resumes a partial file.
/// `HALCYON_MIRROR` replaces the server, for company networks and tests. The checksum still applies.
fn address(d: &Download) -> String {
    match std::env::var("HALCYON_MIRROR") {
        Ok(base) if !base.is_empty() => format!("{}/{}", base.trim_end_matches('/'), d.file),
        _ => d.url.into(),
    }
}

pub(crate) fn download(d: &Download, dir: &Path, progress: &mut Progress) -> io::Result<PathBuf> {
    let done = dir.join(d.file);
    if done.is_file() {
        return Ok(done);
    }
    let part = dir.join(format!("{}.part", d.file));
    let mut child = halcyon_vm::helper("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--retry",
            "3",
            "--continue-at",
            "-",
            "--output",
        ])
        .arg(&part)
        .arg(address(d))
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            fail(format!(
                "could not start the download; is `curl` installed? ({e})"
            ))
        })?;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let have = fs::metadata(&part).map_or(0, |m| m.len());
        if !progress("Downloading", percent(have, d.size)) {
            child.kill()?;
            child.wait()?;
            return Err(fail(
                "cancelled; the download continues from here next time",
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    if !status.success() {
        let mut why = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut why);
        }
        return Err(fail(format!("the download failed: {}", why.trim())));
    }
    if hash(&part, progress)? != d.sha256 {
        fs::remove_file(&part)?;
        return Err(fail("the downloaded file is damaged; please try again"));
    }
    fs::rename(&part, &done)?;
    Ok(done)
}

fn percent(have: u64, all: u64) -> u32 {
    (have * 100).checked_div(all).unwrap_or(0).min(100) as u32
}

fn hash(path: &Path, progress: &mut Progress) -> io::Result<String> {
    let mut f = File::open(path)?;
    let all = f.metadata()?.len();
    let (mut h, mut buf, mut have) = (Sha256::new(), vec![0; 1 << 20], 0);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        have += n as u64;
        if !progress("Checking", percent(have, all)) {
            return Err(fail("cancelled"));
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Folder for temporary files that disappears again, also after an error.
struct Work(PathBuf);

impl Work {
    fn new(path: PathBuf) -> io::Result<Self> {
        if path.exists() {
            fs::remove_dir_all(&path)?;
        }
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Installs an Android image zip that is already on this PC: a Cuttlefish x86_64 image, or a generic
/// system image (GSI), which gets everything else from an installed version.
pub fn import(m: &Manager, id: &str, zip: &Path, progress: &mut Progress) -> io::Result<()> {
    if !crate::config::valid_name(id) {
        return Err(fail(
            "use letters, digits, dots and dashes for the version name",
        ));
    }
    let out = m.root().join("base").join(id);
    if out.exists() {
        return Err(fail(format!("{id:?} is already installed")));
    }
    let file = File::open(zip).map_err(|e| fail(format!("{}: {e}", zip.display())))?;
    let mut z = zip::ZipArchive::new(BufReader::new(file)).map_err(not_image)?;
    let base = m.root().join("base").join(format!("{id}.partial"));
    let has = |z: &Zip, name| z.index_for_name(name).is_some();
    let base = if has(&z, "super.img") {
        unpack_whole(m, id, &mut z, base, progress)?
    } else if has(&z, SYSTEM) {
        add_system(m, &mut z, base, progress)?
    } else {
        return Err(fail(
            "this zip has no system.img or super.img, so it is not an Android image Halcyon can use",
        ));
    };
    fs::rename(&base.0, out)
}

type Zip = zip::ZipArchive<BufReader<File>>;
const SYSTEM: &str = "system.img";
/// Names the version that an added system image is combined with.
const LIKE: &str = "like";

fn not_image(e: zip::result::ZipError) -> io::Error {
    fail(format!("this is not a usable zip file: {e}"))
}

fn unpack_whole(
    m: &Manager,
    id: &str,
    z: &mut Zip,
    base: PathBuf,
    progress: &mut Progress,
) -> io::Result<Work> {
    check_space(m.root(), WORK_SPACE)?;
    let work = Work::new(m.root().join("downloads").join(format!("{id}.unpacked")))?;
    let all: u64 = (0..z.len())
        .filter_map(|i| z.by_index_raw(i).ok().map(|f| f.size()))
        .sum();
    let mut have = 0;
    for i in 0..z.len() {
        let f = z.by_index(i).map_err(not_image)?;
        // Only plain image files at the top level are used, so a zip can never write elsewhere.
        let Some(name) = f.enclosed_name().filter(|n| n.components().count() == 1) else {
            continue;
        };
        if name.extension().is_some_and(|e| e == "img") {
            let mut to = File::create(work.0.join(name))?;
            let mut from = Reporting::new(f, all, "Unpacking", progress);
            from.have = have;
            io::copy(&mut from, &mut to)?;
            have = from.have;
        }
    }
    progress("Preparing", 0);
    let base = Work::new(base)?;
    prepare_base(&work.0, &base.0)?;
    Ok(base)
}

fn add_system(
    m: &Manager,
    z: &mut Zip,
    base: PathBuf,
    progress: &mut Progress,
) -> io::Result<Work> {
    // The first pass also finds damaged files before anything is written.
    let f = z.by_name(SYSTEM).map_err(not_image)?;
    let packed = f.size();
    let (size, sparse, android) = inspect(&mut Reporting::new(f, packed, "Checking", progress))?;
    let android = android.ok_or_else(|| {
        fail("this system image does not say which Android version it is, so it cannot be used")
    })?;
    // The hardware part may be older than the system, but never newer.
    let installed = m.images();
    let like = VERSIONS
        .iter()
        .filter(|v| installed.iter().any(|i| i == v.id))
        .filter_map(|v| Some((v.id.strip_prefix("android-")?.parse::<u32>().ok()?, v.id)))
        .filter(|(n, _)| *n <= android)
        .max()
        .ok_or_else(|| {
            fail(format!(
                "this is Android {android}; first install Android {android} or an older version, which it is combined with"
            ))
        })?
        .1;
    check_space(m.root(), size + (1 << 30))?;
    let base = Work::new(base)?;
    let from = m.root().join("base").join(like);
    let (mut disk, at) = prepare_like(&from, &base.0, size, &mut |percent| {
        if progress("Copying", percent) {
            Ok(())
        } else {
            Err(fail("cancelled"))
        }
    })?;
    let f = z.by_name(SYSTEM).map_err(not_image)?;
    let mut from = Reporting::new(f, packed, "Adding your image", progress);
    if sparse {
        halcyon_images::sparse::expand(&mut from, &mut disk, at)?;
    } else {
        halcyon_images::holes::write_at(&mut from, &mut disk, at)?;
    }
    progress("Finishing", 0);
    finish(&base.0, disk)?;
    fs::write(base.0.join(LIKE), like)?;
    Ok(base)
}

/// Unpacked size, whether it is a sparse image, and the Android version it names.
fn inspect(from: &mut impl Read) -> io::Result<(u64, bool, Option<u32>)> {
    const TAIL: usize = 1 << 20;
    let mut buf = vec![0; 2 * TAIL];
    let (mut kept, mut all) = (0, 0u64);
    let mut head = [0u8; 28];
    loop {
        let n = from.read(&mut buf[kept..])?;
        if n == 0 {
            break;
        }
        if all < 28 {
            let at = all as usize;
            let k = n.min(28 - at);
            head[at..at + k].copy_from_slice(&buf[kept..kept + k]);
        }
        all += n as u64;
        kept += n;
        if kept > TAIL + TAIL / 2 {
            buf.copy_within(kept - TAIL..kept, 0);
            kept = TAIL;
        }
    }
    let number =
        |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let sparse = number(0) == halcyon_images::sparse::MAGIC;
    let size = if sparse {
        u64::from(number(12)) * u64::from(number(16))
    } else {
        all
    };
    let name = b"com.android.build.system.os_version\0";
    let android = buf[..kept].windows(name.len()).position(|w| w == name);
    let android = android.map(|at| {
        let digits = buf[at + name.len()..kept].iter();
        digits
            .take_while(|b| b.is_ascii_digit())
            .take(3)
            .fold(0, |n, b| n * 10 + u32::from(b - b'0'))
    });
    Ok((size, sparse, android.filter(|n| *n > 0)))
}

/// The catalog version that an image is, or that an added system image is combined with.
pub fn hardware(m: &Manager, id: &str) -> Option<&'static Version> {
    version(id).or_else(|| version(&like(m, id)?))
}

/// The version an added system image is combined with; `None` for every other image.
pub fn like(m: &Manager, id: &str) -> Option<String> {
    fs::read_to_string(m.root().join("base").join(id).join(LIKE)).ok()
}

/// Passes data on, reports how much, and stops when the user cancels.
struct Reporting<'a, 'b, R> {
    from: R,
    have: u64,
    all: u64,
    step: &'static str,
    progress: &'a mut Progress<'b>,
}

impl<'a, 'b, R> Reporting<'a, 'b, R> {
    fn new(from: R, all: u64, step: &'static str, progress: &'a mut Progress<'b>) -> Self {
        Self {
            from,
            have: 0,
            all,
            step,
            progress,
        }
    }
}

impl<R: Read> Read for Reporting<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(buf)?;
        self.have += n as u64;
        if !(self.progress)(self.step, percent(self.have, self.all)) {
            return Err(fail("cancelled"));
        }
        Ok(n)
    }
}

/// Unpacks only the parts of the host package that Halcyon runs.
pub fn install_tools(m: &Manager, package: &Path, progress: &mut Progress) -> io::Result<()> {
    let out = tools_dir(m);
    let partial = Work::new(out.with_extension("partial"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(File::open(
        package,
    )?)));
    for e in tar.entries()? {
        let mut e = e?;
        let path = e.path()?.into_owned();
        let path = path.strip_prefix("./").unwrap_or(&path).to_owned();
        if TOOL_PROGRAMS.iter().any(|p| path == Path::new(p))
            || path
                .strip_prefix("lib64")
                .is_ok_and(|p| TOOL_LIBRARIES.iter().any(|l| p == Path::new(l)))
        {
            if !progress("Unpacking tools", 0) {
                return Err(fail("cancelled"));
            }
            e.unpack_in(&partial.0)?;
        }
    }
    if !partial.0.join(TOOL_PROGRAMS[0]).is_file() {
        return Err(fail("this package does not contain crosvm"));
    }
    fs::rename(&partial.0, out)
}

/// Removes an installed version that no instance uses.
pub fn uninstall(m: &Manager, id: &str) -> io::Result<()> {
    let users: Vec<String> = m
        .list()?
        .into_iter()
        .filter(|n| m.config(n).is_ok_and(|c| c.image == id))
        .collect();
    if !users.is_empty() {
        return Err(fail(format!("still used by: {}", users.join(", "))));
    }
    if !m.images().iter().any(|i| i == id) {
        return Err(fail(format!("{id:?} is not installed")));
    }
    let dir = m.root().join("base").join(id);
    for f in [
        "system.img",
        "kernel",
        "ramdisk",
        "bootconfig",
        "cmdline",
        "host-keys",
        LIKE,
    ] {
        let _ = fs::remove_file(dir.join(f));
    }
    fs::remove_dir(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_finds_the_version_in_a_large_image() {
        let mut image = vec![7u8; 5 << 20];
        let at = image.len() - 3000;
        let text = b"com.android.build.system.os_version\x0014\0";
        image[at..at + text.len()].copy_from_slice(text);
        let found = inspect(&mut &image[..]).unwrap();
        assert_eq!(found, (5 << 20, false, Some(14)));
        image[at] = 0;
        assert_eq!(inspect(&mut &image[..]).unwrap().2, None);
        assert_eq!(inspect(&mut &image[..5]).unwrap(), (5, false, None));
    }
}
