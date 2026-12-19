//! The Diablo HyType daisy-wheel printer on the Alto's UTILOUT (177016B)
//! and UTILIN (177030B) bits 0-5 (Alto HM 5.4.1).  The program drives the
//! mechanism directly: it moves the paper and the carriage by relative
//! amounts and strikes one character at a time where they stand, so the
//! printer is a plotter of characters.  Characters land on the page as
//! glyphs; a page ends when the paper has moved past 11 inches, and the
//! job goes to the host once the printer has stood idle.
//!
//! Every operation completes at once, so the ready bits always read
//! ready and the check bit never reports a fault.

use crate::host::print::raster::PageRun;
use crate::host::print::{Glyph, Page};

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

/// Paper moves in 1/48 inch, the carriage in 1/60 inch.
const PAPER_UNITS: i32 = 48;
const CARRIAGE_UNITS: i32 = 60;
const SHEET_HEIGHT: i32 = 11 * PAPER_UNITS;
/// A page that has had nothing printed for this long (machine time)
/// goes out, and the job with it.
const IDLE_NS: u64 = 5_000_000_000;
/// More characters than a page can hold, overstruck many times.
const MAX_PAGE_GLYPHS: usize = 100_000;
/// Where position (0, 0) lands on the sheet, in points.
const PAGE_OFFSET: f32 = 18.0;
/// A 10-pitch face (Courier at 12 points is 10 characters per inch).
const GLYPH_SIZE: f32 = 12.0;

pub struct HyType {
    utilout: u16,
    /// Carriage position in 1/60 inch and paper position in 1/48 inch
    /// from where the sheet began.
    x: i32,
    y: i32,
    glyphs: Vec<Glyph>,
    last_ns: u64,
    job: PageRun,
}

impl Default for HyType {
    fn default() -> HyType {
        HyType { utilout: 0, x: 0, y: 0, glyphs: Vec::new(), last_ns: 0, job: PageRun::new("Alto Diablo printer", IDLE_NS) }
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
            self.x = 0;
        }
        if rising & CARRIAGE_STROBE != 0 {
            self.x = (self.x + arg).max(0);
        }
        if rising & PAPER_STROBE != 0 {
            self.y = (self.y + arg).max(0);
            if self.y >= SHEET_HEIGHT {
                self.end_page(now);
                self.y -= SHEET_HEIGHT;
            }
        }
        if rising & DAISY_STROBE != 0 {
            self.strike((v & 0x7f) as u8, now);
        }
    }

    fn strike(&mut self, code: u8, now: u64) {
        // Codes below 40B print as a lower-case w (HM 5.4.1).
        let ch = match code {
            0..=0x1f => 'w',
            0x7f => return,
            c => c as char,
        };
        if self.glyphs.len() >= MAX_PAGE_GLYPHS {
            self.end_page(now);
        }
        self.glyphs.push(Glyph {
            x: PAGE_OFFSET + self.x as f32 * 72.0 / CARRIAGE_UNITS as f32,
            y: PAGE_OFFSET + self.y as f32 * 72.0 / PAPER_UNITS as f32,
            ch,
            size: GLYPH_SIZE,
            bold: false,
            underline: false,
        });
        self.last_ns = now;
    }

    fn end_page(&mut self, now: u64) {
        if !self.glyphs.is_empty() {
            self.job.add(Page::Glyphs { glyphs: std::mem::take(&mut self.glyphs) }, now);
        }
    }

    /// Let a page nothing has been printed on for a while go out.
    pub fn poll(&mut self, now: u64) {
        if !self.glyphs.is_empty() && now >= self.last_ns + IDLE_NS {
            self.end_page(now);
            self.y = 0;
        }
        self.job.poll(now, !self.glyphs.is_empty());
    }

    #[cfg(test)]
    pub fn take_pages_for_test(&mut self) -> Vec<Page> {
        self.job.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(at, [('A', 72.0, 72.0), ('w', 36.0, 72.0)]);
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
