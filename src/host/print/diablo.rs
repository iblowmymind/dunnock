//! A Xerox 4045 Laser CP in its Diablo 630 emulation (the 630 ECS/API
//! command set, 4045 Laser CP Reference Manual 600P87279, Table A-3) on a
//! serial port: ViewPoint's Local Character Printing 630 drives it.
//!
//! Characters are placed by position (horizontal motion index in 1/120 inch,
//! vertical motion index in 1/48 inch, as on the 630) so overstrikes,
//! backspacing, half-line feeds and absolute tabs land where the host puts
//! them; underline, bold and shadow modes are kept per character. Pages go
//! to the print pipeline at the end of a page, at a job boundary, or when
//! the guest has been quiet for a while.
//!
//! Understood: CR, LF, FF, BS, HT, SP; ESC 1/2/8 (tab stops), ESC 9/0
//! (margins), ESC 5/6 (print direction), ESC HT n / ESC VT n (absolute
//! tabs), ESC US n / ESC RS n (HMI, VMI), ESC FF n (lines per page), ESC LF,
//! ESC D, ESC U (reverse line and half-line feeds), ESC E/R (underline),
//! ESC O/W/& (bold, shadow), ESC X (modes off), ESC Y/Z (print space, DEL),
//! ESC CR P and ESC SUB I (reset), ESC SUB 1/4/5 (status, answered), the
//! 4045's ESC + command lines (job boundaries), ESC F n (font change, kept
//! in Courier), ESC w e/d (merge) and the =UDK= surrogate escape; ETX and
//! ENQ are acknowledged (the 630's ETX/ACK and ENQ/ACK handshakes).

use super::{Face, Glyph, Job, Page, Paper};
use std::collections::{BTreeSet, VecDeque};

const ESC: u8 = 0x1b;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Esc {
    None,
    /// After ESC.
    Lead,
    /// ESC x waiting for one argument byte.
    Arg(u8),
    /// ESC + ... up to the line end.
    PlusLine,
    /// ESC w waiting for e/d.
    Merge,
}

/// Where print position (0, 0) lands on the sheet, in points: a quarter
/// inch in from the top and left edges, outside the laser's unprintable border.
const PAGE_OFFSET: f32 = 18.0;

/// More characters than any page has room for (overstruck many times
/// over): a page a guest never ends is ended here.
const MAX_PAGE_GLYPHS: usize = 100_000;

pub struct DiabloPrinter {
    name: String,
    pub paper: Paper,
    /// Ends the job when the guest goes quiet.
    pub quiet: super::Quiet,
    hmi: i32,
    vmi: i32,
    /// Position in 1/120 inch from the left edge and 1/48 inch from the top.
    x: i32,
    y: i32,
    left: i32,
    right: Option<i32>,
    lines_per_page: i32,
    tabs: BTreeSet<i32>,
    backward: bool,
    underline: bool,
    bold: bool,
    esc: Esc,
    esc_char: u8,
    udk: Vec<u8>,
    glyphs: Vec<Glyph>,
    pages: Vec<Page>,
    replies: VecDeque<u8>,
}

impl DiabloPrinter {
    pub fn new(name: &str, paper: Paper) -> DiabloPrinter {
        let mut p = DiabloPrinter {
            name: name.to_string(),
            paper,
            quiet: super::Quiet::default(),
            hmi: 12,
            vmi: 8,
            x: 0,
            y: 0,
            left: 0,
            right: None,
            lines_per_page: 66,
            tabs: BTreeSet::new(),
            backward: false,
            underline: false,
            bold: false,
            esc: Esc::None,
            esc_char: ESC,
            udk: Vec::new(),
            glyphs: Vec::new(),
            pages: Vec::new(),
            replies: VecDeque::new(),
        };
        p.reset_format();
        p
    }

    /// Format state after power-on or a reset command.
    fn reset_format(&mut self) {
        self.hmi = 12;
        self.vmi = 8;
        self.left = 0;
        self.right = None;
        self.lines_per_page = ((self.paper.height / 72.0) * 6.0).round() as i32;
        self.tabs.clear();
        self.backward = false;
        self.underline = false;
        self.bold = false;
        self.x = 0;
    }

    fn page_height(&self) -> i32 {
        // 1/48 inch.
        (self.paper.height / 72.0 * 48.0) as i32
    }

    fn end_page(&mut self) {
        let glyphs = std::mem::take(&mut self.glyphs);
        self.pages.push(Page::Glyphs { glyphs });
        self.y = 0;
        self.x = self.left;
    }

