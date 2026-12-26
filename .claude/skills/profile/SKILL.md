---
name: profile
description: Find out where time or memory goes before optimizing
---

1. `$H ctl <name> stats`: FPS, worst frame, processor and memory of window plus virtual machine.
2. Processor: `perf record -g -p <pid> -- sleep 10`, then `perf report`; `top -H -p <pid>` shows threads.
3. Memory: `/proc/<pid>/smaps_rollup` on the host; `$H shell <name> dumpsys meminfo -s` in Android.
4. Start time: `kernel.log` in the instance folder has time stamps (`debug_log=true`).
5. Change one thing, repeat with halcyon-bench, keep it only if the numbers improve.
