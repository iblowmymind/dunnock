//! Intel 8272A floppy disk controller (ports 0x50 MSR, 0x52 data, 0x54 DMA
//! data; INT -> slave 8259 IR4, edge-detected by the board glue).
//!
//! Three-phase protocol (command bytes in, execution, result bytes out) over
//! the sector-level [`FloppyImage`].  Only drive 0 exists on the 6085 FDC
//! (PFloppy.ASM:990); other unit selects behave as empty drives.
//!
//! # Behaviour carried over from Doovke
//! * **Empty drive = stall.**  A media-requiring command on an empty drive
//!   never completes: no INT, no result, MSR reads CB only, until an FDC
//!   reset.  The IOP's software timeout then reports notReady, which is how
//!   Pilot notices a disk change.  (A present but unformatted track instead
//!   gives the missing-address-mark result.)
//! * Read Data selects the track by the command's C (not the head position),
//!   gathers sectors R..EOT by their ID R field (missing ones skipped), then
//!   for a multi-track (MT) read sectors 1..EOT of the other head, and hands
//!   the whole buffer to DMA at once.  The result C/H/R is the sector after
//!   the last one transferred, with MT/non-MT end-of-track rollover rules.
//! * Read ID reports C = present cylinder, R = 1, N from the track.
//! * Sense Interrupt Status after reset returns 0xC0|drive for each of the
//!   four drives in turn; with nothing pending it returns the single byte
//!   0x80.  Seek/Recalibrate complete immediately and interrupt.
//! * ST3 always reports Ready (the drive's RDY line is unconnected on this
//!   board); [`I8272::st3_ready_needs_media`] restores media gating.
//! * Sense-type and invalid commands do not interrupt.  NDM is never set.
//!
//! # Additions
//! Doovke answers Write Data and Format Track as invalid commands.  Here they
//! are implemented (Write Data with write-protect -> ST1.NW, Format Track
//! building a fresh track of SC sectors from the DMA-supplied C/H/R/N
//! IDs), and so are the rest of the 8272's data commands: Read Deleted
//! Data and the deleted-mark handling of Read Data (control mark, SK),
//! Write Deleted Data, Read Track and the three Scans.
//!
//! # DMA
//! On the board the FDC is serviced by 80186 DMA channel 0, with DACK'
//! counting 80186 timer 1.  The chip hands whole transfers to an [`FdcDma`]
//! implementation passed to [`I8272::write_data`] (the command executes on
//! its last parameter byte).  With `None` the execution phase is left for
//! programmed I/O through ports 0x52/0x54 and ended by the last byte or
//! [`I8272::terminal_count`].

use crate::host::media::floppy::{FloppyImage, Mode, Sector, Track};

/// The machine side of the FDC's DMA channel.
///
/// Doovke's implementation (DoveIOPIO, `_fdc.DmaOut`) for reads: destination
/// = PCB 0xC4 | (PCB 0xC6 & 0xF) << 16, count = PCB 0xC8; copy
/// `min(count, len)` bytes (all of them if count is 0) into IOP memory,
/// advance 0xC4/0xC6 by that amount, decrement 0xC8 (to 0 if exhausted),
/// pulse timer 1 once per byte, and if the count was exhausted force timer 1
/// to its terminal count (the driver reads it as the residual).  Doovke has
/// no write path; the natural counterpart reads from the channel 0 source
/// pointer (PCB 0xC0 | (0xC2 & 0xF) << 16) with the same count/timer rules.
pub trait FdcDma {
    /// Disk -> memory.  Returns the bytes taken; 0 means all of them.
    fn disk_to_memory(&mut self, data: &[u8]) -> usize;
    /// Memory -> disk (Write Data, Format Track).  Fill `buf` as far as the
    /// DMA count allows and return the bytes supplied; sectors past that
    /// point are left unwritten.
    fn memory_to_disk(&mut self, buf: &mut [u8]) -> usize;
}

// Main status register.
pub const MSR_RQM: u8 = 0x80;
pub const MSR_DIO: u8 = 0x40;
pub const MSR_NDM: u8 = 0x20;
pub const MSR_CB: u8 = 0x10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Command,
    Execution,
    /// The transfer is done but the drive is still turning: the result and
    /// interrupt come when the real drive would have finished.
    Waiting,
    Result,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExecKind {
    Read,
    Write,
    Format,
    Scan(ScanKind),
}

/// What a Scan looks for: each disk byte against the processor's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanKind {
    Equal,
    LowOrEqual,
    HighOrEqual,
}

impl ScanKind {
    fn satisfied(self, disk: u8, cpu: u8) -> bool {
        disk == 0xFF
            || cpu == 0xFF
            || match self {
                ScanKind::Equal => disk == cpu,
                ScanKind::LowOrEqual => disk <= cpu,
                ScanKind::HighOrEqual => disk >= cpu,
            }
    }
}

// Status register 1 and 2 bits.
const ST1_ND: u8 = 0x04;
const ST2_CM: u8 = 0x40;
const ST2_SH: u8 = 0x08;
const ST2_SN: u8 = 0x04;

/// Gather the data of sectors `range` of `track` for a read into `out`,
/// noting after each sector the bytes so far and the sectors passed
/// (`marks`).  A sector whose data mark is not the one the command reads
/// (`deleted`) is passed over with `skip`, else read and the read stops
/// there.  Returns whether such a sector was met (CM).
fn gather(track: &Track, range: std::ops::RangeInclusive<u32>, deleted: bool, skip: bool, out: &mut Vec<u8>, marks: &mut Vec<(usize, u32)>) -> bool {
    let mut met = false;
    for rr in range {
        let Some(i) = u8::try_from(rr).ok().and_then(|rr| track.find(rr)) else { continue };
        let s = &track.sectors[i];
        let passed = marks.last().map_or(0, |m| m.1) + 1;
        let other_mark = s.deleted != deleted;
        met |= other_mark;
        if !(other_mark && skip) {
            out.extend_from_slice(&s.data);
        }
        marks.push((out.len(), passed));
        if other_mark && !skip {
            break;
        }
    }
    met
}

/// The track at (c, h) as the controller sees it at the selected data rate:
/// one recorded at 500 kb/s reads only at 500 kb/s, and any other only at
/// 250 kb/s; at the wrong rate no address mark is found. More than 6 KB of
/// data is a 500 kb/s track whatever its image says.
fn rated(disk: &FloppyImage, c: usize, h: usize, high_rate: bool) -> Option<&Track> {
    let t = disk.track(c, h)?;
    let bytes: usize = t.sectors.iter().map(|s| s.data.len()).sum();
    let high = bytes > 6144 || matches!(t.mode, Mode::Mfm500 | Mode::Fm500);
    (high == high_rate).then_some(t)
}

pub struct I8272 {
    /// Bytes transferred by Read/Write data commands (for performance reports).
    pub bytes_moved: u64,
    /// Data rate selected by the IOP control register (b3 = 0): 500 kb/s for
    /// high-density (1.2 MB) media; otherwise 250 kb/s for 360 KB media.
    pub high_rate: bool,
    /// Take as long as a real drive (seeks, rotation, transfer); false runs
    /// every command instantly.
    pub timed: bool,
    /// Emulated time, as of the last `poll`.
    now_ns: u64,
    /// When a waiting command (or a seek) completes.
    due_ns: Option<u64>,
    /// The pending completion is a seek's (an interrupt only).
    due_is_seek: bool,
    phase: Phase,
    cmd: [u8; 9],
    cmd_len: usize,
    cmd_idx: usize,
    result: [u8; 7],
    res_len: usize,
    res_idx: usize,

