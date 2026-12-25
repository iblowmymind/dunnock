//! Intel 8085A core.
//!
//! The Dandelion's I/O processor is an 8085 running Xerox's boot PROMs and,
//! later, the IOP microcode loaded from disk.  This core implements the full
//! documented instruction set with 8085 timings (T-states from the Intel 8085A
//! datasheet), the 8085 flag quirks (ANA sets AC, ORA/XRA clear it, INR/DCR
//! leave CY alone), RIM/SIM and the five-level interrupt structure.
//!
//! The ten undocumented 8085 opcodes (DSUB, ARHL, RDEL, LDHI, LDSI, RSTV,
//! SHLX, LHLX, JNK, JK) are implemented, as are the undocumented V (bit 1,
//! two's-complement overflow) and K (bit 5, "X5"/UI) flags, following Ken
//! Shirriff's die analysis: V is set by the 8-bit arithmetic group (ADD/ADC/
//! SUB/SBB/CMP and immediates, INR, DCR) and DSUB, and cleared by ANA/XRA/ORA;
//! K = S xor V after those, and flags a 16-bit wrap after INX/DCX.  Other
//! instructions leave V and K alone; that part is a best guess.  Bit 3 of the
//! flag byte always reads 0.  The documented flags are verified against the
//! real-silicon CRCs of the 8085 instruction exerciser (tests/data/8085EXM.COM).
//!
//! Timing model: `step` returns the T-states of the instruction executed, or
//! 12 for an interrupt acknowledge (the RST-like sequence of a 6-state M1 and
//! two stack writes), or 4 while halted with nothing to wake the CPU.

use std::fmt::Write as _;

use crate::cpu::Bus8085;

// Flag bits of the PSW low byte: S Z K AC 0 P V CY.
pub const FLAG_S: u8 = 0x80;
pub const FLAG_Z: u8 = 0x40;
/// Undocumented "K" / X5 / UI flag.
pub const FLAG_K: u8 = 0x20;
pub const FLAG_AC: u8 = 0x10;
pub const FLAG_P: u8 = 0x04;
/// Undocumented two's-complement overflow flag.
pub const FLAG_V: u8 = 0x02;
pub const FLAG_CY: u8 = 0x01;

/// Interrupt vectors.
pub const VEC_TRAP: u16 = 0x0024;
pub const VEC_RST55: u16 = 0x002C;
pub const VEC_RST65: u16 = 0x0034;
pub const VEC_RST75: u16 = 0x003C;

// Bits of `lines`, chosen to line up with the SIM/RIM mask bits 0..2.
const LINE_55: u8 = 0x01;
const LINE_65: u8 = 0x02;
const LINE_75: u8 = 0x04;
const LINE_INTR: u8 = 0x08; // never masked by SIM

/// T-states charged for an interrupt acknowledge (same as an RST instruction).
const INT_ACK_CYCLES: u32 = 12;
/// T-states reported per `step` while halted with nothing to do.
const HALT_IDLE_CYCLES: u32 = 4;

/// S, Z and P for every 8-bit result.
static SZP: [u8; 256] = build_szp();

const fn build_szp() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let v = i as u8;
        let mut f = v & FLAG_S;
        if v == 0 {
            f |= FLAG_Z;
        }
        if v.count_ones() & 1 == 0 {
            f |= FLAG_P;
        }
        t[i] = f;
        i += 1;
    }
    t
}

/// Base T-states per opcode (8085A datasheet).  Conditional jumps, calls,
/// returns and RSTV list the not-taken figure; the extra states for a taken
/// branch are added where the condition is evaluated.
#[rustfmt::skip]
static CYCLES: [u8; 256] = [
/*        0  1  2  3  4  5  6  7  8  9  A  B  C  D  E  F */
/* 0 */   4,10, 7, 6, 4, 4, 7, 4,10,10, 7, 6, 4, 4, 7, 4,
/* 1 */   7,10, 7, 6, 4, 4, 7, 4,10,10, 7, 6, 4, 4, 7, 4,
/* 2 */   4,10,16, 6, 4, 4, 7, 4,10,10,16, 6, 4, 4, 7, 4,
/* 3 */   4,10,13, 6,10,10,10, 4,10,10,13, 6, 4, 4, 7, 4,
/* 4 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 5 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 6 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 7 */   7, 7, 7, 7, 7, 7, 5, 7, 4, 4, 4, 4, 4, 4, 7, 4,
/* 8 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* 9 */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* A */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* B */   4, 4, 4, 4, 4, 4, 7, 4, 4, 4, 4, 4, 4, 4, 7, 4,
/* C */   6,10, 7,10, 9,12, 7,12, 6,10, 7, 6, 9,18, 7,12,
/* D */   6,10, 7,10, 9,12, 7,12, 6,10, 7,10, 9, 7, 7,12,
/* E */   6,10, 7,16, 9,12, 7,12, 6, 6, 7, 4, 9,10, 7,12,
/* F */   6,10, 7, 4, 9,12, 7,12, 6, 6, 7, 4, 9, 7, 7,12,
];

/// Extra T-states for a taken conditional jump / call / return.
const JCC_TAKEN: u32 = 3;
const CCC_TAKEN: u32 = 9;
const RCC_TAKEN: u32 = 6;

// Register file indices, matching the 3-bit register field of opcodes.
const B: usize = 0;
const C: usize = 1;
const D: usize = 2;
const E: usize = 3;
const H: usize = 4;
const L: usize = 5;
const A: usize = 7;

/// Snapshot of the programmer-visible registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regs8085 {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub ie: bool,
}

/// Intel 8085A CPU state.
#[derive(Clone, Debug)]
pub struct I8085 {
    /// B C D E H L (unused) A, indexed by the opcode register field.
    r: [u8; 8],
    f: u8,
    sp: u16,
    pc: u16,

    /// Interrupt enable flip-flop.
    ie: bool,
    /// Set by EI: maskable interrupts are not accepted until the instruction
    /// after EI has completed.
    ei_delay: bool,
    halted: bool,

    /// SIM mask bits: bit0 = M5.5, bit1 = M6.5, bit2 = M7.5.
    masks: u8,
    /// Request lines: RST5.5 level, RST6.5 level, RST7.5 flip-flop, INTR level.
    lines: u8,
    intr_opcode: u8,
    trap_level: bool,
    /// TRAP edge flip-flop, valid only while the line stays high.
    trap_pending: bool,
    /// IE as it was when a TRAP was taken, reported by the next RIM.
    trap_saved_ie: Option<bool>,

    sid: bool,
    sod: bool,
}

impl Default for I8085 {
    fn default() -> Self {
        Self::new()
    }
}

impl I8085 {
    pub fn new() -> Self {
        let mut cpu = I8085 {
            r: [0; 8],
            f: 0,
            sp: 0,
            pc: 0,
            ie: false,
            ei_delay: false,
            halted: false,
            masks: 0x07,
            lines: 0,
            intr_opcode: 0xFF,
            trap_level: false,
            trap_pending: false,
            trap_saved_ie: None,
            sid: false,
            sod: false,
        };
        cpu.reset();
        cpu
    }

    /// RESET IN: PC=0, interrupts disabled, RST 5.5/6.5/7.5 masked, the
    /// RST 7.5 flip-flop cleared, SOD low.  General registers are unaffected
    /// (undefined on real hardware).  External line levels are retained.
    pub fn reset(&mut self) {
        self.pc = 0;
        self.ie = false;
        self.ei_delay = false;
        self.halted = false;
        self.masks = 0x07;
        self.lines &= !LINE_75;
        self.trap_pending = false;
        self.trap_saved_ie = None;
        self.sod = false;
    }

    // ------------------------------------------------------------------
    // External signals
    // ------------------------------------------------------------------

