# User guide

## Install
**Linux** (x86-64, glibc 2.35 or later: Fedora 36, Ubuntu 22.04, Debian 12 and newer)
- Fedora: `sudo dnf install ./halcyon-0.1.0-1.x86_64.rpm`
- Debian, Ubuntu: `sudo apt install ./halcyon_0.1.0_amd64.deb`
- Others: unpack `halcyon-0.1.0-linux-x86_64.tar.gz`, install `passt` and `curl`, run `./install.sh`
  (installs for your user only; `./install.sh --remove` undoes it).

**Windows** (untested on real Windows)
1. Unzip `halcyon-0.1.0-windows-x86_64.zip`.
2. In "Turn Windows features on or off", turn on "Windows Hypervisor Platform" and restart.
3. Install QEMU for Windows (linked from qemu.org) into its usual folder.
4. Start `halcyon.exe`.

Then open **Setup check**. It names everything that is missing and how to fix it.

## First start
1. **Android versions**: choose one and press Install. The first one downloads 2.0 to 2.3 GB from
   Google's Android build server, later ones less, and checks it. The download continues where it stopped.
2. **Instances → New**, then **Start**. The first start takes about 15 to 25 seconds, later ones less.

| Version | Graphics on Linux | Choose it for |
|---|---|---|
| Android 17 | GPU | Everything, unless an app is 32-bit |
| Android 14 | Software, about 30 FPS | 32-bit x86 apps |

## Instance settings
Click an instance to change it. Changes apply at the next start.
- **Eco in background**: a window without focus gives memory back and uses at most two processor threads.
- **Lean Android**: turns off phone-only services such as calls and messages. Reversible.
- **GPU graphics**: turn it off only if the picture is wrong.
- **Clone** copies an instance with its apps. **Delete** cannot be undone.

## In the Android window
| Action | How |
|---|---|
| Install an app | Drop an `.apk` file on the window |
| Send a file | Drop it on the window; it goes to Android's Download folder |
| Get files back | **Files** copies Android's Download folder to `shared/<instance>` in the data folder |
| Clipboard | Shared when you enter or leave the window; **Paste** types it |
| Screenshot, recording | **Photo**, **Record** (recording needs `ffmpeg`) |
| Rotate, full screen | **Rotate**, **Full** or F11 |
| Speed and memory display | **Stats** or F9 |
| Sound on or off | F7 |
| Mouse look on or off | F8 |
| Key mapping on or off | F10 |

## Key mapping
1. Open the app or game, press **Keys**.
2. Choose **Tap**, **Stick** (W A S D), **Aim** (mouse look) or **Swipe**, and click the screen there.
3. Press the key, mouse button or gamepad button to use. Drag a marker to move it; **Delete** removes it.
4. Press **Save**. The profile loads by itself whenever that app is in front.

Without a profile, a gamepad's buttons act as Android's arrow, OK and Back keys.

## Macros
**Macro** starts and ends a recording of touches; **Play** repeats it.

## Where things are
Data folder: `~/.local/share/halcyon` on Linux, `%LOCALAPPDATA%\Halcyon` on Windows. Set `HALCYON_DATA`
to move it, for example to a bigger drive. It holds instances, Android versions, `screenshots`,
`recordings`, `shared` and `profiles`. Removing the program leaves this folder; delete it yourself.

## Command line
Everything also works without the window: `halcyon help`.

## If something goes wrong
- An instance does not start: open Setup check, then read `window.log` and `vmm.log` in
  `instances/<name>` in the data folder. `halcyon set <name> debug_log=true` adds Android's own log.
- The PC becomes slow: close programs or lower the instance's memory.
- An app will not install: it is probably ARM-only, or needs a newer Android version.
