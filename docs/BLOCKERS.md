# Blockers and known limits

| Blocker | Effect | What would clear it |
|---|---|---|
| No Windows PC here | The Windows program was only run under Wine with Linux's QEMU. Hypervisor Platform, sound, GPU and speed on real Windows are **untested** | A Windows 10 or 11 PC |
| `sudo` needs a password | Waydroid could not be installed for a comparison; packages were not installed system-wide | The owner installs them |
| No gamepad, and no right to simulate one | Gamepad support is written but **untested** | A gamepad |
| Android 14's graphics driver does not work with the current gfxstream host | Android 14 draws in software, about 30 FPS | A matching gfxstream build |
| QEMU for Windows has no GPU path for these Android images | Software graphics on Windows, speed not measured | gfxstream in QEMU for Windows |
| No free ARM translation | ARM-only apps do not run | None known that is allowed to be shipped |
| On Google's public build server I found Cuttlefish phone images only for Android 14 and 17 | Versions offered: 17 and 14 | Building Android from source |

Sound can have a few gaps of some milliseconds while the PC is very busy (seen in one of five test runs).

Also not checked: sound by ear (a test tone was measured at the PC's audio output instead), the download of an Android version by the
program itself from Google's server (tested with the same files from a local copy), dropping files from a
real file manager (tested through `halcyon ctl drop`), other graphics cards than AMD, and the `.deb` package
on Debian or Ubuntu.
