//! Intel 8259A programmable interrupt controller.
//!
//! The Dove IOP has three external 8259As -- master at 0x00/0x02, slave at
//! 0x10/0x12 (cascaded on master IR5), options at 0x60/0x62 -- plus the
//! 80186's internal controller in iRMX mode on master IR6 (IOP-TR §3.2).
//! Even port (A0=0) is the command port, odd port (A0=1) the data port.
//!
//! Modelled as Doovke does: ICW1-4 initialisation, OCW1 (IMR), OCW2 specific
//! and non-specific EOI, OCW3 IRR/ISR read select, auto-EOI from ICW4, and
//! the INTA vector `base + line`.
//!
//! Deliberate choices carried over from the reference:
//! * `raise_irq` sets the IRR bit and `lower_irq` clears it regardless of the
//!   ICW1 LTIM (edge/level) setting; the board glue performs edge detection
//!   itself.  [`I8259::set_irq_line`] packages that glue: in edge mode it
//!   raises only on a rising edge, in level mode whenever the line is high,
//!   and it always lowers on a low line.
//!
//! Additions to the reference (which kept priority fixed at IR0 highest):
//! * OCW3 poll mode (P=1): the next command-port read returns `0x80 | line`
//!   and acknowledges that line, or 0x00 if nothing is pending.
//! * Priority rotation: OCW2 set-priority, rotate on specific or
//!   non-specific EOI, and rotate in auto-EOI mode move the lowest-priority
//!   line (`lowest`); IR(lowest+1) is then the highest.
//! * Special mask mode (OCW3 ESMM/SMM): a line in service blocks only
//!   itself, so any other unmasked line can interrupt, higher or lower.
//! * Special fully nested mode (ICW4 SFNM): a line can interrupt again while
//!   it is in service.  The data sheet speaks of slaves' lines only, but the
//!   IOP's kernel counts on it for the 8274 too, which its ICW3 does not name:
//!   while the chip has another interrupt pending, the handler returns
//!   without an end of interrupt.

