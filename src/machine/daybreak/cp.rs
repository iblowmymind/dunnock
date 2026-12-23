//! The Daybreak (6085) Mesa processor.
//!
//! A descendant of the Dandelion CP with the same 48-bit microword and 2901
//! data path, but:
//! * one instruction stream (no microcode tasks — the display, disk and network
//!   are serviced by the 80186 IOP);
//! * up to four 4K-word control-store banks selected by `Bank<-`;
//! * INIA's low nibble is stored complemented in the control store;
//! * memory is the IOP board's shared DRAM; `Map<-` indexes a map whose base
//!   is set by `MAPA<-`; real addresses are 21 bits (RH 5 bits);
//! * a small interrupt register (IOP doorbell, the Mesa-bus 8254 timer) read
//!   with `<-IntStat`, gated by `SetIE`/`ClrIE`;
//! * `IO<-` references go to the Mesa-bus I/O space (the 8254 interval timer).
//!
//! The semantics follow the Doovke emulator's measured findings.

use crate::cp::micro::{fsy, fsz, fx, fyd, fzn, StackTest};
use crate::machine::key_watch::KeyWatch;
use crate::cp::{Alu, IbState, MicroOp};

pub const BANKS: usize = 4;
pub const BANK_WORDS: usize = 4096;

/// Shared DRAM as seen by the CP: big-endian 16-bit words over the byte array.
pub struct CpMemory<'a> {
    pub ram: &'a mut [u8],
    /// Installed bytes (see `IopMemory::top`).
    pub top: usize,
    /// Parity state: Mesa writes give words good or bad parity, and Mesa
    /// reads are checked like IOP reads.
    pub parity: &'a mut super::memory::Parity,
    pub keys: &'a KeyWatch,
}

impl CpMemory<'_> {
    #[inline]
    fn read(&self, w: u32) -> u16 {
        let mask = self.ram.len() - 1;
        let b = ((w as usize) << 1) & mask;
        if b >= self.top {
            return 0xffff;
        }
        if self.parity.active() {
            self.parity.read(b);
        }
        self.keys.read((b >> 1) as u32);
        ((self.ram[b] as u16) << 8) | self.ram[(b + 1) & mask] as u16
    }
    #[inline]
    fn write(&mut self, w: u32, v: u16) {
        let mask = self.ram.len() - 1;
        let b = ((w as usize) << 1) & mask;
        if b >= self.top {
            return;
        }
        self.ram[b] = (v >> 8) as u8;
        self.ram[(b + 1) & mask] = v as u8;
        if self.parity.active() {
            self.parity.wrote(b);
        }
    }
}

/// The control store, written by the IOP through ports 0x8000-0xDFFF.
pub struct ControlStore {
    pub words: Vec<u64>,
    pub ops: Vec<MicroOp>,
    /// Bank currently addressed by IOP writes.
    pub load_bank: usize,
    /// Banks fitted, minus one (0 = 4K, 1 = 8K, 3 = 16K): the bank-select
    /// lines of absent banks are not decoded, so they alias onto the fitted
    /// ones.
    pub bank_mask: usize,
}

impl Default for ControlStore {
    fn default() -> Self {
        let z = MicroOp::decode(0);
        ControlStore { words: vec![0; BANKS * BANK_WORDS], ops: vec![z; BANKS * BANK_WORDS], load_bank: 0, bank_mask: BANKS - 1 }
    }
}

impl ControlStore {
    /// Select the bank the IOP loads (port 0xE000), by its one-hot-ish code.
    pub fn select_bank(&mut self, code: u8) {
        if let Some(i) = [0x00u8, 0x0c, 0x0a, 0x09].iter().position(|&c| c == code) {
            self.load_bank = i & self.bank_mask;
        }
    }

    /// Fit `kwords` K words of control store (4, 8 or 16).
    pub fn set_size(&mut self, kwords: usize) {
        let banks = (kwords / 4).clamp(1, BANKS).next_power_of_two();
        self.bank_mask = banks - 1;
        self.load_bank &= self.bank_mask;
    }

    /// Write one byte lane of a microword: lane = (port>>12)-8, address = port & 0xFFF.
    /// The Daybreak WCS takes the six bytes MSB first, contiguously.
    pub fn write_lane(&mut self, port: u16, v: u8) {
        let lane = ((port >> 12) & 0xf) as i32 - 8;
        if !(0..=5).contains(&lane) {
            return;
        }
        let a = self.load_bank * BANK_WORDS + (port & 0xfff) as usize;
        let shift = 40 - 8 * lane as u32;
        let w = (self.words[a] & !(0xffu64 << shift)) | ((v as u64) << shift);
        self.words[a] = w;
        let mut op = MicroOp::decode(w);
        // INIA[8-11] is stored complemented.
        op.inia ^= 0x00f;
        self.ops[a] = op;
    }

    /// Write one 16-bit part of the microword at control-store address
    /// `addr` (any bank): part 0 = bits 47-32, 1 = 31-16, 2 = 15-0.  This is
    /// how boards loaded from a PC host (the ViewBoard) reach the store.
    pub fn write_part(&mut self, addr: usize, part: usize, v: u16) {
        let a = addr % (BANKS * BANK_WORDS);
        let shift = 32 - 16 * part.min(2) as u32;
        let w = (self.words[a] & !(0xffffu64 << shift)) | ((v as u64) << shift);
        self.words[a] = w;
        let mut op = MicroOp::decode(w);
        op.inia ^= 0x00f;
        self.ops[a] = op;
    }

    /// Read one 16-bit part of a microword (see `write_part`).
    pub fn read_part(&self, addr: usize, part: usize) -> u16 {
        (self.words[addr % (BANKS * BANK_WORDS)] >> (32 - 16 * part.min(2) as u32)) as u16
    }

    /// Read back one byte lane of a microword (the IOP's diagnostics verify
    /// the control store through the ports they load it by).
    /// With IOPRdNIA set the store is addressed by the halted processor's
    /// next-instruction address instead (`nia`), which is how the IOP finds
    /// out where a test's microcode stopped.
    pub fn read_lane(&self, port: u16, nia: Option<usize>) -> u8 {
        let lane = ((port >> 12) & 0xf) as u32 - 8;
        let a = nia.unwrap_or(self.load_bank * BANK_WORDS + (port & 0xfff) as usize);
        (self.words[a] >> (40 - 8 * lane)) as u8
    }
}

