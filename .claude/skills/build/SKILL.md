---
name: build
description: Build, lint and test Halcyon for Linux and Windows
---

1. `source scripts/env.sh`
2. `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
3. `cargo build --release --workspace`
4. Windows: `cargo clippy --target x86_64-pc-windows-gnullvm --workspace -- -D warnings`, then `scripts/build-windows.sh`
