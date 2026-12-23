//! The 6085 IOP's physical memory bus.
//!
//! * 0x00000-0x03FFF  16 KB local SRAM (vectors, kernel data, stacks) — private to the IOP
//! * 0xFC000-0xFFFFF  16 KB boot EPROM (the 6085-2's IOP-2: 32 KB at 0xF8000)
//! * everything else  system DRAM through eight map registers (ports 0xE018-0xE01F):
//!   page p (128 KB) maps to DRAM byte `(mapreg[8+p] << 17) | (addr & 0x1FFFF)`.
//!
//! The same DRAM array is the CP's main memory (big-endian 16-bit words at byte 2*W).

pub const EPROM_BASE: u32 = 0xfc000;
pub const EPROM_SIZE: usize = 0x4000;
pub const SRAM_SIZE: usize = 0x4000;
const NIL_MAP: u8 = 0xff;

/// Where the boot EPROM's I/O region puts the keyboard words: the 6085's
/// EPROM and the 6085-2's. Found by watching memory while a key went up
/// and down; ViewPoint, XWS and Interlisp all leave it there.
const KEYBOARD: u32 = 0x53d62;
const KEYBOARD_DUKE: u32 = 0x53d6a;

use crate::machine::key_watch::KeyWatch;

pub struct IopMemory {
    pub rom: Vec<u8>,
    /// Where the boot EPROM starts: it ends at 0xFFFFF.
    pub rom_base: u32,
    pub sram: Vec<u8>,
    pub dram: Vec<u8>,
    /// Bytes of system memory installed (the DCM's 1.5 MB address block plus
    /// the populated MEB rows); above it reads float high and writes are lost.
    pub top: usize,
    pub map: [u8; 16],
    pub parity: Parity,
    pub keys: KeyWatch,
}

/// The memory controllers' parity logic (Daybreak Technical Reference 4.3).
///
/// Each MCC has a parity mode (odd = normal, even = "special", which writes
/// bad parity so the diagnostics can test the checker) and a memory status
/// register that logs the page of the first parity error and holds the
/// PEINT' interrupt (IOP master IR0) until it is cleared.  MCC #1 and #2 are
/// on the DCM (the 512 KB display block and the 1 MB above it), MCC #3 is
/// the MEB.  IOP and Mesa reads are both checked (4.2: the MCC checks every
/// read); either logs the fault and raises PEINT'.  The manual also says a
/// Mesa access "traps the Mesa processor", but the trap machine's error
/// types (Table 2.10) have no parity code, so no CP trap is taken here.
#[derive(Default)]
pub struct Parity {
    pub even: [bool; 3],
    /// Byte index (even) of each word written with bad parity.
    bad: std::collections::HashSet<usize>,
    /// Interrupt pending, per MCC; the status register is frozen meanwhile.
    pub peint: std::cell::Cell<[bool; 3]>,
    fault: std::cell::Cell<[usize; 3]>,
}

impl Parity {
    pub fn mcc(i: usize) -> usize {
        if i < 512 * 1024 {
            0
        } else if i < 1536 * 1024 {
            1
        } else {
            2
        }
    }

    #[inline]
    pub fn active(&self) -> bool {
        !self.bad.is_empty() || self.even.iter().any(|&e| e)
    }

    /// A write to DRAM byte `i`: the word gets good or bad parity according
    /// to its controller's mode.
    pub fn wrote(&mut self, i: usize) {
        let w = i & !1;
        if self.even[Self::mcc(w)] {
            self.bad.insert(w);
        } else {
            self.bad.remove(&w);
        }
    }

    /// A checked read of DRAM byte `i`.
    pub fn read(&self, i: usize) {
        let w = i & !1;
        if self.bad.contains(&w) {
            let m = Self::mcc(w);
            let mut pe = self.peint.get();
            if !pe[m] {
                pe[m] = true;
                self.peint.set(pe);
                let mut f = self.fault.get();
                f[m] = w;
                self.fault.set(f);
            }
        }
    }

    pub fn interrupt(&self) -> bool {
        self.peint.get().iter().any(|&p| p)
    }

    /// Status register byte (ED20 high byte / ED21 low byte, and so on).
    pub fn status(&self, m: usize, high: bool) -> u8 {
        let f = self.fault.get()[m];
        if high {
            // PEINT' (0 = interrupt), ports A-C enabled (0), A21-A18.
            (if self.peint.get()[m] { 0 } else { 0x80 }) | ((f >> 18) & 0xf) as u8
        } else {
            (f >> 10) as u8
        }
    }

    pub fn clear(&mut self, m: usize) {
        let mut pe = self.peint.get();
        pe[m] = false;
        self.peint.set(pe);
    }
}

