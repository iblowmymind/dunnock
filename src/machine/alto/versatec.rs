//! A Versatec printer/plotter on the Alto's UTILOUT (177016B) and UTILIN
//! (177030B) bits 1-3 (Alto HM 5.4.2).  The program waves every signal
//! itself: it puts a byte on UTILOUT bits 8-15 (inverted) and drops PICLK*
//! to clock it in.  With PRINT* low the bytes are characters; with it high
//! they are plot data, eight dots to a byte, most significant bit leftmost.
//! The control lines act when raised: RLTER ends the line, RFFED the page,
//! CLEAR and RESET drop the line being built.
//!
//! The plotter here is 2112 dots wide at 200 dots per inch (a 10.56 inch
//! V-80 line); a plot line also ends when it is full.  Printed lines end on
//! RLTER or a line feed, and a sheet holds 11 inches.  Pages go to the host
//! once the plotter has stood idle.  It is always on line, has paper and
//! is ready.

use crate::host::print::raster::PageRun;
use crate::host::print::Page;

/// UTILOUT bits (bit 0 = MSB).
const RFFED: u16 = 0x8000;
const CLEAR: u16 = 0x4000;
const RLTER: u16 = 0x2000;
const PICLK_N: u16 = 0x1000;
const PRINT_N: u16 = 0x0800;
const RESET: u16 = 0x0200;
/// Data bits 8-15, inverted.
const DATA_N: u16 = 0x00ff;

/// UTILIN bits 0-5: ONLINE* (1), NOPAP (2) and READY* (3) low, the unused
/// bits 0, 4 and 5 high.
pub const STATUS_READY: u16 = 0x8c00;

const DPI: u32 = 200;
/// Bytes in a plot line.
const LINE_BYTES: usize = 264;
const SHEET_LINES: usize = 11 * DPI as usize;
/// Printed lines on a sheet, and characters on a line.
const PRINT_LPI: f32 = 6.0;
const PRINT_CPI: f32 = 12.0;
const SHEET_TEXT_LINES: usize = 66;
const MAX_LINE_CHARS: usize = 512;
const IDLE_NS: u64 = 5_000_000_000;

/// What the page being built holds.
enum Sheet {
    Empty,
    Plot(Vec<Vec<u8>>),
    Print(Vec<String>),
}

pub struct Versatec {
    utilout: u16,
    line: Vec<u8>,
    sheet: Sheet,
    last_ns: u64,
    job: PageRun,
}

impl Default for Versatec {
    fn default() -> Versatec {
        Versatec { utilout: PICLK_N, line: Vec::new(), sheet: Sheet::Empty, last_ns: 0, job: PageRun::new("Alto Versatec", IDLE_NS) }
    }
}

impl Versatec {
    /// The program stored `v` in UTILOUT at `now`.
    pub fn write(&mut self, v: u16, now: u64) {
        let rising = v & !self.utilout;
        let clocked = self.utilout & PICLK_N != 0 && v & PICLK_N == 0;
        self.utilout = v;
        let plot = v & PRINT_N != 0;
        if rising & (CLEAR | RESET) != 0 {
            self.line.clear();
        }
        if clocked {
            let byte = !(v & DATA_N) as u8;
            if plot {
                self.line.push(byte);
                if self.line.len() >= LINE_BYTES {
                    self.end_line(true, now);
                }
            } else if byte == b'\n' {
                self.end_line(false, now);
            } else if byte != b'\r' && self.line.len() < MAX_LINE_CHARS {
                self.line.push(byte);
            }
            self.last_ns = now;
        }
        if rising & RLTER != 0 {
            self.end_line(plot, now);
        }
        if rising & RFFED != 0 {
            self.end_page(now);
        }
    }

