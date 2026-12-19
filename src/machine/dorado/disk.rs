//! Dorado disk controller (task DSK = 14) with up to four Century Data
//! Trident drives (T-80: 815 cylinders x 5 heads; T-300: 815 x 19).
//!
//! Sources (all paths under the scratchpad; HM = Dorado Hardware Manual,
//! Bravo source `conv/DoradoManual.dm!7_/d1disk.bravo`, OCR lines 4850-5701
//! of `txt/Dorado_Hardware_Manual_Sep1981.txt`; A/ = `norm/AemuSources.dm!82_/`,
//! M/ = `norm/DMesaSources.dm!85_/`, T/ = `norm/TriDiskSources.dm!8_/`):
//!
//! * Registers (slow I/O, TIOA 10-14): DiskControl 10, DiskMuff 11,
//!   DiskData 12, DiskRam 13, DiskTag 14 (HM "TIOA assignments";
//!   A/DiskDefs.mc 44-50).
//! * DiskControl output: B5 clear EnableRun, B6 DebugMode, B7
//!   BlockTilIndex ("set if 1, clear if 0", A/DiskDefs.mc 118-120), B8:15
//!   four 2-bit block ops 0 Done, 1 Write, 2 Read&Check, 3 Read (HM
//!   "Control Register"; A/DiskDefs.mc 121-125). Writing it zeroes the
//!   format-RAM address; the transfer starts at the next sector pulse;
//!   while Active an Output only clears Active (HM "Control Register").
//!   GUESS: a load (not an abort) also empties the FIFO.
//! * Format RAM: 16 x 12 bits, written at an auto-incremented address;
//!   writing word 17 sets EnableRun (HM "Format RAM and Sequence PROMs").
//!   Wakeups are only delivered while EnableRun (HM muffler 010).
//! * Sequence PROMs (HM tables "Write/Read Sequence PROM"): the word-clock
//!   schedule of a transfer is taken from them exactly: first block
//!   1 + (RAM[13]+1) + 1 + (RAM[8]+1) clocks, then the sync word, data
//!   RAM[b]+1 words, then 5 clocks of ECC/postamble/advance; later blocks
//!   start with 1 + (RAM[9]+1) clocks. This gives the HM's 38/14 words
//!   lost per block. A read delivers to the FIFO the data words, RAM[13]+1
//!   "garbage" words (the ECC read from the disk) and two ECC remainder
//!   words (A/DiskSubrs.mc 238-287: "data, 2 garbage words, 2 ECC words").
//!   The emulated disk never has errors, so all four trailing words are 0
//!   (ECC remainder 0 = no error, HM "Error Detection and Correction").
//!   A write takes the sync word (201 standard, 001 Alto Trident; HM
//!   "General Firmware Organization") and then the data words from the
//!   FIFO; the sync word is not stored.
//! * Word clock 1.65 us, 10,080 words per track, 3600 rpm (HM Table 23 and
//!   "Sector Layout Considerations"); here WORD_NS = 1653 ns and one
//!   revolution is exactly 10,080 words.
//! * Subsector pulses: 117 per revolution (drive jumper; Pilot's other
//!   drives use "29 1/3", M/PilotDisk.mc 11-17; TFS 16-sector drives use 16,
//!   T/TriDisk.mc 59-66), so the jumper is a rational number of pulses per
//!   revolution. The per-drive subsector counter is set to N at index and
//!   gives a sector pulse every N+1 subsector pulses (HM "Sector Layout
//!   Considerations"); the index pulse counts as a subsector pulse only when
//!   the jumper is integral, so it causes a SectorTW only when N+1 divides
//!   the pulses evenly (A/DiskSubrs.mc 197-201). N = Tag[6:9] (Tag[4:5]
//!   unimplemented, HM "Tag Register").
//! * Physical sector numbering (this emulator's image layout): the sector
//!   started by the k-th sector pulse after index is sector k-1. The
//!   microcode counts sectors so that its command for sector s, issued
//!   while its counter is s, runs in the sector started by pulse s+1
//!   (A/DiskSubrs.mc 186-211, A/AltoDiabloDisk.mc 599-602): so microcode
//!   sector s = image sector s.
//! * IndexTW is not raised while the drive's select line is off ("design
//!   blunder", A/DiskSubrs.mc 194-199); SectorTW is (the Alto idle loop
//!   deselects the drive and still counts sectors, A/AltoDiabloDisk.mc
//!   133-143). BlockTilIndex suppresses SectorTW/IndexTW until the drive is
//!   ready and an index arrives, and is cleared by that index (HM "Control
//!   Register").
//! * Tag register (HM "Tag Register"; A/DiskDefs.mc 131-160): Tag[0] drive
//!   tag: the drive-select register loads on the 1->0 transition of Tag[0]
//!   (A/DiskSubrs.mc 306-309); Tag[10] (40) loads the subsector count of the
//!   drive selected before this tag (taken at the 0->1 transition here).
//!   Following the microcode (A/DiskDefs.mc 139-141) Tag[11] (20) is the
//!   select line and Tag[12:15] the drive address. OPEN: the HM describes
//!   Tag[11:15] as a 5-bit drive number (37 = none); addresses 4-17 select
//!   nothing here. Head, cylinder and control tags raise TagTW 1.6 us after
//!   the Output; the drive tag does not (HM). TagTW is also raised at the end
//!   of the last block of a transfer (HM muffler 003).
//! * Drive behaviour: cylinder tag seeks with NotReady raised until done
//!   (HM Tag[2]); illegal cylinder or a cylinder/head tag while not ready
//!   gives DevCheck; head >= heads gives HeadOvfl (HM Tag[1], muffler 021),
//!   which AEmu uses to tell a T-80 from a T-300 by probing head 5
//!   (A/AltoDiabloDisk.mc 88-98). Control tag: DeviceCheckReset (10) clears
//!   latched drive errors, ReZero (2) goes to cylinder 0 head 0, ResetHAR
//!   (20) and HeadAdvance (1) change the head register. GUESS: seek time
//!   2 ms + 20 us/cylinder (HM: 3-55 ms), ReZero is instantaneous, a valid
//!   head tag clears HeadOvfl.
//! * FIFO 16 words (HM "FIFO Register"). RdFifoTW: >= 3 words during a read
//!   block, >= 1 during read&check; WrFifoTW: >= 4 free while the task has
//!   DiskData selected during a write, and once more when the controller has
//!   finished writing the block (HM mufflers 004, 005; A/AltoDiabloDisk.mc
//!   384-419). The processor does not tell devices about TIOA changes, so
//!   "TIOA = DiskData" is modelled as: from the first Output to DiskData of
//!   a write block until the task has output its sync word and RAM[b]+1 data
//!   words (the microcode switches TIOA to DiskControl right after). The
//!   final "write done" WrFifoTW is dropped by the task's next I/O to the
//!   disk (the disk drops wakeups on TIOA match, spec 1.3). Wakeup lines
//!   are levels and drop at once on the Input/Output (the microcode blocks
//!   no earlier than the HM's 3rd/5th cycle, so this is equivalent).
//! * DiskMuff output: B2 clear CompareErr, B3 set ReadDataErr, B4/B5/B6
//!   clear IndexTW/SectorTW/TagTW, B7 clear controller errors, B8:15 muffler
//!   address; Input returns the muffler in IOB[15] (HM "Muffler Input").
//!   Mufflers 000-117 per the HM table; group words read MSB first
//!   (A/DiskSubrs.mc 36-50). WriteErr (036) = OR of 020-035, ReadErr (037)
//!   = OR of 020-031 and 034-035 (HM). GUESS: NotOnLine and NotReady read 1
//!   when no drive is selected.
//! * CompareErr is set at the start of each read&check block; if it is
//!   still set at the start of the next block (or the end of the transfer)
//!   it latches ReadDataErr (HM muffler 031). The comparison itself is done
//!   by the microcode (HM "General Firmware Organization": "Read and compare
//!   operations are performed by firmware"). Any latched error inhibits
//!   writing for the rest of the sector (HM KSTAT).
//! * SectorOvfl: a sector pulse while Active (HM muffler 026).
//! * IOReset deselects the drive and clears EnableRun but not the control
//!   or tag registers (A/DiskSubrs.mc 302-305).
//!
//! Image file (one per drive, little-endian 16-bit words): a 256-word
//! header (`DORADODK` magic in words 0-3, then version, kind (80/300),
//! cylinders, heads, sectors per track, the capacities in words of blocks
//! 1-4, and the subsector jumper as numerator/denominator), then every
//! sector in (cylinder, head, sector) order, each the concatenation of its
//! blocks' words in the order they pass through the FIFO (the sync word
//! excluded). Blocks longer than their capacity are truncated, shorter
//! ones read the stored prefix.
//!
//! Alto Diablo mapping (A/AltoDiabloDisk.mc 186-257, the code, not the
//! comment at 62-65): Dorado cylinder = 406*drive + cylinder + 3; Dorado
//! head = partition - 1 (the comment says +1; the code does
//! `T_ T OR tagHead; T_ T-1`, line 210-211); if the Diablo cylinder is odd the
//! Diablo head is complemented (staggerSectors, lines 213-221); Dorado
//! sector = 14*head + sector (nSectorsDiablo = 16 octal, lines 69, 227-230).
//! AEmu transfers each block from its last word to its first
//! (lines 401-445), so a block's word i in memory is FIFO word len-1-i.

