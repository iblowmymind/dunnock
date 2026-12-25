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
//! No formatter for the SA4008 (29 MB) survives, so its packs use the same
//! fields at each of its 28 sector marks: the header mark 12 words after the
//! mark, the label and data fields as above.

use super::disk::{DriveType, Sa1000Drive, SA4_SECTORS, SA4_SECTOR_WORDS};
use std::path::Path;

const HEADER_AM: u32 = 0x1a141;
const FIELD_AM: u32 = 0x1a143;
/// An SA4000 drive has no address marks: a word of ones synchronizes every field.
const SYNC: u32 = 0x1ffff;
const CRC: u32 = 0x2beef;
const TRAILER: u32 = 0x2dead;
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
        SA4_SECTOR_WORDS * s + 12
    } else if s == 0 {
        33
    } else {
        32 + 315 * s
    }
}

/// One track's words: `label(s)` and `data(s)` give each sector's fields.
fn track(kind: DriveType, cyl: usize, head: usize, cyl0: bool, label: impl Fn(usize) -> [u16; 12], data: impl Fn(usize) -> [u16; 256]) -> Vec<u32> {
    let wpt = kind.words_per_track();
    let n = sectors(kind);
    let (header_am, field_am) = if kind.sa4000() { (SYNC, SYNC) } else { (HEADER_AM, FIELD_AM) };
    let mut t = vec![0u32; wpt];
    // Cylinder 0's fields sit one word earlier and its label and data
    // fields carry a third trailer word; after the first sector, a few words
    // of the previous pattern survive behind each header and label.
    let (lab_off, dat_off, trailers, residue) = if cyl0 { (15, 41, 3, 2) } else { (16, 42, 2, 3) };
    for s in 0..n {
        let hp = header_pos(kind, s);
        t[hp] = header_am;
        t[hp + 1] = cyl as u32;
        t[hp + 2] = ((head << 8) | s) as u32;
        t[hp + 3] = CRC;
        t[hp + 4] = TRAILER;
        t[hp + 5] = TRAILER;
        if s > 0 {
            for k in 0..residue {
                t[hp + 6 + k] = 0xaaaa;
            }
        }
        let lp = hp + lab_off;
        t[lp] = field_am;
        for (i, w) in label(s).iter().enumerate() {
            t[lp + 1 + i] = *w as u32;
        }
        t[lp + 13] = CRC;
        for k in 0..trailers {
            t[lp + 14 + k] = TRAILER;
        }
        if s > 0 {
            for k in 0..residue {
                t[lp + 14 + trailers + k] = 0xaaaa;
            }
        }
        let dp = hp + dat_off;
        t[dp] = field_am;
        for (i, w) in data(s).iter().enumerate() {
            t[dp + 1 + i] = *w as u32;
        }
        t[dp + 257] = CRC;
        for k in 0..trailers {
            t[dp + 258 + k] = TRAILER;
        }
        // The write splice: the pattern runs on until the write gate drops,
        // seven words before the next header.
        let end = if s + 1 < n { header_pos(kind, s + 1) - 7 } else if kind.sa4000() { wpt - 4 } else { 5199 };
        for w in t.iter_mut().take(end).skip(dp + 258 + trailers) {
            *w = 0xaaaa;
        }
    }
    // The format write runs to the end of the track and closes with a CRC.
    let e = if kind.sa4000() { wpt - 4 } else { 5199 };
    t[e - 3] = CRC;
    t[e - 2] = TRAILER;
    t[e - 1] = TRAILER;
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
                tracks.extend(track(kind, c, h, true, label, data));
            } else {
                let label = |s: usize| {
                    let mut l = [0xaaaau16; 12];
                    l[5] = 0xaaaa + s as u16;
                    l[10] = 0;
                    l[11] = 0;
                    l
                };
                tracks.extend(track(kind, c, h, false, label, |_| [0xaaaa; 256]));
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

    #[test]
    fn sa4008_sectors_follow_the_sector_marks() {
        let d = diag_formatted(DriveType::Sa4008, 0x0000_aa01_2345, 1, Path::new("/dev/null"));
        let t = d.track_words(3, 5);
        assert_eq!(t.len(), DriveType::Sa4008.words_per_track());
        for s in 0..SA4_SECTORS {
            let hp = SA4_SECTOR_WORDS * s + 12;
            assert_eq!(t[hp], SYNC);
            assert_eq!((t[hp + 1], t[hp + 2]), (3, ((5 << 8) | s) as u32));
            assert_eq!(t[hp + 42], SYNC);
        }
    }

}
