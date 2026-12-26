# Progress

Resume: `cd /datadrive/projects/emulator && source scripts/env.sh`, then read this file.

- [x] M1 system check, Rust on the data drive, project skeleton
- [x] M2 Android 17 (API 37, build 17174557) boots from the command line in crosvm with gfxstream on the Radeon GPU.
      `sys.boot_completed` after about 18 s wall time on a fresh data disk (one run). Command: `scripts/boot-crosvm.sh t2`,
      plus a helper answering the sensor console (`hvc18`); without it the system server never finishes booting.
- [ ] M3 Rust core (in progress)

## Guest facts worth knowing
- `androidboot.boot_devices` in boot configuration is split on spaces: write `a, b`, not `a,b`.
- Images with several APEX variants need one selected by `androidboot.vendor.apex.<name>` (composer, keymint, gatekeeper, camera).
- The lights service aborts without `vsock_lights_cid`/`vsock_lights_port`; Thread aborts without `openthread_node_id`.
- `hvc2` is logcat, `hvc18` sensor control, `hvc19` sensor data. Sensor messages: `u32 command, u32 length, payload`;
  the guest sends `list-sensors` and expects a decimal bitmask.
