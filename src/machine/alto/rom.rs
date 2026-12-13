//! The Alto II's read-only memories: the 1K x 32 microinstruction ROM
//! (eight 1K x 4 PROMs) and the 256 x 16 constant ROM (four 256 x 4 PROMs).
//!
//! The PROM images are the dumps of the version-3 (Alto II, "AltoCode23/24")
//! parts.  The chips hold their data inverted and are addressed with the
//! complement of the microinstruction address; in three of the
//! nibbles one bit is stored true rather than inverted.  The constant PROMs are wired with
//! their address lines permuted and their data lines in reverse order.
//! These wiring facts come from the dump notes kept with the images
//! (dumpconst.c) and are checked against the microcode source (the word at
//! 0 must be NOVEM: `IR_L_MAR_0, :INXB, SAD_ L`) and against the constants
//! declared in AltoConsts23.mu.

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
    (0..1024)
        .map(|a: usize| {
            let i = !a & 0x3ff;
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
    let mut mi: [Vec<u8>; 8] = Default::default();
    for (k, (n, _)) in MI_PROMS.iter().enumerate() {
        mi[k] = read(dir, n, 1024)?;
    }
    let mut c: [Vec<u8>; 4] = Default::default();
    for k in 0..4 {
        c[k] = read(dir, &format!("c{k}.3"), 256)?;
    }
    Ok((microcode_from(&mi), constants_from(&c)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
