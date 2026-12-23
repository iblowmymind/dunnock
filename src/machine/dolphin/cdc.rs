//! The CDC colour display controller: a 640 x 481 interlaced picture, four
//! bits a pixel through a sixteen-entry colour map.
//!
//! No manual survives, so this follows the microcode that drives it,
//! CDCTask.Mc (Ed Fiala, June 1982, in `[Cyan]<D0Source>AMesaSources.Dm`),
//! and Cedar's ColorDisplayD0.mesa and ColorDisplayHeadD0.mesa (1985):
//!
//! * Register 0 reads the ID (high byte 257B, Initialize.Mc's DTab) with
//!   bit 15 set when the field that just ended was field A.
//! * Output register 0 is the control register: 1 data wakeup enable,
//!   2 sync wakeup enable, 4 clear the sync wakeup, 10B force buffer B
//!   active (the microcode starts every field with it), 20B force buffer A.
//! * IOFetch into register 1 fills the 256-word buffer. After a field A the
//!   next field starts with the 60-word colour map, then every field sends
//!   160 words (640 four-bit pixels, high nibble first) per scan line, field
//!   A the even lines and field B the odd ones.
//! * IOAtten is the sync wakeup: set at the end of each field.
//!
//! A colour-map word is [addr: 4 bits, r, g, b selects, unused, data: 8
//! bits]; the data is the complement of the intensity (SetColor stores
//! 255 - r). Words with no select bit (the map's padding) change nothing.

use super::Controller;
use crate::video::Framebuffer;

pub const WIDTH: usize = 640;
pub const HEIGHT: usize = 481;
/// Initialize.Mc's DTab: "Color display = 53400b" is task and entry; the
/// ID's high byte is 257B (ColorDisplayD0's colorDisplayController).
pub const ID: u16 = 0o127400;
const WORDS_PER_LINE: usize = WIDTH / 4;
const MAP_WORDS: usize = 60;
const BUFFER_WORDS: usize = 256;

/// NTSC-style timing: about 60 fields a second, 262.5 lines a field
/// (CDCTask.Mc: "63 (?) microsecond scanline"). The picture starts after
/// the vertical blanking, which gives the microcode time to load the map.
const LINE_NS: u64 = 63_556;
const FIELD_NS: u64 = 16_683_350;
const BLANK_LINES: u64 = 21;

const DATA_WAKE: u16 = 0o1;
const SYNC_WAKE: u16 = 0o2;
const CLEAR_SYNC: u16 = 0o4;
const FORCE_B: u16 = 0o10;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    A,
    B,
}

impl Field {
    fn other(self) -> Field {
        match self {
            Field::A => Field::B,
            Field::B => Field::A,
        }
    }

    /// The first raster line of the field.
    fn first_line(self) -> usize {
        match self {
            Field::A => 0,
            Field::B => 1,
        }
    }
}

/// Where the words the microcode sends go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stream {
    /// No field started since the last sync.
    Idle,
    /// The colour map, `n` words in.
    Map(usize),
    /// Pixels, `n` words into the field.
    Pixels(usize),
}

pub struct Cdc {
    creg: u16,
    /// The field on the screen now.
    showing: Field,
    field_start: u64,
    sync: bool,
    stream: Stream,
    /// Words sent this field (map and pixels), for the buffer's room.
    sent: usize,
    /// The field was drawn; a field the microcode skips goes dark.
    drawn: bool,
    map: [u32; 16],
    fb: Framebuffer,
    now: u64,
}

impl Default for Cdc {
    fn default() -> Cdc {
        Cdc {
            creg: 0,
            showing: Field::A,
            field_start: 0,
            sync: false,
            stream: Stream::Idle,
            sent: 0,
            drawn: false,
            map: [0; 16],
            fb: Framebuffer::new(WIDTH, HEIGHT),
            now: 0,
        }
    }
}

