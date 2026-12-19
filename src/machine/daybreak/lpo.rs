//! The laser printing option (LPO) and the scanner/printer option (SPO,
//! "PPO" in the sources): a parallel port board at IOP ports 4000h-400Dh
//! that moves data with the 80186's DMA channel 1.
//!
//! Derived from mesa-archive `APilot/15.0.1`: `DoveMicrocode/.../PPOHDFce.asm`
//! and `PPOHndlr.asm` (the IOP handler) and `DukeDiagMicrocode/.../MoonPPO.asm`
//! (the boot diagnostics, whose loopback and fault tests fix the behaviour
//! of the maintenance, data and status registers).
//!
//! What the host sends to a printer port goes to a Xerox 4045 Laser CP
//! ([`Laser4045`]), the printer ViewPoint's Local Laser Printing drives.
//! The SPO's second port, in scanner mode, talks to a 7650 Pro Imager
//! ([`ProImager`]).
//!
//! **Input.**  While the board is on in an input mode it strobes the next
//! byte from the device into the data register, which then reads as full
//! (board status bit 1 clear) and asks for DMA until the host reads it.
//! A scanner's video comes a line at a time: once the host has the line's
//! last byte the scanner's ScanLineSync turns the board off ("auto off":
//! the command register still says on, the board status says off) and
//! interrupts, which the IOP handler takes as the end of the scan line.

use super::proimager::ProImager;
use crate::host::print::laser4045::Laser4045;
use std::collections::VecDeque;
use std::io::Write;

pub const BASE: u16 = 0x4000;

const CFG_MAINT: u16 = 0x0020;
const CFG_INT: u16 = 0x0040;
const CFG_DMA: u16 = 0x0080;
const CFG_IN: u16 = 0x0100;
const CFG_CONTROL: u16 = 0x0200;
const CFG_BYTE: u16 = 0x0400;
const CFG_SCAN: u16 = 0x4000;
const CFG_PORT1: u16 = 0x8000;

const CMD_NOT_RESET: u16 = 0x0001;
const CMD_NOT_CLEAR_INT: u16 = 0x0002;
const CMD_ON: u16 = 0x0008;
const CMD_DEVICE_RESET: u16 = 0x0080;

/// Port status: Attention from a scanner (active low).
const PS_ATTENTION: u16 = 0x0100;
const PS_SCNR_NOT_CONNECTED: u16 = 0x0020;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    None,
    Lpo,
    Spo,
}

pub struct Lpo {
    pub kind: Kind,
    config: u16,
    command: u16,
    intr_select: u8,
    data: u16,
    maint: u8,
    prom_error: bool,
    irq: bool,
    /// Bytes the device on each port has sent towards the host.
    pub input: [VecDeque<u8>; 2],
    /// The input byte(s) strobed into the data register, not yet read.
    rx: Option<u16>,
    /// The scanner on the SPO's port 1.
    pub scanner: Option<ProImager>,
    /// Attention as last seen, for the interrupt on its leading edge.
    attention: bool,
    /// ScanLineSync has turned the board off until the next command.
    auto_off: bool,
    /// A scan line has ended, and the next waits until the host has
    /// turned the board off and on again for its next transfer (it clears
    /// the interrupt with the board's command still on).
    line_gap: bool,
    /// The 4045 Laser CP on each printer port, once the host sends it data.
    pub printer: [Option<Laser4045>; 2],
    log: Option<std::fs::File>,
}

impl Lpo {
    pub fn new(kind: Kind) -> Lpo {
        let log = std::env::var_os("DUNNOCK_LPO_LOG").and_then(|p| std::fs::File::create(p).ok());
        let scanner = (kind == Kind::Spo).then(ProImager::new);
        Lpo { kind, config: 0, command: 0, intr_select: 0, data: 0, maint: 0, prom_error: false, irq: false, input: Default::default(), rx: None, scanner, attention: false, auto_off: false, line_gap: false, printer: Default::default(), log }
    }

    pub fn handles(port: u16) -> bool {
        (BASE..BASE + 0x10).contains(&port)
    }

    fn on(&self) -> bool {
        self.command & CMD_ON != 0 && !self.auto_off
    }

    fn port(&self) -> usize {
        (self.kind == Kind::Spo && self.config & CFG_PORT1 != 0) as usize
    }

