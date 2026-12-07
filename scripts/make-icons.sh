#!/usr/bin/env bash
# Regenerate packaging/icon.{png,ico,icns} and icon-256.png from packaging/icon.svg.
# Needs rsvg-convert (or pass a rendered 1024 px PNG as $1) and Python with Pillow.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -n "${1:-}" ]; then
  cp "$1" packaging/icon.png
else
  rsvg-convert -w 1024 -h 1024 packaging/icon.svg -o packaging/icon.png
fi
python3 - <<'PY'
from PIL import Image
import io, struct

im = Image.open('packaging/icon.png').convert('RGBA')
if im.size != (1024, 1024):
    raise SystemExit(f'packaging/icon.png must be 1024x1024, got {im.size[0]}x{im.size[1]}')

im.save('packaging/icon.png', optimize=True, compress_level=9)
im.resize((256, 256), Image.LANCZOS).save('packaging/icon-256.png', optimize=True, compress_level=9)  # the running window's icon
im.save('packaging/icon.ico', sizes=[(s, s) for s in (16, 24, 32, 48, 64, 128, 256)])

# macOS bitmap icons use a 1024 px canvas with an approximately 824 px
# visible rounded-rectangle plate centred in it. Without this transparent
# gutter the Dock icon looks substantially oversized next to system icons.
mac = Image.new('RGBA', (1024, 1024), (0, 0, 0, 0))
plate = im.resize((824, 824), Image.LANCZOS)
mac.paste(plate, (100, 100), plate)

# Same ten representations Apple iconutil writes for a modern .iconset:
# 16/32/128/256/512 pt at 1x and 2x. Several entries intentionally repeat
# pixel dimensions because their type codes encode different point sizes.
entries = [
    ('icp4', 16), ('icp5', 32),
    ('ic11', 32), ('ic12', 64),
    ('ic07', 128), ('ic13', 256),
    ('ic08', 256), ('ic14', 512),
    ('ic09', 512), ('ic10', 1024),
]
chunks = b''
for tag, size in entries:
    b = io.BytesIO()
    mac.resize((size, size), Image.LANCZOS).save(b, 'PNG', optimize=True, compress_level=9)
    d = b.getvalue()
    chunks += tag.encode() + struct.pack('>I', len(d) + 8) + d
open('packaging/icon.icns', 'wb').write(b'icns' + struct.pack('>I', len(chunks) + 8) + chunks)
PY
