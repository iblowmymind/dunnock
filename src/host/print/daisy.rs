//! The mechanism of a daisy-wheel printer whose program drives it directly
//! (the Alto's Diablo HyType, the 860's printer): it moves the paper and the
//! carriage by relative amounts and strikes one character at a time where
//! they stand, so the printer is a plotter of characters.  A page ends when
//! the paper has moved past the sheet's end or is put out, and the job goes
//! to the host once the printer has stood idle.

use super::raster::PageRun;
use super::{Face, Glyph, Page};

/// Paper moves in 1/48 inch.
const PAPER_UNITS: i32 = 48;
const SHEET_HEIGHT: i32 = 11 * PAPER_UNITS;
/// A page that has had nothing printed for this long (machine time) goes
/// out, and the job with it.
pub const IDLE_NS: u64 = 5_000_000_000;
/// More characters than a page can hold, overstruck many times.
const MAX_PAGE_STRIKES: usize = 100_000;
/// Where position (0, 0) lands on the sheet, in points.
pub const PAGE_OFFSET: f32 = 18.0;

#[derive(Clone, Copy)]
struct Strike {
    x: i32,
    y: i32,
    ch: char,
}

pub struct Daisy {
    /// The carriage's steps to the inch.
    carriage_units: i32,
    /// The carriage's position in its steps and the paper's in 1/48 inch,
    /// from where the sheet began.
    x: i32,
    y: i32,
    strikes: Vec<Strike>,
    last_ns: u64,
    job: PageRun,
}

impl Daisy {
    pub fn new(title: &'static str, carriage_units: i32) -> Daisy {
        Daisy { carriage_units, x: 0, y: 0, strikes: Vec::new(), last_ns: 0, job: PageRun::new(title, IDLE_NS) }
    }

    /// The carriage goes to its left stop.
    pub fn home(&mut self) {
        self.x = 0;
    }

    /// To the right, or to the left if negative; no further than a
    /// carriage goes.
    pub fn move_carriage(&mut self, steps: i32) {
        self.x = (self.x + steps).clamp(0, 30 * self.carriage_units);
    }

    pub fn move_paper(&mut self, steps: i32, now: u64) {
        self.y = (self.y + steps).max(0);
        if self.y >= SHEET_HEIGHT {
            self.end_page(now);
            self.y -= SHEET_HEIGHT;
        }
    }

    /// The sheet goes out, and the next one is at its top.
    pub fn eject(&mut self, now: u64) {
        self.end_page(now);
        self.y = 0;
    }

    pub fn strike(&mut self, ch: char, now: u64) {
        if self.strikes.len() >= MAX_PAGE_STRIKES {
            self.end_page(now);
        }
        self.strikes.push(Strike { x: self.x, y: self.y, ch });
        self.last_ns = now;
    }

    fn end_page(&mut self, now: u64) {
        if self.strikes.is_empty() {
            return;
        }
        let mut strikes = std::mem::take(&mut self.strikes);
        let (face, size) = wheel(&mut strikes, self.carriage_units);
        let glyph = |s: Strike| Glyph {
            // The hammer strikes the middle of a character, whatever its width.
            x: PAGE_OFFSET + s.x as f32 * 72.0 / self.carriage_units as f32 + (Face::Fixed.width(s.ch) - face.width(s.ch)) * size / 2.0,
            y: PAGE_OFFSET + s.y as f32 * 72.0 / PAPER_UNITS as f32,
            ch: s.ch,
            face,
            size,
            bold: false,
            underline: false,
        };
        self.job.add(Page::Glyphs { glyphs: strikes.into_iter().map(glyph).collect() }, now);
    }

    /// Let a page nothing has been printed on for a while go out.
    pub fn poll(&mut self, now: u64) {
        if !self.strikes.is_empty() && now >= self.last_ns + IDLE_NS {
            self.eject(now);
        }
        self.job.poll(now, !self.strikes.is_empty());
    }

    /// Take the pages instead of handing them to the host.
    #[cfg(test)]
    pub fn take_pages_for_test(&mut self) -> Vec<Page> {
        self.job.take()
    }
}

/// The face and size of the wheel a page was printed with.  Nothing tells
/// the printer which one is in it, but the program spaces the characters
/// for it: mostly 10 or 12 to the inch, or each by its own width.  Puts the
/// strikes in reading order.
fn wheel(strikes: &mut [Strike], carriage_units: i32) -> (Face, f32) {
    strikes.sort_by_key(|s| (s.y, s.x));
    // Neighbours in a word, but not a character struck over another.
    let apart: Vec<i32> = strikes.windows(2).filter(|w| w[0].y == w[1].y).map(|w| w[1].x - w[0].x).filter(|&d| d > carriage_units / 60 && d <= carriage_units / 6).collect();
    let mostly = |steps: i32| apart.iter().filter(|&&d| d == steps).count() * 4 >= apart.len() * 3;
    if mostly(carriage_units / 10) {
        (Face::Fixed, 12.0)
    } else if mostly(carriage_units / 12) {
        (Face::Fixed, 10.0)
    } else {
        (Face::Proportional, 12.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_spacing_tells_which_print_wheel_is_in() {
        let print = |widths: &[i32]| {
            let mut d = Daisy::new("test", 120);
            for &w in widths {
                d.strike('n', 0);
                d.move_carriage(w);
            }
            d.eject(0);
            let [Page::Glyphs { glyphs }] = &d.take_pages_for_test()[..] else { panic!("a glyph page") };
            (glyphs[0].face, glyphs[0].size)
        };
        assert_eq!(print(&[12, 12, 12, 24, 12, 12, 12]), (Face::Fixed, 12.0));
        assert_eq!(print(&[10, 10, 10, 10, 13, 10, 10]), (Face::Fixed, 10.0));
        assert_eq!(print(&[10, 6, 16, 10, 8, 10, 12]), (Face::Proportional, 12.0));
        assert_eq!(print(&[12]), (Face::Fixed, 12.0), "one character does not tell");
    }
}
