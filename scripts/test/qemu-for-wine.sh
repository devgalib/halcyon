#!/bin/bash
# Lets halcyon.exe under Wine use this PC's QEMU: turns Windows paths and options into Linux ones.
args=()
for a in "$@"; do
  a="${a//Z:\\/\/}"; a="${a//\\//}"
  case "$a" in whpx) a=kvm;; max) a=host;; dsound,*) a="none,${a#dsound,}";; esac
  args+=("$a")
done
unset LD_PRELOAD LD_LIBRARY_PATH
# Wine cannot wait for Linux programs, so the launcher waits for this file.
trap 'echo "done" > "$QEMU_DONE"' EXIT
/usr/bin/qemu-system-x86_64 "${args[@]}"
