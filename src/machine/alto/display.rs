//! The Alto display controller (Alto Hardware Manual section 4): scan
//! timing, the display word FIFO fed by DWT, the horizontal and vertical
//! tasks' wakeups, the cursor shift register, and the picture itself.
//!
//! Timing, in 170 ns microcycles: a scan line is 224 cycles (the memory
//! refresh period); a field is 437.5 lines (98,000 cycles, 60 Hz); 404 of
//! each field's lines are visible, giving the 808-line interlaced frame.
//! The even field has 33 lines of vertical blanking and the odd field 34
//! (the split the DVT cursor bias 177700B implies).  Each visible line
//! begins with about 45 cycles of horizontal retrace, after which the
//! video shifter takes a word from the FIFO every 16 bit times: 4 11/17
//! cycles at the 50 ns high-resolution bit clock, twice that at low
//! resolution.

use std::collections::VecDeque;

use crate::video::Framebuffer;

pub const LINE: u32 = 224;
/// Cycle within the line at which video starts.
const VIDEO_START: u32 = 45;
/// Cycle within the line of the memory refresh task's wakeup.
pub const MRT_PHASE: u32 = 180;
pub const VISIBLE: u32 = 404;
pub const WIDTH: usize = 606;

pub const T_MRT: u8 = 8;
pub const T_DWT: u8 = 9;
pub const T_CURT: u8 = 10;
pub const T_DHT: u8 = 11;
pub const T_DVT: u8 = 12;

pub struct Display {
    pub fb: Framebuffer,
    /// Cycle within the current line, line within the current field.
    c: u32,
    line: u32,
    odd: bool,
    fifo: VecDeque<u16>,
    /// Next pop time in 1/17 cycles, words popped this line.
    pop_at: u32,
    popped: usize,
    linebuf: [u16; 40],
    dwt_block: bool,
    dht_block: bool,
    /// SETMODE latch (applied at the start of the next line) and the
    /// mode of the line being shown.
    next_lowres: bool,
    next_white: bool,
    lowres: bool,
    white: bool,
    pub wake_dvt: bool,
    pub wake_dht: bool,
    pub wake_curt: bool,
    pub wake_mrt: bool,
    cursor_x: u16,
    csr: u16,
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Display {
        Display {
            fb: Framebuffer::new(WIDTH, 808),
            c: 0,
            line: 0,
            odd: true,
            fifo: VecDeque::new(),
            pop_at: 0,
            popped: 0,
            linebuf: [0; 40],
            dwt_block: false,
            dht_block: true,
            next_lowres: false,
            next_white: false,
            lowres: false,
            white: false,
            wake_dvt: false,
            wake_dht: false,
            wake_curt: false,
            wake_mrt: false,
            cursor_x: 0o1777,
            csr: 0,
        }
    }

    fn vblank(&self) -> u32 {
        if self.odd {
            34
        } else {
            33
        }
    }

    fn visible_line(&self) -> bool {
        self.line >= self.vblank()
    }

    /// Advance one microcycle.
    pub fn clock(&mut self) {
        if self.c == 0 {
            self.line_start();
        }
        if self.c == MRT_PHASE {
            self.wake_mrt = true;
        }
        if self.visible_line() && self.c >= VIDEO_START {
            let t = (self.c - VIDEO_START) * 17;
            let words = if self.lowres { 19 } else { 38 };
            while self.popped < words && t >= self.pop_at {
                self.linebuf[self.popped] = self.fifo.pop_front().unwrap_or(0);
                self.popped += 1;
                self.pop_at += if self.lowres { 160 } else { 80 };
            }
        }
        self.c += 1;
        if self.c == LINE {
            if self.visible_line() {
                self.render_line();
            }
            self.c = 0;
            self.line += 1;
            if self.line == self.vblank() + VISIBLE {
                self.line = 0;
                self.fb.frames += 1;
            }
        }
    }

