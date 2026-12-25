#!/usr/bin/env python3
"""List or copy out the files on a Xerox (Pilot) floppy image.

Inputs are the images xerox-floppy-to-xgv.py reads: ImageDisk (.imd) or
raw images of 6085/8010 floppies, or XGV-PC images.  Each file is a run
of pages after a marker page: a leader page (seal AAAA) that holds the
file's byte length (a Mesa LONG at byte 26) and name (length at byte 30,
characters from byte 34), then its data pages.

For example, Xerox's Standard Etherboot floppies (bitsavers
bits/Xerox/Services) hold the microcode, germs and boot files of the
8010, 6085 and 6085-2 Network Executive, Installer and diagnostics that
Drongo's "netexec" boot presets name. The Drongo Manager's File Manager
opens these floppies too, and copies their files to a file drawer.

Usage: xerox-floppy-files.py IMAGE [IMAGE ...]            (list)
       xerox-floppy-files.py IMAGE [IMAGE ...] -o OUTDIR  (copy out)
"""

from __future__ import annotations

import argparse
import importlib.util
import sys
from pathlib import Path

_spec = importlib.util.spec_from_file_location("xgv", Path(__file__).with_name("xerox-floppy-to-xgv.py"))
xgv = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(xgv)

NAME_MAX = 100


def files(vol: xgv.Volume) -> list[tuple[str, bytes]]:
    """[(name, contents)] of every file with a leader page."""
    found = []
    for marker, length, _tag in xgv.walk_markers(vol):
        if length < 1:
            continue
        leader = vol.pages.get(marker + 1)
        if leader is None or xgv.w(leader, 0) != xgv.LEADER_SEAL:
            continue
        size, name_len = xgv.lng(leader, 26), xgv.w(leader, 30)
        if name_len == 0 or name_len > NAME_MAX:
            print(f"{vol.name}: page {marker + 1}: leader name length {name_len}", file=sys.stderr)
            continue
        name = leader[34:34 + name_len].decode("ascii", "replace")
        if "/" in name or "\\" in name or name in (".", ".."):
            print(f"{vol.name}: skipping unsafe name {name!r}", file=sys.stderr)
            continue
        data_pages = length - 1
        if size > data_pages * xgv.PAGE:
            print(f"{vol.name}: {name}: {size} bytes will not fit {data_pages} pages", file=sys.stderr)
            continue
        data = b"".join(vol.page(p) for p in range(marker + 2, marker + 1 + length))
        found.append((name, data[:size]))
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("images", nargs="+", type=Path)
    ap.add_argument("-o", "--outdir", type=Path, help="copy the files here")
    args = ap.parse_args()
    if args.outdir:
        args.outdir.mkdir(parents=True, exist_ok=True)
    for image in args.images:
        for name, data in files(xgv.load(image)):
            print(f"{image.name}: {name} ({len(data)} bytes)")
            if args.outdir:
                (args.outdir / name).write_bytes(data)
    return 0


if __name__ == "__main__":
    sys.exit(main())
