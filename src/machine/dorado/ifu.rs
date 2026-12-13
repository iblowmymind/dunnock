//! Dorado Instruction Fetch Unit (HM "Instruction Fetch Unit";
//! docs/dorado/spec-memory-ifu.md section 13).
//!
//! The IFU decodes the next opcode when the processor asks for it at an
//! IFUJump, reading code bytes through the cache from BR 31 + PC/2. A word
//! that misses makes the IFU NotReady for the storage latency; the restart
//! after PCF← takes 5 cycles (6 for a 2-byte opcode at an odd byte or a
//! 3-byte opcode), and a jump opcode adds a 3-cycle bubble.

use super::mem::{Memory, Ref};

#[derive(Clone, Copy, Debug, Default)]
pub struct Decoded {
    pub pc: u16,
    pub op: u8,
    pub ifaddr: u16,
    pub length: u8,
    pub sign: bool,
    pub packed: bool,
    pub rbase: u8,
    pub memb: u8,
    pub n: u8,
    pub kind: Kind,
    pub alpha: u8,
    pub beta: u8,
    pub fault: bool,
    pub next_pc: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Regular,
    Pause,
    Jump,
}

pub enum Dispatch {
    /// A normal dispatch to IFaddr (TNIA[4:13]).
    Op(Decoded),
    /// A trap: TNIA = (3-InsSet)<<6 | base; the decoded opcode (if any)
    /// supplies RBase/MemBase/PCX.
    Trap(u16, Option<Decoded>),
}

pub struct Ifu {
    pub ifum_lh: Vec<u16>,
    pub ifum_rh: Vec<u16>,
    pub insset: u8,
    pub brkins: u8,
    pub brk_pending: bool,
    /// Byte PC of the next opcode, if the IFU is running.
    pub pc: Option<u16>,
    pub pcx: u16,
    pub not_ready_until: u64,
    pub want_resched: bool,
    pub resched_pending: bool,
    /// The opcode being executed: its ←Id sequence.
    ids: [u16; 4],
    nids: usize,
    idpos: usize,
    id_len: u16,
    pub idcnt: u8,
    pub test: u16,
    /// Cycle of the last IFUJump that dispatched (for Reschedule timing).
    last_dispatch: u64,
}

impl Default for Ifu {
    fn default() -> Self {
        Ifu {
            ifum_lh: vec![0; 1024],
            ifum_rh: vec![0; 1024],
            insset: 0,
            brkins: 0,
            brk_pending: false,
            pc: None,
            pcx: 0,
            not_ready_until: 0,
            want_resched: false,
            resched_pending: false,
            ids: [0; 4],
            nids: 0,
            idpos: 0,
            id_len: 1,
            idcnt: 0,
            test: 1,
            last_dispatch: 0,
        }
    }
}

impl Ifu {
    pub fn reset(&mut self) {
        self.pc = None;
        self.brk_pending = false;
        self.test = 1;
    }

    pub fn pcf(&mut self, b: u16, now: u64) {
        self.pc = Some(b);
        self.not_ready_until = now + 5;
    }

    fn byte(&self, mem: &mut Memory, pc: u16, now: u64, fault: &mut bool, miss: &mut u64) -> u8 {
        let va = mem.va(31, (pc >> 1) as u32);
        let (o, w) = mem.reference(Ref::Ifu, va, 0, 0, 0, 0, now);
        if o.fault {
            // A map fault is reported at the dispatch (the fault trap); no
            // munch will arrive to wait for, and a retry would miss again.
            *fault = true;
        } else if o.ready > now + 1 {
            *miss = (*miss).max(o.ready);
        }
        let high_first = self.insset < 2;
        if (pc & 1 == 0) == high_first {
            (w >> 8) as u8
        } else {
            w as u8
        }
    }

