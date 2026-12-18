#!/usr/bin/env python3
"""Convert a Xerox (Pilot) floppy image to the XGV-PC 3.5" 1.44 MB layout.

Inputs: ImageDisk (.imd) or raw images of 6085/8010 5.25" DSDD (360 kB, FM
track 0 head 0 of 16x128, MFM head 1 of 16x256, then 9x512), 8" DSDD
(26-sector track 0, then 15x512), or an existing XGV-PC image (18x512).

Output: raw 1,474,560-byte image, 80 cylinders x 2 heads x 18 x 512, laid
out like the genuine XGV-PC 3.2 distribution floppies:

* cylinder 0 is the IBM-style label track (ERMAP/VOL1/HDR1/DDR1 records)
  taken verbatim from a genuine XGV-PC template image; sector 9 (byte
  4096) holds the Xerox "sector nine" header, whose first 128 bytes are
  the source's sector nine with only the geometry and the file-list page
  rewritten;
* the Pilot volume (marker pages, file list, leader pages, data) is copied
  page for page starting at cylinder 1 (page 37 instead of the source's
  first page after cylinder 0).  Marker pages hold only lengths, IDs and
  types, and leader pages hold only file-relative page counts, so neither
  changes; only the file-list entries' page numbers are shifted;
* the trailing free area is grown to the end of the 1.44 MB disk, with
  its marker's length and the final marker on page 2880 rewritten.

Usage: xerox-floppy-to-xgv.py --template GENUINE_XGV.img SRC [SRC ...] -o OUTDIR
       xerox-floppy-to-xgv.py --template GENUINE_XGV.img SRC -O OUT.img
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

PAGE = 512
XGV_CYLS, XGV_HEADS, XGV_SECS = 80, 2, 18
XGV_PAGES = XGV_CYLS * XGV_HEADS * XGV_SECS          # 2880
XGV_SIZE = XGV_PAGES * PAGE                          # 1,474,560
XGV_FIRST = XGV_HEADS * XGV_SECS + 1                 # page 37
PS9_SEAL, FILELIST_SEAL, MARKER_SEAL, LEADER_SEAL = 0xC30C, 0xB2CB, 0x32CB, 0xAAAA


def w(b: bytes, o: int) -> int:
    return int.from_bytes(b[o:o + 2], "big")


def put_w(b: bytearray, o: int, v: int) -> None:
    b[o:o + 2] = v.to_bytes(2, "big")


def lng(b: bytes, o: int) -> int:   # Mesa LONG: low word first
    return w(b, o) | (w(b, o + 2) << 16)


def put_lng(b: bytearray, o: int, v: int) -> None:
    put_w(b, o, v & 0xFFFF)
    put_w(b, o + 2, v >> 16)


class Volume:
    """A source floppy: sector nine (128 bytes) plus 512-byte pages by Xerox page number."""

    def __init__(self, name: str, cyls: int, heads: int, secs: int, ps9: bytes, pages: dict[int, bytes]):
        self.name, self.cyls, self.heads, self.secs = name, cyls, heads, secs
        self.ps9, self.pages = ps9, pages
        self.first = heads * secs + 1
        self.last = cyls * heads * secs

    def page(self, n: int) -> bytes:
        try:
            return self.pages[n]
        except KeyError:
            raise SystemExit(f"{self.name}: page {n} missing from image") from None


# ---------------------------------------------------------------- readers

def parse_imd(data: bytes) -> list[dict]:
    i = data.index(0x1A) + 1
    tracks = []
    while i < len(data):
        mode, cyl, head, nsec, ssz = data[i:i + 5]
        i += 5
        smap = list(data[i:i + nsec]); i += nsec
        if head & 0x80: i += nsec
        if head & 0x40: i += nsec
        size = 128 << ssz
        secs = {}
        for s in smap:
            t = data[i]; i += 1
            if t == 0:
                secs[s] = None                       # unreadable / not present
            elif t & 1:
                secs[s] = data[i:i + size]; i += size
            else:
                secs[s] = bytes([data[i]]) * size; i += 1
            if t in (5, 6, 7, 8):
                print(f"warning: IMD sector c{cyl} h{head & 0x3f} s{s} flagged with a data error", file=sys.stderr)
        tracks.append({"cyl": cyl, "head": head & 0x3F, "size": size, "secs": secs})
    return tracks


def load_imd(path: Path) -> Volume:
    tracks = parse_imd(path.read_bytes())
    t00 = next(t for t in tracks if t["cyl"] == 0 and t["head"] == 0)
    ps9 = t00["secs"].get(9)
    if ps9 is None or w(ps9, 0) != PS9_SEAL:
        raise SystemExit(f"{path}: no Xerox sector nine (seal C30C) on c0 h0 s9")
    cyls, heads, secs = w(ps9, 4), w(ps9, 6), w(ps9, 8)
    pages = {}
    for t in tracks:
        if t["cyl"] == 0:
            continue
        if t["size"] != PAGE:
            raise SystemExit(f"{path}: c{t['cyl']} h{t['head']} has {t['size']}-byte sectors")
        for s, d in t["secs"].items():
            if d is None:
                continue
            pages[(t["cyl"] * heads + t["head"]) * secs + s] = d
    return Volume(str(path), cyls, heads, secs, ps9[:128], pages)


def load_raw(path: Path) -> Volume:
    data = path.read_bytes()
    if len(data) == XGV_SIZE and w(data, 4096) == PS9_SEAL:
        ps9 = data[4096:4096 + 128]
        return Volume(str(path), XGV_CYLS, XGV_HEADS, XGV_SECS, ps9,
                      {p: data[(p - 1) * PAGE:p * PAGE] for p in range(XGV_FIRST, XGV_PAGES + 1)})
    if w(data, 1024) == PS9_SEAL:                    # legacy: 128-byte FM sectors on c0 h0
        ps9 = data[1024:1024 + 128]
        cyls, heads, secs = w(ps9, 4), w(ps9, 6), w(ps9, 8)
        t0 = {9: 16, 15: 26}.get(secs)
        if t0 is None or heads != 2:
            raise SystemExit(f"{path}: unsupported legacy geometry {cyls}/{heads}/{secs}")
        fudge = 1024 * secs - 384 * t0 + PAGE        # same formula as xfloppy.py
        first = heads * secs + 1
        pages = {}
        for p in range(first, cyls * heads * secs + 1):
            o = p * PAGE - fudge
            if o + PAGE <= len(data):
                pages[p] = data[o:o + PAGE]
        return Volume(str(path), cyls, heads, secs, ps9, pages)
    raise SystemExit(f"{path}: not a recognised Xerox floppy image (IMD or raw)")


def load(path: Path) -> Volume:
    if path.read_bytes()[:4] == b"IMD ":
        return load_imd(path)
    if path.suffix.lower() == ".dmk":
        raise SystemExit(f"{path}: DMK input is not supported; convert it to IMD or raw first")
    return load_raw(path)


# ---------------------------------------------------------------- converter

def walk_markers(vol: Volume) -> list[tuple[int, int, int]]:
    """Return [(marker_page, next_length, next_tag)] for the whole chain."""
    chain, p = [], vol.first
    while True:
        m = vol.page(p)
        if w(m, 0) != MARKER_SEAL:
            raise SystemExit(f"{vol.name}: page {p} is not a marker page (seal {w(m, 0):04x})")
        length, tag = lng(m, 258), w(m, 262)
        chain.append((p, length, tag))
        if length == 0 and tag == 0:
            if p != vol.last:
                raise SystemExit(f"{vol.name}: marker chain ends at page {p}, expected {vol.last}")
            return chain
        p += length + 1
        if p > vol.last:
            raise SystemExit(f"{vol.name}: marker chain runs past the end of the disk")


def convert(vol: Volume, template: bytes) -> tuple[bytearray, dict]:
    if len(template) != XGV_SIZE or w(template, 4096) != PS9_SEAL:
        raise SystemExit("template is not a genuine XGV-PC Xerox floppy image")
    shift = XGV_FIRST - vol.first
    out = bytearray(XGV_SIZE)
    out[:XGV_FIRST * PAGE - PAGE] = template[:(XGV_FIRST - 1) * PAGE]   # cylinder 0 label track

    # sector nine: source header, new geometry and file-list page
    ps9 = bytearray(vol.ps9)
    extra = [i for i in range(0x12, 0x24) if ps9[i]]
    if extra:
        print(f"warning: {vol.name}: unexpected non-zero sector-nine bytes at {extra}", file=sys.stderr)
    put_w(ps9, 4, XGV_CYLS); put_w(ps9, 6, XGV_HEADS); put_w(ps9, 8, XGV_SECS)
    fl_page, fl_pages = w(ps9, 10), ps9[17]
    put_w(ps9, 10, fl_page + shift)
    out[4096:4096 + 128] = ps9

    chain = walk_markers(vol)
    # Drop the trailing free region (if any); everything before it is copied verbatim.
    if len(chain) >= 2 and chain[-2][2] == 0:
        keep_to = chain[-2][0]                     # last page copied = the free-area marker
        free_marker = chain[-2][0]
    else:
        keep_to = chain[-1][0]                     # disk was full: end marker becomes a free marker
        free_marker = chain[-1][0]
    for p in range(vol.first, keep_to + 1):
        o = (p + shift - 1) * PAGE
        out[o:o + PAGE] = vol.page(p)
    new_free_marker = free_marker + shift
    free_len = XGV_PAGES - new_free_marker - 1
    if free_len < 0:
        raise SystemExit(f"{vol.name}: contents do not fit on a 1.44 MB floppy")
    o = (new_free_marker - 1) * PAGE
    m = bytearray(out[o:o + PAGE])
    m[256:PAGE] = bytes(PAGE - 256)                 # next = {length, tag free}
    put_lng(m, 258, free_len)
    out[o:o + PAGE] = m
    end = bytearray(PAGE)
    put_w(end, 0, MARKER_SEAL); put_w(end, 2, 1); put_lng(end, 4, free_len)
    out[(XGV_PAGES - 1) * PAGE:] = end

    # file list: shift page numbers of every entry
    flo = (fl_page + shift - 1) * PAGE
    fl = bytearray(out[flo:flo + fl_pages * PAGE])
    if w(fl, 0) != FILELIST_SEAL:
        raise SystemExit(f"{vol.name}: file list seal wrong")
    files = []
    for i in range(w(fl, 4)):
        e = 8 + 10 * i
        pg = w(fl, e + 6)
        put_w(fl, e + 6, pg + shift)
        files.append((lng(fl, e), w(fl, e + 4), pg, pg + shift, w(fl, e + 8)))
    out[flo:flo + len(fl)] = fl
    for fid, typ, old, new, alloc in files:
        if typ == 0x0804 and w(out, (new - 1) * PAGE) != LEADER_SEAL:
            raise SystemExit(f"{vol.name}: file {fid} leader missing at new page {new}")
    label = bytes(ps9[0x2C:0x2C + ps9[0x2B]]).decode("latin-1")
    return out, {"label": label, "shift": shift, "files": files, "free_pages": free_len,
                 "used_pages": keep_to - vol.first + 1}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("sources", nargs="+", type=Path)
    ap.add_argument("--template", required=True, type=Path, help="genuine XGV-PC Xerox floppy image (cylinder 0 is copied)")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("-o", "--outdir", type=Path)
    g.add_argument("-O", "--output", type=Path)
    a = ap.parse_args()
    if a.output and len(a.sources) != 1:
        ap.error("-O takes exactly one source")
    template = a.template.read_bytes()
    for src in a.sources:
        vol = load(src)
        img, info = convert(vol, template)
        dst = a.output or a.outdir / (src.name.split("_", 1)[0].split(".", 1)[0] + ".img")
        dst.parent.mkdir(parents=True, exist_ok=True)
        dst.write_bytes(img)
        print(f"{src.name} -> {dst}  label={info['label']!r}  geometry {vol.cyls}/{vol.heads}/{vol.secs} -> 80/2/18  "
              f"shift +{info['shift']}  used {info['used_pages']} pages, free {info['free_pages']}")
        for fid, typ, old, new, alloc in info["files"]:
            print(f"    file id {fid:3d} type {typ:04x} page {old} -> {new} alloc {alloc}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
