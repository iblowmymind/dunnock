#!/usr/bin/env bash
# Regenerate packaging/icon.{ico,icns} from packaging/icon.png (1024 px), or
# from the square PNG passed as $1, which replaces it. Needs Python with Pillow.
# The icon is the one eframe gives a window by default, so the packaged icon
# and the running window's match.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ -n "${1:-}" ]; then python3 -c 'import sys; from PIL import Image; Image.open(sys.argv[1]).convert("RGBA").resize((1024, 1024), Image.LANCZOS).save("packaging/icon.png")' "$1"; fi
python3 - <<'PY'
from PIL import Image
import io, struct
im = Image.open('packaging/icon.png').convert('RGBA')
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
