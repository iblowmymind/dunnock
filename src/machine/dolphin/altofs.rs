//! The Alto file system on an [`AltoPack`]: reading the directory and
//! files, and adding files, so that software kept in archives as separate
//! files (Smalltalk-80 for the Dolphin, for instance) can be put on an
//! Alto partition.
//!
//! The format is from AltoFileSys.d and Disks.d (Alto OS sources, CHM):
//! - every page has a label [next DA, previous DA, blank, byte count, page
//!   number, version, serial number (2 words)] where the DAs are real disk
//!   addresses; a free page has an all-ones FID (version, serial number);
//! - page 0 of a file is its leader page (times, name, properties, hints);
//!   the data pages follow, all full (512 bytes) except the last, which
//!   holds fewer than 512 bytes (possibly none);
//! - SysDir, whose leader is at virtual address 1, holds directory
//!   entries [type(6) length(10), FP (5 words), name (BCPL string)];
//! - DiskDescriptor holds the KDH header (16 words) and the bit table of
//!   pages in use, indexed by virtual address, most significant bit first.

use super::altopack::{AltoPack, PAGE_WORDS};

const LABEL: usize = 2;
const DATA: usize = 10;
const FREE_LABEL: [u16; 8] = [0xffff; 8];

/// A page is free when its label's FID (version, serial number) is all
/// ones (AltoFileSys.d freePageFid); the other label words are left as
/// they were when the OS released the page.
fn is_free_label(l: &[u16]) -> bool {
    l[5..8] == [0xffff; 3]
}

/// The file pointer of a file: serial number, version, leader page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fp {
    pub sn: [u16; 2],
    pub version: u16,
    pub leader: usize,
}

impl Fp {
    fn words(&self) -> [u16; 5] {
        [self.sn[0], self.sn[1], self.version, 0, self.leader as u16]
    }
}

#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    pub fp: Fp,
}

/// Alto time (seconds since 1 January 1901, GMT) of 15 November 1982.
const FILE_TIME: u32 = 2_667_686_400;

