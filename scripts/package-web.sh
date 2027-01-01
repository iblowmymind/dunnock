#!/usr/bin/env bash
# Build Dunnock for web pages into target/web: copy that folder to a web server.
# Needs: rustup target add wasm32-wasip1, zip.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --locked --package dunnock-web --target wasm32-wasip1 --profile web

out=target/web
rm -rf "$out"
mkdir -p "$out"
cp target/wasm32-wasip1/web/dunnock_web.wasm "$out/dunnock.wasm"
cp web/{dunnock,worker,emulator,files,machine}.js web/embed.html "$out"
cp -R web/example "$out/example"
zip -q -r -X "$out/roms.zip" roms
echo "$out"
