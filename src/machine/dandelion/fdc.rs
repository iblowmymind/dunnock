//! The 8010 IOP's floppy subsystem: a WD FD1797 controller plus the IOP's
//! external floppy state/status registers, driving a Shugart SA800-style 8"
//! drive.  Works at the sector level against `media::floppy::FloppyImage`.

use super::Ev;
use crate::host::media::floppy::{FloppyImage, Mode, Track};
use crate::machine::sched::Scheduler;

const CMD_BEGIN_NS: u64 = 12_000;
const STEP_NS: u64 = 6_000_000;
pub const INDEX_INTERVAL_NS: u64 = 250_000_000;
const INDEX_DURATION_NS: u64 = 10_000;
const RESET_INDEX_NS: u64 = 10_000_000;
/// The controller gives a sector up after five turns of the disk at 360 rpm.
const SEARCH_NS: u64 = 833_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FdcOp {
    Seek { verify: bool, head_load: bool },
    Step { update: bool, verify: bool, head_load: bool },
    StepDo { update: bool, verify: bool, head_load: bool },
    Sector { read: bool, side: bool },
    WriteTrack,
    SearchEnds { search: u32 },
}

pub struct FloppyDrive {
    pub disk: Option<FloppyImage>,
    pub track: usize,
    pub index: bool,
    pub disk_change: bool,
    pub select: bool,
}

impl FloppyDrive {
    fn set_select(&mut self, s: bool) {
        self.select = s;
        if !s {
            self.disk_change = false;
        }
    }
    pub fn loaded(&self) -> bool {
        self.disk.is_some()
    }
    fn write_protected(&self) -> bool {
        self.disk.as_ref().map(|d| d.write_protected).unwrap_or(false)
    }
    fn single_sided(&self) -> bool {
        self.disk.as_ref().map(|d| !d.double_sided()).unwrap_or(false)
    }
    fn seek_to(&mut self, t: i32) {
        self.track = t.clamp(0, 76) as usize;
    }
}

pub struct Fdc {
    pub drive: FloppyDrive,
    track: u8,
    sector: u8,
    data: u8,
    crc_error: bool,
    busy: bool,
    head_loaded: bool,
    seek_error: bool,
    rnf: bool,
    drq: bool,
    drq_counter: u32,
    index_reset: bool,
    enabled: bool,
    pub interrupt: bool,
    /// Set when the controller asserts INTRQ; the machine turns this into an
    /// RST 7.5 edge on the 8085.
    pub irq_edge: bool,
    last_cmd: u8,
    double_density: bool,
    side_select: bool,
    abort: bool,
    seek_dest: i32,
    step_dir_in: bool,
    buf: Vec<u8>,
    buf_pos: usize,
    buf_target: Option<(usize, usize, usize)>,
    /// Multiple-record Read/Write Sector in progress: (read, side).
    multi: Option<(bool, bool)>,
    /// Counts the searches for a sector that is not there; the end of any but
    /// the last is ignored.
    search: u32,
    wt_buf: Vec<u8>,
    wt_side: bool,
}

const C_RESTORE: u8 = 0;
const C_READ_SECTOR: u8 = 8;
const C_WRITE_SECTOR: u8 = 0xa;
const C_FORCE_INT: u8 = 0xd;
const C_READ_ADDRESS: u8 = 0xc;
const C_READ_TRACK: u8 = 0xe;
const C_WRITE_TRACK: u8 = 0xf;

impl Default for Fdc {
    fn default() -> Self {
        Self::new()
    }
}

