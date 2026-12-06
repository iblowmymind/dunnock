//! Intel 80186 CPU core with its integrated Peripheral Control Block.
//!
//! This is the I/O processor of the Xerox 6085 ("Daybreak"/"Dove"), running at
//! 8 MHz.  The core implements the full 8086 instruction set with 80186
//! semantics plus the 80186 additions (`PUSH imm`, `PUSHA`/`POPA`, `IMUL
//! r,rm,imm`, shifts/rotates by an immediate, `ENTER`/`LEAVE`, `BOUND`,
//! `INS`/`OUTS`).
//!
//! Where the 80186 differs from the 8086/8088:
//!
//! * shift and rotate counts are masked to 5 bits;
//! * a divide error pushes the address of the faulting instruction
//!   (including its prefixes), not the next one;
//! * unused opcodes (`0F` - which is `POP CS` on the 8086 - `63`-`67`, `F1`,
//!   `FE /2-7`, `FF /7`, register forms of `LEA`/`LES`/`LDS`/`BOUND` and of
//!   far `CALL`/`JMP`) raise interrupt 6 with the address of the opcode;
//! * `ESC` opcodes raise interrupt 7 when the relocation register's ET bit
//!   is set; otherwise they (like `WAIT`) are no-ops;
//! * `D0`-`D3`/`C0`/`C1` with reg=6 behave as `SHL` (the 8088's `SETMO` is
//!   not reproduced).
//!
//! Kept as on the 8086: `PUSH SP` pushes the decremented SP; `IDIV` faults on
//! a quotient of exactly -128 / -32768; interrupt recognition is inhibited
//! for one instruction after any segment-register load and after `STI`.
//!
//! # Execution model
//!
//! [`I80186::step`] executes one instruction (or takes one interrupt, or runs
//! a slice of a `REP` string instruction) and returns the CPU clocks it took,
//! using 80186 data sheet timings plus a simple model of the prefetch queue
//! (see [`I80186::prefetch_penalty`]; no wait states).  **`step` advances the PCB timers itself** by the
//! returned clocks, and runs unsynchronized / timer-requested DMA cycles, so
//! the caller only has to advance its own devices.  When the CPU is halted
//! `step` returns [`HALT_CLOCKS`] per call.
//!
//! `REP` string instructions run in slices of about [`REP_SLICE_CLOCKS`]
//! clocks; if the count is not exhausted the IP is left on the first prefix
//! so the instruction restarts (and interrupts can be taken in between).
//! [`I80186::rep_pending`] tells whether the last step stopped mid-string.
//!
//! # Interrupts
//!
//! Checked at every instruction boundary, in this order: NMI
//! ([`I80186::raise_nmi`], vector 2), then if IF is set the maskable path:
//!
//! * **iRMX mode** (relocation register bit 14, as programmed by the 6085
//!   firmware): the CPU asks the machine through
//!   [`Bus186::intr_line`](super::Bus186::intr_line) whether the external
//!   8259A master's INTR is asserted, and gets the vector from
//!   [`Bus186::int_ack`](super::Bus186::int_ack).  The machine resolves its
//!   8259 cascade; when the master's winning input is the one wired to the
//!   80186's internal controller it calls [`Pcb186::slave_acknowledge`] (and
//!   feeds that input from [`Pcb186::slave_int_pending`]).
//! * **master mode**: the internal controller arbitrates timers, DMA and the
//!   INT0-INT3 pins ([`I80186::set_int_pin`]); INT0/INT1 in cascade mode get
//!   their vector from [`Bus186::cascade_ack`](super::Bus186::cascade_ack).
//!
//! Single-step (TF) traps after the instruction that started with TF set.

mod pcb;

pub use pcb::*;

use super::Bus186;

/// Word register indices into [`I80186::regs`].
pub const AX: usize = 0;
pub const CX: usize = 1;
pub const DX: usize = 2;
pub const BX: usize = 3;
pub const SP: usize = 4;
pub const BP: usize = 5;
pub const SI: usize = 6;
pub const DI: usize = 7;
/// Segment register indices into [`I80186::sregs`] (the hardware encoding).
pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;

pub const FLAG_CF: u16 = 0x0001;
pub const FLAG_PF: u16 = 0x0004;
pub const FLAG_AF: u16 = 0x0010;
pub const FLAG_ZF: u16 = 0x0040;
pub const FLAG_SF: u16 = 0x0080;
pub const FLAG_TF: u16 = 0x0100;
pub const FLAG_IF: u16 = 0x0200;
pub const FLAG_DF: u16 = 0x0400;
pub const FLAG_OF: u16 = 0x0800;
const ARITH: u16 = FLAG_CF | FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF;
/// Flag bits that exist; the others read as 1 (12-15, 1) or 0 (3, 5).
const FLAGS_VALID: u16 = 0x0FD5;
const FLAGS_FIXED: u16 = 0xF002;

/// Clocks returned by `step` while halted.
pub const HALT_CLOCKS: u32 = 16;
/// Approximate clock budget of one `REP` string slice.
pub const REP_SLICE_CLOCKS: u32 = 128;
/// Clocks for taking a hardware interrupt / NMI (INTA sequence + vectoring).
const INTR_CLOCKS: u32 = 42;
const NO_SEG: u8 = 0xFF;

const fn parity_table() -> [u16; 256] {
    let mut t = [0u16; 256];
    let mut i = 0;
    while i < 256 {
        if (i as u8).count_ones().is_multiple_of(2) {
            t[i] = FLAG_PF;
        }
        i += 1;
    }
    t
}
static PARITY: [u16; 256] = parity_table();

/// The 80186 CPU.
#[derive(Clone, Debug)]
pub struct I80186 {
    /// AX, CX, DX, BX, SP, BP, SI, DI.
    pub regs: [u16; 8],
    /// ES, CS, SS, DS.
    pub sregs: [u16; 4],
    pub ip: u16,
    flags: u16,
    /// The integrated peripherals.
    pub pcb: Pcb186,
    /// Total clocks executed since reset.
    pub clocks: u64,
    halted: bool,
    nmi_pending: bool,
    /// Prefetch queue: bytes in it, clocks into the bus cycle fetching the
    /// next word, and the address it continues from (CS, IP).
    pq_bytes: u32,
    pq_clocks: u32,
    pq_next: (u16, u16),
    /// Opcode bytes fetched by the current instruction.
    fetched: u32,
    /// Interrupts are not recognised before the next instruction.
    inhibit: bool,
    rep_pending: bool,
    vectored: bool,

    // Per-instruction decode state.
    instr_ip: u16,
    seg_ovr: u8,
    rep: u8,
    modrm: u8,
    mem_op: bool,
    ea_seg: usize,
    ea_off: u16,
}

impl Default for I80186 {
    fn default() -> Self {
        Self::new()
    }
}

impl I80186 {
    pub fn new() -> Self {
        let mut c = I80186 {
            regs: [0; 8],
            sregs: [0; 4],
            ip: 0,
            flags: FLAGS_FIXED,
            pcb: Pcb186::new(),
            clocks: 0,
            halted: false,
            nmi_pending: false,
            pq_bytes: 0,
            pq_clocks: 0,
            pq_next: (0, 0),
            fetched: 0,
            inhibit: false,
            rep_pending: false,
            vectored: false,
            instr_ip: 0,
            seg_ovr: NO_SEG,
            rep: 0,
            modrm: 0,
            mem_op: false,
            ea_seg: DS,
            ea_off: 0,
        };
        c.reset();
        c
    }

    /// Hardware reset: CS=FFFFh, IP=0, flags clear, segment registers 0,
    /// PCB at I/O FF00h (relocation register 20FFh), UMCS=FFFBh.
    pub fn reset(&mut self) {
        self.regs = [0; 8];
        self.sregs = [0, 0xFFFF, 0, 0];
        self.ip = 0;
        self.flags = FLAGS_FIXED;
        self.pcb.reset();
        self.halted = false;
        self.nmi_pending = false;
        self.inhibit = false;
        self.rep_pending = false;
    }

    // ---- public state ------------------------------------------------------------

