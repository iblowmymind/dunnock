//! 6085 display controller (DCM/DDC), programmed by the IOP through the mono
//! I/O window 0xE800-0xEFFF.  The controller scans the bitmap out of DRAM on
//! its own and composites a 16x16 hardware cursor; the boot ROM draws the
//! maintenance-panel code into that cursor sprite.

use crate::video::{Framebuffer, BLACK, WHITE};

pub const WINDOW_BASE: u16 = 0xe800;
pub const WINDOW_END: u16 = 0xefff;
const R_CONTROL: usize = 0xec80 - 0xe800;
const R_BORDER_LO: u16 = 0xec81;
const R_BORDER_HI: u16 = 0xec82;
const R_CURSOR_X_HI: usize = 0xec83 - 0xe800;
const R_CURSOR_X_LO: usize = 0xec84 - 0xe800;
const R_CURSOR_Y_LO: usize = 0xec85 - 0xe800;
const R_CURSOR_Y_HI: usize = 0xec86 - 0xe800;
const R_QUADWORDS: usize = 0xec88 - 0xe800;
const R_BITMAP_LO: usize = 0xec89 - 0xe800;
const R_BITMAP_HI: usize = 0xec8a - 0xe800;
const R_TYPE_SIZE: u16 = 0xeccc;
const CURSOR_BUF: usize = 0xed00 - 0xe800;
const SOFT_RESET: u16 = 0xed60;
pub const BORDER: usize = 32;

pub struct Display {
    reg: Vec<u8>,
    border_top: u8,
    border_bottom: u8,
    border_toggle: bool,
    /// ECCC: bit1 = gate-array DCM, bit0 = 15" monitor.  0 = CMOS DCM + 19".
    pub type_size: u8,
    frame: Vec<u8>,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Display {
        Display { reg: vec![0; 0x800], border_top: 0, border_bottom: 0, border_toggle: false, type_size: 0, frame: Vec::new() }
    }

    pub fn handles(port: u16) -> bool {
        (WINDOW_BASE..=WINDOW_END).contains(&port)
    }

    pub fn write(&mut self, port: u16, v: u8) {
        if port >= SOFT_RESET {
            return;
        }
        // The border pattern pair is latched in the order written, not by address
        // (the two chip generations program the registers in opposite orders).
        if port == R_BORDER_LO || port == R_BORDER_HI {
            if !self.border_toggle {
                self.border_top = v;
            } else {
                self.border_bottom = v;
            }
            self.border_toggle = !self.border_toggle;
        }
        self.reg[(port - WINDOW_BASE) as usize] = v;
    }

    pub fn read(&mut self, port: u16) -> u8 {
        match port {
            R_TYPE_SIZE => self.type_size,
            // ED60-ED6F: DCM software reset (DCM drawing 156P03346 sheet 17,
            // "ED60/ED6X Software Reset"): the boot ROM blanks the display,
            // reads it, then programs every register again.
            0xed60..=0xed6f => {
                self.soft_reset();
                0
            }
            0xec80 | 0xec84 | 0xec88 => 0,
            _ => self.reg[(port - WINDOW_BASE) as usize],
        }
    }

    /// The DDC's registers return to their power-up state: video disabled,
    /// the border-pattern latch back at its first half, cursor cleared.
    pub fn soft_reset(&mut self) {
        self.reg[R_CONTROL] = 0;
        self.border_toggle = false;
        for r in [R_CURSOR_X_HI, R_CURSOR_X_LO, R_CURSOR_Y_LO, R_CURSOR_Y_HI] {
            self.reg[r] = 0;
        }
    }

    fn quadwords(&self) -> usize {
        let q = (self.reg[R_QUADWORDS] & 0x3f) as usize;
        if q == 0 {
            13
        } else {
            q
        }
    }

    pub fn control(&self) -> u8 {
        self.reg[R_CONTROL]
    }

    pub fn video_enabled(&self) -> bool {
        self.reg[R_CONTROL] & 0x02 != 0
    }

    fn mix(&self) -> u8 {
        self.reg[R_CONTROL] >> 4
    }

    fn cursor_disabled(&self) -> bool {
        self.reg[R_CURSOR_X_LO] & 0x80 != 0
    }

    /// Visible-area dimensions for the current programming.
    pub fn geometry(&self) -> (usize, usize) {
        let q = self.quadwords();
        let pic_w = q * 64;
        let pic_h = if q >= 16 { 861 } else { 633 };
        (pic_w + 2 * BORDER, pic_h + 2 * BORDER)
    }

