//! The Dolphin (D0) processor: control section, arithmetic section and the
//! processor side of the memory system.
//!
//! Sources: "D0 Hardware Manual" (C. Thacker et al., May 1979, CHM
//! cyan/d0docs/D0Manual.Press), D0Lang.mc (Oct 1981), the boot EPROM source
//! Boot.mc and the D0 logic drawings (cyan/d0logic).  Section numbers below
//! refer to the hardware manual.
//!
//! The model is at the microinstruction level: each call to [`Cpu::step`]
//! executes one microinstruction ("instruction time" = two machine cycles,
//! three when a conditional branch succeeds).  The pipeline effects that
//! microcode can observe are modelled explicitly:
//!
//! * R and T writes complete during the following instruction, with
//!   bypassing; a memory reference holds the previous instruction's write
//!   (in H3P) until the next non-memory instruction and puts the address sum
//!   on the bypass path (the "bypass kludge", section 5.2.5).
//! * `LoadPage` takes effect for the instruction after next (4.1).
//! * APC is reloaded with `TPC[HTask]` at t2 of every instruction, so a
//!   `Return` switches tasks (4.3).
//! * Control store reads and writes execute twice under CSOp (4.9).
//! * Errors fault one instruction late, forcing task 15 to location 1 (4.6).

use crate::machine::bitline::BitLine;
use super::mem::{MapEntry, Storage};

/// Machine cycle.  Dolphins were built with 40 MHz crystals (four clock
/// phases per cycle); 44.5 and 50 MHz crystals were also used.
pub const CYCLE_NS: u64 = 100;

/// One 36-bit control store word, in the hardware's bit order: bit 0 (MSB of
/// the word) is at bit 35 of the u64.  `RSEL[0:1]` are stored complemented, as
/// the hardware keeps them.
#[inline]
fn field(w: u64, first: u32, last: u32) -> u32 {
    ((w >> (35 - last)) & ((1u64 << (last - first + 1)) - 1)) as u32
}

/// A decoded microinstruction (fields in logical form).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inst {
    pub mem: bool,
    pub rmod: bool,
    /// RSEL with `RSEL[0:1]` uncomplemented.
    pub rsel: u8,
    pub aluf: u8,
    pub bsel: u8,
    pub f1: u8,
    pub lr: bool,
    pub lt: bool,
    pub f2: u8,
    pub jc: u8,
    pub ja: u8,
    pub parity_ok: bool,
}

impl Inst {
    pub fn decode(w: u64) -> Inst {
        let rsel_hi = field(w, 2, 5) as u8 ^ 0b1100;
        let rsel_lo = field(w, 32, 33) as u8;
        let ja_lo = field(w, 25, 30) as u8;
        let ja_hi = field(w, 34, 35) as u8;
        Inst {
            mem: field(w, 0, 0) != 0,
            rmod: field(w, 1, 1) != 0,
            rsel: (rsel_hi << 2) | rsel_lo,
            aluf: field(w, 6, 9) as u8,
            bsel: field(w, 10, 11) as u8,
            f1: field(w, 12, 15) as u8,
            lr: field(w, 16, 16) != 0,
            lt: field(w, 17, 17) != 0,
            f2: field(w, 18, 21) as u8,
            jc: field(w, 22, 24) as u8,
            ja: (ja_hi << 6) | ja_lo,
            // Odd parity over the 36 bits.
            parity_ok: (w & 0xf_ffff_ffff).count_ones() & 1 == 1,
        }
    }

    /// The memory-reference SRC/DEST field (BSEL,,F1,,LR,,LT).
    #[inline]
    pub fn srcdst(&self) -> u8 {
        (self.bsel << 6) | (self.f1 << 2) | ((self.lr as u8) << 1) | self.lt as u8
    }
}

/// Assemble a control-store word from the three words of a MicroD/.eb
/// record: W0 = bits 0-15, W1 = bits 16-31, `W2[0:3]` = bits 32-35.
pub fn cs_word(w0: u16, w1: u16, w2: u16) -> u64 {
    ((w0 as u64) << 20) | ((w1 as u64) << 4) | ((w2 as u64 >> 12) & 0xf)
}

/// WriteCS0&2 (4.9): bits 0-15 from CSIn and 32-35 from its extension;
/// bits 16-31 are kept.
pub fn merge_cs02(old: u64, csin: u16, ext: u8) -> u64 {
    (old & (0xffffu64 << 4)) | ((csin as u64) << 20) | (ext as u64 & 0xf)
}

/// WriteCS1 (4.9): bits 16-31 from CSIn; the rest are kept.
pub fn merge_cs1(old: u64, csin: u16) -> u64 {
    (old & !(0xffffu64 << 4)) | ((csin as u64) << 4)
}

// F1 decodes (Table 3.8).
const F1_BBFA: u8 = 0o0;
const F1_RS232: u8 = 0o1;
const F1_LOADTIMER: u8 = 0o2;
const F1_ADDTOTIMER: u8 = 0o3;
const F1_LOADPAGE: u8 = 0o5;
const F1_GROUPB: u8 = 0o7;
const F1_WFA: u8 = 0o11;
const F1_BBFB: u8 = 0o12;
const F1_WFB: u8 = 0o13;
const F1_RF: u8 = 0o14;
const F1_BBFBX: u8 = 0o15;
const F1_NEXTINST: u8 = 0o16;
const F1_NEXTDATA: u8 = 0o17;
// F2 decodes.
const F2_REGSHIFT: u8 = 0o0;
const F2_STKP: u8 = 0o1;
const F2_FREEZERESULT: u8 = 0o2;
const F2_STACKSHIFT: u8 = 0o3;
const F2_CYCLECONTROL: u8 = 0o4;
const F2_SB: u8 = 0o5;
const F2_DB: u8 = 0o6;
const F2_BRANCHSHIFT: u8 = 0o10;
const F2_SALUF: u8 = 0o11;
const F2_MNBR: u8 = 0o13;
const F2_PCF: u8 = 0o14;
const F2_RESETMEMERRS: u8 = 0o15;
const F2_USECOUTASCIN: u8 = 0o16;
const F2_PRINTER: u8 = 0o17;
// Group B.
const GB_RESETERRORS: u8 = 0o1;
const GB_INCMPANEL: u8 = 0o2;
const GB_CLRMPANEL: u8 = 0o3;
const GB_GENSRCLOCK: u8 = 0o4;
const GB_RESETWDT: u8 = 0o5;
const GB_BOOT: u8 = 0o6;
const GB_SETFAULT: u8 = 0o7;
const GB_APC: u8 = 0o10;
const GB_RESTORE: u8 = 0o11;
const GB_RESETFAULT: u8 = 0o12;
const GB_USECTASK: u8 = 0o13;
const GB_WRITECS02: u8 = 0o14;
const GB_WRITECS1: u8 = 0o15;
const GB_READCS: u8 = 0o16;
const GB_D0OFF: u8 = 0o17;

// Memory reference types (Figure 2.5).
pub const MT_IOFETCH4: u8 = 1;
pub const MT_READPIPE: u8 = 2;
pub const MT_REFRESH: u8 = 3;
pub const MT_PFETCH1: u8 = 4;
pub const MT_PFETCH2: u8 = 5;
pub const MT_PFETCH4: u8 = 6;
pub const MT_INPUT: u8 = 7;
pub const MT_PSTORE1: u8 = 8;
pub const MT_PSTORE2: u8 = 9;
pub const MT_PSTORE4: u8 = 10;
pub const MT_OUTPUT: u8 = 11;
pub const MT_IOFETCH16: u8 = 12;
pub const MT_IOSTORE4: u8 = 13;
pub const MT_XMAP: u8 = 14;
pub const MT_IOSTORE16: u8 = 15;

/// Parity register bits (3.7), as read on `R[4:7]`.
pub const PAR_STACKOVF: u8 = 8;
/// StkP value that raises StackOvf (see the ALU-board PROM note at its use).
const STACK_LIMIT: u8 = 0o17;
pub const PAR_CSPARITY: u8 = 4;
pub const PAR_RPARITY: u8 = 2;
pub const PAR_MEMERR: u8 = 1;

/// Boot reasons (Table 3.1, BootReason `R[10:15]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootReason {
    Tester = 0x20,
    Panel = 0x10,
    Watchdog = 0x08,
    Function = 0x04,
    Power = 0x02,
    Parity = 0x01,
}

/// What the processor needs from the I/O controllers on the backplane
/// (section 6).  Device addresses are task,,register.
pub trait IoBus {
    /// INPUT / IOStore data from a controller register.
    fn input(&mut self, addr: u8) -> u16;
    /// OUTPUT data to a controller register.
    fn output(&mut self, addr: u8, v: u16);
    /// IOFetch: words from memory to a controller.
    fn io_fetch(&mut self, addr: u8, words: &[u16]);
    /// IOStore: words from a controller to memory.
    fn io_store(&mut self, addr: u8, words: &mut [u16]);
    /// The IOStrobe line, raised for one cycle while `task` runs.
    fn io_strobe(&mut self, task: u8);
    /// The wire-ored IOAttn line for the running task.
    fn io_attn(&mut self, task: u8) -> bool;
    /// Tasks requesting wakeups (bit n = task n).
    fn wakeups(&self) -> u16;
    /// A Return has dispatched `task` (possibly the task already running).
    fn task_run(&mut self, _task: u8) {}
    /// One SRClock with `bit` on SRIn' of the first slot (6.2).
    fn sr_clock(&mut self, bit: bool);
    /// The RUN signal dropped (boot): controllers reset and quiesce.
    fn reset(&mut self);
}

/// One timer slot (3.10).
#[derive(Clone, Copy, Debug, Default)]
struct TimerSlot {
    state: u8,
    data: u8,
}

/// An entry of the memory error pipe (5.5).
#[derive(Clone, Copy, Debug, Default)]
struct PipeEntry {
    va: u32,
    task: u8,
    reftype: u8,
    map: u16,
}

/// Where the previous instruction's R/T write is going (written in cycle 3,
/// i.e. during the next instruction, with bypass).
#[derive(Clone, Copy, Debug, Default)]
struct PendingWrite {
    r: Option<u8>,
    t: Option<u8>,
    value: u16,
}

