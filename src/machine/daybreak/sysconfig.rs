//! The 6085 system configuration: the contents of the 93C46 configuration
//! EEPROM that the Offline Diagnostics' *System Configuration Utility* edits.
//!
//! The EEPROM holds 64 16-bit words (numbered 1..64 here, as the utility
//! does).  Words 1..62 are configuration; word 63 is the Xerox (XNS) software
//! checksum of words 1..62 -- ones-complement add, then rotate left one bit,
//! per word -- and word 64 is its complement.  The algorithm was confirmed
//! against all of the dumped EEPROMs in `roms/6085/eeprom/`.
//!
//! Dunnock builds the EEPROM from this structure at power-up, so a machine
//! can be configured from the emulator instead of by running the diagnostics.

use std::fmt::Write as _;

/// Word numbers (1-based) of the fields mapped so far.
pub mod word {
    /// Rigid disk heads (high byte) and sectors per track (low byte).
    pub const DISK_HEADS_SECTORS: usize = 7;
    /// Rigid disk cylinders.
    pub const DISK_CYLINDERS: usize = 8;
    /// Rigid disk reduced-write-current cylinder (0xFFFF = none).
    pub const DISK_RWC: usize = 9;
    /// Rigid disk write-precompensation cylinder (0x7FFF = none).
    pub const DISK_PRECOMP: usize = 10;
    /// Rigid disk type code.
    pub const DISK_CODE: usize = 11;
}

/// A rigid drive the System Configuration Utility knows (its "Disk Types
/// Supported" list) with the parameters it stores for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriveType {
    /// Short name used in configuration files and on the command line.
    pub key: &'static str,
    /// The utility's description, e.g. "40MB Mod 2 -M1303".
    pub label: &'static str,
    pub heads: u8,
    pub sectors: u8,
    pub cylinders: u16,
    pub rwc: u16,
    pub precomp: u16,
    pub code: u16,
}

impl DriveType {
    pub fn geometry(&self) -> super::rdc::Geometry {
        super::rdc::Geometry { cylinders: self.cylinders as usize, heads: self.heads as usize, sectors: self.sectors as usize }
    }

    /// Formatted capacity in bytes (512-byte sectors).
    pub fn capacity(&self) -> u64 {
        self.heads as u64 * self.sectors as u64 * self.cylinders as u64 * 512
    }
}

/// The US/RX drive list, in the utility's order.
pub const DRIVE_TYPES: &[DriveType] = &[
    DriveType { key: "st212", label: "10MB Mod 1 - ST212", heads: 4, sectors: 16, cylinders: 306, rwc: 0xffff, precomp: 0x0080, code: 0x0001 },
    DriveType { key: "st213", label: "10MB Mod 2 - ST213", heads: 2, sectors: 16, cylinders: 0x265, rwc: 0xffff, precomp: 0x012c, code: 0x0009 },
    DriveType { key: "m1325", label: "80MB Mod 1 - M1325", heads: 8, sectors: 16, cylinders: 960, rwc: 0xffff, precomp: 0x7fff, code: 0x0008 },
];

pub fn drive_type(key: &str) -> Option<&'static DriveType> {
    DRIVE_TYPES.iter().find(|d| d.key.eq_ignore_ascii_case(key))
}

/// The manufacturing configuration of serial 071888 (8K control store,
/// 3.7 MB, Micropolis 1325), used as the default.
const DEFAULT_WORDS: [u16; 62] = {
    let mut w = [0u16; 62];
    w[0] = 0x0001;
    w[1] = 0x0001;
    w[2] = 0x0001;
    w[3] = 0x00e1;
    w[4] = 0x0105;
    w[5] = 0x0110;
    w[6] = 0x0810;
    w[7] = 0x03c0;
    w[8] = 0xffff;
    w[9] = 0x7fff;
    w[10] = 0x0008;
    w[11] = 0xff03;
    w[12] = 0x220c;
    w[13] = 0x0002;
    w[21] = 0x4000;
    w
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SysConfig {
    /// Words 1..62 (index 0 = word 1).
    pub words: [u16; 62],
    /// Set the rigid disk type from the loaded pack's geometry at power-up
    /// (the configuration file's `disk_type = auto`).
    pub disk_auto: bool,
}

impl Default for SysConfig {
    fn default() -> Self {
        SysConfig { words: DEFAULT_WORDS, disk_auto: true }
    }
}

/// The drive type whose geometry is `g`, if any.
pub fn drive_type_for(g: super::rdc::Geometry) -> Option<&'static DriveType> {
    DRIVE_TYPES.iter().find(|d| d.geometry() == g)
}

/// The XNS software checksum of `words`.
pub fn checksum(words: &[u16]) -> u16 {
    let mut c: u32 = 0;
    for &w in words {
        c += w as u32;
        if c > 0xffff {
            c = (c + 1) & 0xffff;
        }
        c = ((c << 1) | (c >> 15)) & 0xffff;
    }
    c as u16
}

impl SysConfig {
    pub fn get(&self, word: usize) -> u16 {
        self.words[word - 1]
    }

    pub fn put(&mut self, word: usize, v: u16) {
        self.words[word - 1] = v;
    }

    /// Read a configuration from an EEPROM image (128 bytes, little-endian
    /// words as the 93C46 model stores them).
    pub fn from_image(img: &[u8]) -> SysConfig {
        let mut c = SysConfig { disk_auto: false, ..SysConfig::default() };
        for (i, w) in c.words.iter_mut().enumerate() {
            if let Some(b) = img.get(i * 2..i * 2 + 2) {
                *w = u16::from_le_bytes([b[0], b[1]]);
            }
        }
        c
    }

