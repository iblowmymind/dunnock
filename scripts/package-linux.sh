#!/bin/bash
# Build dist/dunnock-LABEL-ARCH.AppImage with the ROMs inside
# (usr/share/dunnock/roms, which Dunnock finds next to its executable).
# Usage: scripts/package-linux.sh [LABEL]   (default: the version in Cargo.toml)
set -euo pipefail
cd "$(dirname "$0")/.."
arch=$(uname -m)
case "$arch" in x86_64|aarch64) ;; *) echo "Unsupported AppImage architecture: $arch" >&2; exit 1;; esac
cargo build --locked --release --bin dunnock
version=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
label=${1:-$version}
mkdir -p dist target/packaging
appdir="$PWD/target/packaging/AppDir-$arch"
rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/dunnock" "$appdir/usr/share/doc/dunnock"
cp target/release/dunnock "$appdir/usr/bin/dunnock"
cp -R roms "$appdir/usr/share/dunnock/roms"
cp README.md "$appdir/usr/share/doc/dunnock/"
cp packaging/dunnock.desktop "$appdir/dunnock.desktop"
# linuxdeploy rejects the 1024 px icon; give it a 512 px one.
python3 -c 'from PIL import Image; Image.open("packaging/icon.png").resize((512, 512), Image.LANCZOS).save("'"$appdir"'/dunnock.png")' 2>/dev/null \
  || convert packaging/icon.png -resize 512x512 "$appdir/dunnock.png"
tool="${LINUXDEPLOY:-$PWD/target/packaging/linuxdeploy-$arch.AppImage}"
if [ ! -f "$tool" ]; then
  curl --fail --location --retry 3 "https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-$arch.AppImage" -o "$tool"
fi
chmod +x "$tool"
export ARCH="$arch" VERSION="$label" OUTPUT="$PWD/dist/dunnock-$label-$arch.AppImage"
# No FUSE or privileged mounts are needed on CI.
export APPIMAGE_EXTRACT_AND_RUN=1
"$tool" --appdir "$appdir" --executable "$appdir/usr/bin/dunnock" --desktop-file "$appdir/dunnock.desktop" --icon-file "$appdir/dunnock.png" --output appimage
test -s "$OUTPUT"
chmod +x "$OUTPUT"
echo "Built $OUTPUT"
