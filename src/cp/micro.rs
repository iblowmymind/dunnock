//! Decoding of the 48-bit Dandelion/Daybreak microinstruction.
//!
//! Field layout (bit 47 = MSB):
//! ```text
//!  47-44 rA   43-40 rB   39-37 aS   36-34 aF   33-32 aD   31 ep   30 Cin
//!  29 enSU    28 mem     27-26 fS(Y) 25-24 fS(Z)  23-20 fX  19-16 fY
//!  15-12 fZ   11-0 INIA
//! ```
//! Everything that can be derived from the word alone is precomputed here so
//! the execution loops stay lean.

/// ALU source operand pairs (R,S).
pub mod src {
    pub const AQ: u8 = 0;
    pub const AB: u8 = 1;
    pub const ZQ: u8 = 2;
    pub const ZB: u8 = 3;
    pub const ZA: u8 = 4;
    pub const DA: u8 = 5;
    pub const DQ: u8 = 6;
    pub const D0: u8 = 7;
}

/// ALU functions.
pub mod func {
    pub const R_PLUS_S: u8 = 0;
    pub const S_MINUS_R: u8 = 1;
    pub const R_MINUS_S: u8 = 2;
    pub const R_OR_S: u8 = 3;
    pub const R_AND_S: u8 = 4;
    pub const NOT_R_AND_S: u8 = 5;
    pub const R_XOR_S: u8 = 6;
    pub const NOT_R_XOR_S: u8 = 7;
}

/// fS(Y) selector.
pub mod fsy {
    pub const DISP_BR: u8 = 0;
    pub const NORM: u8 = 1;
    pub const IO_OUT: u8 = 2;
    pub const BYTE: u8 = 3;
}

/// fS(Z) selector.
pub mod fsz {
    pub const NORM: u8 = 0;
    pub const NIBBLE: u8 = 1;
    pub const UADDR: u8 = 2;
    pub const IOX_IN: u8 = 3;
}

/// fX functions.
pub mod fx {
    pub const NOOP: u8 = 0x8;
    pub const LOAD_RH: u8 = 0x9;
    pub const SHIFT: u8 = 0xa;
    pub const CYCLE: u8 = 0xb;
    pub const CIN_PC16: u8 = 0xc;
    pub const LOAD_MAP: u8 = 0xd;
    pub const POP: u8 = 0xe;
    pub const PUSH: u8 = 0xf;
}

/// fY functions when fS(Y) = Norm (DLion naming; Daybreak reassigns several).
pub mod fyn {
    pub const EXIT_KERN: u8 = 0x0;
    pub const ENTER_KERN: u8 = 0x1;
    pub const CLR_INT_ERR: u8 = 0x2;
    pub const IB_DISP: u8 = 0x3;
    pub const MESA_INT_RQ: u8 = 0x4;
    pub const LOAD_STACKP: u8 = 0x5;
    pub const LOAD_IB: u8 = 0x6;
    pub const CYCLE: u8 = 0x7;
    pub const NOOP: u8 = 0x8;
    pub const LOAD_MAP: u8 = 0x9;
    pub const REFRESH: u8 = 0xa;
    pub const PUSH: u8 = 0xb;
    pub const CLR_DP_RQ: u8 = 0xc;
    pub const CLR_IOP_RQ: u8 = 0xd;
    pub const CLR_REF_RQ: u8 = 0xe;
    pub const CLR_K_FLAGS: u8 = 0xf;
}

/// fY functions when fS(Y) = DispBr.
pub mod fyd {
    pub const NEG_BR: u8 = 0x0;
    pub const ZERO_BR: u8 = 0x1;
    pub const NZERO_BR: u8 = 0x2;
    pub const MESA_INT_BR: u8 = 0x3;
    pub const PG_CARRY_BR: u8 = 0x4;
    pub const CARRY_BR: u8 = 0x5;
    pub const XREF_BR: u8 = 0x6;
    pub const NIB_CARRY_BR: u8 = 0x7;
    pub const X_DISP: u8 = 0x8;
    pub const Y_DISP: u8 = 0x9;
    pub const XC2NPC_DISP: u8 = 0xa;
    pub const YIO_DISP: u8 = 0xb;
    pub const XWD_DISP: u8 = 0xc;
    pub const XH_DISP: u8 = 0xd;
    pub const XL_DISP: u8 = 0xe;
    pub const PG_CR_OV_DISP: u8 = 0xf;
}

/// fZ functions when fS(Z) = Norm.
pub mod fzn {
    pub const REFRESH: u8 = 0x0;
    pub const LOAD_IBPTR1: u8 = 0x1;
    pub const LOAD_IBPTR0: u8 = 0x2;
    pub const CIN_PC16: u8 = 0x3;
    pub const LOAD_BANK: u8 = 0x4;
    pub const POP: u8 = 0x5;
    pub const PUSH: u8 = 0x6;
    pub const ALT_UADDR: u8 = 0x7;
    pub const LROT0: u8 = 0xc;
    pub const LROT12: u8 = 0xd;
    pub const LROT8: u8 = 0xe;
    pub const LROT4: u8 = 0xf;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StackTest {
    #[default]
    None,
    /// fXpop + push: no net motion, trap if stackP = 0.
    Underflow,
    /// push + fZpop: no net motion, trap if stackP = 15.
    Overflow,
    /// fXpop + fZpop + push: no net motion, trap if stackP < 2.
    Underflow2,
}

/// A decoded microinstruction.
#[derive(Clone, Copy, Debug, Default)]
pub struct MicroOp {
    pub word: u64,
    pub ra: u8,
    pub rb: u8,
    pub asrc: u8,
    pub afn: u8,
    pub ad: u8,
    pub cin: bool,
    pub ensu: bool,
    pub mem: bool,
    pub fsy: u8,
    pub fsz: u8,
    pub fx: u8,
    pub fy: u8,
    pub fz: u8,
    pub inia: u16,