impl AltoPack {
    /// Apply import options to an in-memory copy, before creating a native
    /// disk. The Dorado harness still accepts the original D1ALTO variables.
    pub fn prepare(path: &std::path::Path, cfg: &crate::config::Config, model: &str) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut pack = Self::parse(&bytes)?;
        let option = |key: &str| {
            cfg.option(&format!("{model}.alto_{key}")).filter(|s| !s.trim().is_empty()).map(str::to_owned).or_else(|| {
                if model != "dorado" {
                    return None;
                }
                std::env::var(format!("D1ALTO{}", key.to_ascii_uppercase())).ok()
            })
        };
        if model == "dorado" && option("disks").as_deref() == Some("2") {
            pack.add_second_disk()?;
        }
        if let Some(keep) = option("keep") {
            let keep: Vec<_> = keep.split(',').map(|s| s.trim().trim_end_matches('.').to_ascii_lowercase()).collect();
            for entry in pack.directory()? {
                let name = entry.name.trim_end_matches('.').to_ascii_lowercase();
                if name != "sysdir" && name != "diskdescriptor" && !keep.contains(&name) {
                    pack.delete_file(&entry.name)?;
                }
            }
        }
        if let Some(del) = option("del") {
            for name in del.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                pack.delete_file(name)?;
            }
        }
        if let Some(files) = option("add") {
            for file in files.split(',').map(str::trim).filter(|f| !f.is_empty()) {
                let base = std::path::Path::new(file).file_name().and_then(|s| s.to_str()).ok_or_else(|| format!("invalid file name: {file}"))?;
                let name = base.split('!').next().unwrap_or(base);
                let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
                pack.add_file(name.strip_suffix(".1").unwrap_or(name), &data)?;
            }
        }
        if model == "dorado" && std::env::var_os("D1ALTOLS").is_some() {
            for e in pack.directory()? {
                eprintln!("{:6} {}", pack.chain(&e.fp)?.len(), e.name);
            }
            eprintln!("free pages: {}", pack.free_pages()?);
        }
        if let Some(v) = option("vmem") {
            let n = if v == "max" {
                pack.largest_free_runs(2)?.saturating_sub(2).min(pack.free_pages()?.saturating_sub(200))
            } else {
                v.parse().ok().filter(|&n| n <= pack.pages()).ok_or_else(|| format!("invalid Lisp.VirtualMem page count: {v}"))?
            };
            pack.add_file("Lisp.VirtualMem", &vec![0u8; n * 512])?;
        }
        Ok(pack)
    }

    fn label(&self, v: usize) -> &[u16] {
        &self.pages[v][LABEL..LABEL + 8]
    }

    /// The virtual addresses of a file's pages, leader first, following
    /// the label chain and checking serial numbers and page numbers.
    pub fn chain(&self, fp: &Fp) -> Result<Vec<usize>, String> {
        let mut v = fp.leader;
        let mut out = Vec::new();
        loop {
            if v >= self.pages() {
                return Err(format!("file page {v} lies outside the pack"));
            }
            let l = self.label(v);
            if l[6] != fp.sn[0] || l[7] != fp.sn[1] || l[4] as usize != out.len() {
                return Err(format!("page {v} is not page {} of file {:o}/{:o}", out.len(), fp.sn[0], fp.sn[1]));
            }
            out.push(v);
            if l[0] == 0 {
                return Ok(out);
            }
            v = self.vda(l[0]).ok_or_else(|| format!("bad next address {:o} on page {v}", l[0]))?;
            if out.len() > self.pages() {
                return Err("label chain loops".into());
            }
        }
    }

    /// The contents of a file (its data pages).
    pub fn read_file(&self, fp: &Fp) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        for &v in &self.chain(fp)?[1..] {
            let n = (self.label(v)[3] as usize).min(512);
            let data = &self.pages[v][DATA..];
            out.extend((0..n).map(|i| (data[i / 2] >> if i % 2 == 0 { 8 } else { 0 }) as u8));
        }
        Ok(out)
    }

    /// SysDir's file pointer, from the label of its leader page.
    fn sysdir(&self) -> Fp {
        let l = self.label(1);
        Fp { sn: [l[6], l[7]], version: l[5], leader: 1 }
    }

    /// The directory, as (byte offset of the entry, entry) pairs.
    fn dir_entries(&self, dir: &[u8]) -> Vec<(usize, Option<DirEntry>)> {
        let word = |i: usize| u16::from_be_bytes([dir[i], dir[i + 1]]);
        let mut out = Vec::new();
        let mut i = 0;
        while i + 2 <= dir.len() {
            let h = word(i);
            let len = (h & 0x3ff) as usize * 2;
            if len == 0 || i + len > dir.len() {
                break;
            }
            let e = (h >> 10 == 1 && len >= 13).then(|| {
                let fpw: Vec<u16> = (0..5).map(|k| word(i + 2 + 2 * k)).collect();
                let n = dir[i + 12] as usize;
                let name = dir[i + 13..(i + 13 + n).min(i + len)].iter().map(|&b| b as char).collect();
                DirEntry { name, fp: Fp { sn: [fpw[0], fpw[1]], version: fpw[2], leader: fpw[4] as usize } }
            });
            out.push((i, e));
            i += len;
        }
        out
    }

    pub fn directory(&self) -> Result<Vec<DirEntry>, String> {
        let dir = self.read_file(&self.sysdir())?;
        Ok(self.dir_entries(&dir).into_iter().filter_map(|e| e.1).collect())
    }

    pub fn lookup(&self, name: &str) -> Result<Option<DirEntry>, String> {
        let want = alto_name(name);
        Ok(self.directory()?.into_iter().find(|e| e.name.eq_ignore_ascii_case(&want)))
    }

    /// Rewrite a file's contents in place, keeping its page count (used for
    /// SysDir and DiskDescriptor), or growing it with pages from `alloc`.
    fn rewrite(&mut self, fp: &Fp, bytes: &[u8], bt: &mut BitTable) -> Result<(), String> {
        let mut pages = self.chain(fp)?;
        let need = bytes.len() / 512 + 1;
        while pages.len() - 1 < need {
            let v = bt.alloc_near(*pages.last().unwrap()).ok_or("the disk is full")?;
            pages.push(v);
        }
        if pages.len() - 1 > need {
            return Err("a system file would shrink".into());
        }
        self.write_chain(fp, &pages, bytes);
        // Keep the leader's end-of-file hint (hintLastPageFa) true: the OS
        // appends to a file (SysDir in particular) from it.
        let last = *pages.last().unwrap();
        let hint = [last as u16, (pages.len() - 1) as u16, (bytes.len() % 512) as u16];
        self.pages[pages[0]][DATA + 253..DATA + 256].copy_from_slice(&hint);
        Ok(())
    }

    /// Write the data pages of a file whose leader is pages[0], setting
    /// every label.
    fn write_chain(&mut self, fp: &Fp, pages: &[usize], bytes: &[u8]) {
        for (n, &v) in pages.iter().enumerate() {
            let next = pages.get(n + 1).map_or(0, |&p| self.real_da(p));
            let prev = if n == 0 { 0 } else { self.real_da(pages[n - 1]) };
            let count = if n == 0 { 512 } else { (bytes.len() - (n - 1) * 512).min(512) };
            let label = [next, prev, 0, count as u16, n as u16, fp.version, fp.sn[0], fp.sn[1]];
            self.pages[v][LABEL..LABEL + 8].copy_from_slice(&label);
            if n > 0 {
                let chunk = &bytes[(n - 1) * 512..(n - 1) * 512 + count];
                let data = &mut self.pages[v][DATA..];
                data.fill(0);
                for (i, b) in chunk.iter().enumerate() {
                    data[i / 2] |= (*b as u16) << if i % 2 == 0 { 8 } else { 0 };
                }
            }
        }
    }

    /// Add a file (replacing one of the same name), allocating its pages
    /// consecutively where possible.
    pub fn add_file(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let name = alto_name(name);
        if name.len() > 39 {
            return Err(format!("{name}: Alto file names have at most 39 characters"));
        }
        if self.lookup(&name)?.is_some() {
            self.delete_file(&name)?;
        }
        let dd = self.lookup("DiskDescriptor")?.ok_or("no DiskDescriptor")?;
        let mut ddb = self.read_file(&dd.fp)?;
        let mut bt = self.bit_table(&ddb)?;
        let n = bytes.len() / 512 + 2;
        let pages = bt.alloc_run(n).ok_or_else(|| format!("{name}: the disk has no room for {n} pages"))?;
        // Next serial number.
        let w = |b: &[u8], i: usize| u16::from_be_bytes([b[2 * i], b[2 * i + 1]]);
        let sn = ((w(&ddb, 4) as u32 & 0x1fff) << 16 | w(&ddb, 5) as u32) + 1;
        let fp = Fp { sn: [(sn >> 16) as u16 & 0x1fff, sn as u16], version: 1, leader: pages[0] };
        self.write_chain(&fp, &pages, bytes);
        // Leader page.
        let last = *pages.last().unwrap();
        let mut ld = [0u16; 256];
        for t in 0..3 {
            ld[2 * t] = (FILE_TIME >> 16) as u16;
            ld[2 * t + 1] = FILE_TIME as u16;
        }
        let mut nb = vec![name.len() as u8];
        nb.extend(name.bytes());
        for (i, b) in nb.iter().enumerate() {
            ld[6 + i / 2] |= (*b as u16) << if i % 2 == 0 { 8 } else { 0 };
        }
        ld[246] = (26 << 8) | 210;
        // Consecutive (bit 0) only when the pages really are: programs
        // that trust it compute page addresses instead of following labels.
        if pages.windows(2).all(|w| w[1] == w[0] + 1) {
            ld[247] = 0x8000;
        }
        ld[248..253].copy_from_slice(&self.sysdir().words());
        ld[253..256].copy_from_slice(&[last as u16, (pages.len() - 1) as u16, (bytes.len() % 512) as u16]);
        self.pages[pages[0]][DATA..].copy_from_slice(&ld);
        // Directory entry.
        let sysdir = self.sysdir();
        let mut dir = self.read_file(&sysdir)?;
        let mut entry: Vec<u8> = Vec::new();
        let len_words = (12 + nb.len()).div_ceil(2);
        entry.extend(((1u16 << 10) | len_words as u16).to_be_bytes());
        for v in fp.words() {
            entry.extend(v.to_be_bytes());
        }
        entry.extend(&nb);
        entry.resize(len_words * 2, 0);
        // A free entry big enough (split if larger), else the end.
        let slot = self.dir_entries(&dir).into_iter().find_map(|(i, e)| {
            let free = (u16::from_be_bytes([dir[i], dir[i + 1]]) & 0x3ff) as usize * 2;
            (e.is_none() && u16::from_be_bytes([dir[i], dir[i + 1]]) >> 10 == 0 && (free == entry.len() || free >= entry.len() + 2))
                .then_some((i, free))
        });
        match slot {
            Some((i, free)) => {
                dir[i..i + entry.len()].copy_from_slice(&entry);
                if free > entry.len() {
                    let rest = ((free - entry.len()) / 2) as u16;
                    dir[i + entry.len()..i + entry.len() + 2].copy_from_slice(&rest.to_be_bytes());
                }
            }
            None => {
                let end = self.dir_entries(&dir).last().map_or(0, |&(i, _)| i + (u16::from_be_bytes([dir[i], dir[i + 1]]) & 0x3ff) as usize * 2);
                dir.truncate(end);
                dir.extend(&entry);
            }
        }
        self.rewrite(&sysdir, &dir, &mut bt)?;
        // DiskDescriptor: last serial number, free count, bit table.
        ddb[8..12].copy_from_slice(&[(fp.sn[0] >> 8) as u8, fp.sn[0] as u8, (fp.sn[1] >> 8) as u8, fp.sn[1] as u8]);
        bt.store(&mut ddb);
        self.rewrite(&dd.fp, &ddb, &mut bt.clone())?;
        Ok(())
    }

    /// Extend a one-disk file system onto a second, empty drive of the same
    /// shape (KDH nDisks = 2), as the Alto OS's two-disk file systems are:
    /// the new pages are free, and the DiskDescriptor's bit table grows to
    /// cover them.
    pub fn add_second_disk(&mut self) -> Result<(), String> {
        let per = self.cylinders * self.heads * self.sectors;
        if self.pages.len() != per {
            return Err("the pack already has two disks".into());
        }
        let dd = self.lookup("DiskDescriptor")?.ok_or("no DiskDescriptor")?;
        let mut ddb = self.read_file(&dd.fp)?;
        let old = self.bit_table(&ddb)?;
        let mut free = [0u16; PAGE_WORDS];
        free[LABEL..LABEL + 8].fill(0xffff);
        for v in per..2 * per {
            self.pages.push(free);
            let da = self.real_da(v);
            self.pages[v][1] = da;
        }
        let size = (2 * per).div_ceil(16);
        let mut bt = BitTable { words: vec![0; size], pages: 2 * per };
        for v in 0..per {
            bt.set(v, old.get(v));
        }
        ddb[0..2].copy_from_slice(&2u16.to_be_bytes());
        ddb[14..16].copy_from_slice(&(size as u16).to_be_bytes());
        if ddb.len() < 32 + 2 * size {
            ddb.resize(32 + 2 * size, 0);
        }
        let old_end = 32 + 2 * old.words.len();
        ddb[old_end..32 + 2 * size].fill(0);
        // Allocate any new DiskDescriptor pages first, then store the
        // table that records them.
        let mut probe = bt.clone();
        self.rewrite(&dd.fp, &ddb, &mut probe)?;
        let bt = self.bit_table(&ddb)?;
        bt.store(&mut ddb);
        self.rewrite(&dd.fp, &ddb, &mut bt.clone())
    }

    /// Remove a file: free its pages and its directory entry.
    pub fn delete_file(&mut self, name: &str) -> Result<(), String> {
        let e = self.lookup(name)?.ok_or_else(|| format!("{name}: no such file"))?;
        let dd = self.lookup("DiskDescriptor")?.ok_or("no DiskDescriptor")?;
        let mut ddb = self.read_file(&dd.fp)?;
        let mut bt = self.bit_table(&ddb)?;
        for v in self.chain(&e.fp)? {
            self.pages[v][LABEL..LABEL + 8].copy_from_slice(&FREE_LABEL);
            bt.set(v, false);
        }
        let sysdir = self.sysdir();
        let mut dir = self.read_file(&sysdir)?;
        for (i, de) in self.dir_entries(&dir) {
            if de.is_some_and(|d| d.fp == e.fp) {
                dir[i] &= 0x03; // type 0, length kept
            }
        }
        self.rewrite(&sysdir, &dir, &mut bt)?;
        bt.store(&mut ddb);
        self.rewrite(&dd.fp, &ddb, &mut bt.clone())?;
        Ok(())
    }

    /// The DiskDescriptor's bit table, with every page whose label does not
    /// carry the free FID marked busy as well: a pack dumped while its OS
    /// held the bit table in memory can have a stale copy on the disk.
    fn bit_table(&self, ddb: &[u8]) -> Result<BitTable, String> {
        let mut bt = BitTable::from_descriptor(ddb, self.pages())?;
        for v in 0..bt.pages.min(self.pages()) {
            if !is_free_label(&self.pages[v][LABEL..LABEL + 8]) {
                bt.set(v, true);
            }
        }
        Ok(bt)
    }

    /// The longest run of consecutive free pages: the largest file that
    /// can be made contiguous (as Lisp.VirtualMem must be), counting its
    /// leader page.
    pub fn largest_free_run(&self) -> Result<usize, String> {
        Ok(self.largest_free_runs(1)?)
    }

    /// The pages in the `k` longest free runs together: the largest file
    /// that can be made in at most `k` extents.
    pub fn largest_free_runs(&self, k: usize) -> Result<usize, String> {
        let dd = self.lookup("DiskDescriptor")?.ok_or("no DiskDescriptor")?;
        let bt = self.bit_table(&self.read_file(&dd.fp)?)?;
        let mut lens: Vec<usize> = bt.free_runs().into_iter().map(|r| r.1).collect();
        lens.sort_unstable_by(|a, b| b.cmp(a));
        Ok(lens.iter().take(k).sum())
    }

    /// The number of runs of consecutive pages a file occupies.
    pub fn extents(&self, name: &str) -> Result<usize, String> {
        let e = self.lookup(&alto_name(name))?.ok_or_else(|| format!("{name}: no such file"))?;
        let c = self.chain(&e.fp)?;
        Ok(c.windows(2).filter(|w| w[1] != w[0] + 1).count() + 1)
    }

    pub fn free_pages(&self) -> Result<usize, String> {
        let dd = self.lookup("DiskDescriptor")?.ok_or("no DiskDescriptor")?;
        let bt = self.bit_table(&self.read_file(&dd.fp)?)?;
        Ok((0..bt.pages).filter(|&v| !bt.get(v)).count())
    }
}

