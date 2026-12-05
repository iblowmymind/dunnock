//! New rigid disks as the Offline Diagnostics' formatter leaves them.
//!
//! Observed by running "Format Rigid Disk" (Offline Diagnostics 2.0.2, one
//! pass) on blank ST212 and TM703 packs and reading the result back:
//!
//! * every page is formatted; its data is the last test pattern (FFFF) and
//!   its label marks it free: file ID FFFF FFFF FFFF FFFF FFFF, file page =
//!   the page's own number, type FFFF, boot chain link FFFF FFFF.  Pilot
//!   relies on the page numbers running on from page to page: it verifies
//!   long runs of pages against an expected label, which fails (and takes the
//!   slow retry path, ~50 ms a page) on any other labelling;
//! * page 0 is the root page of the physical volume "RD0" and page 1 its
//!   (empty) bad page table, both labelled with the volume's unique ID (the
//!   processor ID plus a sequence number) and type 1;
//! * page 14 holds the "self-describing disk" record (seal 6596, the drive
//!   geometry, and an XNS checksum in words 254/255), with a zero label.
//!   Measured on ST212, TM703 and ST213 packs.
//!
//! On the 6085-2, Pilot 15 is "labelless": it verifies every page, the root
//! page included, against a label that is zero apart from the page number
//! (seen in the 6085-2 XWS 3.0 installer's verify commands), so a pack made
//! for a 6085-2 is labelled that way instead.
//!
//! Labels are kept in the form the RDC's command block carries them (bytes
//! swapped within each word); page data is Mesa (big-endian) words.

use super::rdc::{Geometry, RigidDrive, LABEL_WORDS, SECTOR_BYTES};
use super::sysconfig::{checksum, DriveType};
use std::path::Path;

const ROOT_PAGE: usize = 0;
const BAD_PAGE_TABLE: usize = 1;
const SDD_PAGE: usize = 14;
/// Pilot 15's physical volume root: version 7, room for (5 - 1) pages of
/// bad page numbers and (5 - 1) pages, less a 4-word header, of data-lost
/// page numbers (long words).
const PV15_VERSION: u16 = 7;
const PV15_MAX_BAD_PAGES: u16 = 4 * 256 / 2;
const PV15_MAX_DATA_LOST: u16 = (4 * 256 - 4) / 2;

/// The self-describing-disk record's word 2 and word 8 for the drive types
/// they have been measured on (Offline Diagnostics 2.0.2 Format Rigid Disk).
/// Neither follows from the drive's parameters (word 8 looks like buffer
/// residue: the same value turns up as stack residue in the 8010 formatter's
/// root page), so other types get the ST212's values; the boot ROM checks
/// the seal and checksum and takes the geometry from words 3-7.
fn sdd_words(key: &str) -> (u16, u16) {
    match key {
        "st212" => (0x0108, 0),
        "tm703" => (0x010b, 0),
        "st213" => (0x0134, 0x0283),
        _ => (0x0108, 0),
    }
}

fn label_bytes(words: [u16; LABEL_WORDS]) -> [u16; LABEL_WORDS] {
    words.map(u16::swap_bytes)
}

/// The free-page label of page `p`, as stored by the RDC model; `labelless`
/// gives Pilot 15's (6085-2) zero label instead of the FFFF one.
pub fn free_label(p: usize, labelless: bool) -> [u16; LABEL_WORDS] {
    let mut l = [if labelless { 0 } else { 0xffffu16 }; LABEL_WORDS];
    l[5] = (p as u16).swap_bytes();
    l[6] = (((p >> 16) & 0x7f) as u16) << 1;
    l
}

fn put_words(page: &mut [u8; SECTOR_BYTES], at: usize, words: &[u16]) {
    for (i, w) in words.iter().enumerate() {
        page[(at + i) * 2..(at + i) * 2 + 2].copy_from_slice(&w.to_be_bytes());
    }
}

