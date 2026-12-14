#!/usr/bin/env python3
"""Copy explicitly named PARC IFS directory listings into Dunnock archive volumes.

Example:
    python3 scripts/parc-mirror.py -o archive cyan/cedar6.1/top cyan/cedar6.1/germ

Select the resulting archive/Cyan/Cedar6.1 as volume Cedar6.1 on Cyan.
Selections include their subdirectories. Use --shallow for just one level.
"""

import argparse
import fnmatch
import hashlib
import html
import os
import re
import sys
import tempfile
import zlib
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import datetime, timedelta, timezone
from pathlib import Path
from threading import Lock
from urllib.error import HTTPError
from urllib.parse import quote, unquote, urlsplit
from urllib.request import urlopen

HOST = "xeroxparcarchive.computerhistory.org"
ZONES = {"PST": -8, "PDT": -7, "GMT": 0, "UTC": 0}
MONTHS = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()
CATALOG_ENTRY = re.compile(
    r'<a href="([^"]+)/.index.html">(.*?)</a>(.*?) (\d+) ([\da-fA-F]+) '
    r'(\d+-\w+-\d{4} \d+:\d+:\d+ \w+) (\S+) (.*?) \d+ \d+ .*?</li>'
)
ORIGINAL = re.compile(
    r'<a href="([^"]+)">\(Original\)</a>\s+(\d+)\s+'
    r'(\d+-\w+-\d{4} \d+:\d+:\d+ (\w+))\s*(.*?)</li>'
)


def component(name):
    if not name or name in {".", ".."} or re.search(r"[/\\:\x00-\x1f]", name):
        raise ValueError(f"Invalid name {name!r}")
    return name


def directory_url(selection):
    if selection.startswith("["):
        server, sep, body = selection[1:].partition("]<")
        if not sep:
            raise ValueError(f"Invalid IFS directory {selection}")
        selection = "/".join([server, *body.rstrip(">").split(">")]).lower()
    url = urlsplit(selection)
    if (url.scheme or url.netloc) and (url.scheme, url.netloc) != ("https", HOST):
        raise ValueError(f"Expected a directory at https://{HOST}/")
    path = url.path.removesuffix(".index.html").strip("/")
    parts = [component(unquote(s)) for s in path.split("/")]
    if len(parts) < 2:
        raise ValueError("Select a volume or a directory within a volume")
    return f"https://{HOST}/" + "/".join(quote(s, safe="!$+") for s in parts) + "/"


def parse_index(page):
    title = re.search(r"<title>Directory \[([^\]]+)\]&lt;(.+?)></title>", page)
    if not title:
        raise ValueError("Expected an IFS directory index")
    server = component(html.unescape(title[1]))
    parts = [component(p) for p in html.unescape(title[2]).split(">")]
    entries = []
    for line in page.splitlines():
        if "(Original)" not in line:
            continue
        label = re.search(r"<a [^>]*>([^<]+)</a>\s+(\S+)", line)
        match = ORIGINAL.search(line)
        if not label or not match:
            raise ValueError(f"Unrecognized file record: {line.strip()}")
        name = component(html.unescape(label[1]))
        leaf = component(unquote(html.unescape(match[1])))
        if name != leaf:
            raise ValueError(f"Original name mismatch: {name} and {leaf}")
        size, date, author = match.group(2, 3, 5)
        entries.append((name, label[2], int(size), date, html.unescape(author), None))
    return server, parts, entries


def timestamp(date):
    calendar, time, zone = date.split()
    if zone not in ZONES:
        raise ValueError(f"Unknown time zone in {date}")
    day, month, year = calendar.split("-")
    if len(year) == 2:  # Cedar 6.1 distribution files use two-digit years.
        year = "19" + year
    clock = [int(s) for s in time.split(":")]
    offset = timezone(timedelta(hours=ZONES[zone]))
    return int(datetime(int(year), MONTHS.index(month) + 1, int(day), *clock, tzinfo=offset).timestamp())