pub struct Cpu {
    pub cs: Vec<u64>,
    decoded: Vec<Inst>,
    pub rm: [u16; 256],
    pub t: [u16; 16],
    pub tpc: [u16; 16],
    pub stkp: u8,
    pub sstkp: u8,
    /// Result register: ALU<0, Carry, ALU#0, NoOverflow.
    pub res_neg: bool,
    pub res_carry: bool,
    pub res_nz: bool,
    pub res_noovf: bool,
    /// SALUF as loaded from `H2[8:15]` (MA', MB, `SALUF[0:5]`).
    pub saluf: u8,
    pub apc: u16,
    pub apctask: u8,
    /// CTask: modifies R addresses and addresses T; 15 while Fault.
    pub ctask: u8,
    /// InCTsk: the task that was running when a fault started.
    pub inctask: u8,
    pub cia: u16,
    pub page: u8,
    pub csop: bool,
    csin: u16,
    csin_ext: u8,
    pub csdata: u16,
    pub pcf: u8,
    /// Debugging: the last MC1 fault (virtual address, task, reference type).
    pub last_fault: (u32, u8, u8),
    /// Debugging: the last NextInst dispatches of task 0 (bytecode, PCB,
    /// PCBhi, PCF, RM 40, RM 41, StkP, T, Stack, Stack-1, RM 0, CIA),
    /// frozen at the first fault on `ring_freeze_va`.
    pub op_ring: Option<std::collections::VecDeque<[u16; 12]>>,
    pub ring_freeze_va: Option<u32>,
    pub ring_frozen: bool,
    pub pcx: u8,
    pub bytecode: u8,
    /// Debugging: log Mesa opcode dispatches (NextInst in task 0).
    pub mesa_trace: bool,
    pub sb: u8,
    pub db: u8,
    pub sbx: u8,
    pub dbx: u8,
    pub mwx: u8,
    pub mnbr: u16,
    pub rs232_out: u16,
    pub printer_out: u16,
    pub printer_in: u16,
    pub rs232_in: u16,
    /// The RS-232 line's host end (HM 3.9.3): NextBitToGo (rs232_out bit
    /// 15) goes out at each timer Send, the line is latched into rs232_in
    /// bit 8 at each Sample; 1 = mark on both.
    pub rs232: BitLine,
    /// Emulated time, for the RS-232 line (the owner keeps it current).
    pub now_ns: u64,
    /// Parity register (PAR_* bits).
    pub parity: u8,
    pub fault: bool,
    /// Instructions until a detected error faults (None = no error).
    fault_delay: Option<u8>,
    /// The machine cycle from which an MC1 fault aborts the instruction
    /// starting then (see `reference`).
    fault_at: Option<u64>,
    /// MC1 holds off new references between an MC1 error and the fault trap.
    mc1_hold: bool,
    /// R registers a faulted fetch will never fill (see `note_unfilled`).
    unfilled: Vec<u8>,
    pub boot_reason: u8,
    /// Maintenance panel, a four-digit decimal counter.
    pub mpanel: u16,
    pub powered: bool,
    /// Watchdog armed by ResetWDT; cycles left before it boots the machine.
    wdt: Option<u64>,
    timers: [TimerSlot; 16],
    timer_slot: usize,
    timer_carry: bool,
    timer_wake: bool,
    timer_reg: u16,
    timer_cycles: u64,
    /// TOD clock serial output (TimeOut branch condition).
    pub tod_line: bool,
    pw: PendingWrite,
    /// ALU output of the previous instruction (the bypass path).
    alu_prev: u16,
    /// Next instruction address.
    pub next: u16,
    bypass_log: bool,
    /// D0BYPASS=alu selects the ALUOUT bypass across memory references.
    bypass_alu: bool,
    /// The previous microinstruction's task, address and decoding (bypass log).
    prev: (u8, u16, Inst),
    /// Branch condition latched for QWO (5.2.3).
    qwo: bool,
    pipe: [PipeEntry; 2],
    pipe_slot: usize,
    /// MC1ErA, MC1ErB, MC2ErA, MC2ErB, H4PE, MapBnd.
    mc1_err: [bool; 2],
    mc2_err: [bool; 2],
    h4pe: bool,
    map_bnd: bool,
    syndrome: [u8; 2],
    pub mem: Storage,
    pub cycles: u64,
    /// The boot EPROM as 1024 microinstructions, indexed by
    /// `CSaddr[0:3]`,,`CSaddr[6:11]` (bits 32-35 are forced).
    pub boot_rom: Vec<u64>,
    pub trace: bool,
    /// Number of microinstructions executed (statistics).
    pub instructions: u64,
}

/// Timer ring PROM (misc6.tst t12sb1), indexed by ~state, TestBit, Data>=0,
/// WakePending, Data#0.  Out: bit 8 DecrRing', 7-4 new state, 3 Sample,
/// 2 Send, 1 SetWake, 0 SetCarry.
const TIMER_PROM: [u16; 256] = [
    0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o760, 0o760, 0o760, 0o760, 0o760, 0o760, 0o760, 0o760,
    0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o740, 0o430, 0o430, 0o430, 0o430, 0o430, 0o430, 0o430, 0o430,
    0o212, 0o202, 0o330, 0o320, 0o330, 0o320, 0o330, 0o320, 0o212, 0o202, 0o330, 0o320, 0o330, 0o320, 0o330, 0o320,
    0o206, 0o202, 0o304, 0o300, 0o304, 0o300, 0o304, 0o300, 0o206, 0o202, 0o304, 0o300, 0o304, 0o300, 0o304, 0o300,
    0o660, 0o660, 0o660, 0o660, 0o660, 0o660, 0o660, 0o660, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640,
    0o424, 0o424, 0o424, 0o424, 0o424, 0o424, 0o424, 0o424, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640, 0o640,
    0o221, 0o220, 0o221, 0o220, 0o221, 0o220, 0o221, 0o220, 0o221, 0o220, 0o221, 0o220, 0o221, 0o220, 0o221, 0o220,
    0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200, 0o200,
    0o620, 0o620, 0o620, 0o620, 0o620, 0o620, 0o620, 0o620, 0o560, 0o560, 0o560, 0o560, 0o560, 0o560, 0o560, 0o560,
    0o720, 0o720, 0o720, 0o720, 0o720, 0o720, 0o720, 0o720, 0o540, 0o540, 0o540, 0o540, 0o540, 0o540, 0o540, 0o540,
    0o202, 0o202, 0o120, 0o120, 0o120, 0o120, 0o120, 0o120, 0o202, 0o202, 0o120, 0o120, 0o120, 0o120, 0o120, 0o120,
    0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500, 0o500,
    0o502, 0o502, 0o460, 0o460, 0o460, 0o460, 0o460, 0o460, 0o112, 0o102, 0o070, 0o060, 0o070, 0o060, 0o070, 0o060,
    0o502, 0o502, 0o440, 0o440, 0o440, 0o440, 0o440, 0o440, 0o106, 0o102, 0o044, 0o040, 0o044, 0o040, 0o044, 0o040,
    0o502, 0o502, 0o420, 0o420, 0o420, 0o420, 0o420, 0o420, 0o102, 0o102, 0o020, 0o020, 0o020, 0o020, 0o020, 0o020,
    0o400, 0o400, 0o400, 0o400, 0o400, 0o400, 0o400, 0o400, 0o001, 0o000, 0o001, 0o000, 0o001, 0o000, 0o001, 0o000,
];

impl Cpu {
    pub fn new(mem: Storage, boot_rom: Vec<u64>) -> Cpu {
        let mut c = Cpu {
            cs: vec![0; 4096],
            decoded: vec![Inst::default(); 4096],
            rm: [0; 256],
            t: [0; 16],
            tpc: [0; 16],
            stkp: 0,
            sstkp: 0,
            res_neg: false,
            res_carry: false,
            res_nz: false,
            res_noovf: true,
            saluf: 0,
            apc: 0,
            apctask: 0,
            ctask: 0,
            inctask: 0,
            cia: 0,
            page: 0,
            csop: false,
            csin: 0,
            csin_ext: 0,
            csdata: 0,
            pcf: 0,
            last_fault: (0, 0, 0),
            op_ring: None,
            ring_freeze_va: None,
            ring_frozen: false,
            mesa_trace: false,
            pcx: 0,
            bytecode: 0,
            sb: 0,
            db: 0,
            sbx: 0,
            dbx: 0,
            mwx: 0,
            mnbr: 0,
            rs232_out: 0,
            printer_out: 0,
            printer_in: 0xffff,
            // An idle RS232 line is at mark (misc p13).
            rs232_in: 0x00ff,
            rs232: BitLine::new(crate::host::serial::Link::None, 300),
            now_ns: 0,
            parity: 0,
            fault: false,
            fault_delay: None,
            fault_at: None,
            mc1_hold: false,
            unfilled: Vec::new(),
            boot_reason: 0,
            mpanel: 0,
            powered: false,
            wdt: None,
            timers: [TimerSlot::default(); 16],
            timer_slot: 0,
            timer_carry: false,
            timer_wake: false,
            timer_reg: 0,
            timer_cycles: 0,
            tod_line: false,
            pw: PendingWrite::default(),
            alu_prev: 0,
            next: 0,
            bypass_log: std::env::var_os("D0BYPLOG").is_some(),
            bypass_alu: std::env::var("D0BYPASS").is_ok_and(|v| v == "alu"),
            prev: (0, 0, Inst::default()),
            qwo: false,
            pipe: [PipeEntry::default(); 2],
            pipe_slot: 0,
            mc1_err: [false; 2],
            mc2_err: [false; 2],
            h4pe: false,
            map_bnd: false,
            syndrome: [0; 2],
            mem,
            cycles: 0,
            boot_rom,
            trace: false,
            instructions: 0,
        };
        for a in 0..4096 {
            c.write_cs(a, 0);
        }
        c
    }

    pub fn write_cs(&mut self, addr: usize, w: u64) {
        let a = addr & 0xfff;
        if std::env::var("D0CSWATCH").ok().and_then(|v| usize::from_str_radix(&v, 8).ok()) == Some(a) {
            eprintln!("CSWATCH {a:o}: {:012o} -> {:012o} task {} cia {:o} csin {:o}", self.cs[a], w, self.ctask, self.cia, self.csin);
        }
        self.cs[a] = w & 0xf_ffff_ffff;
        self.decoded[a] = Inst::decode(self.cs[a]);
    }

    pub fn inst_at(&self, addr: u16) -> Inst {
        self.decoded[(addr & 0xfff) as usize]
    }

    /// Assert the boot signal (4.10): load 1024 microinstructions from the
    /// boot EPROM and start at location 0.
    pub fn boot(&mut self, reason: BootReason, bus: &mut dyn IoBus) {
        self.powered = true;
        self.boot_reason = reason as u8;
        bus.reset();
        // The boot state machine steps APC through the first 64 words of
        // each page; the EPROM is addressed by CSaddr[0:3],,CSaddr[6:11].
        for page in 0..16usize {
            for off in 0..64usize {
                let a = (page << 8) | off;
                let w = self.boot_rom.get((page << 6) | off).copied().unwrap_or(0);
                // RSEL4-5 forced to 1, JA[0:1] forced to 0.
                let w = (w & !(0b1111u64)) | 0b1100;
                self.write_cs(a, w);
            }
        }
        self.parity = 0;
        self.fault = false;
        self.fault_delay = None;
        self.fault_at = None;
        self.mc1_hold = false;
        self.unfilled.clear();
        self.csop = false;
        self.ctask = 0;
        self.inctask = 0;
        self.apctask = 0;
        self.page = 0;
        self.next = 0;
        self.wdt = None;
        self.pw = PendingWrite::default();
        self.mc1_err = [false; 2];
        self.mc2_err = [false; 2];
        self.h4pe = false;
        self.map_bnd = false;
        self.timer_wake = false;
        // The RS232 output register (S374s, misc p15) has no clear; the
        // microcode zeroes it itself (Timer.Mc InitTimers).
    }