    #[inline]
    pub fn flags(&self) -> u16 {
        self.flags
    }

    #[inline]
    pub fn set_flags(&mut self, v: u16) {
        self.flags = (v & FLAGS_VALID) | FLAGS_FIXED;
    }

    /// Physical address of CS:IP.
    pub fn pc(&self) -> u32 {
        lin(self.sregs[CS], self.ip)
    }

    pub fn halted(&self) -> bool {
        self.halted
    }

    /// True if the last `step` stopped in the middle of a `REP` string
    /// instruction (IP points at its first prefix; the next step resumes it).
    pub fn rep_pending(&self) -> bool {
        self.rep_pending
    }

    /// Latch a non-maskable interrupt (edge).
    pub fn raise_nmi(&mut self) {
        self.nmi_pending = true;
    }

    /// Drive an INT0-INT3 input pin (master-mode interrupt sources).
    pub fn set_int_pin(&mut self, n: usize, level: bool) {
        self.pcb.set_int_pin(n, level);
    }

    /// Advance the PCB timers by `clocks` CPU clocks without executing code
    /// (`step` already does this for the clocks it returns).
    pub fn tick_peripherals(&mut self, clocks: u32) {
        self.pcb.tick(clocks);
    }

    // ---- stepping ----------------------------------------------------------------

    /// Execute one instruction / take one interrupt / run one `REP` slice.
    /// Returns the CPU clocks consumed; the PCB timers have been advanced by
    /// that amount.
    pub fn step<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u32 {
        let mut clocks = self.step_cpu(bus);
        if self.pcb.dma_busy() {
            clocks += self.run_internal_dma(bus);
        }
        self.pcb.tick(clocks);
        self.clocks += clocks as u64;
        clocks
    }

    fn step_cpu<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u32 {
        self.rep_pending = false;
        if self.inhibit {
            self.inhibit = false;
        } else {
            if self.nmi_pending {
                self.nmi_pending = false;
                self.pcb.set_dhlt(true);
                self.interrupt(bus, 2);
                return INTR_CLOCKS + 8;
            }
            if self.flags & FLAG_IF != 0 {
                if let Some(v) = self.poll_intr(bus) {
                    self.interrupt(bus, v);
                    return INTR_CLOCKS;
                }
            }
        }
        if self.halted {
            return HALT_CLOCKS;
        }
        self.execute(bus)
    }

    #[inline]
    fn poll_intr<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> Option<u8> {
        if self.pcb.irmx_mode() {
            if bus.intr_line(&self.pcb) {
                Some(bus.int_ack(&mut self.pcb))
            } else {
                None
            }
        } else if self.pcb.master_int_pending() {
            match self.pcb.master_acknowledge()? {
                MasterAck::Vector(v) => Some(v),
                MasterAck::Cascade(pin) => Some(bus.cascade_ack(pin)),
            }
        } else {
            None
        }
    }

    /// Perform one source/destination-synchronized DMA transfer on channel
    /// `ch` (the device asserted DRQ).  Returns false if the channel is not
    /// armed (ST clear) or DMA is halted (DHLT).  Clocks for the transfer are
    /// not charged to the CPU.
    pub fn dma_request<B: Bus186 + ?Sized>(&mut self, ch: usize, bus: &mut B) -> bool {
        self.dma_cycle(bus, ch & 1)
    }

    fn run_internal_dma<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u32 {
        let mut clocks = 0;
        for ch in 0..2 {
            let c = self.pcb.dma[ch].control;
            if c & DMA_ST == 0 {
                self.pcb.dma_timer_req[ch] = 0;
                continue;
            }
            if c & DMA_TDRQ != 0 {
                while self.pcb.dma_timer_req[ch] > 0 {
                    self.pcb.dma_timer_req[ch] -= 1;
                    if self.dma_cycle(bus, ch) {
                        clocks += 8;
                    }
                }
            } else if c & DMA_SYN_MASK == 0 && self.dma_cycle(bus, ch) {
                clocks += 8;
            }
        }
        clocks
    }

    fn dma_cycle<B: Bus186 + ?Sized>(&mut self, bus: &mut B, ch: usize) -> bool {
        let d = self.pcb.dma[ch];
        let c = d.control;
        if c & DMA_ST == 0 || self.pcb.int_status & STATUS_DHLT != 0 {
            return false;
        }
        let word = c & DMA_WORD != 0;
        let v = if c & DMA_SRC_MEM != 0 {
            if word {
                self.rd16_phys(bus, d.src)
            } else {
                self.rd8(bus, d.src) as u16
            }
        } else if word {
            self.in16(bus, d.src as u16)
        } else {
            self.in8(bus, d.src as u16) as u16
        };
        if c & DMA_DST_MEM != 0 {
            if word {
                self.wr16_phys(bus, d.dst, v);
            } else {
                self.wr8(bus, d.dst, v as u8);
            }
        } else if word {
            self.out16(bus, d.dst as u16, v);
        } else {
            self.out8(bus, d.dst as u16, v as u8);
        }
        let step = if word { 2u32 } else { 1 };
        let adj = |p: u32, inc: bool, dec: bool| -> u32 {
            if inc && !dec {
                p.wrapping_add(step) & 0xF_FFFF
            } else if dec && !inc {
                p.wrapping_sub(step) & 0xF_FFFF
            } else {
                p
            }
        };
        let ch_state = &mut self.pcb.dma[ch];
        ch_state.src = adj(d.src, c & DMA_SRC_INC != 0, c & DMA_SRC_DEC != 0);
        ch_state.dst = adj(d.dst, c & DMA_DST_INC != 0, c & DMA_DST_DEC != 0);
        ch_state.count = d.count.wrapping_sub(1);
        if c & DMA_TC != 0 && ch_state.count == 0 {
            ch_state.control &= !DMA_ST;
            if c & DMA_INT != 0 {
                self.pcb.dma_interrupt(ch);
            }
        }
        true
    }

    // ---- memory / io helpers -----------------------------------------------------

