//! 93C46 serial configuration EEPROM (64 x 16 bits): the Dove IOP's
//! per-machine config store (U128: serial, memory size, control-store bank
//! count, default boot device).
//!
//! Bit-banged through WriteConfigReg (word OUT to port 0xD0): bit 12 = CS,
//! bit 13 = SK (clock), bit 15 = DI.  DO appears on the input port (word IN
//! from 0x80) as bit 11, [`DATA_OUT_MASK`].  Commands, clocked MSB first on
//! rising SK edges after a start bit: READ (10 aaaaaa) shifts out a dummy 0
//! and 16 data bits; WRITE (01 aaaaaa + 16 bits), ERASE (11 aaaaaa), EWEN
//! (00 11xxxx), EWDS (00 00xxxx), ERAL (00 10xxxx), WRAL (00 01xxxx + 16).
//! Writes take effect instantly.
//!
//! Reference behaviours kept on purpose:
//! * Bit 11 doubles as READY: once a write/erase completes it reads high
//!   (outside a READ) until the next start bit, and READY survives CS going
//!   low, because EEPProcs.asm polls it across CS transitions with no
//!   timeout.
//! * Image byte order: word n = byte[2n] | byte[2n+1] << 8 (even byte is the
//!   LOW half), verified against a real machine's diagnostics.

/// Input-port bit carrying DO / READY.
pub const DATA_OUT_MASK: u16 = 0x0800;
const CS_BIT: u16 = 0x1000;
const CLOCK_BIT: u16 = 0x2000;
const DATA_IN_BIT: u16 = 0x8000;

#[derive(Clone, Debug)]
pub struct I93C46 {
    mem: [u16; 64],
    cs: bool,
    clock: bool,
    started: bool,
    read_mode: bool,
    data_out: bool,
    cmd_reg: u16,
    cmd_bits: u8,
    out_word: u16,
    out_bit: i8,
    ready: bool,
    write_enabled: bool,
    data_mode: bool,
    pending_wral: bool,
    pending_addr: usize,
    data_bits: u8,
    data_reg: u16,
    /// Set when a write/erase changed the contents; clear it after saving.
    pub dirty: bool,
}

impl Default for I93C46 {
    fn default() -> Self {
        Self::new()
    }
}

impl I93C46 {
    /// A blank (all ones) part.
    pub fn new() -> I93C46 {
        I93C46 {
            mem: [0xFFFF; 64],
            cs: false,
            clock: false,
            started: false,
            read_mode: false,
            data_out: false,
            cmd_reg: 0,
            cmd_bits: 0,
            out_word: 0,
            out_bit: 0,
            ready: false,
            write_enabled: false,
            data_mode: false,
            pending_wral: false,
            pending_addr: 0,
            data_bits: 0,
            data_reg: 0,
            dirty: false,
        }
    }

    /// Load a 128-byte image (shorter images are padded with 0xFF).
    pub fn load(&mut self, image: &[u8]) {
        for (i, w) in self.mem.iter_mut().enumerate() {
            let lo = image.get(i * 2).copied().unwrap_or(0xFF) as u16;
            let hi = image.get(i * 2 + 1).copied().unwrap_or(0xFF) as u16;
            *w = lo | (hi << 8);
        }
        self.dirty = false;
    }

