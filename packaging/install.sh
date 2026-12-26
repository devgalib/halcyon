#!/bin/bash
# Installs Halcyon for the current user, without root. --remove undoes it; your Android data stays.
set -euo pipefail
cd "$(dirname "$0")"
base="$HOME/.local"
share="${XDG_DATA_HOME:-$base/share}"
files=("$base/bin/halcyon" "$share/applications/halcyon.desktop" "$share/icons/hicolor/scalable/apps/halcyon.svg")
if [ "${1:-}" = --remove ]; then
  rm -f "${files[@]}"
  echo "Removed. Your instances are still in $share/halcyon"
  exit
fi
install -Dm755 halcyon "${files[0]}"
install -Dm644 halcyon.svg "${files[2]}"
mkdir -p "$share/applications"
sed "s|^Exec=.*|Exec=\"${files[0]}\"|" halcyon.desktop > "${files[1]}"
echo "Installed. Open Halcyon from the menu, or run ${files[0]}"
"${files[0]}" check || true
