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
    fn io_write16(&mut self, port: u16, value: u16) {
        self.io_write8(port, value as u8);
        self.io_write8(port.wrapping_add(1), (value >> 8) as u8);
    }
}
