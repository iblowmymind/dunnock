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

    /// The drive as menus name it: its label and geometry, e.g.
    /// "20MB (Mod 2) TM702 (480C/4H/16S)".
    pub fn description(&self) -> String {
        format!("{} ({}C/{}H/{}S)", self.label, self.cylinders, self.heads, self.sectors)
    }
}

/// The drives of the System Configuration Utility's lists, in its order,
/// with the EEPROM words it stores for each (read back from the utility's
/// hex display; Offline Diagnostics 2.0.2).
pub const DRIVE_TYPES: &[DriveType] = &[
    DriveType { key: "st212", label: "10MB (Mod 1) ST212", heads: 4, sectors: 16, cylinders: 306, rwc: 0xffff, precomp: 0x0080, code: 0x0001 },
    DriveType { key: "st213", label: "10MB (Mod 2) ST213", heads: 2, sectors: 16, cylinders: 613, rwc: 0xffff, precomp: 0x012c, code: 0x0009 },
    DriveType { key: "tm703", label: "20MB (Mod 1) TM703", heads: 5, sectors: 16, cylinders: 384, rwc: 0xffff, precomp: 0x0154, code: 0x0002 },
    DriveType { key: "tm702", label: "20MB (Mod 2) TM702", heads: 4, sectors: 16, cylinders: 480, rwc: 0xffff, precomp: 0x012c, code: 0x0003 },
    DriveType { key: "st4026", label: "20MB (Mod 2) ST4026", heads: 4, sectors: 16, cylinders: 480, rwc: 0xffff, precomp: 0x012c, code: 0x0004 },
    DriveType { key: "q530", label: "20MB (Mod 3) Q530", heads: 6, sectors: 16, cylinders: 320, rwc: 0xffff, precomp: 0x0100, code: 0x0006 },
    DriveType { key: "st225", label: "20MB (Mod 4) ST225", heads: 4, sectors: 16, cylinders: 480, rwc: 0xffff, precomp: 0x012c, code: 0x000a },
    DriveType { key: "mr322", label: "20MB (Mod 5) MR322", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x7fff, code: 0x001c },
    DriveType { key: "d3126", label: "20MB (Mod 6) D3126", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x0100, code: 0x001d },
    DriveType { key: "t20-tm703", label: "T20MB (Mod A) TM703", heads: 5, sectors: 16, cylinders: 492, rwc: 0xffff, precomp: 0x0154, code: 0x000f },
    DriveType { key: "t20-tm702", label: "T20MB (Mod B) TM702", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x012c, code: 0x0010 },
    DriveType { key: "t20-st4026", label: "T20MB (Mod B) ST4026", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x012c, code: 0x0011 },
    DriveType { key: "t20-q530", label: "T20MB (Mod C) Q530", heads: 6, sectors: 16, cylinders: 410, rwc: 0xffff, precomp: 0x0100, code: 0x0012 },
    DriveType { key: "t20-st225", label: "T20MB (Mod D) ST225", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x012c, code: 0x0013 },
    DriveType { key: "q540", label: "40MB (Mod 1) Q540", heads: 8, sectors: 16, cylinders: 480, rwc: 0xffff, precomp: 0x0100, code: 0x0005 },
    DriveType { key: "m1303", label: "40MB (Mod 2) M1303", heads: 5, sectors: 16, cylinders: 768, rwc: 0xffff, precomp: 0x0190, code: 0x0007 },
    DriveType { key: "st4051", label: "40MB (Mod 3) ST4051", heads: 5, sectors: 16, cylinders: 768, rwc: 0xffff, precomp: 0x7fff, code: 0x000b },
    DriveType { key: "st251", label: "40MB (Mod 4) ST251", heads: 6, sectors: 16, cylinders: 640, rwc: 0xffff, precomp: 0x7fff, code: 0x000c },
    DriveType { key: "mr535", label: "40MB (Mod 5) MR535", heads: 5, sectors: 16, cylinders: 971, rwc: 0xffff, precomp: 0x0000, code: 0x001e },
    DriveType { key: "d5146h", label: "40MB (Mod 6) D5146H", heads: 8, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x0000, code: 0x001f },
    DriveType { key: "t40-st4051", label: "T40MB (Mod C) ST4051", heads: 5, sectors: 16, cylinders: 977, rwc: 0xffff, precomp: 0x7fff, code: 0x0014 },
    DriveType { key: "t40-st251", label: "T40MB (Mod D) ST251", heads: 6, sectors: 16, cylinders: 815, rwc: 0xffff, precomp: 0x7fff, code: 0x0015 },
    DriveType { key: "m1325", label: "80MB (Mod 1) M1325", heads: 8, sectors: 16, cylinders: 960, rwc: 0xffff, precomp: 0x7fff, code: 0x0008 },
    DriveType { key: "st4096", label: "80MB (Mod 2) ST4096", heads: 9, sectors: 16, cylinders: 853, rwc: 0xffff, precomp: 0x7fff, code: 0x000e },
    DriveType { key: "m2243as", label: "80MB (Mod 3) M2243AS", heads: 11, sectors: 16, cylinders: 698, rwc: 0xffff, precomp: 0x7fff, code: 0x0020 },
    DriveType { key: "mk56fb", label: "80MB (Mod 4) MK56FB", heads: 10, sectors: 16, cylinders: 768, rwc: 0xffff, precomp: 0x7fff, code: 0x0021 },
    DriveType { key: "355-100", label: "100MB (Mod 1) 355-100", heads: 9, sectors: 16, cylinders: 1072, rwc: 0xffff, precomp: 0x7fff, code: 0x0025 },
    DriveType { key: "xt2190", label: "190MB (Mod 1) XT2190", heads: 15, sectors: 16, cylinders: 1224, rwc: 0xffff, precomp: 0x7fff, code: 0x0026 },
    DriveType { key: "fx-mr533", label: "26MB (FX) MR533", heads: 3, sectors: 16, cylinders: 820, rwc: 0xffff, precomp: 0x0000, code: 0x0016 },
    DriveType { key: "fx-mr535", label: "51MB (FX) MR535", heads: 5, sectors: 16, cylinders: 971, rwc: 0xffff, precomp: 0x0000, code: 0x0017 },
    DriveType { key: "fx-m2225d", label: "26MB (FX) M2225D", heads: 4, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x7fff, code: 0x0018 },
    DriveType { key: "fx-m2227d", label: "51MB (FX) M2227D", heads: 8, sectors: 16, cylinders: 615, rwc: 0xffff, precomp: 0x7fff, code: 0x0019 },
    DriveType { key: "fx-m2243t", label: "86MB (FX) M2243T", heads: 7, sectors: 16, cylinders: 1185, rwc: 0xffff, precomp: 0x0240, code: 0x001a },
    DriveType { key: "fx-mk134fa", label: "54MB (FX) MK134FA", heads: 7, sectors: 16, cylinders: 733, rwc: 0xffff, precomp: 0x0200, code: 0x0022 },
    DriveType { key: "fx-mr335", label: "54MB (FX) MR335", heads: 7, sectors: 16, cylinders: 743, rwc: 0xffff, precomp: 0x7fff, code: 0x0023 },
    DriveType { key: "fx-mr548", label: "86MB (FX) MR548", heads: 7, sectors: 16, cylinders: 1185, rwc: 0xffff, precomp: 0x7fff, code: 0x0024 },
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

/// How a configuration field's bits are interpreted.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// One of a list of (value, config key, label).
    Choice(&'static [(u16, &'static str, &'static str)]),
    /// A flag; `true` when the bit is set (or clear, if `inverted`).
    Flag { inverted: bool },
    /// A number (shown and entered in decimal).
    Number,
}

/// A field of the system configuration, as the System Configuration Utility
/// presents it.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// Configuration-file key (in the `[6085]` section).
    pub key: &'static str,
    /// The utility's menu the field belongs to.
    pub group: &'static str,
    pub label: &'static str,
    /// Word number (1-based), bit offset and width.
    pub word: usize,
    pub shift: u32,
    pub width: u32,
    pub kind: Kind,
}

