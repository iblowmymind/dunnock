//! Intel 8259A programmable interrupt controller.
//!
//! The Dove IOP has three external 8259As -- master at 0x00/0x02, slave at
//! 0x10/0x12 (cascaded on master IR5), options at 0x60/0x62 -- plus the
//! 80186's internal controller in iRMX mode on master IR6 (IOP-TR §3.2).
//! Even port (A0=0) is the command port, odd port (A0=1) the data port.
//!
//! Modelled as Doovke does: ICW1-4 initialisation, OCW1 (IMR), OCW2 specific
//! and non-specific EOI, OCW3 IRR/ISR read select, fixed priority (IR0
//! highest), auto-EOI from ICW4, and the INTA vector `base + line`.
//!
//! Deliberate choices carried over from the reference:
//! * `raise_irq` sets the IRR bit and `lower_irq` clears it regardless of the
//!   ICW1 LTIM (edge/level) setting; the board glue performs edge detection
//!   itself.  [`I8259::set_irq_line`] packages that glue: in edge mode it
//!   raises only on a rising edge, in level mode whenever the line is high,
//!   and it always lowers on a low line.
//! * Rotation commands (OCW2 R bit) are treated as their EOI half only, and
//!   special-mask mode is ignored: priority is always fixed.
//!
//! Addition: OCW3 poll mode (P=1) is honoured -- the next command-port read
//! returns `0x80 | line` and acknowledges that line, or 0x00 if nothing is
//! pending.  Doovke latched the bit but never acted on it.

#[derive(Clone, Debug)]
pub struct I8259 {
    imr: u8,
    irr: u8,
    isr: u8,
    vector_base: u8,
    icw3: u8,
    /// 0 = operational, 1 = expect ICW2, 2 = ICW3, 3 = ICW4.
    init_step: u8,
    read_isr: bool,
    icw4_needed: bool,
    single: bool,
    auto_eoi: bool,
    level_triggered: bool,
    poll: bool,
    /// Last level seen by `set_irq_line`, for edge detection.
    line_state: u8,
}

impl Default for I8259 {
    fn default() -> Self {
        Self::new()
    }
}

impl I8259 {
    pub fn new() -> I8259 {
        let mut p = I8259 {
            imr: 0,
            irr: 0,
            isr: 0,
            vector_base: 0,
            icw3: 0,
            init_step: 0,
            read_isr: false,
            icw4_needed: false,
            single: false,
            auto_eoi: false,
            level_triggered: false,
            poll: false,
            line_state: 0,
        };
        p.reset();
        p
    }

    /// Power-on state: everything masked, nothing requested or in service.
    pub fn reset(&mut self) {
        self.imr = 0xFF;
        self.irr = 0;
        self.isr = 0;
        self.init_step = 0;
        self.read_isr = false;
        self.vector_base = 0;
        self.icw4_needed = false;
        self.single = false;
        self.auto_eoi = false;
        self.level_triggered = false;
        self.poll = false;
        self.line_state = 0;
    }

    // ---- Port access ----

    /// Port read: `a0` is address bit 1 of the IOP port (0x00 -> false,
    /// 0x02 -> true).
    pub fn read(&mut self, a0: bool) -> u8 {
        if a0 {
            self.read_data()
        } else {
            self.read_command()
        }
    }

    /// Port write, see [`I8259::read`] for `a0`.
    pub fn write(&mut self, a0: bool, v: u8) {
        if a0 {
            self.write_data(v)
        } else {
            self.write_command(v)
        }
    }

    /// Command port write (A0=0): ICW1, OCW2 or OCW3.
    pub fn write_command(&mut self, v: u8) {
        if v & 0x10 != 0 {
            // ICW1: start initialisation.
            self.icw4_needed = v & 0x01 != 0;
            self.single = v & 0x02 != 0;
            self.level_triggered = v & 0x08 != 0;
            self.imr = 0;
            self.isr = 0;
            self.irr = 0;
            self.read_isr = false;
            self.poll = false;
            self.init_step = 1;
        } else if v & 0x08 != 0 {
            // OCW3.
            if v & 0x02 != 0 {
                self.read_isr = v & 0x01 != 0;
            }
            self.poll = v & 0x04 != 0;
        } else if v & 0x20 != 0 {
            // OCW2 with EOI.
            if v & 0x40 != 0 {
                self.isr &= !(1 << (v & 7));
            } else if self.isr != 0 {
                // Non-specific: clear the highest-priority in-service bit.
                self.isr &= self.isr - 1;
            }
        }
    }

