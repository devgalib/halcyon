# Decisions

1. **Everything lives in the project folder.** Toolchain, caches, build output and images are in `.local/`, ignored by git. `scripts/env.sh` sets the paths.
2. **Rust from Fedora's signed `rustup` package**, unpacked without root into `.local/`; the toolchain is installed by rustup. The home drive had no Rust and still has none.
3. **D-Bus display is reserved for the QEMU backend (Windows).** QEMU's documented interface hands frames over as shared D3D11 textures on Windows and dma-bufs on Linux. `ui-dbus.so` from Fedora's `qemu-ui-dbus` loads here, so that path can be tested on Linux too.
4. **Android image: official Cuttlefish `aosp_cf_x86_64_only_phone-userdebug`, build 17174557**, from ci.android.com. Building Android from source is ruled out by disk space and RAM.
5. **Only official sources** are used for downloads, during development too.
6. **crosvm with gfxstream on Linux.** The Android 17 image contains only gfxstream (`ranchu`), ANGLE and software GPU drivers, and no Mesa, so QEMU's virgl/venus cannot drive it. crosvm comes prebuilt in the image's official host package.
7. **Direct kernel boot, no bootloader.** Our code combines the ramdisks, appends the boot configuration and writes the GPT disks. The official `launch_cvd` was tried and rejected this PC.
8. **Two disks per instance:** a shared read-only system disk and a small sparse writable disk (misc, frp, metadata, userdata). Android formats the writable one on first boot.
9. **adb over vsock**, which needs neither root nor guest networking.
10. **QEMU with VNC on Windows, replacing decision 3.** No ready-made crosvm for Windows was found. VNC is a standard part of QEMU, while the D-Bus display is an optional module. QEMU connects to us, so no port is open to others.
11. **Android 14 draws in software.** Its GPU driver fails with the current gfxstream host, and older hosts failed too.
12. **Android 14 is not offered on Windows**, because it needs a key storage service that exists only for Linux.
13. **Slim tools.** Of the 1.2 GB AOSP host package only the programs and libraries in a fixed list are kept.
14. **Lean Android is on by default** and only disables phone-only packages, which can be undone.
15. **Eco mode limits host threads** instead of switching off guest processors, which froze Android.
16. **`HALCYON_MIRROR`** can replace the download server. Checksums still apply.
17. **The network card keeps its name** through the official property `ro.vendor.disable_rename_eth0`, added to the ramdisk.
18. **llvm-mingw cross-compiles `halcyon.exe`**, with a static runtime, so users need no extra DLLs.
19. **Noto Sans is bundled** as a fallback for PCs without fonts.
20. **No ARM translation.** The known ones are proprietary.
21. **The modern look is downloaded, not bundled.** Its apps are GPL, MPL and Apache-2.0 programs from F-Droid and GitHub with fixed checksums. Setup runs once per instance, as root in the guest, and restarts Android's interface.
22. **Red and blue are exchanged on our side.** Android writes red first into a screen it declares blue-first; its `display_framebuffer_format` setting changes nothing.
23. **APKs are copied, then installed.** Streaming a 140 MB file into Android 14's installer hung.
24. **Phones are 1080x2400 by default**, with rounded corners, and Android's own camera-hole layout keeps the clock clear of them.
25. **Icons are Google's Material Icons as path text**, drawn once into the glyph atlas by `zeno`, which cosmic-text already uses.
26. **No Google Play in the public version.** Both official sources of images with Play allow only app testing or development. F-Droid is the default store.
27. **People can add their own system image.** Halcyon copies an installed version, puts the new system into `super`, removes the old `system`, `system_ext` and `product`, and turns off verified boot in the copy's `vbmeta`, as Google's instructions for generic images do. Nothing is downloaded or included.
28. **A restart that Android asks for starts the phone again** in a fresh process, at most twice before it is ready. `kernel-before.log` keeps the reason.
29. **No tracking.** Firebase was considered: its analytics library is for phones and websites, and people expect none in such a program. GitHub counts downloads.
30. **Releases are built on GitHub** on Ubuntu 22.04, the oldest supported system, with checksums and proof of origin. Actions are pinned to commits.
