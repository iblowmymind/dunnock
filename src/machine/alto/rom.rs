//! The Alto's microinstruction and constant PROMs.
//!
//! ROM0 on the Alto II uses the version-3 ("AltoCode23/24") dumps.
//! Both generations hold their data inverted and are addressed with the
//! complement of the microinstruction address; in three of the
//! nibbles one bit is stored true rather than inverted.  The constant PROMs are wired with
//! their address lines permuted and their data lines in reverse order.
//! These wiring facts come from the dump notes kept with the images
//! (dumpconst.c) and are checked against the microcode source (the word at
//! 0 must be NOVEM: `IR_L_MAR_0, :INXB, SAD_ L`) and against the constants
//! declared in AltoConsts23.mu.

use super::SystemType;
use std::io;
use std::path::Path;

/// Microinstruction fields (bit 0 is the most significant of 32).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Micro {
    pub rsel: u8,
    pub aluf: u8,
    pub bs: u8,
    pub f1: u8,
    pub f2: u8,
    pub load_t: bool,
    pub load_l: bool,
    pub next: u16,
}

impl Micro {
    pub fn decode(w: u32) -> Micro {
        Micro {
            rsel: (w >> 27) as u8 & 0o37,
            aluf: (w >> 23) as u8 & 0o17,
            bs: (w >> 20) as u8 & 7,
            f1: (w >> 16) as u8 & 0o17,
            f2: (w >> 12) as u8 & 0o17,
            load_t: w >> 11 & 1 != 0,
            load_l: w >> 10 & 1 != 0,
            next: (w & 0o1777) as u16,
        }
    }
}

/// PROM file name and the bits stored true in it, from microinstruction
/// bit 0 (most significant nibble) down.
const MI_PROMS: [(&str, u8); 8] = [
    ("55x.3", 0),
    ("64x.3", 0),
    ("65x.3", 0),
    ("63x.3", 8),
    ("53x.3", 8),
    ("60x.3", 4),
    ("61x.3", 0),
    ("62x.3", 0),
];

pub fn microcode_from(proms: &[Vec<u8>; 8]) -> Vec<u32> {
    let len = proms[0].len();
    (0..len)
        .map(|a: usize| {
            let i = len - 1 - a;
            MI_PROMS.iter().enumerate().fold(0u32, |w, (k, &(_, x))| {
                w | ((((!proms[k][i]) & 0xf) ^ x) as u32) << (28 - 4 * k)
            })
        })
        .collect()
}

/// Constant ROM address line permutation (ROM address i reads PROM word j(i)).
fn const_addr(i: usize) -> usize {
    (i & 1) << 7 | (i & 2) << 1 | (i & 4) >> 1 | (i & 8) >> 3 | (i & 0xf0) >> 1
}

pub fn constants_from(proms: &[Vec<u8>; 4]) -> Vec<u16> {
    (0..256)
        .map(|i| {
            let j = const_addr(i);
            let raw = (proms[3][j] as u16 & 15) << 12
                | (proms[2][j] as u16 & 15) << 8
                | (proms[1][j] as u16 & 15) << 4
                | (proms[0][j] as u16 & 15);
            !raw.reverse_bits()
        })
        .collect()
}

fn read(dir: &Path, name: &str, len: usize) -> io::Result<Vec<u8>> {
    let p = dir.join(name);
    let b = std::fs::read(&p).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
    if b.len() != len {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{}: expected {len} bytes", p.display())));
    }
    Ok(b)
}

/// Load (microcode ROM, constant ROM) from a directory of PROM dumps.
pub fn load(dir: &Path) -> io::Result<(Vec<u32>, Vec<u16>)> {
    load_for(dir, SystemType::default())
}

pub fn load_for(dir: &Path, system: SystemType) -> io::Result<(Vec<u32>, Vec<u16>)> {
    let mut mi: [Vec<u8>; 8] = Default::default();
    let mut c: [Vec<u8>; 4] = Default::default();
    let mut words = Vec::new();
    if system == SystemType::AltoI {
        // The high two address bits select one of four 256-word rows.
        let dir = dir.join("alto1");
        for row in 0..4 {
            for (k, chip) in mi.iter_mut().enumerate() {
                *chip = read(&dir, &format!("{row}{k}_23.BIN"), 256)?;
            }
            words.extend(microcode_from(&mi));
        }
        for (k, chip) in c.iter_mut().enumerate() {
            *chip = read(&dir, &format!("C{k}_23.BIN"), 256)?;
            // The Alto I constant dumps have the opposite data polarity.
            for b in chip {
                *b = !*b;
            }
        }
    } else {
        for (k, (name, _)) in MI_PROMS.iter().enumerate() {
            mi[k] = read(dir, name, 1024)?;
        }
        words = microcode_from(&mi);
        if system == SystemType::Rom2K {
            let dir = dir.join("rom1");
            let mesa = ["U54", "U74", "U75", "U73", "U52", "U70", "U71", "U72"];
            for (chip, name) in mi.iter_mut().zip(mesa) {
                *chip = read(&dir, name, 1024)?;
            }
            words.extend(microcode_from(&mi));
        }
        for (k, chip) in c.iter_mut().enumerate() {
            *chip = read(dir, &format!("c{k}.3"), 256)?;
        }
    }
    Ok((words, constants_from(&c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alto_i_rows_and_mesa_bank_match_contralto() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/alto");
        let (first, constants) = load_for(&dir, SystemType::AltoI).unwrap();
        assert_eq!(first.len(), 1024);
        assert_eq!(
            [first[0], first[256], first[512], first[768]],
            [0x2811c54a, 0x201000da, 0x00700a01, 0x304022fc]
        );
        assert_eq!(&constants[..8], &[0, 1, 2, 0xfffe, 0xffff, 0xffff, 15, 0xffff]);
        let (mesa, _) = load_for(&dir, SystemType::Rom2K).unwrap();
        assert_eq!(mesa.len(), 2048);
        assert_eq!(&mesa[..1024], load(&dir).unwrap().0);
        assert_eq!(mesa[1024], 0x40004001);
        assert_eq!(mesa[1792], 0x6b820403);
    }

    #[test]
    fn decode_roms() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/alto");
        let (mi, k) = load(&dir).unwrap();
        // NOVEM: IR_L_MAR_0, :INXB, SAD_ L  (SAD = R5)
        let m = Micro::decode(mi[0]);
        assert_eq!((m.rsel, m.aluf, m.bs, m.f1, m.f2, m.load_l, m.next), (5, 0, 1, 1, 0o14, true, 0o522));
        // RSEL 0 with BS 6 (_MOUSE) masks the mouse to 4 bits (MRT).
        assert_eq!(&k[0..8], &[0, 1, 2, 0o177776, 0o177777, 0o177777, 0o17, 0o177777]);
    }
}
