//! The 860's printer, a daisy-wheel printer on a serial line of its own:
//! 4800 baud, 8 bits and odd parity, by an 8274 at CC (control) and CD
//! (data) whose clock is counter 0 of an 8254 at C4-C7.  The software
//! sends commands of three bytes by DMA, and the printer answers with a
//! status byte.  The diagnostics disc (DM439) shows what each command and
//! each status bit is; docs/xerox-860.md has them.

use crate::host::print::daisy::Daisy;
use crate::machine::daybreak::chips::i8254::I8254;

/// A byte on the line: 11 bits at 4800 baud.
pub const BYTE_NS: u64 = 11 * 1_000_000_000 / 4808;
/// The carriage moves in 1/120 inch.
const CARRIAGE_UNITS: i32 = 120;

/// The status: ready, nothing wrong, no paper feeder.
const READY: u8 = 0x80;
/// The answer to a self test that found nothing.
const PASSED: u8 = 0xc0;

/// Commands.
const STATUS: u8 = 0x01;
const RESTORE: u8 = 0x06;
const STRIKE: u8 = 0x08;
const CARRIAGE: u8 = 0x10;
const PAPER: u8 = 0x20;
const ECHO: u8 = 0x40;
const SELF_TEST: u8 = 0x80;
/// The sign of a move, the same bit of the last byte that lifts the ribbon
/// for a strike.
const SIGN: u16 = 0x8000;

pub struct Printer {
    pub timer: I8254,
    /// The printer's side of the command under way.
    command: Vec<u8>,
    /// What it last said.
    pub answer: u8,
    pub(super) daisy: Daisy,
}

impl Printer {
    pub fn new() -> Printer {
        Printer { timer: I8254::new(), command: Vec::new(), answer: READY, daisy: Daisy::new("Xerox 860 printer", CARRIAGE_UNITS) }
    }

    /// Bytes arrive from the machine.  Returns whether the printer answered.
    pub fn receive(&mut self, bytes: &[u8], now: u64) -> bool {
        let mut answered = false;
        for &b in bytes {
            self.command.push(b);
            if let [command, low, high] = self.command[..] {
                self.command.clear();
                if let Some(answer) = self.act(command, u16::from_le_bytes([low, high]), now) {
                    self.answer = answer;
                    answered = true;
                }
            }
        }
        answered
    }

    fn act(&mut self, command: u8, operand: u16, now: u64) -> Option<u8> {
        let [low, high] = operand.to_le_bytes();
        let steps = i32::from(operand & 0x0fff) * if operand & SIGN == 0 { 1 } else { -1 };
        match command {
            STATUS => return Some(READY),
            // The software restores the printer when the operator starts it,
            // with a sheet in place.
            RESTORE => {
                self.daisy.eject(now);
                self.daisy.home();
            }
            STRIKE => {
                if let Some(ch) = WHEEL.chars().nth(low.into()).filter(|&c| c != ' ') {
                    self.daisy.strike(ch, now);
                }
            }
            CARRIAGE => self.daisy.move_carriage(steps),
            PAPER => self.daisy.move_paper(steps, now),
            ECHO => return Some(high),
            SELF_TEST => return Some(PASSED),
            _ => {}
        }
        None
    }

    pub fn poll(&mut self, now: u64) {
        self.daisy.poll(now);
    }
}

/// The characters around the standard print wheel, from the word
/// processor's table.  Legal and ASCII wheels have a few others, and nothing
/// tells the printer which wheel the operator put in.
pub(super) const WHEEL: &str = r##"    #9876504321¼.%,&(@)½qzxkbpygvuchdaenorwtQsXjmiKfYlW[G]M!C-U"D/O:R;HIN'FJLTA?E*S_V+P=B$Z¢"##;