    int: bool,
    present_cyl: u8,
    st0: u8,
    /// Per drive: the status Sense Interrupt Status reports next (a reset
    /// leaves a ready change, C0h + unit, on every drive; a finished seek or
    /// recalibrate replaces its drive's with seek end).
    pending: [Option<u8>; 4],
    /// Log the results of transfer commands (DUNNOCK_FDC_LOG).
    pub log: bool,
    /// The last command executed (for logging).
    last_cmd: [u8; 9],
    last_cmd_len: usize,
    no_media: bool,
    srt_hut: u8,
    hlt_nd: u8,

    // Execution phase.
    exec_kind: ExecKind,
    exec: Vec<u8>,
    exec_idx: usize,
    pend_c: u8,
    pend_h: u8,
    pend_r: u8,
    pend_n: u8,
    pend_eot: u8,
    pend_unit: u8,
    pend_mt: bool,
    /// Write Deleted Data: sectors written get the deleted mark.
    pend_deleted: bool,
    /// Scan: the sector step (STP).
    pend_step: u8,
    /// Result ST1/ST2 bits the execution found (ND, CM, SH, SN).
    exec_st1: u8,
    exec_st2: u8,
    /// After each sector of the transfer: bytes so far, sectors passed.
    exec_marks: Vec<(usize, u32)>,

    /// The diskette in drive 0, if any.
    pub disk: Option<FloppyImage>,
    /// Gate ST3.Ready on media presence (Doovke's DOVE_ST3_MEDIA=1).
    pub st3_ready_needs_media: bool,

    /// Diagnostics.
    pub command_count: u64,
    pub no_media_stalls: u64,
    pub reset_count: u64,
}

impl Default for I8272 {
    fn default() -> Self {
        Self::new()
    }
}

fn command_bytes(op: u8) -> usize {
    match op & 0x1F {
        0x02 | 0x05 | 0x06 | 0x09 | 0x0C | 0x11 | 0x19 | 0x1D => 9,
        0x03 | 0x0F => 3,
        0x04 | 0x07 | 0x0A => 2,
        0x0D => 6,
        _ => 1,
    }
}

fn needs_media(op: u8) -> bool {
    matches!(op, 0x02 | 0x05 | 0x06 | 0x09 | 0x0A | 0x0C | 0x0D | 0x11 | 0x19 | 0x1D)
}

fn size_code(bytes: usize) -> u8 {
    match bytes {
        128 => 0,
        256 => 1,
        1024 => 3,
        2048 => 4,
        _ => 2,
    }
}

/// Sector R numbers a Read/Write covers on one head: `first..=last`, or just
/// `first` if `last < first`.
fn sector_range(first: u8, last: u8) -> std::ops::RangeInclusive<u32> {
    let count = if last >= first { (last - first) as u32 + 1 } else { 1 };
    first as u32..=first as u32 + count - 1
}

impl I8272 {
    /// Powers up idle (RQM, no INT); the boot driver pulses the reset line
    /// when it wants the post-reset drive senses.
    /// A controller whose drive takes real time (`timed`) or none.
    pub fn with_timing(timed: bool) -> I8272 {
        I8272 { timed, ..I8272::new() }
    }

    pub fn new() -> I8272 {
        I8272 {
            high_rate: false,
            timed: false,
            now_ns: 0,
            due_ns: None,
            due_is_seek: false,
            bytes_moved: 0,
            phase: Phase::Command,
            cmd: [0; 9],
            cmd_len: 0,
            cmd_idx: 0,
            result: [0; 7],
            res_len: 0,
            res_idx: 0,
            int: false,
            present_cyl: 0,
            st0: 0,
            pending: [None; 4],
            last_cmd: [0; 9],
            log: std::env::var_os("DUNNOCK_FDC_LOG").is_some(),
            last_cmd_len: 0,
            no_media: false,
            srt_hut: 0,
            hlt_nd: 0,
            exec_kind: ExecKind::Read,
            exec: Vec::with_capacity(2 * 18 * 512),
            exec_idx: 0,
            pend_c: 0,
            pend_h: 0,
            pend_r: 0,
            pend_n: 0,
            pend_eot: 0,
            pend_unit: 0,
            pend_mt: false,
            pend_deleted: false,
            pend_step: 1,
            exec_st1: 0,
            exec_st2: 0,
            exec_marks: Vec::new(),
            disk: None,
            st3_ready_needs_media: false,
            command_count: 0,
            no_media_stalls: 0,
            reset_count: 0,
        }
    }

    /// The reset line going active: INT drops and stays low until the
    /// release, whose drive-status interrupt is then a fresh edge.
    pub fn assert_reset(&mut self) {
        self.int = false;
        self.due_ns = None;
    }

    /// Hardware reset (release edge of WriteResetReg bit 2): idle, present
    /// cylinder 0, four pending drive-status senses, INT asserted.  Specify
    /// parameters survive.
    pub fn reset(&mut self) {
        self.reset_count += 1;
        self.no_media = false;
        self.phase = Phase::Command;
        self.cmd_idx = 0;
        self.cmd_len = 0;
        self.res_idx = 0;
        self.res_len = 0;
        self.exec.clear();
        self.exec_idx = 0;
        self.present_cyl = 0;
        self.pending = [Some(0xC0), Some(0xC1), Some(0xC2), Some(0xC3)];
        self.due_ns = None;
        self.int = true;
    }

    /// The INT pin (slave 8259 IR4; raise on its rising edge).
    /// The last command's bytes and its result bytes (for logging).
    pub fn last_command(&self) -> (&[u8], &[u8]) {
        (&self.last_cmd[..self.last_cmd_len.min(9)], &self.result[..self.res_len.min(7)])
    }

    pub fn interrupt(&self) -> bool {
        self.int
    }

    /// Insert (Some) or eject (None) the diskette, returning the old one.
    pub fn set_disk(&mut self, disk: Option<FloppyImage>) -> Option<FloppyImage> {
        std::mem::replace(&mut self.disk, disk)
    }

    /// The diskette in the drive.
    pub fn disk_mut(&mut self) -> Option<&mut FloppyImage> {
        self.disk.as_mut()
    }

    pub fn disk(&self) -> Option<&FloppyImage> {
        self.disk.as_ref()
    }

    fn has_media(&self, unit: u8) -> bool {
        unit == 0 && self.disk.is_some()
    }

    /// Specify parameters (SRT/HUT, HLT/ND) as last programmed.
    pub fn specify(&self) -> (u8, u8) {
        (self.srt_hut, self.hlt_nd)
    }

    pub fn present_cylinder(&self) -> u8 {
        self.present_cyl
    }

    // ---- Registers ----

    /// Main status register (port 0x50).
    pub fn read_main_status(&self) -> u8 {
        if self.no_media {
            return MSR_CB;
        }
        match self.phase {
            Phase::Result => MSR_RQM | MSR_DIO | MSR_CB,
            Phase::Waiting => MSR_CB,
            Phase::Command if self.due_is_seek && self.due_ns.is_some() => MSR_RQM | 0x01, // drive 0 seeking
            Phase::Execution if self.exec_kind == ExecKind::Read => MSR_RQM | MSR_DIO | MSR_CB,
            Phase::Execution => MSR_RQM | MSR_CB,
            Phase::Command if self.cmd_idx > 0 => MSR_RQM | MSR_CB,
            Phase::Command => MSR_RQM,
        }
    }

    /// Data register read (port 0x52): a result byte, or an execution byte
    /// in programmed-I/O mode.
    pub fn read_data(&mut self) -> u8 {
        match self.phase {
            Phase::Result => {
                if self.res_idx == 0 {
                    self.int = false;
                }
                let b = self.result[self.res_idx];
                self.res_idx += 1;
                if self.res_idx >= self.res_len {
                    self.go_idle();
                }
                b
            }
            Phase::Execution => self.read_dma_data(),
            Phase::Command | Phase::Waiting => 0xFF,
        }
    }