use super::io::Device;
use crate::machine::dolphin::altopack::{AltoPack, PAGE_WORDS};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const DSK_TASK: u8 = 0o14;
pub const TIOA_CONTROL: u8 = 0o10;
pub const TIOA_MUFF: u8 = 0o11;
pub const TIOA_DATA: u8 = 0o12;
pub const TIOA_RAM: u8 = 0o13;
pub const TIOA_TAG: u8 = 0o14;

const CYCLE_NS: u64 = super::cpu::CYCLE_NS;
/// One word clock (HM Table 23: 1.65 us).
pub const WORD_NS: u64 = 1653;
/// One revolution: 10,080 words (HM "Sector Layout Considerations").
pub const REV_NS: u64 = 10080 * WORD_NS;
/// Tag pulse to TagTW (HM "Tag Register": 200 ns + 1.2 us, wakeup at 1.6 us).
pub const TAG_NS: u64 = 1600;
const FIFO_WORDS: usize = 16;
const HEADER_WORDS: usize = 256;
const MAGIC: &[u8; 8] = b"DORADODK";

/// Whether `path` is a Dorado disk image (it starts with the magic), whatever
/// it is named.
pub fn is_image(path: &Path) -> bool {
    let mut head = [0u8; 8];
    File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == MAGIC
}

/// Diablo emulation constants (A/AltoDiabloDisk.mc 69-70, 192).
pub const DIABLO_SECTORS: u16 = 14;
pub const DIABLO_CYL_OFFSET: u16 = 3;
pub const DIABLO_CYLINDERS: u16 = 406;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    T80,
    T300,
}

impl DriveKind {
    pub fn cylinders(self) -> usize {
        815
    }
    pub fn heads(self) -> usize {
        match self {
            DriveKind::T80 => 5,
            DriveKind::T300 => 19,
        }
    }
    pub(crate) fn code(self) -> u16 {
        match self {
            DriveKind::T80 => 80,
            DriveKind::T300 => 300,
        }
    }
}

/// How a pack is laid out: sectors per track, block capacities and the
/// drive's subsector jumper (pulses per revolution as num/den).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub sectors: usize,
    pub blocks: [usize; 4],
    pub jumper: (u32, u32),
}

impl Format {
    /// 29 sectors of header 2, label 10, data 256 words (Alto Diablo
    /// emulation uses an 8-word label, Pilot a 10-word one); 117 subsectors.
    pub const STANDARD: Format = Format { sectors: 29, blocks: [2, 10, 256, 0], jumper: (117, 1) };
    /// Alto Trident TFS 9-sector format: header 2, label 10, data 1024
    /// (HM "Sector Layout Considerations"; T/TriDisk.mc 625-629).
    pub const TFS9: Format = Format { sectors: 9, blocks: [2, 10, 1024, 0], jumper: (117, 1) };
    fn sector_words(&self) -> usize {
        self.blocks.iter().sum()
    }
}

/// The disk types offered to the user: (name, description).
pub fn disk_types() -> Vec<(&'static str, String)> {
    vec![
        ("t80", "Trident T-80, 815 cyl x 5 heads x 29 sectors (Alto/Pilot format)".into()),
        ("t300", "Trident T-300, 815 cyl x 19 heads x 29 sectors (Alto/Pilot format)".into()),
        ("t80-tfs", "Trident T-80, 815 cyl x 5 heads x 9 sectors of 1024 words (Alto TFS)".into()),
        ("t300-tfs", "Trident T-300, 815 cyl x 19 heads x 9 sectors of 1024 words (Alto TFS)".into()),
    ]
}

fn parse_kind(kind: &str) -> Result<(DriveKind, Format), String> {
    match kind.to_ascii_lowercase().as_str() {
        "t80" | "t-80" => Ok((DriveKind::T80, Format::STANDARD)),
        "t300" | "t-300" | "ams315" => Ok((DriveKind::T300, Format::STANDARD)),
        "t80-tfs" => Ok((DriveKind::T80, Format::TFS9)),
        "t300-tfs" => Ok((DriveKind::T300, Format::TFS9)),
        _ => Err(format!("unknown Dorado disk type {kind:?}")),
    }
}

/// Create an empty image of a type from `disk_types` at `path`.
pub fn new_disk(kind: &str, path: &Path) -> Result<String, String> {
    let (k, f) = parse_kind(kind)?;
    let d = DiskDrive::create_with(path, k, f)?;
    Ok(d.describe())
}

/// Map an Alto Diablo address to the Dorado drive-0 address AEmu uses:
/// returns (cylinder, head, sector) (A/AltoDiabloDisk.mc 186-257).
pub fn diablo_to_dorado(diablo_drive: u16, cyl: u16, head: u16, sector: u16, partition: u16) -> (usize, usize, usize) {
    let dcyl = DIABLO_CYLINDERS * (diablo_drive & 1) + cyl + DIABLO_CYL_OFFSET;
    let dhead = partition.wrapping_sub(1);
    let h = (head & 1) ^ (cyl & 1);
    let dsec = DIABLO_SECTORS * h + sector;
    (dcyl as usize, dhead as usize, dsec as usize)
}

/// One Trident drive: its pack image and its mechanical state.
pub struct DiskDrive {
    pub kind: DriveKind,
    pub cylinders: usize,
    pub heads: usize,
    pub format: Format,
    tracks: Vec<Option<Box<[u16]>>>,
    track_dirty: Vec<bool>,
    pub path: Option<PathBuf>,
    pub read_only: bool,
    /// Rotational phase: index pulses at phase + k*REV_NS.
    pub phase_ns: u64,
    // Mechanical/drive state.
    cyl: usize,
    head: usize,
    seek_done_ns: u64,
    head_ovfl: bool,
    dev_check: bool,
    seek_inc: bool,
    cyl_offset: bool,
    subsector_count: u32,
    /// Blocks written longer than the image capacity (diagnostic).
    pub truncated: u64,
}

impl DiskDrive {
    /// An empty in-memory drive.
    pub fn new(kind: DriveKind, format: Format) -> DiskDrive {
        let ntr = kind.cylinders() * kind.heads();
        DiskDrive {
            kind,
            cylinders: kind.cylinders(),
            heads: kind.heads(),
            format,
            tracks: vec![None; ntr],
            track_dirty: vec![false; ntr],
            path: None,
            read_only: false,
            phase_ns: 0,
            cyl: 0,
            head: 0,
            seek_done_ns: 0,
            head_ovfl: false,
            dev_check: false,
            seek_inc: false,
            cyl_offset: false,
            subsector_count: 0,
            truncated: 0,
        }
    }

