//! UTVFC: the D0's "universal terminal video frame controller" for the
//! display, keyboard and mouse (d0logic D0utvfc; behaviour taken from the
//! Alto-compatible display microcode DisplayDefs.Mc, DisplayInit.Mc and
//! Display.Mc in AMesaSources).
//!
//! The controller scans a 256-nibble horizontal control RAM (HCRam) with the
//! nibble counter AAR.  Data nibbles come out of one of two pingpong line
//! buffers starting at AAR = Start; an HCRam SetC bit starts horizontal
//! blanking and a later Switch bit ends it, reloads AAR with Start and swaps
//! the buffers.  At every switch the display task is woken (if AllowWU) to
//! refill the buffer that was just displayed; IOStrobe drops the wakeup.
//!
//! The keyboard and mouse talk over a bit-serial backchannel sampled once per
//! scanline and read by the microcode through IOAtten.  The microswitch (CSL)
//! keyboard protocol is a 25-bit frame `1 xxxx ttt m*16 1`, with type 1-4
//! carrying the Alto keyboard words 177034-177037, type 5 the keyset/mouse
//! buttons (177030) and type 6 the mouse motion in excess-128 notation.

use super::{Controller, HostInput};
use crate::input::{Key, MouseButton};
use crate::video::{Framebuffer, BLACK};
use std::collections::VecDeque;

// Control register (register 0) bits.
const CLR_NC: u16 = 0o1;
const ALLOW_WU: u16 = 0o2;
const ODD_FLD: u16 = 0o4;
const VS: u16 = 0o10;
const BLANK: u16 = 0o20;
const BLACK_BG: u16 = 0o100;
const INC_NC: u16 = 0o200;

// HCRam bits.
const HC_SWITCH: u8 = 0o2;
const HC_SETC: u8 = 0o10;

/// Monitor / keyboard combination, reported as the "bit clock rate" field
/// of the controller ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    /// CSL monitor (608 x 808, 20 MHz bit clock) with microswitch keyboard.
    Csl,
    /// LF monitor (1024 x 808 window, 50 MHz bit clock) with microswitch keyboard.
    LfCsl,
}

impl Terminal {
    fn rate(self) -> u16 {
        match self {
            Terminal::Csl => 0o5,
            Terminal::LfCsl => 0o11,
        }
    }
    fn bit_ns(self) -> u64 {
        match self {
            Terminal::Csl => 50,
            Terminal::LfCsl => 20,
        }
    }
    fn width(self) -> usize {
        match self {
            Terminal::Csl => 608,
            Terminal::LfCsl => 1024,
        }
    }
}

pub struct Utvfc {
    term: Terminal,
    creg: u16,
    /// CReg writes with IncNC since the last NClk (four make one NClk).
    nclk_count: u8,
    hcram: [u8; 256],
    /// Active address register (nibble address of the displayed buffer).
    aar: u8,
    /// Inactive address register (word address of the buffer being loaded).
    iar: u8,
    /// Buffer start, in nibbles (4 * Start[0:5]).
    start: u8,
    force_aar: bool,
    force_iar: bool,
    /// Control register as synchronized at the last Switch.
    sync_cr: u16,
    bufs: [[u8; 256]; 2],
    /// Buffer the task is filling; the other one is being displayed.
    wbuf: usize,
    cursor_cc: u16,
    cursor_mem: [[u8; 8]; 32],
    wake: bool,
    /// Backchannel bit for the current scanline (true = 1 = IOAtten false).
    bit: bool,
    now: u64,
    next_line: u64,
    line_ns: u64,
    data_nibbles: usize,
    // Field bookkeeping.
    vs: bool,
    odd_offset: usize,
    vis: usize,
    lines: u64,
    fb: Framebuffer,
    // Keyboard microcomputer.
    tx: VecDeque<bool>,
    kb: [u16; 4],
    kb_sent: [u16; 4],
    buttons: u16,
    buttons_sent: u16,
    mouse_dx: i32,
    mouse_dy: i32,
    /// Motion already sent this field: Pilot's microcode sums every mouse
    /// message of a field into one excess-128 byte pair, and the keyboard
    /// microcomputer never sends more than about +/-91 per field.
    field_dx: i32,
    field_dy: i32,
    /// When the keyboard microcomputer last rebroadcast its state (it
    /// resends KB0-3 and the buttons about 15 times a second).
    last_rebroadcast: u64,
    boot_button: bool,
}

