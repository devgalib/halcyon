//! Android versions that can be installed, and how to install them.
//!
//! Files come from Google's public Android build server, straight to the user's PC. Halcyon does not redistribute them.
use crate::manager::Manager;
use halcyon_images::prepare::prepare_base;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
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

/// Installs an Android image zip (Cuttlefish x86_64) that is already on this PC.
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
    check_space(m.root(), WORK_SPACE)?;
    let work = Work::new(m.root().join("downloads").join(format!("{id}.unpacked")))?;
    let not_image = |e| fail(format!("this is not an Android image zip: {e}"));
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(zip)?)).map_err(not_image)?;
    let all: u64 = (0..z.len())
        .filter_map(|i| z.by_index_raw(i).ok().map(|f| f.size()))
        .sum();
    let mut have = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(not_image)?;
        // Only plain image files at the top level are used, so a zip can never write elsewhere.
        let Some(name) = f.enclosed_name().filter(|n| n.components().count() == 1) else {
            continue;
        };
        if name.extension().is_some_and(|e| e == "img") {
            let mut to = File::create(work.0.join(name))?;
            have = copy(&mut f, &mut to, have, all, "Unpacking", progress)?;
        }
    }
    if !work.0.join("super.img").is_file() {
        return Err(fail(
            "this zip has no super.img; choose a Cuttlefish `-img-` zip",
        ));
    }
    progress("Preparing", 0);
    let base = Work::new(m.root().join("base").join(format!("{id}.partial")))?;
    prepare_base(&work.0, &base.0)?;
    fs::rename(&base.0, out)
}

fn copy(
    from: &mut impl Read,
    to: &mut impl Write,
    mut have: u64,
    all: u64,
    step: &str,
    progress: &mut Progress,
) -> io::Result<u64> {
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(have);
        }
        to.write_all(&buf[..n])?;
        have += n as u64;
        if !progress(step, percent(have, all)) {
            return Err(fail("cancelled"));
        }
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
    ] {
        let _ = fs::remove_file(dir.join(f));
    }
    fs::remove_dir(dir)
}