    /// RST 5.5 input (level-triggered).
    pub fn set_rst55(&mut self, level: bool) {
        if level {
            self.lines |= LINE_55;
        } else {
            self.lines &= !LINE_55;
        }
    }

    /// RST 6.5 input (level-triggered).
    pub fn set_rst65(&mut self, level: bool) {
        if level {
            self.lines |= LINE_65;
        } else {
            self.lines &= !LINE_65;
        }
    }

    /// A rising edge on RST 7.5: sets the RST 7.5 flip-flop (even while
    /// masked).  It is cleared on acknowledge, by SIM with R7.5 set, or reset.
    pub fn pulse_rst75(&mut self) {
        self.lines |= LINE_75;
    }

    /// TRAP input (edge- and level-sensitive, non-maskable): a rising edge
    /// arms it, and it is taken only while the line is still high.
    pub fn set_trap(&mut self, level: bool) {
        if level && !self.trap_level {
            self.trap_pending = true;
        } else if !level {
            self.trap_pending = false;
        }
        self.trap_level = level;
    }

    /// INTR input (level-triggered) with the opcode the interrupting device
    /// places on the bus during INTA.  Only single-byte RST n opcodes are
    /// supported; any other byte is treated as an RST to `opcode & 0x38`.
    pub fn set_intr(&mut self, level: bool, rst_opcode: u8) {
        if level {
            self.lines |= LINE_INTR;
        } else {
            self.lines &= !LINE_INTR;
        }
        self.intr_opcode = rst_opcode;
    }

    /// Serial input data line, read by RIM bit 7.
    pub fn set_sid(&mut self, level: bool) {
        self.sid = level;
    }

    /// Serial output data latch, written by SIM.
    pub fn sod(&self) -> bool {
        self.sod
    }

    // ------------------------------------------------------------------
    // Accessors
    // ------------------------------------------------------------------

    pub fn halted(&self) -> bool {
        self.halted
    }

    pub fn pc(&self) -> u16 {
        self.pc
    }

    pub fn sp(&self) -> u16 {
        self.sp
    }

    pub fn set_pc(&mut self, pc: u16) {
        self.pc = pc;
    }

    pub fn set_sp(&mut self, sp: u16) {
        self.sp = sp;
    }

    /// Interrupt enable flip-flop.
    pub fn ie(&self) -> bool {
        self.ie
    }

    /// SIM interrupt masks (bit0 = 5.5, bit1 = 6.5, bit2 = 7.5; 1 = masked).
    pub fn interrupt_masks(&self) -> u8 {
        self.masks
    }

    pub fn regs(&self) -> Regs8085 {
        Regs8085 {
            a: self.r[A],
            f: self.f,
            b: self.r[B],
            c: self.r[C],
            d: self.r[D],
            e: self.r[E],
            h: self.r[H],
            l: self.r[L],
            sp: self.sp,
            pc: self.pc,
            ie: self.ie,
        }
    }

    /// Load all registers (debugger / test use).  Bit 3 of F is forced to 0.
    pub fn set_regs(&mut self, r: &Regs8085) {
        self.r[A] = r.a;
        self.f = r.f & !0x08;
        self.r[B] = r.b;
        self.r[C] = r.c;
        self.r[D] = r.d;
        self.r[E] = r.e;
        self.r[H] = r.h;
        self.r[L] = r.l;
        self.sp = r.sp;
        self.pc = r.pc;
        self.ie = r.ie;
        self.ei_delay = false;
    }

    // ------------------------------------------------------------------
    // Register helpers
    // ------------------------------------------------------------------

    #[inline(always)]
    fn bc(&self) -> u16 {
        u16::from_be_bytes([self.r[B], self.r[C]])
    }

    #[inline(always)]
    fn de(&self) -> u16 {
        u16::from_be_bytes([self.r[D], self.r[E]])
    }

    #[inline(always)]
    fn hl(&self) -> u16 {
        u16::from_be_bytes([self.r[H], self.r[L]])
    }

    #[inline(always)]
    fn set_de(&mut self, v: u16) {
        [self.r[D], self.r[E]] = v.to_be_bytes();
    }

    #[inline(always)]
    fn set_hl(&mut self, v: u16) {
        [self.r[H], self.r[L]] = v.to_be_bytes();
    }

    /// Register pair by the 2-bit field of LXI/INX/DCX/DAD: BC, DE, HL, SP.
    #[inline(always)]
    fn rp(&self, idx: u8) -> u16 {
        match idx & 3 {
            0 => self.bc(),
            1 => self.de(),
            2 => self.hl(),
            _ => self.sp,
        }
    }

    #[inline(always)]
    fn set_rp(&mut self, idx: u8, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        match idx & 3 {
            3 => self.sp = v,
            i => {
                let i = (i as usize) * 2;
                self.r[i] = hi;
                self.r[i + 1] = lo;
            }
        }
    }

    /// 8-bit operand by register field; 6 means memory at (HL).
    #[inline(always)]
    fn get_r<Bs: Bus8085 + ?Sized>(&self, bus: &mut Bs, idx: u8) -> u8 {
        let idx = (idx & 7) as usize;
        if idx == 6 {
            bus.mem_read(self.hl())
        } else {
            self.r[idx]
        }
    }

