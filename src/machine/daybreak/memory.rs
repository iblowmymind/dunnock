//! The 6085 IOP's physical memory bus.
//!
//! * 0x00000-0x03FFF  16 KB local SRAM (vectors, kernel data, stacks) — private to the IOP
//! * 0xFC000-0xFFFFF  16 KB boot EPROM
//! * everything else  system DRAM through eight map registers (ports 0xE018-0xE01F):
//!   page p (128 KB) maps to DRAM byte `(mapreg[8+p] << 17) | (addr & 0x1FFFF)`.
//!
//! The same DRAM array is the CP's main memory (big-endian 16-bit words at byte 2*W).

pub const EPROM_BASE: u32 = 0xfc000;
pub const EPROM_SIZE: usize = 0x4000;
pub const SRAM_SIZE: usize = 0x4000;
const NIL_MAP: u8 = 0xff;

pub struct IopMemory {
    pub rom: Vec<u8>,
    pub sram: Vec<u8>,
    pub dram: Vec<u8>,
    pub map: [u8; 16],
}

impl IopMemory {
    pub fn new(rom: Vec<u8>, dram_bytes: usize) -> IopMemory {
        IopMemory { rom, sram: vec![0; SRAM_SIZE], dram: vec![0; dram_bytes.next_power_of_two()], map: [NIL_MAP; 16] }
    }

    #[inline]
    fn translate(&self, a: u32) -> Option<usize> {
        let reg = self.map[8 + ((a >> 17) & 7) as usize];
        if reg == NIL_MAP {
            None
        } else {
            Some(((((reg & 0x7f) as usize) << 17) | (a as usize & 0x1ffff)) & (self.dram.len() - 1))
        }
    }

    #[inline]
    pub fn read8(&self, a: u32) -> u8 {
        let a = a & 0xfffff;
        if a >= EPROM_BASE {
            self.rom[(a - EPROM_BASE) as usize]
        } else if (a as usize) < SRAM_SIZE {
            self.sram[a as usize]
        } else {
            match self.translate(a) {
                Some(i) => self.dram[i],
                None => 0xff,
            }
        }
    }

    #[inline]
    pub fn write8(&mut self, a: u32, v: u8) {
        let a = a & 0xfffff;
        if a >= EPROM_BASE {
        } else if (a as usize) < SRAM_SIZE {
            self.sram[a as usize] = v;
        } else if let Some(i) = self.translate(a) {
            self.dram[i] = v;
        }
    }

    /// Access by a bus master that drives 24-bit addresses (the disk DMA): addresses
    /// whose top nibble is 0xF are IOP-local (decoded as the 80186 sees them);
    /// everything else is a raw DRAM byte address.
    #[inline]
    pub fn dma_read8(&self, a: u32) -> u8 {
        if (a >> 20) & 0xf == 0xf {
            self.read8(a & 0xfffff)
        } else {
            self.dram[a as usize & (self.dram.len() - 1)]
        }
    }

    #[inline]
    pub fn dma_write8(&mut self, a: u32, v: u8) {
        if (a >> 20) & 0xf == 0xf {
            self.write8(a & 0xfffff, v)
        } else {
            let m = self.dram.len() - 1;
            self.dram[a as usize & m] = v;
        }
    }
}
