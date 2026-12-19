//! Dorado Display Controller: the DispY board (DHT = task 3, DWT = task 13
//! octal with SubTask 0 = channel A and 2 = channel B) and the terminal
//! controller on the DispM board (AHT = task 4, AWT = task 11 octal), with
//! the 7-wire terminal back channel (keyboard, mouse, boot button).
//!
//! Sources (S = /tmp/claude-0/s/972004144638/scratchpad/; HM = the Bravo
//! source S/conv/DoradoManual.dm!7_/d1display.bravo, "Display Controller"
//! chapter, paragraph lines as printed by `tr '\r' '\n'`; OCR copy
//! S/txt/Dorado_Hardware_Manual_Sep1981.txt 5705-6481; A = S/norm/AemuSources.dm!82_/):
//!
//! * Register addresses 360-377 (DispY 370-377, DispM 360-367): A/DisplayDefs.mc 135-156.
//! * NLCB output = address in bits 0:3, data in 4:15; NLCB word assignments
//!   VCW 0, ALMarg 1, AWidth 2, APointer 3, AScan 4, Modes 5, BLMarg 11,
//!   BWidth 12, BPointer 13, BScan 14, CursorX 15, CursorLo 16, CursorHi 17:
//!   A/DisplayDefs.mc 171-190.  CursorLo/Hi carry cursor bits 8:15 / 0:7
//!   (A/DisplayMain.mc 504-508).
//! * VCW bits OddField 1, VSync 2, VBlank 4 (A/DisplayDefs.mc 194-195,
//!   A/DisplayMain.mc 283-391; HM 74-77).  NLCB is copied to CLCB during
//!   HWindow, the first 32 pixel clocks of HBlank (HM 54).
//! * Scan word: Size1/2/4/8 = 1/2/4/10, resolution << 4 (3 full, 2 half,
//!   1 quarter), polarity 100 (A/DisplayDefs.mc 197-205; HM 58-60).  A and
//!   B polarity are ORed (HM 58).
//! * Left margin: count = -(B+L-63), or -(B+L-68) on the 7-wire interface;
//!   width = -(W+255); CursorX = -(B+X+226) or -(B+X+221); DispM:
//!   -(B+L-130) and -(B+X+190) (HM 61-68, 171).  B is the horizontal blank
//!   width.  This file renders what the 7-wire terminal shows.
//! * HRam: 1024 x 3 bits (HalfLine 1, HBlank 2, HSync 4) clocked every
//!   other pixel clock, address counter reset at the leading edge of HSync
//!   (HM 70-73; A/DisplayDefs.mc 220-238).  RAM output commands: DontKeep
//!   100000, DontWrite 40000, LoadAddress 20000; LoadAddress/Write act only
//!   if Keep was already true; the address increments after a write
//!   (HM 141-142; A/DisplayDefs.mc 210-216; A/DisplayAux.mc 106-144).
//!   IOReset sets DoradoHasHRam, which suppresses horizontal sync until the
//!   HRam is loaded and released (HM 174), so the DispY line timing (and with
//!   it the DHT wakeups and the back channel on DispY) only runs while the
//!   HRam is released.  The waveforms the microcode loads are in
//!   A/DisplayDefs.mc 296-318 and A/DisplayAux.mc 92-99.
//! * MiniMixer: output word = address << 8 | data; address bits (MSB first)
//!   Cursor, AItem.0, AItem.1, AItem.2 OR Polarity, AItem.3, BItem.0, AOn,
//!   BOn; MiniMixer[0] (data bit 10) drives the 7-wire video, 1 = white
//!   (A/DisplayMain.mc 592-629; HM 51, 87).
//! * Statics: DHTShutUp 1, DWTShutUp 2, IOReset sets both; muffler address
//!   in bits 1:7, latched when Statics is written, read in Status[15]
//!   (A/DisplayDefs.mc 163-165; A/DisplayAux.mc 28-40; HM 146-162, 174).
//!   Muffler 106 = MonitorType (1 = LF monitor).
//! * Status (370) bit 0 = 7-wire back-channel data, bit 15 = muffler bit;
//!   DispM's TStatus/MapInHi (360) bit 0 = back-channel data, bit 1 = 1
//!   (DispM installed), nonexistent if DispM is absent (HM 163-166;
//!   A/DisplayAux.mc 24-40).
//! * DHT wakes once per scan line at the end of HWindow and stays awake
//!   until any NLCB output (HM 109, 145).  Here the request drops at once,
//!   which satisfies the "block no sooner than the 4th instruction" rule.
//! * DWT: request drops when the task starts (Next = DWT), none while it is
//!   running or preempted; after Block a counter of N cycles must run out
//!   before the next wakeup; then aWantsDWT = (aNextWCB & ~aCurWCB) |
//!   (aCurWCB & aFifoAvailable); if both channels want it the channel that
//!   ran least recently wins (HM 130-134).  DHTFlag output sets
//!   ANextWCB (2) / BNextWCB (4) (A/DisplayDefs.mc 241-242); DWTFlag output
//!   1 sets CurWCB and clears NextWCB, 0 clears CurWCB, 20 announces a
//!   munch (A/DisplayMain.mc 90-123; HM 114-129).
//! * FIFO: 16 munches (256 words) per channel; write pointers are reset in
//!   vertical retrace, read pointers loaded from the CLCB each line (HM 26-30,
//!   65).  The microcode's FIFO pointer bookkeeping: A/DisplayMain.mc 552-579.
//! * Back channel: one bit per scan line, clocked at HBlank and sampled by
//!   the DHT after HWindow; 32-bit messages: start 1, 3 unused, 4-bit type,
//!   16-bit body, trailer 200 octal; types 1-4 keyboard words 177034-177037,
//!   5 buttons/keyset 177033 (and 177030), 6 mouse dX,,dY excess 200, 17 boot
//!   (data jammed to 1 while the button is down) (HM 88-106 and Table 24;
//!   decoder A/DisplayAux.mc 147-288).  The terminal sends a word when it
//!   changes and otherwise keeps cycling through the state (HM 91).
//! * Alto-format raster: 875 lines/frame (437 + 438), 760 pixels/line with
//!   656 visible; LF: 897 lines, 1440/1072 (A/DisplayDefs.mc 262-318).
//!
//! Guesses (marked GUESS in the code): the pixel clock periods (chosen to
//! give 30 frames/s), the DWT spacing N, the FIFO "available" threshold,
//! the DispM PROM waveforms (blank widths 130 and 370 are inferred from the
//! microcode's margin constants, A/DisplayMain.mc 230-243), the DWTFlag bit
//! that marks a munch, and the time-based FIFO consumption model.  When
//! DispM drives the terminal the framebuffer shows the terminal, and the
//! DispY channels drive the colour monitor (`colour_framebuffer`).
//!
//! Colour (DispM present; C = Alto/ColorDisplay.mc from the PARC archive,
//! Cedar = ColorDisplayDorado.mesa and ColorDisplayHeadDorado.mesa):
//! * Registers: PixelClk 360, Mixer 361, CMap 362, BMap 365 (output);
//!   MapInLo 361 bits 0:3 = colour monitor type, 17 = 525-line standard,
//!   16 = high resolution (A/DisplayDefs.mc 141-156; HM 163; Cedar head 388-404).
//! * The three maps take the HRam's RAM commands (HM 139).  Mixer: 1024 x 24
//!   bits loaded as 12-bit halves, address in IOB 5:14 and the half select in
//!   IOB 15 as a low-order extension of the address counter (HM 141); the
//!   low half holds red 4:7 and blue, the high half green and red 0:3
//!   (Cedar AEntry, loaded low then high: C ProcessAMap).  BMap and CMap:
//!   256 x 8, address and data in IOB 8:15 (Cedar BCDatum).
//! * Modes (NLCB 5) = scan control word >> 6 (C NonNilControlBlock): A8B2 1,
//!   BBypass 2, ABypass 4 (Cedar's aChannelOnly: B is off), 24Bit 10
//!   (A/DisplayDefs.mc 216-219).  Mixer address = AItem 0:7,,BItem 0:1
//!   (A8B2) or AItem 0:5,,BItem 0:3; a bypassed B addresses the BMap, ORed
//!   into blue; 24Bit: A items alternate AMap (red, first) and CMap (green,
//!   ORed), B at half rate addresses the BMap (HM 41-45).
//! * PixelClk: 312.5 * (241 - M) / (16 - D) KHz, M = bits 4:11, D = 12:15
//!   (HM 77; Cedar's 525-line value M 130B, D 14B gives the 11.95 MHz of C).

