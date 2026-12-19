//! The 8010's large-disk controller (the "TriDLion": a Dandelion with the
//! Trident disk controller in place of the Shugart one, sold as the 8037 /
//! 8000-series large-capacity server) and its Century Data Trident T-80
//! (80 MB) and T-300 (300 MB) SMD drives.
//!
//! The controller is programmed entirely by the CP disk task (task 4)
//! running TridentDLion.mc ("Large Disk Controller microcode"), the boot
//! microcode TridentInitial.mc and the IOP PROMs' Trident boot code; the
//! register contract below is what that microcode expects:
//!
//! * KCtl (out 3): bits 12-15 "sequence" (spin) one bit per drive, bits 8-11
//!   select one drive bit-significantly (0800 = drive 0 .. 0100 = drive 3);
//!   bits 4-6 the wakeup condition: 0 firmware enable (KCmd 0800), 10 any
//!   attention, 20 index found, 30 sector found, 40 data request, 60 selected
//!   drive ready; bit 7 with 48 starts the ECC-syndrome transfer.  The low
//!   nibble is the word sequencer's function for the next field.
//! * KCmd (out D): the SMD tag and bus.  Bits 13/14/15 are the control,
//!   head and cylinder tags, bits 0-9 the bus, 0800 firmware enable and
//!   0400 the interface enable.  Under the control tag the bus carries
//!   head advance (1), return to zero (2), head select (4), check reset (8),
//!   read gate (40, which also clears the drive's attention) and write gate
//!   (80); under the head tag the head number; under the cylinder tag the
//!   cylinder, which starts a seek.
//! * KStatus (in 3), low true: bit 0 disk check, 1 seek error, 3 not ready,
//!   4 busy (a seek in progress), 5 offset active, 6 end of cylinder (the
//!   head register is past the last head, so selecting head 5 tells a T-80
//!   from a T-300), 7 any attention, 8-11 attention of drive 3 .. drive 0,
//!   15 the selected drive answers.
//! * KTest (in 6), also low true: the field error latches (0800 verify
//!   error), masked by the IOCB's header, label and data masks; loading the
//!   sequencer clears them.  1000 is low while firmware is enabled (KCmd
//!   0800): the boot PROM's phase 0 waits for it before telling the IOP the
//!   boot data is in memory.
//!
//! The bits the microcode does not name were found by running the 8000
//! Series Rigid Disk Diagnostics 8.0 (Large Capacity Disk Diagnostic,
//! floppy 130K00541): Format Disk, the Confidence Test, the Physical Volume
//! Scavenger and the bad page table display all complete on both drives.
//! * KIData/KOData move one word per data request; KStrobe drops one.  The
//!   controller double-buffers (KODataA/B), so up to two requests stand.
//! * A KCtl write whose low nibble is zero keeps the sequencer function
//!   already loaded: the boot PROM (TridentBootDLion.mc) loads F882 and
//!   then waits for data requests with F840.
//!
//! The pack is kept by field rather than as a bit stream: every one of the
//! 30 sectors of a track holds a 2-word header (cylinder, head << 8 | sector),
//! a 10-word label and 256 words of data.  Image format: the 16-byte header
//! "DUNTRID1", a drive-type byte (1 = T-80, 2 = T-300) and padding, then every
//! sector, cylinder-major, as 268 little-endian words.

use super::cp::T_DISK;
use super::Ev;
use crate::machine::sched::Scheduler;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use crate::host::media::WriteBack;
use std::time::Duration;

pub const SECTORS: usize = 30;
pub const HEADER_WORDS: usize = 2;
pub const LABEL_WORDS: usize = 10;
pub const DATA_WORDS: usize = 256;
pub const SECTOR_WORDS: usize = HEADER_WORDS + LABEL_WORDS + DATA_WORDS;
const FILE_HEADER: usize = 16;
/// The Format Disk's last test pattern, left in every free page.
const PATTERN: u16 = 0x6db6;
const MAGIC: &[u8; 8] = b"DUNTRID1";

