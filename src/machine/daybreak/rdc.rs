//! The 6085 rigid disk controller (8X305 sequencer + AM2942 DMA, I/O ports
//! 0x0200-0x0216) and a Micropolis 1325 drive.
//!
//! The controller is modelled at the level of its register effects: the IOP
//! firmware DMAs a 34-word Disk Operation Block (DOB) in (Fetch), asks for it
//! to be executed, then stores it back; data pages move one 512-byte sector per
//! StartDMA, each followed by a DMA interrupt, with a single controller
//! interrupt when the run finishes.  Sector labels (10 words) are kept with the
//! data.
//!
//! Pack file format: the raw 62,914,560-byte sector image, optionally followed
//! by a Dunnock trailer holding the labels and the formatted-sector bitmap.
//! Doovke-style packs (raw image plus `.labels` / `.formatted` side files) are
//! read and written back in their own format.

use super::memory::IopMemory;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const CYLINDERS: usize = 960;
pub const HEADS: usize = 8;
pub const SECTORS: usize = 16;
pub const SECTOR_BYTES: usize = 512;
pub const LABEL_WORDS: usize = 10;
pub const TOTAL_SECTORS: usize = CYLINDERS * HEADS * SECTORS;
pub const DATA_BYTES: usize = TOTAL_SECTORS * SECTOR_BYTES;
const TRAILER_MAGIC: &[u8; 16] = b"DUNNOCK-RD1325-1";

#[inline]
pub fn page(c: usize, h: usize, s: usize) -> usize {
    s + SECTORS * (h + HEADS * c)
}

pub struct Micropolis {
    data: Vec<u8>,
    labels: Vec<u16>,
    formatted: Vec<bool>,
    pub path: Option<PathBuf>,
    sidecars: bool,
    pub dirty: bool,
}

impl Default for Micropolis {
    fn default() -> Self {
        Self::new()
    }
}

impl Micropolis {
    pub fn new() -> Micropolis {
        Micropolis {
            data: vec![0; DATA_BYTES],
            labels: vec![0; TOTAL_SECTORS * LABEL_WORDS],
            formatted: vec![false; TOTAL_SECTORS],
            path: None,
            sidecars: false,
            dirty: false,
        }
    }

    pub fn load(&mut self, path: &Path) -> io::Result<()> {
        *self = Micropolis::new();
        self.path = Some(path.to_path_buf());
        if !path.exists() {
            // A new drive comes from the factory low-level formatted: every
            // sector has its header, with zero data and an empty label.  (A
            // never-formatted pack would make every read fail.)
            self.formatted.iter_mut().for_each(|f| *f = true);
            self.dirty = true;
            return Ok(());
        }
        let d = fs::read(path)?;
        let n = d.len().min(DATA_BYTES);
        self.data[..n].copy_from_slice(&d[..n]);
        let trailer_len = TRAILER_MAGIC.len() + TOTAL_SECTORS * LABEL_WORDS * 2 + TOTAL_SECTORS.div_ceil(8);
        if d.len() >= DATA_BYTES + trailer_len && &d[DATA_BYTES..DATA_BYTES + 16] == TRAILER_MAGIC {
            let mut p = DATA_BYTES + 16;
            for i in 0..TOTAL_SECTORS * LABEL_WORDS {
                self.labels[i] = u16::from_be_bytes([d[p], d[p + 1]]);
                p += 2;
            }
            for s in 0..TOTAL_SECTORS {
                self.formatted[s] = d[p + (s >> 3)] & (1 << (s & 7)) != 0;
            }
        } else {
            // Doovke layout (or a bare raw image).
            for s in 0..TOTAL_SECTORS {
                self.formatted[s] = self.data[s * SECTOR_BYTES..(s + 1) * SECTOR_BYTES].iter().any(|&b| b != 0);
            }
            let fpath = side(path, "formatted");
            if let Ok(bits) = fs::read(&fpath) {
                self.sidecars = true;
                for s in 0..TOTAL_SECTORS.min(bits.len() * 8) {
                    if bits[s >> 3] & (1 << (s & 7)) != 0 {
                        self.formatted[s] = true;
                    }
                }
            }
            if let Ok(raw) = fs::read(side(path, "labels")) {
                self.sidecars = true;
                for i in 0..(raw.len() / 2).min(self.labels.len()) {
                    self.labels[i] = u16::from_be_bytes([raw[2 * i], raw[2 * i + 1]]);
                }
            }
        }
        Ok(())
    }

