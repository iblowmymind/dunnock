//! The Diablo HyType daisy-wheel printer on the Alto's UTILOUT (177016B)
//! and UTILIN (177030B) bits 0-5 (Alto HM 5.4.1).  The program drives the
//! mechanism directly ([`Daisy`]).
//!
//! Every operation completes at once, so the ready bits always read
//! ready and the check bit never reports a fault.

use crate::host::print::daisy::Daisy;

/// UTILOUT bits (bit 0 = MSB).
const PAPER_STROBE: u16 = 0x8000;
const RESTORE: u16 = 0x4000;
const DAISY_STROBE: u16 = 0x1000;
const CARRIAGE_STROBE: u16 = 0x0800;
/// Bits 5-15: sign and magnitude of a move, or bits 9-15 a character.
const SIGN: u16 = 0x0400;
const MAGNITUDE: u16 = 0x03ff;

/// UTILIN bits 0-5 while the printer stands ready: the check bit (1) is
/// high (no fault), bit 2 is unused (high), the ready bits are low.
pub const STATUS_READY: u16 = 0x6000;

/// The carriage moves in 1/60 inch.
const CARRIAGE_UNITS: i32 = 60;

pub struct HyType {
    utilout: u16,
    daisy: Daisy,
}

impl Default for HyType {
    fn default() -> HyType {
        HyType { utilout: 0, daisy: Daisy::new("Alto Diablo printer", CARRIAGE_UNITS) }
    }
}

impl HyType {
    /// The program stored `v` in UTILOUT at `now`: act on each strobe bit
    /// that went from 0 to 1.
    pub fn write(&mut self, v: u16, now: u64) {
        let rising = v & !self.utilout;
        self.utilout = v;
        let arg = if v & SIGN != 0 { -i32::from(v & MAGNITUDE) } else { i32::from(v & MAGNITUDE) };
        if rising & RESTORE != 0 {
            self.daisy.home();
        }
        if rising & CARRIAGE_STROBE != 0 {
            self.daisy.move_carriage(arg);
        }
        if rising & PAPER_STROBE != 0 {
            self.daisy.move_paper(arg, now);
        }
        if rising & DAISY_STROBE != 0 {
            // Codes below 40B print as a lower-case w (HM 5.4.1).
            match (v & 0x7f) as u8 {
                0..=0x1f => self.daisy.strike('w', now),
                0x7f => {}
                c => self.daisy.strike(c.into(), now),
            }
        }
    }

    pub fn poll(&mut self, now: u64) {
        self.daisy.poll(now);
    }

    #[cfg(test)]
    pub fn take_pages_for_test(&mut self) -> Vec<crate::host::print::Page> {
        self.daisy.take_pages_for_test()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::print::daisy::{IDLE_NS, PAGE_OFFSET};
    use crate::host::print::Page;

    fn strobe(p: &mut HyType, bit: u16, arg: u16, now: u64) {
        p.write(arg, now);
        p.write(arg | bit, now);
        p.write(arg, now);
    }

    #[test]
    fn characters_land_where_the_carriage_and_paper_were_moved() {
        let mut p = HyType::default();
        strobe(&mut p, RESTORE, 0, 0);
        strobe(&mut p, PAPER_STROBE, 48, 0); // down one inch
        strobe(&mut p, CARRIAGE_STROBE, 60, 0); // right one inch
        strobe(&mut p, DAISY_STROBE, b'A'.into(), 0);
        strobe(&mut p, CARRIAGE_STROBE, SIGN | 30, 0); // back half an inch
        strobe(&mut p, DAISY_STROBE, 0o12, 0); // a control code prints w
        p.poll(IDLE_NS);
        let pages = p.take_pages_for_test();
        assert_eq!(pages.len(), 1);
        let Page::Glyphs { glyphs } = &pages[0] else { panic!("a glyph page") };
        let at: Vec<(char, f32, f32)> = glyphs.iter().map(|g| (g.ch, g.x - PAGE_OFFSET, g.y - PAGE_OFFSET)).collect();
        assert_eq!(at, [('w', 36.0, 72.0), ('A', 72.0, 72.0)]);
    }

    #[test]
    fn moving_the_paper_past_eleven_inches_starts_a_new_page() {
        let mut p = HyType::default();
        strobe(&mut p, DAISY_STROBE, b'1'.into(), 0);
        for _ in 0..12 {
            strobe(&mut p, PAPER_STROBE, 48, 0);
        }
        strobe(&mut p, DAISY_STROBE, b'2'.into(), 0);
        p.poll(IDLE_NS);
        let pages = p.take_pages_for_test();
        assert_eq!(pages.len(), 2);
        let Page::Glyphs { glyphs } = &pages[1] else { panic!("a glyph page") };
        assert_eq!(glyphs[0].y - PAGE_OFFSET, 72.0, "one inch down the second sheet");
    }
}