def descendants(selections, extra=()):
    """Select raw files from CHM's single published catalogue by path prefix."""
    directories = {}
    prefixes = tuple(urlsplit(base).path.lstrip("/") for base in selections)
    # Supplementary sources supply only the listed directory, never its children.
    prefixes += tuple(urlsplit(base).path.lstrip("/") + '.index.html"' for base in extra)
    if not prefixes:
        return directories
    print("Reading PARC file catalogue…", flush=True)
    with urlopen(f"https://{HOST}/cross_reference.html", timeout=90) as catalog:
        for raw in catalog:
            line = raw.decode("utf-8").strip()
            if not line.removeprefix('<li><a href="').startswith(prefixes):
                continue
            match = CATALOG_ENTRY.search(line)
            if not match:
                raise ValueError(f"Unrecognized catalogue entry: {line}")
            path, folder_name, name, size, crc, date, kind, author = match.groups()
            server, sep, body = html.unescape(folder_name).removeprefix("[").partition("]<")
            parts = [component(p) for p in body.rstrip(">").split(">")]
            if not sep or len(parts) != path.count("/"):
                raise ValueError(f"Invalid catalogue directory: {folder_name}")
            # CHM lowercases catalogue links, but directories unpacked from
            # versioned files retain the original case and a trailing "_".
            path = html.unescape(path)
            if re.search(r"!\d+_$", path):
                path = path.rsplit("/", 1)[0] + "/" + quote(parts[-1], safe="!$+")
            base = directory_url(path)
            if base in selections and base not in extra:
                continue  # The selected directory's own listing has more precise file types.
            _, _, entries = directories.setdefault(base, (component(server), parts, {}))
            name = component(html.unescape(name))
            entry = (name, kind, int(size), date, html.unescape(author), int(crc, 16))
            if entries.setdefault(name, entry) != entry:
                raise ValueError(f"Conflicting catalogue records for {path}/{name}")
    return directories


def folder(parent, name):
    path = parent / name
    if path.is_symlink():
        raise ValueError(f"Refusing symlink {path}")
    path.mkdir(exist_ok=True)
    return path


def read_table(path):
    if path.is_symlink():
        raise ValueError(f"Refusing symlink {path}")
    if not path.exists():
        return {}
    return dict(line.split("\t", 1) for line in path.read_text(encoding="utf-8").splitlines() if line)


def write_table(path, rows):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w", encoding="utf-8", newline="\n") as tmp:
        for key, value in sorted(rows.items()):
            tmp.write(f"{key}\t{value}\n")
    try:
        os.replace(tmp.name, path)
    finally:
        Path(tmp.name).unlink(missing_ok=True)


def download(url, path, size, stamp, expected_crc):
    with urlopen(url, timeout=60) as response:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
            temp = Path(tmp.name)
            try:
                digest = hashlib.sha256()
                crc = 0
                while chunk := response.read(65536):
                    tmp.write(chunk)
                    digest.update(chunk)
                    crc = zlib.crc32(chunk, crc)
                if tmp.tell() != size:
                    raise ValueError(f"{path}: expected {size} bytes, received {tmp.tell()}")
                if expected_crc is not None and expected_crc != crc:
                    raise ValueError(f"{path}: CRC mismatch")
                tmp.close()
                os.utime(temp, (stamp, stamp))
                temp.chmod(0o444)
                # An interrupted or concurrent run must never replace a user's file.
                os.link(temp, path)
                return digest.hexdigest()
            finally:
                temp.unlink(missing_ok=True)


def listing(base):
    with urlopen(base + ".index.html", timeout=30) as index:
        page = index.read().decode("utf-8")
    return parse_index(page), '/.index.html">' in page


