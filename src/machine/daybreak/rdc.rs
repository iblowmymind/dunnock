//! The 6085 rigid disk controller (8X305 sequencer + AM2942 DMA, I/O ports
//! 0x0200-0x0216) and its drive.
//!
//! The controller is modelled at the level of its register effects: the IOP
//! firmware DMAs a 34-word Disk Operation Block (DOB) in (Fetch), asks for it
//! to be executed, then stores it back; data pages move one 512-byte sector per
//! StartDMA, each followed by a DMA interrupt, with a single controller
//! interrupt when the run finishes.  Sector labels (10 words) are kept with the
//! data.
//!
//! The drive's geometry is one of the types the System Configuration Utility
//! offers (Micropolis 1325 by default).
//!
//! Pack file format: the raw sector image, followed by a Dunnock trailer
//! holding the geometry, the labels and the formatted-sector bitmap.  Bare
//! raw images (geometry from their size) and Doovke-style packs (raw image
//! plus `.labels` / `.formatted` side files) are read too; the latter are
//! written back in their own format.
//!
//! Writes go through to the pack file as they happen (each sector's data,
//! label and formatted bit at their place in the file), so a crash loses
//! nothing; a pack in an older layout is first rewritten once in the
//! current one.

use super::memory::IopMemory;
use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const SECTOR_BYTES: usize = 512;
pub const LABEL_WORDS: usize = 10;
/// Version 1 packs: Micropolis 1325 geometry only.
const TRAILER_V1: &[u8; 16] = b"DUNNOCK-RD1325-1";
/// Version 2 packs: the magic, then cylinders (u16 BE), heads, sectors.
const TRAILER_V2: &[u8; 16] = b"DUNNOCK-RD6085-2";
/// Version 3 packs: as version 2, then the drive type code (u16 BE,
/// FFFF = unknown), which tells apart drive types of the same geometry.
const TRAILER_V3: &[u8; 16] = b"DUNNOCK-RD6085-3";

/// A drive's geometry (512-byte sectors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub cylinders: usize,
    pub heads: usize,
    pub sectors: usize,
}

impl Geometry {
    /// The Micropolis 1325 as configured in the 6085 (960 of its cylinders).
    pub const M1325: Geometry = Geometry { cylinders: 960, heads: 8, sectors: 16 };

    pub fn total_sectors(&self) -> usize {
        self.cylinders * self.heads * self.sectors
    }
    pub fn data_bytes(&self) -> usize {
        self.total_sectors() * SECTOR_BYTES
    }
    #[inline]
    pub fn page(&self, c: usize, h: usize, s: usize) -> usize {
        s + self.sectors * (h + self.heads * c)
    }
    /// The sector after (c, h, s).
    #[inline]
    pub fn next(&self, (c, h, s): (usize, usize, usize)) -> (usize, usize, usize) {
        if s + 1 < self.sectors {
            (c, h, s + 1)
        } else if h + 1 < self.heads {
            (c, h + 1, 0)
        } else {
            (c + 1, 0, 0)
        }
    }
    #[inline]
    pub fn chs(&self, page: usize) -> (usize, usize, usize) {
        let t = page / self.sectors;
        (t / self.heads, t % self.heads, page % self.sectors)
    }
}

/// The drive: sector data, labels and which sectors have been formatted.
pub struct RigidDrive {
    pub geom: Geometry,
    /// The System Configuration drive type code the pack was made for.
    pub code: Option<u16>,
    data: Vec<u8>,
    labels: Vec<u16>,
    formatted: Vec<bool>,
    pub path: Option<PathBuf>,
    sidecars: bool,
    pub dirty: bool,
    /// The file already has the current layout, so sectors can be written in place.
    in_place: bool,
    writer: Option<Writer>,
    /// Writing through failed once; fall back to saving at exit.
    write_through_failed: bool,
}

/// Open handles for writing sectors in place.
struct Writer {
    main: fs::File,
    labels: Option<fs::File>,
    bits: Option<fs::File>,
    labels_off: u64,
    bits_off: u64,
}

fn put(f: &mut fs::File, off: u64, b: &[u8]) -> io::Result<()> {
    f.seek(SeekFrom::Start(off))?;
    f.write_all(b)
}

impl Default for RigidDrive {
    fn default() -> Self {
        Self::new(Geometry::M1325)
    }
}

impl RigidDrive {
    pub fn new(geom: Geometry) -> RigidDrive {
        let n = geom.total_sectors();
        RigidDrive {
            geom,
            code: None,
            data: vec![0; n * SECTOR_BYTES],
            labels: vec![0; n * LABEL_WORDS],
            formatted: vec![false; n],
            path: None,
            sidecars: false,
            dirty: false,
            in_place: false,
            writer: None,
            write_through_failed: false,
        }
    }

    /// A new drive as it comes from the factory: low-level formatted (every
    /// sector has its header, zero data and an empty label), which is what
    /// the diagnostics' formatter leaves too.  (A never-formatted pack would
    /// make every read fail.)
    pub fn factory_formatted(geom: Geometry, code: Option<u16>, path: &Path) -> RigidDrive {
        let mut d = RigidDrive::new(geom);
        d.code = code;
        d.formatted.iter_mut().for_each(|f| *f = true);
        d.path = Some(path.to_path_buf());
        d.dirty = true;
        d
    }

    /// Load a pack.  A missing file becomes a new, formatted drive of
    /// geometry `new_geom`.
    pub fn load(path: &Path, new_geom: Geometry, new_code: Option<u16>) -> io::Result<RigidDrive> {
        if !path.exists() {
            return Ok(Self::factory_formatted(new_geom, new_code, path));
        }
        Self::load_existing(path)
    }

