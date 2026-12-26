# User guide

## Install
**Linux** (x86-64: Fedora, Ubuntu 24.04, Debian 12 and newer; others need glibc 2.35 and `passt`, which Ubuntu 22.04 does not offer)
- Fedora: `sudo dnf install ./halcyon-0.1.0-1.x86_64.rpm`
- Debian, Ubuntu: `sudo apt install ./halcyon_0.1.0_amd64.deb`
- Others: unpack `halcyon-0.1.0-linux-x86_64.tar.gz`, install `passt` and `curl`, run `./install.sh`
  (installs for your user only; `./install.sh --remove` undoes it).

**Windows** (untested on real Windows)
1. Unzip `halcyon-0.1.0-windows-x86_64.zip`.
2. In "Turn Windows features on or off", turn on "Windows Hypervisor Platform" and restart.
3. Install QEMU for Windows (linked from qemu.org) into its usual folder.
4. Start `halcyon.exe`.

Then open **PC check**. It names everything that is missing and how to fix it.

## First start
1. **Android versions**: choose one and press Install. The first one downloads 2.0 to 2.3 GB from
   Google's Android build server, later ones less, and checks it. The download continues where it stopped.
2. **My phones → New phone**, then **Start**. The very first start takes about a minute, because it also sets up
   the modern look; later ones take about 10 seconds.

## The modern look
Google's test images carry only Android's plain sample apps. On the first start, Halcyon replaces them with a
current home screen (Lawnchair), matching icons, a dark theme, a wallpaper and everyday apps: Fennec (Firefox),
F-Droid, and Fossify Gallery, Calendar, Clock, Calculator and Music. All are free software. The 263 MB are
downloaded once per PC from F-Droid and the makers' GitHub pages, and checked.

Phones made with an earlier version get it at their next start; their own apps and data stay. To go back, turn
off **Modern look** and start the phone again. Home screen settings: long-press an empty spot.

**There is no Google Play.** Google licenses it, so Halcyon cannot include it. F-Droid is the app store, and APK
files can be dropped on the window.

## Use your own Android image
**Android versions → Choose file** adds a generic system image (GSI) that you already have, as a zip for x86_64.
Halcyon combines it with an installed Android of the same or an older version, so install that first. Then make a
new phone and choose `my-android` as its Android version. It keeps its own home screen and apps.

- Tested with Google's plain Android 14 image. Images with Google Play are untested.
- Every image has its own terms of use. Google's image with Play may only be used for testing apps.
- Locked images ("user" builds) show and take input, but the clipboard, app installs by dropping, screenshots of
  the phone alone and automatic key profiles do not work.
- Without the window: `halcyon import-android <name> <file.zip>`.

| Version | Graphics on Linux | Choose it for |
|---|---|---|
| Android 17 | GPU | Everything, unless an app is 32-bit |
| Android 14 | Software, about 30 FPS; use the screen "Phone, light" | 32-bit x86 apps |

## Phone settings
Click a phone to change it. Changes apply at the next start.
- **Save power in background**: a window without focus gives memory back and uses at most two processor threads.
- **Without phone-only parts**: turns off phone-only services such as calls and messages. Reversible.
- **GPU graphics**: turn it off only if the picture is wrong.
- **Zoom**: more dpi means larger text and buttons.
- The two buttons at the top copy the phone with its apps, or delete it, which cannot be undone.

## In the Android window
Point at a button on the right to read what it does. The names below are those hints.

| Action | How |
|---|---|
| Install an app | Drop an `.apk` file on the window |
| Send a file | Drop it on the window; it goes to Android's Download folder |
| Get files back | **Get files from Android** copies Android's Download folder to `shared/<instance>` in the data folder |
| Clipboard | Shared when you enter or leave the window; **Paste text from this PC** types it |
| Screenshot, recording | **Take a screenshot**, **Record a video** (recording needs `ffmpeg`) |
| Restart | Use Android's own power menu |
| Rotate, full screen | **Turn the screen**, **Full screen** or F11 |
| Speed and memory display | **Speed and memory** or F9 |
| Sound on or off | F7 |
| Mouse look on or off | F8 |
| Key mapping on or off | F10 |

## Key mapping
1. Open the app or game, press **Set up game keys**.
2. Choose **Tap**, **Stick** (W A S D), **Aim** (mouse look) or **Swipe**, and click the screen there.
3. Press the key, mouse button or gamepad button to use. Drag a marker to move it; **Delete** removes it.
4. Press **Save the keys**. The profile loads by itself whenever that app is in front.

Without a profile, a gamepad's buttons act as Android's arrow, OK and Back keys.

## Macros
**Record a macro** starts and ends a recording of touches; **Play the macro** repeats it.

## Where things are
Data folder: `~/.local/share/halcyon` on Linux, `%LOCALAPPDATA%\Halcyon` on Windows. Set `HALCYON_DATA`
to move it, for example to a bigger drive. It holds instances, Android versions, `screenshots`,
`recordings`, `shared` and `profiles`. Removing the program leaves this folder; delete it yourself.

## Command line
Everything also works without the window: `halcyon help`.

## If something goes wrong
- A phone does not start: open PC check, then read `window.log` and `vmm.log` in
  `instances/<name>` in the data folder. `halcyon set <name> debug_log=true` adds Android's own log.
- The modern look is missing: it needs the internet once. Start the phone again when it is there.
- The PC becomes slow: close programs or lower the instance's memory.
- An app will not install: it is probably ARM-only, or needs a newer Android version.