    /// Create an empty image in the standard 29-sector format.
    pub fn create(path: &Path, kind: DriveKind) -> Result<DiskDrive, String> {
        DiskDrive::create_with(path, kind, Format::STANDARD)
    }

    pub fn create_with(path: &Path, kind: DriveKind, format: Format) -> Result<DiskDrive, String> {
        let mut d = DiskDrive::new(kind, format);
        d.save(path)?;
        d.path = Some(path.to_path_buf());
        Ok(d)
    }

    pub fn describe(&self) -> String {
        format!(
            "Trident T-{} {}x{}x{} sectors of {:?} words",
            self.kind.code(),
            self.cylinders,
            self.heads,
            self.format.sectors,
            self.format.blocks
        )
    }

    fn track_words(&self) -> usize {
        self.format.sectors * self.format.sector_words()
    }

    fn header(&self) -> Vec<u16> {
        let mut h = vec![0u16; HEADER_WORDS];
        for i in 0..4 {
            h[i] = u16::from_le_bytes([MAGIC[2 * i], MAGIC[2 * i + 1]]);
        }
        h[4] = 1;
        h[5] = self.kind.code();
        h[6] = self.cylinders as u16;
        h[7] = self.heads as u16;
        h[8] = self.format.sectors as u16;
        for b in 0..4 {
            h[9 + b] = self.format.blocks[b] as u16;
        }
        h[13] = self.format.jumper.0 as u16;
        h[14] = self.format.jumper.1 as u16;
        h
    }

    /// Load an image written by `save`.
    pub fn load(path: &Path) -> Result<DiskDrive, String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut f = File::open(path).map_err(err)?;
        let mut hb = vec![0u8; HEADER_WORDS * 2];
        f.read_exact(&mut hb).map_err(err)?;
        if &hb[0..8] != MAGIC {
            return Err(format!("{}: not a Dorado disk image", path.display()));
        }
        let w = |i: usize| u16::from_le_bytes([hb[2 * i], hb[2 * i + 1]]) as usize;
        let kind = match w(5) {
            80 => DriveKind::T80,
            300 => DriveKind::T300,
            k => return Err(format!("{}: unknown drive kind {k}", path.display())),
        };
        let format = Format {
            sectors: w(8),
            blocks: [w(9), w(10), w(11), w(12)],
            jumper: (w(13).max(1) as u32, w(14).max(1) as u32),
        };
        let mut d = DiskDrive::new(kind, format);
        d.cylinders = w(6);
        d.heads = w(7);
        let ntr = d.cylinders * d.heads;
        d.tracks = vec![None; ntr];
        d.track_dirty = vec![false; ntr];
        let tw = d.track_words();
        let mut buf = vec![0u8; tw * 2];
        for t in 0..ntr {
            match f.read_exact(&mut buf) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(err(e)),
            }
            if buf.iter().any(|&b| b != 0) {
                let v: Vec<u16> = buf.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                d.tracks[t] = Some(v.into_boxed_slice());
            }
        }
        d.path = Some(path.to_path_buf());
        Ok(d)
    }

    /// Write the whole image to `path` (sparse: only non-empty tracks).
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        self.write_image(path, File::create(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }

    pub(crate) fn save_import(&mut self, path: &Path, rebuild: bool) -> Result<(), String> {
        if rebuild {
            self.save(path)?;
        } else {
            let file = File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
            if let Err(e) = self.write_image(path, file) {
                let _ = std::fs::remove_file(path);
                return Err(e);
            }
        }
        self.path = Some(path.to_path_buf());
        Ok(())
    }

    fn write_image(&mut self, path: &Path, mut f: File) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let hb: Vec<u8> = self.header().iter().flat_map(|w| w.to_le_bytes()).collect();
        f.write_all(&hb).map_err(err)?;
        let tw = self.track_words() as u64 * 2;
        f.set_len(HEADER_WORDS as u64 * 2 + tw * self.tracks.len() as u64).map_err(err)?;
        for t in 0..self.tracks.len() {
            self.write_track(&mut f, t).map_err(err)?;
        }
        self.track_dirty.iter_mut().for_each(|d| *d = false);
        Ok(())
    }

    fn write_track(&self, f: &mut File, t: usize) -> std::io::Result<()> {
        let tw = self.track_words() as u64 * 2;
        let zero;
        let words: &[u16] = match &self.tracks[t] {
            Some(v) => v,
            None => {
                zero = vec![0u16; self.track_words()];
                &zero
            }
        };
        f.seek(SeekFrom::Start(HEADER_WORDS as u64 * 2 + tw * t as u64))?;
        let b: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        f.write_all(&b)
    }

    pub fn is_dirty(&self) -> bool {
        self.track_dirty.iter().any(|&d| d)
    }

    /// Write changed tracks back to the image file.
    pub fn flush(&mut self) -> Result<(), String> {
        if !self.is_dirty() {
            return Ok(());
        }
        let Some(path) = self.path.clone() else { return Ok(()) };
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).map_err(err)?;
        for t in 0..self.tracks.len() {
            if self.track_dirty[t] {
                self.write_track(&mut f, t).map_err(err)?;
                self.track_dirty[t] = false;
            }
        }
        Ok(())
    }

    fn sector_base(&self, cyl: usize, head: usize, sector: usize, block: usize) -> Option<(usize, usize)> {
        if cyl >= self.cylinders || head >= self.heads || sector >= self.format.sectors || block >= 4 {
            return None;
        }
        let t = cyl * self.heads + head;
        let off = sector * self.format.sector_words() + self.format.blocks[..block].iter().sum::<usize>();
        Some((t, off))
    }

    /// Read `n` words of a block (in FIFO order); missing words read 0.
    pub fn read_block(&self, cyl: usize, head: usize, sector: usize, block: usize, n: usize) -> Vec<u16> {
        let mut v = vec![0u16; n];
        if let Some((t, off)) = self.sector_base(cyl, head, sector, block) {
            if let Some(tr) = &self.tracks[t] {
                let m = n.min(self.format.blocks[block]);
                v[..m].copy_from_slice(&tr[off..off + m]);
            }
        }
        v
    }

    /// Write a block (in FIFO order); returns false if out of the image.
    pub fn write_block(&mut self, cyl: usize, head: usize, sector: usize, block: usize, words: &[u16]) -> bool {
        let Some((t, off)) = self.sector_base(cyl, head, sector, block) else { return false };
        let cap = self.format.blocks[block];
        if words.len() > cap {
            self.truncated += 1;
        }
        let m = words.len().min(cap);
        let tw = self.track_words();
        let tr = self.tracks[t].get_or_insert_with(|| vec![0u16; tw].into_boxed_slice());
        tr[off..off + m].copy_from_slice(&words[..m]);
        self.track_dirty[t] = true;
        true
    }

    /// Store an Alto page (header 2, label 8, data 256 words, memory
    /// order) at a Diablo address in an AEmu partition of this drive.
    pub fn put_diablo_page(&mut self, partition: u16, diablo_drive: u16, da: (u16, u16, u16), page: &[u16; PAGE_WORDS]) -> bool {
        let (c, h, s) = diablo_to_dorado(diablo_drive, da.0, da.1, da.2, partition);
        let mut ok = true;
        for (b, r) in [(0, 0..2), (1, 2..10), (2, 10..266)] {
            let mut w: Vec<u16> = page[r].to_vec();
            w.reverse();
            ok &= self.write_block(c, h, s, b, &w);
        }
        ok
    }

    /// Read back an Alto page stored by AEmu (memory order).
    pub fn get_diablo_page(&self, partition: u16, diablo_drive: u16, da: (u16, u16, u16)) -> [u16; PAGE_WORDS] {
        let (c, h, s) = diablo_to_dorado(diablo_drive, da.0, da.1, da.2, partition);
        let mut page = [0u16; PAGE_WORDS];
        for (b, lo, n) in [(0usize, 0usize, 2usize), (1, 2, 8), (2, 10, 256)] {
            let mut w = self.read_block(c, h, s, b, n);
            w.reverse();
            page[lo..lo + n].copy_from_slice(&w);
        }
        page
    }

    /// Install an Alto pack (e.g. a .bfs CopyDisk dump read with
    /// `AltoPack::parse`) as Diablo drive `diablo_drive` (0 or 1) of AEmu
    /// partition `partition` (1 = Dorado head 0). Returns pages written.
    pub fn import_diablo(&mut self, partition: u16, diablo_drive: u16, pack: &AltoPack) -> Result<usize, String> {
        if partition == 0 || partition as usize > self.heads {
            return Err(format!("partition {partition} not on a {}-head drive", self.heads));
        }
        if pack.cylinders > DIABLO_CYLINDERS as usize || pack.heads > 2 || pack.sectors > DIABLO_SECTORS as usize {
            return Err(format!("Alto pack {}x{}x{} does not fit a Diablo partition", pack.cylinders, pack.heads, pack.sectors));
        }
        if self.format.blocks[0] < 2 || self.format.blocks[1] < 8 || self.format.blocks[2] < 256 || self.format.sectors < 28 {
            return Err("image format cannot hold Diablo pages".into());
        }
        for (v, page) in pack.pages.iter().enumerate() {
            let da = pack.real_da(v);
            let (s, c, h) = (da >> 12, (da >> 3) & 0o777, (da >> 2) & 1);
            // Disk 1 of a two-disk file system is the other Diablo drive.
            let drive = diablo_drive ^ ((da >> 1) & 1);
            if !self.put_diablo_page(partition, drive, (c, h, s), page) {
                return Err(format!("Diablo page {v} maps outside the drive"));
            }
        }
        Ok(pack.pages.len())
    }

    /// Both Diablo drives share one Trident head. A blank boot page alone
    /// doesn't imply the rest of the partition is available for import.
    #[cfg(test)]
    pub(crate) fn diablo_partition_empty(&self, partition: u16) -> bool {
        let first = DIABLO_CYL_OFFSET as usize;
        let end = (first + 2 * DIABLO_CYLINDERS as usize).min(self.cylinders);
        let head = partition as usize - 1;
        head < self.heads && (first..end).all(|c| self.tracks[c * self.heads + head].is_none())
    }

    /// Read an AEmu partition back as an Alto pack of the given shape
    /// (e.g. 203 x 2 x 12 for a Diablo 31, 406 x 2 x 12 for a model 44).
    pub fn export_diablo(&self, partition: u16, diablo_drive: u16, cylinders: usize, heads: usize, sectors: usize) -> AltoPack {
        let mut pack = AltoPack { cylinders, heads, sectors, pages: Vec::new() };
        for v in 0..cylinders * heads * sectors {
            let da = pack.real_da(v);
            let p = self.get_diablo_page(partition, diablo_drive, ((da >> 3) & 0o777, (da >> 2) & 1, da >> 12));
            pack.pages.push(p);
        }
        pack
    }

    fn ready(&self, now_ns: u64) -> bool {
        now_ns >= self.seek_done_ns
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Write,
    Check,
    Read,
}

