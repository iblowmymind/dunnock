//! The ViewBoard itself: a Daybreak-compatible Mesa processor ("Bounty"),
//! its 8K-word writable control store and 4 MB of memory, on an ISA
//! (ViewBoard I and II) or Micro Channel (ViewBoard III) card.
//!
//! The PC drives the board through "target registers": it writes a 16-bit
//! register number, then reads or writes a 16-bit data word.  On ISA cards
//! the number goes to I/O port P and the data to P+2, P being chosen by the
//! low nibble of VGA feature register 3DCh.  On the MCA card both are
//! memory-mapped at offsets 3F00h and 3F40h of the adapter's 16 KB window.
//! The register numbers themselves differ between the two gate-array
//! families; both decodings are here, as XGV-PC 3.2's TCALLEE.EXE (ISA and
//! MCA builds) and BDD.SYS use them:
//!
//! | ISA      | MCA      | function |
//! |----------|----------|----------|
//! | 0000-BFFE (lane*4000h + 2*uaddr) | 0000-BFFF (lane*4000h + uaddr) | control store, three 16-bit lanes of each 48-bit microword |
//! | C206     | F001     | control-store access: ISA 0 = load, 8000h = run; MCA 2 = load, 1 = ID PROM, 0 = run |
//! | E104 + E020 | F010  | processor control and host-interrupt control |
//! | E400     | E200     | next-instruction address of the halted processor (ISA reads it shifted left one) |
//! | F000     | E010     | free-running down-counter (the lock protocol's clock) |
//! | E014, E106, E202 | E080, E040, E002 | processor set-up, latched |
//!
//! The processor reaches the PC only through shared memory, `SetMPIntIOP`
//! (which interrupts the PC) and the PC's doorbell (the processor's Mesa
//! interrupt, `mint`), exactly as the 6085's processor reaches its IOP, so
//! the processor model is the 6085's.

use crate::machine::daybreak::cp::{ControlStore, CpMemory, DaybreakCp};
use crate::machine::daybreak::memory::Parity;
use crate::machine::key_watch::KeyWatch;

/// Which host bus, and so which register decoding, the board has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    Isa,
    Mca,
}

/// Board memory: 4 MB, 2M Mesa words stored big-endian.
pub const MEMORY_BYTES: usize = 4 << 20;
/// Board memory in Mesa pages (256 words).
pub const MEMORY_PAGES: usize = MEMORY_BYTES / 512;

/// The 2804 EEPROM's 512 bytes as the ISA card reads them: the high half
/// (3DCh bit 6 set) holds the 48-bit processor ID at 0-5 and its byte-wise
/// complement at 0Bh-6.  The MCA card's ID PROM holds the complement at 2-7
/// and the ID at 8-0Dh.
#[derive(Clone)]
pub struct IdProm {
    pub isa: [u8; 512],
    pub mca: [u8; 32],
}

impl IdProm {
    pub fn new(id: [u8; 6]) -> IdProm {
        let mut isa = [0xffu8; 512];
        let mut mca = [0xffu8; 32];
        for i in 0..6 {
            isa[256 + i] = id[i];
            isa[256 + 0x0b - i] = !id[i];
            mca[2 + i] = !id[i];
            mca[8 + i] = id[i];
        }
        IdProm { isa, mca }
    }
}

pub struct Board {
    pub bus: Bus,
    pub cp: DaybreakCp,
    pub cs: ControlStore,
    pub ram: Vec<u8>,
    parity: Parity,
    pub keys: KeyWatch,
    pub prom: IdProm,
    /// Last target register number written.
    target: u16,
    /// ISA E020 / MCA F010 high bits: host-interrupt enable.
    pub host_irq_enable: bool,
    /// Board-to-PC interrupt pending (set by `SetMPIntIOP`, cleared by the
    /// PC's acknowledge).
    pub host_irq: bool,
    /// Doorbell bit (E020 bit 6 / F010 bit 13) as last written.
    doorbell: bool,
    /// Processor held (E104 bit 0 / F010 bit 0).
    halt: bool,
    /// Processor reset (E104 bit 3 / F010 bit 3 on ISA; MCA keeps bit 3 set
    /// while init and diagnostic microcode runs, so there it is not a reset).
    reset: bool,
    /// Control store in load mode (writes allowed, processor addressing off).
    pub cs_load: bool,
    /// MCA F001 = 1: the ID PROM answers in the window.
    pub prom_mode: bool,
    /// Latched set-up registers, by register number.
    latches: std::collections::BTreeMap<u16, u16>,
    /// Bus-hardware registers (ISA P+10h/11h), and the 3DCh configuration
    /// byte.
    pub busreg: [u8; 16],
    pub config_3dc: u8,
    /// Free-running counter, in processor clocks.
    counter_clocks: u64,
    /// Microinstructions executed in total.
    pub cycles: u64,
}

