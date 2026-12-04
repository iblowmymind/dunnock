//! The 80186 integrated Peripheral Control Block (PCB).
//!
//! A 256-byte block of 16-bit registers, relocatable to any 256-byte boundary
//! of memory or I/O space through the relocation register at offset `FEh`.
//! It holds:
//!
//! * the interrupt controller (`20h`-`3Eh`), in master mode or iRMX-86
//!   (slave) mode,
//! * three timers (`50h`-`66h`),
//! * the chip-select unit (`A0h`-`A8h`, stored only),
//! * two DMA channels (`C0h`-`DAh`),
//! * the relocation register (`FEh`).
//!
//! Register offsets and bit layouts follow the Intel 80186 data sheet.  The
//! CPU core routes every access that falls in the PCB window here; nothing in
//! the window reaches the external bus.
//!
//! # Interrupt controller
//!
//! Master mode (relocation bit 14 = 0, the reset state): sources are the timers
//! (sharing the `TMR` request bit, vectors 8/18/19), DMA 0/1 (vectors 10/11)
//! and the INT0-INT3 pins (vectors 12-15).  INT0/INT1 may be put in cascade
//! mode, in which case the vector comes from an external 8259A via
//! [`Bus186::cascade_ack`](crate::cpu::Bus186::cascade_ack).
//!
//! iRMX mode (relocation bit 14 = 1, used by the 6085 "Opie" firmware, which
//! writes `60FFh`): the controller is a slave to an external 8259A master.
//! Sources are timer 0 (bit 0), DMA 0 (bit 2), DMA 1 (bit 3), timer 1 (bit 4)
//! and timer 2 (bit 5).  The vector is the top five bits of the interrupt
//! vector register (`20h`) with the source's programmed priority level in the
//! low three bits (data sheet: "in a manner similar to the 8259A slave"), so
//! each source must be given a unique level.  The specific EOI register
//! (`22h`) takes that level.  The machine sees the slave's INT output through
//! [`Pcb186::slave_int_pending`] and performs the cascade INTA with
//! [`Pcb186::slave_acknowledge`].
//!
//! # Timers
//!
//! The timers are clocked by [`Pcb186::tick`] with CPU clocks; they count at
//! CLKOUT/4 (2 MHz on the 8 MHz 6085 IOP) and the prescaler remainder is
//! carried between calls.  External clocking (`EXT`) is fed with
//! [`Pcb186::timer_pulse`]; the gate/retrigger input with
//! [`Pcb186::set_timer_input`].

// ---- register offsets -------------------------------------------------------

pub const OFF_INT_VECTOR: u8 = 0x20;
pub const OFF_EOI: u8 = 0x22;
pub const OFF_POLL: u8 = 0x24;
pub const OFF_POLL_STATUS: u8 = 0x26;
pub const OFF_MASK: u8 = 0x28;
pub const OFF_PRI_MASK: u8 = 0x2A;
pub const OFF_IN_SERVICE: u8 = 0x2C;
pub const OFF_REQUEST: u8 = 0x2E;
pub const OFF_INT_STATUS: u8 = 0x30;
/// First of the seven source control registers (32h..3Eh).
pub const OFF_INT_CTRL: u8 = 0x32;
pub const OFF_TIMER0: u8 = 0x50;
pub const OFF_TIMER1: u8 = 0x58;
pub const OFF_TIMER2: u8 = 0x60;
pub const OFF_UMCS: u8 = 0xA0;
pub const OFF_LMCS: u8 = 0xA2;
pub const OFF_PACS: u8 = 0xA4;
pub const OFF_MMCS: u8 = 0xA6;
pub const OFF_MPCS: u8 = 0xA8;
pub const OFF_DMA0: u8 = 0xC0;
pub const OFF_DMA1: u8 = 0xD0;
pub const OFF_RELOCATION: u8 = 0xFE;

// ---- relocation register bits ------------------------------------------------

