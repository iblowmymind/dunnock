//! New 8010 rigid disks as the 8010 diagnostics' formatter leaves them.
//!
//! Observed by running Format (10/42 Megabyte Storage Diagnostic Program 8.0
//! of 11-Mar-88, floppy 130P26300; Logon Xerox/wizard; old bad page table not
//! restored; bad page table reconstructed; no media scan) on a Q2040 and
//! reading every track back:
//!
//! * every track holds 16 sectors; sector s's header address mark sits at
//!   word 33 (s = 0) or 32 + 315 s, followed by the header (cylinder,
//!   head << 8 | sector), its CRC and two trailer words; the label field's
//!   mark is 16 words after the header mark (12 words: 10 label words and
//!   two zeros) and the data field's 42 words after it (256 words);
//! * the formatter's last pattern is AAAA: every label is AAAA except word 5,
//!   AAAA + sector (the page within the track), and every data word is AAAA;
//! * cylinder 0 is rewritten by "Writing and verifying cylinder 0" with its
//!   fields one word earlier (label +15, data +41, three trailer words):
//!   page 0 is the root page of the physical volume "Rd0" and page 1 its empty
//!   bad page table, both labelled with the volume's unique ID (processor ID
//!   and a sequence number) and type 1; the other pages carry a fixed
//!   verify pattern, their label's word 5 counting up from EF44 + page.
//!
//! The same Format on an SA4008 (29 Megabyte Storage Diagnostic Program 8.0)
//! differs in two ways: each of its 28 sectors starts at the drive's own
//! sector pulse, with the header's synchronizing word 8 words after it, the
//! label's 24 and the data's 50 (give or take one, as the processor's cycles
//! fall); and word 5 of a label counts the pages of the whole pack, or on the last
//! cylinder, which the diagnostics keep for themselves, its own.

use super::disk::{DriveType, Sa1000Drive, SA4_SECTORS, SA4_SECTOR_WORDS};
use std::path::Path;

const HEADER_AM: u32 = 0x1a141;
const FIELD_AM: u32 = 0x1a143;
/// An SA4000 drive has no address marks: a word of ones synchronizes every field.
const SYNC: u32 = 0x1ffff;
const CRC: u32 = 0x2beef;
const TRAILER: u32 = 0x2dead;
/// The formatter's last test pattern.
const PATTERN: u32 = 0xaaaa;
/// Sectors per track for `kind`.
fn sectors(kind: DriveType) -> usize {
    if kind.sa4000() {
        SA4_SECTORS
    } else {
        16
    }
}