impl Field {
    pub fn mask(&self) -> u16 {
        (((1u32 << self.width) - 1) << self.shift) as u16
    }
}

const BOOT_DEVICES: &[(u16, &str, &str)] = &[(0, "none", "None"), (1, "rigid", "Rigid disk drive"), (2, "floppy", "Floppy disk drive"), (3, "ethernet", "Ethernet")];
const BOOT_DIAGS: &[(u16, &str, &str)] = &[(0, "short", "Short"), (1, "long", "Long"), (2, "none", "No boot diagnostics")];
const HW_VERSIONS: &[(u16, &str, &str)] = &[(1, "b0", "B0/B1"), (2, "b2", "B2")];
const KEYBOARDS: &[(u16, &str, &str)] = &[(0, "none", "No keyboard"), (1, "us", "U.S."), (2, "european", "European"), (3, "japanese", "Japanese"), (4, "lear-siegler", "Lear-Siegler")];
const FLOPPIES: &[(u16, &str, &str)] = &[(0, "none", "Not present"), (4, "360k", "360 KB"), (6, "1.2m", "1.2 MB"), (8, "tape", "Cartridge tape")];
/// The memory-size code for a size written as in `MEMORY` ("1.1" .. "3.7").
pub fn memory_code(size: &str) -> Option<u16> {
    MEMORY.iter().find(|(_, k, _)| k.eq_ignore_ascii_case(size.trim())).map(|(c, _, _)| *c)
}