    /// Decode the opcode at `pc`. Returns the decode and the cycle at which
    /// its bytes are all in the IFU.
    fn decode(&mut self, mem: &mut Memory, pc: u16, now: u64) -> (Decoded, u64) {
        let mut fault = false;
        let mut ready = now;
        let mut op = self.byte(mem, pc, now, &mut fault, &mut ready);
        // BrkIns replaces the first opcode actually loaded into J (HM 4084-4091);
        // `dispatch` clears brk_pending only once the opcode is taken.
        if self.brk_pending {
            op = self.brkins;
        }
        let idx = ((self.insset as usize) << 8) | op as usize;
        let lh = self.ifum_lh[idx];
        let rh = self.ifum_rh[idx];
        let lenc = (rh >> 10) & 3;
        let length = match lenc {
            2 => 1,
            1 => 2,
            _ => 3,
        };
        let kind = match ((rh >> 5) & 1, (rh >> 4) & 1) {
            (0, _) => Kind::Pause,
            (1, 0) => Kind::Jump,
            _ => Kind::Regular,
        };
        let mut d = Decoded {
            pc,
            op,
            ifaddr: !lh & 0x3FF,
            length,
            sign: rh & 0x8000 != 0,
            packed: lh & 0x400 != 0,
            rbase: (((rh >> 9) & 1) ^ 1) as u8,
            memb: ((rh >> 6) & 7) as u8,
            n: (rh & 15) as u8,
            kind,
            ..Default::default()
        };
        if length >= 2 {
            d.alpha = self.byte(mem, pc.wrapping_add(1), now, &mut fault, &mut ready);
        }
        if length >= 3 {
            d.beta = self.byte(mem, pc.wrapping_add(2), now, &mut fault, &mut ready);
        }
        d.fault = fault;
        d.next_pc = match kind {
            Kind::Pause => None,
            Kind::Regular => Some(pc.wrapping_add(length as u16)),
            Kind::Jump => {
                let disp: i16 = if length == 1 {
                    let v = ((d.sign as i16) << 5) | ((d.packed as i16) << 4) | d.n as i16;
                    (v << 10) >> 10
                } else if d.sign {
                    d.alpha as i8 as i16
                } else {
                    d.alpha as i16
                };
                Some(pc.wrapping_add(disp as u16))
            }
        };
        // Restart latency: an odd-byte 2-byte opcode or any 3-byte opcode
        // needs one more cycle after PCF←.
        let extra = if (length == 2 && pc & 1 == 1) || length == 3 { 1 } else { 0 };
        (d, ready.max(self.not_ready_until + extra))
    }

    fn trap_base(&self, base: u16) -> u16 {
        ((3 - self.insset as u16) << 6) | base
    }

    /// An IFUJump. `bc` = an FF branch condition was true (no advance).
    pub fn dispatch(&mut self, mem: &mut Memory, now: u64, bc: bool) -> Dispatch {
        let Some(pc) = self.pc else {
            return Dispatch::Trap(self.trap_base(0o34), None);
        };
        let (d, ready) = self.decode(mem, pc, now);
        if now < ready {
            return Dispatch::Trap(self.trap_base(0o34), None);
        }
        self.brk_pending = false;
        if self.resched_pending {
            self.pcx = d.pc;
            return Dispatch::Trap(self.trap_base(0o14), Some(d));
        }
        if d.fault {
            self.pcx = d.pc;
            return Dispatch::Trap(self.trap_base(0o00), Some(d));
        }
        if self.want_resched && now > self.last_dispatch + 1 {
            self.resched_pending = true;
        }
        self.last_dispatch = now;
        if !bc {
            self.pcx = d.pc;
            self.ids = [0; 4];
            self.nids = 0;
            if d.kind != Kind::Jump {
                if d.n != 15 {
                    self.ids[self.nids] = d.n as u16;
                    self.nids += 1;
                }
                if d.length >= 2 {
                    if d.packed {
                        self.ids[self.nids] = (d.alpha >> 4) as u16;
                        self.ids[self.nids + 1] = (d.alpha & 15) as u16;
                        self.nids += 2;
                    } else {
                        self.ids[self.nids] = if d.sign { d.alpha as i8 as i16 as u16 } else { d.alpha as u16 };
                        self.nids += 1;
                    }
                }
                if d.length == 3 {
                    self.ids[self.nids] = d.beta as u16;
                    self.nids += 1;
                }
            }
            self.idpos = 0;
            self.idcnt = 0;
            self.id_len = d.length as u16;
            self.pc = d.next_pc;
            if d.kind == Kind::Jump {
                self.not_ready_until = now + 3;
            }
        }
        Dispatch::Op(d)
    }

    /// The current Id value (without taking it).
    pub fn id(&self) -> u16 {
        if self.idpos < self.nids {
            self.ids[self.idpos]
        } else {
            self.id_len
        }
    }

    /// Take Id (advance the operand sequence).
    pub fn take_id(&mut self) -> u16 {
        let v = self.id();
        if self.idpos < self.nids {
            self.idpos += 1;
        }
        self.idcnt = (self.idcnt + 1) & 7;
        v
    }

    pub fn ifum_addr(&self) -> usize {
        ((self.insset as usize) << 8) | self.brkins as usize
    }

    /// B←IFUMLH' value.
    pub fn read_lh(&self) -> u16 {
        !(((self.idcnt as u16) << 13) | ((self.insset as u16) << 11) | (self.ifum_lh[self.ifum_addr()] & 0x7FF))
    }

    pub fn read_rh(&self) -> u16 {
        !self.ifum_rh[self.ifum_addr()]
    }
}
