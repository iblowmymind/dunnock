//! RDC: the D0 rigid disk controller with a Shugart SA4000 drive (D0
//! Hardware Manual section 8; microcode SA4000Boot.Mc, RDC.Mc,
//! SA4000Load.Mc and AMesa Disk.Mc).
//!
//! The controller is modelled at the level of its basic sequencer
//! operations (8.5): at each physical sector pulse the DevOp command is
//! latched, and the header, label and data records are then read, written
//! or verified against the controller's 256-word buffer at the byte times of
//! the sector format (table 8.2), with data wakeups counted in a 4-bit
//! up/down counter that IOStrobe decrements.

use super::Controller;
use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const CYLINDERS: usize = 202;
pub const HEADS: usize = 8;
pub const SECTORS: usize = 28;
/// Header (2), label (8) and data (256) words per sector.
pub const SECTOR_WORDS: usize = 266;

const REV_NS: u64 = 20_000_000;
const SECTOR_NS: u64 = REV_NS / SECTORS as u64;
/// Bytes in a sector as written (table 8.2).
const SECTOR_BYTES: u64 = 642;

// DevOp register bits.
const ALLOW_WAKE: u16 = 0o4000;
const SEEK: u16 = 0o2000;
const DIR_IN: u16 = 0o1000;
const INH_HDR_ABORT: u16 = 0o400;
const HDR_WRITE: u16 = 0o200;
const HDR_READ: u16 = 0o100;
const LBL_WRITE: u16 = 0o40;
const LBL_READ: u16 = 0o20;
const LBL_VERIFY: u16 = 0o10;
const DATA_WRITE: u16 = 0o4;
const DATA_READ: u16 = 0o2;
const DATA_VERIFY: u16 = 0o1;
/// The record commands, consumed when the sector pulse copies them into
/// IntOp (RDC.Mc: after a ServiceLate "the DevOp register will still have
/// something in it").
const COMMANDS: u16 = INH_HDR_ABORT | HDR_WRITE | HDR_READ | LBL_WRITE | LBL_READ | LBL_VERIFY | DATA_WRITE | DATA_READ | DATA_VERIFY;
/// End of the label record's postamble (table 8.2): loading DevOp before
/// this in a sector is a ServiceLate.
const LABEL_END_BYTE: u64 = 59;

// Status register bits.
const ST_SERVICE_LATE: u16 = 0o2000;
const ST_SERVICE_LATE_N: u16 = 0o1000;
const ST_RATE_ERR: u16 = 0o400;
const ST_SECTOR0: u16 = 0o200;
const ST_TRACK0: u16 = 0o100;
const ST_SEEK_COMPLETE: u16 = 0o40;
const ST_DEV_SEL_OK: u16 = 0o20;

/// A Shugart SA4000 pack: header, label and data of every sector.
pub struct Sa4000 {
    pub sectors: Vec<[u16; SECTOR_WORDS]>,
    path: Option<PathBuf>,
    dirty: bool,
}

impl Sa4000 {
    pub fn index(cyl: usize, head: usize, sector: usize) -> usize {
        (cyl * HEADS + head) * SECTORS + sector
    }

    /// A freshly formatted pack: physical headers, zero labels and data.
    pub fn formatted() -> Sa4000 {
        let mut sectors = vec![[0u16; SECTOR_WORDS]; CYLINDERS * HEADS * SECTORS];
        for c in 0..CYLINDERS {
            for h in 0..HEADS {
                for s in 0..SECTORS {
                    let sec = &mut sectors[Sa4000::index(c, h, s)];
                    sec[0] = c as u16;
                    sec[1] = ((h as u16) << 8) | s as u16;
                }
            }
        }
        Sa4000 { sectors, path: None, dirty: false }
    }