impl Fdc {
    pub fn new() -> Fdc {
        Fdc {
            drive: FloppyDrive { disk: None, track: 0, index: false, disk_change: false, select: false },
            track: 0,
            sector: 0,
            data: 0,
            crc_error: false,
            busy: false,
            head_loaded: false,
            seek_error: false,
            rnf: false,
            drq: false,
            drq_counter: 16,
            index_reset: false,
            enabled: false,
            interrupt: false,
            irq_edge: false,
            last_cmd: C_RESTORE,
            double_density: false,
            side_select: false,
            abort: false,
            seek_dest: 0,
            step_dir_in: true,
            buf: Vec::new(),
            buf_pos: 0,
            buf_target: None,
            multi: None,
            search: 0,
            wt_buf: Vec::new(),
            wt_side: false,
        }
    }

    pub fn reset(&mut self) {
        let disk = self.drive.disk.take();
        *self = Fdc::new();
        self.drive.disk = disk;
    }

    /// Put `img` in the drive, in place of the floppy that is in (saved
    /// first; if that fails it stays in and `img` does not go in).
    pub fn insert(&mut self, img: FloppyImage) -> std::io::Result<()> {
        self.eject()?;
        self.drive.disk = Some(img);
        self.drive.disk_change = true;
        Ok(())
    }

    /// The file the floppy in the drive is saved to.
    pub fn disk_file(&self) -> Option<std::path::PathBuf> {
        self.drive.disk.as_ref().map(|d| d.path.clone())
    }

    /// Write a changed floppy back to its file from time to time.
    pub fn flush_due(&mut self) {
        if let Some(d) = self.drive.disk.as_mut() {
            d.flush_due();
        }
    }

    /// Write the floppy in the drive back to its file.
    pub fn save(&mut self) -> std::io::Result<()> {
        self.drive.disk.as_mut().map_or(Ok(()), |d| d.save_if_modified())
    }

    /// Take the floppy out, saving it.  One that cannot be saved stays in:
    /// its changes are only in memory.
    pub fn eject(&mut self) -> std::io::Result<()> {
        if let Some(d) = self.drive.disk.as_mut() {
            d.save_if_modified()?;
            self.drive.disk = None;
            self.drive.disk_change = true;
        }
        Ok(())
    }

    fn raise_interrupt(&mut self) {
        self.interrupt = true;
        self.irq_edge = true;
    }

    fn not_ready(&self) -> bool {
        if self.drive.select {
            !self.drive.loaded()
        } else {
            true
        }
    }

    /// A command that has nothing to transfer: one the drive cannot carry out
    /// is over at once, any other when the controller stops searching.  The
    /// IOP drops an interrupt that comes sooner (it clears its latch after it
    /// gave the command).
    fn nothing_to_transfer(&mut self, refused: bool, sched: &mut Scheduler<Ev>) {
        self.multi = None;
        self.search = self.search.wrapping_add(1);
        if refused {
            self.raise_interrupt();
        } else {
            self.busy = true;
            sched.schedule(SEARCH_NS, Ev::Fdc(FdcOp::SearchEnds { search: self.search }));
        }
    }

    fn reset_flags(&mut self) {
        self.search = self.search.wrapping_add(1);
        self.data = 0;
        self.sector = 0;
        self.track = 0;
        self.abort = false;
        self.crc_error = false;
        self.busy = false;
        self.head_loaded = false;
        self.seek_error = false;
        self.rnf = false;
        self.drq = false;
        self.interrupt = false;
    }

    // ---- DMA interface ----

    pub fn dma_drq(&mut self) -> bool {
        if self.drq {
            self.drq_counter = self.drq_counter.saturating_sub(1);
            self.drq_counter == 0
        } else {
            false
        }
    }

    pub fn dma_read(&mut self) -> u8 {
        let v = self.buf.get(self.buf_pos).copied().unwrap_or(0);
        self.buf_pos += 1;
        self.drq_counter = 16;
        v
    }

    pub fn dma_write(&mut self, v: u8) {
        if self.last_cmd == C_WRITE_SECTOR {
            if self.buf_pos < self.buf.len() {
                self.buf[self.buf_pos] = v;
            }
            self.buf_pos += 1;
            self.drq_counter = 16;
        }
    }

    pub fn dma_complete(&mut self) {
        self.finish_transfer();
    }