/// ESC trap: ESC opcodes raise interrupt 7.
pub const RELOC_ET: u16 = 0x8000;
/// iRMX-86 compatibility (slave) mode for the interrupt controller.
pub const RELOC_RMX: u16 = 0x4000;
/// PCB in memory space (1) or I/O space (0).
pub const RELOC_MIO: u16 = 0x1000;

// ---- timer mode bits ---------------------------------------------------------

pub const TMR_EN: u16 = 0x8000;
pub const TMR_INH: u16 = 0x4000;
pub const TMR_INT: u16 = 0x2000;
pub const TMR_RIU: u16 = 0x1000;
pub const TMR_MC: u16 = 0x0020;
pub const TMR_RTG: u16 = 0x0010;
pub const TMR_P: u16 = 0x0008;
pub const TMR_EXT: u16 = 0x0004;
pub const TMR_ALT: u16 = 0x0002;
pub const TMR_CONT: u16 = 0x0001;

// ---- DMA control bits --------------------------------------------------------

pub const DMA_DST_MEM: u16 = 0x8000;
pub const DMA_DST_DEC: u16 = 0x4000;
pub const DMA_DST_INC: u16 = 0x2000;
pub const DMA_SRC_MEM: u16 = 0x1000;
pub const DMA_SRC_DEC: u16 = 0x0800;
pub const DMA_SRC_INC: u16 = 0x0400;
pub const DMA_TC: u16 = 0x0200;
pub const DMA_INT: u16 = 0x0100;
pub const DMA_SYN_MASK: u16 = 0x00C0;
pub const DMA_P: u16 = 0x0020;
pub const DMA_TDRQ: u16 = 0x0010;
pub const DMA_CHG: u16 = 0x0004;
pub const DMA_ST: u16 = 0x0002;
pub const DMA_WORD: u16 = 0x0001;

/// Interrupt status register: DMA halt.
pub const STATUS_DHLT: u16 = 0x8000;

// Interrupt source bit positions in the mask / in-service / request registers.
const SRC_TMR: usize = 0; // master: all timers; iRMX: timer 0
const SRC_D0: usize = 2;
const SRC_D1: usize = 3;
const SRC_I0: usize = 4; // master: INT0; iRMX: timer 1
const SRC_I1: usize = 5; // master: INT1; iRMX: timer 2
const SRC_I2: usize = 6;
const SRC_I3: usize = 7;
/// Bit positions in priority (fixed tie-break) order, indexed by control register.
const SRC_BITS: [usize; 7] = [SRC_TMR, SRC_D0, SRC_D1, SRC_I0, SRC_I1, SRC_I2, SRC_I3];
const CTRL_MSK: u16 = 0x0008;
const CTRL_LVL: u16 = 0x0010;
const CTRL_CAS: u16 = 0x0020;
const CTRL_SFNM: u16 = 0x0040;

/// One of the three 80186 timers.
#[derive(Clone, Debug, Default)]
pub struct Timer186 {
    pub count: u16,
    pub max_a: u16,
    /// Max count B (timers 0 and 1 only).
    pub max_b: u16,
    /// Mode/control word (INH is never stored).
    pub mode: u16,
    /// Level of the TxIN pin (gate / retrigger input).  Defaults high.
    pub input: bool,
}

impl Timer186 {
    /// Advance by `n` counts.  Returns the number of max-count events.
    #[inline]
    fn advance(&mut self, mut n: u32, has_alt: bool) -> u32 {
        if n == 0 || self.mode & TMR_EN == 0 {
            return 0;
        }
        let mut events = 0u32;
        loop {
            let alt = has_alt && self.mode & TMR_ALT != 0;
            let using_b = alt && self.mode & TMR_RIU != 0;
            let max = if using_b { self.max_b } else { self.max_a };
            let max = if max == 0 { 0x1_0000 } else { max as u32 };
            let count = self.count as u32;
            let to_go = if count < max {
                max - count
            } else {
                0x1_0000 - count + max
            };
            if n < to_go {
                self.count = (count + n) as u16;
                return events;
            }
            n -= to_go;
            self.count = 0;
            events += 1;
            self.mode |= TMR_MC;
            if alt {
                self.mode ^= TMR_RIU;
            }
            if self.mode & TMR_CONT == 0 && (!alt || using_b) {
                self.mode &= !TMR_EN;
                return events;
            }
            if n == 0 {
                return events;
            }
            if !alt && n >= max {
                // Continuous, single max count: skip whole periods at once.
                events += n / max;
                n %= max;
                self.count = n as u16;
                return events;
            }
        }
    }