fn op_kind(op: u8) -> Option<Kind> {
    match op & 3 {
        1 => Some(Kind::Write),
        2 => Some(Kind::Check),
        3 => Some(Kind::Read),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
enum Act {
    StartBlock(usize, Kind),
    PopSync,
    PopData,
    PushData(usize),
    PushZero,
    CheckCompare,
    EndBlock(usize),
    Finish,
}

struct Transfer {
    acts: Vec<(u64, Act)>,
    pos: usize,
    drive: Option<usize>,
    cyl: usize,
    head: usize,
    sector: usize,
    rd: Vec<u16>,
    wr: Vec<u16>,
    inhibit: bool,
}

/// The disk controller as an I/O device.
pub struct DiskController {
    pub drives: [Option<DiskDrive>; 4],
    // Control register.
    ops: u8,
    enable_run: bool,
    debug_mode: bool,
    block_til_index: bool,
    active: bool,
    // Format RAM.
    ram: [u16; 16],
    ram_addr: usize,
    // Tag register and drive select.
    tag: u16,
    addr: usize,
    sel: bool,
    tag_due: Option<u64>,
    // Wakeup flip-flops.
    index_tw: bool,
    sector_tw: bool,
    tag_tw: bool,
    wr_done: bool,
    // Write-fill tracking (stands in for TIOA = DiskData).
    wr_enabled: bool,
    wr_remaining: usize,
    wr_next_block: usize,
    // Errors.
    sector_ovfl: bool,
    fifo_under: bool,
    fifo_over: bool,
    read_data_err: bool,
    compare_err: bool,
    // FIFO.
    fifo: VecDeque<(u16, Kind)>,
    fifo_raddr: u8,
    fifo_waddr: u8,
    cur_kind: Option<Kind>,
    muff: u8,
    xfer: Option<Transfer>,
    /// Time of the last processed subsector/index pulse of the addressed drive.
    pulse_from: u64,
    next_pulse: Option<(u64, u32, bool)>,
    now_ns: u64,
    /// Physical sector of the most recent sector pulse (diagnostic).
    pub last_sector: Option<usize>,
    /// Transfers started (diagnostic).
    pub transfers: u64,
}

impl Default for DiskController {
    fn default() -> Self {
        DiskController::new()
    }
}

impl DiskController {
    /// A controller with no drives.
    pub fn new() -> DiskController {
        DiskController {
            drives: [None, None, None, None],
            ops: 0,
            enable_run: false,
            debug_mode: false,
            block_til_index: false,
            active: false,
            ram: [0; 16],
            ram_addr: 0,
            tag: 0,
            addr: 0,
            sel: false,
            tag_due: None,
            index_tw: false,
            sector_tw: false,
            tag_tw: false,
            wr_done: false,
            wr_enabled: false,
            wr_remaining: 0,
            wr_next_block: 0,
            sector_ovfl: false,
            fifo_under: false,
            fifo_over: false,
            read_data_err: false,
            compare_err: false,
            fifo: VecDeque::new(),
            fifo_raddr: 0,
            fifo_waddr: 0,
            cur_kind: None,
            muff: 0,
            xfer: None,
            pulse_from: 0,
            next_pulse: None,
            now_ns: 0,
            last_sector: None,
            transfers: 0,
        }
    }

    /// A controller with drive 0 loaded from `image`, if given.
    pub fn with_image(image: Option<&Path>) -> Result<DiskController, String> {
        let mut c = DiskController::new();
        if let Some(p) = image {
            c.attach(0, DiskDrive::load(p)?);
        }
        Ok(c)
    }

    /// A controller with up to four drive images.
    pub fn with_images(images: &[Option<PathBuf>]) -> Result<DiskController, String> {
        let mut c = DiskController::new();
        for (i, p) in images.iter().enumerate().take(4) {
            if let Some(p) = p {
                c.attach(i, DiskDrive::load(p)?);
            }
        }
        Ok(c)
    }

    /// Put a drive on unit `unit` (0-3).
    pub fn attach(&mut self, unit: usize, mut d: DiskDrive) {
        d.phase_ns = (unit as u64 * REV_NS) / 5;
        self.drives[unit & 3] = Some(d);
        self.next_pulse = None;
    }

    pub fn drive(&self, unit: usize) -> Option<&DiskDrive> {
        self.drives.get(unit)?.as_ref()
    }

    pub fn drive_mut(&mut self, unit: usize) -> Option<&mut DiskDrive> {
        self.drives.get_mut(unit)?.as_mut()
    }

    /// Write all changed drives back to their image files.
    pub fn flush(&mut self) -> Result<(), String> {
        for d in self.drives.iter_mut().flatten() {
            d.flush()?;
        }
        Ok(())
    }

    fn r1(&self, i: usize) -> u64 {
        (self.ram[i] & 0o7777) as u64 + 1
    }

    fn cur_drive(&self) -> Option<&DiskDrive> {
        if self.addr < 4 {
            self.drives[self.addr].as_ref()
        } else {
            None
        }
    }

    fn cur_drive_mut(&mut self) -> Option<&mut DiskDrive> {
        if self.addr < 4 {
            self.drives[self.addr].as_mut()
        } else {
            None
        }
    }

    /// Next subsector pulse of the addressed drive strictly after `after`:
    /// (time, pulse number since index, is index).
    fn pulse_after(&self, after: u64) -> Option<(u64, u32, bool)> {
        let d = self.cur_drive()?;
        let (num, den) = (d.format.jumper.0 as u128, d.format.jumper.1 as u128);
        let rev = REV_NS as u128;
        let rel = after as u128 + rev - d.phase_ns as u128 % rev;
        let pos = rel % rev;
        let base = after as u128 - pos;
        let mut p = pos * num / (rev * den) + 1;
        let at = |p: u128| p * rev * den / num;
        while at(p) <= pos {
            p += 1;
        }
        if at(p) >= rev {
            let pidx = if num % den == 0 { (num / den) as u32 } else { 0 };
            Some(((base + rev) as u64, pidx, true))
        } else {
            Some(((base + at(p)) as u64, p as u32, false))
        }
    }

    fn any_error(&self) -> bool {
        (0o20..=0o35).any(|m| self.muffler(m))
    }

    /// The muffler signal at controller address `m` (HM "Muffler Input").
    fn muffler(&self, m: u8) -> bool {
        self.muffler_at(m, self.now_ns)
    }

    fn muffler_at(&self, m: u8, now: u64) -> bool {
        let d = self.cur_drive();
        let selected = self.sel && d.is_some();
        match m {
            0o001 => self.index_tw,
            0o002 => self.sector_tw,
            0o003 => self.tag_tw,
            0o004 => self.rd_fifo_tw(),
            0o005 => self.wr_fifo_tw(),
            0o010 => self.enable_run,
            0o011 => self.debug_mode,
            0o012 => self.cur_kind != Some(Kind::Read),
            0o013 => self.cur_kind != Some(Kind::Write),
            0o014 => self.cur_kind != Some(Kind::Check),
            0o015 => self.active,
            0o016 => self.addr & 2 != 0,
            0o017 => self.addr & 1 != 0,
            0o020 => selected && d.is_some_and(|d| d.seek_inc),
            0o021 => selected && d.is_some_and(|d| d.head_ovfl),
            0o022 => selected && d.is_some_and(|d| d.dev_check),
            0o023 => !selected,
            0o024 => !selected,
            0o025 => !selected || !d.is_some_and(|d| d.ready(now)),
            0o026 => self.sector_ovfl,
            0o027 => self.fifo_under,
            0o030 => self.fifo_over,
            0o031 => self.read_data_err,
            0o032 => selected && d.is_some_and(|d| d.read_only),
            0o033 => selected && d.is_some_and(|d| d.cyl_offset),
            0o034 | 0o035 => false,
            0o036 => (0o20..=0o35).any(|i| self.muffler_at(i, now)),
            0o037 => (0o20..=0o31).chain(0o34..=0o35).any(|i| self.muffler_at(i, now)),
            0o040..=0o043 => (self.ram_addr >> (3 - (m - 0o40))) & 1 != 0,
            0o044..=0o057 => (self.ram[self.ram_addr] >> (11 - (m - 0o44))) & 1 != 0,
            0o060..=0o077 => (self.tag >> (15 - (m - 0o60))) & 1 != 0,
            0o100 => self.active && matches!(self.cur_kind, Some(Kind::Read | Kind::Check)),
            0o101 => self.active && self.cur_kind == Some(Kind::Write),
            0o105 => true,
            0o110..=0o113 => (self.fifo_waddr >> (3 - (m - 0o110))) & 1 != 0,
            0o114..=0o117 => (self.fifo_raddr >> (3 - (m - 0o114))) & 1 != 0,
            _ => false,
        }
    }

    fn rd_fifo_tw(&self) -> bool {
        match self.fifo.front() {
            Some((_, Kind::Read)) => self.fifo.len() >= 3,
            Some((_, Kind::Check)) => true,
            _ => false,
        }
    }

    fn wr_fifo_tw(&self) -> bool {
        self.wr_done || (self.wr_enabled && FIFO_WORDS - self.fifo.len() >= 4)
    }

    fn push_fifo(&mut self, w: u16, k: Kind) {
        if self.fifo.len() >= FIFO_WORDS {
            self.fifo_over = true;
        } else {
            self.fifo.push_back((w, k));
            self.fifo_waddr = (self.fifo_waddr + 1) & 15;
        }
    }

    fn pop_fifo(&mut self) -> u16 {
        match self.fifo.pop_front() {
            Some((w, _)) => {
                self.fifo_raddr = (self.fifo_raddr + 1) & 15;
                w
            }
            None => {
                self.fifo_under = true;
                0
            }
        }
    }

    /// Process all events up to `t` (ns).
    fn advance(&mut self, t: u64) {
        loop {
            if self.next_pulse.is_none() {
                self.next_pulse = self.pulse_after(self.pulse_from.max(self.now_ns.saturating_sub(1)));
            }
            let tp = self.next_pulse.map_or(u64::MAX, |p| p.0);
            let tt = self.tag_due.unwrap_or(u64::MAX);
            let tx = self.xfer.as_ref().map_or(u64::MAX, |x| x.acts.get(x.pos).map_or(u64::MAX, |a| a.0));
            let e = tp.min(tt).min(tx);
            if e > t {
                break;
            }
            self.now_ns = self.now_ns.max(e);
            if tx == e {
                self.xfer_step();
            } else if tt == e {
                self.tag_due = None;
                self.tag_tw = true;
            } else {
                let (pt, p, idx) = self.next_pulse.take().unwrap();
                self.pulse_from = pt;
                self.pulse(pt, p, idx);
            }
        }
        self.now_ns = self.now_ns.max(t);
    }

    fn pulse(&mut self, t: u64, p: u32, index: bool) {
        let Some(d) = self.cur_drive() else { return };
        let n1 = d.subsector_count + 1;
        let ready = d.ready(t);
        if index && self.sel && self.enable_run && (!self.block_til_index || ready) {
            self.block_til_index = false;
            self.index_tw = true;
        }
        if p != 0 && p.is_multiple_of(n1) {
            let phys = (p / n1 - 1) as usize;
            self.last_sector = Some(phys);
            if self.active {
                self.sector_ovfl = true;
                self.finish();
            }
            if self.enable_run && !self.block_til_index {
                self.sector_tw = true;
            }
            if self.enable_run && op_kind(self.ops >> 6).is_some() && !self.active {
                self.start_transfer(t, phys);
            }
        }
    }

    fn start_transfer(&mut self, t0: u64, sector: usize) {
        let mut acts = Vec::new();
        let at = |w: u64| t0 + w * WORD_NS;
        let mut w = 0u64;
        for b in 0..4 {
            let Some(k) = op_kind(self.ops >> (6 - 2 * b)) else { break };
            acts.push((at(w), Act::StartBlock(b, k)));
            w += if b == 0 { 1 + self.r1(13) + 1 + self.r1(8) } else { 1 + self.r1(9) };
            if k == Kind::Write {
                acts.push((at(w), Act::PopSync));
            }
            w += 1;
            let n = self.r1(b);
            for i in 0..n {
                acts.push((at(w + i), if k == Kind::Write { Act::PopData } else { Act::PushData(i as usize) }));
            }
            w += n;
            let tail = if k == Kind::Write {
                self.r1(14) + self.r1(12) + self.r1(14)
            } else {
                let g = self.r1(13);
                for i in 0..g + 2 {
                    acts.push((at(w + i), Act::PushZero));
                }
                if k == Kind::Check {
                    acts.push((at(w + g + 1), Act::CheckCompare));
                }
                g + 1 + self.r1(14) + self.r1(14)
            };
            w += tail;
            acts.push((at(w - self.r1(14)), Act::EndBlock(b)));
        }
        acts.push((at(w), Act::Finish));
        acts.sort_by_key(|a| a.0);
        let (drive, cyl, head) = match self.cur_drive() {
            Some(d) if self.sel && d.ready(t0) && !d.head_ovfl => (Some(self.addr), d.cyl, d.head),
            _ => (None, 0, 0),
        };
        self.active = true;
        self.transfers += 1;
        if std::env::var_os("D1DISKLOG").is_some() {
            eprintln!("disk xfer at {} ms {} drive {:?} cyl {} head {} sector {}", t0 / 1_000_000, self.transfers, drive, cyl, head, sector);
        }
        self.xfer = Some(Transfer { acts, pos: 0, drive, cyl, head, sector, rd: Vec::new(), wr: Vec::new(), inhibit: false });
    }

    fn xfer_step(&mut self) {
        let mut x = self.xfer.take().unwrap();
        let act = x.acts[x.pos].1;
        x.pos += 1;
        match act {
            Act::StartBlock(b, k) => {
                if b > 0 && self.compare_err {
                    self.read_data_err = true;
                }
                self.cur_kind = Some(k);
                x.wr.clear();
                x.rd.clear();
                match k {
                    Kind::Write => {
                        x.inhibit = self.any_error() || x.drive.is_none();
                        if let Some(d) = x.drive.and_then(|u| self.drives[u].as_mut()) {
                            if d.read_only {
                                d.dev_check = true;
                                x.inhibit = true;
                            }
                        }
                    }
                    Kind::Check | Kind::Read => {
                        if k == Kind::Check {
                            self.compare_err = true;
                        }
                        let n = self.r1(b) as usize;
                        x.rd = match x.drive.and_then(|u| self.drives[u].as_ref()) {
                            Some(d) => d.read_block(x.cyl, x.head, x.sector, b, n),
                            None => vec![0; n],
                        };
                    }
                }
            }
            Act::PopSync => {
                self.pop_fifo();
            }
            Act::PopData => {
                let w = self.pop_fifo();
                x.wr.push(w);
            }
            Act::PushData(i) => {
                let k = self.cur_kind.unwrap_or(Kind::Read);
                self.push_fifo(x.rd[i], k);
            }
            Act::PushZero => {
                let k = self.cur_kind.unwrap_or(Kind::Read);
                self.push_fifo(0, k);
            }
            Act::CheckCompare => {
                if self.compare_err {
                    self.read_data_err = true;
                }
            }
            Act::EndBlock(b) => {
                if self.cur_kind == Some(Kind::Write) {
                    if !x.inhibit && !self.any_error() {
                        if let Some(d) = x.drive.and_then(|u| self.drives[u].as_mut()) {
                            d.write_block(x.cyl, x.head, x.sector, b, &x.wr);
                        }
                    }
                    self.wr_done = true;
                    self.wr_enabled = false;
                }
            }
            Act::Finish => {
                self.xfer = Some(x);
                self.finish();
                self.tag_tw = true;
                return;
            }
        }
        self.xfer = Some(x);
    }

    fn finish(&mut self) {
        if self.compare_err {
            self.read_data_err = true;
        }
        self.active = false;
        self.ops = 0;
        self.cur_kind = None;
        self.xfer = None;
        self.wr_enabled = false;
        self.wr_remaining = 0;
    }

    fn do_tag(&mut self, v: u16) {
        let old = self.tag;
        self.tag = v;
        let now = self.now_ns;
        if v & 0x8000 != 0 && old & 0x8000 == 0 && v & 0o40 != 0 {
            let n = ((v >> 6) & 0o17) as u32;
            if let Some(d) = self.cur_drive_mut() {
                d.subsector_count = n;
            }
        }
        if v & 0x8000 == 0 && old & 0x8000 != 0 {
            let a = (v & 0o17) as usize;
            let new_addr = if a < 4 { a } else { 4 };
            if new_addr != self.addr {
                self.addr = new_addr;
                self.next_pulse = None;
                self.pulse_from = now;
            }
            self.sel = v & 0o20 != 0;
        }
        if v & 0x8000 != 0 || v & 0x7000 == 0 {
            return;
        }
        self.tag_due = Some(now + TAG_NS);
        let sel = self.sel;
        let Some(d) = self.cur_drive_mut() else { return };
        if !sel {
            return;
        }
        let bus = (v & 0o7777) as usize;
        if v & 0x4000 != 0 {
            // Cylinder tag.
            if !d.ready(now) || bus >= d.cylinders {
                d.dev_check = true;
            } else {
                let dist = bus.abs_diff(d.cyl) as u64;
                if dist > 0 {
                    d.seek_done_ns = now + 2_000_000 + dist * 20_000;
                }
                d.cyl = bus;
            }
        }
        if v & 0x2000 != 0 {
            // Head tag.
            if !d.ready(now) {
                d.dev_check = true;
            }
            d.cyl_offset = bus & 0o200 != 0;
            let h = bus & 0o77;
            if h >= d.heads {
                d.head_ovfl = true;
            } else {
                d.head = h;
                d.head_ovfl = false;
            }
        }
        if v & 0x1000 != 0 {
            // Control tag.
            if bus & 0o10 != 0 {
                d.dev_check = false;
                d.head_ovfl = false;
                d.seek_inc = false;
            }
            if bus & 0o20 != 0 {
                d.head = 0;
            }
            if bus & 0o2 != 0 {
                d.cyl = 0;
                d.head = 0;
                d.seek_inc = false;
                d.dev_check = false;
                d.seek_done_ns = now;
            }
            if bus & 0o1 != 0 {
                if d.head + 1 >= d.heads {
                    d.head_ovfl = true;
                } else {
                    d.head += 1;
                }
            }
            if bus & 0o200 != 0 && d.read_only {
                d.dev_check = true;
            }
        }
    }

    fn do_control(&mut self, v: u16) {
        self.ram_addr = 0;
        if self.active {
            // Abort: the first Output clears Active (HM "Control Register").
            self.finish();
            self.fifo.clear();
            return;
        }
        if v & 0o2000 != 0 {
            self.enable_run = false;
            self.debug_mode = false;
        }
        self.debug_mode = v & 0o1000 != 0;
        self.block_til_index = v & 0o400 != 0;
        self.ops = (v & 0o377) as u8;
        self.fifo.clear();
        self.wr_enabled = false;
        self.wr_remaining = 0;
        self.wr_next_block = 0;
        self.wr_done = false;
    }

    fn do_data_out(&mut self, v: u16) {
        if !self.wr_enabled && self.wr_remaining == 0 {
            let mut b = self.wr_next_block;
            while b < 4 && op_kind(self.ops_for_fill() >> (6 - 2 * b)) != Some(Kind::Write) {
                b += 1;
            }
            if b < 4 {
                self.wr_remaining = 1 + self.r1(b) as usize;
                self.wr_next_block = b + 1;
                self.wr_enabled = true;
            }
        }
        if self.fifo.len() >= FIFO_WORDS {
            self.fifo_over = true;
        } else {
            self.fifo.push_back((v, Kind::Write));
            self.fifo_waddr = (self.fifo_waddr + 1) & 15;
        }
        if self.wr_remaining > 0 {
            self.wr_remaining -= 1;
            if self.wr_remaining == 0 {
                self.wr_enabled = false;
            }
        }
    }

    /// The ops the write-fill tracker follows: the loaded register, or the
    /// running transfer's (the register is zeroed when it finishes).
    fn ops_for_fill(&self) -> u8 {
        self.ops
    }
}

impl Device for DiskController {
    fn input(&mut self, tioa: u8, now: u64) -> Option<u16> {
        if !(TIOA_CONTROL..=TIOA_TAG).contains(&tioa) {
            return None;
        }
        self.advance(now * CYCLE_NS);
        self.wr_done = false;
        Some(match tioa {
            TIOA_MUFF => self.muffler(self.muff) as u16,
            TIOA_DATA => self.pop_fifo(),
            _ => 0,
        })
    }

    fn output(&mut self, tioa: u8, v: u16, now: u64) -> bool {
        if !(TIOA_CONTROL..=TIOA_TAG).contains(&tioa) {
            return false;
        }
        self.advance(now * CYCLE_NS);
        self.wr_done = false;
        match tioa {
            TIOA_CONTROL => self.do_control(v),
            TIOA_MUFF => {
                if v & 0o20000 != 0 {
                    self.compare_err = false;
                }
                if v & 0o10000 != 0 {
                    self.read_data_err = true;
                }
                if v & 0o4000 != 0 {
                    self.index_tw = false;
                }
                if v & 0o2000 != 0 {
                    self.sector_tw = false;
                }
                if v & 0o1000 != 0 {
                    self.tag_tw = false;
                }
                if v & 0o400 != 0 {
                    self.sector_ovfl = false;
                    self.fifo_under = false;
                    self.fifo_over = false;
                    self.read_data_err = false;
                    self.compare_err = false;
                }
                self.muff = (v & 0o377) as u8;
            }
            TIOA_DATA => self.do_data_out(v),
            TIOA_RAM => {
                self.ram[self.ram_addr] = v & 0o7777;
                if self.ram_addr == 15 {
                    self.enable_run = true;
                }
                self.ram_addr = (self.ram_addr + 1) & 15;
            }
            _ => self.do_tag(v),
        }
        true
    }

    fn wakeups(&self) -> u16 {
        if !self.enable_run {
            return 0;
        }
        let w = self.index_tw || self.sector_tw || self.tag_tw || self.rd_fifo_tw() || self.wr_fifo_tw();
        if w {
            1 << DSK_TASK
        } else {
            0
        }
    }

    fn tick(&mut self, now: u64) {
        self.advance(now * CYCLE_NS);
    }

    fn next_event(&self) -> u64 {
        let tp = self.next_pulse.map_or_else(|| self.pulse_after(self.pulse_from.max(self.now_ns.saturating_sub(1))).map_or(u64::MAX, |p| p.0), |p| p.0);
        let tt = self.tag_due.unwrap_or(u64::MAX);
        let tx = self.xfer.as_ref().map_or(u64::MAX, |x| x.acts.get(x.pos).map_or(u64::MAX, |a| a.0));
        let e = tp.min(tt).min(tx);
        if e == u64::MAX {
            u64::MAX
        } else {
            e.div_ceil(CYCLE_NS)
        }
    }

    fn reset(&mut self) {
        self.enable_run = false;
        self.debug_mode = false;
        self.sel = false;
        self.addr = 0;
        self.next_pulse = None;
        self.finish();
        self.fifo.clear();
        self.index_tw = false;
        self.sector_tw = false;
        self.tag_tw = false;
        self.wr_done = false;
        self.tag_due = None;
    }

    fn dmux(&self, addr: u16, now: u64) -> Option<bool> {
        // Cedar DiskHeadDorado.mesa, DMuxFromMufAddr and ClassifyDrive.
        if (0o2000..=0o2177).contains(&addr) {
            Some(self.muffler_at((addr & 0o177) as u8, now.saturating_mul(CYCLE_NS).max(self.now_ns)))
        } else {
            None
        }
    }

    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny harness playing the role of the disk microcode.
    struct H {
        d: DiskController,
        now: u64,
    }

    impl H {
        fn out(&mut self, tioa: u8, v: u16) {
            assert!(self.d.output(tioa, v, self.now));
            self.now += 1;
        }
        fn inp(&mut self, tioa: u8) -> u16 {
            let v = self.d.input(tioa, self.now).unwrap();
            self.now += 1;
            v
        }
        fn muff(&mut self, m: u16) -> bool {
            self.out(TIOA_MUFF, m);
            self.now += 1;
            self.inp(TIOA_MUFF) & 1 != 0
        }
        /// Block until the disk wakeup is up (the processor's view).
        fn block(&mut self) {
            for _ in 0..10_000_000 {
                self.d.tick(self.now);
                if self.d.wakeups() & (1 << DSK_TASK) != 0 {
                    return;
                }
                self.now = self.d.next_event().max(self.now + 1);
            }
            panic!("no wakeup");
        }
        fn drive_tag(&mut self, t: u16) {
            self.out(TIOA_TAG, t);
            self.out(TIOA_TAG, t | 0x8000);
            self.out(TIOA_TAG, t & 0o7777);
        }
        fn send_tag(&mut self, t: u16) {
            self.out(TIOA_MUFF, 0o1000);
            self.out(TIOA_TAG, t);
            loop {
                self.block();
                if self.muff(0o3) {
                    break;
                }
                self.out(TIOA_MUFF, 0o6000);
            }
            self.out(TIOA_MUFF, 0o1000);
        }
        /// InitRamDiablo (A/AltoDiabloDisk.mc 589-624) after ClearDisk.
        fn init(&mut self) {
            self.out(TIOA_CONTROL, 0o2000);
            self.out(TIOA_CONTROL, 0o2000);
            self.out(TIOA_TAG, 0x8000);
            self.out(TIOA_TAG, 0);
            self.out(TIOA_MUFF, 0o7400);
            // SetDriveAndSubSector[0, 3]
            let t = (3 << 6) | 0o20;
            self.drive_tag(t);
            self.drive_tag(t | 0o40);
            self.out(TIOA_MUFF, 0o7000);
            self.out(TIOA_CONTROL, 0o400);
            self.out(TIOA_MUFF, 0o2000);
            for v in [1, 7, 0o377, 0, 0o104, 0o204, 4, 0, 0o33, 6, 0o11, 2, 2, 1, 0, 0] {
                self.out(TIOA_RAM, v);
            }
            self.out(TIOA_MUFF, 0o7400);
        }
        /// UpdateSector-like wait for the given physical sector's pulse
        /// minus one, so that a command issued now runs in `sector`.
        fn wait_sector_before(&mut self, sector: usize) {
            loop {
                self.block();
                let s = self.muff(0o2);
                let i = self.muff(0o1);
                self.out(TIOA_MUFF, 0o7000);
                if s && !i && self.d.last_sector == Some(sector.wrapping_sub(1)) {
                    return;
                }
                if sector == 0 && i {
                    return;
                }
            }
        }
    }

    fn harness() -> H {
        let mut d = DiskController::new();
        d.attach(0, DiskDrive::new(DriveKind::T80, Format::STANDARD));
        let mut h = H { d, now: 10 };
        h.init();
        h
    }

    #[test]
    fn head_probe_detects_t80() {
        let mut h = harness();
        h.drive_tag(0o20);
        h.send_tag(0x2000 | 5);
        assert!(h.muff(0o21), "HeadOvfl after head 5 on a T-80");
        assert_eq!(h.d.dmux(0o2021, h.now), Some(true));
        h.send_tag(0x1000 | 0o10);
        assert!(!h.muff(0o21));
        assert!(!h.muff(0o23) && !h.muff(0o24));
        assert_eq!(h.d.dmux(0o2023, h.now), Some(false));
        h.drive_tag(0o21);
        assert_eq!(h.d.dmux(0o2023, h.now), Some(true));
        assert_eq!(h.d.dmux(0o2024, h.now), Some(true));
        assert_eq!(h.d.dmux(0o2200, h.now), None);
        // T-300: head 5 is fine.
        let mut d = DiskController::new();
        d.attach(0, DiskDrive::new(DriveKind::T300, Format::STANDARD));
        let mut h = H { d, now: 10 };
        h.init();
        h.drive_tag(0o20);
        h.send_tag(0x2000 | 5);
        assert!(!h.muff(0o21));
    }

    #[test]
    fn seek_raises_not_ready() {
        let mut h = harness();
        h.drive_tag(0o20);
        h.send_tag(0x4000 | 100);
        assert!(h.muff(0o25), "NotReady during seek");
        let t0 = h.now;
        while h.muff(0o25) {
            h.block();
            h.out(TIOA_MUFF, 0o7000);
        }
        let ms = (h.now - t0) * CYCLE_NS / 1000;
        assert!(ms > 2000 && ms < 30_000, "seek took {ms} us");
        assert_eq!(h.d.drive(0).unwrap().cyl, 100);
        // Deselected: status reads NotSelected.
        h.drive_tag(0);
        assert!(h.muff(0o23));
    }

    #[test]
    fn sector_pulses_and_index() {
        let mut h = harness();
        h.drive_tag(0o20);
        let mut sectors = 0;
        let mut seen_index = 0;
        let t0 = h.now;
        while (h.now - t0) * CYCLE_NS < 5 * REV_NS {
            h.block();
            let s = h.muff(0o2);
            let i = h.muff(0o1);
            h.out(TIOA_MUFF, 0o7000);
            if i {
                seen_index += 1;
            }
            if s && seen_index >= 1 {
                sectors += 1;
            }
            if seen_index == 3 {
                break;
            }
        }
        // Between the first and third index: 2 revolutions of 29 sectors.
        assert_eq!(sectors, 58);
    }

    /// Write a header/label/data sector, then read it back and check it.
    #[test]
    fn write_then_read_sector() {
        let mut h = harness();
        h.drive_tag(0o20);
        h.send_tag(0x4000 | 10);
        while h.muff(0o25) {
            h.block();
            h.out(TIOA_MUFF, 0o7000);
        }
        h.send_tag(0x2000 | 2);
        let lens = [2usize, 8, 256];
        let data: Vec<Vec<u16>> = lens.iter().enumerate().map(|(b, &n)| (0..n).map(|i| (b * 1000 + i) as u16 ^ 0x5a5a).collect()).collect();
        // Write all three blocks in sector 7.
        h.wait_sector_before(7);
        h.out(TIOA_CONTROL, 0o124);
        h.block(); // start of sector
        assert!(h.muff(0o2));
        h.out(TIOA_MUFF, 0o2000);
        for blk in &data {
            h.out(TIOA_DATA, 0o201);
            for &w in blk {
                h.block();
                assert!(h.d.wakeups() != 0);
                h.out(TIOA_DATA, w);
            }
            // TIOA[DiskControl]; Block until the write is done.
            h.block();
            assert!(h.d.wr_done);
        }
        assert!(!h.muff(0o36), "no write error");
        assert_eq!(h.d.drive(0).unwrap().read_block(10, 2, 7, 2, 256), data[2]);
        // Read it back: header check (all zero memory), label and data read.
        h.wait_sector_before(7);
        h.out(TIOA_CONTROL, 0o274);
        h.block();
        h.out(TIOA_MUFF, 0o2000);
        // Header: check mode, one word per wakeup. Microcode clears
        // CompareErr after checking the data words and before CheckECC.
        let mut got = vec![];
        for _ in 0..2 {
            h.block();
            assert!(h.muff(0o4), "RdFifoTW in check mode");
            got.push(h.inp(TIOA_DATA));
        }
        h.out(TIOA_MUFF, 0o20000);
        for _ in 0..4 {
            h.block();
            assert!(h.muff(0o4), "RdFifoTW in check mode");
            got.push(h.inp(TIOA_DATA));
        }
        assert_eq!(&got[..2], &data[0][..]);
        assert_eq!(&got[2..], &[0, 0, 0, 0]);
        for b in 1..3 {
            let n = lens[b] + 4;
            let mut got = vec![];
            h.block();
            assert!(h.muff(0o4), "RdFifoTW for read");
            // Main loop: data words and the first garbage word.
            while got.len() < lens[b] + 1 {
                h.block();
                got.push(h.inp(TIOA_DATA));
            }
            // ReadECC: one wakeup, then three Inputs.
            h.block();
            for _ in 0..3 {
                got.push(h.inp(TIOA_DATA));
            }
            assert_eq!(got.len(), n);
            assert_eq!(&got[..lens[b]], &data[b][..]);
            assert_eq!(&got[lens[b]..], &[0, 0, 0, 0], "ECC words zero");
        }
        // End of transfer: TagTW, no errors.
        h.block();
        assert!(h.muff(0o3));
        assert!(!h.muff(0o37), "no read error");
        assert!(!h.d.active);
    }

    #[test]
    fn check_error_latched_at_end_of_check_block() {
        let mut h = harness();
        h.drive_tag(0o20);
        h.wait_sector_before(4);
        // [Check header (2w), Check label (8w), Read data (256w)] = 0o254.
        h.out(TIOA_CONTROL, 0o254);
        h.block();
        h.out(TIOA_MUFF, 0o2000);
        // Header check passes: clear CompareErr before CheckECC.
        for _ in 0..2 {
            h.block();
            h.inp(TIOA_DATA);
        }
        h.out(TIOA_MUFF, 0o20000);
        for _ in 0..4 {
            h.block();
            h.inp(TIOA_DATA);
        }
        assert!(!h.muff(0o37), "no read error after matching header check");
        assert!(!h.muff(0o31), "ReadDataErr clear after matching header check");
        // Label check fails: microcode leaves CompareErr set and runs CheckECC.
        for _ in 0..8 + 4 {
            h.block();
            h.inp(TIOA_DATA);
        }
        // PilotDisk reads muffReadError immediately after CheckECC, before the
        // data block starts; ReadDataErr must already be latched for the label.
        assert!(h.muff(0o37), "muffReadError must be set right after failed label CheckECC");
        assert!(h.muff(0o31), "ReadDataErr must be set right after failed label CheckECC");
    }

    #[test]
    fn diablo_mapping_and_pack_roundtrip() {
        // A/AltoDiabloDisk.mc 186-257: cylinder+3, head = partition-1,
        // odd cylinder flips the Diablo head, sector = 14*head + sector.
        assert_eq!(diablo_to_dorado(0, 0, 0, 0, 1), (3, 0, 0));
        assert_eq!(diablo_to_dorado(0, 1, 0, 5, 1), (4, 0, 19));
        assert_eq!(diablo_to_dorado(1, 2, 1, 11, 2), (411, 1, 25));
        let mut pack = AltoPack { cylinders: 2, heads: 2, sectors: 12, pages: vec![] };
        for v in 0..48 {
            let mut p = [0u16; PAGE_WORDS];
            for (i, w) in p.iter_mut().enumerate() {
                *w = (v * 300 + i) as u16;
            }
            pack.pages.push(p);
        }
        let mut d = DiskDrive::new(DriveKind::T80, Format::STANDARD);
        assert!(d.diablo_partition_empty(1));
        assert!(d.put_diablo_page(2, 1, (1, 0, 4), &pack.pages[1]));
        assert!(!d.diablo_partition_empty(2));
        assert!(d.diablo_partition_empty(1));
        assert_eq!(d.import_diablo(1, 0, &pack).unwrap(), 48);
        // Page 0 data word 255 is the first word AEmu reads from the disk.
        assert_eq!(d.read_block(3, 0, 0, 2, 1)[0], 10 + 255);
        let back = d.export_diablo(1, 0, 2, 2, 12);
        assert!(back.pages == pack.pages);
    }

    #[test]
    fn image_save_load() {
        let dir = std::env::temp_dir().join(format!("dorado-disk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t80.dsk");
        new_disk("t80", &p).unwrap();
        let mut d = DiskDrive::load(&p).unwrap();
        assert!(d.write_block(814, 4, 28, 2, &[1, 2, 3]));
        d.flush().unwrap();
        let e = DiskDrive::load(&p).unwrap();
        assert_eq!(e.read_block(814, 4, 28, 2, 4), vec![1, 2, 3, 0]);
        assert_eq!(e.heads, 5);
        std::fs::remove_dir_all(&dir).ok();
    }
}
