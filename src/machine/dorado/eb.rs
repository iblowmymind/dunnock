//! Dorado microcode images in LoadRam ".eb" form (AEmu LoadRam.mc, 1982).
//!
//! An .eb file is a 256-word overhead page followed by 4-word Items:
//!
//! ```text
//! word 0: extraIM[0:3] ,, 0 ,, unused[8] ,, type[3]   (IM 0, IFUM 1, End 2, RM 3)
//! word 1: addr
//! word 2: word0      word 3: word1
//! ```
//!
//! IM: word0 = `RSTK[1:3]`,,ALUF,,BSEL,,LC,,ASEL; word1 = FF,,JCN;
//!     extraIM = LHparityBad,,`RSTK[0]`,,RHparityBad,,BLOCK.
//! IFUM: `addr[6:7]` = instruction set, `addr[8:15]` = opcode;
//!     word0 = PackedA,,`IFaddr'[0:9]`; word1 = the right half.
//! RM: word0 is the value.  End: word0 = checksum, word1 = start address.
//! All item words sum to 0 mod 2^16.

/// One microinstruction, as stored in IM (34 bits plus two parity flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImWord {
    /// `RSTK[0:3]`,,ALUF,,BSEL,,LC,,ASEL (17 bits, the left half).
    pub left: u32,
    /// BLOCK,,FF,,JCN (17 bits, the right half).
    pub right: u32,
    pub lh_bad: bool,
    pub rh_bad: bool,
}

impl ImWord {
    pub fn from_item(extra: u16, w0: u16, w1: u16) -> ImWord {
        let rstk0 = (extra >> 2) & 1;
        let block = extra & 1;
        ImWord {
            left: ((rstk0 as u32) << 16) | w0 as u32,
            right: ((block as u32) << 16) | w1 as u32,
            lh_bad: extra & 8 != 0,
            rh_bad: extra & 2 != 0,
        }
    }
    pub fn rstk(&self) -> u8 {
        (self.left >> 13) as u8 & 0xF
    }
    pub fn aluf(&self) -> u8 {
        (self.left >> 9) as u8 & 0xF
    }
    pub fn bsel(&self) -> u8 {
        (self.left >> 6) as u8 & 7
    }
    pub fn lc(&self) -> u8 {
        (self.left >> 3) as u8 & 7
    }
    pub fn asel(&self) -> u8 {
        self.left as u8 & 7
    }
    pub fn block(&self) -> bool {
        self.right & 0x10000 != 0
    }
    pub fn ff(&self) -> u8 {
        (self.right >> 8) as u8
    }
    pub fn jcn(&self) -> u8 {
        self.right as u8
    }
    /// The power-on/Midas-reset pattern: a local jump to itself.
    pub fn self_loop(addr: u16) -> ImWord {
        ImWord { left: 0o104, right: 0o37600 | (addr as u32 & 0o77), lh_bad: false, rh_bad: false }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Im { addr: u16, word: ImWord },
    Ifum { addr: u16, lh: u16, rh: u16 },
    Rm { addr: u16, value: u16 },
}

#[derive(Clone, Debug)]
pub struct Image {
    pub name: String,
    pub items: Vec<Item>,
    pub start: u16,
    /// Words after the End item (InitialAltoMesaDorado carries an overlay there).
    pub trailer: Vec<u16>,
}

pub fn words_of(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect()
}

/// Parse the items starting at `w[0]` (no overhead page). Returns the
/// image and the number of words consumed.
pub fn parse_items(w: &[u16]) -> Result<(Vec<Item>, u16, usize), String> {
    let mut items = Vec::new();
    let mut sum: u16 = 0;
    let mut i = 0;
    while i + 4 <= w.len() {
        let it = &w[i..i + 4];
        for &x in it {
            sum = sum.wrapping_add(x);
        }
        i += 4;
        match it[0] & 7 {
            0 => items.push(Item::Im { addr: it[1] & 0o7777, word: ImWord::from_item(it[0] >> 12, it[2], it[3]) }),
            1 => items.push(Item::Ifum { addr: it[1], lh: it[2] & 0o3777, rh: it[3] }),
            3 => items.push(Item::Rm { addr: it[1] & 0o377, value: it[2] }),
            2 => {
                if sum != 0 {
                    return Err(format!("checksum error (sum {sum:o})"));
                }
                return Ok((items, it[3], i));
            }
            t => return Err(format!("bad item type {t} at word {}", i - 4)),
        }
    }
    Err("no End item".into())
}

pub fn parse(bytes: &[u8]) -> Result<Image, String> {
    let w = words_of(bytes);
    if w.len() < 260 || w[0] != 1 {
        return Err("not a Dorado .eb file".into());
    }
    let name: String = w[4..64]
        .iter()
        .flat_map(|x| x.to_be_bytes())
        .take_while(|&b| b != 0)
        .map(|b| if (0x20..0x7f).contains(&b) { b as char } else { ' ' })
        .collect();
    let (items, start, n) = parse_items(&w[256..])?;
    Ok(Image { name: name.trim().to_string(), items, start, trailer: w[256 + n..].to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_fields() {
        // LoadRam's "IFUReset, LRItem_ A0, Branch[.+2]" style word: check field slicing.
        let w = ImWord::from_item(0b0101, 0b101_1100_011_010_001, 0xABCD);
        assert_eq!(w.rstk(), 0b1101);
        assert_eq!(w.aluf(), 0b1100);
        assert_eq!(w.bsel(), 3);
        assert_eq!(w.lc(), 2);
        assert_eq!(w.asel(), 1);
        assert!(w.block());
        assert_eq!(w.ff(), 0xAB);
        assert_eq!(w.jcn(), 0xCD);
        assert!(!w.lh_bad && !w.rh_bad);
    }

    #[test]
    fn parse_synthetic() {
        let mut w = vec![0u16; 256];
        w[0] = 1;
        let items = [[0u16, 0o1076, 0o104, 0o37677], [3, 5, 0o1234, 0], [1, 0o1377, 0o3000, 0o7777]];
        let mut sum = 0u16;
        for it in items {
            for x in it {
                sum = sum.wrapping_add(x);
            }
            w.extend(it);
        }
        let end = [2u16, 0, 0, 0o1076];
        let s2 = end.iter().fold(sum, |a, &x| a.wrapping_add(x));
        w.extend([2, 0, 0u16.wrapping_sub(s2), 0o1076]);
        let bytes: Vec<u8> = w.iter().flat_map(|x| x.to_be_bytes()).collect();
        let img = parse(&bytes).unwrap();
        assert_eq!(img.start, 0o1076);
        assert_eq!(img.items.len(), 3);
        assert_eq!(img.items[1], Item::Rm { addr: 5, value: 0o1234 });
    }
}
