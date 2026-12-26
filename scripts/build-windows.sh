#!/bin/bash
# Builds halcyon.exe on Linux. Needs llvm-mingw (github.com/mstorsjo/llvm-mingw) in .local/llvm-mingw
# and `rustup target add x86_64-pc-windows-gnullvm`.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
target=x86_64-pc-windows-gnullvm
export PATH="$PWD/.local/llvm-mingw/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
# The icon that Explorer shows.
x86_64-w64-mingw32-windres -I packaging packaging/halcyon.rc -O coff -o "$TMPDIR/halcyon-icon.o"
# Static runtime, so that halcyon.exe needs no extra DLL.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS="-Ctarget-feature=+crt-static -Clink-arg=$TMPDIR/halcyon-icon.o"
cargo build --release --target $target -p halcyon "$@"
ls -l "$CARGO_TARGET_DIR/$target/release/halcyon.exe"