/// The Mesa-bus 8254 (I/O 40h-43h), all three counters in mode 2 with
/// two-byte counts. Counter 0 is the process timer and interrupts the
/// processor each time it reloads; counters 1 and 2 form the 32-bit interval
/// timer, counter 2 being clocked by counter 1's output, which falls as
/// counter 1 reaches 1. Counters 0 and 1 count 16 us clocks while their gates
/// are open (I/O 48h/4Ch close and open counter 0's, 50h/54h the other two's).
#[derive(Clone, Copy)]
struct MesaPit {
    /// Quarter IOP clocks towards the next 16 us clock.
    accum: u32,
    /// Current counts, 1..=65536.
    count: [u32; 3],
    reload: [u32; 3],
    /// A gate that has just opened reloads the counter on the next clock.
    reload_next: [bool; 2],
    gate: [bool; 2],
    write_lsb: [u8; 3],
    write_msb: [bool; 3],
    latch: [Option<u16>; 3],
    read_msb: [bool; 3],
    /// The ViewBoard's pulse clock: counters 1 and 2 read as one 32-bit
    /// count of timer clocks, counter 1 complemented (the low half, which the
    /// microcode complements back) and counter 2 the high half, so that the
    /// microcode's RRIT rises steadily as Pilot needs.
    pulses: Option<u32>,
}

impl MesaPit {
    fn new() -> Self {
        MesaPit {
            accum: 0,
            // Until the microcode programs it the process timer runs at its
            // usual 50 ms.
            count: [3125, 0x10000, 0x10000],
            reload: [3125, 0x10000, 0x10000],
            reload_next: [false; 2],
            gate: [true; 2],
            write_lsb: [0; 3],
            write_msb: [false; 3],
            latch: [None; 3],
            read_msb: [false; 3],
            pulses: None,
        }
    }

    /// One 16 us clock; true when counter 0 reloads.
    fn tick(&mut self) -> bool {
        let mut interrupt = false;
        if let Some(p) = self.pulses.as_mut() {
            *p = p.wrapping_add(1);
        }
        for n in 0..2 {
            if self.reload_next[n] {
                self.reload_next[n] = false;
                self.count[n] = self.reload[n];
            } else if self.gate[n] {
                self.count[n] -= 1;
                if self.count[n] == 0 {
                    self.count[n] = self.reload[n];
                    interrupt |= n == 0;
                } else if n == 1 && self.count[1] == 1 {
                    self.count[2] -= 1;
                    if self.count[2] == 0 {
                        self.count[2] = self.reload[2];
                    }
                }
            }
        }
        interrupt
    }

    fn set_gate(&mut self, n: usize, open: bool) {
        if open && !self.gate[n] {
            self.reload_next[n] = true;
        }
        self.gate[n] = open;
    }

    fn control(&mut self, v: u8) {
        let counter = (v >> 6) as usize;
        if counter == 3 {
            // Read-back command: latch the counts of the selected counters.
            if v & 0x20 == 0 {
                for n in 0..3 {
                    if v & (2 << n) != 0 {
                        self.latch_count(n);
                    }
                }
            }
        } else if v & 0x30 == 0 {
            self.latch_count(counter);
        } else {
            self.write_msb[counter] = false;
            self.read_msb[counter] = false;
            self.latch[counter] = None;
        }
    }

    /// What counter `n` reads now.
    fn current(&self, n: usize) -> u16 {
        match (self.pulses, n) {
            (Some(p), 1) => !(p as u16),
            (Some(p), 2) => (p >> 16) as u16,
            _ => self.count[n] as u16,
        }
    }

    fn latch_count(&mut self, n: usize) {
        if self.latch[n].is_none() {
            self.latch[n] = Some(self.current(n));
            self.read_msb[n] = false;
        }
    }

    /// Counts are loaded at once rather than on the counter's next clock
    /// (counter 2 only sees a clock once per cycle of counter 1).
    fn write(&mut self, n: usize, v: u8) {
        if !self.write_msb[n] {
            self.write_lsb[n] = v;
        } else {
            let c = (v as u32) << 8 | self.write_lsb[n] as u32;
            self.reload[n] = if c == 0 { 0x10000 } else { c };
            self.count[n] = self.reload[n];
        }
        self.write_msb[n] = !self.write_msb[n];
    }

