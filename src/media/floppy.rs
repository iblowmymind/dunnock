//! Sector-level floppy disk model with ImageDisk (.IMD) and DMK readers.
//!
//! Both the 8010's WD1797 path and the 6085's i8272 path work at the sector
//! level, so a disk is a set of tracks, each holding sectors with their ID
//! fields (C/H/R/N) and data.  Images are always written back as IMD.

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

pub struct FloppyImage {
    pub path: PathBuf,
    pub comment: String,
    /// tracks[cyl][head]
    pub tracks: Vec<[Option<Track>; 2]>,
    pub write_protected: bool,
    pub modified: bool,
    /// When the image was last written back while running.
    last_flush: Option<std::time::Instant>,
    flush_failed: bool,
}

impl FloppyImage {
    pub fn blank(path: &Path, cylinders: usize) -> FloppyImage {
        FloppyImage {
            path: path.to_path_buf(),
            comment: "IMD 1.18: Dunnock blank disk\r\n".into(),
            tracks: (0..cylinders).map(|_| [None, None]).collect(),
            write_protected: false,
            modified: false,
            last_flush: None,
            flush_failed: false,
        }
    }

    /// Load an image, choosing the format from its contents.
    pub fn load(path: &Path) -> io::Result<FloppyImage> {
        let data = fs::read(path)?;
        if data.starts_with(b"IMD") {
            parse_imd(path, &data)
        } else if is_dmk(&data) {
            parse_dmk(path, &data)
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidData, "unrecognised floppy image (expected IMD or DMK)"))
        }
    }

    pub fn cylinders(&self) -> usize {
        self.tracks.len()
    }

    pub fn double_sided(&self) -> bool {
        self.tracks.iter().any(|t| t[1].is_some())
    }

    pub fn track(&self, cyl: usize, head: usize) -> Option<&Track> {
        self.tracks.get(cyl).and_then(|t| t[head & 1].as_ref())
    }

    pub fn track_mut(&mut self, cyl: usize, head: usize) -> Option<&mut Track> {
        self.tracks.get_mut(cyl).and_then(|t| t[head & 1].as_mut())
    }

    pub fn set_track(&mut self, cyl: usize, head: usize, t: Track) {
        while self.tracks.len() <= cyl {
            self.tracks.push([None, None]);
        }
        self.tracks[cyl][head & 1] = Some(t);
        self.modified = true;
    }

    /// Write back (as IMD) if modified.  Non-IMD sources are written alongside
    /// with an `.imd` extension so the original is never clobbered.
    pub fn save_if_modified(&mut self) -> io::Result<()> {
        if !self.modified || self.write_protected {
            return Ok(());
        }
        let is_imd = self.path.extension().map(|e| e.eq_ignore_ascii_case("imd")).unwrap_or(false);
        if !is_imd {
            self.path.set_extension("imd");
        }
        let bytes = self.to_imd();
        let tmp = self.path.with_extension("imd.tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &self.path)?;
        self.modified = false;
        Ok(())
    }

    /// Write the image back if it changed and a second has passed since the
    /// last write-back; called from the run loop, so a crash loses at most
    /// the last second's floppy writes.
    pub fn flush_due(&mut self) {
        if !self.modified || self.write_protected || self.flush_failed {
            return;
        }
        let now = std::time::Instant::now();
        if self.last_flush.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(1)) {
            return;
        }
        self.last_flush = Some(now);
        if let Err(e) = self.save_if_modified() {
            eprintln!("floppy {}: write-back failed ({e}); it will be saved on eject or exit", self.path.display());
            self.flush_failed = true;
        }
    }

    pub fn to_imd(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(self.comment.as_bytes());
        out.push(0x1a);
        for (cyl, pair) in self.tracks.iter().enumerate() {
            for (head, t) in pair.iter().enumerate() {
                let Some(t) = t else { continue };
                if t.sectors.is_empty() {
                    continue;
                }
                let n = t.sectors[0].n;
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
            let crc_error = matches!(kind, 5 | 6 | 7 | 8) || !present;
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
                        Some(m @ (0xfb | 0xf8 | 0xfa | 0xf9)) => {
                            if !mfm || rd(k - 1) == Some(0xa1) {
                                found = Some((k, m == 0xf8));
                                break;
                            }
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
}
