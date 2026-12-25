//! The disc controller and its two 8-inch drives.
//!
//! The controller is no chip with a data sheet: this is what the driver at
//! 97E3-9E60 (software 6.3) shows of it.  Every command, down to setting one
//! of its registers, is answered with an interrupt.
//!
//! | Port  | Write                              | Read                      |
//! |-------|------------------------------------|---------------------------|
//! | 60    | reset, without an interrupt        |                           |
//! | 61    | seek to a cylinder                 |                           |
//! | 62    | write a sector                     |                           |
//! | 63    | read a sector                      |                           |
//! | 64    | select a drive (bit 4 set), format |                           |
//! |       | a track (08)                       |                           |
//! | 65 66 | load and unload the heads          |                           |
//! | 68 6A | a register's value, its number     |                           |
//! | 6C    |                                    | the drive's state         |
//! | 6D    |                                    | bit 0: busy               |
//! | 6E    |                                    | how the last command went |

use crate::host::media::floppy::{FloppyImage, Mode, Sector, Track};
use std::io;
use std::path::PathBuf;

const MS: u64 = 1_000_000;
/// One turn at 360 rpm.
const TURN_NS: u64 = 166_666_667;
const SEEK_TRACK_NS: u64 = 3 * MS;
const SEEK_SETTLE_NS: u64 = 15 * MS;
/// How long the controller takes over a command that moves nothing.
const COMMAND_NS: u64 = 50_000;
/// A transfer without the wait for the disc (`fast`).
const FAST_NS: u64 = MS;

/// The driver takes any of B8 for an error; which bit is which is not known.
const NOT_FOUND: u8 = 0x10;
const OK: u8 = 0;

const CYLINDERS: u8 = 77;

/// The track that a formatting stream records: a byte and its clock bits
/// for each byte of the track, single density, gaps and marks included.
/// A mark is a byte with the clock C7: FE begins a sector's address
/// (cylinder, head, sector, size, CRC), FB or F8 its data.  The stream may
/// be longer than a track, which ends where it began.
pub(super) fn recorded(stream: &[u8]) -> Track {
    const MARK_CLOCK: u8 = 0xc7;
    const TRACK_BYTES: usize = 5208;
    let cells: Vec<(u8, u8)> = stream.as_chunks::<2>().0.iter().map(|&[byte, clock]| (byte, clock)).take(TRACK_BYTES).collect();
    let mut track = Track { mode: Mode::Fm500, sectors: Vec::new() };
    let mut address = None;
    for (i, (byte, clock)) in cells.iter().enumerate() {
        let bytes = |len: usize| cells.get(i + 1..i + 1 + len).map(|cells| cells.iter().map(|cell| cell.0).collect::<Vec<u8>>());
        match (byte, clock) {
            (0xfe, &MARK_CLOCK) => address = bytes(4),
            (0xfb | 0xf8, &MARK_CLOCK) => {
                let Some([c, h, r, n]) = address.take().and_then(|a| <[u8; 4]>::try_from(a).ok()) else { continue };
                if let Some(data) = (n <= 3).then(|| bytes(128 << n)).flatten() {
                    track.sectors.push(Sector { c, h, r, n, data, deleted: *byte == 0xf8, crc_error: false });
                }
            }
            _ => {}
        }
    }
    track
}

#[derive(Default)]
struct Drive {
    disc: Option<FloppyImage>,
    cylinder: u8,
    /// A disc went in or out since the drive was last deselected.
    changed: bool,
}

/// What a command leaves the machine to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Interrupt after this long.
    Answer(u64),
    /// Move this sector between the disc and memory, then `transferred`.
    Read(u8),
    Write(u8),
    /// Record a whole track from memory.
    Format,
}

#[derive(Default)]
pub struct Controller {
    drives: [Drive; 2],
    /// The last selection written to port 64 (see `selected`).
    select: u8,
    value: u8,
    registers: [u8; 32],
    status: u8,
    /// Do not wait for the disc to turn.
    pub fast: bool,
}

impl Controller {
    /// Power-on: the discs stay in.
    pub fn reset(&mut self) {
        let drives = std::mem::take(&mut self.drives);
        *self = Controller { drives, fast: self.fast, ..Controller::default() };
    }

    /// The drive in use: 0 the left one, whose select bit (5) is set.
    fn selected(&self) -> usize {
        usize::from(self.select & 0x20 == 0)
    }

    pub fn read(&self, port: u8) -> u8 {
        match port {
            // A single-sided disc is not ready when its second side is
            // selected: so the software tells one.
            0x6c => {
                let drive = &self.drives[self.selected()];
                let bit = |on: bool, bit: u8| if on { bit } else { 0 };
                self.select & 0x60
                    | bit(drive.disc.as_ref().is_some_and(|d| d.write_protected), 0x10)
                    | bit(drive.changed, 0x08)
                    | bit(drive.disc.as_ref().is_some_and(|d| self.head() == 0 || d.double_sided()), 0x04)
                    | bit(drive.cylinder == 0, 0x02)
            }
            // Never busy: a command that takes long answers late instead.
            0x6d => 0xfe,
            0x6e => self.status,
            _ => 0xff,
        }
    }