    fn write_mode(&mut self, v: u16, is_t2: bool) {
        let en = if v & TMR_INH != 0 {
            v & TMR_EN
        } else {
            self.mode & TMR_EN
        };
        let bits = if is_t2 {
            TMR_INT | TMR_MC | TMR_CONT
        } else {
            TMR_INT | TMR_MC | TMR_RTG | TMR_P | TMR_EXT | TMR_ALT | TMR_CONT
        };
        self.mode = en | (v & bits) | (self.mode & TMR_RIU);
    }

    /// Level of the TxOUT pin: low while max count B is in use (alternate mode).
    pub fn output(&self) -> bool {
        !(self.mode & TMR_ALT != 0 && self.mode & TMR_RIU != 0)
    }
}

/// One of the two DMA channels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Dma186 {
    /// 20-bit source pointer.
    pub src: u32,
    /// 20-bit destination pointer.
    pub dst: u32,
    pub count: u16,
    pub control: u16,
}

/// The integrated Peripheral Control Block.
#[derive(Clone, Debug)]
pub struct Pcb186 {
    relocation: u16,
    /// Memory window base (20-bit, 256-aligned) or `u32::MAX` when I/O-mapped.
    mem_base: u32,
    /// I/O window base or `u32::MAX` when memory-mapped.
    io_base: u32,

    // Interrupt controller.
    pub int_vector: u16,
    pub pri_mask: u16,
    pub in_service: u16,
    /// Latched request bits (edge-triggered pins, DMA, iRMX timers).
    latched: u16,
    /// Interrupt status register: IRT0-2 (bits 0-2) and DHLT (bit 15).
    pub int_status: u16,
    /// Control registers 32h..3Eh (master: TCR, DMA0, DMA1, I0..I3;
    /// iRMX: T0, DMA0, DMA1, T1, T2, -, -).
    pub int_ctrl: [u16; 7],
    int_pins: [bool; 4],

    pub timers: [Timer186; 3],
    prescale: u32,
    pub dma: [Dma186; 2],
    /// Pending DMA requests generated by timer 2 (TDRQ), per channel.
    pub(crate) dma_timer_req: [u32; 2],

    /// UMCS, LMCS, PACS, MMCS, MPCS (stored; the machine decodes memory itself).
    pub chip_selects: [u16; 5],
    /// Unimplemented offsets read back what was written.
    scratch: [u16; 128],
}

impl Default for Pcb186 {
    fn default() -> Self {
        Self::new()
    }
}

/// What a master-mode interrupt acknowledge yields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasterAck {
    /// An internally generated vector.
    Vector(u8),
    /// INT0 (0) or INT1 (1) is in cascade mode: run INTA on the external slave.
    Cascade(usize),
}

impl Pcb186 {
    pub fn new() -> Self {
        Self::power_on([false; 4])
    }

    /// Reset values per the data sheet; the external pin levels survive.
    fn power_on(int_pins: [bool; 4]) -> Self {
        let mut timers: [Timer186; 3] = Default::default();
        for t in &mut timers {
            t.input = true;
        }
        Pcb186 {
            relocation: 0x20FF,
            mem_base: u32::MAX,
            io_base: 0xFF00,
            int_vector: 0,
            pri_mask: 7,
            in_service: 0,
            latched: 0,
            int_status: 0,
            int_ctrl: [CTRL_MSK | 7; 7],
            int_pins,
            timers,
            prescale: 0,
            dma: Default::default(),
            dma_timer_req: [0; 2],
            chip_selects: [0xFFFB, 0, 0, 0, 0],
            scratch: [0; 128],
        }
    }