    pub fn save(&mut self) -> io::Result<()> {
        let Some(path) = self.path.clone() else { return Ok(()) };
        if !self.dirty {
            return Ok(());
        }
        let mut out = Vec::with_capacity(DATA_BYTES + 3_000_000);
        out.extend_from_slice(&self.data);
        let mut bits = vec![0u8; TOTAL_SECTORS.div_ceil(8)];
        for s in 0..TOTAL_SECTORS {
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
            out.extend_from_slice(TRAILER_MAGIC);
            out.extend_from_slice(&labels);
            out.extend_from_slice(&bits);
        }
        let tmp = path.with_extension("tmp-save");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &path)?;
        self.dirty = false;
        Ok(())
    }

    pub fn is_formatted(&self, p: usize) -> bool {
        p < TOTAL_SECTORS && self.formatted[p]
    }
    pub fn read_data(&self, p: usize, buf: &mut [u8; SECTOR_BYTES]) {
        buf.copy_from_slice(&self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES]);
    }
    pub fn label(&self, p: usize) -> &[u16] {
        &self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS]
    }
    pub fn write(&mut self, p: usize, data: &[u8; SECTOR_BYTES], label: Option<&[u16]>) {
        if p >= TOTAL_SECTORS {
            return;
        }
        self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES].copy_from_slice(data);
        if let Some(l) = label {
            self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS].copy_from_slice(&l[..LABEL_WORDS]);
        }
        self.formatted[p] = true;
        self.dirty = true;
    }
    pub fn format(&mut self, p: usize) {
        if p >= TOTAL_SECTORS {
            return;
        }
        self.data[p * SECTOR_BYTES..(p + 1) * SECTOR_BYTES].fill(0);
        self.labels[p * LABEL_WORDS..(p + 1) * LABEL_WORDS].fill(0);
        self.formatted[p] = true;
        self.dirty = true;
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
const ERR_NOT_FOUND: u16 = 0x81;
const ERR_LABEL_AM: u16 = 0x21;
const ERR_DATA_AM: u16 = 0x31;
const W_HEADER_ERR: usize = 10;
const W_LABEL_ERR: usize = 11;
const W_DATA_ERR: usize = 12;
const W_LAST_ERR: usize = 13;
const W_CUR_CYL: usize = 14;
const W_STATUS: usize = 20;
const W_LABEL: usize = 23;
/// Clocks between accepting a command or DMA and asserting its interrupt (~50 us).
const IRQ_DELAY: i32 = 400;

#[inline]
fn bswap(v: u16) -> u16 {
    v.swap_bytes()
}

pub struct Rdc {
    pub drive: Micropolis,
    dma_addr: u32,
    dma_count: u16,
    dma_dir: u16,
    dma_was_reset: bool,
    status: u8,
    pub ctlr_int: bool,
    pub dma_int: bool,
    ctlr_delay: i32,
    dma_delay: i32,
    dob: [u16; 34],
    buf: [u8; SECTOR_BYTES],
    data_dma_armed: bool,
    data_dma_addr: u32,
    xfer_active: bool,
    xfer_op: u16,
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
    pub log: bool,
}

impl Default for Rdc {
    fn default() -> Self {
        Self::new()
    }
}

impl Rdc {
    pub fn new() -> Rdc {
        Rdc {
            drive: Micropolis::new(),
            dma_addr: 0,
            dma_count: 0,
            dma_dir: 0,
            dma_was_reset: false,
            status: 0,
            ctlr_int: false,
            dma_int: false,
            ctlr_delay: -1,
            dma_delay: -1,
            dob: [0; 34],
            buf: [0; SECTOR_BYTES],
            data_dma_armed: false,
            data_dma_addr: 0,
            xfer_active: false,
            xfer_op: 0,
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
        match port {
            0x0214 => {
                self.ctlr_int = false;
                self.status
            }
            0x0210 => {
                self.dma_int = false;
                if self.dma_was_reset {
                    0x20
                } else {
                    0
                }
            }
            0x0204 => (self.word_count() as i32).wrapping_neg() as u8,
            0x0206 => (self.dma_addr >> 1) as u8,
            _ => 0,
        }
    }

    pub fn write(&mut self, port: u16, v: u16, mem: &mut IopMemory) {
        match port {
            0x0200 => self.dma_was_reset = v & 0xff == 0x06,
            0x0214 => self.command(v as u8, mem),
            0x0208 => self.dma_addr = (self.dma_addr & 0x1fe) | (((v & 0xfffe) as u32) << 8),
            0x020a => self.dma_addr = (self.dma_addr & !0x1fe) | (v & 0x1fe) as u32,
            0x020c => self.dma_count = v,
            0x0210 => self.dma_dir = v & 1,
            0x0216 => self.start_dma(mem),
            _ => {}
        }
    }

    fn rd_word(mem: &IopMemory, a: u32) -> u16 {
        ((mem.dma_read8(a) as u16) << 8) | mem.dma_read8(a + 1) as u16
    }
    fn wr_word(mem: &mut IopMemory, a: u32, v: u16) {
        mem.dma_write8(a, (v >> 8) as u8);
        mem.dma_write8(a + 1, v as u8);
    }

    fn command(&mut self, cmd: u8, mem: &mut IopMemory) {
        let cc = cmd & 3;
        if cc == 1 || cc == 2 {
            self.xfer_active = false;
        }
        match cc {
            0 => self.status = 0,
            1 => {
                self.status = 0x41;
                self.ctlr_delay = IRQ_DELAY;
            }
            2 => {
                self.execute_dob();
                if self.data_dma_armed {
                    for i in 0..SECTOR_BYTES {
                        mem.dma_write8(self.data_dma_addr + i as u32, self.buf[i]);
                    }
                    self.data_dma_armed = false;
                }
                if !self.xfer_active {
                    self.ctlr_delay = IRQ_DELAY;
                }
            }
            _ => {
                self.status = 0x43;
                self.ctlr_delay = IRQ_DELAY;
            }
        }
    }

    fn start_dma(&mut self, mem: &mut IopMemory) {
        self.dma_was_reset = false;
        let n = self.word_count();
        let a = self.dma_addr;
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
        } else if self.xfer_active {
            self.transfer_next(a, mem);
        } else if self.dma_dir == 1 {
            for i in 0..SECTOR_BYTES {
                self.buf[i] = mem.dma_read8(a + i as u32);
            }
        } else {
            self.data_dma_armed = true;
            self.data_dma_addr = a;
        }
        self.dma_delay = IRQ_DELAY;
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

    fn execute_dob(&mut self) {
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
        self.dob[W_STATUS] = if cyl != 0 { 0x0400 } else { 0 };
        let mut error = false;
        match op {
            0 => {
                self.dob[W_CUR_CYL] = 0;
                self.dob[W_STATUS] = 0;
            }
            2 | 6 => {
                error = self.read_sector(cyl, head, sector, op == 2);
                if !error && want > 1 {
                    self.start_stream(op, cyl, head, sector, want);
                }
            }
            3 => {
                error = self.write_sector(cyl, head, sector, false, true);
                if !error && want > 1 {
                    self.start_stream(op, cyl, head, sector, want);
                }
            }
            4 => self.write_label_run(cyl, head, sector, want),
            5 => error = self.read_label_only(cyl, head, sector),
            7 => {
                let (mut c, mut h, mut s) = (cyl, head, sector);
                for _ in 0..want {
                    if c >= CYLINDERS {
                        break;
                    }
                    if !self.drive.is_formatted(page(c, h, s)) {
                        error = true;
                        break;
                    }
                    s += 1;
                    if s == SECTORS {
                        s = 0;
                        h += 1;
                        if h == HEADS {
                            h = 0;
                            c += 1;
                        }
                    }
                }
                if error {
                    self.set_err(W_DATA_ERR, ERR_NOT_FOUND);
                }
            }
            1 => self.format_tracks(cyl, head),
            _ => {}
        }
        if !error && !self.xfer_active && matches!(op, 2..=7) {
            let advance = if matches!(op, 3 | 4 | 7) { want } else { 1 } - 1;
            let lin = page(cyl, head, sector) + advance;
            let ns = lin % SECTORS;
            let track = lin / SECTORS;
            self.dob[16] = bswap((track / HEADS) as u16);
            self.dob[17] = ((ns << 8) | (track % HEADS)) as u16;
        }
        self.status = if error { 0xc2 } else { 0x42 };
        if self.log {
            eprintln!("RDC op={op} chs={cyl}/{head}/{sector} n={want} -> {}  dob={:04x?}", if error { "ERR" } else { "ok" }, &self.dob[..]);
        }
    }

    fn start_stream(&mut self, op: u16, cyl: usize, head: usize, sector: usize, sectors: usize) {
        let lin = page(cyl, head, sector) + 1;
        self.xfer_sector = lin % SECTORS;
        let tr = lin / SECTORS;
        self.xfer_head = tr % HEADS;
        self.xfer_cyl = tr / HEADS;
        self.xfer_last = (cyl, head, sector);
        self.xfer_op = op;
        self.xfer_remaining = sectors as i32 - 1;
        self.xfer_error = false;
        self.xfer_index = 0;
        self.xfer_l5 = self.dob[W_LABEL + 5];
        self.xfer_l6 = self.dob[W_LABEL + 6];
        self.xfer_active = true;
    }

    fn transfer_next(&mut self, addr: u32, mem: &mut IopMemory) {
        let (c, h, s) = (self.xfer_cyl, self.xfer_head, self.xfer_sector);
        self.xfer_index += 1;
        // The expected label carries the file page, which steps with each sector.
        let fp = (bswap(self.xfer_l5) as u32 | ((((self.xfer_l6 >> 1) & 0x7f) as u32) << 16)) + self.xfer_index;
        self.dob[W_LABEL + 5] = bswap(fp as u16);
        self.dob[W_LABEL + 6] = (self.xfer_l6 & 0xff01) | ((((fp >> 16) & 0x7f) as u16) << 1);
        let err = match self.xfer_op {
            2 | 6 => {
                let e = self.read_sector(c, h, s, self.xfer_op == 2);
                if !e {
                    for i in 0..SECTOR_BYTES {
                        mem.dma_write8(addr + i as u32, self.buf[i]);
                    }
                }
                e
            }
            _ => {
                for i in 0..SECTOR_BYTES {
                    self.buf[i] = mem.dma_read8(addr + i as u32);
                }
                self.write_sector(c, h, s, self.xfer_op == 4, self.xfer_op == 3)
            }
        };
        self.ops += 1;
        self.xfer_last = (c, h, s);
        self.xfer_sector += 1;
        if self.xfer_sector == SECTORS {
            self.xfer_sector = 0;
            self.xfer_head += 1;
            if self.xfer_head == HEADS {
                self.xfer_head = 0;
                self.xfer_cyl += 1;
            }
        }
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

    fn finish_transfer(&mut self) {
        self.xfer_active = false;
        let (c, h, s) = self.xfer_last;
        self.dob[16] = bswap(c as u16);
        self.dob[17] = ((s << 8) | h) as u16;
        self.status = if self.xfer_error { 0xc2 } else { 0x42 };
        self.ctlr_delay = IRQ_DELAY;
    }

    fn write_label_run(&mut self, mut cyl: usize, mut head: usize, mut sector: usize, sectors: usize) {
        let mut template = [0u16; LABEL_WORDS];
        template.copy_from_slice(&self.dob[W_LABEL..W_LABEL + LABEL_WORDS]);
        let base = bswap(template[5]) as u32 | ((((template[6] >> 1) & 0x7f) as u32) << 16);
        for k in 0..sectors as u32 {
            if cyl >= CYLINDERS {
                break;
            }
            let mut label = template;
            let fp = base + k;
            label[5] = bswap(fp as u16);
            label[6] = (template[6] & 0xff01) | ((((fp >> 16) & 0x7f) as u16) << 1);
            let buf = self.buf;
            self.drive.write(page(cyl, head, sector), &buf, Some(&label));
            sector += 1;
            if sector == SECTORS {
                sector = 0;
                head += 1;
                if head == HEADS {
                    head = 0;
                    cyl += 1;
                }
            }
        }
        let end = base + sectors as u32 - 1;
        self.dob[W_LABEL + 5] = bswap(end as u16);
        self.dob[W_LABEL + 6] = (template[6] & 0xff01) | ((((end >> 16) & 0x7f) as u16) << 1);
    }

    fn not_found(&mut self) {
        self.set_err(W_HEADER_ERR, ERR_NOT_FOUND);
        self.set_err(W_LABEL_ERR, ERR_LABEL_AM);
        self.set_err(W_DATA_ERR, ERR_DATA_AM);
        self.set_err(W_LAST_ERR, ERR_NOT_FOUND);
    }

    /// Returns true on error.
    fn read_sector(&mut self, c: usize, h: usize, s: usize, verify_label: bool) -> bool {
        if c >= CYLINDERS {
            self.not_found();
            return true;
        }
        let p = page(c, h, s);
        if !self.drive.is_formatted(p) {
            self.not_found();
            self.buf.fill(0xe5);
            return true;
        }
        if verify_label {
            if self.drive.label(p) != &self.dob[W_LABEL..W_LABEL + LABEL_WORDS] {
                self.set_err(W_LABEL_ERR, ERR_LABEL_VERIFY);
                return true;
            }
        } else {
            let l: Vec<u16> = self.drive.label(p).to_vec();
            self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&l);
        }
        let mut b = [0u8; SECTOR_BYTES];
        self.drive.read_data(p, &mut b);
        self.buf = b;
        false
    }

    fn write_sector(&mut self, c: usize, h: usize, s: usize, store_label: bool, verify_label: bool) -> bool {
        if c >= CYLINDERS {
            self.not_found();
            return true;
        }
        let p = page(c, h, s);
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
        let p = page(c, h, s);
        if c >= CYLINDERS || !self.drive.is_formatted(p) {
            self.set_err(W_LABEL_ERR, ERR_LABEL_AM);
            self.set_err(W_LAST_ERR, ERR_NOT_FOUND);
            return true;
        }
        let l: Vec<u16> = self.drive.label(p).to_vec();
        self.dob[W_LABEL..W_LABEL + LABEL_WORDS].copy_from_slice(&l);
        false
    }

    fn format_tracks(&mut self, cyl: usize, head: usize) {
        let nfc = bswap(self.dob[22]) as usize;
        let tracks = if nfc == 0 { 1 } else { 0x10000 - nfc };
        for t in 0..tracks {
            let c = cyl + (head + t) / HEADS;
            let h = (head + t) % HEADS;
            if c >= CYLINDERS {
                break;
            }
            for s in 0..SECTORS {
                self.drive.format(page(c, h, s));
            }
        }
        self.dob[W_CUR_CYL] = bswap(cyl as u16);
        self.dob[W_STATUS] = if cyl != 0 { 0x0400 } else { 0 };
    }
}