impl Cdc {
    /// Words the screen has taken from the buffer so far this field.
    fn consumed(&self) -> usize {
        let start = self.field_start + BLANK_LINES * LINE_NS;
        let pixels = (self.now.saturating_sub(start) * WORDS_PER_LINE as u64 / LINE_NS) as usize;
        let map = match self.showing {
            Field::A => 0,
            Field::B => MAP_WORDS,
        };
        // The map is taken during the blanking.
        if self.now >= start { pixels + map } else { 0 }
    }

    /// An IOFetch16 fits in the buffer.
    fn room(&self) -> bool {
        self.sent + 16 <= self.consumed() + BUFFER_WORDS
    }

    fn end_field(&mut self) {
        if !self.drawn {
            let w = WIDTH;
            for y in (self.showing.first_line()..HEIGHT).step_by(2) {
                self.fb.pixels[y * w..(y + 1) * w].fill(0);
            }
        }
        if self.showing == Field::B {
            self.fb.frames += 1;
        }
        self.showing = self.showing.other();
        self.field_start += FIELD_NS;
        self.sync = true;
        self.stream = Stream::Idle;
        self.sent = 0;
        self.drawn = false;
    }

    fn map_word(&mut self, w: u16) {
        let entry = &mut self.map[usize::from(w >> 12)];
        let value = u32::from(!w & 0xff);
        for (select, shift) in [(0o4000, 16), (0o2000, 8), (0o1000, 0)] {
            if w & select != 0 {
                *entry = (*entry & !(0xff << shift)) | (value << shift);
            }
        }
    }

    fn pixel_word(&mut self, n: usize, w: u16) {
        let y = self.showing.first_line() + 2 * (n / WORDS_PER_LINE);
        if y >= HEIGHT {
            return;
        }
        let x = (n % WORDS_PER_LINE) * 4;
        let row = &mut self.fb.pixels[y * WIDTH + x..y * WIDTH + x + 4];
        for (i, p) in row.iter_mut().enumerate() {
            *p = self.map[usize::from((w >> (12 - 4 * i)) & 0xf)];
        }
        self.drawn = true;
    }

    fn take(&mut self, w: u16) {
        self.sent += 1;
        self.stream = match self.stream {
            Stream::Idle => Stream::Idle,
            Stream::Map(n) => {
                self.map_word(w);
                if n + 1 == MAP_WORDS { Stream::Pixels(0) } else { Stream::Map(n + 1) }
            }
            Stream::Pixels(n) => {
                self.pixel_word(n, w);
                Stream::Pixels(n + 1)
            }
        };
    }
}

impl Controller for Cdc {
    fn id(&self, _unit: usize) -> u16 {
        ID | u16::from(self.showing == Field::B)
    }

    fn input(&mut self, unit: usize, _reg: u8) -> u16 {
        self.id(unit)
    }

    fn output(&mut self, _unit: usize, reg: u8, v: u16) {
        if reg != 0 {
            return;
        }
        self.creg = v;
        if v & CLEAR_SYNC != 0 {
            self.sync = false;
        }
        if v & FORCE_B != 0 {
            self.sent = 0;
            self.stream = match self.showing {
                Field::A => Stream::Pixels(0),
                Field::B => Stream::Map(0),
            };
        }
    }

    fn io_fetch(&mut self, _unit: usize, reg: u8, words: &[u16]) {
        if reg == 1 {
            for &w in words {
                self.take(w);
            }
        }
    }

    fn attn(&self, _unit: usize) -> bool {
        self.sync
    }

    fn wakeup(&self, _unit: usize) -> bool {
        (self.creg & SYNC_WAKE != 0 && self.sync) || (self.creg & DATA_WAKE != 0 && self.stream != Stream::Idle && self.room())
    }

    fn reset(&mut self) {
        let now = self.now;
        *self = Cdc { now, field_start: now, ..Cdc::default() };
    }

    fn sync(&mut self, now: u64) {
        self.tick(now);
    }

    fn tick(&mut self, now: u64) {
        self.now = now;
        while self.now >= self.field_start + FIELD_NS {
            self.end_field();
        }
    }