    // Derived.
    pub cycle: bool,
    pub shift: bool,
    /// aD | (shift ? 4 : 0): the 2901 destination code.
    pub dest: u8,
    pub su_read: bool,
    pub su_write: bool,
    pub load_map: bool,
    pub a_bypass: bool,
    pub load_stackp: bool,
    pub load_ib: bool,
    pub load_ibptr1: bool,
    pub always_ibdisp: bool,
    pub uaddr: u8,
    /// Byte or nibble constant placed on the X bus (0 when none).
    pub konst: u16,
    /// Link register addressed by fX (0..7) or -1.
    pub link: i8,
    pub mar_map_mdr: bool,
    pub late_lrot: bool,
    pub fx_pop: bool,
    pub fz_pop: bool,
    pub pop: bool,
    pub push: bool,
    pub double_pop: bool,
    pub stack_op: bool,
    pub stack_test: StackTest,
    /// ALU needs the X bus (D operand).
    pub uses_d: bool,
}

impl MicroOp {
    pub fn decode(word: u64) -> MicroOp {
        let f = |shift: u32, mask: u64| ((word >> shift) & mask) as u8;
        let mut m = MicroOp {
            word,
            ra: f(44, 0xf),
            rb: f(40, 0xf),
            asrc: f(37, 0x7),
            afn: f(34, 0x7),
            ad: f(32, 0x3),
            cin: (word >> 30) & 1 != 0,
            ensu: (word >> 29) & 1 != 0,
            mem: (word >> 28) & 1 != 0,
            fsy: f(26, 0x3),
            fsz: f(24, 0x3),
            fx: f(20, 0xf),
            fy: f(16, 0xf),
            fz: f(12, 0xf),
            inia: (word & 0xfff) as u16,
            ..Default::default()
        };
        let ynorm = m.fsy == fsy::NORM;
        let znorm = m.fsz == fsz::NORM;
        m.cycle = m.fx == fx::CYCLE || (ynorm && m.fy == fyn::CYCLE);
        m.shift = m.fx == fx::SHIFT || m.cycle;
        m.dest = m.ad | if m.shift { 4 } else { 0 };
        m.uses_d = matches!(m.asrc, src::D0 | src::DA | src::DQ);
        m.su_read = m.ensu && !m.cin;
        m.su_write = m.ensu && m.cin;
        m.load_map = m.fx == fx::LOAD_MAP || (ynorm && m.fy == fyn::LOAD_MAP);
        m.a_bypass = m.dest == 2;
        m.load_stackp = ynorm && m.fy == fyn::LOAD_STACKP;
        m.load_ibptr1 = znorm && m.fz == fzn::LOAD_IBPTR1;
        m.always_ibdisp = ynorm && m.fy == fyn::IB_DISP && m.load_ibptr1;
        m.load_ib = ynorm && m.fy == fyn::LOAD_IB;
        m.uaddr = (m.ra << 4) | m.fz;
        m.link = if m.fx < 8 { m.fx as i8 } else { -1 };
        m.mar_map_mdr = m.mem || m.load_map;
        m.late_lrot = !m.a_bypass && znorm;
        m.konst = if m.fsy == fsy::BYTE {
            ((m.fy as u16) << 4) | m.fz as u16
        } else if m.fsz == fsz::NIBBLE {
            m.fz as u16
        } else {
            0
        };
        m.fx_pop = m.fx == fx::POP;
        m.fz_pop = znorm && m.fz == fzn::POP;
        m.pop = m.fx_pop || m.fz_pop;
        m.double_pop = m.fx_pop && m.fz_pop;
        m.push = m.fx == fx::PUSH || (ynorm && m.fy == fyn::PUSH) || (znorm && m.fz == fzn::PUSH);
        m.stack_op = m.pop || m.push;
        m.stack_test = if m.fx_pop && m.fz_pop && m.push {
            StackTest::Underflow2
        } else if m.push && m.fz_pop {
            StackTest::Overflow
        } else if m.fx_pop && m.push {
            StackTest::Underflow
        } else {
            StackTest::None
        };
        m
    }

    /// A terse disassembly for traces and the debugger.
    pub fn disasm(&self) -> String {
        const SRC: [&str; 8] = ["A,Q", "A,B", "0,Q", "0,B", "0,A", "D,A", "D,Q", "D,0"];
        const FN: [&str; 8] = ["R+S", "S-R", "R-S", "R|S", "R&S", "~R&S", "R^S", "~(R^S)"];
        let mut s = format!(
            "rA={:x} rB={:x} {} {} aD={}{}{}{}{} fS={}{} fX={:x} fY={:x} fZ={:x} INIA={:03x}",
            self.ra,
            self.rb,
            SRC[self.asrc as usize],
            FN[self.afn as usize],
            self.ad,
            if self.cin { " Cin" } else { "" },
            if self.ensu { " SU" } else { "" },
            if self.mem { " mem" } else { "" },
            if self.shift { if self.cycle { " cyc" } else { " sh" } } else { "" },
            self.fsy,
            self.fsz,
            self.fx,
            self.fy,
            self.fz,
            self.inia
        );
        if self.konst != 0 {
            s.push_str(&format!(" K={:02x}", self.konst));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fields() {
        let w: u64 = 0xA5_6B_C3_D7_E9_F1;
        let m = MicroOp::decode(w);
        assert_eq!(m.ra, 0xA);
        assert_eq!(m.rb, 0x5);
        assert_eq!(m.inia, 0x9F1);
        assert_eq!(m.fz, 0xE);
        assert_eq!(m.fy, 0x7);
        assert_eq!(m.fx, 0xD);
    }
}
