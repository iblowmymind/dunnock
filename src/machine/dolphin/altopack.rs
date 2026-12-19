//! Alto disk packs as found in archives, for installation into an AltoD0
//! partition of the Dolphin's SA4000.
//!
//! Two image layouts are read:
//! - raw Diablo images: 267 little-endian words per page in virtual
//!   address order (a pad word, the 2-word header, the 8-word label and
//!   256 data words), 12 sectors x 2 heads;
//! - CopyDisk dumps (.bfs, .disk): a stream of big-endian blocks
//!   [length, type, ...]: HereAreDiskParams (3: disk type, cylinders,
//!   heads, sectors, ...), HereIsDiskPage (6: header, label, and data
//!   unless the page is free) and EndOfTransfer (7).

/// Words of header, label and data kept per page.
pub const PAGE_WORDS: usize = 266;

pub struct AltoPack {
    pub cylinders: usize,
    pub heads: usize,
    pub sectors: usize,
    /// Pages in virtual address order: header, label, data.
    pub pages: Vec<[u16; PAGE_WORDS]>,
}

impl AltoPack {
    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    /// Virtual page number of a real disk address in this pack's shape.
    pub fn vda(&self, da: u16) -> Option<usize> {
        let s = (da >> 12) as usize;
        let c = ((da >> 3) & 0o777) as usize;
        let h = ((da >> 2) & 1) as usize;
        let d = ((da >> 1) & 1) as usize;
        if s >= self.sectors || h >= self.heads || c >= self.cylinders {
            return None;
        }
        let v = ((d * self.cylinders + c) * self.heads + h) * self.sectors + s;
        (d == 0 || v < self.pages.len()).then_some(v)
    }

    /// Real disk address of a virtual page number in this pack's shape.
    pub fn real_da(&self, v: usize) -> u16 {
        // Pages past the first disk are on disk 1 of a two-disk file
        // system (DA bit 14, Disks.d).
        let per = self.cylinders * self.heads * self.sectors;
        let (d, v) = (v / per, v % per);
        let s = v % self.sectors;
        let h = (v / self.sectors) % self.heads;
        let c = v / (self.sectors * self.heads);
        ((s as u16) << 12) | ((c as u16) << 3) | ((h as u16) << 2) | ((d as u16 & 1) << 1)
    }

    /// Early CopyDisk (BasicMesa.disk) omits the seventh word, nDisks.
    pub fn is_copydisk(bytes: &[u8]) -> bool {
        matches!(bytes, [0, 6 | 7, 0, 3, ..])
    }

    pub fn parse(bytes: &[u8]) -> Result<AltoPack, String> {
        if Self::is_copydisk(bytes) {
            AltoPack::from_copydisk(bytes)
        } else {
            AltoPack::from_raw(bytes)
        }
    }

    pub fn from_raw(bytes: &[u8]) -> Result<AltoPack, String> {
        const RAW: usize = 267 * 2;
        if bytes.is_empty() || !bytes.len().is_multiple_of(RAW) {
            return Err("not a whole number of 267-word Alto pages".into());
        }
        let n = bytes.len() / RAW;
        if !n.is_multiple_of(24) {
            return Err(format!("{n} pages is not a whole number of 12-sector cylinders"));
        }
        let pages = bytes
            .chunks(RAW)
            .map(|p| {
                let mut page = [0u16; PAGE_WORDS];
                for (i, w) in page.iter_mut().enumerate() {
                    let o = (i + 1) * 2;
                    *w = u16::from_le_bytes([p[o], p[o + 1]]);
                }
                page
            })
            .collect();
        Ok(AltoPack { cylinders: n / 24, heads: 2, sectors: 12, pages })
    }

