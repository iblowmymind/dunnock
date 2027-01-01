#!/usr/bin/env bash
# Build Dunnock for web pages into target/web, and dist/dunnock-LABEL-web.zip
# of it: one folder, dunnock, to put on a web server. The ROMs are in it as in
# the other packages; disks are not.
# Needs: rustup target add wasm32-wasip1, zip.
# Usage: scripts/package-web.sh [LABEL]   (default: the version in Cargo.toml)
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --locked --package dunnock-web --target wasm32-wasip1 --profile web
version=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
label=${1:-$version}

out=target/web
rm -rf "$out"
mkdir -p "$out"
cp target/wasm32-wasip1/web/dunnock_web.wasm "$out/dunnock.wasm"
cp web/{dunnock,worker,emulator,files,machine}.js web/embed.html "$out"
# Only what the repository has of the example: a disk tried there stays out.
git ls-files -z web/example | while IFS= read -r -d '' file; do
  mkdir -p "$out/$(dirname "${file#web/}")"
  cp "$file" "$out/${file#web/}"
done
git ls-files roms | zip -q -X "$out/roms.zip" -@

package="$PWD/dist/dunnock-$label-web.zip"
staging=target/packaging/web
rm -rf "$staging" "$package"
mkdir -p "$staging" dist
cp -R "$out" "$staging/dunnock"
(cd "$staging" && zip -q -r -X "$package" dunnock)
echo "Built $package"