    /// DMA data port read (0x54): next execution-phase byte of a read.
    pub fn read_dma_data(&mut self) -> u8 {
        if self.phase != Phase::Execution || self.no_media || self.exec_kind != ExecKind::Read {
            return 0xFF;
        }
        let b = self.exec.get(self.exec_idx).copied().unwrap_or(0);
        self.exec_idx += 1;
        if self.exec_idx >= self.exec.len() {
            let n = self.exec_idx;
            self.finish_read(n);
        }
        b
    }

    /// DMA data port write (0x54): next execution-phase byte of a write or
    /// format in programmed-I/O mode.
    pub fn write_dma_data(&mut self, v: u8) {
        if self.phase != Phase::Execution || self.no_media || self.exec_kind == ExecKind::Read {
            return;
        }
        if let Some(slot) = self.exec.get_mut(self.exec_idx) {
            *slot = v;
        }
        self.exec_idx += 1;
        if self.exec_idx >= self.exec.len() {
            let n = self.exec_idx;
            self.finish_to_disk(n);
        }
    }

    /// Terminal count: end the current transfer where it stands.
    pub fn terminal_count(&mut self) {
        if self.phase != Phase::Execution || self.no_media {
            return;
        }
        let n = self.exec_idx;
        match self.exec_kind {
            ExecKind::Read => self.finish_read(n),
            _ => self.finish_to_disk(n),
        }
    }

    /// Data register write (port 0x52).  Command bytes are accepted only in
    /// the command phase (execution-phase bytes for programmed-I/O writes go
    /// to the same place); the command runs on its last byte, using `dma`
    /// for its data transfer if given.
    pub fn write_data(&mut self, v: u8, dma: Option<&mut dyn FdcDma>) {
        match self.phase {
            Phase::Command => {}
            Phase::Execution => return self.write_dma_data(v),
            Phase::Result | Phase::Waiting => return,
        }
        if self.cmd_idx == 0 {
            self.cmd[0] = v;
            self.cmd_len = command_bytes(v);
            self.cmd_idx = 1;
        } else if self.cmd_idx < self.cmd.len() {
            self.cmd[self.cmd_idx] = v;
            self.cmd_idx += 1;
        }
        if self.cmd_idx >= self.cmd_len {
            self.execute(dma);
        }
    }

    // ---- Execution ----

    fn execute(&mut self, dma: Option<&mut dyn FdcDma>) {
        let op = self.cmd[0] & 0x1F;
        self.command_count += 1;
        self.last_cmd = self.cmd;
        self.last_cmd_len = self.cmd_len;
        let unit = self.cmd[1] & 3;
        let head = (self.cmd[1] >> 2) & 1;

        if needs_media(op) && !self.has_media(unit) {
            self.no_media_stalls += 1;
            self.no_media = true;
            self.phase = Phase::Execution;
            self.exec.clear();
            self.exec_idx = 0;
            return;
        }

        match op {
            0x03 => {
                self.srt_hut = self.cmd[1];
                self.hlt_nd = self.cmd[2];
                self.go_idle();
            }
            0x07 => {
                let steps = self.present_cyl as u64;
                self.present_cyl = 0;
                self.st0 = 0x20 | unit;
                self.seek_done(steps);
                self.go_idle();
            }
            0x0F => {
                let steps = (self.present_cyl as i32 - self.cmd[2] as i32).unsigned_abs() as u64;
                self.present_cyl = self.cmd[2];
                self.st0 = 0x20 | (head << 2) | unit;
                self.seek_done(steps);
                self.go_idle();
            }
            0x08 => {
                self.int = false;
                if let Some(unit) = (0..4).find(|&u| self.pending[u].is_some()) {
                    self.result[0] = self.pending[unit].take().unwrap();
                    self.result[1] = if unit == 0 { self.present_cyl } else { 0 };
                    self.start_result(2);
                } else {
                    self.result[0] = 0x80;
                    self.start_result(1);
                }
            }
            0x04 => {
                self.result[0] = self.st3(unit, head);
                self.start_result(1);
            }
            0x0A => self.read_id(unit, head),
            0x06 => self.read_sectors(unit, head, false, dma),
            0x0C => self.read_sectors(unit, head, true, dma),
            0x02 => self.read_track(unit, head, dma),
            0x05 => self.write_sectors(unit, head, false, dma),
            0x09 => self.write_sectors(unit, head, true, dma),
            0x11 => self.scan(unit, head, ScanKind::Equal, dma),
            0x19 => self.scan(unit, head, ScanKind::LowOrEqual, dma),
            0x1D => self.scan(unit, head, ScanKind::HighOrEqual, dma),
            0x0D => self.format_track(unit, head, dma),
            _ => {
                self.st0 = 0x80;
                self.result[0] = 0x80;
                self.start_result(1);
            }
        }
    }

    fn st3(&self, unit: u8, head: u8) -> u8 {
        let disk = if unit == 0 { self.disk.as_ref() } else { None };
        let mut s = (head << 2) | unit | 0x08; // TwoSided
        if !self.st3_ready_needs_media || disk.is_some() {
            s |= 0x20;
        }
        if self.present_cyl == 0 {
            s |= 0x10;
        }
        if disk.is_some_and(|d| d.write_protected) {
            s |= 0x40;
        }
        s
    }

    fn read_id(&mut self, unit: u8, head: u8) {
        let n = self
            .disk
            .as_ref()
            .and_then(|d| rated(d, self.present_cyl as usize, head as usize, self.high_rate))
            .map(|t| t.sectors.first().map_or(2, |s| size_code(s.data.len())));
        self.st0 = (if n.is_some() { 0 } else { 0x40 }) | (head << 2) | unit;
        self.result = [
            self.st0,
            if n.is_some() { 0 } else { 0x01 },
            0,
            self.present_cyl,
            head,
            1,
            n.unwrap_or(2),
        ];
        self.complete(0);
    }

    /// Latch the Read/Write command parameters.
    fn latch_rw(&mut self, unit: u8, head: u8) {
        self.pend_c = self.cmd[2];
        self.pend_h = head;
        self.pend_r = self.cmd[4];
        self.pend_n = self.cmd[5];
        self.pend_eot = self.cmd[6];
        self.pend_unit = unit;
        self.pend_mt = self.cmd[0] & 0x80 != 0;
        self.pend_deleted = false;
        self.exec_st1 = 0;
        self.exec_st2 = 0;
        self.exec_marks.clear();
    }

    /// Abnormal termination with the command's C/H/R/N.
    fn abnormal(&mut self, st1: u8) {
        self.st0 = 0x40 | (self.pend_h << 2) | self.pend_unit;
        self.set_rw_result(st1, self.pend_c, self.pend_h, self.pend_r);
        self.complete(usize::MAX);
    }

    /// Read Data or Read Deleted Data (`deleted`): the sectors R..EOT, then
    /// with MT those of the other head.  A sector with the other data mark
    /// sets CM and ends the read after it, or with SK is passed over.
    fn read_sectors(&mut self, unit: u8, head: u8, deleted: bool, dma: Option<&mut dyn FdcDma>) {
        self.latch_rw(unit, head);
        let skip = self.cmd[0] & 0x20 != 0;
        let (c, r, eot) = (self.pend_c as usize, self.pend_r, self.pend_eot);
        let Some(disk) = self.disk.as_ref() else { return };
        let Some(track) = rated(disk, c, head as usize, self.high_rate) else {
            return self.abnormal(0x01); // missing address mark
        };
        self.exec.clear();
        let mut met = gather(track, sector_range(r, eot), deleted, skip, &mut self.exec, &mut self.exec_marks);
        if self.pend_mt && !(met && !skip) {
            if let Some(other) = rated(disk, c, (head ^ 1) as usize, self.high_rate) {
                met |= gather(other, sector_range(1, eot), deleted, skip, &mut self.exec, &mut self.exec_marks);
            }
        }
        if met {
            self.exec_st2 = ST2_CM;
        }
        self.start_read(dma);
    }