    /// Hardware reset (data sheet reset values): relocation 20FFh (I/O
    /// FF00h, master mode), all interrupt sources masked, priority mask 7,
    /// timers and DMA stopped, UMCS FFFBh.
    pub fn reset(&mut self) {
        *self = Self::power_on(self.int_pins);
    }

    // ---- window --------------------------------------------------------------

    pub fn relocation(&self) -> u16 {
        self.relocation
    }

    pub fn set_relocation(&mut self, v: u16) {
        self.relocation = v;
        let base = ((v & 0x0FFF) as u32) << 8;
        if v & RELOC_MIO != 0 {
            self.mem_base = base;
            self.io_base = u32::MAX;
        } else {
            self.mem_base = u32::MAX;
            self.io_base = base & 0xFFFF;
        }
    }

    /// True if the interrupt controller is in iRMX-86 (slave) mode.
    #[inline]
    pub fn irmx_mode(&self) -> bool {
        self.relocation & RELOC_RMX != 0
    }

    /// True if ESC opcodes trap to interrupt 7.
    #[inline]
    pub fn esc_trap(&self) -> bool {
        self.relocation & RELOC_ET != 0
    }

    #[inline]
    pub fn is_memory_mapped(&self) -> bool {
        self.relocation & RELOC_MIO != 0
    }

    /// If the 20-bit physical address is in the memory window, its offset.
    #[inline(always)]
    pub fn mem_offset(&self, addr: u32) -> Option<u8> {
        if addr & 0xF_FF00 == self.mem_base {
            Some(addr as u8)
        } else {
            None
        }
    }

    /// If the port is in the I/O window, its offset.
    #[inline(always)]
    pub fn io_offset(&self, port: u16) -> Option<u8> {
        if (port & 0xFF00) as u32 == self.io_base {
            Some(port as u8)
        } else {
            None
        }
    }

    // ---- register access -------------------------------------------------------

    /// Read the 16-bit register at `offset` (bit 0 ignored).  Reading the
    /// poll register acknowledges the pending interrupt.
    pub fn read16(&mut self, offset: u8) -> u16 {
        if offset & 0xFE == OFF_POLL {
            match self.poll_ack() {
                Some(v) => 0x8000 | v as u16,
                None => 0,
            }
        } else {
            self.peek16(offset)
        }
    }

    /// Side-effect-free register read (the poll register reads like poll status).
    pub fn peek16(&self, offset: u8) -> u16 {
        let off = offset & 0xFE;
        match off {
            OFF_INT_VECTOR => self.int_vector,
            OFF_EOI => 0,
            OFF_POLL | OFF_POLL_STATUS => match self.poll_status() {
                Some(v) => 0x8000 | v as u16,
                None => 0,
            },
            OFF_MASK => self.mask(),
            OFF_PRI_MASK => self.pri_mask,
            OFF_IN_SERVICE => self.in_service,
            OFF_REQUEST => self.request(),
            OFF_INT_STATUS => self.int_status,
            0x32..=0x3E => self.int_ctrl[((off - OFF_INT_CTRL) / 2) as usize],
            0x50..=0x56 | 0x58..=0x5E | 0x60..=0x66 => {
                let (t, r) = timer_reg(off);
                let tm = &self.timers[t];
                match r {
                    0 => tm.count,
                    1 => tm.max_a,
                    2 => {
                        if t == 2 {
                            self.scratch[(off >> 1) as usize]
                        } else {
                            tm.max_b
                        }
                    }
                    _ => tm.mode,
                }
            }
            0xA0..=0xA8 => self.chip_selects[((off - OFF_UMCS) / 2) as usize],
            0xC0..=0xCA | 0xD0..=0xDA => {
                let ch = ((off >> 4) & 1) as usize;
                let d = &self.dma[ch];
                match off & 0x0F {
                    0x0 => d.src as u16,
                    0x2 => (d.src >> 16) as u16,
                    0x4 => d.dst as u16,
                    0x6 => (d.dst >> 16) as u16,
                    0x8 => d.count,
                    _ => d.control,
                }
            }
            OFF_RELOCATION => self.relocation,
            _ => self.scratch[(off >> 1) as usize],
        }
    }