    /// What the maintenance panel shows: the MP register, except that the
    /// panel logic shows 8880 while a control store (IMX) parity error is
    /// latched and 8808 for an RM parity error (MPCodes, "Dolphin Booting
    /// and Maintenance Panel Codes"; EDTMP's Disp8880 check).
    pub fn mp_display(&self) -> u16 {
        if self.parity & PAR_CSPARITY != 0 {
            8880
        } else if self.parity & PAR_RPARITY != 0 {
            8808
        } else {
            self.mpanel
        }
    }

    pub fn power_off(&mut self) {
        self.powered = false;
    }

    fn mp_inc(&mut self) {
        self.mpanel = (self.mpanel + 1) % 10000;
    }

    /// HTask: the highest priority task requesting a wakeup.
    fn htask(&self, bus: &dyn IoBus) -> u8 {
        let mut w = bus.wakeups() | 1;
        if self.timer_wake {
            w |= 1 << 14;
        }
        15 - w.leading_zeros() as u8
    }

    /// The R address for a non-memory instruction, and whether it is the
    /// stack (3.2.1).  Returns None for external R-bus sources.
    fn raddr(&self, i: &Inst, rsel: u8) -> (Option<u8>, bool) {
        let task = self.ctask;
        let hi = (task >> 2) << 6;
        let mut s01 = rsel >> 4;
        let s23 = (rsel >> 2) & 3;
        let s45 = rsel & 3;
        if !i.rmod || i.mem {
            if s01 == 0 {
                s01 = task & 3;
            }
            return (Some(hi | (s01 << 4) | (s23 << 2) | s45), false);
        }
        let low = match s45 {
            0 => (self.pcf >> 1) & 3,
            1 => (self.sbx >> 4) & 3,
            2 => (self.dbx >> 4) & 3,
            _ => {
                if s01 == 3 {
                    return (Some(self.stkp), true);
                }
                return (None, false);
            }
        };
        if s01 == 0 {
            s01 = task & 3;
        }
        (Some(hi | (s01 << 4) | (s23 << 2) | low), false)
    }

    /// External R-bus sources (Table 3.1), selected with RMOD=1,
    /// `RSEL[4:5]`=3, `RSEL[0:1]`#3.
    fn ext_source(&mut self, i: &Inst, regshift: bool) -> u16 {
        let rsel = i.rsel;
        match rsel {
            0o03 => ((self.sstkp as u16) << 8) | (!self.stkp as u16 & 0xff),
            0o07 => {
                let r = ((self.res_neg as u16) << 15) | ((self.res_carry as u16) << 14) | ((self.res_nz as u16) << 13) | ((self.res_noovf as u16) << 12);
                (!r & 0xf000) | 0x0f00 | (!self.saluf as u16 & 0xff)
            }
            0o13 => ((self.syndrome[0] as u16) << 8) | self.syndrome[1] as u16,
            0o17 => self.parity as u16,
            0o27 => {
                if regshift {
                    // R.08-15 = PD.0-7: terminated high, or the printer output
                    // byte read back while DriveOutput' (bit 7) is 0 (misc p10).
                    let pd = if self.printer_out & 0x0100 == 0 { self.printer_out & 0xff } else { 0xff };
                    self.printer_in & (0xff00 | pd)
                } else {
                    let dbx = (self.dbx & 0xf) as u16;
                    (dbx << 12) | ((self.mwx as u16) << 8) | ((self.pcx as u16) << 4) | self.pcf as u16
                }
            }
            0o33 => {
                if regshift {
                    (((self.db & 0x3f) as u16) << 6) | (self.sb & 0x3f) as u16
                } else {
                    self.timer_wake = false;
                    self.timer_reg
                }
            }
            0o37 => {
                if regshift {
                    self.mnbr
                } else {
                    self.rs232_in
                }
            }
            0o43 => ((self.apctask as u16) << 12) | (self.apc & 0xfff),
            // InCTsk follows CTask and stays frozen only while Fault is
            // asserted (4.6), when CTask itself has been forced to 15.
            0o47 => ((self.inctask as u16) << 12) | (!self.ncia(i) & 0xfff),
            0o53 => self.csdata,
            // R[8:9] are grounded (cs p3).
            0o57 => ((self.page as u16) << 12) | ((self.parity as u16) << 8) | (!self.boot_reason as u16 & 0x3f),
            _ => 0xffff,
        }
    }

    /// CIA as an R source (4.1, 4.8): CIA is loaded at t2 with the
    /// successor's address, so an instruction reads its successor, without
    /// the late low-order bit of a branch or of a NextInst Return (EDTNF
    /// CheckByteCode expects 2000b + 4n after NIRET to 2001b + 4n).  Fault
    /// freezes CIA on the aborted instruction.
    fn ncia(&self, i: &Inst) -> u16 {
        if self.fault {
            return self.cia;
        }
        let page = (self.page as u16) << 8;
        match i.jc {
            0..=3 => page | (i.ja as u16 & 0xfe),
            4 | 5 => page | i.ja as u16,
            // A NextInst Return reads the dispatch (2000b + 4*ByteCode)
            // whether or not it task switches (EDTNF tests both).
            6 if i.ja & 1 != 0 => 0o2000 + 4 * self.bytecode as u16,
            6 => self.apc & 0xfff,
            _ => page | (i.ja as u16 & 0xf0) | (self.apc & 0xf),
        }
    }

    /// The cycler/masker driven by a short field descriptor (3.6.1).
    /// Returns ALUA and, for DISPATCH codes, the dispatch value.
    fn sfd(h1: u16, d: u8) -> (u16, bool) {
        const LDF_START: [u16; 16] = [0, 0o0, 0o20, 0o37, 0o55, 0o72, 0o106, 0o121, 0o133, 0o144, 0o154, 0o163, 0o171, 0o176, 0o202, 0o205];
        let d = d as u16;
        let field = |pos: u16, size: u16| -> u16 {
            let sh = 16 - pos - size;
            (h1 >> sh) & (((1u32 << size) - 1) as u16)
        };
        if d <= 0o206 {
            for size in (1..16u16).rev() {
                let start = LDF_START[size as usize];
                if d >= start {
                    let pos = d - start;
                    if pos + size <= 16 {
                        return (field(pos, size), false);
                    }
                }
            }
            return (h1, false);
        }
        match d {
            0o207..=0o226 => (field(d - 0o207, 1), true),
            0o227..=0o245 => (field(d - 0o227, 2), true),
            0o246..=0o263 => (field(d - 0o246, 3), true),
            0o264..=0o300 => (field(d - 0o264, 4), true),
            0o301..=0o317 => (h1 << (d - 0o300), false),
            0o320..=0o336 => (h1.rotate_left((d - 0o317) as u32), false),
            0o337 => (h1 & 0o177400, false),
            0o340 => (0, false),
            0o341 => ((h1 >> 1) & 0o40100, false),
            0o342 => (h1 & 2, false),
            0o343 => (h1 & 4, false),
            0o344 => (h1 & 5, false),
            0o345 => (h1 & 6, false),
            0o346 => (h1 & 0o10, false),
            0o347 => (h1 & !1, false),
            0o350 => (h1 & !2, false),
            0o351 => (h1 & !3, false),
            0o352 => (h1 & !4, false),
            0o353 => (h1 & !5, false),
            0o354 => (h1 & !6, false),
            0o355 => (h1 & !7, false),
            0o356 => ((h1 >> 8) & 0o360, false),
            _ => (h1, false),
        }
    }

    /// The 74S181 ALU with the D0's inverted B input.  `code` is the six-bit
    /// SALUF function (M,S3..S0,carry select, Table 3.5.1).
    fn alu(a: u16, b: u16, code: u8, cin: bool) -> (u16, bool, bool) {
        let s = (code >> 1) & 0xf;
        let m = code & 0x20 != 0;
        let (a32, b32) = (a as u32, !b as u32 & 0xffff);
        let nb = !b32 & 0xffff;
        // 181 internal: X = A | (B&S0) | (B'&S1), Y = (A&B'&S2) | (A&B&S3),
        // F = X + Y + Cn (arithmetic) or X xor Y xor 1 bitwise (logic).
        let x = a32 | if s & 1 != 0 { b32 } else { 0 } | if s & 2 != 0 { nb } else { 0 };
        let y = (if s & 4 != 0 { a32 & nb } else { 0 }) | (if s & 8 != 0 { a32 & b32 } else { 0 });
        let sum = x + y + cin as u32;
        let carry = sum & 0x10000 != 0;
        let f = if m { !(x ^ y) & 0xffff } else { sum & 0xffff };
        let ovf = ((x ^ sum) & (y ^ sum) & 0x8000) != 0;
        (f as u16, carry, ovf)
    }

    /// Six-bit ALU code for an ALUF field value (Table 3.5).
    fn aluf_code(&self, aluf: u8) -> (u8, bool) {
        match aluf {
            0 => (0o52, false),
            1 => (0o76, false),
            2 => (0o56, false),
            3 => (0o72, false),
            4 => (0o62, false),
            5 => (0o66, false),
            6 => (0o74, false),
            7 => (0o54, false),
            8 => (0o01, true),
            9 => (0o14, false),
            10 => (0o15, true),
            11 => (0o36, false),
            12 => (0o23, true),
            13 => (0o22, false),
            14 => (0o76, false),
            _ => (self.saluf & 0x3f, self.saluf & 1 != 0),
        }
    }

    fn mask1(x: u8, y: u8) -> u16 {
        // Ones in (MSB-numbered) bits x through x+y.
        let mut m = 0u16;
        for b in x..=(x + y).min(15) {
            m |= 0x8000 >> b;
        }
        m
    }

    fn stack_delta(rsel: u8, shift: bool) -> i8 {
        match ((rsel >> 2) & 3, shift) {
            (0, false) => 0,
            (1, false) => 1,
            (2, false) => -1,
            (3, false) => -2,
            (0, true) => 2,
            (1, true) => 3,
            (2, true) => 0,
            _ => -3,
        }
    }

    fn stkp_add(sp: u8, d: i8) -> u8 {
        (sp & 0xf0) | ((sp as i16 + d as i16) as u8 & 0x0f)
    }

    fn raise(&mut self, bits: u8) {
        self.parity |= bits;
        if self.fault_delay.is_none() {
            self.fault_delay = Some(1);
        }
    }

