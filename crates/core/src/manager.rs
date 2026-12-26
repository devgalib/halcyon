//! Creates, starts, stops, clones and deletes instances.
use crate::adb::Adb;
use crate::config::{Config, valid_name};
use halcyon_images::prepare::{Base, create_data_disk};
use halcyon_vm::{Display, Vm, VmSpec, default_backend};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Folder with host-side Android keys, see `halcyon_vm::secure`.
const KEYS: &str = "secure";
const FIRST_CID: u32 = 1000;
const ADB_TIMEOUT: Duration = Duration::from_secs(10);
/// For work that may stay silent for long, such as installing a large app.
const PATIENT: Duration = Duration::from_secs(1800);

/// Folder layout: `base/<image>`, `tools/crosvm` and `instances/<name>`.
#[derive(Clone)]
pub struct Manager {
    root: PathBuf,
    run_dir: PathBuf,
}

pub struct Instance {
    pub name: String,
    pub config: Config,
    pub vm: Box<dyn Vm>,
    pub spec: VmSpec,
}

fn fail(msg: impl Into<String>) -> io::Error {
    io::Error::other(msg.into())
}

impl Manager {
    pub fn new(root: PathBuf, run_dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(root.join("instances"))?;
        fs::create_dir_all(&run_dir)?;
        Ok(Self { root, run_dir })
    }

    /// Uses `HALCYON_DATA`, or the user's data folder.
    pub fn open_default() -> io::Result<Self> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let root = var("HALCYON_DATA")
            .or_else(|| var("XDG_DATA_HOME").map(|p| p.join("halcyon")))
            .or_else(|| var("HOME").map(|p| p.join(".local/share/halcyon")))
            .or_else(|| var("LOCALAPPDATA").map(|p| p.join("Halcyon")))
            .ok_or_else(|| fail("no data folder found; set HALCYON_DATA"))?;
        let run = var("XDG_RUNTIME_DIR")
            .unwrap_or_else(std::env::temp_dir)
            .join("halcyon");
        Self::new(root, run)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Folder for sockets of running instances.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    pub fn dir(&self, name: &str) -> PathBuf {
        self.root.join("instances").join(name)
    }

    fn existing(&self, name: &str) -> io::Result<PathBuf> {
        let dir = self.dir(name);
        if !valid_name(name) || !dir.join("instance.conf").is_file() {
            return Err(fail(format!("there is no instance named {name:?}")));
        }
        Ok(dir)
    }

