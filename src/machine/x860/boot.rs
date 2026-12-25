//! Loading the system disc's first program, which on the real machine the
//! boot ROM does.  No copy of that ROM has turned up; what it must do is
//! plain from the discs.
//!
//! Cylinder 0 has 26 sectors of labels.  The other cylinders have eight
//! sectors of 512 bytes, each with a header: its type, the previous and the
//! next sector of its chain (cylinder, sector), a kind, a flag that ends a
//! segment, and FF.  Bit 7 of a sector number is the second side.  The
//! program is a chain, and the label of the disc says where it starts.  Its
//! sectors end in a CRC, and hold load records.

use crate::host::media::floppy::FloppyImage;

/// Where the program starts on a disc whose label does not say.
const FIRST: (u8, u8) = (1, 4);
/// The label HDR1 is sector 8 of cylinder 0.  After the extent of the one
/// file it describes, it has the start of the program: two digits of
/// cylinder, one of side and two of sector, in EBCDIC.
const LABEL: u8 = 8;
const LABEL_START: std::ops::Range<usize> = 85..90;
const SECOND_SIDE: u8 = 0x80;
const HEADER: usize = 8;
const CRC_AT: usize = 510;
const SECTORS: usize = 2 * 76 * 8;
/// The type of a sector in a chain, and the kind that is a program.
const CHAIN: u8 = 0x04;
const PROGRAM: u8 = 0x28;

/// Why a disc does not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotSystemDisc,
    /// The program goes on at a cylinder and sector that cannot be read.
    Unreadable(u8, u8),
    /// The CRC of a cylinder and sector is wrong.
    Damaged(u8, u8),
    BadProgram,
}

impl Refusal {
    /// The code on the diagnostic panel, from the E Codes of the Reference
    /// Manual (2-10): E599 is a disc that is not a system disc. For one that
    /// is not understood it has "E1xx", which the software writes as E100.
    pub fn code(self) -> u16 {
        match self {
            Refusal::NotSystemDisc => 0xe599,
            Refusal::Unreadable(..) | Refusal::Damaged(..) | Refusal::BadProgram => 0xe100,
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refusal::NotSystemDisc => write!(f, "This is not a system disc"),
            Refusal::Unreadable(cylinder, r) => write!(f, "The program goes on at cylinder {cylinder}, sector {r}, which cannot be read"),
            Refusal::Damaged(cylinder, r) => write!(f, "Cylinder {cylinder}, sector {r} is damaged"),
            Refusal::BadProgram => write!(f, "The program on this disc cannot be read"),
        }
    }
}

/// The software in memory, ready to run.
pub struct Program {
    pub memory: Vec<u8>,
    pub entry: u16,
}

fn sector(disc: &FloppyImage, (cylinder, r): (u8, u8)) -> Option<&[u8]> {
    let track = disc.track(usize::from(cylinder), usize::from(r & SECOND_SIDE != 0))?;
    let data = &track.sectors[track.find(r & !SECOND_SIDE)?].data;
    (data.len() == 512).then_some(data)
}

/// Where the label says the program starts.
fn first(disc: &FloppyImage) -> Option<(u8, u8)> {
    let track = disc.track(0, 0)?;
    let field = track.sectors[track.find(LABEL)?].data.get(LABEL_START)?;
    let digit = |i: usize| field[i].checked_sub(0xf0).filter(|d| *d <= 9);
    let side = if digit(2)? == 0 { 0 } else { SECOND_SIDE };
    Some((digit(0)? * 10 + digit(1)?, (digit(3)? * 10 + digit(4)?) | side))
}

/// CRC-CCITT, from FFFF.
pub(super) fn crc(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc, _| if crc & 0x8000 != 0 { crc << 1 ^ 0x1021 } else { crc << 1 })
    })
}

/// Load the program of a system disc.
pub fn load(disc: &FloppyImage) -> Result<Program, Refusal> {
    let mut at = first(disc).unwrap_or(FIRST);
    let start = sector(disc, at).filter(|s| s[0] == CHAIN && s[5] == PROGRAM);
    if start.is_none() {
        return Err(Refusal::NotSystemDisc);
    }
    let mut records = Vec::new();
    // The segment that starts the system is the chain's first; a chain that
    // loops ends after as many sectors as a disc has.
    for _ in 0..SECTORS {
        let (cylinder, r) = (at.0, at.1 & !SECOND_SIDE);
        let s = sector(disc, at).ok_or(Refusal::Unreadable(cylinder, r))?;
        if crc(&s[..CRC_AT]).to_be_bytes() != s[CRC_AT..] {
            return Err(Refusal::Damaged(cylinder, r));
        }
        records.extend_from_slice(&s[HEADER..CRC_AT]);
        if s[6] & 1 != 0 {
            break;
        }
        at = (s[3], s[4]);
    }
    run(&records).ok_or(Refusal::BadProgram)
}

/// Carry out the load records.
fn run(records: &[u8]) -> Option<Program> {
    let mut memory = vec![0; 0x10000];
    let mut address = 0;
    let mut entry = None;
    let mut rest = records.iter().copied();
    let word = |rest: &mut dyn Iterator<Item = u8>| Some(u16::from_be_bytes([rest.next()?, rest.next()?]));
    // A count of 0 in one byte is 256.
    let count = |n: u8| if n == 0 { 256 } else { usize::from(n) };
    loop {
        let (value, len) = match rest.next()? {
            // Bytes.
            0x03 => (None, count(rest.next()?)),
            // One value, a short and a long run of it.
            0x06 => (Some(rest.next()?), count(rest.next()?)),
            0x07 => (Some(rest.next()?), usize::from(word(&mut rest)?)),
            0x08 => {
                entry = Some(word(&mut rest)?);
                continue;
            }
            0x09 => {
                address = usize::from(word(&mut rest)?);
                continue;
            }
            0x10 => return Some(Program { memory, entry: entry? }),
            _ => return None,
        };
        for byte in memory.get_mut(address..address + len)? {
            *byte = match value {
                Some(v) => v,
                None => rest.next()?,
            };
        }
        address += len;
    }
}

/// The identity a machine needs to run this disc.  A system disc works only
/// on the machine it was made on: its options page has that machine's
/// serial number and, after it, the byte its port 31 reads as, in two
/// characters whose low halves are the digits.  A master disc has none.
pub fn identity(disc: &FloppyImage) -> Option<u8> {
    const PATTERN: &[u8] = b"\xfcX???\xad???????\xfc";
    let matches = |s: &[u8]| s.iter().zip(PATTERN).all(|(byte, p)| *p == b'?' || byte == p);
    let digits = |s: &[u8]| match s[PATTERN.len()..] {
        [a @ 0x30..=0x3f, b @ 0x30..=0x3f, 0xfc] => Some(a << 4 | b & 0x0f),
        _ => None,
    };
    let sectors = disc.tracks.iter().skip(1).filter_map(|t| t[0].as_ref()).flat_map(|t| &t.sectors);
    sectors.flat_map(|s| s.data.windows(PATTERN.len() + 3)).filter(|s| matches(s)).find_map(digits)
}