    fn load_existing(path: &Path) -> io::Result<RigidDrive> {
        let d = fs::read(path)?;
        // Find the geometry: from a Dunnock trailer, or from the raw size.
        let mut geom = None;
        let mut trailer_at = None;
        let mut pack_code = None;
        for g in std::iter::once(Geometry::M1325).chain(super::sysconfig::DRIVE_TYPES.iter().map(|t| Geometry {
            cylinders: t.cylinders as usize,
            heads: t.heads as usize,
            sectors: t.sectors as usize,
        })) {
            let n = g.data_bytes();
            if d.len() >= n + 16 && (&d[n..n + 16] == TRAILER_V1 && g == Geometry::M1325) {
                geom = Some(g);
                trailer_at = Some(n + 16);
                break;
            }
        }
        if geom.is_none() {
            // Version 2: the trailer records the geometry; search for the
            // magic at each plausible data size.
            let mut n = 0;
            while n + 22 <= d.len() {
                let v3 = &d[n..n + 16] == TRAILER_V3;
                if v3 || &d[n..n + 16] == TRAILER_V2 {
                    let g = Geometry {
                        cylinders: u16::from_be_bytes([d[n + 16], d[n + 17]]) as usize,
                        heads: d[n + 18] as usize,
                        sectors: d[n + 19] as usize,
                    };
                    if g.data_bytes() == n {
                        geom = Some(g);
                        if v3 {
                            let c = u16::from_be_bytes([d[n + 20], d[n + 21]]);
                            pack_code = (c != 0xffff).then_some(c);
                            trailer_at = Some(n + 22);
                        } else {
                            trailer_at = Some(n + 20);
                        }
                        break;
                    }
                }
                n += SECTOR_BYTES;
            }
        }
        let geom = geom.unwrap_or_else(|| {
            super::sysconfig::DRIVE_TYPES
                .iter()
                .map(|t| Geometry { cylinders: t.cylinders as usize, heads: t.heads as usize, sectors: t.sectors as usize })
                .find(|g| g.data_bytes() == d.len())
                .unwrap_or(Geometry::M1325)
        });
        let mut drive = RigidDrive::new(geom);
        drive.code = pack_code;
        drive.path = Some(path.to_path_buf());
        let total = geom.total_sectors();
        let nbytes = geom.data_bytes();
        let n = d.len().min(nbytes);
        drive.data[..n].copy_from_slice(&d[..n]);
        let trailer_len = total * LABEL_WORDS * 2 + total.div_ceil(8);
        match trailer_at {
            Some(mut p) if d.len() >= p + trailer_len => {
                drive.in_place = &d[nbytes..nbytes + 16] == TRAILER_V3;
                for i in 0..total * LABEL_WORDS {
                    drive.labels[i] = u16::from_be_bytes([d[p], d[p + 1]]);
                    p += 2;
                }
                for s in 0..total {
                    drive.formatted[s] = d[p + (s >> 3)] & (1 << (s & 7)) != 0;
                }
            }
            _ => {
                // Doovke layout (or a bare raw image).
                for s in 0..total {
                    drive.formatted[s] = drive.data[s * SECTOR_BYTES..(s + 1) * SECTOR_BYTES].iter().any(|&b| b != 0);
                }
                if let Ok(bits) = fs::read(side(path, "formatted")) {
                    drive.sidecars = true;
                    for s in 0..total.min(bits.len() * 8) {
                        if bits[s >> 3] & (1 << (s & 7)) != 0 {
                            drive.formatted[s] = true;
                        }
                    }
                }
                if let Ok(raw) = fs::read(side(path, "labels")) {
                    drive.sidecars = true;
                    for i in 0..(raw.len() / 2).min(drive.labels.len()) {
                        drive.labels[i] = u16::from_be_bytes([raw[2 * i], raw[2 * i + 1]]);
                    }
                }
            }
        }
        Ok(drive)
    }

    pub fn save(&mut self) -> io::Result<()> {
        let Some(path) = self.path.clone() else { return Ok(()) };
        if !self.dirty {
            return Ok(());
        }
        let total = self.geom.total_sectors();
        let mut out = Vec::with_capacity(self.data.len() + total * (LABEL_WORDS * 2 + 1) + 32);
        out.extend_from_slice(&self.data);
        let mut bits = vec![0u8; total.div_ceil(8)];
        for s in 0..total {
            if self.formatted[s] {
                bits[s >> 3] |= 1 << (s & 7);
            }
        }
        let mut labels = Vec::with_capacity(self.labels.len() * 2);
        for l in &self.labels {
            labels.extend_from_slice(&l.to_be_bytes());
        }
        if self.sidecars {
            fs::write(side(&path, "formatted"), &bits)?;
            fs::write(side(&path, "labels"), &labels)?;
        } else {
            out.extend_from_slice(TRAILER_V3);
            out.extend_from_slice(&(self.geom.cylinders as u16).to_be_bytes());
            out.push(self.geom.heads as u8);
            out.push(self.geom.sectors as u8);
            out.extend_from_slice(&self.code.unwrap_or(0xffff).to_be_bytes());
            out.extend_from_slice(&labels);
            out.extend_from_slice(&bits);
        }
        self.writer = None;
        crate::host::media::write_atomic(&path, &out)?;
        self.dirty = false;
        self.in_place = true;
        // The file can be written again: sectors go straight to it once more.
        self.write_through_failed = false;
        Ok(())
    }

    /// Open the pack for in-place writes, rewriting it in the current layout
    /// first if needed.  False if there is no file or it cannot be written.
    fn writer(&mut self) -> Option<&mut Writer> {
        if self.write_through_failed || self.path.is_none() {
            return None;
        }
        if self.writer.is_none() {
            let r = (|| -> io::Result<Writer> {
                if !self.in_place {
                    self.dirty = true;
                    self.save()?;
                }
                let path = self.path.clone().unwrap();
                let open = |p: &Path| fs::OpenOptions::new().write(true).open(p);
                let total = self.geom.total_sectors() as u64;
                Ok(if self.sidecars {
                    Writer {
                        main: open(&path)?,
                        labels: Some(open(&side(&path, "labels"))?),
                        bits: Some(open(&side(&path, "formatted"))?),
                        labels_off: 0,
                        bits_off: 0,
                    }
                } else {
                    let labels_off = self.geom.data_bytes() as u64 + 16 + 6;
                    Writer {
                        main: open(&path)?,
                        labels: None,
                        bits: None,
                        labels_off,
                        bits_off: labels_off + total * LABEL_WORDS as u64 * 2,
                    }
                })
            })();
            match r {
                Ok(w) => self.writer = Some(w),
                Err(e) => {
                    eprintln!("rigid disk: cannot write through to the pack ({e}); it will be saved whole at the next save");
                    self.write_through_failed = true;
                    return None;
                }
            }
        }
        self.writer.as_mut()
    }