    /// Write the 16-bit register at `offset` (bit 0 ignored).
    pub fn write16(&mut self, offset: u8, v: u16) {
        let off = offset & 0xFE;
        match off {
            OFF_INT_VECTOR => self.int_vector = v & 0x00F8,
            OFF_EOI => self.eoi(v),
            OFF_POLL | OFF_POLL_STATUS => {}
            OFF_MASK => {
                for (k, &bit) in SRC_BITS.iter().enumerate() {
                    if v & (1 << bit) != 0 {
                        self.int_ctrl[k] |= CTRL_MSK;
                    } else {
                        self.int_ctrl[k] &= !CTRL_MSK;
                    }
                }
            }
            OFF_PRI_MASK => self.pri_mask = v & 7,
            OFF_IN_SERVICE => self.in_service = v & 0x00FD,
            OFF_REQUEST => {
                // Internal sources' request bits are software writable.
                let wmask: u16 = if self.irmx_mode() { 0x003D } else { 0x000C };
                self.latched = (self.latched & !wmask) | (v & wmask);
            }
            OFF_INT_STATUS => self.int_status = v & 0x8007,
            0x32..=0x3E => {
                let k = ((off - OFF_INT_CTRL) / 2) as usize;
                let bits = match k {
                    3 | 4 if !self.irmx_mode() => 0x007F,
                    5 | 6 => 0x001F,
                    _ => 0x000F,
                };
                self.int_ctrl[k] = v & bits;
            }
            0x50..=0x56 | 0x58..=0x5E | 0x60..=0x66 => {
                let (t, r) = timer_reg(off);
                let tm = &mut self.timers[t];
                match r {
                    0 => tm.count = v,
                    1 => tm.max_a = v,
                    2 => {
                        if t == 2 {
                            self.scratch[(off >> 1) as usize] = v;
                        } else {
                            tm.max_b = v;
                        }
                    }
                    _ => tm.write_mode(v, t == 2),
                }
            }
            0xA0..=0xA8 => self.chip_selects[((off - OFF_UMCS) / 2) as usize] = v,
            0xC0..=0xCA | 0xD0..=0xDA => {
                let ch = ((off >> 4) & 1) as usize;
                let d = &mut self.dma[ch];
                match off & 0x0F {
                    0x0 => d.src = (d.src & 0xF_0000) | v as u32,
                    0x2 => d.src = (d.src & 0xFFFF) | (((v & 0xF) as u32) << 16),
                    0x4 => d.dst = (d.dst & 0xF_0000) | v as u32,
                    0x6 => d.dst = (d.dst & 0xFFFF) | (((v & 0xF) as u32) << 16),
                    0x8 => d.count = v,
                    _ => {
                        let st = if v & DMA_CHG != 0 {
                            v & DMA_ST
                        } else {
                            d.control & DMA_ST
                        };
                        d.control = (v & !(DMA_CHG | DMA_ST | 0x0008)) | st;
                    }
                }
            }
            OFF_RELOCATION => self.set_relocation(v),
            _ => self.scratch[(off >> 1) as usize] = v,
        }
    }

    /// Byte read: the addressed half of the register.
    pub fn read8(&mut self, offset: u8) -> u8 {
        let w = self.read16(offset);
        if offset & 1 != 0 {
            (w >> 8) as u8
        } else {
            w as u8
        }
    }

    /// Byte write.  The EOI register takes the byte zero-extended (the 6085
    /// firmware issues EOIs with `OUT DX,AL`); other registers merge the byte
    /// into the addressed half.
    pub fn write8(&mut self, offset: u8, v: u8) {
        let off = offset & 0xFE;
        if off == OFF_EOI {
            self.eoi(v as u16);
            return;
        }
        let old = self.peek16(off);
        let w = if offset & 1 != 0 {
            (old & 0x00FF) | ((v as u16) << 8)
        } else {
            (old & 0xFF00) | v as u16
        };
        self.write16(off, w);
    }

    // ---- interrupt controller ---------------------------------------------------