/// One word time: the drive turns at 3600 rpm with 10080 words a track.
/// The HSIO-LD board's extended round gives the disk task three clicks in
/// ten, a word every 1.37 us on average (see `Cp::extended_round`).
pub const WORD_NS: u64 = 1653;
/// Word times per sector: 30 sectors a track.
const SECTOR_TICKS: u32 = 336;
/// Track-to-track seek and per-cylinder increment.
const SEEK_BASE_NS: u64 = 6_000_000;
const SEEK_PER_CYL_NS: u64 = 30_000;
/// Not-ready time after an offset change.
const OFFSET_NS: u64 = 2_400_000;
const FLUSH_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TridentType {
    T80 = 1,
    T300 = 2,
}

impl TridentType {
    /// Cylinders (the last one is the diagnostic cylinder) and heads.
    pub fn geometry(self) -> (usize, usize) {
        match self {
            TridentType::T80 => (815, 5),
            TridentType::T300 => (815, 19),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            TridentType::T80 => "Trident T-80",
            TridentType::T300 => "Trident T-300",
        }
    }
    pub fn from_key(k: &str) -> Option<TridentType> {
        match k.to_ascii_lowercase().as_str() {
            "t80" | "t-80" | "trident80" => Some(TridentType::T80),
            "t300" | "t-300" | "trident300" => Some(TridentType::T300),
            _ => None,
        }
    }
}

/// Whether the image at `path` is a Trident pack.
pub fn is_trident_image(path: &Path) -> bool {
    let mut b = [0u8; 8];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == MAGIC
}

/// The drive type of the Trident pack at `path`, if it is one.
pub fn image_type(path: &Path) -> Option<TridentType> {
    let mut b = [0u8; 9];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut b)).ok()?;
    match (&b[..8] == MAGIC, b[8]) {
        (true, 1) => Some(TridentType::T80),
        (true, 2) => Some(TridentType::T300),
        _ => None,
    }
}

/// A Trident pack, read from and written back to its image file sector by
/// sector.
pub struct TridentPack {
    pub kind: TridentType,
    pub path: PathBuf,
    pub cylinders: usize,
    pub heads: usize,
    file: fs::File,
    read_only: bool,
    /// Sectors changed since the last flush.
    dirty: HashMap<usize, Box<[u16; SECTOR_WORDS]>>,
    write_back: WriteBack,
}