    /// Write sector `p` (data, label, formatted bit) to the pack file.
    fn persist(&mut self, p: usize) {
        let data = self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES].to_vec();
        let mut label = Vec::with_capacity(LABEL_WORDS * 2);
        for w in &self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS] {
            label.extend_from_slice(&w.to_be_bytes());
        }
        let base = p & !7;
        let mut bits = 0u8;
        for s in base..(base + 8).min(self.formatted.len()) {
            if self.formatted[s] {
                bits |= 1 << (s - base);
            }
        }
        let Some(w) = self.writer() else {
            self.dirty = true;
            return;
        };
        let r = (|| -> io::Result<()> {
            put(&mut w.main, (p * SECTOR_BYTES) as u64, &data)?;
            let lo = w.labels_off + (p * LABEL_WORDS * 2) as u64;
            put(w.labels.as_mut().unwrap_or(&mut w.main), lo, &label)?;
            let bo = w.bits_off + (p >> 3) as u64;
            match w.bits.as_mut() {
                Some(f) => put(f, bo, &[bits]),
                None => put(&mut w.main, bo, &[bits]),
            }
        })();
        match r {
            Ok(()) => {}
            Err(e) => {
                eprintln!("rigid disk: write-through failed ({e}); the pack will be saved whole at the next save");
                self.writer = None;
                self.write_through_failed = true;
                self.dirty = true;
            }
        }
    }

    #[inline]
    pub fn page(&self, c: usize, h: usize, s: usize) -> usize {
        self.geom.page(c, h, s)
    }
    /// Whether (c, h, s) exists on the drive.
    #[inline]
    pub fn exists(&self, c: usize, h: usize, s: usize) -> bool {
        c < self.geom.cylinders && h < self.geom.heads && s < self.geom.sectors
    }
    pub fn is_formatted(&self, p: usize) -> bool {
        p < self.formatted.len() && self.formatted[p]
    }
    pub fn read_data(&self, p: usize, buf: &mut [u8; SECTOR_BYTES]) {
        buf.copy_from_slice(&self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES]);
    }
    pub fn label(&self, p: usize) -> &[u16] {
        &self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS]
    }
    pub fn write(&mut self, p: usize, data: &[u8; SECTOR_BYTES], label: Option<&[u16]>) {
        if p >= self.formatted.len() {
            return;
        }
        self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES].copy_from_slice(data);
        if let Some(l) = label {
            self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS].copy_from_slice(&l[..LABEL_WORDS]);
        }
        self.formatted[p] = true;
        self.persist(p);
    }
    pub fn format(&mut self, p: usize, label: &[u16]) {
        if p >= self.formatted.len() {
            return;
        }
        // The controller fills the data field with a byte count; the
        // diagnostics' new-disk check reads it back (as words 0100, 0302...).
        for (i, b) in self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES].iter_mut().enumerate() {
            *b = (i ^ 1) as u8;
        }
        self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS].copy_from_slice(&label[..LABEL_WORDS]);
        self.formatted[p] = true;
        self.persist(p);
    }
}

