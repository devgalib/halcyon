//! The modern look: a current home screen, icons, wallpaper, colours and everyday apps.
//!
//! Google's test images only carry Android's plain sample apps. These replacements are free software,
//! downloaded from their makers once per PC and set up once per instance.
use crate::adb::Adb;
use crate::catalog::{Download, Progress, download};
use crate::config::Config;
use crate::manager::Manager;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Raise this when the script changes in a way that existing instances should get.
const VERSION: u32 = 1;

macro_rules! fdroid {
    ($file:literal, $size:literal, $sum:literal) => {
        Download {
            url: concat!("https://f-droid.org/repo/", $file),
            file: $file,
            size: $size,
            sha256: $sum,
        }
    };
}

pub const APPS: [(&str, Download); 9] = [
    (
        "app.lawnchair",
        Download {
            url: "https://github.com/LawnchairLauncher/lawnchair/releases/download/v16.0.0-beta1.0/Lawnchair.16.0.0.Beta.1.0.apk",
            file: "Lawnchair.16.0.0.Beta.1.0.apk",
            size: 18_066_488,
            sha256: "e5c44a649933e3f65da89996885bf81ae084b5c9aa77edd25d436a941653b078",
        },
    ),
    (
        "app.lawnchair.lawnicons",
        Download {
            url: "https://github.com/LawnchairLauncher/lawnicons/releases/download/v2.19.0/Lawnicons.2.19.0.apk",
            file: "Lawnicons.2.19.0.apk",
            size: 18_700_742,
            sha256: "5ed67a0338c207bd0f8c44392dedbae8d0449fef5c8d773a202451d42bbd8cdd",
        },
    ),
    (
        "org.fdroid.fdroid",
        fdroid!(
            "org.fdroid.fdroid_2000053.apk",
            12_774_751,
            "dac55a0d17b1edf7e7286b48cfbd70c7c52fbb32a00af062c68830a437c47959"
        ),
    ),
    (
        "org.mozilla.fennec_fdroid",
        fdroid!(
            "org.mozilla.fennec_fdroid_1620010.apk",
            139_666_265,
            "db36895287647b4cb5be10e6da534d47a82e42fabf251533a235ae19263632c4"
        ),
    ),
    (
        "org.fossify.gallery",
        fdroid!(
            "org.fossify.gallery_50.apk",
            38_543_199,
            "2d330eda61579d2ae499bc2accab6e4d6bb77de96d2877ff90e481fac96e1b76"
        ),
    ),
    (
        "org.fossify.calendar",
        fdroid!(
            "org.fossify.calendar_25.apk",
            8_228_441,
            "2825816d0a972bd85eb289e556221293fadecfd3179a4a2531bde6f89c6f0238"
        ),
    ),
    (
        "org.fossify.clock",
        fdroid!(
            "org.fossify.clock_10.apk",
            9_110_265,
            "43cf9f0ec45f1f1ff2df47286622e5b8f3acedaeb07b7f7641b5243dbedca079"
        ),
    ),
    (
        "org.fossify.math",
        fdroid!(
            "org.fossify.math_10.apk",
            7_047_681,
            "7c5443c22d6d62c67dfe80df33ea9161ff0fa440f92590bcb45d7008b57613ed"
        ),
    ),
    (
        "org.fossify.musicplayer",
        fdroid!(
            "org.fossify.musicplayer_19.apk",
            11_115_855,
            "bdc2adc4e75399838eebda71b53906902ab7db2df8674d9f8700bb85b17c7b92"
        ),
    ),
];

/// Plain sample apps that the modern ones replace, and test tools nobody needs on the home screen.
const REPLACED: &str = "com.android.quicksearchbox com.android.threadnetwork.demoapp \
    org.chromium.webview_shell com.android.dialer com.android.messaging com.android.calendar \
    com.android.deskclock com.android.gallery3d com.android.contacts";

const WALLPAPER: &[u8] = include_bytes!("../../../packaging/wallpaper.jpg");

/// The app files, downloaded when missing. They stay on the PC for the next instance.
pub fn apps(m: &Manager, progress: &mut Progress) -> io::Result<Vec<(&'static str, PathBuf)>> {
    let dir = m.root().join("apps");
    std::fs::create_dir_all(&dir)?;
    let all: u64 = APPS.iter().map(|a| a.1.size).sum();
    let mut before = 0;
    let mut files = Vec::new();
    for (package, d) in &APPS {
        let file = download(d, &dir, &mut |_, percent| {
            let have = before + d.size * u64::from(percent) / 100;
            progress("Downloading apps", (have * 100 / all) as u32)
        })?;
        before += d.size;
        files.push((*package, file));
    }
    Ok(files)
}

