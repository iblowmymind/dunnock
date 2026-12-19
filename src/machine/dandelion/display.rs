//! Dandelion display controller: the DCtl/DCtlFifo/DBorder registers, the
//! horizontal-retrace wakeups of the display task, and scan-out from memory.

use super::cp::T_DISPLAY;
use super::memory::Memory;
use super::Ev;
use crate::machine::sched::{EventId, Scheduler};
use crate::video::Framebuffer;
use std::collections::VecDeque;

pub const WIDTH: usize = 1088;
pub const HEIGHT: usize = 860;
/// One horizontal retrace every 28.8 us (two interlaced scanlines per field line).
pub const HRETRACE_NS: u64 = 28_800;
/// One frame time; if no vertical sync arrives in this time the screen blanks.
pub const LOST_SYNC_NS: u64 = 52_910_000;

pub struct Display {
    pub on: bool,
    blank: bool,
    picture: bool,
    invert: bool,
    odd: bool,
    pub border: u16,
    fifo: VecDeque<u16>,
    scanline: i32,
    sync_present: bool,
    capture_first: bool,
    first_picture: [i32; 2],
    lost_sync_ev: EventId,
    line: [u16; 68],
}

impl Default for Display {
    fn default() -> Self {
        Self::new()
    }
}

impl Display {
    pub fn new() -> Display {
        Display {
            on: false,
            blank: false,
            picture: false,
            invert: false,
            odd: false,
            border: 0,
            fifo: VecDeque::with_capacity(16),
            scanline: 0,
            sync_present: false,
            capture_first: false,
            first_picture: [36, 37],
            lost_sync_ev: EventId::NONE,
            line: [0; 68],
        }
    }

    pub fn reset(&mut self, fb: &mut Framebuffer) {
        let border = self.border;
        *self = Display::new();
        self.border = border;
        fb.clear();
    }

    pub fn set_dctl_fifo(&mut self, v: u16) {
        if self.fifo.len() < 16 {
            self.fifo.push_back(v);
        }
    }

    pub fn set_dctl(&mut self, v: u16, sched: &mut Scheduler<Ev>, wake: &mut u8, fb: &mut Framebuffer) {
        let was_on = self.on;
        self.on = v & 0x01 != 0;
        self.blank = v & 0x02 != 0;
        self.picture = v & 0x04 != 0;
        self.invert = v & 0x08 != 0;
        if v & 0x20 != 0 {
            // Vertical sync.
            self.scanline = 0;
            self.odd = v & 0x10 != 0;
            self.sync_present = true;
            self.capture_first = true;
            fb.frames += 1;
        }
        if v & 0x40 == 0 {
            self.fifo.clear();
        }
        if !was_on && self.on {
            sched.schedule(HRETRACE_NS, Ev::HRetrace);
            sched.cancel(self.lost_sync_ev);
            self.lost_sync_ev = sched.schedule(LOST_SYNC_NS, Ev::LostSync);
        } else if !self.on {
            *wake &= !(1 << T_DISPLAY);
        }
    }

    pub fn lost_sync(&mut self, sched: &mut Scheduler<Ev>, fb: &mut Framebuffer) {
        if self.sync_present {
            self.lost_sync_ev = sched.schedule(LOST_SYNC_NS, Ev::LostSync);
        } else {
            fb.clear();
            fb.frames += 1;
        }
        self.sync_present = false;
    }

    /// End of a scanline: draw it, then wake the display task for the next.
    pub fn hretrace(&mut self, mem: &Memory, sched: &mut Scheduler<Ev>, wake: &mut u8, fb: &mut Framebuffer) {
        let visible_offset = if self.odd { 37 } else { 36 };
        let effective = self.scanline - visible_offset;
        let field = self.odd as usize;
        if self.picture && self.capture_first {
            self.first_picture[field] = self.scanline;
            self.capture_first = false;
        }
        let phase_line = self.scanline - self.first_picture[field] + 2;
        let pattern_byte = if phase_line & 2 == 0 { self.border & 0xff } else { self.border >> 8 };
        let pattern = pattern_byte | (pattern_byte << 8);

        if self.blank {
            self.line = [0; 68];
        } else if self.picture {
            self.line[0] = pattern;
            self.line[1] = pattern;
            if let Some(mut entry) = self.fifo.pop_front() {
                let mut last = (entry >> 10) as usize;
                let mut line_no = (entry & 0x3ff) as u32;
                for word in 0..64usize {
                    self.line[word + 2] = mem.peek((line_no << 6) | word as u32);
                    if word != 63 && word == last {
                        if let Some(e) = self.fifo.pop_front() {
                            entry = e;
                            last = (entry >> 10) as usize;
                            line_no = (entry & 0x3ff) as u32;
                        }
                    }
                }
            } else {
                for w in &mut self.line[2..66] {
                    *w = 0;
                }
            }
            self.line[66] = pattern;
            self.line[67] = pattern;
        } else {
            self.line = [pattern; 68];
        }

        if effective > 0 && (effective as usize) < HEIGHT {
            fb.draw_words(effective as usize, 0, &self.line, self.invert);
        }
        self.scanline += 2;
        if self.on {
            sched.schedule(HRETRACE_NS, Ev::HRetrace);
            *wake |= 1 << T_DISPLAY;
        }
    }
}
