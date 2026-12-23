//! The Alto microprocessor: 16 tasks sharing one microengine, the
//! R/S register files, T, L, M, MAR, IR, the ALU and shifter, branching by
//! ORing conditions into NEXT, the microinstruction ROM/RAM banks and the
//! main memory interface (Alto Hardware Manual, sections 2, 3.4 and 8).
//!
//! Instruction prefetch is modelled the way section 2.4 describes it: while
//! one microinstruction executes, the next one is fetched for the current
//! task from that task's MPC; at the end of the cycle the task's MPC is
//! loaded with the fetched instruction's NEXT ORed with the branch
//! conditions of the instruction that just executed.  So a condition
//! tested in one instruction steers the instruction after next, and the
//! instruction after a TASK still executes in the old task.

use super::display::T_MRT;
use super::io::{Devices, T_ORBIT};
use super::rom::Micro;
use super::trident::{T_TRIDENT_RD, T_TRIDENT_WR};
use super::SystemType;
// Preserve the original Cpu::new API for callers using RamConfig::Ram1K or Ram3K.
pub use super::SystemType as RamConfig;

/// Microcycle (ns).
pub const CYCLE_NS: u64 = 170;

/// Bits of a stored microinstruction kept complemented in the PROMs and
/// in the control RAM (`F1[0]`, `F2[0]`, LoadL; section 8.3).
pub const STORED_INVERT: u32 = 1 << 19 | 1 << 15 | 1 << 10;

/// Microinstruction memory banks a task can run in.
pub const ROM0: u8 = 0;
pub const RAM0: u8 = 1;
pub const RAM1: u8 = 2;
pub const RAM2: u8 = 3;
pub const ROM1: u8 = 4;

pub const EMULATOR: u8 = 0;

#[derive(Default, Clone, Copy)]
struct MemRef {
    /// Physical word address (bank included).
    addr: u32,
    /// Microcycles since the MAR_ (the MAR_ cycle is 1).
    cycle: u32,
    /// True once the first word of a pair has been transferred.
    first_word: bool,
    /// Words sampled on cycles 3 and 4 (Alto II) or 4 and 5 (Alto I).
    data: [u16; 2],
    active: bool,
    refresh: bool,
}

pub struct Cpu {
    pub rom: Vec<Micro>,
    pub rom_raw: Vec<u32>,
    pub konst: Vec<u16>,
    /// Control RAM, stored form (STORED_INVERT bits complemented).
    pub ram: Vec<u32>,
    pub(super) system: SystemType,

    pub r: [u16; 32],
    pub s: [[u16; 32]; 8],
    pub t: u16,
    pub l: u16,
    pub m: u16,
    pub ir: u16,
    pub aluc0: bool,
    pub carry: bool,
    pub skip: bool,
    pub mar: u16,

    /// MPC RAM: (bank, address) per task.
    pub mpc: [(u8, u16); 16],
    pub ctask: u8,
    /// The instruction executing this cycle, its task and its address.
    mir: Micro,
    pub mir_task: u8,
    pub mir_addr: (u8, u16),

    /// Reset mode register: bit i set = task i starts in ROM0.
    rmr: u16,
    /// S register bank per task (3K RAM).
    srb: [u8; 16],
    /// Control RAM address register (loaded from the ALU when T is).
    cram_addr: u16,
    /// RDRAM issued in the previous cycle: AND its data onto the bus now.
    rdram_pending: Option<u16>,
    /// WRTRAM issued in the previous cycle: (address, high half).
    wrtram_pending: Option<(u16, u16)>,

    mem_ref: MemRef,
    pub mem: Vec<u16>,
    /// Bank registers (177740B + task).
    pub bank: [u16; 16],

    pub cycle: u64,
    /// Ring of recently executed (task, bank, address), for debugging.
    pub trace: Vec<(u8, u8, u16)>,
    /// Debug: memory addresses whose writes are logged into `watch_log`.
    pub watch: Vec<u32>,
    pub watch_log: Vec<String>,
    /// Log every write by a disk task between these cycles (debug).
    pub wwin: (u64, u64),
    trace_pos: usize,
    pub dev: Devices,
}

fn bit(x: u16, n: u32) -> u16 {
    (x >> (15 - n)) & 1
}

impl Cpu {
    pub fn new(rom_raw: Vec<u32>, konst: Vec<u16>, system: SystemType, mem_words: usize, dev: Devices) -> Cpu {
        let rom = rom_raw.iter().map(|&w| Micro::decode(w)).collect();
        let banks = if system == SystemType::Ram3K { 3 } else { 1 };
        let mem_words = if system == SystemType::AltoI { 65536 } else { mem_words.clamp(65536, 4 * 65536) };
        let mut c = Cpu {
            rom,
            rom_raw,
            konst,
            ram: vec![STORED_INVERT; 1024 * banks],
            system,
            r: [0; 32],
            s: [[0; 32]; 8],
            t: 0,
            l: 0,
            m: 0,
            ir: 0,
            aluc0: false,
            carry: false,
            skip: false,
            mar: 0,
            mpc: [(ROM0, 0); 16],
            ctask: 0,
            mir: Micro { bs: 2, ..Micro::default() },
            mir_task: 0,
            mir_addr: (ROM0, 0),
            rmr: 0xffff,
            srb: [0; 16],
            cram_addr: 0,
            rdram_pending: None,
            wrtram_pending: None,
            mem_ref: MemRef::default(),
            mem: vec![0; mem_words],
            bank: [0; 16],
            cycle: 0,
            trace: vec![(0, 0, 0); 64],
            watch: Vec::new(),
            watch_log: Vec::new(),
            wwin: (0, 0),
            trace_pos: 0,
            dev,
        };
        c.reset();
        c
    }

