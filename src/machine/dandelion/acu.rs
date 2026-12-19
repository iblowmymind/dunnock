//! The automatic calling unit on the 8010's RS366 port.
//!
//! The handshake is the Pilot dialler's (DialupImpl.mesa): with power
//! indication on and the data line free, the head raises call request,
//! waits for present-next-digit, puts a digit up with digit present, waits
//! for present-next-digit to drop, takes digit present down, and so on for
//! each digit; then it waits for call origination status, which says the
//! data set has the line.  The IOP writes call request and digit present
//! inverted (Domino SIOSubs.asm SetRS366 XORs them with 30H), so the
//! register bits are active low.
//!
//! The unit here answers every call: it takes digits as fast as they come,
//! and the call goes through on end-of-number (digit 12) or when no digit
//! has come for `END_OF_NUMBER_NS`.  The number dialled is shown on the
//! port's console and in the machine status.

/// RS366 register bits as written (Domino SysDefs.asm), active low.
const CALL_REQUEST: u8 = 0x20;
const DIGIT_PRESENT: u8 = 0x10;
const DIGIT: u8 = 0x0f;

/// RS366 register bits as read (Domino SysDefs.asm).
const DATA_LINE_OCCUPIED: u8 = 0x10;
const PRESENT_NEXT_DIGIT: u8 = 0x08;
const CALL_ORIGINATION_STATUS: u8 = 0x04;
const POWER_INDICATION: u8 = 0x01;

/// RS-366 end-of-number code ('=' in DialupImpl.mesa).
const END_OF_NUMBER: u8 = 12;

/// How long after the last digit the unit stops waiting for another.
pub const END_OF_NUMBER_NS: u64 = 3_000_000_000;

/// Longest number kept (DialupImpl.mesa refuses more than 31 characters).
const MAX_DIGITS: usize = 32;

#[derive(Debug, PartialEq)]
pub enum Acu {
    /// On hook: no call requested.
    Idle,
    /// Call requested and digits coming in.
    Dialling { number: String, step: DigitStep },
    /// The call went through: the data set has the line until call request
    /// drops.
    Connected { number: String },
}

/// Where the unit is in taking one digit.
#[derive(Debug, PartialEq)]
pub enum DigitStep {
    /// Asking for the next digit (present-next-digit up); `since` is when
    /// it started asking, once the poll has seen it.
    Asking { since: Option<u64> },
    /// Took a digit; waiting for digit present to drop.
    Taken,
}

/// What a write did that the user should hear about.
pub enum Event {
    None,
    Connected,
}

impl Acu {
    /// The status bits the unit drives.
    pub fn status(&self) -> u8 {
        POWER_INDICATION
            | match self {
                Acu::Idle => 0,
                Acu::Dialling { step: DigitStep::Asking { .. }, .. } => DATA_LINE_OCCUPIED | PRESENT_NEXT_DIGIT,
                Acu::Dialling { step: DigitStep::Taken, .. } => DATA_LINE_OCCUPIED,
                Acu::Connected { .. } => DATA_LINE_OCCUPIED | CALL_ORIGINATION_STATUS,
            }
    }

    /// The IOP wrote the RS366 register.
    pub fn write(&mut self, v: u8) -> Event {
        let call = v & CALL_REQUEST == 0;
        let present = v & DIGIT_PRESENT == 0;
        if !call {
            *self = Acu::Idle;
            return Event::None;
        }
        match self {
            Acu::Idle => *self = Acu::Dialling { number: String::new(), step: DigitStep::Asking { since: None } },
            Acu::Dialling { number, step } => match step {
                DigitStep::Asking { .. } if present => {
                    let d = v & DIGIT;
                    if d == END_OF_NUMBER {
                        return self.connect();
                    }
                    if number.len() < MAX_DIGITS {
                        number.push(Self::digit_char(d));
                    }
                    *step = DigitStep::Taken;
                }
                DigitStep::Taken if !present => *step = DigitStep::Asking { since: None },
                DigitStep::Asking { .. } | DigitStep::Taken => {}
            },
            Acu::Connected { .. } => {}
        }
        Event::None
    }

    /// Let the unit time out waiting for another digit.
    pub fn poll(&mut self, now: u64) -> Event {
        if let Acu::Dialling { number, step: DigitStep::Asking { since } } = self {
            if number.is_empty() {
                return Event::None;
            }
            match since {
                None => *since = Some(now),
                Some(t) if now.saturating_sub(*t) >= END_OF_NUMBER_NS => return self.connect(),
                Some(_) => {}
            }
        }
        Event::None
    }

    /// The number of the call in progress or made.
    pub fn number(&self) -> Option<&str> {
        match self {
            Acu::Idle => None,
            Acu::Dialling { number, .. } | Acu::Connected { number } => Some(number),
        }
    }

    fn connect(&mut self) -> Event {
        let number = self.number().unwrap_or_default().to_string();
        *self = Acu::Connected { number };
        Event::Connected
    }

    /// RS-366 digit codes: 0-9, 10 '*', 11 '#', 13 separator (wait for dial
    /// tone, shown as ','); the rest are unassigned.
    fn digit_char(d: u8) -> char {
        match d {
            0..=9 => char::from(b'0' + d),
            10 => '*',
            11 => '#',
            13 => ',',
            _ => '?',
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One register write as Domino makes it: call request and digit
    /// present inverted.
    fn set(acu: &mut Acu, call: bool, present: bool, digit: u8) -> Event {
        let v = digit | if call { 0 } else { CALL_REQUEST } | if present { 0 } else { DIGIT_PRESENT };
        acu.write(v)
    }

    /// DialupImpl.mesa's loop for one digit.
    fn dial_digit(acu: &mut Acu, digit: u8) -> Event {
        assert_ne!(acu.status() & PRESENT_NEXT_DIGIT, 0, "asks for the next digit");
        set(acu, true, false, digit);
        let e = set(acu, true, true, digit);
        if matches!(e, Event::Connected) {
            return e;
        }
        assert_eq!(acu.status() & PRESENT_NEXT_DIGIT, 0, "took the digit");
        set(acu, true, false, digit)
    }

    #[test]
    fn the_dialler_takes_digits_by_the_rs366_handshake_and_connects_on_end_of_number() {
        let mut acu = Acu::Idle;
        assert_eq!(acu.status(), POWER_INDICATION, "powered, line free");
        set(&mut acu, true, false, 0);
        assert_ne!(acu.status() & DATA_LINE_OCCUPIED, 0);
        for d in [5, 5, 5, 1, 2, 1, 2] {
            assert!(matches!(dial_digit(&mut acu, d), Event::None));
        }
        assert!(matches!(dial_digit(&mut acu, END_OF_NUMBER), Event::Connected));
        assert_ne!(acu.status() & CALL_ORIGINATION_STATUS, 0);
        assert_eq!(acu.number(), Some("5551212"));
        set(&mut acu, false, false, 0);
        assert_eq!(acu, Acu::Idle, "dropping call request frees the line");
    }

    #[test]
    fn a_number_without_end_of_number_goes_through_when_the_digits_stop() {
        let mut acu = Acu::Idle;
        set(&mut acu, true, false, 0);
        acu.poll(0);
        for d in [9, 10, 11] {
            dial_digit(&mut acu, d);
        }
        assert!(matches!(acu.poll(1_000), Event::None), "starts the wait");
        assert!(matches!(acu.poll(END_OF_NUMBER_NS), Event::None));
        assert!(matches!(acu.poll(1_000 + END_OF_NUMBER_NS), Event::Connected));
        assert_eq!(acu.number(), Some("9*#"));
    }
}
