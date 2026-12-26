# shellcheck shell=bash
# Source this: keeps build output, caches and temp files in .local/, and the toolchain too if it is there.
_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export HALCYON_ROOT="$_root"
if [ -d "$_root/.local/rustup" ]; then
  export RUSTUP_HOME="$_root/.local/rustup" CARGO_HOME="$_root/.local/cargo"
  export PATH="$CARGO_HOME/bin:$PATH"
fi
export CARGO_TARGET_DIR="$_root/.local/target" TMPDIR="$_root/.local/tmp"
export HALCYON_DATA="$_root/.local/data" QEMU_MODULE_DIR="$_root/.local/qemu-modules"
mkdir -p "$TMPDIR" "$HALCYON_DATA"