    /// The hardware reset (boot button or SIO with the reset bit): every
    /// task's MPC is set to its task number, in ROM0 or RAM0 as the reset
    /// mode register says; the reset mode register then returns to ones.
    pub fn reset(&mut self) {
        for t in 0..16 {
            let b = if self.rmr >> t & 1 != 0 { ROM0 } else { RAM0 };
            self.mpc[t] = (b, t as u16);
        }
        self.rmr = 0xffff;
        self.srb = [0; 16];
        self.bank = [0; 16];
        self.ctask = 0;
        self.mir = Micro { bs: 2, ..Micro::default() };
        self.mir_task = 0;
        self.rdram_pending = None;
        self.wrtram_pending = None;
        self.mem_ref = MemRef::default();
        self.dev.reset();
    }

    fn fetch(&self, (bank, a): (u8, u16)) -> Micro {
        let a = a as usize & 0o1777;
        match bank {
            ROM0 => self.rom[a],
            ROM1 => self.rom[1024 + a],
            b => {
                let i = (b as usize - 1) * 1024 + a;
                Micro::decode(self.ram.get(i).copied().unwrap_or(STORED_INVERT) ^ STORED_INVERT)
            }
        }
    }

    pub fn ram_related(task: u8) -> bool {
        // Alto Hardware Manual section 8.1: tasks 0..=3 and 17B (15) are RAM-related.
        matches!(task, 0..=3 | 15)
    }

    /// Physical address of a reference by `task` to `a`.
    fn phys(&self, task: u8, a: u16, extended: bool) -> u32 {
        if a >= 0o177000 || self.system == SystemType::AltoI {
            return a as u32;
        }
        let br = self.bank[task as usize];
        let b = if extended { br & 3 } else { (br >> 2) & 3 };
        (b as u32) << 16 | a as u32
    }

    fn read_word(&mut self, p: u32) -> u16 {
        let a = p as u16;
        if p < 0x10000 && a >= 0o177000 {
            if self.system != SystemType::AltoI && (0o177740..0o177760).contains(&a) {
                return self.bank[(a - 0o177740) as usize] | 0o177760;
            }
            return self.dev.io_read(a, self.cycle);
        }
        // An unpopulated XM bank must not alias bank zero.
        self.mem.get(p as usize).copied().unwrap_or(0xffff)
    }

    fn write_word(&mut self, p: u32, v: u16) {
        if p as usize >= self.mem.len() {
            return;
        }
        let a = p as u16;
        if p < 0x10000 && a >= 0o177000 {
            if self.system != SystemType::AltoI && (0o177740..0o177760).contains(&a) {
                self.bank[(a - 0o177740) as usize] = v & 0o17;
            }
            self.dev.io_write(a, v, self.cycle);
            return;
        }
        if self.cycle >= self.wwin.0 && self.cycle < self.wwin.1 && self.watch_log.len() < 4000 {
            self.watch_log.push(format!("W cyc {} t{} u{:o} [{:o}] {:o}", self.cycle, self.mir_task, self.mir_addr.1, p, v));
        }
        if !self.watch.is_empty() && self.watch.contains(&p) && self.mem[p as usize] != v && self.watch_log.len() < 400 {
            let k = self.mem[0o521] as usize;
            let dcb: Vec<String> = (0..10).map(|i| format!("{:o}", self.mem[(k + i) & 0xffff])).collect();
            self.watch_log.push(format!("cyc {} task {} upc {:o} pc {:o} [{:o}] {:o} -> {:o} kblk {:o}: {}", self.cycle, self.mir_task, self.mir_addr.1, self.r[6], p, self.mem[p as usize], v, k, dcb.join(" ")));
        }
        self.mem[p as usize] = v;
    }

    /// Would this instruction have to wait for the memory?
    /// Alto II memory timing (Alto Hardware Manual, section 2):
    /// cycle 1 = MAR_, cycles 3..=4 = MD_, cycles 5.. = _MD,
    /// cycle 6 = memory operation complete (new MAR_ permitted).
    /// Alto I transfers MD in cycles 5 and 6 and releases MAR on cycle 7.
    fn mem_stall(&self, mi: &Micro) -> bool {
        let m = &self.mem_ref;
        if !m.active {
            return false;
        }
        let consts = mi.f1 == 7 || mi.f2 == 7;
        let md_read = mi.bs == 5 && !consts;
        if mi.f1 == 1 {
            return true;
        }
        if md_read && m.cycle < 5 {
            return true;
        }
        let store_cycle = if self.system == SystemType::AltoI { 5 } else { 3 };
        mi.f2 == 6 && m.cycle < store_cycle
    }