    fn line_start(&mut self) {
        if self.line == 0 {
            // Start of vertical blanking: a new field.
            self.odd = !self.odd;
            self.wake_dvt = true;
            self.wake_dht = true;
            self.dht_block = false;
            self.fifo.clear();
        }
        if self.visible_line() {
            self.fifo.clear();
            self.dwt_block = false;
            self.wake_curt = true;
            self.lowres = self.next_lowres;
            self.white = self.next_white;
            self.pop_at = 0;
            self.popped = 0;
        }
    }

    fn render_line(&mut self) {
        let y = (2 * (self.line - self.vblank()) + self.odd as u32) as usize;
        if y >= self.fb.height {
            return;
        }
        let mut px = [false; WIDTH];
        if self.lowres {
            for (x, p) in px.iter_mut().enumerate() {
                let b = x / 2;
                *p = self.linebuf[b / 16] & (0x8000 >> (b % 16)) != 0;
            }
        } else {
            for (x, p) in px.iter_mut().enumerate() {
                *p = self.linebuf[x / 16] & (0x8000 >> (x % 16)) != 0;
            }
        }
        let cx = self.cursor_x as usize;
        for i in 0..16 {
            if self.csr & (0x8000 >> i) != 0 && cx + i < WIDTH {
                px[cx + i] = true;
            }
        }
        let row = &mut self.fb.pixels[y * WIDTH..(y + 1) * WIDTH];
        for (d, &p) in row.iter_mut().zip(px.iter()) {
            *d = if p != self.white { crate::video::BLACK } else { crate::video::WHITE };
        }
        self.linebuf = [0; 40];
    }

    pub fn dwt_wake(&self) -> bool {
        self.visible_line() && !self.dwt_block && !self.dht_block && self.fifo.len() < 16
    }

    /// SWAKMRT happened in the microcycle just clocked.
    pub fn swakmrt(&self) -> bool {
        self.c == MRT_PHASE + 1
    }

    pub fn wakeups(&self) -> u16 {
        (self.wake_mrt as u16) << T_MRT
            | (self.dwt_wake() as u16) << T_DWT
            | (self.wake_curt as u16) << T_CURT
            | (self.wake_dht as u16) << T_DHT
            | (self.wake_dvt as u16) << T_DVT
    }

    /// The task-switch logic selected `task`: one-shot wakeups end.
    pub fn task_started(&mut self, task: u8) {
        match task {
            T_DVT => self.wake_dvt = false,
            T_DHT => self.wake_dht = false,
            T_CURT => self.wake_curt = false,
            _ => {}
        }
    }

    pub fn block(&mut self, task: u8) {
        match task {
            T_DWT => {
                self.dwt_block = true;
                if !self.dht_block {
                    self.wake_dht = true;
                }
            }
            T_DHT => self.dht_block = true,
            T_MRT => self.wake_mrt = false,
            _ => {}
        }
    }

    /// Task-specific F2 functions of the display tasks; returns NEXT bits.
    pub fn f2(&mut self, task: u8, f2: u8, bus: u16) -> u16 {
        match (task, f2) {
            (T_DWT, 0o10) => {
                if self.fifo.len() < 17 {
                    self.fifo.push_back(bus);
                }
                0
            }
            (T_CURT, 0o10) => {
                self.cursor_x = !bus & 0o1777;
                0
            }
            (T_CURT, 0o11) => {
                self.csr = bus;
                0
            }
            (T_DHT | T_DVT, 0o10) => (!self.odd) as u16,
            (T_DHT, 0o11) => {
                self.next_lowres = bus & 0x8000 != 0;
                self.next_white = bus & 0x4000 != 0;
                self.next_lowres as u16
            }
            _ => 0,
        }
    }

    pub fn debug_state(&self) -> String {
        format!(
            "line {} c {} odd {} fifo {} dwtblk {} dhtblk {} lowres {} curx {:o}",
            self.line, self.c, self.odd, self.fifo.len(), self.dwt_block, self.dht_block, self.lowres, self.cursor_x
        )
    }
}