    /// Read Track: from the index, the first EOT sectors in the order they
    /// lie, whatever their R; ND if none of their IDs matched R.
    fn read_track(&mut self, unit: u8, head: u8, dma: Option<&mut dyn FdcDma>) {
        self.latch_rw(unit, head);
        self.pend_mt = false;
        let Some(disk) = self.disk.as_ref() else { return };
        let Some(track) = rated(disk, self.pend_c as usize, head as usize, self.high_rate) else {
            return self.abnormal(0x01);
        };
        self.exec.clear();
        let mut matched = false;
        for (k, s) in track.sectors.iter().take(self.pend_eot.max(1) as usize).enumerate() {
            matched |= s.r == self.pend_r;
            self.exec.extend_from_slice(&s.data);
            self.exec_marks.push((self.exec.len(), k as u32 + 1));
        }
        if !matched {
            self.exec_st1 = ST1_ND;
        }
        self.start_read(dma);
    }

    /// Hand a gathered read to DMA, or leave it for programmed I/O.
    fn start_read(&mut self, dma: Option<&mut dyn FdcDma>) {
        self.exec_kind = ExecKind::Read;
        self.exec_idx = 0;
        self.phase = Phase::Execution;
        if let Some(dma) = dma {
            let sent = dma.disk_to_memory(&self.exec);
            let sent = if sent > 0 { sent } else { self.exec.len() };
            self.bytes_moved += sent as u64;
            self.finish_read(sent);
        }
    }

    /// End of a Read: result C/H/R is the sector after the last one passed.
    fn finish_read(&mut self, bytes: usize) {
        let secs = self.exec_marks.iter().find(|m| m.0 >= bytes.max(1)).or(self.exec_marks.last()).map_or(1, |m| m.1 as usize);
        let (c, h, r) = self.next_chr_after(secs);
        self.st0 = (self.pend_h << 2) | self.pend_unit;
        self.set_rw_result(self.exec_st1, c, h, r);
        self.exec.clear();
        self.exec_idx = 0;
        self.complete(bytes);
    }

    fn next_chr(&self, bytes: usize) -> (u8, u8, u8) {
        let sec_bytes = 128usize << (self.pend_n & 7);
        self.next_chr_after(bytes.div_ceil(sec_bytes))
    }

    /// C/H/R of the sector `secs` after R (end-of-track rollover by MT).
    fn next_chr_after(&self, secs: usize) -> (u8, u8, u8) {
        let mut rr = self.pend_r as usize + secs.max(1);
        let (mut cc, mut hh) = (self.pend_c, self.pend_h);
        if rr > self.pend_eot as usize {
            rr = 1;
            if self.pend_mt {
                if self.pend_h == 0 {
                    hh = 1;
                } else {
                    hh = 0;
                    cc = cc.wrapping_add(1);
                }
            } else {
                cc = cc.wrapping_add(1);
            }
        }
        (cc, hh, rr as u8)
    }

    fn set_rw_result(&mut self, st1: u8, c: u8, h: u8, r: u8) {
        self.result = [self.st0, st1, self.exec_st2, c, h, r, self.pend_n];
    }

    fn write_protected(&self) -> bool {
        self.disk.as_ref().is_some_and(|d| d.write_protected)
    }

    /// Write Data or Write Deleted Data (`deleted`).
    fn write_sectors(&mut self, unit: u8, head: u8, deleted: bool, dma: Option<&mut dyn FdcDma>) {
        self.latch_rw(unit, head);
        self.pend_deleted = deleted;
        if self.write_protected() {
            return self.abnormal(0x02); // not writable
        }
        let Some(disk) = self.disk.as_ref() else { return };
        let c = self.pend_c as usize;
        let Some(track) = rated(disk, c, head as usize, self.high_rate) else {
            return self.abnormal(0x01);
        };
        // Size the buffer to the sectors that exist.
        let mut total: usize = sector_range(self.pend_r, self.pend_eot)
            .filter_map(|rr| u8::try_from(rr).ok().and_then(|rr| track.find(rr)))
            .map(|i| track.sectors[i].data.len())
            .sum();
        if self.pend_mt {
            if let Some(other) = rated(disk, c, (head ^ 1) as usize, self.high_rate) {
                total += sector_range(1, self.pend_eot)
                    .filter_map(|rr| other.find(rr as u8))
                    .map(|i| other.sectors[i].data.len())
                    .sum::<usize>();
            }
        }
        self.exec.clear();
        self.exec.resize(total, 0);
        self.exec_kind = ExecKind::Write;
        self.exec_idx = 0;
        self.phase = Phase::Execution;
        if let Some(dma) = dma {
            let got = dma.memory_to_disk(&mut self.exec).min(total);
            self.bytes_moved += got as u64;
            self.finish_to_disk(got);
        }
    }

    fn format_track(&mut self, unit: u8, head: u8, dma: Option<&mut dyn FdcDma>) {
        self.pend_unit = unit;
        self.pend_h = head;
        self.pend_n = self.cmd[2];
        if self.write_protected() {
            self.st0 = 0x40 | (head << 2) | unit;
            self.result = [self.st0, 0x02, 0, self.present_cyl, head, 0, self.pend_n];
            return self.complete(0);
        }
        let ids = self.cmd[3] as usize * 4;
        self.exec.clear();
        self.exec.resize(ids, 0);
        self.exec_kind = ExecKind::Format;
        self.exec_idx = 0;
        self.phase = Phase::Execution;
        if let Some(dma) = dma {
            let got = dma.memory_to_disk(&mut self.exec).min(ids);
            self.finish_to_disk(got);
        }
    }

    /// End of a Write Data or Format Track with `bytes` received.
    fn finish_to_disk(&mut self, bytes: usize) {
        let bytes = bytes.min(self.exec.len());
        match self.exec_kind {
            ExecKind::Write => self.commit_write(bytes),
            ExecKind::Format => self.commit_format(bytes),
            ExecKind::Scan(kind) => self.commit_scan(kind, bytes),
            ExecKind::Read => {}
        }
        self.exec.clear();
        self.exec_idx = 0;
        self.complete(bytes);
    }

    fn commit_write(&mut self, bytes: usize) {
        let (c, head) = (self.pend_c as usize, self.pend_h as usize);
        let (r, eot, mt) = (self.pend_r, self.pend_eot, self.pend_mt);
        let mut off = 0;
        let deleted = self.pend_deleted;
        if let Some(disk) = self.disk.as_mut() {
            let mut put = |t: Option<&mut Track>, range: std::ops::RangeInclusive<u32>| {
                let Some(t) = t else { return };
                for rr in range {
                    let Some(i) = u8::try_from(rr).ok().and_then(|rr| t.find(rr)) else { continue };
                    if off >= bytes {
                        return;
                    }
                    let s = &mut t.sectors[i];
                    let n = s.data.len().min(bytes - off);
                    s.data[..n].copy_from_slice(&self.exec[off..off + n]);
                    s.data[n..].fill(0);
                    s.deleted = deleted;
                    s.crc_error = false;
                    off += s.data.len();
                }
            };
            put(disk.track_mut(c, head), sector_range(r, eot));
            if mt {
                put(disk.track_mut(c, head ^ 1), sector_range(1, eot));
            }
            if bytes > 0 {
                disk.modified = true;
            }
        }
        let (cc, hh, rr) = self.next_chr(bytes);
        self.st0 = (self.pend_h << 2) | self.pend_unit;
        self.set_rw_result(0, cc, hh, rr);
    }