    /// One microcycle.
    pub fn step(&mut self) {
        self.cycle += 1;
        let alto_i = self.system == SystemType::AltoI;
        if self.mem_ref.active {
            self.mem_ref.cycle += 1;
            // The original memory samples both halves one cycle later.
            match self.mem_ref.cycle - u32::from(alto_i) {
                3 if !self.mem_ref.refresh => {
                    let p = self.mem_ref.addr;
                    self.mem_ref.data[0] = self.read_word(p);
                }
                4 if !self.mem_ref.refresh => {
                    let addr = self.mem_ref.addr;
                    let p = if alto_i { addr | 1 } else { addr ^ 1 };
                    self.mem_ref.data[1] = self.read_word(p);
                }
                6 => {
                    self.mem_ref.active = false;
                }
                _ => {}
            }
        }
        self.dev.clock(self.cycle, &mut self.mem);
        let mi = self.mir;
        let task = self.mir_task;
        if self.mem_stall(&mi) {
            return;
        }
        if let Some(e) = self.dev.ether_for(task) {
            e.executing();
        }
        self.trace[self.trace_pos] = (task, self.mir_addr.0, self.mir_addr.1);
        self.trace_pos = (self.trace_pos + 1) & 63;

        // Fetch the on-deck instruction for the current task.
        let fetch_task = self.ctask;
        let fetch_addr = self.mpc[fetch_task as usize];
        let next = self.fetch(fetch_addr);

        let emu = task == EMULATOR;
        let ram_task = Self::ram_related(task);
        let consts = mi.f1 == 7 || mi.f2 == 7;
        let ir = self.ir;

        // R address, with the emulator's accumulator substitutions.
        let mut raddr = mi.rsel as usize;
        if emu {
            match mi.f2 {
                0o13 | 0o12 => raddr = (raddr & !3) | (((ir >> 11) & 3) ^ 3) as usize,
                0o16 => raddr = (raddr & !3) | (((ir >> 13) & 3) ^ 3) as usize,
                _ => {}
            }
        }

        // The bus: ANDs every enabled source; all ones if none.
        let mut bus: u16 = 0xffff;
        if let Some(d) = self.rdram_pending.take() {
            bus &= d;
        }
        if !consts {
            match mi.bs {
                0 => bus &= self.r[raddr],
                1 => bus = 0,
                2 => {}
                3 | 4 if ram_task => {
                    if mi.bs == 3 {
                        let sb = self.srb[task as usize] as usize;
                        bus &= if mi.rsel == 0 { self.m } else { self.s[sb][mi.rsel as usize] };
                    }
                    // BS 4 (S_ M): the bus is undefined (ones), but an
                    // extra Ethernet board on this task drives its input
                    // data (EIDFCT) as on the standard board's task.
                    if mi.bs == 4 && task != EMULATOR {
                        if let Some(e) = self.dev.ether_for(task) {
                            bus &= e.input_data(self.cycle);
                        }
                    }
                }
                3 | 4 => bus &= self.dev.bus_source(task, mi.bs, self.cycle),
                5 => {
                    let m = &mut self.mem_ref;
                    if alto_i {
                        // No retained MD buffer. The cycle selects the half even
                        // when the microcode skips the first read.
                        if m.active && !m.refresh {
                            bus &= m.data[(m.cycle - 5) as usize];
                        }
                    } else if !m.refresh {
                        // Alto II latches both words of the double-word read,
                        // so _MD works on cycle 5 or any cycle after. The
                        // first_word toggle is shared with MD_ (Ethernet post
                        // stores EPLOC at 600B on cycle 3 and reads EBLOC at
                        // 601B on cycle 5).
                        let k = usize::from(m.first_word);
                        m.first_word = !m.first_word;
                        bus &= m.data[k];
                    }
                }
                6 => bus &= 0xfff0 | (self.dev.mouse_bits() & 0xf),
                7 => {
                    let disp = ir & 0xff;
                    let x = (ir >> 8) & 3;
                    bus &= if x != 0 && ir & 0x80 != 0 { disp | 0xff00 } else { disp };
                }
                _ => {}
            }
        }
        if consts || mi.bs > 4 {
            bus &= self.konst[(mi.rsel as usize) << 3 | mi.bs as usize];
        }
        if emu && mi.f1 == 0o16 {
            // RSNF: the Ethernet interface drives its host address.
            bus &= 0xff00 | self.dev.host_address() as u16;
        }
        if let Some(e) = self.dev.ether_for(task).filter(|_| matches!(mi.f1, 0o13 | 0o14)) {
            // EILFCT and EPFCT drive the bus.
            bus &= e.f1_bus(mi.f1);
        } else if task == T_ORBIT && matches!(mi.f1, 0o14..=0o17) {
            bus &= self.dev.orbit.f1_bus(mi.f1);
        }
        if matches!(task, T_TRIDENT_WR | T_TRIDENT_RD) && mi.f2 == 0o10 {
            // Trident STATUS / nSTATUS (F2=10B) drives the bus.
            bus &= self.dev.trident.status();
        }
        if task == T_TRIDENT_RD && mi.bs == 2 && !consts && mi.f2 == 6 && mi.f1 != 1 {
            // Trident MD_ KDTA (BS=2, F2=6) reads a word from the input FIFO.
            bus &= self.dev.trident.read_data();
        }

        // ALU.
        let (a, b) = (bus as u32, self.t as u32);
        let (alu, cy): (u32, bool) = match mi.aluf {
            0 => (a, false),
            1 => (b, false),
            2 => (a | b, false),
            3 => (a & b, false),
            4 => (a ^ b, false),
            5 => (a + 1, a == 0xffff),
            6 => (a + 0xffff, a != 0),
            7 => (a + b, a + b > 0xffff),
            0o10 => (a + (!b & 0xffff) + 1, a >= b),
            0o11 => (a + (!b & 0xffff), a > b),
            0o12 => (a + b + 1, a + b + 1 > 0xffff),
            0o13 => {
                let s = self.skip as u32;
                (a + s, a + s > 0xffff)
            }
            0o14 => (a & b, false),
            0o15 => (a & !b, false),
            _ => (a, false),
        };
        let alu = alu as u16;

        // Shifter (input: L as the cycle began).
        let l = self.l;
        let magic = emu && mi.f2 == 0o11;
        let dns = emu && mi.f2 == 0o12;
        // DNS: the arithmetic carry is the CY-field carry XOR the ALU carry
        // of the instruction that computed L.
        let cin = match (ir >> 4) & 3 {
            0 => self.carry,
            1 => false,
            2 => true,
            _ => !self.carry,
        };
        let mut new_carry = cin ^ self.aluc0;
        let sh: u16 = match mi.f1 {
            4 => {
                let mut v = l << 1;
                if magic {
                    v |= self.t >> 15;
                } else if dns {
                    v |= new_carry as u16;
                    new_carry = l & 0x8000 != 0;
                }
                v
            }
            5 => {
                let mut v = l >> 1;
                if magic {
                    v |= (self.t & 1) << 15;
                } else if dns {
                    v |= (new_carry as u16) << 15;
                    new_carry = l & 1 != 0;
                }
                v
            }
            6 => l.rotate_left(8),
            _ => l,
        };

        // Branch conditions, ORed into the on-deck instruction's NEXT.
        let mut modv: u16 = 0;
        match mi.f2 {
            1 => modv |= (bus == 0) as u16,
            2 => modv |= (sh & 0x8000 != 0) as u16,
            3 => modv |= (sh == 0) as u16,
            4 => modv |= bus & 0o1777,
            5 => modv |= self.aluc0 as u16,
            _ => {}
        }
        if emu {
            match mi.f2 {
                0o10 => modv |= bus & 1,
                0o14 => modv |= (bus >> 15) << 3 | (bus >> 8) & 7,
                0o15 => modv |= idisp(ir),
                0o16 => modv |= acsource(ir),
                _ => {}
            }
        } else if mi.f2 >= 0o10 {
            modv |= self.dev.f2(task, mi.f2, bus, self.cycle);
        }

        if task == T_ORBIT && mi.f1 == 0o17 {
            modv |= self.dev.orbit.f1_branch(mi.f1);
        }

        // Memory.
        if mi.f1 == 1 {
            self.mar = alu;
            let p = self.phys(task, alu, mi.f2 == 6);
            let refresh = mi.rsel == 0o37;
            if alto_i && task == T_MRT && refresh {
                self.dev.display.block(T_MRT);
            }
            self.mem_ref = MemRef {
                addr: p,
                cycle: 1,
                first_word: false,
                data: self.mem_ref.data,
                active: true,
                refresh,
            };
        } else if mi.f2 == 6 && self.mem_ref.active && !self.mem_ref.refresh {
            let m = &mut self.mem_ref;
            if alto_i {
                if m.cycle == 5 || m.first_word {
                    let p = if m.first_word { m.addr | 1 } else { m.addr };
                    m.first_word = !m.first_word;
                    self.write_word(p, bus);
                }
            } else if matches!(m.cycle, 3 | 4) {
                let p = if m.first_word { m.addr ^ 1 } else { m.addr };
                m.first_word = !m.first_word;
                self.write_word(p, bus);
            }
        }

        // Task-specific F1 functions.
        let mut swmode = false;
        if emu || (ram_task && mi.f1 >= 0o10 && mi.f1 <= 0o13) {
            match mi.f1 {
                0o10 => swmode = true,
                0o11 => {}
                0o12 => self.rdram_pending_start(&mi, alu, fetch_addr.1),
                0o13 => {
                    if self.system == SystemType::Ram3K && !emu {
                        self.srb[task as usize] = ((bus >> 1) & 7) as u8;
                    } else {
                        self.rmr = bus;
                    }
                }
                0o15 if emu && self.system == SystemType::Ram3K => self.srb[task as usize] = ((bus >> 1) & 7) as u8,
                0o17 if emu
                    && self.dev.startf(bus, self.cycle) => {
                        // SIO with the boot bit: the reset happens at the
                        // end of this cycle.
                        self.finish_loads(&mi, task, raddr, bus, alu, cy, sh, dns, new_carry, ram_task);
                        self.reset();
                        return;
                    }
                _ => {}
            }
        } else if mi.f1 >= 0o10 || mi.f1 == 3 {
            self.dev.f1(task, mi.f1, bus, self.cycle);
        }

        // WRTRAM from the previous cycle: M (loaded in that cycle) is the
        // high half, this cycle's ALU output the low half.
        if let Some((addr, hi)) = self.wrtram_pending.take() {
            self.write_cram(addr, hi, alu);
        }

        self.finish_loads(&mi, task, raddr, bus, alu, cy, sh, dns, new_carry, ram_task);
        if mi.f1 == 0o11 && ram_task {
            // The M register is now loaded: it is the high half.
            self.wrtram_pending = Some((self.cram_addr, self.m));
        }

        // Next address for the task whose instruction was fetched.
        let mut na = (fetch_addr.0, (next.next | modv) & 0o1777);
        // SWMODE acts like an address modifier: it picks the bank of the
        // instruction after the one already fetched (section 8.3).
        if swmode {
            na.0 = self.swmode_target(fetch_addr.0, na.1);
        }
        self.mpc[fetch_task as usize] = na;

        if mi.f1 == 2 {
            let w = self.dev.wakeups() | 1;
            // TASK: the highest-priority task requesting a wakeup.
            self.ctask = (15 - w.leading_zeros()) as u8;
            self.dev.task_started(self.ctask);
        }
        self.mir = next;
        self.mir_task = fetch_task;
        self.mir_addr = fetch_addr;
    }