    pub fn from_copydisk(bytes: &[u8]) -> Result<AltoPack, String> {
        let w: Vec<u16> = bytes.chunks(2).map(|b| u16::from_be_bytes([b[0], *b.get(1).unwrap_or(&0)])).collect();
        let mut i = 0;
        let mut pack: Option<AltoPack> = None;
        while i + 1 < w.len() {
            let (len, ty) = (w[i] as usize, w[i + 1]);
            if len < 2 || i + len > w.len() {
                return Err(format!("CopyDisk block at word {i} runs past the end"));
            }
            let blk = &w[i..i + len];
            match ty {
                3 => {
                    if len < 6 {
                        return Err("short CopyDisk parameter block".into());
                    }
                    let (c, h, s) = (blk[3] as usize, blk[4] as usize, blk[5] as usize);
                    let disks = blk.get(6).copied().unwrap_or(1) as usize;
                    if !(1..=512).contains(&c) || !(1..=2).contains(&h) || !(1..=15).contains(&s) || !(1..=2).contains(&disks) {
                        return Err(format!("unexpected Alto pack shape {disks} disks of {c}x{h}x{s}"));
                    }
                    // Free pages are sent without data: they carry the
                    // free label (all ones) and zero data.
                    let mut free = [0u16; PAGE_WORDS];
                    free[2..10].fill(0xffff);
                    let mut p = AltoPack { cylinders: c, heads: h, sectors: s, pages: vec![free; disks * c * h * s] };
                    for v in 0..p.pages.len() {
                        let da = p.real_da(v);
                        p.pages[v][1] = da;
                    }
                    pack = Some(p);
                }
                6 => {
                    let p = pack.as_mut().ok_or("CopyDisk page before the disk parameters")?;
                    if len < 12 {
                        return Err("short CopyDisk page block".into());
                    }
                    let v = p.vda(blk[3]).ok_or_else(|| format!("CopyDisk page has a bad address {:o}", blk[3]))?;
                    let page = &mut p.pages[v];
                    let n = (len - 2).min(PAGE_WORDS);
                    page.fill(0);
                    page[..n].copy_from_slice(&blk[2..2 + n]);
                }
                7 => break,
                _ => return Err(format!("unknown CopyDisk block type {ty}")),
            }
            i += len;
        }
        pack.ok_or_else(|| "no CopyDisk disk parameters".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copydisk_old_and_two_drive_parameters() {
        let parse = |w: &[u16]| AltoPack::parse(&w.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>());
        assert_eq!(parse(&[6, 3, 10, 203, 2, 12, 2, 7]).unwrap().pages(), 4872);
        let p = parse(&[7, 3, 10, 1, 2, 12, 2, 12, 6, 0, 2, 0, 0, 0, 512, 1, 1, 0, 121, 2, 7]).unwrap();
        assert_eq!(p.pages(), 48);
        assert_eq!(p.pages[24][9], 121);
        assert_eq!(p.pages[0][9], 0xffff);
        assert_eq!(p.pages[47][1], 0xb006);
    }

    #[test]
    fn copydisk_stream_is_decoded() {
        // Parameters for a 1-cylinder, 2-head, 14-sector pack, one full
        // page and one free page, then the end.
        let mut w: Vec<u16> = vec![7, 3, 10, 1, 2, 14, 1];
        let da = (3u16 << 12) | (1 << 2); // sector 3, head 1
        w.extend_from_slice(&[268, 6, 0, da, 1, 2, 3, 4, 5, 6, 7, 8]);
        w.extend((0..256).map(|i| i as u16));
        w.extend_from_slice(&[12, 6, 0, 0, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff]);
        w.extend_from_slice(&[2, 7]);
        let bytes: Vec<u8> = w.iter().flat_map(|v| v.to_be_bytes()).collect();
        let p = AltoPack::parse(&bytes).unwrap();
        assert_eq!((p.cylinders, p.heads, p.sectors, p.pages()), (1, 2, 14, 28));
        let v = 14 + 3;
        assert_eq!(p.pages[v][1], da);
        assert_eq!(p.pages[v][2..10], [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(p.pages[v][10 + 255], 255);
        assert_eq!(p.pages[0][2], 0xffff);
        assert_eq!(p.real_da(v), da);
    }
}