/// The size key for a memory-size code.
pub fn memory_key(code: u16) -> Option<&'static str> {
    MEMORY.iter().find(|(c, _, _)| *c == code).map(|(_, k, _)| *k)
}

const MEMORY: &[(u16, &str, &str)] = &[(2, "1.1", "1.1 MB (standard)"), (4, "1.6", "1.6 MB"), (6, "2.1", "2.1 MB"), (8, "2.6", "2.6 MB"), (10, "3.2", "3.2 MB"), (12, "3.7", "3.7 MB")];
const VM_SIZES: &[(u16, &str, &str)] = &[(1, "22", "22 bits = 8 MB"), (2, "23", "23 bits = 16 MB"), (3, "24", "24 bits = 32 MB")];
/// One-hot codes (EEpromDefs.mesa: cs4k 1, cs8k 2, cs16k 4; 16K was 3 before
/// October 1988). 16K is the 6085-2's.
const CS_SIZES: &[(u16, &str, &str)] = &[(1, "4k", "4K"), (2, "8k", "8K"), (4, "16k", "16K (6085-2)")];
const OPTION_TYPES: &[(u16, &str, &str)] = &[(0, "none", "Not present"), (1, "lp", "LP option"), (2, "sp", "SP option")];

macro_rules! f {
    ($key:expr, $group:expr, $label:expr, $word:expr, $shift:expr, $width:expr, $kind:expr) => {
        Field { key: $key, group: $group, label: $label, word: $word, shift: $shift, width: $width, kind: $kind }
    };
}