/// Brings the instance to the look its settings ask for. Quick when nothing has to change.
pub fn apply(m: &Manager, config: &Config, progress: &mut Progress) -> io::Result<()> {
    // An image the user added keeps its own home screen and apps.
    if crate::catalog::like(m, &config.image).is_some() {
        return Ok(());
    }
    let sh = |command: &str| -> io::Result<String> {
        Ok(Adb::connect(config.cid, Duration::from_secs(120))?
            .shell(command)?
            .text()
            .to_owned())
    };
    let have = sh("settings get global halcyon_look")?;
    if !config.modern {
        if !matches!(have.as_str(), "null" | "0") {
            sh(&plain_script())?;
        }
        return Ok(());
    }
    if have == VERSION.to_string() {
        return Ok(());
    }
    let files = apps(m, progress)?;
    let installed = sh("pm list packages")?;
    for (i, (package, file)) in files.iter().enumerate() {
        progress("Installing apps", (i * 100 / files.len()) as u32);
        if installed.lines().any(|l| l == format!("package:{package}")) {
            continue;
        }
        Adb::install(config.cid, Duration::from_secs(120), file)?;
    }
    progress("Arranging the home screen", 100);
    push(config, WALLPAPER, "wallpaper")?;
    push(config, &launcher_settings(), "look.pb")?;
    push(config, script().as_bytes(), "look.sh")?;
    let said = sh("su 0 sh /data/local/tmp/look.sh 2>&1")?;
    if !said.ends_with("look ready") {
        return Err(io::Error::other(format!(
            "the modern look could not be set up: {}",
            said.lines().last().unwrap_or("no answer")
        )));
    }
    // Android reads wallpaper, colours and icons again when its user interface restarts.
    sh("su 0 sh -c 'stop; start'")?;
    // On a busy PC a connection can hang meanwhile, so each try is short and the last step repeats.
    let short = |command: &str| {
        Adb::connect(config.cid, Duration::from_secs(8))?
            .shell(command)
            .map(|o| o.text().to_owned())
    };
    let done = format!(
        "cmd package set-home-activity --user 0 app.lawnchair/.LawnchairLauncher; input keyevent HOME; \
         cmd statusbar set-tiles dark,rotation,dnd,screenrecord,night; \
         settings put global halcyon_look {VERSION}; settings get global halcyon_look"
    );
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(240) {
        std::thread::sleep(Duration::from_millis(300));
        // Restarting this early, Android can forget the home screen, and it adds its own tiles again.
        if short("getprop init.svc.bootanim; getprop sys.boot_completed")
            .is_ok_and(|t| t == "stopped\n1")
            && short(&done).is_ok_and(|t| t.ends_with(&VERSION.to_string()))
        {
            return crate::manager::prepare_guest(config);
        }
    }
    Err(io::Error::other(
        "Android did not come back after the new look was set up; restart it",
    ))
}

fn push(config: &Config, data: &[u8], name: &str) -> io::Result<()> {
    let file = std::env::temp_dir().join(format!("halcyon-{}-{name}", config.cid));
    std::fs::write(&file, data)?;
    let result = Adb::connect(config.cid, Duration::from_secs(30))
        .and_then(|a| a.push(&file, &format!("/data/local/tmp/{name}")));
    let _ = std::fs::remove_file(file);
    result
}

/// Undoes the look but keeps the apps, so nothing of the user's gets lost.
fn plain_script() -> String {
    format!(
        "for p in {REPLACED}; do pm enable --user 0 $p; done >/dev/null 2>&1; \
         cmd overlay disable com.android.internal.display.cutout.emulation.hole; \
         cmd package set-home-activity --user 0 com.android.launcher3/.uioverrides.QuickstepLauncher; \
         settings put global halcyon_look 0; input keyevent HOME"
    )
}

/// Home screen: package, label, container (-101 dock, -100 desktop), column, row.
const LAYOUT: [(&str, &str, i32, u32, u32); 8] = [
    ("org.mozilla.fennec_fdroid", "Browser", -101, 0, 0),
    ("org.fdroid.fdroid", "F-Droid", -101, 1, 0),
    ("org.fossify.gallery", "Gallery", -101, 2, 0),
    ("com.android.settings", "Settings", -101, 3, 0),
    ("org.fossify.clock", "Clock", -100, 0, 5),
    ("org.fossify.calendar", "Calendar", -100, 1, 5),
    ("org.fossify.math", "Calculator", -100, 2, 5),
    ("org.fossify.musicplayer", "Music", -100, 3, 5),
];

