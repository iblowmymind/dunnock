//! The CP's four cascaded AMD 2901 bit-slices, modelled as one 16-bit ALU with
//! its register file (R0-R15) and Q register.

use super::micro::{func, src, MicroOp};

#[derive(Clone, Debug, Default)]
pub struct Alu {
    pub r: [u16; 16],
    pub q: u16,
    pub zero: bool,
    pub neg: bool,
    pub nib_carry: bool,
    pub pg_carry: bool,
    pub carry: bool,
    pub overflow: bool,
    /// Y output of the last operation.
    pub y: u16,
}

/// Carry out of a 4-bit slice performing OR (2901 data sheet: P/G for logic ops).
#[inline]
fn carry_or(r: u32, s: u32, cin: bool) -> bool {
    ((r | s) & 0xf) != 0xf || cin
}

#[inline]
fn pg(r: u32, s: u32) -> ([u32; 4], [u32; 4]) {
    let p = r | s;
    let g = r & s;
    ([p & 1, (p >> 1) & 1, (p >> 2) & 1, (p >> 3) & 1], [g & 1, (g >> 1) & 1, (g >> 2) & 1, (g >> 3) & 1])
}

/// Carry out of a 4-bit slice performing (NOT R) XOR S, per the 2901 data sheet.
fn carry_not_xor(r: u32, s: u32, cin: bool) -> bool {
    let (p, g) = pg(r & 0xf, s & 0xf);
    let c = cin as u32;
    let c4 = !(g[3] | (p[3] & g[2]) | (p[3] & p[2] & g[1]) | (p[3] & p[2] & p[1] & p[0] & (g[0] | (!c & 1)))) & 1;
    c4 != 0
}

fn overflow_not_xor(r: u32, s: u32, cin: bool) -> bool {
    let (p, g) = pg(r & 0xf, s & 0xf);
    let n = |x: u32| (!x) & 1;
    let c = cin as u32;
    let a = n(p[2]) | (n(g[2]) & n(p[1])) | (n(g[2]) & n(g[1]) & n(p[0])) | (n(g[2]) & n(g[1]) & n(g[0]) & c);
    let b = n(p[3])
        | (n(g[3]) & n(p[2]))
        | (n(g[3]) & n(g[2]) & n(p[1]))
        | (n(g[3]) & n(g[2]) & n(g[1]) & n(p[0]))
        | (n(g[3]) & n(g[2]) & n(g[1]) & n(g[0]) & c);
    ((a ^ b) & 1) != 0
}

impl Alu {
    /// The R and S operands `m` selects, with D input `d`.
    pub fn sources(&self, m: &MicroOp, d: u16) -> (u32, u32) {
        let ra = self.r[m.ra as usize] as u32;
        let rb = self.r[m.rb as usize] as u32;
        let q = self.q as u32;
        let d = d as u32;
        match m.asrc {
            src::AQ => (ra, q),
            src::AB => (ra, rb),
            src::ZQ => (0, q),
            src::ZB => (0, rb),
            src::ZA => (0, ra),
            src::DA => (d, ra),
            src::DQ => (d, q),
            _ => (d, 0),
        }
    }

    /// The Daybreak's MAR<-: its upper slices run the forced function aF|3
    /// as on the Dandelion, so the carry and overflow seen by the next
    /// branch come from them, fed by the low byte's page carry.  (The
    /// address itself is formed by the processor.)  `r`, `s` are the
    /// operands from `sources` before the instruction ran.
    pub fn splice_flags(&mut self, m: &MicroOp, r: u32, s: u32) {
        if m.afn | 3 == func::R_OR_S {
            let mid = carry_or(r >> 8, s >> 8, self.pg_carry);
            self.carry = carry_or(r >> 12, s >> 12, mid);
            self.overflow = self.carry;
        } else {
            let mid = carry_not_xor(r >> 8, s >> 8, self.pg_carry);
            self.carry = carry_not_xor(r >> 12, s >> 12, mid);
            self.overflow = overflow_not_xor(r >> 12, s >> 12, mid);
        }
    }