    fn next_event(&self) -> u64 {
        let end = self.field_start + FIELD_NS;
        if self.creg & DATA_WAKE == 0 || self.stream == Stream::Idle || self.room() {
            return end;
        }
        // When the screen has taken enough for the next IOFetch16.
        let start = self.field_start + BLANK_LINES * LINE_NS;
        let map = match self.showing {
            Field::A => 0,
            Field::B => MAP_WORDS,
        };
        let need = (self.sent + 16).saturating_sub(BUFFER_WORDS + map) as u64;
        end.min(start + (need * LINE_NS).div_ceil(WORDS_PER_LINE as u64))
    }

    fn debug_state(&self) -> String {
        format!("cdc creg={:o} field={:?} sync={} stream={:?} sent={}", self.creg, self.showing, self.sync, self.stream, self.sent)
    }

    fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        Some(&self.fb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run one field as CDCTask.Mc does: wait for the sync, start the
    /// field, then send the map (after field A) and the field's lines.
    fn field(c: &mut Cdc, map: &[u16; MAP_WORDS], line: impl Fn(usize) -> [u16; WORDS_PER_LINE]) {
        let end = c.field_start + FIELD_NS;
        c.tick(end);
        assert!(c.attn(0) && c.wakeup(0), "the sync wakes the task");
        let next_is_b = c.id(0) & 1 == 1;
        c.output(0, 0, 0o17);
        assert!(!c.attn(0));
        c.output(0, 0, 0o3);
        if next_is_b {
            c.io_fetch(0, 1, map);
        }
        let first = usize::from(next_is_b);
        for l in (first..HEIGHT).step_by(2) {
            for chunk in line(l).chunks(16) {
                // The task waits for room, as it would for its wakeup.
                while !c.wakeup(0) {
                    let t = c.next_event();
                    c.tick(t);
                }
                c.io_fetch(0, 1, chunk);
            }
        }
        c.output(0, 0, 0o6);
    }

    #[test]
    fn a_frame_of_nibbles_shows_through_the_colour_map() {
        let mut c = Cdc::default();
        let mut map = [0u16; MAP_WORDS];
        // Entry 1 is red, entry 2 blue (complemented data, as SetColor writes).
        map[2] = (1 << 12) | 0o4000;
        map[3] = (1 << 12) | 0o2000 | 0xff;
        map[4] = (1 << 12) | 0o1000 | 0xff;
        map[5] = (2 << 12) | 0o4000 | 0xff;
        map[6] = (2 << 12) | 0o2000 | 0xff;
        map[7] = (2 << 12) | 0o1000;
        let line = |l: usize| [if l.is_multiple_of(2) { 0x1111 } else { 0x2222 }; WORDS_PER_LINE];
        // cdcIni: sync wakeups only. The first field after power-on is A
        // with no map yet; the next two make a whole frame.
        c.output(0, 0, 0o6);
        field(&mut c, &map, line);
        field(&mut c, &map, line);
        field(&mut c, &map, line);
        c.tick(c.field_start + FIELD_NS);
        let fb = c.colour_framebuffer().unwrap();
        assert!(fb.frames >= 1);
        assert_eq!(fb.pixels[0], 0xff0000, "even lines red");
        assert_eq!(fb.pixels[WIDTH + 639], 0x0000ff, "odd lines blue");
        assert_eq!(fb.pixels[480 * WIDTH], 0xff0000, "the whole field fits in its time");
        assert_eq!(fb.pixels[479 * WIDTH], 0x0000ff);
    }

    #[test]
    fn the_id_reads_the_colour_display_type_and_the_field_that_ended() {
        let mut c = Cdc::default();
        assert_eq!(c.id(0) >> 8, 0o257);
        c.tick(FIELD_NS);
        assert_eq!(c.id(0) & 1, 1, "field A just ended");
        c.tick(2 * FIELD_NS);
        assert_eq!(c.id(0) & 1, 0);
    }
}
