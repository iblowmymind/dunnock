//! The boot button as the BaseBoard's microcomputer sees it: it counts
//! pushes and, 1.5 seconds after the last, acts on the count.
//!
//! The counts are those of Taft's "Dorado booting: operation and
//! mechanisms" (April 1980).  The BaseBoard program of September 1982
//! (DoradoContinuous.masm, HeBooted) differs on one: there three to six
//! pushes reload the microcode and it takes seven to shut down.  The memo
//! is what users were told, so four or more shut down here.

/// The BaseBoard acts this long after the last release.
const SETTLE_NS: u64 = 1_500_000_000;
/// A push held this long takes back the count (DoradoReset.masm,
/// CheckKbdBootButton: "user says he made a mistake").
const CANCEL_NS: u64 = 2_000_000_000;
/// How long `push` holds the button down, and then up: the memo asks for
/// 0.25 to 2.5 seconds down and at most 1.5 between pushes.
const PUSH_NS: u64 = 300_000_000;

/// What a number of pushes asks of a running Dorado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Boot {
    /// One: the running microcode boots its software again.  It keeps main
    /// memory and the disk partition, and needs the microcode running.
    Software,
    /// Two: the microcode in the control store starts over at InitMap,
    /// even if it had halted; it clears main memory.
    Microcode,
    /// Three: the BaseBoard loads Bootstrap and Initial, as at power-on.
    Full,
    /// Four or more: the power goes off until the button is pushed again.
    ShutDown,
}

impl Boot {
    /// None for no pushes.
    pub fn from_pushes(pushes: u32) -> Option<Boot> {
        match pushes {
            0 => None,
            1 => Some(Boot::Software),
            2 => Some(Boot::Microcode),
            3 => Some(Boot::Full),
            _ => Some(Boot::ShutDown),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Position {
    Up { since: u64 },
    Down { since: u64 },
}

/// The button, the pushes counted, and those `push` has still to make.
#[derive(Debug)]
pub(super) struct BootButton {
    position: Position,
    counted: u32,
    to_make: u32,
}

impl BootButton {
    pub fn new() -> BootButton {
        BootButton { position: Position::Up { since: 0 }, counted: 0, to_make: 0 }
    }

    /// The button goes down or comes up at `now`.
    pub fn set(&mut self, down: bool, now: u64) {
        match (self.position, down) {
            (Position::Up { .. }, true) => {
                self.counted += 1;
                self.position = Position::Down { since: now };
            }
            (Position::Down { since }, false) => {
                if now - since >= CANCEL_NS {
                    self.counted = 0;
                }
                self.position = Position::Up { since: now };
            }
            (Position::Up { .. }, false) | (Position::Down { .. }, true) => {}
        }
    }

    /// Have the button pushed `pushes` times, in place of any pushes
    /// counted or still to be made.  If it is down, that is the first.
    pub fn push(&mut self, pushes: u32) {
        self.counted = u32::from(matches!(self.position, Position::Down { .. }));
        self.to_make = pushes;
    }

    /// The next movement `push` asked for, if it is due: true for down.
    /// The caller makes it (`set`), so that the terminal feels it too.
    pub fn due(&mut self, now: u64) -> Option<bool> {
        match self.position {
            Position::Down { since } if self.to_make > 0 && now - since >= PUSH_NS => {
                self.to_make -= 1;
                Some(false)
            }
            Position::Up { since } if self.to_make > 0 && now - since >= PUSH_NS => Some(true),
            Position::Up { .. } | Position::Down { .. } => None,
        }
    }

    /// The count, once, when no push has followed for long enough.
    pub fn settled(&mut self, now: u64) -> Option<Boot> {
        match self.position {
            Position::Up { since } if now - since >= SETTLE_NS => Boot::from_pushes(std::mem::take(&mut self.counted)),
            Position::Up { .. } | Position::Down { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    /// Run the button for ten seconds: the downs made and what was asked.
    fn run(b: &mut BootButton, from: u64) -> (u32, Vec<Boot>) {
        let (mut downs, mut asked) = (0, Vec::new());
        for now in (from..from + 10_000 * MS).step_by(MS as usize) {
            if let Some(down) = b.due(now) {
                downs += u32::from(down);
                b.set(down, now);
            }
            asked.extend(b.settled(now));
        }
        (downs, asked)
    }

    #[test]
    fn each_number_of_pushes_is_made_and_asks_for_its_own_boot_once() {
        for (n, boot) in [(1, Boot::Software), (2, Boot::Microcode), (3, Boot::Full), (4, Boot::ShutDown)] {
            let mut b = BootButton::new();
            b.push(n);
            assert_eq!(run(&mut b, 5_000 * MS), (n, vec![boot]));
        }
    }

    #[test]
    fn a_push_held_for_two_seconds_takes_back_the_count() {
        let mut b = BootButton::new();
        for (down, at) in [(true, 0), (false, 300), (true, 600), (false, 2_600)] {
            b.set(down, at * MS);
        }
        assert_eq!(run(&mut b, 2_600 * MS), (0, vec![]));
    }

    #[test]
    fn a_new_choice_replaces_the_pushes_still_to_be_made() {
        let mut b = BootButton::new();
        b.push(4);
        for now in [400, 700, 1_000] {
            let down = b.due(now * MS).unwrap();
            b.set(down, now * MS);
        }
        // Chosen while the button is down for its second push.
        b.push(2);
        assert_eq!(run(&mut b, 1_001 * MS).1, vec![Boot::Microcode]);
    }
}