    /// Execute one microinstruction.  Returns the number of machine cycles
    /// it took.
    pub fn step(&mut self, bus: &mut dyn IoBus) -> u32 {
        if !self.powered {
            return 2;
        }
        self.instructions += 1;
        let mut cycles = 2u32;
        // An instruction reading a register that a faulted fetch was to
        // fill waits for the data, so the fault aborts it.
        if let Some(at) = self.fault_at {
            if self.cycles >= at {
                self.fault_at = None;
                self.fault_delay = Some(0);
            }
        }
        if !self.unfilled.is_empty() && (self.fault_at.is_some() || matches!(self.fault_delay, Some(d) if d > 0)) {
            let i = self.decoded[(self.next & 0xfff) as usize];
            let f1 = if i.bsel == 2 { Some(i.f1) } else { None };
            let reads_r = i.mem || i.aluf != 0 || i.bsel == 3 || matches!(f1, Some(F1_RF | F1_WFA | F1_WFB | F1_BBFA | F1_BBFB | F1_NEXTINST | F1_NEXTDATA));
            if reads_r {
                if let (Some(a), _) = self.raddr(&i, i.rsel) {
                    if self.unfilled.contains(&a) {
                        self.fault_at = None;
                        self.fault_delay = Some(0);
                    }
                }
            }
        }
        // While MC1 holds a faulted reference, a memory instruction is
        // aborted and repeated (memory busy, HM 4.5 case 2; Fault.mc: "a
        // following reference is aborted if a page or write protect fault is
        // about to happen for a PREVIOUS reference"), and so is the first mi
        // of a bytecode while the emulator's reference is still being mapped
        // (EmRef & NewInst, D0misc p.2 abort logic, HM 3.6.4.1).
        if self.mc1_hold && self.fault_at.is_some() && !self.fault {
            let a = self.next & 0xfff;
            let i = self.decoded[a as usize];
            if i.mem || (a & 0o6003 == 0o2001 && self.last_fault.1 <= 1) {
                self.cycles += 2;
                self.tick_misc(2, bus);
                return 2;
            }
        }
        // A detected error faults a later instruction (4.6, D0 Gotchas).
        if let Some(d) = self.fault_delay {
            if d == 0 {
                self.fault_delay = None;
                if self.inctask == 15 {
                    // CS p13: an error while InCTsk = 15 boots (ParityBoot);
                    // otherwise it wakes task 15 (ParErrWakeup).
                    self.boot(BootReason::Parity, bus);
                    return 2;
                }
                if !self.fault {
                    self.fault = true;
                    self.cia = self.next;
                }
                self.ctask = 15;
                self.next = 1;
                self.csop = false;
                self.mc1_hold = false;
                self.unfilled.clear();
            } else {
                self.fault_delay = Some(d - 1);
            }
        }
        let addr = self.next & 0xfff;
        let i = self.decoded[addr as usize];
        if !i.parity_ok {
            self.raise(PAR_CSPARITY);
        }
        if self.trace {
            let rv = match self.raddr(&i, i.rsel).0 {
                Some(a) => self.rm[a as usize],
                None => 0,
            };
            eprintln!(
                "D0 t{:x} {:04o}: {:012o} {}  ; T={:o} R={:o}",
                self.ctask,
                addr,
                self.cs[addr as usize],
                super::disasm::disasm(&i),
                self.t[self.ctask as usize],
                rv
            );
        }
        if i.mem {
            cycles += self.mem_inst(addr, &i, bus);
        } else {
            cycles += self.normal_inst(addr, &i, bus);
        }
        if self.bypass_log {
            self.prev = (self.ctask, addr, i);
        }
        self.cycles += cycles as u64;
        self.tick_misc(cycles as u64, bus);
        cycles
    }

