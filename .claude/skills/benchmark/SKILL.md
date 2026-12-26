---
name: benchmark
description: Measure start time, memory, processor, frame rate and disk use
---

1. Close heavy programs. `source scripts/env.sh`, build release.
2. Run `$CARGO_TARGET_DIR/release/halcyon-bench android-17 5` on the private desktop (see boot-test).
3. It uses its own temporary instance `bench-tmp` and prints a Markdown table.
4. Put the numbers in `docs/BENCHMARKS.md`, including misses, with date and PC.
