//! A Xerox 4045 Laser CP on the parallel (Centronics) interface of the
//! 6085's laser printing option, as ViewPoint 2.0's Local Laser Printing
//! drives it: the printer is put into its bitmap mode and sent each page as
//! compressed 300 dpi scan lines.
//!
//! The stream (worked out from what Local Laser Printing sends, and from the
//! compressed test pages in the boot diagnostics' MoonPPO.asm):
//!
//! * Text mode: `ESC + 01` enters bitmap mode; `ESC CR P` resets the
//!   printer, which ends the job. NUL, form feeds and other text are
//!   ignored (Local Laser Printing sends nothing else).
//! * Bitmap mode: each byte is an operation `n << 3 | op`:
//!   - op 0: `n` white words; op 1: `n` black words;
//!   - op 3: the next word, repeated `n` times;
//!   - op 4: `n` words of pixels follow (2n bytes, most significant bit of
//!     the first byte leftmost, 1 = black);
//!   - op 6, n = 0: end of scan line; n = 22 (B6h): filler;
//!   - op 6, other n: a command with a two-byte argument. Local Laser
//!     Printing sends `26 FFFF` before a document's first page, `16 k` at
//!     the end of page k, `46 k` at the end of the last page instead,
//!     `26 k` after it and `36 FFFF` to leave bitmap mode;
//!   - op 7, n = 0: the line starts as a copy of the previous one.
//!
//! Words are not aligned: a word of data can start at any byte. The page's
//! first line is the top of the sheet and each line starts at its left edge.

use super::{Job, Page, Paper};

const ESC: u8 = 0x1b;

/// The 4045's resolution.
pub const DPI: f32 = 300.0;

/// A scan line's longest (twice the width of the widest paper) and a
/// page's most scan lines (twice the longest paper), in bytes and lines.
/// The printer's own would be the paper's; a stream that runs past these
/// is not a page, and without them a short stream could ask for a page
/// image of any size.
const MAX_LINE_BYTES: usize = 1024;
const MAX_PAGE_LINES: usize = 10_000;
/// The most page image one job holds, in bytes (some 250 full pages).
const MAX_JOB_BYTES: usize = 256 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Text,
    Esc,
    /// After ESC +.
    EscPlus,
    /// An ESC + command line, up to the line end.
    PlusLine,
    /// After ESC CR.
    EscCr,
    Bitmap,
    /// Pixel bytes still to come for an op 4.
    Raw(usize),
    /// An op 3 repeat count, waiting for the word's two bytes.
    Repeat(usize, Option<u8>),
    /// An op 6 command, waiting for its two argument bytes.
    Command(u8, Option<u8>),
}

pub struct Laser4045 {
    name: String,
    state: State,
    /// The scan line being built, in bytes.
    line: Vec<u8>,
    prev: Vec<u8>,
    /// The page's finished scan lines.
    lines: Vec<Vec<u8>>,
    pages: Vec<Page>,
    /// Keep finished jobs here for [`Laser4045::take_jobs`] instead of
    /// handing them to the print pipeline.
    pub keep_jobs: bool,
    jobs: Vec<Job>,
    /// Commands and operations this model does not know, seen so far.
    pub unknown: usize,
}

impl Laser4045 {
    pub fn new(name: &str) -> Laser4045 {
        Laser4045 { name: name.to_string(), state: State::Text, line: Vec::new(), prev: Vec::new(), lines: Vec::new(), pages: Vec::new(), keep_jobs: false, jobs: Vec::new(), unknown: 0 }
    }