    fn normal_inst(&mut self, addr: u16, i: &Inst, bus: &mut dyn IoBus) -> u32 {
        // The task executing this instruction (a Return switches `ctask`
        // before the instruction's own T write is posted).
        let task = self.ctask;
        // PCF as it stood at t0: PCX latches this, not a NextData/NextInst
        // increment made by the same instruction (BackPC does PCF _ PCX-1).
        let pcf0 = self.pcf;
        // SStkP and StkP are clocked on the same edge (ALU p11; manual 3.2.2):
        // SStkP gets StkP as it stood before this instruction.
        let stkp0 = self.stkp;
        let fn_ok = i.bsel == 2;
        let f1 = if fn_ok { Some(i.f1) } else { None };
        // Only NextInst needs the early sample. APC samples again after I/O.
        let next_inst_ready = f1 == Some(F1_NEXTINST) && self.htask(bus) == 0;
        let gb = if f1 == Some(F1_GROUPB) { Some(i.f2) } else { None };
        // F2ok (CS p10): F2 is off when F1 uses the F2 field (Group B,
        // LoadPage) and also for the unused F1 codes 4 and 6.
        let f2 = if fn_ok && !matches!(i.f1, F1_GROUPB | F1_LOADPAGE | 0o4 | 0o6) { Some(i.f2) } else { None };
        let regshift = f2 == Some(F2_REGSHIFT);
        let stackshift = f2 == Some(F2_STACKSHIFT);

        // NextInst/NextData with an empty buffer trap to location 0 (4.5).
        if (f1 == Some(F1_NEXTINST) || f1 == Some(F1_NEXTDATA)) && self.pcf & 8 != 0 {
            // CS p2: LoadTPC = Call | NIRet; without a Call TPC is left alone.
            if i.jc == 5 {
                self.tpc[self.ctask as usize] = addr;
            }
            self.cia = addr;
            self.next = 0;
            return 0;
        }

        // ---- Cycle 0: read R and T (with bypass), then complete the
        // previous instruction's write.
        let (ra, is_stack) = self.raddr(i, i.rsel);
        // Write address when RMOD selects an external source.
        let ra_plain = self.raddr(&Inst { rmod: false, ..*i }, i.rsel).0;
        let reading_r = i.aluf != 0 || i.bsel == 3 || matches!(f1, Some(F1_RF | F1_WFA | F1_WFB | F1_BBFA | F1_BBFB | F1_NEXTINST | F1_NEXTDATA));
        let h1 = match ra {
            Some(a) => {
                // The hardware bypass source is ALUOUT (ALU p1 e16b, p6
                // H1_ALU'), and WA/CTD are frozen across memory instructions
                // (ALU p15, CS p14): right after a memory reference the
                // bypass gives the base-register sum (manual 5.2.5 rule 5,
                // D0 Gotchas #11-13; SA4000Boot.Mc needs a NOP there).
                // The R bypass here delivers the value being written, and
                // D0BYPASS=alu selects ALUOUT. With ALUOUT, Klamath Pilot
                // stops with MP 232 (MC1 fault, display task 12) right after
                // MP 990. Display.Mc (v444416) and XWTask (XOCountDown) load
                // T or an R register, then issue memory references and a
                // Return, and only then read it. On a Dolphin another task
                // runs a non-memory instruction after that Return, which
                // completes the H3P write (D0 Gotcha #20). Our UTVFC and
                // Ethernet wakeups re-dispatch the task at once, so it would
                // read the address sum. ALUOUT has to wait until wakeup
                // timing is that exact. D0BYPLOG=1 logs every read whose
                // two values differ.
                if self.pw.r == Some(a) {
                    if self.alu_prev != self.pw.value && self.bypass_log {
                        eprintln!("BYP task {} addr {:04o} r {:03o} alu {:06o} written {:06o} | {} | prev t{} {:04o} {}", self.ctask, addr, a, self.alu_prev, self.pw.value, super::disasm::disasm(i), self.prev.0, self.prev.1, super::disasm::disasm(&self.prev.2));
                    }
                    if self.bypass_alu { self.alu_prev } else { self.pw.value }
                } else {
                    self.rm[a as usize]
                }
            }
            None => self.ext_source(i, regshift),
        };
        let tval = if self.pw.t == Some(self.ctask) { self.alu_prev } else { self.t[self.ctask as usize] };
        // Complete the pending write (H3P).
        if let Some(a) = self.pw.r {
            self.rm[a as usize] = self.pw.value;
        }
        if let Some(t) = self.pw.t {
            self.t[t as usize] = self.pw.value;
        }
        self.pw = PendingWrite::default();

        let mut stk_write = None;
        if is_stack {
            let delta = Self::stack_delta(i.rsel, stackshift);
            let new = Self::stkp_add(self.stkp, delta);
            // The overflow limit comes from a PROM on the ALU board. The
            // 1979 manual's PROM faulted at StkP 11b-17b (an 8-word stack);
            // the later PROM, which Pilot microcode needs for its 14-word
            // stack in RM 1-16b, faults only at 17b (Klamath Fault.mc:
            // "StkCrash' (stack overflow (StkP=17b) or underflow (StkP=0))").
            if (reading_r && self.stkp == 0) || self.stkp == STACK_LIMIT || new == STACK_LIMIT {
                self.raise(PAR_STACKOVF);
            }
            stk_write = Some(new);
        }

        let consts = ((i.f1 as u16) << 4) | i.f2 as u16;
        let mut h2 = match i.bsel {
            0 => consts,
            1 => consts << 8,
            _ => tval,
        };

        // ---- Cycler/masker → ALUA.
        let mut alua = h1;
        let mut dispatch: Option<u16> = None;
        if i.bsel == 3 {
            let (v, d) = Self::sfd(h1, consts as u8);
            alua = v;
            if d {
                dispatch = Some(v);
            }
        }
        let dbx4 = self.dbx & 0xf;
        let sbx4 = self.sbx & 0xf;
        let bbmask = Self::mask1(dbx4, self.mwx);
        let mut bb_disp = None;
        match f1 {
            Some(F1_RF) => {
                let sh = (dbx4 as u32 + self.mwx as u32 + 1) % 16;
                alua = h1.rotate_left(sh) & (((1u32 << (self.mwx + 1)) - 1) as u16);
            }
            Some(F1_WFA) => {
                let sh = (15u32 + 32 - (dbx4 as u32 + self.mwx as u32)) % 16;
                alua = h1.rotate_left(sh) & Self::mask1(dbx4, self.mwx);
            }
            Some(F1_WFB) => alua = h1 & !Self::mask1(dbx4, self.mwx),
            Some(F1_BBFA) => {
                let sh = (sbx4 as i32 - dbx4 as i32).rem_euclid(16) as u32;
                alua = h1.rotate_left(sh) & bbmask;
                let ma = self.saluf & 0x80 == 0;
                h2 = if ma { !bbmask } else { 0 };
                let w = self.mwx as u16 + 1;
                let mn = self.mnbr.wrapping_add(w);
                let sbs = self.sb as u16 + w;
                let dbs = (self.db as u16 + w) & 0x3f;
                let item = mn & 0x8000 == 0;
                let sbx_ = sbs >= 64;
                let dbx_ = dbs == 0;
                bb_disp = Some(if item {
                    3
                } else if sbx_ && dbx_ {
                    4
                } else if sbx_ {
                    5
                } else if dbx_ {
                    6
                } else {
                    7
                });
                self.mnbr = mn;
                self.sb = (sbs & 0x3f) as u8;
                self.db = dbs as u8;
            }
            Some(F1_BBFB) => alua = h1 & !bbmask,
            Some(F1_NEXTDATA) => {
                alua = if self.pcf & 1 != 0 { h1 & 0xff } else { h1 >> 8 };
            }
            Some(F1_NEXTINST) => {
                let int_pending = self.rs232_out & 0x08 != 0;
                let byte = if int_pending { 0 } else if self.pcf & 1 != 0 { h1 & 0xff } else { h1 >> 8 };
                alua = byte << 2;
            }
            _ => {}
        }

        // ---- ALU.
        let usecout = f2 == Some(F2_USECOUTASCIN);
        let (code, cy) = self.aluf_code(i.aluf);
        let cin = if usecout { self.res_carry } else { cy || (i.aluf == 15 && code & 1 != 0) };
        let (aluout, carry, ovf) = Self::alu(alua, h2, code, cin);

        // ---- Branch condition (uses Result from the previous instruction).
        let branchshift = f2 == Some(F2_BRANCHSHIFT);
        let cond = if i.jc < 4 {
            let c = ((i.jc & 3) << 1) | (i.ja & 1);
            Some(if !branchshift {
                match c {
                    0 => self.res_nz,
                    1 => self.res_carry,
                    2 => self.res_neg,
                    3 => h2 & 0x80 == 0,
                    4 => h1 & 0x8000 != 0,
                    5 => h1 & 1 != 0,
                    6 => !bus.io_attn(self.ctask),
                    _ => self.saluf & 0x40 != 0,
                }
            } else {
                match c {
                    0 => self.rs232_out & 0x08 != 0,
                    1 => self.res_noovf,
                    2 => self.pcf & 8 != 0,
                    3 => false,
                    4 => self.qwo,
                    5 => self.tod_line,
                    _ => false,
                }
            })
        } else {
            None
        };

        // ---- Functions (at t2).
        let mut apc_load: Option<(u16, u8)> = None;
        let mut use_ctask = false;
        let mut cs_func = None;
        let mut freeze = f2 == Some(F2_FREEZERESULT) || self.fault;
        let mut restore = false;
        let mut new_page = None;
        match f1 {
            Some(F1_RS232) => self.rs232_out = h2 & 0xff,
            Some(F1_LOADTIMER) => self.load_timer(alua, false),
            Some(F1_ADDTOTIMER) => self.load_timer(alua, true),
            Some(F1_LOADPAGE) => new_page = Some(i.f2),
            Some(F1_BBFB) | Some(F1_BBFBX) => {
                self.sbx = self.sb;
                self.dbx = self.db;
                let a = 16 - (self.sb & 0xf) as i32;
                let b = 16 - (self.db & 0xf) as i32;
                let c = (-(self.mnbr as i16 as i32)).clamp(0, 16);
                self.mwx = ((a.min(b).min(c) - 1) & 0xf) as u8;
            }
            Some(F1_NEXTDATA) => self.pcf = (self.pcf + 1) & 0xf,
            Some(F1_NEXTINST) => {
                self.bytecode = (alua >> 2) as u8;
                // Lisp and Mesa code live above the Alto MDS (PCBhi # 0).
                if next_inst_ready && !self.ring_frozen && (self.ring_freeze_va.is_some() || self.rm[0o31] != 0) {
                    if let Some(ring) = self.op_ring.as_mut() {
                        if ring.len() >= 40000 {
                            ring.pop_front();
                        }
                        let sp = self.stkp as usize;
                        ring.push_back([
                            self.bytecode as u16,
                            self.rm[0o30],
                            self.rm[0o31],
                            self.pcf as u16,
                            self.rm[0o40],
                            self.rm[0o41],
                            self.stkp as u16,
                            self.t[0],
                            self.rm[sp],
                            self.rm[sp.wrapping_sub(1) & 0xff],
                            self.rm[0],
                            addr,
                        ]);
                    }
                }
                if self.mesa_trace && next_inst_ready {
                    // Pilot register layout (GlobalDefs.mc): PCB 30, LOCAL 34, CODE 42.
                    let (pcb, code) = (self.rm[0o30] as i32, self.rm[0o42] as i32);
                    // The byte after the opcode (alpha), read from the code.
                    let ab = (self.pcf & 7) as u32 + 1;
                    let ava = ((self.rm[0o31] as u32 >> 8) << 16 | self.rm[0o30] as u32) + ab / 2;
                    let alpha = self.mem.translate(ava).and_then(|r| self.mem.read(r)).map_or(0xffff, |w| if ab & 1 == 0 { w >> 8 } else { w & 0xff });
                    eprintln!(
                        "MESA op {:03o} a {alpha:o} bpc {:o} pcf {:o} pcb {:o} code {:o}/{:o} L {:o} G {:o} stk {:o} T {:o} w4633 {:o} MDS {:o}/{:o} S {:?}",
                        self.bytecode,
                        (pcb - code) * 2 + (self.pcf & 7) as i32,
                        self.pcf,
                        pcb,
                        code,
                        self.rm[0o43],
                        self.rm[0o34],
                        self.rm[0o56],
                        self.stkp,
                        self.t[0],
                        self.mem.translate(0o4633).and_then(|r| self.mem.read(r)).unwrap_or(0xdead),
                        self.rm[0o36],
                        self.rm[0o37],
                        &self.rm[1..9]
                    );
                }
                self.pcf = (self.pcf + 1) & 0xf;
                if next_inst_ready {
                    apc_load = Some((alua | 0o2001, 0));
                }
            }
            _ => {}
        }
        match f2 {
            Some(F2_STKP) => {
                self.stkp = alua as u8;
                if self.stkp == STACK_LIMIT {
                    self.raise(PAR_STACKOVF);
                }
            }
            Some(F2_STACKSHIFT) => bus.io_strobe(self.ctask),
            Some(F2_CYCLECONTROL) => {
                // Manual 3.6.2: CycleControl is DBX[2:5],,MWX[0:3]; the
                // same clock loads the rest of the X level, SBX[0:5] and
                // DBX[0:1], from SB and DB (misc p6).
                self.sbx = self.sb;
                self.dbx = (self.db & 0x30) | ((alua >> 4) & 0xf) as u8;
                self.mwx = (alua & 0xf) as u8;
            }
            Some(F2_SB) => self.sb = (alua & 0x3f) as u8,
            Some(F2_DB) => self.db = (alua & 0x3f) as u8,
            Some(F2_SALUF) => self.saluf = h2 as u8,
            Some(F2_MNBR) => self.mnbr = alua,
            Some(F2_PCF) => self.pcf = (alua & 7) as u8,
            Some(F2_RESETMEMERRS) => self.reset_mem_errs(),
            Some(F2_PRINTER) => self.printer_out = alua,
            _ => {}
        }
        match gb {
            Some(GB_RESETERRORS) => {
                // Fault goes away; CTask (15) is unchanged until the next
                // Return, so the fault task carries on "running normally"
                // (4.6) and InCTask follows it again.
                self.parity = 0;
                self.fault = false;
                freeze = false;
            }
            Some(GB_INCMPANEL) => self.mp_inc(),
            Some(GB_CLRMPANEL) => self.mpanel = 0,
            Some(GB_GENSRCLOCK) => bus.sr_clock(h2 & 1 != 0),
            Some(GB_RESETWDT) => self.wdt = Some(1_000_000),
            Some(GB_BOOT) => {
                self.boot(BootReason::Function, bus);
                return 0;
            }
            Some(GB_SETFAULT) => {
                // CS p12: Breakpoint' drives FaultGo directly; the next
                // instruction is the one aborted.
                self.raise(0);
                self.fault_delay = Some(0);
            }
            Some(GB_APC) => apc_load = Some((alua & 0xfff, (alua >> 12) as u8)),
            Some(GB_RESTORE) => {
                apc_load = Some((alua & 0xfff, (alua >> 12) as u8));
                restore = true;
            }
            Some(GB_RESETFAULT) => self.fault = false,
            Some(GB_USECTASK) => use_ctask = true,
            Some(g @ (GB_WRITECS02 | GB_WRITECS1 | GB_READCS)) => cs_func = Some(g),
            Some(GB_D0OFF) => {
                self.power_off();
                return 0;
            }
            _ => {}
        }
        // APC and APCTask load from ALUA (CS p1, p14): APCTask = ALUA[0:3],
        // normally 0 (D0 Gotcha #22: a Return after a Dispatch goes to task 0).
        let dtask = (alua >> 12) as u8;
        if let Some(d) = dispatch {
            apc_load = Some((d, dtask));
        }
        if let Some(d) = bb_disp {
            apc_load = Some((d, dtask));
        }

        // ---- Control store read/write under CSOp (4.9).
        let mut hold = false;
        if let Some(g) = cs_func {
            if !self.csop {
                let a = (self.apc & 0xfff) as usize;
                let w = self.cs[a];
                match g {
                    GB_WRITECS02 => {
                        let nw = merge_cs02(w, self.csin, self.csin_ext);
                        self.write_cs(a, nw);
                    }
                    GB_WRITECS1 => {
                        let nw = merge_cs1(w, self.csin);
                        self.write_cs(a, nw);
                    }
                    _ => {
                        self.csdata = match h2 & 3 {
                            0 => (w >> 20) as u16,
                            1 => (w >> 4) as u16,
                            _ => ((w & 0xf) << 12) as u16,
                        };
                    }
                }
                hold = true;
                self.csop = true;
            } else {
                self.csop = false;
            }
        } else {
            self.csop = false;
        }

        // ---- t2: APC, CSIn.
        if apc_load.is_none() {
            self.csin = alua;
        }
        self.csin_ext = (h2 & 0xf) as u8;

        // ---- Next address.
        let page = if self.fault { 0 } else { self.page as u16 };
        let mut extra = 0;
        let next = if hold {
            addr
        } else if cs_func.is_some() {
            // A CS operation turns Return into a jump, but RTN (not
            // RealReturn) still drives NextInstRTN (CS p2; manual 4.9):
            // JA.7 writes the bytecode TPC as on a Return.
            if i.jc == 6 && i.ja & 1 != 0 {
                self.tpc[self.ctask as usize] = 0o2001 + 4 * self.bytecode as u16;
            }
            (page << 8) | i.ja as u16
        } else {
            match i.jc {
                0..=3 => {
                    let c = cond.unwrap_or(false);
                    if c {
                        extra = 1;
                    }
                    (page << 8) | (i.ja as u16 & 0xfe) | c as u16
                }
                4 => (page << 8) | i.ja as u16,
                5 => {
                    self.tpc[self.ctask as usize] = (addr & 0xff0) | ((addr + 1) & 0xf);
                    (page << 8) | i.ja as u16
                }
                6 => {
                    if i.ja & 1 != 0 {
                        self.tpc[self.ctask as usize] = 0o2001 + 4 * self.bytecode as u16;
                    }
                    // DisablePage = Fault | BPC-Refill (CS p2, a13f) also
                    // gates the page bits on a Return; CTask is forced to 15
                    // only during StartFault (CS p14, e19), so a Return made
                    // while Fault stands loads APCTask.
                    let a = if self.fault { self.apc & 0xff } else { self.apc & 0xfff };
                    // InCTsk is clocked only by a real Return (CS p2, p14).
                    self.inctask = self.apctask;
                    self.ctask = self.apctask;
                    bus.task_run(self.ctask);
                    self.page = (a >> 8) as u8;
                    a
                }
                _ => (page << 8) | ((i.ja as u16 & 0xf0) | (self.apc & 0xf)),
            }
        };
        if !hold {
            self.cia = if self.fault { self.cia } else { next };
        }

        // APC for the next instruction.
        let (apc, apct) = if let Some(x) = apc_load {
            x
        } else if use_ctask {
            (self.tpc[self.ctask as usize], self.ctask)
        } else {
            // The wakeup lines are sampled for APC late in the
            // instruction, after an IOStrobe in it has dropped its
            // controller's request (SA4000Boot RdStrobe relies on this).
            let htask = self.htask(bus);
            (self.tpc[htask as usize], htask)
        };
        self.apc = apc & 0xfff;
        self.apctask = apct & 0xf;

        if let Some(p) = new_page {
            self.page = p;
        }

        // SStkP and PCX at bytecode starts: locations 2001b + 4n, n = 0-377b
        // (Hardware Manual 3.6.4.1), i.e. only within 2000b-3777b.
        if addr & 0o6003 == 0o2001 {
            self.sstkp = stkp0;
            self.pcx = pcf0;
            if self.mesa_trace {
                eprintln!("SSTK op {:03o} stkp {}", (addr - 0o2001) / 4, self.stkp);
            }
        }
        // StkP_ (F2 = 1) takes precedence over the stack increment of the
        // same instruction (EDTASK: "STKP _ STACK" then STACK&+1_).
        if let Some(s) = stk_write {
            if f2 != Some(F2_STKP) {
                self.stkp = s;
            }
        }

        // ---- t3: Result, H3P.
        if restore {
            // ALU p10: Restore selects ALUOUT.00-03 into Result.
            self.res_neg = aluout & 0x8000 != 0;
            self.res_carry = aluout & 0x4000 != 0;
            self.res_nz = aluout & 0x2000 != 0;
            self.res_noovf = aluout & 0x1000 != 0;
        } else if !freeze {
            self.res_neg = aluout & 0x8000 != 0;
            self.res_carry = carry;
            self.res_nz = aluout != 0;
            self.res_noovf = !ovf;
        }
        if i.lr {
            let wa = if is_stack { stk_write } else { ra.or(ra_plain) };
            self.pw.r = wa;
        }
        if i.lt {
            self.pw.t = Some(task);
        }
        self.pw.value = aluout;
        self.alu_prev = aluout;
        let _ = (reading_r, use_ctask);
        self.next = next;
        extra
    }