    #[inline(always)]
    fn rd8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, addr: u32) -> u8 {
        match self.pcb.mem_offset(addr) {
            Some(o) => self.pcb.read8(o),
            None => bus.mem_read8(addr),
        }
    }

    #[inline(always)]
    fn wr8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, addr: u32, v: u8) {
        match self.pcb.mem_offset(addr) {
            Some(o) => self.pcb.write8(o, v),
            None => bus.mem_write8(addr, v),
        }
    }

    #[inline]
    fn rd16_phys<B: Bus186 + ?Sized>(&mut self, bus: &mut B, addr: u32) -> u16 {
        if !self.pcb.is_memory_mapped() {
            return bus.mem_read16(addr);
        }
        match self.pcb.mem_offset(addr) {
            Some(o) if o & 1 == 0 => self.pcb.read16(o),
            _ => {
                let lo = self.rd8(bus, addr) as u16;
                let hi = self.rd8(bus, (addr + 1) & 0xF_FFFF) as u16;
                lo | (hi << 8)
            }
        }
    }

    #[inline]
    fn wr16_phys<B: Bus186 + ?Sized>(&mut self, bus: &mut B, addr: u32, v: u16) {
        if !self.pcb.is_memory_mapped() {
            return bus.mem_write16(addr, v);
        }
        match self.pcb.mem_offset(addr) {
            Some(o) if o & 1 == 0 => self.pcb.write16(o, v),
            _ => {
                self.wr8(bus, addr, v as u8);
                self.wr8(bus, (addr + 1) & 0xF_FFFF, (v >> 8) as u8);
            }
        }
    }

    #[inline(always)]
    fn rds8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, seg: usize, off: u16) -> u8 {
        let a = lin(self.sregs[seg], off);
        self.rd8(bus, a)
    }

    #[inline(always)]
    fn wrs8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, seg: usize, off: u16, v: u8) {
        let a = lin(self.sregs[seg], off);
        self.wr8(bus, a, v)
    }

    /// Word at seg:off; the second byte wraps within the segment.
    #[inline]
    fn rds16<B: Bus186 + ?Sized>(&mut self, bus: &mut B, seg: usize, off: u16) -> u16 {
        if off == 0xFFFF {
            let lo = self.rds8(bus, seg, off) as u16;
            let hi = self.rds8(bus, seg, 0) as u16;
            lo | (hi << 8)
        } else {
            let a = lin(self.sregs[seg], off);
            self.rd16_phys(bus, a)
        }
    }

    #[inline]
    fn wrs16<B: Bus186 + ?Sized>(&mut self, bus: &mut B, seg: usize, off: u16, v: u16) {
        if off == 0xFFFF {
            self.wrs8(bus, seg, off, v as u8);
            self.wrs8(bus, seg, 0, (v >> 8) as u8);
        } else {
            let a = lin(self.sregs[seg], off);
            self.wr16_phys(bus, a, v)
        }
    }

    #[inline]
    fn in8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, port: u16) -> u8 {
        match self.pcb.io_offset(port) {
            Some(o) => self.pcb.read8(o),
            None => bus.io_read8(port),
        }
    }

    #[inline]
    fn in16<B: Bus186 + ?Sized>(&mut self, bus: &mut B, port: u16) -> u16 {
        match self.pcb.io_offset(port) {
            Some(o) => self.pcb.read16(o),
            None => bus.io_read16(port),
        }
    }

    #[inline]
    fn out8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, port: u16, v: u8) {
        match self.pcb.io_offset(port) {
            Some(o) => {
                self.pcb.write8(o, v);
                bus.pcb_write(port, false, v as u16);
            }
            None => bus.io_write8(port, v),
        }
    }

    #[inline]
    fn out16<B: Bus186 + ?Sized>(&mut self, bus: &mut B, port: u16, v: u16) {
        match self.pcb.io_offset(port) {
            Some(o) => {
                self.pcb.write16(o, v);
                bus.pcb_write(port, true, v);
            }
            None => bus.io_write16(port, v),
        }
    }

    #[inline(always)]
    fn fetch8<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u8 {
        let a = lin(self.sregs[CS], self.ip);
        self.ip = self.ip.wrapping_add(1);
        self.fetched += 1;
        self.rd8(bus, a)
    }

    #[inline(always)]
    fn fetch16<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let lo = self.fetch8(bus) as u16;
        let hi = self.fetch8(bus) as u16;
        lo | (hi << 8)
    }

    #[inline]
    fn push<B: Bus186 + ?Sized>(&mut self, bus: &mut B, v: u16) {
        let sp = self.regs[SP].wrapping_sub(2);
        self.regs[SP] = sp;
        self.wrs16(bus, SS, sp, v);
    }

    #[inline]
    fn pop<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let sp = self.regs[SP];
        let v = self.rds16(bus, SS, sp);
        self.regs[SP] = sp.wrapping_add(2);
        v
    }

    // ---- registers -----------------------------------------------------------------

    #[inline(always)]
    fn r8(&self, i: u8) -> u8 {
        let r = self.regs[(i & 3) as usize];
        if i & 4 != 0 {
            (r >> 8) as u8
        } else {
            r as u8
        }
    }

    #[inline(always)]
    fn set_r8(&mut self, i: u8, v: u8) {
        let r = &mut self.regs[(i & 3) as usize];
        if i & 4 != 0 {
            *r = (*r & 0x00FF) | ((v as u16) << 8);
        } else {
            *r = (*r & 0xFF00) | v as u16;
        }
    }

    /// Source segment for data accesses (override or `def`).
    #[inline(always)]
    fn dseg(&self, def: usize) -> usize {
        if self.seg_ovr != NO_SEG {
            self.seg_ovr as usize
        } else {
            def
        }
    }

    // ---- ModRM ---------------------------------------------------------------------

    #[inline]
    fn decode_modrm<B: Bus186 + ?Sized>(&mut self, bus: &mut B) {
        let m = self.fetch8(bus);
        self.modrm = m;
        let md = m >> 6;
        if md == 3 {
            self.mem_op = false;
            return;
        }
        self.mem_op = true;
        let r = &self.regs;
        let (base, seg) = match m & 7 {
            0 => (r[BX].wrapping_add(r[SI]), DS),
            1 => (r[BX].wrapping_add(r[DI]), DS),
            2 => (r[BP].wrapping_add(r[SI]), SS),
            3 => (r[BP].wrapping_add(r[DI]), SS),
            4 => (r[SI], DS),
            5 => (r[DI], DS),
            6 => {
                if md == 0 {
                    (0, DS)
                } else {
                    (r[BP], SS)
                }
            }
            _ => (r[BX], DS),
        };
        let off = match md {
            0 => {
                if m & 7 == 6 {
                    self.fetch16(bus)
                } else {
                    base
                }
            }
            1 => base.wrapping_add(self.fetch8(bus) as i8 as u16),
            _ => base.wrapping_add(self.fetch16(bus)),
        };
        self.ea_off = off;
        self.ea_seg = self.dseg(seg);
    }

    #[inline(always)]
    fn reg_field(&self) -> u8 {
        (self.modrm >> 3) & 7
    }

    #[inline(always)]
    fn rm8<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u8 {
        if self.mem_op {
            self.rds8(bus, self.ea_seg, self.ea_off)
        } else {
            self.r8(self.modrm & 7)
        }
    }

    #[inline(always)]
    fn rm16<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u16 {
        if self.mem_op {
            self.rds16(bus, self.ea_seg, self.ea_off)
        } else {
            self.regs[(self.modrm & 7) as usize]
        }
    }

    #[inline(always)]
    fn set_rm8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, v: u8) {
        if self.mem_op {
            self.wrs8(bus, self.ea_seg, self.ea_off, v)
        } else {
            self.set_r8(self.modrm & 7, v)
        }
    }

    #[inline(always)]
    fn set_rm16<B: Bus186 + ?Sized>(&mut self, bus: &mut B, v: u16) {
        if self.mem_op {
            self.wrs16(bus, self.ea_seg, self.ea_off, v)
        } else {
            self.regs[(self.modrm & 7) as usize] = v
        }
    }

    #[inline(always)]
    fn rm_w<B: Bus186 + ?Sized>(&mut self, bus: &mut B, w: bool) -> u16 {
        if w {
            self.rm16(bus)
        } else {
            self.rm8(bus) as u16
        }
    }

    #[inline(always)]
    fn set_rm_w<B: Bus186 + ?Sized>(&mut self, bus: &mut B, w: bool, v: u16) {
        if w {
            self.set_rm16(bus, v)
        } else {
            self.set_rm8(bus, v as u8)
        }
    }

    #[inline(always)]
    fn reg_w(&self, i: u8, w: bool) -> u16 {
        if w {
            self.regs[i as usize]
        } else {
            self.r8(i) as u16
        }
    }

    #[inline(always)]
    fn set_reg_w(&mut self, i: u8, w: bool, v: u16) {
        if w {
            self.regs[i as usize] = v
        } else {
            self.set_r8(i, v as u8)
        }
    }

    /// Clocks for a reg/mem operand form.
    #[inline(always)]
    fn rmc(&self, reg: u32, mem: u32) -> u32 {
        if self.mem_op {
            mem
        } else {
            reg
        }
    }

    // ---- flags / ALU -------------------------------------------------------------------

    #[inline(always)]
    fn set_flag(&mut self, f: u16, on: bool) {
        if on {
            self.flags |= f
        } else {
            self.flags &= !f
        }
    }

    #[inline(always)]
    fn szp(res: u16, w: bool) -> u16 {
        let (res, sign) = if w { (res, 0x8000) } else { (res & 0xFF, 0x80) };
        let mut f = PARITY[(res & 0xFF) as usize];
        if res == 0 {
            f |= FLAG_ZF;
        }
        if res & sign != 0 {
            f |= FLAG_SF;
        }
        f
    }

    #[inline(always)]
    fn set_arith(&mut self, f: u16) {
        self.flags = (self.flags & !ARITH) | f;
    }

    #[inline]
    fn add(&mut self, a: u16, b: u16, c: u16, w: bool) -> u16 {
        let (mask, sign) = if w {
            (0xFFFFu32, 0x8000u32)
        } else {
            (0xFF, 0x80)
        };
        let (a, b) = (a as u32 & mask, b as u32 & mask);
        let r = a + b + c as u32;
        let res = r & mask;
        let mut f = Self::szp(res as u16, w);
        if r > mask {
            f |= FLAG_CF;
        }
        if (a ^ b ^ res) & 0x10 != 0 {
            f |= FLAG_AF;
        }
        if (a ^ res) & (b ^ res) & sign != 0 {
            f |= FLAG_OF;
        }
        self.set_arith(f);
        res as u16
    }

    #[inline]
    fn sub(&mut self, a: u16, b: u16, c: u16, w: bool) -> u16 {
        let (mask, sign) = if w {
            (0xFFFFu32, 0x8000u32)
        } else {
            (0xFF, 0x80)
        };
        let (a, b) = (a as u32 & mask, b as u32 & mask);
        let r = a.wrapping_sub(b).wrapping_sub(c as u32);
        let res = r & mask;
        let mut f = Self::szp(res as u16, w);
        if b + c as u32 > a {
            f |= FLAG_CF;
        }
        if (a ^ b ^ res) & 0x10 != 0 {
            f |= FLAG_AF;
        }
        if (a ^ b) & (a ^ res) & sign != 0 {
            f |= FLAG_OF;
        }
        self.set_arith(f);
        res as u16
    }

    #[inline]
    fn logic(&mut self, res: u16, w: bool) -> u16 {
        let res = if w { res } else { res & 0xFF };
        self.set_arith(Self::szp(res, w));
        res
    }

    /// ALU operation `op` (ADD OR ADC SBB AND SUB XOR CMP).
    #[inline]
    fn alu(&mut self, op: u8, a: u16, b: u16, w: bool) -> u16 {
        let cf = self.flags & FLAG_CF;
        match op & 7 {
            0 => self.add(a, b, 0, w),
            1 => self.logic(a | b, w),
            2 => self.add(a, b, cf, w),
            3 => self.sub(a, b, cf, w),
            4 => self.logic(a & b, w),
            5 | 7 => self.sub(a, b, 0, w),
            _ => self.logic(a ^ b, w),
        }
    }

    #[inline]
    fn inc(&mut self, v: u16, w: bool) -> u16 {
        let cf = self.flags & FLAG_CF;
        let r = self.add(v, 1, 0, w);
        self.flags = (self.flags & !FLAG_CF) | cf;
        r
    }

    #[inline]
    fn dec(&mut self, v: u16, w: bool) -> u16 {
        let cf = self.flags & FLAG_CF;
        let r = self.sub(v, 1, 0, w);
        self.flags = (self.flags & !FLAG_CF) | cf;
        r
    }

    /// Shift/rotate group (count already masked by the caller's rules).
    fn shift(&mut self, op: u8, val: u16, count: u8, w: bool) -> u16 {
        let count = (count & 0x1F) as u32;
        if count == 0 {
            return val;
        }
        let (mask, sign) = if w {
            (0xFFFFu32, 0x8000u32)
        } else {
            (0xFFu32, 0x80u32)
        };
        let val = val as u32 & mask;
        let mut v = val;
        let mut cf = self.flags & FLAG_CF != 0;
        let msb = |x: u32| x & sign != 0;
        match op & 7 {
            0 => {
                for _ in 0..count {
                    cf = msb(v);
                    v = ((v << 1) | cf as u32) & mask;
                }
                self.set_flag(FLAG_CF, cf);
                self.set_flag(FLAG_OF, cf ^ msb(v));
            }
            1 => {
                for _ in 0..count {
                    cf = v & 1 != 0;
                    v = (v >> 1) | if cf { sign } else { 0 };
                }
                self.set_flag(FLAG_CF, cf);
                self.set_flag(FLAG_OF, msb(v) ^ (v & (sign >> 1) != 0));
            }
            2 => {
                for _ in 0..count {
                    let nc = msb(v);
                    v = ((v << 1) | cf as u32) & mask;
                    cf = nc;
                }
                self.set_flag(FLAG_CF, cf);
                self.set_flag(FLAG_OF, cf ^ msb(v));
            }
            3 => {
                for _ in 0..count {
                    let nc = v & 1 != 0;
                    v = (v >> 1) | if cf { sign } else { 0 };
                    cf = nc;
                }
                self.set_flag(FLAG_CF, cf);
                self.set_flag(FLAG_OF, msb(v) ^ (v & (sign >> 1) != 0));
            }
            4 | 6 => {
                for _ in 0..count {
                    cf = msb(v);
                    v = (v << 1) & mask;
                }
                let mut f = Self::szp(v as u16, w) | (self.flags & FLAG_AF);
                if cf {
                    f |= FLAG_CF;
                }
                if cf ^ msb(v) {
                    f |= FLAG_OF;
                }
                self.set_arith(f);
            }
            5 => {
                cf = (val >> (count - 1)) & 1 != 0;
                v = val >> count;
                let mut f = Self::szp(v as u16, w) | (self.flags & FLAG_AF);
                if cf {
                    f |= FLAG_CF;
                }
                if msb(val >> (count - 1)) {
                    f |= FLAG_OF;
                }
                self.set_arith(f);
            }
            _ => {
                for _ in 0..count {
                    cf = v & 1 != 0;
                    v = (v >> 1) | (v & sign);
                }
                let mut f = Self::szp(v as u16, w) | (self.flags & FLAG_AF);
                if cf {
                    f |= FLAG_CF;
                }
                self.set_arith(f);
            }
        }
        v as u16
    }

    // ---- interrupts ------------------------------------------------------------------

    /// Push flags/CS/IP and vector through the IVT.
    fn interrupt<B: Bus186 + ?Sized>(&mut self, bus: &mut B, vec: u8) {
        let f = self.flags;
        self.push(bus, f);
        self.flags &= !(FLAG_IF | FLAG_TF);
        let cs = self.sregs[CS];
        self.push(bus, cs);
        let ip = self.ip;
        self.push(bus, ip);
        let a = vec as u32 * 4;
        self.ip = self.rd16_phys(bus, a);
        self.sregs[CS] = self.rd16_phys(bus, a + 2);
        self.halted = false;
        self.vectored = true;
    }

    /// Fault: interrupt with the address of the faulting instruction.
    fn fault<B: Bus186 + ?Sized>(&mut self, bus: &mut B, vec: u8) -> u32 {
        self.ip = self.instr_ip;
        self.interrupt(bus, vec);
        45
    }

    #[inline]
    fn cond(&self, c: u8) -> bool {
        let f = self.flags;
        let cf = f & FLAG_CF != 0;
        let zf = f & FLAG_ZF != 0;
        let sf = f & FLAG_SF != 0;
        let of = f & FLAG_OF != 0;
        let r = match c >> 1 {
            0 => of,
            1 => cf,
            2 => zf,
            3 => cf || zf,
            4 => sf,
            5 => f & FLAG_PF != 0,
            6 => sf != of,
            _ => zf || (sf != of),
        };
        r ^ (c & 1 != 0)
    }

    #[inline]
    fn jump_rel8<B: Bus186 + ?Sized>(&mut self, bus: &mut B, taken: bool) -> bool {
        let d = self.fetch8(bus) as i8 as u16;
        if taken {
            self.ip = self.ip.wrapping_add(d);
        }
        taken
    }

    // ---- execution -----------------------------------------------------------------------

    fn execute<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u32 {
        self.instr_ip = self.ip;
        self.seg_ovr = NO_SEG;
        self.rep = 0;
        self.vectored = false;
        let tf = self.flags & FLAG_TF != 0;
        let mut clocks = 0;
        let start = (self.sregs[CS], self.ip);
        self.fetched = 0;
        let op = loop {
            let b = self.fetch8(bus);
            match b {
                0x26 | 0x2E | 0x36 | 0x3E => {
                    self.seg_ovr = (b >> 3) & 3;
                    clocks += 2;
                }
                0xF0 => clocks += 2,
                0xF2 => self.rep = 2,
                0xF3 => self.rep = 1,
                _ => break b,
            }
        };
        clocks += self.exec_op(bus, op);
        if tf && !self.vectored {
            self.interrupt(bus, 1);
            clocks += 45;
        }
        clocks + self.prefetch_penalty(start, clocks)
    }

    /// Extra clocks an instruction spends waiting for its own bytes. The data
    /// sheet timings assume a prefetched instruction, and for a control
    /// transfer they include fetching the first word at the target; code that
    /// is short between transfers outruns the queue, which the bus interface
    /// fills at a word per four-clock bus cycle (a byte, if the target is
    /// odd). An instruction waits for its first byte, and for all but the
    /// last two clocks of the fetch of its later ones. Bus cycles of the
    /// instruction itself are not counted against the fetches.
    fn prefetch_penalty(&mut self, start: (u16, u16), clocks: u32) -> u32 {
        if (self.sregs[CS], self.ip) == start {
            // A `REP` slice, to be continued.
            return 0;
        }
        if start != self.pq_next {
            self.pq_bytes = 2 - (start.1 & 1) as u32;
            self.pq_clocks = 0;
        }
        let n = self.fetched;
        let mut penalty = 0;
        if self.pq_bytes < n {
            let wait = (4 * (n - self.pq_bytes).div_ceil(2)).saturating_sub(self.pq_clocks);
            penalty = if self.pq_bytes == 0 { wait } else { wait.saturating_sub(2) };
        }
        let t = self.pq_clocks + clocks + penalty;
        let filled = self.pq_bytes + 2 * (t / 4);
        if filled >= 6 + n {
            self.pq_bytes = 6;
            self.pq_clocks = 0;
        } else {
            self.pq_bytes = filled.saturating_sub(n);
            self.pq_clocks = t % 4;
        }
        self.pq_next = (start.0, start.1.wrapping_add(n as u16));
        penalty
    }

    fn exec_op<B: Bus186 + ?Sized>(&mut self, bus: &mut B, op: u8) -> u32 {
        match op {
            // ALU block.
            0x00..=0x3F if op & 7 < 6 => {
                let aop = (op >> 3) & 7;
                let w = op & 1 != 0;
                match op & 7 {
                    0 | 1 => {
                        self.decode_modrm(bus);
                        let a = self.rm_w(bus, w);
                        let b = self.reg_w(self.reg_field(), w);
                        let r = self.alu(aop, a, b, w);
                        if aop != 7 {
                            self.set_rm_w(bus, w, r);
                        }
                        self.rmc(3, 10)
                    }
                    2 | 3 => {
                        self.decode_modrm(bus);
                        let b = self.rm_w(bus, w);
                        let rf = self.reg_field();
                        let a = self.reg_w(rf, w);
                        let r = self.alu(aop, a, b, w);
                        if aop != 7 {
                            self.set_reg_w(rf, w, r);
                        }
                        self.rmc(3, 10)
                    }
                    4 => {
                        let b = self.fetch8(bus) as u16;
                        let a = self.regs[AX] & 0xFF;
                        let r = self.alu(aop, a, b, false);
                        if aop != 7 {
                            self.set_r8(0, r as u8);
                        }
                        3
                    }
                    _ => {
                        let b = self.fetch16(bus);
                        let a = self.regs[AX];
                        let r = self.alu(aop, a, b, true);
                        if aop != 7 {
                            self.regs[AX] = r;
                        }
                        4
                    }
                }
            }
            0x06 | 0x0E | 0x16 | 0x1E => {
                let v = self.sregs[(op >> 3) as usize & 3];
                self.push(bus, v);
                9
            }
            0x07 | 0x17 | 0x1F => {
                let v = self.pop(bus);
                self.sregs[(op >> 3) as usize & 3] = v;
                self.inhibit = true;
                8
            }
            0x0F => self.fault(bus, 6),
            0x27 => {
                let al = self.regs[AX] as u8;
                let af = self.flags & FLAG_AF != 0;
                let cf = self.flags & FLAG_CF != 0;
                let mut r = al;
                let mut f = 0;
                if al & 0x0F > 9 || af {
                    r = r.wrapping_add(6);
                    f |= FLAG_AF;
                }
                if al > if af { 0x9F } else { 0x99 } || cf {
                    r = r.wrapping_add(0x60);
                    f |= FLAG_CF;
                }
                self.set_r8(0, r);
                let of = (al ^ r) & r & 0x80 != 0;
                f |= Self::szp(r as u16, false) | if of { FLAG_OF } else { 0 };
                self.set_arith(f);
                4
            }
            0x2F => {
                let al = self.regs[AX] as u8;
                let af = self.flags & FLAG_AF != 0;
                let cf = self.flags & FLAG_CF != 0;
                let mut r = al;
                let mut f = 0;
                if al & 0x0F > 9 || af {
                    r = r.wrapping_sub(6);
                    f |= FLAG_AF;
                }
                if al > if af { 0x9F } else { 0x99 } || cf {
                    r = r.wrapping_sub(0x60);
                    f |= FLAG_CF;
                }
                self.set_r8(0, r);
                let of = (al ^ r) & al & 0x80 != 0;
                f |= Self::szp(r as u16, false) | if of { FLAG_OF } else { 0 };
                self.set_arith(f);
                4
            }
            0x37 | 0x3F => {
                let al = self.regs[AX] as u8;
                let ah = (self.regs[AX] >> 8) as u8;
                let adj = al & 0x0F > 9 || self.flags & FLAG_AF != 0;
                let (nal, nah) = if !adj {
                    (al, ah)
                } else if op == 0x37 {
                    (al.wrapping_add(6), ah.wrapping_add(1))
                } else {
                    (al.wrapping_sub(6), ah.wrapping_sub(1))
                };
                self.regs[AX] = ((nah as u16) << 8) | (nal & 0x0F) as u16;
                let mut f = Self::szp(nal as u16, false);
                if adj {
                    f |= FLAG_AF | FLAG_CF;
                }
                self.set_arith(f);
                if op == 0x37 {
                    8
                } else {
                    7
                }
            }
            0x40..=0x47 => {
                let i = (op & 7) as usize;
                self.regs[i] = self.inc(self.regs[i], true);
                3
            }
            0x48..=0x4F => {
                let i = (op & 7) as usize;
                self.regs[i] = self.dec(self.regs[i], true);
                3
            }
            0x54 => {
                // 8086/80186: the decremented SP is pushed.
                let sp = self.regs[SP].wrapping_sub(2);
                self.regs[SP] = sp;
                self.wrs16(bus, SS, sp, sp);
                10
            }
            0x50..=0x57 => {
                let v = self.regs[(op & 7) as usize];
                self.push(bus, v);
                10
            }
            0x58..=0x5F => {
                let v = self.pop(bus);
                self.regs[(op & 7) as usize] = v;
                10
            }
            0x60 => {
                let sp = self.regs[SP];
                for i in [AX, CX, DX, BX] {
                    let v = self.regs[i];
                    self.push(bus, v);
                }
                self.push(bus, sp);
                for i in [BP, SI, DI] {
                    let v = self.regs[i];
                    self.push(bus, v);
                }
                36
            }
            0x61 => {
                for i in [DI, SI, BP] {
                    self.regs[i] = self.pop(bus);
                }
                self.regs[SP] = self.regs[SP].wrapping_add(2);
                for i in [BX, DX, CX, AX] {
                    self.regs[i] = self.pop(bus);
                }
                51
            }
            0x62 => {
                self.decode_modrm(bus);
                if !self.mem_op {
                    return self.fault(bus, 6);
                }
                let idx = self.regs[self.reg_field() as usize] as i16;
                let lo = self.rds16(bus, self.ea_seg, self.ea_off) as i16;
                let hi = self.rds16(bus, self.ea_seg, self.ea_off.wrapping_add(2)) as i16;
                if idx < lo || idx > hi {
                    return self.fault(bus, 5) + 35;
                }
                35
            }
            0x63..=0x67 | 0xF1 => self.fault(bus, 6),
            0x68 => {
                let v = self.fetch16(bus);
                self.push(bus, v);
                10
            }
            0x6A => {
                let v = self.fetch8(bus) as i8 as u16;
                self.push(bus, v);
                10
            }
            0x69 | 0x6B => {
                self.decode_modrm(bus);
                let a = self.rm16(bus) as i16 as i32;
                let b = if op == 0x69 {
                    self.fetch16(bus) as i16 as i32
                } else {
                    self.fetch8(bus) as i8 as i32
                };
                let r = a * b;
                self.regs[self.reg_field() as usize] = r as u16;
                let ovf = r != r as i16 as i32;
                let mut f = Self::szp(r as u16, true);
                if ovf {
                    f |= FLAG_CF | FLAG_OF;
                }
                self.set_arith(f);
                self.rmc(25, 32)
            }
            0x6C..=0x6F | 0xA4..=0xA7 | 0xAA..=0xAF => self.string_op(bus, op),
            0x70..=0x7F => {
                let t = self.cond(op & 0x0F);
                if self.jump_rel8(bus, t) {
                    13
                } else {
                    4
                }
            }
            0x80..=0x83 => {
                self.decode_modrm(bus);
                let w = op & 1 != 0;
                let a = self.rm_w(bus, w);
                let b = match op {
                    0x81 => self.fetch16(bus),
                    0x83 => self.fetch8(bus) as i8 as u16,
                    _ => self.fetch8(bus) as u16,
                };
                let aop = self.reg_field();
                let r = self.alu(aop, a, b, w);
                if aop != 7 {
                    self.set_rm_w(bus, w, r);
                }
                if aop == 7 {
                    self.rmc(4, 10)
                } else {
                    self.rmc(4, 16)
                }
            }
            0x84 | 0x85 => {
                let w = op & 1 != 0;
                self.decode_modrm(bus);
                let a = self.rm_w(bus, w);
                let b = self.reg_w(self.reg_field(), w);
                self.logic(a & b, w);
                self.rmc(3, 10)
            }
            0x86 | 0x87 => {
                let w = op & 1 != 0;
                self.decode_modrm(bus);
                let a = self.rm_w(bus, w);
                let rf = self.reg_field();
                let b = self.reg_w(rf, w);
                self.set_rm_w(bus, w, b);
                self.set_reg_w(rf, w, a);
                self.rmc(4, 17)
            }
            0x88 | 0x89 => {
                let w = op & 1 != 0;
                self.decode_modrm(bus);
                let v = self.reg_w(self.reg_field(), w);
                self.set_rm_w(bus, w, v);
                self.rmc(2, 12)
            }
            0x8A | 0x8B => {
                let w = op & 1 != 0;
                self.decode_modrm(bus);
                let v = self.rm_w(bus, w);
                self.set_reg_w(self.reg_field(), w, v);
                self.rmc(2, 9)
            }
            0x8C => {
                self.decode_modrm(bus);
                let v = self.sregs[(self.reg_field() & 3) as usize];
                self.set_rm16(bus, v);
                self.rmc(2, 11)
            }
            0x8D => {
                self.decode_modrm(bus);
                if !self.mem_op {
                    return self.fault(bus, 6);
                }
                self.regs[self.reg_field() as usize] = self.ea_off;
                6
            }
            0x8E => {
                self.decode_modrm(bus);
                let v = self.rm16(bus);
                self.sregs[(self.reg_field() & 3) as usize] = v;
                self.inhibit = true;
                self.rmc(2, 9)
            }
            0x8F => {
                self.decode_modrm(bus);
                let v = self.pop(bus);
                self.set_rm16(bus, v);
                self.rmc(10, 20)
            }
            0x90 => 3,
            0x91..=0x97 => {
                let i = (op & 7) as usize;
                self.regs.swap(AX, i);
                3
            }
            0x98 => {
                self.regs[AX] = self.regs[AX] as u8 as i8 as u16;
                2
            }
            0x99 => {
                self.regs[DX] = if self.regs[AX] & 0x8000 != 0 {
                    0xFFFF
                } else {
                    0
                };
                4
            }
            0x9A => {
                let off = self.fetch16(bus);
                let seg = self.fetch16(bus);
                let cs = self.sregs[CS];
                self.push(bus, cs);
                let ip = self.ip;
                self.push(bus, ip);
                self.sregs[CS] = seg;
                self.ip = off;
                23
            }
            0x9B => 6,
            0x9C => {
                let f = self.flags;
                self.push(bus, f);
                9
            }
            0x9D => {
                let v = self.pop(bus);
                self.set_flags(v);
                8
            }
            0x9E => {
                let ah = self.regs[AX] >> 8;
                self.flags = (self.flags & 0xFF00) | (ah & 0xD5) | 0x02;
                3
            }
            0x9F => {
                let f = self.flags & 0xFF;
                self.regs[AX] = (self.regs[AX] & 0xFF) | (f << 8);
                2
            }
            0xA0..=0xA3 => {
                let off = self.fetch16(bus);
                let seg = self.dseg(DS);
                match op {
                    0xA0 => {
                        let v = self.rds8(bus, seg, off);
                        self.set_r8(0, v);
                    }
                    0xA1 => self.regs[AX] = self.rds16(bus, seg, off),
                    0xA2 => {
                        let v = self.regs[AX] as u8;
                        self.wrs8(bus, seg, off, v);
                    }
                    _ => {
                        let v = self.regs[AX];
                        self.wrs16(bus, seg, off, v);
                    }
                }
                if op < 0xA2 {
                    8
                } else {
                    9
                }
            }
            0xA8 => {
                let b = self.fetch8(bus) as u16;
                self.logic(self.regs[AX] & b, false);
                3
            }
            0xA9 => {
                let b = self.fetch16(bus);
                self.logic(self.regs[AX] & b, true);
                4
            }
            0xB0..=0xB7 => {
                let v = self.fetch8(bus);
                self.set_r8(op & 7, v);
                3
            }
            0xB8..=0xBF => {
                self.regs[(op & 7) as usize] = self.fetch16(bus);
                4
            }
            0xC0 | 0xC1 | 0xD0..=0xD3 => {
                let w = op & 1 != 0;
                self.decode_modrm(bus);
                let v = self.rm_w(bus, w);
                let count = match op {
                    0xC0 | 0xC1 => self.fetch8(bus),
                    0xD0 | 0xD1 => 1,
                    _ => self.regs[CX] as u8,
                };
                let r = self.shift(self.reg_field(), v, count, w);
                self.set_rm_w(bus, w, r);
                let n = (count & 0x1F) as u32;
                if op & 0xFE == 0xD0 {
                    self.rmc(2, 15)
                } else {
                    self.rmc(5, 17) + n
                }
            }
            0xC2 => {
                let n = self.fetch16(bus);
                self.ip = self.pop(bus);
                self.regs[SP] = self.regs[SP].wrapping_add(n);
                18
            }
            0xC3 => {
                self.ip = self.pop(bus);
                16
            }
            0xC4 | 0xC5 => {
                self.decode_modrm(bus);
                if !self.mem_op {
                    return self.fault(bus, 6);
                }
                let off = self.rds16(bus, self.ea_seg, self.ea_off);
                let seg = self.rds16(bus, self.ea_seg, self.ea_off.wrapping_add(2));
                self.regs[self.reg_field() as usize] = off;
                self.sregs[if op == 0xC4 { ES } else { DS }] = seg;
                18
            }
            0xC6 => {
                self.decode_modrm(bus);
                let v = self.fetch8(bus);
                self.set_rm8(bus, v);
                self.rmc(3, 12)
            }
            0xC7 => {
                self.decode_modrm(bus);
                let v = self.fetch16(bus);
                self.set_rm16(bus, v);
                self.rmc(4, 13)
            }
            0xC8 => {
                let alloc = self.fetch16(bus);
                let level = self.fetch8(bus) & 0x1F;
                let bp = self.regs[BP];
                self.push(bus, bp);
                let frame = self.regs[SP];
                if level > 0 {
                    for _ in 1..level {
                        self.regs[BP] = self.regs[BP].wrapping_sub(2);
                        let v = self.rds16(bus, SS, self.regs[BP]);
                        self.push(bus, v);
                    }
                    self.push(bus, frame);
                }
                self.regs[BP] = frame;
                self.regs[SP] = self.regs[SP].wrapping_sub(alloc);
                match level {
                    0 => 15,
                    1 => 25,
                    l => 22 + 16 * (l as u32 - 1),
                }
            }
            0xC9 => {
                self.regs[SP] = self.regs[BP];
                self.regs[BP] = self.pop(bus);
                8
            }
            0xCA => {
                let n = self.fetch16(bus);
                self.ip = self.pop(bus);
                self.sregs[CS] = self.pop(bus);
                self.regs[SP] = self.regs[SP].wrapping_add(n);
                25
            }
            0xCB => {
                self.ip = self.pop(bus);
                self.sregs[CS] = self.pop(bus);
                22
            }
            0xCC => {
                self.interrupt(bus, 3);
                45
            }
            0xCD => {
                let v = self.fetch8(bus);
                self.interrupt(bus, v);
                47
            }
            0xCE => {
                if self.flags & FLAG_OF != 0 {
                    self.interrupt(bus, 4);
                    48
                } else {
                    4
                }
            }
            0xCF => {
                self.ip = self.pop(bus);
                self.sregs[CS] = self.pop(bus);
                let f = self.pop(bus);
                self.set_flags(f);
                self.pcb.set_dhlt(false);
                28
            }
            0xD4 => {
                let base = self.fetch8(bus);
                if base == 0 {
                    // Flags as for a zero result (measured on the 8088).
                    self.set_arith(FLAG_ZF | FLAG_PF);
                    return self.fault(bus, 0) + 19;
                }
                let al = self.regs[AX] as u8;
                let (q, r) = (al / base, al % base);
                self.regs[AX] = ((q as u16) << 8) | r as u16;
                self.set_arith(Self::szp(r as u16, false));
                19
            }
            0xD5 => {
                let base = self.fetch8(bus);
                let al = self.regs[AX] as u8;
                let ah = (self.regs[AX] >> 8) as u8;
                // Flags as for the internal ADD AL, AH*base.
                let r = self.add(al as u16, ah.wrapping_mul(base) as u16, 0, false);
                self.regs[AX] = r & 0xFF;
                15
            }
            0xD6 => {
                let v = if self.flags & FLAG_CF != 0 { 0xFF } else { 0 };
                self.set_r8(0, v);
                3
            }
            0xD7 => {
                let off = self.regs[BX].wrapping_add(self.regs[AX] & 0xFF);
                let seg = self.dseg(DS);
                let v = self.rds8(bus, seg, off);
                self.set_r8(0, v);
                11
            }
            0xD8..=0xDF => {
                if self.pcb.esc_trap() {
                    return self.fault(bus, 7);
                }
                self.decode_modrm(bus);
                6
            }
            0xE0..=0xE2 => {
                let cx = self.regs[CX].wrapping_sub(1);
                self.regs[CX] = cx;
                let zf = self.flags & FLAG_ZF != 0;
                let t = cx != 0
                    && match op {
                        0xE0 => !zf,
                        0xE1 => zf,
                        _ => true,
                    };
                if self.jump_rel8(bus, t) {
                    16
                } else {
                    6
                }
            }
            0xE3 => {
                let t = self.regs[CX] == 0;
                if self.jump_rel8(bus, t) {
                    15
                } else {
                    5
                }
            }
            0xE4 => {
                let p = self.fetch8(bus) as u16;
                let v = self.in8(bus, p);
                self.set_r8(0, v);
                10
            }
            0xE5 => {
                let p = self.fetch8(bus) as u16;
                self.regs[AX] = self.in16(bus, p);
                10
            }
            0xE6 => {
                let p = self.fetch8(bus) as u16;
                let v = self.regs[AX] as u8;
                self.out8(bus, p, v);
                9
            }
            0xE7 => {
                let p = self.fetch8(bus) as u16;
                let v = self.regs[AX];
                self.out16(bus, p, v);
                9
            }
            0xE8 => {
                let d = self.fetch16(bus);
                let ip = self.ip;
                self.push(bus, ip);
                self.ip = ip.wrapping_add(d);
                15
            }
            0xE9 => {
                let d = self.fetch16(bus);
                self.ip = self.ip.wrapping_add(d);
                14
            }
            0xEA => {
                let off = self.fetch16(bus);
                let seg = self.fetch16(bus);
                self.ip = off;
                self.sregs[CS] = seg;
                14
            }
            0xEB => {
                self.jump_rel8(bus, true);
                14
            }
            0xEC => {
                let v = self.in8(bus, self.regs[DX]);
                self.set_r8(0, v);
                8
            }
            0xED => {
                self.regs[AX] = self.in16(bus, self.regs[DX]);
                8
            }
            0xEE => {
                let v = self.regs[AX] as u8;
                self.out8(bus, self.regs[DX], v);
                7
            }
            0xEF => {
                let v = self.regs[AX];
                self.out16(bus, self.regs[DX], v);
                7
            }
            0xF4 => {
                self.halted = true;
                2
            }
            0xF5 => {
                self.flags ^= FLAG_CF;
                2
            }
            0xF6 | 0xF7 => self.group3(bus, op & 1 != 0),
            0xF8 => {
                self.flags &= !FLAG_CF;
                2
            }
            0xF9 => {
                self.flags |= FLAG_CF;
                2
            }
            0xFA => {
                self.flags &= !FLAG_IF;
                2
            }
            0xFB => {
                if self.flags & FLAG_IF == 0 {
                    self.inhibit = true;
                }
                self.flags |= FLAG_IF;
                2
            }
            0xFC => {
                self.flags &= !FLAG_DF;
                2
            }
            0xFD => {
                self.flags |= FLAG_DF;
                2
            }
            0xFE => {
                self.decode_modrm(bus);
                let v = self.rm8(bus) as u16;
                let r = match self.reg_field() {
                    0 => self.inc(v, false),
                    1 => self.dec(v, false),
                    _ => return self.fault(bus, 6),
                };
                self.set_rm8(bus, r as u8);
                self.rmc(3, 15)
            }
            0xFF => self.group5(bus),
            // Prefixes are consumed by `execute`; never reached.
            _ => self.fault(bus, 6),
        }
    }

    fn group3<B: Bus186 + ?Sized>(&mut self, bus: &mut B, w: bool) -> u32 {
        self.decode_modrm(bus);
        let v = self.rm_w(bus, w);
        match self.reg_field() {
            0 | 1 => {
                let imm = if w {
                    self.fetch16(bus)
                } else {
                    self.fetch8(bus) as u16
                };
                self.logic(v & imm, w);
                self.rmc(4, 10)
            }
            2 => {
                self.set_rm_w(bus, w, !v);
                self.rmc(3, 10)
            }
            3 => {
                let r = self.sub(0, v, 0, w);
                self.set_rm_w(bus, w, r);
                self.rmc(3, 10)
            }
            4 => {
                let hi_nz = if w {
                    let r = self.regs[AX] as u32 * v as u32;
                    self.regs[AX] = r as u16;
                    self.regs[DX] = (r >> 16) as u16;
                    r >> 16 != 0
                } else {
                    let r = (self.regs[AX] & 0xFF) * v;
                    self.regs[AX] = r;
                    r >> 8 != 0
                };
                self.mul_flags(hi_nz, w);
                if w {
                    self.rmc(36, 42)
                } else {
                    self.rmc(27, 33)
                }
            }
            5 => {
                let ovf = if w {
                    let r = self.regs[AX] as i16 as i32 * v as i16 as i32;
                    self.regs[AX] = r as u16;
                    self.regs[DX] = (r >> 16) as u16;
                    r != r as i16 as i32
                } else {
                    let r = (self.regs[AX] as u8 as i8 as i16) * (v as u8 as i8 as i16);
                    self.regs[AX] = r as u16;
                    r != r as i8 as i16
                };
                self.mul_flags(ovf, w);
                if w {
                    self.rmc(35, 41)
                } else {
                    self.rmc(26, 32)
                }
            }
            6 => {
                if w {
                    let dividend = ((self.regs[DX] as u32) << 16) | self.regs[AX] as u32;
                    if v == 0 || dividend / v as u32 > 0xFFFF {
                        return self.fault(bus, 0) + 38;
                    }
                    self.regs[AX] = (dividend / v as u32) as u16;
                    self.regs[DX] = (dividend % v as u32) as u16;
                    self.rmc(38, 44)
                } else {
                    let dividend = self.regs[AX];
                    if v == 0 || dividend / v > 0xFF {
                        return self.fault(bus, 0) + 29;
                    }
                    self.regs[AX] = ((dividend % v) << 8) | (dividend / v);
                    self.rmc(29, 35)
                }
            }
            _ => {
                if w {
                    let dividend =
                        (((self.regs[DX] as u32) << 16) | self.regs[AX] as u32) as i32 as i64;
                    let d = v as i16 as i64;
                    if d == 0 {
                        return self.fault(bus, 0) + 57;
                    }
                    let (q, r) = (dividend / d, dividend % d);
                    if !(-0x7FFF..=0x7FFF).contains(&q) {
                        return self.fault(bus, 0) + 57;
                    }
                    self.regs[AX] = q as u16;
                    self.regs[DX] = r as u16;
                    self.rmc(57, 63)
                } else {
                    let dividend = self.regs[AX] as i16 as i32;
                    let d = v as u8 as i8 as i32;
                    if d == 0 {
                        return self.fault(bus, 0) + 48;
                    }
                    let (q, r) = (dividend / d, dividend % d);
                    if !(-0x7F..=0x7F).contains(&q) {
                        return self.fault(bus, 0) + 48;
                    }
                    self.regs[AX] = ((r as u8 as u16) << 8) | q as u8 as u16;
                    self.rmc(48, 54)
                }
            }
        }
    }

    #[inline]
    fn mul_flags(&mut self, carry: bool, w: bool) {
        let lo = if w {
            self.regs[AX]
        } else {
            self.regs[AX] & 0xFF
        };
        let mut f = Self::szp(lo, w);
        if carry {
            f |= FLAG_CF | FLAG_OF;
        }
        self.set_arith(f);
    }

    fn group5<B: Bus186 + ?Sized>(&mut self, bus: &mut B) -> u32 {
        self.decode_modrm(bus);
        let rf = self.reg_field();
        match rf {
            0 | 1 => {
                let v = self.rm16(bus);
                let r = if rf == 0 {
                    self.inc(v, true)
                } else {
                    self.dec(v, true)
                };
                self.set_rm16(bus, r);
                self.rmc(3, 15)
            }
            2 => {
                let t = self.rm16(bus);
                let ip = self.ip;
                self.push(bus, ip);
                self.ip = t;
                self.rmc(13, 19)
            }
            3 | 5 => {
                if !self.mem_op {
                    return self.fault(bus, 6);
                }
                let off = self.rds16(bus, self.ea_seg, self.ea_off);
                let seg = self.rds16(bus, self.ea_seg, self.ea_off.wrapping_add(2));
                if rf == 3 {
                    let cs = self.sregs[CS];
                    self.push(bus, cs);
                    let ip = self.ip;
                    self.push(bus, ip);
                }
                self.sregs[CS] = seg;
                self.ip = off;
                if rf == 3 {
                    38
                } else {
                    26
                }
            }
            4 => {
                self.ip = self.rm16(bus);
                self.rmc(11, 17)
            }
            6 => {
                let v = if !self.mem_op && self.modrm & 7 == SP as u8 {
                    self.regs[SP].wrapping_sub(2)
                } else {
                    self.rm16(bus)
                };
                self.push(bus, v);
                self.rmc(10, 16)
            }
            _ => self.fault(bus, 6),
        }
    }

    /// String instructions (MOVS CMPS STOS LODS SCAS INS OUTS), with REP.
    fn string_op<B: Bus186 + ?Sized>(&mut self, bus: &mut B, op: u8) -> u32 {
        let w = op & 1 != 0;
        let delta: u16 = if w { 2 } else { 1 };
        let delta = if self.flags & FLAG_DF != 0 {
            delta.wrapping_neg()
        } else {
            delta
        };
        let src = self.dseg(DS);
        let (base, per) = match op {
            0x6C..=0x6F => (8, 8),
            0xA4 | 0xA5 => (8, 8),
            0xA6 | 0xA7 => (5, 22),
            0xAA | 0xAB => (6, 9),
            0xAC | 0xAD => (6, 11),
            _ => (5, 15),
        };
        let compare = matches!(op, 0xA6 | 0xA7 | 0xAE | 0xAF);
        if self.rep == 0 {
            self.string_iter(bus, op, w, src, delta);
            return match op {
                0x6C..=0x6F | 0xA4 | 0xA5 => 14,
                0xA6 | 0xA7 => 22,
                0xAA | 0xAB => 10,
                0xAC | 0xAD => 12,
                _ => 15,
            };
        }
        let mut clocks = base;
        while self.regs[CX] != 0 {
            self.string_iter(bus, op, w, src, delta);
            self.regs[CX] = self.regs[CX].wrapping_sub(1);
            clocks += per;
            if compare {
                let zf = self.flags & FLAG_ZF != 0;
                if (self.rep == 1 && !zf) || (self.rep == 2 && zf) {
                    break;
                }
            }
            if self.regs[CX] != 0 && clocks >= REP_SLICE_CLOCKS {
                self.ip = self.instr_ip;
                self.rep_pending = true;
                break;
            }
        }
        clocks
    }

    #[inline]
    fn string_iter<B: Bus186 + ?Sized>(
        &mut self,
        bus: &mut B,
        op: u8,
        w: bool,
        src: usize,
        delta: u16,
    ) {
        let si = self.regs[SI];
        let di = self.regs[DI];
        match op {
            0xA4 | 0xA5 => {
                if w {
                    let v = self.rds16(bus, src, si);
                    self.wrs16(bus, ES, di, v);
                } else {
                    let v = self.rds8(bus, src, si);
                    self.wrs8(bus, ES, di, v);
                }
                self.regs[SI] = si.wrapping_add(delta);
                self.regs[DI] = di.wrapping_add(delta);
            }
            0xA6 | 0xA7 => {
                let (a, b) = if w {
                    (self.rds16(bus, src, si), self.rds16(bus, ES, di))
                } else {
                    (
                        self.rds8(bus, src, si) as u16,
                        self.rds8(bus, ES, di) as u16,
                    )
                };
                self.sub(a, b, 0, w);
                self.regs[SI] = si.wrapping_add(delta);
                self.regs[DI] = di.wrapping_add(delta);
            }
            0xAA | 0xAB => {
                if w {
                    let v = self.regs[AX];
                    self.wrs16(bus, ES, di, v);
                } else {
                    let v = self.regs[AX] as u8;
                    self.wrs8(bus, ES, di, v);
                }
                self.regs[DI] = di.wrapping_add(delta);
            }
            0xAC | 0xAD => {
                if w {
                    self.regs[AX] = self.rds16(bus, src, si);
                } else {
                    let v = self.rds8(bus, src, si);
                    self.set_r8(0, v);
                }
                self.regs[SI] = si.wrapping_add(delta);
            }
            0xAE | 0xAF => {
                let b = if w {
                    self.rds16(bus, ES, di)
                } else {
                    self.rds8(bus, ES, di) as u16
                };
                self.sub(self.regs[AX], b, 0, w);
                self.regs[DI] = di.wrapping_add(delta);
            }
            0x6C | 0x6D => {
                let port = self.regs[DX];
                if w {
                    let v = self.in16(bus, port);
                    self.wrs16(bus, ES, di, v);
                } else {
                    let v = self.in8(bus, port);
                    self.wrs8(bus, ES, di, v);
                }
                self.regs[DI] = di.wrapping_add(delta);
            }
            _ => {
                let port = self.regs[DX];
                if w {
                    let v = self.rds16(bus, src, si);
                    self.out16(bus, port, v);
                } else {
                    let v = self.rds8(bus, src, si);
                    self.out8(bus, port, v);
                }
                self.regs[SI] = si.wrapping_add(delta);
            }
        }
    }
}

/// 20-bit physical address of seg:off.
#[inline(always)]
pub fn lin(seg: u16, off: u16) -> u32 {
    (((seg as u32) << 4) + off as u32) & 0xF_FFFF
}