impl Utvfc {
    pub fn new(term: Terminal) -> Utvfc {
        Utvfc {
            term,
            creg: BLANK,
            nclk_count: 0,
            hcram: [0; 256],
            aar: 0,
            iar: 0,
            start: 0,
            force_aar: false,
            force_iar: false,
            sync_cr: BLANK,
            bufs: [[0; 256]; 2],
            wbuf: 0,
            cursor_cc: 0,
            cursor_mem: [[0; 8]; 32],
            wake: false,
            bit: false,
            now: 0,
            next_line: u64::MAX,
            line_ns: 0,
            data_nibbles: 0,
            vs: false,
            odd_offset: 0,
            vis: 0,
            lines: 0,
            fb: Framebuffer::new(term.width(), 808),
            tx: VecDeque::new(),
            kb: [0xffff; 4],
            kb_sent: [0xffff; 4],
            buttons: 0xffff,
            buttons_sent: 0xffff,
            mouse_dx: 0,
            mouse_dy: 0,
            field_dx: 0,
            field_dy: 0,
            last_rebroadcast: 0,
            boot_button: false,
        }
    }

    /// The video oscillator runs only while AllowWU is set.
    fn running(&self) -> bool {
        self.creg & ALLOW_WU != 0
    }

    /// Walk the HCRam from Start: data runs through the SetC nibble, blanking
    /// then lasts until a Switch nibble.  The horizontal control register
    /// between the RAM and the logic delays both by one nibble.  Returns
    /// (nibbles per line, data nibbles), or None if the HCRam never switches.
    fn geometry(&self) -> Option<(usize, usize)> {
        let mut a = self.start as usize;
        let mut blank = false;
        let mut data = 0;
        for n in 1..=512 {
            let h = self.hcram[a];
            if blank {
                if h & HC_SWITCH != 0 {
                    return Some((n + 1, data + 1));
                }
            } else {
                data += 1;
                if h & HC_SETC != 0 {
                    blank = true;
                }
            }
            a = (a + 1) & 0xff;
        }
        None
    }

    fn reschedule(&mut self) {
        let geo = if self.running() { self.geometry() } else { None };
        match geo {
            Some((n, d)) => {
                let ns = n as u64 * 4 * self.term.bit_ns();
                self.data_nibbles = d;
                if self.line_ns != ns || self.next_line == u64::MAX {
                    self.line_ns = ns;
                    self.next_line = self.now + ns;
                }
            }
            None => {
                self.line_ns = 0;
                self.next_line = u64::MAX;
            }
        }
    }

    fn nclk(&mut self) {
        if self.force_aar {
            self.aar = self.start;
        } else {
            self.aar = self.aar.wrapping_add(1);
        }
    }

    /// Write the control register; `nclks` is the number of NClk-generating
    /// writes this access counts for (four of them make one NClk).
    fn write_creg(&mut self, v: u16, nclks: u8) {
        let old = self.creg;
        self.creg = v;
        // With the oscillator stopped, ClrNC resets the Gray-code clock
        // divider and IncNC steps it; four steps make one NClk.
        // D0utvfc p.16: the divider is clocked by ClkCR&IncNC | AllowWU&Osc
        // and ClrNC resets it, neither gated by AllowWU.
        if v & CLR_NC != 0 {
            self.nclk_count = 0;
        }
        if v & INC_NC != 0 {
            self.nclk_count += nclks;
            while self.nclk_count >= 4 {
                self.nclk_count -= 4;
                self.nclk();
            }
        }
        if (old ^ v) & ALLOW_WU != 0 {
            // AllowWU' clears the wakeup flip-flop (p.3, manual 7.2.3).
            if v & ALLOW_WU == 0 {
                self.wake = false;
            }
            self.reschedule();
        }
    }