/// Alto file names end in a period.
fn alto_name(name: &str) -> String {
    if name.ends_with('.') { name.to_string() } else { format!("{name}.") }
}

#[derive(Clone)]
struct BitTable {
    words: Vec<u16>,
    pages: usize,
}

impl BitTable {
    fn from_descriptor(dd: &[u8], pages: usize) -> Result<BitTable, String> {
        let w = |i: usize| u16::from_be_bytes([dd[2 * i], dd[2 * i + 1]]);
        if dd.len() < 32 {
            return Err("short DiskDescriptor".into());
        }
        let size = w(7) as usize;
        if dd.len() < 32 + 2 * size || size * 16 < pages {
            return Err("DiskDescriptor bit table does not cover the disk".into());
        }
        Ok(BitTable { words: (0..size).map(|i| w(16 + i)).collect(), pages })
    }

    fn store(&self, dd: &mut [u8]) {
        for (i, w) in self.words.iter().enumerate() {
            dd[32 + 2 * i..34 + 2 * i].copy_from_slice(&w.to_be_bytes());
        }
        let free = (0..self.pages).filter(|&v| !self.get(v)).count() as u16;
        dd[18..20].copy_from_slice(&free.to_be_bytes());
    }

    fn get(&self, v: usize) -> bool {
        self.words[v / 16] & (0x8000 >> (v % 16)) != 0
    }