/// The data of cylinder 0's verify-pattern pages.
const VERIFY_DATA: [u16; 256] = [
    0xa6ca, 0x3f76, 0x7f6a, 0x451f, 0x0f5d, 0x9a76, 0x6f33, 0x89ff, 0xc7d3, 0x4503, 0x2019, 0xf8fe,
    0x588f, 0x63d0, 0xae5e, 0x43d8, 0x8c4c, 0xf9bc, 0x1580, 0xbf69, 0x6c5e, 0x7fd6, 0x5bbc, 0xa8c5,
    0xb356, 0x8f53, 0xaae3, 0x1d12, 0x0c4c, 0x1a62, 0x4a0a, 0x850d, 0xb2bc, 0xae71, 0x2e18, 0xb244,
    0xa254, 0x0d37, 0x66ef, 0x83a9, 0x5647, 0xc097, 0xe927, 0xf8cd, 0x202a, 0x4583, 0x240d, 0xc92c,
    0x4f5a, 0x6587, 0x3517, 0x4e48, 0x2ead, 0x950e, 0xa455, 0xe4fe, 0xc688, 0x7ab8, 0x3e97, 0xfa34,
    0x1535, 0xd034, 0x898d, 0x0a91, 0xd741, 0x084f, 0xeb12, 0x8318, 0xe2d9, 0x0997, 0x3de0, 0xb632,
    0x5ce8, 0x2525, 0x75e9, 0x9a63, 0x9c66, 0x0a42, 0x0624, 0x85c3, 0x3e58, 0x50cb, 0xde2b, 0x3ae7,
    0x6ea0, 0xa876, 0x3b14, 0x2a72, 0xd219, 0xedbd, 0xd1ab, 0x5d17, 0xc035, 0x2bc2, 0x02d7, 0x55fc,
    0x5bc6, 0xaf20, 0xcc47, 0xdfe0, 0xbd3b, 0xcaf0, 0xac50, 0x007d, 0x1cca, 0x68e0, 0xa3dd, 0xd786,
    0x528e, 0xff44, 0xbc7f, 0xa897, 0xd418, 0x7f6c, 0xf922, 0x140d, 0x5f5a, 0xae7c, 0x037e, 0x50f1,
    0xabe3, 0x3a2f, 0xf066, 0x46cd, 0x6a9c, 0x7c3e, 0x4c62, 0x7208, 0x6787, 0x61e6, 0xd00d, 0x5b82,
    0x20c4, 0xd803, 0x0f16, 0x1f2f, 0x8e87, 0x2e47, 0x1ba9, 0xbe67, 0xd435, 0x2bd9, 0xc8bf, 0x3eff,
    0x73c6, 0x75fd, 0x5eed, 0xbee8, 0x097c, 0x8946, 0x53f5, 0x09ef, 0x898a, 0xda1e, 0x1a1e, 0xa4d0,
    0xdfb9, 0x6359, 0xef4b, 0x79c8, 0xd9c3, 0x3780, 0x967b, 0x4a8a, 0x9871, 0xf21b, 0xc7cb, 0xe2c2,
    0xed3a, 0x89d2, 0x8763, 0x5d99, 0x259c, 0x526b, 0xac31, 0x65f1, 0xa983, 0x8eeb, 0xdfbf, 0x524c,
    0xe1d1, 0xae1f, 0x478e, 0xdcc3, 0x2730, 0xa280, 0x7433, 0x7e5e, 0x9b01, 0x3a87, 0x8b41, 0x4cb9,
    0x9059, 0x6ca0, 0x8dbc, 0x00cf, 0x12b3, 0xc171, 0x2cd8, 0xa167, 0x7d95, 0xc940, 0x2d37, 0xac14,
    0xdcb1, 0xf6a8, 0xa442, 0xfa3e, 0x61e1, 0x74db, 0xf139, 0x321c, 0x3a20, 0xe8ed, 0x92f9, 0xcd29,
    0xc4eb, 0x895b, 0xf268, 0x8042, 0xcbbe, 0x1be3, 0x2f9c, 0x747f, 0xc4f0, 0xe339, 0x498c, 0x1f2d,
    0x7a37, 0x3924, 0x43dd, 0x194f, 0xbbeb, 0xbf7c, 0x324f, 0x9cb3, 0x5bfa, 0x03cf, 0x5274, 0xc821,
    0x7463, 0x5ae6, 0x60cd, 0x3028, 0x74cc, 0x1b4e, 0xd21a, 0x6ecb, 0xe463, 0x8652, 0x19eb, 0x667d,
    0x02e4, 0x2f4a, 0x792a, 0x339e,
];
const VERIFY_LABEL: [u16; 12] = [0x53e2, 0x6a6a, 0xaf17, 0xf173, 0x60b5, 0xef44, 0x23d9, 0x063a, 0x4955, 0x34ff, 0, 0];
/// Root page words 44-63: the volume name "Rd0" and what followed it in the
/// formatter's buffer.
const ROOT_NAME: [u16; 20] = [0x5264, 0x3003, 0x0283, 0x0bc3, 0x0283, 0x09e3, 0x19b6, 0x0003, 0x0283, 0x0bc9, 0x0283, 0x09e3, 0x19bf, 0x0003, 0x0283, 0x0bd9, 0x0283, 0x09e3, 0x19c6, 0x0003];
const ROOT_TAIL: [u16; 4] = [0x0001, 0x4079, 0x0131, 0x0000];

fn header_pos(kind: DriveType, s: usize) -> usize {
    if kind.sa4000() {
        SA4_SECTOR_WORDS * s + 8
    } else if s == 0 {
        33
    } else {
        32 + 315 * s
    }
}

/// What the formatter leaves behind a field: the CRC and trailer words, then
/// (except in a track's first sector) a few words of its previous pattern.
struct Ending {
    marks: &'static [u32],
    residue: usize,
}

impl Ending {
    /// Lay the ending down at `at`, returning where it stops.
    fn write(&self, t: &mut [u32], at: usize, first: bool) -> usize {
        let end = at + self.marks.len();
        t[at..end].copy_from_slice(self.marks);
        if !first {
            t[end..end + self.residue].fill(PATTERN);
        }
        end
    }
}

/// Where a sector's fields lie, counted from the header's mark, and what
/// follows each.
struct Fields {
    mark: [u32; 2],
    label: usize,
    data: usize,
    after_header: Ending,
    after_label: Ending,
    after_data: Ending,
}