impl TridentPack {
    pub fn open(path: &Path) -> io::Result<TridentPack> {
        let (file, read_only) = match fs::OpenOptions::new().read(true).write(true).open(path) {
            Ok(f) => (f, false),
            Err(_) => (fs::File::open(path)?, true),
        };
        let mut f = file;
        let mut h = [0u8; FILE_HEADER];
        f.read_exact(&mut h)?;
        if &h[..8] != MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a Trident pack"));
        }
        let kind = match h[8] {
            1 => TridentType::T80,
            2 => TridentType::T300,
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "unknown Trident drive type")),
        };
        let (c, hd) = kind.geometry();
        Ok(TridentPack { kind, path: path.to_path_buf(), cylinders: c, heads: hd, file: f, read_only, dirty: HashMap::new(), write_back: WriteBack::every(FLUSH_EVERY) })
    }

    /// Create a pack as it comes formatted from the factory (or from the
    /// diagnostics' formatter): every header written, labels and data zero.
    pub fn create(kind: TridentType, path: &Path) -> io::Result<TridentPack> {
        Self::write_new(kind, path, |cyl, head, s, _| {
            let mut w = [0u16; SECTOR_WORDS];
            w[0] = cyl as u16;
            w[1] = (head << 8 | s) as u16;
            w
        })
    }

    /// A new pack as the Large Capacity Disk Diagnostic's Format Disk
    /// leaves it (8000 Series Rigid Disk Diagnostics 8.0, floppy 130K00541;
    /// observed by formatting a T-80 and reading every sector back):
    ///
    /// * every header is (cylinder, head << 8 | sector);
    /// * the last test pattern, 6DB6, fills every label and data word, except
    ///   label word 5, the page number's low 16 bits, and word 6, its high
    ///   bits << 9 (the Pilot label's filePageLo and filePageHi);
    /// * page 0 is the root page of the physical volume "Rd0" and page 1 its
    ///   empty bad page table, both labelled with the volume's unique ID
    ///   (processor ID and a sequence number) and type 1; page 14 is left
    ///   zero, label and data.
    pub fn diag_formatted(kind: TridentType, host_id: u64, sequence: u32, path: &Path) -> io::Result<TridentPack> {
        let pid = [(host_id >> 32) as u16, (host_id >> 16) as u16, host_id as u16];
        let uid = [pid[0], pid[1], pid[2], (sequence >> 16) as u16, sequence as u16];
        let next = sequence.wrapping_add(0x10000);
        Self::write_new(kind, path, |cyl, head, s, page| {
            let mut w = [PATTERN; SECTOR_WORDS];
            w[0] = cyl as u16;
            w[1] = (head << 8 | s) as u16;
            let (label, data) = w[HEADER_WORDS..].split_at_mut(LABEL_WORDS);
            match page {
                0 | 1 => {
                    label.fill(0);
                    label[..5].copy_from_slice(&uid);
                    label[5] = page as u16;
                    label[7] = 1;
                    data.fill(0);
                    if page == 0 {
                        data[..3].copy_from_slice(&[0xa28a, 0x0006, 0x0003]);
                        data[3..8].copy_from_slice(&uid);
                        // The name "Rd0" over the formatter's pattern buffer.
                        data[44] = 0x5264;
                        data[45] = 0x3000 | (PATTERN & 0xff);
                        data[46..64].fill(PATTERN);
                        data[65..73].copy_from_slice(&[pid[0], pid[1], pid[2], (next >> 16) as u16, next as u16, 0, 0, 0x0080]);
                        data[252] = 1;
                    }
                }
                14 => {
                    label.fill(0);
                    data.fill(0);
                }
                _ => {
                    label[5] = page as u16;
                    label[6] = ((page >> 16) << 9) as u16;
                }
            }
            w
        })
    }

    /// Write a new pack file, each sector from `sector(cyl, head, sector, page)`.
    fn write_new(kind: TridentType, path: &Path, sector: impl Fn(usize, usize, usize, usize) -> [u16; SECTOR_WORDS]) -> io::Result<TridentPack> {
        let (c, h) = kind.geometry();
        let tmp = path.with_extension("tmp-new");
        {
            let mut f = io::BufWriter::with_capacity(1 << 20, fs::File::create(&tmp)?);
            let mut hdr = [0u8; FILE_HEADER];
            hdr[..8].copy_from_slice(MAGIC);
            hdr[8] = kind as u8;
            f.write_all(&hdr)?;
            let mut sec = vec![0u8; SECTOR_WORDS * 2];
            for cyl in 0..c {
                for head in 0..h {
                    for s in 0..SECTORS {
                        let page = (cyl * h + head) * SECTORS + s;
                        for (b, w) in sec.as_chunks_mut::<2>().0.iter_mut().zip(sector(cyl, head, s, page)) {
                            b.copy_from_slice(&w.to_le_bytes());
                        }
                        f.write_all(&sec)?;
                    }
                }
            }
            f.flush()?;
        }
        fs::rename(&tmp, path)?;
        TridentPack::open(path)
    }

    fn index(&self, cyl: usize, head: usize, sector: usize) -> usize {
        (cyl * self.heads + head) * SECTORS + sector
    }

    pub fn read_sector(&mut self, cyl: usize, head: usize, sector: usize) -> [u16; SECTOR_WORDS] {
        let i = self.index(cyl, head, sector);
        if let Some(s) = self.dirty.get(&i) {
            return **s;
        }
        let mut b = vec![0u8; SECTOR_WORDS * 2];
        let ok = self.file.seek(SeekFrom::Start((FILE_HEADER + i * SECTOR_WORDS * 2) as u64)).and_then(|_| self.file.read_exact(&mut b));
        let mut out = [0u16; SECTOR_WORDS];
        if ok.is_ok() {
            for (k, w) in out.iter_mut().enumerate() {
                *w = u16::from_le_bytes([b[2 * k], b[2 * k + 1]]);
            }
        }
        out
    }

    pub fn write_sector(&mut self, cyl: usize, head: usize, sector: usize, data: &[u16; SECTOR_WORDS]) {
        let i = self.index(cyl, head, sector);
        self.dirty.insert(i, Box::new(*data));
    }

    pub fn flush(&mut self) -> io::Result<()> {
        if self.dirty.is_empty() || self.read_only {
            return Ok(());
        }
        let mut keys: Vec<usize> = self.dirty.keys().copied().collect();
        keys.sort_unstable();
        let mut b = vec![0u8; SECTOR_WORDS * 2];
        for i in keys {
            let s = &self.dirty[&i];
            for (k, w) in s.iter().enumerate() {
                b[2 * k..2 * k + 2].copy_from_slice(&w.to_le_bytes());
            }
            self.file.seek(SeekFrom::Start((FILE_HEADER + i * SECTOR_WORDS * 2) as u64))?;
            self.file.write_all(&b)?;
        }
        self.file.flush()?;
        self.dirty.clear();
        Ok(())
    }

    pub fn flush_due(&mut self) {
        if !self.write_back.due(!self.dirty.is_empty()) {
            return;
        }
        let written = self.flush();
        if let Some(e) = self.write_back.done(written) {
            eprintln!("Trident: writing {} failed ({e}); trying again", self.path.display());
        }
    }
}