    #[inline(always)]
    fn finish_loads(&mut self, mi: &Micro, task: u8, raddr: usize, bus: u16, alu: u16, cy: bool, sh: u16, dns: bool, new_carry: bool, ram_task: bool) {
        let ir = self.ir;
        let emu = task == EMULATOR;
        if mi.bs == 1 && !(mi.f1 == 7 || mi.f2 == 7)
            && !(dns && ir & 0o10 != 0) {
                self.r[raddr] = sh;
            }
        if mi.bs == 4 && ram_task && !(mi.f1 == 7 || mi.f2 == 7) {
            let sb = self.srb[task as usize] as usize;
            self.s[sb][mi.rsel as usize] = self.m;
        }
        if dns {
            let nl = ir & 0o10 != 0;
            // Skip sensor on the shifted result and its carry.
            let sk = ir & 7;
            let z = sh == 0;
            let cz = !new_carry;
            let s = ((sk & 4 != 0) && z) || ((sk & 2 != 0) && cz);
            self.skip = (sk & 1 != 0) ^ s;
            if !nl {
                self.carry = new_carry;
            }
        }
        if mi.load_t {
            self.t = if matches!(mi.aluf, 0 | 2 | 5 | 6 | 0o12 | 0o13 | 0o14) { alu } else { bus };
            if ram_task {
                self.cram_addr = alu;
            }
        }
        if mi.load_l {
            self.l = alu;
            self.aluc0 = cy;
            if ram_task {
                self.m = alu;
            }
        }
        if emu && mi.f2 == 0o14 {
            self.ir = bus;
            self.skip = false;
        }
    }

