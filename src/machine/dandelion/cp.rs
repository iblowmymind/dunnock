//! The Dandelion (8010) central processor: microsequencer, task scheduling,
//! instruction buffer, stack, error traps, and the CP side of the IOP channel.

use super::devices::Devices;
use crate::cp::micro::{fsy, fsz, fx, fyd, fyn, fzn, StackTest};
use crate::cp::{Alu, IbState, MicroOp};

pub const T_EMU: usize = 0;
pub const T_DISPLAY: usize = 1;
pub const T_ETHER: usize = 2;
pub const T_REFRESH: usize = 3;
pub const T_DISK: usize = 4;
pub const T_IOP: usize = 5;
pub const T_KERNEL: usize = 7;

/// How the next instruction address gets modified by the previous one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NiaMod {
    Normal,
    IbDispatch,
    IbRefillTrap,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ErrTrap {
    MemoryError = 1,
    Stack = 2,
    IbEmpty = 3,
}

/// The CP<->IOP channel latches (port 0xEB/0xEC side and the CP's IOPOData/IOPIData side).
#[derive(Clone, Debug)]
pub struct IopChannel {
    pub iop_wait: bool,
    pub sw_taddr: bool,
    pub iop_attn: bool,
    pub dma_mode: bool,
    pub dma_in: bool,
    pub dma_complete_n: bool,
    pub wake_mode: u8,
    pub cp_attn: bool,
    pub emu_wake: bool,
    pub out_int_req_n: bool,
    pub in_int_req_n: bool,
    pub out_latched: bool,
    pub in_latched: bool,
    pub iop_req: bool,
    /// IOP -> CP data.
    pub to_cp: u8,
    /// CP -> IOP data.
    pub to_iop: u8,
    pub tpc_addr: usize,
    pub tpc_temp: u16,
}

impl Default for IopChannel {
    fn default() -> Self {
        IopChannel {
            iop_wait: true,
            sw_taddr: false,
            iop_attn: false,
            dma_mode: false,
            dma_in: false,
            dma_complete_n: false,
            wake_mode: 0,
            cp_attn: false,
            emu_wake: false,
            out_int_req_n: true,
            in_int_req_n: true,
            out_latched: false,
            in_latched: false,
            iop_req: false,
            to_cp: 0,
            to_iop: 0,
            tpc_addr: 0,
            tpc_temp: 0,
        }
    }
}

pub struct DlionCp {
    pub alu: Alu,
    /// Control store: 4K words on the standard CP, up to 16K (four 4K banks)
    /// on the extended "CPE" CP.
    pub cs: Vec<u64>,
    /// CPE: 4K-word banks fitted (1 = the standard CP; `Bank<-` is then a no-op).
    pub banks: usize,
    /// CPE: the bank register, loaded by `Bank_` (Ybus bits 0-3). Only the
    /// emulator (task 0) and task 6, through which the IOP reads and writes
    /// the control store, see it; the I/O tasks and the Kernel always run
    /// from bank 0. Traps and faults do not reset it.
    pub bank: usize,
    /// A Bank_ waiting out the pipeline: (bank, instructions to go).
    bank_pending: Option<(usize, u8)>,
    /// Real-address bits taken from RH by MAR<- (4 = 1 MW; 5 with more
    /// than 1 MW fitted, as on the XSIS 1108's MCC-P2).
    pub rh_mask: u8,
    pub ops: Vec<MicroOp>,
    pub rh: [u8; 16],
    pub u: [u16; 256],
    pub link: [u8; 8],
    pub tpc: [u16; 8],
    pub tc: [u8; 8],
    pub task: usize,
    pub cycle: u8,
    click: u8,
    pub ib: [u8; 2],
    pub ib_front: u8,
    pub ib_ptr: IbState,
    ib_empty_cancel: bool,
    pub pc16: bool,
    mem_active: bool,
    nia_mod: u16,
    nia_type: NiaMod,
    page_cross: bool,
    alt_uaddr: bool,
    pub stackp: u8,
    pub xbus: u16,
    pub ybus: u16,
    pub mint: bool,
    pub ekerr: u8,
    err_trap: bool,
    err_trap_clicks: u8,
    exit_kernel: bool,
    pub refresh_enabled: bool,
    /// The HSIO-LD (Trident) board's extended 10-click round: an even
    /// 5-click round, then an odd one whose click 3 goes to the disk task
    /// instead of the Ethernet (Hardware Reference 2.5.6.2).
    pub extended_round: bool,
    pub chan: IopChannel,
    /// Set whenever an IBDisp dispatches (for macro-level stepping/tracing).
    pub ib_dispatched: bool,
    pub instructions: u64,
    /// Debug tracing (DUNNOCK_CP_TRACE_EB=n: trace after n IOP->CP port bytes).
    pub eb_count: u64,
    pub trace_after_eb: u64,
    pub trace_left: u64,
    pub trace_mp: u16,
}

