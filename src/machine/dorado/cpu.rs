//! Dorado processor: control section (tasks, next-address formation,
//! branch conditions, IM/TPC access) and data section (RM, STK, T, Q, Cnt,
//! ALU/ALUFM, shifter, Pd), with the processor side of the memory and IFU
//! interfaces. Source: Dorado Hardware Manual (Sep 1981), D1Lang.Mc.
//! One call to `step` is one 64 ns microinstruction cycle.

use super::eb::ImWord;
use super::ifu::{Dispatch, Ifu};
use super::io::Device;
use super::mem::{Memory, Ref};

pub const CYCLE_NS: u64 = 64;
/// The junk task wakes every 32 us (500 cycles).
pub const JUNK_CYCLES: u64 = 500;
pub const JUNK_TASK: usize = 2;

/// The standard ALUFM contents that Initial loads (D1Alu.mc 38-77), in
/// carry-in<<5 | function form: B, A, A+B, A+B+1, A-B, A-B-1, AND, OR,
/// XOR, 0, A+1, A-1, NOT B, A AND NOT B, NOT A, 2A.
pub const STD_ALUFM: [u8; 16] = [0o25, 0o0, 0o14, 0o54, 0o62, 0o22, 0o35, 0o27, 0o23, 0o31, 0o40, 0o36, 0o13, 0o33, 0o1, 0o6];

#[derive(Clone, Copy, Debug, Default)]
pub struct Bc {
    pub zero: bool,
    pub neg: bool,
    pub carry: bool,
    pub ovf: bool,
}

/// Static control signals. Tasks 0 and 15 interpret two memory functions
/// differently from the I/O tasks.
#[derive(Clone, Copy)]
struct Decoded {
    left: u32,
    right: u32,
    system_task: bool,
    rstk: u8,
    aluf: u8,
    bsel: u8,
    lc: u8,
    asel: u8,
    ff: u8,
    jcn: u8,
    block: bool,
    ffok: bool,
    fv: u8,
    fa: u8,
    shift: bool,
    ffshift: bool,
    ext: bool,
    refkind: Option<Ref>,
    long_fetch: bool,
    ifetch: bool,
    md_imm: bool,
    md_def: bool,
    tests_atten: bool,
    a_id: bool,
}

impl Decoded {
    fn new(mi: ImWord, system_task: bool) -> Self {
        let rstk = mi.rstk();
        let aluf = mi.aluf();
        let bsel = mi.bsel();
        let lc = mi.lc();
        let asel = mi.asel();
        let ff = mi.ff();
        let jcn = mi.jcn();
        let block = mi.block();
        let ffok = bsel < 4 && jcn >= 0o20;
        let fv = if !ffok {
            0o77
        } else if asel < 4 {
            ff & 0o77
        } else {
            ff
        };
        let fa = ff >> 6;
        let shift = asel == 7;
        let ffshift = shift && bsel >= 4;
        let ext = (0o160..=0o177).contains(&fv);

        // Memory reference kind (ASEL 0-3).
        let refkind: Option<Ref> = if asel < 4 {
            Some(if ffok {
                match (asel, fa) {
                    (0, 0) => Ref::PreFetch,
                    (0, 1) if system_task => Ref::Map { read_only: fv == 0o31 },
                    (0, 1) => Ref::IoFetch,
                    (0, 2) => Ref::Fetch, // LongFetch
                    (0, _) => Ref::Store,
                    (1, 0) => Ref::DummyRef,
                    (1, 1) if system_task => Ref::Flush,
                    (1, 1) => Ref::IoStore,
                    (1, _) => Ref::Fetch, // IFetch (2) / Fetch (3)
                    (2, _) => Ref::Store,
                    _ => Ref::Fetch,
                }
            } else if asel & 1 == 0 {
                Ref::Store
            } else {
                Ref::Fetch
            })
        } else {
            None
        };
        let long_fetch = ffok && asel == 0 && fa == 2;
        let ifetch = ffok && asel == 1 && fa == 2;

        let md_imm = (bsel == 0 && !ffshift && !ext)
            || fv == 0o22
            || (ffok && (asel == 2 || asel == 3) && fa == 0)
            || (shift && aluf & 8 != 0);
        let md_def = matches!(lc, 2..=5);
        let tests_atten = fv == 0o66 || ((0o20..0o200).contains(&jcn) && jcn & 7 == 6);
        let a_id = asel == 5 || (ffok && (asel == 2 || asel == 3) && fa == 1);
        Self {
            left: mi.left, right: mi.right, system_task,
            rstk, aluf, bsel, lc, asel, ff, jcn, block, ffok, fv, fa, shift, ffshift,
            ext, refkind, long_fetch, ifetch, md_imm, md_def, tests_atten, a_id,
        }
    }
}

