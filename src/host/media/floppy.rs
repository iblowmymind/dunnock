//! Sector-level floppy disk model with ImageDisk (.IMD) and DMK readers.
//!
//! Both the 8010's WD1797 path and the 6085's i8272 path work at the sector
//! level, so a disk is a set of tracks, each holding sectors with their ID
//! fields (C/H/R/N) and data.  An IMD or raw image is written back in place;
//! a DMK one, or a raw one reformatted into something a raw image can't
//! hold, is kept as an IMD beside it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// IMD recording modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Fm500 = 0,
    Fm300 = 1,
    Fm250 = 2,
    Mfm500 = 3,
    Mfm300 = 4,
    Mfm250 = 5,
}

impl Mode {
    pub fn from_u8(v: u8) -> Option<Mode> {
        Some(match v {
            0 => Mode::Fm500,
            1 => Mode::Fm300,
            2 => Mode::Fm250,
            3 => Mode::Mfm500,
            4 => Mode::Mfm300,
            5 => Mode::Mfm250,
            _ => return None,
        })
    }
    pub fn is_mfm(self) -> bool {
        matches!(self, Mode::Mfm500 | Mode::Mfm300 | Mode::Mfm250)
    }
}

#[derive(Clone, Debug)]
pub struct Sector {
    /// ID field as recorded on the track.
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
    pub data: Vec<u8>,
    pub deleted: bool,
    pub crc_error: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub mode: Mode,
    /// Sectors in physical (rotational) order.
    pub sectors: Vec<Sector>,
}

impl Track {
    /// A freshly formatted track with `count` sectors of `size` bytes, IDs 1..=count.
    pub fn formatted(mode: Mode, cyl: u8, head: u8, count: usize, size: usize, fill: u8) -> Track {
        let n = size_code(size);
        Track {
            mode,
            sectors: (0..count)
                .map(|i| Sector {
                    c: cyl,
                    h: head,
                    r: (i + 1) as u8,
                    n,
                    data: vec![fill; size],
                    deleted: false,
                    crc_error: false,
                })
                .collect(),
        }
    }

    /// Find a sector by its record number (R field).
    pub fn find(&self, r: u8) -> Option<usize> {
        self.sectors.iter().position(|s| s.r == r)
    }
}

pub fn size_code(size: usize) -> u8 {
    match size {
        128 => 0,
        256 => 1,
        512 => 2,
        1024 => 3,
        2048 => 4,
        4096 => 5,
        _ => 6,
    }
}

/// A kind of new disc: the size its drive takes, and what a guest can
/// format on it.
#[derive(Debug, PartialEq, Eq)]
pub struct FloppyType {
    pub key: &'static str,
    pub label: &'static str,
    cylinders: usize,
    sides: usize,
}

impl FloppyType {
    pub const EIGHT_INCH: &'static [FloppyType] = &[
        FloppyType { key: "8in-ds", label: "8-inch, double-sided", cylinders: 77, sides: 2 },
        FloppyType { key: "8in-ss", label: "8-inch, single-sided", cylinders: 77, sides: 1 },
    ];
    pub const FIVE_INCH: &'static [FloppyType] = &[
        FloppyType { key: "360k", label: "5¼-inch, 360 KB", cylinders: 40, sides: 2 },
    ];
    /// A 1.2 MB drive writes the discs of a 360 KB one too.
    pub const FIVE_INCH_HIGH_DENSITY: &'static [FloppyType] = &[
        FloppyType { key: "1.2m", label: "5¼-inch, 1.2 MB", cylinders: 80, sides: 2 },
        FloppyType { key: "360k", label: "5¼-inch, 360 KB", cylinders: 40, sides: 2 },
    ];
    pub const THREE_INCH: &'static [FloppyType] = &[
        FloppyType { key: "1.44m", label: "3½-inch, 1.44 MB", cylinders: 80, sides: 2 },
    ];

    /// The file a new disc the user calls `path` goes in: only an IMD
    /// holds an unformatted disc.
    pub fn file(path: PathBuf) -> PathBuf {
        if is_imd(&path) { path } else { path.with_added_extension("imd") }
    }

    /// Make a new disc, unformatted as they were sold.
    pub fn create(&self, path: &Path) -> Result<(), String> {
        if path.exists() {
            return Err(format!("{} already exists", path.display()));
        }
        let disc = FloppyImage::unformatted(path, self.cylinders, self.sides);
        super::write_atomic(path, &disc.to_imd()).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn is_imd(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("imd"))
}

