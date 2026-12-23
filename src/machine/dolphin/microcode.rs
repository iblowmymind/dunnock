//! D0 microcode file formats.
//!
//! * The boot EPROM pair (CS board 2716s): microinstruction bits 0-15 and
//!   16-31 in consecutive 16-bit words at EPROM address
//!   (`CSaddr[0:3]`,,`CSaddr[6:11]`)*2 (D0CSProms.bcpl's comment says `[1:3]`, but
//!   its fixCSaddr uses all four page bits), high byte in one chip and low byte in the
//!   other (D0CSProms.bcpl).  The dumps on bitsavers read the data lines in
//!   reverse order.
//! * MicroD ".mb" output (Micro manual appendix; MakeLoaderFile.mesa):
//!   type-tagged blocks; IM data words are W0, W1, W2, address.
//! * ".eb" boot files (MakeLoaderFile.mesa): a 256-word header page, then
//!   3-word records (`addr[0:11]`,,`W2[0:3]`; W0; W1) ending with address 7777b,
//!   whose record holds a checksum and the starting location.  A file may
//!   hold several such overlays.

use super::cpu::cs_word;

/// The boot ROM as 1024 control-store words, indexed by
/// `CSaddr[0:3]`,,`CSaddr[6:11]`.
pub fn boot_rom_from_eproms(hi: &[u8], lo: &[u8]) -> Vec<u64> {
    let rev = |b: u8| b.reverse_bits();
    let word = |e: usize| -> u16 { ((rev(hi[e]) as u16) << 8) | rev(lo[e]) as u16 };
    (0..1024).map(|i| cs_word(word(2 * i), word(2 * i + 1), 0o140000)).collect()
}

fn words_be(data: &[u8]) -> Vec<u16> {
    data.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes([c[0], c[1]])).collect()
}

/// Microinstructions and RM initial values from a MicroD .mb file.
#[derive(Debug, Default, Clone)]
pub struct MbFile {
    pub im: Vec<(u16, u64)>,
    pub rm: Vec<(u16, u16)>,
    pub symbols: Vec<(String, u16, u16)>,
    /// CS address of each IM word, in .mb order (IM symbol values index this).
    pub im_addr: Vec<u16>,
    /// CS addresses of instructions MicroD marked as Midas breakpoints.
    pub breakpoints: Vec<u16>,
}

pub fn parse_mb(data: &[u8]) -> Result<MbFile, String> {
    let w = words_be(data);
    let mut i = 0usize;
    let mut out = MbFile::default();
    let mut mems: Vec<(u16, String, u16)> = Vec::new();
    let mut cur = 0u16;
    let mut addr = 0u16;
    let get = |i: &mut usize| -> Result<u16, String> {
        let v = *w.get(*i).ok_or("truncated .mb file")?;
        *i += 1;
        Ok(v)
    };
    let get_str = |i: &mut usize| -> Result<String, String> {
        let mut s = Vec::new();
        loop {
            let x = *w.get(*i).ok_or("truncated .mb string")?;
            *i += 1;
            let (a, b) = ((x >> 8) as u8, x as u8);
            if a == 0 {
                break;
            }
            s.push(a);
            if b == 0 {
                break;
            }
            s.push(b);
        }
        Ok(String::from_utf8_lossy(&s).into_owned())
    };
    loop {
        if i >= w.len() {
            break;
        }
        let t = get(&mut i)? & 0xff;
        match t {
            0 => break,
            1 => {
                get(&mut i)?; // source line number
                let m = mems.iter().find(|m| m.0 == cur).cloned();
                match m {
                    Some((_, name, width)) => {
                        let n = (width as usize).div_ceil(16);
                        let mut d = Vec::with_capacity(n);
                        for _ in 0..n {
                            d.push(get(&mut i)?);
                        }
                        if name == "IM" {
                            out.im.push((d[3] & 0o7777, cs_word(d[0], d[1], d[2])));
                            out.im_addr.push(d[3] & 0o7777);
                            // W3[0] carries D0Lang's BRKP@ bit.
                            if d[3] & 0x8000 != 0 {
                                out.breakpoints.push(d[3] & 0o7777);
                            }
                        } else if name == "RM" {
                            out.rm.push((addr, d[0]));
                        }
                    }
                    None => return Err(format!("data for undefined memory {cur}")),
                }
                addr = addr.wrapping_add(1);
            }
            2 => {
                cur = get(&mut i)?;
                addr = get(&mut i)?;
            }
            3 => {
                // Forward reference fixup: memory, location, value.
                get(&mut i)?;
                get(&mut i)?;
                get(&mut i)?;
            }
            4 => {
                let m = get(&mut i)?;
                let width = get(&mut i)?;
                let name = get_str(&mut i)?;
                mems.push((m, name, width));
            }
            5 => {
                let m = get(&mut i)?;
                let v = get(&mut i)?;
                let name = get_str(&mut i)?;
                out.symbols.push((name, m, v));
            }
            6 => {
                get(&mut i)?;
                get(&mut i)?;
                get(&mut i)?;
                get_str(&mut i)?;
            }
            _ => return Err(format!("unexpected .mb block type {t} at word {}", i - 1)),
        }
    }
    Ok(out)
}