pub struct Cpu {
    decoded: Vec<Decoded>,
    pub im: Vec<ImWord>,
    pub rm: [u16; 256],
    pub stk: [u16; 256],
    pub stkp: u8,
    pub saved_stkp: u8,
    pub stk_ovf: bool,
    pub stk_und: bool,
    pub t: [u16; 16],
    pub md: [u16; 16],
    pub link: [u16; 16],
    pub tpc: [u16; 16],
    pub rbase: [u8; 16],
    pub membase: [u8; 16],
    pub tioa: [u8; 16],
    pub bc: [Bc; 16],
    /// Dispatch bits to OR into the task's next TNIA.
    disp: [u16; 16],
    /// Cycle from which the task's Md may be used (deferred use).
    md_at: [u64; 16],
    /// Cycle until which a miss by this task holds its next reference.
    ref_at: [u64; 16],
    dbuf_busy_until: u64,
    last_ref: u64,
    pub q: u16,
    pub cnt: u16,
    pub shc: u16,
    /// ALUFM: bit 5 = carry-in, bits 0..4 = function.
    pub alufm: [u8; 16],
    pub membx: u8,
    pub ctask: u8,
    /// Address of the current task's next instruction.
    pub pc: u16,
    /// Ready flip-flops (task 0 is always ready).
    pub ready: u16,
    pub tasking: bool,
    tasking_on_at: u64,
    pub mem: Memory,
    pub ifu: Ifu,
    pub io: Vec<Box<dyn Device>>,
    pub cycle: u64,
    pub cpreg: u16,
    pub dmux_addr: u16,
    /// Manifold operations executed (UseDMD), newest last.
    pub manifold: Vec<u16>,
    /// Count of manifold operations ever executed (the baseboard watches it).
    pub manifold_ops: u64,
    pub halted: Option<String>,
    junk_next: u64,
    junk_req: bool,
    junk_enabled: bool,
    /// The IFU board's general I/O registers and event counters.
    pub genio: super::genio::GenIo,
    /// What the last cycle did, for the event counters.
    outcome: Outcome,
    dev_wake: u16,
    next_io_event: u64,
    pub instructions: u64,
    /// Ring of (task, address) for crash reports.
    pub trace: [(u8, u16); 64],
    trace_pos: usize,
}

fn parity_odd17(v: u32) -> u32 {
    // The parity bit that makes the 17 data bits plus parity odd.
    ((v & 0x1FFFF).count_ones() & 1) ^ 1
}

/// Whether the instruction of a cycle ran or was held.
#[derive(Clone, Copy, Debug)]
enum Outcome {
    Held,
    Ran { reference: bool },
}

impl Cpu {
    pub fn new(words: usize) -> Cpu {
        let alufm = STD_ALUFM;
        Cpu {
            decoded: vec![Decoded::new(ImWord::default(), true); 4096],
            im: (0..4096).map(ImWord::self_loop).collect(),
            rm: [0; 256],
            stk: [0; 256],
            stkp: 0,
            saved_stkp: 0,
            stk_ovf: false,
            stk_und: false,
            t: [0; 16],
            md: [0; 16],
            link: [0o7777; 16],
            tpc: [0o7777; 16],
            rbase: [0; 16],
            membase: [0; 16],
            tioa: [0; 16],
            bc: [Bc::default(); 16],
            disp: [0; 16],
            md_at: [0; 16],
            ref_at: [0; 16],
            dbuf_busy_until: 0,
            last_ref: u64::MAX,
            q: 0,
            cnt: 0,
            shc: 0,
            alufm,
            membx: 0,
            ctask: 0,
            pc: 0o7777,
            ready: 0,
            tasking: true,
            tasking_on_at: 0,
            mem: Memory::new(words),
            ifu: Ifu::default(),
            io: Vec::new(),
            cycle: 0,
            cpreg: 0,
            dmux_addr: 0,
            manifold: Vec::new(),
            manifold_ops: 0,
            halted: None,
            junk_next: JUNK_CYCLES,
            junk_req: false,
            junk_enabled: false,
            genio: super::genio::GenIo::default(),
            outcome: Outcome::Held,
            dev_wake: 0,
            next_io_event: 0,
            instructions: 0,
            trace: [(0, 0); 64],
            trace_pos: 0,
        }
    }

    /// Start the loaded microcode at `addr` in task 0 with tasking off, as
    /// LoadRam does at the end of a complete load.
    pub fn start(&mut self, addr: u16) {
        self.ctask = 0;
        self.pc = addr & 0o7777;
        self.tasking = false;
        self.ready = 0;
        self.halted = None;
    }

    fn subtask(&self, task: u8) -> u8 {
        if task == 0 || task == 15 {
            return 0;
        }
        self.io.iter().find_map(|d| d.subtask(task)).unwrap_or(0) & 3
    }

    fn ioatten(&self, task: u8) -> bool {
        self.io.iter().find_map(|d| d.ioatten(task)).unwrap_or(false)
    }

    fn input(&mut self, tioa: u8) -> u16 {
        let now = self.cycle;
        for d in self.io.iter_mut() {
            if let Some(v) = d.input(tioa, now) {
                self.next_io_event = now;
                return v;
            }
        }
        0
    }