use super::cpu::CYCLE_NS;
use super::io::Device;
use crate::input::{Key, MouseButton};
use crate::video::{Framebuffer, BLACK, WHITE};
use std::collections::VecDeque;

/// Task numbers (A/ADefs.mc 54-63; octal 3, 4, 11, 13).
pub const DHT: u8 = 3;
pub const AHT: u8 = 4;
pub const AWT: u8 = 0o11;
pub const DWT: u8 = 0o13;

pub use crate::machine::alto_keyboard::{alto_key, key_label, BOOT_KEY};
use crate::machine::alto_keyboard;

const PS_PER_CYCLE: u64 = CYCLE_NS * 1000;
/// GUESS: DWT wakeup spacing after Block (HM 130: "8 or more cycles"
/// between IOFetches for the 2-instruction loop; A/DisplayMain.mc 30-32 says
/// "approximately 5").
const DWT_SPACING: u64 = 6;
/// GUESS: a channel has room while at most 14 munches are unread (HM 15
/// says 15 munches per channel, HM 27 says 16).
const FIFO_LIMIT: u32 = 240;
/// GUESS: pixel periods giving 30 frames/s on the standard rasters
/// (Alto: 760 x 875; LF: 1440 x 897).  The microcode's own figure is "1
/// tick/38 us" per scan line (A/DisplayDefs.mc 252).
const ALTO_PIXEL_PS: u64 = 50_125;
const LF_PIXEL_PS: u64 = 25_806;
/// The boot button pushed by `push_boot_button` is held this many lines
/// (about 0.1 s; the microcode wants 8 ms .. 2.5 s, A/DisplayAux.mc 269-288).
const BOOT_PUSH_LINES: u32 = 2600;

/// Hardware configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DisplayConfig {
    /// A DispM board is installed and drives the terminal (AHT/AWT).
    pub dispm: bool,
    /// The terminal is an LF (large-format) monitor (MonitorType = 1).
    pub lf_monitor: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Y,
    M,
}

/// What a DispY board's video drives (it sets the margin offsets, HM 61-68).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Video {
    SevenWire,
    /// The colour monitor, through DispM's maps.
    Colour,
}

#[derive(Clone)]
struct Channel {
    fifo: [u16; 256],
    wp: u8,
    cur_wcb: bool,
    next_wcb: bool,
    last_ran: u64,
}

impl Channel {
    fn new() -> Channel {
        Channel { fifo: [0; 256], wp: 0, cur_wcb: false, next_wcb: false, last_ran: 0 }
    }
}

/// Per-channel parameters decoded from a CLCB.
#[derive(Clone, Copy, Debug)]
struct ChanLine {
    size: u32,
    res: u32,
    pol: bool,
    /// Left margin count (pixel clocks after HWindow, minus 31).
    marg: i64,
    width: i64,
    ptr: u8,
}

fn neg12(v: u16) -> i64 {
    (0x1000 - (v as i64 & 0xFFF)) & 0xFFF
}

impl ChanLine {
    fn decode(clcb: &[u16; 16], c: usize) -> ChanLine {
        let base = 1 + 8 * c;
        let scan = clcb[base + 3];
        let size = match scan & 0xF {
            1 => 1,
            2 => 2,
            4 => 4,
            8 => 8,
            _ => 0,
        };
        let res = match (scan >> 4) & 3 {
            3 => 1,
            2 => 2,
            _ => 4,
        };
        ChanLine {
            size,
            res,
            pol: scan & 0o100 != 0,
            marg: neg12(clcb[base]),
            width: (neg12(clcb[base + 1]) - 255).max(0),
            ptr: clcb[base + 2] as u8,
        }
    }

    /// Words this channel reads in a line.
    fn words(&self) -> u32 {
        if self.size == 0 {
            return 0;
        }
        let items = (self.width as u32).div_ceil(self.res);
        (items * self.size).div_ceil(16)
    }
}

/// A RAM loaded by output commands (HM 139): Keep' (bit 0 clear) holds it
/// for the Dorado, LoadAddr (bit 2) loads the address, Write' (bit 1 clear)
/// writes and steps the address.  A command acts only if the RAM was
/// already held, so the first one just grabs it.
#[derive(Clone, Copy, Debug)]
struct RamPort {
    addr: usize,
    held: bool,
}

impl RamPort {
    fn new() -> RamPort {
        RamPort { addr: 0, held: true }
    }

    /// Apply one command; the address it writes, if it writes.
    fn command(&mut self, v: u16, mask: usize) -> Option<usize> {
        let was_held = self.held;
        self.held = v & 0o100000 == 0;
        if !was_held {
            return None;
        }
        if v & 0o20000 != 0 {
            self.addr = v as usize & mask;
        }
        if v & 0o40000 != 0 {
            return None;
        }
        let a = self.addr;
        self.addr = (a + 1) & mask;
        Some(a)
    }
}

/// MapInLo monitor type of the 525-line 640 x 480 colour monitor (Cedar 402).
const MONITOR_STANDARD: u16 = 0o17;

/// Pixel clock period for a PixelClk word, if it names a frequency.
fn pixel_clock_ps(v: u16) -> Option<u64> {
    let m = u64::from((v >> 4) & 0xFF);
    let d = u64::from(v & 0xF);
    // f = 312.5 KHz * (241 - M) / (16 - D); period = 3_200_000 ps * (16 - D) / (241 - M).
    (m < 241).then(|| 3_200_000 * (16 - d) / (241 - m))
}

/// How the colour maps combine the two channels' items (NLCB Modes).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mixing {
    /// The items address the Mixer (and, when B is bypassed, the BMap).
    Mapped { split: Split, b: BRoute },
    /// 24Bit: A items alternate between the AMap (red) and the CMap
    /// (green), B items at half rate address the BMap (blue).
    TrueColour,
}

/// Which item bits make the Mixer address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Split {
    /// AItem 0:7,,BItem 0:1.
    A8B2,
    /// AItem 0:5,,BItem 0:3.
    A6B4,
}

/// Where B items go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BRoute {
    Mixer,
    /// Through the BMap, ORed into blue.
    Bypass,
    /// B is off (ABypass, Cedar's aChannelOnly).
    Off,
}

impl Mixing {
    fn decode(modes: u16) -> Mixing {
        if modes & 0o10 != 0 {
            return Mixing::TrueColour;
        }
        let split = if modes & 1 != 0 { Split::A8B2 } else { Split::A6B4 };
        let b = if modes & 4 != 0 {
            BRoute::Off
        } else if modes & 2 != 0 {
            BRoute::Bypass
        } else {
            BRoute::Mixer
        };
        Mixing::Mapped { split, b }
    }
}

/// The DispM colour maps.
struct ColourMaps {
    /// Mixer halves: [2a] = red 4:7,,blue; [2a + 1] = green,,red 0:3.
    mixer: Vec<u16>,
    bmap: [u8; 256],
    cmap: [u8; 256],
    mixer_port: RamPort,
    bmap_port: RamPort,
    cmap_port: RamPort,
}

impl ColourMaps {
    fn new() -> ColourMaps {
        ColourMaps {
            mixer: vec![0; 2048],
            bmap: [0; 256],
            cmap: [0; 256],
            mixer_port: RamPort::new(),
            bmap_port: RamPort::new(),
            cmap_port: RamPort::new(),
        }
    }

    fn mixer_cmd(&mut self, v: u16) {
        if let Some(a) = self.mixer_port.command(v, 0o3777) {
            self.mixer[a] = v & 0o7777;
        }
    }

    fn bmap_cmd(&mut self, v: u16) {
        if let Some(a) = self.bmap_port.command(v, 0xFF) {
            self.bmap[a] = v as u8;
        }
    }

    fn cmap_cmd(&mut self, v: u16) {
        if let Some(a) = self.cmap_port.command(v, 0xFF) {
            self.cmap[a] = v as u8;
        }
    }

    /// Red, green, blue of Mixer word `a`.
    fn mixer_rgb(&self, a: usize) -> (u8, u8, u8) {
        let lo = self.mixer[2 * (a & 0x3FF)];
        let hi = self.mixer[2 * (a & 0x3FF) + 1];
        let red = ((hi & 0xF) << 4) | ((lo >> 8) & 0xF);
        (red as u8, (hi >> 4) as u8, lo as u8)
    }
}