impl Fields {
    /// Cylinder 0 is written again after the format, which leaves its fields
    /// a little differently.
    fn of(kind: DriveType, cyl0: bool) -> Fields {
        const SHORT: &[u32] = &[CRC, TRAILER, TRAILER];
        const LONG: &[u32] = &[CRC, TRAILER, TRAILER, TRAILER];
        const TWICE: &[u32] = &[CRC, TRAILER, TRAILER, TRAILER, CRC, TRAILER];
        const THEN_LONG: &[u32] = &[CRC, TRAILER, CRC, TRAILER, TRAILER, TRAILER, TRAILER];
        const REWRITTEN: &[u32] = &[CRC, TRAILER, TRAILER, TRAILER, TRAILER, TRAILER];
        let ending = |marks, residue| Ending { marks, residue };
        match (kind.sa4000(), cyl0) {
            (true, _) => Fields {
                mark: [SYNC, SYNC],
                label: 16,
                data: 42,
                after_header: ending(TWICE, 0),
                after_label: ending(if cyl0 { REWRITTEN } else { TWICE }, 0),
                after_data: ending(THEN_LONG, 0),
            },
            (false, true) => Fields {
                mark: [HEADER_AM, FIELD_AM],
                label: 15,
                data: 41,
                after_header: ending(SHORT, 2),
                after_label: ending(LONG, 2),
                after_data: ending(LONG, 0),
            },
            (false, false) => Fields {
                mark: [HEADER_AM, FIELD_AM],
                label: 16,
                data: 42,
                after_header: ending(SHORT, 3),
                after_label: ending(SHORT, 3),
                after_data: ending(SHORT, 0),
            },
        }
    }
}

/// One track's words: `label(s)` and `data(s)` give the fields of its
/// sector `s`.
fn track(kind: DriveType, cyl: usize, head: usize, label: impl Fn(usize) -> [u16; 12], data: impl Fn(usize) -> [u16; 256]) -> Vec<u32> {
    let wpt = kind.words_per_track();
    let n = sectors(kind);
    let fields = Fields::of(kind, cyl == 0);
    let mut t = vec![0u32; wpt];
    // The format write runs to the end of the track.
    let track_end = if kind.sa4000() { wpt - 4 } else { 5199 };
    for s in 0..n {
        let first = s == 0;
        let hp = header_pos(kind, s);
        t[hp] = fields.mark[0];
        t[hp + 1] = cyl as u32;
        t[hp + 2] = ((head << 8) | s) as u32;
        fields.after_header.write(&mut t, hp + 3, first);
        let lp = hp + fields.label;
        t[lp] = fields.mark[1];
        for (to, w) in t[lp + 1..].iter_mut().zip(label(s)) {
            *to = w as u32;
        }
        fields.after_label.write(&mut t, lp + 13, first);
        let dp = hp + fields.data;
        t[dp] = fields.mark[1];
        for (to, w) in t[dp + 1..].iter_mut().zip(data(s)) {
            *to = w as u32;
        }
        let written = fields.after_data.write(&mut t, dp + 257, first);
        // The write splice: the pattern runs on until the write gate drops,
        // seven words before the next header.
        let end = if s + 1 < n { header_pos(kind, s + 1) - 7 } else { track_end };
        if written < end {
            t[written..end].fill(PATTERN);
        }
    }
    // It closes with a CRC.
    t[track_end - 3..track_end].copy_from_slice(&[CRC, TRAILER, TRAILER]);
    t
}