impl Board {
    pub fn new(bus: Bus, id: [u8; 6]) -> Board {
        let mut cs = ControlStore::default();
        cs.set_size(8);
        let mut b = Board {
            bus,
            cp: DaybreakCp::new(),
            cs,
            ram: vec![0; MEMORY_BYTES],
            parity: Parity::default(),
            keys: KeyWatch::new(super::host::KBD),
            prom: IdProm::new(id),
            target: 0,
            host_irq_enable: false,
            host_irq: false,
            doorbell: false,
            halt: true,
            reset: false,
            cs_load: false,
            prom_mode: false,
            latches: Default::default(),
            busreg: [0; 16],
            config_3dc: 0x01, // base port 320h
            counter_clocks: 0,
            cycles: 0,
        };
        // Memory window at 12 MB (cfg 866h = 30h << 14), 4 MB long: bus
        // registers 2 and 4 in 128 KB units.
        b.busreg[2] = 0x60;
        b.busreg[4] = 0x60 + (MEMORY_BYTES >> 17) as u8;
        b.cp.run = false;
        // Pilot's clock pulses: Bounty's RRIT reads counters 1 and 2 as one
        // count and stops ("bug") if it ever runs backwards.
        b.cp.set_pulse_clock(true);
        b
    }

    /// Run the processor for `clocks` microcycles.
    pub fn run(&mut self, clocks: u32) {
        self.counter_clocks += clocks as u64;
        self.cp.advance_pit(clocks);
        if self.halt || self.reset || self.cs_load {
            return;
        }
        let mut mem = CpMemory { top: MEMORY_BYTES, ram: &mut self.ram, parity: &mut self.parity, keys: &self.keys };
        self.cp.run_cycles(clocks, &self.cs, &mut mem);
        self.cycles += clocks as u64;
        if self.cp.mesa_int_edge {
            self.cp.mesa_int_edge = false;
            self.host_irq = true;
        }
    }

    /// Whether the PC's interrupt line is asserted.
    pub fn irq_line(&self) -> bool {
        self.host_irq && self.host_irq_enable
    }

    fn set_cp_state(&mut self, halt: bool, reset: bool) {
        // A reset returns the processor to its boot state (the Mesa-bus
        // timer keeps counting); the first run after it starts at
        // microaddress 0.
        // The register files and U memory are RAMs, which a reset leaves
        // as they were: BTYINIT leaves the Mesa start-up state in them.
        let (r, rh, u, stackp) = (self.cp.alu.r, self.cp.rh, self.cp.u, self.cp.stackp);
        self.cp.set_reset(reset);
        self.cp.alu.r = r;
        self.cp.rh = rh;
        self.cp.u = u;
        self.cp.stackp = stackp;
        self.halt = halt;
        self.reset = reset;
        let running = !halt && !reset;
        // The processor model starts at microaddress 0 on the first rising
        // edge of its run line after a reset.
        self.cp.write_cs_reg(if running { 0x0200 } else { 0 });
    }

    fn ring_doorbell(&mut self, level: bool) {
        if level && !self.doorbell {
            // The doorbell is the processor's Mesa interrupt.
            self.cp.mint = true;
        }
        self.doorbell = level;
    }

    /// The free-running counter: it counts down at 1 MHz (the host waits
    /// for two counts, a couple of microseconds, in its lock protocol).
    fn counter(&self) -> u16 {
        !((self.counter_clocks / 8) as u16)
    }

    /// Next-instruction address of the halted processor.
    pub fn nia(&self) -> u16 {
        self.cp.nia(&self.cs) as u16
    }

    /// The PC writes register number `reg`.
    pub fn select(&mut self, reg: u16) {
        self.target = reg;
    }

    /// The PC writes `v` to the selected register.
    pub fn write_data(&mut self, v: u16) {
        let reg = self.target;
        match self.bus {
            Bus::Isa => self.isa_write(reg, v),
            Bus::Mca => self.mca_write(reg, v),
        }
    }