fn side(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

const ERR_NONE: u16 = 0x00;
const ERR_LABEL_VERIFY: u16 = 0x23;
const ERR_DATA_VERIFY: u16 = 0x33;

const ERR_NOT_FOUND: u16 = 0x81;
const ERR_LABEL_AM: u16 = 0x21;
const ERR_DATA_AM: u16 = 0x31;
const W_HEADER_ERR: usize = 10;
const W_LABEL_ERR: usize = 11;
const W_DATA_ERR: usize = 12;
const W_LAST_ERR: usize = 13;
const W_CUR_CYL: usize = 14;
const W_SECTOR_VALID: usize = 18;
const W_STATUS: usize = 20;
const OP_READ_TRACK: u16 = 16;
const W_LABEL: usize = 23;
/// Clocks between accepting a command or DMA and asserting its interrupt (~50 us).
const IRQ_DELAY: i32 = 400;
/// The FIFO between the DMA and the 8X305: 512 words of 17 bits.
const FIFO_WORDS: usize = 512;
/// IOP clocks per millisecond (8 MHz).
const CLOCKS_PER_MS: i32 = 8000;

#[inline]
fn bswap(v: u16) -> u16 {
    v.swap_bytes()
}

pub struct Rdc {
    pub drive: RigidDrive,
    dma_addr: u32,
    dma_count: u16,
    dma_dir: u16,
    /// Am2942 control register, address counter and word counter (the
    /// counters cover address bits 8-1; the upper bits are in latches).
    cr: u8,
    ac: u8,
    wc: u8,
    /// The FIFO's contents as the DMA sees them: words with their 17th
    /// bit.  A memory-to-FIFO transfer fills it and the controller's
    /// commands empty it, so it holds something for a FIFO-to-memory
    /// transfer only when the controller has taken nothing (the boot
    /// diagnostics' FIFO test).
    fifo: std::collections::VecDeque<(u16, bool)>,
    /// FIFOIn17 preset (0212h): accompanies the words written to the FIFO.
    in17: bool,
    /// FIFOOut17: the 17th bit of the word last read from the FIFO.
    out17: bool,
    status: u8,
    pub ctlr_int: bool,
    pub dma_int: bool,
    ctlr_delay: i32,
    dma_delay: i32,
    dob: [u16; 34],
    buf: [u8; SECTOR_BYTES],
    data_dma_armed: bool,
    /// The last read_sector put a sector's data in `buf` (it may still have
    /// failed, on the label verify).
    data_read: bool,
    /// DMA status bit 0: a transfer hit nonexistent memory (cleared by a
    /// DMA reset, reset-control b9).
    dma_error: bool,
    data_dma_addr: u32,
    /// The 512-word FIFO between the DMA and the 8X305, as seen by a
    /// memory-to-disk transfer: up to two sectors.
    wfifo: std::collections::VecDeque<[u8; SECTOR_BYTES]>,
    /// A memory-to-disk DMA waiting for room in the FIFO.
    wpending: Option<u32>,
    xfer_active: bool,
    xfer_op: u16,
    /// The 6085-2's controller firmware (version 1): it has the Read Track
    /// operation, which Pilot 15's track buffering uses.
    pub track_read: bool,
    track_label: [u16; LABEL_WORDS],
    xfer_cyl: usize,
    xfer_head: usize,
    xfer_sector: usize,
    xfer_remaining: i32,
    xfer_error: bool,
    xfer_last: (usize, usize, usize),
    xfer_l5: u16,
    xfer_l6: u16,
    xfer_index: u32,
    pub ops: u64,
    /// Take as long as a real drive: seeks, rotational latency and 3600 rpm
    /// sector times (false: every operation completes at once).
    pub timed: bool,
    /// The cylinder the heads are on.
    head_cyl: usize,
    /// Seek and latency of the command being executed, charged to its first
    /// completion.
    access_clocks: i32,
    pub log: bool,
}

impl Default for Rdc {
    fn default() -> Self {
        Self::new()
    }
}

impl Rdc {
    /// A controller whose drive takes real time (`timed`) or none.
    pub fn with_timing(timed: bool) -> Rdc {
        Rdc { timed, ..Rdc::new() }
    }

    /// Reset-control b8 (RDC') going low: the controller restarts; the
    /// drive and the counters are kept.
    pub fn reset(&mut self) {
        let drive = std::mem::take(&mut self.drive);
        let (ops, log, track_read) = (self.ops, self.log, self.track_read);
        let dma = (self.cr, self.ac, self.wc, self.dma_addr, self.dma_count, self.dma_dir);
        let fifo = (std::mem::take(&mut self.fifo), self.in17, self.out17);
        *self = Rdc::new();
        (self.cr, self.ac, self.wc, self.dma_addr, self.dma_count, self.dma_dir) = dma;
        (self.fifo, self.in17, self.out17) = fifo;
        self.drive = drive;
        self.ops = ops;
        self.log = log;
        self.track_read = track_read;
    }

    /// Reset-control b9 (DMA-FIFO') going low: the FIFO and any DMA waiting
    /// on it are cleared.
    pub fn reset_fifo(&mut self) {
        self.dma_error = false;
        self.wfifo.clear();
        self.wpending = None;
        self.data_dma_armed = false;
        // The Am2942 comes out of reset in mode 3 (control register 011).
        self.cr = 0x06;
        self.fifo.clear();
        self.in17 = false;
        self.out17 = true;
        self.dma_dir = 0;
        self.dma_delay = -1;
        self.dma_int = false;
    }

    pub fn new() -> Rdc {
        Rdc {
            drive: RigidDrive::default(),
            dma_addr: 0,
            dma_count: 0,
            dma_dir: 0,
            cr: 0,
            ac: 0,
            wc: 0,
            fifo: std::collections::VecDeque::new(),
            in17: false,
            out17: true,
            status: 0,
            ctlr_int: false,
            dma_int: false,
            ctlr_delay: -1,
            dma_delay: -1,
            dob: [0; 34],
            buf: [0; SECTOR_BYTES],
            data_dma_armed: false,
            data_read: false,
            dma_error: false,
            data_dma_addr: 0,
            wfifo: std::collections::VecDeque::new(),
            wpending: None,
            xfer_active: false,
            xfer_op: 0,
            track_read: false,
            track_label: [0; LABEL_WORDS],
            xfer_cyl: 0,
            xfer_head: 0,
            xfer_sector: 0,
            xfer_remaining: 0,
            xfer_error: false,
            xfer_last: (0, 0, 0),
            xfer_l5: 0,
            xfer_l6: 0,
            xfer_index: 0,
            ops: 0,
            log: std::env::var("DUNNOCK_RDC_LOG").is_ok(),
            timed: false,
            head_cyl: 0,
            access_clocks: 0,
        }
    }

    pub fn handles(port: u16) -> bool {
        (0x0200..=0x021f).contains(&port)
    }

    pub fn tick(&mut self, clocks: u32) {
        if self.ctlr_delay >= 0 {
            self.ctlr_delay -= clocks as i32;
            if self.ctlr_delay <= 0 {
                self.ctlr_delay = -1;
                self.ctlr_int = true;
            }
        }
        if self.dma_delay >= 0 {
            self.dma_delay -= clocks as i32;
            if self.dma_delay <= 0 {
                self.dma_delay = -1;
                self.dma_int = true;
            }
        }
    }

    fn word_count(&self) -> usize {
        let neg = ((self.dma_count >> 1) & 0xff) as usize;
        if neg == 0 {
            256
        } else {
            0x100 - neg
        }
    }

    pub fn read(&mut self, port: u16) -> u8 {
        self.read16(port) as u8
    }

    pub fn read16(&mut self, port: u16) -> u16 {
        match port {
            0x0214 => {
                self.ctlr_int = false;
                self.status as u16
            }
            // DMA status (IOP-TR 5.3.3.5, Fig 5.35): b0 error, b1 RunSM and
            // b2 EndOfXfer' are set while a started DMA has not completed
            // (the boot ROM reads them after each page: a page DMA still
            // pending when the controller has finished the run means the
            // boot file ended), b3 FIFOOutOfBound' (low when the FIFO is
            // empty and to be read, or full and to be written), b4
            // FIFOEmpty', b5 FIFOFull', b6 FIFOOut17, b7 the direction bit.
            0x0210 => {
                self.dma_int = false;
                let running = self.data_dma_armed || self.wpending.is_some();
                let (empty, full) = (self.fifo.is_empty(), self.fifo.len() >= FIFO_WORDS);
                let to_fifo = self.dma_dir == 1;
                let out_of_bound = if to_fifo { full } else { empty };
                (if running { 0x06 } else { 0 })
                    | (self.dma_error as u16)
                    | (!out_of_bound as u16) << 3
                    | (!empty as u16) << 4
                    | (!full as u16) << 5
                    | (self.out17 as u16) << 6
                    | (to_fifo as u16) << 7
            }
            // The Am2942's registers are on data bits 8-1.
            0x0202 => (self.cr & 0x0e) as u16,
            0x0204 => (self.wc as u16) << 1,
            0x0206 => (self.ac as u16) << 1,
            _ => 0,
        }
    }

    pub fn write(&mut self, port: u16, v: u16, mem: &mut IopMemory) {
        match port {
            0x0200 => self.cr = v as u8,
            0x0214 => self.command(v as u8, mem),
            // Writing the upper address bits also loads both counters from
            // their registers.
            0x0208 => {
                self.dma_addr = (self.dma_addr & 0x1fe) | (((v & 0xfffe) as u32) << 8);
                self.ac = (self.dma_addr >> 1) as u8;
                self.wc = (self.dma_count >> 1) as u8;
            }
            0x020a => {
                self.dma_addr = (self.dma_addr & !0x1fe) | (v & 0x1fe) as u32;
                self.ac = (v >> 1) as u8;
            }
            0x020c => {
                self.dma_count = v;
                self.wc = (v >> 1) as u8;
            }
            0x0212 => self.in17 = true,
            0x0210 => self.dma_dir = v & 1,
            0x0216 => self.start_dma(mem),
            _ => {}
        }
    }

    /// The DOB's status word for a drive that is ready on `cyl`: controller
    /// status in the first byte, drive status in the second (DskHdFce.def;
    /// the values are the ones the boot diagnostics accept, MoonDisk.asm).
    fn status_word(op: u16, cyl: usize) -> u16 {
        // Not SP-MA-max-count; a verify moves no data, so finds the FIFO empty.
        let ctlr = if op == 7 { 0x28 } else { 0x08 };
        // Not write fault, not stored index mark, and not track 000.
        let drive = 0x0a | if cyl != 0 { 0x04 } else { 0 };
        ctlr << 8 | drive
    }

    fn rd_word(mem: &IopMemory, a: u32) -> u16 {
        ((mem.dma_read8(a) as u16) << 8) | mem.dma_read8(a + 1) as u16
    }
    fn wr_word(mem: &mut IopMemory, a: u32, v: u16) {
        mem.dma_write8(a, (v >> 8) as u8);
        mem.dma_write8(a + 1, v as u8);
    }

    fn command(&mut self, cmd: u8, mem: &mut IopMemory) {
        if self.log {
            eprintln!("RDC cmd {cmd:02x} (stream {})", self.xfer_active);
        }
        let cc = cmd & 3;
        if cc != 0 {
            self.fifo.clear();
        }
        if cc == 1 || cc == 2 {
            self.xfer_active = false;
        }
        match cc {
            0 => self.status = 0,
            1 => {
                self.status = 0x41;
                self.ctlr_delay = IRQ_DELAY;
                self.wfifo.clear();
                self.wpending = None;
            }
            2 => {
                self.execute_dob();
                self.pump_writes(mem);
                // A disk-to-memory DMA armed before Execute completes only
                // now, when the first sector has come off the disk (and not
                // at all if no sector was read).
                if self.data_dma_armed {
                    self.data_dma_armed = false;
                    if self.data_read {
                        for i in 0..SECTOR_BYTES {
                            mem.dma_write8(self.data_dma_addr + i as u32, self.buf[i]);
                        }
                        self.dma_delay = self.disk_delay(1);
                    }
                }
                if !self.xfer_active {
                    self.ctlr_delay = self.disk_delay(1);
                }
            }
            _ => {
                self.status = 0x43;
                self.ctlr_delay = IRQ_DELAY;
            }
        }
    }

    fn start_dma(&mut self, mem: &mut IopMemory) {
        let n = self.word_count();
        self.ac = self.ac.wrapping_add(n as u8);
        self.wc = 0;
        if self.log {
            eprintln!("RDC dma {n} words dir {} (stream {}) addr {:06x}", self.dma_dir, self.xfer_active, self.dma_addr);
        }
        let a = self.dma_addr;
        // The Am2942 counts address bits 8-1 only: a transfer wraps within
        // its 256-word block.
        let word_at = |i: usize| (a & !0x1fe) | ((a as usize + 2 * i) & 0x1fe) as u32;
        if self.dma_dir == 1 {
            for i in 0..n {
                if self.fifo.len() >= FIFO_WORDS {
                    break;
                }
                self.fifo.push_back((Self::rd_word(mem, word_at(i)), self.in17));
            }
        } else if !self.xfer_active && !self.fifo.is_empty() {
            // Nothing took what the IOP put in the FIFO: it comes back.
            for i in 0..n {
                let Some((w, b17)) = self.fifo.pop_front() else { break };
                Self::wr_word(mem, word_at(i), w);
                self.out17 = b17;
            }
            self.wfifo.clear();
            self.wpending = None;
            self.dma_delay = IRQ_DELAY;
            return;
        }
        if n <= 34 {
            if self.dma_dir == 1 {
                for w in 0..34 {
                    self.dob[w] = Self::rd_word(mem, a + 2 * w as u32);
                }
            } else {
                for w in 0..34 {
                    Self::wr_word(mem, a + 2 * w as u32, self.dob[w]);
                }
            }
        } else if self.dma_dir == 1 {
            // Memory to disk: the page goes into the FIFO if there is room
            // (and the DMA completes); otherwise the DMA waits for the drive.
            if self.wfifo.len() < 2 {
                self.wfifo.push_back(Self::page_from(mem, a));
                self.dma_delay = IRQ_DELAY;
            } else {
                self.wpending = Some(a);
            }
            self.pump_writes(mem);
            return;
        } else if (a >> 20) & 0xf != 0xf && a as usize + SECTOR_BYTES > mem.top {
            // Disk to nonexistent memory: nothing acknowledges the bus
            // cycles, the DMA state machine stops with its error bit set
            // and the controller's run is abandoned.  The 6085 boot ROM's
            // Lisp loader relies on this: it streams the virtual-memory file
            // into real memory until the DMA status reports it is full.
            self.dma_error = true;
            if self.xfer_active {
                self.xfer_error = true;
                self.finish_transfer();
            }
            self.dma_delay = IRQ_DELAY;
            return;
        } else if self.xfer_active {
            self.transfer_next(a, mem);
        } else {
            // Disk to memory with no transfer running: the DMA waits for the
            // FIFO, which fills only when the IOP executes a read.
            self.data_dma_armed = true;
            self.data_dma_addr = a;
            return;
        }
        self.dma_delay = self.disk_delay(1);
    }

    fn set_err(&mut self, w: usize, e: u16) {
        self.dob[w] = e << 8;
    }

    fn sector_count(&self) -> usize {
        let neg = bswap(self.dob[2]) as usize;
        if neg == 0 {
            return 1;
        }
        let n = 0x10000 - neg;
        if (1..=256).contains(&n) {
            n
        } else {
            1
        }
    }

    /// The delay before a completion interrupt: the controller's own, plus
    /// (on a timed drive) the command's seek and latency the first time, and
    /// `sectors` sector times.
    fn disk_delay(&mut self, sectors: i32) -> i32 {
        if !self.timed {
            return IRQ_DELAY;
        }
        let rev = 60 * CLOCKS_PER_MS * 1000 / 3600; // 16.7 ms
        IRQ_DELAY + std::mem::take(&mut self.access_clocks) + sectors * rev / self.drive.geom.sectors.max(1) as i32
    }

    fn execute_dob(&mut self) {
        if self.timed {
            // Seek (4 ms plus 40 us a cylinder) and, on average, half a
            // revolution before the first sector comes round.
            let cyl = bswap(self.dob[16]) as usize;
            let dc = cyl.abs_diff(self.head_cyl) as i32;
            let seek = if dc == 0 { 0 } else { 4 * CLOCKS_PER_MS + dc * CLOCKS_PER_MS / 25 };
            self.access_clocks = seek + 30 * CLOCKS_PER_MS * 1000 / 3600;
            self.head_cyl = cyl;
        }
        for w in [W_HEADER_ERR, W_LABEL_ERR, W_DATA_ERR, W_LAST_ERR] {
            self.set_err(w, ERR_NONE);
        }
        let cyl = bswap(self.dob[16]) as usize;
        let head = (self.dob[17] & 0xff) as usize;
        let sector = (self.dob[17] >> 8) as usize;
        let want = self.sector_count();
        let op = self.dob[21] >> 8;
        self.ops += 1;
        self.dob[W_CUR_CYL] = bswap(cyl as u16);
        self.dob[W_STATUS] = Self::status_word(op, cyl);
        let mut error = false;
        match op {
            0 => {
                self.dob[W_CUR_CYL] = 0;
                self.dob[W_STATUS] = Self::status_word(0, 0);
            }
            2 | 6 => {
                error = self.read_sector(cyl, head, sector, op == 2);
                if !error && want > 1 {
                    let (c, h, s) = self.drive.geom.next((cyl, head, sector));
                    self.start_stream(op, c, h, s, want - 1, 1);
                }
            }
            // Writes take their data from the FIFO as the DMA delivers it.
            3 | 4 => self.start_stream(op, cyl, head, sector, want, 0),
            5 => error = self.read_label_only(cyl, head, sector),
            // A verify compares the label with the DOB's and the data with
            // what the DMA delivers.  A sector that fails before its data
            // is wanted ends the command at once.
            7 => {
                error = self.verify_label(cyl, head, sector);
                if !error {
                    self.start_stream(op, cyl, head, sector, want, 0);
                }
            }
            1 => self.format_tracks(cyl, head),
            // Read Track: the whole track's data in the order it passes the
            // head, no label check.  The DOB returns the first sector read
            // and a mask of the buffer slots that hold good data.
            OP_READ_TRACK if self.track_read => {
                let spt = self.drive.geom.sectors;
                self.dob[W_SECTOR_VALID] = 0;
                self.dob[17] = head as u16;
                self.track_label.copy_from_slice(&self.dob[W_LABEL..W_LABEL + LABEL_WORDS]);
                error = self.read_sector(cyl, head, 0, false);
                self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&self.track_label);
                if !error {
                    self.dob[W_SECTOR_VALID] = bswap(1);
                    if spt > 1 {
                        self.start_stream(op, cyl, head, 1, spt - 1, 1);
                    }
                }
            }
            _ => {}
        }
        if self.track_read {
            self.dob[4] = (self.dob[4] & 0xff00) | 1;
        }
        if !error && !self.xfer_active && matches!(op, 2 | 5 | 6 | 7) {
            let advance = if matches!(op, 3 | 4 | 7) { want } else { 1 } - 1;
            let (c, h, s) = self.drive.geom.chs(self.drive.page(cyl, head, sector) + advance);
            self.dob[16] = bswap(c as u16);
            self.dob[17] = ((s << 8) | h) as u16;
        }
        self.status = if error { 0xc2 } else { 0x42 };
        if self.log {
            eprintln!("RDC op={op} chs={cyl}/{head}/{sector} n={want} -> {}  dob={:04x?}", if error { "ERR" } else { "ok" }, &self.dob[..]);
        }
    }

    /// Start a multi-sector transfer at (cyl, head, sector), the sector at
    /// offset `first_index` from the command's first (whose label the DOB
    /// holds).
    fn start_stream(&mut self, op: u16, cyl: usize, head: usize, sector: usize, sectors: usize, first_index: u32) {
        self.xfer_cyl = cyl;
        self.xfer_head = head;
        self.xfer_sector = sector;
        self.xfer_last = (cyl, head, sector);
        self.xfer_op = op;
        self.xfer_remaining = sectors as i32;
        self.xfer_error = false;
        self.xfer_index = first_index;
        self.xfer_l5 = self.dob[W_LABEL + 5];
        self.xfer_l6 = self.dob[W_LABEL + 6];
        self.xfer_active = true;
    }

    fn page_from(mem: &IopMemory, a: u32) -> [u8; SECTOR_BYTES] {
        let mut p = [0u8; SECTOR_BYTES];
        for (i, b) in p.iter_mut().enumerate() {
            *b = mem.dma_read8(a + i as u32);
        }
        p
    }

    /// Set the DOB's expected label to the current sector's file page.
    fn step_label(&mut self) {
        let fp = (bswap(self.xfer_l5) as u32 | ((((self.xfer_l6 >> 1) & 0x7f) as u32) << 16)) + self.xfer_index;
        self.dob[W_LABEL + 5] = bswap(fp as u16);
        self.dob[W_LABEL + 6] = (self.xfer_l6 & 0xff01) | ((((fp >> 16) & 0x7f) as u16) << 1);
    }

    /// Bookkeeping after one sector of a stream.
    fn stream_advance(&mut self, err: bool) {
        let (c, h, s) = (self.xfer_cyl, self.xfer_head, self.xfer_sector);
        self.ops += 1;
        self.xfer_index += 1;
        self.xfer_last = (c, h, s);
        let (nc, nh, ns) = self.drive.geom.next((c, h, s));
        self.xfer_cyl = nc;
        self.xfer_head = nh;
        self.xfer_sector = ns;
        if err {
            self.xfer_error = true;
            self.finish_transfer();
            return;
        }
        self.xfer_remaining -= 1;
        if self.xfer_remaining <= 0 {
            self.finish_transfer();
        }
    }

    /// Write sectors of a running write stream while the FIFO has data.
    fn pump_writes(&mut self, mem: &mut IopMemory) {
        while self.xfer_active && matches!(self.xfer_op, 3 | 4 | 7) {
            let Some(page) = self.wfifo.pop_front() else { break };
            let taken = self.fifo.len().min(SECTOR_BYTES / 2);
            self.fifo.drain(..taken);
            if let Some(a) = self.wpending.take() {
                self.wfifo.push_back(Self::page_from(mem, a));
                self.dma_delay = self.disk_delay(1);
            }
            self.buf = page;
            self.step_label();
            let (c, h, s) = (self.xfer_cyl, self.xfer_head, self.xfer_sector);
            let err = if self.xfer_op == 7 {
                self.verify_label(c, h, s) || self.verify_data(c, h, s)
            } else {
                self.write_sector(c, h, s, self.xfer_op == 4, self.xfer_op == 3)
            };
            self.stream_advance(err);
        }
    }

    /// The next sector of a read stream, into memory at `addr`.
    fn transfer_next(&mut self, addr: u32, mem: &mut IopMemory) {
        let track = self.xfer_op == OP_READ_TRACK;
        if !track {
            self.step_label();
        }
        let (c, h, s) = (self.xfer_cyl, self.xfer_head, self.xfer_sector);
        let e = self.read_sector(c, h, s, self.xfer_op == 2);
        if track {
            self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&self.track_label);
            if !e {
                self.dob[W_SECTOR_VALID] |= bswap(1 << self.xfer_index);
            }
        }
        if self.data_read {
            for i in 0..SECTOR_BYTES {
                mem.dma_write8(addr + i as u32, self.buf[i]);
            }
        }
        self.stream_advance(e);
    }

    fn finish_transfer(&mut self) {
        self.xfer_active = false;
        let (c, h, mut s) = self.xfer_last;
        if self.xfer_op == OP_READ_TRACK {
            s = 0;
        }
        self.dob[16] = bswap(c as u16);
        self.dob[17] = ((s << 8) | h) as u16;
        self.status = if self.xfer_error { 0xc2 } else { 0x42 };
        self.ctlr_delay = self.disk_delay(0);
    }

    fn not_found(&mut self) {
        self.set_err(W_HEADER_ERR, ERR_NOT_FOUND);
        self.set_err(W_LABEL_ERR, ERR_LABEL_AM);
        self.set_err(W_DATA_ERR, ERR_DATA_AM);
        self.set_err(W_LAST_ERR, ERR_NOT_FOUND);
    }

    /// Returns true on error.  A label that fails the verify still lets the
    /// data through: the controller moves the sector into the FIFO before it
    /// checks the verify result, and Pilot's boot channel relies on that (it
    /// zeroes the boot-chain link in the label it expects, takes the
    /// labelVerifyError, reads the real label and fixes up its copy).
    fn read_sector(&mut self, c: usize, h: usize, s: usize, verify_label: bool) -> bool {
        self.data_read = false;
        if !self.drive.exists(c, h, s) {
            self.not_found();
            return true;
        }
        let p = self.drive.page(c, h, s);
        if !self.drive.is_formatted(p) {
            self.not_found();
            self.buf.fill(0xe5);
            return true;
        }
        let mut b = [0u8; SECTOR_BYTES];
        self.drive.read_data(p, &mut b);
        self.buf = b;
        self.data_read = true;
        if verify_label {
            // The verify compares the whole label, boot-chain link included.
            // A mismatch is reported in the label error and in the last-error
            // word: the Lisp microcode's VM loader (IOP code loaded by the
            // boot ROM) reads a boot file in 100-page runs expecting a zero
            // link, and recognises the file's end by the label-verify error
            // (0x23 in DOB word 13) on its last page, whose link is FFFF FFFF.
            if self.drive.label(p) != &self.dob[W_LABEL..W_LABEL + LABEL_WORDS] {
                self.set_err(W_LABEL_ERR, ERR_LABEL_VERIFY);
                self.set_err(W_LAST_ERR, ERR_LABEL_VERIFY);
                return true;
            }
        } else {
            let l: Vec<u16> = self.drive.label(p).to_vec();
            self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&l);
        }
        false
    }

    /// The label part of a verify.  Returns true on error.
    fn verify_label(&mut self, c: usize, h: usize, s: usize) -> bool {
        if !self.drive.exists(c, h, s) || !self.drive.is_formatted(self.drive.page(c, h, s)) {
            self.not_found();
            return true;
        }
        if self.drive.label(self.drive.page(c, h, s)) != &self.dob[W_LABEL..W_LABEL + LABEL_WORDS] {
            self.set_err(W_LABEL_ERR, ERR_LABEL_VERIFY);
            self.set_err(W_LAST_ERR, ERR_LABEL_VERIFY);
            return true;
        }
        false
    }

    /// The data part of a verify, against `buf`.  Returns true on error.
    fn verify_data(&mut self, c: usize, h: usize, s: usize) -> bool {
        let mut b = [0u8; SECTOR_BYTES];
        self.drive.read_data(self.drive.page(c, h, s), &mut b);
        if b != self.buf {
            self.set_err(W_DATA_ERR, ERR_DATA_VERIFY);
            self.set_err(W_LAST_ERR, ERR_DATA_VERIFY);
            return true;
        }
        false
    }

    fn write_sector(&mut self, c: usize, h: usize, s: usize, store_label: bool, verify_label: bool) -> bool {
        if !self.drive.exists(c, h, s) {
            self.not_found();
            return true;
        }
        let p = self.drive.page(c, h, s);
        if verify_label && self.drive.is_formatted(p) && self.drive.label(p) != &self.dob[W_LABEL..W_LABEL + LABEL_WORDS] {
            self.set_err(W_LABEL_ERR, ERR_LABEL_VERIFY);
            return true;
        }
        let mut label = [0u16; LABEL_WORDS];
        label.copy_from_slice(&self.dob[W_LABEL..W_LABEL + LABEL_WORDS]);
        let buf = self.buf;
        if store_label {
            self.drive.write(p, &buf, Some(&label));
        } else if !self.drive.is_formatted(p) {
            self.drive.write(p, &buf, Some(&[0u16; LABEL_WORDS]));
        } else {
            self.drive.write(p, &buf, None);
        }
        false
    }

    fn read_label_only(&mut self, c: usize, h: usize, s: usize) -> bool {
        if !self.drive.exists(c, h, s) || !self.drive.is_formatted(self.drive.page(c, h, s)) {
            self.set_err(W_LABEL_ERR, ERR_LABEL_AM);
            self.set_err(W_LAST_ERR, ERR_NOT_FOUND);
            return true;
        }
        let l: Vec<u16> = self.drive.label(self.drive.page(c, h, s)).to_vec();
        self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&l);
        false
    }

    fn format_tracks(&mut self, cyl: usize, head: usize) {
        let nfc = bswap(self.dob[22]) as usize;
        let tracks = if nfc == 0 { 1 } else { 0x10000 - nfc };
        let g = self.drive.geom;
        for t in 0..tracks {
            let c = cyl + (head + t) / g.heads;
            let h = (head + t) % g.heads;
            if c >= g.cylinders {
                break;
            }
            for s in 0..g.sectors {
                // Every sector gets the DOB's label, with its own page number.
                let p = g.page(c, h, s);
                let mut label = [0u16; LABEL_WORDS];
                label.copy_from_slice(&self.dob[W_LABEL..W_LABEL + LABEL_WORDS]);
                label[5] = bswap(p as u16);
                label[6] = (label[6] & 0xff01) | ((((p >> 16) & 0x7f) as u16) << 1);
                self.drive.format(p, &label);
            }
        }
        // Like a transfer, a format leaves the DOB at the last sector it
        // did: the head carries on from there when a cylinder takes two
        // commands.
        let last = (g.page(cyl, head, 0) + tracks * g.sectors - 1).min(g.cylinders * g.heads * g.sectors - 1);
        let (c, h, s) = g.chs(last);
        self.dob[16] = bswap(c as u16);
        self.dob[17] = ((s << 8) | h) as u16;
        self.dob[W_LABEL + 5] = bswap(last as u16);
        self.dob[W_LABEL + 6] = (self.dob[W_LABEL + 6] & 0xff01) | ((((last >> 16) & 0x7f) as u16) << 1);
        self.dob[W_CUR_CYL] = bswap(c as u16);
        self.dob[W_STATUS] = Self::status_word(1, c);
    }
}