def mirror(base, args, listing_data, required=None, *, publish_as=None, source_names=None):
    server, parts, entries = listing_data
    if required is None and publish_as is None and args.match:
        entries = [entry for entry in entries if any(fnmatch.fnmatchcase(entry[0], pat) for pat in args.match)]
        if not entries:
            return 0
    volume = parts[0]
    root = folder(folder(args.output, server), volume)
    manifest = read_table(root / "MANIFEST.tsv")
    cases = read_table(root / "dircase.tsv")
    target = root
    for depth in range(len(parts)):
        if depth:
            target = folder(target, parts[depth])
        rel = "/".join(parts[1:depth + 1])
        dirs = parts[:depth + 1]
        if publish_as and depth == len(parts) - 1:
            dirs = publish_as
        cases[rel] = f"[{server}]<" + ">".join(dirs) + ">"
    write_table(root / "dircase.tsv", cases)
    missing = set(required or ())
    selected = {}
    for entry in entries:
        name = entry[0]
        if required is not None:
            leaf = name.split("!")[0]
            if leaf not in required:
                continue
            missing.discard(leaf)
        if selected.setdefault(name, entry) != entry:
            raise ValueError(f"Conflicting entries for {target / name}")

    manifest_lock = Lock()

    def copy_entry(entry):
        name, kind, size, date, author, crc = entry
        stamp = timestamp(date)
        path = target / name
        rel = path.relative_to(root).as_posix()
        metadata = f"{size}\t{date}\t{author}\t{size}\tok"
        if path.is_symlink():
            raise ValueError(f"Refusing symlink {path}")
        if path.exists():
            with manifest_lock:
                record = manifest.get(rel)
            if record is None or path.stat().st_size != size:
                raise ValueError(f"Existing file outside this mirror or wrong size: {path}")
            with path.open("rb") as stream:
                data = stream.read()
            digest = hashlib.sha256(data).hexdigest()
            if crc is not None and zlib.crc32(data) != crc:
                raise ValueError(f"{path}: CRC mismatch")
            # The catalogue labels converted Tioga files as Binary.
            previous = record.partition("\t")[2]
            if previous != f"{metadata}\t{digest}":
                raise ValueError(f"Local contents or source metadata changed: {path}")
            os.utime(path, (stamp, stamp))
            path.chmod(0o444)
            return False
        source = source_names[name] if source_names else name
        digest = download(base + quote(source, safe="!$+"), path, size, stamp, crc)
        # Each worker records its completed file even if another transfer
        # fails or the main thread is interrupted.
        with manifest_lock:
            manifest[rel] = f"{kind}\t{metadata}\t{digest}"
            write_table(root / "MANIFEST.tsv", manifest)
        return True

    pool = ThreadPoolExecutor(max_workers=args.jobs)
    try:
        futures = [pool.submit(copy_entry, entry) for entry in selected.values()]
        copied = sum(future.result() for future in as_completed(futures))
    finally:
        pool.shutdown(wait=True, cancel_futures=True)
    reused = len(selected) - copied
    if copied or reused or required:
        print(f"{target}: {copied} copied, {reused} verified", flush=True)
    if missing:
        raise ValueError(f"{base}: missing {', '.join(sorted(missing))}")
    return copied + reused


FONT_TOP = directory_url("indigo/fonts/top")
# The latest Indigo DFs give the IFS filenames, versions and creation
# times expected by BringOver. The PCedar CD uses lowercase, unversioned names.
FONT_EXPORTS = {
    "TiogaFonts.df!5": ("Fonts>TiogaFonts", directory_url("_cdcsl_93-16_/1/cedar/imagerfonts/xerox/tiogafonts")),
    "PressFonts.df!1": ("PressFonts", directory_url("indigo/pressfonts")),
    "FontMetrics.df!2": ("Fonts>FontMetrics", directory_url("cyan/cedarfonts/fontmetrics")),
}


def cedar_fonts(args, catalogue):
    """Publish Cedar 6.1's font DFs and their exports from one CedarFonts share."""
    def sources(base):
        if base not in catalogue:
            raise ValueError(f"No font files in catalogue for {base}")
        return {name.lower(): entry for name, entry in catalogue[base][2].items()}

    top = sources(FONT_TOP)
    definitions = []
    for name in (*FONT_EXPORTS, "FontMetrics.df!1"):
        if name.lower() not in top:
            raise ValueError(f"Missing {FONT_TOP}{name}")
        definitions.append(top[name.lower()])
    # The installer starts under <CedarFonts>. The DFs name themselves
    # under <Fonts>, so both directories must be visible over Pup FTP.
    count = mirror(FONT_TOP, args, ("Cyan", ["CedarFonts", "Top"], definitions),
                   publish_as=["CedarFonts", "Top"])
    count += mirror(FONT_TOP, args, ("Cyan", ["CedarFonts", "Fonts", "Top"], definitions),
                    publish_as=["Fonts", "Top"])
    for df, (directory, base) in FONT_EXPORTS.items():
        path = args.output / "Cyan" / "CedarFonts" / "Top" / df
        text = path.read_text(encoding="latin-1")
        _, marker, body = text.partition(f"Exports [Fonts]<{directory}>")
        if not marker:
            raise ValueError(f"{df}: missing export {directory}")
        files = sources(base)
        entries = []
        names = {}
        for line in body.splitlines():
            if not line.strip() or line.startswith("--"):
                continue
            match = re.fullmatch(r"\s+(\S+!\d+)\s+(\d+-\w+-\d\d \d+:\d+:\d+ \w+)\s*", line)
            if not match:
                raise ValueError(f"{df}: unexpected export {line!r}")
            name, date = match.groups()
            source = files.get(name.lower()) or files.get(name.split("!")[0].lower())
            if source is None:
                raise ValueError(f"{df}: missing {name} in {base}")
            original, kind, size, _, author, crc = source
            names[component(name)] = original
            entries.append((name, kind, size, date, author, crc))
        if not entries:
            raise ValueError(f"{df}: empty export {directory}")
        dirs = directory.split(">")
        count += mirror(base, args, ("Cyan", ["CedarFonts", *dirs], entries),
                        publish_as=dirs, source_names=names)
    print("CedarFonts includes TiogaFonts, PressFonts and FontMetrics. XC1-2-2-Fonts.df is absent from PARC.")
    return count