    pub fn write(&mut self, port: u8, v: u8) -> Action {
        match port {
            0x60 => self.status = OK,
            0x61 => {
                let selected = self.selected();
                let drive = &mut self.drives[selected];
                let to = v.min(CYLINDERS - 1);
                let tracks = u64::from(drive.cylinder.abs_diff(to));
                drive.cylinder = to;
                self.status = OK;
                return Action::Answer(if self.fast { FAST_NS } else { SEEK_SETTLE_NS + tracks * SEEK_TRACK_NS });
            }
            // Bit 7 says the second side once more.
            0x62 => return Action::Write(v & 0x7f),
            0x63 => return Action::Read(v & 0x7f),
            0x64 if v & 0x10 != 0 => {
                let before = self.selected();
                self.select = v;
                if self.selected() != before {
                    self.drives[before].changed = false;
                }
                return Action::Answer(COMMAND_NS);
            }
            0x64 if v == 0x08 => return Action::Format,
            // The other ways to read and write a sector, which take its
            // number in bits 1-7, are not known: no disc has needed them.
            0x64 => {
                self.status = NOT_FOUND;
                return Action::Answer(COMMAND_NS);
            }
            0x65 | 0x66 => return Action::Answer(COMMAND_NS),
            0x68 => {
                self.value = v;
                return Action::Answer(COMMAND_NS);
            }
            0x6a => {
                self.registers[usize::from(v & 31)] = self.value;
                return Action::Answer(COMMAND_NS);
            }
            _ => {}
        }
        Action::None
    }

    /// The side of the disc in use.
    fn head(&self) -> usize {
        usize::from(self.select & 0x40 != 0)
    }

    /// The sector under the selected drive's head.
    fn sector(&mut self, r: u8) -> Option<&mut Sector> {
        let (selected, head) = (self.selected(), self.head());
        let drive = &mut self.drives[selected];
        let track = drive.disc.as_mut()?.track_mut(usize::from(drive.cylinder), head)?;
        let i = track.find(r)?;
        Some(&mut track.sectors[i])
    }

    /// Read sector `r`.  None, and the status says so, if it is not there.
    pub fn read_sector(&mut self, r: u8) -> Option<Vec<u8>> {
        let data = self.sector(r).filter(|s| !s.crc_error).map(|s| s.data.clone());
        self.status = if data.is_some() { OK } else { NOT_FOUND };
        data
    }

    /// How many bytes sector `r` takes, if it can be written.
    pub fn writable(&mut self, r: u8) -> Option<usize> {
        let protected = self.drives[self.selected()].disc.as_ref().is_none_or(|d| d.write_protected);
        let len = self.sector(r).filter(|_| !protected).map(|s| s.data.len());
        self.status = if len.is_some() { OK } else { NOT_FOUND };
        len
    }

    /// Write the start of sector `r`, which is `writable`.
    pub fn write_sector(&mut self, r: u8, bytes: &[u8]) {
        if let Some(sector) = self.sector(r) {
            sector.data[..bytes.len()].copy_from_slice(bytes);
            sector.crc_error = false;
            let selected = self.selected();
            if let Some(disc) = &mut self.drives[selected].disc {
                disc.modified = true;
            }
        }
    }

    /// Record the track under the head from the stream `recorded` parses.
    pub fn format(&mut self, stream: &[u8]) {
        let (selected, head) = (self.selected(), self.head());
        let drive = &mut self.drives[selected];
        self.status = NOT_FOUND;
        if let Some(disc) = drive.disc.as_mut().filter(|d| !d.write_protected) {
            disc.set_track(usize::from(drive.cylinder), head, recorded(stream));
            self.status = OK;
        }
    }

    /// How long recording a track takes: up to a turn for the index hole,
    /// then a turn.
    pub fn format_ns(&self, now: u64) -> u64 {
        if self.fast { FAST_NS } else { 2 * TURN_NS - now % TURN_NS }
    }

    /// How long from `now` until sector `r` has passed the head.
    pub fn transfer_ns(&self, now: u64, r: u8) -> u64 {
        let drive = &self.drives[self.selected()];
        let track = drive.disc.as_ref().and_then(|d| d.track(usize::from(drive.cylinder), self.head()));
        match track.and_then(|t| Some((t.find(r)? as u64, t.sectors.len() as u64))) {
            _ if self.fast => FAST_NS,
            Some((position, sectors)) => {
                let start = position * TURN_NS / sectors;
                (start + TURN_NS - now % TURN_NS) % TURN_NS + TURN_NS / sectors
            }
            // It looks for two turns before it gives up.
            None => 2 * TURN_NS,
        }
    }

    pub fn disc(&self, drive: usize) -> Option<&FloppyImage> {
        self.drives[drive].disc.as_ref()
    }

    /// The machine a disc is for: the left one's, or with a master there the
    /// right one's, as a master modifies only a system disc of its machine.
    pub fn identity(&self) -> Option<u8> {
        self.drives.iter().filter_map(|d| d.disc.as_ref()).find_map(super::boot::identity)
    }

    /// Put a disc in a drive or take it out, saving the one that was there.
    pub fn insert(&mut self, drive: usize, disc: Option<FloppyImage>) -> io::Result<()> {
        self.save(drive)?;
        self.drives[drive].disc = disc;
        self.drives[drive].changed = true;
        Ok(())
    }

    pub fn save(&mut self, drive: usize) -> io::Result<()> {
        self.drives[drive].disc.as_mut().map_or(Ok(()), FloppyImage::save_if_modified)
    }

    pub fn flush_due(&mut self) {
        for disc in self.drives.iter_mut().filter_map(|d| d.disc.as_mut()) {
            disc.flush_due();
        }
    }

    /// The file a drive's disc is saved to.
    pub fn file(&self, drive: usize) -> Option<PathBuf> {
        self.disc(drive).map(|d| d.path.clone())
    }
}
