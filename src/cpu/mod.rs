//! Microprocessor cores used as I/O processors.
//!
//! The cores own no peripherals: every access to memory or I/O goes through a
//! bus trait object passed to `step`, so the machine that owns the CPU also owns
//! the devices and there is no shared-ownership plumbing.

pub mod i8085;
pub mod i80186;

/// System bus seen by an Intel 8085.
pub trait Bus8085 {
    fn mem_read(&mut self, addr: u16) -> u8;
    fn mem_write(&mut self, addr: u16, value: u8);
    fn io_read(&mut self, port: u8) -> u8;
    fn io_write(&mut self, port: u8, value: u8);
    /// INTR's acknowledge cycle: the address of the CALL an 8259A answers
    /// it with, or None for the RST given to `I8085::set_intr`.
    fn int_ack(&mut self) -> Option<u16> {
        None
    }
}

/// System bus seen by an Intel 80186 (external accesses only: the integrated
/// peripheral control block is handled inside the core).
pub trait Bus186 {
    /// Read a byte at a 20-bit physical address.
    fn mem_read8(&mut self, addr: u32) -> u8;
    fn mem_write8(&mut self, addr: u32, value: u8);
    fn mem_read16(&mut self, addr: u32) -> u16 {
        let lo = self.mem_read8(addr & 0xF_FFFF) as u16;
        let hi = self.mem_read8((addr + 1) & 0xF_FFFF) as u16;
        lo | (hi << 8)
    }
    fn mem_write16(&mut self, addr: u32, value: u16) {
        self.mem_write8(addr & 0xF_FFFF, value as u8);
        self.mem_write8((addr + 1) & 0xF_FFFF, (value >> 8) as u8);
    }
    fn io_read8(&mut self, port: u16) -> u8;
    fn io_write8(&mut self, port: u16, value: u8);
    fn io_read16(&mut self, port: u16) -> u16 {
        self.io_read8(port) as u16 | ((self.io_read8(port.wrapping_add(1)) as u16) << 8)
    }
    /// A write to the peripheral control block also runs a bus cycle.
    fn pcb_write(&mut self, _port: u16, _word: bool, _value: u16) {}
    fn io_write16(&mut self, port: u16, value: u16) {
        self.io_write8(port, value as u8);
        self.io_write8(port.wrapping_add(1), (value >> 8) as u8);
    }

    /// iRMX (slave) mode only: level of the CPU's INTR input, i.e. the
    /// output of the external 8259A master.  Sampled at every instruction
    /// boundary while IF is set.  The machine should treat
    /// [`Pcb186::slave_int_pending`](i80186::Pcb186::slave_int_pending) as
    /// the level of the master input wired to the 80186's internal
    /// controller (master IR6 on the 6085).
    ///
    /// The default models a machine with no external master: the internal
    /// controller's INT output drives INTR directly.
    fn intr_line(&mut self, pcb: &i80186::Pcb186) -> bool {
        pcb.slave_int_pending()
    }

    /// iRMX (slave) mode only: run the interrupt-acknowledge cycles on the
    /// external 8259A cascade and return the vector.  When the master's
    /// winning input is the internal controller, call
    /// [`Pcb186::slave_acknowledge`](i80186::Pcb186::slave_acknowledge) for
    /// the vector.  Only called after `intr_line` returned true.
    ///
    /// The default acknowledges the internal controller directly (spurious:
    /// level 7 of the internal vector base).
    fn int_ack(&mut self, pcb: &mut i80186::Pcb186) -> u8 {
        pcb.slave_acknowledge()
            .unwrap_or((pcb.int_vector as u8 & 0xF8) | 7)
    }

    /// Master mode only: INT0 (`pin` 0) or INT1 (`pin` 1) is programmed in
    /// cascade mode and won arbitration; run INTA on the external 8259A slave
    /// attached to that pin and return its vector.  The default returns the
    /// pin's internal vector type (12 or 13).
    fn cascade_ack(&mut self, pin: usize) -> u8 {
        12 + (pin as u8 & 1)
    }
}