impl Default for DlionCp {
    fn default() -> Self {
        Self::new()
    }
}

impl DlionCp {
    pub fn new() -> Self {
        let mut cp = DlionCp {
            alu: Alu::default(),
            cs: vec![0; 4 * 4096],
            banks: 1,
            bank: 0,
            bank_pending: None,
            rh_mask: 0xf,
            ops: vec![MicroOp::decode(0); 4 * 4096],
            rh: [0; 16],
            u: [0; 256],
            link: [0; 8],
            tpc: [0; 8],
            tc: [0; 8],
            task: T_KERNEL,
            cycle: 1,
            click: 0,
            ib: [0; 2],
            ib_front: 0,
            ib_ptr: IbState::Empty,
            ib_empty_cancel: false,
            pc16: false,
            mem_active: false,
            nia_mod: 0,
            nia_type: NiaMod::Normal,
            page_cross: false,
            alt_uaddr: false,
            stackp: 0,
            xbus: 0,
            ybus: 0,
            mint: false,
            ekerr: 0,
            err_trap: false,
            err_trap_clicks: 0,
            exit_kernel: false,
            refresh_enabled: false,
            extended_round: false,
            chan: IopChannel::default(),
            ib_dispatched: false,
            instructions: 0,
            eb_count: 0,
            trace_after_eb: std::env::var("DUNNOCK_CP_TRACE_EB").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX),
            trace_left: 30000,
            trace_mp: 0,
        };
        cp.reset();
        cp
    }

    pub fn reset(&mut self) {
        self.task = T_KERNEL;
        self.cycle = 1;
        self.click = 0;
        self.bank = 0;
        self.bank_pending = None;
        self.mint = false;
        self.ekerr = 0;
        self.err_trap = false;
        self.err_trap_clicks = 0;
        self.cs.iter_mut().for_each(|w| *w = 0);
        let z = MicroOp::decode(0);
        self.ops.iter_mut().for_each(|o| *o = z);
        self.tpc = [0; 8];
        self.tc = [0; 8];
        self.rh = [0; 16];
        self.u = [0; 256];
        self.link = [0; 8];
        self.ib = [0; 2];
        self.stackp = 0;
        self.ib_ptr = IbState::Empty;
        self.ib_front = 0;
        self.ib_empty_cancel = false;
        self.pc16 = false;
        self.mem_active = false;
        self.nia_mod = 0;
        self.nia_type = NiaMod::Normal;
        self.page_cross = false;
        self.alt_uaddr = false;
        self.exit_kernel = false;
        self.chan = IopChannel::default();
        self.refresh_enabled = false;
    }

    /// Mesa byte PC (for debugging): (RH5,,R5)*2 + pc16.
    pub fn mesa_pc(&self) -> u32 {
        (((((self.rh[5] & 0xf) as u32) << 16) | self.alu.r[5] as u32) << 1) | self.pc16 as u32
    }

    fn signal_error(&mut self, err: ErrTrap) {
        let e = err as u8;
        if e < self.ekerr || (self.ekerr == 0 && !self.err_trap) {
            self.ekerr = e;
        }
        if !self.err_trap {
            self.err_trap = true;
            self.err_trap_clicks = match err {
                ErrTrap::IbEmpty
                    if self.cycle == 1 => {
                        1
                    }
                _ => 2,
            };
        }
    }

    /// The registers as text, for `dumpmem`.
    pub fn registers(&self) -> String {
        use std::fmt::Write;
        let mut out = format!("task {} cycle {} stackP {:x} pc16 {} errors {}\n", self.task, self.cycle, self.stackp, self.pc16 as u8, self.ekerr);
        let mut row = |name: &str, words: &mut dyn Iterator<Item = u16>| {
            let _ = write!(out, "{name}");
            words.for_each(|w| _ = write!(out, " {w:04x}"));
            out.push('\n');
        };
        row("TPC", &mut self.tpc.iter().copied());
        row("Link", &mut self.link.iter().map(|&l| l as u16));
        row("R", &mut self.alu.r.iter().copied());
        row("Q", &mut std::iter::once(self.alu.q));
        row("RH", &mut self.rh.iter().map(|&r| r as u16));
        for (i, u) in self.u.chunks(16).enumerate() {
            row(&format!("U{i:x}0"), &mut u.iter().copied());
        }
        out
    }

    /// The control-store address of `task`'s next microinstruction: the
    /// bank register applies to the emulator and to task 6 only.
    #[inline]
    fn cs_addr(&self, task: usize) -> usize {
        let bank = if task == T_EMU || task == 6 { self.bank } else { 0 };
        (bank << 12) | (self.tpc[task] as usize & 0xfff)
    }

    /// The IOP holds the CP. IOPWait takes effect at cycle 1 only: a click
    /// already begun runs to its end (Hardware Reference 2.5.6.5).
    pub fn held_by_iop(&self) -> bool {
        self.chan.iop_wait && self.cycle == 1
    }

    /// Execute one microinstruction (one 137 ns CP cycle).
    pub fn step(&mut self, dev: &mut Devices) {
        if self.held_by_iop() {
            return;
        }
        // Specialise the MAR, MDR and MD phases of the click. This
        // keeps MAR arithmetic out of the other two microcycles.
        match self.cycle {
            1 => self.step_cycle(1, dev),
            2 => self.step_cycle(2, dev),
            _ => self.step_cycle(3, dev),
        }
    }

    #[inline(always)]
    fn step_cycle(&mut self, cycle: u8, dev: &mut Devices) {
        self.instructions += 1;
        let task = self.task;
        if let Some((b, n)) = self.bank_pending {
            if n == 0 {
                self.bank = b;
                self.bank_pending = None;
            } else {
                self.bank_pending = Some((b, n - 1));
            }
        }
        // The IOP can rewrite the control store between steps. Borrow
        // its decoded word in each phase instead of copying all fields.
        let addr = self.cs_addr(task);
        let m = &self.ops[addr];
        let mut cin = m.cin;
        let mut invert_pc16 = false;

        let page_cross_cancel = self.page_cross;
        self.page_cross = false;
        let nia_modifier = self.nia_mod;
        self.nia_mod = 0;
        let alt_uaddr = self.alt_uaddr;
        self.alt_uaddr = false;
        let last_y = self.ybus;
        let ib_empty_cancel = self.ib_empty_cancel;
        self.ib_empty_cancel = false;
        let mut nia_type = self.nia_type;
        self.nia_type = NiaMod::Normal;

        // ---- X bus sources ----
        self.xbus = m.konst;
        match m.fsz {
            fsz::NORM => match m.fz {
                fzn::LOAD_IBPTR1 => {
                    if !(m.always_ibdisp || m.load_ib) && self.ib_ptr != IbState::Byte {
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
                fzn::CIN_PC16 => {
                    if cin {
                        cin = self.pc16;
                    }
                    invert_pc16 = true;
                }
                fzn::ALT_UADDR => self.alt_uaddr = true,
                fzn::LROT0 | fzn::LROT12 | fzn::LROT8 | fzn::LROT4 if m.a_bypass => {
                    let a = self.alu.r[m.ra as usize];
                    self.xbus = lrot(a, m.fz);
                }
                _ => {}
            },
            fsz::IOX_IN => match m.fz {
                0x0 => self.xbus = dev.eth.eidata(cycle, &mut dev.sched, &mut dev.wake),
                0x1 => self.xbus = dev.eth.estatus(),
                0x2 => {
                    self.xbus = match dev.trident.as_mut() {
                        Some(t) => t.read_kidata(&mut dev.wake),
                        None => dev.disk.read_kidata(dev.sched.now(), &mut dev.wake),
                    }
                }
                0x3 => self.xbus = dev.trident.as_ref().map(|t| t.read_kstatus()).unwrap_or_else(|| dev.disk.read_kstatus()),
                0x4 => {
                    // KStrobe
                    if let Some(t) = dev.trident.as_mut() {
                        t.kstrobe(&mut dev.wake);
                    }
                }
                0x5 => self.xbus = dev.mem.mstatus,
                0x6 => self.xbus = dev.trident.as_ref().map(|t| t.read_ktest()).unwrap_or_else(|| dev.disk.read_ktest()),
                0x7 => dev.eth.estrobe(cycle, &mut dev.sched, &mut dev.wake),
                0x8 => self.xbus = self.read_iop_data(&mut dev.wake) as u16,
                0x9 => self.xbus = self.read_iop_status() as u16,
                0xa => {
                    self.xbus = ((self.ekerr as u16) << 6)
                        | (((!(self.ib_ptr as u16)) & 3) << 4)
                        | ((!(self.stackp as u16)) & 0xf);
                }
                0xb => self.xbus = self.rh[m.rb as usize] as u16,
                _ => {
                    // ibNA / ib / ibLow / ibHigh
                    if self.ib_ptr == IbState::Empty {
                        self.signal_error(ErrTrap::IbEmpty);
                        self.ib_empty_cancel = cycle == 1;
                    } else {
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
                }
            },
            _ => {}
        }

        let m = &self.ops[addr];
        if m.fx == fx::CIN_PC16 {
            cin = self.pc16;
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
            let (v, ok) = dev.mem.read_md(task);
            self.xbus = v;
            if !ok {
                self.signal_error(ErrTrap::MemoryError);
            }
        }

        // ---- ALU ----
        let m = &self.ops[addr];
        self.ybus = self.alu.exec(m, self.xbus, cin, m.mem && cycle == 1);

        // Bank_: the extended CP's 4-bit bank register, loaded from Ybus by
        // fY-Norm 0D, the standard CP's ClrIOPRq ("Bank_ is FYNorm 0D. Beware
        // the DLion hardware manual lists it as FZ 04", CSL BankSwitching.doc,
        // 1984). The I/O microcode's ClrIOPRqs must not disturb the
        // emulator's bank, so only the emulator and the Kernel load it [I].
        // The new bank takes effect after one extra pipeline stage: a Bank_
        // in c1 leaves c2 and c3 in the old bank. An unfitted bank wraps.
        if self.banks > 1 && m.fsy == fsy::NORM && m.fy == fyn::CLR_IOP_RQ && (task == T_EMU || task == T_KERNEL) {
            self.bank_pending = Some(((self.ybus as usize & 0xf) % self.banks, 2));
        }

        // ---- MAR<-, Map<-, MDR<- ----
        // An MDR<- in c2 belongs to the MAR<-/Map<- in c1 of the same
        // click.  In particular, IOPMain deliberately primes MDR before
        // its first MAR<-; without a memory reference in c1 that value
        // must not be written to whatever stale address MAR contains.
        if cycle == 1 {
            self.mem_active = m.mem || m.load_map;
        }
        if m.mar_map_mdr {
            match cycle {
                1 => {
                    if m.load_map {
                        let va = ((self.rh[m.rb as usize] as u32) << 16) | self.ybus as u32;
                        dev.mem.load_mar(0x10000 + (va >> 8));
                    } else {
                        dev.mem.load_mar((((self.rh[m.rb as usize] & self.rh_mask) as u32) << 16) | self.ybus as u32);
                    }
                    if m.mem && (self.alu.pg_carry ^ (m.afn & 1 == 1)) {
                        self.nia_mod |= 0x2;
                        self.page_cross = true;
                    }
                }
                2
                    if self.mem_active && !page_cross_cancel && !ib_empty_cancel && !m.load_map => {
                        dev.mem.load_mdr(self.ybus);
                    }
                _ => {}
            }
        }

        // ---- late LRotN ----
        if m.late_lrot && m.fz >= fzn::LROT0 {
            self.xbus = lrot(self.ybus, m.fz);
        }

        if m.fx == fx::LOAD_RH {
            self.rh[m.rb as usize] = self.xbus as u8;
        }

        // ---- fY ----
        match m.fsy {
            fsy::NORM => match m.fy {
                fyn::EXIT_KERN => {
                    if cycle == 1 {
                        self.exit_kernel = true;
                    }
                }
                fyn::CLR_INT_ERR => {
                    self.mint = false;
                    self.ekerr = 0;
                }
                fyn::IB_DISP => {
                    if !page_cross_cancel {
                        if (self.ib_ptr != IbState::Full || self.mint) && !m.always_ibdisp {
                            if self.mint {
                                self.nia_mod |= if matches!(self.ib_ptr, IbState::Empty | IbState::Full) { 0x600 } else { 0x700 };
                            } else {
                                self.nia_mod |= if self.ib_ptr == IbState::Empty { 0x400 } else { 0x500 };
                            }
                            self.nia_type = NiaMod::IbRefillTrap;
                        } else {
                            self.nia_mod |= self.ib_front as u16;
                            self.nia_type = NiaMod::IbDispatch;
                            self.ib_front = self.ib[(self.ib_ptr as usize) & 1];
                            self.ib_ptr = self.ib_ptr.dec();
                        }
                    }
                }
                fyn::MESA_INT_RQ => self.mint = true,
                fyn::LOAD_IB => {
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
                fyn::CLR_DP_RQ => dev.wake &= !(1 << T_DISPLAY),
                fyn::CLR_IOP_RQ => {
                    // On the expanded CP this encoding is also Bank<- in
                    // the emulator and Kernel tasks; do not mistake the
                    // bank switch for an IOP request clear.
                    if !(self.banks > 1 && (task == T_EMU || task == T_KERNEL)) {
                        dev.wake &= !(1 << T_IOP);
                    }
                },
                fyn::CLR_REF_RQ => dev.wake &= !(1 << T_REFRESH),
                fyn::CLR_K_FLAGS => match dev.trident.as_mut() {
                    Some(t) => t.clr_kflags(&mut dev.wake),
                    None => dev.disk.clr_kflags(&mut dev.wake),
                },
                _ => {}
            },
            fsy::DISP_BR => {
                let b = match m.fy {
                    fyd::NEG_BR => self.alu.neg as u16,
                    fyd::ZERO_BR => self.alu.zero as u16,
                    fyd::NZERO_BR => !self.alu.zero as u16,
                    fyd::MESA_INT_BR => self.mint as u16,
                    fyd::PG_CARRY_BR => self.alu.pg_carry as u16,
                    fyd::CARRY_BR => self.alu.carry as u16,
                    fyd::XREF_BR => (self.xbus & 0x10) >> 4,
                    fyd::NIB_CARRY_BR => self.alu.nib_carry as u16,
                    fyd::X_DISP => self.xbus & 0xf,
                    fyd::Y_DISP => self.ybus & 0xf,
                    fyd::XC2NPC_DISP => (self.xbus & 0xc) | if cycle == 2 { 2 } else { 0 } | if self.pc16 { 0 } else { 1 },
                    fyd::YIO_DISP => (self.ybus & 0xc) | dev.eth.ether_disp(),
                    fyd::XWD_DISP => (self.xbus & 0x60) >> 5,
                    fyd::XH_DISP => ((self.xbus & 0x8000) >> 15) | ((self.xbus & 0x0800) >> 10),
                    fyd::XL_DISP => (self.xbus & 0x1) | ((self.xbus & 0x80) >> 6),
                    _ => (if self.alu.pg_carry ^ (m.afn & 1 == 1) { 2 } else { 0 }) | self.alu.overflow as u16,
                };
                self.nia_mod |= b;
            }
            fsy::IO_OUT => match m.fy {
                0x0 => self.write_iop_data(self.xbus as u8, &mut dev.wake),
                0x1 => self.write_iop_ctl(self.xbus as u8, &mut dev.wake),
                0x2 => match dev.trident.as_mut() {
                    Some(t) => t.set_kodata(self.xbus, &mut dev.wake),
                    None => dev.disk.set_kodata(self.xbus, dev.sched.now(), &mut dev.wake),
                },
                0x3 => match dev.trident.as_mut() {
                    Some(t) => t.set_kctl(self.xbus, &mut dev.wake),
                    None => dev.disk.set_kctl(self.xbus, dev.sched.now(), &mut dev.wake),
                },
                0x4 => dev.eth.eodata(self.xbus),
                0x5 => dev.eth.eictl(self.xbus, &mut dev.sched, &mut dev.wake),
                0x6 => dev.display.set_dctl_fifo(self.ybus),
                0x7 => dev.display.set_dctl(self.xbus, &mut dev.sched, &mut dev.wake, &mut dev.fb),
                0x8 => dev.display.border = self.ybus,
                0x9 => self.pctl(self.xbus, dev),
                0xa => dev.mem.set_mctl(self.ybus),
                0xc => dev.eth.eoctl(self.xbus, &mut dev.sched, &mut dev.wake),
                0xd => {
                    // KCmd: the Trident controller's tag and bus
                    if let Some(t) = dev.trident.as_mut() {
                        t.set_kcmd(self.xbus, &mut dev.wake, &dev.sched);
                    }
                }
                0xf => dev.lsep.podata(self.xbus),
                _ => {}
            },
            _ => {}
        }

        // ---- SU write ----
        let m = &self.ops[addr];
        if m.su_write {
            if m.fsz < 2 {
                self.u[self.stackp as usize] = self.ybus;
            } else if alt_uaddr {
                self.u[((m.ra << 4) | (last_y as u8 & 0xf)) as usize] = self.ybus;
            } else {
                self.u[m.uaddr as usize] = self.ybus;
            }
        }

        if invert_pc16 {
            self.pc16 = !self.pc16;
        }

        if m.load_stackp {
            self.stackp = (self.ybus & 0xf) as u8;
        }

        if m.stack_op {
            match m.stack_test {
                StackTest::None => {
                    if m.push {
                        if self.stackp == 0xf {
                            self.signal_error(ErrTrap::Stack);
                        }
                        self.stackp = (self.stackp + 1) & 0xf;
                    } else if m.double_pop {
                        if self.stackp < 2 {
                            self.signal_error(ErrTrap::Stack);
                        }
                        self.stackp = self.stackp.wrapping_sub(1) & 0xf;
                    } else if m.pop {
                        if self.stackp == 0 {
                            self.signal_error(ErrTrap::Stack);
                        }
                        self.stackp = self.stackp.wrapping_sub(1) & 0xf;
                    }
                }
                StackTest::Underflow => {
                    if self.stackp == 0 {
                        self.signal_error(ErrTrap::Stack);
                    }
                }
                StackTest::Overflow => {
                    if self.stackp == 0xf {
                        self.signal_error(ErrTrap::Stack);
                    }
                }
                StackTest::Underflow2 => {
                    if self.stackp < 2 {
                        self.signal_error(ErrTrap::Stack);
                    }
                }
            }
        }

        // ---- next address ----
        let m = &self.ops[addr];
        let mut nia_modifier = nia_modifier;
        if self.ekerr > 0 && nia_type == NiaMod::IbRefillTrap {
            nia_type = NiaMod::Normal;
            nia_modifier = 0;
        }
        if self.eb_count >= self.trace_after_eb && self.trace_left > 0 {
            self.trace_left -= 1;
            eprintln!("{} {:03x} c{} x={:04x} y={:04x} w={:02x} d={} p={}", task, self.tpc[task], cycle, self.xbus, self.ybus, dev.wake, dev.display.on as u8, dev.lsep.request() as u8);
        }
        let mut nia = m.inia;
        match nia_type {
            NiaMod::Normal => nia |= nia_modifier,
            NiaMod::IbDispatch => {
                nia = (nia & 0xf0f) | nia_modifier;
                self.ib_dispatched = true;
            }
            NiaMod::IbRefillTrap => nia = (nia & 0x0ff) | nia_modifier,
        }
        self.tpc[task] = nia;

        if m.link >= 0 {
            let l = m.link as usize;
            if nia & 0x10 == 0 {
                self.link[l] = (nia & 0xf) as u8;
            } else {
                self.nia_mod |= self.link[l] as u16;
            }
        }

        self.cycle = if cycle == 3 { 1 } else { cycle + 1 };
        if cycle == 3 {
            self.task_switch(dev);
        }
    }

    fn task_switch(&mut self, dev: &mut Devices) {
        self.click = (self.click + 1) % if self.extended_round { 10 } else { 5 };
        if self.exit_kernel || self.task != T_KERNEL {
            if self.exit_kernel {
                dev.wake &= !(1 << T_KERNEL);
                self.exit_kernel = false;
            }
            let want = match self.click % 5 {
                3 if self.click == 8 => T_DISK,
                0 | 3 => T_ETHER,
                1 => T_DISK,
                2 => T_IOP,
                _ => {
                    // The LSEP's request is OR'd with the display's; the
                    // display owns task 1 while it is on.
                    let lsep = !dev.display.on && dev.lsep.request();
                    if lsep {
                        dev.wake |= 1 << T_DISPLAY;
                    }
                    if dev.display.on || lsep {
                        T_DISPLAY
                    } else {
                        T_REFRESH
                    }
                }
            };
            self.do_task_switch(want, dev.wake);
        }
        if self.err_trap && self.task == T_EMU {
            self.err_trap_clicks = self.err_trap_clicks.saturating_sub(1);
            if self.err_trap_clicks == 0 {
                self.err_trap = false;
                self.tpc[self.task] = 0;
            }
        }
    }

    fn do_task_switch(&mut self, want: usize, wake: u8) {
        let next = if wake & (1 << T_KERNEL) != 0 {
            T_KERNEL
        } else if wake & (1 << want) != 0 {
            want
        } else {
            T_EMU
        };
        if next == self.task {
            return;
        }
        self.tc[self.task] = (self.nia_mod & 0xf) as u8;
        self.nia_mod = self.tc[next] as u16;
        self.task = next;
    }

    /// PCtl: bit 1 enables memory refresh (and the printer); the rest is
    /// the LSEP's.
    fn pctl(&mut self, v: u16, dev: &mut Devices) {
        self.refresh_enabled = v & 1 != 0;
        if self.refresh_enabled {
            dev.wake |= 1 << T_REFRESH;
        } else {
            dev.wake &= !(1 << T_REFRESH);
        }
        dev.lsep.set_pctl(v);
    }

    // ---------------------------------------------------------------------
    // IOP channel, CP side.

    fn read_iop_data(&mut self, wake: &mut u8) -> u8 {
        self.chan.in_latched = false;
        self.chan.out_int_req_n = false;
        self.update_iop_wakeup(wake);
        self.chan.to_cp
    }

    fn write_iop_data(&mut self, v: u8, wake: &mut u8) {
        self.chan.out_latched = true;
        self.chan.in_int_req_n = false;
        self.chan.to_iop = v;
        self.update_iop_wakeup(wake);
    }

    fn write_iop_ctl(&mut self, v: u8, wake: &mut u8) {
        self.chan.wake_mode = ((v & 2 != 0) as u8) << 1 | (v & 1);
        self.chan.cp_attn = v & 4 != 0;
        self.chan.emu_wake = v & 8 != 0;
        self.update_iop_wakeup(wake);
    }

    fn read_iop_status(&self) -> u8 {
        let c = &self.chan;
        (c.iop_req as u8)
            | if c.wake_mode & 1 == 0 { 0x2 } else { 0 }
            | if c.wake_mode & 2 == 0 { 0x4 } else { 0 }
            | if !c.cp_attn { 0x8 } else { 0 }
            | if !c.emu_wake { 0x10 } else { 0 }
            | if c.iop_attn { 0x20 } else { 0 }
    }

    pub fn update_iop_wakeup(&mut self, wake: &mut u8) {
        let req = match self.chan.wake_mode {
            3 => true,
            1 => self.chan.in_latched,
            2 => !self.chan.out_latched,
            _ => false,
        };
        self.chan.iop_req = req;
        if req {
            *wake |= 1 << T_IOP;
        } else {
            *wake &= !(1 << T_IOP);
        }
    }

    // ---------------------------------------------------------------------
    // IOP channel, IOP side (ports 0xEB-0xFF).

    pub fn iop_port_read(&mut self, port: u8, wake: &mut u8) -> u8 {
        match port {
            0xeb => {
                self.chan.out_latched = false;
                self.chan.in_int_req_n = true;
                self.update_iop_wakeup(wake);
                self.chan.to_iop
            }
            0xec => {
                let c = &self.chan;
                (c.dma_complete_n as u8)
                    | if !c.out_int_req_n { 0x2 } else { 0 }
                    | if !c.in_int_req_n { 0x4 } else { 0 }
                    | if !c.dma_in { 0x8 } else { 0 }
                    | if !c.dma_mode { 0x10 } else { 0 }
                    | if c.emu_wake { 0x40 } else { 0 }
                    | if !c.cp_attn { 0x80 } else { 0 }
            }
            0xf8..=0xfd => {
                let w = self.cs[self.cs_addr(6)];
                match port - 0xf8 {
                    0 => (w >> 40) as u8,
                    1 => (w >> 32) as u8,
                    2 => (w >> 24) as u8,
                    3 => (((w >> 12) & 0xf0) | ((w >> 8) & 0xf)) as u8,
                    4 => (((w >> 16) & 0xf0) | ((w >> 4) & 0xf)) as u8,
                    _ => (((w >> 8) & 0xf0) | (w & 0xf)) as u8,
                }
            }
            0xfe => {
                let a = self.chan.tpc_addr;
                !(((!(self.tc[a] as u32) << 4) | ((self.tpc[a] as u32 & 0xf00) >> 8)) as u8)
            }
            0xff => !(self.tpc[self.chan.tpc_addr] as u8),
            _ => 0,
        }
    }

    pub fn iop_port_write(&mut self, port: u8, v: u8, wake: &mut u8) {
        match port {
            0xeb => {
                self.eb_count += 1;
                if v == 0xc1 && self.trace_mp == 320 && std::env::var("DUNNOCK_CP_TRACE_320").is_ok() && self.trace_after_eb == u64::MAX {
                    self.trace_after_eb = self.eb_count;
                    self.trace_left = 200000;
                }
                self.dma_write(v, wake)
            }
            0xec => self.write_cp_ctl(v, wake),
            0xee => self.chan.dma_complete_n = false,
            0xf8..=0xfd => {
                let a = self.cs_addr(6);
                let val = (!v) as u64;
                let mut w = self.cs[a];
                w = match port - 0xf8 {
                    0 => (w & 0x00ff_ffff_ffff) | (val << 40),
                    1 => (w & 0xff00_ffff_ffff) | (val << 32),
                    2 => (w & 0xffff_00ff_ffff) | (val << 24),
                    3 => (w & 0xffff_fff0_f0ff) | (((val & 0xf0) >> 4) << 16) | ((val & 0xf) << 8),
                    4 => (w & 0xffff_ff0f_ff0f) | (((val & 0xf0) >> 4) << 20) | ((val & 0xf) << 4),
                    _ => (w & 0xffff_ffff_0ff0) | (((val & 0xf0) >> 4) << 12) | (val & 0xf),
                };
                self.cs[a] = w;
                self.ops[a] = MicroOp::decode(w);
            }
            0xfe => {
                self.chan.tpc_addr = (v >> 5) as usize;
                self.chan.tpc_temp = ((!v as u16) & 0x1f) << 7;
            }
            0xff => {
                self.tpc[self.chan.tpc_addr] = self.chan.tpc_temp | ((!v as u16) & 0x7f);
            }
            _ => {}
        }
    }

    /// IOP -> CP data byte (port write or DMA).
    pub fn dma_write(&mut self, v: u8, wake: &mut u8) {
        self.chan.out_int_req_n = true;
        self.chan.to_cp = v;
        self.chan.in_latched = true;
        self.update_iop_wakeup(wake);
    }

    /// CP -> IOP data byte via DMA.
    pub fn dma_read(&mut self, wake: &mut u8) -> u8 {
        self.iop_port_read(0xeb, wake)
    }

    pub fn dma_drq(&self) -> bool {
        if !self.chan.dma_mode {
            return false;
        }
        if self.chan.dma_in {
            self.chan.out_latched
        } else {
            !self.chan.in_latched
        }
    }

    fn write_cp_ctl(&mut self, v: u8, wake: &mut u8) {
        let old_wait = self.chan.iop_wait;
        self.chan.iop_wait = v & 0x80 == 0;
        self.chan.sw_taddr = v & 0x40 == 0;
        self.chan.iop_attn = v & 0x20 != 0;
        self.chan.dma_mode = v & 0x10 != 0;
        self.chan.dma_in = v & 0x08 != 0;
        if old_wait != self.chan.iop_wait {
            *wake = 1 << T_KERNEL;
            self.err_trap = false;
            self.err_trap_clicks = 0;
            // IOPWait asks for the Kernel task and overrides an ExitKernel,
            // so the CP always starts again with the Kernel, in cycle 1.
            self.exit_kernel = false;
            if self.held_by_iop() {
                self.do_task_switch(T_KERNEL, *wake);
            }
        }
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
mod tests {
    use super::*;
    use crate::machine::dandelion::{ethernet::Ethernet, iopdev::TodClock, memory::Memory};

    fn devices() -> Devices {
        Devices::new(Memory::new(128), vec![0; 0x2000], 0, Ethernet::new(crate::host::net::open_link("none", [0; 6])), TodClock::new(None))
    }

    /// `Bank _ Ybus _ R0` (R0 through the ALU, fY-Norm 0D = Bank_), next
    /// address 010.
    fn load_bank_r0() -> u64 {
        (0x4u64 << 37) | (1 << 32) | (1 << 26) | (0x8 << 20) | ((fyn::CLR_IOP_RQ as u64) << 16) | (0x8 << 12) | 0x010
    }

    fn put(cp: &mut DlionCp, a: usize, w: u64) {
        cp.cs[a] = w;
        cp.ops[a] = MicroOp::decode(w);
    }

    #[test]
    fn bank_register_selects_the_emulators_control_store() {
        let mut dev = devices();
        let mut cp = DlionCp::new();
        cp.banks = 4;
        put(&mut cp, 0x000, load_bank_r0());
        cp.task = T_EMU;
        cp.tpc[T_EMU] = 0;
        cp.alu.r[0] = 2;
        cp.chan.iop_wait = false;
        cp.step(&mut dev);
        // Two more instructions come from the old bank, then the new one.
        put(&mut cp, 0x010, 0x011);
        put(&mut cp, 0x011, 0x012);
        cp.step(&mut dev);
        cp.step(&mut dev);
        assert_eq!(cp.bank, 0, "pipeline delay");
        assert_eq!(cp.tpc[T_EMU], 0x012);
        cp.step(&mut dev);
        assert_eq!(cp.bank, 2);
        cp.tpc[T_EMU] = 0x010;
        assert_eq!(cp.cs_addr(T_EMU), 0x2010, "the emulator runs from bank 2");
        assert_eq!(cp.cs_addr(T_DISK), cp.tpc[T_DISK] as usize, "I/O tasks run from bank 0");
        assert_eq!(cp.cs_addr(T_KERNEL), cp.tpc[T_KERNEL] as usize, "the Kernel runs from bank 0");

        // The IOP writes the control store through task 6's TPC, in the bank
        // the Kernel selected.
        cp.tpc[6] = 0x123;
        cp.iop_port_write(0xf8, !0xab, &mut dev.wake);
        assert_eq!(cp.cs[0x2123] >> 40, 0xab);
        assert_eq!(cp.cs[0x0123], 0);
    }

    #[test]
    fn standard_cp_ignores_bank() {
        let mut dev = devices();
        let mut cp = DlionCp::new();
        put(&mut cp, 0x000, load_bank_r0());
        cp.task = T_EMU;
        cp.tpc[T_EMU] = 0;
        cp.alu.r[0] = 2;
        cp.chan.iop_wait = false;
        cp.step(&mut dev);
        assert_eq!(cp.bank, 0);
        assert_eq!(cp.cs_addr(T_EMU), 0x010);
    }

    /// Boot diagnostic 0314 stops the CP in the middle of a click, loads new
    /// microcode and counts on it starting in cycle 1.
    #[test]
    fn microcode_the_iop_starts_begins_with_the_kernel_in_cycle_1() {
        const HOLD: u8 = 0x00;
        const RUN: u8 = 0x80;
        for steps in 0..3 {
            let mut dev = devices();
            let mut cp = DlionCp::new();
            cp.task = T_EMU;
            cp.iop_port_write(0xec, RUN, &mut dev.wake);
            dev.wake = 0;
            for _ in 0..steps {
                cp.step(&mut dev);
            }
            assert_eq!(cp.task, T_EMU);
            cp.iop_port_write(0xec, HOLD, &mut dev.wake);
            for _ in 0..6 {
                cp.step(&mut dev);
            }
            assert!(cp.held_by_iop());
            cp.iop_port_write(0xec, RUN, &mut dev.wake);
            assert_eq!((cp.task, cp.cycle), (T_KERNEL, 1), "held after {steps} steps");
        }
    }
}
