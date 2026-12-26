# Developer guide

## Build
Needs Rust (stable), a C linker, and the headers of ALSA and udev (`alsa-lib-devel systemd-devel` or
`libasound2-dev libudev-dev`).

    source scripts/env.sh        # optional: keeps build output and data in .local/
    cargo build --release --workspace
    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    scripts/build-windows.sh     # halcyon.exe, cross-compiled; the script says what it needs
    scripts/package.sh           # packages in .local/dist

## Crates
| Crate | Job |
|---|---|
| `app` | Command line, manager window, Android window, drawing, sound, gamepads |
| `core` | Instances, settings, downloads, adb protocol, clipboard, power saving, local IPC |
| `vm` | `Backend` and `Vm` traits; `crosvm` (Linux), `qemu` (Windows); sensors, key storage, sound devices |
| `display` | Receives frames: a small Wayland compositor (crosvm) and a VNC receiver (QEMU) |
| `input` | Touch and keyboard events, key mapping, macros |
| `images` | Android images: sparse files, partition table, boot ramdisk and settings |
| `bench` | `halcyon-bench [version] [runs]` prints a Markdown table |

UI and core use only the traits in `vm`.

## How a start works
1. `images` once merges the downloaded partitions into one read-only `system.img` for all instances.
2. Each start writes a fresh `initrd` with the instance's boot settings. `data.img` is sparse.
3. The backend starts the monitor process, which ends together with ours.
4. Frames arrive in shared memory and are uploaded to the GPU once. The newest frame wins.
5. Touch and keys go straight to the virtual input device.
6. adb (vsock on Linux, a local port with QEMU) is used only for setup, files, apps and clipboard.

The frame and input paths must not allocate, block or wait for a lock held by slow work.

## Testing
- `HALCYON_BACKEND=qemu` runs the Windows path on Linux with KVM.
- `scripts/test/desktop.sh` opens a private desktop on display `:77`; `scripts/test/xinput.py` sends real
  mouse and key events there and refuses any other display.
- `halcyon ctl <name> shot file.png`, `stats`, `touch`, `press`, `drop` control an open window.
- `scripts/test/mirror.py` serves downloads locally; use it with `HALCYON_MIRROR`.
- Windows program under Wine: build `scripts/test/qemu-launcher.rs` for Windows, set `HALCYON_QEMU` to it,
  and `QEMU_SCRIPT` and `QEMU_DONE` as it describes.

Facts learned about the guest are in [PROGRESS.md](PROGRESS.md), reasons for choices in
[DECISIONS.md](DECISIONS.md).

## Adding an Android version
Add an entry to `VERSIONS` in `crates/core/src/catalog.rs` with address, size and SHA-256 of an official
Cuttlefish x86-64 image, then test start, rotation, clipboard, sound and app installation.

## GitHub
| Workflow | What it does |
|---|---|
| `ci.yml` | Format, lint and tests on Linux and Windows; checks workflows and scripts |
| `security.yml` | Known problems and licenses of libraries (`deny.toml`), CodeQL; also every Monday |
| `packages.yml` | Builds all packages when packaging changes, or by hand; they are in the run's artifacts |
| `release.yml` | Publishes a release when a tag is pushed |

GitHub's computers cannot start Android here, so start a phone yourself before a release.

## Make a release
1. Set `version` in `Cargo.toml` and run `cargo check`, so that `Cargo.lock` follows.
2. In `CHANGELOG.md`, move the changes under the new version with its date.
3. Start a new phone with each Android version.
4. Commit, then `git tag v0.2.0 && git push origin main v0.2.0`.