    fn set(&mut self, v: usize, used: bool) {
        if used {
            self.words[v / 16] |= 0x8000 >> (v % 16);
        } else {
            self.words[v / 16] &= !(0x8000 >> (v % 16));
        }
    }

    /// n consecutive free pages if there are, else any n free pages.
    fn alloc_run(&mut self, n: usize) -> Option<Vec<usize>> {
        let mut run = 0;
        for v in 1..self.pages {
            run = if self.get(v) { 0 } else { run + 1 };
            if run == n {
                let r: Vec<usize> = (v + 1 - n..=v).collect();
                r.iter().for_each(|&p| self.set(p, true));
                return Some(r);
            }
        }
        // No single run: take the longest runs first, so the file has as
        // few extents as possible (Lisp's vmem file map has few entries).
        let mut runs = self.free_runs();
        runs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut free = Vec::new();
        for (start, len) in runs {
            let k = len.min(n - free.len());
            free.extend(start..start + k);
            if free.len() == n {
                break;
            }
        }
        free.sort_unstable();
        (free.len() == n).then(|| {
            free.iter().for_each(|&p| self.set(p, true));
            free
        })
    }

    /// The runs of free pages, as (first page, length), in address order.
    fn free_runs(&self) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        let mut v = 1;
        while v < self.pages {
            if self.get(v) {
                v += 1;
                continue;
            }
            let start = v;
            while v < self.pages && !self.get(v) {
                v += 1;
            }
            runs.push((start, v - start));
        }
        runs
    }

    fn alloc_near(&mut self, after: usize) -> Option<usize> {
        let v = (after + 1..self.pages).chain(1..after).find(|&v| !self.get(v))?;
        self.set(v, true);
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    /// ALTOPACK=<pack>: list its directory and free space.
    fn list_pack() {
        let p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        eprintln!("{}x{}x{}", p.cylinders, p.heads, p.sectors);
        for e in p.directory().unwrap() {
            let n = p.read_file(&e.fp).map(|b| b.len() as i64).unwrap_or(-1);
            eprintln!("{:40} sn {:o}/{:o} leader {} bytes {}", e.name, e.fp.sn[0], e.fp.sn[1], e.fp.leader, n);
        }
        eprintln!("free pages: {}", p.free_pages().unwrap());
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack>: adding, replacing and deleting files round-trips.
    fn add_file_round_trips() {
        let mut p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        let free = p.free_pages().unwrap();
        let data: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        p.add_file("Test.data", &data).unwrap();
        let e = p.lookup("test.DATA").unwrap().unwrap();
        assert_eq!(p.read_file(&e.fp).unwrap(), data);
        assert_eq!(p.free_pages().unwrap(), free - 11);
        p.add_file("Test.data", &data[..1024]).unwrap();
        let e = p.lookup("Test.data").unwrap().unwrap();
        assert_eq!(p.read_file(&e.fp).unwrap(), &data[..1024]);
        assert_eq!(p.free_pages().unwrap(), free - 4);
        p.delete_file("Test.data").unwrap();
        assert!(p.lookup("Test.data").unwrap().is_none());
        assert_eq!(p.free_pages().unwrap(), free);
        // Everything else still reads.
        for e in p.directory().unwrap() {
            p.read_file(&e.fp).unwrap();
        }
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack> ALTOFILE=<name> [ALTOADD=<file>]: show a file's
    /// leader page and labels.
    fn show_file() {
        let mut p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        if let Ok(f) = std::env::var("ALTOADD") {
            p.add_file(&std::env::var("ALTOFILE").unwrap(), &std::fs::read(f).unwrap()).unwrap();
        }
        let e = p.lookup(&std::env::var("ALTOFILE").unwrap()).unwrap().unwrap();
        eprintln!("{e:?}");
        let ch = p.chain(&e.fp).unwrap();
        for (n, &v) in ch.iter().enumerate().take(3).chain(ch.iter().enumerate().skip(ch.len().saturating_sub(2))) {
            let w: Vec<String> = p.pages[v][..10].iter().map(|x| format!("{x:o}")).collect();
            eprintln!("page {n} vda {v}: {}", w.join(" "));
        }
        let ld: Vec<String> = p.pages[ch[0]][10..].iter().map(|x| format!("{x:o}")).collect();
        eprintln!("leader: {}", ld.join(" "));
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack> ALTOFROM=<name> ALTOOUT=<file>: extract a file.
    fn extract_file() {
        let p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        let e = p.lookup(&std::env::var("ALTOFROM").unwrap()).unwrap().unwrap();
        std::fs::write(std::env::var("ALTOOUT").unwrap(), p.read_file(&e.fp).unwrap()).unwrap();
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack>: directory entries with their byte offsets.
    fn dir_offsets() {
        let p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        let dir = p.read_file(&p.sysdir()).unwrap();
        for (i, e) in p.dir_entries(&dir) {
            eprintln!("{i:6} page {:2} {:?}", i / 512 + 1, e.map(|e| (e.name, e.fp.leader, p.real_da(e.fp.leader))));
        }
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack> [ALTOADD=<f,f..>]: "realDA name page" for every page.
    fn page_map() {
        let mut p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        for f in std::env::var("ALTOADD").unwrap_or_default().split(',').filter(|f| !f.is_empty()) {
            let base = std::path::Path::new(f).file_name().unwrap().to_string_lossy().to_string();
            p.add_file(base.strip_suffix(".1").unwrap_or(&base), &std::fs::read(f).unwrap()).unwrap();
        }
        for e in p.directory().unwrap() {
            for (n, v) in p.chain(&e.fp).unwrap().into_iter().enumerate() {
                println!("{:o} {} {n}", p.real_da(v), e.name);
            }
        }
    }

    #[test]
    #[ignore]
    /// ALTOPACK=<pack> ALTOVDA=<vda>[,<vda>]: a page's header and label, bit.
    fn show_page() {
        let p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        let dd = p.lookup("DiskDescriptor").unwrap().unwrap();
        let bt = super::BitTable::from_descriptor(&p.read_file(&dd.fp).unwrap(), p.pages()).unwrap();
        for v in std::env::var("ALTOVDA").unwrap().split(',') {
            let v: usize = v.parse().unwrap();
            let w: Vec<String> = p.pages[v][..10].iter().map(|x| format!("{x:o}")).collect();
            eprintln!("vda {v} da {:o}: {} used {}", p.real_da(v), w.join(" "), bt.get(v));
        }
    }
}

#[cfg(test)]
mod find_tests {
    #[test]
    #[ignore]
    /// ALTOPACK=<pack> ALTOWORDS=<w>,<w>,... (octal): the pages whose data
    /// starts with those words, with their header and label.
    fn find_page() {
        let p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        let pat: Vec<u16> = std::env::var("ALTOWORDS").unwrap().split(',').map(|w| u16::from_str_radix(w, 8).unwrap()).collect();
        for (v, page) in p.pages.iter().enumerate() {
            if page[10..].windows(pat.len()).any(|w| w == &pat[..]) {
                let w: Vec<String> = page[..10].iter().map(|x| format!("{x:o}")).collect();
                eprintln!("vda {v} da {:o}: {}", p.real_da(v), w.join(" "));
            }
        }
        for e in p.directory().unwrap() {
            eprintln!("{:30} sn {:o} {:o} leader {}", e.name, e.fp.sn[0], e.fp.sn[1], e.fp.leader);
        }
    }
}

#[cfg(test)]
mod census_tests {
    #[test]
    #[ignore]
    /// ALTOPACK=<pack> [ALTOKEEP=<name>,...]: pages by label serial number
    /// (after deleting every file not kept), flagging serials no directory
    /// entry owns.
    fn label_census() {
        let mut p = super::AltoPack::parse(&std::fs::read(std::env::var("ALTOPACK").unwrap()).unwrap()).unwrap();
        if let Ok(keep) = std::env::var("ALTOKEEP") {
            let keep: Vec<String> = keep.split(',').map(|k| k.to_ascii_lowercase()).collect();
            for e in p.directory().unwrap() {
                let n = e.name.trim_end_matches('.').to_ascii_lowercase();
                if n != "sysdir" && n != "diskdescriptor" && !keep.contains(&n) {
                    p.delete_file(&e.name).unwrap();
                }
            }
        }
        let owners: std::collections::HashMap<(u16, u16), String> =
            p.directory().unwrap().into_iter().map(|e| ((e.fp.sn[0], e.fp.sn[1]), e.name)).collect();
        let mut by_sn: std::collections::BTreeMap<(u16, u16), (usize, usize)> = Default::default();
        for v in 0..p.pages() {
            let l = p.label(v);
            if !super::is_free_label(l) {
                by_sn.entry((l[6], l[7])).or_insert((0, v)).0 += 1;
            }
        }
        for (sn, (n, v)) in by_sn {
            let l: Vec<String> = p.label(v).iter().map(|w| format!("{w:o}")).collect();
            println!("sn {:o}/{:o}: {n} pages {} e.g. vda {v}: {}", sn.0, sn.1, owners.get(&sn).map_or("(no directory entry)", |s| s), l.join(" "));
        }
        println!("free: {}", p.free_pages().unwrap());
    }
}

#[cfg(test)]
mod compare_tests {
    #[test]
    #[ignore]
    /// SA4000=<saved disk> ALTOFILE=<name> HOSTFILE=<path> [PART=1]: compare
    /// a file on an AltoD0 partition with a host file, page by page.
    fn compare_partition_file() {
        let disk = crate::machine::dolphin::rdc::Sa4000::load(std::path::Path::new(&std::env::var("SA4000").unwrap())).unwrap();
        let part = std::env::var("PART").ok().and_then(|p| p.parse().ok()).unwrap_or(1);
        let p = disk.alto_partition(part);
        let e = p.lookup(&std::env::var("ALTOFILE").unwrap()).unwrap().unwrap();
        let a = p.read_file(&e.fp).unwrap();
        let b = std::fs::read(std::env::var("HOSTFILE").unwrap()).unwrap();
        println!("partition file {} bytes, host file {} bytes", a.len(), b.len());
        let pages = b.len().div_ceil(512);
        let mut diff = Vec::new();
        for pg in 0..pages {
            let (x, y) = (&a[(pg * 512).min(a.len())..((pg + 1) * 512).min(a.len())], &b[pg * 512..((pg + 1) * 512).min(b.len())]);
            let words = x.chunks(2).zip(y.chunks(2)).filter(|(u, v)| u != v).count() + y.len().saturating_sub(x.len()) / 2;
            if words > 0 {
                diff.push((pg, words));
            }
        }
        println!("{} of {pages} pages differ", diff.len());
        let l: Vec<String> = diff.iter().take(200).map(|(p, w)| format!("{p}:{w}")).collect();
        println!("{}", l.join(" "));
    }
}
