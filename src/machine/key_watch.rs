//! Watching the guest read its keyboard, so that scripted typing goes
//! exactly as fast as the guest takes it.
//!
//! On all these machines the software polls the keyboard as a few words of
//! memory, a bit a key, about sixty times a second, and compares them with
//! what it saw last. It stops looking while it swaps, scrolls or collects
//! garbage, for a fraction of a second or for several: a key that goes down
//! and up in that time was never typed. No fixed pace is safe from that.

use std::cell::Cell;

/// The memory words the guest sees its keyboard in, and its reads of them.
pub struct KeyWatch {
    /// The address of the first word.
    first: u32,
    changes: Cell<u64>,
    /// A bit for each word read since `watch`.
    read: Cell<u8>,
}

/// The words the keys are in: the Alto's four, then the 6085's further keys.
const WORDS: u32 = 7;
/// The words every guest's full look at its keyboard takes in. BravoX also
/// reads the two with the Shift keys by themselves, and in a busy moment
/// does only that: then it has not seen a key.
const LOOK: u8 = 0b1111;

impl KeyWatch {
    pub const fn new(first: u32) -> KeyWatch {
        KeyWatch { first, changes: Cell::new(0), read: Cell::new(0) }
    }

    /// The word at `word` is now something else.
    #[inline]
    pub fn changed(&self, word: u32) {
        if word.wrapping_sub(self.first) < WORDS {
            self.changes.set(self.changes.get() + 1);
        }
    }

    /// The guest reads the word at `word`.
    #[inline]
    pub fn read(&self, word: u32) {
        let i = word.wrapping_sub(self.first);
        if i < WORDS {
            self.read.set(self.read.get() | 1 << i);
        }
    }

    /// How often a keyboard word has changed.
    pub fn changes(&self) -> u64 {
        self.changes.get()
    }

    /// Watch for a look at the keyboard from now on.
    pub fn watch(&self) {
        self.read.set(0);
    }

    /// Whether the guest has looked at the whole keyboard since `watch`.
    pub fn looked(&self) -> bool {
        self.read.get() & LOOK == LOOK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_look_at_all_four_main_words_counts() {
        let keys = KeyWatch::new(100);
        // The two with the Shift keys, read again and again.
        for word in [102, 103, 102, 103] {
            keys.read(word);
        }
        assert!(!keys.looked());
        keys.read(100);
        keys.read(101);
        assert!(keys.looked());
        keys.watch();
        assert!(!keys.looked(), "a new watch starts afresh");
    }

    #[test]
    fn words_that_are_not_the_keyboard_are_not_noticed() {
        let keys = KeyWatch::new(100);
        for word in [0, 99, 100 + WORDS, u32::MAX] {
            keys.changed(word);
            keys.read(word);
        }
        assert_eq!((keys.changes(), keys.read.get()), (0, 0));
        keys.changed(100);
        keys.changed(100 + WORDS - 1);
        assert_eq!(keys.changes(), 2);
    }
}