    fn put_nibbles(&mut self, w: u16) {
        for k in 0..4 {
            self.bufs[self.wbuf][4 * self.iar as usize + k] = ((w >> (12 - 4 * k)) & 0xf) as u8;
        }
        // ForceIARLoad' loads the IAR from Start after the write.
        self.iar = if self.force_iar || self.iar == 63 { self.start >> 2 } else { self.iar + 1 };
    }

    fn vertical_sync(&mut self) {
        // OddFld = 0 is the field that shows the odd bitmap lines.
        self.odd_offset = if self.sync_cr & ODD_FLD == 0 { 1 } else { 0 };
        self.vis = 0;
        self.vs = true;
        self.field_dx = 0;
        self.field_dy = 0;
        if self.odd_offset == 0 {
            self.fb.frames += 1;
        }
    }

    fn line(&mut self) {
        // Swap the pingpong buffers and reload the address counters.
        let disp = self.wbuf;
        self.lines += 1;
        self.wbuf ^= 1;
        self.aar = self.start;
        // The control register is synchronized at Switch.
        let prev = self.sync_cr;
        self.sync_cr = self.creg;
        if self.sync_cr & VS != 0 && prev & VS == 0 {
            self.vertical_sync();
        }
        if self.sync_cr & VS == 0 {
            self.vs = false;
        }
        if !self.vs && self.sync_cr & BLANK == 0 {
            self.render(disp);
        }
        self.bit = self.next_bit();
        if self.creg & ALLOW_WU != 0 {
            self.wake = true;
        }
    }

    fn render(&mut self, disp: usize) {
        let y = 2 * self.vis + self.odd_offset;
        self.vis += 1;
        if y >= self.fb.height {
            return;
        }
        let n = self.data_nibbles.min(self.fb.width / 4);
        let mut bits = vec![0u8; n * 4];
        for i in 0..n {
            let nib = self.bufs[disp][(self.start as usize + i) & 0xff];
            for b in 0..4 {
                bits[4 * i + b] = (nib >> (3 - b)) & 1;
            }
        }
        // Cursor: CEnable, 32-bit line selected by CC[0:4], X from CC[6:15].
        let cc = self.cursor_cc;
        if cc & 0o2000 != 0 {
            let line = ((cc >> 11) & 31) as usize;
            let x0 = ((0x3ff - (cc & 0x3ff) as usize) + 4) & 0x3ff;
            for (k, nib) in self.cursor_mem[line].iter().enumerate() {
                for b in 0..4 {
                    let x = x0 + 4 * k + b;
                    if x < bits.len() && (nib >> (3 - b)) & 1 != 0 {
                        bits[x] = 1;
                    }
                }
            }
        }
        let words: Vec<u16> = bits
            .chunks(16)
            .map(|c| c.iter().enumerate().fold(0u16, |w, (i, &b)| w | ((b as u16) << (15 - i))))
            .collect();
        let x0 = (self.fb.width - n * 4) / 2;
        let w = self.fb.width;
        self.fb.pixels[y * w..y * w + x0].fill(BLACK);
        self.fb.pixels[y * w + x0 + n * 4..(y + 1) * w].fill(BLACK);
        self.fb.draw_words(y, x0, &words, self.sync_cr & BLACK_BG != 0);
    }

    // ---- keyboard microcomputer ----

    fn send(&mut self, typ: u16, msg: u16) {
        self.tx.push_back(true);
        for _ in 0..4 {
            self.tx.push_back(false);
        }
        for k in (0..3).rev() {
            self.tx.push_back(typ >> k & 1 != 0);
        }
        for k in (0..16).rev() {
            self.tx.push_back(msg >> k & 1 != 0);
        }
        self.tx.push_back(true);
        // Idle gap.
        self.tx.push_back(false);
        self.tx.push_back(false);
    }

