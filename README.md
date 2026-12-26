<div align="center">

<img src="packaging/halcyon.svg" width="96" alt="">

# Halcyon

**An open-source Android emulator for PCs, written in Rust.**

[![CI](https://github.com/devgalib/halcyon/actions/workflows/ci.yml/badge.svg)](https://github.com/devgalib/halcyon/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/devgalib/halcyon?include_prereleases&label=release)](https://github.com/devgalib/halcyon/releases)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)

[Download](https://github.com/devgalib/halcyon/releases) ·
[User guide](docs/USER_GUIDE.md) ·
[Known limits](docs/BLOCKERS.md) ·
[Contribute](CONTRIBUTING.md)

<img src="docs/images/phones.png" width="860" alt="The Halcyon window with four phones and the settings of one">

</div>

Android runs in a virtual machine with hardware virtualization and, on Linux, draws with your graphics card.
No ads, no account, no tracking.

> [!NOTE]
> Halcyon is young. It was developed and tested on one Linux PC. Reports from other PCs help most:
> [tell us how it runs on yours](https://github.com/devgalib/halcyon/issues/new?template=device_report.yml).

## Features
- A modern Android out of the box: current home screen, themed icons, dark theme, wallpaper and everyday apps, all free software
- Several phones at once, each with its own Android version, processor, memory, screen and speed limit
- Key mapping with one profile per app, gamepads, macros
- Drag and drop for apps and files, shared clipboard, sound, internet
- Screenshots, screen recording, performance overlay, eco mode for background windows
- Your own Android system image (GSI), if you have one

<img src="docs/images/phone.png" width="300" align="right" alt="Android 17 in a Halcyon window">

## What works where
| | Linux | Windows 10 and 11 |
|---|---|---|
| State | Tested on Fedora 44 with AMD graphics | Compiles and runs under Wine; **untested on real Windows** |
| Graphics | GPU for Android 17, software for Android 14 | Software |
| Virtual machine | crosvm on KVM | QEMU on Windows Hypervisor Platform |

Good to know before you start:
- **ARM-only apps do not run.** These Android images are for x86-64 and contain no ARM translation.
- **Google Play is not included**, because Google licenses it. F-Droid is the app store, and you can drop APK files on the window.

## Install
You need an x86-64 PC with virtualization turned on in the BIOS, 8 GB of memory and about 10 GB of free disk space.

Get the file for your system from the [releases](https://github.com/devgalib/halcyon/releases):

| System | File | Install |
|---|---|---|
| Fedora | `.rpm` | `sudo dnf install ./halcyon-*.rpm` |
| Debian, Ubuntu | `.deb` | `sudo apt install ./halcyon_*.deb` |
| Other Linux | `linux-x86_64.tar.gz` | unpack, run `./install.sh` |
| Windows | `windows-x86_64.zip` | see the [user guide](docs/USER_GUIDE.md#install) |

Open Halcyon, look at **PC check**, install a version under **Android versions**, and make a **New phone**.
Android itself is downloaded from Google's public build server when you choose it (2.0 to 2.3 GB).

## Build it yourself
```sh
# Fedora: sudo dnf install alsa-lib-devel systemd-devel
# Debian, Ubuntu: sudo apt install libasound2-dev libudev-dev
git clone https://github.com/devgalib/halcyon
cd halcyon
cargo run --release -p halcyon
```
More in the [developer guide](docs/DEVELOPER_GUIDE.md).

## Documentation
| | |
|---|---|
| [User guide](docs/USER_GUIDE.md) | Installing, settings, key mapping, problems |
| [Developer guide](docs/DEVELOPER_GUIDE.md) | How it is built, crates, testing |
| [Decisions](docs/DECISIONS.md) | Why things are the way they are |
| [Benchmarks](docs/BENCHMARKS.md) | Measured numbers, including the missed targets |
| [Known limits](docs/BLOCKERS.md) | What does not work, and what is untested |
| [Privacy](docs/PRIVACY.md) | What Halcyon connects to |

## Help and contributing
Questions and ideas go to [Discussions](https://github.com/devgalib/halcyon/discussions), bugs to
[Issues](https://github.com/devgalib/halcyon/issues). [CONTRIBUTING.md](CONTRIBUTING.md) explains how to send a change.
Please report security problems [privately](SECURITY.md).

## License
[Apache-2.0](LICENSE). Libraries and programs that Halcyon uses are listed in [DEPENDENCIES.md](docs/DEPENDENCIES.md).

Android and Google Play are trademarks of Google LLC. Halcyon is not connected to or endorsed by Google.
