//! 6085 display controller (DCM/DDC), programmed by the IOP through the mono
//! I/O window 0xE800-0xEFFF.  The controller scans the bitmap out of DRAM on
//! its own and composites a 16x16 hardware cursor; the boot ROM draws the
//! maintenance-panel code into that cursor sprite.

use crate::video::{Framebuffer, BLACK, MONO, WHITE};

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
/// The gate-array display chip, the 6085's first and the one all its
/// software drives. Software from before the CMOS chip (ViewPoint 1.0)
/// does not read `R_TYPE_SIZE` and programs the cursor for this one.
const GATE_ARRAY: u8 = 0b10;
const CURSOR_BUF: usize = 0xed00 - 0xe800;
const SOFT_RESET: u16 = 0xed60;
pub const BORDER: usize = 32;

pub struct Display {
    reg: Vec<u8>,
    border_top: u8,
    border_bottom: u8,
    border_toggle: bool,
    /// ECCC: bit1 = gate-array DCM (clear = CMOS), bit0 = 15" monitor (clear = 19").
    pub type_size: u8,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Display {
        Display { reg: vec![0; 0x800], border_top: 0, border_bottom: 0, border_toggle: false, type_size: GATE_ARRAY }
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
        // DsplHdlr.asm DaybreakCursorPosition: the low 6 bits, then the 4
        // above them. (The CMOS chip takes 8 and 2.)
        let line = (self.reg[R_CURSOR_Y_LO] as i32 & 0x3f) | (self.reg[R_CURSOR_Y_HI] as i32 & 0xf) << 6;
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
        let mix = if std::env::var("DUNNOCK_FORCE_MIX").is_ok() { 0xc } else { self.mix() };
        self.render_mixed(ram, fb, mix);
    }

    fn render_mixed(&self, ram: &[u8], fb: &mut Framebuffer, mix: u8) {
        let origin = (((self.reg[R_BITMAP_HI] as usize) << 8) | self.reg[R_BITMAP_LO] as usize) << 6;
        let mask = ram.len() - 1;
        let line_bytes = self.quadwords() * 8;
        let (w, h) = (fb.width, fb.height);
        let (cx, cy) = self.cursor_pos();
        let cursor = self.cursor_rows();
        let enabled = !self.cursor_disabled();
        // For cursor=0, bits 0 and 2 of the truth table select one of
        // four mappings: black, inverted, normal or white.
        let xor = if mix & 1 != 0 { 0xff } else { 0 };
        let pass = if (mix ^ (mix >> 2)) & 1 != 0 { 0xff } else { 0 };
        for (y, row) in fb.pixels.chunks_exact_mut(w).enumerate() {
            let border = if (y >> 1) & 1 == 0 { self.border_top } else { self.border_bottom };
            let picture = (BORDER..h - BORDER).contains(&y);
            let base = origin + y.saturating_sub(BORDER) * line_bytes;
            let byte_at = |x: usize| {
                if picture && (BORDER..w - BORDER).contains(&x) {
                    ram[(base + (x - BORDER) / 8) & mask]
                } else {
                    border
                }
            };
            for (i, pixels) in row.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                let byte = (byte_at(i * 8) & pass) ^ xor;
                pixels.copy_from_slice(&MONO[byte as usize]);
            }
            // Read the original bit again under the cursor. A constant
            // background mix can still depend on video when cursor=1.
            let r = y as i32 - cy;
            if enabled && (0..16).contains(&r) {
                let pattern = cursor[r as usize];
                for col in 0..16 {
                    let x = (cx + col) as usize;
                    if x < w && pattern & (0x8000 >> col) != 0 {
                        let v = (byte_at(x) >> (7 - (x & 7))) & 1;
                        row[x] = if mix & (2 << (2 * v)) != 0 { WHITE } else { BLACK };
                    }
                }
            }
        }
        fb.frames += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewpoint_1_0_puts_the_cursor_on_the_line_it_asks_for() {
        // Its display handler (DsplHdlr.asm, 1985) writes a line as 6 bits
        // and 4 bits, whatever the chip says it is.
        let mut display = Display::new();
        assert_eq!(display.read(R_TYPE_SIZE) & GATE_ARRAY, GATE_ARRAY);
        for line in [32, 63, 64, 324, 492, 860] {
            display.write(0xec85, (line & 0x3f) as u8);
            display.write(0xec86, (line >> 6) as u8);
            assert_eq!(display.cursor_pos().1, line - 32 + BORDER as i32);
        }
    }

    #[test]
    fn all_cursor_mixes_across_the_border_and_wrapped_bitmap() {
        let mut display = Display::new();
        display.reg[R_QUADWORDS] = 1;
        display.reg[R_CURSOR_X_HI] = 12;
        display.reg[R_CURSOR_X_LO] = 12; // x = 28
        display.reg[R_CURSOR_Y_LO] = 32;
        display.reg[CURSOR_BUF] = 0xcc;
        display.reg[CURSOR_BUF + 1] = 0xcc;
        display.border_top = 0x55;
        let (w, h) = display.geometry();
        let mut fb = Framebuffer::new(w, h);
        for mix in 0..16 {
            display.render_mixed(&[0xaa], &mut fb, mix);
            for x in 24..48 {
                let v = if x < BORDER { x & 1 } else { 1 - (x & 1) };
                let c = usize::from((28..44).contains(&x) && x % 4 < 2);
                let expected = if mix & (1 << (2 * v + c)) != 0 { WHITE } else { BLACK };
                assert_eq!(fb.pixels[32 * w + x], expected, "mix {mix:x} x {x}");
            }
        }
    }
}