    /// The PC reads the selected register.
    pub fn read_data(&mut self) -> u16 {
        let reg = self.target;
        match self.bus {
            Bus::Isa => self.isa_read(reg),
            Bus::Mca => self.mca_read(reg),
        }
    }

    /// Select-then-write, as `BTYWRITEMESATARGETREGWORD` does.
    pub fn write_target(&mut self, reg: u16, v: u16) {
        self.select(reg);
        self.write_data(v);
    }

    /// Select-then-read, as `BTYREADMESATARGETREGWORD` does.
    pub fn read_target(&mut self, reg: u16) -> u16 {
        self.select(reg);
        self.read_data()
    }

    fn isa_write(&mut self, reg: u16, v: u16) {
        match reg {
            0x0000..=0xbfff => {
                let part = (reg >> 14) as usize;
                let addr = ((reg & 0x3fff) >> 1) as usize;
                self.cs.write_part(addr, part, v);
            }
            0xc206 => {
                self.cs_load = v & 0x8000 == 0;
            }
            0xe104 => {
                // b0 = hold, b3 = reset; b1 (MEMINIT's 2/3/B sequence)
                // strobes the memory initialisation and is not modelled.
                self.set_cp_state(v & 1 != 0, v & 8 != 0);
            }
            0xe020 => {
                // High byte sets, low byte clears: b7 host-interrupt enable,
                // b6 doorbell, b5 host interrupt pending.
                let set = (v >> 8) as u8;
                let clr = v as u8;
                if set & 0x80 != 0 {
                    self.host_irq_enable = true;
                }
                if clr & 0x80 != 0 {
                    self.host_irq_enable = false;
                }
                if clr & 0x20 != 0 {
                    self.host_irq = false;
                }
                if set & 0x40 != 0 {
                    self.ring_doorbell(true);
                }
                if clr & 0x40 != 0 {
                    self.ring_doorbell(false);
                }
            }
            _ => {
                self.latches.insert(reg, v);
            }
        }
    }

    fn isa_read(&mut self, reg: u16) -> u16 {
        match reg {
            0x0000..=0xbfff => {
                let part = (reg >> 14) as usize;
                let addr = ((reg & 0x3fff) >> 1) as usize;
                self.cs.read_part(addr, part)
            }
            0xe400 => self.nia() << 1,
            0xf000 => self.counter(),
            0xe020 => (self.host_irq_enable as u16) << 7 | (self.doorbell as u16) << 6 | (self.host_irq as u16) << 5,
            _ => self.latches.get(&reg).copied().unwrap_or(0),
        }
    }

    fn mca_write(&mut self, reg: u16, v: u16) {
        match reg {
            0x0000..=0xbfff => {
                let part = (reg >> 14) as usize;
                let addr = (reg & 0x3fff) as usize;
                self.cs.write_part(addr, part, v);
            }
            0xf001 => {
                self.cs_load = v == 2;
                self.prom_mode = v == 1;
            }
            0xf010 => {
                // b0 hold; b3 set while init/diagnostic microcode runs
                // (0x4008) - a mode bit there, not a reset; b8 pulsed by
                // the halt routine; b13 doorbell; b14 interrupts enabled;
                // b15 with b14 acknowledges, without it disables.
                let hold = v & 1 != 0;
                // 0x0009 (Mesa start) and 0x4009/0xC001 (init start) hold
                // the processor in reset before it is released.
                let reset = hold && v & 8 != 0;
                self.set_cp_state(hold, reset);
                if v & 0x8000 != 0 {
                    if v & 0x4000 != 0 {
                        self.host_irq = false;
                    } else {
                        self.host_irq_enable = false;
                    }
                }
                if v & 0x4000 != 0 && v & 0x8000 == 0 {
                    self.host_irq_enable = true;
                }
                self.ring_doorbell(v & 0x2000 != 0);
            }
            _ => {
                self.latches.insert(reg, v);
            }
        }
    }

    fn mca_read(&mut self, reg: u16) -> u16 {
        match reg {
            0x0000..=0xbfff => {
                let part = (reg >> 14) as usize;
                let addr = (reg & 0x3fff) as usize;
                self.cs.read_part(addr, part)
            }
            0xe200 => self.nia(),
            0xe010 => self.counter(),
            // Status: b0 halted, b3 fault; the driver's interrupt handler
            // services only when both are clear.
            0xf010 => (self.halt as u16) | (self.host_irq as u16) << 1,
            _ => self.latches.get(&reg).copied().unwrap_or(0),
        }
    }

