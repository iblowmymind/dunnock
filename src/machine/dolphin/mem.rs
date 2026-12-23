//! Dolphin main storage and map (D0 Hardware Manual section 5).
//!
//! Real storage is up to 1M words in eight 128K regions, one per backplane
//! slot.  A storage card holds 64K, 96K or 128K words: each region is four
//! 32K blocks, and a 96K card leaves block 3 as a hole (5.9).  The 16K-entry
//! map translates virtual pages (`VA[2:15]`) to a 12-bit real page plus the
//! flags LogSE, WP, Dirty and Ref (5.4).

use crate::machine::alto_keyboard::KEYBOARD;
use crate::machine::key_watch::KeyWatch;

/// A map entry: flags in bits 0-3 (LogSE, WP, Dirty, Ref), real page in
/// bits 4-15 (MSB-first bit numbering).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapEntry(pub u16);

impl MapEntry {
    pub fn page(self) -> u16 {
        self.0 & 0x0fff
    }
    pub fn wp(self) -> bool {
        self.0 & 0x4000 != 0
    }
    pub fn dirty(self) -> bool {
        self.0 & 0x2000 != 0
    }
    pub fn referenced(self) -> bool {
        self.0 & 0x1000 != 0
    }
    /// WP = Dirty = 1, Ref = 0 marks a vacant entry.
    pub fn vacant(self) -> bool {
        self.0 & 0x7000 == 0x6000
    }
}

pub struct Storage {
    words: Vec<u16>,
    /// Present 32K blocks, indexed by real address bits `[0:4]`.
    present: [bool; 32],
    pub map: Vec<MapEntry>,
    /// Where the microcode puts the keyboard, by virtual address.
    pub keys: KeyWatch,
}

impl Storage {
    /// `cards` gives the size in K words of the card in each memory slot,
    /// in slot order (64, 96 or 128).
    pub fn new(cards: &[u32]) -> Storage {
        let mut present = [false; 32];
        for (slot, &k) in cards.iter().enumerate().take(8) {
            let blocks = (k / 32).min(4) as usize;
            for b in 0..blocks {
                present[slot * 4 + b] = true;
            }
        }
        Storage { words: vec![0; 1 << 20], present, map: vec![MapEntry(0); 1 << 14], keys: KeyWatch::new(KEYBOARD) }
    }

    pub fn total_words(&self) -> usize {
        self.present.iter().filter(|p| **p).count() * 32 * 1024
    }

    #[inline]
    fn exists(&self, real: u32) -> bool {
        self.present[((real >> 15) & 31) as usize]
    }

    /// Read a word; None if the storage does not exist (the memory then
    /// reports an uncorrectable error).
    #[inline]
    pub fn read(&self, real: u32) -> Option<u16> {
        let a = real & 0xf_ffff;
        if self.exists(a) {
            Some(self.words[a as usize])
        } else {
            None
        }
    }

    #[inline]
    pub fn write(&mut self, real: u32, v: u16) -> bool {
        let a = real & 0xf_ffff;
        if self.exists(a) {
            self.words[a as usize] = v;
            true
        } else {
            false
        }
    }

    /// Translate a virtual address without side effects (debugging).
    pub fn translate(&self, va: u32) -> Option<u32> {
        let e = self.map[((va >> 8) & 0x3fff) as usize];
        if e.vacant() {
            None
        } else {
            Some(((e.page() as u32) << 8) | (va & 0xff))
        }
    }

    pub fn raw(&self) -> &[u16] {
        &self.words
    }

    pub fn raw_mut(&mut self) -> &mut [u16] {
        &mut self.words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes_on_96k_cards() {
        let s = Storage::new(&[96, 96]);
        assert_eq!(s.total_words(), 192 * 1024);
        assert!(s.read(0).is_some());
        assert!(s.read(3 * 32768).is_none());
        assert!(s.read(128 * 1024).is_some());
        assert!(s.read(256 * 1024).is_none());
    }
}
