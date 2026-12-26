# Source this: keeps the toolchain, build output, caches and temp files on the data drive.
_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export HALCYON_ROOT="$_root"
export RUSTUP_HOME="$_root/.local/rustup" CARGO_HOME="$_root/.local/cargo"
export CARGO_TARGET_DIR="$_root/.local/target" TMPDIR="$_root/.local/tmp"
export HALCYON_DATA="$_root/.local/data" QEMU_MODULE_DIR="$_root/.local/qemu-modules"
export PATH="$CARGO_HOME/bin:$PATH"
mkdir -p "$TMPDIR" "$HALCYON_DATA"