    fn reset_mem_errs(&mut self) {
        self.mc1_err = [false; 2];
        self.mc2_err = [false; 2];
        self.h4pe = false;
        self.map_bnd = false;
    }

    // ------------------------------------------------------------------
    // Memory reference instructions (section 5).

    fn mem_inst(&mut self, addr: u16, i: &Inst, bus: &mut dyn IoBus) -> u32 {
        let df2 = i.rmod;
        let f2 = if df2 { None } else { Some(i.f2) };
        let typ = i.aluf;
        let stkp0 = self.stkp;
        // Base register (normal addressing; RMOD means DF2 here).
        let (ra, _) = self.raddr(i, i.rsel);
        let base = ra.unwrap_or(0);
        // Bypass (Hardware Manual 5.x): writes of R and T are piped across
        // memory references in H3P, so a memory reference reading the
        // pending register gets the held value even after other references.
        // (A non-memory instruction after a reference gets the ALU output,
        // i.e. the address sum: the "bypass kludge" in normal_inst.)
        let byp = if self.bypass_alu { self.alu_prev } else { self.pw.value };
        let h1 = if self.pw.r == Some(base) { byp } else { self.rm[base as usize] };
        let tval = if self.pw.t == Some(self.ctask) { byp } else { self.t[self.ctask as usize] };
        if self.bypass_log && self.alu_prev != self.pw.value && (self.pw.r == Some(base) || (self.pw.t == Some(self.ctask) && !df2)) {
            eprintln!("BYPM task {} addr {:04o} base {:03o} r {:?} t {:?} alu {:06o} written {:06o} | {} | prev t{} {:04o} {}", self.ctask, addr, base, self.pw.r, self.pw.t, self.alu_prev, self.pw.value, super::disasm::disasm(i), self.prev.0, self.prev.1, super::disasm::disasm(&self.prev.2));
        }
        let h2 = if df2 { i.f2 as u16 } else { tval };
        let (sum, carry, ovf) = Self::alu(h1, h2, 0o14, false);
        // The odd base register, read in cycle 1 without bypass.
        let hi = self.rm[(base | 1) as usize];
        let hib = if carry { hi & 0xff } else { hi >> 8 };
        let va = ((hib as u32) << 16) | sum as u32;

        let cond = if i.jc < 4 {
            let c = ((i.jc & 3) << 1) | (i.ja & 1);
            let bs = f2 == Some(F2_BRANCHSHIFT);
            Some(if !bs {
                match c {
                    0 => self.res_nz,
                    1 => self.res_carry,
                    2 => self.res_neg,
                    3 => h2 & 0x80 == 0,
                    4 => h1 & 0x8000 != 0,
                    5 => h1 & 1 != 0,
                    6 => !bus.io_attn(self.ctask),
                    _ => self.saluf & 0x40 != 0,
                }
            } else {
                match c {
                    0 => self.rs232_out & 0x08 != 0,
                    1 => self.res_noovf,
                    2 => self.pcf & 8 != 0,
                    4 => self.qwo,
                    5 => self.tod_line,
                    _ => false,
                }
            })
        } else {
            None
        };

        // R address for the transfer (5.2.2).
        let sd = i.srcdst();
        let mut r0 = sd | (self.ctask << 4);
        if sd == 0 && !matches!(typ, MT_IOFETCH4 | MT_IOFETCH16 | MT_IOSTORE4 | MT_IOSTORE16 | MT_REFRESH) {
            let n = self.stkp;
            let (ra, fin): (i8, i8) = match typ {
                MT_PFETCH1 => (1, 1),
                MT_PSTORE1 => (0, -1),
                MT_PFETCH2 => (1, 2),
                MT_PSTORE2 => (-1, -2),
                MT_INPUT => (1, 1),
                MT_OUTPUT => (0, -1),
                _ => (0, 0),
            };
            r0 = Self::stkp_add(n, ra);
            self.stkp = Self::stkp_add(n, fin);
            // StackOvf is a PROM function of the StkP register (ALU p11 a2,
            // CS p13 i3e), whatever changed it.
            if self.stkp == STACK_LIMIT {
                self.raise(PAR_STACKOVF);
            }
        }
        let iaddr = match typ {
            MT_INPUT | MT_OUTPUT | MT_READPIPE => (h2 as u8) | (self.ctask << 4),
            _ => sd | (self.ctask << 4),
        };

        let mut transport = 0u32;
        self.qwo = false;
        match typ {
            MT_PFETCH1 | MT_PFETCH2 | MT_PFETCH4 | MT_PSTORE1 | MT_PSTORE2 | MT_PSTORE4 | MT_IOFETCH4 | MT_IOFETCH16 | MT_IOSTORE4 | MT_IOSTORE16 => {
                let n = match typ {
                    MT_PFETCH1 | MT_PSTORE1 => 1,
                    MT_PFETCH2 | MT_PSTORE2 => 2,
                    MT_PFETCH4 | MT_PSTORE4 | MT_IOFETCH4 | MT_IOSTORE4 => 4,
                    _ => 16,
                };
                // Quadword overflow (5.2.3): a 2-word reference crossing a
                // quadword is not done and sets QWO.  The manual describes
                // it for stack references, but the InQuad logic does not
                // look at SRC/DEST: EDMEMABORT SubTest 1 checks that a
                // register PStore2 at 3 mod 4 leaves storage unchanged.
                if n == 2 && va & 3 == 3 {
                    self.qwo = true;
                } else {
                    transport = self.reference(typ, va, n, r0, iaddr, bus);
                }
            }
            MT_INPUT => {
                let slot = self.pipe_slot;
                self.pipe_slot ^= 1;
                self.pipe[slot] = PipeEntry { va, task: self.ctask, reftype: typ, map: self.mem.map[((va >> 8) & 0x3fff) as usize].0 };
                self.mc1_err = [false; 2];
                let v = bus.input(iaddr);
                self.mem_write_r(r0, v);
                transport = 0;
            }
            MT_OUTPUT => {
                let v = self.mem_read_r(r0);
                bus.output(iaddr, v);
                transport = 0;
            }
            // XMap's MC1 checks VA bounds like any reference (Klamath
            // MesaESC MapLP forces MOB to report an illegal page).
            MT_XMAP if va & 0x40_0000 != 0 => {
                transport = self.reference(typ, va, 4, r0, iaddr, bus);
            }
            MT_XMAP => {
                let idx = ((va >> 8) & 0x3fff) as usize;
                // Every reference but Refresh, Output and ReadPipe takes a
                // pipe slot (HM 5.5) and reloads the MC1 error flags.
                let slot = self.pipe_slot;
                self.pipe_slot ^= 1;
                self.pipe[slot] = PipeEntry { va, task: self.ctask, reftype: typ, map: self.mem.map[idx].0 };
                self.mc1_err = [false; 2];
                let old = self.mem.map[idx];
                let newv = self.mem_read_r(r0);
                // D0MAPWATCH=<vpage> (octal): log every XMap of that entry.
                static MAP_WATCH: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
                if *MAP_WATCH.get_or_init(|| std::env::var("D0MAPWATCH").ok().and_then(|v| usize::from_str_radix(&v, 8).ok())) == Some(idx) {
                    eprintln!("XMAP va {va:o} {:o} -> {newv:o} task {} cia {:o} r0 {r0:o}", old.0, self.ctask, self.cia);
                }
                self.mem.map[idx] = MapEntry(newv);
                let w1 = 0xff00 | (!old.0 & 0xff);
                // n+2 (HM Fig 5.2.1): Blk.1' at bit 8, then the main column
                // address' (word-in-page VA bits 7..2) right-justified.
                let w2 = 0xff00 | (!((old.0 & 0x80) | ((va >> 2) & 0x3f) as u16) & 0xff);
                let w3 = 0xff00 | (!(old.0 >> 8) & 0xff);
                self.mem_write_r(r0.wrapping_add(1), w1);
                self.mem_write_r(r0.wrapping_add(2), w2);
                self.mem_write_r(r0.wrapping_add(3), w3);
                transport = 4;
            }
            MT_READPIPE => {
                let slot = if f2 == Some(F2_RESETMEMERRS) { 1 } else { 0 };
                let e = self.pipe[slot];
                let hb: u16 = ((!self.mc2_err[0] as u16) << 15)
                    | ((!self.mc2_err[1] as u16) << 14)
                    | ((!self.mc1_err[0] as u16) << 13)
                    | ((!self.mc1_err[1] as u16) << 12)
                    | ((self.h4pe as u16) << 11)
                    | ((self.map_bnd as u16) << 10);
                // R.06/R.07 are grounded (D0mem p.15, S241 a7i): Fault.mc's
                // MC1Notify needs them 0 to tell write protect from vacant.
                // Figure 5.5, as Fault.Mc decodes it: n = map row' (VPage
                // low 7 bits), n+1 = map column' (VPage high 7 bits), n+2 =
                // task',,reftype', n+3 = Blk.1',,main row', n+4 = main
                // column', n+5 = LogSE',WP',Dirty',Ref',card',Blk.0'.  The
                // real address is a card number and a 15-bit quadword
                // number (Blk.0, Blk.1, row, column) within its 128K card.
                let vpage = (e.va >> 8) & 0x3fff;
                let real = ((e.map as u32 & 0x0fff) << 8) | (e.va & 0xff);
                let quad = (real >> 2) & 0x7fff;
                let card = (real >> 17) & 7;
                let row = !(vpage & 0x7f) as u16 & 0x7f;
                let col = !(vpage >> 7) as u16 & 0x7f;
                let tr = !(((e.task as u16) << 4) | e.reftype as u16) & 0xff;
                let mrow = !((quad >> 6) & 0xff) as u16 & 0xff;
                let mcol = !(quad & 0x3f) as u16 & 0xff;
                let flags = ((e.map >> 12) & 0xf) << 4 | (card as u16) << 1 | ((quad >> 14) & 1) as u16;
                let words = [hb | row, hb | col, hb | tr, hb | mrow, hb | mcol, hb | (!flags & 0xff)];
                for (k, w) in words.iter().enumerate() {
                    self.mem_write_r(rm_blk(r0, k as u8), *w);
                }
                transport = 6;
            }
            _ => {}
        }
        if f2 == Some(F2_RESETMEMERRS) {
            self.reset_mem_errs();
        }

        // Functions available in memory instructions (F2 only, DF2=0).
        let freeze = f2 == Some(F2_FREEZERESULT) || self.fault;
        match f2 {
            Some(F2_STKP) => {
                self.stkp = h1 as u8;
                if self.stkp == STACK_LIMIT {
                    self.raise(PAR_STACKOVF);
                }
            }
            Some(F2_STACKSHIFT) => bus.io_strobe(self.ctask),
            Some(F2_SALUF) => self.saluf = h2 as u8,
            // With DF2=0 every F2 function is valid (CS p10); ALUA is H1.
            Some(F2_CYCLECONTROL) => {
                self.sbx = self.sb;
                self.dbx = (self.db & 0x30) | ((h1 >> 4) & 0xf) as u8;
                self.mwx = (h1 & 0xf) as u8;
            }
            Some(F2_SB) => self.sb = (h1 & 0x3f) as u8,
            Some(F2_DB) => self.db = (h1 & 0x3f) as u8,
            Some(F2_MNBR) => self.mnbr = h1,
            Some(F2_PCF) => self.pcf = (h1 & 7) as u8,
            Some(F2_PRINTER) => self.printer_out = h1,
            _ => {}
        }

        // Next address (as in normal instructions).
        let page = if self.fault { 0 } else { self.page as u16 };
        let mut extra = transport;
        let next = match i.jc {
            0..=3 => {
                let c = cond.unwrap_or(false);
                if c {
                    extra += 1;
                }
                (page << 8) | (i.ja as u16 & 0xfe) | c as u16
            }
            4 => (page << 8) | i.ja as u16,
            5 => {
                self.tpc[self.ctask as usize] = (addr & 0xff0) | ((addr + 1) & 0xf);
                (page << 8) | i.ja as u16
            }
            6 => {
                if i.ja & 1 != 0 {
                    self.tpc[self.ctask as usize] = 0o2001 + 4 * self.bytecode as u16;
                }
                // As in normal instructions: page 0 while Fault stands, and
                // CTask from APCTask (CS p2 a13f, p14 e19).
                let a = if self.fault { self.apc & 0xff } else { self.apc & 0xfff };
                self.inctask = self.apctask;
                self.ctask = self.apctask;
                bus.task_run(self.ctask);
                self.page = (a >> 8) as u8;
                a
            }
            _ => (page << 8) | ((i.ja as u16 & 0xf0) | (self.apc & 0xf)),
        };
        if !self.fault {
            self.cia = next;
        }
        let htask = self.htask(bus);
        self.apc = self.tpc[htask as usize] & 0xfff;
        self.apctask = htask;
        self.csin = h1;
        self.csin_ext = (h2 & 0xf) as u8;
        self.csop = false;
        if addr & 0o6003 == 0o2001 {
            self.sstkp = stkp0;
            self.pcx = self.pcf;
        }
        if !freeze {
            self.res_neg = sum & 0x8000 != 0;
            self.res_carry = carry;
            self.res_nz = sum != 0;
            self.res_noovf = !ovf;
        }
        // The ALU output now carries the address sum; the pending write
        // stays in H3P until the next non-memory instruction.
        self.alu_prev = sum;
        self.next = next;
        extra
    }