    /// Start an RDRAM: the addressed half-word is ANDed onto the bus in the
    /// next cycle.  ROM reads come from the address the next instruction
    /// is fetched from (only ROM0 is readable this way, section 8.8).
    fn rdram_pending_start(&mut self, mi: &Micro, alu: u16, next_addr: u16) {
        let a = if mi.load_t { alu } else { self.cram_addr };
        let half_hi = a & 0o2000 != 0;
        let word = if a & 0o4000 != 0 {
            self.rom_raw[next_addr as usize & 0o1777] ^ STORED_INVERT
        } else {
            let b = if self.system == SystemType::Ram3K { ((a >> 12) & 3) as usize } else { 0 };
            let i = b * 1024 + (a & 0o1777) as usize;
            self.ram.get(i).copied().unwrap_or(0xffff_ffff)
        };
        self.rdram_pending = Some(if half_hi { (word >> 16) as u16 } else { word as u16 });
    }

    fn write_cram(&mut self, a: u16, hi: u16, lo: u16) {
        if a & 0o4000 != 0 {
            return;
        }
        let b = if self.system == SystemType::Ram3K { ((a >> 12) & 3) as usize } else { 0 };
        let i = b * 1024 + (a & 0o1777) as usize;
        if let Some(w) = self.ram.get_mut(i) {
            *w = (hi as u32) << 16 | lo as u32;
        }
    }

    /// Bank selected by SWMODE (section 8.4), given the current bank and
    /// the NEXT address of the instruction after the SWMODE.
    fn swmode_target(&self, cur: u8, next: u16) -> u8 {
        let n1 = next & 0o400 != 0;
        let n2 = next & 0o200 != 0;
        match self.system {
            SystemType::AltoI | SystemType::Ram1K => {
                if cur == ROM0 {
                    RAM0
                } else {
                    ROM0
                }
            }
            SystemType::Rom2K => match (cur, n1) {
                (ROM0, false) | (ROM1, true) => RAM0,
                (_, false) => ROM0,
                (_, true) => ROM1,
            },
            SystemType::Ram3K => match (cur, n1, n2) {
                (ROM0, false, false) => RAM0,
                (ROM0, false, true) => RAM2,
                (ROM0, true, false) => RAM1,
                (ROM0, true, true) => RAM0,
                (RAM0, false, false) => ROM0,
                (RAM0, false, true) => RAM2,
                (RAM0, true, _) => RAM1,
                (RAM1, false, false) => ROM0,
                (RAM1, false, true) => RAM2,
                (RAM1, true, _) => RAM0,
                (_, false, false) => ROM0,
                (_, false, true) => RAM1,
                (_, true, _) => RAM0,
            },
        }
    }

    /// Recently executed (task, bank, address), oldest first.
    pub fn recent(&self) -> Vec<(u8, u8, u16)> {
        let mut v = self.trace[self.trace_pos..].to_vec();
        v.extend_from_slice(&self.trace[..self.trace_pos]);
        v
    }
}

/// IDISP (F2=15B): 16-way instruction dispatch (section 3.4).
pub fn idisp(ir: u16) -> u16 {
    if bit(ir, 0) == 1 {
        3 - ((ir >> 6) & 3)
    } else {
        match (ir >> 13) & 3 {
            0 => (ir >> 11) & 3,
            1 => 4,
            2 => 5,
            _ => match (ir >> 8) & 0o17 {
                0 => 1,
                1 => 0,
                6 => 0o16,
                0o16 => 6,
                x => x,
            },
        }
    }
}

