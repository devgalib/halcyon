# Decisions

1. **Everything lives in the project folder.** Toolchain, caches, build output and images are in `.local/`, ignored by git. `scripts/env.sh` sets the paths.
2. **Rust from Fedora's signed `rustup` package**, unpacked without root into `.local/`; the toolchain is installed by rustup. The home drive had no Rust and still has none.
3. **D-Bus display is reserved for the QEMU backend (Windows).** QEMU's documented interface hands frames over as shared D3D11 textures on Windows and dma-bufs on Linux. `ui-dbus.so` from Fedora's `qemu-ui-dbus` loads here, so that path can be tested on Linux too.
4. **Android image: official Cuttlefish `aosp_cf_x86_64_only_phone-userdebug`, build 17174557**, from ci.android.com. Building Android from source is ruled out by disk space and RAM.
5. **Downloads go through Chrome**, which saves to the home drive; files are then moved to the data drive. Chrome's own settings are left alone.
6. **crosvm with gfxstream on Linux.** The Android 17 image contains only gfxstream (`ranchu`), ANGLE and software GPU drivers, and no Mesa, so QEMU's virgl/venus cannot drive it. crosvm comes prebuilt in the image's official host package.
7. **Direct kernel boot, no bootloader.** Our code combines the ramdisks, appends the boot configuration and writes the GPT disks. The official `launch_cvd` was tried and rejected this PC.
8. **Two disks per instance:** a shared read-only system disk and a small sparse writable disk (misc, frp, metadata, userdata). Android formats the writable one on first boot.
9. **adb over vsock**, which needs neither root nor guest networking.