    #[inline(always)]
    fn set_r<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs, idx: u8, v: u8) {
        let idx = (idx & 7) as usize;
        if idx == 6 {
            bus.mem_write(self.hl(), v);
        } else {
            self.r[idx] = v;
        }
    }

    #[inline(always)]
    fn fetch8<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs) -> u8 {
        let v = bus.mem_read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline(always)]
    fn fetch16<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs) -> u16 {
        let lo = self.fetch8(bus);
        let hi = self.fetch8(bus);
        u16::from_le_bytes([lo, hi])
    }

    #[inline(always)]
    fn read16<Bs: Bus8085 + ?Sized>(bus: &mut Bs, addr: u16) -> u16 {
        let lo = bus.mem_read(addr);
        let hi = bus.mem_read(addr.wrapping_add(1));
        u16::from_le_bytes([lo, hi])
    }

    #[inline(always)]
    fn write16<Bs: Bus8085 + ?Sized>(bus: &mut Bs, addr: u16, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        bus.mem_write(addr, lo);
        bus.mem_write(addr.wrapping_add(1), hi);
    }

    #[inline(always)]
    fn push<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs, v: u16) {
        let [lo, hi] = v.to_le_bytes();
        self.sp = self.sp.wrapping_sub(1);
        bus.mem_write(self.sp, hi);
        self.sp = self.sp.wrapping_sub(1);
        bus.mem_write(self.sp, lo);
    }

    #[inline(always)]
    fn pop<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs) -> u16 {
        let lo = bus.mem_read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        let hi = bus.mem_read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        u16::from_le_bytes([lo, hi])
    }

    /// Condition field of Jcc/Ccc/Rcc: NZ Z NC C PO PE P M.
    #[inline(always)]
    fn cond(&self, cc: u8) -> bool {
        const MASK: [u8; 4] = [FLAG_Z, FLAG_CY, FLAG_P, FLAG_S];
        let set = self.f & MASK[((cc >> 1) & 3) as usize] != 0;
        set == (cc & 1 != 0)
    }

    // ------------------------------------------------------------------
    // ALU
    // ------------------------------------------------------------------

    /// V and K for an 8-bit arithmetic result.  V is two's-complement
    /// overflow; K is taken as the sign of the true (9-bit) signed result,
    /// i.e. S xor V, which is what the "O1.O2 + O1.R + O2.R" formula from
    /// the undocumented-8085 literature reduces to.
    #[inline(always)]
    fn vk(overflow: bool, result: u8) -> u8 {
        let v = overflow as u8;
        let k = (result >> 7) ^ v;
        (v << 1) | (k << 5)
    }

    /// Flags after ANA/XRA/ORA (AC added by the caller for ANA): CY and V
    /// cleared, K = S.
    #[inline(always)]
    fn logic_flags(res: u8) -> u8 {
        SZP[res as usize] | ((res >> 2) & FLAG_K)
    }

    #[inline(always)]
    fn add(&mut self, v: u8, carry: u8) {
        let a = self.r[A];
        let wide = a as u16 + v as u16 + carry as u16;
        let res = wide as u8;
        let ovf = (a ^ res) & (v ^ res) & 0x80 != 0;
        self.f =
            SZP[res as usize] | (wide >> 8) as u8 | ((a ^ v ^ res) & FLAG_AC) | Self::vk(ovf, res);
        self.r[A] = res;
    }

    /// A - v - borrow, returning the result.  AC follows the 8080/8085
    /// convention of a complement-add: it is the carry out of bit 3 of
    /// A + ~v + !borrow, i.e. set when there is *no* half-borrow.
    #[inline(always)]
    fn sub(&mut self, v: u8, borrow: u8) -> u8 {
        let a = self.r[A];
        let wide = (a as u16)
            .wrapping_sub(v as u16)
            .wrapping_sub(borrow as u16);
        let res = wide as u8;
        let ovf = (a ^ v) & (a ^ res) & 0x80 != 0;
        self.f = SZP[res as usize]
            | ((wide >> 8) as u8 & FLAG_CY)
            | (!(a ^ v ^ res) & FLAG_AC)
            | Self::vk(ovf, res);
        res
    }

    #[inline(always)]
    fn alu(&mut self, op: u8, v: u8) {
        match op & 7 {
            0 => self.add(v, 0),
            1 => self.add(v, self.f & FLAG_CY),
            2 => self.r[A] = self.sub(v, 0),
            3 => self.r[A] = self.sub(v, self.f & FLAG_CY),
            4 => {
                // ANA: on the 8085 AC is always set (the 8080 ORs bit 3s).
                // V is cleared, so K = S xor V reduces to S.
                self.r[A] &= v;
                self.f = Self::logic_flags(self.r[A]) | FLAG_AC;
            }
            5 => {
                self.r[A] ^= v;
                self.f = Self::logic_flags(self.r[A]);
            }
            6 => {
                self.r[A] |= v;
                self.f = Self::logic_flags(self.r[A]);
            }
            _ => {
                self.sub(v, 0);
            }
        }
    }

    #[inline(always)]
    fn inr(&mut self, v: u8) -> u8 {
        let res = v.wrapping_add(1);
        let ac = if res & 0x0F == 0 { FLAG_AC } else { 0 };
        self.f = (self.f & FLAG_CY) | SZP[res as usize] | ac | Self::vk(res == 0x80, res);
        res
    }

    #[inline(always)]
    fn dcr(&mut self, v: u8) -> u8 {
        let res = v.wrapping_sub(1);
        // DCR is an add of 0xFF: AC is the carry out of bit 3.
        let ac = if res & 0x0F != 0x0F { FLAG_AC } else { 0 };
        self.f = (self.f & FLAG_CY) | SZP[res as usize] | ac | Self::vk(res == 0x7F, res);
        res
    }

    fn daa(&mut self) {
        let a = self.r[A];
        let mut adj = 0u8;
        let mut cy = self.f & FLAG_CY;
        if self.f & FLAG_AC != 0 || a & 0x0F > 9 {
            adj |= 0x06;
        }
        if cy != 0 || a > 0x99 {
            adj |= 0x60;
            cy = FLAG_CY;
        }
        let res = a.wrapping_add(adj);
        self.f = (self.f & (FLAG_K | FLAG_V)) | SZP[res as usize] | ((a ^ res) & FLAG_AC) | cy;
        self.r[A] = res;
    }

    /// INX/DCX set K when the pair wraps (FFFF->0000 / 0000->FFFF).
    #[inline(always)]
    fn set_k(&mut self, wrapped: bool) {
        self.f = (self.f & !FLAG_K) | if wrapped { FLAG_K } else { 0 };
    }

    // ------------------------------------------------------------------
    // Interrupts
    // ------------------------------------------------------------------

    #[inline(always)]
    fn interrupt_ready(&self) -> bool {
        self.trap_pending || (self.ie && !self.ei_delay && (self.lines & !self.masks) != 0)
    }

    /// Accept the highest-priority pending interrupt.  Caller has checked
    /// `interrupt_ready`.
    fn take_interrupt<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs) -> u32 {
        let vector = if self.trap_pending {
            self.trap_pending = false;
            self.trap_saved_ie = Some(self.ie);
            VEC_TRAP
        } else {
            let req = self.lines & !self.masks;
            if req & LINE_75 != 0 {
                self.lines &= !LINE_75;
                VEC_RST75
            } else if req & LINE_65 != 0 {
                VEC_RST65
            } else if req & LINE_55 != 0 {
                VEC_RST55
            } else {
                bus.int_ack().unwrap_or(u16::from(self.intr_opcode & 0x38))
            }
        };
        self.halted = false;
        self.ie = false;
        self.ei_delay = false;
        let pc = self.pc;
        self.push(bus, pc);
        self.pc = vector;
        INT_ACK_CYCLES
    }

    // ------------------------------------------------------------------
    // Execution
    // ------------------------------------------------------------------

    /// Execute one instruction, or accept one pending interrupt.  Returns the
    /// T-states consumed.  While halted, returns 4 unless an interrupt wakes
    /// the CPU.
    pub fn step<Bs: Bus8085 + ?Sized>(&mut self, bus: &mut Bs) -> u32 {
        if self.interrupt_ready() {
            return self.take_interrupt(bus);
        }
        // The instruction after EI completes before interrupts are sampled.
        self.ei_delay = false;
        if self.halted {
            return HALT_IDLE_CYCLES;
        }

        let op = self.fetch8(bus);
        let mut cycles = CYCLES[op as usize] as u32;

        match op {
            0x00 => {}

            // LXI rp,d16
            0x01 | 0x11 | 0x21 | 0x31 => {
                let v = self.fetch16(bus);
                self.set_rp(op >> 4, v);
            }
            // STAX B / STAX D
            0x02 | 0x12 => {
                let addr = self.rp(op >> 4);
                bus.mem_write(addr, self.r[A]);
            }
            // LDAX B / LDAX D
            0x0A | 0x1A => {
                let addr = self.rp(op >> 4);
                self.r[A] = bus.mem_read(addr);
            }
            // INX rp
            0x03 | 0x13 | 0x23 | 0x33 => {
                let v = self.rp(op >> 4).wrapping_add(1);
                self.set_rp(op >> 4, v);
                self.set_k(v == 0);
            }
            // DCX rp
            0x0B | 0x1B | 0x2B | 0x3B => {
                let v = self.rp(op >> 4).wrapping_sub(1);
                self.set_rp(op >> 4, v);
                self.set_k(v == 0xFFFF);
            }
            // DAD rp
            0x09 | 0x19 | 0x29 | 0x39 => {
                let (res, carry) = self.hl().overflowing_add(self.rp(op >> 4));
                self.set_hl(res);
                self.f = (self.f & !FLAG_CY) | carry as u8;
            }
            // INR r
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let idx = op >> 3;
                let v = self.get_r(bus, idx);
                let v = self.inr(v);
                self.set_r(bus, idx, v);
            }
            // DCR r
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let idx = op >> 3;
                let v = self.get_r(bus, idx);
                let v = self.dcr(v);
                self.set_r(bus, idx, v);
            }
            // MVI r,d8
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => {
                let v = self.fetch8(bus);
                self.set_r(bus, op >> 3, v);
            }
            // RLC
            0x07 => {
                let a = self.r[A].rotate_left(1);
                self.r[A] = a;
                self.f = (self.f & !FLAG_CY) | (a & 1);
            }
            // RRC
            0x0F => {
                let a = self.r[A];
                self.f = (self.f & !FLAG_CY) | (a & 1);
                self.r[A] = a.rotate_right(1);
            }
            // RAL
            0x17 => {
                let a = self.r[A];
                self.r[A] = (a << 1) | (self.f & FLAG_CY);
                self.f = (self.f & !FLAG_CY) | (a >> 7);
            }
            // RAR
            0x1F => {
                let a = self.r[A];
                self.r[A] = (a >> 1) | ((self.f & FLAG_CY) << 7);
                self.f = (self.f & !FLAG_CY) | (a & 1);
            }
            // SHLD a16
            0x22 => {
                let addr = self.fetch16(bus);
                Self::write16(bus, addr, self.hl());
            }
            // LHLD a16
            0x2A => {
                let addr = self.fetch16(bus);
                let v = Self::read16(bus, addr);
                self.set_hl(v);
            }
            // STA a16
            0x32 => {
                let addr = self.fetch16(bus);
                bus.mem_write(addr, self.r[A]);
            }
            // LDA a16
            0x3A => {
                let addr = self.fetch16(bus);
                self.r[A] = bus.mem_read(addr);
            }
            0x27 => self.daa(),
            // CMA (no flags)
            0x2F => self.r[A] = !self.r[A],
            // STC
            0x37 => self.f |= FLAG_CY,
            // CMC
            0x3F => self.f ^= FLAG_CY,

            // RIM
            0x20 => {
                let ie = self.trap_saved_ie.take().unwrap_or(self.ie);
                self.r[A] = ((self.sid as u8) << 7)
                    | ((self.lines & (LINE_55 | LINE_65 | LINE_75)) << 4)
                    | ((ie as u8) << 3)
                    | self.masks;
            }
            // SIM
            0x30 => {
                let a = self.r[A];
                if a & 0x08 != 0 {
                    self.masks = a & 0x07;
                }
                if a & 0x10 != 0 {
                    self.lines &= !LINE_75;
                }
                if a & 0x40 != 0 {
                    self.sod = a & 0x80 != 0;
                }
            }

            // --- undocumented 8085 opcodes ---
            // DSUB: HL <- HL - BC
            0x08 => {
                let hl = self.hl();
                let bc = self.bc();
                let (res, borrow) = hl.overflowing_sub(bc);
                let ovf = (hl ^ bc) & (hl ^ res) & 0x8000 != 0;
                let [rh, _] = res.to_be_bytes();
                let mut f = (SZP[rh as usize] & !FLAG_Z) | borrow as u8;
                if res == 0 {
                    f |= FLAG_Z;
                }
                f |= !((hl >> 8) as u8 ^ (bc >> 8) as u8 ^ rh) & FLAG_AC;
                f |= Self::vk(ovf, rh);
                self.f = f;
                self.set_hl(res);
            }
            // ARHL: arithmetic shift right HL, CY <- L0
            0x10 => {
                let hl = self.hl();
                self.f = (self.f & !FLAG_CY) | (hl as u8 & 1);
                self.set_hl((hl & 0x8000) | (hl >> 1));
            }
            // RDEL: rotate DE left through carry; V set if the sign changed
            0x18 => {
                let de = self.de();
                let res = (de << 1) | (self.f & FLAG_CY) as u16;
                let cy = (de >> 15) as u8;
                let v = if (res ^ de) & 0x8000 != 0 { FLAG_V } else { 0 };
                self.f = (self.f & !(FLAG_CY | FLAG_V)) | cy | v;
                self.set_de(res);
            }
            // LDHI d8: DE <- HL + d8
            0x28 => {
                let n = self.fetch8(bus) as u16;
                let v = self.hl().wrapping_add(n);
                self.set_de(v);
            }
            // LDSI d8: DE <- SP + d8
            0x38 => {
                let n = self.fetch8(bus) as u16;
                let v = self.sp.wrapping_add(n);
                self.set_de(v);
            }
            // RSTV: RST 8 (to 0x0040) if V
            0xCB => {
                if self.f & FLAG_V != 0 {
                    cycles += RCC_TAKEN;
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = 0x0040;
                }
            }
            // SHLX: (DE) <- HL
            0xD9 => Self::write16(bus, self.de(), self.hl()),
            // LHLX: HL <- (DE)
            0xED => {
                let v = Self::read16(bus, self.de());
                self.set_hl(v);
            }
            // JNK / JK a16
            0xDD | 0xFD => {
                let addr = self.fetch16(bus);
                if (self.f & FLAG_K != 0) == (op == 0xFD) {
                    self.pc = addr;
                    cycles += JCC_TAKEN;
                }
            }

            0x76 => self.halted = true,

            // MOV dst,src
            0x40..=0x7F => {
                let v = self.get_r(bus, op);
                self.set_r(bus, op >> 3, v);
            }

            // ALU A,r
            0x80..=0xBF => {
                let v = self.get_r(bus, op);
                self.alu(op >> 3, v);
            }
            // ALU A,d8
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let v = self.fetch8(bus);
                self.alu(op >> 3, v);
            }

            // Rcc
            0xC0 | 0xC8 | 0xD0 | 0xD8 | 0xE0 | 0xE8 | 0xF0 | 0xF8 => {
                if self.cond(op >> 3) {
                    cycles += RCC_TAKEN;
                    self.pc = self.pop(bus);
                }
            }
            // Jcc
            0xC2 | 0xCA | 0xD2 | 0xDA | 0xE2 | 0xEA | 0xF2 | 0xFA => {
                let addr = self.fetch16(bus);
                if self.cond(op >> 3) {
                    cycles += JCC_TAKEN;
                    self.pc = addr;
                }
            }
            // Ccc
            0xC4 | 0xCC | 0xD4 | 0xDC | 0xE4 | 0xEC | 0xF4 | 0xFC => {
                let addr = self.fetch16(bus);
                if self.cond(op >> 3) {
                    cycles += CCC_TAKEN;
                    let pc = self.pc;
                    self.push(bus, pc);
                    self.pc = addr;
                }
            }
            // RST n
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = (op & 0x38) as u16;
            }
            // POP B/D/H
            0xC1 | 0xD1 | 0xE1 => {
                let v = self.pop(bus);
                self.set_rp((op >> 4) & 3, v);
            }
            // POP PSW
            0xF1 => {
                let [f, a] = self.pop(bus).to_le_bytes();
                self.f = f & !0x08;
                self.r[A] = a;
            }
            // PUSH B/D/H
            0xC5 | 0xD5 | 0xE5 => {
                let v = self.rp((op >> 4) & 3);
                self.push(bus, v);
            }
            // PUSH PSW
            0xF5 => {
                let v = u16::from_le_bytes([self.f, self.r[A]]);
                self.push(bus, v);
            }
            0xC3 => self.pc = self.fetch16(bus),
            0xCD => {
                let addr = self.fetch16(bus);
                let pc = self.pc;
                self.push(bus, pc);
                self.pc = addr;
            }
            0xC9 => self.pc = self.pop(bus),
            // OUT d8
            0xD3 => {
                let port = self.fetch8(bus);
                bus.io_write(port, self.r[A]);
            }
            // IN d8
            0xDB => {
                let port = self.fetch8(bus);
                self.r[A] = bus.io_read(port);
            }
            // XTHL
            0xE3 => {
                let v = Self::read16(bus, self.sp);
                Self::write16(bus, self.sp, self.hl());
                self.set_hl(v);
            }
            // PCHL
            0xE9 => self.pc = self.hl(),
            // XCHG
            0xEB => {
                self.r.swap(D, H);
                self.r.swap(E, L);
            }
            // DI
            0xF3 => {
                self.ie = false;
                self.ei_delay = false;
            }
            // SPHL
            0xF9 => self.sp = self.hl(),
            // EI
            0xFB => {
                self.ie = true;
                self.ei_delay = true;
            }
        }
        cycles
    }

    // ------------------------------------------------------------------
    // Disassembler
    // ------------------------------------------------------------------

    /// Disassemble the instruction at `addr`.  Returns its text and length.
    /// Reads memory through the bus, so avoid it on buses with read side
    /// effects.
    #[rustfmt::skip]
    pub fn disassemble<Bs: Bus8085 + ?Sized>(&self, bus: &mut Bs, addr: u16) -> (String, u16) {
        const REG: [&str; 8] = ["B", "C", "D", "E", "H", "L", "M", "A"];
        const RP: [&str; 4] = ["B", "D", "H", "SP"];
        const RPP: [&str; 4] = ["B", "D", "H", "PSW"];
        const CC: [&str; 8] = ["NZ", "Z", "NC", "C", "PO", "PE", "P", "M"];
        const ALU: [&str; 8] = ["ADD", "ADC", "SUB", "SBB", "ANA", "XRA", "ORA", "CMP"];
        const ALUI: [&str; 8] = ["ADI", "ACI", "SUI", "SBI", "ANI", "XRI", "ORI", "CPI"];

        let op = bus.mem_read(addr);
        let b1 = bus.mem_read(addr.wrapping_add(1));
        let b2 = bus.mem_read(addr.wrapping_add(2));
        let w = u16::from_le_bytes([b1, b2]);
        let r_dst = REG[((op >> 3) & 7) as usize];
        let r_src = REG[(op & 7) as usize];
        let rp = RP[((op >> 4) & 3) as usize];
        let cc = CC[((op >> 3) & 7) as usize];

        let mut s = String::new();
        let len: u16 = match op {
            0x00 => { s.push_str("NOP"); 1 }
            0x01 | 0x11 | 0x21 | 0x31 => { let _ = write!(s, "LXI {rp},{w:04X}h"); 3 }
            0x02 | 0x12 => { let _ = write!(s, "STAX {rp}"); 1 }
            0x0A | 0x1A => { let _ = write!(s, "LDAX {rp}"); 1 }
            0x03 | 0x13 | 0x23 | 0x33 => { let _ = write!(s, "INX {rp}"); 1 }
            0x0B | 0x1B | 0x2B | 0x3B => { let _ = write!(s, "DCX {rp}"); 1 }
            0x09 | 0x19 | 0x29 | 0x39 => { let _ = write!(s, "DAD {rp}"); 1 }
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => { let _ = write!(s, "INR {r_dst}"); 1 }
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => { let _ = write!(s, "DCR {r_dst}"); 1 }
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => { let _ = write!(s, "MVI {r_dst},{b1:02X}h"); 2 }
            0x07 => { s.push_str("RLC"); 1 }
            0x0F => { s.push_str("RRC"); 1 }
            0x17 => { s.push_str("RAL"); 1 }
            0x1F => { s.push_str("RAR"); 1 }
            0x22 => { let _ = write!(s, "SHLD {w:04X}h"); 3 }
            0x2A => { let _ = write!(s, "LHLD {w:04X}h"); 3 }
            0x32 => { let _ = write!(s, "STA {w:04X}h"); 3 }
            0x3A => { let _ = write!(s, "LDA {w:04X}h"); 3 }
            0x27 => { s.push_str("DAA"); 1 }
            0x2F => { s.push_str("CMA"); 1 }
            0x37 => { s.push_str("STC"); 1 }
            0x3F => { s.push_str("CMC"); 1 }
            0x20 => { s.push_str("RIM"); 1 }
            0x30 => { s.push_str("SIM"); 1 }
            0x08 => { s.push_str("DSUB"); 1 }
            0x10 => { s.push_str("ARHL"); 1 }
            0x18 => { s.push_str("RDEL"); 1 }
            0x28 => { let _ = write!(s, "LDHI {b1:02X}h"); 2 }
            0x38 => { let _ = write!(s, "LDSI {b1:02X}h"); 2 }
            0xCB => { s.push_str("RSTV"); 1 }
            0xD9 => { s.push_str("SHLX"); 1 }
            0xED => { s.push_str("LHLX"); 1 }
            0xDD => { let _ = write!(s, "JNK {w:04X}h"); 3 }
            0xFD => { let _ = write!(s, "JK {w:04X}h"); 3 }
            0x76 => { s.push_str("HLT"); 1 }
            0x40..=0x7F => { let _ = write!(s, "MOV {r_dst},{r_src}"); 1 }
            0x80..=0xBF => { let _ = write!(s, "{} {r_src}", ALU[((op >> 3) & 7) as usize]); 1 }
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let _ = write!(s, "{} {b1:02X}h", ALUI[((op >> 3) & 7) as usize]);
                2
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 | 0xE0 | 0xE8 | 0xF0 | 0xF8 => { let _ = write!(s, "R{cc}"); 1 }
            0xC2 | 0xCA | 0xD2 | 0xDA | 0xE2 | 0xEA | 0xF2 | 0xFA => { let _ = write!(s, "J{cc} {w:04X}h"); 3 }
            0xC4 | 0xCC | 0xD4 | 0xDC | 0xE4 | 0xEC | 0xF4 | 0xFC => { let _ = write!(s, "C{cc} {w:04X}h"); 3 }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => { let _ = write!(s, "RST {}", (op >> 3) & 7); 1 }
            0xC1 | 0xD1 | 0xE1 | 0xF1 => { let _ = write!(s, "POP {}", RPP[((op >> 4) & 3) as usize]); 1 }
            0xC5 | 0xD5 | 0xE5 | 0xF5 => { let _ = write!(s, "PUSH {}", RPP[((op >> 4) & 3) as usize]); 1 }
            0xC3 => { let _ = write!(s, "JMP {w:04X}h"); 3 }
            0xCD => { let _ = write!(s, "CALL {w:04X}h"); 3 }
            0xC9 => { s.push_str("RET"); 1 }
            0xD3 => { let _ = write!(s, "OUT {b1:02X}h"); 2 }
            0xDB => { let _ = write!(s, "IN {b1:02X}h"); 2 }
            0xE3 => { s.push_str("XTHL"); 1 }
            0xE9 => { s.push_str("PCHL"); 1 }
            0xEB => { s.push_str("XCHG"); 1 }
            0xF3 => { s.push_str("DI"); 1 }
            0xF9 => { s.push_str("SPHL"); 1 }
            0xFB => { s.push_str("EI"); 1 }
        };
        (s, len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestBus {
        mem: Vec<u8>,
        io_out: Vec<(u8, u8)>,
        io_in: [u8; 256],
    }

    impl TestBus {
        fn new(program: &[u8]) -> Self {
            let mut mem = vec![0u8; 0x10000];
            mem[..program.len()].copy_from_slice(program);
            TestBus {
                mem,
                io_out: Vec::new(),
                io_in: [0; 256],
            }
        }
    }

    impl Bus8085 for TestBus {
        fn mem_read(&mut self, addr: u16) -> u8 {
            self.mem[addr as usize]
        }
        fn mem_write(&mut self, addr: u16, value: u8) {
            self.mem[addr as usize] = value;
        }
        fn io_read(&mut self, port: u8) -> u8 {
            self.io_in[port as usize]
        }
        fn io_write(&mut self, port: u8, value: u8) {
            self.io_out.push((port, value));
        }
    }

    /// Run `n` steps, returning total T-states.
    fn run(cpu: &mut I8085, bus: &mut TestBus, n: usize) -> u32 {
        (0..n).map(|_| cpu.step(bus)).sum()
    }

    fn cpu_with_sp() -> I8085 {
        let mut cpu = I8085::new();
        cpu.set_sp(0x8000);
        cpu
    }

    const DOC: u8 = FLAG_S | FLAG_Z | FLAG_AC | FLAG_P | FLAG_CY;

    #[test]
    fn reset_state() {
        let cpu = I8085::new();
        assert_eq!(cpu.pc(), 0);
        assert!(!cpu.ie());
        assert_eq!(cpu.interrupt_masks(), 0x07);
        assert!(!cpu.halted());
    }

    /// An 8259A answers the interrupt with a CALL to anywhere.
    #[test]
    fn intr_goes_where_the_interrupt_controller_sends_it() {
        struct WithController(TestBus);
        impl Bus8085 for WithController {
            fn mem_read(&mut self, addr: u16) -> u8 {
                self.0.mem_read(addr)
            }
            fn mem_write(&mut self, addr: u16, value: u8) {
                self.0.mem_write(addr, value);
            }
            fn io_read(&mut self, port: u8) -> u8 {
                self.0.io_read(port)
            }
            fn io_write(&mut self, port: u8, value: u8) {
                self.0.io_write(port, value);
            }
            fn int_ack(&mut self) -> Option<u16> {
                Some(0xfe28)
            }
        }
        // EI ; NOP ; NOP
        let mut bus = WithController(TestBus::new(&[0xfb, 0, 0]));
        let mut cpu = cpu_with_sp();
        cpu.set_intr(true, 0xff);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc() & 0xfff8, 0xfe28);
        assert_eq!(bus.0.mem[0x7ffe..0x8000], [2, 0], "the return address");
    }

    #[test]
    fn add_flags() {
        // MVI A,0x3A ; ADI 0xC6 -> 0x00, CY, AC, Z, P
        let mut bus = TestBus::new(&[0x3E, 0x3A, 0xC6, 0xC6]);
        let mut cpu = I8085::new();
        assert_eq!(run(&mut cpu, &mut bus, 2), 14);
        let r = cpu.regs();
        assert_eq!(r.a, 0x00);
        assert_eq!(r.f & DOC, FLAG_Z | FLAG_P | FLAG_CY | FLAG_AC);
        assert_eq!(r.f & FLAG_V, 0);

        // 0x7F + 1 = 0x80: S, AC, signed overflow
        let mut bus = TestBus::new(&[0x3E, 0x7F, 0xC6, 0x01]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        let r = cpu.regs();
        assert_eq!(r.a, 0x80);
        assert_eq!(r.f & DOC, FLAG_S | FLAG_AC);
        assert_ne!(r.f & FLAG_V, 0);
    }

    #[test]
    fn adc_sbb_carry_chain() {
        // STC ; MVI A,0x10 ; ACI 0x0F -> 0x20 (AC set)
        let mut bus = TestBus::new(&[0x37, 0x3E, 0x10, 0xCE, 0x0F]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x20);
        assert_eq!(cpu.regs().f & DOC, FLAG_AC);

        // STC ; MVI A,0x00 ; SBI 0x00 -> 0xFF, borrow
        let mut bus = TestBus::new(&[0x37, 0x3E, 0x00, 0xDE, 0x00]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0xFF);
        assert_eq!(cpu.regs().f & DOC, FLAG_S | FLAG_P | FLAG_CY);
    }

    #[test]
    fn sub_and_cmp_flags() {
        // MVI A,5 ; CPI 5 -> Z, no CY, AC (no half-borrow), A unchanged
        let mut bus = TestBus::new(&[0x3E, 0x05, 0xFE, 0x05]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.regs().a, 0x05);
        assert_eq!(cpu.regs().f & DOC, FLAG_Z | FLAG_P | FLAG_AC);

        // MVI A,0x10 ; SUI 0x01 -> 0x0F, half borrow => AC clear
        let mut bus = TestBus::new(&[0x3E, 0x10, 0xD6, 0x01]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.regs().a, 0x0F);
        assert_eq!(cpu.regs().f & DOC, FLAG_P);

        // MVI A,1 ; CPI 2 -> borrow, S
        let mut bus = TestBus::new(&[0x3E, 0x01, 0xFE, 0x02]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.regs().f & (FLAG_CY | FLAG_S | FLAG_Z), FLAG_CY | FLAG_S);
    }

    #[test]
    fn logical_ops_ac_behaviour() {
        // MVI A,0xF0 ; ANI 0x0F -> 0, Z P AC (8085 sets AC on ANA), CY clear
        let mut bus = TestBus::new(&[0x37, 0x3E, 0xF0, 0xE6, 0x0F]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().f & DOC, FLAG_Z | FLAG_P | FLAG_AC);

        // ANI sets AC ; ORI clears it
        let mut bus = TestBus::new(&[0x3E, 0x01, 0xE6, 0xFF, 0xF6, 0x02]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x03);
        assert_eq!(cpu.regs().f & DOC, FLAG_P);

        // XRA A -> 0, Z P, AC and CY clear
        let mut bus = TestBus::new(&[0x37, 0x3E, 0x55, 0xE6, 0xFF, 0xAF]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 4);
        assert_eq!(cpu.regs().a, 0);
        assert_eq!(cpu.regs().f & DOC, FLAG_Z | FLAG_P);
    }

    #[test]
    fn inr_dcr_preserve_carry() {
        // STC ; MVI B,0xFF ; INR B -> 0, Z P AC, CY kept
        let mut bus = TestBus::new(&[0x37, 0x06, 0xFF, 0x04, 0x05]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().b, 0);
        assert_eq!(cpu.regs().f & DOC, FLAG_Z | FLAG_P | FLAG_AC | FLAG_CY);
        // DCR B -> 0xFF, S P, no AC (borrow from bit 4), CY kept
        run(&mut cpu, &mut bus, 1);
        assert_eq!(cpu.regs().b, 0xFF);
        assert_eq!(cpu.regs().f & DOC, FLAG_S | FLAG_P | FLAG_CY);
    }

    #[test]
    fn inr_m_and_timing() {
        // LXI H,0x2000 ; INR M ; DCR M ; DCR M
        let mut bus = TestBus::new(&[0x21, 0x00, 0x20, 0x34, 0x35, 0x35]);
        bus.mem[0x2000] = 0x41;
        let mut cpu = I8085::new();
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(bus.mem[0x2000], 0x42);
        run(&mut cpu, &mut bus, 2);
        assert_eq!(bus.mem[0x2000], 0x40);
    }

    #[test]
    fn daa_cases() {
        // 0x15 + 0x27 = 0x3C -> DAA -> 0x42
        let mut bus = TestBus::new(&[0x3E, 0x15, 0xC6, 0x27, 0x27]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x42);
        assert_eq!(cpu.regs().f & FLAG_CY, 0);

        // 0x99 + 0x01 = 0x9A -> 0x00 with CY
        let mut bus = TestBus::new(&[0x3E, 0x99, 0xC6, 0x01, 0x27]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x00);
        assert_eq!(
            cpu.regs().f & (FLAG_CY | FLAG_Z | FLAG_AC),
            FLAG_CY | FLAG_Z | FLAG_AC
        );

        // 0x09 + 0x09 = 0x12 with AC -> 0x18
        let mut bus = TestBus::new(&[0x3E, 0x09, 0xC6, 0x09, 0x27]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x18);

        // 0x90 + 0x90 = 0x20 with CY -> 0x80, CY stays
        let mut bus = TestBus::new(&[0x3E, 0x90, 0xC6, 0x90, 0x27]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.regs().a, 0x80);
        assert_ne!(cpu.regs().f & FLAG_CY, 0);
    }

    #[test]
    fn rotates() {
        // MVI A,0x81 ; RLC -> 0x03 CY ; RRC -> 0x81 CY ; ORA A (CY=0); RAL -> 0x02 CY ; RAR -> 0x81 CY=0
        let mut bus = TestBus::new(&[0x3E, 0x81, 0x07, 0x0F, 0xB7, 0x17, 0x1F]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!((cpu.regs().a, cpu.regs().f & 1), (0x03, 1));
        run(&mut cpu, &mut bus, 1);
        assert_eq!((cpu.regs().a, cpu.regs().f & 1), (0x81, 1));
        run(&mut cpu, &mut bus, 2);
        assert_eq!((cpu.regs().a, cpu.regs().f & 1), (0x02, 1));
        run(&mut cpu, &mut bus, 1);
        assert_eq!((cpu.regs().a, cpu.regs().f & 1), (0x81, 0));
    }

    #[test]
    fn dad_and_16bit() {
        // LXI H,0xFFFF ; LXI B,0x0002 ; DAD B -> 0x0001 CY ; INX H ; DCX B ; XCHG
        let mut bus = TestBus::new(&[0x21, 0xFF, 0xFF, 0x01, 0x02, 0x00, 0x09, 0x23, 0x0B, 0xEB]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.hl(), 0x0001);
        assert_eq!(cpu.f & FLAG_CY, 1);
        assert_eq!(cpu.step(&mut bus), 6);
        assert_eq!(cpu.hl(), 0x0002);
        assert_eq!(cpu.step(&mut bus), 6);
        assert_eq!(cpu.bc(), 0x0001);
        cpu.step(&mut bus);
        assert_eq!(cpu.de(), 0x0002);
        assert_eq!(cpu.hl(), 0x0000);
    }

    #[test]
    fn inx_dcx_k_flag() {
        // LXI B,0xFFFF ; INX B -> K ; DCX B -> K ; DCX B -> no K
        let mut bus = TestBus::new(&[0x01, 0xFF, 0xFF, 0x03, 0x0B, 0x0B]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_ne!(cpu.f & FLAG_K, 0);
        run(&mut cpu, &mut bus, 1);
        assert_ne!(cpu.f & FLAG_K, 0);
        run(&mut cpu, &mut bus, 1);
        assert_eq!(cpu.f & FLAG_K, 0);
    }

    #[test]
    fn stack_push_pop_psw() {
        // LXI SP,0x9000 ; LXI B,0x1234 ; PUSH B ; POP D ; MVI A,0xAB ; STC ; PUSH PSW ; POP H ; PUSH H ; POP PSW
        let prog = [
            0x31, 0x00, 0x90, 0x01, 0x34, 0x12, 0xC5, 0xD1, 0x3E, 0xAB, 0x37, 0xF5, 0xE1, 0x21,
            0xFF, 0xD7, 0xE5, 0xF1,
        ];
        let mut bus = TestBus::new(&prog);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.sp(), 0x8FFE);
        assert_eq!(bus.mem[0x8FFF], 0x12);
        assert_eq!(bus.mem[0x8FFE], 0x34);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.de(), 0x1234);
        run(&mut cpu, &mut bus, 4);
        assert_eq!(cpu.regs().h, 0xAB);
        assert_eq!(cpu.regs().l & FLAG_CY, 1);
        run(&mut cpu, &mut bus, 3);
        // bit 3 of F is never set
        assert_eq!(cpu.regs().f, 0xF7);
        assert_eq!(cpu.regs().a, 0xD7);
        assert_eq!(cpu.sp(), 0x9000);
    }

    #[test]
    fn call_ret_timings() {
        // 0000: LXI SP,0x8000 ; CALL 0x0010 ; HLT
        // 0010: XRA A ; RNZ (not taken, 6) ; RZ (taken, 12)
        let mut prog = vec![0x31, 0x00, 0x80, 0xCD, 0x10, 0x00, 0x76];
        prog.resize(0x10, 0);
        prog.extend_from_slice(&[0xAF, 0xC0, 0xC8]);
        let mut bus = TestBus::new(&prog);
        let mut cpu = I8085::new();
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.step(&mut bus), 18);
        assert_eq!(cpu.pc(), 0x0010);
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.step(&mut bus), 6);
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.pc(), 0x0006);
        assert_eq!(cpu.step(&mut bus), 5);
        assert!(cpu.halted());
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.pc(), 0x0007);
    }

    #[test]
    fn conditional_call_and_jump_timings() {
        // XRA A ; CNZ 0x1234 (9) ; JNZ 0x1234 (7) ; JZ 0x0020 (10)
        let prog = [0xAF, 0xC4, 0x34, 0x12, 0xC2, 0x34, 0x12, 0xCA, 0x20, 0x00];
        let mut bus = TestBus::new(&prog);
        let mut cpu = cpu_with_sp();
        cpu.step(&mut bus);
        assert_eq!(cpu.step(&mut bus), 9);
        assert_eq!(cpu.step(&mut bus), 7);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.pc(), 0x0020);
        // MOV r,r = 4 ; MOV M,r = 7 ; XTHL = 16 ; SPHL = 6 ; PCHL = 6 ; RST = 12
        let mut bus = TestBus::new(&[0x41, 0x70, 0xE3, 0xF9, 0xE9]);
        let mut cpu = cpu_with_sp();
        let t: Vec<u32> = (0..5).map(|_| cpu.step(&mut bus)).collect();
        assert_eq!(t, vec![4, 7, 16, 6, 6]);
        let mut bus = TestBus::new(&[0xFF]);
        let mut cpu = cpu_with_sp();
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.pc(), 0x0038);
    }

    #[test]
    fn io_instructions() {
        // IN 0x10 ; OUT 0x20
        let mut bus = TestBus::new(&[0xDB, 0x10, 0xD3, 0x20]);
        bus.io_in[0x10] = 0x5A;
        let mut cpu = I8085::new();
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(bus.io_out, vec![(0x20, 0x5A)]);
    }

    #[test]
    fn rim_sim_masks() {
        // MVI A,0x0E (MSE, mask 6.5 and 7.5) ; SIM ; RIM
        let mut bus = TestBus::new(&[0x3E, 0x0E, 0x30, 0x20, 0xFB, 0x20]);
        let mut cpu = I8085::new();
        cpu.set_rst55(true);
        cpu.pulse_rst75();
        cpu.set_sid(true);
        run(&mut cpu, &mut bus, 3);
        // SID=1, I7.5 pending, I5.5 pending, IE=0, masks=110
        assert_eq!(cpu.regs().a, 0x80 | 0x40 | 0x10 | 0x06);
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.regs().a & 0x08, 0x08);
    }

    #[test]
    fn sim_resets_rst75_and_sod() {
        // MVI A,0xD8 (SOD=1, SDE, R7.5, MSE, masks 0) ; SIM ; RIM
        let mut bus = TestBus::new(&[0x3E, 0xD8, 0x30, 0x20]);
        let mut cpu = I8085::new();
        cpu.pulse_rst75();
        run(&mut cpu, &mut bus, 3);
        assert!(cpu.sod());
        assert_eq!(cpu.regs().a, 0x00);
        assert_eq!(cpu.interrupt_masks(), 0);
    }

    /// Program: unmask everything, EI, then NOPs.
    fn unmasked_ei_program() -> TestBus {
        // 0000: LXI SP,0x8000 ; MVI A,0x08 ; SIM ; EI ; NOP ; NOP ; NOP ...
        let mut prog = vec![0x31, 0x00, 0x80, 0x3E, 0x08, 0x30, 0xFB];
        prog.resize(0x20, 0x00);
        TestBus::new(&prog)
    }

    #[test]
    fn ei_delay() {
        let mut bus = unmasked_ei_program();
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3); // LXI, MVI, SIM
        cpu.set_rst65(true);
        cpu.step(&mut bus); // EI
        assert_eq!(cpu.pc(), 0x0007);
        assert!(cpu.ie());
        // The instruction after EI executes before the interrupt.
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.pc(), 0x0008);
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.pc(), VEC_RST65);
        assert!(!cpu.ie());
        assert_eq!(cpu.sp(), 0x7FFE);
        assert_eq!(bus.mem[0x7FFE], 0x08);
        assert_eq!(bus.mem[0x7FFF], 0x00);
    }

    #[test]
    fn interrupt_priority() {
        let mut bus = unmasked_ei_program();
        bus.mem[0x2C] = 0xFB; // EI at every vector, then NOP
        bus.mem[0x34] = 0xFB;
        bus.mem[0x3C] = 0xFB;
        bus.mem[0x24] = 0xFB;
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 5);
        cpu.set_rst55(true);
        cpu.set_rst65(true);
        cpu.pulse_rst75();
        cpu.set_trap(true);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_TRAP);
        cpu.set_trap(false);
        run(&mut cpu, &mut bus, 2); // EI, NOP
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_RST75);
        run(&mut cpu, &mut bus, 2);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_RST65);
        cpu.set_rst65(false);
        run(&mut cpu, &mut bus, 2);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_RST55);
        cpu.set_rst55(false);
        cpu.set_intr(true, 0xEF); // RST 5
        run(&mut cpu, &mut bus, 2);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), 0x0028);
    }

    #[test]
    fn masked_and_disabled_interrupts_ignored() {
        let mut bus = TestBus::new(&[0x00; 16]);
        let mut cpu = cpu_with_sp();
        cpu.set_rst55(true);
        cpu.set_rst65(true);
        cpu.pulse_rst75();
        // IE clear: nothing taken.
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.pc(), 3);
        // Enabled but masked (reset state): nothing taken.
        cpu.ie = true;
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.pc(), 6);
        // RST 7.5 flip-flop stayed latched while masked.
        cpu.masks = 0x03;
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_RST75);
        // Acknowledge cleared the flip-flop.
        assert_eq!(cpu.lines & LINE_75, 0);
    }

    #[test]
    fn hlt_wakes_on_interrupt() {
        // SIM unmask, EI, HLT
        let mut prog = vec![0x31, 0x00, 0x80, 0x3E, 0x08, 0x30, 0xFB, 0x76];
        prog.resize(0x40, 0);
        let mut bus = TestBus::new(&prog);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 4);
        assert_eq!(cpu.step(&mut bus), 5);
        assert!(cpu.halted());
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.step(&mut bus), 4);
        assert_eq!(cpu.pc(), 0x0008);
        cpu.pulse_rst75();
        assert_eq!(cpu.step(&mut bus), 12);
        assert!(!cpu.halted());
        assert_eq!(cpu.pc(), VEC_RST75);
        // Return address is the instruction after HLT.
        assert_eq!(bus.mem[0x7FFE], 0x08);
    }

    #[test]
    fn hlt_with_interrupts_disabled_only_trap_wakes() {
        let mut bus = TestBus::new(&[0x31, 0x00, 0x80, 0xF3, 0x76]);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        assert!(cpu.halted());
        cpu.masks = 0;
        cpu.set_rst55(true);
        assert_eq!(cpu.step(&mut bus), 4);
        assert!(cpu.halted());
        cpu.set_trap(true);
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.pc(), VEC_TRAP);
        assert!(!cpu.halted());
    }

    #[test]
    fn trap_needs_new_edge_and_rim_reports_prior_ie() {
        // EI ; NOP ; NOP...   TRAP handler at 0x24: RIM ; RIM
        let mut prog = vec![0x31, 0x00, 0x80, 0xFB, 0x00, 0x00, 0x00];
        prog.resize(0x24, 0);
        prog.extend_from_slice(&[0x20, 0x20]);
        let mut bus = TestBus::new(&prog);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 3);
        cpu.set_trap(true);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), VEC_TRAP);
        assert!(!cpu.ie());
        cpu.step(&mut bus); // RIM
        assert_eq!(
            cpu.regs().a & 0x08,
            0x08,
            "first RIM after TRAP shows prior IE"
        );
        // TRAP held high does not re-trigger.
        cpu.step(&mut bus); // RIM
        assert_eq!(cpu.regs().a & 0x08, 0x00);
        assert_eq!(cpu.pc(), 0x26);
        // A TRAP edge that goes away before being sampled is lost.
        cpu.set_trap(false);
        cpu.set_trap(true);
        cpu.set_trap(false);
        cpu.step(&mut bus);
        assert_eq!(cpu.pc(), 0x27);
    }

    #[test]
    fn di_cancels_and_ei_ei() {
        // EI ; DI ; NOP -- interrupt never taken
        let mut bus = TestBus::new(&[0xFB, 0xF3, 0x00, 0x00]);
        let mut cpu = cpu_with_sp();
        cpu.masks = 0;
        cpu.set_rst55(true);
        run(&mut cpu, &mut bus, 3);
        assert_eq!(cpu.pc(), 3);
    }

    #[test]
    fn undocumented_ops() {
        // LXI H,0x1000 ; LXI B,0x0001 ; DSUB -> 0x0FFF ; ARHL ; LDHI 0x10 ; SHLX ; LHLX
        let prog = [
            0x21, 0x00, 0x10, 0x01, 0x01, 0x00, 0x08, 0x10, 0x28, 0x10, 0xD9, 0xED,
        ];
        let mut bus = TestBus::new(&prog);
        let mut cpu = I8085::new();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.hl(), 0x0FFF);
        assert_eq!(cpu.f & FLAG_CY, 0);
        assert_eq!(cpu.step(&mut bus), 7);
        assert_eq!(cpu.hl(), 0x07FF);
        assert_eq!(cpu.f & FLAG_CY, 1);
        cpu.step(&mut bus);
        assert_eq!(cpu.de(), 0x080F);
        cpu.step(&mut bus);
        assert_eq!(bus.mem[0x080F], 0xFF);
        assert_eq!(bus.mem[0x0810], 0x07);
        cpu.set_hl(0);
        cpu.step(&mut bus);
        assert_eq!(cpu.hl(), 0x07FF);
    }

    #[test]
    fn rstv_and_jk() {
        // MVI A,0x7F ; ADI 1 (V set, K = S^V = 0) ; JK 0x0000 (not taken) ; JNK 0x0010
        let mut prog = vec![0x3E, 0x7F, 0xC6, 0x01, 0xFD, 0x00, 0x00, 0xDD, 0x10, 0x00];
        prog.resize(0x10, 0);
        prog.push(0xCB); // RSTV
        let mut bus = TestBus::new(&prog);
        let mut cpu = cpu_with_sp();
        run(&mut cpu, &mut bus, 2);
        assert_eq!(cpu.step(&mut bus), 7);
        assert_eq!(cpu.step(&mut bus), 10);
        assert_eq!(cpu.pc(), 0x0010);
        assert_eq!(cpu.step(&mut bus), 12);
        assert_eq!(cpu.pc(), 0x0040);
    }

    #[test]
    fn disassembler() {
        let prog = [
            0x21, 0x34, 0x12, 0x7E, 0xFE, 0x0A, 0xC4, 0x00, 0x20, 0x20, 0x30, 0xF5, 0xEF,
        ];
        let mut bus = TestBus::new(&prog);
        let cpu = I8085::new();
        let mut addr = 0u16;
        let mut out = Vec::new();
        while (addr as usize) < prog.len() {
            let (s, n) = cpu.disassemble(&mut bus, addr);
            out.push(s);
            addr += n;
        }
        assert_eq!(
            out,
            vec![
                "LXI H,1234h",
                "MOV A,M",
                "CPI 0Ah",
                "CNZ 2000h",
                "RIM",
                "SIM",
                "PUSH PSW",
                "RST 5"
            ]
        );
    }

    #[test]
    fn szp_table() {
        assert_eq!(SZP[0], FLAG_Z | FLAG_P);
        assert_eq!(SZP[1], 0);
        assert_eq!(SZP[3], FLAG_P);
        assert_eq!(SZP[0x80], FLAG_S);
        assert_eq!(SZP[0xFF], FLAG_S | FLAG_P);
    }
}