    // ---- ports ----

    pub fn read_port(&mut self, port: u8, tc: bool) -> u8 {
        match port {
            0x84 => self.read_status(),
            0x85 => self.track,
            0x86 => self.sector,
            0x87 => {
                if self.drq && self.buf_pos + 1 < self.buf.len() + 1 && self.buf_pos < self.buf.len() {
                    self.data = self.buf[self.buf_pos];
                    self.buf_pos += 1;
                    if self.buf_pos >= self.buf.len() {
                        self.finish_transfer();
                    }
                }
                self.data
            }
            0xe8 => {
                let (ds, sa800, change) = if self.drive.select {
                    (!self.drive.single_sided(), !self.drive.loaded(), self.drive.disk_change)
                } else {
                    (false, false, false)
                };
                (change as u8) << 7 | (tc as u8) << 6 | (ds as u8) << 5 | (sa800 as u8) << 4
            }
            _ => 0,
        }
    }

    pub fn write_port(&mut self, port: u8, v: u8, sched: &mut Scheduler<Ev>) {
        match port {
            0xe8 => {
                self.drive.set_select(v & 0x01 != 0);
                self.double_density = v & 0x08 != 0;
                self.side_select = v & 0x20 != 0;
                if v & 0x04 != 0 {
                    if !self.enabled {
                        self.enabled = true;
                        self.command(C_RESTORE << 4, sched);
                        if self.drive.select {
                            self.index_reset = true;
                            sched.schedule(RESET_INDEX_NS, Ev::FdcIndexReset);
                        }
                    }
                } else if self.enabled {
                    self.enabled = false;
                    self.reset_flags();
                    self.last_cmd = C_RESTORE;
                }
            }
            0x84 => self.command(v, sched),
            0x85 => self.track = v,
            0x86 => self.sector = v,
            0x87 => {
                self.data = v;
                if self.drq {
                    if self.last_cmd == C_WRITE_TRACK {
                        if self.drive.index {
                            self.finish_write_track();
                        } else if self.wt_buf.len() < 0x10000 {
                            self.wt_buf.push(v);
                        }
                    } else if self.last_cmd == C_WRITE_SECTOR && self.buf_pos < self.buf.len() {
                        self.buf[self.buf_pos] = v;
                        self.buf_pos += 1;
                        if self.buf_pos >= self.buf.len() {
                            self.finish_transfer();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub fn index_reset_done(&mut self) {
        self.index_reset = false;
    }

    fn read_status(&mut self) -> u8 {
        self.interrupt = false;
        let nr = (self.not_ready() as u8) << 7;
        let wp = ((self.drive.loaded() && self.drive.write_protected()) as u8) << 6;
        match self.last_cmd {
            0..=7 => {
                nr | wp
                    | (self.head_loaded as u8) << 5
                    | (self.seek_error as u8) << 4
                    | (self.crc_error as u8) << 3
                    | ((self.drive.track == 0) as u8) << 2
                    | ((self.drive.index || self.index_reset) as u8) << 1
                    | self.busy as u8
            }
            8 | 9 | 0xc => nr | (self.rnf as u8) << 4 | (self.crc_error as u8) << 3 | (self.drq as u8) << 1 | self.busy as u8,
            0xe => nr | (self.drq as u8) << 1 | self.busy as u8,
            0xa | 0xb => {
                nr | wp | (self.rnf as u8) << 4 | (self.crc_error as u8) << 3 | (self.drq as u8) << 1 | self.busy as u8
            }
            _ => nr | wp | (self.drq as u8) << 1 | self.busy as u8,
        }
    }

    fn command(&mut self, v: u8, sched: &mut Scheduler<Ev>) {
        self.interrupt = false;
        self.abort = false;
        let cmd = v >> 4;
        if cmd != C_FORCE_INT {
            if self.busy {
                return;
            }
            self.last_cmd = cmd;
        } else {
            self.last_cmd = C_RESTORE;
        }
        let p = v & 0x1f;
        let update = p & 0x10 != 0;
        let head_load = p & 0x08 != 0;
        let verify = p & 0x04 != 0;
        match cmd {
            0 => {
                self.track = self.drive.track as u8;
                self.seek_dest = 0;
                self.seek_error = false;
                sched.schedule(CMD_BEGIN_NS, Ev::Fdc(FdcOp::Seek { verify, head_load }));
            }
            1 => {
                self.seek_dest = self.data as i32;
                self.seek_error = false;
                sched.schedule(CMD_BEGIN_NS, Ev::Fdc(FdcOp::Seek { verify, head_load }));
            }
            2..=7 => {
                if cmd >= 4 {
                    self.step_dir_in = cmd < 6;
                }
                self.seek_error = false;
                if !self.busy {
                    sched.schedule(CMD_BEGIN_NS, Ev::Fdc(FdcOp::Step { update, verify, head_load }));
                }
            }
            8..=0xb => {
                // Bit 4 of the command byte (the low bit of `cmd`) is the
                // multiple-record flag.
                let side = p & 0x2 != 0;
                let read = cmd & 0xe == C_READ_SECTOR;
                self.last_cmd = cmd & 0xe;
                self.multi = if cmd & 1 != 0 { Some((read, side)) } else { None };
                sched.schedule(CMD_BEGIN_NS, Ev::Fdc(FdcOp::Sector { read, side }));
            }
            C_READ_ADDRESS | C_READ_TRACK => {
                let side = p & 0x2 != 0;
                if cmd == C_READ_ADDRESS {
                    self.read_address(side);
                } else {
                    self.read_track(side);
                }
                if !self.busy {
                    self.nothing_to_transfer(self.not_ready(), sched);
                }
            }
            C_FORCE_INT => {
                self.busy = false;
                self.abort = true;
                self.multi = None;
                self.search = self.search.wrapping_add(1);
            }
            C_WRITE_TRACK => {
                sched.schedule(CMD_BEGIN_NS, Ev::Fdc(FdcOp::WriteTrack));
            }
            _ => {
                eprintln!("dunnock: FDC command {cmd:x} not implemented");
            }
        }
    }

    pub fn event(&mut self, op: FdcOp, sched: &mut Scheduler<Ev>) {
        match op {
            FdcOp::Seek { verify, head_load } => {
                if self.abort {
                    return;
                }
                self.busy = true;
                if self.track as i32 == self.seek_dest {
                    self.busy = false;
                    if verify && self.drive.loaded() && self.track as usize != self.drive.track {
                        self.seek_error = true;
                    }
                    self.head_loaded = head_load;
                    self.raise_interrupt();
                } else {
                    if (self.track as i32) < self.seek_dest {
                        self.track = self.track.wrapping_add(1);
                        self.drive.seek_to(self.drive.track as i32 + 1);
                    } else {
                        self.track = self.track.wrapping_sub(1);
                        self.drive.seek_to(self.drive.track as i32 - 1);
                    }
                    sched.schedule(STEP_NS, Ev::Fdc(op));
                }
            }
            FdcOp::Step { update, verify, head_load } => {
                if self.abort || self.busy {
                    return;
                }
                self.busy = true;
                sched.schedule(STEP_NS, Ev::Fdc(FdcOp::StepDo { update, verify, head_load }));
            }
            FdcOp::StepDo { update, verify, head_load } => {
                if self.step_dir_in {
                    self.drive.seek_to(self.drive.track as i32 + 1);
                    if update {
                        self.track = self.track.wrapping_add(1);
                    }
                } else {
                    self.drive.seek_to(self.drive.track as i32 - 1);
                    if update {
                        self.track = self.track.wrapping_sub(1);
                    }
                }
                if verify && self.drive.loaded() && self.track as usize != self.drive.track {
                    self.seek_error = true;
                }
                self.head_loaded = head_load;
                self.raise_interrupt();
                self.busy = false;
            }
            FdcOp::Sector { read, side } => {
                self.start_sector(read, side);
                if !self.busy {
                    let refused = self.not_ready() || (!read && self.drive.write_protected());
                    self.nothing_to_transfer(refused, sched);
                }
            }
            FdcOp::SearchEnds { search } => {
                if search == self.search {
                    self.busy = false;
                    self.raise_interrupt();
                }
            }
            FdcOp::WriteTrack => {
                if !self.not_ready() && !self.drive.write_protected() {
                    self.wt_buf.clear();
                    self.wt_side = self.side_select;
                    self.busy = true;
                    self.drq = true;
                    self.drq_counter = 16;
                } else {
                    self.busy = false;
                    self.raise_interrupt();
                }
            }
        }
    }

    fn start_sector(&mut self, read: bool, side: bool) {
        let cyl = self.drive.track;
        let head = side as usize;
        self.buf_target = None;
        let (count, ok_format, ok_density) = match self.drive.disk.as_ref().and_then(|d| d.track(cyl, head)) {
            Some(t) => {
                let fm = t.mode == Mode::Fm500;
                let mfm = t.mode == Mode::Mfm500;
                (t.sectors.len(), fm || mfm, fm == !self.double_density)
            }
            None => (0, true, true),
        };
        self.rnf = self.track as usize != cyl || self.sector as usize > count || self.sector == 0;
        if !ok_format || !ok_density {
            self.crc_error = true;
        }
        let wp = !read && self.drive.write_protected();
        if !self.not_ready() && !self.rnf && !self.crc_error && !wp {
            let disk = self.drive.disk.as_mut().unwrap();
            let t = disk.track(cyl, head).unwrap();
            match t.find(self.sector) {
                Some(si) => {
                    self.buf = t.sectors[si].data.clone();
                    self.buf_target = if read { None } else { Some((cyl, head, si)) };
                    self.buf_pos = 0;
                    self.busy = true;
                    self.drq = true;
                    self.drq_counter = 16;
                }
                None => {
                    self.rnf = true;
                    self.busy = false;
                }
            }
        } else {
            self.busy = false;
        }
    }

    fn finish_transfer(&mut self) {
        if let Some((c, h, s)) = self.buf_target.take() {
            if let Some(d) = self.drive.disk.as_mut() {
                if let Some(t) = d.track_mut(c, h) {
                    let n = t.sectors[s].data.len().min(self.buf.len());
                    t.sectors[s].data[..n].copy_from_slice(&self.buf[..n]);
                    d.modified = true;
                }
            }
        }
        self.drq = false;
        self.busy = false;
        self.buf_pos = 0;
        if let Some((read, side)) = self.multi {
            // Multiple records: go on with the next sector until there is none
            // (the command then ends with Record Not Found, as on the WD179x).
            if !self.abort {
                self.sector = self.sector.wrapping_add(1);
                self.start_sector(read, side);
                if self.busy {
                    return;
                }
                self.multi = None;
                self.raise_interrupt();
                return;
            }
            self.multi = None;
        }
        self.raise_interrupt();
    }

    /// Read Address: the next ID field (track, side, sector, length, CRC) as
    /// six data bytes; the track address goes into the sector register.
    fn read_address(&mut self, side: bool) {
        let cyl = self.drive.track;
        let id = self.drive.disk.as_ref().and_then(|d| d.track(cyl, side as usize)).and_then(|t| t.sectors.first()).map(|s| (s.c, s.h, s.r, s.n));
        self.rnf = false;
        self.crc_error = false;
        match id {
            Some((c, h, r, n)) if !self.not_ready() => {
                let crc = crc16_ccitt(&[0xa1, 0xa1, 0xa1, 0xfe, c, h, r, n]);
                self.buf = vec![c, h, r, n, (crc >> 8) as u8, crc as u8];
                self.sector = c;
                self.buf_target = None;
                self.buf_pos = 0;
                self.busy = true;
                self.drq = true;
                self.drq_counter = 16;
            }
            _ => {
                self.rnf = true;
                self.busy = false;
            }
        }
    }

    /// Read Track: the raw bytes of the track as the controller would see them
    /// (MFM-style gaps, sync, address marks, ID and data fields with CRCs).
    fn read_track(&mut self, side: bool) {
        let cyl = self.drive.track;
        let Some(t) = self.drive.disk.as_ref().and_then(|d| d.track(cyl, side as usize)) else {
            self.busy = false;
            return;
        };
        let mfm = t.mode != Mode::Fm500;
        let (gap, sync, sync_n) = if mfm { (0x4e, 0x00, 12) } else { (0xff, 0x00, 6) };
        let mut b = Vec::new();
        b.extend(std::iter::repeat_n(gap, if mfm { 80 } else { 40 }));
        for s in &t.sectors {
            b.extend(std::iter::repeat_n(sync, sync_n));
            let mut id = vec![0xfe, s.c, s.h, s.r, s.n];
            let crc = crc16_ccitt(&[&[0xa1, 0xa1, 0xa1][..], &id[..]].concat());
            id.extend([(crc >> 8) as u8, crc as u8]);
            if mfm {
                b.extend([0xa1, 0xa1, 0xa1]);
            }
            b.extend(&id);
            b.extend(std::iter::repeat_n(gap, 22));
            b.extend(std::iter::repeat_n(sync, sync_n));
            let mut data = vec![if s.deleted { 0xf8 } else { 0xfb }];
            data.extend(&s.data);
            let crc = crc16_ccitt(&[&[0xa1, 0xa1, 0xa1][..], &data[..]].concat());
            data.extend([(crc >> 8) as u8, crc as u8]);
            if mfm {
                b.extend([0xa1, 0xa1, 0xa1]);
            }
            b.extend(&data);
            b.extend(std::iter::repeat_n(gap, if mfm { 54 } else { 27 }));
        }
        self.buf = b;
        self.buf_target = None;
        self.buf_pos = 0;
        self.busy = true;
        self.drq = true;
        self.drq_counter = 16;
    }

    /// Parse the raw track image the IOP sent during Write Track and format the track.
    fn finish_write_track(&mut self) {
        let b = std::mem::take(&mut self.wt_buf);
        let mut sector_size = 0usize;
        let mut ids: Vec<u8> = Vec::new();
        let mut i = 0;
        let mut seen_index = false;
        while i < b.len() {
            match b[i] {
                0xfc => seen_index = true,
                0xfe if seen_index && i + 4 < b.len() => {
                    let n = b[i + 4];
                    sector_size = 128usize << (n & 3);
                    ids.push(b[i + 3]);
                    i += 4;
                }
                _ => {}
            }
            i += 1;
        }
        ids.sort_unstable();
        let count = ids.len();
        let mode = if self.double_density { Mode::Mfm500 } else { Mode::Fm500 };
        let cyl = self.track as usize;
        let head = self.wt_side as usize;
        if count > 0 {
            if let Some(d) = self.drive.disk.as_mut() {
                d.set_track(cyl, head, Track::formatted(mode, cyl as u8, head as u8, count, sector_size, 0));
            }
        }
        self.drq = false;
        self.busy = false;
        self.raise_interrupt();
    }

    /// Periodic index pulse generation.
    pub fn index_event(&mut self, sched: &mut Scheduler<Ev>) {
        if self.drive.select && self.drive.loaded() && !self.drive.index {
            self.drive.index = true;
            sched.schedule(INDEX_DURATION_NS, Ev::FloppyIndex);
        } else {
            self.drive.index = false;
            sched.schedule(INDEX_INTERVAL_NS, Ev::FloppyIndex);
        }
    }
}

/// CRC-16/CCITT (polynomial 0x1021, preset 0xFFFF) as the WD179x computes it.
fn crc16_ccitt(bytes: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &b in bytes {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A controller with a new floppy of `sides` sides in its enabled drive.
    fn with_new_floppy(sides: usize) -> (Fdc, Scheduler<Ev>) {
        let (mut fdc, mut sched) = (Fdc::new(), Scheduler::new());
        fdc.drive.disk = Some(FloppyImage::unformatted(Path::new("/nonexistent/new.imd"), 77, sides));
        fdc.write_port(0xe8, 0x05, &mut sched);
        run(&mut fdc, &mut sched, 100_000_000);
        fdc.irq_edge = false;
        (fdc, sched)
    }

    fn run(fdc: &mut Fdc, sched: &mut Scheduler<Ev>, ns: u64) {
        for _ in 0..ns / 100_000 {
            sched.advance(100_000);
            while let Some((ev, _)) = sched.pop_due() {
                match ev {
                    Ev::Fdc(op) => fdc.event(op, sched),
                    Ev::FdcIndexReset => fdc.index_reset_done(),
                    _ => {}
                }
            }
        }
    }

    /// Services' Format Diskette reads sector 1 first, and waited forever: the
    /// interrupt never came, and one that comes while the IOP is still setting
    /// up is dropped.
    #[test]
    fn a_read_of_an_unformatted_floppy_ends_when_the_controller_stops_searching() {
        for command in [0x88, C_READ_ADDRESS << 4, C_READ_TRACK << 4] {
            let (mut fdc, mut sched) = with_new_floppy(2);
            fdc.write_port(0x86, 1, &mut sched);
            fdc.write_port(0x84, command, &mut sched);
            run(&mut fdc, &mut sched, 1_000_000);
            assert!(!fdc.irq_edge, "{command:02x} is still searching");
            run(&mut fdc, &mut sched, SEARCH_NS);
            assert!(fdc.irq_edge, "{command:02x} is over");
            let status = fdc.read_port(0x84, false);
            assert_eq!(status & 0x01, 0, "{command:02x} is not busy");
            if command != C_READ_TRACK << 4 {
                assert_eq!(status & 0x10, 0x10, "{command:02x}: record not found");
            }
        }
    }

    #[test]
    fn a_search_that_was_interrupted_does_not_end_the_next_command() {
        let (mut fdc, mut sched) = with_new_floppy(2);
        fdc.write_port(0x86, 1, &mut sched);
        fdc.write_port(0x84, 0x88, &mut sched);
        run(&mut fdc, &mut sched, SEARCH_NS / 2);
        fdc.write_port(0x84, C_FORCE_INT << 4, &mut sched);
        fdc.write_port(0x84, 0x88, &mut sched);
        run(&mut fdc, &mut sched, SEARCH_NS * 3 / 4);
        assert!(!fdc.irq_edge);
        run(&mut fdc, &mut sched, SEARCH_NS / 2);
        assert!(fdc.irq_edge);
    }

    #[test]
    fn a_write_protected_floppy_refuses_to_be_formatted_at_once() {
        let (mut fdc, mut sched) = with_new_floppy(2);
        fdc.drive.disk.as_mut().unwrap().write_protected = true;
        fdc.write_port(0x84, C_WRITE_TRACK << 4, &mut sched);
        run(&mut fdc, &mut sched, 1_000_000);
        assert!(fdc.irq_edge);
        assert_eq!(fdc.read_port(0x84, false) & 0x41, 0x40);
    }

    /// The software asks the drive before it formats the second side.
    #[test]
    fn a_new_floppy_shows_the_8010_how_many_sides_it_has() {
        for (sides, two_sided) in [(1, 0), (2, 0x20)] {
            let (mut fdc, _) = with_new_floppy(sides);
            assert_eq!(fdc.read_port(0xe8, false) & 0x20, two_sided);
        }
    }
}
