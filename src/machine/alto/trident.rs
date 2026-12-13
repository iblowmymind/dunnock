//! Xerox Alto Trident Disk Controller (TriCon).
//!
//! Models the Alto Trident controller and Century Data / CalComp Trident
//! T-80 and T-300 drives from R. D. Bates's "Trident disk for the Alto"
//! (`TriconDoc.pdf`), `TriConBody.mu`, `TriConMc.mu`, `Tfs.d`,
//! `TfsInit.bcpl`, and `TfsBase.bcpl`.
//!
//! Hardware summary:
//! - Two RAM-related microcode tasks:
//!   - Task 3 (`T_TRIDENT_WR`): output FIFO / control / write / check
//!   - Task 17B (`T_TRIDENT_RD` = 15): input FIFO / read
//! - Two 16-word FIFOs (output FIFO holds 16-bit words plus a 1-bit tag flag;
//!   input FIFO holds 16-bit data/ECC words), each waking its task when at
//!   least 4 words are free (output) or available (input).
//! - F2 functions for Tasks 3 and 17B:
//!   - `10B`: `STATUS` / `nSTATUS` — gates 16-bit status onto BUS
//!   - `12B`: `KTAG_` — writes a tag word to the output FIFO
//!   - `13B`: `KDTA_` — writes a data word to the output FIFO
//!   - `14B`/`15B`: `WAIT` — blocks Task 3 until next sector pulse
//!   - `16B`: `RESET` — empties input FIFO and clears controller errors
//!   - `17B`: `EMPTY` — blocks Task 3 until output FIFO empties
//! - Input data read: `BS=2` with `F2=6` (`MD_ KDTA`) in Task 17B.
//! - SIO (`STARTF`, F1=17B in Emulator):
//!   - Bit 10 (`0o40`): sets Run-Enable and wakes Task 3 once
//!   - Bit 11 (`0o20`): clears Run-Enable and resets controller
//! - Drives: T-80 (815 cyl, 5 heads) and T-300 (815 cyl, 19 heads),
//!   3600 RPM (16.66 ms/rev, 10,080 words/rev, ~1.65 us/word), 9 TFS sectors
//!   per track with `[2, 10, 1024]`-word Header/Label/Data blocks.

use std::collections::VecDeque;
use crate::machine::dorado::disk::{DiskDrive, DriveKind, Format};
use std::io;
use std::path::PathBuf;

use crate::config::Config;

/// Microcode task numbers (octal 3 and 17).
pub const T_TRIDENT_WR: u8 = 3;
pub const T_TRIDENT_RD: u8 = 15;

/// Drive geometry constants (T-80 and T-300 with TFS 9-sector format).
const SECTORS_TFS: usize = Format::TFS9.sectors;

/// Timing: 10,080 words/rev at 3600 RPM (~1.65 us/word -> ~10 Alto cycles at 170 ns).
const WORDS_PER_REV: u64 = 10_080;
const WORDS_PER_SECTOR: u64 = WORDS_PER_REV / SECTORS_TFS as u64; // 1120
const WORD_CYCLES: u64 = 10;

/// Preamble delays (in word times) before the first block and subsequent blocks.
const FIRST_BLOCK_DELAY: usize = 28;
const NEXT_BLOCK_DELAY: usize = 10;
const BLOCK_TRAILER_WORDS: usize = 3;

/// FIFO dimensions and wakeup threshold.
const FIFO_SIZE: usize = 16;
const FIFO_THRESHOLD: usize = 4;

/// Maximum drives addressed by the 3-bit drive decoder (bits 0..2; bit 3 = 0o10 selects none).
pub const MAX_DRIVES: usize = 8;

// Status register bits (Alto bit 0 = MSB 0x8000).
pub const ST_SEEK_INC: u16 = 0o100000;
pub const ST_CYL_OVFL: u16 = 0o040000; // Head overflow (named CylOvfl in Tfs.d)
pub const ST_DEVICE_CK: u16 = 0o020000;
pub const ST_NOT_SELECTED: u16 = 0o010000;
pub const ST_NOT_ONLINE: u16 = 0o004000;
pub const ST_NOT_READY: u16 = 0o002000;
pub const ST_SEC_OVFL: u16 = 0o001000;
pub const ST_WR_LATE: u16 = 0o000400;
pub const ST_RD_LATE: u16 = 0o000200;
pub const ST_COMP_ERR: u16 = 0o000100;
pub const ST_READ_ONLY: u16 = 0o000040;
pub const ST_OFFSET: u16 = 0o000020;

// Control tag command bits (KTAG 0o010000 | comm).
const CMD_CHECK: u16 = 0o4000;
const CMD_WRITE: u16 = 0o0200;
const CMD_READ: u16 = 0o0100;
const CMD_HEAD_RESET: u16 = 0o0020;
const CMD_CHECK_RESET: u16 = 0o0010;
const CMD_HEAD_SELECT: u16 = 0o0004;
const CMD_REZERO: u16 = 0o0002;
const CMD_ADVANCE_HEAD: u16 = 0o0001;

// Fire code ECC polynomial: X^32 + X^23 + X^21 + X^11 + X^2 + 1 = (X^21 + 1)(X^11 + X^2 + 1).
const ECC_POLY: u32 = (1 << 23) | (1 << 21) | (1 << 11) | (1 << 2) | 1;