/// The colour monitor: its maps and its picture.
struct Colour {
    maps: ColourMaps,
    fb: Framebuffer,
}

impl Colour {
    fn new() -> Colour {
        Colour { maps: ColourMaps::new(), fb: Framebuffer::new(640, 480) }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

struct Board {
    kind: Kind,
    nch: usize,
    nlcb: [u16; 16],
    clcb: [u16; 16],
    ch: [Channel; 2],
    shut_ht: bool,
    shut_wt: bool,
    ht_wake: bool,
    wt_in_progress: bool,
    wt_sub: u8,
    wt_holdoff: u64,
    // Horizontal timing.
    running: bool,
    pixel_ps: u64,
    total_px: i64,
    vis_px: i64,
    /// Offset between the margin/cursor counts and the visible picture:
    /// x = marg + marg_off, cursor x = count - cursor_off.
    marg_off: i64,
    cursor_off: i64,
    next_epoch_ps: u64,
    line_start_ps: u64,
    have_line: bool,
    lines: u64,
    // Vertical.
    prev_vsync: bool,
    parity: usize,
    vis_count: usize,
    last_vis_count: usize,
    row: Option<usize>,
    // DispY only.
    hram: [u8; 1024],
    hram_port: RamPort,
    minimixer: [u8; 256],
    muf_addr: u8,
    muf_bit: bool,
    lf: bool,
    video: Video,
}

impl Board {
    fn new(kind: Kind, lf: bool) -> Board {
        let mut b = Board {
            kind,
            nch: if kind == Kind::Y { 2 } else { 1 },
            nlcb: [0; 16],
            clcb: [0; 16],
            ch: [Channel::new(), Channel::new()],
            shut_ht: true,
            shut_wt: true,
            ht_wake: false,
            wt_in_progress: false,
            wt_sub: 0,
            wt_holdoff: 0,
            running: false,
            pixel_ps: if lf { LF_PIXEL_PS } else { ALTO_PIXEL_PS },
            total_px: if lf { 1440 } else { 760 },
            vis_px: if lf { 1072 } else { 656 },
            marg_off: 0,
            cursor_off: 0,
            next_epoch_ps: u64::MAX,
            line_start_ps: 0,
            have_line: false,
            lines: 0,
            prev_vsync: false,
            parity: 0,
            vis_count: 0,
            last_vis_count: 0,
            row: None,
            hram: [0; 1024],
            hram_port: RamPort::new(),
            minimixer: [0; 256],
            muf_addr: 0,
            muf_bit: false,
            lf,
            video: Video::SevenWire,
        };
        b.set_offsets();
        if kind == Kind::M {
            // The DispM waveforms come from a PROM, so it always runs.
            b.running = true;
            b.next_epoch_ps = b.line_ps();
        }
        b
    }

    fn line_ps(&self) -> u64 {
        self.total_px as u64 * self.pixel_ps
    }

    fn blank_px(&self) -> i64 {
        match self.kind {
            Kind::Y => self.total_px - self.vis_px,
            // GUESS: DispM PROM blank widths inferred from the microcode's
            // DispM margin constants, which put L = X = 0 for the Alto
            // monitor (A/DisplayMain.mc 232, 243).
            Kind::M => {
                if self.lf {
                    370
                } else {
                    130
                }
            }
        }
    }

    fn set_offsets(&mut self) {
        let b = self.blank_px();
        match self.kind {
            Kind::Y => match self.video {
                Video::SevenWire => {
                    self.marg_off = 68 - b;
                    self.cursor_off = 221 + b;
                }
                Video::Colour => {
                    self.marg_off = 63 - b;
                    self.cursor_off = 226 + b;
                }
            },
            Kind::M => {
                self.marg_off = 130 - b;
                self.cursor_off = 190 + b;
            }
        }
    }

    /// Recompute the horizontal geometry from the HRam: the line ends where
    /// HSync next rises (the address counter resets there), the visible part
    /// is where HBlank is off.
    fn hram_geometry(&mut self) {
        let h = &self.hram;
        let mut end = 1024;
        for i in 1..1024 {
            if h[i] & 4 != 0 && h[i - 1] & 4 == 0 {
                end = i + 1;
                break;
            }
        }
        let vis = h[..end].iter().filter(|&&e| e & 2 == 0).count();
        self.total_px = 2 * end as i64;
        self.vis_px = 2 * vis as i64;
        self.set_offsets();
    }

    fn start_timing(&mut self, now_ps: u64) {
        self.hram_geometry();
        if !self.running {
            self.running = true;
            self.have_line = false;
            self.next_epoch_ps = now_ps + self.line_ps();
        }
    }

    fn stop_timing(&mut self) {
        self.running = false;
        self.have_line = false;
        self.next_epoch_ps = u64::MAX;
        self.ht_wake = false;
    }

    fn ram_cmd(&mut self, v: u16, now_ps: u64) {
        if let Some(a) = self.hram_port.command(v, 0x3FF) {
            self.hram[a] = (v & 7) as u8;
        }
        if self.hram_port.held {
            self.stop_timing();
        } else {
            self.start_timing(now_ps);
        }
    }

    fn statics(&mut self, v: u16) {
        self.shut_ht = v & 1 != 0;
        self.shut_wt = v & 2 != 0;
        if self.shut_ht {
            self.ht_wake = false;
        }
        if self.kind == Kind::Y {
            self.muf_addr = ((v >> 8) & 0o177) as u8;
            self.muf_bit = self.muffler(self.muf_addr);
        }
    }

    /// Table 25 (HM 147-161): the few signals worth modelling.
    fn muffler(&self, a: u8) -> bool {
        match a {
            0o000 => self.ch[0].cur_wcb,
            0o010 => self.ch[0].next_wcb,
            0o020 => self.ch[1].cur_wcb,
            0o030 => self.ch[1].next_wcb,
            0o100 => self.have_line && ChanLine::decode(&self.clcb, 0).width > 0,
            0o101 => self.have_line && ChanLine::decode(&self.clcb, 1).width > 0,
            0o106 => self.lf,
            _ => false,
        }
    }

    fn reset(&mut self) {
        self.shut_ht = true;
        self.shut_wt = true;
        self.ht_wake = false;
        self.wt_in_progress = false;
        self.wt_holdoff = 0;
        for c in self.ch.iter_mut() {
            c.cur_wcb = false;
            c.next_wcb = false;
        }
        if self.kind == Kind::Y {
            self.hram_port.held = true;
            self.stop_timing();
        }
    }

    /// FIFO read position of channel `c` at time `t_ps` (time-based model of
    /// the item clock draining the FIFO; GUESS).
    fn read_pos(&self, c: usize, t_ps: u64) -> u8 {
        if !self.have_line {
            return self.ch[c].wp;
        }
        let l = ChanLine::decode(&self.clcb, c);
        let on = self.line_start_ps + (l.marg + 31).max(0) as u64 * self.pixel_ps;
        let words = if t_ps <= on || l.size == 0 {
            0
        } else {
            let px = (((t_ps - on) / self.pixel_ps) as i64).min(l.width) as u32;
            (px.div_ceil(l.res) * l.size) / 16
        };
        l.ptr.wrapping_add(words.min(l.words()) as u8)
    }

    fn room(&self, c: usize, t_ps: u64) -> bool {
        let occ = self.ch[c].wp.wrapping_sub(self.read_pos(c, t_ps)) as u32;
        // A read pointer slightly ahead of the write pointer means the
        // channel is waiting for data: empty.
        let occ = if occ > 248 { 0 } else { occ };
        occ + 16 <= FIFO_LIMIT
    }

    fn wants(&self, c: usize, t_ps: u64) -> bool {
        let ch = &self.ch[c];
        !self.shut_wt && ((ch.next_wcb && !ch.cur_wcb) || (ch.cur_wcb && self.room(c, t_ps)))
    }

    fn wt_wake(&self, now: u64) -> bool {
        if self.wt_in_progress || now < self.wt_holdoff {
            return false;
        }
        let t = now * PS_PER_CYCLE;
        (0..self.nch).any(|c| self.wants(c, t))
    }

    fn wt_start(&mut self, now: u64) {
        if self.wt_in_progress {
            return; // resuming after preemption: keep the subtask
        }
        let t = now * PS_PER_CYCLE;
        let a = self.wants(0, t);
        let b = self.nch > 1 && self.wants(1, t);
        let c = match (a, b) {
            (true, true) => {
                if self.ch[1].last_ran < self.ch[0].last_ran {
                    1
                } else {
                    0
                }
            }
            (false, true) => 1,
            _ => 0,
        };
        self.ch[c].last_ran = now;
        self.wt_sub = 2 * c as u8;
        self.wt_in_progress = true;
    }

    fn wt_block(&mut self, now: u64) {
        if self.wt_in_progress {
            self.wt_in_progress = false;
            self.wt_holdoff = now + DWT_SPACING;
        }
    }

    fn wt_flag(&mut self, v: u16) {
        let c = (self.wt_sub as usize >> 1) & 1;
        if v & 0o20 != 0 {
            // GUESS: "a new munch is on its way" -- the FIFO accounting is
            // done when the munch arrives.
            return;
        }
        let ch = &mut self.ch[c];
        ch.cur_wcb = v & 1 != 0;
        if ch.cur_wcb {
            ch.next_wcb = false;
        }
    }

    fn munch(&mut self, sub: u8, words: &[u16; 16]) {
        let c = if self.nch > 1 { (sub as usize >> 1) & 1 } else { 0 };
        let ch = &mut self.ch[c];
        for &w in words {
            ch.fifo[ch.wp as usize] = w;
            ch.wp = ch.wp.wrapping_add(1);
        }
    }

    fn next_event(&self, now: u64) -> u64 {
        let mut e = if self.next_epoch_ps == u64::MAX { u64::MAX } else { self.next_epoch_ps.div_ceil(PS_PER_CYCLE) };
        if !self.wt_in_progress && !self.shut_wt {
            if self.wt_holdoff > now {
                e = e.min(self.wt_holdoff);
            }
            let t = now * PS_PER_CYCLE;
            if (0..self.nch).any(|c| self.ch[c].cur_wcb && !self.room(c, t)) {
                e = e.min(now + 32);
            }
        }
        e
    }

    /// Channel `c`'s item at pixel clock `x` of the line, left-aligned in
    /// 8 bits, and whether the channel is on there.
    fn item(&self, l: &ChanLine, c: usize, x: i64) -> (u8, bool) {
        let x0 = l.marg + self.marg_off;
        if l.size == 0 || x < x0 || x >= x0 + l.width {
            return (0, false);
        }
        let bit = ((x - x0) as u32 / l.res) * l.size;
        let word = self.ch[c].fifo[l.ptr.wrapping_add((bit / 16) as u8) as usize];
        let v = (word >> (16 - l.size - bit % 16)) & ((1 << l.size) - 1);
        (((v as u32) << (8 - l.size)) as u8, true)
    }

    /// Render the line that just ended into row `row` of the colour
    /// monitor, through the DispM colour maps.
    fn render_colour(&self, maps: &ColourMaps, fb: &mut Framebuffer, row: usize) {
        if row >= fb.height {
            return;
        }
        let a = ChanLine::decode(&self.clcb, 0);
        let b = ChanLine::decode(&self.clcb, 1);
        let out = &mut fb.pixels[row * fb.width..(row + 1) * fb.width];
        match Mixing::decode(self.clcb[5]) {
            Mixing::TrueColour => {
                let a0 = a.marg + self.marg_off;
                for (p, px) in out.iter_mut().enumerate() {
                    // The first A item of the line is red, the next green.
                    let x = 2 * p as i64;
                    let x = x - (x - a0).rem_euclid(2);
                    let (r, _) = self.item(&a, 0, x);
                    let (g, _) = self.item(&a, 0, x + 1);
                    let (bl, _) = self.item(&b, 1, x);
                    let (mr, mg, mb) = maps.mixer_rgb(usize::from(r) << 2);
                    *px = rgb(mr, mg | maps.cmap[usize::from(g)], mb | maps.bmap[usize::from(bl)]);
                }
            }
            Mixing::Mapped { split, b: route } => {
                for (x, px) in out.iter_mut().enumerate() {
                    let x = x as i64;
                    let (ai, _) = self.item(&a, 0, x);
                    let (bi, _) = self.item(&b, 1, x);
                    let bm = if route == BRoute::Mixer { bi } else { 0 };
                    let addr = match split {
                        Split::A8B2 => (usize::from(ai) << 2) | usize::from(bm >> 6),
                        Split::A6B4 => (usize::from(ai >> 2) << 4) | usize::from(bm >> 4),
                    };
                    let (r, g, bl) = maps.mixer_rgb(addr);
                    let bl = if route == BRoute::Bypass { bl | maps.bmap[usize::from(bi)] } else { bl };
                    *px = rgb(r, g, bl);
                }
            }
        }
    }

    /// Render the line that just ended into row `row`.
    fn render(&self, fb: &mut Framebuffer, row: usize) {
        if row >= fb.height {
            return;
        }
        let w = (self.vis_px.max(0) as usize).min(fb.width);
        let lines: Vec<ChanLine> = (0..self.nch).map(|c| ChanLine::decode(&self.clcb, c)).collect();
        let pol = lines.iter().any(|l| l.pol);
        let cursor = ((self.clcb[0o17] & 0xFF) << 8) | (self.clcb[0o16] & 0xFF);
        let cx = neg12(self.clcb[0o15]) - self.cursor_off;
        let item = |c: usize, x: i64| self.item(&lines[c], c, x);
        let out = &mut fb.pixels[row * fb.width..row * fb.width + w];
        for (x, px) in out.iter_mut().enumerate() {
            let x = x as i64;
            let cur = x >= cx && x < cx + 16 && cursor & (0x8000 >> (x - cx)) != 0;
            let (a, aon) = item(0, x);
            let white = match self.kind {
                Kind::M => !((cur || a & 0x80 != 0) ^ pol),
                Kind::Y => {
                    let (b, bon) = item(1, x);
                    let addr = ((cur as u8) << 7)
                        | (((a >> 7) & 1) << 6)
                        | (((a >> 6) & 1) << 5)
                        | (((((a >> 5) & 1) != 0 || pol) as u8) << 4)
                        | (((a >> 4) & 1) << 3)
                        | (((b >> 7) & 1) << 2)
                        | ((aon as u8) << 1)
                        | bon as u8;
                    self.minimixer[addr as usize] & 8 != 0
                }
            };
            *px = if white { WHITE } else { BLACK };
        }
    }
}

/// Build a back-channel message: start bit, 3 unused bits, type, body,
/// trailer 200 (HM 90).  Sent MSB first, one bit per scan line.
pub fn encode_message(typ: u8, body: u16) -> u32 {
    (1 << 31) | ((typ as u32 & 15) << 24) | ((body as u32) << 8) | 0o200
}

/// The terminal's keyboard microcomputer.
struct Terminal {
    bit: bool,
    tx: VecDeque<bool>,
    kb: [u16; 4],
    kb_sent: [u16; 4],
    buttons: u16,
    buttons_sent: u16,
    dx: i32,
    dy: i32,
    rebroadcast: usize,
    boot_down: bool,
    boot_auto: u32,
    quiet: u32,
}

impl Terminal {
    fn new() -> Terminal {
        Terminal {
            bit: false,
            tx: VecDeque::new(),
            kb: [0xFFFF; 4],
            kb_sent: [0xFFFF; 4],
            buttons: 0xFFFF,
            buttons_sent: 0xFFFF,
            dx: 0,
            dy: 0,
            rebroadcast: 0,
            boot_down: false,
            boot_auto: 0,
            quiet: 0,
        }
    }

    fn send(&mut self, typ: u8, body: u16) {
        let m = encode_message(typ, body);
        self.tx.extend((0..32).rev().map(|k| m >> k & 1 != 0));
    }

    fn pick(&mut self) {
        for w in 0..4 {
            if self.kb[w] != self.kb_sent[w] {
                self.kb_sent[w] = self.kb[w];
                return self.send(1 + w as u8, self.kb[w]);
            }
        }
        if self.buttons != self.buttons_sent {
            self.buttons_sent = self.buttons;
            return self.send(5, self.buttons);
        }
        if self.dx != 0 || self.dy != 0 {
            let dx = self.dx.clamp(-127, 127);
            let dy = self.dy.clamp(-127, 127);
            self.dx -= dx;
            self.dy -= dy;
            return self.send(6, (((dx + 128) as u16) << 8) | (dy + 128) as u16);
        }
        // Nothing changed: keep reporting the state (HM 91).
        let i = self.rebroadcast;
        self.rebroadcast = (i + 1) % 5;
        if i < 4 {
            self.send(1 + i as u8, self.kb[i]);
        } else {
            self.send(5, self.buttons);
        }
    }

    /// Clock the next bit onto the back channel (once per scan line).
    fn next_line(&mut self) {
        if self.boot_auto > 0 {
            self.boot_auto -= 1;
            if self.boot_auto == 0 {
                self.set_boot(false);
            }
        }
        if self.boot_down {
            self.bit = true;
            return;
        }
        if self.quiet > 0 {
            self.quiet -= 1;
            self.bit = false;
            return;
        }
        if self.tx.is_empty() {
            self.pick();
        }
        self.bit = self.tx.pop_front().unwrap_or(false);
    }

    fn set_boot(&mut self, down: bool) {
        if down && !self.boot_down {
            self.tx.clear();
        }
        if !down && self.boot_down {
            // Let the decoder absorb the post-boot garbage (HM 106).
            self.quiet = 16;
        }
        self.boot_down = down;
    }
}

/// The display controller: DispY plus an optional DispM board.
pub struct Display {
    cfg: DisplayConfig,
    y: Board,
    m: Option<Board>,
    term: Terminal,
    fb: Framebuffer,
    /// With DispM: the colour monitor the DispY channels drive.
    colour: Option<Colour>,
    now: u64,
}

impl Default for Display {
    fn default() -> Self {
        Display::new()
    }
}

impl Display {
    /// DispY only, Alto-format terminal.
    pub fn new() -> Display {
        Display::with_config(DisplayConfig::default())
    }

    pub fn with_config(cfg: DisplayConfig) -> Display {
        let mut y = Board::new(Kind::Y, cfg.lf_monitor);
        if cfg.dispm {
            y.video = Video::Colour;
            y.set_offsets();
        }
        let m = if cfg.dispm { Some(Board::new(Kind::M, cfg.lf_monitor)) } else { None };
        let (w, h) = if cfg.lf_monitor { (1072, 860) } else { (656, 838) };
        let colour = if cfg.dispm { Some(Colour::new()) } else { None };
        Display { cfg, y, m, term: Terminal::new(), fb: Framebuffer::new(w, h), colour, now: 0 }
    }

    pub fn config(&self) -> DisplayConfig {
        self.cfg
    }

    /// The 7-wire terminal's picture: every unblanked scan line of the
    /// raster, both fields interleaved (Alto monitor: 656 x 838, of which
    /// AEmu's 606 x 808 bitmap is at x = 16*htab, y = 24).
    pub fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }

    /// The colour monitor's picture, when DispM is fitted.
    pub fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        self.colour.as_ref().map(|c| &c.fb)
    }