    fn next_bit(&mut self) -> bool {
        // The boot button holds the backchannel at one, which the
        // microcode sees as a message whose type and body are all ones.
        if self.boot_button && self.tx.is_empty() {
            return true;
        }
        if self.now >= self.last_rebroadcast + 65_000_000 {
            self.last_rebroadcast = self.now;
            for w in 0..4 {
                self.kb_sent[w] = !self.kb[w];
            }
            self.buttons_sent = !self.buttons;
        }
        if self.tx.is_empty() {
            for w in 0..4 {
                if self.kb[w] != self.kb_sent[w] {
                    self.kb_sent[w] = self.kb[w];
                    self.send(1 + w as u16, self.kb[w]);
                    break;
                }
            }
        }
        if self.tx.is_empty() && self.buttons != self.buttons_sent {
            self.buttons_sent = self.buttons;
            self.send(5, self.buttons);
        }
        if self.tx.is_empty() && (self.mouse_dx != 0 || self.mouse_dy != 0) {
            const MAX: i32 = 90;
            let dx = self.mouse_dx.clamp(-MAX - self.field_dx, MAX - self.field_dx);
            let dy = self.mouse_dy.clamp(-MAX - self.field_dy, MAX - self.field_dy);
            if dx != 0 || dy != 0 {
                self.mouse_dx -= dx;
                self.mouse_dy -= dy;
                self.field_dx += dx;
                self.field_dy += dy;
                self.send(6, (((dx + 128) as u16) << 8) | (dy + 128) as u16);
            }
        }
        self.tx.pop_front().unwrap_or(false)
    }

    fn set_key(&mut self, key: Key, down: bool) {
        if key == BOOT_KEY {
            self.boot_button = down;
        }
        if let Some((w, b)) = alto_key(key) {
            let m = 0x8000 >> b;
            if down {
                self.kb[w] &= !m;
            } else {
                self.kb[w] |= m;
            }
        }
    }
}

/// The host keys that are down in KB0 word `word` (a zero bit is a key
/// down; KB0 is the first Alto keyboard word).
pub fn kb0_keys(word: u16) -> Vec<Key> {
    use Key::*;
    [Num5, Num4, Num6, E, Num7, D, U, V, Num0, K, Minus, P, Slash, Backslash, Insert, Backspace]
        .into_iter()
        .enumerate()
        .filter(|(b, _)| word & (0x8000 >> b) == 0)
        .map(|(_, k)| k)
        .collect()
}

/// The host key standing for the keyboard's boot button.
pub const BOOT_KEY: Key = Key::Pause;

/// What a host key is on the Alto keyboard, for Help ▸ Keyboard: "" for
/// the key printed on the host key.
pub fn key_label(k: Key) -> Option<&'static str> {
    use Key::*;
    if k == BOOT_KEY {
        return Some("BOOT\nbutton");
    }
    alto_key(k)?;
    Some(match k {
        Insert | F4 => "LF",
        Backspace => "BS",
        F1 => "BLANK\nTOP",
        F2 => "BLANK\nMIDDLE",
        F3 => "BLANK\nBOTTOM",
        Escape => "ESC",
        Tab => "TAB",
        LCtrl | RCtrl => "CTRL",
        LShift | RShift => "SHIFT",
        Return | KpEnter => "RETURN",
        Backquote => "←",
        Delete => "DEL",
        CapsLock => "LOCK",
        _ => "",
    })
}

/// Alto keyboard word and bit (MSB = 0) for a host key.
fn alto_key(k: Key) -> Option<(usize, u8)> {
    use Key::*;
    Some(match k {
        Num5 => (0, 0), Num4 => (0, 1), Num6 => (0, 2), E => (0, 3), Num7 => (0, 4), D => (0, 5),
        U => (0, 6), V => (0, 7), Num0 => (0, 8), K => (0, 9), Minus => (0, 10), P => (0, 11),
        Slash => (0, 12), Backslash => (0, 13), Insert | F4 => (0, 14), Backspace => (0, 15),
        Num3 => (1, 0), Num2 => (1, 1), W => (1, 2), Q => (1, 3), S => (1, 4), A => (1, 5),
        Num9 => (1, 6), I => (1, 7), X => (1, 8), O => (1, 9), L => (1, 10), Comma => (1, 11),
        Quote => (1, 12), RBracket => (1, 13), F2 => (1, 14), F1 => (1, 15),
        Num1 => (2, 0), Escape => (2, 1), Tab => (2, 2), F => (2, 3), LCtrl | RCtrl => (2, 4),
        C => (2, 5), J => (2, 6), B => (2, 7), Z => (2, 8), LShift => (2, 9), Period => (2, 10),
        Semicolon => (2, 11), Return | KpEnter => (2, 12), Backquote => (2, 13), Delete => (2, 14),
        R => (3, 0), T => (3, 1), G => (3, 2), Y => (3, 3), H => (3, 4), Num8 => (3, 5),
        N => (3, 6), M => (3, 7), CapsLock => (3, 8), Space => (3, 9), LBracket => (3, 10),
        Equals => (3, 11), RShift => (3, 12), F3 => (3, 13),
        _ => return None,
    })
}