    /// Each counter's latch holds until that counter has been read out.
    fn read(&mut self, n: usize) -> u16 {
        let v = self.latch[n].unwrap_or_else(|| self.current(n));
        let b = if self.read_msb[n] { v >> 8 } else { v & 0xff };
        if self.read_msb[n] {
            self.latch[n] = None;
        }
        self.read_msb[n] = !self.read_msb[n];
        b
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NiaMod {
    Normal,
    IbDispatch,
    IbRefillTrap,
}

pub struct DaybreakCp {
    pub alu: Alu,
    pub rh: [u8; 16],
    pub u: [u16; 256],
    pub link: [u8; 8],
    pub tpc: u16,
    pub cycle: u8,
    pub bank: usize,
    bank_target: usize,
    bank_pending: u8,
    pub stackp: u8,
    pub xbus: u16,
    pub ybus: u16,
    nia_mod: u16,
    nia_type: NiaMod,
    alt_uaddr: bool,
    pub pc16: bool,
    page_cross: bool,
    pub ib: [u8; 2],
    pub ib_front: u8,
    pub ib_ptr: IbState,
    ib_empty_pending: bool,
    stack_trap_pending: bool,
    pub mar: u32,
    map_base: u32,
    /// IOP -> CP doorbell (interrupt register bit 14).
    pub mint: bool,
    mint_pending: Option<u32>,
    pub mint_delay_clocks: u32,
    iop_int_bit: bool,
    /// Mesa-bus 8254 counter 0 output (interrupt register bit 15, the process tick).
    pub timer_int: bool,
    /// Processor clocks per Mesa-bus 8254 input clock (128 on the 6085).
    pub pit_prescale: u32,
    /// The microcode's own interrupt request (MesaIntRq, interrupt register
    /// bit 13). Lisp raises it after an instruction fetch has crossed into the
    /// next page, so that the next IBDisp takes the interrupt refill vector
    /// (6xx/7xx), where the code page register is brought up to date.
    pub mint_rq: bool,
    pub ie: bool,
    pub trap_code: u8,
    /// Mesa processor held in reset by the IOP.
    pub reset_held: bool,
    pub run: bool,
    /// A reset leaves the processor stopped at the boot trap until the IOP
    /// next lifts Halt (the diagnostics patch the trap handler's exit after
    /// releasing the reset with Halt already lifted, and expect the new exit
    /// to be taken). A halt alone resumes where it stopped.
    boot_trap_pending: bool,
    boot_trap_armed: bool,
    run_was: bool,
    /// CP -> IOP interrupt request (SetMPIntIOP); the machine edges it onto the slave PIC.
    pub mesa_int_request: bool,
    pub mesa_int_edge: bool,
    // Mesa-bus I/O (8254)
    io_ref_pending: bool,
    io_port: u8,
    pit: MesaPit,
    /// Vector stack over/underflow errors through the error trap (the microcode has
    /// a StackErr handler).  Doovke only recorded them.
    pub stack_traps_vector: bool,
    pub instructions: u64,
    /// Recent macro-opcode dispatches (DUNNOCK_OPHIST=N): (uPC of the
    /// dispatching microinstruction, opcode byte).
    pub op_hist: Option<std::collections::VecDeque<(u16, u8, u32)>>,
    /// DUNNOCK_UTRACE: the last 150 microinstructions (uPC, pc16, X, Y),
    /// printed when opcode 00 is first dispatched.
    pub utrace: Option<std::collections::VecDeque<(u16, bool, u16, u16, u64, u32)>>,
    /// `DUNNOCK_WATCH=hexaddr[,hexaddr]`: report CP writes to these real word addresses.
    watch: Vec<u32>,
    /// DUNNOCK_UTRACE_AT=hexaddr: print the micro trace at the IB load from this real address.
    utrace_at: Option<u32>,
    /// DUNNOCK_UTRACE_UPC=upc:after_instr: start the register trace at this uPC.
    utrace_upc: Option<(u16, u64)>,
    /// DUNNOCK_MAPWATCH=vpage: report the first Map<- reference to it.
    map_watch: Option<u32>,
    /// DUNNOCK_FEAT=path: the set of microinstruction situations met (written at exit).
    pub feat: Option<std::collections::BTreeMap<String, u16>>,
    /// `DUNNOCK_UWATCH=22,2b[:from_instr]`: report writes to these U registers.
    uwatch: Vec<u8>,
    uwatch_from: u64,
    utrace_pre: std::collections::VecDeque<String>,
    /// After `utrace_at` fires: print this many more microinstructions as they run.
    utrace_after: u32,
    /// Real word address of the last instruction-buffer load (for op_hist).
    last_ib_mar: u32,
    /// DUNNOCK_FLAGHIST=N: the last N map-flag dispatches (uPC, kind, X bus):
    /// kind 0 XRefBr, 1 XwdDisp, 2 XWtOKDisp (YIODisp).
    pub flag_hist: Option<std::collections::VecDeque<(u16, u8, u16, u32)>>,
    /// DUNNOCK_MAPHIST: the last 400 `Map<-` references (uPC, virtual page, entry).
    pub map_hist: Option<std::collections::VecDeque<(u16, u32, u16)>>,
    /// The virtual page of the last `Map<-` (for flag_hist).
    last_map_va: u32,
    op_hist_len: usize,
    /// DUNNOCK_OPCOUNT: how many times each macro-opcode was dispatched.
    pub op_count: Option<Box<[u64; 256]>>,
    /// Microinstruction address histogram (DUNNOCK_UPC_HIST).
    pub upc_hist: Option<Vec<u64>>,
}

impl Default for DaybreakCp {
    fn default() -> Self {
        Self::new()
    }
}

impl DaybreakCp {
    pub fn new() -> Self {
        DaybreakCp {
            alu: Alu::default(),
            rh: [0; 16],
            u: [0; 256],
            link: [0; 8],
            tpc: 0,
            cycle: 1,
            bank: 0,
            bank_target: 0,
            bank_pending: 0,
            stackp: 0,
            xbus: 0,
            ybus: 0,
            nia_mod: 0,
            nia_type: NiaMod::Normal,
            alt_uaddr: false,
            pc16: false,
            page_cross: false,
            ib: [0; 2],
            ib_front: 0,
            ib_ptr: IbState::Empty,
            ib_empty_pending: false,
            stack_trap_pending: false,
            mar: 0,
            map_base: 4,
            mint: false,
            mint_pending: None,
            op_hist: std::env::var("DUNNOCK_OPHIST").ok().map(|_| std::collections::VecDeque::new()),
            flag_hist: std::env::var("DUNNOCK_FLAGHIST").ok().map(|_| std::collections::VecDeque::new()),
            last_map_va: 0,
            last_ib_mar: 0,
            utrace_after: 0,
            feat: std::env::var("DUNNOCK_FEAT").ok().map(|_| Default::default()),
            map_watch: std::env::var("DUNNOCK_MAPWATCH").ok().and_then(|v| u32::from_str_radix(v.trim(), 16).ok()),
            utrace_pre: std::collections::VecDeque::new(),
            uwatch: std::env::var("DUNNOCK_UWATCH").ok().map(|v| v.split(':').next().unwrap_or("").split(',').filter_map(|x| u8::from_str_radix(x.trim(), 16).ok()).collect()).unwrap_or_default(),
            uwatch_from: std::env::var("DUNNOCK_UWATCH").ok().and_then(|v| v.split(':').nth(1).and_then(|n| n.parse().ok())).unwrap_or(0),
            utrace_upc: std::env::var("DUNNOCK_UTRACE_UPC").ok().and_then(|v| {
                let (a, b) = v.split_once(':')?;
                Some((u16::from_str_radix(a, 16).ok()?, b.parse().ok()?))
            }),
            utrace_at: std::env::var("DUNNOCK_UTRACE_AT").ok().and_then(|v| u32::from_str_radix(v.trim(), 16).ok()),
            watch: std::env::var("DUNNOCK_WATCH").map(|v| v.split(',').filter_map(|a| u32::from_str_radix(a.trim(), 16).ok()).collect()).unwrap_or_default(),
            utrace: std::env::var("DUNNOCK_UTRACE").ok().map(|_| std::collections::VecDeque::new()),
            map_hist: std::env::var("DUNNOCK_MAPHIST").ok().map(|_| std::collections::VecDeque::new()),
            op_count: std::env::var("DUNNOCK_OPCOUNT").ok().map(|_| Box::new([0u64; 256])),
            op_hist_len: std::env::var("DUNNOCK_OPHIST").ok().and_then(|v| v.parse().ok()).unwrap_or(200),
            iop_int_bit: false,
            mint_delay_clocks: std::env::var("DUNNOCK_MINT_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0),
            timer_int: false,
            pit_prescale: 128,
            mint_rq: false,
            ie: false,
            trap_code: 0,
            reset_held: true,
            run: false,
            boot_trap_pending: true,
            boot_trap_armed: false,
            run_was: false,
            mesa_int_request: false,
            mesa_int_edge: false,
            io_ref_pending: false,
            io_port: 0,
            pit: MesaPit::new(),
            stack_traps_vector: true,
            instructions: 0,
            upc_hist: None,
        }
    }

    pub fn reset(&mut self) {
        let keep_vector = self.stack_traps_vector;
        let pit = self.pit;
        let prescale = self.pit_prescale;
        *self = DaybreakCp::new();
        self.stack_traps_vector = keep_vector;
        self.pit_prescale = prescale;
        // The Mesa-bus timer is not reset with the processor.
        self.pit = pit;
    }

    /// Control-store address of the next microinstruction.
    pub fn nia(&self, cs: &ControlStore) -> usize {
        (self.bank & cs.bank_mask) * BANK_WORDS + (self.tpc as usize & 0xfff)
    }

    pub fn running(&self) -> bool {
        self.run && !self.reset_held && (!self.boot_trap_pending || self.boot_trap_armed)
    }

    /// IOP write of the control/status register (port 0xB0): b9 = run (Halt'),
    /// b8 = ring the IOP->CP doorbell.
    pub fn write_cs_reg(&mut self, v: u16) {
        if std::env::var("DUNNOCK_CP_EVENTS").is_ok() && (v & 0x0200 != 0) != self.run {
            eprintln!("CP run bit -> {}  (instr {})", v & 0x0200 != 0, self.instructions);
        }
        if v & 0x0200 != 0 && !self.run && !self.reset_held {
            self.boot_trap_armed = true;
        }
        self.run = v & 0x0200 != 0;
        // The interrupt latch is set by the rising edge of the request bit.
        let int_was = std::mem::replace(&mut self.iop_int_bit, v & 0x0100 != 0);
        if self.iop_int_bit && !int_was {
            // The IOP's interrupt reaches the Mesa processor after a short
            // delay (DUNNOCK_MINT_DELAY IOP clocks; 0 = at once).
            if self.mint_delay_clocks == 0 {
                self.mint = true;
            } else if self.mint_pending.is_none() {
                self.mint_pending = Some(self.mint_delay_clocks);
            }
        }
    }

    /// The IOP's reset line for the Mesa processor.
    pub fn set_reset(&mut self, asserted: bool) {
        if std::env::var("DUNNOCK_CP_EVENTS").is_ok() {
            eprintln!("CP reset line {}  (instr {})", if asserted { "ASSERTED" } else { "released" }, self.instructions);
        }
        if asserted && !self.reset_held {
            self.reset();
        }
        self.reset_held = asserted;
    }

    /// Advance the Mesa-bus 8254 by processor clocks (one per microcycle;
    /// the timer input is that clock / 128, 62.5 kHz on the 6085).
    /// Make counters 1 and 2 the ViewBoard's 32-bit pulse clock (see
    /// `MesaPit::pulses`).
    pub fn set_pulse_clock(&mut self, on: bool) {
        self.pit.pulses = on.then_some(0);
    }

    pub fn advance_pit(&mut self, clocks: u32) {
        if let Some(n) = self.mint_pending {
            if n <= clocks {
                self.mint_pending = None;
                self.mint = true;
            } else {
                self.mint_pending = Some(n - clocks);
            }
        }
        // While the processor runs, the timer is clocked microinstruction by
        // microinstruction (`step`), which the boot diagnostics' timer test
        // needs: it checks the counters against delay loops to within a count.
        if !self.running() {
            self.pit_clock(clocks * 4);
        }
    }

    #[inline]
    fn pit_clock(&mut self, quarter_clocks: u32) {
        self.pit.accum += quarter_clocks;
        while self.pit.accum >= self.pit_prescale * 4 {
            self.pit.accum -= self.pit_prescale * 4;
            if self.pit.tick() {
                self.timer_int = true;
            }
        }
    }

    fn pit_read(&mut self) -> u16 {
        match self.io_port {
            0x40..=0x42 => self.pit.read((self.io_port - 0x40) as usize),
            _ => 0,
        }
    }

    fn pit_write(&mut self, v: u16) {
        match self.io_port {
            0x40..=0x42 => self.pit.write((self.io_port - 0x40) as usize, v as u8),
            0x43 => self.pit.control(v as u8),
            0x48 => self.pit.set_gate(0, false),
            0x4c => self.pit.set_gate(0, true),
            0x50 => self.pit.set_gate(1, false),
            0x54 => self.pit.set_gate(1, true),
            _ => {}
        }
    }

    /// Run up to `n` microinstructions.
    pub fn run_cycles(&mut self, n: u32, cs: &ControlStore, mem: &mut CpMemory) {
        let running = self.running();
        if running && self.boot_trap_pending {
            self.boot_trap_pending = false;
            self.boot_trap_armed = false;
            self.tpc = 0;
            self.bank = 0;
            self.bank_pending = 0;
            self.cycle = 1;
            self.trap_code = 1;
        }
        if !running {
            // Halt stops the processor at the end of a click.
            if self.run_was && self.cycle != 1 {
                for _ in self.cycle..=3 {
                    self.step::<true>(cs, mem);
                }
            }
            self.run_was = false;
            return;
        }
        self.run_was = true;
        // Select once per IOP instruction so the common microcycle has
        // no history buffers, watchpoints or string formatting paths.
        if self.upc_hist.is_some() || self.feat.is_some() || self.utrace.is_some()
            || self.utrace_upc.is_some() || self.utrace_after != 0 || self.utrace_at.is_some()
            || self.map_watch.is_some() || self.map_hist.is_some() || self.flag_hist.is_some()
            || self.op_count.is_some() || self.op_hist.is_some() || !self.uwatch.is_empty() || !self.watch.is_empty()
        {
            for _ in 0..n {
                self.step::<true>(cs, mem);
            }
        } else {
            for _ in 0..n {
                self.step::<false>(cs, mem);
            }
        }
    }

    #[inline]
    fn step<const TRACE: bool>(&mut self, cs: &ControlStore, mem: &mut CpMemory) {
        // Specialise the three phases of a click. Only cycle 1 needs
        // MAR arithmetic, cycle 2 can store, and cycle 3 can read MD.
        match self.cycle {
            1 => self.step_cycle::<TRACE>(1, cs, mem),
            2 => self.step_cycle::<TRACE>(2, cs, mem),
            _ => self.step_cycle::<TRACE>(3, cs, mem),
        }
    }

    #[inline(always)]
    fn step_cycle<const TRACE: bool>(&mut self, cycle: u8, cs: &ControlStore, mem: &mut CpMemory) {
        self.instructions += 1;
        self.pit_clock(4);
        if let Some(h) = self.upc_hist.as_mut().filter(|_| TRACE) {
            h[(self.bank * BANK_WORDS + (self.tpc as usize & 0xfff)) & (BANKS * BANK_WORDS - 1)] += 1;
        }
        let m = &cs.ops[(self.bank & cs.bank_mask) * BANK_WORDS + (self.tpc as usize & 0xfff)];
        if let Some(f) = self.feat.as_mut().filter(|_| TRACE) {
            let ibrel = (m.fsy == fsy::NORM && (m.fy == 3 || m.fy == 6)) || (m.fsz == fsz::IOX_IN && m.fz >= 0xc) || (m.fsz == fsz::NORM && (m.fz == 1 || m.fz == 2));
            let key = format!(
                "c{} mem{} d{} f{} s{} cin{} su{}{}{} y{}:{:x} z{}:{:x} x{} rab{} ib{} nt{:?} pc{} alt{}",
                cycle, m.mem as u8, m.dest, m.afn, m.asrc, m.cin as u8, m.su_read as u8, m.su_write as u8, (m.fsz >= 2) as u8,
                m.fsy, m.fy, m.fsz, m.fz,
                if m.fx < 8 { if m.inia & 0x10 == 0 { "Ls".to_string() } else { "Ld".to_string() } } else { format!("{:x}", m.fx) },
                (m.ra == m.rb) as u8,
                if ibrel { format!("{:?}", self.ib_ptr) } else { "-".into() },
                self.nia_type, self.page_cross as u8, self.alt_uaddr as u8
            );
            f.entry(key).or_insert((self.bank as u16) << 12 | self.tpc);
        }
        let mut cin = m.cin;
        let nia_modifier = self.nia_mod;
        self.nia_mod = 0;
        let nia_type = self.nia_type;
        self.nia_type = NiaMod::Normal;
        let alt_uaddr = self.alt_uaddr;
        self.alt_uaddr = false;
        let last_y = self.ybus;

        self.xbus = m.konst;
        if m.fsz == fsz::IOX_IN {
            match m.fz {
                0x9 => {
                    // <-IntStat. Reading does not clear it; ClrIntErr does.
                    self.xbus = ((self.trap_code as u16 & 3) << 6)
                        | (((!(self.ib_ptr as u16)) & 3) << 4)
                        | if self.mint_rq { 4 } else { 0 }
                        | if self.mint { 2 } else { 0 }
                        | self.timer_int as u16;
                }
                0xa => {
                    self.xbus = ((self.trap_code as u16 & 3) << 6)
                        | (((!(self.ib_ptr as u16)) & 3) << 4)
                        | ((!(self.stackp as u16)) & 0xf);
                    self.trap_code = 0;
                }
                0xb => self.xbus = self.rh[m.rb as usize] as u16,
                0xc..=0xf => {
                    if self.ib_ptr == IbState::Empty {
                        self.ib_empty_pending = true;
                    }
                    match m.fz {
                        0xc => self.xbus = self.ib_front as u16,
                        0xd => {
                            self.xbus = self.ib_front as u16;
                            self.ib_front = self.ib[(self.ib_ptr as usize) & 1];
                            self.ib_ptr = self.ib_ptr.dec();
                        }
                        0xe => self.xbus = (self.ib_front & 0xf) as u16,
                        _ => self.xbus = (self.ib_front >> 4) as u16,
                    }
                }
                _ => self.xbus = 0,
            }
        }

        let mut invert_pc16 = false;
        if m.fx == fx::CIN_PC16 {
            cin = self.pc16;
            invert_pc16 = true;
        } else if m.fsz == fsz::NORM && m.fz == fzn::CIN_PC16 {
            if cin {
                cin = self.pc16;
            }
            invert_pc16 = true;
        }

        if m.su_read {
            self.xbus = if m.fsz < 2 {
                self.u[self.stackp as usize]
            } else if alt_uaddr {
                self.u[((m.ra << 4) | (last_y as u8 & 0xf)) as usize]
            } else {
                self.u[m.uaddr as usize]
            };
        }

        if m.mem && cycle == 3 {
            if self.io_ref_pending {
                self.xbus = self.pit_read();
                self.io_ref_pending = false;
            } else {
                self.xbus = mem.read(self.mar);
            }
        }

        if m.a_bypass && m.fsz == fsz::NORM && m.fz >= fzn::LROT0 {
            self.xbus = lrot(self.alu.r[m.ra as usize], m.fz);
        }

        let b_old = self.alu.r[m.rb as usize];
        let a_old = self.alu.r[m.ra as usize];
        // During MAR<- the upper 2901 slices run the forced function aF|3 on
        // (0, B), as on the Dandelion: the upper byte of F (and of a register
        // written from it) is B's or its complement, and the carry comes from
        // those slices.  Lisp's CAR/CDR depend on both.
        // A MAR<- that also loads the map ("MAR <- Map <- [rh, r + k]", used by
        // BandBLT and the RES support code to splice a virtual address) still
        // forces the upper slices; a plain Map<- does not.
        let mar_cycle = m.mem && cycle == 1 && !self.io_ref_pending;
        self.ybus = self.alu.exec(m, self.xbus, cin, mar_cycle);

        let page_cross_cancel = self.page_cross;
        self.page_cross = false;

        if m.mar_map_mdr {
            match cycle {
                1 => {
                    if m.load_map {
                        let mut lo = self.ybus;
                        if m.mem {
                            // MAR <- Map <-: the address is spliced as for MAR<-
                            // below, and a page cross modifies NIA as usual.
                            // BandBLT returns the band list address formed this
                            // way; without the splice the next band reads glyph
                            // rasters as its band list.
                            let hi = if m.dest == 2 {
                                a_old & 0xff00
                            } else if m.afn | 3 == crate::cp::micro::func::R_OR_S {
                                b_old & 0xff00
                            } else {
                                !b_old & 0xff00
                            };
                            lo = (self.ybus & 0x00ff) | hi;
                            if self.alu.pg_carry ^ (m.afn & 1 == 1) {
                                self.nia_mod |= 0x2;
                                self.page_cross = true;
                            }
                            if m.ad == 0 {
                                self.alu.q = lo;
                            } else if m.ad == 3 {
                                self.alu.r[m.rb as usize] = lo;
                            }
                        }
                        let va = ((self.rh[m.rb as usize] as u32) << 16) | lo as u32;
                        self.mar = ((self.map_base & 0xf) << 16) | ((va >> 8) & 0xffff);
                        self.last_map_va = va >> 8;
                        if TRACE && self.map_watch == Some(va >> 8) {
                            self.map_watch = None;
                            let ops: Vec<String> = self.op_hist.as_ref().map(|h| h.iter().rev().take(40).map(|(p, o, a)| format!("{p:03x}:{o:02x}@{a:05x}")).collect()).unwrap_or_default();
                            eprintln!("MAPWATCH vpage {:05x} at uPC {:03x} (instr {}) R0={:04x} R1={:04x} R2={:04x} R3={:04x} R4={:04x} rh2={:02x} recent ops (newest first) {:?}", va >> 8, self.tpc, self.instructions, self.alu.r[0], self.alu.r[1], self.alu.r[2], self.alu.r[3], self.alu.r[4], self.rh[2], ops);
                            if let Some(t) = &self.utrace {
                                for (pc, _, x, y, _, a) in t.iter().rev().take(80).rev() {
                                    eprint!("{pc:03x}:{x:04x}:{y:04x}@{a:05x} ");
                                }
                                eprintln!();
                            }
                        }
                        if let Some(h) = self.map_hist.as_mut().filter(|_| TRACE) {
                            let e = mem.read(self.mar);
                            if h.len() >= 400 {
                                h.pop_front();
                            }
                            h.push_back((self.tpc, va >> 8, e));
                        }
                    } else {
                        // The upper byte of the address is the upper 2901 slices'
                        // Y output: forced to pass B (or ~B), except that with
                        // the RAMA destination Y is the A register itself.  Lisp's
                        // CDR forms an address in R2 and selects it as A this way.
                        let hi = if m.dest == 2 {
                            a_old & 0xff00
                        } else if m.afn | 3 == crate::cp::micro::func::R_OR_S {
                            b_old & 0xff00
                        } else {
                            !b_old & 0xff00
                        };
                        let splice = (self.ybus & 0x00ff) | hi;
                        self.mar = (((self.rh[m.rb as usize] & 0x1f) as u32) << 16) | splice as u32;
                        if m.mem && (self.alu.pg_carry ^ (m.afn & 1 == 1)) {
                            self.nia_mod |= 0x2;
                            self.page_cross = true;
                        }
                        // The 2901's upper slices write back the spliced address.
                        if m.ad == 0 {
                            self.alu.q = splice;
                        } else if m.ad == 3 {
                            self.alu.r[m.rb as usize] = splice;
                        }
                    }
                }
                2 => {
                    if self.io_ref_pending {
                        self.pit_write(self.ybus);
                        self.io_ref_pending = false;
                    } else if !page_cross_cancel && !self.ib_empty_pending {
                        // (An IB-empty error in c1 cancels the write, as a page
                        // cross does.)
                        if TRACE && !self.watch.is_empty() && self.watch.contains(&self.mar) {
                            let last: Vec<String> = self.op_hist.as_ref().map(|h| h.iter().rev().take(6).map(|(p, o, a)| format!("{p:03x}:{o:02x}@{a:05x}")).collect()).unwrap_or_default();
                            eprintln!("WATCH write {:05x} <- {:04x} at uPC {:03x} (instr {}) recent ops {:?}", self.mar, self.ybus, self.tpc, self.instructions, last);
                            if std::env::var("DUNNOCK_WATCH_VAL").ok().and_then(|v| u16::from_str_radix(v.trim(), 16).ok()) == Some(self.ybus) {
                                if let Some(t) = &self.utrace {
                                    for (i, (pc, p, x, y, _, a)) in t.iter().enumerate() {
                                        eprint!("{pc:03x}:{}:{x:04x}:{y:04x}@{a:05x}{}", *p as u8, if i % 6 == 5 { "\n" } else { " " });
                                    }
                                    eprintln!();
                                    for (pc, _, _, _, w, _) in t.iter().rev().take(30) {
                                        let d = crate::cp::micro::MicroOp::decode(*w);
                                        eprintln!("{pc:03x}: rA{} rB{} asrc{} afn{} aD{} cin{} ensu{} mem{} fSy{} fSz{} fX{:x} fY{:x} fZ{:x} inia {:03x} su_r{} su_w{} uaddr{:02x}", d.ra, d.rb, d.asrc, d.afn, d.ad, d.cin as u8, d.ensu as u8, d.mem as u8, d.fsy, d.fsz, d.fx, d.fy, d.fz, d.inia, d.su_read as u8, d.su_write as u8, d.uaddr);
                                    }
                                }
                            }
                        }
                        mem.write(self.mar, self.ybus);
                    }
                }
                _ => {}
            }
        }

        if m.late_lrot && m.fz >= fzn::LROT0 {
            self.xbus = lrot(self.ybus, m.fz);
        }

        if m.fx == fx::LOAD_RH {
            self.rh[m.rb as usize] = self.xbus as u8;
        }

        if m.fsy == fsy::DISP_BR {
            if let Some(h) = self.flag_hist.as_mut().filter(|_| TRACE) {
                let kind = match m.fy {
                    fyd::XREF_BR => Some(0),
                    fyd::XWD_DISP => Some(1),
                    fyd::YIO_DISP => Some(2),
                    _ => None,
                };
                if let Some(k) = kind {
                    if h.len() >= 400 {
                        h.pop_front();
                    }
                    h.push_back((self.tpc, k, self.xbus, self.last_map_va));
                }
            }
            let b = match m.fy {
                fyd::NEG_BR => self.alu.neg as u16,
                fyd::ZERO_BR => self.alu.zero as u16,
                fyd::NZERO_BR => !self.alu.zero as u16,
                fyd::MESA_INT_BR => ((self.mint || self.timer_int || self.mint_rq) && self.ie) as u16,
                fyd::PG_CARRY_BR => self.alu.pg_carry as u16,
                fyd::CARRY_BR => self.alu.carry as u16,
                fyd::XREF_BR => (self.xbus & 0x80) >> 7,
                fyd::NIB_CARRY_BR => self.alu.nib_carry as u16,
                fyd::X_DISP => self.xbus & 0xf,
                fyd::Y_DISP => self.ybus & 0xf,
                fyd::XC2NPC_DISP => (self.xbus & 0xc) | if cycle == 2 { 2 } else { 0 } | if self.pc16 { 0 } else { 1 },
                // XWtOKDisp on Daybreak: map flags say "writable and present".
                fyd::YIO_DISP => {
                    0xc | if self.xbus & 0x80 != 0 && self.xbus & 0x40 != 0 && self.xbus & 0x20 == 0 { 2 } else { 0 }
                }
                fyd::XWD_DISP => (self.xbus & 0x60) >> 5,
                fyd::XH_DISP => ((self.xbus & 0x8000) >> 15) | ((self.xbus & 0x0800) >> 10),
                fyd::XL_DISP => (self.xbus & 0x1) | ((self.xbus & 0x80) >> 6),
                _ => (if self.alu.pg_carry ^ (m.afn & 1 == 1) { 2 } else { 0 }) | self.alu.overflow as u16,
            };
            self.nia_mod |= b;
        } else if m.fsy == fsy::NORM {
            match m.fy {
                0x0 => self.mesa_int_request = false, // ClrMPIntIOP
                0x1 => {
                    // SetMPIntIOP
                    if !self.mesa_int_request {
                        self.mesa_int_edge = true;
                    }
                    self.mesa_int_request = true;
                }
                0x2 => {
                    // ClrIntErr: clears the error code and the interrupt latches.
                    self.trap_code = 0;
                    self.timer_int = false;
                    self.mint_rq = false;
                    self.mint = false;
                }
                0x4 => self.mint_rq = true, // MesaIntRq
                0x3 => {
                    // IBDisp
                    if !page_cross_cancel {
                        let always = m.fsz == fsz::NORM && m.fz == fzn::LOAD_IBPTR1;
                        let divert = (self.mint || self.timer_int || self.mint_rq) && self.ie;
                        if (self.ib_ptr != IbState::Full || divert) && !always {
                            self.nia_mod |= if divert {
                                if matches!(self.ib_ptr, IbState::Empty | IbState::Full) {
                                    0x600
                                } else {
                                    0x700
                                }
                            } else if self.ib_ptr == IbState::Empty {
                                0x400
                            } else {
                                0x500
                            };
                            self.nia_type = NiaMod::IbRefillTrap;
                        } else {
                            self.nia_mod |= self.ib_front as u16;
                            self.nia_type = NiaMod::IbDispatch;
                            if let Some(c) = self.op_count.as_mut().filter(|_| TRACE) {
                                c[self.ib_front as usize] += 1;
                            }
                            if let Some(h) = self.op_hist.as_mut().filter(|_| TRACE) {
                                if h.len() >= self.op_hist_len {
                                    h.pop_front();
                                }
                                h.push_back((self.tpc, self.ib_front, self.last_ib_mar));
                            }
                            if TRACE && self.ib_front == 0 {
                                if let Some(t) = self.utrace.take() {
                                    eprintln!("microinstructions before opcode 00 at IB word {:05x} (uPC pc16 X Y):", self.last_ib_mar);
                                    for (i, (pc, p, x, y, _, a)) in t.iter().enumerate() {
                                        eprint!("{pc:03x}:{}:{x:04x}:{y:04x}@{a:05x}{}", *p as u8, if i % 6 == 5 { "\n" } else { " " });
                                    }
                                    eprintln!();
                                    let mut seen = std::collections::BTreeSet::new();
                                    for (pc, _, _, _, w, _) in t.iter().rev().take(40) {
                                        if seen.insert(*pc) {
                                            let d = crate::cp::micro::MicroOp::decode(*w);
                                            eprintln!("{pc:03x}: rA{} rB{} asrc{} afn{} aD{} cin{} mem{} fSy{} fSz{} fX{:x} fY{:x} fZ{:x} inia {:03x}", d.ra, d.rb, d.asrc, d.afn, d.ad, d.cin as u8, d.mem as u8, d.fsy, d.fsz, d.fx, d.fy, d.fz, d.inia);
                                        }
                                    }
                                }
                            }
                            self.ib_front = self.ib[(self.ib_ptr as usize) & 1];
                            self.ib_ptr = self.ib_ptr.dec();
                        }
                    }
                }
                0x6 => {
                    // LoadIB
                    self.last_ib_mar = self.mar;
                    if TRACE && self.utrace_at == Some(self.mar) {
                        self.utrace_at = None;
                        self.utrace_after = std::env::var("DUNNOCK_UTRACE_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                        if let Some(t) = &self.utrace {
                            eprintln!("microinstructions before the IB load from {:05x} (uPC pc16 X Y @MAR):", self.mar);
                            for (i, (pc, p, x, y, _, a)) in t.iter().enumerate() {
                                eprint!("{pc:03x}:{}:{x:04x}:{y:04x}@{a:05x}{}", *p as u8, if i % 6 == 5 { "\n" } else { " " });
                            }
                            eprintln!();
                            for (pc, _, _, _, w, _) in t.iter().rev().take(14) {
                                let d = crate::cp::micro::MicroOp::decode(*w);
                                eprintln!("{pc:03x}: rA{} rB{} asrc{} afn{} aD{} cin{} ensu{} mem{} fSy{} fSz{} fX{:x} fY{:x} fZ{:x} inia {:03x} su_r{} su_w{} uaddr{:02x}", d.ra, d.rb, d.asrc, d.afn, d.ad, d.cin as u8, d.ensu as u8, d.mem as u8, d.fsy, d.fsz, d.fx, d.fy, d.fz, d.inia, d.su_read as u8, d.su_write as u8, d.uaddr);
                            }
                        }
                    }
                    if m.load_ibptr1 {
                        if self.ib_ptr != IbState::Empty {
                            self.ib[0] = (self.xbus >> 8) as u8;
                            self.ib[1] = self.xbus as u8;
                            self.ib_ptr = IbState::Full;
                        } else {
                            self.ib_ptr = IbState::Byte;
                            self.ib_front = self.xbus as u8;
                        }
                    } else {
                        self.ib[1] = self.xbus as u8;
                        if self.ib_ptr != IbState::Empty {
                            self.ib[0] = (self.xbus >> 8) as u8;
                            self.ib_ptr = IbState::Full;
                        } else {
                            self.ib_front = (self.xbus >> 8) as u8;
                            self.ib_ptr = IbState::Word;
                        }
                    }
                }
                0xa => self.map_base = (self.xbus & 0xf) as u32, // MAPA<-
                0xc => {
                    // IO<-: the next memory reference goes to the Mesa I/O bus.
                    self.io_ref_pending = true;
                    self.io_port = self.rh[m.rb as usize];
                }
                0xd => {
                    // Bank<-: takes effect after one more instruction.
                    let code = self.ybus & 0xf;
                    self.bank_target = match code {
                        0xc => 1,
                        0xa => 2,
                        0x9 => 3,
                        _ => 0,
                    };
                    self.bank_pending = 2;
                }
                0xe => self.ie = false,
                0xf => self.ie = true,
                _ => {}
            }
        }

        if m.fsz == fsz::NORM {
            match m.fz {
                fzn::LOAD_IBPTR1 => {
                    if !(m.fsy == fsy::NORM && (m.fy == 0x3 || m.fy == 0x6)) && self.ib_ptr != IbState::Byte {
                        self.ib_ptr = IbState::Byte;
                        self.ib_front = self.ib[1];
                    }
                }
                fzn::LOAD_IBPTR0 => {
                    if self.ib_ptr != IbState::Word {
                        self.ib_ptr = IbState::Word;
                        self.ib_front = self.ib[0];
                    }
                }
                fzn::ALT_UADDR => self.alt_uaddr = true,
                _ => {}
            }
        }

        if invert_pc16 {
            self.pc16 = !self.pc16;
        }

        if m.su_write {
            if m.fsz < 2 {
                self.u[self.stackp as usize] = self.ybus;
            } else if alt_uaddr {
                self.u[((m.ra << 4) | (last_y as u8 & 0xf)) as usize] = self.ybus;
            } else {
                self.u[m.uaddr as usize] = self.ybus;
                if TRACE && self.uwatch.contains(&m.uaddr) && self.instructions >= self.uwatch_from {
                    eprintln!("  U{:02x} <- {:04x} at {:03x} (instr {}) R5={:04x} pc16={}", m.uaddr, self.ybus, self.tpc, self.instructions, self.alu.r[5], self.pc16 as u8);
                }
            }
        }

        if m.load_stackp {
            self.stackp = (self.ybus & 0xf) as u8;
        }

        if m.stack_op {
            let trap = match (m.fx_pop, m.fz_pop, m.push) {
                (true, true, _) => self.stackp <= 1,
                (_, true, true) => self.stackp == 15,
                (true, _, true) => self.stackp == 0,
                (_, _, true) => self.stackp == 15,
                _ => self.stackp == 0,
            };
            if trap {
                self.trap_code = 2;
                if self.stack_traps_vector {
                    self.stack_trap_pending = true;
                }
            }
            if m.stack_test == StackTest::None {
                if m.push {
                    self.stackp = (self.stackp + 1) & 0xf;
                } else if m.pop {
                    self.stackp = self.stackp.wrapping_sub(1) & 0xf;
                }
            }
        }

        // Next address (INIA already de-complemented at load time).
        let nia = match nia_type {
            NiaMod::Normal => m.inia | nia_modifier,
            NiaMod::IbDispatch => (m.inia & 0xf00) | nia_modifier,
            NiaMod::IbRefillTrap => (m.inia & 0x0ff) | nia_modifier,
        };
        if let Some((u, n)) = self.utrace_upc.filter(|_| TRACE) {
            if self.instructions + 60 >= n {
                let line = format!("  before: {:03x} pc16={} X={:04x} Y={:04x} MAR={:05x} R5={:04x} rh5={:02x} R6={:04x} rh6={:02x} IB={:?} front={:02x} ib={:02x}{:02x}", self.tpc, self.pc16 as u8, self.xbus, self.ybus, self.mar, self.alu.r[5], self.rh[5], self.alu.r[6], self.rh[6], self.ib_ptr, self.ib_front, self.ib[0], self.ib[1]);
                if self.utrace_pre.len() >= 60 {
                    self.utrace_pre.pop_front();
                }
                self.utrace_pre.push_back(line);
            }
            if self.tpc == u && self.instructions >= n {
                self.utrace_upc = None;
                for l in self.utrace_pre.drain(..) {
                    eprintln!("{l}");
                }
                self.utrace_after = std::env::var("DUNNOCK_UTRACE_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
            }
        }
        if TRACE && self.utrace_after > 0 {
            self.utrace_after -= 1;
            eprintln!("  after: {:03x} i={} pc16={} X={:04x} Y={:04x} MAR={:05x} R5={:04x} rh5={:02x} R6={:04x} rh6={:02x} IB={:?} front={:02x} ib={:02x}{:02x}", self.tpc, self.instructions, self.pc16 as u8, self.xbus, self.ybus, self.mar, self.alu.r[5], self.rh[5], self.alu.r[6], self.rh[6], self.ib_ptr, self.ib_front, self.ib[0], self.ib[1]);
        }
        if let Some(t) = self.utrace.as_mut().filter(|_| TRACE) {
            if t.len() >= 150 {
                t.pop_front();
            }
            t.push_back((self.tpc, self.pc16, self.xbus, self.ybus, m.word, self.mar));
        }
        self.tpc = nia;

        // IB-empty errors trap to 0 at the start of the next click ("the trap always
        // occurs in the click AFTER the one which error'd"); smaller EKErr wins.
        if cycle == 3 {
            let mut vector = false;
            if self.ib_empty_pending {
                self.ib_empty_pending = false;
                if self.trap_code == 0 {
                    self.trap_code = 3;
                    vector = true;
                }
            }
            if self.stack_trap_pending {
                self.stack_trap_pending = false;
                vector = true;
            }
            if vector {
                self.tpc = 0;
            }
        }

        if m.link >= 0 {
            let l = m.link as usize;
            if nia & 0x10 == 0 {
                self.link[l] = (nia & 0xf) as u8;
            } else {
                self.nia_mod |= self.link[l] as u16;
            }
        }

        if self.bank_pending > 0 {
            self.bank_pending -= 1;
            if self.bank_pending == 0 {
                self.bank = self.bank_target;
            }
        }
        self.cycle = if cycle == 3 { 1 } else { cycle + 1 };
    }
}

#[inline]
fn lrot(v: u16, fz: u8) -> u16 {
    match fz {
        fzn::LROT12 => v.rotate_left(12),
        fzn::LROT8 => v.rotate_left(8),
        fzn::LROT4 => v.rotate_left(4),
        _ => v,
    }
}

#[cfg(test)]
mod parity_tests {
    use super::super::memory::Parity;
    use super::{CpMemory, KeyWatch};

    #[test]
    fn a_mesa_read_of_a_bad_parity_word_raises_peint_and_logs_the_fault() {
        let mut ram = vec![0u8; 2 * 1024 * 1024];
        let mut parity = Parity::default();
        let mut mem = CpMemory { top: ram.len(), ram: &mut ram, parity: &mut parity, keys: &KeyWatch::new(0) };
        // Word 0x10208 is byte 0x20410, on MCC #1 (the display block).
        mem.parity.even[0] = true;
        mem.write(0x10208, 0x1234);
        mem.parity.even[0] = false;
        let _ = mem.read(0x10207);
        assert!(!mem.parity.interrupt(), "a good neighbour reads clean");
        assert_eq!(mem.read(0x10208), 0x1234);
        assert!(mem.parity.interrupt());
        assert_eq!(mem.parity.status(0, false), (0x20410usize >> 10) as u8);
        assert_eq!(mem.parity.status(0, true) & 0x80, 0, "PEINT' is low");
    }
}