    fn line_feed(&mut self, dy: i32) {
        self.y += dy;
        if self.y < 0 {
            self.y = 0;
        }
        let limit = (self.lines_per_page * self.vmi).min(self.page_height());
        if self.y >= limit {
            self.end_page();
        }
    }

    fn advance(&mut self) {
        self.x += if self.backward { -self.hmi } else { self.hmi };
        if self.x < 0 {
            self.x = 0;
        }
    }

    fn print(&mut self, c: char) {
        if c != ' ' {
            let size = self.hmi.max(1) as f32;
            self.glyphs.push(Glyph {
                x: PAGE_OFFSET + self.x as f32 * 0.6,
                // Baseline: the line's top plus most of a line of 12-point type.
                y: PAGE_OFFSET + self.y as f32 * 1.5 + size * 0.8,
                ch: c,
                face: Face::Fixed,
                size,
                bold: self.bold,
                underline: self.underline,
            });
        } else if self.underline {
            let size = self.hmi.max(1) as f32;
            self.glyphs.push(Glyph { x: PAGE_OFFSET + self.x as f32 * 0.6, y: PAGE_OFFSET + self.y as f32 * 1.5 + size * 0.8, ch: ' ', face: Face::Fixed, size, bold: false, underline: true });
        }
        self.advance();
        if let Some(r) = self.right {
            if self.x > r + self.hmi {
                // The 630 waits at the right margin; the 4045 wraps.
                self.x = self.left;
                self.line_feed(self.vmi);
            }
        }
    }

    fn tab(&mut self) {
        match self.tabs.range(self.x + 1..).next() {
            Some(&t) => self.x = t,
            None => self.x = ((self.x / (8 * self.hmi.max(1))) + 1) * 8 * self.hmi.max(1),
        }
    }

    /// The single-byte ESC commands; returns the argument-taking command
    /// byte if one follows.
    fn escape(&mut self, b: u8) -> Esc {
        match b {
            b'1' => {
                self.tabs.insert(self.x);
            }
            b'2' => self.tabs.clear(),
            b'8' => {
                self.tabs.remove(&self.x);
            }
            b'9' => self.left = self.x,
            b'0' => self.right = Some(self.x),
            b'5' => self.backward = false,
            b'6' => self.backward = true,
            0x0a => self.line_feed(-self.vmi),
            b'D' => self.line_feed(-self.vmi / 2),
            b'U' => self.line_feed(self.vmi / 2),
            b'E' => self.underline = true,
            b'R' => self.underline = false,
            b'O' | b'W' => self.bold = true,
            b'&' => self.bold = false,
            b'X' => {
                self.underline = false;
                self.bold = false;
            }
            b'Y' | b'Z' => self.print(' '),
            b'+' => return Esc::PlusLine,
            b'w' => return Esc::Merge,
            0x09 | 0x0b | 0x1f | 0x1e | 0x0c | 0x0d | 0x1a | b'F' => return Esc::Arg(b),
            _ => {}
        }
        Esc::None
    }

    fn escape_arg(&mut self, cmd: u8, n: u8) {
        let n = n as i32;
        match cmd {
            0x09 => self.x = self.left + (n - 1).max(0) * self.hmi,
            0x0b => self.y = (n - 1).max(0) * self.vmi,
            0x1f => self.hmi = (n - 1).max(1),
            0x1e => self.vmi = (n - 1).max(1),
            0x0c => self.lines_per_page = n.max(1),
            0x0d if n == b'P' as i32 => self.reset_format(),
            0x1a => match n as u8 {
                b'I' => {
                    self.glyphs.clear();
                    self.reset_format();
                }
                // Printer status: 10 pitch, input buffer empty, 8-bit.
                b'1' => self.replies.push_back(0x22),
                // Pitch and language: 10 pitch, American English.
                b'4' => self.replies.push_back(0x06 | 0x78),
                b'5' => self.replies.extend(b"\r\r4045 1.0  \n"),
                _ => {}
            },
            _ => {}
        }
    }

    /// Bytes from the host.
    pub fn write(&mut self, data: &[u8]) {
        for &b in data {
            self.byte(b);
        }
        if !data.is_empty() {
            self.quiet.touch();
        }
        if self.glyphs.len() >= MAX_PAGE_GLYPHS {
            self.end_page();
        }
        if self.pages.len() >= super::MAX_JOB_PAGES {
            if let Some(job) = self.take_job() {
                super::submit(job);
            }
        }
    }

    fn byte(&mut self, b: u8) {
        // The =UDK=C surrogate escape: C becomes the escape character.
        if self.esc == Esc::None {
            if self.udk.len() == 5 {
                self.esc_char = b;
                self.udk.clear();
                return;
            }
            if b == b"=UDK="[self.udk.len()] {
                self.udk.push(b);
                return;
            }
            // Not a surrogate escape after all: the held bytes are data.
            for p in std::mem::take(&mut self.udk) {
                self.plain(p);
            }
        }
        self.plain(b);
    }