/// Every field mapped from the System Configuration Utility (menu order).
pub const FIELDS: &[Field] = &[
    f!("boot_device", "Boot device", "Default boot device", 4, 0, 4, Kind::Choice(BOOT_DEVICES)),
    f!("boot_icons", "Boot device", "Icons at boot", 4, 4, 1, Kind::Flag { inverted: true }),
    f!("boot_rigid", "Boot device", "Rigid disk boot allowed", 4, 5, 1, Kind::Flag { inverted: false }),
    f!("boot_floppy", "Boot device", "Floppy disk boot allowed", 4, 6, 1, Kind::Flag { inverted: false }),
    f!("boot_ethernet", "Boot device", "Ethernet boot allowed", 4, 7, 1, Kind::Flag { inverted: false }),
    f!("boot_rs232c", "Boot device", "RS232C boot allowed", 4, 8, 1, Kind::Flag { inverted: false }),
    f!("boot_diagnostics", "Boot diagnostics", "Default boot diagnostics", 14, 8, 8, Kind::Choice(BOOT_DIAGS)),
    f!("display_present", "Display", "Display present", 5, 8, 1, Kind::Flag { inverted: false }),
    f!("display_color", "Display", "Color display", 5, 1, 1, Kind::Flag { inverted: false }),
    f!("display_bitmapped", "Display", "Bitmapped display", 5, 7, 1, Kind::Flag { inverted: true }),
    f!("display_large", "Display", "Large screen (Monochrome 19 inch, color 15 inch)", 5, 2, 1, Kind::Flag { inverted: false }),
    f!("floppy0", "Floppy and tape", "Drive zero", 22, 12, 4, Kind::Choice(FLOPPIES)),
    f!("floppy1", "Floppy and tape", "Drive one", 22, 8, 4, Kind::Choice(FLOPPIES)),
    f!("floppy2", "Floppy and tape", "Drive two", 22, 4, 4, Kind::Choice(FLOPPIES)),
    f!("floppy3", "Floppy and tape", "Drive three", 22, 0, 4, Kind::Choice(FLOPPIES)),
    f!("keyboard", "Keyboard", "Keyboard", 6, 8, 8, Kind::Choice(KEYBOARDS)),
    f!("memory", "Memory", "Memory size", 13, 0, 8, Kind::Choice(MEMORY)),
    f!("pc_board", "Option boards", "PC option board present", 17, 0, 1, Kind::Flag { inverted: false }),
    f!("pc_hardware1", "Option boards", "PC option hardware 1 attributes", 18, 8, 8, Kind::Number),
    f!("pc_hardware2", "Option boards", "PC option hardware 2 attributes", 18, 0, 8, Kind::Number),
    f!("option1", "Option boards", "Universal option 1", 19, 11, 2, Kind::Choice(OPTION_TYPES)),
    f!("option1_attributes", "Option boards", "Universal option 1 attributes", 19, 8, 3, Kind::Number),
    f!("option1_interrupt", "Option boards", "Universal option 1 interrupt allocation", 19, 0, 8, Kind::Number),
    f!("option2", "Option boards", "Universal option 2", 20, 11, 2, Kind::Choice(OPTION_TYPES)),
    f!("option2_attributes", "Option boards", "Universal option 2 attributes", 20, 8, 3, Kind::Number),
    f!("option2_interrupt", "Option boards", "Universal option 2 interrupt allocation", 20, 0, 8, Kind::Number),
    f!("option3", "Option boards", "Universal option 3", 21, 11, 2, Kind::Choice(OPTION_TYPES)),
    f!("option3_attributes", "Option boards", "Universal option 3 attributes", 21, 8, 3, Kind::Number),
    f!("option3_interrupt", "Option boards", "Universal option 3 interrupt allocation", 21, 0, 8, Kind::Number),
    f!("virtual_memory", "VM and control store", "Virtual memory size", 13, 8, 4, Kind::Choice(VM_SIZES)),
    f!("control_store", "VM and control store", "Control store size", 13, 12, 4, Kind::Choice(CS_SIZES)),
    f!("hardware_version", "Hardware version", "Hardware version number", 14, 0, 8, Kind::Choice(HW_VERSIONS)),
];

/// Words 37..62 hold the RAM bad page map (26 entries, 0 = unused).
pub const BAD_PAGE_WORDS: std::ops::RangeInclusive<usize> = 37..=62;

/// Words no mapped field covers; written to the configuration file as raw
/// `wordN` keys when they differ from the default.
fn unmapped(word: usize) -> bool {
    !BAD_PAGE_WORDS.contains(&word) && !(word::DISK_HEADS_SECTORS..=word::DISK_CODE).contains(&word) && !FIELDS.iter().any(|f| f.word == word)
}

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

/// The drive type of a pack: by its recorded type code if it has one,
/// else the first type with its geometry.
pub fn drive_type_for(g: super::rdc::Geometry, code: Option<u16>) -> Option<&'static DriveType> {
    code.and_then(|c| DRIVE_TYPES.iter().find(|d| d.code == c && d.geometry() == g)).or_else(|| DRIVE_TYPES.iter().find(|d| d.geometry() == g))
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

/// The laser printer option fitted in the universal option slots: the
/// LPO drives a 4045 laser printer, the SPO a 4045 and a scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaserOption {
    None,
    Lpo,
    Spo,
}

impl LaserOption {
    pub const ALL: [LaserOption; 3] = [LaserOption::None, LaserOption::Lpo, LaserOption::Spo];

    pub fn label(self) -> &'static str {
        match self {
            LaserOption::None => "None",
            LaserOption::Lpo => "Laser Printer Option",
            LaserOption::Spo => "Scanner/Printer Option",
        }
    }
}

const OPTION_SLOTS: [&str; 3] = ["option1", "option2", "option3"];

pub fn field_by_key(key: &str) -> &'static Field {
    FIELDS.iter().find(|f| f.key == key).expect("field")
}

