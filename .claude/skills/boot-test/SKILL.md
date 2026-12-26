---
name: boot-test
description: Boot a test instance on the private desktop and check it
---

1. `source scripts/env.sh`; build release. `H=$CARGO_TARGET_DIR/release/halcyon`
2. `scripts/test/desktop.sh` in the background opens display `:77`. Never send input to another display.
3. `DISPLAY=:77 WAYLAND_DISPLAY= $H view <name>` in the background; wait for "ready in" in its output.
4. Input: `DISPLAY=:77 scripts/test/xinput.py focus <name>`, then `click`, `drag`, `key`, `rel`.
5. Look at it: `$H ctl <name> shot file.png`, `$H ctl <name> stats`.
6. Always end with `$H stop <name>`. `HALCYON_BACKEND=qemu` tests the Windows path.
