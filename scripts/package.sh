#!/bin/bash
# Makes the packages in .local/dist. Needs cargo-generate-rpm, ar, zip and what build-windows.sh needs.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/env.sh
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dist="$PWD/.local/dist"
mkdir -p "$dist"
work=$(mktemp -d "$TMPDIR/package.XXXXXX")
trap 'rm -r "${work:?}"' EXIT
bin="$CARGO_TARGET_DIR/release"

cargo build --release --locked -p halcyon
scripts/licenses.py > "$bin/THIRD-PARTY.txt"
strip -o "$bin/halcyon-stripped" "$bin/halcyon"
docs=(README.md LICENSE NOTICE docs/USER_GUIDE.md "$bin/THIRD-PARTY.txt")

# Any Linux
name="halcyon-$version-linux-x86_64"
mkdir "$work/$name"
install -m755 "$bin/halcyon-stripped" "$work/$name/halcyon"
cp "${docs[@]}" packaging/{install.sh,halcyon.svg,halcyon.png,halcyon.desktop} crates/app/assets/NotoSans-LICENSE.txt "$work/$name/"
tar -C "$work" --owner=0 --group=0 -czf "$dist/$name.tar.gz" "$name"

# Fedora and relatives; the contents are listed in crates/app/Cargo.toml
cargo generate-rpm -p crates/app --target-dir "$CARGO_TARGET_DIR" -o "$dist/halcyon-$version-1.x86_64.rpm"

# Debian, Ubuntu and relatives
root="$work/deb"
install -Dm755 "$bin/halcyon-stripped" "$root/usr/bin/halcyon"
install -Dm644 packaging/halcyon.desktop "$root/usr/share/applications/halcyon.desktop"
install -Dm644 packaging/halcyon.svg "$root/usr/share/icons/hicolor/scalable/apps/halcyon.svg"
install -Dm644 packaging/halcyon.png "$root/usr/share/icons/hicolor/256x256/apps/halcyon.png"
install -Dm644 -t "$root/usr/share/doc/halcyon" "${docs[@]}"
cat LICENSE crates/app/assets/NotoSans-LICENSE.txt > "$root/usr/share/doc/halcyon/copyright"
mkdir "$work/control"
cat > "$work/control/control" <<C
Package: halcyon
Version: $version
Architecture: amd64
Maintainer: Halcyon contributors <86350811+devgalib@users.noreply.github.com>
Homepage: https://github.com/devgalib/halcyon
Installed-Size: $(du -sk "$root" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libasound2 | libasound2t64, libudev1, libdrm2, libvulkan1, passt, curl
Recommends: mesa-vulkan-drivers, ffmpeg
Section: otherosfs
Priority: optional
Description: Android emulator
 Runs Android apps and games in a virtual machine with hardware virtualization.
C
echo 2.0 > "$work/debian-binary"
tar -C "$work/control" --owner=0 --group=0 -czf "$work/control.tar.gz" ./control
tar -C "$root" --owner=0 --group=0 -czf "$work/data.tar.gz" ./usr
deb="$dist/halcyon_${version}_amd64.deb"
rm -f "$deb"
(cd "$work" && ar rcD "$deb" debian-binary control.tar.gz data.tar.gz)

# Windows
scripts/build-windows.sh --locked > /dev/null
name="halcyon-$version-windows-x86_64"
mkdir "$work/$name"
scripts/licenses.py x86_64-pc-windows-gnullvm > "$work/$name/THIRD-PARTY.txt"
.local/llvm-mingw/bin/x86_64-w64-mingw32-strip -o "$work/$name/halcyon.exe" \
  "$CARGO_TARGET_DIR/x86_64-pc-windows-gnullvm/release/halcyon.exe"
cp README.md LICENSE NOTICE docs/USER_GUIDE.md crates/app/assets/NotoSans-LICENSE.txt "$work/$name/"
rm -f "$dist/$name.zip"
(cd "$work" && zip -qr "$dist/$name.zip" "$name")

cd "$dist"
sha256sum halcyon*"$version"* > SHA256SUMS
ls -l