/// Compute the 32-bit Fire Code ECC `(ecc0, ecc1)` for a slice of 16-bit words.
/// Feeding `[words..., ecc0, ecc1]` back into `compute_ecc` produces `(0, 0)`.
pub fn compute_ecc(words: &[u16]) -> (u16, u16) {
    let mut rem: u32 = 0;
    for &w in words {
        for bit in (0..16).rev() {
            let feedback = ((rem >> 31) ^ ((w as u32 >> bit) & 1)) != 0;
            rem <<= 1;
            if feedback {
                rem ^= ECC_POLY;
            }
        }
    }
    ((rem >> 16) as u16, rem as u16)
}

/// TriCon uses the same TFS9 packs as the Dorado, with its own seek timing.
pub struct TridentDrive {
    pack: DiskDrive,
    // Mechanical / drive error state
    cyl: usize,
    head: usize,
    seek_done_cycle: u64,
    head_ovfl: bool,
    dev_check: bool,
    seek_inc: bool,
    offset: bool,
}

impl TridentDrive {
    /// An empty in-memory T-80 or T-300 drive.
    pub fn new(kind: DriveKind) -> TridentDrive {
        Self::with_pack(DiskDrive::new(kind, Format::TFS9))
    }

    fn with_pack(pack: DiskDrive) -> Self {
        TridentDrive {
            pack,
            cyl: 0,
            head: 0,
            seek_done_cycle: 0,
            head_ovfl: false,
            dev_check: false,
            seek_inc: false,
            offset: false,
        }
    }

    fn open_or_create(path: PathBuf, default_kind: DriveKind) -> io::Result<TridentDrive> {
        if path.try_exists()? {
            return Self::open(path);
        }
        let mut drive = Self::new(default_kind);
        drive.pack.save_import(&path, false).map_err(io::Error::other)?;
        Ok(drive)
    }

    fn open(path: PathBuf) -> io::Result<TridentDrive> {
        let pack = DiskDrive::load(&path).map_err(io::Error::other)?;
        if pack.format != Format::TFS9 || pack.cylinders != pack.kind.cylinders() || pack.heads != pack.kind.heads() {
            return Err(io::Error::new(io::ErrorKind::InvalidData,
                format!("{}: expected a T-80 or T-300 in Alto TFS format", path.display())));
        }
        Ok(Self::with_pack(pack))
    }

    fn is_ready(&self, cycle: u64) -> bool {
        cycle >= self.seek_done_cycle
    }

    fn reset_errors(&mut self) {
        self.head_ovfl = false;
        self.dev_check = false;
        self.seek_inc = false;
    }
}

#[derive(Clone, Debug)]
enum Xfer {
    Idle,
    WaitWriteCount,
    WaitWriteSync {
        count: usize,
    },
    WriteDelay {
        delay: usize,
        count: usize,
    },
    Writing {
        count: usize,
        buf: Vec<u16>,
    },
    WaitReadCount {
        check: bool,
    },
    ReadDelay {
        delay: usize,
        buf: Vec<u16>,
        ecc: [u16; 4],
        checking: bool,
    },
    Reading {
        buf: Vec<u16>,
        ecc: [u16; 4],
        idx: usize,
        checking: bool,
    },
    BlockTrailer {
        rem: usize,
    },
}

/// Alto Trident Disk Controller (TriCon).
pub struct Trident {
    attached: bool,
    drives: [Option<TridentDrive>; MAX_DRIVES],
    selected: u8, // 0..15; 0..7 address drives[0..7], 8..15 select none

    // Controller state
    run_enable: bool,
    out_fifo: VecDeque<(bool, u16)>, // (is_tag, word)
    in_fifo: VecDeque<u16>,
    write_waiting_sector: bool,
    write_waiting_empty: bool,
    wait_for_sector: bool,

    // Rotational timing
    word_phase: u64,
    sector_word: u64,
    current_sector: usize,
    block_idx: usize,

    // Controller error flags
    sec_ovfl: bool,
    wr_late: bool,
    rd_late: bool,
    comp_err: bool,
    sector_write_inhibit: bool,
    ctrl_write_inhibit: bool,

    // Active block transfer
    xfer: Xfer,
    fast: bool,
    cycle: u64,
    pub transfers: u64,
}

