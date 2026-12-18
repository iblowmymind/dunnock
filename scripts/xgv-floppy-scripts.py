#!/usr/bin/env python3
"""Turn the XGV-PC "(from net)" installer scripts (disk 300E11593) into
installs from the XGV-PC floppies.

Every Data/Fetch/Rename/Root fetch is preceded by REQUEST <floppy label>
for the floppy that holds the file.  A file split over several floppies is
fetched piece by piece, one REQUEST and one fetch per floppy, as the
floppy-installation scripts of the 6085 do.  Within each run of fetches the
files are grouped by floppy, so each floppy is asked for once, and each
group ends with Close.

usage: xgv-floppy-scripts.py FLOPPY_DIR SCRIPTS_DIR OUT_DIR

FLOPPY_DIR holds the XGV-PC 1.44 MB floppy images (raw .img); SCRIPTS_DIR
the files of 300E11593 (XGV-PC XWS Network Installation Scripts), extracted
from its Mesa floppy.  Put OUT_DIR's scripts (and the .list files) in the
file service's Installation Drawer, e.g. with Dodo's FsUtil.
"""
import re, sys
from pathlib import Path


def floppy_files(img):
    """(label, {file name: piece offset}) of an XGV-PC Mesa floppy image:
    sector nine at byte 4096, page n at (n - 1) * 512."""
    d = img.read_bytes()
    s9 = d[4096:4608]
    if s9[:2] != b"\xc3\x0c":
        return None
    w = lambda b, i: int.from_bytes(b[i:i + 2], "big")
    label = s9[0x2C:0x2C + s9[0x2B]].decode("latin-1").rstrip()
    fl = d[(w(s9, 0x0A) - 1) * 512:]
    files = {}
    for i in range(w(fl, 4)):
        rec = fl[8 + i * 10:18 + i * 10]
        lead = d[(w(rec, 6) - 1) * 512:w(rec, 6) * 512]
        name = lead[0x22:0x22 + lead[0x1F]].decode("latin-1")
        if name:
            files[name] = w(lead, 18)        # first page of this piece
    return label, files


pieces = {}
for img in sorted(Path(sys.argv[1]).glob("*.img")):
    got = floppy_files(img)
    if got:
        label, files = got
        for name, first in files.items():
            pieces.setdefault(name.lower(), []).append((first, label))
lower = {k: [label for _, label in sorted(v)] for k, v in pieces.items()}
src, dst = Path(sys.argv[2]), Path(sys.argv[3])
dst.mkdir(parents=True, exist_ok=True)
FETCH = re.compile(r'^(\s*)(data|fetch|rename|root)\s+(\S+)\s+(.+?)\s*$', re.I)
missing = {}


def fetch_of(line):
    """(indent, command, volume, file) of a fetch from the open source."""
    if line.lstrip().startswith('--'):
        return None
    m = FETCH.match(line)
    if not m:
        return None
    indent, cmd, vol, name = m.groups()
    name = re.sub(r'\s+--.*$', '', name)
    return indent, cmd, vol, name


def convert(lines, fname):
    out, i = [], 0
    while i < len(lines):
        if fetch_of(lines[i]) is None:
            out.append(lines[i])
            i += 1
            continue
        # A run of fetches, with the comments and blank lines among them;
        # each comment travels with the fetch that follows it.
        items, notes = [], []
        while i < len(lines):
            line = lines[i]
            f = fetch_of(line)
            if f is not None:
                body = [line]
                if f[1].lower() == 'rename' and i + 1 < len(lines):
                    body.append(lines[i + 1])     # the new name
                    i += 1
                items.append((f, [n for n in notes if n.strip()], body))
                notes = []
                i += 1
            elif not line.strip() or re.match(r'^\s*comment\b', line, re.I):
                notes.append(line)
                i += 1
            else:
                break
        disks, pieces = [], {}
        for k, (f, pre, body) in enumerate(items):
            labels = lower.get(f[3].lower())
            if labels is None:
                missing.setdefault(f[3], set()).add(fname)
                labels = [None]
            for d in labels:
                if d not in disks:
                    disks.append(d)
                pieces.setdefault(d, []).append((k, pre, body))
        said = set()
        for d in disks:
            indent = items[pieces[d][0][0]][0][0]
            if d is not None:
                out.append(f'{indent}REQUEST {d}')
            for k, pre, body in pieces[d]:
                if k not in said:
                    out.extend(pre)
                    said.add(k)
                out.extend(body)
            if d is not None:
                out.append(f'{indent}Close')
            out.append('')
        out.extend(n for n in notes if n.strip())
        if notes:
            out.append('')
    return out


for f in sorted(src.iterdir()):
    if f.suffix.lower() == '.list':
        # Xerox text: CR line ends.
        text = f.read_bytes().replace(b'\r\n', b'\n').replace(b'\n', b'\r')
        (dst / f.name).write_bytes(text)
        continue
    if f.suffix.lower() not in ('.script', '.bountyscript'):
        continue
    text = f.read_bytes().decode('latin-1').replace('\r\n', '\n').replace('\r', '\n')
    text = text.replace('NETWORK XGV-PC WORKSTATION', 'XGV-PC WORKSTATION FROM FLOPPIES')
    # Close the file service connection before the first local work of an
    # entry that installs from floppies: the network Installer (2.3) can
    # fault logging off a Filing session after heavy volume work (Delete
    # Data), which the first REQUEST would otherwise do.
    text = re.sub(r'(?im)^(\s*)(delete data user)\s*$', r'\1Close\n\1\2', text)
    out = convert(text.split('\n'), f.name)
    name = f.name.replace('(from net)', '(from floppy)')
    (dst / name).write_bytes('\r'.join(out).encode('latin-1'))
for n, fs in sorted(missing.items()):
    print(f'not on any floppy: {n!r}  ({", ".join(sorted(fs))})')