    /// Bytes from the host, in the order they reach the printer.
    pub fn write(&mut self, data: &[u8]) {
        for &b in data {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        self.line.truncate(MAX_LINE_BYTES);
        if self.lines.len() >= MAX_PAGE_LINES {
            self.end_page();
        }
        self.state = match self.state {
            State::Text => {
                if b == ESC {
                    State::Esc
                } else {
                    State::Text
                }
            }
            State::Esc => match b {
                b'+' => State::EscPlus,
                0x0d => State::EscCr,
                ESC => State::Esc,
                _ => State::Text,
            },
            State::EscPlus => {
                if b == 0x01 {
                    State::Bitmap
                } else if b == b'\n' {
                    State::Text
                } else {
                    State::PlusLine
                }
            }
            State::PlusLine => {
                if b == b'\n' {
                    State::Text
                } else {
                    State::PlusLine
                }
            }
            State::EscCr => {
                if b == b'P' {
                    self.end_job();
                }
                State::Text
            }
            State::Bitmap => self.op(b),
            State::Raw(n) => {
                self.line.push(b);
                if n > 1 {
                    State::Raw(n - 1)
                } else {
                    State::Bitmap
                }
            }
            State::Repeat(n, None) => State::Repeat(n, Some(b)),
            State::Repeat(n, Some(hi)) => {
                for _ in 0..n {
                    self.line.extend_from_slice(&[hi, b]);
                }
                State::Bitmap
            }
            State::Command(n, None) => State::Command(n, Some(b)),
            State::Command(n, Some(hi)) => self.command(n, u16::from_be_bytes([hi, b])),
        };
    }

    fn op(&mut self, b: u8) -> State {
        let n = (b >> 3) as usize;
        match b & 7 {
            0 => self.line.resize(self.line.len() + 2 * n, 0x00),
            1 => self.line.resize(self.line.len() + 2 * n, 0xff),
            3 if n > 0 => return State::Repeat(n, None),
            4 if n > 0 => return State::Raw(2 * n),
            3 | 4 => {}
            6 if n == 0 => {
                let line = std::mem::take(&mut self.line);
                self.prev.clone_from(&line);
                self.lines.push(line);
            }
            6 if n == 22 => {}
            6 => return State::Command(n as u8, None),
            7 if n == 0 => self.line.clone_from(&self.prev),
            _ => self.unknown += 1,
        }
        State::Bitmap
    }

    fn command(&mut self, n: u8, arg: u16) -> State {
        match n {
            // Before and after a document: a new page starts with no line.
            4 => self.line.clear(),
            // The end of page `arg`, and of the last page.
            2 | 8 => self.end_page(),
            // Back to text mode, printing anything left over.
            6 => {
                self.end_page();
                return State::Text;
            }
            _ => {
                let _ = arg;
                self.unknown += 1;
            }
        }
        State::Bitmap
    }

    fn end_page(&mut self) {
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.lines.push(line);
        }
        self.prev.clear();
        let lines = std::mem::take(&mut self.lines);
        if lines.is_empty() {
            return;
        }
        let stride = lines.iter().map(|l| l.len()).max().unwrap_or(0).max(1);
        let mut bits = Vec::with_capacity(stride * lines.len());
        for l in &lines {
            bits.extend_from_slice(l);
            bits.resize(bits.len() + stride - l.len(), 0);
        }
        self.pages.push(Page::Raster { width: stride as u32 * 8, height: lines.len() as u32, dpi: DPI, bits });
        let held: usize = self.pages.iter().map(|p| if let Page::Raster { bits, .. } = p { bits.len() } else { 0 }).sum();
        if self.pages.len() >= super::MAX_JOB_PAGES || held >= MAX_JOB_BYTES {
            self.end_job();
        }
    }

    /// The paper the job's pages were laid out for, from their length: the
    /// 4045's sheet sizes are Letter, A4 and Legal.
    fn paper(&self) -> Paper {
        let h = self.pages.iter().map(|p| if let Page::Raster { height, .. } = p { *height } else { 0 }).max().unwrap_or(0) as f32 / DPI * 72.0;
        [Paper::LETTER, Paper::A4, Paper::LEGAL].into_iter().min_by(|a, b| (a.height - h).abs().partial_cmp(&(b.height - h).abs()).unwrap()).unwrap()
    }

    fn end_job(&mut self) {
        if self.pages.is_empty() {
            return;
        }
        let job = Job { title: self.name.clone(), paper: self.paper(), pages: std::mem::take(&mut self.pages) };
        if self.keep_jobs {
            self.jobs.push(job);
        } else {
            super::submit(job);
        }
    }

    /// The jobs kept so far, and the pages of the job under way as one more.
    pub fn take_jobs(&mut self) -> Vec<Job> {
        let keep = std::mem::replace(&mut self.keep_jobs, true);
        self.end_job();
        self.keep_jobs = keep;
        std::mem::take(&mut self.jobs)
    }
}