    /// Load a pack image: big-endian words, SECTOR_WORDS per sector in
    /// cylinder, head, sector order.
    pub fn load(path: &Path) -> io::Result<Sa4000> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?.read_to_end(&mut bytes)?;
        let n = CYLINDERS * HEADS * SECTORS;
        if bytes.len() != n * SECTOR_WORDS * 2 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "SA4000 image has the wrong size"));
        }
        let mut sectors = vec![[0u16; SECTOR_WORDS]; n];
        for (k, sec) in sectors.iter_mut().enumerate() {
            for (i, w) in sec.iter_mut().enumerate() {
                let o = (k * SECTOR_WORDS + i) * 2;
                *w = u16::from_be_bytes([bytes[o], bytes[o + 1]]);
            }
        }
        Ok(Sa4000 { sectors, path: Some(path.to_path_buf()), dirty: false })
    }

    pub fn save_as(&self, path: &Path) -> io::Result<()> {
        let out: Vec<u8> = self.sectors.iter().flat_map(|sec| sec.iter().flat_map(|w| w.to_be_bytes())).collect();
        crate::host::media::write_atomic(path, &out)
    }

    /// A new pack holding Alto pack `pack` as Alto partition 1, with the
    /// InitialAltoD0 microcode `initial` (the boot file's bytes) on
    /// cylinder 0 for the boot PROM.
    pub fn from_alto_pack(pack: &super::altopack::AltoPack, initial: &[u8]) -> io::Result<Self> {
        if initial.is_empty() || !initial.len().is_multiple_of(2) || initial.len() > (HEADS - 1) * SECTORS * 512 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid InitialAltoD0 boot file length"));
        }
        let words: Vec<_> = initial.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        let mut disk = Self::formatted();
        disk.install_boot_file(&words);
        disk.install_alto_partition(1, pack).map_err(io::Error::other)?;
        Ok(disk)
    }

    pub fn set_path(&mut self, path: &Path) {
        self.path = Some(path.to_path_buf());
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty {
            if let Some(p) = self.path.clone() {
                self.save_as(&p)?;
            }
            self.dirty = false;
        }
        Ok(())
    }

    /// Install a microcode boot file (.eb) as the boot chain read by the boot
    /// PROM and Initial: cylinder 0 from head 1 sector 0 onward, each label's
    /// last word holding the packed address of the next sector (177777b at
    /// the end).
    pub fn install_boot_file(&mut self, words: &[u16]) {
        let pages: Vec<&[u16]> = words.chunks(256).collect();
        // SA4000Boot: "Microcode begins at [0,1,0] and continues on
        // sequential sectors."
        let addrs: Vec<(usize, usize)> = (0..pages.len()).map(|k| (1 + k / SECTORS, k % SECTORS)).collect();
        for (k, page) in pages.iter().enumerate() {
            let (h, s) = addrs[k];
            let sec = &mut self.sectors[Sa4000::index(0, h, s)];
            sec[0] = 0;
            sec[1] = ((h as u16) << 8) | s as u16;
            sec[2..10].fill(0);
            sec[9] = match addrs.get(k + 1) {
                Some(&(nh, ns)) => ((nh as u16) << 5) | ns as u16,
                None => 0xffff,
            };
            sec[10..].fill(0);
            sec[10..10 + page.len()].copy_from_slice(page);
        }
        self.dirty = true;
    }

    /// Install an Alto pack as an AltoD0 Alto partition (1 or 2).
    ///
    /// AltoD0 (Disk.Mc) emulates Alto disks of up to 14 sectors x 2 heads x
    /// 406 cylinders: Alto cylinder c lives on SA4000 track
    /// (8 + 812(partition-1) + c), i.e. cylinder track/8 head track%8, and
    /// Alto (sector s, head h) uses Shugart sector 2s+h for its header
    /// [0, DA] and label, while its data field is in the following sector
    /// (the label must be checked by microcode before the data transfer may
    /// start).
    ///
    /// EraseDisk.bcpl offers both 12 and 14 sectors on drives that can
    /// read sector 13. Leave the last two sectors free on 12-sector media.
    pub fn install_alto_partition(&mut self, partition: usize, pack: &super::altopack::AltoPack) -> Result<usize, String> {
        if !(1..=2).contains(&partition) {
            return Err("AltoD0 partitions are numbered 1 and 2".into());
        }
        if pack.heads != 2 || !matches!(pack.sectors, 12 | 14) || pack.cylinders > 406 {
            return Err(format!(
                "an AltoD0 partition takes up to 406 cylinders, 2 heads and 12 or 14 sectors, not {}x{}x{}",
                pack.cylinders, pack.heads, pack.sectors
            ));
        }
        let base = 8 + 812 * (partition - 1);
        if pack.pages() > pack.cylinders * pack.heads * pack.sectors {
            return Err("this SA4000 import takes a single Alto drive".into());
        }
        // Format the partition as AltoD0 sees it: every Shugart sector
        // carries the header of its 14-sector Alto address (the data
        // transfer verifies the header of the sector after the label even
        // when the pack uses fewer Alto sectors) and a free label.
        for c in 0..406 {
            let track = base + c;
            let (cyl, head) = (track / HEADS, track % HEADS);
            if cyl >= CYLINDERS {
                break;
            }
            for n in 0..SECTORS {
                let sec = &mut self.sectors[Sa4000::index(cyl, head, n)];
                sec[0] = 0;
                sec[1] = (((n / 2) as u16) << 12) | ((c as u16) << 3) | (((n % 2) as u16) << 2);
                sec[2..10].fill(0xffff);
                sec[10..].fill(0);
            }
        }
        for (v, w) in pack.pages.iter().enumerate() {
            let s = v % pack.sectors;
            let h = (v / pack.sectors) % 2;
            let c = v / (pack.sectors * 2);
            let track = base + c;
            let (cyl, head) = (track / HEADS, track % HEADS);
            let n = 2 * s + h;
            let sec = &mut self.sectors[Sa4000::index(cyl, head, n)];
            sec[0] = 0;
            sec[1] = pack.real_da(v);
            sec[2..10].copy_from_slice(&w[2..10]);
            let next = &mut self.sectors[Sa4000::index(cyl, head, (n + 1) % SECTORS)];
            next[10..].copy_from_slice(&w[10..]);
        }
        self.dirty = true;
        Ok(pack.pages())
    }

    /// The AltoD0 partition as an Alto pack of 406 x 2 x 14 pages: the
    /// inverse of `install_alto_partition`.
    pub fn alto_partition(&self, partition: usize) -> super::altopack::AltoPack {
        let base = 8 + 812 * (partition - 1);
        let (cylinders, heads, sectors) = (406, 2, 14);
        let mut pages = Vec::with_capacity(cylinders * heads * sectors);
        for v in 0..cylinders * heads * sectors {
            let s = v % sectors;
            let h = (v / sectors) % 2;
            let c = v / (sectors * 2);
            let track = base + c;
            let (cyl, head) = (track / HEADS, track % HEADS);
            let n = 2 * s + h;
            let mut w = [0u16; super::altopack::PAGE_WORDS];
            if cyl < CYLINDERS {
                let sec = &self.sectors[Sa4000::index(cyl, head, n)];
                w[0] = sec[0];
                w[1] = sec[1];
                w[2..10].copy_from_slice(&sec[2..10]);
                let next = &self.sectors[Sa4000::index(cyl, head, (n + 1) % SECTORS)];
                w[10..].copy_from_slice(&next[10..10 + super::altopack::PAGE_WORDS - 10]);
            }
            pages.push(w);
        }
        super::altopack::AltoPack { cylinders, heads, sectors, pages }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ev {
    SectorPulse,
    HeaderDone,
    Label6,
    LabelDone,
    /// Data word n of the record has passed the heads.
    DataWord(u16),
    SectorWake,
}

pub struct Rdc {
    pub disk: Option<Sa4000>,
    now: u64,
    devop: u16,
    /// DevOp as latched at the last sector pulse.
    intop: u16,
    drive_head: u16,
    buf: [u16; 256],
    mba: u8,
    dba: u8,
    idata: u16,
    wake_count: u8,
    abort: bool,
    /// Record (0 header, 1 label, 2 data) in which Abort was set, or None
    /// if it was already standing when the sector began.  Abort turns only
    /// the records that start after it into Nops (p12 AbortSD -> p04 g11
    /// CS'/f11i); the record in progress runs to its end with all its
    /// transfers and wakeups (p06; Manual 8.3.4).
    abort_rec: Option<u8>,
    service_late: bool,
    rate_error: bool,
    // Drive state.
    cyl: usize,
    seek_done_at: u64,
    /// When the pack is up to speed after power-on (the SA4000 takes about
    /// two minutes): until then the drive shows neither SeekComplete nor
    /// DevSelOK, so Boot falls back to the 3 Mb Ethernet ("The standard
    /// trick for forcing an ether boot is to turn power off and then back
    /// on", Dolphin Booting and MP Codes).  `D0SPINUP=<ms>` sets it.
    ready_at: u64,
    sel_pulses: u8,
    sector: usize,
    sector_start: u64,
    events: VecDeque<(u64, Ev)>,
    data_xfer: u16,
    debug: bool,
    /// The label verify words (buffer[4..11]) as they stood when the label
    /// field began: the label read from the disk is written to
    /// buffer[6..13] as the field goes by, over the words still to compare.
    verify_label: [u16; 8],
}

impl Rdc {
    pub fn new(disk: Option<Sa4000>) -> Rdc {
        let mut r = Rdc {
            disk,
            now: 0,
            devop: 0,
            intop: 0,
            drive_head: 0,
            buf: [0; 256],
            mba: 0,
            dba: 0,
            idata: 0,
            wake_count: 0,
            abort: false,
            abort_rec: None,
            service_late: false,
            rate_error: false,
            cyl: 0,
            seek_done_at: 0,
            ready_at: std::env::var("D0SPINUP").ok().and_then(|v| v.parse::<u64>().ok()).map_or(0, |ms| ms * 1_000_000),
            sel_pulses: 2,
            sector: 0,
            sector_start: 0,
            events: VecDeque::new(),
            data_xfer: 0,
            debug: std::env::var("RDCDEBUG").is_ok(),
            verify_label: [0; 8],
        };
        r.events.push_back((SECTOR_NS, Ev::SectorPulse));
        r
    }

    fn byte_time(&self, bytes: u64) -> u64 {
        self.sector_start + bytes * SECTOR_NS / SECTOR_BYTES
    }

    fn selected(&self) -> bool {
        (self.drive_head >> 4) & 3 == 0 && self.disk.is_some()
    }

    fn dev_sel_ok(&self) -> bool {
        self.selected() && self.sel_pulses >= 2 && self.now >= self.ready_at
    }

    fn head(&self) -> usize {
        (self.drive_head & 0xf) as usize
    }

    fn seek_complete(&self) -> bool {
        self.now >= self.seek_done_at && self.now >= self.ready_at
    }

    fn status(&self) -> u16 {
        let mut s = if self.service_late { ST_SERVICE_LATE } else { ST_SERVICE_LATE_N };
        if self.rate_error {
            s |= ST_RATE_ERR;
        }
        if self.sector == 0 {
            s |= ST_SECTOR0;
        }
        if self.selected() {
            if self.cyl == 0 && self.seek_complete() {
                s |= ST_TRACK0;
            }
            if self.seek_complete() {
                s |= ST_SEEK_COMPLETE;
            }
            if self.dev_sel_ok() {
                s |= ST_DEV_SEL_OK;
            }
        }
        s
    }

    fn wake(&mut self) {
        if self.wake_count < 15 {
            self.wake_count += 1;
        }
    }

    fn general_reset(&mut self) {
        // Manual 8.3.1: Reset also clears IntOp and the DevSelOK counter (p13).
        self.intop = 0;
        self.sel_pulses = 0;
        self.devop = 0;
        self.wake_count = 0;
        self.abort = false;
        self.rate_error = false;
        self.service_late = false;
    }

    fn step(&mut self, inward: bool) {
        // Buffered step: the drive accepts pulses quickly and moves the arm
        // at its own rate (20 ms track to track, 140 ms full stroke).
        let from = self.cyl;
        let to = if inward { (from + 1).min(CYLINDERS - 1) } else { from.saturating_sub(1) };
        self.cyl = to;
        let start = self.seek_done_at.max(self.now);
        let extra = if self.seek_done_at > self.now { 600_000 } else { 20_000_000 };
        self.seek_done_at = start + extra;
    }

    /// The current sector's header, label and data on the selected head.
    fn cell(&mut self) -> Option<&mut [u16; SECTOR_WORDS]> {
        // Pilot's driver takes Sector0 at a sector wakeup to mean "the next
        // sector is 0", so formatted headers number from the sector after
        // the index sector; images are kept in header (logical) order.
        let s = (self.sector + SECTORS - 1) % SECTORS;
        let (c, h) = (self.cyl, self.head());
        if h >= HEADS || !self.dev_sel_ok() {
            return None;
        }
        self.disk.as_mut().map(|d| &mut d.sectors[Sa4000::index(c, h, s)])
    }

    fn sector_pulse(&mut self) {
        // RDCOPLOG=<n>: log the outcome of the first n record operations.
        static OPLOG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
        if self.intop & COMMANDS != 0 {
            use std::sync::atomic::Ordering::Relaxed;
            if OPLOG.load(Relaxed) == usize::MAX {
                OPLOG.store(std::env::var("RDCOPLOG").ok().and_then(|v| v.parse().ok()).unwrap_or(0), Relaxed);
            }
            if OPLOG.load(Relaxed) > 0 {
                OPLOG.fetch_sub(1, Relaxed);
                let cell = self.cell().map(|c| [c[0], c[1], c[2], c[3]]);
                eprintln!(
                    "rdcop t{} c{} h{} s{} op {:o} legal {} abort {} buf {:o} {:o} {:o} {:o} cell {:?}",
                    self.now / 1_000_000, self.cyl, self.head(), self.sector, self.intop, Rdc::legal(self.intop), self.abort,
                    self.buf[0], self.buf[1], self.buf[2], self.buf[3], cell.map(|c| c.map(|v| format!("{v:o}")))
                );
            }
        }
        self.sector = (self.sector + 1) % SECTORS;
        self.sector_start += SECTOR_NS;
        if self.sel_pulses < 2 {
            self.sel_pulses += 1;
        }
        self.dba = 0;
        self.data_xfer = 0;
        self.intop = self.devop;
        self.devop &= !COMMANDS;
        self.abort_rec = None;
        let op = self.intop;
        let t = |b: u64| self.byte_time(b);
        let mut ev = vec![(t(SECTOR_BYTES), Ev::SectorPulse)];
        if op & SEEK == 0 {
            ev.push((t(20), Ev::HeaderDone));
            ev.push((t(48), Ev::Label6));
            ev.push((t(54), Ev::LabelDone));
            // A data verify moves words out of the buffer as a write does
            // (RDC.Mc: "If write or verify data, GoTo WriteData").
            if op & (DATA_READ | DATA_WRITE | DATA_VERIFY) != 0 && Rdc::legal(op) {
                let words: Vec<u16> = if op & (DATA_WRITE | DATA_VERIFY) != 0 {
                    (0..16).map(|k| k * 16).chain(std::iter::once(255)).collect()
                } else {
                    (0..16).map(|k| 16 + k * 16).chain(std::iter::once(257)).collect()
                };
                for w in words {
                    ev.push((t(70 + 2 * (w as u64 + 1)), Ev::DataWord(w)));
                }
            }
            ev.push((t(589), Ev::SectorWake));
        }
        ev.sort_by_key(|e| e.0);
        self.events = ev.into();
    }

    /// Command combinations implemented by the sequence PROM (8.3.4).
    fn legal(op: u16) -> bool {
        let hdr = if op & HDR_WRITE != 0 { 'W' } else if op & HDR_READ != 0 { 'V' } else { 'N' };
        let lbl = if op & LBL_WRITE != 0 {
            'W'
        } else if op & LBL_READ != 0 {
            'R'
        } else if op & LBL_VERIFY != 0 {
            'V'
        } else {
            'N'
        };
        let data = match (op & DATA_WRITE != 0, op & DATA_READ != 0, op & DATA_VERIFY != 0) {
            (_, _, true) => 'V',
            (true, _, _) => 'W',
            (_, true, _) => 'R',
            _ => 'N',
        };
        matches!(
            (hdr, lbl, data),
            ('N', 'N', 'N')
                | ('V', 'N', 'N')
                | ('V', 'W', 'N')
                | ('V', 'W', 'W')
                | ('V', 'R', _)
                | ('V', 'V', _)
                | ('W', 'N', 'N')
                // Not in the May 1979 table, but issued by AltoD0's Alto
                // disk emulation (Disk.Mc: "verify, nop, read", "verify,
                // nop, write", "write, nop, write"), which ran on
                // production RDCs: the data record follows the header.
                // It writes a page's header and label in one sector and its
                // data in the next (HeaderWriteOrCheck, rdcLabelWrite).
                | ('V', 'N', 'R')
                | ('V', 'N', 'W')
                | ('W', 'N', 'W')
                | ('W', 'W', 'N')
        )
    }

    fn event(&mut self, ev: Ev) {
        let op = if Rdc::legal(self.intop) { self.intop } else { 0 };
        let rec: u8 = match ev {
            Ev::HeaderDone => 0,
            Ev::Label6 | Ev::LabelDone => 1,
            Ev::DataWord(_) => 2,
            _ => 3,
        };
        let dead = self.abort && self.abort_rec.is_none_or(|r| r < rec);
        match ev {
            Ev::SectorPulse => self.sector_pulse(),
            Ev::HeaderDone => {
                if op & HDR_WRITE != 0 && !dead {
                    let (a, b) = (self.buf[0], self.buf[1]);
                    if let Some(c) = self.cell() {
                        c[0] = a;
                        c[1] = b;
                        self.dirty();
                    }
                    self.dba = 4;
                } else if op & HDR_READ != 0 && !dead {
                    let hdr = self.cell().map(|c| [c[0], c[1]]);
                    match hdr {
                        Some(h) => {
                            if (h[0] != self.buf[0] || h[1] != self.buf[1]) && op & INH_HDR_ABORT == 0 {
                                if std::env::var_os("RDCOPLOG").is_some() {
                                    eprintln!("rdc header verify mismatch: disk {:o} {:o} expected {:o} {:o}", h[0], h[1], self.buf[0], self.buf[1]);
                                }
                                self.set_abort(Some(rec));
                            }
                            self.buf[2] = h[0];
                            self.buf[3] = h[1];
                        }
                        None => self.set_abort(Some(rec)),
                    }
                    self.dba = 4;
                    self.wake();
                }
            }
            Ev::Label6 | Ev::LabelDone => {
                let range = if ev == Ev::Label6 { 0..6 } else { 6..8 };
                if dead {
                    return;
                }
                if op & LBL_WRITE != 0 {
                    if ev == Ev::LabelDone {
                        let l: [u16; 8] = self.buf[4..12].try_into().unwrap();
                        if self.debug || std::env::var_os("RDCLBLLOG").is_some() {
                            eprintln!("rdc label write c{} h{} s{} {:?}", self.cyl, self.head(), self.sector, self.buf[0..16].iter().map(|v| format!("{v:o}")).collect::<Vec<_>>());
                        }
                        if let Some(c) = self.cell() {
                            c[2..10].copy_from_slice(&l);
                            self.dirty();
                        }
                        self.dba = 16;
                    }
                } else if op & (LBL_READ | LBL_VERIFY) != 0 {
                    let lbl = self.cell().map(|c| -> [u16; 8] { c[2..10].try_into().unwrap() });
                    let Some(lbl) = lbl else {
                        self.set_abort(Some(rec));
                        return;
                    };
                    // Verify data comes from buffer[4..11]; the label read
                    // from the disk lands in buffer[6..13].
                    if ev == Ev::Label6 {
                        self.verify_label = self.buf[4..12].try_into().unwrap();
                        if op & LBL_VERIFY != 0 && lbl != self.verify_label && std::env::var_os("RDCOPLOG").is_some() {
                            eprintln!("rdc verify buffer {:?}", self.buf[0..16].iter().map(|v| format!("{v:o}")).collect::<Vec<_>>());
                        }
                    }
                    for i in range {
                        if op & LBL_VERIFY != 0 && lbl[i] != self.verify_label[i] {
                            if std::env::var_os("RDCOPLOG").is_some() {
                                eprintln!("rdc label verify mismatch word {i}: disk {:o} expected {:o} (disk {:?} expected {:?})", lbl[i], self.verify_label[i], lbl.map(|v| format!("{v:o}")), self.verify_label.map(|v| format!("{v:o}")));
                            }
                            self.set_abort(Some(rec));
                        }
                        self.buf[6 + i] = lbl[i];
                    }
                    self.dba = if ev == Ev::Label6 { 12 } else { 16 };
                    self.wake();
                }
            }
            Ev::DataWord(w) => {
                if dead {
                    return;
                }
                if op & (DATA_WRITE | DATA_VERIFY) != 0 {
                    // Write or verify: words 0..=w leave the buffer where the
                    // preceding record left off (16 after a label, 4 after a header).
                    let verify = op & DATA_VERIFY != 0;
                    let from = self.data_xfer;
                    let upto = w.min(255);
                    let base = self.dba as usize;
                    let words: Vec<u16> = (from..=upto).map(|i| self.buf[(base + i as usize) & 0xff]).collect();
                    let mut mismatch = false;
                    if let Some(c) = self.cell() {
                        for (k, &v) in words.iter().enumerate() {
                            let i = from as usize + k;
                            if verify {
                                mismatch |= c[10 + i] != v;
                            } else {
                                c[10 + i] = v;
                            }
                        }
                    } else {
                        mismatch = true;
                    }
                    if !verify {
                        self.dirty();
                    }
                    if mismatch {
                        self.set_abort(Some(rec));
                    }
                    self.data_xfer = upto + 1;
                    if w != 255 {
                        self.wake();
                        // Manual 8.3.2 bit 7, p03: RateErrorPossible (off for
                        // the first 17 words) and the counter's '2' bit.
                        if w > 0 && self.wake_count & 2 != 0 {
                            self.rate_error = true;
                        }
                    }
                } else if op & DATA_READ != 0 {
                    // Read: data word i lands one past where the preceding record left
                    // off (buffer[17 + i] after a label); two ECC words follow.
                    let from = self.data_xfer;
                    let data = self.cell().map(|c| -> Vec<u16> { c[10..].to_vec() });
                    let Some(data) = data else {
                        self.set_abort(Some(rec));
                        return;
                    };
                    let base = self.dba as usize + 1;
                    for i in from..=w {
                        let v = if (i as usize) < 256 { data[i as usize] } else { 0 };
                        self.buf[(base + i as usize) & 0xff] = v;
                    }
                    self.data_xfer = w + 1;
                    // A wakeup after the first 17 words and after each 16
                    // more (16 in all); the record ends inside the last
                    // group, which requests none.
                    if w != 257 {
                        self.wake();
                    }
                }
            }
            // D0Mods 4/1/80, RDC item 4 (b4.1 to a15.10, IRun): sector
            // wakeups are off while the disk is not delivering clocks.
            Ev::SectorWake => {
                if self.selected() && self.now >= self.ready_at {
                    self.wake();
                }
            }
        }
    }

    fn set_abort(&mut self, rec: Option<u8>) {
        if !self.abort {
            self.abort = true;
            self.abort_rec = rec;
        }
    }

    fn dirty(&mut self) {
        if let Some(d) = self.disk.as_mut() {
            d.dirty = true;
        }
    }
}

impl Controller for Rdc {
    fn flush(&mut self) -> io::Result<()> {
        match self.disk.as_mut() {
            Some(d) => d.flush(),
            None => Ok(()),
        }
    }

    fn id(&self, _unit: usize) -> u16 {
        // Fig 8.3: the ID carries the live ServiceLate/ServiceLate' bits.
        (if self.service_late { 0o2000 } else { 0o1000 }) | 0o407 | if self.wake_count > 0 { 0o10 } else { 0 }
    }

    fn input(&mut self, _unit: usize, reg: u8) -> u16 {
        match reg {
            1 => self.status(),
            0o17 => {
                let v = self.idata;
                self.idata = self.buf[self.mba as usize];
                self.mba = self.mba.wrapping_add(1);
                v
            }
            _ => 0,
        }
    }

    fn output(&mut self, _unit: usize, reg: u8, v: u16) {
        if self.debug && reg != 4 {
            eprintln!("rdc out {reg} {v:o} @{}", self.now);
        }
        match reg {
            0 => self.general_reset(),
            1 => {
                if (v >> 4) & 3 != (self.drive_head >> 4) & 3 {
                    self.sel_pulses = 0;
                }
                self.drive_head = v;
            }
            2 => {
                self.abort = false;
                self.rate_error = false;
                self.service_late = false;
                // ErrReset clears IntOp (p04 RstAbrt/Err'), not DevOp: RDC.Mc
                // RdSectorWait relies on DevOp surviving a ServiceLate.
                self.intop = 0;
            }
            3 => {
                if v & SEEK != 0 && self.selected() {
                    self.step(v & DIR_IN != 0);
                }
                if self.now < self.byte_time(LABEL_END_BYTE) {
                    self.service_late = true;
                    self.set_abort(None);
                }
                self.devop = v;
            }
            4 => {
                self.buf[self.mba as usize] = v;
                self.mba = self.mba.wrapping_add(1);
            }
            6 => self.mba = v as u8,
            7 => {
                self.idata = self.buf[self.mba as usize];
                self.mba = self.mba.wrapping_add(1);
            }
            _ => {}
        }
    }

    fn io_fetch(&mut self, unit: usize, reg: u8, words: &[u16]) {
        for &w in words {
            self.output(unit, reg, w);
        }
    }

    fn io_store(&mut self, unit: usize, reg: u8, words: &mut [u16]) {
        for w in words.iter_mut() {
            *w = self.input(unit, reg);
        }
    }

    fn strobe(&mut self, _unit: usize) {
        self.wake_count = self.wake_count.saturating_sub(1);
    }

    fn attn(&self, _unit: usize) -> bool {
        self.abort || self.rate_error
    }

    fn wakeup(&self, _unit: usize) -> bool {
        self.wake_count > 0 && self.devop & ALLOW_WAKE != 0
    }

    fn reset(&mut self) {
        self.general_reset();
    }

    fn sync(&mut self, now: u64) {
        self.tick(now);
    }

    fn tick(&mut self, now: u64) {
        self.now = now;
        while let Some(&(t, ev)) = self.events.front() {
            if t > now {
                break;
            }
            self.events.pop_front();
            self.now = t;
            if self.debug && ev != Ev::SectorPulse || self.debug && self.intop & 0o377 != 0 {
                eprintln!("rdc {t} {ev:?} sec={} cyl={} hd={} intop={:o} abort={} wake={} buf0-3={:o} {:o} {:o} {:o}", self.sector, self.cyl, self.head(), self.intop, self.abort, self.wake_count, self.buf[0], self.buf[1], self.buf[2], self.buf[3]);
            }
            self.event(ev);
        }
        self.now = now;
    }

    fn next_event(&self) -> u64 {
        self.events.front().map(|e| e.0).unwrap_or(u64::MAX)
    }

    fn debug_state(&self) -> String {
        format!(
            "rdc cyl={} sector={} devop={:o} intop={:o} wake={} abort={} mba={:o} status={:o}",
            self.cyl,
            self.sector,
            self.devop,
            self.intop,
            self.wake_count,
            self.abort,
            self.mba,
            self.status()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Alto's NewOs erases a disk this way. The labels it left were
    /// the old ones, and it stopped with SysErr 2123.
    #[test]
    fn writing_an_alto_pages_header_writes_its_label_too() {
        let mut rdc = Rdc::new(Some(Sa4000::formatted()));
        let header = [0, 0o10014];
        let label = [1, 2, 3, 4, 5, 6, 7, 8];
        rdc.tick(2 * SECTOR_NS + SECTOR_NS / 2);
        rdc.output(0, 6, 0);
        for w in header.into_iter().chain([0, 0]).chain(label) {
            rdc.output(0, 4, w);
        }
        rdc.output(0, 3, ALLOW_WAKE | HDR_WRITE | LBL_WRITE);
        rdc.tick(4 * SECTOR_NS);
        assert!(!rdc.attn(0));
        let disk = rdc.disk.unwrap();
        let written = disk.sectors.iter().find(|s| s[..2] == header).expect("the header is written");
        assert_eq!(written[2..10], label);
    }
}
