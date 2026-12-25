//! The display: 102 characters a row, black on white, from a 16 KB video
//! memory of the controller's own that DMA channel 1 fills.  There were two,
//! for a full page and for a part of one, and the software runs on either.
//!
//! A row is 208 bytes: a byte for the row, the address of the next row (high
//! byte first), then an attribute and a character for each column.  The
//! software edits a page by relinking its rows, and closes the list with a
//! row that has END in its first attribute.
//!
//! Ports, as the display driver at 80D1-8230 (software 6.3) uses them:
//! 55-58 are latches, and a command written to 52, 54 or 5A takes what it
//! needs from them.  The partial-page one takes a block's address with the
//! command that starts its copy.

use super::font::{character_set, Glyph, CURSOR};
use crate::config::Config;
use crate::video::{Framebuffer, BLACK, WHITE};

pub const CELL_WIDTH: usize = 10;
pub const CELL_HEIGHT: usize = 18;
/// The scan lines of an underline.
const UNDERLINES: std::ops::Range<usize> = 15..17;
const COLUMNS: usize = 102;
const MEMORY: usize = 0x4000;

// Attributes of a character.
const BLINK: u8 = 0x01;
const END: u8 = 0x06;
const REVERSE: u8 = 0x08;
const UNDERLINE: u8 = 0x10;

/// A row's first byte: its characters are twice as tall, and it takes the
/// room of two.  The command line is one.
const DOUBLE_HEIGHT: u8 = 0x80;

/// The column the software gives for the leftmost character.
const FIRST_COLUMN: usize = 23;

/// Which display the machine has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Full,
    Partial,
}

impl Page {
    pub const ALL: [Page; 2] = [Page::Full, Page::Partial];
    const OPTION: &str = "x860.page";

    pub fn from_config(cfg: &Config) -> Page {
        cfg.option(Page::OPTION).and_then(Page::from_key).unwrap_or_default()
    }

    pub fn from_key(key: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.key().eq_ignore_ascii_case(key))
    }

    pub fn store(self, cfg: &mut Config) {
        cfg.options.insert(Page::OPTION.into(), self.key().into());
    }

    fn key(self) -> &'static str {
        match self {
            Page::Full => "full",
            Page::Partial => "partial",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Page::Full => "Full page (70 lines)",
            Page::Partial => "Partial page (25 lines)",
        }
    }

    fn rows(self) -> usize {
        match self {
            Page::Full => 70,
            Page::Partial => 25,
        }
    }

    /// The line on the screen that the software's cursor counts from 0
    /// (its driver, at 7F55, adds 54 or 40 to where a row begins, and
    /// takes the command line's for one row).
    fn first_line(self) -> usize {
        match self {
            Page::Full => 54 - CELL_HEIGHT,
            Page::Partial => 40 - CELL_HEIGHT,
        }
    }
}

/// What a write to a display port asks of the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    None,
    /// Copy the block DMA channel 1 is set up for to video memory.
    Copy,
}

pub struct Display {
    pub page: Page,
    pub memory: Vec<u8>,
    glyphs: [Glyph; 256],
    /// The latches at 55-58.
    latches: [u8; 4],
    /// Where the next copy goes.
    target: u16,
    /// The first row on the screen.
    top: u16,
    cursor: (u8, u16),
    cursor_shown: bool,
    /// The half of the blink that shows, which the software times.
    lit: bool,
    changed: bool,
    pub frame: Framebuffer,
}

impl Display {
    pub fn new(page: Page) -> Display {
        Display {
            page,
            memory: vec![0; MEMORY],
            glyphs: character_set(),
            latches: [0; 4],
            target: 0,
            top: 0,
            cursor: (0, 0),
            cursor_shown: false,
            lit: true,
            changed: true,
            frame: Framebuffer::new(COLUMNS * CELL_WIDTH, page.rows() * CELL_HEIGHT),
        }
    }

    /// Port 5E, bit 0: which display it is.
    pub fn status(&self) -> u8 {
        match self.page {
            Page::Full => 0xfe,
            Page::Partial => 0xff,
        }
    }

    pub fn write(&mut self, port: u8, v: u8) -> Request {
        let [_, column, low, high] = self.latches;
        match port {
            0x55..=0x58 => self.latches[usize::from(port - 0x55)] = v,
            0x5a => {
                let [target_high, target_low] = self.target.to_be_bytes();
                self.target = match v {
                    0x1a => u16::from_be_bytes([high & 0x7f, target_low]),
                    0x1b => u16::from_be_bytes([target_high, high]),
                    _ => return Request::None,
                };
            }
            0x52 => {
                if self.page == Page::Partial {
                    self.target = u16::from_be_bytes([v, high]);
                }
                return Request::Copy;
            }
            0x54 => {
                match v {
                    0x0b => self.top = u16::from_be_bytes([high, low]),
                    0x1b => self.cursor = (column, u16::from_be_bytes([high, low])),
                    0x23 => self.cursor_shown = high & 0x10 == 0,
                    // 03, 2B and 5B are written as a page is set up; what
                    // they do is not known, and nothing seen depends on it.
                    _ => return Request::None,
                }
                self.changed = true;
            }
            _ => {}
        }
        Request::None
    }