impl SysConfig {
    /// The LPO or SPO board in the option slots (an SPO wins if both are
    /// described: they are mutually exclusive).
    pub fn laser_option(&self) -> LaserOption {
        let kinds: Vec<u16> = OPTION_SLOTS.iter().map(|k| self.field(field_by_key(k))).collect();
        if kinds.contains(&2) {
            LaserOption::Spo
        } else if kinds.contains(&1) {
            LaserOption::Lpo
        } else {
            LaserOption::None
        }
    }

    /// Fit `opt` in option slot 1 (and clear LP/SP from the other slots).
    /// The SPO needs the 8K control store.
    pub fn set_laser_option(&mut self, opt: LaserOption) {
        for k in OPTION_SLOTS {
            let f = field_by_key(k);
            if matches!(self.field(f), 1 | 2) {
                self.put(f.word, 0);
            }
        }
        let code = match opt {
            LaserOption::None => return,
            LaserOption::Lpo => 1,
            LaserOption::Spo => 2,
        };
        self.set_field(field_by_key("option1"), code);
        // The board interrupts on option line 1; the SP option's attribute
        // is 1 (MoonPPO.def: LPOption 08h, SPOption 11h in the high byte).
        self.set_field(field_by_key("option1_attributes"), (code == 2) as u16);
        self.set_field(field_by_key("option1_interrupt"), 2);
        self.normalize();
    }

    /// Enforce the hardware rules: one of LPO and SPO at most (the SPO
    /// wins), and an SPO forces the 8K control store.
    pub fn normalize(&mut self) {
        let opt = self.laser_option();
        if opt == LaserOption::Spo {
            for k in OPTION_SLOTS {
                let f = field_by_key(k);
                if self.field(f) == 1 {
                    self.set_field(f, 0);
                }
            }
            self.set_field(field_by_key("control_store"), 2);
        }
    }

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

    /// A field's raw value.
    pub fn field(&self, f: &Field) -> u16 {
        (self.get(f.word) & f.mask()) >> f.shift
    }

    pub fn set_field(&mut self, f: &Field, v: u16) {
        let w = (self.get(f.word) & !f.mask()) | ((v << f.shift) & f.mask());
        self.put(f.word, w);
    }

    pub fn flag(&self, f: &Field) -> bool {
        let on = self.field(f) != 0;
        match f.kind {
            Kind::Flag { inverted } => on != inverted,
            _ => on,
        }
    }

    pub fn set_flag(&mut self, f: &Field, on: bool) {
        let inverted = matches!(f.kind, Kind::Flag { inverted: true });
        self.set_field(f, (on != inverted) as u16);
    }

    /// A field's value as written in the configuration file.
    pub fn field_text(&self, f: &Field) -> String {
        let v = self.field(f);
        match f.kind {
            Kind::Choice(list) => list.iter().find(|c| c.0 == v).map(|c| c.1.to_string()).unwrap_or_else(|| v.to_string()),
            Kind::Flag { .. } => self.flag(f).to_string(),
            Kind::Number => v.to_string(),
        }
    }