    /// The option interrupt lines (a mask over the options 8259's inputs)
    /// the board is driving.
    pub fn irq_lines(&self) -> u8 {
        if self.irq && self.config & CFG_INT != 0 {
            self.intr_select
        } else {
            0
        }
    }

    /// True while the board asks DMA channel 1 for a transfer: on output
    /// whenever it is on, on input while the data register holds a byte
    /// (the handler's InputOneByte collects a strobed byte with the board
    /// off).
    pub fn dma_request(&mut self) -> bool {
        if self.kind == Kind::None || self.config & (CFG_DMA | CFG_MAINT) != CFG_DMA || self.prom_error {
            return false;
        }
        if self.config & CFG_IN == 0 {
            return self.on();
        }
        self.strobe();
        self.rx.is_some()
    }

    fn input_mode(&self) -> bool {
        self.config & (CFG_IN | CFG_MAINT) == CFG_IN
    }

    /// The scanner, when the selected port is the one it is on.
    fn scanner_port(&mut self) -> Option<&mut ProImager> {
        if self.port() == 1 && self.config & CFG_SCAN != 0 {
            self.scanner.as_mut()
        } else {
            None
        }
    }

    /// While on in an input mode, strobe the device's next byte (or word)
    /// into an empty data register.
    fn strobe(&mut self) {
        if !self.on() || !self.input_mode() || self.rx.is_some() || self.prom_error {
            return;
        }
        let word = self.config & CFG_BYTE == 0;
        let p = self.port();
        let control = self.config & CFG_CONTROL != 0;
        if !control && self.line_gap && self.scanner_port().is_some() {
            return;
        }
        let next = |l: &mut Lpo| -> Option<u8> {
            match l.scanner_port() {
                Some(s) if control => s.take(),
                Some(s) => s.take_video(),
                None => l.input[p].pop_front(),
            }
        };
        let Some(lo) = next(self) else {
            if !control && self.scanner_port().is_some_and(|s| s.end_of_line()) {
                self.auto_off = true;
                self.line_gap = true;
                if self.config & CFG_INT != 0 {
                    self.irq = true;
                }
            }
            return;
        };
        let hi = if word { next(self).unwrap_or(0) } else { 0 };
        self.rx = Some(lo as u16 | (hi as u16) << 8);
        self.note_attention();
    }

    /// The board interrupts when a scanner raises Attention, in scanner
    /// mode with interrupts enabled.
    fn note_attention(&mut self) {
        let a = self.scanner.as_ref().is_some_and(|s| s.attention());
        if a && !self.attention && self.config & (CFG_SCAN | CFG_INT | CFG_PORT1) == CFG_SCAN | CFG_INT | CFG_PORT1 {
            self.irq = true;
        }
        self.attention = a;
    }

    /// Advance the devices by `clocks` IOP clocks.
    pub fn tick(&mut self, clocks: u64) {
        if let Some(s) = &mut self.scanner {
            s.tick(clocks);
            self.note_attention();
        }
    }

    /// A configuration the board's state-machine PROM has no entry for:
    /// the LPO has no scanner port, and the SPO cannot read from a printer.
    fn check_prom(&mut self) {
        if !self.on() {
            return;
        }
        let bad = match self.kind {
            Kind::Lpo => self.config & (CFG_SCAN | CFG_PORT1) != 0,
            Kind::Spo => self.config & CFG_IN != 0 && self.config & CFG_SCAN == 0,
            Kind::None => false,
        };
        if bad {
            self.prom_error = true;
            self.irq = true;
        }
    }