    fn plain(&mut self, b: u8) {
        match self.esc {
            Esc::Lead => {
                self.esc = self.escape(b);
                return;
            }
            Esc::Arg(cmd) => {
                self.esc = Esc::None;
                self.escape_arg(cmd, b);
                return;
            }
            Esc::PlusLine => {
                if b == b'\n' {
                    self.esc = Esc::None;
                    // A 4045 job boundary.
                    if !self.glyphs.is_empty() {
                        self.end_page();
                    }
                    self.reset_format();
                }
                return;
            }
            Esc::Merge => {
                self.esc = Esc::None;
                return;
            }
            Esc::None => {}
        }
        if b == self.esc_char || b == ESC {
            self.esc = Esc::Lead;
            return;
        }
        match b {
            b'\r' => self.x = self.left,
            b'\n' => self.line_feed(self.vmi),
            0x0b => self.line_feed(self.vmi),
            0x0c => {
                self.end_page();
            }
            0x08 => self.x = (self.x - self.hmi).max(0),
            b'\t' => self.tab(),
            b' ' => self.print(' '),
            // ETX/ACK and ENQ/ACK handshakes.
            0x03 | 0x05 => self.replies.push_back(0x06),
            0x21..=0x7e => self.print(b as char),
            0xa0..=0xff => self.print(char::from(b)),
            _ => {}
        }
    }

    /// Bytes the printer sends back (handshake acknowledgements, status).
    pub fn take_replies(&mut self, max: usize) -> Vec<u8> {
        let n = max.min(self.replies.len());
        self.replies.drain(..n).collect()
    }

    /// The job so far, if anything was printed (the printer is reset).
    pub fn take_job(&mut self) -> Option<Job> {
        if !self.glyphs.is_empty() {
            self.end_page();
        }
        self.glyphs.clear();
        self.y = 0;
        self.x = self.left;
        self.quiet.clear();
        let pages: Vec<Page> = std::mem::take(&mut self.pages).into_iter().filter(|p| !matches!(p, Page::Glyphs { glyphs } if glyphs.is_empty())).collect();
        if pages.is_empty() {
            return None;
        }
        Some(Job { title: self.name.clone(), paper: self.paper, pages })
    }

    /// Hand the job to the print pipeline once the guest has gone quiet at
    /// machine time `now`.
    pub fn poll(&mut self, now: u64) {
        if self.quiet.poll(now) {
            if let Some(job) = self.take_job() {
                super::submit(job);
            }
        }
    }
}

impl Drop for DiabloPrinter {
    fn drop(&mut self) {
        if let Some(job) = self.take_job() {
            super::submit(job);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(p: &Page) -> &Vec<Glyph> {
        match p {
            Page::Glyphs { glyphs } => glyphs,
            _ => panic!(),
        }
    }

    #[test]
    fn places_characters_and_modes() {
        let mut p = DiabloPrinter::new("t", Paper::LETTER);
        // HMI 1/10 in (n - 1 = 12), "AB", CR, underline "C", half-line down, bold "D".
        p.write(b"\x1b\x1f\x0dAB\r\x1bEC\x1bR\x1bU\x1bOD\x1b&\x0cnext");
        let job = p.take_job().unwrap();
        assert_eq!(job.pages.len(), 2);
        let g = glyphs(&job.pages[0]);
        assert_eq!(g.len(), 4);
        assert_eq!((g[0].ch, g[0].x), ('A', PAGE_OFFSET));
        assert!(g[1].ch == 'B' && (g[1].x - PAGE_OFFSET - 7.2).abs() < 1e-3);
        assert!(g[2].ch == 'C' && g[2].underline && g[2].x == PAGE_OFFSET);
        assert!(g[3].ch == 'D' && g[3].bold && g[3].y > g[2].y);
        assert_eq!(glyphs(&job.pages[1]).len(), 4);
    }

    #[test]
    fn acknowledges_and_reports_status() {
        let mut p = DiabloPrinter::new("t", Paper::LETTER);
        p.write(b"\x03\x1b\x1a1");
        assert_eq!(p.take_replies(8), vec![0x06, 0x22]);
        // A 4045 job command line and the surrogate escape.
        p.write(b"\x1b+X,job\n=UDK=~~EA");
        let job = p.take_job().unwrap();
        let g = glyphs(&job.pages[0]);
        assert!(g[0].ch == 'A' && g[0].underline);
    }
}
