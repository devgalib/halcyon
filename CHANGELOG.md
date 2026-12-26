# Changelog

Follows [Keep a Changelog](https://keepachangelog.com) and [Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.1.1] - 2026-12-27

### Fixed
- Phones crashed while starting when Halcyon was opened from the app menu ("Too many open files")
- "Bluetooth keeps stopping" no longer appears; a new phone may still show it once, at its very first start
- The Halcyon window shows the real logo, and the taskbar and app menu show it right after installing

## [0.1.0] - 2026-12-27
First public version.

### Added
- Android 17 with GPU graphics and Android 14 with software graphics on Linux (crosvm on KVM)
- Windows version (QEMU on Windows Hypervisor Platform), untested on real Windows
- Several phones with their own settings; copy and delete
- Modern look: home screen, themed icons, dark theme and everyday apps, all free software
- Key mapping, gamepads, macros, mouse look
- Shared clipboard, drag and drop, sound, internet, screenshots and recording
- Your own Android system image (GSI)
- Packages for Fedora, Debian and Ubuntu, other Linux, and Windows

[Unreleased]: https://github.com/devgalib/halcyon/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/devgalib/halcyon/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/devgalib/halcyon/releases/tag/v0.1.0
