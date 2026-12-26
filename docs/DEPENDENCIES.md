# Dependencies

Programs we start, never linked into ours:

| Program | Why | License | Where it comes from |
|---|---|---|---|
| crosvm with gfxstream | Virtual machine and GPU on Linux | BSD-3-Clause, Apache-2.0 | Downloaded from ci.android.com |
| secure_env | Key storage for Android 14 | Apache-2.0 | Same download |
| QEMU | Virtual machine on Windows | GPL-2.0 | Installed by the user |
| Android (Cuttlefish images) | The system itself | Apache-2.0, GPL-2.0 kernel, others | Downloaded from ci.android.com |
| passt | Internet for Android without root (Linux) | GPL-2.0-or-later, BSD-3-Clause | Linux distribution |
| curl | Downloads with resume | curl (MIT-like) | System |
| Lawnchair 16 beta 1 | Modern home screen in Android | Apache-2.0, GPL-3.0 | Downloaded from its GitHub releases |
| Lawnicons 2.19 | Matching icons | Apache-2.0 | Downloaded from its GitHub releases |
| F-Droid | App store | GPL-3.0-or-later | Downloaded from f-droid.org |
| Fennec F-Droid | Browser | MPL-2.0 | Downloaded from f-droid.org |
| Fossify Gallery, Calendar, Clock, Calculator, Music Player | Everyday apps | GPL-3.0 | Downloaded from f-droid.org |
| ffmpeg | Screen recording, optional | LGPL-2.1 or GPL | System |
| kdialog or zenity | Window to choose a file, optional (Linux) | GPL-2.0-or-later, LGPL-2.1-or-later | System |

Rust libraries:

| Library | Why | License |
|---|---|---|
| winit | Windows and input events | Apache-2.0 |
| wgpu | GPU drawing (Vulkan, D3D12) | MIT or Apache-2.0 |
| cosmic-text | Font shaping | MIT or Apache-2.0 |
| zeno | Draws icon shapes | MIT or Apache-2.0 |
| pollster | Waits for wgpu's start-up calls | MIT or Apache-2.0 |
| bytemuck | Safe views of vertex data | Zlib, Apache-2.0 or MIT |
| png | Screenshots and icon | MIT or Apache-2.0 |
| cpal | Sound output and input (Linux) | Apache-2.0 |
| gilrs | Gamepads | Apache-2.0 or MIT |
| arboard | PC clipboard | MIT or Apache-2.0 |
| wayland-server, wayland-protocols | Receives crosvm's frames | MIT |
| vsock | Connection to the guest (Linux) | Apache-2.0 |
| rustix | Linux system calls | Apache-2.0 or MIT |
| windows-sys | Windows system calls | MIT or Apache-2.0 |
| iana-time-zone | Time zone name (Windows) | MIT or Apache-2.0 |
| flate2, tar, zip | Unpack downloads | MIT or Apache-2.0; zip: MIT |
| sha2 | Checks downloads, partition table checksums | MIT or Apache-2.0 |

Bundled: Google Material Icons as path text (`crates/app/src/icons.rs`), Apache-2.0; our own wallpaper (`packaging/wallpaper.jpg`).
Bundled: Noto Sans Regular (`crates/app/assets`), SIL Open Font License 1.1.
Build tools: llvm-mingw (Windows program), cargo-generate-rpm (MIT), ImageMagick (icon files).
Packages contain `THIRD-PARTY.txt` with the license texts of all libraries, made by `scripts/licenses.py`.