/// One overlay of a .eb file.
#[derive(Debug, Default, Clone)]
pub struct EbOverlay {
    pub inst: Vec<(u16, u64)>,
    pub start: u16,
    pub checksum_ok: bool,
}

/// Parse a .eb (Ether/soft boot) microcode file into its overlays.
pub fn parse_eb(data: &[u8]) -> Result<Vec<EbOverlay>, String> {
    let w = words_be(data);
    if w.len() < 256 {
        return Err("short .eb file".into());
    }
    let mut i = 256usize;
    let mut out = Vec::new();
    while i + 3 <= w.len() {
        let mut ov = EbOverlay::default();
        let mut sum = 0u16;
        loop {
            if i + 3 > w.len() {
                // Some files end with a partial disk page of junk after
                // the last overlay.
                if !out.is_empty() {
                    return Ok(out);
                }
                return Err("truncated .eb overlay".into());
            }
            let (a, b, c) = (w[i], w[i + 1], w[i + 2]);
            i += 3;
            sum = sum.wrapping_add(a).wrapping_add(b).wrapping_add(c);
            let addr = a >> 4;
            if addr == 0o7777 {
                ov.start = c;
                ov.checksum_ok = sum == 0;
                break;
            }
            ov.inst.push((addr, cs_word(b, c, (a & 0xf) << 12)));
        }
        out.push(ov);
        // Overlays may be padded to a page boundary; skip zero words.
        while i < w.len() && w[i] == 0 {
            i += 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::dolphin::cpu::Inst;

    fn rom() -> Vec<u64> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/roms/1100/");
        let hi = std::fs::read(format!("{dir}cs-u35.bin")).unwrap();
        let lo = std::fs::read(format!("{dir}cs-u37.bin")).unwrap();
        boot_rom_from_eproms(&hi, &lo)
    }

    #[test]
    fn eprom_words_have_good_parity() {
        // Indices 1775/1776 (CS 7475/7476) hold the scrambled processor ID, not code.
        let r = rom();
        let bad = r.iter().enumerate().filter(|(i, w)| **w != cs_word(0, 0, 0o140000) && !Inst::decode(**w).parity_ok && *i < 1021).count();
        let badl: Vec<String> = r.iter().enumerate().filter(|(i, w)| **w != cs_word(0, 0, 0o140000) && !Inst::decode(**w).parity_ok && *i < 1021).map(|(i, _)| format!("{i:o}")).collect();
        assert_eq!(bad, 0, "{badl:?}");
        // Location 0: T_StkP_GetRSpec[147], GoTo[StartTest] (Boot.mc).
        let i0 = Inst::decode(r[0]);
        assert!(i0.rmod && i0.lt && i0.jc == 4);
        assert_eq!(i0.rsel, 0o47);
    }

    #[test]
    #[ignore]
    /// EBDIS=<.eb> EBRANGE=<a>-<b> (octal): disassemble an .eb file.
    fn eb_disasm() {
        let ovs = parse_eb(&std::fs::read(std::env::var("EBDIS").unwrap()).unwrap()).unwrap();
        let r = std::env::var("EBRANGE").unwrap_or("0-7777".into());
        let (a, b) = r.split_once('-').unwrap();
        let (a, b) = (u16::from_str_radix(a, 8).unwrap(), u16::from_str_radix(b, 8).unwrap());
        for (n, ov) in ovs.iter().enumerate() {
            eprintln!("overlay {n}: {} words, start {:o}, checksum {}", ov.inst.len(), ov.start, ov.checksum_ok);
            let mut v = ov.inst.clone();
            v.sort();
            for (addr, w) in v.into_iter().filter(|e| (a..=b).contains(&e.0)) {
                eprintln!("{addr:04o}: {w:012o} {}", crate::machine::dolphin::disasm::disasm(&Inst::decode(w)));
            }
        }
    }
}