/// ACSOURCE (F2=16B) dispatch (section 3.4).
pub fn acsource(ir: u16) -> u16 {
    if bit(ir, 0) == 1 {
        3 - ((ir >> 6) & 3)
    } else if (ir >> 13) & 3 != 3 {
        (ir >> 10) & 1
    } else {
        match (ir >> 8) & 0o37 {
            0 => 2,
            1 => 5,
            2 => 3,
            3 => 6,
            4 => 7,
            0o11 | 0o12 => 4,
            0o16 => 1,
            0o37 => 0o17,
            _ => 0o16,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn encode(m: Micro) -> u32 {
        (u32::from(m.rsel & 0o37) << 27)
            | (u32::from(m.aluf & 0o17) << 23)
            | (u32::from(m.bs & 7) << 20)
            | (u32::from(m.f1 & 0o17) << 16)
            | (u32::from(m.f2 & 0o17) << 12)
            | (u32::from(m.load_t) << 11)
            | (u32::from(m.load_l) << 10)
            | u32::from(m.next & 0o1777)
    }

    fn nop(next: u16) -> Micro {
        Micro { bs: 2, next, ..Micro::default() }
    }

    /// Build a CPU with a small ROM program starting at address 0.
    /// Note: reset() puts a synthetic NOP in `mir` and sets `mpc[0] = (ROM0, 0)`,
    /// so the first `step()` fetches `prog[0]` into `mir` and the second `step()`
    /// executes `prog[0]`.
    fn test_cpu(prog: &[Micro]) -> Cpu {
        test_system(SystemType::Ram3K, prog)
    }

    fn test_system(system: SystemType, prog: &[Micro]) -> Cpu {
        let len = if system == SystemType::Rom2K { 2048 } else { 1024 };
        let mut rom = vec![encode(nop(0)); len];
        for (i, &mi) in prog.iter().enumerate() {
            rom[i] = encode(mi);
        }
        let konst = vec![0xffff; 256];
        let dev = Devices::new(&Config::default()).unwrap();
        Cpu::new(rom, konst, system, 65536, dev)
    }

    /// Run until `mir_addr == (ROM0, target)` actually executes (not stalled).
    fn step_until(c: &mut Cpu, target_addr: u16, limit: usize) -> u64 {
        for _ in 0..limit {
            let cur = c.mir_addr;
            let tp = c.trace_pos;
            c.step();
            if cur == (ROM0, target_addr) && c.trace_pos != tp {
                return c.cycle;
            }
        }
        panic!("did not execute microaddress {target_addr:o} within {limit} cycles");
    }

    #[test]
    fn control_store_banks_follow_swmode_and_s_register_selection() {
        for system in SystemType::ALL {
            let mut c = test_system(system, &[Micro { f1: 0o15, rsel: 1, ..Micro::default() }]);
            c.r[1] = 14;
            c.step();
            c.step();
            let large = system == SystemType::Ram3K;
            assert_eq!(c.ram.len(), if large { 3072 } else { 1024 });
            assert_eq!(c.srb[0], if large { 7 } else { 0 });
            assert_eq!(c.swmode_target(ROM0, 0), RAM0);
            assert_eq!(c.swmode_target(RAM0, 0), ROM0);
            match system {
                SystemType::AltoI | SystemType::Ram1K => {
                    assert_eq!(c.swmode_target(ROM0, 0x180), RAM0);
                    assert_eq!(c.swmode_target(RAM0, 0x180), ROM0);
                }
                SystemType::Rom2K => {
                    assert_eq!(c.swmode_target(ROM0, 0x100), ROM1);
                    assert_eq!(c.swmode_target(RAM0, 0x100), ROM1);
                    assert_eq!(c.swmode_target(ROM1, 0), ROM0);
                    assert_eq!(c.swmode_target(ROM1, 0x100), RAM0);
                }
                SystemType::Ram3K => {
                    assert_eq!(c.swmode_target(ROM0, 0x100), RAM1);
                    assert_eq!(c.swmode_target(RAM0, 0x80), RAM2);
                    assert_eq!(c.swmode_target(RAM2, 0x80), RAM1);
                    assert_eq!(c.swmode_target(RAM1, 0x180), RAM0);
                }
            }
        }
    }

    #[test]
    fn swmode_fetches_mesa_after_the_delay_slot() {
        let mut c = test_system(SystemType::Rom2K, &[Micro { f1: 0o10, ..nop(1) }, nop(0x100)]);
        c.rom[1024 + 0x100] = nop(0x123);
        c.step();
        c.step();
        assert_eq!(c.mir_addr, (ROM0, 1));
        c.step();
        assert_eq!(c.mir_addr, (ROM1, 0x100));
        assert_eq!(c.mir, nop(0x123));
    }

    #[test]
    fn rdram_reads_rom0_at_the_following_instruction_address() {
        let read = Micro { f1: 0o12, ..nop(1) };
        let latch = Micro { load_l: true, ..nop(2) };
        let mut c = test_system(SystemType::Rom2K, &[read, latch, nop(3)]);
        c.cram_addr = 0o4000;
        c.step();
        c.step();
        c.step();
        assert_eq!(c.l, (encode(latch) ^ STORED_INVERT) as u16);
    }

    #[test]
    fn only_xm_maps_bank_registers_and_missing_banks_do_not_alias() {
        for system in SystemType::ALL {
            let mut c = test_system(system, &[]);
            c.write_word(0o177740, 0b0110);
            if system == SystemType::AltoI {
                assert_eq!(c.read_word(0o177740), 0xffff);
                assert_eq!(c.phys(0, 1, false), 1);
                assert_eq!(c.phys(0, 1, true), 1);
            } else {
                assert_eq!(c.read_word(0o177740), 0xfff6);
                assert_eq!(c.phys(0, 1, false), 0x10001);
                assert_eq!(c.phys(0, 1, true), 0x20001);
                c.mem[1] = 42;
                c.write_word(c.phys(0, 1, true), 5);
                assert_eq!(c.read_word(c.phys(0, 1, true)), 0xffff);
                assert_eq!(c.mem[1], 42);
            }
        }
    }

    #[test]
    fn alto_i_samples_on_four_and_five_and_releases_md_after_six() {
        let mut c = test_system(SystemType::AltoI, &[
            Micro { rsel: 1, f1: 1, next: 1, ..Micro::default() },
            Micro { bs: 5, load_l: true, ..nop(2) },
            Micro { bs: 5, load_t: true, ..nop(3) },
            Micro { bs: 5, load_l: true, ..nop(4) },
        ]);
        c.r[1] = 101;
        c.step();
        let mar = step_until(&mut c, 0, 10);
        c.step();
        c.step();
        c.mem[101] = 42;
        c.step();
        c.mem[101] = 43;
        assert_eq!(step_until(&mut c, 1, 10) - mar, 4);
        assert_eq!(c.l, 42);
        assert_eq!(step_until(&mut c, 2, 10) - mar, 5);
        assert_eq!(c.t, 43);
        step_until(&mut c, 3, 10);
        assert_eq!(c.l, 0xffff);
    }

    #[test]
    fn alto_i_writes_on_five_and_six_then_allows_mar_on_seven() {
        let mut c = test_system(SystemType::AltoI, &[
            Micro { rsel: 1, f1: 1, next: 1, ..Micro::default() },
            Micro { rsel: 2, f2: 6, next: 2, ..Micro::default() },
            Micro { rsel: 3, f2: 6, next: 3, ..Micro::default() },
            Micro { rsel: 31, f1: 1, next: 4, ..Micro::default() },
        ]);
        c.r[1] = 101;
        c.r[2] = 42;
        c.r[3] = 43;
        c.step();
        let mar = step_until(&mut c, 0, 10);
        assert_eq!(step_until(&mut c, 1, 10) - mar, 4);
        assert_eq!(c.mem[101], 42);
        assert_eq!(step_until(&mut c, 2, 10) - mar, 5);
        assert_eq!(&c.mem[100..102], &[0, 43]);
        c.mir_task = T_MRT;
        c.dev.display.wake_mrt = true;
        assert_eq!(step_until(&mut c, 3, 10) - mar, 6);
        assert!(!c.dev.display.wake_mrt);
    }

    #[test]
    fn mem_read_stalls_until_cycle_5_and_latches_double_word() {
        // 0: MAR_ R1 (cycle 1)
        // 1: L_ MD   (must stall on cycles 2, 3, 4; execute on cycle 5 -> mem[100])
        // 2: T_ MD   (executes on cycle 6 -> mem[101])
        // 3: NOP     (cycle 7)
        // 4: L_ MD   (late read after active=false -> toggles back to mem[100])
        let prog = [
            Micro { rsel: 1, bs: 0, f1: 1, next: 1, ..Micro::default() },
            Micro { bs: 5, load_l: true, next: 2, ..Micro::default() },
            Micro { bs: 5, load_t: true, next: 3, ..Micro::default() },
            nop(4),
            Micro { bs: 5, load_l: true, next: 5, ..Micro::default() },
            nop(5),
        ];
        let mut c = test_cpu(&prog);
        c.r[1] = 0o100;
        c.mem[0o100] = 0x1234;
        c.mem[0o101] = 0x5678;

        // First step executes the reset NOP and fetches prog[0].
        c.step();
        let mar_cyc = step_until(&mut c, 0, 10);
        let rd1_cyc = step_until(&mut c, 1, 10);
        assert_eq!(rd1_cyc - mar_cyc, 4, "first _MD must execute on memory cycle 5");
        assert_eq!(c.l, 0x1234);

        let rd2_cyc = step_until(&mut c, 2, 10);
        assert_eq!(rd2_cyc - mar_cyc, 5, "second _MD must execute on memory cycle 6");
        assert_eq!(c.t, 0x5678);

        let _ = step_until(&mut c, 3, 10);
        let _ = step_until(&mut c, 4, 10);
        assert_eq!(c.l, 0x1234, "late _MD after active=false must toggle back to word 0");
    }

    #[test]
    fn mem_write_stalls_until_cycle_3_and_double_word_writes_xor_1() {
        // 0: MAR_ R1 (cycle 1, odd address 0o101 -> word 0 is 0o101, word 1 is 0o100)
        // 1: MD_ R2  (must stall on cycle 2; execute on cycle 3 -> writes mem[0o101])
        // 2: MD_ R3  (executes on cycle 4 -> writes mem[0o100])
        // 3: MAR_ R4 (must stall on cycle 5; execute on cycle 6)
        let prog = [
            Micro { rsel: 1, bs: 0, f1: 1, next: 1, ..Micro::default() },
            Micro { rsel: 2, bs: 0, f2: 6, next: 2, ..Micro::default() },
            Micro { rsel: 3, bs: 0, f2: 6, next: 3, ..Micro::default() },
            Micro { rsel: 4, bs: 0, f1: 1, next: 4, ..Micro::default() },
            nop(4),
        ];
        let mut c = test_cpu(&prog);
        c.r[1] = 0o101;
        c.r[2] = 0xaaaa;
        c.r[3] = 0xbbbb;
        c.r[4] = 0o200;

        c.step();
        let mar_cyc = step_until(&mut c, 0, 10);
        let wr1_cyc = step_until(&mut c, 1, 10);
        assert_eq!(wr1_cyc - mar_cyc, 2, "first MD_ must execute on memory cycle 3");
        assert_eq!(c.mem[0o101], 0xaaaa);

        let wr2_cyc = step_until(&mut c, 2, 10);
        assert_eq!(wr2_cyc - mar_cyc, 3, "second MD_ must execute on memory cycle 4");
        assert_eq!(c.mem[0o100], 0xbbbb);

        let next_mar_cyc = step_until(&mut c, 3, 10);
        assert_eq!(next_mar_cyc - mar_cyc, 5, "next MAR_ must execute on memory cycle 6");
    }

    #[test]
    fn mem_overlapped_store_then_read_second_word() {
        // Alto Hardware Manual section 2, p. 8 (Ethernet EPLOC/EBLOC):
        // MAR_ 600B (cycle 1), MD_ R2 (cycle 3 -> stores 600B), L_ MD (cycle 5 -> reads 601B).
        let prog = [
            Micro { rsel: 1, bs: 0, f1: 1, next: 1, ..Micro::default() },
            Micro { rsel: 2, bs: 0, f2: 6, next: 2, ..Micro::default() },
            Micro { bs: 5, load_l: true, next: 3, ..Micro::default() },
            nop(3),
        ];
        let mut c = test_cpu(&prog);
        c.r[1] = 0o600;
        c.r[2] = 0x0377;
        c.mem[0o600] = 0x1111;
        c.mem[0o601] = 0x2222;

        c.step();
        let mar_cyc = step_until(&mut c, 0, 10);
        let _ = step_until(&mut c, 1, 10);
        let rd_cyc = step_until(&mut c, 2, 10);
        assert_eq!(rd_cyc - mar_cyc, 4, "_MD must execute on cycle 5");
        assert_eq!(c.mem[0o600], 0x0377);
        assert_eq!(c.l, 0x2222, "overlapped _MD after single MD_ must read addr ^ 1");
    }

    #[test]
    fn mem_overlapped_md_read_and_mar_in_same_instruction() {
        // BravoX Butte microcode: MAR_ and _MD in the same microinstruction.
        // 0: MAR_ R1 (reads pointer at mem[0o100] = 0o200)
        // 1: MAR_ L_ MD (must stall until cycle 6, read 0o200, and start MAR_ 0o200)
        // 2: T_ MD (reads mem[0o200] = 0xbeef on cycle 5 of the second reference)
        let prog = [
            Micro { rsel: 1, bs: 0, f1: 1, next: 1, ..Micro::default() },
            Micro { bs: 5, f1: 1, load_l: true, next: 2, ..Micro::default() },
            Micro { bs: 5, load_t: true, next: 3, ..Micro::default() },
            nop(3),
        ];
        let mut c = test_cpu(&prog);
        c.r[1] = 0o100;
        c.mem[0o100] = 0o200;
        c.mem[0o200] = 0xbeef;

        c.step();
        let mar1_cyc = step_until(&mut c, 0, 10);
        let mar2_cyc = step_until(&mut c, 1, 10);
        assert_eq!(mar2_cyc - mar1_cyc, 5, "combined _MD + MAR_ must wait until cycle 6");
        assert_eq!(c.l, 0o200);
        assert_eq!(c.mar, 0o200);

        let _ = step_until(&mut c, 2, 10);
        assert_eq!(c.t, 0xbeef);
    }

    #[test]
    fn mem_md_write_on_cycle_5_is_noop() {
        // MADTEST ALU test executes _MD and MD_ in the same instruction:
        // stalls until cycle 5 for _MD, and MD_ on cycle 5 must not corrupt memory.
        let prog = [
            Micro { rsel: 1, bs: 0, f1: 1, next: 1, ..Micro::default() },
            Micro { bs: 5, f2: 6, load_l: true, next: 2, ..Micro::default() },
            nop(2),
        ];
        let mut c = test_cpu(&prog);
        c.r[1] = 0o100;
        c.mem[0o100] = 0x1357;
        c.mem[0o101] = 0x2468;

        c.step();
        let mar_cyc = step_until(&mut c, 0, 10);
        let both_cyc = step_until(&mut c, 1, 10);
        assert_eq!(both_cyc - mar_cyc, 4, "_MD + MD_ must stall until cycle 5");
        assert_eq!(c.l, 0x1357);
        assert_eq!(c.mem[0o100], 0x1357, "MD_ on cycle 5 must not overwrite mem[addr]");
        assert_eq!(c.mem[0o101], 0x2468, "MD_ on cycle 5 must not overwrite mem[addr ^ 1]");
    }
}