impl Drop for Laser4045 {
    fn drop(&mut self) {
        // A page the host never finished is not printed.
        self.end_job();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raster(p: &Page) -> (u32, u32, &Vec<u8>) {
        match p {
            Page::Raster { width, height, bits, .. } => (*width, *height, bits),
            _ => panic!(),
        }
    }

    /// What Local Laser Printing sends around one page of `body`.
    fn job(body: &[u8]) -> Vec<u8> {
        let mut s = b"\0\0\0\0\x0c\x1b+\x01".to_vec();
        s.extend([0xb6; 16]);
        s.extend([0x26, 0xff, 0xff]);
        s.extend(body);
        s.extend([0xb6; 5]);
        s.extend([0x46, 0x00, 0x01, 0, 0, 0, 0, 0xb6, 0xb6, 0x26, 0x00, 0x01, 0, 0, 0, 0]);
        s.extend(b"\x0c\x1b+\x01");
        s.extend([0xb6, 0x26, 0xff, 0xff, 0xb6, 0x36, 0xff, 0xff]);
        s.extend(b"\x1b\rP");
        s
    }

    #[test]
    fn decodes_each_operation() {
        let mut p = Laser4045::new("t");
        p.keep_jobs = true;
        // 1 white word, 2 black words, 0x0f0f twice, 3 raw words, end of line.
        let mut body = vec![0x08, 0x11, 0x13, 0x0f, 0x0f, 0x1c, 1, 2, 3, 4, 5, 6, 0x06];
        // A line copied from the last, a short line (one word of pixels and
        // a no-op), then an empty line.
        body.extend([0x07, 0x06, 0x0c, 0x80, 0x01, 0x00, 0x06, 0x06]);
        p.write(&job(&body));
        let jobs = p.take_jobs();
        assert_eq!(jobs.len(), 1);
        let job = &jobs[0];
        assert_eq!(job.pages.len(), 1);
        assert_eq!(job.paper, Paper::LETTER);
        let (w, h, bits) = raster(&job.pages[0]);
        assert_eq!((w, h), (16 * 8, 4));
        let first = [0, 0, 0xff, 0xff, 0xff, 0xff, 0x0f, 0x0f, 0x0f, 0x0f, 1, 2, 3, 4, 5, 6];
        assert_eq!(&bits[..16], &first);
        assert_eq!(&bits[16..32], &first);
        assert_eq!(&bits[32..48], &[0x80, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(bits[48..].iter().all(|&b| b == 0));
        assert_eq!(p.unknown, 0);
    }

    #[test]
    fn one_job_per_reset_and_paper_from_the_page_length() {
        let mut p = Laser4045::new("t");
        p.keep_jobs = true;
        // The job Local Laser Printing sends at start-up has no page.
        p.write(b"\0\0\0\0\x0c\x1b+\x01\xb6\xb6\x26\xff\xff\xb6\x36\xff\xff\x1b\rP");
        assert!(p.take_jobs().is_empty());
        // A document of two pages of 4200 white lines: Legal.
        let mut s = b"\x1b+\x01\x26\xff\xff".to_vec();
        s.extend([0x06; 4200]);
        s.extend([0x16, 0x00, 0x01]);
        s.extend([0x06; 4200]);
        s.extend([0x46, 0x00, 0x02, 0x26, 0x00, 0x02, 0x36, 0xff, 0xff]);
        s.extend(b"\x1b\rP");
        s.extend(&s.clone());
        p.write(&s);
        let jobs = p.take_jobs();
        assert_eq!(jobs.len(), 2);
        assert_eq!((jobs[0].pages.len(), jobs[0].paper), (2, Paper::LEGAL));
        assert_eq!(raster(&jobs[1].pages[1]).1, 4200);
    }

    /// A stream that never ends a line or a page could ask for a page
    /// image of any size.
    #[test]
    fn a_runaway_stream_is_cut_into_bounded_pages() {
        let mut p = Laser4045::new("t");
        p.keep_jobs = true;
        // Bitmap mode, then white runs for ever: one endless scan line.
        p.write(&[ESC, b'+', 0x01]);
        p.write(&vec![31 << 3; 100_000]);
        assert!(p.line.len() <= MAX_LINE_BYTES + 62);
        // And line after line with no end of page.
        for _ in 0..MAX_PAGE_LINES + 10 {
            p.write(&[1 << 3, 6]);
        }
        assert!(p.lines.len() < MAX_PAGE_LINES, "the page was ended for it");
        let jobs = p.take_jobs();
        let pages: Vec<&Page> = jobs.iter().flat_map(|j| &j.pages).collect();
        assert_eq!(pages.len(), 1);
        let Page::Raster { width, height, .. } = pages[0] else { panic!() };
        assert!(*width as usize <= (MAX_LINE_BYTES + 62) * 8 && *height as usize <= MAX_PAGE_LINES);
    }

    #[test]
    fn text_and_command_lines_are_skipped() {
        let mut p = Laser4045::new("t");
        p.write(b"hello\r\n\x1b+X,job\n\x1b+\x01\x0c\xaa\xbb\x06\x46\x00\x01\x36\xff\xffmore text");
        let job = p.take_jobs().pop().unwrap();
        let (w, h, bits) = raster(&job.pages[0]);
        assert_eq!((w, h, bits.as_slice()), (16, 1, [0xaa, 0xbb].as_slice()));
    }
}
