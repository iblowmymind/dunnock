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

use crate::print::laser4045::Laser4045;
use std::collections::VecDeque;
use std::io::Write;

pub const BASE: u16 = 0x4000;

const CFG_MAINT: u16 = 0x0020;
const CFG_INT: u16 = 0x0040;
const CFG_DMA: u16 = 0x0080;
const CFG_IN: u16 = 0x0100;
const CFG_CONTROL: u16 = 0x0200;
const CFG_SCAN: u16 = 0x4000;
const CFG_PORT1: u16 = 0x8000;

const CMD_NOT_RESET: u16 = 0x0001;
const CMD_NOT_CLEAR_INT: u16 = 0x0002;
const CMD_ON: u16 = 0x0008;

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
    /// The 4045 Laser CP on each printer port, once the host sends it data.
    pub printer: [Option<Laser4045>; 2],
    log: Option<std::fs::File>,
}

impl Lpo {
    pub fn new(kind: Kind) -> Lpo {
        let log = std::env::var_os("DUNNOCK_LPO_LOG").and_then(|p| std::fs::File::create(p).ok());
        Lpo { kind, config: 0, command: 0, intr_select: 0, data: 0, maint: 0, prom_error: false, irq: false, input: Default::default(), printer: Default::default(), log }
    }

    pub fn handles(port: u16) -> bool {
        (BASE..BASE + 0x10).contains(&port)
    }

    fn on(&self) -> bool {
        self.command & CMD_ON != 0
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

    /// True while the board asks DMA channel 1 for a transfer.
    pub fn dma_request(&self) -> bool {
        if self.kind == Kind::None || !self.on() || self.config & (CFG_DMA | CFG_MAINT) != CFG_DMA || self.prom_error {
            return false;
        }
        self.config & CFG_IN == 0 || !self.input[self.port()].is_empty()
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
                if !maint {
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
                if self.config & CFG_MAINT == 0 && self.config & CFG_IN != 0 {
                    let p = self.port();
                    let lo = self.input[p].pop_front().unwrap_or(0) as u16;
                    let hi = if word { self.input[p].pop_front().unwrap_or(0) as u16 } else { 0 };
                    lo | hi << 8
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
            }
            0x2 => {
                self.command = v & 0xff;
                if v & CMD_NOT_RESET == 0 {
                    self.prom_error = false;
                    if self.kind == Kind::Lpo {
                        self.intr_select = 0;
                    }
                }
                if v & CMD_NOT_CLEAR_INT == 0 {
                    self.irq = false;
                }
                self.check_prom();
            }
            0x8 => self.intr_select = v as u8,
            0xa => {
                self.data = if word { v } else { (self.data & 0xff00) | (v & 0xff) };
                // The maintenance register shows the byte lane last driven.
                self.maint = if word { (v >> 8) as u8 } else { v as u8 };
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
            crate::print::Page::Raster { width, height, bits, .. } => assert_eq!((*width, *height, bits.as_slice()), (16, 1, [0xaa, 0xbb].as_slice())),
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
}