    /// The 128-byte image, in the same byte order `load` takes.
    pub fn save(&self) -> [u8; 128] {
        let mut out = [0u8; 128];
        for (i, w) in self.mem.iter().enumerate() {
            out[i * 2..i * 2 + 2].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    pub fn words(&self) -> &[u16; 64] {
        &self.mem
    }

    pub fn read_word(&self, addr: usize) -> u16 {
        self.mem[addr & 0x3F]
    }

    /// The DO pin: read data while a READ shifts out, READY otherwise.
    pub fn data_out(&self) -> bool {
        if self.read_mode {
            self.data_out
        } else {
            self.ready || self.data_out
        }
    }

    /// Bits to OR into the input-port word (port 0x80).
    pub fn input_port_bits(&self) -> u16 {
        if self.data_out() {
            DATA_OUT_MASK
        } else {
            0
        }
    }

    /// A WriteConfigReg (port 0xD0) word: CS / SK / DI.
    pub fn write_config(&mut self, value: u16) {
        let cs = value & CS_BIT != 0;
        let clock = value & CLOCK_BIT != 0;
        let di = value & DATA_IN_BIT != 0;

        if !cs {
            // Deselected: reset the serial state; READY survives.
            self.started = false;
            self.read_mode = false;
            self.data_mode = false;
            self.cmd_bits = 0;
            self.data_out = false;
            self.clock = false;
            self.cs = false;
            return;
        }
        if !self.cs {
            // CS rising: a new command (READY is cleared by the start bit).
            self.started = false;
            self.read_mode = false;
            self.data_mode = false;
            self.cmd_bits = 0;
            self.cmd_reg = 0;
            self.data_out = false;
        }
        self.cs = true;

        if clock && !self.clock {
            self.rising_edge(di);
        }
        self.clock = clock;
    }

    fn rising_edge(&mut self, di: bool) {
        if self.read_mode {
            self.out_bit -= 1;
            self.data_out = (0..16).contains(&self.out_bit) && (self.out_word >> self.out_bit) & 1 != 0;
        } else if self.data_mode {
            self.data_reg = (self.data_reg << 1) | di as u16;
            self.data_bits += 1;
            if self.data_bits == 16 {
                self.data_mode = false;
                if self.write_enabled {
                    if self.pending_wral {
                        self.mem = [self.data_reg; 64];
                    } else {
                        self.mem[self.pending_addr] = self.data_reg;
                    }
                    self.dirty = true;
                }
                self.ready = true;
            }
        } else if !self.started {
            if di {
                self.started = true;
                self.cmd_bits = 0;
                self.cmd_reg = 0;
                self.ready = false;
            }
        } else {
            self.cmd_reg = (self.cmd_reg << 1) | di as u16;
            self.cmd_bits += 1;
            if self.cmd_bits == 8 {
                self.command();
            }
        }
    }

    fn command(&mut self) {
        let opcode = (self.cmd_reg >> 6) & 3;
        let addr = (self.cmd_reg & 0x3F) as usize;
        match opcode {
            2 => {
                // READ: dummy 0 first, then bit 15 on the next edge.
                self.out_word = self.mem[addr];
                self.read_mode = true;
                self.out_bit = 16;
                self.data_out = false;
            }
            1 => {
                self.pending_addr = addr;
                self.pending_wral = false;
                self.data_mode = true;
                self.data_bits = 0;
                self.data_reg = 0;
            }
            3 => {
                if self.write_enabled {
                    self.mem[addr] = 0xFFFF;
                    self.dirty = true;
                }
                self.ready = true;
            }
            _ => match (addr >> 4) & 3 {
                3 => self.write_enabled = true,
                0 => self.write_enabled = false,
                2 => {
                    if self.write_enabled {
                        self.mem = [0xFFFF; 64];
                        self.dirty = true;
                    }
                    self.ready = true;
                }
                _ => {
                    self.pending_wral = true;
                    self.data_mode = true;
                    self.data_bits = 0;
                    self.data_reg = 0;
                }
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::unusual_byte_groupings)] // start | opcode | address
mod tests {
    use super::*;

    /// Guest-side bit-banging helper, mirroring EEPProcs.asm's use of 0xD0.
    struct Host<'a>(&'a mut I93C46);

    impl Host<'_> {
        fn clock_bit(&mut self, di: bool) -> bool {
            let d = if di { DATA_IN_BIT } else { 0 };
            self.0.write_config(CS_BIT | d);
            self.0.write_config(CS_BIT | CLOCK_BIT | d);
            let out = self.0.input_port_bits() != 0;
            self.0.write_config(CS_BIT | d);
            out
        }
        fn send(&mut self, bits: u32, n: u32) {
            for i in (0..n).rev() {
                self.clock_bit((bits >> i) & 1 != 0);
            }
        }
        fn deselect(&mut self) {
            self.0.write_config(0);
        }
        fn select(&mut self) {
            self.0.write_config(CS_BIT);
        }
        fn read(&mut self, addr: u32) -> u16 {
            self.select();
            self.send(0b1_10 << 6 | addr, 9);
            let mut w = 0u16;
            for _ in 0..16 {
                w = (w << 1) | self.clock_bit(false) as u16;
            }
            self.deselect();
            w
        }
        fn cmd(&mut self, bits: u32, n: u32) {
            self.select();
            self.send(bits, n);
            self.deselect();
        }
    }

    #[test]
    fn load_save_byte_order() {
        let mut img = [0u8; 128];
        for (i, b) in img.iter_mut().enumerate() {
            *b = i as u8;
        }
        let mut e = I93C46::new();
        e.load(&img);
        assert_eq!(e.read_word(0), 0x0100);
        assert_eq!(e.read_word(63), 0x7F7E);
        assert_eq!(e.save(), img);
    }

    #[test]
    fn read_command_shifts_msb_first() {
        let mut img = [0u8; 128];
        img[10] = 0x34; // word 5 low
        img[11] = 0x12; // word 5 high
        let mut e = I93C46::new();
        e.load(&img);
        let mut h = Host(&mut e);
        assert_eq!(h.read(5), 0x1234);
        assert_eq!(h.read(0), 0x0000);
    }

    #[test]
    fn dummy_bit_precedes_data() {
        let mut e = I93C46::new(); // all ones
        let mut h = Host(&mut e);
        h.select();
        h.send(0b1_10_000000, 9);
        // Right after the address: the dummy zero.
        assert_eq!(h.0.input_port_bits(), 0);
        assert!(h.clock_bit(false));
    }

    #[test]
    fn write_needs_ewen_and_sets_ready() {
        let mut e = I93C46::new();
        let mut h = Host(&mut e);
        // Write while disabled: ignored, but READY still comes up.
        h.cmd(0b1_01_000011 << 16 | 0xBEEF, 25);
        assert_eq!(h.read(3), 0xFFFF);
        h.cmd(0b1_00_110000, 9); // EWEN
        h.select();
        h.send(0b1_01_000011 << 16 | 0xBEEF, 25);
        assert!(h.0.data_out(), "READY after write");
        h.deselect();
        assert!(h.0.data_out(), "READY survives CS low");
        h.select();
        assert!(h.0.data_out(), "and CS rising");
        h.deselect();
        assert!(h.0.dirty);
        assert_eq!(h.read(3), 0xBEEF);
        assert_eq!(h.0.save()[6..8], [0xEF, 0xBE]);
    }

    #[test]
    fn erase_eral_wral_ewds() {
        let mut e = I93C46::new();
        e.load(&[0u8; 128]);
        let mut h = Host(&mut e);
        h.cmd(0b1_00_110000, 9); // EWEN
        h.cmd(0b1_11_000111, 9); // ERASE 7
        assert_eq!(h.read(7), 0xFFFF);
        assert_eq!(h.read(6), 0x0000);
        h.cmd(0b1_00_010000 << 16 | 0x5A5A, 25); // WRAL
        assert_eq!(h.read(0), 0x5A5A);
        assert_eq!(h.read(63), 0x5A5A);
        h.cmd(0b1_00_100000, 9); // ERAL
        assert_eq!(h.read(40), 0xFFFF);
        h.cmd(0b1_00_000000, 9); // EWDS
        h.cmd(0b1_01_000001 << 16 | 0x1111, 25);
        assert_eq!(h.read(1), 0xFFFF);
        // A start bit clears READY.
        h.select();
        h.clock_bit(true);
        assert!(!h.0.data_out());
    }
}