    /// Scan Equal, Low or Equal, High or Equal: the processor supplies a
    /// sector's worth of bytes to compare with each of sectors R, R+STP, ...
    /// up to EOT; the scan ends at the first sector that satisfies it (SH
    /// if every byte was equal) or sets SN when none does.
    fn scan(&mut self, unit: u8, head: u8, kind: ScanKind, dma: Option<&mut dyn FdcDma>) {
        self.latch_rw(unit, head);
        self.pend_step = self.cmd[8].clamp(1, 2);
        let Some(disk) = self.disk.as_ref() else { return };
        let Some(track) = rated(disk, self.pend_c as usize, head as usize, self.high_rate) else {
            return self.abnormal(0x01);
        };
        let total: usize = self.scan_sectors(track).map(|i| track.sectors[i].data.len()).sum();
        self.exec.clear();
        self.exec.resize(total, 0xFF);
        self.exec_kind = ExecKind::Scan(kind);
        self.exec_idx = 0;
        self.phase = Phase::Execution;
        if let Some(dma) = dma {
            let got = dma.memory_to_disk(&mut self.exec).min(total);
            self.finish_to_disk(got);
        }
    }

    /// Indexes of the sectors a Scan compares.
    fn scan_sectors<'t>(&self, track: &'t Track) -> impl Iterator<Item = usize> + 't {
        sector_range(self.pend_r, self.pend_eot).step_by(self.pend_step as usize).filter_map(|rr| u8::try_from(rr).ok().and_then(|rr| track.find(rr)))
    }

    fn commit_scan(&mut self, kind: ScanKind, bytes: usize) {
        let mut st2 = ST2_SN;
        let mut r = self.pend_r;
        if let Some(track) = self.disk.as_ref().and_then(|d| rated(d, self.pend_c as usize, self.pend_h as usize, self.high_rate)) {
            let mut off = 0;
            for i in self.scan_sectors(track) {
                let s = &track.sectors[i];
                if off >= bytes {
                    break;
                }
                let cpu = &self.exec[off..(off + s.data.len()).min(bytes)];
                off += s.data.len();
                r = s.r;
                let pairs = || s.data.iter().zip(cpu);
                if pairs().all(|(&d, &c)| kind.satisfied(d, c)) {
                    st2 = if pairs().all(|(&d, &c)| d == c || d == 0xFF || c == 0xFF) { ST2_SH } else { 0 };
                    break;
                }
            }
        }
        self.exec_st2 = st2;
        self.st0 = (self.pend_h << 2) | self.pend_unit;
        self.set_rw_result(0, self.pend_c, self.pend_h, r);
    }

    fn commit_format(&mut self, bytes: usize) {
        let (cyl, head, unit) = (self.present_cyl, self.pend_h, self.pend_unit);
        let fill = self.cmd[5];
        let mfm = self.cmd[0] & 0x40 != 0;
        let mut sectors = Vec::with_capacity(bytes / 4);
        for id in self.exec[..bytes - bytes % 4].as_chunks::<4>().0.iter() {
            sectors.push(Sector {
                c: id[0],
                h: id[1],
                r: id[2],
                n: id[3],
                data: vec![fill; 128usize << (id[3] & 7)],
                deleted: false,
                crc_error: false,
            });
        }
        let last = sectors.last().map_or([cyl, head, 0, self.pend_n], |s| [s.c, s.h, s.r, s.n]);
        let mode = match (mfm, self.high_rate) {
            (true, true) => Mode::Mfm500,
            (true, false) => Mode::Mfm250,
            (false, true) => Mode::Fm500,
            (false, false) => Mode::Fm250,
        };
        if let Some(disk) = self.disk.as_mut() {
            disk.set_track(cyl as usize, head as usize, Track { mode, sectors });
        }
        self.st0 = (head << 2) | unit;
        self.result = [self.st0, 0, 0, last[0], last[1], last[2], last[3]];
    }

    /// Time for one revolution: 300 rpm for 250 kb/s media, 360 rpm for
    /// high-density media at 500 kb/s.
    fn revolution_ns(&self) -> u64 {
        if self.high_rate { 166_666_667 } else { 200_000_000 }
    }

    /// Sectors on the track under the head (for its rotational layout).
    fn sectors_per_track(&self) -> u64 {
        let head = (self.cmd[1] >> 2) & 1;
        self.disk
            .as_ref()
            .and_then(|d| d.track(self.present_cyl as usize, head as usize))
            .map(|t| t.sectors.len() as u64)
            .filter(|&n| n > 0)
            .unwrap_or(if self.high_rate { 15 } else { 9 })
    }

    /// A read, write, format or Read ID has moved its data: give the result
    /// (7 bytes) and interrupt now, or when a real drive would be done.  The
    /// disk turns with emulated time: the command waits for its first
    /// sector (record R) to come under the head, then takes one sector time
    /// per sector moved.  `usize::MAX` = the sector was not found: two
    /// index pulses.  Read ID (`bytes` = 0) waits for the next ID field.
    fn complete(&mut self, bytes: usize) {
        if !self.timed {
            self.int = true;
            return self.start_result(7);
        }
        let rev = self.revolution_ns();
        let spt = self.sectors_per_track();
        let slot = rev / spt;
        let angle = self.now_ns % rev;
        let t = if bytes == usize::MAX {
            2 * rev
        } else if bytes == 0 {
            slot - angle % slot
        } else {
            let op = self.cmd[0] & 0x1F;
            let first = if op == 0x0D { 0 } else { (self.cmd[4].max(1) as u64 - 1) % spt };
            let wait = (first * slot + rev - angle) % rev;
            let size = 128u64 << self.cmd[5].min(3);
            let sectors = (bytes as u64).div_ceil(size).max(1);
            // The last sector's data field ends before its slot does: the
            // gap after it is what lets the next command catch the next
            // sector on the same turn.
            let byte_ns: u64 = if self.high_rate { 16_000 } else { 32_000 };
            let data = (size + 60) * byte_ns; // ID field, gap 2, sync, data, CRC
            wait + if op == 0x0D { rev } else { (sectors - 1) * slot + data.min(slot) }
        };
        self.phase = Phase::Waiting;
        self.due_is_seek = false;
        self.due_ns = Some(self.now_ns + t);
    }

    /// A seek or recalibrate of `steps` cylinders: the interrupt comes after
    /// the steps (SPECIFY's step rate) and the head settling time.
    fn seek_done(&mut self, steps: u64) {
        if !self.timed {
            self.pending[(self.st0 & 3) as usize] = Some(self.st0);
            self.int = true;
            return;
        }
        // SRT is in 1 ms units (16 - SRT) at 500 kb/s, 2 ms at 250 kb/s.
        let srt = (16 - (self.srt_hut >> 4) as u64) * if self.high_rate { 1_000_000 } else { 2_000_000 };
        self.due_is_seek = true;
        self.due_ns = Some(self.now_ns + steps * srt + 15_000_000);
    }

    /// Advance to emulated time `now`; completes a waiting command or seek.
    pub fn poll(&mut self, now: u64) {
        self.now_ns = now;
        if let Some(t) = self.due_ns {
            if now >= t {
                self.due_ns = None;
                if self.due_is_seek {
                    self.pending[(self.st0 & 3) as usize] = Some(self.st0);
                } else if self.phase == Phase::Waiting {
                    self.start_result(7);
                }
                self.int = true;
            }
        }
    }

    fn start_result(&mut self, len: usize) {
        if self.log && matches!(self.last_cmd[0] & 0x1f, 0x05 | 0x06 | 0x0a | 0x0d) {
            eprintln!(
                "FDC {:02x?} at {} kb/s, cylinder {} -> {:02x?}",
                &self.last_cmd[..self.last_cmd_len.min(9)],
                if self.high_rate { 500 } else { 250 },
                self.present_cyl,
                &self.result[..len.min(7)]
            );
        }
        self.res_len = len;
        self.res_idx = 0;
        self.phase = Phase::Result;
    }

    fn go_idle(&mut self) {
        self.phase = Phase::Command;
        self.cmd_idx = 0;
        self.cmd_len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A 40-cylinder, 2-head disk of 9 x 512-byte MFM sectors; each sector
    /// is filled with a byte identifying it.
    fn disk() -> FloppyImage {
        let mut d = FloppyImage::blank(Path::new("/nonexistent/test.imd"), 40);
        for c in 0..40u8 {
            for h in 0..2u8 {
                let mut t = Track::formatted(Mode::Mfm250, c, h, 9, 512, 0);
                for s in t.sectors.iter_mut() {
                    s.data.fill(tag(c, h, s.r));
                }
                d.set_track(c as usize, h as usize, t);
            }
        }
        d.modified = false;
        d
    }

    fn tag(c: u8, h: u8, r: u8) -> u8 {
        c.wrapping_mul(20).wrapping_add(h * 10).wrapping_add(r)
    }

    /// Mock 80186 DMA channel: memory buffer + byte count.
    struct Dma {
        mem: Vec<u8>,
        count: usize,
    }

    impl FdcDma for Dma {
        fn disk_to_memory(&mut self, data: &[u8]) -> usize {
            let n = if self.count > 0 { self.count.min(data.len()) } else { data.len() };
            self.mem.extend_from_slice(&data[..n]);
            self.count -= n.min(self.count);
            n
        }
        fn memory_to_disk(&mut self, buf: &mut [u8]) -> usize {
            let n = self.count.min(buf.len()).min(self.mem.len());
            buf[..n].copy_from_slice(&self.mem[..n]);
            self.mem.drain(..n);
            self.count -= n;
            n
        }
    }

    fn cmd(f: &mut I8272, bytes: &[u8], dma: Option<&mut dyn FdcDma>) {
        let (last, first) = bytes.split_last().unwrap();
        for &b in first {
            assert_ne!(f.read_main_status() & MSR_RQM, 0);
            assert_eq!(f.read_main_status() & MSR_DIO, 0);
            f.write_data(b, None);
        }
        f.write_data(*last, dma);
    }

    fn results(f: &mut I8272) -> Vec<u8> {
        let mut v = Vec::new();
        while f.read_main_status() & (MSR_RQM | MSR_DIO) == (MSR_RQM | MSR_DIO) {
            v.push(f.read_data());
        }
        v
    }

    /// A new floppy has no address marks at either data rate, until the
    /// guest formats it.
    #[test]
    fn an_unformatted_floppy_reads_nothing_until_it_is_formatted() {
        for high_rate in [false, true] {
            let mut f = I8272::new();
            f.high_rate = high_rate;
            f.set_disk(Some(FloppyImage::unformatted(Path::new("/nonexistent/new.imd"), 40, 2)));
            let read = [0x46, 0, 0, 0, 1, 2, 1, 0x1b, 0xff];
            for command in [&[0x4a, 0][..], &read] {
                cmd(&mut f, command, Some(&mut Dma { mem: vec![], count: 512 }));
                assert_eq!(results(&mut f)[..2], [0x40, 0x01], "missing address mark");
            }
            let sectors: u8 = if high_rate { 15 } else { 9 };
            let ids: Vec<u8> = (1..=sectors).flat_map(|r| [0, 0, r, 2]).collect();
            cmd(&mut f, &[0x4d, 0, 2, sectors, 0x54, 0xf6], Some(&mut Dma { count: ids.len(), mem: ids }));
            results(&mut f);
            let mut dma = Dma { mem: vec![], count: 512 };
            cmd(&mut f, &read, Some(&mut dma));
            assert_eq!(results(&mut f)[..2], [0, 0]);
            assert_eq!(dma.mem, [0xf6; 512]);
            let mode = if high_rate { Mode::Mfm500 } else { Mode::Mfm250 };
            assert_eq!(f.disk.as_ref().unwrap().track(0, 0).unwrap().mode, mode, "the image keeps the data rate");
        }
    }

    /// ViewPoint writes a 1.2 MB floppy's track 0 in single density, 26 x 128
    /// bytes, and gives the floppy up when it cannot read that back.
    #[test]
    fn a_single_density_track_is_read_back_at_the_rate_it_was_formatted_at() {
        for high_rate in [false, true] {
            let mut f = I8272::new();
            f.high_rate = high_rate;
            f.set_disk(Some(FloppyImage::unformatted(Path::new("/nonexistent/new.imd"), 80, 2)));
            let ids: Vec<u8> = (1..=16).flat_map(|r| [0, 0, r, 0]).collect();
            cmd(&mut f, &[0x0d, 0, 0, 16, 0x19, 0xf6], Some(&mut Dma { count: ids.len(), mem: ids }));
            results(&mut f);
            cmd(&mut f, &[0x0a, 0], None);
            assert_eq!(results(&mut f)[..2], [0, 0]);
            f.high_rate = !high_rate;
            cmd(&mut f, &[0x0a, 0], None);
            assert_eq!(results(&mut f)[..2], [0x40, 0x01], "missing address mark");
        }
    }

    #[test]
    fn reset_senses_and_specify() {
        let mut f = I8272::new();
        assert_eq!(f.read_main_status(), MSR_RQM);
        assert!(!f.interrupt());
        f.reset();
        assert!(f.interrupt());
        for drv in 0..4u8 {
            cmd(&mut f, &[0x08], None);
            assert!(!f.interrupt());
            assert_eq!(results(&mut f), vec![0xC0 | drv, 0]);
        }
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0x80]);
        cmd(&mut f, &[0x03, 0xDF, 0x02], None);
        assert_eq!(f.specify(), (0xDF, 0x02));
        assert_eq!(f.read_main_status(), MSR_RQM);
    }

    #[test]
    fn recalibrate_after_reset_keeps_other_drives_ready_changes() {
        // Xerox's IOP floppy handler resets, specifies and recalibrates
        // before sensing: drive 0 reports seek end, the others their ready
        // changes (the PC emulation relies on a two-byte result there).
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        f.reset();
        cmd(&mut f, &[0x03, 0xDF, 0x02], None);
        cmd(&mut f, &[0x07, 0x00], None);
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0x20, 0]);
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0xC1, 0]);
    }

    #[test]
    fn seek_recalibrate_sense_drive() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x0F, 0x04, 12], None);
        assert!(f.interrupt());
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0x24, 12]);
        cmd(&mut f, &[0x04, 0x00], None);
        assert_eq!(results(&mut f), vec![0x28]);
        cmd(&mut f, &[0x07, 0x00], None);
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0x20, 0]);
        cmd(&mut f, &[0x04, 0x00], None);
        assert_eq!(results(&mut f), vec![0x38]);
        // Empty units still read Ready unless gated.
        cmd(&mut f, &[0x04, 0x02], None);
        assert_eq!(results(&mut f), vec![0x3A]);
        f.st3_ready_needs_media = true;
        cmd(&mut f, &[0x04, 0x02], None);
        assert_eq!(results(&mut f), vec![0x1A]);
    }

    #[test]
    fn a_timed_drive_takes_real_time() {
        let mut f = I8272::with_timing(true);
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x03, 0xDF, 0x02], None); // SRT 3 ms at 500 kb/s = 6 ms here
        f.poll(0);
        cmd(&mut f, &[0x0F, 0x00, 5], None);
        assert!(!f.interrupt(), "a seek is not instant");
        f.poll(5 * 6_000_000 + 15_000_000 - 1);
        assert!(!f.interrupt());
        f.poll(5 * 6_000_000 + 15_000_000);
        assert!(f.interrupt());
        cmd(&mut f, &[0x08], None);
        assert_eq!(results(&mut f), vec![0x20, 5]);
        let t0 = 100_000_000;
        f.poll(t0);
        let mut dma = Dma { mem: Vec::new(), count: 1024 };
        cmd(&mut f, &[0x46, 0x00, 5, 0, 3, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(dma.mem.len(), 1024, "the data moves at once");
        assert!(!f.interrupt());
        assert_eq!(f.read_main_status() & MSR_RQM, 0, "busy until the drive is done");
        // Record 3 of 9 comes round 2/9 of a revolution after the index;
        // t0 is half a revolution in; then a sector time and the second
        // sector's ID, data and CRC (572 bytes at 32 us).
        let slot = 200_000_000 / 9;
        let done = t0 + (2 * slot + 200_000_000 - t0 % 200_000_000) % 200_000_000 + slot + 572 * 32_000;
        f.poll(done - 1);
        assert!(!f.interrupt());
        f.poll(done);
        assert!(f.interrupt());
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 5, 0, 5, 2]);
    }

    #[test]
    fn read_data_via_dma() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x0F, 0x00, 5], None);
        cmd(&mut f, &[0x08], None);
        results(&mut f);
        let mut dma = Dma { mem: Vec::new(), count: 1024 };
        // Read C5 H0 R3..R9, but the DMA count stops it after two sectors.
        cmd(&mut f, &[0x46, 0x00, 5, 0, 3, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert!(f.interrupt());
        assert_eq!(dma.mem.len(), 1024);
        assert!(dma.mem[..512].iter().all(|&b| b == tag(5, 0, 3)));
        assert!(dma.mem[512..].iter().all(|&b| b == tag(5, 0, 4)));
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 5, 0, 5, 2]);
        assert!(!f.interrupt());
    }

    #[test]
    fn multitrack_read_rolls_over() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        let mut dma = Dma { mem: Vec::new(), count: 0 };
        // MT read from C5 H0 R8: R8, R9 on head 0 then R1..R9 on head 1.
        cmd(&mut f, &[0xC6, 0x00, 5, 0, 8, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(dma.mem.len(), 11 * 512);
        assert_eq!(dma.mem[2 * 512], tag(5, 1, 1));
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 5, 1, 1, 2]);
        // Ending on head 1 rolls to the next cylinder, head 0.
        let mut dma = Dma { mem: Vec::new(), count: 0 };
        cmd(&mut f, &[0xC6, 0x04, 5, 1, 9, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(results(&mut f), vec![0x04, 0, 0, 6, 0, 1, 2]);
        // Non-MT past EOT: next cylinder, same head.
        let mut dma = Dma { mem: Vec::new(), count: 0 };
        cmd(&mut f, &[0x46, 0x04, 7, 1, 9, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(results(&mut f), vec![0x04, 0, 0, 8, 1, 1, 2]);
    }

    #[test]
    fn read_data_programmed_io() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x46, 0x00, 2, 0, 1, 2, 1, 0x2A, 0xFF], None);
        assert_eq!(f.read_main_status(), MSR_RQM | MSR_DIO | MSR_CB);
        for _ in 0..512 {
            assert_eq!(f.read_dma_data(), tag(2, 0, 1));
        }
        assert!(f.interrupt());
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 3, 0, 1, 2]);
    }

    #[test]
    fn data_rate_must_match_the_media() {
        let mut f = I8272::new();
        let mut d = disk();
        d.set_track(2, 0, Track::formatted(Mode::Mfm500, 2, 0, 15, 512, 0x5a));
        f.set_disk(Some(d));
        cmd(&mut f, &[0x0F, 0x00, 2], None);
        cmd(&mut f, &[0x08], None);
        results(&mut f);
        // 1.2 MB track at 250 kb/s: no address mark.
        cmd(&mut f, &[0x4A, 0x00], None);
        assert_eq!(results(&mut f)[1], 0x01);
        // At 500 kb/s it reads.
        f.high_rate = true;
        cmd(&mut f, &[0x4A, 0x00], None);
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 2, 0, 1, 2]);
        // And a 360 KB track does not.
        cmd(&mut f, &[0x0F, 0x00, 4], None);
        cmd(&mut f, &[0x08], None);
        results(&mut f);
        cmd(&mut f, &[0x4A, 0x00], None);
        assert_eq!(results(&mut f)[1], 0x01);
    }

    #[test]
    fn read_id_and_missing_track() {
        let mut f = I8272::new();
        let mut d = disk();
        d.tracks[3][0] = None;
        f.set_disk(Some(d));
        cmd(&mut f, &[0x0F, 0x00, 4], None);
        cmd(&mut f, &[0x08], None);
        results(&mut f);
        cmd(&mut f, &[0x4A, 0x00], None);
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 4, 0, 1, 2]);
        cmd(&mut f, &[0x46, 0x00, 3, 0, 1, 2, 9, 0x2A, 0xFF], None);
        assert_eq!(results(&mut f), vec![0x40, 0x01, 0, 3, 0, 1, 2]);
    }

    #[test]
    fn empty_drive_stalls_until_reset() {
        let mut f = I8272::new();
        cmd(&mut f, &[0x46, 0x00, 0, 0, 1, 2, 9, 0x2A, 0xFF], None);
        assert_eq!(f.read_main_status(), MSR_CB);
        assert!(!f.interrupt());
        assert_eq!(f.no_media_stalls, 1);
        f.reset();
        assert_eq!(f.read_main_status(), MSR_RQM);
        // Unit 1 never has media.
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x4A, 0x01], None);
        assert_eq!(f.read_main_status(), MSR_CB);
    }

    #[test]
    fn invalid_command() {
        let mut f = I8272::new();
        cmd(&mut f, &[0x1F], None);
        assert!(!f.interrupt());
        assert_eq!(results(&mut f), vec![0x80]);
    }

    #[test]
    fn write_data_via_dma() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        let mut src: Vec<u8> = (0..1024).map(|i| i as u8).collect();
        src.extend_from_slice(&[0xEE; 512]);
        let mut dma = Dma { mem: src, count: 1024 };
        cmd(&mut f, &[0x45, 0x04, 10, 1, 4, 2, 9, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(results(&mut f), vec![0x04, 0, 0, 10, 1, 6, 2]);
        let d = f.disk.as_ref().unwrap();
        assert!(d.modified);
        let t = d.track(10, 1).unwrap();
        assert_eq!(t.sectors[t.find(4).unwrap()].data[5], 5);
        assert_eq!(t.sectors[t.find(5).unwrap()].data[0], 0);
        assert_eq!(t.sectors[t.find(6).unwrap()].data[0], tag(10, 1, 6));

        // Read it back.
        let mut back = Dma { mem: Vec::new(), count: 1024 };
        cmd(&mut f, &[0x46, 0x04, 10, 1, 4, 2, 9, 0x2A, 0xFF], Some(&mut back));
        assert_eq!(&back.mem[..1024], &(0..1024).map(|i| i as u8).collect::<Vec<_>>()[..]);
        results(&mut f);

        // Write-protected media.
        f.disk.as_mut().unwrap().write_protected = true;
        let mut dma = Dma { mem: vec![0; 512], count: 512 };
        cmd(&mut f, &[0x45, 0x00, 1, 0, 1, 2, 1, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(results(&mut f), vec![0x40, 0x02, 0, 1, 0, 1, 2]);
        cmd(&mut f, &[0x04, 0x00], None);
        assert_ne!(results(&mut f)[0] & 0x40, 0);
    }

    #[test]
    fn format_track_via_dma() {
        let mut f = I8272::new();
        f.set_disk(Some(FloppyImage::blank(Path::new("/nonexistent/b.imd"), 40)));
        cmd(&mut f, &[0x0F, 0x04, 7], None);
        cmd(&mut f, &[0x08], None);
        results(&mut f);
        // Interleaved IDs 1,4,7,2,5,8,3,6,9.
        let mut ids = Vec::new();
        for r in [1u8, 4, 7, 2, 5, 8, 3, 6, 9] {
            ids.extend_from_slice(&[7, 1, r, 2]);
        }
        let mut dma = Dma { mem: ids, count: 36 };
        cmd(&mut f, &[0x4D, 0x04, 2, 9, 0x54, 0xE5], Some(&mut dma));
        assert!(f.interrupt());
        assert_eq!(results(&mut f), vec![0x04, 0, 0, 7, 1, 9, 2]);
        let t = f.disk.as_ref().unwrap().track(7, 1).unwrap();
        assert_eq!(t.sectors.len(), 9);
        assert_eq!(t.sectors[1].r, 4);
        assert!(t.sectors.iter().all(|s| s.data.len() == 512 && s.data[0] == 0xE5));
        assert_eq!(t.mode, Mode::Mfm250);
        // Readable afterwards.
        let mut back = Dma { mem: Vec::new(), count: 0 };
        cmd(&mut f, &[0x46, 0x04, 7, 1, 1, 2, 9, 0x2A, 0xFF], Some(&mut back));
        assert_eq!(back.mem.len(), 9 * 512);
        assert_eq!(results(&mut f), vec![0x04, 0, 0, 8, 1, 1, 2]);
    }

    #[test]
    fn write_data_programmed_io_with_tc() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        cmd(&mut f, &[0x45, 0x00, 3, 0, 2, 2, 9, 0x2A, 0xFF], None);
        assert_eq!(f.read_main_status(), MSR_RQM | MSR_CB);
        for _ in 0..512 {
            f.write_dma_data(0x99);
        }
        f.terminal_count();
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 3, 0, 3, 2]);
        let t = f.disk.as_ref().unwrap().track(3, 0).unwrap();
        assert_eq!(t.sectors[t.find(2).unwrap()].data[511], 0x99);
        assert_eq!(t.sectors[t.find(3).unwrap()].data[0], tag(3, 0, 3));
    }

    /// Read Data with every byte of what a DMA takes, its result bytes.
    fn read_all(f: &mut I8272, command: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut dma = Dma { mem: Vec::new(), count: 0 };
        cmd(f, command, Some(&mut dma));
        (dma.mem, results(f))
    }

    /// The Deleted Data commands write a sector marked deleted, which does
    /// not read as ordinary data.
    #[test]
    fn a_deleted_sector_ends_read_data_with_control_mark_or_is_skipped_with_sk() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        let mut dma = Dma { mem: vec![0xDD; 512], count: 512 };
        cmd(&mut f, &[0x49, 0x00, 5, 0, 4, 2, 4, 0x2A, 0xFF], Some(&mut dma));
        assert_eq!(results(&mut f), vec![0x00, 0, 0, 6, 0, 1, 2], "Write Deleted Data; past EOT is the next cylinder");
        assert!(f.disk.as_ref().unwrap().track(5, 0).unwrap().sectors[3].deleted);

        let (data, res) = read_all(&mut f, &[0x46, 0x00, 5, 0, 3, 2, 6, 0x2A, 0xFF]);
        assert_eq!(data.len(), 1024, "R3, then the deleted R4 and stop");
        assert_eq!(data[512], 0xDD);
        assert_eq!(res, vec![0x00, 0, ST2_CM, 5, 0, 5, 2]);

        let (data, res) = read_all(&mut f, &[0x66, 0x00, 5, 0, 3, 2, 6, 0x2A, 0xFF]);
        assert_eq!(data.len(), 1536, "SK passes over R4");
        assert_eq!(data[512], tag(5, 0, 5));
        assert_eq!(res, vec![0x00, 0, ST2_CM, 6, 0, 1, 2]);

        let (data, res) = read_all(&mut f, &[0x4C, 0x00, 5, 0, 4, 2, 4, 0x2A, 0xFF]);
        assert_eq!(data, vec![0xDD; 512], "Read Deleted Data");
        assert_eq!(res, vec![0x00, 0, 0, 6, 0, 1, 2]);
        let (_, res) = read_all(&mut f, &[0x4C, 0x00, 5, 0, 5, 2, 5, 0x2A, 0xFF]);
        assert_eq!(res[2], ST2_CM, "an ordinary sector is the other mark for Read Deleted");
    }

    #[test]
    fn read_track_reads_the_first_eot_sectors_in_track_order() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        let (data, res) = read_all(&mut f, &[0x42, 0x04, 7, 1, 1, 2, 3, 0x2A, 0xFF]);
        assert_eq!(data.len(), 1536);
        assert_eq!([data[0], data[512], data[1024]], [tag(7, 1, 1), tag(7, 1, 2), tag(7, 1, 3)]);
        assert_eq!(res, vec![0x04, 0, 0, 8, 1, 1, 2]);
        let (data, res) = read_all(&mut f, &[0x42, 0x04, 7, 1, 0x20, 2, 2, 0x2A, 0xFF]);
        assert_eq!(data.len(), 1024, "reads on when no ID matches R");
        assert_eq!(res[1], ST1_ND);
    }

    #[test]
    fn scans_find_the_first_sector_that_satisfies_them() {
        let mut f = I8272::new();
        f.set_disk(Some(disk()));
        let scan = |f: &mut I8272, op: u8, cpu: Vec<u8>, step: u8| {
            let n = cpu.len();
            let mut dma = Dma { mem: cpu, count: n };
            cmd(f, &[op, 0x00, 5, 0, 1, 2, 9, 0x2A, step], Some(&mut dma));
            results(f)
        };
        // Equal: a sector's worth of R3's bytes, offered for each sector.
        let r3: Vec<u8> = std::iter::repeat_n(tag(5, 0, 3), 512).collect();
        let all: Vec<u8> = (0..9).flat_map(|_| r3.clone()).collect();
        assert_eq!(scan(&mut f, 0x51, all.clone(), 1), vec![0x00, 0, ST2_SH, 5, 0, 3, 2]);
        // With STP 2 only R1, R3, R5 ... are compared.
        assert_eq!(scan(&mut f, 0x51, all.clone(), 2), vec![0x00, 0, ST2_SH, 5, 0, 3, 2]);
        // Nothing equal: not satisfied.
        let none = vec![0x00; 9 * 512];
        assert_eq!(scan(&mut f, 0x51, none.clone(), 1)[2], ST2_SN);
        // Low or equal: R1's bytes are below R3's, satisfied but not equal.
        assert_eq!(scan(&mut f, 0x59, all.clone(), 1), vec![0x00, 0, 0, 5, 0, 1, 2]);
        // High or equal against zeros: R1 at once.
        assert_eq!(scan(&mut f, 0x5D, none, 1), vec![0x00, 0, 0, 5, 0, 1, 2]);
        // FF from the processor matches anything.
        assert_eq!(scan(&mut f, 0x51, vec![0xFF; 9 * 512], 1), vec![0x00, 0, ST2_SH, 5, 0, 1, 2]);
    }
}