/// A new pack of drive type `t`, formatted and with the physical volume
/// "RD0" created, as the diagnostics' formatter leaves it.  `host_id` is the
/// processor ID that goes into the volume's unique ID; `sequence` the ID's
/// sequence number (any value unique to this disk).
pub fn diag_formatted(t: &DriveType, host_id: u64, sequence: u32, labelless: bool, path: &Path) -> RigidDrive {
    let geom: Geometry = t.geometry();
    let mut d = RigidDrive::factory_formatted(geom, Some(t.code), path);
    let free = [0xffu8; SECTOR_BYTES];
    for p in 0..geom.total_sectors() {
        d.write(p, &free, Some(&free_label(p, labelless)));
    }

    // The volume's unique ID: processor ID (3 words) and sequence (2 words).
    let pid = [(host_id >> 32) as u16, (host_id >> 16) as u16, host_id as u16];
    let seq = [(sequence >> 16) as u16, sequence as u16];
    let next = sequence.wrapping_add(0x10000);
    let uid = [pid[0], pid[1], pid[2], seq[0], seq[1]];

    // Root page.
    let mut root = [0u8; SECTOR_BYTES];
    put_words(&mut root, 0, &[0xa28a, 0x0006, 0x0003]);
    put_words(&mut root, 3, &uid);
    // Volume name "RD0", padded with FF to 40 characters.
    let mut name = [0xffu8; 40];
    name[..3].copy_from_slice(b"RD0");
    root[0x58..0x58 + 40].copy_from_slice(&name);
    put_words(&mut root, 65, &[pid[0], pid[1], pid[2], (next >> 16) as u16, next as u16, 0, 0, 0x0080]);
    put_words(&mut root, 252, &[0x0001, 0xc879, 0x0131, 0x0000]);
    let mut vol_label = [0u16; LABEL_WORDS];
    vol_label[..5].copy_from_slice(&uid);
    vol_label[7] = 1;
    if labelless {
        // Pilot 15 (6085-2) keeps no label information (every page carries
        // only its page number) and its physical volume is version 7
        // (PhysicalVolumeFormat.mesa, 15-May-86): a 5-page root (descriptor
        // plus bad page list) at page 0 and the same descriptor again, with a
        // data-lost list, at the page after the drive's initial microcode
        // (cylinder 0, last head, sector 0; DiskHeadLabeledDukeA.mesa
        // GetDriveInfo). Pilot accepts the volume when both copies agree
        // (PhysicalVolumeImplB.mesa CompareDuplicateAndMainPVRootPages).
        put_words(&mut root, 1, &[PV15_VERSION, 3]);
        put_words(&mut root, 72, &[PV15_MAX_BAD_PAGES, 0, 0, 0, PV15_MAX_DATA_LOST, 0]);
        let dup = if t.heads > 2 { (t.heads as usize - 1) * t.sectors as usize } else { t.sectors as usize };
        d.write(ROOT_PAGE, &root, Some(&free_label(ROOT_PAGE, true)));
        d.write(dup, &root, Some(&free_label(dup, true)));
        let mut lost = [0u8; SECTOR_BYTES];
        put_words(&mut lost, 0, &[0, 0, PV15_MAX_DATA_LOST, 0]);
        for i in 1..5 {
            d.write(ROOT_PAGE + i, &[0u8; SECTOR_BYTES], Some(&free_label(ROOT_PAGE + i, true)));
            d.write(dup + i, if i == 1 { &lost } else { &[0u8; SECTOR_BYTES] }, Some(&free_label(dup + i, true)));
        }
    } else {
        d.write(ROOT_PAGE, &root, Some(&label_bytes(vol_label)));
        vol_label[5] = 1;
        d.write(BAD_PAGE_TABLE, &[0u8; SECTOR_BYTES], Some(&label_bytes(vol_label)));
    }

    // Self-describing disk record.
    {
        let (w2, w8) = sdd_words(t.key);
        let mut w = [0u16; 256];
        w[..12].copy_from_slice(&[0x6596, 0x0001, w2, t.sectors as u16, t.heads as u16, t.cylinders, t.rwc, t.precomp, w8, 0x0e10, 0x8000, 0x0000]);
        w[254] = checksum(&w[..254]);
        w[255] = !w[254];
        let mut page = [0u8; SECTOR_BYTES];
        put_words(&mut page, 0, &w);
        let sdd_label = if labelless { free_label(SDD_PAGE, true) } else { [0u16; LABEL_WORDS] };
        d.write(SDD_PAGE, &page, Some(&sdd_label));
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::daybreak::sysconfig::drive_type;

    /// The ST212 pack the real formatter produced (host ID 0000AA012345,
    /// sequence 04B63486), page for page in the parts that matter.
    #[test]
    fn matches_the_formatter() {
        let t = drive_type("st212").unwrap();
        let d = diag_formatted(t, 0x0000_aa01_2345, 0x04b6_3486, false, Path::new("/dev/null"));
        let w = |p: usize| {
            let mut b = [0u8; SECTOR_BYTES];
            d.read_data(p, &mut b);
            (0..256).map(|i| u16::from_be_bytes([b[2 * i], b[2 * i + 1]])).collect::<Vec<_>>()
        };
        let root = w(0);
        assert_eq!(&root[..8], &[0xa28a, 0x0006, 0x0003, 0x0000, 0xaa01, 0x2345, 0x04b6, 0x3486]);
        assert_eq!(&root[44..46], &[0x5244, 0x30ff]);
        assert_eq!(&root[64..73], &[0, 0, 0xaa01, 0x2345, 0x04b7, 0x3486, 0, 0, 0x0080]);
        assert_eq!(d.label(0), &[0x0000, 0x01aa, 0x4523, 0xb604, 0x8634, 0x0000, 0x0000, 0x0100, 0, 0]);
        assert_eq!(d.label(1)[5], 0x0100);
        let sdd = w(14);
        assert_eq!(&sdd[..11], &[0x6596, 0x0001, 0x0108, 0x0010, 0x0004, 0x0132, 0xffff, 0x0080, 0x0000, 0x0e10, 0x8000]);
        assert_eq!((sdd[254], sdd[255]), (0x2f83, 0xd07c));
        assert_eq!(d.label(2), &[0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0x0200, 0x0000, 0xffff, 0xffff, 0xffff]);
        assert_eq!(d.label(19583)[5], 0x7f4c);
    }

    /// The ST213's record, as measured (checksum 4449/BBB6).
    #[test]
    fn st213_sdd() {
        let d = diag_formatted(drive_type("st213").unwrap(), 0x0000_aa01_2345, 1, false, Path::new("/dev/null"));
        let mut b = [0u8; SECTOR_BYTES];
        d.read_data(14, &mut b);
        let w: Vec<u16> = (0..256).map(|i| u16::from_be_bytes([b[2 * i], b[2 * i + 1]])).collect();
        assert_eq!(&w[..12], &[0x6596, 0x0001, 0x0134, 0x0010, 0x0002, 0x0265, 0xffff, 0x012c, 0x0283, 0x0e10, 0x8000, 0]);
        assert_eq!((w[254], w[255]), (0x4449, 0xbbb6));
    }
}