    /// Port 23, bit 7: which half of the blink it is.
    pub fn set_blink(&mut self, v: u8) {
        self.lit = v & 0x80 != 0;
        self.changed = true;
    }

    /// A block arriving over DMA.
    pub fn copy(&mut self, bytes: impl Iterator<Item = u8>) {
        for (i, byte) in bytes.enumerate() {
            self.memory[(usize::from(self.target) + i) % MEMORY] = byte;
        }
        self.changed = true;
    }

    fn at(&self, address: usize) -> u8 {
        self.memory[address % MEMORY]
    }

    /// The rows on the screen, as addresses in video memory.  The list can
    /// loop: the screen has only so many rows.
    fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        let next = |row: &usize| Some(usize::from(u16::from_be_bytes([self.at(row + 1), self.at(row + 2)])));
        std::iter::successors(Some(usize::from(self.top)), next).take(self.page.rows()).take_while(|row| self.at(row + 3) & END != END)
    }

    /// The text on the screen, a line for each row.
    pub fn text(&self) -> String {
        let character = |code: u8| match code {
            0x0f | 0x8e => '-',
            0x20..=0x7e => char::from(code),
            _ => ' ',
        };
        let line = |row: usize| (0..COLUMNS).map(|c| character(self.at(row + 4 + 2 * c))).collect::<String>();
        self.rows().map(|row| line(row).trim_end().to_string() + "\n").collect()
    }

    /// Draw the page, if it has changed.
    pub fn draw(&mut self) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        self.frame.pixels.fill(WHITE);
        let rows: Vec<usize> = self.rows().collect();
        let mut top = 0;
        for row in rows {
            let lines = if self.at(row) & DOUBLE_HEIGHT != 0 { 2 } else { 1 };
            for x in 0..COLUMNS {
                let (attributes, code) = (self.at(row + 3 + 2 * x), self.at(row + 4 + 2 * x));
                if attributes & (REVERSE | UNDERLINE) == 0 && code == 0 {
                    continue;
                }
                let mut glyph = self.glyphs[usize::from(code)];
                if attributes & BLINK != 0 && !self.lit {
                    glyph = self.glyphs[0];
                }
                if attributes & UNDERLINE != 0 {
                    glyph[UNDERLINES].fill(u16::MAX);
                }
                let invert = if attributes & REVERSE != 0 { u16::MAX } else { 0 };
                self.draw_cell(x, top, lines, &glyph.map(|dots| dots ^ invert), true);
            }
            top += lines * CELL_HEIGHT;
        }
        let (column, line) = self.cursor;
        if self.cursor_shown {
            if let (Some(x), Some(y)) = (usize::from(column).checked_sub(FIRST_COLUMN), usize::from(line).checked_sub(self.page.first_line())) {
                self.draw_cell(x, y, 1, &CURSOR, false);
            }
        }
        self.frame.frames += 1;
    }

    /// Dots at column `x`, from scan line `top` on, each `lines` lines tall:
    /// a whole cell, or (`!opaque`) only its black dots.  What is off the
    /// screen is left out.
    fn draw_cell(&mut self, x: usize, top: usize, lines: usize, glyph: &Glyph, opaque: bool) {
        if x >= COLUMNS {
            return;
        }
        let width = self.frame.width;
        let dots = glyph.iter().flat_map(|dots| std::iter::repeat_n(dots, lines));
        for (dots, line) in dots.zip(self.frame.pixels.chunks_exact_mut(width).skip(top)) {
            for (i, pixel) in line[x * CELL_WIDTH..(x + 1) * CELL_WIDTH].iter_mut().enumerate() {
                if dots >> (CELL_WIDTH - 1 - i) & 1 != 0 {
                    *pixel = BLACK;
                } else if opaque {
                    *pixel = WHITE;
                }
            }
        }
    }

    /// Show `lines` in the middle of the page: what the machine says itself,
    /// before any software runs.
    pub fn say(&mut self, lines: &[String]) {
        let rows = self.page.rows();
        let first = (rows - lines.len().min(rows)) / 2;
        let row = |i: usize| i * 208;
        self.memory.fill(0);
        for i in 0..rows {
            let next = row(i + 1) as u16;
            [self.memory[row(i) + 1], self.memory[row(i) + 2]] = next.to_be_bytes();
        }
        self.memory[row(rows) + 3] = END;
        for (i, text) in lines.iter().enumerate().take(rows) {
            let text: Vec<u8> = text.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).take(COLUMNS).collect();
            let column = (COLUMNS - text.len()) / 2;
            for (j, code) in text.into_iter().enumerate() {
                self.memory[row(first + i) + 4 + 2 * (column + j)] = code;
            }
        }
        (self.top, self.cursor_shown, self.changed) = (0, false, true);
    }
}