/// One SMD drive on the controller's daisy chain.
#[derive(Default)]
pub struct TridentDrive {
    pub pack: Option<TridentPack>,
    pub cylinder: usize,
    pub head: usize,
    pub attention: bool,
    pub seek_error: bool,
    pub disk_check: bool,
    /// The heads are offset (head tag bus 080, forward 040).
    pub offset: bool,
    /// A seek or return to zero is under way, finishing at this time.
    seek_until: Option<u64>,
    target: usize,
}

impl TridentDrive {
    pub fn ready(&self) -> bool {
        self.pack.is_some()
    }
    fn heads(&self) -> usize {
        self.pack.as_ref().map(|p| p.heads).unwrap_or(0)
    }
    fn cylinders(&self) -> usize {
        self.pack.as_ref().map(|p| p.cylinders).unwrap_or(0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Read,
    Write,
    Verify,
    Noop,
}

pub const WU_FIRMWARE: u16 = 0x00;
pub const WU_ANY_ATTENTION: u16 = 0x10;
pub const WU_INDEX: u16 = 0x20;
pub const WU_SECTOR: u16 = 0x30;
pub const WU_DATA: u16 = 0x40;
pub const WU_READY: u16 = 0x60;

const CMD_FIRMWARE: u16 = 0x0800;
const TAG_CTL: u16 = 0x2000;
const TAG_HEAD: u16 = 0x4000;
const TAG_CYL: u16 = 0x8000;
const BUS_HEAD_ADVANCE: u16 = 0x01;
const BUS_RTZ: u16 = 0x02;
const BUS_CHECK_RESET: u16 = 0x08;
const BUS_READ: u16 = 0x40;
const BUS_WRITE: u16 = 0x80;

/// KTest error latches (bits read inverted).
pub const KT_VERIFY: u16 = 0x0800;
/// Firmware enable (KCmd 0800) is on.  The boot PROM's phase 0 starts the
/// boot loader, then loops on this bit (rotated into its dispatch nibble)
/// until the loader turns the firmware off (KCmd 0400) at the end of its
/// read; only then does it tell the IOP the boot data is in memory.
pub const KT_FIRMWARE: u16 = 0x1000;
/// KStatus (low true): the selected drive's offset is active.
const KS_OFFSET: u16 = 0x0020;
/// KStatus (low true): the selected drive is busy (a seek in progress).
const KS_BUSY: u16 = 0x0010;

pub struct TridentController {
    pub drives: [TridentDrive; 4],
    kctl: u16,
    kcmd: u16,
    /// Rotational position (all drives turn in step).
    tick: u32,
    /// Word times since power-on, for the trace.
    ticks: u64,
    /// Scheduler time at the last word, for the trace.
    now: u64,
    sector: usize,
    index_latch: bool,
    sector_latch: bool,
    /// Data requests outstanding: the controller's two data registers
    /// (KODataA/B, and the matching input pair) let the CP fall a word
    /// behind between its disk clicks and catch up.
    data_request: u8,
    /// The field transfer under way: sector it belongs to, field number
    /// (0 header, 1 label, 2 data, 3 ECC syndrome), mode and word index.
    xfer: Option<(usize, usize, Mode, usize)>,
    sector_buf: [u16; SECTOR_WORDS],
    sector_buf_for: Option<(usize, usize, usize, usize)>,
    sector_buf_dirty: bool,
    errors: u16,
    /// The word sequencer's function, latched by a KCtl write that names one.
    seq_fn: u16,
    log: bool,
    /// DUNNOCK_TRIDENT_LOG=seconds: start the trace that far into the run.
    log_from: Option<u64>,
}

impl Default for TridentController {
    fn default() -> Self {
        Self::new()
    }
}

fn field_range(field: usize) -> (usize, usize) {
    match field {
        0 => (0, HEADER_WORDS),
        1 => (HEADER_WORDS, LABEL_WORDS),
        2 => (HEADER_WORDS + LABEL_WORDS, DATA_WORDS),
        _ => (0, 0),
    }
}

impl TridentController {
    pub fn new() -> Self {
        TridentController {
            drives: Default::default(),
            kctl: 0,
            kcmd: 0,
            tick: 0,
            ticks: 0,
            now: 0,
            sector: 0,
            index_latch: false,
            sector_latch: false,
            data_request: 0,
            xfer: None,
            sector_buf: [0; SECTOR_WORDS],
            sector_buf_for: None,
            sector_buf_dirty: false,
            errors: 0,
            seq_fn: 0,
            log: std::env::var("DUNNOCK_TRIDENT_LOG").is_ok_and(|v| v.parse::<f64>().map_or(true, |s| s <= 0.0)),
            log_from: std::env::var("DUNNOCK_TRIDENT_LOG").ok().and_then(|v| v.parse::<f64>().ok()).filter(|&s| s > 0.0).map(|s| (s * 1e9 / WORD_NS as f64) as u64),
        }
    }

    pub fn reset(&mut self) {
        self.commit_sector();
        let drives = std::mem::take(&mut self.drives);
        *self = TridentController::new();
        self.drives = drives;
        for d in &mut self.drives {
            d.attention = false;
            d.seek_error = false;
            d.disk_check = false;
            d.seek_until = None;
        }
    }

    pub fn attach(&mut self, unit: usize, pack: TridentPack) {
        self.drives[unit] = TridentDrive { pack: Some(pack), ..Default::default() };
    }

    pub fn flush_due(&mut self) {
        for d in &mut self.drives {
            if let Some(p) = d.pack.as_mut() {
                p.flush_due();
            }
        }
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.commit_sector();
        for d in &mut self.drives {
            if let Some(p) = d.pack.as_mut() {
                p.flush()?;
            }
        }
        Ok(())
    }

    /// The drive selected by KCtl bits 8-11.
    fn selected(&self) -> Option<usize> {
        let s = (self.kctl >> 8) & 0xf;
        (0..4).find(|&u| s & (0x8 >> u) != 0)
    }

    fn wake_code(&self) -> u16 {
        self.kctl & 0x70
    }

    fn update_wake(&self, wake: &mut u8) {
        let on = match self.wake_code() {
            WU_FIRMWARE => self.kcmd & CMD_FIRMWARE != 0,
            WU_ANY_ATTENTION => self.drives.iter().any(|d| d.attention),
            WU_INDEX => self.index_latch,
            WU_SECTOR => self.sector_latch,
            WU_DATA => self.data_request > 0,
            WU_READY => self.selected().map(|u| self.drives[u].ready() && self.drives[u].seek_until.is_none()).unwrap_or(false),
            _ => false,
        };
        if on {
            *wake |= 1 << T_DISK;
        } else {
            *wake &= !(1 << T_DISK);
        }
    }

    fn ctl_tag(&self) -> bool {
        self.kcmd & TAG_CTL != 0
    }
    fn read_gate(&self) -> bool {
        self.ctl_tag() && self.kcmd & BUS_READ != 0
    }
    fn write_gate(&self) -> bool {
        self.ctl_tag() && self.kcmd & BUS_WRITE != 0
    }

    pub fn set_kctl(&mut self, v: u16, wake: &mut u8) {
        let old = self.kctl;
        self.kctl = v;
        if self.log && v != old {
            eprintln!("tri KCtl {v:04x} cmd {:04x} sec {} tick {} cyl {:?} t {:.3}ms", self.kcmd, self.sector, self.tick, self.selected().map(|u| (self.drives[u].cylinder, self.drives[u].head)), self.now as f64 / 1e6);
        }
        // A non-zero low nibble loads the sequencer's function; a write with
        // none keeps it (the boot PROM loads F882, then waits with F840).
        if v & 0x0f != 0 {
            self.seq_fn = v & 0x0f;
        }
        let was_data = old & 0x70 == WU_DATA;
        let is_data = v & 0x70 == WU_DATA;
        if was_data && !is_data {
            self.end_field();
        }
        if !is_data && v & 0x0e != 0 {
            // Loading the sequencer for a new field clears the error latches.
            self.errors = 0;
        }
        if is_data && !was_data {
            self.start_field(self.seq_fn);
        }
        self.update_wake(wake);
    }

    fn start_field(&mut self, v: u16) {
        let Some(u) = self.selected() else { return };
        if !self.drives[u].ready() {
            return;
        }
        // The word sequencer's function (TridentBootDLion.mc, TridentDLion.mc):
        // bits 1-2 the field (1 header, 2 label, 3 data, 0 the ECC syndrome),
        // bit 3 read the field into memory, bit 0 the CP supplies its words
        // (written under the write gate, compared otherwise): 82 header
        // noop, 83 header verify, 84 label noop, 8C label read, 8E data read,
        // C8 the ECC syndrome after a data check.
        let f = v;
        let field = match (f >> 1) & 3 {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => 3,
        };
        let mode = if f & 1 != 0 {
            if self.write_gate() {
                Mode::Write
            } else {
                Mode::Verify
            }
        } else if f & 8 != 0 {
            Mode::Read
        } else {
            Mode::Noop
        };
        let (c, h, s) = (self.drives[u].cylinder, self.drives[u].head, self.sector);
        let key = (u, c, h, s);
        if self.sector_buf_for != Some(key) {
            self.commit_sector();
            self.sector_buf = self.drives[u].pack.as_mut().unwrap().read_sector(c, h, s);
            self.sector_buf_for = Some(key);
        }
        if self.log {
            eprintln!("tri   field {field} {mode:?} drive {u} c/h/s {}/{}/{} fn {v:x} kcmd {:04x}", key.1, key.2, key.3, self.kcmd);
        }
        self.xfer = Some((self.sector, field, mode, 0));
        self.data_request = 0;
    }

    fn end_field(&mut self) {
        if let Some((_, field, mode, n)) = self.xfer.take() {
            if self.log {
                let (b, len) = field_range(field);
                eprintln!("tri   end field {field} {mode:?} words {n} errors {:04x} [{:04x?}]", self.errors, &self.sector_buf[b..b + len.min(12)]);
            }
        }
        self.data_request = 0;
    }

    fn commit_sector(&mut self) {
        if self.sector_buf_dirty {
            if let Some((u, c, h, s)) = self.sector_buf_for {
                if let Some(p) = self.drives[u].pack.as_mut() {
                    p.write_sector(c, h, s, &self.sector_buf);
                }
            }
            self.sector_buf_dirty = false;
        }
    }

    pub fn set_kcmd(&mut self, v: u16, wake: &mut u8, sched: &Scheduler<Ev>) {
        let old = self.kcmd;
        self.kcmd = v;
        if self.log && v != old {
            eprintln!("tri KCmd {v:04x} xfer {:?} dreq {} tick {}", self.xfer, self.data_request, self.tick);
        }
        let rising = v & !old;
        if let Some(u) = self.selected() {
            let bus = v & 0x3ff;
            if rising & TAG_CYL != 0 {
                self.seek(u, bus as usize, sched.now());
            }
            if rising & TAG_HEAD != 0 {
                let now = sched.now();
                let d = &mut self.drives[u];
                d.head = (bus & 0x1f) as usize;
                let offset = bus & 0x80 != 0;
                if !offset {
                    // Resetting the offset is immediate.
                    d.offset = false;
                } else if !d.offset && d.ready() {
                    // An offset command: not ready for 2.4 ms from the
                    // tag's trailing edge, then attention.
                    d.offset = true;
                    d.target = d.cylinder;
                    d.attention = false;
                    d.seek_until = Some(now + OFFSET_NS);
                }
            }
            if rising & TAG_CTL != 0 {
                let d = &mut self.drives[u];
                if bus & 0x10 != 0 {
                    d.head = 0; // reset head register
                }
                if bus & BUS_CHECK_RESET != 0 {
                    d.disk_check = false;
                    d.seek_error = false;
                }
                if bus & BUS_RTZ != 0 {
                    d.head = 0;
                    self.seek(u, 0, sched.now());
                } else if bus & BUS_READ != 0 {
                    self.drives[u].attention = false;
                }
                if bus & BUS_HEAD_ADVANCE != 0 {
                    let d = &mut self.drives[u];
                    d.head += 1;
                }
            }
        }
        self.update_wake(wake);
    }

    fn seek(&mut self, u: usize, cyl: usize, now: u64) {
        let d = &mut self.drives[u];
        if !d.ready() {
            return;
        }
        if cyl >= d.cylinders() {
            d.seek_error = true;
            d.attention = true;
            return;
        }
        let dist = d.cylinder.abs_diff(cyl) as u64;
        d.target = cyl;
        d.attention = false;
        if dist == 0 {
            // A no-motion seek: attention at once, the drive stays ready.
            d.attention = true;
            return;
        }
        d.seek_until = Some(now + SEEK_BASE_NS + dist * SEEK_PER_CYL_NS);
    }

    pub fn set_kodata(&mut self, v: u16, wake: &mut u8) {
        if let Some((s, field, mode, n)) = self.xfer.as_mut() {
            let (b, len) = field_range(*field);
            if *n < len {
                match mode {
                    Mode::Write => {
                        self.sector_buf[b + *n] = v;
                        self.sector_buf_dirty = true;
                    }
                    Mode::Verify
                        if self.sector_buf[b + *n] != v => {
                            if self.log {
                                eprintln!("tri   verify mismatch sector {s} field {field} word {n}: disk {:04x} memory {v:04x}", self.sector_buf[b + *n]);
                            }
                            self.errors |= KT_VERIFY;
                        }
                    _ => {}
                }
            }
            *n += 1;
        }
        self.update_wake(wake);
    }

    pub fn read_kidata(&mut self, _wake: &mut u8) -> u16 {
        if let Some((_, field, _, n)) = self.xfer.as_mut() {
            let (b, len) = field_range(*field);
            let v = if *n < len { self.sector_buf[b + *n] } else { 0 };
            *n += 1;
            return v;
        }
        0
    }

    pub fn kstrobe(&mut self, wake: &mut u8) {
        self.data_request = self.data_request.saturating_sub(1);
        self.update_wake(wake);
    }

    pub fn clr_kflags(&mut self, wake: &mut u8) {
        self.index_latch = false;
        self.sector_latch = false;
        self.update_wake(wake);
    }

    pub fn read_kstatus(&self) -> u16 {
        let mut v: u16 = 0xffff;
        // Attention lines for all drives, drive 0 in bit 11.
        for (u, d) in self.drives.iter().enumerate() {
            if d.attention {
                v &= !(0x0800 >> u);
                v &= !0x0080; // any attention
            }
        }
        match self.selected() {
            Some(u) => {
                let d = &self.drives[u];
                if d.disk_check {
                    v &= !0x0001;
                }
                if d.seek_error {
                    v &= !0x0002;
                }
                if !d.ready() || d.seek_until.is_some() {
                    v &= !0x0008;
                }
                if d.seek_until.is_some() {
                    v &= !KS_BUSY;
                }
                if d.offset {
                    v &= !KS_OFFSET;
                }
                if d.head >= d.heads() {
                    v &= !0x0040;
                }
                if d.ready() {
                    // The selected unit answers (the diagnostics' "found").
                    v &= !0x8000;
                }
                if d.cylinder == 0 {
                    // (unused by the microcode; on cylinder 0)
                }
            }
            None => v &= !0x0008,
        }
        if self.log {
            eprintln!("tri KStatus -> {v:04x}");
        }
        v
    }

    pub fn read_ktest(&self) -> u16 {
        let mut v = !self.errors;
        if self.kcmd & 0x0800 != 0 {
            v &= !KT_FIRMWARE;
        }
        if self.log {
            eprintln!("tri KTest -> {v:04x}");
        }
        v
    }

    /// One word time has passed.
    pub fn word_tick(&mut self, now: u64, wake: &mut u8) {
        self.now = now;
        for d in &mut self.drives {
            if let Some(t) = d.seek_until {
                if now >= t {
                    d.seek_until = None;
                    d.cylinder = d.target;
                    d.attention = true;
                }
            }
        }
        self.tick += 1;
        self.ticks += 1;
        if self.log_from == Some(self.ticks) {
            self.log = true;
        }
        if self.tick >= SECTOR_TICKS {
            self.tick = 0;
            self.sector = (self.sector + 1) % SECTORS;
            if self.sector == 0 {
                self.index_latch = true;
            }
            self.sector_latch = true;
            self.commit_sector();
        }
        // The ECC syndrome transfer runs without a gate: the sequencer
        // requests its two words (and a third to end the loop) by itself.
        if let Some((_, field, _, _)) = self.xfer {
            if field == 3 || self.read_gate() || self.write_gate() {
                self.data_request = (self.data_request + 1).min(2);
            }
        }
        self.update_wake(wake);
    }
}

#[cfg(test)]
mod tests {
    /// Field contents match the T-80 the real formatter produced (host ID
    /// 0000AA012345, sequence 8A0B6EE8).
    #[test]
    fn matches_the_formatter() {
        let path = std::env::temp_dir().join(format!("dunnock-trident-fmt-{}.dsk", std::process::id()));
        let mut p = TridentPack::diag_formatted(TridentType::T80, 0x0000_aa01_2345, 0x8a0b_6ee8, &path).unwrap();
        let root = p.read_sector(0, 0, 0);
        assert_eq!(&root[..12], &[0, 0, 0x0000, 0xaa01, 0x2345, 0x8a0b, 0x6ee8, 0, 0, 1, 0, 0]);
        assert_eq!(&root[12..20], &[0xa28a, 0x0006, 0x0003, 0x0000, 0xaa01, 0x2345, 0x8a0b, 0x6ee8]);
        assert_eq!(&root[12 + 44..12 + 47], &[0x5264, 0x30b6, 0x6db6]);
        assert_eq!(&root[12 + 65..12 + 73], &[0x0000, 0xaa01, 0x2345, 0x8a0c, 0x6ee8, 0, 0, 0x0080]);
        assert_eq!(root[12 + 252], 1);
        let bpt = p.read_sector(0, 0, 1);
        assert_eq!(&bpt[..12], &[0, 1, 0x0000, 0xaa01, 0x2345, 0x8a0b, 0x6ee8, 1, 0, 1, 0, 0]);
        assert!(bpt[12..].iter().all(|&w| w == 0));
        assert!(p.read_sector(0, 0, 14)[2..].iter().all(|&w| w == 0));
        let last = p.read_sector(814, 4, 29);
        assert_eq!(&last[..9], &[814, 0x041d, 0x6db6, 0x6db6, 0x6db6, 0x6db6, 0x6db6, 0xdd89, 0x0200]);
        assert!(last[9..].iter().all(|&w| w == 0x6db6));
        drop(p);
        let _ = std::fs::remove_file(&path);
    }

    use super::*;

    #[test]
    fn pack_round_trip() {
        let p = std::env::temp_dir().join(format!("dunnock-trident-{}.dsk", std::process::id()));
        let _ = fs::remove_file(&p);
        let mut pack = TridentPack::create(TridentType::T80, &p).unwrap();
        let s = pack.read_sector(812, 4, 29);
        assert_eq!(&s[..2], &[812, 4 << 8 | 29]);
        let mut t = s;
        t[100] = 0x1234;
        pack.write_sector(812, 4, 29, &t);
        pack.flush().unwrap();
        let mut q = TridentPack::open(&p).unwrap();
        assert_eq!(q.read_sector(812, 4, 29)[100], 0x1234);
        assert!(is_trident_image(&p));
        let _ = fs::remove_file(&p);
    }
}
