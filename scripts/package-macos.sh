#!/bin/bash
# Build dist/Dunnock.app (universal: Apple silicon and Intel) with the ROMs in
# Contents/Resources/roms, and dist/dunnock-LABEL-macos-universal.tar.gz of it.
# Usage: scripts/package-macos.sh [LABEL]   (default: the version in Cargo.toml)
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$target"
  cargo build --locked --release --target "$target" --bin dunnock
done
version=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
label=${1:-$version}
app="$PWD/dist/Dunnock.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create target/aarch64-apple-darwin/release/dunnock target/x86_64-apple-darwin/release/dunnock -output "$app/Contents/MacOS/dunnock"
cp packaging/icon.icns "$app/Contents/Resources/icon.icns"
cp -R roms "$app/Contents/Resources/roms"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>dunnock</string>
<key>CFBundleIdentifier</key><string>io.iblowmymind.dunnock</string>
<key>CFBundleName</key><string>Dunnock</string>
<key>CFBundleDisplayName</key><string>Dunnock</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleIconFile</key><string>icon.icns</string>
<key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
# tar keeps the executable mode and the bundle layout through a CI download.
tar -czf "dist/dunnock-$label-macos-universal.tar.gz" -C dist 'Dunnock.app'
echo "Built $app"