    /// Data port write (A0=1): ICW2/3/4 during initialisation, else OCW1.
    pub fn write_data(&mut self, v: u8) {
        match self.init_step {
            1 => {
                self.vector_base = v & 0xF8;
                self.init_step = if self.single {
                    if self.icw4_needed {
                        3
                    } else {
                        0
                    }
                } else {
                    2
                };
            }
            2 => {
                self.icw3 = v;
                self.init_step = if self.icw4_needed { 3 } else { 0 };
            }
            3 => {
                self.auto_eoi = v & 0x02 != 0;
                self.init_step = 0;
            }
            _ => self.imr = v,
        }
    }

    /// Command port read (A0=0): IRR or ISR per the last OCW3, or the poll
    /// word if a poll command is outstanding.
    pub fn read_command(&mut self) -> u8 {
        if self.poll {
            self.poll = false;
            return match self.has_pending() {
                Some(line) => {
                    self.acknowledge(line);
                    0x80 | line
                }
                None => 0,
            };
        }
        if self.read_isr {
            self.isr
        } else {
            self.irr
        }
    }

    /// Data port read (A0=1): the interrupt mask register.
    pub fn read_data(&self) -> u8 {
        self.imr
    }

    // ---- Interrupt lines ----

    /// Assert a request line (sets IRR).
    pub fn raise_irq(&mut self, line: u8) {
        self.irr |= 1 << (line & 7);
    }

    /// Deassert a request line (clears IRR).
    /// The interrupt request register.
    pub fn irr_bits(&self) -> u8 {
        self.irr
    }

    pub fn lower_irq(&mut self, line: u8) {
        self.irr &= !(1 << (line & 7));
    }

    /// Drive a request line to a level, with edge detection in edge mode:
    /// a still-high line does not re-request after being acknowledged.
    pub fn set_irq_line(&mut self, line: u8, high: bool) {
        let bit = 1 << (line & 7);
        let was = self.line_state & bit != 0;
        if high {
            if self.level_triggered || !was {
                self.irr |= bit;
            }
            self.line_state |= bit;
        } else {
            self.irr &= !bit;
            self.line_state &= !bit;
        }
    }

    /// Drive all eight requests together, as eight raise/lower calls.
    pub(in crate::machine::daybreak) fn set_requests(&mut self, lines: u8) {
        self.irr = lines;
    }

    /// The highest-priority unmasked request that outranks everything in
    /// service, if any. An empty mask has eight trailing zeros.
    pub fn has_pending(&self) -> Option<u8> {
        let line = (self.irr & !self.imr).trailing_zeros();
        (line < self.isr.trailing_zeros()).then_some(line as u8)
    }

    /// INTA: move `line` from requesting to in service (unless auto-EOI) and
    /// return its vector.
    pub fn acknowledge(&mut self, line: u8) -> u8 {
        let bit = 1 << (line & 7);
        self.irr &= !bit;
        if !self.auto_eoi {
            self.isr |= bit;
        }
        self.vector_base.wrapping_add(line & 7)
    }

    /// Acknowledge a cascade line without latching it in service.  Used for
    /// master IR6 (the 80186 internal controller in auto-EOI mode, which the
    /// Opie dispatcher never EOIs), so the cascade line does not stay in
    /// service and block the next request.
    pub fn acknowledge_cascade(&mut self, line: u8) {
        self.irr &= !(1 << (line & 7));
    }

    /// Diagnostic: clear one mask bit.
    pub fn force_unmask(&mut self, line: u8) {
        self.imr &= !(1 << (line & 7));
    }