    /// Scan lines generated by the terminal's board.
    pub fn lines(&self) -> u64 {
        self.term_board().lines
    }

    fn term_board(&self) -> &Board {
        self.m.as_ref().unwrap_or(&self.y)
    }

    /// Press or release a host key (BOOT_KEY is the boot button).
    pub fn key(&mut self, key: Key, down: bool) {
        if key == BOOT_KEY {
            self.boot_button(down);
            return;
        }
        if let Some((w, b)) = alto_key(key) {
            self.set_alto_key(w, b, down);
        } else if let Some(m) = alto_keyboard::keyset_bit(key) {
            alto_keyboard::press(&mut self.term.buttons, m, down);
        }
    }

    /// Press or release the key at Alto keyboard word `word` (0-3 =
    /// 177034-177037) bit `bit` (0 = MSB).  The words are active low.
    pub fn set_alto_key(&mut self, word: usize, bit: u8, down: bool) {
        if word < 4 && bit < 16 {
            alto_keyboard::press(&mut self.term.kb[word], 0x8000 >> bit, down);
        }
    }

    /// Keyboard words as the terminal currently sees them (active low).
    pub fn keyboard_words(&self) -> [u16; 4] {
        self.term.kb
    }

    /// Release every key and button.
    pub fn release_all(&mut self) {
        self.term.kb = [0xFFFF; 4];
        self.term.buttons = 0xFFFF;
    }

