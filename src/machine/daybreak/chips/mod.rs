//! Peripheral chips of the 6085 (Daybreak/"Dove") I/O processor board.
//!
//! Each chip is a standalone model with a guest-visible register interface;
//! the machine owns port decoding, interrupt wiring and DMA plumbing.
//! Behaviour follows the Doovke 6085 emulator (BSD-licensed), which boots
//! ViewPoint 2.0; deliberate deviations are documented on each module.
//!
//! | chip      | ports (IOP I/O space)                              | interrupt                     |
//! |-----------|----------------------------------------------------|-------------------------------|
//! | 8259A x3  | 0x00/0x02 master, 0x10/0x12 slave, 0x60/0x62 options | slave cascades on master IR5 |
//! | 8254      | 0x20/0x22/0x24 counters, 0x26 control              | (outputs not wired)           |
//! | 8251A     | 0x30 data, 0x32 status/control                     | RxRDY -> master IR3 (level)   |
//! | 8272A     | 0x50 MSR, 0x52 data, 0x54 DMA data                 | INT -> slave IR4 (edge)       |
//! | 93C46     | word OUT 0xD0 (WriteConfigReg), input port 0x80 bit 11 | -                         |
//! | 8274      | 0x40/0x42 data A/B, 0x44/0x46 command/status A/B | master IR4                    |
//! | 82586     | OUT 0xA0/0xA1 = channel attention, IN 0xC0 clears  | slave IR1                     |
//!
//! All `tick` methods take IOP clocks (8 MHz, 125 ns), the unit Doovke's
//! `DoveIOPIO.Tick` passes down.

pub mod i8251;
pub mod i8254;
pub mod i8259;
pub mod i82586;
pub mod i8272;
pub mod i8274;
pub mod i93c46;

/// IOP clock rate: 16 MHz crystal / 2.
pub const IOP_CLOCK_HZ: u64 = 8_000_000;