    pub fn list(&self) -> io::Result<Vec<String>> {
        let mut names: Vec<String> = fs::read_dir(self.root.join("instances"))?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| self.existing(n).is_ok())
            .collect();
        names.sort();
        Ok(names)
    }

    pub fn images(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.root.join("base"))
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| !n.ends_with(".partial"))
            .filter(|n| self.root.join("base").join(n).join("system.img").is_file())
            .collect();
        v.sort();
        v
    }

    pub fn config(&self, name: &str) -> io::Result<Config> {
        Config::load(&self.existing(name)?.join("instance.conf"))
    }

    pub fn save_config(&self, name: &str, config: &Config) -> io::Result<()> {
        config.save(&self.existing(name)?.join("instance.conf"))
    }

    fn free_cid(&self) -> io::Result<u32> {
        let used: Vec<u32> = self
            .list()?
            .iter()
            .filter_map(|n| self.config(n).ok())
            .map(|c| c.cid)
            .collect();
        (FIRST_CID..)
            .find(|c| !used.contains(c))
            .ok_or_else(|| fail("too many instances"))
    }

    pub fn create(&self, name: &str, mut config: Config) -> io::Result<()> {
        if !valid_name(name) {
            return Err(fail(
                "use 1 to 32 letters, digits, dots, dashes or underscores for the name",
            ));
        }
        if !self.images().contains(&config.image) {
            return Err(fail(format!(
                "Android image {:?} is not installed",
                config.image
            )));
        }
        config.cid = self.free_cid()?;
        let dir = self.dir(name);
        fs::create_dir(&dir).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => {
                fail(format!("an instance named {name:?} already exists"))
            }
            _ => e,
        })?;
        let made = create_data_disk(
            &dir.join("data.img"),
            u64::from(config.disk_gib) << 30,
            u64::from(config.cid),
        )
        .and_then(|()| config.save(&dir.join("instance.conf")));
        if made.is_err() {
            let _ = remove_instance_files(&dir);
        }
        made
    }

    pub fn is_running(&self, name: &str) -> bool {
        halcyon_vm::is_locked(&self.dir(name))
    }

    fn stopped(&self, name: &str) -> io::Result<PathBuf> {
        let dir = self.existing(name)?;
        if self.is_running(name) {
            return Err(fail(format!("stop {name:?} first")));
        }
        Ok(dir)
    }

    pub fn clone_instance(&self, from: &str, to: &str) -> io::Result<()> {
        let src = self.stopped(from)?;
        if !valid_name(to) {
            return Err(fail("the new name is not valid"));
        }
        let mut config = self.config(from)?;
        config.cid = self.free_cid()?;
        let dst = self.dir(to);
        fs::create_dir(&dst)
            .map_err(|_| fail(format!("an instance named {to:?} already exists")))?;
        let made = copy_sparse(&src.join("data.img"), &dst.join("data.img"))
            .and_then(|()| copy_keys(&src.join(KEYS), &dst.join(KEYS)))
            .and_then(|()| config.save(&dst.join("instance.conf")));
        if made.is_err() {
            let _ = remove_instance_files(&dst);
        }
        made
    }

    /// Deletes one stopped instance, removing only files this program creates.
    pub fn delete(&self, name: &str) -> io::Result<()> {
        let dir = self.stopped(name)?;
        remove_instance_files(&dir)
    }

    pub fn start(&self, name: &str, display: Option<Display>) -> io::Result<Instance> {
        let dir = self.stopped(name)?;
        let config = self.config(name)?;
        let base = Base {
            dir: self.root.join("base").join(&config.image),
        };
        if !base.disk().is_file() {
            return Err(fail(format!(
                "Android image {:?} is not installed",
                config.image
            )));
        }
        if !crate::catalog::tools_installed(self) {
            return Err(fail(format!(
                "the virtual machine program is missing; run `halcyon install-android {}`",
                config.image
            )));
        }
        let spec = VmSpec {
            name: name.into(),
            run_dir: self.run_dir.clone(),
            tools: crate::catalog::tools_dir(self),
            kernel: base.kernel(),
            initrd: dir.join("initrd"),
            cmdline: base.cmdline()?,
            system_disk: base.disk(),
            data_disk: dir.join("data.img"),
            host_keys: base.needs_host_keys(),
            software_graphics: !config.gpu
                || crate::catalog::hardware(self, &config.image).is_some_and(|v| !v.gpu),
            cid: config.cid,
            cpus: config.cpus,
            memory_mib: config.memory_mib,
            width: config.width,
            height: config.height,
            dpi: config.dpi,
            fps: config.fps,
            network: config.network,
            audio: config.audio,
            debug_log: config.debug_log,
            display,
            dir,
        };
        let backend = default_backend();
        let mut settings: Vec<(String, String)> = [
            ("androidboot.slot_suffix", "_a"),
            ("androidboot.force_normal_boot", "1"),
            ("androidboot.verifiedbootstate", "orange"),
            ("androidboot.vbmeta.device_state", "unlocked"),
            ("androidboot.veritymode", "enforcing"),
            ("androidboot.fstab_suffix", "cf.f2fs.hctr2"),
            ("androidboot.setupwizard_mode", "DISABLED"),
            ("androidboot.adb.enabled", "1"),
            ("androidboot.enable_bootanimation", "1"),
            // A console that does not exist: nobody reads it, and Android warns about an open one.
            ("androidboot.console", "none"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into();
        settings.push((
            "androidboot.serialno".into(),
            format!("HALCYON{}", config.cid),
        ));
        settings.extend(backend.boot_settings(&spec));
        base.write_initrd(&spec.initrd, &settings)?;
        let vm = backend.start(&spec)?;
        Ok(Instance {
            name: name.into(),
            config,
            vm,
            spec,
        })
    }

    /// Connects to Android in a running instance.
    /// For commands of the user, which may take their time.
    pub fn patient_adb(&self, name: &str) -> io::Result<Adb> {
        Adb::connect(self.config(name)?.cid, PATIENT)
    }

    pub fn adb(&self, name: &str) -> io::Result<Adb> {
        Adb::connect(self.config(name)?.cid, ADB_TIMEOUT)
    }

    /// Asks Android to shut down, then waits for the machine to end. Falls back to a hard stop.
    pub fn stop(&self, name: &str) -> io::Result<()> {
        self.existing(name)?;
        if !self.is_running(name) {
            return Ok(());
        }
        let asked = self
            .adb(name)
            .and_then(|a| a.shell("setprop sys.powerctl shutdown,userrequested"));
        let patience = Duration::from_secs(if asked.is_ok() { 25 } else { 0 });
        let end = Instant::now() + patience;
        while Instant::now() < end {
            if !self.is_running(name) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        #[cfg(target_os = "linux")]
        if !halcyon_vm::uses_qemu() {
            let socket = self.run_dir.join(format!("{name}-ctl.sock"));
            let tools = crate::catalog::tools_dir(self);
            let quick = Instant::now() + Duration::from_secs(3);
            if halcyon_vm::crosvm::control(&tools, &socket, &["stop"]).is_ok() {
                while self.is_running(name) && Instant::now() < quick {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            if self.is_running(name) {
                halcyon_vm::crosvm::kill(&socket)?;
            }
        }
        if halcyon_vm::uses_qemu() {
            halcyon_vm::qemu::kill(&self.dir(name))?;
        }
        let end = Instant::now() + Duration::from_secs(5);
        while self.is_running(name) {
            if Instant::now() > end {
                return Err(fail(format!(
                    "{name:?} does not react; end its crosvm process"
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

impl Instance {
    pub fn adb(&self) -> io::Result<Adb> {
        Adb::connect(self.config.cid, ADB_TIMEOUT)
    }

    /// Waits until Android has finished booting, then applies runtime settings.
    pub fn wait_ready(&mut self, timeout: Duration) -> io::Result<Duration> {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if !self.vm.is_running() {
                return Err(fail(format!(
                    "the virtual machine stopped during boot; see {}",
                    self.spec.dir.join("vmm.log").display()
                )));
            }
            if boot_completed(self.config.cid) {
                let took = start.elapsed();
                prepare_guest(&self.config)?;
                return Ok(took);
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Err(fail("Android did not finish booting in time"))
    }
}

pub fn boot_completed(cid: u32) -> bool {
    boot_state(cid).unwrap_or(false)
}

/// Whether Android has started. `PermissionDenied` means that it will never let us ask.
pub fn boot_state(cid: u32) -> io::Result<bool> {
    let o = Adb::connect(cid, Duration::from_secs(3))?.shell("getprop sys.boot_completed")?;
    Ok(o.text() == "1")
}

/// Parts that a lean Android goes without: radio hardware we don't have, device management, ads and test tools.
const PHONE_ONLY: &str = "com.android.nfc com.android.cellbroadcastreceiver \
    com.android.cellbroadcastreceiver.module com.android.cellbroadcastservice \
    com.android.imsserviceentitlement com.android.messaging com.android.healthconnect.controller \
    com.android.managedprovisioning com.android.adservices.api com.android.devicediagnostics \
    com.android.traceur com.android.ondevicepersonalization.services com.android.federatedcompute.services \
    com.android.bips com.android.printspooler com.android.dreams.basic com.android.se com.android.stk";

/// Applies the lean setting when it differs from what this instance has. Reversible at any time.
fn lean_script(on: bool) -> String {
    let (want, action) = if on {
        (1, "disable-user --user 0")
    } else {
        (0, "enable --user 0")
    };
    format!(
        "have=$(settings get global halcyon_lean); [ \"${{have#null}}\" = {want} ] || \
         {{ [ \"$have{want}\" = null0 ] || for p in {PHONE_ONLY}; do pm {action} $p; done; \
         settings put global halcyon_lean {want}; }} >/dev/null 2>&1; "
    )
}

/// Settings applied after each start: no lock screen, screen always on, host time zone.
pub fn prepare_guest(config: &Config) -> io::Result<()> {
    let mut script = String::from(
        "[ -d /sys/module/virtio_balloon ] || su 0 insmod /system_dlkm/lib/modules/virtio_balloon.ko; \
         locksettings set-disabled true; wm dismiss-keyguard; svc power stayon true; \
         settings put system screen_off_timeout 2147483647; ",
    );
    // There is no radio, and Android would restart the crashing service forever.
    script += "[ $(settings get global bluetooth_on) = 0 ] || \
        { cmd bluetooth_manager disable; settings put global bluetooth_on 0; } >/dev/null 2>&1; ";
    // Without a stored name and address, Android starts that service at every boot to ask for them.
    script += "[ $(settings get secure bluetooth_address) != null ] || \
        { settings put secure bluetooth_name Halcyon; \
        settings put secure bluetooth_address 02:00:00:00:00:01; \
        settings put secure bluetooth_addr_valid 1; } >/dev/null 2>&1; ";
    script += &lean_script(config.lean);
    // The PC powers the phone, so show a full battery.
    script += "cmd battery set level 100; cmd battery set status 5; ";
    if let Some(zone) = time_zone() {
        script += &format!("cmd alarm set-timezone {}; ", crate::adb::quote(&zone));
    }
    Adb::connect(config.cid, Duration::from_secs(60))?.shell(&script)?;
    Ok(())
}

/// Calls `report` with the app in front and the screen rotation (quarter turns) whenever they change.
/// Android's event log drives this, so an idle guest costs nothing. Returns when Android stops
/// or `report` returns false.
pub fn watch_screen(cid: u32, mut report: impl FnMut(&str, u8) -> bool) -> io::Result<()> {
    const SCRIPT: &str = "show() { dumpsys window displays | grep -oE 'mCurrentRotation=ROTATION_[0-9]+|mFocusedApp=.*' | tr '\\n' ' '; echo; }; \
        show; logcat -b events -v raw -T 1 -s configuration_changed wm_set_resumed_activity | \
        while read -r _; do show; done";
    let forever = Duration::from_secs(10 * 365 * 24 * 3600);
    let channel = Adb::connect(cid, forever)?.open(&format!("exec:{SCRIPT}"))?;
    let mut last = (String::new(), 0);
    for line in io::BufRead::lines(io::BufReader::new(channel)) {
        let now = parse_screen(&line?);
        if now != last {
            if !report(&now.0, now.1) {
                break;
            }
            last = now;
        }
    }
    Ok(())
}

/// `mFocusedApp=ActivityRecord{1 u0 package/.Activity t8} mCurrentRotation=ROTATION_90`
fn parse_screen(line: &str) -> (String, u8) {
    let app = line
        .split_whitespace()
        .find_map(|w| w.split_once('/'))
        .map_or("", |(p, _)| p);
    let turns = line
        .split_once("ROTATION_")
        .and_then(|(_, r)| r.split_whitespace().next()?.parse::<u16>().ok())
        .map_or(0, |deg| (deg / 90 % 4) as u8);
    (app.to_owned(), turns)
}

#[cfg(windows)]
fn time_zone() -> Option<String> {
    iana_time_zone::get_timezone()
        .ok()
        .or_else(|| zone_for(halcyon_vm::windows::utc_offset()))
}

/// A zone with this distance from UTC in minutes, when its name is unknown.
#[cfg(any(windows, test))]
fn zone_for(minutes: i32) -> Option<String> {
    Some(match minutes {
        -210 => "America/St_Johns".into(),
        210 => "Asia/Tehran".into(),
        270 => "Asia/Kabul".into(),
        330 => "Asia/Kolkata".into(),
        345 => "Asia/Kathmandu".into(),
        390 => "Asia/Yangon".into(),
        570 => "Australia/Darwin".into(),
        // These names count westwards.
        m if m % 60 == 0 && (-720..=840).contains(&m) => format!("Etc/GMT{:+}", -m / 60),
        _ => return None,
    })
}

#[cfg(not(windows))]
fn time_zone() -> Option<String> {
    let link = fs::read_link("/etc/localtime").ok()?;
    let zone = link.to_str()?.split_once("zoneinfo/")?.1.to_owned();
    Some(zone)
}

/// Copies the key storage, without which a copied data disk cannot be decrypted.
fn copy_keys(from: &Path, to: &Path) -> io::Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    fs::create_dir(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_file() {
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// Removes the files Halcyon itself puts into an instance folder, then the folder if nothing else is in it.
fn remove_instance_files(dir: &Path) -> io::Result<()> {
    let mut others = 0;
    for e in fs::read_dir(dir)? {
        let e = e?;
        let (name, is_dir) = (e.file_name(), e.file_type()?.is_dir());
        let name = name.to_string_lossy();
        match (&*name, is_dir) {
            ("audio" | KEYS, true) => fs::remove_dir_all(e.path())?,
            (
                "data.img" | "instance.conf" | "initrd" | "lock" | "vm.pid" | "thumb.png"
                | "thumb.part",
                false,
            ) => fs::remove_file(e.path())?,
            (n, false) if n.ends_with(".log") || n.starts_with("hvc") => fs::remove_file(e.path())?,
            _ => others += 1,
        }
    }
    if others > 0 {
        return Err(fail(format!(
            "the instance is deleted, but your own files in {} were kept",
            dir.display()
        )));
    }
    fs::remove_dir(dir)
}

/// Copies a disk without filling its holes; shares blocks when the file system can.
fn copy_sparse(from: &Path, to: &Path) -> io::Result<()> {
    use std::io::Write;
    let mut src = fs::File::open(from)?;
    let mut dst = fs::File::create_new(to)?;
    let len = src.metadata()?.len();
    halcyon_images::holes::set_len(&dst, len)?;
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{SeekFrom as S, seek};
        use std::io::{Read, Seek, SeekFrom};
        if rustix::fs::ioctl_ficlone(&dst, &src).is_ok() {
            return Ok(());
        }
        let mut at = 0;
        while let Ok(start) = seek(&src, S::Data(at)) {
            let end = seek(&src, S::Hole(start))?;
            src.seek(SeekFrom::Start(start))?;
            dst.seek(SeekFrom::Start(start))?;
            io::copy(&mut Read::by_ref(&mut src).take(end - start), &mut dst)?;
            at = end;
        }
    }
    #[cfg(not(target_os = "linux"))]
    halcyon_images::holes::copy(&mut src, &mut dst)?;
    dst.flush()?;
    dst.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_by_offset() {
        assert_eq!(zone_for(360).as_deref(), Some("Etc/GMT-6"));
        assert_eq!(zone_for(-300).as_deref(), Some("Etc/GMT+5"));
        assert_eq!(zone_for(0).as_deref(), Some("Etc/GMT+0"));
        assert_eq!(zone_for(330).as_deref(), Some("Asia/Kolkata"));
        assert_eq!(zone_for(7), None);
    }

    fn manager(tag: &str) -> Manager {
        let root = std::env::temp_dir().join(format!("halcyon-test-{tag}-{}", std::process::id()));
        let image = root.join("base/android-17");
        fs::create_dir_all(&image).unwrap();
        fs::write(image.join("system.img"), b"").unwrap();
        Manager::new(root.clone(), root.join("run")).unwrap()
    }

    #[test]
    fn life_cycle() {
        let m = manager("life");
        let small = Config {
            disk_gib: 4,
            ..Config::default()
        };
        m.create("one", small.clone()).unwrap();
        assert!(m.create("one", small.clone()).is_err());
        assert!(m.create("../x", small.clone()).is_err());
        assert!(
            m.create(
                "two",
                Config {
                    image: "missing".into(),
                    ..small
                }
            )
            .is_err()
        );
        m.clone_instance("one", "two").unwrap();
        assert_eq!(m.list().unwrap(), ["one", "two"]);
        assert_ne!(m.config("one").unwrap().cid, m.config("two").unwrap().cid);
        let (a, b) = (m.dir("one").join("data.img"), m.dir("two").join("data.img"));
        assert_eq!(
            fs::metadata(&a).unwrap().len(),
            fs::metadata(&b).unwrap().len()
        );
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            assert!(
                fs::metadata(&b).unwrap().blocks() * 512 < 1 << 20,
                "the copy stays sparse"
            );
        }
        assert!(m.delete("..").is_err());
        m.delete("one").unwrap();
        m.delete("two").unwrap();
        assert!(m.list().unwrap().is_empty());
        fs::remove_dir_all(m.root()).unwrap();
    }
}
