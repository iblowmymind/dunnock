//! The Alto disk controller and its Diablo 31/44 drives (Alto Hardware
//! Manual section 6).  The controller is mostly microcode: a sector task
//! (KSEC, task 4) woken by each sector pulse and a word task (KWD, task
//! 16B) woken at every word boundary while enabled.  This models the
//! hardware those tasks drive: the KDATA, KADR, KCOM and KSTAT registers,
//! the record shift register, seeks, and the serial data path.
//!
//! Data path.  A sector passes the head as about 327 word cells (a cell is
//! one word time: 60 cycles on a Diablo 31).  The cells of the sector under
//! the head are synthesised from the stored page the way the controller
//! writes them: for each of the header (2 words), label (8) and data (256)
//! records a zero preamble, a sync word 000001B, the words from the highest
//! memory address down, and a checksum (521B XOR the words).  At each cell
//! boundary:
//! - transfer on, record being written: KDATA-out goes into the cell now
//!   starting (written data reaches the disk one word time after KDATA_);
//! - transfer on, record being read or checked: the cell just finished is
//!   the input word; while hunting for sync (WFFO=0) no wakeup is given
//!   until a nonzero (sync) word has passed;
//! - and the word task is woken unless WDINHIB.
//! Written cells are parsed back into header, label and data (by finding
//! each sync after its zero gap) at the end of the sector.

use std::io;
use std::path::PathBuf;

use crate::config::Config;
use crate::machine::dolphin::altopack::{AltoPack, PAGE_WORDS};

use super::io::{T_KSEC, T_KWD};

/// Word cells per sector.  The Diablo 31 peak bit rate is 1.6 MHz (the
/// manual's 1.22 MHz "average" counts only the 256 data words), so a word
/// cell is 10 us and a 3.33 ms sector holds about 333 of them.  The write
/// layout (34-word header preamble, 3-word record preambles, 5-word
/// postambles) needs 327 cells after the word task starts a few cells into
/// the sector, and the read postamble must end before the next sector mark.
const CELLS: usize = 333;
/// Synthesised layout: header preamble and the gap after each record.
const PREAMBLE: usize = 31;
const GAP: usize = 10;
/// KCOM bits (BUS[1-5]).
const XFEROFF: u16 = 0o40000;
const WDINHIB: u16 = 0o20000;
const WFFO: u16 = 0o4000;
const SENDADR: u16 = 0o2000;
const TOWTT: u16 = 0o66000;
/// Record lengths.
const RECLEN: [usize; 3] = [2, 8, 256];

pub struct Drive {
    pub pack: Option<AltoPack>,
    pub path: Option<PathBuf>,
    raw: bool,
    pub dirty: bool,
    cylinder: usize,
    /// Cycle at which the current seek ends.
    seek_end: u64,
}

impl Drive {
    fn empty() -> Drive {
        Drive { pack: None, path: None, raw: true, dirty: false, cylinder: 0, seek_end: 0 }
    }

    fn open(path: PathBuf) -> io::Result<Drive> {
        let bytes = std::fs::read(&path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        let raw = !AltoPack::is_copydisk(&bytes);
        let pack = AltoPack::parse(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
        if pack.sectors != 12 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{}: the Alto needs 12 sectors per track, found {} (use Dolphin or Dorado for 14)", path.display(), pack.sectors)));
        }
        // A CopyDisk dump is a read-only source even if named *.dsk.
        let path = if !raw && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dsk")) {
            path.with_extension("copy.dsk")
        } else {
            path
        };
        Ok(Drive { pack: Some(pack), path: Some(path), raw, dirty: false, cylinder: 0, seek_end: 0 })
    }

    fn split_second_drive(&mut self) -> Option<Drive> {
        let p = self.pack.as_mut()?;
        let per = p.cylinders * p.heads * p.sectors;
        if p.pages.len() == per {
            return None;
        }
        let second = AltoPack { cylinders: p.cylinders, heads: p.heads, sectors: p.sectors, pages: p.pages.split_off(per) };
        Some(Drive { pack: Some(second), path: self.path.as_ref().map(|p| p.with_extension("1.dsk")), raw: false, ..Drive::empty() })
    }

