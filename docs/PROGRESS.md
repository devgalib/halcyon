# Progress

Resume: `source scripts/env.sh`, then read this file.

- [x] M1 to M9: Linux version complete, see [BENCHMARKS.md](BENCHMARKS.md)
- [x] M10 Windows: builds, runs under Wine; untested on real Windows
- [x] M11 packages (`scripts/package.sh`), guides
- [x] Modern look: home screen, icons, apps, new windows, correct colours
- [x] Own Android images (GSI): tested with `aosp_x86_64-img-17174556.zip`. Untested: Android 17 images, real locked images, sparse images
- [x] Public repository, checks on GitHub, release workflow

What is untested or limited: [BLOCKERS.md](BLOCKERS.md).

Ideas for later: more tests on other graphics cards, a GPU path on Windows.

## Guest facts worth knowing
- crosvm's sound file is not a ring: it is written once from start to end, then sound is lost. Hence the huge sparse file.
- `androidboot.boot_devices` in boot configuration is split on spaces: write `a, b`, not `a,b`.
- Images with several APEX variants need one selected by `androidboot.vendor.apex.<name>` (composer, keymint, gatekeeper, camera).
- The lights service aborts without `vsock_lights_cid`/`vsock_lights_port`; Thread aborts without `openthread_node_id`.
- `hvc2` is logcat, `hvc18` sensor control, `hvc19` sensor data. Sensor messages: `u32 command, u32 length, payload`;
  the guest sends `list-sensors` and expects a decimal bitmask.