    /// Accumulate mouse motion (pixels; +y is down).
    pub fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.term.dx = self.term.dx.saturating_add(dx);
        self.term.dy = self.term.dy.saturating_add(dy);
    }

    pub fn mouse_button(&mut self, b: MouseButton, down: bool) {
        alto_keyboard::press(&mut self.term.buttons, alto_keyboard::mouse_bit(b), down);
    }

    /// Make the terminal resend its whole state promptly.
    pub fn refresh(&mut self) {
        for w in 0..4 {
            self.term.kb_sent[w] = !self.term.kb[w];
        }
        self.term.buttons_sent = !self.term.buttons;
    }

    /// Hold the boot button down or let it up.
    pub fn boot_button(&mut self, down: bool) {
        self.term.boot_auto = 0;
        self.term.set_boot(down);
    }

    /// A single short push of the boot button (about 0.1 s).
    pub fn push_boot_button(&mut self) {
        self.term.set_boot(true);
        self.term.boot_auto = BOOT_PUSH_LINES;
    }

    /// The bit the back channel is presenting on this scan line.
    pub fn back_channel_bit(&self) -> bool {
        self.term.bit
    }

    pub fn debug_state(&self) -> String {
        let b = self.term_board();
        format!(
            "display running={} lines={} total={} vis={} shut={}/{} ht_wake={} wt={}:{} cur/next A={}/{} B={}/{} wp={}/{} clcb={:?}",
            b.running,
            b.lines,
            b.total_px,
            b.vis_px,
            b.shut_ht,
            b.shut_wt,
            b.ht_wake,
            b.wt_in_progress,
            b.wt_sub,
            b.ch[0].cur_wcb,
            b.ch[0].next_wcb,
            b.ch[1].cur_wcb,
            b.ch[1].next_wcb,
            b.ch[0].wp,
            b.ch[1].wp,
            b.clcb
        )
    }

    /// One HWindow on `board` (0 = DispY, 1 = DispM): finish the line that
    /// just ended, load the CLCB and start the next.
    fn epoch(&mut self, which: usize) {
        let term_is_m = self.m.is_some();
        let is_term = (which == 1) == term_is_m;
        let b = if which == 0 { &mut self.y } else { self.m.as_mut().unwrap() };
        let t = b.next_epoch_ps;
        b.next_epoch_ps = t + b.line_ps();
        b.lines += 1;
        if b.have_line && !b.shut_ht {
            if let Some(row) = b.row {
                match (is_term, self.colour.as_mut()) {
                    (true, _) => b.render(&mut self.fb, row),
                    (false, Some(c)) if which == 0 => b.render_colour(&c.maps, &mut c.fb, row),
                    (false, _) => {}
                }
            }
        }
        b.clcb = b.nlcb;
        b.line_start_ps = t;
        b.have_line = true;
        let vcw = b.clcb[0];
        let vsync = vcw & 2 != 0;
        let vblank = vcw & 4 != 0;
        if vsync {
            for c in b.ch.iter_mut() {
                c.wp = 0;
            }
            if !b.prev_vsync {
                b.last_vis_count = b.vis_count;
                b.vis_count = 0;
                b.parity = (vcw & 1) as usize;
                let fb = match (is_term, self.colour.as_mut()) {
                    (true, _) => Some(&mut self.fb),
                    (false, Some(c)) if which == 0 => Some(&mut c.fb),
                    (false, _) => None,
                };
                if let Some(fb) = fb {
                    fb.frames += 1;
                    let w = b.vis_px.max(16) as usize;
                    // 24Bit mode spends two pixel clocks on each picture pixel.
                    let w = if !is_term && Mixing::decode(b.clcb[5]) == Mixing::TrueColour { w / 2 } else { w };
                    let h = 2 * b.last_vis_count;
                    if h > 0 && (w != fb.width || h != fb.height) {
                        let frames = fb.frames;
                        *fb = Framebuffer::new(w, h);
                        fb.frames = frames;
                    }
                }
            }
        }
        b.prev_vsync = vsync;
        b.row = if !vsync && !vblank {
            let r = 2 * b.vis_count + b.parity;
            b.vis_count += 1;
            Some(r)
        } else {
            None
        };
        if is_term {
            self.term.next_line();
        }
        if !b.shut_ht {
            b.ht_wake = true;
        }
    }

    fn board_for(&mut self, tioa: u8) -> Option<&mut Board> {
        match tioa {
            0o370..=0o377 => Some(&mut self.y),
            0o360..=0o367 => self.m.as_mut(),
            _ => None,
        }
    }
}

