//! The PC Emulation option board (PCO / "PCE", slot C5): a second 80186
//! that runs PC software on the IOP's bus, with an I/O trapper serviced by
//! the IOP and a display trapper that the Mesa side paints from.
//!
//! Worked out from the IOP code that drives the board, the PC BIOS that
//! ViewPoint loads for it and the Dove bus-arbiter review (see
//! docs/6085-pce.md):
//!
//! * The PC 80186 shares the IOP bus and only one of the two runs at a
//!   time. The IOP kernel's idle loop gives the bus away with an I/O read
//!   of the arbiter at F0h with address bit 3 set (AllowPCCmd: `in ax,0FCh`
//!   when the PC handler's idle hook says the PC is running). The PC keeps
//!   the bus until any IOP interrupt is pending, it executes an I/O
//!   instruction (a trap), or it is reset; then the IOP continues after
//!   its `in`.
//! * PC memory: IOP map registers E010h-E017h map the PC's eight 128 KB
//!   windows onto main memory, as E018h-E01Fh do for the IOP itself.
//! * Every PC I/O instruction is trapped: the board latches the cycle
//!   (1C0h status, bit 0 = IN, bits 1-3 the size: 2 byte, 6 word; 1C2h/1C4h
//!   the port; 1C6h/1C8h the data lanes) and interrupts the IOP on master
//!   8259 IR7 (vector 27h). For an IN the board also raises NMI on the PC
//!   when it next runs; the IOP has pointed the NMI vector at the BIOS stub
//!   F000:D010, which loads AL/AX from the mailbox the IOP filled.
//! * 180h/182h: the PC's 8259 (PC ports 20h/21h), its INT on the PC's INT0
//!   (cascade mode); 188h-18Eh: the PC's 8254 (PC 40h-43h, 1.19 MHz,
//!   counter 0 on IRQ0); 190h: PC port 61h; 1E0h + 2n: raise PC IRQ n.
//! * Display trapper: PC writes to B0000h-BFFFFh set dirty bits, read
//!   nibble-wide: monochrome at 120h-13Ah (first port also status), colour
//!   at 160h-166h; status bit 7 = something changed. Reading the bits
//!   clears them. The dirty areas are not tracked finely: any write marks
//!   the whole screen, so Mesa repaints all of it.
//! * C0h bit 7 (IOP reset register) is the PC's reset line.
//!
//! DUNNOCK_PCE_LOG logs the IOP's accesses and the PC's traps.

use super::chips::i8254::I8254;
use super::chips::i8259::I8259;

/// The PC's 8254 input clock.
const PIT_HZ: u64 = 1_193_182;

#[derive(Clone, Copy, Debug, Default)]
pub struct Trap {
    pub port: u16,
    pub is_in: bool,
    pub word: bool,
    pub data: u16,
}

pub struct PceBoard {
    pub fitted: bool,
    pub log: bool,
    /// The PC owns the bus (between AllowPC and the next trap/interrupt).
    pub running: bool,
    /// The PC's reset line is asserted.
    pub in_reset: bool,
    pub pic: I8259,
    pub pit: I8254,
    pit_ns: u64,
    pub port61: u8,
    regs: [u8; 0x100],
    /// The last trapped cycle, as the IOP reads it.
    trap: Trap,
    /// A trap happened during the current PC step.
    pub trapped: Option<Trap>,
    /// Display trapper dirty bits.
    mono_dirty: u64,
    cga_dirty: u16,
    /// AllowPC commands seen (for the log).
    pub allow_pc: u64,
    pub traps: u64,
    /// The reset line was asserted: the machine resets the PC's CPU.
    pub reset_cpu: bool,
}

impl PceBoard {
    pub fn new(fitted: bool) -> PceBoard {
        let mut pit = I8254::new();
        pit.divisor = 1;
        PceBoard {
            fitted,
            log: std::env::var_os("DUNNOCK_PCE_LOG").is_some(),
            running: false,
            in_reset: true,
            pic: I8259::new(),
            pit,
            pit_ns: 0,
            port61: 0,
            regs: [0; 0x100],
            trap: Trap::default(),
            trapped: None,
            mono_dirty: 0,
            cga_dirty: 0,
            allow_pc: 0,
            traps: 0,
            reset_cpu: false,
        }
    }

    /// The PC reset line (C0h bit 7 low = reset).
    pub fn set_reset(&mut self, asserted: bool) {
        if asserted && !self.in_reset {
            self.pic.reset();
            self.pit.reset();
            self.port61 = 0;
            self.running = false;
            self.trapped = None;
            self.reset_cpu = true;
        }
        self.in_reset = asserted;
    }