    /// The MCA window's ID-PROM data byte (window offset 3FCCh), addressed
    /// by the last target register number while F001 = 1.
    pub fn mca_prom_byte(&self) -> u8 {
        self.prom.mca[(self.target as usize) & 31]
    }

    /// ISA bus-hardware register write (index at P+10h, data at P+11h).
    pub fn busreg_write(&mut self, idx: u8, v: u8) {
        self.busreg[(idx & 15) as usize] = v;
    }

    /// ISA bus-hardware register read: index 0Eh returns the EEPROM byte
    /// addressed by index 9, from the half chosen by 3DCh bit 6.
    pub fn busreg_read(&self, idx: u8) -> u8 {
        match idx & 15 {
            0x0e => {
                let hi = if self.config_3dc & 0x40 != 0 { 256 } else { 0 };
                self.prom.isa[hi + self.busreg[9] as usize]
            }
            i => self.busreg[i as usize],
        }
    }

    // --- board memory, as the PC reaches it through its window ---

    /// Mesa word at real word address `a`.
    pub fn word(&self, a: u32) -> u16 {
        let b = (a as usize * 2) % MEMORY_BYTES;
        u16::from_be_bytes([self.ram[b], self.ram[b + 1]])
    }

    pub fn set_word(&mut self, a: u32, v: u16) {
        let b = (a as usize * 2) % MEMORY_BYTES;
        self.ram[b..b + 2].copy_from_slice(&v.to_be_bytes());
    }

    /// Load a microcode file (the .MMC format TCALLEE's seg11 reads)
    /// through the target registers, as the PC does.
    pub fn load_mmc(&mut self, data: &[u8]) -> Result<usize, String> {
        let blocks = parse_mmc(data)?;
        let mut n = 0;
        match self.bus {
            Bus::Isa => self.write_target(0xc206, 0),
            Bus::Mca => self.write_target(0xf001, 2),
        }
        for (addr, words) in blocks {
            for (i, w) in words.iter().enumerate() {
                let a = addr + i;
                let reg = match self.bus {
                    Bus::Isa => (a as u16) << 1,
                    Bus::Mca => a as u16,
                };
                self.write_target(reg, (w >> 32) as u16);
                self.write_target(reg + 0x4000, (w >> 16) as u16);
                self.write_target(reg + 0x8000, *w as u16);
                n += 1;
            }
        }
        match self.bus {
            Bus::Isa => self.write_target(0xc206, 0x8000),
            Bus::Mca => self.write_target(0xf001, 0),
        }
        Ok(n)
    }
}

/// Parse an .MMC microcode file: blocks of an 8-byte header (tag D000h or
/// D400h, bank code 0/0Ch/0Ah/09h, start address, count) followed by
/// six-byte big-endian microwords, ending with FFFFh E000h.  Returns
/// (control-store address, microwords) per block.
pub fn parse_mmc(data: &[u8]) -> Result<Vec<(usize, Vec<u64>)>, String> {
    let mut out = Vec::new();
    let mut p = 0;
    loop {
        if p + 4 > data.len() {
            return Err("microcode file ends without its trailer".into());
        }
        let h = &data[p..p + 4];
        if h == [0xff, 0xff, 0xe0, 0x00] {
            return Ok(out);
        }
        if !(h[0] == 0xd0 || h[0] == 0xd4) || h[1] != 0 || h[2] != 0 {
            return Err(format!("bad microcode block header at {p:#x}"));
        }
        let bank = match h[3] {
            0x00 => 0,
            0x0c => 1,
            0x0a => 2,
            0x09 => 3,
            b => return Err(format!("bad microcode bank code {b:#x}")),
        };
        if p + 8 > data.len() {
            return Err("truncated microcode block header".into());
        }
        let addr = u16::from_be_bytes([data[p + 4], data[p + 5]]) as usize;
        let count = u16::from_be_bytes([data[p + 6], data[p + 7]]) as usize;
        p += 8;
        if addr > 0xfff || p + 6 * count > data.len() {
            return Err(format!("bad microcode block at {:#x}", p - 8));
        }
        let words = data[p..p + 6 * count]
            .chunks(6)
            .map(|c| c.iter().fold(0u64, |a, &b| a << 8 | b as u64))
            .collect();
        p += 6 * count;
        out.push((bank * 0x1000 + addr, words));
    }
}