/// A new pack of type `kind`, formatted, with the physical volume created,
/// as the diagnostics leave it.  `host_id` is the processor ID in the
/// volume's unique ID, `sequence` the ID's sequence number.
pub fn diag_formatted(kind: DriveType, host_id: u64, sequence: u32, path: &Path) -> Sa1000Drive {
    let (cylinders, heads) = kind.geometry();
    let pid = [(host_id >> 32) as u16, (host_id >> 16) as u16, host_id as u16];
    let uid = [pid[0], pid[1], pid[2], (sequence >> 16) as u16, sequence as u16];
    let next = sequence.wrapping_add(0x10000);
    let spt = sectors(kind);
    let mut tracks = Vec::with_capacity(cylinders * heads * kind.words_per_track());
    for c in 0..cylinders {
        for h in 0..heads {
            if c == 0 {
                let label = |s: usize| {
                    let page = h * spt + s;
                    if page < 2 {
                        let mut l = [0u16; 12];
                        l[..5].copy_from_slice(&uid);
                        l[5] = page as u16;
                        l[7] = 1;
                        l
                    } else {
                        let mut l = VERIFY_LABEL;
                        l[5] = l[5].wrapping_add(page as u16);
                        l
                    }
                };
                let data = |s: usize| {
                    let page = h * spt + s;
                    let mut d = [0u16; 256];
                    match page {
                        0 => {
                            d[..3].copy_from_slice(&[0xa28a, 0x0006, 0x0003]);
                            d[3..8].copy_from_slice(&uid);
                            d[44..64].copy_from_slice(&ROOT_NAME);
                            d[66..73].copy_from_slice(&[pid[1], pid[2], (next >> 16) as u16, next as u16, 0, 0, 0x0080]);
                            d[65] = pid[0];
                            d[252..].copy_from_slice(&ROOT_TAIL);
                        }
                        1 => {}
                        _ => d = VERIFY_DATA,
                    }
                    d
                };
                tracks.extend(track(kind, c, h, label, data));
            } else {
                let label = |page: usize| {
                    let mut l = [PATTERN as u16; 12];
                    if kind.sa4000() && c + 1 < cylinders {
                        l[5] = l[5].wrapping_add(((c * heads + h) * spt + page) as u16);
                        l[6] &= 0xff00;
                    } else if kind.sa4000() {
                        l[5] += (h * spt + page) as u16;
                    } else {
                        l[5] += page as u16;
                    }
                    l[10..].fill(0);
                    l
                };
                tracks.extend(track(kind, c, h, label, |_| [PATTERN as u16; 256]));
            }
        }
    }
    let mut d = Sa1000Drive::new();
    d.set_pack(kind, tracks, path);
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Field positions and contents match the Q2040 the real formatter
    /// produced (host ID 0000AA012345, sequence D09B3A2B).
    #[test]
    fn matches_the_formatter() {
        let d = diag_formatted(DriveType::Q2040, 0x0000_aa01_2345, 0xd09b_3a2b, Path::new("/dev/null"));
        let t = d.track_words(1, 0);
        assert_eq!(&t[33..39], &[HEADER_AM, 1, 0, CRC, TRAILER, TRAILER]);
        assert_eq!(t[49], FIELD_AM);
        assert_eq!(t[49 + 6], 0xaaaa);
        assert_eq!(t[75], FIELD_AM);
        assert_eq!(t[332], CRC);
        assert_eq!(&t[347..350], &[HEADER_AM, 1, 1]);
        assert_eq!(t[363 + 6], 0xaaab);
        let t0 = d.track_words(0, 0);
        assert_eq!(t0[48], FIELD_AM);
        assert_eq!(&t0[49..57].iter().map(|&w| w as u16).collect::<Vec<_>>()[..], &[0x0000, 0xaa01, 0x2345, 0xd09b, 0x3a2b, 0, 0, 1]);
        assert_eq!(&t0[75..83].iter().map(|&w| w as u16).collect::<Vec<_>>()[..], &[0xa28a, 0x0006, 0x0003, 0x0000, 0xaa01, 0x2345, 0xd09b, 0x3a2b]);
        assert_eq!(t0[75 + 68] as u16, 0xd09c);
        assert_eq!(t0[75 + 253] as u16, 0x4079);
        assert_eq!(t0[header_pos(DriveType::Q2040, 2) + 41], FIELD_AM);
        assert_eq!(t0[header_pos(DriveType::Q2040, 2) + 42] as u16, VERIFY_DATA[0]);
    }

    /// Positions and contents as read back from an SA4008 the real formatter
    /// wrote: cylinder 1, heads 1 and 7.
    #[test]
    fn an_sa4008_is_laid_out_as_the_29_megabyte_program_formats_it() {
        let d = diag_formatted(DriveType::Sa4008, 0x0000_aa01_2345, 1, Path::new("/dev/null"));
        let t = d.track_words(1, 1);
        assert_eq!(t.len(), DriveType::Sa4008.words_per_track());
        assert_eq!(&t[8..18], &[SYNC, 1, 0x0100, CRC, TRAILER, TRAILER, TRAILER, CRC, TRAILER, 0]);
        assert_eq!(&t[24..43], &[SYNC, 0xaaaa, 0xaaaa, 0xaaaa, 0xaaaa, 0xaaaa, 0xaba6, 0xaa00, 0xaaaa, 0xaaaa, 0xaaaa, 0, 0, CRC, TRAILER, TRAILER, TRAILER, CRC, TRAILER]);
        assert_eq!((t[50], t[51], t[306], t[307]), (SYNC, 0xaaaa, 0xaaaa, CRC));
        assert_eq!((t[321], t[322]), (0xaaaa, 0));
        assert_eq!(&t[329..332], &[SYNC, 1, 0x0101]);
        assert_eq!(&t[8992..], &[0xaaaa, CRC, TRAILER, TRAILER, 0, 0, 0, 0]);
        assert_eq!(d.track_words(1, 7)[10], 0x0700);
        assert_eq!(d.track_words(1, 7)[30], 0xac4e);
        assert_eq!(d.track_words(201, 7)[30..32], [0xab6e, 0xaaaa]);
    }
}
