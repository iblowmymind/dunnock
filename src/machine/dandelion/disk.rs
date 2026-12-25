//! The Dandelion's Shugart rigid disk: the controller on the HSIO board (the
//! CP "K" functions) and an SA1000-interface drive (SA1004, Quantum Q2040,
//! Q2080) or an SA4000-interface drive (the SA4008 "29 MB disk console").
//!
//! The two interfaces differ in what the microcode sees: an SA4000 drive
//! reports itself in KStatus (the ~SA1000/SA4000 line) and gives a hardware
//! sector mark at the start of each of its 28 sectors, which the microcode's
//! find-sector command waits for; an SA1000 drive has no sector marks (the
//! header's address mark serves). The SA4000 data clock is 7.14 MHz against
//! the SA1000's 4.27 MHz (HWREF pp. 4, 72, 90; SAx000Initial.mc).
//!
//! Image format (compatible with Darkstar disk packs for the SA1000 types):
//! one byte of drive type (1 = SA1004, 2 = Q2040, 3 = Q2080, 4 = SA4008)
//! followed by every track of every head of every cylinder (5325 words per
//! track for the SA1000 types, 9000 for the SA4008), each word stored as 3
//! little-endian bytes: data in the low 16 bits, flags (0x1 = address mark,
//! 0x2 = CRC) in the top byte.
//!
//! Changed tracks are written back to the image file while the machine runs
//! (at most a quarter second after the change), not only at exit, so a crash
//! loses at most the last moment's writes.

use super::cp::T_DISK;
use super::Ev;
use crate::machine::sched::Scheduler;
use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use crate::host::media::WriteBack;
use std::time::Duration;

/// How long changed tracks may stay only in memory.
const FLUSH_EVERY: Duration = Duration::from_millis(250);

pub const WORDS_PER_TRACK: usize = 5325;
/// Time for one word to pass under the head (27 CP cycles, ~3.6 us).
pub const DISK_WORD_NS: u64 = 3699;
/// SA4008: a turn at 2964 rpm is exactly 18000 bytes, and a sector is a 28th
/// of that in whole bytes, so 12 words are left behind the last one (SA4000
/// OEM manual 1.2.1, 4.1.2.6 and 4.1.2.7).
pub const SA4_WORDS_PER_TRACK: usize = 9000;
pub const SA4_SECTORS: usize = 28;
pub const SA4_SECTOR_WORDS: usize = SA4_WORDS_PER_TRACK / SA4_SECTORS;
pub const SA4_WORD_NS: u64 = 2249;
/// An SA4000 word takes barely longer than a round of the CP's clicks (15
/// cycles), after which the disk task still has to reach the cycle that moves
/// the word. The controller therefore asks for service a little before it
/// needs the word (Hardware Reference 6.1.3): three CP cycles.
const SERVICE_LEAD_NS: u64 = 3 * super::CP_CYCLE_NS;

/// A word written as an address mark. The controller syncs on whatever
/// mark word the microcode wrote: A141/A143 from the Pilot and boot
/// microcode, FFFF from the SA4000 diagnostics' formatter.
const AM_FLAG: u32 = 0x10000;
const HEADER_AM: u32 = 0x1a141;
/// What an address mark looks like when read back from an SA1000 drive: the
/// data separator is only finding its place in the mark, and gets just its
/// last bits, which tell headers from other fields, right. The boot
/// diagnostics (0702, 0740) expect 6665 from a header's A141.
const SEPARATED_AM: u32 = 0x6664;
const FAKE_CRC: u32 = 0x2beef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveType {
    None = 0,
    Sa1004 = 1,
    Q2040 = 2,
    Q2080 = 3,
    Sa4008 = 4,
}

impl DriveType {
    pub fn geometry(self) -> (usize, usize) {
        match self {
            DriveType::Q2040 => (512, 8),
            DriveType::Q2080 => (1172, 7),
            DriveType::Sa4008 => (202, 8),
            _ => (256, 4),
        }
    }

    /// An SA4000-interface drive (sector marks, 7.14 MHz).
    pub fn sa4000(self) -> bool {
        self == DriveType::Sa4008
    }

    pub fn words_per_track(self) -> usize {
        if self.sa4000() {
            SA4_WORDS_PER_TRACK
        } else {
            WORDS_PER_TRACK
        }
    }