    /// R as the memory controller sees it. A store or Output of the
    /// register with the pending H3P write completes that write first, so
    /// the next instruction reads RM and no longer bypasses (the ENX and
    /// RDC microcode's `Output[foo]; foo_foo` interlocks and stores of a
    /// just-loaded register depend on this; D0 Gotchas #13 and #18).
    fn mem_read_r(&mut self, a: u8) -> u16 {
        if self.pw.r == Some(a) {
            self.rm[a as usize] = self.pw.value;
            self.pw.r = None;
        }
        self.rm[a as usize]
    }

    fn mem_write_r(&mut self, a: u8, v: u16) {
        if self.pw.r == Some(a) {
            self.pw.r = None;
        }
        self.rm[a as usize] = v;
    }

    /// A fetch that will deliver no data, or a store whose data will never
    /// be taken (it faulted, or MC1 is holding off references after a
    /// fault): an instruction reading one of its RM registers is held
    /// until the fault aborts it, the "wait for fault" the Lisp and Mesa
    /// microcode rely on (Lisp PutBase: "PStore1[..., L1]; L1 _ L1").
    fn note_unfilled(&mut self, typ: u8, r0: u8, n: usize) {
        if matches!(typ, MT_PFETCH1 | MT_PFETCH2 | MT_PFETCH4 | MT_PSTORE1 | MT_PSTORE2 | MT_PSTORE4) {
            for k in 0..n as u8 {
                self.unfilled.push(rm_blk(r0, k));
            }
        }
    }

    /// A storage reference through the map.  Returns transport cycles.
    fn reference(&mut self, typ: u8, va: u32, n: usize, r0: u8, iaddr: u8, bus: &mut dyn IoBus) -> u32 {
        let store = matches!(typ, MT_PSTORE1 | MT_PSTORE2 | MT_PSTORE4 | MT_IOSTORE4 | MT_IOSTORE16);
        // After an MC1 error, MC1 starts no further reference until the
        // processor has begun the fault handling microcode (5.5).
        if self.mc1_hold {
            self.note_unfilled(typ, r0, n);
            return 2;
        }
        let slot = self.pipe_slot;
        self.pipe_slot ^= 1;
        let idx = ((va >> 8) & 0x3fff) as usize;
        let mut me = self.mem.map[idx];
        self.pipe[slot] = PipeEntry { va, task: self.ctask, reftype: typ, map: me.0 };
        // MC1: bounds, vacancy and write protection.
        let bounds = va & 0x40_0000 != 0;
        let fault = bounds || me.vacant() || (store && me.wp());
        // MC1ErA/B share a clock: each reference reloads both (Fault.mc,
        // before MC12Err).
        self.mc1_err = [false; 2];
        if fault {
            // D0FAULTLOG: log I/O-task faults; with Mesa tracing on, the
            // emulator's (task 0) faults too.
            if (self.ctask != 0 || self.mesa_trace) && std::env::var_os("D0FAULTLOG").is_some() {
                eprintln!("D0 io fault task {} va {:o} type {} cia {:o} tpc {:o}", self.ctask, va, typ, self.cia, self.tpc[self.ctask as usize]);
            }
            self.mc1_err[slot] = true;
            self.mc1_hold = true;
            self.map_bnd = bounds;
            self.last_fault = (va, self.ctask, typ);
            if self.ring_freeze_va == Some(va) {
                self.ring_frozen = true;
            }
            self.raise(PAR_MEMERR);
            // A faulted reference moves no data, so it suspends nothing
            // (HM Fig 5.8) except PStore4's four-cycle transfer.
            // An MC1 fault aborts the first instruction that starts about
            // six cycles after the reference (Klamath Fault.Mc: "allow ~6
            // cycles after the PFetch/PStore; the mi after that is
            // aborted"): with two-cycle instructions the fourth after a
            // PFetch1/2/4 or PStore1/2 and the third after a PStore4 (D0
            // Gotchas, "MC1 faults").  Counting cycles matters when the
            // referencing instruction is held: after "PFetch1[LP,Stack];
            // LU _ NextInst[IBuf]; NIRet" the fault must abort the next
            // bytecode's first instruction, before PCX advances, or the
            // fault handler restarts Mesa at the following bytecode and the
            // fetch is lost.
            if self.fault_delay == Some(1) {
                self.fault_delay = None;
                self.fault_at = Some(self.cycles + if typ == MT_PSTORE4 { 9 } else { 7 });
            }
            self.note_unfilled(typ, r0, n);
            return if typ == MT_PSTORE4 { 4 } else { 0 };
        }
        me.0 |= if store { 0x3000 } else { 0x1000 };
        self.mem.map[idx] = me;
        let real = ((me.page() as u32) << 8) | (va & 0xff);
        // The manual asks for hex alignment of 16-word references, but the
        // hardware only needs quad alignment (Display.Mc relies on this).
        let start = match n {
            1 | 2 => real,
            _ => real & !3,
        };
        // The virtual address of the first word moved.
        let first = va - (real - start);
        let mut words = [0u16; 16];
        let mut bad = false;
        if store {
            match typ {
                MT_IOSTORE4 | MT_IOSTORE16 => bus.io_store(iaddr, &mut words[..n]),
                _ => {
                    for k in 0..n {
                        words[k] = self.mem_read_r(rm_blk(r0, k as u8));
                    }
                }
            }
            for k in 0..n {
                if self.mem.read(start + k as u32) != Some(words[k]) {
                    self.mem.keys.changed(first + k as u32);
                }
                if !self.mem.write(start + k as u32, words[k]) {
                    bad = true;
                }
            }
        } else {
            for k in 0..n {
                match self.mem.read(start + k as u32) {
                    Some(v) => {
                        self.mem.keys.read(first + k as u32);
                        words[k] = v;
                    }
                    None => {
                        words[k] = 0xffff;
                        bad = true;
                    }
                }
            }
            if n == 16 && typ == MT_IOFETCH16 && std::env::var("RDCIOCBLOG").ok().and_then(|v| v.parse::<u8>().ok()).is_some_and(|t| t == iaddr >> 4 || (t == 99 && words[5] == 0o12 && words[10] == 0o12)) {
                // Debug: an RDC IOCB (client header twice, then the packed
                // label); show the client's label record it was packed from.
                let iocb = start.wrapping_sub(16);
                let rd = |a: u32| self.mem.read(a).unwrap_or(0xdead);
                let lp = (rd(iocb + 2) as u32) | ((rd(iocb + 3) as u32) << 16);
                let rec: Vec<String> = (0..10).map(|k| self.mem.translate(lp + k).and_then(|r| self.mem.read(r)).map_or("-".into(), |v| format!("{v:o}"))).collect();
                eprintln!("rdc iocb t{} {:o} cmd {:o} packed {:?} labelrec@{:o} {:?}", iaddr >> 4, iocb, rd(iocb + 14), words[4..12].iter().map(|v| format!("{v:o}")).collect::<Vec<_>>(), lp, rec);
            }
            match typ {
                MT_IOFETCH4 | MT_IOFETCH16 => bus.io_fetch(iaddr, &words[..n]),
                _ => {
                    for k in 0..n {
                        self.mem_write_r(rm_blk(r0, k as u8), words[k]);
                    }
                }
            }
        }
        // Non-existent storage reads as an uncorrectable error.  After an
        // MC2 error the controller sets Fault and becomes idle (5.6), so a
        // reference already following it reports no second error before
        // the fault task resets the error flags.
        // PStore1/2 are read-modify-writes of the ECC quadword, so they are
        // checked too; IOFetch double errors fault the processor as well
        // (D0 Gotchas "MC2 Faults"; HM 5.5, 5.6).
        let checked = !store || matches!(typ, MT_PSTORE1 | MT_PSTORE2);
        if bad && checked && !(self.mc2_err[0] || self.mc2_err[1]) {
            self.mc2_err[slot] = true;
            self.syndrome[slot] = 0x03;
            self.raise(PAR_MEMERR);
            self.fault_delay = Some(3);
        }
        n as u32
    }