impl Device for Display {
    fn input(&mut self, tioa: u8, now: u64) -> Option<u16> {
        self.tick(now);
        let data = (self.term.bit as u16) << 15;
        match tioa {
            0o370 => {
                let d = if self.m.is_none() { data } else { 0 };
                Some(d | self.y.muf_bit as u16)
            }
            0o360 if self.m.is_some() => Some(data | 0o40000),
            0o361 if self.m.is_some() => Some(MONITOR_STANDARD << 12),
            _ => None,
        }
    }

    fn output(&mut self, tioa: u8, v: u16, now: u64) -> bool {
        if !matches!(tioa, 0o360..=0o377) {
            return false;
        }
        self.tick(now);
        let now_ps = now * PS_PER_CYCLE;
        if let Some(c) = self.colour.as_mut() {
            match tioa {
                0o360 => {
                    if let Some(ps) = pixel_clock_ps(v) {
                        self.y.pixel_ps = ps;
                    }
                    return true;
                }
                0o361 => {
                    c.maps.mixer_cmd(v);
                    return true;
                }
                0o362 => {
                    c.maps.cmap_cmd(v);
                    return true;
                }
                0o365 => {
                    c.maps.bmap_cmd(v);
                    return true;
                }
                _ => {}
            }
        }
        let Some(b) = self.board_for(tioa) else { return false };
        match tioa & 7 {
            7 => b.statics(v),
            6 => {
                b.nlcb[(v >> 12) as usize] = v & 0o7777;
                b.ht_wake = false;
            }
            5 if b.kind == Kind::Y => b.ram_cmd(v, now_ps),
            4 => {
                if v & 2 != 0 {
                    b.ch[0].next_wcb = true;
                }
                if v & 4 != 0 && b.nch > 1 {
                    b.ch[1].next_wcb = true;
                }
            }
            3 => b.wt_flag(v),
            2 if b.kind == Kind::Y => b.minimixer[(v >> 8) as usize] = (v & 0xF) as u8,
            // Unused addresses (and the colour registers without DispM): ignored.
            _ => {}
        }
        true
    }

    fn wakeups(&self) -> u16 {
        let mut w = 0;
        let b = &self.y;
        if b.ht_wake && !b.shut_ht {
            w |= 1 << DHT;
        }
        if b.wt_wake(self.now) {
            w |= 1 << DWT;
        }
        if let Some(m) = &self.m {
            if m.ht_wake && !m.shut_ht {
                w |= 1 << AHT;
            }
            if m.wt_wake(self.now) {
                w |= 1 << AWT;
            }
        }
        w
    }

    fn subtask(&self, task: u8) -> Option<u8> {
        match task {
            DWT => Some(self.y.wt_sub),
            DHT => Some(0),
            AHT | AWT if self.m.is_some() => Some(0),
            _ => None,
        }
    }