    fn cursor_pos(&self) -> (i32, i32) {
        let q = self.quadwords();
        let xoff = if q >= 16 { 304 } else { 208 };
        let x = self.reg[R_CURSOR_X_HI] as i32 * 16 + (self.reg[R_CURSOR_X_LO] & 0xf) as i32 - xoff + BORDER as i32;
        let line = self.reg[R_CURSOR_Y_LO] as i32 | ((self.reg[R_CURSOR_Y_HI] as i32 & 3) << 8);
        (x, line - 32 + BORDER as i32)
    }

    /// The 16x16 cursor sprite rows (MSB = leftmost).
    pub fn cursor_rows(&self) -> [u16; 16] {
        let mut r = [0u16; 16];
        for (i, row) in r.iter_mut().enumerate() {
            *row = (self.reg[CURSOR_BUF + 2 * i] as u16) << 8 | self.reg[CURSOR_BUF + 2 * i + 1] as u16;
        }
        r
    }

    /// Render a field from DRAM into the framebuffer (resizing it if the
    /// guest changed the monitor geometry).
    pub fn render(&mut self, ram: &[u8], fb: &mut Framebuffer) {
        let (w, h) = self.geometry();
        if fb.width != w || fb.height != h {
            *fb = Framebuffer::new(w, h);
        }
        if self.frame.len() != w * h {
            self.frame = vec![0; w * h];
        }
        let q = self.quadwords();
        let words_per_line = q * 4;
        let pic_h = h - 2 * BORDER;
        // Border: two lines of the first-written pattern, two of the second.
        for y in 0..h {
            let pat = if (y >> 1) & 1 == 0 { self.border_top } else { self.border_bottom };
            let picture_row = y >= BORDER && y < BORDER + pic_h;
            let row = &mut self.frame[y * w..(y + 1) * w];
            let mut put = |x: usize| row[x] = (pat >> (7 - (x & 7))) & 1;
            if picture_row {
                for x in 0..BORDER {
                    put(x);
                }
                for x in w - BORDER..w {
                    put(x);
                }
            } else {
                for x in 0..w {
                    put(x);
                }
            }
        }
        // Picture: byte-sequential, MSB = leftmost pixel; a set bit is white.
        let origin = ((((self.reg[R_BITMAP_HI] as usize) << 8) | self.reg[R_BITMAP_LO] as usize) << 5) * 2;
        let mask = ram.len() - 1;
        let line_bytes = words_per_line * 2;
        for y in 0..pic_h {
            let base = origin + y * line_bytes;
            let px0 = (y + BORDER) * w + BORDER;
            for bx in 0..line_bytes {
                let byte = ram[(base + bx) & mask];
                let p = px0 + bx * 8;
                for b in 0..8 {
                    self.frame[p + b] = (byte >> (7 - b)) & 1;
                }
            }
        }
        // Hardware cursor, combined through the mix function.
        let mut mix = self.mix();
        if std::env::var("DUNNOCK_FORCE_MIX").is_ok() {
            mix = 0xc;
        }
        let mixpix = |v: u8, c: u8| (mix >> ((v << 1) | c)) & 1;
        let (cx, cy) = self.cursor_pos();
        let rows = self.cursor_rows();
        let enabled = !self.cursor_disabled();
        if enabled {
            for (r, pattern) in rows.iter().enumerate() {
                let y = cy + r as i32;
                if y < 0 || y >= h as i32 {
                    continue;
                }
                for col in 0..16 {
                    let x = cx + col;
                    if x < 0 || x >= w as i32 {
                        continue;
                    }
                    let c = ((pattern >> (15 - col)) & 1) as u8;
                    let i = y as usize * w + x as usize;
                    self.frame[i] = mixpix(self.frame[i], c);
                }
            }
        }
        let (m0, m1) = (mixpix(0, 0), mixpix(1, 0));
        let identity = m0 == 0 && m1 == 1;
        let blank = !self.video_enabled() && self.reg[R_CONTROL] != 0 && false;
        for y in 0..h {
            let in_band = enabled && (y as i32) >= cy && (y as i32) < cy + 16;
            for x in 0..w {
                let i = y * w + x;
                let mut v = self.frame[i];
                let in_cursor = in_band && (x as i32) >= cx && (x as i32) < cx + 16;
                if !identity && !in_cursor {
                    v = if v != 0 { m1 } else { m0 };
                }
                fb.pixels[i] = if blank {
                    BLACK
                } else if v != 0 {
                    WHITE
                } else {
                    BLACK
                };
            }
        }
        fb.frames += 1;
    }
}