    /// Mask register view of the per-source MSK bits.
    pub fn mask(&self) -> u16 {
        let mut m = 0;
        for (k, &bit) in SRC_BITS.iter().enumerate() {
            if self.int_ctrl[k] & CTRL_MSK != 0 {
                m |= 1 << bit;
            }
        }
        m
    }

    /// Interrupt request register.
    pub fn request(&self) -> u16 {
        let mut r = self.latched;
        if !self.irmx_mode() {
            r &= !1;
            if self.int_status & 7 != 0 {
                r |= 1;
            }
            for i in 0..4 {
                let k = 3 + i;
                if self.int_ctrl[k] & CTRL_LVL != 0 {
                    let bit = 1 << SRC_BITS[k];
                    if self.int_pins[i] {
                        r |= bit;
                    } else {
                        r &= !bit;
                    }
                }
            }
        }
        r
    }

    /// Drive one of the INT0-INT3 input pins (master mode).  Edge-triggered
    /// inputs latch a request on a rising edge; level-triggered inputs follow
    /// the pin.  In iRMX mode the pins are not used as interrupt sources (the
    /// external master is reached through `Bus186::intr_line`).
    pub fn set_int_pin(&mut self, n: usize, level: bool) {
        let n = n & 3;
        let prev = self.int_pins[n];
        self.int_pins[n] = level;
        if level && !prev {
            self.latched |= 1 << SRC_BITS[3 + n];
        }
    }

    pub fn int_pin(&self, n: usize) -> bool {
        self.int_pins[n & 3]
    }

    #[inline]
    fn level_of(&self, bit: usize) -> u16 {
        let k = SRC_BITS.iter().position(|&b| b == bit).unwrap_or(0);
        self.int_ctrl[k] & 7
    }

    /// The highest-priority source that may interrupt now (control register
    /// index), honouring mask, priority mask and fully-nested in-service
    /// blocking.
    fn pending_source(&self) -> Option<usize> {
        let irmx = self.irmx_mode();
        let req = self.request();
        if req == 0 {
            return None;
        }
        let nsrc = if irmx { 5 } else { 7 };
        let mut best: Option<(u16, usize)> = None;
        for (k, &bit) in SRC_BITS.iter().enumerate().take(nsrc) {
            let ctrl = self.int_ctrl[k];
            if req & (1 << bit) == 0 || ctrl & CTRL_MSK != 0 {
                continue;
            }
            let lvl = ctrl & 7;
            if lvl > self.pri_mask {
                continue;
            }
            if best.is_none_or(|(bl, _)| lvl < bl) {
                best = Some((lvl, k));
            }
        }
        let (lvl, k) = best?;
        // Fully nested: blocked by any in-service source of equal or higher
        // priority (special fully nested lets a cascaded INT0/1 re-enter).
        let isr = self.in_service;
        if isr != 0 {
            for (j, &bit) in SRC_BITS.iter().enumerate().take(nsrc) {
                if isr & (1 << bit) == 0 {
                    continue;
                }
                let il = self.int_ctrl[j] & 7;
                if il < lvl {
                    return None;
                }
                if il == lvl {
                    let sfnm =
                        !irmx && j == k && (k == 3 || k == 4) && self.int_ctrl[k] & CTRL_SFNM != 0;
                    if !sfnm {
                        return None;
                    }
                }
            }
        }
        Some(k)
    }

    /// Master mode: is an interrupt request presented to the CPU?
    #[inline]
    pub fn master_int_pending(&self) -> bool {
        if self.latched == 0 && self.int_status & 7 == 0 && !self.int_pins.iter().any(|&p| p) {
            return false;
        }
        self.pending_source().is_some()
    }