fn script() -> String {
    let mut s = format!("REPLACED='{REPLACED}'\n");
    s += r#"
D=/data/data/app.lawnchair
for p in $REPLACED; do pm disable-user --user 0 $p; done >/dev/null 2>&1
cmd overlay enable-exclusive --category com.android.internal.systemui.navbar.gestural
settings put secure navigation_mode 2
# A camera hole and the taller status bar of current phones, which clears our rounded corners.
cmd overlay enable-exclusive --category com.android.internal.display.cutout.emulation.hole
cmd uimode night yes >/dev/null
settings put secure theme_customization_overlay_packages '{"android.theme.customization.system_palette":"3F6BFF","android.theme.customization.accent_color":"3F6BFF","android.theme.customization.color_source":"preset","android.theme.customization.theme_style":"VIBRANT"}'
settings put secure icon_blacklist rotate,headset,ethernet
cmd role add-role-holder --user 0 android.app.role.BROWSER org.mozilla.fennec_fdroid
cmd notification allow_listener app.lawnchair/com.android.launcher3.notification.NotificationListener
cmd package set-home-activity --user 0 app.lawnchair/.LawnchairLauncher
input keyevent HOME
# The home screen creates its database when it first runs.
n=0
# Asking for a missing database would create an empty one, so look at the file first.
while ! { [ -s $D/databases/launcher_6_4_4.db ] && sqlite3 $D/databases/launcher_6_4_4.db 'select count(*) from favorites' >/dev/null 2>&1; }; do
  n=$((n+1)); [ $n -gt 100 ] && { echo 'the home screen did not start'; exit 1; }
  am start -n app.lawnchair/.LawnchairLauncher >/dev/null 2>&1; sleep 0.3
done
sleep 1
am force-stop app.lawnchair
U=$(stat -c %U $D)
P=$D/shared_prefs/com.android.launcher3.prefs.xml
sed -i -e '/name="\(themed_icons\|drawer_themed_icons\|pref_add_icon_to_home\)"/d' -e 's|</map>|<boolean name="themed_icons" value="true" /><boolean name="drawer_themed_icons" value="true" /><boolean name="pref_add_icon_to_home" value="false" /></map>|' $P
mkdir -p $D/files/datastore
cp /data/local/tmp/look.pb $D/files/datastore/preferences.preferences_pb
chown -R $U:$U $D/files $P
restorecon -R $D/files $D/shared_prefs
app() {
  a=$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER $1 | tail -1)
  case $a in */.*) a=${a%%/*}/${a%%/*}${a#*/};; */*) ;; *) return;; esac
  echo "insert into favorites(_id,title,intent,container,screen,cellX,cellY,spanX,spanY,itemType,appWidgetId) values($2,'$3','#Intent;action=android.intent.action.MAIN;category=android.intent.category.LAUNCHER;launchFlags=0x10200000;package=$1;component=$a;end',$4,$5,$6,$7,1,1,0,-1);"
}
{
echo 'delete from favorites;'
"#;
    for (i, (package, label, container, x, y)) in LAYOUT.into_iter().enumerate() {
        // In the dock, the screen number is the place.
        let screen = if container == -101 { x } else { 0 };
        s += &format!(
            "app {package} {} {label} {container} {screen} {x} {y}\n",
            i + 1
        );
    }
    s += r#"} > /data/local/tmp/look.sql
sqlite3 $D/databases/launcher_6_4_4.db < /data/local/tmp/look.sql || exit 1
W=/data/system/users/0/wallpaper_orig
cp /data/local/tmp/wallpaper $W && chown system:system $W && chmod 600 $W && restorecon $W
rm -f /data/local/tmp/look.sql /data/local/tmp/look.pb /data/local/tmp/wallpaper /data/local/tmp/look.sh
echo look ready
"#;
    s
}

/// The launcher's own settings in Android's DataStore format (a protocol buffer map).
fn launcher_settings() -> Vec<u8> {
    fn field(tag: u8, data: &[u8]) -> Vec<u8> {
        let n = data.len();
        let mut v = vec![tag];
        // Lengths take seven bits per byte; everything here is far below two bytes' worth.
        if n < 128 {
            v.push(n as u8);
        } else {
            v.extend([(n & 127) as u8 | 128, (n >> 7) as u8]);
        }
        v.extend(data);
        v
    }
    let mut out = Vec::new();
    let mut put = |key: &str, value: &[u8]| {
        let entry = [field(0x0a, key.as_bytes()), field(0x12, value)].concat();
        out.extend(field(0x0a, &entry));
    };
    for key in [
        "enable_smartspace_now_playing",
        "enable_smartspace_battery_status",
        "enable_smartspace_onboarding",
    ] {
        put(key, &[0x08, 0]);
    }
    // The launcher and its icons are not apps to open; long-press the home screen for settings.
    let hidden: Vec<u8> = [
        "app.lawnchair/app.lawnchair.LawnchairLauncher#0",
        "app.lawnchair.lawnicons/app.lawnchair.lawnicons.MainActivity#0",
    ]
    .iter()
    .flat_map(|app| field(0x0a, app.as_bytes()))
    .collect();
    put("hidden-app-set", &field(0x32, &hidden));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_settings_are_a_map_of_false() {
        let v = launcher_settings();
        let key = b"enable_smartspace_now_playing";
        assert_eq!(v[0], 0x0a);
        assert_eq!(v[1] as usize, key.len() + 6);
        assert_eq!(&v[4..4 + key.len()], key);
        assert_eq!(&v[4 + key.len()..8 + key.len()], [0x12, 2, 0x08, 0]);
    }

    #[test]
    fn layout_uses_known_apps() {
        for (package, ..) in LAYOUT {
            assert!(
                package == "com.android.settings" || APPS.iter().any(|a| a.0 == package),
                "{package}"
            );
        }
    }
}