def preset_files(preset):
    catalogue = Path(__file__).with_name("boot-presets.txt").read_text(encoding="utf-8")
    blocks = {block.split()[0]: block.splitlines()[1:] for block in catalogue.strip().split("\n\n")}
    if preset not in blocks:
        raise ValueError("Choose a preset from " + ", ".join(blocks))
    files = [line.split(maxsplit=2)[2] for line in blocks[preset]]
    if preset.startswith(("alto-", "1132-", "1100-")):
        files.append("[Indigo]<PupGateway>Calaveras>Private>EtherBoot.mesa")
    if preset.startswith("1132-"):
        files.extend(["[_CD8_]<dorado>bootstrap.dm!20>Bootstrap.mb",
                      "[_CD8_]<dorado>bootstrap.dm!20>Initial.mb"])
    if preset == "1100-alto":
        files.append("[Cyan]<D0>Klamath>InitialAltoD0.eb")
    if preset in ("1132-lisp", "1100-alto"):
        # NewOs.boot and NewUserDisk.cm fetch Alto OS and disk tools over Pup FTP.
        files.extend("[_CD8_]<alto>" + name for name in
                     ("EXECUTIVE.RUN", "FTP.RUN", "SYSFONT.AL",
                      "INSTALLSWAT.RUN", "SYS.ERRORS", "CreateFile.run"))
    if preset == "1100-klamath":
        # Othello installs the disk versions over FTP after the AlphaMesa boot.
        files.extend("[_CD8_]<portola>Klamath>" + name for name in
                     ("D0.germ", "InitialPilotD0.eb", "CoPilotD0.boot", "TajoD0.boot"))
    for path in files:
        if path.startswith("<"):
            print(f"Supply separately from your media: {path}", file=sys.stderr)
            continue
        directory, leaf = path.rsplit(">", 1)
        url = directory_url(directory)
        if ".dm!" in url:
            url = url.rstrip("/") + "_/"
        yield url, leaf


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("-o", "--output", type=Path, required=True, help="local mirror root")
    parser.add_argument("-j", "--jobs", type=int, default=4, metavar="N",
                        help="parallel file transfers per directory, 1 to 16 (default: 4)")
    parser.add_argument("--shallow", action="store_true", help="exclude files in subdirectories")
    parser.add_argument("--cedar-fonts", action="store_true",
                        help="add the Cedar 6.1 installer font definitions and their exports to Cyan/CedarFonts")
    parser.add_argument("--match", action="append", help="optional filename glob, including !version (repeatable)")
    parser.add_argument("--preset", action="append", default=[], help="fetch the named boot files and startup dependencies, e.g. 1132-cedar61")
    parser.add_argument("directories", nargs="*", help="server/volume/subdir, [Server]<Volume>Subdir> or full .index.html URL")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 16:
        parser.error("--jobs must be between 1 and 16")
    required = {}
    for preset in args.preset:
        for url, leaf in preset_files(preset):
            required.setdefault(url, set()).add(leaf)
    if args.preset and not required and not args.directories and not args.cedar_fonts:
        print("All selected boot files require your own media. Select each <Boot> row in Dunnock and click Choose file.")
        return
    args.output.mkdir(parents=True, exist_ok=True)
    count = sum(mirror(url, args, listing(url)[0], names) for url, names in required.items())
    selected = {directory_url(directory) for directory in args.directories}
    trees = set()
    for base in sorted(selected):
        data, has_children = listing(base)
        count += mirror(base, args, data)
        if has_children and not args.shallow:
            trees.add(base)
    font_sources = {FONT_TOP, *(base for _, base in FONT_EXPORTS.values())} if args.cedar_fonts else set()
    nested = descendants(trees, font_sources)
    for base in sorted(nested.keys() - selected):
        if base in font_sources and not any(base.startswith(tree) for tree in trees):
            continue
        server, parts, entries = nested[base]
        count += mirror(base, args, (server, parts, entries.values()))
    if args.cedar_fonts:
        count += cedar_fonts(args, nested)
    if not count:
        parser.error("No original files matched the selected directories and filters.")
    print(f"{count} files copied or verified")


if __name__ == "__main__":
    try:
        main()
    except HTTPError as error:
        sys.exit(f"{error.url}: {error}")
    except (OSError, ValueError) as error:
        sys.exit(str(error))