impl Trident {
    pub fn new(cfg: &Config) -> io::Result<Trident> {
        let mut drives: [Option<TridentDrive>; MAX_DRIVES] = Default::default();
        for (i, slot) in drives.iter_mut().enumerate() {
            let key = format!("alto.trident{i}");
            let Some(path_str) = cfg.options.get(&key).filter(|s| !s.is_empty()) else {
                continue;
            };
            let model_key = format!("alto.trident{i}.model");
            let default_kind = match cfg.options.get(&model_key).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("t300" | "300") => DriveKind::T300,
                _ => DriveKind::T80,
            };
            let mut drv = TridentDrive::open_or_create(PathBuf::from(path_str), default_kind)?;
            let ro_key = format!("alto.trident{i}.readonly");
            if matches!(cfg.options.get(&ro_key).map(|s| s.as_str()), Some("true" | "1")) {
                drv.pack.read_only = true;
            }
            *slot = Some(drv);
        }
        Ok(Trident {
            attached: drives.iter().any(Option::is_some),
            drives,
            selected: 0,
            run_enable: false,
            out_fifo: VecDeque::with_capacity(FIFO_SIZE),
            in_fifo: VecDeque::with_capacity(FIFO_SIZE),
            write_waiting_sector: false,
            write_waiting_empty: false,
            wait_for_sector: false,
            word_phase: 0,
            sector_word: 0,
            current_sector: 0,
            block_idx: 0,
            sec_ovfl: false,
            wr_late: false,
            rd_late: false,
            comp_err: false,
            sector_write_inhibit: false,
            ctrl_write_inhibit: false,
            xfer: Xfer::Idle,
            fast: cfg.fast_disks,
            cycle: 0,
            transfers: 0,
        })
    }

    /// Attach or replace a drive at slot `0..MAX_DRIVES` (useful for tests).
    pub fn attach_drive(&mut self, unit: usize, drive: TridentDrive) {
        if unit < MAX_DRIVES {
            self.attached = true;
            self.drives[unit] = Some(drive);
        }
    }

    pub fn drive(&self, unit: usize) -> Option<&TridentDrive> {
        self.drives.get(unit).and_then(|d| d.as_ref())
    }

    pub fn drive_mut(&mut self, unit: usize) -> Option<&mut TridentDrive> {
        self.drives.get_mut(unit).and_then(|d| d.as_mut())
    }

    /// True when at least one Trident drive is configured (controller hooked up).
    pub fn present(&self) -> bool {
        self.attached
    }

    pub fn reset(&mut self) {
        self.run_enable = false;
        self.out_fifo.clear();
        self.in_fifo.clear();
        self.write_waiting_sector = false;
        self.write_waiting_empty = false;
        self.wait_for_sector = false;
        self.sec_ovfl = false;
        self.wr_late = false;
        self.rd_late = false;
        self.comp_err = false;
        self.sector_write_inhibit = false;
        self.ctrl_write_inhibit = false;
        self.xfer = Xfer::Idle;
    }

    pub fn flush(&mut self) {
        for drv in self.drives.iter_mut().flatten() {
            if let Err(error) = drv.pack.flush() {
                eprintln!("Trident writeback failed: {error}");
            }
        }
    }

    /// SIO (`STARTF`) bits 10 (`0o40`, Run-Enable + wake Task 3) and 11 (`0o20`, reset).
    pub fn startf(&mut self, bus: u16, _cycle: u64) {
        if !self.present() {
            return;
        }
        if bus & 0o20 != 0 {
            self.reset();
        }
        if bus & 0o40 != 0 {
            self.run_enable = true;
            // StartIO(#40) wakes Task 3 once even if no sector pulses arrive.
            self.write_waiting_sector = false;
            self.write_waiting_empty = false;
        }
    }

    fn selected_drive(&self) -> Option<&TridentDrive> {
        let u = self.selected as usize;
        if u < MAX_DRIVES {
            self.drives[u].as_ref()
        } else {
            None
        }
    }

    fn selected_drive_mut(&mut self) -> Option<&mut TridentDrive> {
        let u = self.selected as usize;
        if u < MAX_DRIVES {
            self.drives[u].as_mut()
        } else {
            None
        }
    }

    /// Active wakeup bitmask for Tasks 3 (`T_TRIDENT_WR`) and 17B (`T_TRIDENT_RD`).
    pub fn wakeups(&self) -> u16 {
        if !self.run_enable || !self.present() {
            return 0;
        }
        let mut w = 0u16;
        if !self.write_waiting_sector
            && !self.write_waiting_empty
            && self.out_fifo.len() <= FIFO_SIZE - FIFO_THRESHOLD
        {
            w |= 1 << T_TRIDENT_WR;
        }
        if self.in_fifo.len() >= FIFO_THRESHOLD {
            w |= 1 << T_TRIDENT_RD;
        }
        w
    }

    /// Controller & selected drive status word (`F2 = 10B`, `STATUS` / `nSTATUS`).
    /// Low 4 bits hold the sector number of the NEXT sector.
    pub fn status(&self) -> u16 {
        let mut st = 0u16;
        if let Some(d) = self.selected_drive() {
            if d.seek_inc {
                st |= ST_SEEK_INC;
            }
            if d.head_ovfl {
                st |= ST_CYL_OVFL;
            }
            if d.dev_check {
                st |= ST_DEVICE_CK;
            }
            if !d.is_ready(self.cycle) {
                st |= ST_NOT_READY;
            }
            if d.pack.read_only {
                st |= ST_READ_ONLY;
            }
            if d.offset {
                st |= ST_OFFSET;
            }
            let next_sector = (self.current_sector + 1) % d.pack.format.sectors;
            st |= (next_sector as u16) & 0o17;
        } else {
            st |= ST_NOT_SELECTED | ST_NOT_ONLINE | ST_NOT_READY;
        }
        if self.sec_ovfl {
            st |= ST_SEC_OVFL;
        }
        if self.wr_late {
            st |= ST_WR_LATE;
        }
        if self.rd_late {
            st |= ST_RD_LATE;
        }
        if self.comp_err {
            st |= ST_COMP_ERR;
        }
        st
    }

    /// Read one 16-bit word from the input FIFO (`MD_ KDTA`: `BS=2, F2=6` in Task 17B).
    pub fn read_data(&mut self) -> u16 {
        self.in_fifo.pop_front().unwrap_or(0)
    }

    /// Task-specific F2 functions for Tasks 3 and 17B.
    pub fn f2(&mut self, _task: u8, f2: u8, bus: u16, _cycle: u64) -> u16 {
        match f2 {
            0o10 => {} // STATUS / nSTATUS (gated onto bus before ALU)
            0o12 => {
                // KTAG_ — push tag word to output FIFO
                if self.out_fifo.len() < FIFO_SIZE {
                    self.out_fifo.push_back((true, bus));
                }
            }
            0o13 => {
                // KDTA_ — push data word to output FIFO
                if self.out_fifo.len() < FIFO_SIZE {
                    self.out_fifo.push_back((false, bus));
                }
            }
            0o14 | 0o15 => {
                // WAIT — block Task 3 until next sector pulse
                self.write_waiting_sector = true;
            }
            0o16 => {
                // RESET — clear input FIFO and controller errors
                self.in_fifo.clear();
                self.sec_ovfl = false;
                self.wr_late = false;
                self.rd_late = false;
                self.comp_err = false;
                self.sector_write_inhibit = false;
                self.ctrl_write_inhibit = false;
            }
            0o17 => {
                // EMPTY — block Task 3 until output FIFO empties
                if !self.out_fifo.is_empty() || !matches!(self.xfer, Xfer::Idle) {
                    self.write_waiting_empty = true;
                }
            }
            _ => {}
        }
        0
    }

    /// Advance the controller by one Alto microcycle.
    pub fn clock(&mut self, cycle: u64) {
        if !self.present() {
            return;
        }
        self.cycle = cycle;
        self.word_phase += 1;
        if self.word_phase < WORD_CYCLES {
            return;
        }
        self.word_phase = 0;

        self.sector_word += 1;
        if self.sector_word >= WORDS_PER_SECTOR {
            self.sector_word = 0;
            self.on_sector_pulse();
        }

        if self.run_enable {
            self.step_word(cycle);
        }

        if self.write_waiting_empty && self.out_fifo.is_empty() && matches!(self.xfer, Xfer::Idle) {
            self.write_waiting_empty = false;
        }
    }

    fn on_sector_pulse(&mut self) {
        let nsec = self.selected_drive().map_or(SECTORS_TFS, |d| d.pack.format.sectors);
        self.current_sector = (self.current_sector + 1) % nsec;
        self.block_idx = 0;
        self.sector_write_inhibit = false;

        match self.xfer {
            Xfer::WaitWriteCount
            | Xfer::WaitWriteSync { .. }
            | Xfer::WriteDelay { .. }
            | Xfer::Writing { .. } => {
                self.sec_ovfl = true;
                self.ctrl_write_inhibit = true;
                self.xfer = Xfer::Idle;
            }
            Xfer::WaitReadCount { .. } | Xfer::ReadDelay { .. } | Xfer::Reading { .. } => {
                self.xfer = Xfer::Idle;
            }
            Xfer::Idle | Xfer::BlockTrailer { .. } => {
                self.xfer = Xfer::Idle;
            }
        }

        self.wait_for_sector = false;
        if self.selected_drive().is_some() {
            self.write_waiting_sector = false;
        }
    }

    fn step_word(&mut self, cycle: u64) {
        if self.wait_for_sector {
            return;
        }
        let xfer = std::mem::replace(&mut self.xfer, Xfer::Idle);
        self.xfer = match xfer {
            Xfer::Idle => {
                if let Some((is_tag, word)) = self.out_fifo.pop_front() {
                    if is_tag {
                        self.handle_tag(word, cycle)
                    } else {
                        // Unexpected trailing data word (e.g. odd write count) is ignored.
                        Xfer::Idle
                    }
                } else {
                    Xfer::Idle
                }
            }
            Xfer::WaitWriteCount => match self.out_fifo.pop_front() {
                Some((false, count_plus_1)) => {
                    let count = count_plus_1.wrapping_sub(1) as usize;
                    Xfer::WaitWriteSync { count }
                }
                Some((true, tag)) => {
                    self.out_fifo.push_front((true, tag));
                    Xfer::Idle
                }
                None => Xfer::WaitWriteCount,
            },
            Xfer::WaitWriteSync { count } => match self.out_fifo.pop_front() {
                Some((false, _sync)) => {
                    let delay = if self.block_idx == 0 {
                        FIRST_BLOCK_DELAY
                    } else {
                        NEXT_BLOCK_DELAY
                    };
                    Xfer::WriteDelay { delay, count }
                }
                Some((true, tag)) => {
                    self.out_fifo.push_front((true, tag));
                    Xfer::Idle
                }
                None => Xfer::WaitWriteSync { count },
            },
            Xfer::WriteDelay { delay, count } => {
                if delay > 1 {
                    Xfer::WriteDelay { delay: delay - 1, count }
                } else {
                    Xfer::Writing {
                        count,
                        buf: Vec::with_capacity(count),
                    }
                }
            }
            Xfer::Writing { count, mut buf } => {
                if buf.len() < count {
                    match self.out_fifo.pop_front() {
                        Some((false, w)) => buf.push(w),
                        other => {
                            if let Some(item) = other {
                                self.out_fifo.push_front(item);
                            }
                            self.wr_late = true;
                            self.ctrl_write_inhibit = true;
                            return;
                        }
                    }
                }
                if buf.len() >= count {
                    let inhibited = self.sector_write_inhibit || self.ctrl_write_inhibit;
                    let sector = self.current_sector;
                    let bidx = self.block_idx;
                    if !inhibited {
                        if let Some(d) = self.selected_drive_mut() {
                            if d.pack.read_only {
                                d.dev_check = true;
                            } else if d.is_ready(cycle) && !d.head_ovfl && !d.dev_check {
                                let (cyl, head) = (d.cyl, d.head);
                                d.pack.write_block(cyl, head, sector, bidx, &buf);
                            }
                        }
                    }
                    self.transfers += 1;
                    self.block_idx += 1;
                    Xfer::BlockTrailer {
                        rem: BLOCK_TRAILER_WORDS,
                    }
                } else {
                    Xfer::Writing { count, buf }
                }
            }
            Xfer::WaitReadCount { check } => match self.out_fifo.pop_front() {
                Some((false, count_plus_1)) => {
                    let count = count_plus_1.wrapping_sub(1) as usize;
                    let sector = self.current_sector;
                    let bidx = self.block_idx;
                    let buf = if let Some(d) = self.selected_drive() {
                        d.pack.read_block(d.cyl, d.head, sector, bidx, count)
                    } else {
                        vec![0u16; count]
                    };
                    let (ecc0, ecc1) = compute_ecc(&buf);
                    let delay = if bidx == 0 {
                        FIRST_BLOCK_DELAY
                    } else {
                        NEXT_BLOCK_DELAY
                    };
                    Xfer::ReadDelay {
                        delay,
                        buf,
                        ecc: [ecc0, ecc1, 0, 0],
                        checking: check,
                    }
                }
                Some((true, tag)) => {
                    self.out_fifo.push_front((true, tag));
                    Xfer::Idle
                }
                None => Xfer::WaitReadCount { check },
            },
            Xfer::ReadDelay {
                delay,
                buf,
                ecc,
                checking,
            } => {
                if delay > 1 {
                    Xfer::ReadDelay {
                        delay: delay - 1,
                        buf,
                        ecc,
                        checking,
                    }
                } else {
                    Xfer::Reading {
                        buf,
                        ecc,
                        idx: 0,
                        checking,
                    }
                }
            }
            Xfer::Reading {
                buf,
                ecc,
                mut idx,
                mut checking,
            } => {
                let total = buf.len() + 4;
                if idx < total {
                    let word = if idx < buf.len() {
                        let w = buf[idx];
                        if checking {
                            match self.out_fifo.front().copied() {
                                Some((false, cw)) => {
                                    self.out_fifo.pop_front();
                                    if cw != w {
                                        self.comp_err = true;
                                        self.sector_write_inhibit = true;
                                    }
                                }
                                Some((true, _)) => {
                                    // Task 3 stops sending check words at the first zero word.
                                    checking = false;
                                }
                                None => {}
                            }
                        }
                        w
                    } else {
                        ecc[idx - buf.len()]
                    };

                    if self.in_fifo.len() >= FIFO_SIZE {
                        self.rd_late = true;
                        return;
                    }
                    self.in_fifo.push_back(word);
                    idx += 1;
                }
                if idx >= total {
                    self.transfers += 1;
                    self.block_idx += 1;
                    Xfer::Idle
                } else {
                    Xfer::Reading {
                        buf,
                        ecc,
                        idx,
                        checking,
                    }
                }
            }
            Xfer::BlockTrailer { rem } => {
                if rem > 1 {
                    Xfer::BlockTrailer { rem: rem - 1 }
                } else {
                    Xfer::Idle
                }
            }
        };
    }

    fn handle_tag(&mut self, tag: u16, cycle: u64) -> Xfer {
        // Bit 0 (0o100000): wait for next sector pulse before executing further commands.
        if tag & 0o100000 != 0 {
            self.wait_for_sector = true;
            return Xfer::Idle;
        }
        // Drive select: 0o077400 | drive (4-bit decoder: 0..7 valid, 8..15 select none).
        if tag & 0o177400 == 0o077400 {
            self.selected = (tag & 0o17) as u8;
            return Xfer::Idle;
        }
        match tag & 0o170000 {
            0o050000 => {
                // Cylinder select (seek)
                let cyl = (tag & 0o7777) as usize;
                let fast = self.fast;
                if let Some(d) = self.selected_drive_mut() {
                    if cyl >= d.pack.cylinders || !d.is_ready(cycle) || d.offset {
                        d.dev_check = true;
                    } else {
                        let dist = d.cyl.abs_diff(cyl);
                        d.cyl = cyl;
                        if dist > 0 && !fast {
                            // 6 ms single-track to ~55 ms full-stroke; at 170 ns/cycle:
                            // ~35,000 cycles base + ~350 cycles/cyl.
                            let seek_cycles = 35_000 + (dist as u64) * 350;
                            d.seek_done_cycle = cycle + seek_cycles;
                        } else {
                            d.seek_done_cycle = cycle;
                        }
                    }
                }
                Xfer::Idle
            }
            0o030000 => {
                // Head select + cylinder offset
                let head = (tag & 0o037) as usize;
                let offset = tag & 0o200 != 0;
                if let Some(d) = self.selected_drive_mut() {
                    d.offset = offset;
                    if head >= d.pack.heads {
                        d.head_ovfl = true;
                    } else {
                        d.head = head;
                        d.head_ovfl = false;
                    }
                }
                Xfer::Idle
            }
            0o010000 => {
                // Control / Read / Write command
                let comm = tag & 0o7777;
                if comm & CMD_CHECK_RESET != 0 {
                    self.sec_ovfl = false;
                    self.wr_late = false;
                    self.rd_late = false;
                    self.comp_err = false;
                    self.sector_write_inhibit = false;
                    self.ctrl_write_inhibit = false;
                    if let Some(d) = self.selected_drive_mut() {
                        d.reset_errors();
                    }
                }
                if comm & CMD_REZERO != 0 {
                    let fast = self.fast;
                    if let Some(d) = self.selected_drive_mut() {
                        d.reset_errors();
                        d.offset = false;
                        let dist = d.cyl;
                        d.cyl = 0;
                        if dist > 0 && !fast {
                            d.seek_done_cycle = cycle + 50_000;
                        } else {
                            d.seek_done_cycle = cycle;
                        }
                    }
                }
                if comm & CMD_HEAD_RESET != 0 {
                    if let Some(d) = self.selected_drive_mut() {
                        d.head = 0;
                        d.head_ovfl = false;
                    }
                }
                if comm & CMD_ADVANCE_HEAD != 0 {
                    if let Some(d) = self.selected_drive_mut() {
                        let next = d.head + 1;
                        if next >= d.pack.heads {
                            d.head_ovfl = true;
                        } else {
                            d.head = next;
                        }
                    }
                }
                let _ = comm & CMD_HEAD_SELECT;

                if comm & CMD_WRITE != 0 {
                    if let Some(d) = self.selected_drive_mut() {
                        if d.pack.read_only {
                            d.dev_check = true;
                        }
                    }
                    Xfer::WaitWriteCount
                } else if comm & CMD_READ != 0 {
                    Xfer::WaitReadCount {
                        check: comm & CMD_CHECK != 0,
                    }
                } else {
                    Xfer::Idle
                }
            }
            _ => {
                // 0o000000 (KTAG_ 0, KTAG_ 2): clear tag lines (no-op).
                Xfer::Idle
            }
        }
    }

    pub fn debug_state(&self) -> String {
        let drv = match self.selected_drive() {
            Some(d) => format!("T-{} c={} h={}", d.pack.kind.code(), d.cyl, d.head),
            None => "none".to_string(),
        };
        format!(
            "present={} run={} sel={} ({}) sec={} out={} in={} st={:06o} xfers={}",
            self.present(),
            self.run_enable,
            self.selected,
            drv,
            self.current_sector,
            self.out_fifo.len(),
            self.in_fifo.len(),
            self.status(),
            self.transfers
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_trident(kind: DriveKind) -> Trident {
        let mut t = Trident::new(&Config::default()).unwrap();
        t.fast = true;
        t.attach_drive(0, TridentDrive::new(kind));
        t
    }

    fn run_cycles(t: &mut Trident, start: u64, count: u64) -> u64 {
        let mut c = start;
        for _ in 0..count {
            c += 1;
            t.clock(c);
        }
        c
    }

    #[test]
    fn fire_code_ecc_zero_syndrome() {
        let data = [0x1234, 0xABCD, 0x0001, 0xFFFF, 0x55AA, 0x0000];
        let (e0, e1) = compute_ecc(&data);
        assert!((e0 | e1) != 0);
        let mut with_ecc = data.to_vec();
        with_ecc.push(e0);
        with_ecc.push(e1);
        assert_eq!(compute_ecc(&with_ecc), (0, 0));

        // Single-bit flip produces non-zero syndrome.
        with_ecc[2] ^= 0x0010;
        assert_ne!(compute_ecc(&with_ecc), (0, 0));
    }

    #[test]
    fn drive_probe_and_model_detection() {
        let mut t = test_trident(DriveKind::T80);
        assert!(t.present());
        assert_eq!(t.wakeups(), 0);

        // StartIO(#40) enables Run-Enable and wakes Task 3.
        t.startf(0o40, 1);
        assert_ne!(t.wakeups() & (1 << T_TRIDENT_WR), 0);

        // Select nonexistent drive 37B (decoder uses low 4 bits = 17B -> absent).
        t.f2(T_TRIDENT_WR, 0o12, 0o077437, 2);
        let c = run_cycles(&mut t, 2, 30);
        let st = t.status();
        assert_ne!(st & ST_NOT_SELECTED, 0);
        assert_ne!(st & ST_NOT_ONLINE, 0);
        assert_ne!(st & ST_NOT_READY, 0);

        // Select drive 0 (T-80, 5 heads: 0..4).
        t.f2(T_TRIDENT_WR, 0o12, 0o077400, c);
        let c = run_cycles(&mut t, c, 30);
        let st = t.status();
        assert_eq!(st & (ST_NOT_SELECTED | ST_NOT_ONLINE | ST_NOT_READY), 0);

        // Head 4 succeeds on T-80; head 5 sets CylOvfl (head overflow).
        t.f2(T_TRIDENT_WR, 0o12, 0o030004, c);
        let c = run_cycles(&mut t, c, 30);
        assert_eq!(t.status() & ST_CYL_OVFL, 0);

        t.f2(T_TRIDENT_WR, 0o12, 0o030005, c);
        let c = run_cycles(&mut t, c, 30);
        assert_ne!(t.status() & ST_CYL_OVFL, 0);

        // CheckReset clears CylOvfl.
        t.f2(T_TRIDENT_WR, 0o12, 0o010010, c);
        let c = run_cycles(&mut t, c, 30);
        assert_eq!(t.status() & ST_CYL_OVFL, 0);

        // T-300 accepts heads 0..18 and overflows on head 19.
        t.attach_drive(1, TridentDrive::new(DriveKind::T300));
        t.f2(T_TRIDENT_WR, 0o12, 0o077401, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o030022, c); // head 18 (octal 22)
        let c = run_cycles(&mut t, c, 40);
        assert_eq!(t.status() & ST_CYL_OVFL, 0);
        t.f2(T_TRIDENT_WR, 0o12, 0o030023, c); // head 19 (octal 23)
        let _c = run_cycles(&mut t, c, 30);
        assert_ne!(t.status() & ST_CYL_OVFL, 0);
    }

    #[test]
    fn write_read_and_check_roundtrip() {
        let mut t = test_trident(DriveKind::T80);
        t.startf(0o40, 1);

        // Select drive 0, seek cyl 7, head 3.
        t.f2(T_TRIDENT_WR, 0o12, 0o077400, 1);
        t.f2(T_TRIDENT_WR, 0o12, 0o050007, 1);
        t.f2(T_TRIDENT_WR, 0o12, 0o030003, 1);
        let mut c = run_cycles(&mut t, 1, 60);

        // Wait until next sector is 2, then issue WaitForSector + Write Header (2 words) + Write Label (10 words).
        while (t.status() & 0o17) != 2 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c); // Wait for sector 2
        t.f2(T_TRIDENT_WR, 0o12, 0o010014, c); // HeadSelect | CheckReset
        // Block 0 (Header): Write 2 words
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c); // WriteBit | HeadSelect
        t.f2(T_TRIDENT_WR, 0o13, 3, c);        // count + 1
        t.f2(T_TRIDENT_WR, 0o13, 1, c);        // sync word
        t.f2(T_TRIDENT_WR, 0o13, 0x0007, c);   // header[0]
        t.f2(T_TRIDENT_WR, 0o13, 0x0302, c);   // header[1]
        // Block 1 (Label): Write 4 words
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c);
        t.f2(T_TRIDENT_WR, 0o13, 5, c);
        t.f2(T_TRIDENT_WR, 0o13, 1, c);
        for w in [0x1111, 0x2222, 0x3333, 0x4444] {
            t.f2(T_TRIDENT_WR, 0o13, w, c);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0, c);
        t.f2(T_TRIDENT_WR, 0o17, 0, c); // EMPTY

        // Run past sector 2 pulse and write completion.
        c = run_cycles(&mut t, c, WORD_CYCLES * (WORDS_PER_SECTOR + 200));
        assert_eq!(t.status() & (ST_WR_LATE | ST_SEC_OVFL | ST_DEVICE_CK), 0);
        assert_eq!(t.transfers, 2);

        // Wait until next sector is 2 again, then Check Header (match) + Read Label.
        while (t.status() & 0o17) != 2 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o014104, c); // CheckData | ReadBit | HeadSelect
        t.f2(T_TRIDENT_WR, 0o13, 3, c);        // count + 1
        t.f2(T_TRIDENT_WR, 0o13, 0x0007, c);   // expected header[0]
        t.f2(T_TRIDENT_WR, 0o13, 0x0302, c);   // expected header[1]
        t.f2(T_TRIDENT_WR, 0o12, 0o010104, c); // ReadBit | HeadSelect
        t.f2(T_TRIDENT_WR, 0o13, 5, c);        // 4 label words + 1

        let mut read_words = Vec::new();
        for _ in 0..(WORDS_PER_SECTOR + 200) {
            c = run_cycles(&mut t, c, WORD_CYCLES);
            while t.wakeups() & (1 << T_TRIDENT_RD) != 0 || (!t.in_fifo.is_empty() && read_words.len() >= 10) {
                read_words.push(t.read_data());
            }
        }
        while !t.in_fifo.is_empty() {
            read_words.push(t.read_data());
        }
        assert_eq!(t.status() & (ST_COMP_ERR | ST_RD_LATE), 0);
        // Header: 2 data + 2 raw ECC + 2 zero remainder = 6 words
        // Label:  4 data + 2 raw ECC + 2 zero remainder = 8 words
        assert_eq!(read_words.len(), 14);
        assert_eq!(&read_words[0..2], &[0x0007, 0x0302]);
        assert_eq!(&read_words[4..6], &[0, 0]);
        assert_eq!(&read_words[6..10], &[0x1111, 0x2222, 0x3333, 0x4444]);
        assert_eq!(&read_words[12..14], &[0, 0]);
    }

    #[test]
    fn check_mismatch_inhibits_subsequent_write() {
        let mut t = test_trident(DriveKind::T80);
        t.startf(0o40, 1);
        t.drive_mut(0).unwrap().pack.write_block(0, 0, 1, 0, &[0xAAAA, 0xBBBB]);
        t.drive_mut(0).unwrap().pack.write_block(0, 0, 1, 1, &[0x1234, 0x5678]);

        let mut c = 1u64;
        while (t.status() & 0o17) != 1 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        // Check Header with wrong word -> CompErr -> Write Label must be inhibited!
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o014104, c);
        t.f2(T_TRIDENT_WR, 0o13, 3, c);
        t.f2(T_TRIDENT_WR, 0o13, 0xAAAA, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x9999, c); // mismatch!
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c); // Write Label
        t.f2(T_TRIDENT_WR, 0o13, 3, c);
        t.f2(T_TRIDENT_WR, 0o13, 1, c);
        t.f2(T_TRIDENT_WR, 0o13, 0xDEAD, c);
        t.f2(T_TRIDENT_WR, 0o13, 0xBEEF, c);

        for _ in 0..(WORDS_PER_SECTOR + 200) {
            c = run_cycles(&mut t, c, WORD_CYCLES);
            while !t.in_fifo.is_empty() {
                t.read_data();
            }
        }
        assert_ne!(t.status() & ST_COMP_ERR, 0);
        // Label must remain untouched!
        assert_eq!(t.drive(0).unwrap().pack.read_block(0, 0, 1, 1, 2), vec![0x1234, 0x5678]);
    }

    #[test]
    fn readonly_seek_bounds_and_rezero() {
        let mut t = test_trident(DriveKind::T80);
        t.drive_mut(0).unwrap().pack.read_only = true;
        t.drive_mut(0).unwrap().pack.write_block(0, 0, 0, 0, &[0x1111, 0x2222]);
        t.startf(0o40, 1);
        assert_ne!(t.status() & ST_READ_ONLY, 0);

        // Out-of-range cylinder (>= 815) sets DeviceCk.
        t.f2(T_TRIDENT_WR, 0o12, 0o050000 | 815, 1);
        let mut c = run_cycles(&mut t, 1, 30);
        assert_ne!(t.status() & ST_DEVICE_CK, 0);

        // ReZero seeks to cylinder 0 and clears DeviceCk.
        t.f2(T_TRIDENT_WR, 0o12, 0o010012, c);
        c = run_cycles(&mut t, c, 30);
        assert_eq!(t.status() & ST_DEVICE_CK, 0);
        assert_eq!(t.drive(0).unwrap().cyl, 0);

        // Attempted write on read-only drive sets DeviceCk and leaves disk untouched.
        while (t.status() & 0o17) != 0 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c);
        t.f2(T_TRIDENT_WR, 0o13, 3, c);
        t.f2(T_TRIDENT_WR, 0o13, 1, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x9999, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x8888, c);
        let _c = run_cycles(&mut t, c, WORD_CYCLES * (WORDS_PER_SECTOR + 100));
        assert_ne!(t.status() & ST_DEVICE_CK, 0);
        assert_eq!(t.drive(0).unwrap().pack.read_block(0, 0, 0, 0, 2), vec![0x1111, 0x2222]);
    }

    #[test]
    fn absent_controller_and_sio_reset() {
        let mut t = Trident::new(&Config::default()).unwrap();
        assert!(!t.present());
        t.startf(0o40, 1);
        assert_eq!(t.wakeups(), 0);

        t.attach_drive(0, TridentDrive::new(DriveKind::T80));
        assert!(t.present());
        t.startf(0o40, 2);
        assert_ne!(t.wakeups() & (1 << T_TRIDENT_WR), 0);
        // SIO bit 11 (0o20) disables Run-Enable and clears wakeups.
        t.startf(0o20, 3);
        assert_eq!(t.wakeups(), 0);
    }

    #[test]
    fn zero_terminated_check_and_odd_write_trailing_word() {
        let mut t = test_trident(DriveKind::T80);
        t.startf(0o40, 1);
        let mut c = 1u64;

        // Write a two-word header, then a partial label of 3 words (odd count) + 1 trailing ignored word, followed by KTAG_ 0 + EMPTY.
        while (t.status() & 0o17) != 4 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c);
        for word in [3, 1, 0, 4] {
            t.f2(T_TRIDENT_WR, 0o13, word, c);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o010204, c);
        t.f2(T_TRIDENT_WR, 0o13, 4, c); // count + 1 = 4 (3 words)
        t.f2(T_TRIDENT_WR, 0o13, 1, c); // sync
        t.f2(T_TRIDENT_WR, 0o13, 0x0A01, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x0B02, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x0C03, c);
        t.f2(T_TRIDENT_WR, 0o13, 0xFFFF, c); // extra word from double-word loop, ignored
        t.f2(T_TRIDENT_WR, 0o12, 0, c);
        t.f2(T_TRIDENT_WR, 0o17, 0, c); // EMPTY
        assert_eq!(t.wakeups() & (1 << T_TRIDENT_WR), 0);

        c = run_cycles(&mut t, c, WORD_CYCLES * (WORDS_PER_SECTOR + 100));
        assert_ne!(t.wakeups() & (1 << T_TRIDENT_WR), 0);
        assert_eq!(t.drive(0).unwrap().pack.read_block(0, 0, 4, 1, 4), vec![0x0A01, 0x0B02, 0x0C03, 0]);

        // Zero-terminated check: only 2 check words sent for 3-word block, followed by KTAG_ 0.
        while (t.status() & 0o17) != 4 {
            c = run_cycles(&mut t, c, WORD_CYCLES * 10);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o100000, c);
        t.f2(T_TRIDENT_WR, 0o12, 0o014104, c);
        for word in [3, 0, 4] {
            t.f2(T_TRIDENT_WR, 0o13, word, c);
        }
        t.f2(T_TRIDENT_WR, 0o12, 0o014104, c);
        t.f2(T_TRIDENT_WR, 0o13, 4, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x0A01, c);
        t.f2(T_TRIDENT_WR, 0o13, 0x0B02, c);
        t.f2(T_TRIDENT_WR, 0o12, 0, c); // next tag ends check comparison
        for _ in 0..(WORDS_PER_SECTOR + 100) {
            c = run_cycles(&mut t, c, WORD_CYCLES);
            while !t.in_fifo.is_empty() {
                t.read_data();
            }
        }
        assert_eq!(t.status() & (ST_COMP_ERR | ST_WR_LATE | ST_RD_LATE), 0);
    }

    #[test]
    fn doradodk_tfs9_persistence_roundtrip() {
        let dir = std::env::temp_dir().join(format!("dunnock_trident_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t80_test.dk");
        let _ = std::fs::remove_file(&path);

        {
            let mut drv = TridentDrive::open_or_create(path.clone(), DriveKind::T80).unwrap();
            drv.pack.write_block(12, 4, 8, 0, &[0x1234, 0x5678]);
            drv.pack.write_block(12, 4, 8, 2, &[0xCAFE, 0xBABE, 0x0042]);
            drv.pack.flush().unwrap();
        }
        {
            let drv = TridentDrive::open(path.clone()).unwrap();
            assert_eq!(drv.pack.kind, DriveKind::T80);
            assert_eq!(drv.pack.cylinders, 815);
            assert_eq!(drv.pack.heads, 5);
            assert_eq!(drv.pack.format.sectors, SECTORS_TFS);
            assert_eq!(drv.pack.read_block(12, 4, 8, 0, 2), vec![0x1234, 0x5678]);
            assert_eq!(drv.pack.read_block(12, 4, 8, 2, 3), vec![0xCAFE, 0xBABE, 0x0042]);
        }

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&dir);
    }
}