    pub fn irr(&self) -> u8 {
        self.irr
    }
    pub fn isr(&self) -> u8 {
        self.isr
    }
    pub fn imr(&self) -> u8 {
        self.imr
    }
    pub fn vector_base(&self) -> u8 {
        self.vector_base
    }
    pub fn icw3(&self) -> u8 {
        self.icw3
    }
    pub fn auto_eoi(&self) -> bool {
        self.auto_eoi
    }
    pub fn level_triggered(&self) -> bool {
        self.level_triggered
    }
    /// True while an initialisation sequence is in progress.
    pub fn initialising(&self) -> bool {
        self.init_step != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cascade-mode init with ICW4 (8086 mode), base `base`.
    fn init(p: &mut I8259, base: u8, icw4: u8) {
        p.write(false, 0x11); // ICW1: edge, cascade, ICW4 needed
        assert!(p.initialising());
        p.write(true, base); // ICW2
        p.write(true, 0x20); // ICW3: slave on IR5
        p.write(true, icw4); // ICW4
        assert!(!p.initialising());
    }

    #[test]
    fn init_sequence_and_mask() {
        let mut p = I8259::new();
        assert_eq!(p.read(true), 0xFF);
        init(&mut p, 0x23, 0x01);
        assert_eq!(p.vector_base(), 0x20);
        assert_eq!(p.icw3(), 0x20);
        assert_eq!(p.read(true), 0x00, "ICW1 clears IMR");
        p.write(true, 0xF0);
        assert_eq!(p.read(true), 0xF0);
        assert!(!p.auto_eoi());

        // Single mode without ICW4 skips ICW3/ICW4.
        let mut s = I8259::new();
        s.write(false, 0x12);
        s.write(true, 0x48);
        assert!(!s.initialising());
        s.write(true, 0x55);
        assert_eq!(s.imr(), 0x55);
    }

    #[test]
    fn priority_ack_and_eoi() {
        let mut p = I8259::new();
        init(&mut p, 0x40, 0x01);
        p.write(true, 0x00);
        p.raise_irq(5);
        p.raise_irq(3);
        assert_eq!(p.has_pending(), Some(3));
        assert_eq!(p.acknowledge(3), 0x43);
        assert_eq!(p.isr(), 0x08);
        // IR5 is lower priority than in-service IR3.
        assert_eq!(p.has_pending(), None);
        // A higher priority request still gets through.
        p.raise_irq(1);
        assert_eq!(p.has_pending(), Some(1));
        assert_eq!(p.acknowledge(1), 0x41);
        assert_eq!(p.isr(), 0x0A);
        // Non-specific EOI clears the highest (IR1).
        p.write(false, 0x20);
        assert_eq!(p.isr(), 0x08);
        assert_eq!(p.has_pending(), None);
        // Specific EOI for IR3.
        p.write(false, 0x63);
        assert_eq!(p.isr(), 0);
        assert_eq!(p.has_pending(), Some(5));

        // Masked lines are not pending.
        p.write(true, 0x20);
        assert_eq!(p.has_pending(), None);
    }

    #[test]
    fn read_irr_isr_select() {
        let mut p = I8259::new();
        init(&mut p, 0x08, 0x01);
        p.write(true, 0);
        p.raise_irq(6);
        p.raise_irq(2);
        assert_eq!(p.read(false), 0x44, "IRR by default");
        p.acknowledge(2);
        p.write(false, 0x0B); // OCW3 read ISR
        assert_eq!(p.read(false), 0x04);
        p.write(false, 0x0A); // OCW3 read IRR
        assert_eq!(p.read(false), 0x40);
    }

    #[test]
    fn auto_eoi_and_cascade_ack() {
        let mut p = I8259::new();
        init(&mut p, 0x30, 0x03); // auto-EOI
        p.write(true, 0);
        p.raise_irq(4);
        assert_eq!(p.acknowledge(4), 0x34);
        assert_eq!(p.isr(), 0);
        p.raise_irq(6);
        p.acknowledge_cascade(6);
        assert_eq!(p.irr(), 0);
        assert_eq!(p.isr(), 0);
    }

    #[test]
    fn edge_and_level_lines() {
        let mut p = I8259::new();
        init(&mut p, 0x30, 0x01);
        p.write(true, 0);
        p.set_irq_line(4, true);
        p.acknowledge(4);
        p.write(false, 0x20);
        // Still high: no new request in edge mode.
        p.set_irq_line(4, true);
        assert_eq!(p.has_pending(), None);
        p.set_irq_line(4, false);
        p.set_irq_line(4, true);
        assert_eq!(p.has_pending(), Some(4));

        let mut l = I8259::new();
        l.write(false, 0x19); // level triggered
        l.write(true, 0x30);
        l.write(true, 0x20);
        l.write(true, 0x01);
        l.write(true, 0);
        l.set_irq_line(2, true);
        l.acknowledge(2);
        l.write(false, 0x20);
        l.set_irq_line(2, true);
        assert_eq!(l.has_pending(), Some(2));
    }

    #[test]
    fn poll_mode() {
        let mut p = I8259::new();
        init(&mut p, 0x30, 0x01);
        p.write(true, 0);
        p.write(false, 0x0C);
        assert_eq!(p.read(false), 0x00);
        p.raise_irq(7);
        p.write(false, 0x0C);
        assert_eq!(p.read(false), 0x87);
        assert_eq!(p.isr(), 0x80);
        // Poll is one-shot.
        assert_eq!(p.read(false), 0x00, "back to reading IRR");
    }
}
