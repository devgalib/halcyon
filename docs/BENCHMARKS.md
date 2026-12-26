# Benchmarks

Measured on 2026-12-26 with `halcyon-bench` on the PC in [SYSTEM.md](SYSTEM.md) (Ryzen 5 5600G, integrated
graphics, SATA SSD, 13.5 GB RAM). Instance: 1280x720, 4 CPUs, 3 GB, crosvm backend. Processor: 100% is one
core of twelve threads. The desktop and other programs were running.

| | Target | Android 17 (GPU) | Android 14 (software) |
|---|---|---|---|
| First start of a new instance | under 20 s | 15.1 s | **22.1 s, missed** |
| Later starts, average (range) | under 20 s | 7.6 s (7.2 to 8.0), 5 runs | 12.9 s (12.3 to 13.6), 3 runs |
| Stop | | 2.4 s | 3.7 s |
| Idle memory, everything included | under 2 GB | 1784 MiB | 1670 MiB |
| Idle processor | | 6% | 3% |
| Disk: version + program + instance | under 4 GB | 2209 + 73 + 139 MB | 1466 + 73 + 412 MB |
| Scrolling, limit 60 FPS: average, lowest second | 60 | 59, 59 | **31, 23: missed** |
| Scrolling, limit 120 FPS | | 114, 102 | 31 |
| Scrolling, limit 240 FPS | | 163, 104 | 31 |
| Longest gap between frames | | 34 to 57 ms | **about 412 ms** |
| Processor while scrolling at 60 | | 133% | 128 to 142% |

Another first start of Android 17, in the final check with less free memory, took 20.4 s, just over the target.

"Scrolling" is a list in Android's own Settings, not a game. No game was measured.

## QEMU path (used on Windows)
On Linux with KVM, Android 17 needed 16.0 s to start in a new instance; under Wine 10.4 s for a later start.
Graphics are software drawn, so expect clearly less than on Linux. Scrolling speed was not measured there,
and nothing was measured on Windows.

## Other emulators
No comparison was possible: Waydroid needs administrator rights to install, BlueStacks and MSI App Player
have no Linux version, and Google's emulator is not on this PC. So nothing here says that Halcyon is faster
than another emulator.

## What made the difference
| Change | Effect |
|---|---|
| Memory given back 25 s after start | 3.1 to 1.8 GB (Android 14) |
| Lean Android | Android's memory in use 893 to 686 MB |
| Eco mode | 1497 MB for a background window; at most two processor threads |
| Only the needed files of the VM package | 1.2 GB to 70 MB of disk |

## Not done
- **KSM** (sharing equal memory between instances): Android's kernel lacks it, and turning it on for the
  host needs administrator rights.
- **Zero-copy display**: crosvm hands frames over in shared memory, so each frame is copied to the GPU once.
- zram is active in Android by default.
