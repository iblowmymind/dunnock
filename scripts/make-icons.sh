#!/usr/bin/env bash
# Regenerate packaging/icon.{png,ico,icns} and icon-256.png from packaging/icon.svg.
# Needs rsvg-convert (or pass a rendered 1024 px PNG as $1) and Python with Pillow.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -n "${1:-}" ]; then cp "$1" packaging/icon.png; else rsvg-convert -w 1024 -h 1024 packaging/icon.svg -o packaging/icon.png; fi
python3 - <<'PY'
from PIL import Image
import io, struct
im = Image.open('packaging/icon.png').convert('RGBA')
im.resize((256, 256), Image.LANCZOS).save('packaging/icon-256.png')  # the running window's icon
im.save('packaging/icon.ico', sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])
entries = [('icp4', 16), ('icp5', 32), ('icp6', 64), ('ic07', 128), ('ic08', 256), ('ic09', 512), ('ic10', 1024), ('ic11', 32), ('ic12', 64), ('ic13', 256), ('ic14', 512)]
chunks = b''
for tag, size in entries:
    b = io.BytesIO()
    im.resize((size, size), Image.LANCZOS).save(b, 'PNG')
    d = b.getvalue()
    chunks += tag.encode() + struct.pack('>I', len(d) + 8) + d
open('packaging/icon.icns', 'wb').write(b'icns' + struct.pack('>I', len(chunks) + 8) + chunks)
PY