    fn next(&mut self, task: u8, now: u64) {
        self.now = self.now.max(now);
        match task {
            DWT => self.y.wt_start(now),
            AWT => {
                if let Some(m) = self.m.as_mut() {
                    m.wt_start(now)
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, task: u8, now: u64) {
        match task {
            DWT => self.y.wt_block(now),
            AWT => {
                if let Some(m) = self.m.as_mut() {
                    m.wt_block(now)
                }
            }
            _ => {}
        }
    }

    fn iofetch(&mut self, task: u8, subtask: u8, words: &[u16; 16], _fault: bool, _now: u64) -> bool {
        match task {
            DWT => self.y.munch(subtask, words),
            AWT => match self.m.as_mut() {
                Some(m) => m.munch(subtask, words),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    fn tick(&mut self, now: u64) {
        self.now = self.now.max(now);
        let now_ps = now * PS_PER_CYCLE;
        while self.y.running && self.y.next_epoch_ps <= now_ps {
            self.epoch(0);
        }
        while self.m.as_ref().is_some_and(|m| m.running && m.next_epoch_ps <= now_ps) {
            self.epoch(1);
        }
    }

    fn next_event(&self) -> u64 {
        let mut e = self.y.next_event(self.now);
        if let Some(m) = &self.m {
            e = e.min(m.next_event(self.now));
        }
        e
    }

    fn reset(&mut self) {
        self.y.reset();
        if let Some(m) = self.m.as_mut() {
            m.reset();
        }
    }

    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const STATICS: u8 = 0o377;
    const NLCB: u8 = 0o376;
    const HRAM: u8 = 0o375;
    const DHTFLAG: u8 = 0o374;
    const DWTFLAG: u8 = 0o373;
    const MINIMIXER: u8 = 0o372;
    const STATUS: u8 = 0o370;

    /// Load the HRam as InitHRam does for the Alto monitor
    /// (A/DisplayAux.mc 92-144, A/DisplayDefs.mc 315).
    fn init_hram(d: &mut Display, now: u64, total: u16, vis: u16, front: u16, sync: u16) {
        d.output(HRAM, 0o60000, now);
        d.output(HRAM, 0o60000, now);
        let groups = [
            ((sync - 2) / 2, 6),
            ((total - vis - front - sync) / 2, 2),
            ((vis + front - total / 2) / 2, 0),
            (sync / 2, 1),
            ((total / 2 - front - sync) / 2, 0),
            (front / 2, 2),
            (1, 6),
        ];
        for (n, v) in groups {
            for _ in 0..n {
                d.output(HRAM, v, now);
            }
        }
        d.output(HRAM, 0o140000, now);
    }

    /// The identity MiniMixer of JLoadMiniMixer (A/DisplayMain.mc 619-629).
    fn init_minimixer(d: &mut Display, now: u64) {
        for a in 0..256u16 {
            let black = ((a & 0x80 != 0) || (a & 0x40 != 0)) ^ (a & 0x10 != 0);
            d.output(MINIMIXER, (a << 8) | if black { 0 } else { 0o17 }, now);
        }
    }

    fn next_epoch(d: &Display) -> u64 {
        d.term_board().next_epoch_ps.div_ceil(PS_PER_CYCLE)
    }

    #[test]
    fn hram_geometry_and_line_rate() {
        let mut d = Display::new();
        assert!(!d.y.running, "no lines until the HRam is released");
        init_hram(&mut d, 0, 760, 656, 14, 70);
        assert_eq!(d.y.total_px, 760);
        assert_eq!(d.y.vis_px, 656);
        // ~38.1 us per line: 875 lines per 1/30 s.
        let ns = d.y.line_ps() / 1000;
        assert!((38_000..38_200).contains(&ns), "{ns}");
        let mut d2 = Display::with_config(DisplayConfig { dispm: false, lf_monitor: true });
        init_hram(&mut d2, 0, 1440, 1072, 10, 336);
        assert_eq!((d2.y.total_px, d2.y.vis_px), (1440, 1072));
    }

    #[test]
    fn dht_wakes_once_per_line_until_nlcb_output() {
        let mut d = Display::new();
        init_hram(&mut d, 0, 760, 656, 14, 70);
        d.output(STATICS, 0, 0);
        let e = next_epoch(&d);
        d.tick(e - 1);
        assert_eq!(d.wakeups() & (1 << DHT), 0);
        d.tick(e);
        assert_ne!(d.wakeups() & (1 << DHT), 0);
        d.output(NLCB, 0o010377, e + 1);
        assert_eq!(d.wakeups() & (1 << DHT), 0);
        let e2 = next_epoch(&d);
        assert!((e2 - e).abs_diff(595) <= 1, "{}", e2 - e);
        d.tick(e2);
        assert_ne!(d.wakeups() & (1 << DHT), 0);
        // DHTShutUp masks it.
        d.output(STATICS, 1, e2);
        assert_eq!(d.wakeups() & (1 << DHT), 0);
    }

    /// Drive one channel the way DHT and DWT do and check the picture.
    #[test]
    fn dwt_fetches_and_line_renders() {
        let mut d = Display::new();
        init_hram(&mut d, 0, 760, 656, 14, 70);
        init_minimixer(&mut d, 0);
        d.output(STATICS, 0, 0);
        let mut now = next_epoch(&d);
        d.tick(now);
        // Visible line, full-res 1-bit, left margin for htab 1, 2 words.
        d.output(NLCB, 0, now); // VCW: no blank
        d.output(NLCB, 0o010000 | ((0o10000 - (36 + 16)) & 0o7777), now);
        d.output(NLCB, 0o20000 | (((32 + 254) as u16) ^ 0o7777), now);
        d.output(NLCB, 0o30000 | 2, now); // FIFO pointer: word 2 of munch 0
        d.output(NLCB, 0o40000 | 0o61, now);
        d.output(DHTFLAG, 2, now);
        assert_ne!(d.wakeups() & (1 << DWT), 0);
        // DWTRefill: Output 1 then Block.
        d.next(DWT, now);
        assert_eq!(d.subtask(DWT), Some(0));
        assert_eq!(d.wakeups() & (1 << DWT), 0);
        d.output(DWTFLAG, 1, now + 1);
        d.block(DWT, now + 1);
        now += 2;
        d.tick(now);
        assert_eq!(d.wakeups() & (1 << DWT), 0, "spacing counter");
        now = d.next_event();
        d.tick(now);
        assert_ne!(d.wakeups() & (1 << DWT), 0);
        d.next(DWT, now);
        let mut m = [0u16; 16];
        m[2] = 0xF000;
        m[3] = 0x0001;
        d.iofetch(DWT, 0, &m, false, now);
        d.output(DWTFLAG, 0o20, now + 1);
        d.block(DWT, now + 1);
        // End of the line's munches: Output 0 clears CurWCB.
        now = d.next_event();
        d.tick(now);
        d.next(DWT, now);
        d.output(DWTFLAG, 0, now + 1);
        d.block(DWT, now + 1);
        now += 20;
        d.tick(now);
        assert_eq!(d.wakeups() & (1 << DWT), 0);
        // Next line shows the data; the one after renders it.
        let e = next_epoch(&d);
        d.tick(e);
        d.output(NLCB, 0o010377, e);
        let e = next_epoch(&d);
        d.tick(e);
        let fb = d.framebuffer();
        let row = &fb.pixels[2 * fb.width..3 * fb.width];
        assert_eq!(row[15], WHITE);
        for x in 16..20 {
            assert_eq!(row[x], BLACK, "x={x}");
        }
        assert_eq!(row[20], WHITE);
        assert_eq!(row[47], BLACK);
        assert_eq!(row[48], WHITE);
    }

    /// Port of ReadTerminal (A/DisplayAux.mc 178-288) storing into `mem`.
    #[derive(Default)]
    struct Decoder {
        hi: u16,
        lo: u16,
        boot_timer: u16,
        mem: HashMap<u16, u16>,
    }

    impl Decoder {
        fn sample(&mut self, input: u16) {
            let t = self.lo;
            if self.hi & 0o200 == 0 {
                self.lo = (t << 1) | (input >> 15);
                self.hi = (self.hi << 1) | (t >> 15);
                return;
            }
            self.lo = t;
            if input & 0x8000 == 0 {
                // MsgMalformed
                let booting = (self.hi as i16) < 0;
                self.hi = 0;
                if !booting {
                    self.lo = 0;
                } else {
                    self.lo = 0x8000;
                    if self.boot_timer < 200 {
                        self.boot_timer = 0;
                    }
                }
                return;
            }
            if (self.hi as i16) < 0 {
                self.boot_timer = self.boot_timer.saturating_add(1);
                self.hi = 0xFFFF;
                return;
            }
            let typ = self.hi & 15;
            self.hi = 0;
            match typ {
                1..=4 => {
                    self.mem.insert(0o177033 + typ, t);
                }
                5 => {
                    self.mem.insert(0o177033, t);
                    self.mem.insert(0o177030, t);
                }
                6 => {
                    let x = self.mem.entry(0o424).or_insert(0);
                    *x = x.wrapping_add((t >> 8).wrapping_sub(0o200));
                    let y = self.mem.entry(0o425).or_insert(0);
                    *y = y.wrapping_add((t & 0xFF).wrapping_sub(0o200));
                }
                0o17 => {
                    self.boot_timer = 1;
                    self.hi = 0xFFFF;
                }
                _ => {}
            }
            self.lo = 0;
        }
    }

    fn run_lines(d: &mut Display, dec: &mut Decoder, n: usize) {
        for _ in 0..n {
            let e = next_epoch(d);
            d.tick(e);
            let v = d.input(STATUS, e).unwrap();
            dec.sample(v);
        }
    }

    #[test]
    fn message_encoding() {
        let m = encode_message(1, 0o123456);
        assert_eq!(m >> 31, 1);
        assert_eq!((m >> 24) & 0o17, 1);
        assert_eq!((m >> 8) & 0xFFFF, 0o123456);
        assert_eq!(m & 0xFF, 0o200);
    }

    #[test]
    fn keyboard_mouse_and_boot_over_back_channel() {
        let mut d = Display::new();
        init_hram(&mut d, 0, 760, 656, 14, 70);
        let mut dec = Decoder::default();
        run_lines(&mut d, &mut dec, 400);
        assert_eq!(dec.mem.get(&0o177034), Some(&0xFFFF));
        assert_eq!(dec.mem.get(&0o177037), Some(&0xFFFF));
        d.key(Key::A, true);
        run_lines(&mut d, &mut dec, 70);
        assert_eq!(dec.mem.get(&0o177035), Some(&!(0x8000 >> 5)));
        d.key(Key::A, false);
        d.mouse_button(MouseButton::Left, true);
        d.mouse_move(5, -3);
        run_lines(&mut d, &mut dec, 200);
        assert_eq!(dec.mem.get(&0o177035), Some(&0xFFFF));
        assert_eq!(dec.mem.get(&0o177030), Some(&0xFFFB));
        assert_eq!(dec.mem.get(&0o177033), Some(&0xFFFB));
        assert_eq!(dec.mem.get(&0o424), Some(&5));
        assert_eq!(dec.mem.get(&0o425), Some(&0xFFFD));
        // Boot: held ~300 lines, timer reflects the push; messages resume.
        d.boot_button(true);
        run_lines(&mut d, &mut dec, 330);
        assert!((dec.hi as i16) < 0);
        d.boot_button(false);
        run_lines(&mut d, &mut dec, 40);
        assert!(dec.boot_timer >= 200 && dec.boot_timer < 330, "{}", dec.boot_timer);
        d.key(Key::Space, true);
        run_lines(&mut d, &mut dec, 100);
        assert_eq!(dec.mem.get(&0o177037), Some(&!(0x8000 >> 9)));
    }

    #[test]
    fn keyset_paddles_reach_177030_over_the_back_channel() {
        let mut d = Display::new();
        init_hram(&mut d, 0, 760, 656, 14, 70);
        let mut dec = Decoder::default();
        run_lines(&mut d, &mut dec, 400);
        d.key(Key::F5, true);
        d.key(Key::F7, true);
        run_lines(&mut d, &mut dec, 200);
        assert_eq!(dec.mem.get(&0o177030), Some(&(!0o200 & !0o40)));
        d.key(Key::F7, false);
        run_lines(&mut d, &mut dec, 200);
        assert_eq!(dec.mem.get(&0o177030), Some(&!0o200));
    }

    #[test]
    fn statics_muffler_and_dispm_presence() {
        let mut d = Display::with_config(DisplayConfig { dispm: false, lf_monitor: true });
        assert_eq!(d.input(0o360, 0), None);
        d.output(STATICS, 0o106 << 8, 0);
        assert_eq!(d.input(STATUS, 0).unwrap() & 1, 1);
        let mut m = Display::with_config(DisplayConfig { dispm: true, lf_monitor: false });
        assert_ne!(m.input(0o360, 0).unwrap(), 0);
        m.output(STATICS, 0o106 << 8, 0);
        assert_eq!(m.input(STATUS, 0).unwrap() & 1, 0);
        // DispM runs its own lines and wakes AHT once TStatics enables it.
        m.output(0o367, 0, 0);
        let e = next_epoch(&m);
        m.tick(e);
        assert_ne!(m.wakeups() & (1 << AHT), 0);
        assert_eq!(m.wakeups() & (1 << DHT), 0);
        m.output(0o366, 0o010377, e);
        assert_eq!(m.wakeups() & (1 << AHT), 0);
    }

    #[test]
    fn field_counting_and_resize() {
        let mut d = Display::new();
        init_hram(&mut d, 0, 760, 656, 14, 70);
        d.output(STATICS, 0, 0);
        // Two fields of 10 VSync lines then 20 visible lines.
        for f in 0..3 {
            for i in 0..30 {
                let e = next_epoch(&d);
                d.tick(e);
                let vcw = if i < 10 { 6 } else { 0 } | (f & 1);
                d.output(NLCB, vcw, e);
            }
        }
        assert!(d.framebuffer().frames >= 2);
        assert_eq!(d.framebuffer().height, 40);
        assert_eq!(d.framebuffer().width, 656);
    }

    const PIXELCLK: u8 = 0o360;
    const MIXER: u8 = 0o361;
    const CMAP: u8 = 0o362;
    const BMAP: u8 = 0o365;

    fn colour_display() -> Display {
        Display::with_config(DisplayConfig { dispm: true, lf_monitor: false })
    }

    /// Load Mixer words the way C's ProcessAMap does: grab, load the
    /// address (low half), write low then high halves, release.
    fn load_mixer(d: &mut Display, entries: &[(u16, u32)]) {
        for &(a, rgb) in entries {
            let (r, g, b) = ((rgb >> 16) as u16 & 0xFF, (rgb >> 8) as u16 & 0xFF, rgb as u16 & 0xFF);
            d.output(MIXER, 0o60000 | (a << 1), 0);
            d.output(MIXER, 0o60000 | (a << 1), 0);
            d.output(MIXER, ((r & 0xF) << 8) | b, 0);
            d.output(MIXER, (g << 4) | (r >> 4), 0);
        }
        d.output(MIXER, 0o140000, 0);
    }

    fn load_map(d: &mut Display, tioa: u8, entries: &[(u16, u16)]) {
        for &(a, v) in entries {
            d.output(tioa, 0o60000 | a, 0);
            d.output(tioa, 0o60000 | a, 0);
            d.output(tioa, v, 0);
        }
        d.output(tioa, 0o140000, 0);
    }

    /// NLCB words for channel `c` starting at the left edge of the picture
    /// with `width` pixels (the colour margin rule, HM 61-68).
    fn colour_channel(b: &mut Board, c: usize, width: i64, scan: u16) {
        let base = 1 + 8 * c;
        let marg = -b.marg_off;
        b.clcb[base] = ((0x1000 - marg) & 0xFFF) as u16;
        b.clcb[base + 1] = ((0x1000 - (width + 255)) & 0xFFF) as u16;
        b.clcb[base + 2] = 0;
        b.clcb[base + 3] = scan;
    }

    #[test]
    fn a_mixer_word_loads_as_two_halves_and_reads_back_as_red_green_blue() {
        let mut d = colour_display();
        load_mixer(&mut d, &[(5, 0x123456), (6, 0xABCDEF)]);
        let maps = &d.colour.as_ref().unwrap().maps;
        assert_eq!(maps.mixer_rgb(5), (0x12, 0x34, 0x56));
        assert_eq!(maps.mixer_rgb(6), (0xAB, 0xCD, 0xEF));
        assert!(!maps.mixer_port.held, "released to the video system");
    }

    #[test]
    fn the_pixel_clock_sets_the_colour_line_rate_and_the_monitor_reads_standard() {
        let mut d = colour_display();
        // Cedar's 525-line clock: M = 130B, D = 14B, 11.95 MHz.
        d.output(PIXELCLK, (0o130 << 4) | 0o14, 0);
        assert_eq!(d.y.pixel_ps, 83_660);
        assert_eq!(d.input(0o361, 0).map(|v| v >> 12), Some(0o17));
        // Without DispM the register is not there.
        let mut mono = Display::new();
        mono.output(PIXELCLK, (0o130 << 4) | 0o14, 0);
        assert_eq!(mono.y.pixel_ps, ALTO_PIXEL_PS);
    }

    #[test]
    fn a6b4_items_address_the_mixer_with_six_bits_of_a_and_four_of_b() {
        let mut d = colour_display();
        // Cedar SetColor for 4-bit A and B: index = A << 6 | B.
        load_mixer(&mut d, &[(0o1 << 6 | 0xF, 0xFF0000), (0o2 << 6, 0x00FF00)]);
        let y = &mut d.y;
        colour_channel(y, 0, 4, 4 | (3 << 4));
        colour_channel(y, 1, 4, 4 | (3 << 4));
        y.clcb[5] = 0; // A6B4, B into the Mixer
        y.ch[0].fifo[0] = 0x1200;
        y.ch[1].fifo[0] = 0xF000;
        let c = d.colour.as_mut().unwrap();
        d.y.render_colour(&c.maps, &mut c.fb, 3);
        assert_eq!(&c.fb.pixels[3 * 640..3 * 640 + 3], &[0xFF0000, 0x00FF00, 0]);
    }

    #[test]
    fn a_bypassed_b_channel_ors_the_bmap_into_blue() {
        let mut d = colour_display();
        load_mixer(&mut d, &[(0x80 << 2, 0x400000)]);
        load_map(&mut d, BMAP, &[(0x30, 0x07)]);
        let y = &mut d.y;
        colour_channel(y, 0, 1, 8 | (3 << 4));
        colour_channel(y, 1, 1, 8 | (3 << 4));
        y.clcb[5] = 0o3; // A8B2, BBypass
        y.ch[0].fifo[0] = 0x8000;
        y.ch[1].fifo[0] = 0x3000;
        let c = d.colour.as_mut().unwrap();
        d.y.render_colour(&c.maps, &mut c.fb, 0);
        assert_eq!(c.fb.pixels[0], 0x400007);
    }

    #[test]
    fn twenty_four_bit_mode_takes_red_and_green_from_a_and_blue_from_b() {
        let mut d = colour_display();
        // Cedar SetR: AMap index = red << 2; SetG/SetB fill the CMap/BMap.
        load_mixer(&mut d, &[(0x11 << 2, 0x110000), (0x33 << 2, 0x330000)]);
        load_map(&mut d, CMAP, &[(0x22, 0x22), (0x44, 0x44)]);
        load_map(&mut d, BMAP, &[(0x55, 0x55), (0x66, 0x66)]);
        let y = &mut d.y;
        colour_channel(y, 0, 4, 8 | (3 << 4));
        colour_channel(y, 1, 4, 8 | (2 << 4));
        y.clcb[5] = 0o12; // 24Bit | BBypass
        y.ch[0].fifo[0] = 0x1122;
        y.ch[0].fifo[1] = 0x3344;
        y.ch[1].fifo[0] = 0x5566;
        let c = d.colour.as_mut().unwrap();
        d.y.render_colour(&c.maps, &mut c.fb, 0);
        assert_eq!(&c.fb.pixels[..3], &[0x112255, 0x334466, 0]);
    }

    #[test]
    fn with_dispm_a_field_on_dispy_shows_on_the_colour_monitor_not_the_terminal() {
        let mut d = colour_display();
        load_mixer(&mut d, &[(0x80 << 2, 0x0000FF)]);
        init_hram(&mut d, 0, 760, 656, 14, 70);
        d.output(STATICS, 0, 0);
        let marg = -d.y.marg_off;
        d.output(NLCB, 0, 0);
        d.output(NLCB, 0o010000 | ((0x1000 - marg) & 0xFFF) as u16, 0);
        d.output(NLCB, 0o020000 | ((0x1000 - (1 + 255)) & 0xFFF) as u16, 0);
        d.output(NLCB, 0o030000, 0);
        d.output(NLCB, 0o040000 | 8 | (3 << 4), 0);
        d.output(NLCB, 0o050000 | 0o5, 0); // A8B2, B off
        d.y.ch[0].fifo[0] = 0x8000;
        // The first epoch loads the line, the second draws it.
        for _ in 0..2 {
            let e = d.y.next_epoch_ps.div_ceil(PS_PER_CYCLE);
            d.tick(e);
        }
        assert_eq!(d.colour_framebuffer().map(|fb| fb.pixels[0]), Some(0x0000FF));
        assert!(d.framebuffer().pixels.iter().all(|&p| p == d.framebuffer().pixels[0]), "terminal untouched");
    }
}
