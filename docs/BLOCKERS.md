# Blockers and known limits

| Blocker | Effect | What would clear it |
|---|---|---|
| No Windows PC here | Unit tests pass on GitHub's Windows computers, but Android was only started under Wine with Linux's QEMU. Hypervisor Platform, sound, GPU and speed on real Windows are **untested** | A Windows 10 or 11 PC |
| `sudo` needs a password | Waydroid could not be installed for a comparison; packages were not installed system-wide | The owner installs them |
| No gamepad, and no right to simulate one | Gamepad support is written but **untested** | A gamepad |
| Android 14's graphics driver does not work with the current gfxstream host | Android 14 draws in software, about 30 FPS | A matching gfxstream build |
| QEMU for Windows has no GPU path for these Android images | Software graphics on Windows, speed not measured | gfxstream in QEMU for Windows |
| No free ARM translation | ARM-only apps do not run | None known that is allowed to be shipped |
| On Google's public build server I found Cuttlefish phone images only for Android 14 and 17 | Versions offered: 17 and 14 | Building Android from source |
| Google's terms for its Android image with Play (read on 2026-12-26, not accepted) allow use "solely for testing applications" and forbid copying, modifying or passing it on (3.1, 3.8) | No Play Store, and it cannot become the default for everyday phones; F-Droid instead | An agreement with Google. For testing apps only, the owner may accept the terms: file `gsi_gms_x86_64-exp-CP4A.261205.010-16984108-2736f161.zip` on developer.android.com, same build as our Android 17. Whether it boots here is untested |
| Android Studio's Play Store images are under the Android SDK license: use "solely to develop applications", no modifying or redistributing (3.1, 3.4; read on 2026-12-26) | They cannot be Halcyon's default for the public either | An agreement with Google |
| Once in 11 first starts of an added image, Android asked for a restart after 15 s; the reason was not caught | Halcyon now starts it again by itself | Read `kernel-before.log` when it happens |

Sound can have a few gaps of some milliseconds while the PC is very busy (seen in one of five test runs).

Also not checked: setting up the modern look through QEMU or on Windows (a phone set up with crosvm was started with QEMU and looked right), sound by ear (a test tone was measured at the PC's audio output instead), the download of an Android version by the
program itself from Google's server (tested with the same files from a local copy), dropping files from a
real file manager (tested through `halcyon ctl drop`), other graphics cards than AMD. The packages
install on Ubuntu 24.04, Debian 12 and Fedora (tested on GitHub), but Android was only started on Fedora.