    // ------------------------------------------------------------------
    // Timers (3.10), watchdog, and other per-cycle machinery.

    fn load_timer(&mut self, alua: u16, add: bool) {
        let slot = (alua & 0xf) as usize;
        let state = (alua >> 12) as u8;
        let data = (alua >> 4) as u8;
        let t = &mut self.timers[slot];
        t.state = state;
        t.data = if add { t.data.wrapping_add(data) } else { data };
    }

    fn timer_round(&mut self) {
        let k = self.timer_slot;
        self.timer_slot = (k + 1) & 15;
        let TimerSlot { state, data } = self.timers[k];
        // The ring is sequenced by a 256x9 PROM (misc p12/p13); its contents
        // are the t12sb1 table in cyan/d0/D0cardtester misc6.tst, which agrees
        // with HWM Table 3.10.  The Sel mux feeds the PROM's TestBit from Carry
        // (states 0-3), the receive data line (4-7), the transmit clock (8-11)
        // or the receive clock (12-15).  No synchronous modem is attached, so
        // both clocks read 0.  Send puts NextBitToGo on the line; Sample
        // latches the received data into R bit 8 (HM 3.9.3, 3.10).
        let rd = self.rs232.rx(self.now_ns);
        let testbit = match state >> 2 {
            0 => self.timer_carry,
            1 => rd,
            _ => false,
        };
        let idx = (((!state & 0xf) as usize) << 4)
            | ((testbit as usize) << 3)
            | (((data & 0x80 == 0) as usize) << 2)
            | ((self.timer_wake as usize) << 1)
            | ((data != 0) as usize);
        let out = TIMER_PROM[idx];
        let nd = if out & 0o400 == 0 { data.wrapping_sub(1) } else { data };
        let ns = ((out >> 4) & 0xf) as u8;
        if out & 0o10 != 0 {
            self.rs232_in = (self.rs232_in & !0x80) | u16::from(rd) << 7;
        }
        if out & 0o4 != 0 {
            self.rs232.set_tx(self.rs232_out & 1 != 0, self.now_ns);
        }
        self.timer_carry = out & 1 != 0;
        if out & 2 != 0 {
            self.timer_wake = true;
            // R[0:3] = state, R[4:11] = ~data, R[12:15] = ~slot: the r bus
            // reaches R through inverting drivers (misc p7, p14); Timer.Mc
            // dispatches slot 17b to TimerTable+0.
            self.timer_reg = ((state as u16) << 12) | ((!data as u16 & 0xff) << 4) | (!k as u16 & 0xf);
        }
        self.timers[k] = TimerSlot { state: ns, data: nd };
    }

    #[inline]
    fn tick_misc(&mut self, cycles: u64, bus: &mut dyn IoBus) {
        self.timer_cycles += cycles;
        while self.timer_cycles >= 4 {
            self.timer_cycles -= 4;
            self.timer_round();
        }
        if let Some(w) = self.wdt {
            if w <= cycles {
                self.boot(BootReason::Watchdog, bus);
            } else {
                self.wdt = Some(w - cycles);
            }
        }
    }

    /// Debug summary of the processor state.
    pub fn state_line(&self) -> String {
        format!(
            "next={:04o} cia={:04o} ctask={} apc={:o}/{} page={:o} stkp={:o} mp={:04} fault={} parity={:o}",
            self.next, self.cia, self.ctask, self.apc, self.apctask, self.page, self.stkp, self.mpanel, self.fault, self.parity
        )
    }

    pub fn next_addr(&self) -> u16 {
        self.next
    }
}

/// The RM address of word `k` of a multiword reference whose first word
/// goes to `r0`: the memory controller counts only the low four bits, so
/// the address wraps within its 16-register block (Trinity MesaP.Mc
/// RSLoadAndGo: "PFetch4 wraps the RM address from 17b back to 0").
fn rm_blk(r0: u8, k: u8) -> u8 {
    (r0 & 0xf0) | (r0.wrapping_add(k) & 0x0f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fast asynchronous transmitter (HM 3.10, state 12): when its
    /// count runs out the timer's Send puts NextBitToGo on the line.
    #[test]
    fn a_timer_send_puts_next_bit_to_go_on_the_rs232_line() {
        let mut c = Cpu::new(Storage::new(&[]), vec![]);
        c.rs232_out = 0; // NextBitToGo = 0: space (a start bit)
        c.load_timer(0xc000 | 3 << 4, false);
        assert!(c.rs232.tx_marking_for_test());
        for _ in 0..16 * 8 {
            c.timer_round();
        }
        assert!(!c.rs232.tx_marking_for_test(), "the start bit went out");
    }

    /// A fast asynchronous receiver samples in state 13: the line's level
    /// is latched into R bit 8 (1 = mark).
    #[test]
    fn a_timer_sample_latches_the_received_data_into_r_bit_8() {
        let mut c = Cpu::new(Storage::new(&[]), vec![]);
        c.rs232.queue_rx_for_test(b"A");
        c.load_timer(0xd000 | 1 << 4, false);
        assert_ne!(c.rs232_in & 0x80, 0, "idle: mark");
        for _ in 0..16 * 4 {
            c.timer_round();
        }
        assert_eq!(c.rs232_in & 0x80, 0, "the start bit was sampled");
    }

    #[test]
    fn alu_functions_match_table_3_5() {
        let a = 0o123456u16;
        let b = 0o076543u16;
        let c = Cpu::new(Storage::new(&[]), vec![]);
        let run = |aluf: u8| {
            let (code, cy) = c.aluf_code(aluf);
            Cpu::alu(a, b, code, cy).0
        };
        assert_eq!(run(0), b);
        assert_eq!(run(1), a);
        assert_eq!(run(2), a & b);
        assert_eq!(run(3), a | b);
        assert_eq!(run(4), a ^ b);
        assert_eq!(run(5), a & !b);
        assert_eq!(run(6), a | !b);
        assert_eq!(run(7), !(a ^ b));
        assert_eq!(run(8), a.wrapping_add(1));
        assert_eq!(run(9), a.wrapping_add(b));
        assert_eq!(run(10), a.wrapping_add(b).wrapping_add(1));
        assert_eq!(run(11), a.wrapping_sub(1));
        assert_eq!(run(12), a.wrapping_sub(b));
        assert_eq!(run(13), a.wrapping_sub(b).wrapping_sub(1));
    }

    #[test]
    fn carry_and_overflow() {
        // A+B carry out, A-B no borrow => carry.
        assert!(Cpu::alu(0xffff, 1, 0o14, false).1);
        assert!(!Cpu::alu(1, 1, 0o14, false).1);
        assert!(Cpu::alu(5, 3, 0o23, true).1);
        assert!(!Cpu::alu(3, 5, 0o23, true).1);
        assert!(Cpu::alu(0x7fff, 1, 0o14, false).2);
        assert!(!Cpu::alu(0x7fff, 0xffff, 0o14, false).2);
    }

    #[test]
    fn short_fields() {
        assert_eq!(Cpu::sfd(0o123456, 0o133 + 8).0, 0o056); // LDF[x,10,10] = RHMASK
        assert_eq!(Cpu::sfd(0xffff, 0o0).0, 1);
        assert_eq!(Cpu::sfd(0x8000, 0o0).0, 1);
        assert_eq!(Cpu::sfd(0x1234, 0o301 + 3).0, 0x1234 << 4);
        assert_eq!(Cpu::sfd(0x1234, 0o320 + 3).0, 0x2341);
        assert_eq!(Cpu::sfd(0x1234, 0o55 + 12).0, 4);
        // RSH[x,1] = LDF[x,0,17b]
        assert_eq!(Cpu::sfd(0x8002, 0o205).0, 0x4001);
        assert!(Cpu::sfd(0x1234, 0o264).1);
    }

    #[test]
    fn control_store_writes_keep_the_other_sections() {
        // Either order of WriteCS1 and WriteCS0&2 gives the whole word
        // (Smalltalk-80's loader writes some locations section 1 first).
        let w = cs_word(0o30047, 0o31445, 0o3 << 12);
        assert_eq!(merge_cs02(merge_cs1(0, 0o31445), 0o30047, 3), w);
        assert_eq!(merge_cs1(merge_cs02(0, 0o30047, 3), 0o31445), w);
        assert_eq!(merge_cs02(w, 0o30047, 3), w);
        assert_eq!(merge_cs1(w, 0o31445), w);
    }

    #[test]
    fn decode_matches_listing() {
        // Boot.dls: "DISKBOOT 30050 33171 14": ResetMemErrs, GoTo 74.
        let i = Inst::decode(cs_word(0o30050, 0o33171, 0o140000));
        assert!(!i.mem);
        assert_eq!(i.f2, 0o15);
        assert_eq!(i.jc, 4);
        assert_eq!(i.ja, 0o74);
        assert_eq!(i.bsel, 2);
        assert!(i.parity_ok);
    }
}