    fn output(&mut self, tioa: u8, v: u16) {
        let now = self.cycle;
        for d in self.io.iter_mut() {
            if d.output(tioa, v, now) {
                break;
            }
        }
        self.next_io_event = now;
    }

    fn tick_io(&mut self) {
        let now = self.cycle;
        if now >= self.next_io_event {
            let mut next = u64::MAX;
            let mut w = 0;
            for d in self.io.iter_mut() {
                d.tick(now);
                next = next.min(d.next_event());
                w |= d.wakeups();
            }
            self.dev_wake = w;
            self.next_io_event = next.max(now + 1);
        }
        if now >= self.junk_next {
            self.junk_next += JUNK_CYCLES;
            if self.junk_enabled {
                self.junk_req = true;
            }
        }
    }

    /// Refresh the wakeup lines after a device was touched from outside.
    pub fn poke_io(&mut self) {
        self.next_io_event = self.cycle;
    }

    pub fn wake_lines(&self) -> u16 {
        self.dev_wake | if self.junk_req { 1 << JUNK_TASK } else { 0 }
    }

    /// Run one microinstruction cycle.
    pub fn step(&mut self) {
        if self.halted.is_some() {
            self.cycle += 1;
            return;
        }
        self.tick_io();
        self.mem.set_now(self.cycle);
        let t = self.ctask as usize;
        let cia = self.pc & 0o7777;
        self.trace[self.trace_pos] = (t as u8, cia);
        self.trace_pos = (self.trace_pos + 1) & 63;
        let lines = self.wake_lines();
        self.outcome = Outcome::Held;
        let (next, blocked) = self.execute(t, cia);
        self.instructions += 1;
        if self.genio.counting() {
            let (held, processor_reference) = match self.outcome {
                Outcome::Held => (true, false),
                Outcome::Ran { reference } => (false, reference),
            };
            self.genio.count(&super::genio::Cycle { system_task: t == 0 || t == 15, held, processor_reference });
        }
        if self.cycle >= self.tasking_on_at && self.tasking_on_at != 0 {
            self.tasking = true;
            self.tasking_on_at = 0;
        }
        // Task switch at the instruction boundary.
        if blocked {
            self.ready &= !(1 << t);
            let now = self.cycle;
            for d in self.io.iter_mut() {
                d.block(t as u8, now);
            }
            self.next_io_event = now;
        }
        if self.tasking {
            let mut cand = self.ready | lines | 1;
            if blocked {
                cand &= !(1 << t);
            }
            let best = 15 - cand.leading_zeros() as usize;
            if best != t && (best > t || blocked) {
                if !blocked && t != 0 {
                    self.ready |= 1 << t;
                }
                self.tpc[t] = next;
                self.ctask = best as u8;
                self.pc = self.tpc[best];
                self.ready &= !(1 << best);
                let now = self.cycle;
                for d in self.io.iter_mut() {
                    d.next(best as u8, now);
                }
                self.next_io_event = now;
            } else {
                self.pc = next;
            }
        } else {
            self.pc = next;
        }
        self.cycle += 1;
    }

    /// External B sources (FF 160-177).
    fn ext_b(&mut self, f: u8, t: usize) -> u16 {
        match f {
            0o160 => self.mem.read_fault_info(),
            0o161..=0o165 => self.mem.read_pipe(f - 0o161),
            0o166 => self.mem.config(),
            0o167 => self.mem.read_pipe(5),
            0o170 => !self.ifu.pcx,
            0o171 => !self.genio.a,
            0o174 => !self.genio.b,
            0o172 => self.ifu.read_rh(),
            0o173 => self.ifu.read_lh(),
            0o175 => self.mem.dbuf,
            0o176 => {
                self.link[t] = !self.cpreg;
                self.cpreg
            }
            _ => self.link[t],
        }
    }

    fn read_im_byte(&self, addr: u16, sel: u8) -> u16 {
        let w = self.im[(addr & 0o7777) as usize];
        let lp = parity_odd17(w.left) ^ w.lh_bad as u32;
        let rp = parity_odd17(w.right) ^ w.rh_bad as u32;
        (match sel & 3 {
            0 => (w.left >> 8) & 0x1FF,
            1 => (lp << 8) | (w.left & 0xFF),
            2 => (w.right >> 8) & 0x1FF,
            _ => (rp << 8) | (w.right & 0xFF),
        }) as u16
    }