    /// An IOP read of 100h-1FFh.
    pub fn read(&mut self, port: u16, at: f64, pc: u32) -> u8 {
        if !self.fitted {
            return 0xff;
        }
        let v = match port {
            0x180 => self.pic.read_command(),
            0x182 => self.pic.read_data(),
            0x188 | 0x18a | 0x18c => self.pit.read_counter(((port - 0x188) / 2) as usize),
            0x190 => self.port61,
            0x1c0 => self.trap.is_in as u8 | if self.trap.word { 0x06 } else { 0x02 },
            0x1c2 => self.trap.port as u8,
            0x1c4 => (self.trap.port >> 8) as u8,
            0x1c6 => self.trap.data as u8,
            0x1c8 => (self.trap.data >> 8) as u8,
            0x1ce => 0,
            0x120..=0x13a if port & 1 == 0 => {
                let n = ((port - 0x120) / 2) as u32;
                let nib = ((self.mono_dirty >> (4 * n)) & 0xf) as u8;
                self.mono_dirty &= !(0xf << (4 * n));
                let any = if n == 0 && (self.mono_dirty != 0 || nib != 0) { 0x80 } else { 0 };
                0x70 | any | nib
            }
            0x160..=0x166 if port & 1 == 0 => {
                let n = ((port - 0x160) / 2) as u32;
                let nib = ((self.cga_dirty >> (4 * n)) & 0xf) as u8;
                self.cga_dirty &= !(0xf << (4 * n));
                let any = if n == 0 && (self.cga_dirty != 0 || nib != 0) { 0x80 } else { 0 };
                0x70 | any | nib
            }
            0x100..=0x17f if port & 1 == 0 => 0x70,
            _ => self.regs[(port & 0xff) as usize],
        };
        if self.log && !matches!(port, 0x120 | 0x160) {
            eprintln!("{at:12.6}s PCE {pc:05x} IN  {port:03x} -> {v:02x}");
        }
        v
    }

    /// An IOP write of 100h-1FFh.
    pub fn write(&mut self, port: u16, v: u8, at: f64, pc: u32) {
        if !self.fitted {
            return;
        }
        if self.log {
            eprintln!("{at:12.6}s PCE {pc:05x} OUT {port:03x} <- {v:02x}");
        }
        match port {
            0x180 => self.pic.write_command(v),
            0x182 => self.pic.write_data(v),
            0x188 | 0x18a | 0x18c => self.pit.write_counter(((port - 0x188) / 2) as usize, v),
            0x18e => self.pit.write_control(v),
            0x190 => self.port61 = v,
            0x1e0..=0x1ef if port & 1 == 0 => self.pic.raise_irq(((port - 0x1e0) / 2) as u8),
            _ => self.regs[(port & 0xff) as usize] = v,
        }
    }

    /// The IOP gives the bus to the PC (AllowPCCmd).
    pub fn allow_pc(&mut self, at: f64, pc: u32) {
        if !self.fitted || self.in_reset {
            return;
        }
        self.allow_pc += 1;
        self.running = true;
        if self.log && self.allow_pc.is_power_of_two() {
            eprintln!("{at:12.6}s PCE {pc:05x} AllowPC #{} ({} traps)", self.allow_pc, self.traps);
        }
    }

    /// A PC I/O instruction: latch it and end the PC's turn on the bus.
    pub fn trap(&mut self, t: Trap) {
        self.trap = t;
        self.traps += 1;
        if self.trapped.is_none() {
            self.trapped = Some(t);
        }
    }

    /// A PC write to display memory.
    pub fn display_write(&mut self, a: u32) {
        if (0xb0000..0xb1000).contains(&a) || (0xb8000..0xbc000).contains(&a) {
            self.mono_dirty = (1u64 << 56) - 1;
            self.cga_dirty = 0xffff;
        }
    }

    /// Advance the PC's timer to `now_ns`; counter 0 drives IRQ0.
    pub fn tick(&mut self, now_ns: u64) {
        if self.pit_ns == 0 || now_ns < self.pit_ns {
            self.pit_ns = now_ns;
            return;
        }
        let inputs = ((now_ns - self.pit_ns) * PIT_HZ / 1_000_000_000) as u32;
        if inputs == 0 {
            return;
        }
        self.pit_ns += inputs as u64 * 1_000_000_000 / PIT_HZ;
        if self.pit.tick(inputs) & 1 != 0 {
            self.pic.raise_irq(0);
        }
    }

    /// Note an IOP event that concerns the board (reset line, arbiter).
    pub fn note(&self, what: &str, at: f64) {
        if self.fitted && self.log {
            eprintln!("{at:12.6}s PCE {what}");
        }
    }
}