impl IopMemory {
    pub fn new(rom: Vec<u8>, dram_bytes: usize) -> IopMemory {
        let dram = vec![0; dram_bytes.next_power_of_two()];
        let rom_base = 0x100000 - rom.len() as u32;
        let keyboard = if rom_base == EPROM_BASE { KEYBOARD } else { KEYBOARD_DUKE };
        IopMemory { rom, rom_base, sram: vec![0; SRAM_SIZE], top: dram.len(), dram, map: [NIL_MAP; 16], parity: Parity::default(), keys: KeyWatch::new(keyboard) }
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

    /// Main-memory index of PC address `a` (PC option board): the PC's 1 MB
    /// is eight 128 KB windows mapped by E010h-E017h.
    #[inline]
    fn pc_translate(&self, a: u32) -> Option<usize> {
        let reg = self.map[((a >> 17) & 7) as usize];
        if reg == NIL_MAP {
            return None;
        }
        let i = ((((reg & 0x7f) as usize) << 17) | (a as usize & 0x1ffff)) & (self.dram.len() - 1);
        (i < self.top).then_some(i)
    }

    #[inline]
    pub fn pc_read8(&self, a: u32) -> u8 {
        match self.pc_translate(a & 0xfffff) {
            Some(i) => self.dram[i],
            None => 0xff,
        }
    }

    #[inline]
    pub fn pc_write8(&mut self, a: u32, v: u8) {
        if let Some(i) = self.pc_translate(a & 0xfffff) {
            self.dram[i] = v;
        }
    }

    #[inline]
    pub fn read8(&self, a: u32) -> u8 {
        let a = a & 0xfffff;
        if a >= self.rom_base {
            self.rom[(a - self.rom_base) as usize]
        } else if (a as usize) < SRAM_SIZE {
            self.sram[a as usize]
        } else {
            match self.translate(a) {
                Some(i) if i < self.top => {
                    if self.parity.active() {
                        self.parity.read(i);
                    }
                    self.dram[i]
                }
                _ => 0xff,
            }
        }
    }

    #[inline]
    pub fn write8(&mut self, a: u32, v: u8) {
        let a = a & 0xfffff;
        if a >= self.rom_base {
        } else if (a as usize) < SRAM_SIZE {
            self.sram[a as usize] = v;
        } else if let Some(i) = self.translate(a) {
            if i < self.top {
                if self.dram[i] != v {
                    self.keys.changed((i >> 1) as u32);
                }
                self.dram[i] = v;
                if self.parity.active() {
                    self.parity.wrote(i);
                }
            }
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
            let i = a as usize & (self.dram.len() - 1);
            if i < self.top {
                self.dram[i]
            } else {
                0xff
            }
        }
    }

    #[inline]
    pub fn dma_write8(&mut self, a: u32, v: u8) {
        if (a >> 20) & 0xf == 0xf {
            self.write8(a & 0xfffff, v)
        } else {
            let i = a as usize & (self.dram.len() - 1);
            if i < self.top {
                self.dram[i] = v;
                if self.parity.active() {
                    self.parity.wrote(i);
                }
            }
        }
    }
}

/// Installed memory for a System Configuration memory code (EEPROM word 13
/// low byte): the DCM block (display 512 KB block + 1 MB system RAM, ending
/// at 1536 KB) plus one 512 KB MEB row per step above the base 1.1 MB.
pub fn installed_bytes(memory_code: u16) -> usize {
    let rows = (memory_code.clamp(2, 12) as usize - 2) / 2;
    (1536 + rows * 512) * 1024
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn special_mode_writes_bad_parity() {
        let mut m = IopMemory::new(vec![0; EPROM_SIZE], 2 * 1024 * 1024);
        m.map[8 + 1] = 0x01; // IOP 0x20000-0x3FFFF -> DRAM 0x20000 (MCC #1)
        m.write8(0x20010, 1);
        let _ = m.read8(0x20010);
        assert!(!m.parity.interrupt());
        m.parity.even[0] = true;
        m.write8(0x20410, 0x55);
        m.parity.even[0] = false;
        assert!(!m.parity.interrupt());
        let _ = m.read8(0x20411);
        assert!(m.parity.interrupt());
        let f = 0x20410usize;
        assert_eq!(m.parity.status(0, true), ((f >> 18) & 0xf) as u8);
        assert_eq!(m.parity.status(0, false), (f >> 10) as u8);
        m.parity.clear(0);
        assert!(!m.parity.interrupt());
        assert_eq!(m.parity.status(0, true) & 0x80, 0x80);
        // Rewriting the word in normal mode repairs it.
        m.write8(0x20410, 0);
        let _ = m.read8(0x20410);
        assert!(!m.parity.interrupt());
        assert!(!m.parity.active());
    }
}