    /// Execute the instruction at `cia` for task `t`. Returns the task's
    /// next address and whether it blocked.
    fn execute(&mut self, t: usize, cia: u16) -> (u16, bool) {
        let mi = self.im[cia as usize];
        if mi.lh_bad && mi.rh_bad {
            self.halted = Some(format!("breakpoint at {cia:04o}"));
            return (cia, false);
        }
        // IM is writable both from the loader and from microcode. Check
        // both halves on fetch so either write immediately takes effect.
        let slot = &mut self.decoded[cia as usize];
        let system_task = t == 0 || t == 15;
        if slot.left != mi.left || slot.right != mi.right || slot.system_task != system_task {
            *slot = Decoded::new(mi, system_task);
        }
        let Decoded {
            rstk, aluf, bsel, lc, asel, ff, jcn, block, ffok, fv, fa, shift, ffshift,
            ext, refkind, long_fetch, ifetch, md_imm, md_def, tests_atten, a_id, ..
        } = *slot;
        let emu = t == 0;
        let stack = emu && block;
        let now = self.cycle;

        // ---- Hold evaluation (before any side effect) ----
        let mut stk_new = self.stkp;
        if stack {
            let adj = (((rstk & 7) as i8) << 5) >> 5;
            let s = (self.stkp & 0x3F) as i32;
            let ns = s + adj as i32;
            let stk_err = !(0..=0o77).contains(&ns) || (rstk & 8 != 0 && (s == 0 || ns == 0));
            stk_new = (self.stkp & 0xC0) | (ns as u8 & 0x3F);
            if stk_err {
                self.stk_ovf = ns > 0o77;
                self.stk_und = !self.stk_ovf;
                self.ready |= 1 << 15;
                return (cia, false);
            }
        }
        if (md_imm && now < self.md_at[t] + 1) || (md_def && now < self.md_at[t]) {
            return (cia, false);
        }
        if let Some(k) = refkind {
            if now < self.ref_at[t] || now < self.mem.busy_until {
                return (cia, false);
            }
            // Storage starts one munch per 8 cycles; a reference made while
            // misses are queued for it waits (the queue cannot grow without
            // bound, as store misses do not otherwise hold the processor).
            if self.mem.storage_free > now + 16 {
                return (cia, false);
            }
            if (k == Ref::Store || long_fetch) && now < self.dbuf_busy_until {
                return (cia, false);
            }
        }
        if (0o161..=0o167).contains(&fv) && self.last_ref.wrapping_add(1) == now {
            return (cia, false);
        }
        if fv == 0o142 && self.tasking && (self.ready | self.wake_lines()) >> (t + 1) != 0 {
            // TaskingOff while a switch to a higher task is pending.
            return (cia, false);
        }

        // ---- Data section ----
        self.outcome = Outcome::Ran { reference: refkind.is_some() };
        let subtask = self.subtask(t as u8);
        let rb = self.rbase[t] | subtask;
        let rm_addr = ((rb as usize) << 4) | rstk as usize;
        let r_raw = if stack { self.stk[self.stkp as usize] } else { self.rm[rm_addr] };
        let risid = fv == 0o34;
        let tisid = fv == 0o35;
        let idv = if risid || tisid || a_id {
            self.ifu.take_id()
        } else if ifetch {
            self.ifu.id()
        } else {
            0
        };
        let r = if risid { idv } else { r_raw };
        let tv = if tisid { idv } else { self.t[t] };
        let md = self.md[t];

        let mut b = if ffshift {
            self.q
        } else if ext {
            self.ext_b(fv, t)
        } else {
            match bsel {
                0 => md,
                1 => r,
                2 => tv,
                3 => self.q,
                4 => ff as u16,
                5 => 0xFF00 | ff as u16,
                6 => (ff as u16) << 8,
                _ => ((ff as u16) << 8) | 0xFF,
            }
        };
        if ext && bsel == 3 {
            self.q = b;
        }

        let ff_a = if ffok && matches!(asel, 0 | 1 | 4 | 7) {
            match fv {
                0..=0o17 => Some(fv as u16 & 0xF),
                0o20 => Some(r),
                0o21 => Some(tv),
                0o22 => Some(md),
                0o23 => Some(self.q),
                _ => None,
            }
        } else {
            None
        };

        // Shifter.
        let (mut lmask, mut rmask) = (0u32, 0u32);
        let a = match asel {
            0 | 1 | 4 => ff_a.unwrap_or(r),
            2 | 3 => {
                if ffok {
                    match fa {
                        0 => md,
                        1 => idv,
                        2 => self.q,
                        _ => tv,
                    }
                } else {
                    tv
                }
            }
            5 => idv,
            6 => tv,
            _ => {
                let (sha, shb, count) = if ffshift {
                    lmask = (ff >> 4) as u32;
                    rmask = (ff & 15) as u32;
                    (bsel & 2 != 0, bsel & 1 != 0, (ff & 15) as u32)
                } else {
                    lmask = (self.shc & 15) as u32;
                    rmask = ((self.shc >> 4) & 15) as u32;
                    (self.shc & 0x2000 != 0, self.shc & 0x1000 != 0, ((self.shc >> 8) & 15) as u32)
                };
                let hi = if sha { tv } else { r } as u32;
                let lo = if shb { tv } else { r } as u32;
                let out = ((hi << 16) | lo).rotate_left(count) as u16;
                !out | ff_a.unwrap_or(0)
            }
        };

        // ALU.
        let entry = self.alufm[if shift { 0o16 + (aluf & 1) as usize } else { aluf as usize }];
        let v = entry & 0x1F;
        let mut cin = ((entry >> 5) & 1) as u32;
        if fv == 0o24 {
            cin ^= 1;
        }
        if fv == 0o25 {
            cin ^= self.bc[t].carry as u32;
        }
        let (s1, s0, s3, s2, logic) = (v & 0x10 != 0, v & 8 != 0, v & 4 != 0, v & 2 != 0, v & 1 != 0);
        let (au, bu) = (a as u32, b as u32);
        let x = au | if s0 { bu } else { 0 } | if s1 { !bu & 0xFFFF } else { 0 };
        let y = (if s2 { au & !bu } else { 0 } | if s3 { au & bu } else { 0 }) & 0xFFFF;
        let (fres, cout, ovf) = if logic {
            ((!(x ^ y)) as u16, false, false)
        } else {
            let sum = if fv == 0o26 {
                let low = (x & 0xF) + (y & 0xF) + cin;
                let hi = (x >> 4) + (y >> 4) + 1;
                (hi << 4) | (low & 0xF)
            } else {
                x + y + cin
            };
            let fr = sum as u16;
            let co = sum & 0x10000 != 0;
            let ov = s1 ^ (a & 0x8000 != 0) ^ (b & 0x8000 != 0) ^ (fr & 0x8000 != 0) ^ co;
            (fr, co, ov)
        };
        let mut alu = fres;
        if shift {
            let mode = aluf >> 1;
            let mut m = 0u16;
            if mode & 1 != 0 && lmask != 0 {
                m |= (0xFFFFu32 << (16 - lmask)) as u16;
            }
            if mode & 2 != 0 && rmask != 0 {
                m |= ((1u32 << rmask) - 1) as u16;
            }
            alu = (alu & !m) | if mode & 4 != 0 { md & m } else { 0 };
        }

        // Pd mux.
        let cnt0 = self.cnt;
        let q0 = self.q;
        let mut pd = alu;
        let mut new_q: Option<u16> = None;
        // IOAtten is sampled before an Input in the same instruction
        // (`T_ Input, Branch[.., IOAtten]` tests the word just read).
        let atten0 = !emu && tests_atten && self.ioatten(t as u8);
        match fv {
            0o032 | 0o033 => pd = self.input(self.tioa[t]),
            0o072 => {
                pd = ((cout as u16) << 15) | (fres >> 1);
                new_q = Some(((fres & 1) << 15) | (q0 >> 1));
            }
            0o262 => {
                pd = (((entry >> 5) as u16 & 1) << 7) | v as u16;
                self.alufm[aluf as usize] = ((((b >> 7) & 1) as u8) << 5) | (b as u8 & 0x1F);
            }
            0o263 => pd = ((self.dmux_bit() as u16) << 15) | (((entry >> 5) as u16 & 1) << 7) | v as u16,
            0o264 => pd = cnt0,
            0o265 => {
                pd = ((self.membx as u16 & 3) << 13)
                    | ((self.membase[t] as u16 & 0x1F) << 8)
                    | ((self.stk_ovf as u16) << 7)
                    | ((self.stk_und as u16) << 6)
                    | rb as u16
            }
            0o266 => pd = ((self.tioa[t] as u16) << 8) | stk_new as u16,
            0o267 => pd = self.shc,
            0o270 => pd = fres >> 1,
            0o271 => pd = fres.rotate_right(1),
            0o272 => pd = ((cout as u16) << 15) | (fres >> 1),
            0o273 => pd = ((fres as i16) >> 1) as u16,
            0o274 => pd = fres << 1,
            0o275 => pd = fres.rotate_left(1),
            0o276 | 0o277 => {
                pd = (fres << 1) | (q0 >> 15);
                let bit = if fv == 0o276 { cout } else { !cout };
                new_q = Some((q0 << 1) | bit as u16);
            }
            _ => {}
        }

        // ---- Control section: next address ----
        let page = cia & 0o7700;
        let cia1 = page | (cia.wrapping_add(1) & 0o77);
        let ff_cond = if (0o60..=0o67).contains(&fv) { Some(fv & 7) } else { None };
        let mut cnt_dec = false;
        let mut cond = |c: u8, s: &Self| -> bool {
            match c {
                0 => s.bc[t].zero,
                1 => s.bc[t].neg,
                2 => !s.bc[t].carry,
                3 => {
                    cnt_dec = true;
                    cnt0 == 0
                }
                4 => r_raw & 0x8000 != 0,
                5 => r_raw & 1 != 0,
                6 => {
                    if emu {
                        s.ifu.want_resched
                    } else {
                        !atten0
                    }
                }
                // FF 067 tests Overflow' (D1Lang: ~OVERFLOW'), like 062 tests Carry'.
                _ => !s.bc[t].ovf,
            }
        };
        let ffbc = ff_cond.map(|c| cond(c, self)).unwrap_or(false);
        let mut call = false;
        let mut next;
        let mut link_load: Option<u16> = None;
        let mut ifu_done: Option<Dispatch> = None;
        match jcn {
            0..=0o17 => {
                next = ((ff as u16) << 4) | (jcn as u16 & 15);
                call = next & 15 == 0;
            }
            0o200..=0o277 => {
                next = page | (jcn as u16 & 0o77);
                call = next & 15 == 0;
            }
            0o300..=0o377 => {
                next = (jcn as u16 & 0o77) << 6;
                call = true;
            }
            j if j & 7 == 7 => {
                next = cia1;
                match j {
                    0o047 | 0o057 | 0o067 | 0o077 => {
                        let n = ((j >> 3) & 3) as u16;
                        link_load = Some(cia1);
                        let d = self.ifu.dispatch(&mut self.mem, now, ffbc);
                        next = match &d {
                            Dispatch::Op(op) => (op.ifaddr << 2) | n,
                            Dispatch::Trap(base, _) => base | n,
                        };
                        ifu_done = Some(d);
                    }
                    0o107 => {
                        next = self.link[t];
                        link_load = Some(cia1);
                    }
                    0o147 => {
                        // RdTPC: Link ← TPC[B[12:15]]'.
                        let task = (b & 15) as usize;
                        let v = if task == t { cia1 } else { self.tpc[task] };
                        link_load = Some(!v);
                    }
                    0o157 => {
                        let task = (b & 15) as usize;
                        self.tpc[task] = self.link[t] & 0o7777;
                        link_load = Some(cia1);
                    }
                    0o167 => {
                        let byte = self.read_im_byte(self.link[t], rstk & 3);
                        link_load = Some(!byte);
                    }
                    0o177 => {
                        let addr = (self.link[t] & 0o7777) as usize;
                        let bit17 = (rstk & 2 != 0) as u32;
                        let bad = rstk & 4 != 0;
                        let w = &mut self.im[addr];
                        if rstk & 1 != 0 {
                            w.left = (bit17 << 16) | b as u32;
                            w.lh_bad = bad;
                        } else {
                            w.right = (bit17 << 16) | b as u32;
                            w.rh_bad = bad;
                        }
                        link_load = Some(cia1);
                    }
                    _ => next = 0,
                }
            }
            j => {
                let off = (((j >> 6) & 1) << 5) | (((j >> 5) & 1) << 4) | (((j >> 4) & 1) << 2) | (((j >> 3) & 1) << 1);
                next = page | off as u16;
                call = off & 15 == 0;
                if cond(j & 7, self) {
                    next |= 1;
                }
            }
        }
        next |= self.disp[t] | u16::from(ffbc);
        self.disp[t] = 0;
        if call {
            link_load = Some(cia1);
        }

        // ---- Commit ----
        // Branch conditions.
        if fv != 0o76 {
            let bc = &mut self.bc[t];
            bc.zero = fres == 0;
            bc.neg = fres & 0x8000 != 0;
            if !logic {
                bc.carry = cout;
                bc.ovf = ovf;
            }
        }
        if cnt_dec {
            self.cnt = cnt0.wrapping_sub(1);
        }

        // Load control.
        let tget_md = fv == 0o75 && lc == 5;
        match lc {
            1 | 7 => self.t[t] = pd,
            5 => self.t[t] = if tget_md { md } else { pd },
            2 | 3 => self.t[t] = md,
            _ => {}
        }
        let rm_val = match lc {
            2 | 6 | 7 => Some(pd),
            4 | 5 => Some(md),
            _ => None,
        };
        if let Some(v) = rm_val {
            if (0o40..=0o57).contains(&fv) {
                self.rm[((rb as usize) << 4) | (fv as usize & 15)] = v;
            } else if (0o220..=0o237).contains(&fv) {
                self.rm[((fv as usize & 15) << 4) | rstk as usize] = v;
            } else if stack {
                let a = if fv == 0o27 { stk_new } else { self.stkp };
                self.stk[a as usize] = v;
            } else {
                self.rm[rm_addr] = v;
            }
        }
        if stack {
            self.stkp = stk_new;
            self.stk_ovf = false;
            self.stk_und = false;
        }
        if let Some(nq) = new_q {
            self.q = nq;
        }

        // Memory reference.
        if let Some(kind) = refkind {
            self.last_ref = now;
            let mb = (self.membase[t] | (subtask << 1)) as usize & 31;
            let mar = a as u32;
            let va = if long_fetch {
                self.mem.va(mb, ((b as u32 & 0xFFF) << 16) | mar)
            } else if ifetch {
                let base = (self.mem.br[mb] & !0xFF) | (idv as u32 & 0xFF);
                base.wrapping_add(mar) & 0x0FFF_FFFF
            } else {
                self.mem.va(mb, mar)
            };
            let (o, w) = self.mem.reference(kind, va, t as u8, subtask, b, self.tioa[t], now);
            match kind {
                Ref::Fetch => {
                    self.md[t] = w;
                    self.md_at[t] = o.ready;
                    if !o.hit {
                        self.ref_at[t] = o.ready;
                    }
                }
                Ref::Store => {
                    if !o.hit {
                        self.ref_at[t] = o.ready;
                        self.dbuf_busy_until = o.ready;
                    }
                }
                Ref::IoFetch => {
                    let mut words = [0u16; 16];
                    if let Some(m) = o.munch {
                        for (i, x) in words.iter_mut().enumerate() {
                            *x = self.mem.read_real(m + i as u32);
                        }
                    }
                    for d in self.io.iter_mut() {
                        if d.iofetch(t as u8, subtask, &words, o.fault, o.ready) {
                            break;
                        }
                    }
                    self.next_io_event = now;
                }
                Ref::IoStore => {
                    let mut data = None;
                    for d in self.io.iter_mut() {
                        if let Some(x) = d.iostore(t as u8, subtask, now) {
                            data = Some(x);
                            break;
                        }
                    }
                    if let (Some(m), Some(data)) = (o.munch, data) {
                        for (i, x) in data.iter().enumerate() {
                            self.mem.write_real(m + i as u32, *x);
                        }
                    }
                    self.next_io_event = now;
                }
                _ => {}
            }
            if o.wake_fault {
                self.ready |= 1 << 15;
            }
        }

        // FF functions.
        match fv {
            0o036 => {
                let tioa = self.tioa[t];
                self.output(tioa, b);
            }
            0o037 => self.membase[t] ^= 1,
            // The B dispatches also load Link from B (HM 1893-1895).
            0o070 => {
                self.disp[t] = b & 0xFF;
                link_load = Some(b);
            }
            0o071 => {
                self.disp[t] = b & 7;
                link_load = Some(b);
            }
            0o072 => self.disp[t] = q0 & 2,
            0o073 => self.q = b,
            0o100 => self.ifu.pcf(b, now),
            0o101 => self.ifu.test = b,
            0o103 => self.ifu.resched_pending = true,
            0o104 => {
                self.junk_req = false;
                self.junk_enabled = b & 1 != 0;
            }
            0o105 => self.membase[t] = (b >> 8) as u8 & 0x1F,
            0o106 => self.rbase[t] = b as u8 & 15,
            0o107 => {
                self.membase[t] = (b >> 8) as u8 & 0x1F;
                self.rbase[t] = b as u8 & 15;
            }
            0o122 => self.mem.cflags(a),
            0o123 => {
                let mb = (self.membase[t] | (subtask << 1)) as usize & 31;
                self.mem.br[mb] = (self.mem.br[mb] & 0x0FFF_0000) | a as u32;
            }
            0o124 => {
                let mb = (self.membase[t] | (subtask << 1)) as usize & 31;
                self.mem.br[mb] = (self.mem.br[mb] & 0xFFFF) | ((a as u32 & 0xFFF) << 16);
            }
            0o125 => self.mem.test_syndrome = self.mem.dbuf,
            0o126 => self.mem.mcr = (a & 0xFFE0) | (b & 7),
            0o127 => self.mem.proc_srn = b as u8 & 15,
            0o130 => {
                if b & 0x8000 != 0 {
                    self.ifu.insset = (b >> 8) as u8 & 3;
                } else {
                    self.genio.set_events(b);
                }
            }
            0o131 => self.genio.b = b,
            0o132 => self.ifu.want_resched = true,
            0o133 => {
                self.ifu.want_resched = false;
                self.ifu.resched_pending = false;
            }
            0o134 => {
                let i = self.ifu.ifum_addr();
                self.ifu.ifum_rh[i] = b;
            }
            0o135 => {
                let i = self.ifu.ifum_addr();
                self.ifu.ifum_lh[i] = b & 0o3777;
            }
            0o136 => self.ifu.reset(),
            0o137 => {
                self.ifu.brkins = (b >> 8) as u8;
                self.ifu.brk_pending = true;
            }
            0o140 => {
                // Manifold 2251 asserts IOReset' (AEm0.mc 299; IOReset' is released by 2253).
                if self.dmux_addr == 0o2251 {
                    for d in self.io.iter_mut() {
                        d.reset();
                    }
                    // IOReset also stops the junk wakeup until the junk task
                    // acknowledges it again (AckJunkTW_ with B[15] = 1).
                    // Initial leaves its junk task running when LoadRam starts
                    // the loaded microcode, and InitMap turns tasking on
                    // before InitTasks gives task 2 a new PC; on the real
                    // machine the junk task stays quiet in between, so the
                    // reset must silence it (InitMem.mc InitMap, AEm0.mc TasksOff).
                    self.junk_req = false;
                    self.junk_enabled = false;
                    self.next_io_event = now;
                }
                self.manifold.push(self.dmux_addr);
                self.manifold_ops += 1;
                if self.manifold.len() > 64 {
                    self.manifold.remove(0);
                }
            }
            0o141 => self.dmux_addr = ((self.dmux_addr << 1) | ((b >> 11) & 1)) & 0o7777,
            0o142 => {
                self.tasking = false;
                self.tasking_on_at = 0;
            }
            0o143 => {
                if !self.tasking {
                    self.tasking_on_at = now + 1;
                }
            }
            0o144 => self.stkp = b as u8,
            0o145 => self.stkp = self.saved_stkp,
            0o146 => {
                self.cnt = b;
            }
            0o147 => link_load = Some(b),
            0o150 => self.q <<= 1,
            0o151 => self.q >>= 1,
            0o152 => self.tioa[t] = (b >> 8) as u8,
            0o155 => {
                let (p, s) = ((a >> 4) & 15, a & 15);
                let c = 15u16.wrapping_sub(p).wrapping_sub(s) & 15;
                self.shc = (a & 0x3000) | (c << 8) | (c << 4) | p;
            }
            0o156 => {
                let (p, s) = ((a >> 4) & 15, a & 15);
                let c = (p + s + 1) & 15;
                self.shc = (a & 0x3000) | (c << 8) | (15 - s);
            }
            0o157 => self.shc = b,
            0o176 | 0o177 => {}
            0o200..=0o217 => self.rbase[t] = fv & 15,
            0o240..=0o247 => self.tioa[t] = (self.tioa[t] & 0xF8) | (fv & 7),
            0o250..=0o253 => self.membase[t] = (self.membx << 2) | (fv & 3),
            0o254..=0o257 => self.membx = fv & 3,
            0o300..=0o337 => self.membase[t] = fv & 0x1F,
            0o340..=0o357 => self.cnt = if fv & 15 == 0 { 16 } else { (fv & 15) as u16 },
            0o360..=0o377 => self.ready |= 1 << (fv & 15),
            _ => {}
        }
        if fv == 0o176 {
            // RWCPReg loaded Link in ext_b.
            link_load = None;
        }
        if let Some(l) = link_load {
            self.link[t] = l;
        }

        // IFU dispatch side effects (RBase/MemBase of the new opcode).
        if let Some(d) = ifu_done {
            let dec = match d {
                Dispatch::Op(op) => Some(op),
                Dispatch::Trap(_, op) => op,
            };
            if let Some(op) = dec {
                self.rbase[0] = op.rbase;
                self.membase[0] = if op.memb & 4 == 0 { (self.membx << 2) | (op.memb & 3) } else { 0o34 + (op.memb & 3) };
            }
            self.saved_stkp = self.stkp;
        }
        let _ = &mut b;
        (next & 0o7777, block && t != 0)
    }