    /// Time until SeekComplete after moving over `tracks` cylinders, from the
    /// one-track, average (a third of the way) and full access times of the
    /// SA1000, Q2000 and SA4000 OEM manuals. The Q2080's manual gives none:
    /// its average is Disk/Trend's, the others are the Q2040's.
    fn seek_ns(self, tracks: usize) -> u64 {
        let [one, average, full] = match self {
            DriveType::Q2040 => [15_000_000, 60_000_000, 100_000_000],
            DriveType::Q2080 => [15_000_000, 50_000_000, 100_000_000],
            DriveType::Sa4008 => [20_000_000, 65_000_000, 140_000_000],
            DriveType::Sa1004 | DriveType::None => [19_000_000, 70_000_000, 150_000_000],
        };
        let last = self.geometry().0 as u64 - 1;
        let third = last / 3;
        let tracks = (tracks as u64).clamp(1, last);
        if tracks <= third {
            one + (average - one) * (tracks - 1) / (third - 1)
        } else {
            average + (full - average) * (tracks - third) / (last - third)
        }
    }

    /// Time for one word to pass under the head.
    pub fn word_ns(self) -> u64 {
        if self.sa4000() {
            SA4_WORD_NS
        } else {
            DISK_WORD_NS
        }
    }
}

pub struct Sa1000Drive {
    pub kind: DriveType,
    pub path: Option<PathBuf>,
    pub cylinders: usize,
    pub heads: usize,
    tracks: Vec<u32>,
    pub cylinder: usize,
    pub head: usize,
    pub word_index: usize,
    current: u32,
    pub index: bool,
    pub seek_complete: bool,
    last_step: bool,
    step_count: i32,
    time_since_step: u32,
    direction_in: bool,
    dest_cylinder: usize,
    pub dirty: bool,
    /// Tracks changed since the last flush (flag per track, and their list).
    track_dirty: Vec<bool>,
    dirty_list: Vec<usize>,
    /// The file holds this pack in full, so tracks can be written in place.
    in_place: bool,
    file: Option<fs::File>,
    write_back: WriteBack,
}

impl Default for Sa1000Drive {
    fn default() -> Self {
        Self::new()
    }
}

impl Sa1000Drive {
    pub fn new() -> Self {
        let (c, h) = DriveType::None.geometry();
        let kind = DriveType::None;
        Sa1000Drive {
            kind: DriveType::None,
            path: None,
            cylinders: c,
            heads: h,
            tracks: vec![0; c * h * kind.words_per_track()],
            cylinder: 0,
            head: 0,
            word_index: 0,
            current: 0,
            index: false,
            seek_complete: true,
            last_step: false,
            step_count: 0,
            time_since_step: 0,
            direction_in: false,
            dest_cylinder: 0,
            dirty: false,
            track_dirty: vec![false; c * h],
            dirty_list: Vec::new(),
            in_place: false,
            file: None,
            write_back: WriteBack::every(FLUSH_EVERY),
        }
    }

    fn new_tracks(&mut self, in_place: bool) {
        self.track_dirty = vec![false; self.cylinders * self.heads];
        self.dirty_list.clear();
        self.in_place = in_place;
        self.file = None;
        self.write_back = WriteBack::every(FLUSH_EVERY);
    }

    pub fn reset(&mut self) {
        self.cylinder = 0;
        self.head = 0;
        self.word_index = 0;
        self.index = false;
        self.seek_complete = true;
        self.last_step = false;
    }

    /// Create a blank (unformatted) pack of the given type.
    pub fn new_pack(&mut self, kind: DriveType, path: &Path) {
        let (c, h) = kind.geometry();
        self.kind = kind;
        self.cylinders = c;
        self.heads = h;
        self.tracks = vec![0; c * h * kind.words_per_track()];
        self.path = Some(path.to_path_buf());
        self.dirty = true;
        self.new_tracks(false);
    }

    /// Install a pack's track words (cylinder-major, then head).
    pub fn set_pack(&mut self, kind: DriveType, tracks: Vec<u32>, path: &Path) {
        let (c, h) = kind.geometry();
        assert_eq!(tracks.len(), c * h * kind.words_per_track());
        self.kind = kind;
        self.cylinders = c;
        self.heads = h;
        self.tracks = tracks;
        self.path = Some(path.to_path_buf());
        self.dirty = true;
        self.new_tracks(false);
    }

    /// The words of one track.
    pub fn track_words(&self, cyl: usize, head: usize) -> &[u32] {
        let b = (cyl * self.heads + head) * self.kind.words_per_track();
        &self.tracks[b..b + self.kind.words_per_track()]
    }