#[cfg(test)]
mod write_through_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dunnock-rdc-{}-{name}", std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    const SMALL: Geometry = Geometry { cylinders: 4, heads: 2, sectors: 16 };

    #[test]
    fn sector_writes_reach_the_file_at_once() {
        let p = tmp("v3.rd");
        let mut d = RigidDrive::factory_formatted(SMALL, Some(7), &p);
        d.save().unwrap();
        let data = [0x5au8; SECTOR_BYTES];
        let label = [1u16, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        d.write(37, &data, Some(&label));
        assert!(!d.dirty, "nothing left to save at exit");
        // Read the file as another process would, without save().
        let e = RigidDrive::load_existing(&p).unwrap();
        let mut buf = [0u8; SECTOR_BYTES];
        e.read_data(37, &mut buf);
        assert_eq!(buf, data);
        assert_eq!(e.label(37), &label);
        assert!(e.is_formatted(37));
        assert_eq!(e.code, Some(7));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn an_older_layout_is_upgraded_on_first_write() {
        let p = tmp("raw.rd");
        // A bare raw image of the Micropolis 1325's size.
        fs::write(&p, vec![0u8; Geometry::M1325.data_bytes()]).unwrap();
        let mut d = RigidDrive::load_existing(&p).unwrap();
        d.write(3, &[0xa5; SECTOR_BYTES], Some(&[9; LABEL_WORDS]));
        let e = RigidDrive::load_existing(&p).unwrap();
        let mut buf = [0u8; SECTOR_BYTES];
        e.read_data(3, &mut buf);
        assert_eq!(buf, [0xa5; SECTOR_BYTES]);
        assert_eq!(e.label(3), &[9; LABEL_WORDS]);
        let _ = fs::remove_file(&p);
    }
}

#[cfg(test)]
mod track_read_tests {
    use super::*;

    const SMALL: Geometry = Geometry { cylinders: 4, heads: 2, sectors: 16 };

    fn controller() -> (Rdc, IopMemory) {
        let mut r = Rdc::new();
        r.track_read = true;
        r.drive = RigidDrive::new(SMALL);
        for p in 0..SMALL.total_sectors() {
            r.drive.write(p, &[p as u8; SECTOR_BYTES], Some(&[p as u16; LABEL_WORDS]));
        }
        (r, IopMemory::new(vec![0; 0x4000], 1 << 20))
    }

    fn read_track(r: &mut Rdc, cyl: u16, head: u16) {
        r.dob[16] = bswap(cyl);
        r.dob[17] = 5 << 8 | head; // the sector is ignored
        r.dob[2] = bswap(0u16.wrapping_sub(16));
        r.dob[21] = OP_READ_TRACK << 8;
        r.dob[W_LABEL..W_LABEL + LABEL_WORDS].fill(0x1234);
        r.execute_dob();
    }

    #[test]
    fn a_track_is_read_whole_without_a_label_check() {
        let (mut r, mut mem) = controller();
        read_track(&mut r, 2, 1);
        assert_eq!(r.status, 0x42);
        assert_eq!(r.buf, [SMALL.page(2, 1, 0) as u8; SECTOR_BYTES]);
        for i in 1..16u32 {
            assert!(r.xfer_active);
            r.transfer_next(0x1000 + i * SECTOR_BYTES as u32, &mut mem);
            assert_eq!(mem.dma_read8(0x1000 + i * SECTOR_BYTES as u32), (SMALL.page(2, 1, 0) as u32 + i) as u8);
        }
        assert!(!r.xfer_active);
        assert_eq!(r.status, 0x42);
        // Every slot valid, the buffer starts at sector 0, the DOB's label
        // is untouched and the firmware reports version 1.
        assert_eq!(bswap(r.dob[W_SECTOR_VALID]), 0xffff);
        assert_eq!(r.dob[17], 1);
        assert_eq!(r.dob[W_LABEL], 0x1234);
        assert_eq!(r.dob[4] & 0xff, 1);
    }

    #[test]
    fn the_first_controller_does_not_have_the_command() {
        let (mut r, _) = controller();
        r.track_read = false;
        read_track(&mut r, 0, 0);
        assert!(!r.xfer_active);
        assert_eq!(r.dob[4] & 0xff, 0);
    }
}