    /// The muffler bit at the current DMux address (read on `Pd[0]` by
    /// Pd←ALUFMEM). Devices own their DMux ranges (e.g. disk mufflers
    /// 2000..2177); the processor configuration bits modelled here are
    /// MapIs64K (1511) true, MapIs256K (1512) false.
    fn dmux_bit(&self) -> bool {
        for d in &self.io {
            if let Some(bit) = d.dmux(self.dmux_addr, self.cycle) {
                return bit;
            }
        }
        matches!(self.dmux_addr, 0o1511)
    }

    /// Why the current task might be held: its memory timers and the
    /// stack pointer, against the current cycle (debugging aid).
    pub fn hold_state(&self) -> String {
        let t = self.ctask as usize;
        format!("ifu pc {:?} pcx {:o} insset {} nru {} | cycle {} storage_free {} md_at {} ref_at {} busy_until {} dbuf_busy {} stkp {:o} tasking {}",
            self.ifu.pc.map(|p| format!("{p:o}")), self.ifu.pcx, self.ifu.insset, self.ifu.not_ready_until, self.cycle, self.mem.storage_free, self.md_at[t], self.ref_at[t], self.mem.busy_until, self.dbuf_busy_until, self.stkp, self.tasking)
    }

    /// Recent (task, address) pairs, oldest first.
    pub fn recent(&self) -> Vec<(u8, u16)> {
        (0..64).map(|i| self.trace[(self.trace_pos + i) & 63]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_tracks_both_im_halves_and_the_executing_task() {
        let mut cpu = Cpu::new(1 << 18);
        // Hold memory references so each fetch reuses the same address.
        cpu.mem.busy_until = cpu.cycle + 10;
        cpu.im[0] = ImWord::from_item(0, 0, (0o131 << 8) | 0o20);
        cpu.execute(0, 0);
        assert_eq!(cpu.decoded[0].refkind, Some(Ref::Map { read_only: true }));
        cpu.execute(2, 0);
        assert_eq!(cpu.decoded[0].refkind, Some(Ref::IoFetch));
        cpu.im[0].left = 1;
        cpu.execute(2, 0);
        assert_eq!(cpu.decoded[0].refkind, Some(Ref::IoStore));
        cpu.execute(15, 0);
        assert_eq!(cpu.decoded[0].refkind, Some(Ref::Flush));
        cpu.im[0].right = 0o20;
        cpu.execute(15, 0);
        assert_eq!(cpu.decoded[0].refkind, Some(Ref::DummyRef));
    }

    /// EventCntA' and EventCntB' read as the complement of what was counted.
    #[test]
    fn the_event_counters_read_back_inverted_after_counting_cycles() {
        let mut cpu = Cpu::new(1 << 18);
        cpu.genio.set_events(0x0800 | 1); // A: every cycle, all tasks
        for _ in 0..5 {
            cpu.step();
        }
        assert_eq!(cpu.ext_b(0o171, 0), !5);
        cpu.genio.b = 0o1234;
        assert_eq!(cpu.ext_b(0o174, 0), !0o1234);
    }
}