    fn save(&mut self) -> io::Result<()> {
        let (Some(pack), Some(path)) = (&self.pack, &self.path) else { return Ok(()) };
        if !self.dirty {
            return Ok(());
        }
        let mut out = Vec::with_capacity(pack.pages.len() * 534);
        for p in &pack.pages {
            out.extend_from_slice(&[0, 0]);
            for w in p.iter() {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        // CopyDisk dumps are read-only sources: save beside them.
        let dest = if self.raw { path.clone() } else { path.with_extension("dsk") };
        crate::host::media::write_atomic(&dest, &out)?;
        self.dirty = false;
        Ok(())
    }
}

pub struct Disk {
    pub drives: [Drive; 2],
    paired_dump: bool,
    /// Cycles per sector and per revolution.
    sector_cycles: u64,
    /// Cycle within the sector; sector number under the head.
    scycle: u64,
    sector: u16,
    cell: usize,
    cell_phase: u64,
    track: Vec<u16>,
    track_written: bool,
    track_key: Option<(usize, usize, usize, usize)>,

    kdata_out: u16,
    kdata_in: u16,
    kcom: u16,
    /// KADR: modes of records 0-2 (0 read, 1 check, 2/3 write) and no-transfer.
    modes: [u8; 3],
    no_xfer: bool,
    head: usize,
    select: usize,
    record: usize,
    hunting_found: bool,

    seek_fail: bool,
    late: bool,
    ckerr: bool,
    s12: bool,
    code: u16,
    strobe_end: u64,

    wake_ksec: bool,
    wake_kwd: bool,
    wdinit: bool,
    pub fast: bool,
    pub transfers: u64,
}

fn cfg_drive(p: Option<&PathBuf>) -> io::Result<Drive> {
    match p {
        Some(p) => Drive::open(p.clone()),
        None => Ok(Drive::empty()),
    }
}

impl Disk {
    pub fn new(cfg: &Config) -> io::Result<Disk> {
        let mut d0 = cfg_drive(cfg.hard_disk.as_ref())?;
        let second = cfg.options.get("alto.disk1").filter(|s| !s.is_empty()).map(PathBuf::from);
        let paired = d0.split_second_drive();
        let paired_dump = paired.is_some();
        let d1 = if let Some(other) = paired {
            if second.is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "the CopyDisk image already occupies both Diablo drives"));
            }
            other
        } else {
            let mut other = cfg_drive(second.as_ref())?;
            if other.split_second_drive().is_some() {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "mount a two-drive CopyDisk image in drive 0"));
            }
            other
        };
        // A Diablo 44 pack (406 cylinders) turns at 25 ms, a Diablo 31 at 40.
        let d44 = d0.pack.as_ref().is_some_and(|p| p.cylinders > 203);
        let rev_ns: u64 = if d44 { 25_000_000 } else { 40_000_000 };
        Ok(Disk {
            drives: [d0, d1],
            paired_dump,
            sector_cycles: rev_ns / 12 / super::cpu::CYCLE_NS,
            scycle: 0,
            sector: 0,
            cell: 0,
            cell_phase: 0,
            track: vec![0; CELLS + 2],
            track_written: false,
            track_key: None,
            kdata_out: 0,
            kdata_in: 0,
            kcom: TOWTT,
            modes: [0; 3],
            no_xfer: false,
            head: 0,
            select: 0,
            record: 0,
            hunting_found: false,
            seek_fail: false,
            late: false,
            ckerr: false,
            s12: false,
            code: 0,
            strobe_end: 0,
            wake_ksec: false,
            wake_kwd: false,
            wdinit: true,
            fast: cfg.fast_disks,
            transfers: 0,
        })
    }

    pub fn reset(&mut self) {
        self.kcom = TOWTT;
        self.wdinit = true;
        self.wake_kwd = false;
        // The sector task runs its reset entry (KSEC: clear the DCB pointer
        // and the stored disk address) before the emulator queues the boot
        // DCB, so its wakeup is pending as the reset ends.
        self.wake_ksec = true;
    }

    fn drive(&self) -> &Drive {
        &self.drives[self.select]
    }

    fn not_ready(&self) -> bool {
        self.drive().pack.is_none()
    }

    fn seeking(&self, cycle: u64) -> bool {
        cycle < self.drive().seek_end
    }

    pub fn status(&self, cycle: u64) -> u16 {
        (self.sector << 12)
            | 0o7400
            | (self.seek_fail as u16) << 7
            | (self.seeking(cycle) as u16) << 6
            | (self.not_ready() as u16) << 5
            | (self.late as u16) << 4
            | (self.s12 as u16) << 3
            | (self.ckerr as u16) << 2
            | self.code
    }

    pub fn wakeups(&self) -> u16 {
        (self.wake_ksec as u16) << T_KSEC | (self.wake_kwd as u16) << T_KWD
    }

    fn mode(&self) -> u8 {
        self.modes[self.record.min(2)]
    }

    fn writing(&self) -> bool {
        self.mode() >= 2
    }

    /// The page under the head: (drive, virtual page) if there is one.
    fn page_index(&self) -> Option<(usize, usize)> {
        let d = &self.drives[self.select];
        let p = d.pack.as_ref()?;
        let (c, h, s) = (d.cylinder, self.head, self.sector as usize);
        if c >= p.cylinders || h >= p.heads || s >= p.sectors {
            return None;
        }
        Some((self.select, (c * p.heads + h) * p.sectors + s))
    }

    /// Build the cells of the sector under the head from its stored page.
    fn synthesize(&mut self) {
        let key = self.page_index().map(|(d, v)| (d, v, self.head, self.sector as usize));
        if self.track_key == key && key.is_some() {
            return;
        }
        if self.track_written {
            return;
        }
        self.track_key = key;
        self.track.iter_mut().for_each(|w| *w = 0);
        let Some((d, v)) = self.page_index() else { return };
        let page = self.drives[d].pack.as_ref().unwrap().pages[v];
        let mut k = PREAMBLE;
        let mut off = 0;
        for (r, &n) in RECLEN.iter().enumerate() {
            if r > 0 {
                k += GAP;
            }
            self.track[k] = 1;
            k += 1;
            let words = &page[off..off + n];
            let mut cks: u16 = 0o521;
            for &w in words.iter().rev() {
                if k < self.track.len() {
                    self.track[k] = w;
                }
                cks ^= w;
                k += 1;
            }
            if k < self.track.len() {
                self.track[k] = cks;
            }
            k += 1;
            off += n;
        }
    }

    /// Parse a written sector's cells back into its page.
    fn store_track(&mut self) {
        if !self.track_written {
            return;
        }
        self.track_written = false;
        let Some((d, v)) = self.track_key.map(|(d, v, _, _)| (d, v)) else { return };
        let mut page = self.drives[d].pack.as_ref().unwrap().pages[v];
        let mut k = 0;
        let mut off = 0;
        for &n in RECLEN.iter() {
            while k < CELLS && self.track[k] == 0 {
                k += 1;
            }
            if k >= CELLS || k + n + 1 >= self.track.len() {
                break;
            }
            k += 1; // the sync word
            for i in 0..n {
                page[off + n - 1 - i] = self.track[k + i];
            }
            k += n + 1; // words and checksum
            off += n;
        }
        let drv = &mut self.drives[d];
        if let Some(p) = drv.pack.as_mut() {
            if p.pages[v] != page {
                p.pages[v] = page;
                drv.dirty = true;
            }
        }
        let _ = PAGE_WORDS;
    }

    #[inline]
    pub fn clock(&mut self, cycle: u64) {
        if self.scycle == 0 {
            // Sector pulse.
            self.store_track();
            self.track_key = None;
            self.sector = (self.sector + 1) % 12;
            self.cell = 0;
            self.wake_ksec = true;
            self.wdinit = true;
            self.hunting_found = false;
            // The word task runs only once the sector task has enabled it
            // for this sector (section 6): a command ends at the sector
            // pulse, so the word task stays asleep until KSEC writes KCOMM.
            // Without this the word task can start REC0 before KSEC has
            // run and KSEC then overwrites KNMARW (R33, shared with KNMAR).
            self.kcom |= WDINHIB;
            self.wake_kwd = false;
        }
        self.scycle += 1;
        // Remainder of scycle * CELLS / sector_cycles. It returns to
        // zero at the sector pulse, including on 25 ms Diablo 44 drives.
        self.cell_phase += CELLS as u64;
        if self.cell_phase >= self.sector_cycles {
            self.cell_phase -= self.sector_cycles;
            self.word_boundary(self.cell, cycle);
            self.cell += 1;
        }
        if self.scycle >= self.sector_cycles {
            self.scycle = 0;
        }
    }

    /// The end of word cell `k`.
    fn word_boundary(&mut self, k: usize, _cycle: u64) {
        let xfer = self.kcom & XFEROFF == 0;
        let mut wake = self.kcom & WDINHIB == 0;
        if self.kcom & WFFO != 0 {
            self.hunting_found = false;
        }
        if xfer {
            self.synthesize();
            if self.writing() {
                if k + 1 < self.track.len() {
                    self.track[k + 1] = self.kdata_out;
                    self.track_written = true;
                }
                self.kdata_in = self.track[k];
            } else {
                self.kdata_in = self.track.get(k).copied().unwrap_or(0);
                if self.kcom & WFFO == 0 && !self.hunting_found {
                    if self.kdata_in != 0 {
                        self.hunting_found = true;
                    }
                    wake = false;
                }
            }
            if wake && self.wake_kwd {
                self.late = true;
            }
        }
        if wake {
            self.wake_kwd = true;
            if xfer {
                self.transfers += 1;
            }
        }
    }

    pub fn bus_source(&mut self, bs: u8, cycle: u64) -> u16 {
        match bs {
            3 => self.status(cycle),
            4 => self.kdata_in,
            _ => 0xffff,
        }
    }

    pub fn f1(&mut self, task: u8, f1: u8, bus: u16, cycle: u64) {
        match f1 {
            3 => {
                if task == T_KSEC {
                    self.wake_ksec = false;
                } else {
                    self.wake_kwd = false;
                    self.wdinit = false;
                }
            }
            0o11 => {
                // STROBE: seek to KDATA's cylinder (or restore).
                if self.kcom & SENDADR != 0 {
                    self.strobe_end = cycle + 10;
                    let sel = ((self.kdata_out >> 1) & 1) as usize;
                    let target = if self.kdata_out & 1 != 0 { 0 } else { ((self.kdata_out >> 3) & 0o777) as usize };
                    let fast = self.fast;
                    let d = &mut self.drives[sel];
                    let max = d.pack.as_ref().map_or(203, |p| p.cylinders);
                    if target >= max {
                        self.seek_fail = true;
                    } else {
                        let dt = (target as f64 - d.cylinder as f64).abs();
                        let ms = if fast { 0.5 } else { 15.0 + 8.6 * dt.sqrt() };
                        d.seek_end = cycle + (ms * 1e6 / super::cpu::CYCLE_NS as f64) as u64;
                        d.cylinder = target;
                    }
                }
            }
            0o12 => {
                // KSTAT_: BUS[12], BUS[14-15]; a 0 in BUS[13] marks a
                // checksum error (the bit is ORed in, low true).
                self.s12 = bus & 0o10 != 0;
                if bus & 4 == 0 {
                    self.ckerr = true;
                }
                self.code = bus & 3;
            }
            0o13 => self.record = (self.record + 1).min(3),
            0o14 => {
                self.seek_fail = false;
                self.late = false;
                self.ckerr = false;
            }
            0o15 => self.kcom = bus & 0o76000,
            0o16 => {
                self.modes = [((bus >> 6) & 3) as u8, ((bus >> 4) & 3) as u8, ((bus >> 2) & 3) as u8];
                self.no_xfer = bus & 2 != 0;
                self.head = ((self.kdata_out >> 2) & 1) as usize;
                self.select = ((self.kdata_out >> 1) & 1) as usize;
                self.record = 0;
            }
            0o17 => self.kdata_out = bus,
            _ => {}
        }
    }

    pub fn f2(&mut self, task: u8, f2: u8, _bus: u16, cycle: u64) -> u16 {
        let init = if task == T_KWD && self.wdinit { 0o37 } else { 0 };
        match f2 {
            0o10 => init,
            0o11 => {
                init | match self.mode() {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                }
            }
            0o12 => init | [0, 2, 3, 1][self.record & 3],
            0o13 => !self.no_xfer as u16,
            0o14 => (self.not_ready() || self.seeking(cycle)) as u16,
            // A drive that is not there (or not ready) is fatal: the OS probes
            // for drive 1 with a no-transfer command and expects it to post
            // a not-ready status rather than retry forever.  A seek in
            // progress is not fatal, so the sector task idles until it ends.
            0o15 => !(self.seek_fail || self.late || self.not_ready()) as u16,
            0o16 => (cycle < self.strobe_end) as u16,
            _ => 0,
        }
    }

    pub fn flush(&mut self, unsaved: &mut crate::machine::Failures) {
        self.store_track();
        // Save a two-drive dump as a pair, even if the guest only wrote one.
        if self.paired_dump && self.drives.iter().any(|d| d.dirty) {
            for drive in &mut self.drives {
                drive.dirty = true;
            }
        }
        for d in self.drives.iter_mut() {
            unsaved.check("Diablo pack", d.save());
        }
    }

    pub fn debug_state(&self) -> String {
        format!(
            "sector {} cell {} kcom {:o} modes {:?} rec {} head {} sel {} cyl {} transfers {} st {:o}",
            self.sector, self.cell, self.kcom, self.modes, self.record, self.head, self.select, self.drives[self.select].cylinder, self.transfers, self.status(0)
        )
    }
}

