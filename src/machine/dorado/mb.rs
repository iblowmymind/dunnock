//! MicroD ".mb" files, the form Bootstrap and Initial were distributed in
//! (MicroD's output, read by Midas and by the Baseboard's loader).
//!
//! An .mb file is a sequence of blocks of big-endian words:
//!
//! ```text
//! 0  END
//! 1  DATA       sourceLine, then ceil(width/16) words; address post-increments
//! 2  ADDRESS    memory, address
//! 3  FIXUP      memory, address, bits, value
//! 4  MEMORY     memory, width, name (NUL-terminated packed bytes)
//! 5  SYMBOL     memory, address, name
//! 6  EXTFIXUP   memory, address, bits, name
//! ```
//!
//! IM is "image ordered": each 64-bit entry is stored the way Midas wants it
//! for Dorado model 1, and the real IM address is in the low 12 bits of the
//! fourth word.  The first three words hold the 34-bit microinstruction in the
//! shuffled order mddump.bcpl writes for DMachine 2:
//!
//! ```text
//! s0 = iw2[0] ,, iw0[0:14]      s1 = iw0[15] ,, iw1[0:14]
//! s2 = iw1[15] ,, iw2[1:15]     s3 = brkP[0:1] ,, 0 ,, emulator ,, realAddr
//! ```
//!
//! where iw0 = `RSTK[1:3]`,,ALUF,,BSEL,,LC,,ASEL, iw1 = BLOCK,,FF,,`JCN[0:6]` and
//! iw2 = `RSTK[0]`,,`JCN[7]`,,brkP,,unused.  A breakpoint is stored, as in .eb
//! files, as bad parity in both halves.

use super::eb::{ImWord, Item};

#[derive(Clone, Debug, Default)]
pub struct Mb {
    pub im: Vec<Item>,
    /// (address, 6-bit ALUFM entry: bit 5 = carry, bits 0..4 = function).
    pub alufm: Vec<(u8, u8)>,
    pub rm: Vec<(u8, u16)>,
    /// (name, memory number, image address).
    pub symbols: Vec<(String, u16, u16)>,
    /// Image address of each entry of `im`.
    pub image_addr: Vec<u16>,
}

impl Mb {
    /// The real IM address of an IM symbol (symbols carry image addresses).
    pub fn im_symbol(&self, name: &str) -> Option<u16> {
        let im = self.symbols.iter().find(|(n, m, _)| n == name && *m == 1)?;
        self.im.iter().enumerate().find_map(|(i, it)| match it {
            Item::Im { addr, .. } if self.image_addr.get(i) == Some(&im.2) => Some(*addr),
            _ => None,
        })
    }
}

/// Decode one model-1 IM entry into the real address and the word.
pub fn decode_im(s: [u16; 4]) -> (u16, ImWord) {
    let iw0 = (s[0] << 1) | (s[1] >> 15);
    let iw1 = (s[1] << 1) | (s[2] >> 15);
    let iw2 = (s[0] & 0x8000) | (s[2] & 0x7FFF);
    let rstk0 = (iw2 >> 15) as u32;
    let jcn7 = ((iw2 >> 14) & 1) as u32;
    let brk = (iw2 >> 12) & 3;
    let word = ImWord {
        left: (rstk0 << 16) | iw0 as u32,
        right: (((iw1 >> 15) as u32) << 16) | (((iw1 & 0x7FFF) as u32) << 1) | jcn7,
        lh_bad: brk & 2 != 0,
        rh_bad: brk & 1 != 0,
    };
    (s[3] & 0o7777, word)
}

fn name(w: &[u16], i: &mut usize) -> Result<String, String> {
    let mut s = Vec::new();
    loop {
        let x = *w.get(*i).ok_or("truncated name")?;
        *i += 1;
        let (hi, lo) = ((x >> 8) as u8, x as u8);
        if hi == 0 {
            break;
        }
        s.push(hi);
        if lo == 0 {
            break;
        }
        s.push(lo);
    }
    Ok(String::from_utf8_lossy(&s).into_owned())
}

pub fn parse(bytes: &[u8]) -> Result<Mb, String> {
    let w = super::eb::words_of(bytes);
    let mut mb = Mb::default();
    // memory number -> (name, width in bits)
    let mut mems: Vec<(u16, String, u16)> = Vec::new();
    let (mut cur, mut addr) = (0u16, 0u16);
    let mut i = 0;
    let get = |i: usize| w.get(i).copied().ok_or_else(|| "truncated .mb file".to_string());
    while i < w.len() {
        let t = w[i];
        i += 1;
        match t {
            0 => break,
            1 => {
                let (mname, width) = mems
                    .iter()
                    .find(|m| m.0 == cur)
                    .map(|m| (m.1.clone(), m.2))
                    .ok_or("DATA before MEMORY")?;
                let n = (width as usize).div_ceil(16);
                i += 1; // source line
                let d: Vec<u16> = (0..n).map(|k| get(i + k)).collect::<Result<_, _>>()?;
                i += n;
                match mname.as_str() {
                    "IM" if n >= 4 => {
                        let (real, word) = decode_im([d[0], d[1], d[2], d[3]]);
                        mb.im.push(Item::Im { addr: real, word });
                        mb.image_addr.push(addr);
                    }
                    "ALUFM" => mb.alufm.push((addr as u8, ((((d[0] >> 15) & 1) as u8) << 5) | ((d[0] >> 8) as u8 & 0x1F))),
                    "RM" => mb.rm.push((addr as u8, d[0])),
                    _ => {}
                }
                addr = addr.wrapping_add(1);
            }
            2 => {
                cur = get(i)?;
                addr = get(i + 1)?;
                i += 2;
            }
            3 => i += 4,
            4 => {
                let (m, width) = (get(i)?, get(i + 1)?);
                i += 2;
                let n = name(&w, &mut i)?;
                mems.push((m, n, width));
            }
            5 => {
                let (m, a) = (get(i)?, get(i + 1)?);
                i += 2;
                let n = name(&w, &mut i)?;
                mb.symbols.push((n, m, a));
            }
            6 => {
                i += 3;
                name(&w, &mut i)?;
            }
            t => return Err(format!("bad .mb block type {t} at word {}", i - 1)),
        }
    }
    if !mems.iter().any(|m| m.1 == "IM" && m.2 >= 60) {
        return Err("not a Dorado model 1 .mb file".into());
    }
    Ok(mb)
}