    /// Master mode interrupt acknowledge: put the winning source in service
    /// and return its vector (or the cascade pin).
    pub fn master_acknowledge(&mut self) -> Option<MasterAck> {
        let k = self.pending_source()?;
        let bit = SRC_BITS[k];
        self.in_service |= 1 << bit;
        Some(match k {
            0 => {
                let t = (self.int_status & 7).trailing_zeros() as usize;
                self.int_status &= !(1 << t);
                MasterAck::Vector([8, 18, 19][t.min(2)])
            }
            1 | 2 => {
                self.latched &= !(1 << bit);
                MasterAck::Vector(if k == 1 { 10 } else { 11 })
            }
            _ => {
                let pin = k - 3;
                if self.int_ctrl[k] & CTRL_LVL == 0 {
                    self.latched &= !(1 << bit);
                }
                if pin < 2 && self.int_ctrl[k] & CTRL_CAS != 0 {
                    MasterAck::Cascade(pin)
                } else {
                    MasterAck::Vector(12 + pin as u8)
                }
            }
        })
    }

    /// iRMX mode: level of the slave's INT output to the external master.
    #[inline]
    pub fn slave_int_pending(&self) -> bool {
        self.irmx_mode() && self.latched & 0x3D != 0 && self.pending_source().is_some()
    }

    /// iRMX mode cascade INTA: put the winning internal source in service and
    /// return its vector (`int_vector & F8h | level`), or `None` if nothing is
    /// pending (the caller should then treat the INTA as spurious).
    pub fn slave_acknowledge(&mut self) -> Option<u8> {
        if !self.irmx_mode() {
            return None;
        }
        let k = self.pending_source()?;
        let bit = SRC_BITS[k];
        self.in_service |= 1 << bit;
        self.latched &= !(1 << bit);
        // In slave mode the three low vector bits are the source's fixed type
        // code (timer 0 = 0, DMA 0 = 2, DMA 1 = 3, timer 1 = 4, timer 2 = 5),
        // which is also its request/in-service bit position.
        Some(((self.int_vector & 0xF8) | bit as u16) as u8)
    }

    /// Poll status: the vector that would be acknowledged now, if any.
    pub fn poll_status(&self) -> Option<u8> {
        let k = self.pending_source()?;
        Some(if self.irmx_mode() {
            ((self.int_vector & 0xF8) | SRC_BITS[k] as u16) as u8
        } else {
            match k {
                0 => [8u8, 18, 19][((self.int_status & 7).trailing_zeros() as usize).min(2)],
                1 => 10,
                2 => 11,
                _ => 9 + k as u8,
            }
        })
    }

    /// Poll register read: acknowledge the pending interrupt (no INTA cycle).
    fn poll_ack(&mut self) -> Option<u8> {
        if self.irmx_mode() {
            self.slave_acknowledge()
        } else {
            match self.master_acknowledge()? {
                MasterAck::Vector(v) => Some(v),
                MasterAck::Cascade(p) => Some(12 + p as u8),
            }
        }
    }

    /// End-of-interrupt register write.
    pub fn eoi(&mut self, v: u16) {
        if v & 0x8000 != 0 {
            // Non-specific: clear the highest-priority in-service source.
            let mut best: Option<(u16, usize)> = None;
            for &bit in SRC_BITS.iter() {
                if self.in_service & (1 << bit) != 0 {
                    let l = self.level_of(bit);
                    if best.is_none_or(|(bl, _)| l < bl) {
                        best = Some((l, bit));
                    }
                }
            }
            if let Some((_, bit)) = best {
                self.in_service &= !(1 << bit);
            }
        } else if self.irmx_mode() {
            // Specific EOI by interrupt type (the source's fixed type code).
            let ty = (v & 7) as usize;
            if SRC_BITS[..5].contains(&ty) {
                self.in_service &= !(1 << ty);
            }
        } else {
            let bit = match v & 0x1F {
                8 | 18 | 19 => Some(SRC_TMR),
                10 => Some(SRC_D0),
                11 => Some(SRC_D1),
                12 => Some(SRC_I0),
                13 => Some(SRC_I1),
                14 => Some(SRC_I2),
                15 => Some(SRC_I3),
                _ => None,
            };
            if let Some(b) = bit {
                self.in_service &= !(1 << b);
            }
        }
    }

    /// Raise the DMA channel's interrupt request (terminal count).
    pub(crate) fn dma_interrupt(&mut self, ch: usize) {
        self.latched |= 1 << if ch == 0 { SRC_D0 } else { SRC_D1 };
    }