pub fn disk_types() -> Vec<(&'static str, String)> {
    vec![
        ("diablo31", "2.5MB Diablo 31 (203 cyl, 2 heads, 12 sectors)".to_string()),
        ("diablo44", "5MB Diablo 44 (406 cyl, 2 heads, 12 sectors)".to_string()),
    ]
}

/// A blank pack: every page's header holds its own address, labels free.
pub fn new_disk(kind: &str, path: &std::path::Path) -> Result<String, String> {
    let cyl = match kind.to_ascii_lowercase().as_str() {
        "diablo31" | "31" => 203,
        "diablo44" | "44" => 406,
        _ => return Err(format!("unknown Alto disk type {kind} (diablo31, diablo44)")),
    };
    let mut free = [0u16; PAGE_WORDS];
    free[2..10].fill(0xffff);
    let mut p = AltoPack { cylinders: cyl, heads: 2, sectors: 12, pages: vec![free; cyl * 24] };
    for v in 0..p.pages.len() {
        p.pages[v][1] = p.real_da(v);
    }
    let mut d = Drive { pack: Some(p), path: Some(path.to_path_buf()), raw: true, dirty: true, cylinder: 0, seek_end: 0 };
    d.save().map_err(|e| e.to_string())?;
    Ok(format!("Alto {kind} pack ({cyl} cylinders), blank"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_copydisk_saves_both_drives_and_preserves_source() {
        let dir = std::env::temp_dir().join(format!("dunnock-alto-pair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pair.bfs");
        let source: Vec<u8> = [7u16, 3, 10, 1, 2, 12, 2, 2, 7].into_iter().flat_map(u16::to_be_bytes).collect();
        std::fs::write(&path, &source).unwrap();
        let mut cfg = Config::default();
        cfg.hard_disk = Some(path.clone());
        let mut disk = Disk::new(&cfg).unwrap();
        disk.drives[1].pack.as_mut().unwrap().pages[0][10] = 123;
        disk.drives[1].dirty = true;
        let mut unsaved = crate::machine::Failures::default();
        disk.flush(&mut unsaved);
        unsaved.finish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), source);
        cfg.options.insert("alto.disk1".into(), dir.join("pair.1.dsk").display().to_string());
        assert!(Disk::new(&cfg).is_err());
        cfg.hard_disk = Some(dir.join("pair.dsk"));
        let reopened = Disk::new(&cfg).unwrap();
        for (orig, saved) in disk.drives.iter().zip(reopened.drives.iter()) {
            assert_eq!(orig.pack.as_ref().unwrap().pages, saved.pack.as_ref().unwrap().pages);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cell_boundaries_stay_in_phase_across_sectors() {
        for rev_ns in [25_000_000, 40_000_000] {
            let mut disk = Disk::new(&Config::default()).unwrap();
            disk.sector_cycles = rev_ns / 12 / crate::machine::alto::cpu::CYCLE_NS;
            for cycle in 0..disk.sector_cycles * 2 {
                disk.clock(cycle);
                let elapsed = cycle % disk.sector_cycles + 1;
                assert_eq!(disk.cell as u64, elapsed * CELLS as u64 / disk.sector_cycles);
            }
        }
    }
}