    pub fn load(&mut self, path: &Path) -> io::Result<()> {
        let d = fs::read(path)?;
        if d.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty disk image"));
        }
        let kind = match d[0] {
            1 => DriveType::Sa1004,
            2 => DriveType::Q2040,
            3 => DriveType::Q2080,
            4 => DriveType::Sa4008,
            _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported SA1000 drive type")),
        };
        let (c, h) = kind.geometry();
        let n = c * h * kind.words_per_track();
        if d.len() < 1 + n * 3 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "short disk image"));
        }
        let mut tracks = Vec::with_capacity(n);
        for i in 0..n {
            let p = 1 + i * 3;
            tracks.push(d[p] as u32 | (d[p + 1] as u32) << 8 | (d[p + 2] as u32) << 16);
        }
        self.kind = kind;
        self.cylinders = c;
        self.heads = h;
        self.tracks = tracks;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        self.new_tracks(true);
        Ok(())
    }

    pub fn save(&mut self) -> io::Result<()> {
        let Some(path) = self.path.clone() else { return Ok(()) };
        if !self.dirty || self.kind == DriveType::None {
            return Ok(());
        }
        let mut out = Vec::with_capacity(1 + self.tracks.len() * 3);
        out.push(self.kind as u8);
        for &w in &self.tracks {
            out.extend_from_slice(&[w as u8, (w >> 8) as u8, (w >> 16) as u8]);
        }
        self.file = None;
        crate::host::media::write_atomic(&path, &out)?;
        self.dirty = false;
        for t in self.dirty_list.drain(..) {
            self.track_dirty[t] = false;
        }
        self.in_place = true;
        Ok(())
    }

    /// Write the changed tracks to the image file (the whole pack the first
    /// time, for a new one).
    pub fn flush(&mut self) -> io::Result<()> {
        if !self.dirty || self.kind == DriveType::None {
            return Ok(());
        }
        let Some(path) = self.path.clone() else { return Ok(()) };
        if !self.in_place {
            return self.save();
        }
        if self.file.is_none() {
            self.file = Some(fs::OpenOptions::new().write(true).open(&path)?);
        }
        let f = self.file.as_mut().unwrap();
        let mut buf = Vec::with_capacity(self.kind.words_per_track() * 3);
        for &t in &self.dirty_list {
            buf.clear();
            for &w in &self.tracks[t * self.kind.words_per_track()..(t + 1) * self.kind.words_per_track()] {
                buf.extend_from_slice(&[w as u8, (w >> 8) as u8, (w >> 16) as u8]);
            }
            f.seek(SeekFrom::Start(1 + (t * self.kind.words_per_track() * 3) as u64))?;
            f.write_all(&buf)?;
        }
        for t in self.dirty_list.drain(..) {
            self.track_dirty[t] = false;
        }
        self.dirty = false;
        Ok(())
    }

    /// Flush if tracks have waited long enough; called from the run loop.
    pub fn flush_due(&mut self) {
        if !self.write_back.due(self.dirty) {
            return;
        }
        let written = self.flush();
        if written.is_err() {
            // Opened afresh at the next try.
            self.file = None;
        }
        if let Some(e) = self.write_back.done(written) {
            eprintln!("rigid disk: writing to the pack failed ({e}); trying again");
        }
    }

    pub fn ready(&self) -> bool {
        self.kind != DriveType::None
    }

    #[inline]
    fn idx(&self) -> usize {
        (self.cylinder * self.heads + self.head) * self.kind.words_per_track() + self.word_index
    }

    pub fn set_head(&mut self, head: usize) {
        self.head = head % self.heads;
    }

    pub fn step(&mut self, direction_in: bool, step: bool) {
        if step && !self.last_step {
            if self.step_count == 0 {
                self.direction_in = direction_in;
            }
            self.time_since_step = 0;
            self.step_count += 1;
            self.seek_complete = false;
        }
        self.last_step = step;
    }

    fn write(&mut self, w: u32) {
        self.write_at(self.idx(), w);
    }

    fn write_at(&mut self, i: usize, w: u32) {
        self.tracks[i] = w;
        self.dirty = true;
        let t = i / self.kind.words_per_track();
        if !self.track_dirty[t] {
            self.track_dirty[t] = true;
            self.dirty_list.push(t);
        }
    }

    /// Advance one word; returns true if a buffered seek should start now.
    fn spin(&mut self, sched: &mut Scheduler<Ev>) {
        let i = self.idx();
        self.current = self.tracks[i];
        self.word_index += 1;
        if self.word_index == self.kind.words_per_track() {
            self.word_index = 0;
            self.index = true;
        } else {
            self.index = false;
        }
        // Buffered seeks: once 350 us pass without a step pulse, perform the seek.
        self.time_since_step = self.time_since_step.saturating_add((self.kind.word_ns() / 10) as u32);
        if self.time_since_step > 35_000 && self.step_count > 0 {
            let delta = self.step_count as i64 * if self.direction_in { 1 } else { -1 };
            self.dest_cylinder = (self.cylinder as i64 + delta).clamp(0, self.cylinders as i64 - 1) as usize;
            self.step_count = 0;
            sched.schedule(self.kind.seek_ns(delta.unsigned_abs() as usize), Ev::DiskSeekDone);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transfer {
    None,
    Read,
    Write,
    Verify,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    // write
    AutoPreamble,
    Preamble,
    AddressMark,
    Data,
    Crc,
    Complete,
    // read / verify
    WaitAm,
    RData,
    RCrc,
}

/// The word an SA4000's controller is still waiting for, its request for the
/// next one already made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Late {
    None,
    /// Read from the disk, not yet taken by the microcode.
    Read(u32),
    /// Its place on the disk has come, with these flags.
    Write { at: usize, flags: u32 },
    /// To be compared with this word of the disk.
    Verify(u32),
}

const SR_FIRMWARE: u8 = 0;
const SR_SEEK_COMPLETE: u8 = 1;
const SR_INDEX: u8 = 2;
const SR_SECTOR: u8 = 3;
const SR_READ_WORD: u8 = 4;
const SR_WRITE_WORD: u8 = 5;

pub struct ShugartController {
    pub drive: Sa1000Drive,
    write_enable: bool,
    write_crc: bool,
    transfer_enable: bool,
    firmware_enable: bool,
    drive_select: bool,
    head_select: usize,
    request: u8,
    verify_error: bool,
    crc_error: bool,
    overrun: bool,
    write_fault: bool,
    sector_found: bool,
    index_found: bool,
    read_word_ready: bool,
    read_data: u32,
    pipeline: [u16; 2],
    pipe_len: usize,
    transfer: Transfer,
    wphase: Phase,
    vphase: Phase,
    rphase: Phase,
    count: u32,
    late: Late,
    /// When the last word came round.
    word_at: u64,
    /// DUNNOCK_DISK_LOG: log controller commands.
    log: bool,
    last_kctl: u16,
}

impl Default for ShugartController {
    fn default() -> Self {
        Self::new()
    }
}

impl ShugartController {
    pub fn new() -> Self {
        ShugartController {
            drive: Sa1000Drive::new(),
            write_enable: false,
            write_crc: false,
            transfer_enable: false,
            firmware_enable: false,
            drive_select: false,
            head_select: 0,
            request: 6,
            verify_error: false,
            crc_error: false,
            overrun: false,
            write_fault: false,
            sector_found: false,
            index_found: false,
            read_word_ready: false,
            read_data: 0,
            pipeline: [0; 2],
            pipe_len: 0,
            transfer: Transfer::None,
            wphase: Phase::AutoPreamble,
            vphase: Phase::WaitAm,
            rphase: Phase::WaitAm,
            count: 0,
            late: Late::None,
            word_at: 0,
            log: std::env::var_os("DUNNOCK_DISK_LOG").is_some(),
            last_kctl: 0,
        }
    }

    pub fn reset(&mut self) {
        let drive = std::mem::take(&mut self.drive);
        *self = ShugartController::new();
        self.drive = drive;
        self.drive.reset();
    }

    fn push(&mut self, v: u16) {
        if self.pipe_len < 2 {
            self.pipeline[self.pipe_len] = v;
            self.pipe_len += 1;
        }
    }

    fn pop(&mut self) -> Option<u16> {
        if self.pipe_len == 0 {
            return None;
        }
        let v = self.pipeline[0];
        self.pipeline[0] = self.pipeline[1];
        self.pipe_len -= 1;
        Some(v)
    }

    fn seek_complete(&self) -> bool {
        self.drive.ready() && self.drive_select && self.drive.seek_complete
    }

    fn reset_transfer(&mut self) {
        self.transfer = Transfer::None;
        self.wphase = Phase::AutoPreamble;
        self.vphase = Phase::WaitAm;
        self.rphase = Phase::WaitAm;
        self.count = 0;
        self.pipe_len = 0;
        self.late = Late::None;
    }

    /// The word that did not come in time: an SA4000 waits a little longer.
    fn wait_for(&mut self, late: Late) {
        if self.drive.kind.sa4000() {
            self.late = late;
        } else {
            self.overrun = true;
        }
    }

    /// The word still waited for, if the microcode is there in time.
    fn take_late(&mut self, now: u64) -> Late {
        let late = std::mem::replace(&mut self.late, Late::None);
        if late != Late::None && now - self.word_at > SERVICE_LEAD_NS {
            self.overrun = true;
            return Late::None;
        }
        late
    }

    /// Write the microcode's next word, with `flags`, under the head.
    fn write_next(&mut self, flags: u32) {
        match self.pop() {
            Some(v) => self.drive.write(v as u32 | flags),
            None => {
                if flags != 0 || self.drive.kind.sa4000() {
                    self.drive.write(flags);
                }
                self.wait_for(Late::Write { at: self.drive.idx(), flags });
            }
        }
    }

    pub fn set_kctl(&mut self, v: u16, now: u64, wake: &mut u8) {
        if self.log && v != self.last_kctl {
            eprintln!(
                "disk KCtl {v:04x} cyl {} head {} word {} | verify {} crc {} overrun {} sector {} index {}",
                self.drive.cylinder, self.drive.head, self.drive.word_index, self.verify_error as u8, self.crc_error as u8, self.overrun as u8, self.sector_found as u8, self.index_found as u8
            );
        }
        self.last_kctl = v;
        self.write_enable = v & 0x0001 != 0;
        let wakeup_control = ((v & 0x0006) >> 1) as u8;
        self.write_crc = v & 0x0008 != 0;
        self.transfer_enable = v & 0x0010 != 0;
        self.firmware_enable = v & 0x0020 != 0;
        let direction_in = v & 0x0040 != 0;
        let step = v & 0x0080 != 0;
        self.drive_select = v & 0x0400 != 0;
        self.head_select = ((v & 0xf800) >> 11) as usize;
        self.request = wakeup_control | if self.transfer_enable { 4 } else { 0 };
        // Deselecting the drive or pulsing FaultClear (KCtl bit 9,
        // SAx000Initial.mc faultClearBit) clears a write fault.
        if !self.drive_select || v & 0x0200 != 0 {
            self.write_fault = false;
        }
        self.drive.step(direction_in, step);
        self.drive.set_head(self.head_select);

        let wake_now = match self.request {
            SR_FIRMWARE => self.firmware_enable,
            SR_SEEK_COMPLETE => self.seek_complete(),
            SR_INDEX => self.index_found,
            SR_SECTOR => self.sector_found,
            _ => false,
        };

        if self.transfer_enable {
            let new = if self.request == SR_WRITE_WORD {
                if self.write_enable {
                    Transfer::Write
                } else {
                    Transfer::Verify
                }
            } else {
                Transfer::Read
            };
            // A write's bits run from the command, not from the next word
            // boundary (Hardware Reference 6.1.3, TransferEnable). In whole
            // words, the one under the head is the first: a field never lies
            // later than on the drive, where the next sector leaves no room.
            if new == Transfer::Write && self.transfer == Transfer::None && self.drive.kind.sa4000() {
                self.drive.write(0);
                self.count = 1;
            }
            self.transfer = new;
        } else {
            self.reset_transfer();
        }

        // The CRC command comes in place of a data word, and as late as one.
        let late_crc = self.write_crc && matches!(self.late, Late::Write { .. });
        if late_crc {
            if let Late::Write { at, .. } = self.take_late(now) {
                self.drive.write_at(at, FAKE_CRC);
                self.wphase = Phase::Crc;
                self.count = 0;
            }
        }

        if wake_now {
            *wake |= 1 << T_DISK;
        } else if !late_crc {
            *wake &= !(1 << T_DISK);
        }
    }

    pub fn clr_kflags(&mut self, wake: &mut u8) {
        if self.request != SR_FIRMWARE && self.request != SR_SEEK_COMPLETE {
            *wake &= !(1 << T_DISK);
        }
        self.verify_error = false;
        self.crc_error = false;
        self.overrun = false;
        self.index_found = false;
        self.sector_found = false;
    }

    pub fn read_kstatus(&self) -> u16 {
        !((self.verify_error as u16)
            | (self.crc_error as u16) << 1
            | (self.overrun as u16) << 2
            | (self.write_fault as u16) << 3
            | (!self.drive.ready() as u16) << 4
            | (!self.drive.kind.sa4000() as u16) << 5 // ~SA1000/SA4000
            | (self.sector_status() as u16) << 6
            | (self.index_found as u16) << 7
            | (self.firmware_enable as u16) << 8
            | ((self.drive.cylinder == 0) as u16) << 9
            | (self.seek_complete() as u16) << 10
            | (((!self.head_select) & 0x1f) as u16) << 11)
    }

    /// KStatus bit 6, SectorFound/HeaderTag': an SA4000 drive's latched sector
    /// pulse; on an SA1000 drive, that the last mark was not a header's.
    fn sector_status(&self) -> bool {
        self.sector_found == self.drive.kind.sa4000()
    }

    pub fn read_ktest(&self) -> u16 {
        match self.drive.kind {
            DriveType::Q2040 => 0x40,
            DriveType::Q2080
                if (!self.head_select) & 0x10 == 0 => {
                    0x40
                }
            _ => 0,
        }
    }

    pub fn set_kodata(&mut self, v: u16, now: u64, wake: &mut u8) {
        match self.take_late(now) {
            Late::Write { at, flags } => return self.drive.write_at(at, v as u32 | flags),
            Late::Verify(on_disk) => {
                self.verify_error |= v as u32 != on_disk;
                return;
            }
            Late::Read(_) | Late::None => {}
        }
        self.push(v);
        if self.request == SR_WRITE_WORD {
            *wake &= !(1 << T_DISK);
        }
    }

    pub fn read_kidata(&mut self, now: u64, wake: &mut u8) -> u16 {
        if let Late::Read(word) = self.take_late(now) {
            return word as u16;
        }
        if !self.read_word_ready {
            self.overrun = true;
        }
        if self.request == SR_READ_WORD {
            *wake &= !(1 << T_DISK);
        }
        self.read_word_ready = false;
        self.read_data as u16
    }

    pub fn seek_done(&mut self, wake: &mut u8) {
        self.drive.cylinder = self.drive.dest_cylinder;
        self.drive.seek_complete = true;
        if self.request == SR_SEEK_COMPLETE && self.seek_complete() {
            *wake |= 1 << T_DISK;
        }
    }

    /// A new word has rotated under the head.
    pub fn disk_word(&mut self, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        self.drive.spin(sched);
        if self.drive.index {
            self.index_found = true;
            if self.request == SR_INDEX {
                *wake |= 1 << T_DISK;
            }
        }
        if self.late != Late::None {
            self.overrun = true;
            self.late = Late::None;
        }
        self.word_at = sched.now();
        if self.read_word_ready && self.transfer_enable && self.transfer == Transfer::Read && self.rphase == Phase::RData {
            self.wait_for(Late::Read(self.read_data));
        }
        self.read_word_ready = true;
        self.read_data = self.drive.current;
        // Sector marks: the SA4000 drive's own pulse at each sector start,
        // the first together with the index pulse;
        // an SA1000 drive has none, and the header's address mark serves.
        let word = self.drive.word_index;
        let sector_mark = if self.drive.kind.sa4000() { word.is_multiple_of(SA4_SECTOR_WORDS) && word < SA4_SECTORS * SA4_SECTOR_WORDS } else { self.read_data == HEADER_AM };
        if sector_mark {
            self.sector_found = true;
            if self.drive.kind.sa4000() && self.request == SR_SECTOR {
                *wake |= 1 << T_DISK;
            }
        }
        if !self.transfer_enable {
            return;
        }
        let mut wk = false;
        let wants_write = self.request == SR_WRITE_WORD;
        match self.transfer {
            Transfer::Write => match self.wphase {
                Phase::AutoPreamble => {
                    self.drive.write(0);
                    self.count += 1;
                    if self.count > 1 {
                        self.count = 0;
                        self.wphase = Phase::Preamble;
                        wk = wants_write;
                    }
                }
                Phase::Preamble => {
                    self.write_next(0);
                    wk = wants_write;
                    self.count += 1;
                    if self.count > 4 {
                        self.count = 0;
                        self.wphase = Phase::AddressMark;
                    }
                }
                Phase::AddressMark => {
                    self.write_next(AM_FLAG);
                    wk = wants_write;
                    self.wphase = Phase::Data;
                }
                Phase::Data => {
                    wk = wants_write;
                    if self.write_crc {
                        self.wphase = Phase::Crc;
                        self.count = 0;
                        self.drive.write(FAKE_CRC);
                    } else {
                        self.count += 1;
                        self.write_next(0);
                    }
                }
                Phase::Crc => {
                    self.drive.write(0x2dead);
                    self.count += 1;
                    wk = wants_write;
                    if self.count > 1 {
                        self.wphase = Phase::Complete;
                    }
                }
                _ => {}
            },
            Transfer::Verify => match self.vphase {
                Phase::WaitAm => {
                    if self.read_data & AM_FLAG != 0 {
                        wk = true;
                        self.vphase = Phase::RData;
                        self.crc_error = true;
                        if self.pipe_len == 0 {
                            self.push(0);
                        }
                    }
                }
                Phase::RData => {
                    let wd = self.pop();
                    if self.read_data & 0x20000 != 0 {
                        self.crc_error = self.read_data != FAKE_CRC;
                        self.vphase = Phase::RCrc;
                    } else if wd.is_none() && self.drive.kind.sa4000() {
                        self.late = Late::Verify(self.read_data);
                    } else if wd.unwrap_or(0) as u32 != self.read_data {
                        self.verify_error = true;
                    }
                    wk = true;
                }
                _ => {
                    self.pop();
                    wk = true;
                }
            },
            Transfer::Read => match self.rphase {
                Phase::WaitAm => {
                    if self.read_data & AM_FLAG != 0 {
                        wk = true;
                        self.rphase = Phase::RData;
                        if !self.drive.kind.sa4000() {
                            self.read_data = SEPARATED_AM | (self.read_data & 3);
                        }
                    }
                }
                Phase::RData => {
                    if self.read_data & 0x20000 != 0 {
                        if self.read_data != FAKE_CRC {
                            self.crc_error = true;
                        }
                        self.rphase = Phase::RCrc;
                    }
                    wk = true;
                }
                _ => {
                    self.pop();
                    wk = true;
                }
            },
            Transfer::None => {}
        }
        if wk {
            *wake |= 1 << T_DISK;
        }
    }
}

#[cfg(test)]
mod boot_diagnostic_tests {
    //! What Xerox's boot diagnostics (MoonBoot, on the Rigid Disk Diagnostics
    //! floppy) measure on the drives: tests 0700-0703, 0704-0709, 0738-0741.
    use super::*;

    const SELECT: u16 = 0x0420;
    const READ: u16 = 0x0430;
    const SECTOR_FOUND: u16 = 0x40;

    struct Bench {
        disk: ShugartController,
        sched: Scheduler<Ev>,
        wake: u8,
    }

    impl Bench {
        /// A drive whose track 0 has one field at word 12, after `mark`.
        fn new(kind: DriveType, mark: u32) -> Bench {
            let mut disk = ShugartController::new();
            disk.drive.new_pack(kind, Path::new("/dev/null"));
            disk.drive.tracks[12..15].copy_from_slice(&[AM_FLAG | mark, 0x1111, 0x2222]);
            Bench { disk, sched: Scheduler::new(), wake: 0 }
        }

        fn kctl(&mut self, v: u16) {
            self.disk.set_kctl(v, self.sched.now(), &mut self.wake);
        }

        fn word(&mut self) {
            self.sched.advance(self.disk.drive.kind.word_ns());
            self.disk.disk_word(&mut self.sched, &mut self.wake);
        }

        fn kidata(&mut self) -> u16 {
            self.disk.read_kidata(self.sched.now(), &mut self.wake)
        }

        fn sector_found(&self) -> bool {
            !self.disk.read_kstatus() & SECTOR_FOUND != 0
        }
    }

    #[test]
    fn an_address_mark_reads_back_as_the_data_separator_sees_it() {
        for (kind, mark, seen) in [(DriveType::Q2040, 0xa141, 0x6665), (DriveType::Sa1004, 0xa143, 0x6667), (DriveType::Sa4008, 0xffff, 0xffff)] {
            let mut b = Bench::new(kind, mark);
            b.kctl(READ);
            while b.wake == 0 {
                b.word();
            }
            assert_eq!(b.kidata(), seen, "{kind:?}");
            b.word();
            assert_eq!(b.kidata(), 0x1111);
        }
    }

    #[test]
    fn an_sa4000s_sector_pulse_comes_with_the_index_and_stays_until_cleared() {
        let mut b = Bench::new(DriveType::Sa4008, 0xffff);
        b.kctl(SELECT);
        for _ in 0..SA4_WORDS_PER_TRACK {
            b.word();
        }
        assert!(b.disk.index_found && b.sector_found());
        b.disk.clr_kflags(&mut b.wake);
        let mut words = 0;
        while !b.sector_found() {
            b.word();
            words += 1;
        }
        assert_eq!(words, SA4_SECTOR_WORDS);
        b.word();
        assert!(b.sector_found());
    }

    #[test]
    fn a_word_taken_three_cycles_into_the_next_is_no_overrun_on_an_sa4000() {
        for (late_ns, overrun) in [(SERVICE_LEAD_NS, false), (SERVICE_LEAD_NS + 1, true)] {
            let mut b = Bench::new(DriveType::Sa4008, 0xffff);
            b.kctl(READ);
            while b.wake == 0 {
                b.word();
            }
            b.kidata();
            b.word();
            b.word();
            b.sched.advance(late_ns);
            let word = b.kidata();
            assert_eq!(b.disk.overrun, overrun);
            if !overrun {
                assert_eq!(word, 0x1111);
                assert_ne!(b.wake, 0, "the next word still asks for service");
                assert_eq!(b.kidata(), 0x2222);
            }
        }
    }

    #[test]
    fn a_word_written_three_cycles_late_still_lands_in_its_place_on_an_sa4000() {
        const WRITE: u16 = 0x0433;
        let mut b = Bench::new(DriveType::Sa4008, 0xffff);
        b.kctl(WRITE);
        while b.wake == 0 {
            b.word();
        }
        for data in 1..=8 {
            b.word();
            b.sched.advance(SERVICE_LEAD_NS);
            b.disk.set_kodata(data, b.sched.now(), &mut b.wake);
        }
        assert!(!b.disk.overrun);
        let written: Vec<u32> = b.disk.drive.tracks.iter().copied().filter(|&w| (1..=8).contains(&(w & 0xffff))).collect();
        assert_eq!(written, [1, 2, 3, 4, 5, AM_FLAG | 6, 7, 8]);
    }

    #[test]
    fn a_crc_asked_for_three_cycles_late_still_ends_the_field_on_an_sa4000() {
        const WRITE: u16 = 0x0433;
        const WRITE_CRC: u16 = 0x043b;
        let mut b = Bench::new(DriveType::Sa4008, 0xffff);
        b.kctl(WRITE);
        while b.wake == 0 {
            b.word();
        }
        for data in 1..=8 {
            b.word();
            b.sched.advance(SERVICE_LEAD_NS);
            b.disk.set_kodata(data, b.sched.now(), &mut b.wake);
        }
        b.word();
        b.sched.advance(SERVICE_LEAD_NS);
        b.kctl(WRITE_CRC);
        assert_ne!(b.wake, 0, "the next word still asks for service");
        b.word();
        assert!(!b.disk.overrun);
        let end = b.disk.drive.tracks.iter().position(|&w| w == 8).unwrap();
        assert_eq!(b.disk.drive.tracks[end + 1], FAKE_CRC);
    }

    #[test]
    fn a_write_starts_in_the_word_under_the_head_on_an_sa4000() {
        const WRITE: u16 = 0x0433;
        for after in [0, SA4_WORD_NS / 2, SA4_WORD_NS - 1] {
            let mut b = Bench::new(DriveType::Sa4008, 0xffff);
            b.word();
            b.sched.advance(after);
            b.kctl(WRITE);
            assert_eq!(b.wake, 0);
            b.word();
            assert_ne!(b.wake, 0, "the first word is asked for one word later, {after} ns into the word");
        }
    }

    /// The formatter needs the words between two sectors to reach the next
    /// sector mark in time; one word fewer and it loses a turn now and then.
    #[test]
    fn an_sa4000s_turn_is_18000_bytes_in_28_whole_sectors() {
        let mut b = Bench::new(DriveType::Sa4008, 0xffff);
        b.kctl(SELECT);
        let mut marks = Vec::new();
        for _ in 0..SA4_WORDS_PER_TRACK {
            b.word();
            if b.sector_found() {
                marks.push(b.disk.drive.word_index);
                b.disk.clr_kflags(&mut b.wake);
            }
        }
        assert_eq!(SA4_WORDS_PER_TRACK * 2, 18000);
        assert_eq!(marks, (1..28).chain([0]).map(|s| s * 321).collect::<Vec<_>>());
    }

    #[test]
    fn seeks_take_the_time_the_drives_manuals_give() {
        let ms = |kind: DriveType, tracks| kind.seek_ns(tracks) / 1_000_000;
        assert_eq!([1, 170, 511].map(|n| ms(DriveType::Q2040, n)), [15, 60, 100]);
        assert_eq!([1, 85, 255].map(|n| ms(DriveType::Sa1004, n)), [19, 70, 150]);
        assert_eq!([1, 67, 201].map(|n| ms(DriveType::Sa4008, n)), [20, 65, 140]);
    }
}

#[cfg(test)]
mod write_back_tests {
    use super::*;

    #[test]
    fn changed_tracks_reach_the_file_before_exit() {
        let p = std::env::temp_dir().join(format!("dunnock-sa1000-{}.dsk", std::process::id()));
        let _ = fs::remove_file(&p);
        let mut d = Sa1000Drive::new();
        d.new_pack(DriveType::Sa1004, &p);
        d.flush().unwrap(); // a new pack is written whole
        d.cylinder = 3;
        d.head = 1;
        d.word_index = 100;
        d.write(0x1_2345);
        assert!(d.dirty);
        d.flush().unwrap();
        assert!(!d.dirty);
        let mut e = Sa1000Drive::new();
        e.load(&p).unwrap();
        assert_eq!(e.track_words(3, 1)[100], 0x1_2345);
        let _ = fs::remove_file(&p);
    }
}