    fn timer_interrupt(&mut self, t: usize) {
        if self.irmx_mode() {
            self.latched |= 1 << [SRC_TMR, SRC_I0, SRC_I1][t];
        } else {
            self.int_status |= 1 << t;
        }
    }

    // ---- timers ------------------------------------------------------------------

    /// Advance the timers by `clocks` CPU clocks (they count at clock/4).
    pub fn tick(&mut self, clocks: u32) {
        self.prescale += clocks;
        let counts = self.prescale >> 2;
        if counts == 0 {
            return;
        }
        self.prescale &= 3;
        if self.timers[0].mode & TMR_EN == 0
            && self.timers[1].mode & TMR_EN == 0
            && self.timers[2].mode & TMR_EN == 0
        {
            return;
        }
        // Timer 2 first: it is the prescaler for timers 0/1 and the DMA TDRQ source.
        let ev2 = self.timers[2].advance(counts, false);
        if ev2 != 0 {
            if self.timers[2].mode & TMR_INT != 0 {
                self.timer_interrupt(2);
            }
            for ch in 0..2 {
                let c = self.dma[ch].control;
                if c & DMA_TDRQ != 0 && c & DMA_ST != 0 {
                    self.dma_timer_req[ch] = self.dma_timer_req[ch].saturating_add(ev2);
                }
            }
        }
        for t in 0..2 {
            let mode = self.timers[t].mode;
            if mode & TMR_EN == 0 || mode & TMR_EXT != 0 {
                continue;
            }
            let n = if mode & TMR_P != 0 { ev2 } else { counts };
            // Gate: with RTG clear, a low input holds the count.
            if mode & TMR_RTG == 0 && !self.timers[t].input {
                continue;
            }
            let ev = self.timers[t].advance(n, true);
            if ev != 0 && self.timers[t].mode & TMR_INT != 0 {
                self.timer_interrupt(t);
            }
        }
    }

    /// Count `n` external clock edges on timer 0/1's input (`EXT` mode), e.g.
    /// DMA acknowledges wired to TxIN.  Ignored unless the timer is enabled
    /// with `EXT` set.
    pub fn timer_pulse(&mut self, t: usize, n: u32) {
        if t > 1 {
            return;
        }
        let mode = self.timers[t].mode;
        if mode & TMR_EN == 0 || mode & TMR_EXT == 0 {
            return;
        }
        let ev = self.timers[t].advance(n, true);
        if ev != 0 && self.timers[t].mode & TMR_INT != 0 {
            self.timer_interrupt(t);
        }
    }

    /// Drive timer 0/1's TxIN pin.  With `RTG` set (and `EXT` clear) a rising
    /// edge resets the count; with both clear the level gates counting.  With
    /// `EXT` set a rising edge is one count.
    pub fn set_timer_input(&mut self, t: usize, level: bool) {
        if t > 1 {
            return;
        }
        let prev = self.timers[t].input;
        self.timers[t].input = level;
        if level && !prev {
            let mode = self.timers[t].mode;
            if mode & TMR_EXT != 0 {
                self.timer_pulse(t, 1);
            } else if mode & TMR_RTG != 0 {
                self.timers[t].count = 0;
            }
        }
    }

    /// Level of timer `t`'s output pin (timers 0 and 1).
    pub fn timer_output(&self, t: usize) -> bool {
        self.timers[t.min(2)].output()
    }

    /// Set the DMA-halt bit (as an NMI does).
    pub(crate) fn set_dhlt(&mut self, on: bool) {
        if on {
            self.int_status |= STATUS_DHLT;
        } else {
            self.int_status &= !STATUS_DHLT;
        }
    }

    #[inline]
    pub(crate) fn dma_busy(&self) -> bool {
        (self.dma[0].control | self.dma[1].control) & DMA_ST != 0
    }
}

/// Map a timer register offset to (timer, register index 0..3).
#[inline]
fn timer_reg(off: u8) -> (usize, usize) {
    let t = ((off - OFF_TIMER0) >> 3) as usize;
    let r = ((off & 7) >> 1) as usize;
    (t, r)
}
