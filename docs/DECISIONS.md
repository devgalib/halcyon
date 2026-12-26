# Decisions

1. **Everything lives in the project folder.** Toolchain, caches, build output and images are in `.local/`, ignored by git. `scripts/env.sh` sets the paths.
2. **Rust from Fedora's signed `rustup` package**, unpacked without root into `.local/`; the toolchain is installed by rustup. The home drive had no Rust and still has none.
3. **D-Bus display for the embedded screen.** QEMU's documented interface hands frames over as dma-bufs (Linux) or shared D3D11 textures (Windows), and also carries multitouch, keyboard, audio and clipboard. The missing `ui-dbus.so` comes from Fedora's `qemu-ui-dbus` package matching the installed 10.2.2 build, loaded through `QEMU_MODULE_DIR`.
4. **Android image: official Cuttlefish `aosp_cf_x86_64_only_phone-userdebug`, build 17174557**, from ci.android.com. Building Android from source is ruled out by disk space and RAM.
5. **Downloads go through Chrome**, which saves to the home drive; files are then moved to the data drive. Chrome's own settings are left alone.
6. **VMM choice on Linux (crosvm or QEMU) is open** until both have been tried with the Android image.