    pub fn read(&mut self, port: u16, word: bool) -> u16 {
        let v = self.read_inner(port, word);
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "R{} {:04x} -> {:04x}", if word { 'w' } else { 'b' }, port, v);
        }
        v
    }

    fn read_inner(&mut self, port: u16, word: bool) -> u16 {
        if self.kind == Kind::None {
            return 0xffff;
        }
        let v = match (port - BASE) & 0xe {
            0x0 => self.config,
            0x2 => self.command,
            0x4 => {
                // Values the VP 2.0 boot diagnostics accept in maintenance
                // mode: 7EF2 (printer ready) or 7FF6 (lines floating).
                // Bit 15 low = board installed; fault and acknowledge
                // inactive, select high.
                let mut s = 0x2ef2;
                if self.config & CFG_IN == 0 {
                    s |= 0x1000;
                }
                if self.config & CFG_CONTROL == 0 {
                    s |= 0x4000;
                }
                // Port 1 with a scanner on it reads as the head's scanner
                // status record (BiParallelPortIOFaceDove): bit 5 is
                // scnrNotConnected, so it goes low, while scnrOn (bit 10)
                // and portReady (bit 4) stay high.
                if self.port() == 1 && self.scanner.is_some() {
                    s &= !PS_SCNR_NOT_CONNECTED;
                }
                // The scanner's Attention line (active low).
                if let Some(sc) = self.scanner_port() {
                    if !sc.attention() {
                        s |= PS_ATTENTION;
                    }
                }
                s
            }
            0x6 => {
                let maint = self.config & CFG_MAINT != 0;
                let mut s = 0x0400;
                if self.on() {
                    // State-machine bits: non-zero while the board is on.
                    s |= 0x0020;
                }
                if self.dma_request() || (maint && self.on()) {
                    s |= 0x0001;
                }
                if !maint && self.rx.is_none() {
                    s |= 0x0002;
                }
                if self.irq {
                    s |= 0x0008;
                }
                if self.kind == Kind::Spo {
                    s |= 0x0800;
                }
                if self.prom_error {
                    // State ID F: the PROM error state.
                    s |= 0x20f0;
                }
                s
            }
            0x8 => self.intr_select as u16,
            0xa => {
                if self.input_mode() {
                    self.strobe();
                    if let Some(v) = self.rx.take() {
                        self.data = v;
                    }
                    let v = self.data;
                    self.strobe();
                    if word { v } else { v & 0xff }
                } else {
                    self.data
                }
            }
            0xc => self.maint as u16,
            _ => 0xffff,
        };
        if port & 1 != 0 {
            v >> 8
        } else {
            v
        }
    }

    pub fn write(&mut self, port: u16, v: u16, word: bool) {
        if let Some(f) = &mut self.log {
            let _ = writeln!(f, "W{} {:04x} <- {:04x}", if word { 'w' } else { 'b' }, port, v);
        }
        if self.kind == Kind::None {
            return;
        }
        match (port - BASE) & 0xe {
            0x0 => {
                self.config = if word { v } else { (self.config & 0xff00) | (v & 0xff) };
                self.check_prom();
                self.strobe();
            }
            0x2 => {
                self.command = v & 0xff;
                self.auto_off = false;
                if v & CMD_ON == 0 {
                    self.line_gap = false;
                }
                if v & CMD_NOT_RESET == 0 {
                    self.prom_error = false;
                    self.rx = None;
                    if self.kind == Kind::Lpo {
                        self.intr_select = 0;
                    }
                }
                if v & CMD_NOT_CLEAR_INT == 0 {
                    self.irq = false;
                }
                if v & CMD_DEVICE_RESET != 0 && self.port() == 1 {
                    if let Some(s) = &mut self.scanner {
                        s.reset();
                    }
                    self.note_attention();
                }
                self.check_prom();
                self.strobe();
            }
            0x8 => self.intr_select = v as u8,
            0xa => {
                self.data = if word { v } else { (self.data & 0xff00) | (v & 0xff) };
                // The maintenance register shows the byte lane last driven.
                self.maint = if word { (v >> 8) as u8 } else { v as u8 };
                // Control bytes for the scanner.
                if self.on() && self.config & (CFG_MAINT | CFG_IN | CFG_CONTROL) == CFG_CONTROL && self.scanner_port().is_some() {
                    let bytes = v.to_le_bytes();
                    for &b in &bytes[..if word { 2 } else { 1 }] {
                        if let Some(p) = self.scanner.as_mut().and_then(|s| s.receive(b)) {
                            let unknown = self.scanner.as_mut().is_some_and(|s| !std::mem::take(&mut s.unknown).is_empty());
                            if let Some(f) = &mut self.log {
                                let _ = writeln!(f, "scanner <- {}{}", p.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "), if unknown { "  (not understood)" } else { "" });
                            }
                        }
                    }
                    return;
                }
                // Video for the scanner's loopback.
                if self.on() && self.config & (CFG_MAINT | CFG_IN | CFG_CONTROL) == 0 {
                    let bytes = v.to_le_bytes();
                    if let Some(s) = self.scanner_port() {
                        s.put_video(&bytes[..if word { 2 } else { 1 }]);
                        return;
                    }
                }
                // Output to a printer (not to a scanner) goes out low byte
                // first.
                if self.on() && self.config & (CFG_MAINT | CFG_IN | CFG_SCAN) == 0 {
                    let p = self.port();
                    let bytes = v.to_le_bytes();
                    let bytes = &bytes[..if word { 2 } else { 1 }];
                    if let Some(f) = &mut self.log {
                        let _ = writeln!(f, "{} {} {}", p, if self.config & CFG_CONTROL != 0 { "C" } else { "D" }, bytes.iter().map(|b| format!("{b:02x}")).collect::<String>());
                    }
                    let kind = self.kind;
                    self.printer[p].get_or_insert_with(|| Laser4045::new(if kind == Kind::Spo && p == 1 { "4045 Laser CP (SPO port 2)" } else { "4045 Laser CP" })).write(bytes);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_up(l: &mut Lpo, cfg: u16) {
        l.write(BASE, cfg, true);
        l.write(BASE + 2, 0, true);
        l.write(BASE + 2, 3, true);
        l.write(BASE, cfg, true);
    }

    #[test]
    fn the_maintenance_register_loops_each_byte_lane_back() {
        let mut l = Lpo::new(Kind::Lpo);
        set_up(&mut l, 0x0026);
        l.write(BASE + 2, 0x0b, false);
        l.write(BASE + 0xa, 0x4142, false);
        assert_eq!(l.read(BASE + 0xc, false), 0x42);
        l.write(BASE + 0xa, 0x4142, true);
        assert_eq!(l.read(BASE + 0xc, false), 0x41);
        assert!(l.printer[0].is_none());
    }

    #[test]
    fn data_reaches_the_4045_low_byte_first() {
        let mut l = Lpo::new(Kind::Lpo);
        set_up(&mut l, 0x0046);
        l.write(BASE + 2, 0x0b, false);
        // ESC + 01, one word of pixels, end of line, print the page.
        for w in [0x2b1b, 0x0c01, 0xbbaa, 0x4606, 0x0100] {
            l.write(BASE + 0xa, w, true);
        }
        let job = l.printer[0].as_mut().unwrap().take_jobs().pop().unwrap();
        match &job.pages[0] {
            crate::host::print::Page::Raster { width, height, bits, .. } => assert_eq!((*width, *height, bits.as_slice()), (16, 1, [0xaa, 0xbb].as_slice())),
            _ => panic!(),
        }
    }

    #[test]
    fn an_impossible_mode_raises_the_option_interrupt() {
        let mut l = Lpo::new(Kind::Lpo);
        set_up(&mut l, 0x0046);
        l.write(BASE + 8, 2, false);
        l.write(BASE + 2, 0x0b, false);
        assert_eq!(l.irq_lines(), 0);
        l.write(BASE, 0x4046, true);
        assert_eq!(l.irq_lines(), 2);
        set_up(&mut l, 0x0046);
        assert_eq!(l.irq_lines(), 0);
    }

    #[test]
    fn the_spo_reads_its_data_register_back_and_is_told_apart() {
        let mut l = Lpo::new(Kind::Spo);
        set_up(&mut l, 0xc026);
        set_up(&mut l, 0xc126);
        l.write(BASE + 0xa, 0xa5a5, true);
        l.write(BASE + 2, 0x0b, false);
        l.write(BASE + 2, 0x03, false);
        assert_eq!(l.read(BASE + 0xa, true), 0xa5a5);
        assert_eq!(l.read(BASE + 6, true) & 0x1800, 0x0800);
        assert_eq!(Lpo::new(Kind::None).read(BASE + 6, true) & 0x1800, 0x1800);
    }

    // SPO configurations on the scanner's port: control out and in (a byte
    // at a time), video out and in.
    const CONTROL_OUT: u16 = CFG_PORT1 | CFG_SCAN | CFG_CONTROL | CFG_INT | 0x0018;
    const CONTROL_IN: u16 = CONTROL_OUT | CFG_IN | CFG_BYTE;
    const VIDEO_OUT: u16 = CFG_PORT1 | CFG_SCAN | CFG_INT | 0x0018;
    const VIDEO_IN: u16 = VIDEO_OUT | CFG_IN | CFG_BYTE;

    /// Sends the scanner a packet and reads back its answer.
    fn ask(l: &mut Lpo, cmd: u8, data: &[u8]) -> Vec<u8> {
        l.write(BASE, CONTROL_OUT, true);
        l.write(BASE + 2, 0x0b, false);
        let mut p = vec![cmd, data.len() as u8];
        p.extend(data);
        p.push(p.iter().fold(0, |a, b| a ^ b));
        for b in p {
            l.write(BASE + 0xa, b as u16, false);
        }
        l.tick(8_000);
        l.write(BASE, CONTROL_IN, true);
        let mut got = Vec::new();
        while l.read(BASE + 4, true) & PS_ATTENTION == 0 || l.read(BASE + 6, true) & 0x0002 == 0 {
            got.push(l.read(BASE + 0xa, false) as u8);
        }
        got
    }

    #[test]
    fn the_scanner_answers_over_the_control_lines() {
        let mut l = Lpo::new(Kind::Spo);
        set_up(&mut l, CONTROL_OUT);
        assert_eq!(l.read(BASE + 4, true) & PS_SCNR_NOT_CONNECTED, 0, "a scanner is connected");
        assert_ne!(l.read(BASE + 4, true) & PS_ATTENTION, 0, "and has nothing to say");
        // Request for control info: ACK, then 32 with the flags and state.
        assert_eq!(ask(&mut l, 0x22, &[]), [0xfa, 0x32, 0x02, 0x00, 0x03, 0x33]);
        assert!(l.scanner.as_ref().unwrap().unknown.is_empty());
        assert_ne!(l.read(BASE + 4, true) & PS_ATTENTION, 0);
    }

    #[test]
    fn a_scan_line_ends_with_the_board_turned_off_and_an_interrupt() {
        let mut l = Lpo::new(Kind::Spo);
        set_up(&mut l, CONTROL_OUT);
        l.write(BASE + 8, 2, false);
        // A one-line loopback, four pixels wide.
        assert_eq!(ask(&mut l, 0x11, &[0xff]), [0xfa]);
        assert_eq!(ask(&mut l, 0x85, &[0, 1, 0, 4]), [0xfa]);
        assert_eq!(ask(&mut l, 0x8a, &[0, 0, 0, 12, 0, 0, 0, 3]), [0xfa]);
        assert_eq!(ask(&mut l, 0xe4, &[0, 1]), [0xfa, 0x39, 0x02, 0x00, 0x00, 0x3b, 0x05, 0x00, 0x05]);
        // The host's video goes out a word at a time...
        l.write(BASE, VIDEO_OUT, true);
        l.write(BASE + 2, 0x0b, false);
        l.write(BASE + 0xa, 0x2211, true);
        l.write(BASE + 0xa, 0x4433, true);
        // ...and comes back a byte at a time.
        l.write(BASE, VIDEO_IN, true);
        l.write(BASE + 2, 0x0b, false);
        let line: Vec<u8> = (0..4).map(|_| l.read(BASE + 0xa, false) as u8).collect();
        assert_eq!(line, [0x11, 0x22, 0x33, 0x44]);
        // ScanLineSync: the board's command still says on, but it is off,
        // and it interrupts.
        assert_eq!(l.read(BASE + 2, false) & CMD_ON, CMD_ON);
        assert_eq!(l.read(BASE + 6, true) & 0x0020, 0, "the board is off");
        assert_eq!(l.irq_lines(), 2);
        // Clearing the interrupt with the board still on leaves it off.
        l.write(BASE + 2, 0x09, false);
        l.write(BASE + 2, 0x0b, false);
        assert_eq!(l.irq_lines(), 0);
        // The scan is done: the scanner says so on the control lines.
        l.tick(8_000);
        l.write(BASE, CONTROL_IN, true);
        let got: Vec<u8> = (0..3).map(|_| l.read(BASE + 0xa, false) as u8).collect();
        assert_eq!(got, [0x03, 0x00, 0x03]);
    }
}