pub struct FloppyImage {
    pub path: PathBuf,
    pub comment: String,
    /// `tracks[cyl][head]`: None where the disc has no such side, and a
    /// track without sectors where it is not formatted (see `track`).
    pub tracks: Vec<[Option<Track>; 2]>,
    pub write_protected: bool,
    pub modified: bool,
    /// When the image is next written back while running.
    write_back: super::WriteBack,
    /// A raw sector image (PC `.img`): written back in the same form.
    raw: bool,
}

/// PC floppy geometries a raw sector image can have, by size: (cylinders,
/// heads, sectors per track, recording).
fn raw_geometry(len: usize) -> Option<(usize, usize, usize, Mode)> {
    Some(match len {
        163_840 => (40, 1, 8, Mode::Mfm250),
        184_320 => (40, 1, 9, Mode::Mfm250),
        327_680 => (40, 2, 8, Mode::Mfm250),
        368_640 => (40, 2, 9, Mode::Mfm250),
        737_280 => (80, 2, 9, Mode::Mfm250),
        1_228_800 => (80, 2, 15, Mode::Mfm500),
        1_474_560 => (80, 2, 18, Mode::Mfm500),
        _ => return None,
    })
}

/// A raw image: 512-byte sectors, cylinder by cylinder, head 0 then head 1,
/// sectors 1..n.
fn parse_raw(path: &Path, data: &[u8]) -> io::Result<FloppyImage> {
    let (cyls, heads, spt, mode) = raw_geometry(data.len()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unrecognised floppy image (expected IMD, DMK or a raw PC image)"))?;
    let mut img = FloppyImage::blank(path, cyls);
    img.raw = true;
    img.comment = format!("IMD 1.18: Dunnock, from {}\r\n", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
    let mut chunks = data.chunks(512);
    for c in 0..cyls {
        for h in 0..heads {
            let sectors = (1..=spt)
                .map(|r| Sector { c: c as u8, h: h as u8, r: r as u8, n: 2, data: chunks.next().unwrap().to_vec(), deleted: false, crc_error: false })
                .collect();
            img.tracks[c][h] = Some(Track { mode, sectors });
        }
    }
    img.modified = false;
    Ok(img)
}

impl FloppyImage {
    pub fn blank(path: &Path, cylinders: usize) -> FloppyImage {
        FloppyImage {
            path: path.to_path_buf(),
            comment: "IMD 1.18: Dunnock blank disk\r\n".into(),
            tracks: (0..cylinders).map(|_| [None, None]).collect(),
            write_protected: false,
            modified: false,
            write_back: super::WriteBack::every(std::time::Duration::from_secs(1)),
            raw: false,
        }
    }

    /// A disc no machine has formatted: its sides are there, without a
    /// sector on them.
    pub fn unformatted(path: &Path, cylinders: usize, sides: usize) -> FloppyImage {
        let side = |head| (head < sides).then(|| Track { mode: Mode::Mfm500, sectors: Vec::new() });
        FloppyImage { tracks: (0..cylinders).map(|_| [side(0), side(1)]).collect(), ..FloppyImage::blank(path, 0) }
    }

    /// Load an image to put in a drive, write protected if asked.
    pub fn open(path: &Path, write_protected: bool) -> io::Result<FloppyImage> {
        let mut image = FloppyImage::load(path)?;
        image.write_protected |= write_protected;
        Ok(image)
    }

    /// Load an image, choosing the format from its contents.
    pub fn load(path: &Path) -> io::Result<FloppyImage> {
        let data = fs::read(path)?;
        if data.starts_with(b"IMD") {
            parse_imd(path, &data)
        } else if is_dmk(&data) {
            parse_dmk(path, &data)
        } else {
            parse_raw(path, &data)
        }
    }

    /// The image as a raw sector file, if it still has a uniform PC layout.
    fn to_raw(&self) -> Option<Vec<u8>> {
        let heads = if self.double_sided() { 2 } else { 1 };
        let mut out = Vec::new();
        for c in &self.tracks {
            for t in c.iter().take(heads) {
                let t = t.as_ref()?;
                let mut secs: Vec<&Sector> = t.sectors.iter().collect();
                secs.sort_by_key(|s| s.r);
                for (i, s) in secs.iter().enumerate() {
                    if s.r as usize != i + 1 || s.data.len() != 512 {
                        return None;
                    }
                    out.extend_from_slice(&s.data);
                }
            }
        }
        raw_geometry(out.len()).map(|_| out)
    }

    pub fn cylinders(&self) -> usize {
        self.tracks.len()
    }

    pub fn double_sided(&self) -> bool {
        self.tracks.iter().any(|t| t[1].is_some())
    }

    /// The track, if it is formatted.
    pub fn track(&self, cyl: usize, head: usize) -> Option<&Track> {
        self.tracks.get(cyl).and_then(|t| t[head & 1].as_ref()).filter(|t| !t.sectors.is_empty())
    }

    pub fn track_mut(&mut self, cyl: usize, head: usize) -> Option<&mut Track> {
        self.tracks.get_mut(cyl).and_then(|t| t[head & 1].as_mut()).filter(|t| !t.sectors.is_empty())
    }

    pub fn set_track(&mut self, cyl: usize, head: usize, t: Track) {
        while self.tracks.len() <= cyl {
            self.tracks.push([None, None]);
        }
        self.tracks[cyl][head & 1] = Some(t);
        self.modified = true;
    }

    /// Write back if modified.  An image that cannot be written in the
    /// format it came in (a DMK, or a raw image reformatted into something
    /// raw cannot hold) is written as IMD in a new file beside it, never
    /// over the original nor over another image; `path` then names that
    /// file, and whoever keeps the floppy's name should follow it.
    pub fn save_if_modified(&mut self) -> io::Result<()> {
        if !self.modified || self.write_protected {
            return Ok(());
        }
        if self.raw {
            if let Some(bytes) = self.to_raw() {
                super::write_atomic(&self.path, &bytes)?;
                self.modified = false;
                return Ok(());
            }
            // Reformatted into something a raw image can't hold: keep it as IMD.
            self.raw = false;
        }
        if !is_imd(&self.path) {
            let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let named = |n: u32| self.path.with_file_name(if n == 1 { format!("{stem}.imd") } else { format!("{stem}-{n}.imd") });
            self.path = (1..).map(named).find(|p| !p.exists()).expect("a free name");
        }
        super::write_atomic(&self.path, &self.to_imd())?;
        self.modified = false;
        Ok(())
    }

    /// Write the image back if it changed and a second has passed since the
    /// last write-back; called from the run loop, so a crash loses at most
    /// the last second's floppy writes.
    pub fn flush_due(&mut self) {
        if !self.write_back.due(self.modified && !self.write_protected) {
            return;
        }
        let written = self.save_if_modified();
        if let Some(e) = self.write_back.done(written) {
            eprintln!("floppy {}: write-back failed ({e}); trying again", self.path.display());
        }
    }

    pub fn to_imd(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(self.comment.as_bytes());
        out.push(0x1a);
        for (cyl, pair) in self.tracks.iter().enumerate() {
            for (head, t) in pair.iter().enumerate() {
                let Some(t) = t else { continue };
                // An unformatted track is one of no sectors.
                let n = t.sectors.first().map_or(2, |s| s.n);
                let uniform = t.sectors.iter().all(|s| s.n == n);
                let size_code = if uniform { n } else { 0xff };
                let cmap = t.sectors.iter().any(|s| s.c as usize != cyl);
                let hmap = t.sectors.iter().any(|s| s.h as usize != head);
                out.push(t.mode as u8);
                out.push(cyl as u8);
                out.push(head as u8 | if cmap { 0x80 } else { 0 } | if hmap { 0x40 } else { 0 });
                out.push(t.sectors.len() as u8);
                out.push(size_code);
                for s in &t.sectors {
                    out.push(s.r);
                }
                if cmap {
                    for s in &t.sectors {
                        out.push(s.c);
                    }
                }
                if hmap {
                    for s in &t.sectors {
                        out.push(s.h);
                    }
                }
                if size_code == 0xff {
                    for s in &t.sectors {
                        out.extend_from_slice(&(s.data.len() as u16).to_le_bytes());
                    }
                }
                for s in &t.sectors {
                    let compressible = !s.data.is_empty() && s.data.iter().all(|&b| b == s.data[0]);
                    let mut kind = if compressible { 2 } else { 1 };
                    if s.deleted {
                        kind += 2;
                    }
                    if s.crc_error {
                        kind += 4;
                    }
                    out.push(kind);
                    if compressible {
                        out.push(s.data[0]);
                    } else {
                        out.extend_from_slice(&s.data);
                    }
                }
            }
        }
        out
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn parse_imd(path: &Path, d: &[u8]) -> io::Result<FloppyImage> {
    let hdr_end = d.iter().position(|&b| b == 0x1a).ok_or_else(|| bad("IMD: no header terminator"))?;
    let comment = String::from_utf8_lossy(&d[..hdr_end]).into_owned();
    let mut img = FloppyImage::blank(path, 0);
    img.comment = comment;
    let mut p = hdr_end + 1;
    let need = |p: usize, n: usize| -> io::Result<()> {
        if p + n > d.len() {
            Err(bad("IMD: truncated"))
        } else {
            Ok(())
        }
    };
    while p < d.len() {
        need(p, 5)?;
        let mode = Mode::from_u8(d[p]).ok_or_else(|| bad("IMD: bad mode"))?;
        let cyl = d[p + 1] as usize;
        let head_flags = d[p + 2];
        let count = d[p + 3] as usize;
        let size_code = d[p + 4];
        p += 5;
        let head = (head_flags & 1) as usize;
        need(p, count)?;
        let rmap = d[p..p + count].to_vec();
        p += count;
        let cmap = if head_flags & 0x80 != 0 {
            need(p, count)?;
            let v = d[p..p + count].to_vec();
            p += count;
            Some(v)
        } else {
            None
        };
        let hmap = if head_flags & 0x40 != 0 {
            need(p, count)?;
            let v = d[p..p + count].to_vec();
            p += count;
            Some(v)
        } else {
            None
        };
        let sizes: Vec<usize> = if size_code == 0xff {
            need(p, count * 2)?;
            let v = (0..count).map(|i| u16::from_le_bytes([d[p + 2 * i], d[p + 2 * i + 1]]) as usize).collect();
            p += count * 2;
            v
        } else {
            if size_code > 6 {
                return Err(bad("IMD: bad sector size"));
            }
            vec![128usize << size_code; count]
        };
        let mut sectors = Vec::with_capacity(count);
        for i in 0..count {
            need(p, 1)?;
            let kind = d[p];
            p += 1;
            let size = sizes[i];
            let (data, present) = match kind {
                0 => (vec![0u8; size], false),
                1 | 3 | 5 | 7 => {
                    need(p, size)?;
                    let v = d[p..p + size].to_vec();
                    p += size;
                    (v, true)
                }
                2 | 4 | 6 | 8 => {
                    need(p, 1)?;
                    let v = vec![d[p]; size];
                    p += 1;
                    (v, true)
                }
                _ => return Err(bad("IMD: bad sector record type")),
            };
            let deleted = matches!(kind, 3 | 4 | 7 | 8);
            let crc_error = matches!(kind, 5..=8) || !present;
            sectors.push(Sector {
                c: cmap.as_ref().map(|m| m[i]).unwrap_or(cyl as u8),
                h: hmap.as_ref().map(|m| m[i]).unwrap_or(head as u8),
                r: rmap[i],
                n: size_code_of(size),
                data,
                deleted,
                crc_error,
            });
        }
        while img.tracks.len() <= cyl {
            img.tracks.push([None, None]);
        }
        img.tracks[cyl][head] = Some(Track { mode, sectors });
    }
    img.modified = false;
    Ok(img)
}

fn size_code_of(size: usize) -> u8 {
    size_code(size)
}

fn is_dmk(d: &[u8]) -> bool {
    if d.len() < 16 {
        return false;
    }
    let tracks = d[1] as usize;
    let tlen = u16::from_le_bytes([d[2], d[3]]) as usize;
    let sides = if d[4] & 0x10 != 0 { 1 } else { 2 };
    (d[0] == 0 || d[0] == 0xff) && tracks > 0 && tlen > 128 && 16 + tracks * sides * tlen <= d.len() + 16
}

fn parse_dmk(path: &Path, d: &[u8]) -> io::Result<FloppyImage> {
    let tracks = d[1] as usize;
    let tlen = u16::from_le_bytes([d[2], d[3]]) as usize;
    let flags = d[4];
    let sides = if flags & 0x10 != 0 { 1 } else { 2 };
    let sd_single_byte = flags & 0x40 != 0;
    let mut img = FloppyImage::blank(path, tracks);
    img.comment = format!("IMD 1.18: converted from DMK {}\r\n", path.display());
    img.write_protected = false;
    for cyl in 0..tracks {
        for side in 0..sides {
            let base = 16 + (cyl * sides + side) * tlen;
            if base + tlen > d.len() {
                break;
            }
            let t = &d[base..base + tlen];
            let mut sectors = Vec::new();
            let mut any_mfm = false;
            for i in 0..64 {
                let ptr = u16::from_le_bytes([t[2 * i], t[2 * i + 1]]);
                if ptr == 0 {
                    break;
                }
                let mfm = ptr & 0x8000 != 0;
                any_mfm |= mfm;
                let step = if mfm || sd_single_byte { 1 } else { 2 };
                let off = (ptr & 0x3fff) as usize;
                let rd = |k: usize| -> Option<u8> { t.get(off + k * step).copied() };
                if rd(0) != Some(0xfe) {
                    continue;
                }
                let (Some(c), Some(h), Some(r), Some(n)) = (rd(1), rd(2), rd(3), rd(4)) else { continue };
                let size = 128usize << (n & 7).min(6);
                // Find the data address mark after the ID field and its CRC.
                let mut k = 7;
                let mut found = None;
                while k < 7 + 60 {
                    match rd(k) {
                        Some(m @ (0xf8..=0xfb))
                            if (!mfm || rd(k - 1) == Some(0xa1)) => {
                                found = Some((k, m == 0xf8));
                                break;
                            }
                        None => break,
                        _ => {}
                    }
                    k += 1;
                }
                let (data, deleted, err) = match found {
                    Some((k, del)) => {
                        let mut v = Vec::with_capacity(size);
                        for j in 0..size {
                            v.push(rd(k + 1 + j).unwrap_or(0));
                        }
                        (v, del, false)
                    }
                    None => (vec![0; size], false, true),
                };
                sectors.push(Sector { c, h, r, n, data, deleted, crc_error: err });
            }
            if !sectors.is_empty() {
                let mode = if any_mfm { Mode::Mfm500 } else { Mode::Fm500 };
                img.tracks[cyl][side] = Some(Track { mode, sectors });
            }
        }
    }
    // DMK does not name the data rate. A track of a double-density floppy at
    // 250 kb/s holds about 6250 bytes, at 500 kb/s 10416.
    let tracks = || img.tracks.iter().flatten().flatten();
    if tlen <= 7000 && tracks().any(|t| t.mode.is_mfm()) {
        for t in img.tracks.iter_mut().flatten().flatten() {
            t.mode = if t.mode.is_mfm() { Mode::Mfm250 } else { Mode::Fm250 };
        }
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imd_roundtrip() {
        let mut img = FloppyImage::blank(Path::new("/tmp/x.imd"), 2);
        let mut t = Track::formatted(Mode::Mfm500, 0, 0, 9, 512, 0xe5);
        t.sectors[3].data[7] = 42;
        img.set_track(0, 0, t);
        img.set_track(1, 1, Track::formatted(Mode::Fm500, 1, 1, 26, 128, 0));
        let bytes = img.to_imd();
        let back = parse_imd(Path::new("/tmp/x.imd"), &bytes).unwrap();
        assert_eq!(back.track(0, 0).unwrap().sectors.len(), 9);
        assert_eq!(back.track(0, 0).unwrap().sectors[3].data[7], 42);
        assert_eq!(back.track(1, 1).unwrap().sectors[25].r, 26);
        assert!(back.double_sided());
    }

    /// Saved as a disc of no tracks, a new one would have no second side:
    /// the 8010 and the 860 look for it before they format.
    #[test]
    fn a_new_floppy_keeps_its_sides_and_is_not_formatted() {
        let dir = std::env::temp_dir().join(format!("dunnock-newfloppy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for kind in [FloppyType::EIGHT_INCH, FloppyType::FIVE_INCH_HIGH_DENSITY, FloppyType::THREE_INCH].into_iter().flatten() {
            let path = FloppyType::file(dir.join(kind.key));
            assert!(is_imd(&path), "{path:?}");
            kind.create(&path).unwrap();
            let mut disc = FloppyImage::load(&path).unwrap();
            assert_eq!((disc.cylinders(), disc.double_sided()), (kind.cylinders, kind.sides == 2), "{}", kind.key);
            assert!((0..kind.cylinders).all(|c| disc.track(c, 0).is_none() && disc.track_mut(c, 1).is_none()));
            // One track formatted, the rest stays as it was.
            disc.set_track(3, 0, Track::formatted(Mode::Mfm250, 3, 0, 9, 512, 0xe5));
            disc.save_if_modified().unwrap();
            let disc = FloppyImage::load(&path).unwrap();
            assert_eq!((disc.cylinders(), disc.double_sided()), (kind.cylinders, kind.sides == 2));
            assert!(disc.track(3, 0).is_some() && disc.track(4, 0).is_none());
            // Never over another disc.
            let before = std::fs::read(&path).unwrap();
            assert!(kind.create(&path).unwrap_err().ends_with("already exists"));
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod raw_tests {
    use super::*;

    #[test]
    fn a_dmk_track_says_its_data_rate_by_its_length() {
        for (len, mode) in [(6400u16, Mode::Mfm250), (10560, Mode::Mfm500)] {
            let mut d = vec![0; 16 + len as usize];
            d[1] = 1;
            d[2..4].copy_from_slice(&len.to_le_bytes());
            d[4] = 0x10;
            d[16..18].copy_from_slice(&0x8090u16.to_le_bytes());
            d[16 + 0x90..][..5].copy_from_slice(&[0xfe, 0, 0, 1, 2]);
            d[16 + 0x90 + 20..][..2].copy_from_slice(&[0xa1, 0xfb]);
            let image = parse_dmk(Path::new("a.dmk"), &d).unwrap();
            assert_eq!(image.track(0, 0).unwrap().mode, mode, "{len} bytes");
        }
    }

    #[test]
    fn raw_360k_round_trip() {
        let dir = std::env::temp_dir().join(format!("dunnock-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("d.img");
        let data: Vec<u8> = (0..368_640u32).map(|i| (i / 512) as u8).collect();
        std::fs::write(&p, &data).unwrap();
        let mut img = FloppyImage::load(&p).unwrap();
        assert_eq!(img.cylinders(), 40);
        assert!(img.double_sided());
        let t = img.tracks[1][1].as_ref().unwrap();
        assert_eq!(t.sectors.len(), 9);
        // Cylinder 1, head 1, sector 1 is block 27.
        assert_eq!(t.sectors[0].data[0], 27);
        img.tracks[0][0].as_mut().unwrap().sectors[0].data[0] = 0xAA;
        img.modified = true;
        img.save_if_modified().unwrap();
        let back = std::fs::read(&p).unwrap();
        assert_eq!(back.len(), 368_640);
        assert_eq!(back[0], 0xAA);
        assert_eq!(&back[1..], &data[1..]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A floppy that has to be saved as IMD leaves alone what already has
    /// the name `NAME.imd`: another disk, or an earlier session's changes.
    #[test]
    fn a_converted_floppy_never_replaces_another_image() {
        let dir = std::env::temp_dir().join(format!("dunnock-convert-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("d.img");
        std::fs::write(&p, vec![0u8; 368_640]).unwrap();
        std::fs::write(dir.join("d.imd"), b"another disk").unwrap();
        let mut img = FloppyImage::load(&p).unwrap();
        // Reformatted into a layout a raw image cannot hold.
        img.set_track(0, 0, Track::formatted(Mode::Fm250, 0, 0, 16, 128, 0xe5));
        img.save_if_modified().unwrap();
        assert_eq!(img.path, dir.join("d-2.imd"));
        assert_eq!(std::fs::read(dir.join("d.imd")).unwrap(), b"another disk");
        assert_eq!(std::fs::read(&p).unwrap(), vec![0u8; 368_640], "the original is as it was");
        // Later saves go to the same file.
        img.set_track(1, 0, Track::formatted(Mode::Fm250, 1, 0, 16, 128, 0xe5));
        img.save_if_modified().unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        assert!(FloppyImage::load(&img.path).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