    /// Set a field from configuration-file text.
    pub fn set_field_text(&mut self, f: &Field, text: &str) -> Result<(), String> {
        let t = text.trim();
        let bad = || format!("bad value '{t}' for 6085.{}", f.key);
        match f.kind {
            Kind::Choice(list) => {
                let v = match list.iter().find(|c| c.1.eq_ignore_ascii_case(t)) {
                    Some(c) => c.0,
                    None => t.parse().map_err(|_| bad())?,
                };
                self.set_field(f, v);
            }
            Kind::Flag { .. } => {
                let on = match t.to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" | "1" | "present" => true,
                    "false" | "no" | "off" | "0" | "absent" => false,
                    _ => return Err(bad()),
                };
                self.set_flag(f, on);
            }
            Kind::Number => {
                let v: u16 = t.parse().map_err(|_| bad())?;
                if v > (f.mask() >> f.shift) {
                    return Err(bad());
                }
                self.set_field(f, v);
            }
        }
        Ok(())
    }

    /// The RAM bad page map (non-zero entries).
    pub fn bad_pages(&self) -> Vec<u16> {
        BAD_PAGE_WORDS.map(|w| self.get(w)).filter(|&v| v != 0).collect()
    }

    pub fn set_bad_pages(&mut self, pages: &[u16]) {
        for (i, w) in BAD_PAGE_WORDS.enumerate() {
            self.put(w, pages.get(i).copied().unwrap_or(0));
        }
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

    /// Whether drive zero writes 1.2 MB floppies.
    pub fn high_density_floppy(&self) -> bool {
        self.field_text(field_by_key("floppy0")) == "1.2m"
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
            "bad_pages" => {
                let mut pages = Vec::new();
                for p in v.split(|c: char| c == ',' || c.is_whitespace()).filter(|p| !p.is_empty()) {
                    pages.push(p.parse::<u16>().map_err(|_| format!("bad page number '{p}'"))?);
                }
                if pages.len() > 26 {
                    return Err("at most 26 bad pages".into());
                }
                self.set_bad_pages(&pages);
            }
            k if FIELDS.iter().any(|f| f.key == k) => {
                let f = FIELDS.iter().find(|f| f.key == k).unwrap();
                self.set_field_text(f, v)?;
                // An LP or SP board carries the attribute the System
                // Configuration Utility gives it (high byte 08h or 11h,
                // which the boot diagnostics check); a later
                // `optionN_attributes` key still overrides it.
                if OPTION_SLOTS.contains(&k) && matches!(self.field(f), 1 | 2) {
                    let attrs = field_by_key(&format!("{k}_attributes"));
                    self.set_field(attrs, (self.field(f) == 2) as u16);
                }
            }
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
        for f in FIELDS {
            let _ = writeln!(s, "{} = {}", f.key, self.field_text(f));
        }
        let pages = self.bad_pages();
        let _ = writeln!(s, "bad_pages = {}", pages.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(","));
        for n in 1..=62 {
            if unmapped(n) && self.get(n) != base.get(n) {
                let _ = writeln!(s, "word{n} = {:04x}", self.get(n));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spo_excludes_lpo_and_forces_8k() {
        let mut c = SysConfig::default();
        c.set("control_store", "4k").unwrap();
        c.set_laser_option(LaserOption::Lpo);
        assert_eq!(c.laser_option(), LaserOption::Lpo);
        assert_eq!(c.field_text(field_by_key("control_store")), "4k");
        c.set("option2", "sp").unwrap();
        c.normalize();
        assert_eq!(c.laser_option(), LaserOption::Spo);
        assert_eq!(c.field_text(field_by_key("option1")), "none");
        assert_eq!(c.field_text(field_by_key("control_store")), "8k");
        c.set_laser_option(LaserOption::None);
        assert_eq!(c.laser_option(), LaserOption::None);
    }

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
    fn fields_round_trip_through_text() {
        let mut c = SysConfig::default();
        for (k, v) in [("boot_device", "floppy"), ("boot_icons", "false"), ("boot_floppy", "false"), ("boot_rs232c", "true"), ("display_color", "true"), ("display_bitmapped", "false"), ("display_large", "false")] {
            c.set(k, v).unwrap();
        }
        // As the utility stored these choices.
        assert_eq!(c.get(4), 0x01b2);
        assert_eq!(c.get(5), 0x0183);
        c.set("floppy0", "1.2m").unwrap();
        c.set("floppy1", "tape").unwrap();
        c.set("floppy2", "360k").unwrap();
        assert_eq!(c.get(22), 0x6840);
        c.set("memory", "1.6").unwrap();
        c.set("virtual_memory", "24").unwrap();
        c.set("control_store", "4k").unwrap();
        assert_eq!(c.get(13), 0x1304);
        c.set("option1", "lp").unwrap();
        c.set("option1_attributes", "7").unwrap();
        c.set("option1_interrupt", "3").unwrap();
        c.set("option2", "sp").unwrap();
        c.set("option2_attributes", "6").unwrap();
        assert_eq!((c.get(19), c.get(20)), (0x0f03, 0x1600));
        c.set("bad_pages", "5").unwrap();
        assert_eq!(c.get(37), 5);
        let mut text = String::new();
        c.write(&mut text);
        let mut d = SysConfig::default();
        for line in text.lines() {
            let (k, v) = line.split_once('=').unwrap();
            d.set(k.trim(), v.trim()).unwrap();
        }
        assert_eq!(c, d);
    }

    #[test]
    fn default_is_serial_071888() {
        let img = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/roms/6085/eeprom.bin")).unwrap();
        assert_eq!(&SysConfig::default().image()[..], &img[..]);
        assert_eq!(SysConfig::default().drive_type().map(|d| d.key), Some("m1325"));
    }
}