impl Controller for Utvfc {
    fn id(&self, _unit: usize) -> u16 {
        0o1000 | (self.term.rate() << 3) | 0o5
    }

    fn input(&mut self, unit: usize, _reg: u8) -> u16 {
        // Manual 7.2.7: every input register reads the controller ID.
        self.id(unit)
    }

    fn output(&mut self, _unit: usize, reg: u8, v: u16) {
        match reg {
            0 => self.write_creg(v, 1),
            1 => {
                self.start = (((v >> 8) & 0x3f) << 2) as u8;
                self.force_aar = v & 0x4000 == 0;
                self.force_iar = v & 0x8000 == 0;
                self.reschedule();
            }
            2 => {
                self.hcram[self.aar as usize] = (v & 0xf) as u8;
                self.reschedule();
            }
            3 => self.iar = self.start >> 2,
            4 => self.cursor_cc = v,
            6 => {
                let line = ((self.cursor_cc >> 11) & 31) as usize;
                let nib = ((self.cursor_cc >> 2) & 7) as usize;
                self.cursor_mem[line][nib] = (v & 0xf) as u8;
            }
            0o10 => self.put_nibbles(v),
            _ => {}
        }
    }

    fn io_fetch(&mut self, unit: usize, reg: u8, words: &[u16]) {
        if reg == 0 {
            // An IOFetch4 to the control register produces one NClk.
            if let Some(&w) = words.last() {
                self.write_creg(w, words.len() as u8);
            }
            return;
        }
        for &w in words {
            self.output(unit, reg, w);
        }
    }

    fn strobe(&mut self, _unit: usize) {
        self.wake = false;
    }

    fn attn(&self, _unit: usize) -> bool {
        !self.bit
    }

    fn wakeup(&self, _unit: usize) -> bool {
        self.wake && self.creg & ALLOW_WU != 0
    }

    fn reset(&mut self) {
        let term = self.term;
        let (kb, buttons) = (self.kb, self.buttons);
        *self = Utvfc::new(term);
        self.kb = kb;
        self.buttons = buttons;
    }

    fn sync(&mut self, now: u64) {
        self.tick(now);
    }

    fn tick(&mut self, now: u64) {
        self.now = now;
        while self.next_line <= now {
            self.next_line += self.line_ns;
            self.line();
        }
    }

    fn next_event(&self) -> u64 {
        self.next_line
    }

    fn host_input(&mut self, ev: &HostInput) {
        match *ev {
            HostInput::Key(k, down) => self.set_key(k, down),
            HostInput::MouseMove(dx, dy) => {
                self.mouse_dx += dx;
                self.mouse_dy += dy;
            }
            HostInput::Button(b, down) => {
                let m = match b {
                    MouseButton::Left => 4,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 1,
                };
                if down {
                    self.buttons &= !m;
                } else {
                    self.buttons |= m;
                }
            }
        }
    }

    fn debug_state(&self) -> String {
        let hc: String = self.hcram.iter().map(|h| format!("{h:x}")).collect();
        format!(
            "utvfc creg={:o} start={:o} aar={:o} iar={:o} line_ns={} data={} next={} now={} wake={} lines={} vis={}\nhcram={hc}",
            self.creg, self.start, self.aar, self.iar, self.line_ns, self.data_nibbles, self.next_line, self.now, self.wake, self.lines, self.vis
        )
    }

    fn framebuffer(&self) -> Option<&Framebuffer> {
        Some(&self.fb)
    }
}
