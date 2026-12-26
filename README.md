# Halcyon

An open-source Android emulator for PCs, written in Rust. Android runs in a virtual machine with
hardware virtualization and, on Linux, draws with your graphics card.

- A modern Android out of the box: current home screen, themed icons, dark theme, wallpaper and everyday apps, all free software
- Several instances at once, each with its own Android version, processor, memory, screen and speed limit
- Key mapping with one profile per app, gamepads, macros
- Drag and drop for apps and files, shared clipboard, sound, internet
- Screenshots, screen recording, performance overlay, eco mode for background windows

| | Linux | Windows 10 and 11 |
|---|---|---|
| State | Tested on one PC (Fedora 44, AMD graphics) | Compiles and runs under Wine; **untested on real Windows** |
| Graphics | GPU for Android 17, software for Android 14 | Software |
| Virtual machine | crosvm on KVM | QEMU on Windows Hypervisor Platform |

ARM-only apps do not run: these Android images are for x86-64 and contain no ARM translation.
Google Play is not included; you can add your own Android system image.

Read the [user guide](docs/USER_GUIDE.md), the [developer guide](docs/DEVELOPER_GUIDE.md), the
[benchmarks](docs/BENCHMARKS.md) and the [known limits](docs/BLOCKERS.md).

License: Apache-2.0. Android is a trademark of Google LLC; this project is not connected to Google.