    fn end_line(&mut self, plot: bool, now: u64) {
        let line = std::mem::take(&mut self.line);
        match (&mut self.sheet, plot) {
            (Sheet::Plot(lines), true) => lines.push(line),
            (Sheet::Print(lines), false) => lines.push(Self::text(&line)),
            (_, true) => {
                self.end_page(now);
                self.sheet = Sheet::Plot(vec![line]);
            }
            (_, false) => {
                self.end_page(now);
                self.sheet = Sheet::Print(vec![Self::text(&line)]);
            }
        }
        let full = match &self.sheet {
            Sheet::Empty => false,
            Sheet::Plot(lines) => lines.len() >= SHEET_LINES,
            Sheet::Print(lines) => lines.len() >= SHEET_TEXT_LINES,
        };
        if full {
            self.end_page(now);
        }
        self.last_ns = now;
    }

    fn text(line: &[u8]) -> String {
        line.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { ' ' }).collect()
    }

    fn end_page(&mut self, now: u64) {
        match std::mem::replace(&mut self.sheet, Sheet::Empty) {
            Sheet::Empty => {}
            Sheet::Plot(lines) => {
                let mut bits = vec![0u8; lines.len() * LINE_BYTES];
                for (row, l) in bits.chunks_mut(LINE_BYTES).zip(&lines) {
                    row[..l.len()].copy_from_slice(l);
                }
                let page = Page::Raster { width: (LINE_BYTES * 8) as u32, height: lines.len() as u32, dpi: DPI as f32, bits };
                self.job.add(page, now);
            }
            Sheet::Print(lines) => self.job.add(Page::Text { lines, cpi: PRINT_CPI, lpi: PRINT_LPI }, now),
        }
    }

    /// Let what has been plotted go out once nothing more comes.
    pub fn poll(&mut self, now: u64) {
        let building = !matches!(self.sheet, Sheet::Empty) || !self.line.is_empty();
        if building && now >= self.last_ns + IDLE_NS {
            if !self.line.is_empty() {
                self.end_line(self.utilout & PRINT_N != 0, now);
            }
            self.end_page(now);
        }
        self.job.poll(now, !matches!(self.sheet, Sheet::Empty));
    }

    #[cfg(test)]
    pub fn take_pages_for_test(&mut self) -> Vec<Page> {
        self.job.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One byte as the HM's coding has it: data inverted, then a PICLK*
    /// pulse.
    fn send(v: &mut Versatec, mode: u16, byte: u8) {
        let data = !u16::from(byte) & DATA_N;
        v.write(mode | PICLK_N | data, 0);
        v.write(mode | data, 0);
        v.write(mode | PICLK_N | data, 0);
    }

    fn toggle(v: &mut Versatec, mode: u16, bit: u16) {
        v.write(mode | PICLK_N | bit, 0);
        v.write(mode | PICLK_N, 0);
    }

    #[test]
    fn plot_bytes_become_raster_lines_and_a_form_feed_ends_the_page() {
        let mut v = Versatec::default();
        send(&mut v, PRINT_N, 0x80);
        send(&mut v, PRINT_N, 0x01);
        toggle(&mut v, PRINT_N, RLTER);
        for _ in 0..LINE_BYTES {
            send(&mut v, PRINT_N, 0xff); // a full line ends by itself
        }
        toggle(&mut v, PRINT_N, RFFED);
        let pages = v.take_pages_for_test();
        let [Page::Raster { width, height, bits, .. }] = &pages[..] else { panic!("one raster page") };
        assert_eq!((*width, *height), (2112, 2));
        assert_eq!(&bits[..2], &[0x80, 0x01]);
        assert!(bits[LINE_BYTES..].iter().all(|&b| b == 0xff));
    }

    #[test]
    fn printed_characters_become_text_lines() {
        let mut v = Versatec::default();
        for &b in b"HELLO\r\nAGAIN" {
            send(&mut v, 0, b);
        }
        toggle(&mut v, 0, RLTER);
        v.poll(IDLE_NS);
        let pages = v.take_pages_for_test();
        let [Page::Text { lines, .. }] = &pages[..] else { panic!("one text page") };
        assert_eq!(lines, &["HELLO", "AGAIN"]);
    }
}
