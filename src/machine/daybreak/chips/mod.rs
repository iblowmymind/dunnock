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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::media::floppy::{FloppyImage, Mode, Track};
    use crate::host::net::NullLink;

    /// A fixed sequence of pseudo-random numbers (xorshift).
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 24) as u32
        }
    }

    /// A megabyte of whatever the guest left there, for the Ethernet chip
    /// to follow pointers through.
    struct Memory(Vec<u8>);

    impl i82586::EnetMemory for Memory {
        fn read8(&mut self, addr: u32) -> u8 {
            self.0[addr as usize % self.0.len()]
        }
        fn write8(&mut self, addr: u32, v: u8) {
            let n = self.0.len();
            self.0[addr as usize % n] = v;
        }
    }

    struct Dma(Random);

    impl i8272::FdcDma for Dma {
        fn disk_to_memory(&mut self, data: &[u8]) -> usize {
            self.0.next() as usize % (data.len() + 1)
        }
        fn memory_to_disk(&mut self, buf: &mut [u8]) -> usize {
            self.0.next() as usize % (buf.len() + 1)
        }
    }

    /// Whatever a guest writes to a chip's registers, in whatever order,
    /// the chip neither panics nor waits for ever: guest software is not
    /// always the software the chip was written against.
    #[test]
    fn no_register_sequence_panics_or_hangs_a_chip() {
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = Random(0xfeed_face_cafe_beef);
            let (mut uart, mut pit, mut pic, mut mpsc, mut eeprom) = (i8251::I8251::new(), i8254::I8254::new(), i8259::I8259::new(), i8274::I8274::new(), i93c46::I93C46::new());
            let mut fdc = i8272::I8272::new();
            let mut floppy = FloppyImage::blank(std::path::Path::new("/nonexistent/fuzz.imd"), 40);
            for c in 0..40u8 {
                floppy.set_track(c as usize, 0, Track::formatted(Mode::Mfm250, c, 0, 9, 512, 0));
            }
            // Nothing is to be written back to a file.
            floppy.write_protected = true;
            fdc.set_disk(Some(floppy));
            let mut enet = i82586::I82586::new(Box::new(NullLink));
            let mut memory = Memory((0..1 << 20).map(|_| r.next() as u8).collect());
            let mut now = 0u64;
            for round in 0..300_000u32 {
                let (a, v) = (r.next(), r.next() as u8);
                match a % 16 {
                    0 => uart.write(a & 16 != 0, v),
                    1 => drop(uart.read(a & 16 != 0)),
                    2 => drop((uart.tick(a % 5000), uart.pop_tx(), uart.push_rx(v))),
                    3 => pit.write((a >> 4) as usize % 4, v),
                    4 => drop((pit.read((a >> 4) as usize % 4), pit.tick(a % 5000))),
                    5 => pic.write(a & 16 != 0, v),
                    6 => drop((pic.read(a & 16 != 0), pic.set_irq_line(v % 8, a & 32 != 0), pic.has_pending().map(|line| pic.acknowledge(line)))),
                    7 => mpsc.write(0x40 + ((a >> 4) % 4 * 2) as u16, v),
                    8 => drop((mpsc.read(0x40 + ((a >> 4) % 4 * 2) as u16), mpsc.receive(a & 16 != 0, v), mpsc.receive_frame(a & 32 != 0, &[v; 3]), mpsc.set_carrier(a & 32 != 0, a & 64 != 0), mpsc.tick(now), mpsc.take_frames(false))),
                    9 => eeprom.write_config(a as u16),
                    10 => fdc.write_data(v, Some(&mut Dma(Random(a as u64 | 1)))),
                    11 => drop((fdc.read_data(), fdc.read_main_status(), fdc.read_dma_data())),
                    12 => {
                        fdc.write_dma_data(v);
                        if a & 0xf0 == 0 {
                            fdc.terminal_count();
                        }
                    }
                    13 => {
                        now += (a % 50_000_000) as u64;
                        fdc.poll(now);
                    }
                    14 => {
                        // Now and then the guest rewrites what the chip is pointed at.
                        for _ in 0..8 {
                            let at = r.next() as usize % memory.0.len();
                            memory.0[at] = r.next() as u8;
                        }
                        enet.channel_attention(&mut memory);
                    }
                    _ => drop(enet.tick(a % 20_000, &mut memory)),
                }
                if round % 50_000 == 0 {
                    enet.reset();
                    fdc.reset();
                }
            }
            let _ = done.send(());
        });
        finished.recv_timeout(std::time::Duration::from_secs(120)).expect("a chip panicked or is still busy");
    }
}