    /// Run the ALU for microinstruction `m` with D input `d`.
    ///
    /// `mar_splice` selects the DLion's MAR<- behaviour: the upper byte of F is
    /// forced to R[rB] (or its complement) because the high slices compute
    /// with sources 0,B and function aF|3 during a MAR<- (HW ref p.25).
    #[inline]
    pub fn exec(&mut self, m: &MicroOp, d: u16, cin: bool, mar_splice: bool) -> u16 {
        let ra = self.r[m.ra as usize] as u32;
        let rb = self.r[m.rb as usize] as u32;
        let q = self.q as u32;
        let d = d as u32;
        let (r, s) = match m.asrc {
            src::AQ => (ra, q),
            src::AB => (ra, rb),
            src::ZQ => (0, q),
            src::ZB => (0, rb),
            src::ZA => (0, ra),
            src::DA => (d, ra),
            src::DQ => (d, q),
            _ => (d, 0),
        };
        let c = cin as u32;
        let mut f: u32;
        match m.afn {
            func::R_PLUS_S | func::S_MINUS_R | func::R_MINUS_S => {
                let (a, b) = match m.afn {
                    func::R_PLUS_S => (r, s),
                    func::S_MINUS_R => ((!r) & 0xffff, s),
                    _ => (r, (!s) & 0xffff),
                };
                f = a + b + c;
                self.carry = f > 0xffff;
                self.nib_carry = (a & 0xf) + (b & 0xf) + c > 0xf;
                self.pg_carry = (a & 0xff) + (b & 0xff) + c > 0xff;
                let sum = f & 0xffff;
                self.overflow = ((a ^ sum) & (b ^ sum) & 0x8000) != 0;
            }
            func::R_OR_S => {
                f = r | s;
                self.nib_carry = carry_or(r, s, cin);
                self.pg_carry = carry_or(r >> 4, s >> 4, self.nib_carry);
                self.carry = false;
                self.overflow = false;
            }
            func::R_AND_S => {
                f = r & s;
                self.clear_carries();
            }
            func::NOT_R_AND_S => {
                f = (!r) & s;
                self.clear_carries();
            }
            func::R_XOR_S => {
                f = r ^ s;
                self.clear_carries();
            }
            _ => {
                f = (!r) ^ s;
                self.clear_carries();
            }
        }
        f &= 0xffff;

        if mar_splice {
            if m.afn | 3 == func::R_OR_S {
                f = (f & 0xff) | (rb & 0xff00);
                let mid = carry_or(r >> 8, s >> 8, self.pg_carry);
                self.carry = carry_or(r >> 12, s >> 12, mid);
                self.overflow = self.carry;
            } else {
                f = (f & 0xff) | ((!rb) & 0xff00);
                let mid = carry_not_xor(r >> 8, s >> 8, self.pg_carry);
                self.carry = carry_not_xor(r >> 12, s >> 12, mid);
                self.overflow = overflow_not_xor(r >> 12, s >> 12, mid);
            }
        }

        self.zero = f == 0;
        self.neg = f & 0x8000 != 0;
        let rbi = m.rb as usize;
        let y;
        match m.dest {
            0 => {
                self.q = f as u16;
                y = f as u16;
            }
            1 => y = f as u16,
            2 => {
                y = ra as u16;
                self.r[rbi] = f as u16;
            }
            3 => {
                self.r[rbi] = f as u16;
                y = f as u16;
            }
            4 => {
                // Double-word right shift (cycle) / arithmetic right shift.
                y = f as u16;
                self.q = (self.q >> 1) | ((((!f) & 1) as u16) << 15);
                let top = if m.cycle { cin } else { self.carry };
                self.r[rbi] = ((f >> 1) as u16) | if top { 0x8000 } else { 0 };
            }
            5 => {
                y = f as u16;
                let top = if m.cycle { f & 1 != 0 } else { cin };
                self.r[rbi] = ((f >> 1) as u16) | if top { 0x8000 } else { 0 };
            }
            6 => {
                // Double-word left shift.
                y = f as u16;
                let nf = ((f << 1) as u16) | (self.q >> 15);
                self.q = (self.q << 1) | (1 - c) as u16;
                self.r[rbi] = nf;
            }
            _ => {
                y = f as u16;
                let low = if m.cycle { (f >> 15) & 1 } else { c };
                self.r[rbi] = ((f << 1) as u16) | low as u16;
            }
        }
        self.y = y;
        y
    }

    #[inline]
    fn clear_carries(&mut self) {
        self.nib_carry = false;
        self.pg_carry = false;
        self.carry = false;
        self.overflow = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cp::micro::MicroOp;

    fn op(asrc: u64, afn: u64, ad: u64, cin: bool) -> MicroOp {
        let w = (0u64 << 44) | (1u64 << 40) | (asrc << 37) | (afn << 34) | (ad << 32) | ((cin as u64) << 30) | (0x8 << 20) | (0x8 << 16) | (1 << 26);
        MicroOp::decode(w)
    }

    #[test]
    fn add_and_flags() {
        let mut a = Alu::default();
        a.r[0] = 0x7fff;
        a.r[1] = 0x0001;
        let m = op(src::AB as u64, func::R_PLUS_S as u64, 3, false);
        assert_eq!(a.exec(&m, 0, false, false), 0x8000);
        assert!(a.overflow && a.neg && !a.carry && a.nib_carry && a.pg_carry);
        assert_eq!(a.r[1], 0x8000);
    }

    #[test]
    fn subtract_borrow() {
        let mut a = Alu::default();
        a.r[0] = 5;
        a.r[1] = 3;
        // R - S with Cin=1 = 5 - 3
        let m = op(src::AB as u64, func::R_MINUS_S as u64, 1, true);
        assert_eq!(a.exec(&m, 0, true, false), 2);
        assert!(a.carry);
    }
}