    /// The EEPROM image, checksummed.
    pub fn image(&self) -> [u8; 128] {
        let mut out = [0u8; 128];
        let ck = checksum(&self.words);
        for (i, w) in self.words.iter().chain([ck, !ck].iter()).enumerate() {
            out[i * 2..i * 2 + 2].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    // ---- Rigid disk ----

    pub fn disk_geometry(&self) -> (u16, u8, u8) {
        let hs = self.get(word::DISK_HEADS_SECTORS);
        (self.get(word::DISK_CYLINDERS), (hs >> 8) as u8, hs as u8)
    }

    pub fn set_drive_type(&mut self, d: &DriveType) {
        self.put(word::DISK_HEADS_SECTORS, (d.heads as u16) << 8 | d.sectors as u16);
        self.put(word::DISK_CYLINDERS, d.cylinders);
        self.put(word::DISK_RWC, d.rwc);
        self.put(word::DISK_PRECOMP, d.precomp);
        self.put(word::DISK_CODE, d.code);
    }

    /// The configured drive, if it is one of the known types.
    pub fn drive_type(&self) -> Option<&'static DriveType> {
        let (c, h, s) = self.disk_geometry();
        DRIVE_TYPES.iter().find(|d| {
            d.cylinders == c && d.heads == h && d.sectors == s && d.code == self.get(word::DISK_CODE) && d.precomp == self.get(word::DISK_PRECOMP)
        })
    }

    // ---- Configuration file ----

    /// Apply a `[6085]` configuration-file key.
    pub fn set(&mut self, key: &str, v: &str) -> Result<(), String> {
        let num = |v: &str| -> Result<u16, String> {
            let v = v.trim();
            let r = if let Some(h) = v.strip_prefix("0x") { u16::from_str_radix(h, 16) } else { v.parse() };
            r.map_err(|_| format!("bad number '{v}' for 6085.{key}"))
        };
        match key {
            "disk_type" if v.eq_ignore_ascii_case("auto") => self.disk_auto = true,
            "disk_type" => {
                let d = drive_type(v).ok_or_else(|| format!("unknown 6085 disk type '{v}'"))?;
                self.set_drive_type(d);
                self.disk_auto = false;
            }
            "disk_cylinders" => {
                self.put(word::DISK_CYLINDERS, num(v)?);
                self.disk_auto = false;
            }
            "disk_heads" => {
                let s = self.get(word::DISK_HEADS_SECTORS) & 0xff;
                self.put(word::DISK_HEADS_SECTORS, num(v)? << 8 | s);
            }
            "disk_sectors" => {
                let h = self.get(word::DISK_HEADS_SECTORS) & 0xff00;
                self.put(word::DISK_HEADS_SECTORS, h | (num(v)? & 0xff));
            }
            "disk_precomp" => self.put(word::DISK_PRECOMP, num(v)?),
            "disk_rwc" => self.put(word::DISK_RWC, num(v)?),
            "disk_code" => self.put(word::DISK_CODE, num(v)?),
            k if k.starts_with("word") => {
                let n: usize = k.trim_start_matches("word").trim_start_matches(['.', '_']).parse().map_err(|_| format!("bad key 6085.{k}"))?;
                if !(1..=62).contains(&n) {
                    return Err(format!("6085.{k}: words are numbered 1..62"));
                }
                let h = u16::from_str_radix(v.trim().trim_start_matches("0x"), 16).map_err(|_| format!("bad hex '{v}' for 6085.{k}"))?;
                self.put(n, h);
            }
            _ => return Err(format!("unknown setting 6085.{key}")),
        }
        Ok(())
    }

    /// Write the `[6085]` keys (after the section header).
    pub fn write(&self, s: &mut String) {
        let mut base = SysConfig::default();
        if self.disk_auto {
            let _ = writeln!(s, "disk_type = auto");
        }
        match self.drive_type() {
            _ if self.disk_auto => base.words[word::DISK_HEADS_SECTORS - 1..=word::DISK_CODE - 1].copy_from_slice(&self.words[word::DISK_HEADS_SECTORS - 1..=word::DISK_CODE - 1]),
            Some(d) => {
                let _ = writeln!(s, "disk_type = {}", d.key);
                base.set_drive_type(d);
            }
            None => {
                let (c, h, sec) = self.disk_geometry();
                let _ = writeln!(s, "disk_cylinders = {c}\ndisk_heads = {h}\ndisk_sectors = {sec}");
                let _ = writeln!(s, "disk_precomp = 0x{:04x}\ndisk_rwc = 0x{:04x}\ndisk_code = {}", self.get(word::DISK_PRECOMP), self.get(word::DISK_RWC), self.get(word::DISK_CODE));
                base.words[word::DISK_HEADS_SECTORS - 1..=word::DISK_CODE - 1].copy_from_slice(&self.words[word::DISK_HEADS_SECTORS - 1..=word::DISK_CODE - 1]);
            }
        }
        for n in 1..=62 {
            if self.get(n) != base.get(n) {
                let _ = writeln!(s, "word{n} = {:04x}", self.get(n));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_matches_dumped_eeproms() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/roms/6085/eeprom");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let img = std::fs::read(e.unwrap().path()).unwrap();
            let w: Vec<u16> = img.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            assert_eq!(checksum(&w[..62]), w[62]);
            assert_eq!(w[63], !w[62]);
            let c = SysConfig::from_image(&img);
            assert_eq!(&c.image()[..], &img[..]);
            n += 1;
        }
        assert!(n >= 8);
    }

    #[test]
    fn default_is_serial_071888() {
        let img = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/6085/eeprom.bin")).unwrap();
        assert_eq!(&SysConfig::default().image()[..], &img[..]);
        assert_eq!(SysConfig::default().drive_type().map(|d| d.key), Some("m1325"));
    }
}