#[derive(Clone, Debug)]
pub struct I8259 {
    imr: u8,
    irr: u8,
    isr: u8,
    vector_base: u8,
    /// ICW1 and ICW2 as written: an 8080 or 8085 is given a CALL address
    /// made of the two (`call_address`).
    call: [u8; 2],
    icw3: u8,
    /// 0 = operational, 1 = expect ICW2, 2 = ICW3, 3 = ICW4.
    init_step: u8,
    read_isr: bool,
    icw4_needed: bool,
    single: bool,
    auto_eoi: bool,
    level_triggered: bool,
    poll: bool,
    /// The lowest-priority line (7 after initialisation: IR0 highest).
    lowest: u8,
    /// Rotate in auto-EOI mode (OCW2 R=1 SL=0 EOI=0).
    rotate_aeoi: bool,
    /// Special mask mode (OCW3 ESMM SMM).
    special_mask: bool,
    /// Special fully nested mode (ICW4 SFNM).
    fully_nested: bool,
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
            call: [0; 2],
            icw3: 0,
            init_step: 0,
            read_isr: false,
            icw4_needed: false,
            single: false,
            auto_eoi: false,
            level_triggered: false,
            poll: false,
            lowest: 7,
            rotate_aeoi: false,
            special_mask: false,
            fully_nested: false,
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
        self.lowest = 7;
        self.rotate_aeoi = false;
        self.special_mask = false;
        self.fully_nested = false;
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
            self.call = [v, 0];
            self.icw4_needed = v & 0x01 != 0;
            self.single = v & 0x02 != 0;
            self.level_triggered = v & 0x08 != 0;
            self.imr = 0;
            self.isr = 0;
            self.irr = 0;
            self.read_isr = false;
            self.poll = false;
            self.lowest = 7;
            self.rotate_aeoi = false;
            self.special_mask = false;
            self.init_step = 1;
        } else if v & 0x08 != 0 {
            // OCW3.
            if v & 0x02 != 0 {
                self.read_isr = v & 0x01 != 0;
            }
            self.poll = v & 0x04 != 0;
            if v & 0x40 != 0 {
                self.special_mask = v & 0x20 != 0;
            }
        } else {
            self.ocw2(v);
        }
    }

    /// OCW2: R, SL, EOI in bits 7-5, the line in bits 2-0.
    fn ocw2(&mut self, v: u8) {
        let line = v & 7;
        match v >> 5 {
            0b001 => {
                if let Some(l) = self.highest_in_service() {
                    self.isr &= !(1 << l);
                }
            }
            0b011 => self.isr &= !(1 << line),
            0b101 => {
                if let Some(l) = self.highest_in_service() {
                    self.isr &= !(1 << l);
                    self.lowest = l;
                }
            }
            0b111 => {
                self.isr &= !(1 << line);
                self.lowest = line;
            }
            0b110 => self.lowest = line,
            0b100 => self.rotate_aeoi = true,
            0b000 => self.rotate_aeoi = false,
            _ => {}
        }
    }

    /// `bits` in priority order: bit 0 is IR(lowest+1).
    fn by_priority(&self, bits: u8) -> u8 {
        bits.rotate_right(u32::from((self.lowest + 1) & 7))
    }

    /// The line at priority position `pos`.
    fn line_at(&self, pos: u32) -> u8 {
        ((pos as u8) + self.lowest + 1) & 7
    }

    /// The in-service line with the highest priority.
    fn highest_in_service(&self) -> Option<u8> {
        let pos = self.by_priority(self.isr).trailing_zeros();
        (pos < 8).then(|| self.line_at(pos))
    }

    /// Data port write (A0=1): ICW2/3/4 during initialisation, else OCW1.
    pub fn write_data(&mut self, v: u8) {
        match self.init_step {
            1 => {
                self.vector_base = v & 0xF8;
                self.call[1] = v;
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
                self.fully_nested = v & 0x10 != 0;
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
        let requests = self.irr & !self.imr;
        if self.special_mask {
            let pos = self.by_priority(requests & !self.isr).trailing_zeros();
            return (pos < 8).then(|| self.line_at(pos));
        }
        let pos = self.by_priority(requests).trailing_zeros();
        let serving = self.by_priority(self.isr).trailing_zeros();
        let again = pos == serving && pos < 8 && self.fully_nested;
        (pos < serving || again).then(|| self.line_at(pos))
    }

    /// INTA: move `line` from requesting to in service (unless auto-EOI) and
    /// return its vector.
    pub fn acknowledge(&mut self, line: u8) -> u8 {
        let bit = 1 << (line & 7);
        self.irr &= !bit;
        if !self.auto_eoi {
            self.isr |= bit;
        } else if self.rotate_aeoi {
            self.lowest = line & 7;
        }
        self.vector_base.wrapping_add(line & 7)
    }

    /// The address of the CALL that answers an 8080 or 8085: ICW2 is its
    /// high byte, ICW1 bits 7-5 begin the low one, and the lines are 4 or 8
    /// bytes apart (ICW1 bit 2).
    pub fn call_address(&self, line: u8) -> u16 {
        let [icw1, high] = self.call;
        let low = if icw1 & 0x04 != 0 { (icw1 & 0xE0) | (line & 7) << 2 } else { (icw1 & 0xC0) | (line & 7) << 3 };
        u16::from_be_bytes([high, low])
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

    #[test]
    fn an_8085_is_sent_to_the_address_its_initialisation_gave() {
        for (icw1, icw2, line, address) in [(0x12, 0xFE, 5, 0xFE28), (0xF6, 0x20, 3, 0x20EC), (0xD2, 0x20, 7, 0x20F8)] {
            let mut p = I8259::new();
            p.write(false, icw1);
            p.write(true, icw2);
            assert_eq!(p.call_address(line), address, "{icw1:02x} {icw2:02x}");
        }
    }

    /// Rotation is more than an EOI: it also moves the priorities.
    #[test]
    fn rotation_commands_move_the_lowest_priority_line() {
        let mut p = I8259::new();
        init(&mut p, 0x40, 0x01);
        p.write(false, 0xC0 | 4); // set priority: IR4 lowest, IR5 highest
        p.raise_irq(2);
        p.raise_irq(6);
        assert_eq!(p.has_pending(), Some(6));
        p.acknowledge(6);
        assert_eq!(p.has_pending(), None, "IR2 ranks below IR6 now");
        // Rotate on non-specific EOI: IR6 ends and becomes the lowest.
        p.write(false, 0xA0);
        assert_eq!(p.isr(), 0);
        p.raise_irq(7);
        assert_eq!(p.has_pending(), Some(7), "IR7 comes first after IR6");
        p.acknowledge(7);
        // Rotate on specific EOI for IR7: IR0 comes first.
        p.write(false, 0xE7);
        p.raise_irq(0);
        assert_eq!(p.has_pending(), Some(0));
    }

    #[test]
    fn rotate_in_auto_eoi_mode_puts_each_served_line_last() {
        let mut p = I8259::new();
        init(&mut p, 0x40, 0x03);
        p.write(false, 0x80);
        p.raise_irq(1);
        p.acknowledge(1);
        p.raise_irq(1);
        p.raise_irq(3);
        assert_eq!(p.has_pending(), Some(3), "IR1 went last");
        p.acknowledge(3);
        assert_eq!(p.has_pending(), Some(1));
        p.write(false, 0x00);
        p.acknowledge(1);
        p.raise_irq(1);
        p.raise_irq(3);
        assert_eq!(p.has_pending(), Some(1), "rotation off: IR3 stays last");
    }

    #[test]
    fn special_mask_mode_lets_lower_lines_past_one_in_service() {
        let mut p = I8259::new();
        init(&mut p, 0x40, 0x01);
        p.raise_irq(2);
        p.acknowledge(2);
        p.raise_irq(5);
        assert_eq!(p.has_pending(), None);
        p.write(false, 0x68); // OCW3: set special mask
        p.write(true, 0x04); // mask IR2, the one in service
        assert_eq!(p.has_pending(), Some(5));
        p.raise_irq(2);
        p.write(true, 0x00);
        assert_eq!(p.has_pending(), Some(5), "an in-service line blocks itself");
        p.write(false, 0x48); // OCW3: reset special mask
        assert_eq!(p.has_pending(), None);
    }

    #[test]
    fn in_special_fully_nested_mode_a_line_interrupts_again_while_in_service() {
        for (icw4, again) in [(0x11, Some(4)), (0x01, None)] {
            let mut p = I8259::new();
            p.write(false, 0x11);
            for icw in [0x20, 0x60, icw4] {
                p.write(true, icw);
            }
            p.raise_irq(4);
            p.acknowledge(4);
            p.raise_irq(5);
            assert_eq!(p.has_pending(), None, "a lower line still waits");
            p.raise_irq(4);
            assert_eq!(p.has_pending(), again);
        }
    }
}
