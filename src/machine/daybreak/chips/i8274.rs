//! Intel 8274 multi-protocol serial controller: the 6085's two RS232C ports
//! (I/O 40h channel A data, 42h channel B data, 44h channel A command/status,
//! 46h channel B command/status).  Channel A is the DTE (modem) port,
//! channel B the DCE (local printer) port; the 8254's counters 0 and 1 make
//! their baud clocks.
//!
//! Modelled at the register level: write registers WR0-WR7 through the WR0
//! pointer, read registers RR0-RR2, transmission that takes one character
//! time, and received characters supplied by the host.  Interrupts (master
//! 8259 IR4) are raised for received characters, an empty transmit buffer
//! and changes of the external status when enabled in WR1.
//!
//! In the bit-synchronous (SDLC) mode the line carries frames.  Flags, zero
//! insertion and the check sequence are the chip's work and never reach the
//! host: a frame is sent when the transmitter runs dry with the underrun/EOM
//! latch reset, and a received one arrives a character at a time, followed
//! by the two of its check sequence.  Byte-synchronous (BSC) is not modelled.
//!
//! The 8010's RS232C option has a Zilog Z80-SIO/2 instead, which differs only
//! where software can see it here: how "status affects vector" encodes the
//! cause ([`Part`]).

use std::collections::VecDeque;

/// Time to send one character: ten bits at 9600 baud.
pub const TX_CHAR_NS: u64 = 1_041_667;

/// Which chip this is: the Intel 8274 or the Zilog Z80-SIO it copies.  With
/// "status affects vector" set the 8274 puts the cause in V2-V0 (8086 mode)
/// or V4-V2 (8085 modes, WR2A); the Z80-SIO always puts it in V3-V1, and
/// reads "channel B special receive condition" (011) when nothing is
/// pending.  The 8010's IOP handler masks the vector with 0EH and jumps
/// through an eight-entry table on that basis (Domino RS232CInterrupts.asm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    I8274,
    Z80Sio,
}

/// Time to send one character of a frame: no start and stop bits.
const FRAME_CHAR_NS: u64 = TX_CHAR_NS / 10 * 8;

/// The longest frame taken from the host.
pub const MAX_FRAME: usize = 2048;

/// What a channel asks for service about, as "status affects vector" codes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    TxEmpty = 0,
    External = 1,
    RxCharacter = 2,
    /// The character waiting is the last of a frame.
    EndOfFrame = 3,
}

/// A received character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Received {
    byte: u8,
    ends_frame: bool,
}

#[derive(Clone, Debug)]
pub struct Channel {
    wr: [u8; 8],
    pointer: u8,
    rx: VecDeque<Received>,
    tx_int_pending: bool,
    external_int_pending: bool,
    /// The modem's carrier and clear to send.
    carrier: bool,
    /// The transmit underrun/EOM latch: set once a frame has been ended.
    end_of_message: bool,
    /// The frame being sent, and when it ends unless a character comes first.
    tx_frame: Vec<u8>,
    tx_underrun_at: Option<u64>,
    /// Frames the guest transmitted, for the host to collect.
    frames: Vec<Vec<u8>>,
    /// The frame arriving on the line, and when its next character is in.
    rx_line: VecDeque<Received>,
    rx_next_at: u64,
    /// A frame's last character was read: RR1 says so until an error reset.
    frame_ended: bool,
    /// The transmitter is sending a character until this time (ns).
    tx_busy_until: Option<u64>,
    /// Bytes the guest transmitted, for the host to collect.
    pub output: Vec<u8>,
    /// Time to send an asynchronous character (ns); 0 means [`TX_CHAR_NS`].
    char_ns: u64,
}

impl Default for Channel {
    fn default() -> Channel {
        Channel {
            wr: [0; 8],
            pointer: 0,
            rx: VecDeque::new(),
            tx_int_pending: false,
            external_int_pending: false,
            carrier: true,
            end_of_message: true,
            tx_frame: Vec::new(),
            tx_underrun_at: None,
            frames: Vec::new(),
            rx_line: VecDeque::new(),
            rx_next_at: 0,
            frame_ended: false,
            tx_busy_until: None,
            output: Vec::new(),
            char_ns: 0,
        }
    }
}

impl Channel {
    /// Put into the bit-synchronous mode (WR4: no stop bits, SDLC).
    fn synchronous(&self) -> bool {
        self.wr[4] & 0x3c == 0x20
    }

    fn char_time(&self) -> u64 {
        match (self.char_ns, self.synchronous()) {
            (0, true) => FRAME_CHAR_NS,
            (0, false) => TX_CHAR_NS,
            // Eight bits of one clock each, where an asynchronous character
            // is ten of sixteen.
            (ns, true) => (ns * 8 / (10 * 16)).max(1),
            (ns, false) => ns,
        }
    }

    fn rr0(&self) -> u8 {
        let mut s = if self.carrier { 0x08 | 0x20 } else { 0 }; // DCD, CTS
        if self.end_of_message && self.synchronous() {
            s |= 0x40;
        }
        if self.tx_busy_until.is_none() {
            s |= 0x04; // Tx buffer empty
        }
        if !self.rx.is_empty() {
            s |= 0x01;
        }
        if self.tx_int_pending || self.external_int_pending || !self.rx.is_empty() {
            s |= 0x02; // interrupt pending (channel A only on the real part)
        }
        s
    }

    /// RR1: all sent, and whether the character waiting or the one last read
    /// ends a frame (always one of whole octets, with a good check sequence).
    fn rr1(&self) -> u8 {
        let ends = self.frame_ended || self.rx.front().is_some_and(|c| c.ends_frame);
        0x01 | if self.synchronous() { 0x06 } else { 0 } | if ends { 0x80 } else { 0 }
    }

    /// The modem's carrier comes or goes.
    fn set_carrier(&mut self, on: bool) {
        if self.carrier != on {
            self.carrier = on;
            self.external_changed();
            if !on {
                self.rx_line.clear();
            }
        }
    }

    fn external_changed(&mut self) {
        self.external_int_pending = self.wr[1] & 0x01 != 0;
    }

    fn rx_enabled(&self) -> bool {
        self.wr[3] & 0x01 != 0
    }
    fn tx_enabled(&self) -> bool {
        self.wr[5] & 0x08 != 0
    }

    /// Channel reset: what was sent still reaches the host, and the modem
    /// and the clock are outside the chip.
    fn reset(&mut self) {
        let (output, frames) = (std::mem::take(&mut self.output), std::mem::take(&mut self.frames));
        *self = Channel { output, frames, carrier: self.carrier, char_ns: self.char_ns, ..Channel::default() };
    }

    fn write_control(&mut self, v: u8) {
        let reg = self.pointer;
        self.pointer = 0;
        if reg == 0 {
            self.pointer = v & 7;
            if v & 0xc0 == 0xc0 {
                self.end_of_message = false;
            }
            match (v >> 3) & 7 {
                1 => {
                    // Send abort: the frame begun is worth nothing.
                    self.tx_frame.clear();
                    self.tx_underrun_at = None;
                }
                2 => self.external_int_pending = false,
                3 => self.reset(),
                5 => self.tx_int_pending = false, // reset Tx interrupt pending
                // Error reset: a frame's last character is one like any
                // other now, and asks to be read.  The 6085's IOP notes the
                // end of the frame first and takes the character after it.
                6 => {
                    self.frame_ended = false;
                    if let Some(c) = self.rx.front_mut() {
                        c.ends_frame = false;
                    }
                }
                _ => {}
            }
        } else {
            self.wr[reg as usize] = v;
            // Enter hunt phase: wait for the next frame to begin.
            if reg == 3 && v & 0x10 != 0 {
                while self.rx_line.pop_front().is_some_and(|c| !c.ends_frame) {}
            }
        }
    }

    fn read_status(&mut self, rr2: u8) -> u8 {
        let reg = self.pointer;
        self.pointer = 0;
        match reg {
            0 => self.rr0(),
            1 => self.rr1(),
            2 => rr2,
            _ => 0,
        }
    }

    /// A character for the transmitter: writing the buffer clears the
    /// transmit interrupt, which comes back once the character has gone, so
    /// the interrupt line makes a fresh edge for every character.
    fn write_data(&mut self, v: u8, now: u64) {
        if self.tx_enabled() {
            if self.synchronous() {
                if self.tx_frame.len() < MAX_FRAME {
                    self.tx_frame.push(v);
                }
            } else {
                self.output.push(v);
            }
        }
        if self.output.len() > 1 << 16 {
            self.output.drain(..1 << 15);
        }
        self.tx_int_pending = false;
        self.tx_busy_until = Some(now + self.char_time());
        self.tx_underrun_at = self.synchronous().then_some(now + 2 * self.char_time());
    }

    /// The transmitter ran dry: the chip sends the check sequence and the
    /// closing flag, unless the frame had been ended before.  The transmit
    /// buffer counts as full until the check sequence has gone, and then
    /// interrupts once more, which is how the guest learns that the frame is
    /// out: the 6085's driver otherwise waits two seconds and sends again.
    fn underrun(&mut self, now: u64) {
        let frame = std::mem::take(&mut self.tx_frame);
        if !self.end_of_message {
            self.end_of_message = true;
            self.external_changed();
            self.tx_busy_until = Some(now + 2 * self.char_time());
            if self.frames.len() < 64 {
                self.frames.push(frame);
            }
        }
    }

    fn tick(&mut self, now: u64) {
        if let Some(t) = self.tx_busy_until {
            if now >= t {
                self.tx_busy_until = None;
                self.tx_int_pending = self.wr[1] & 0x02 != 0;
            }
        }
        if self.tx_underrun_at.is_some_and(|t| now >= t) {
            self.tx_underrun_at = None;
            self.underrun(now);
        }
        if !self.rx_line.is_empty() && self.rx.is_empty() && now >= self.rx_next_at {
            self.rx_next_at = now + self.char_time();
            let c = self.rx_line.pop_front();
            self.rx.extend(c.filter(|_| self.rx_enabled()));
        }
    }

    fn read_data(&mut self) -> u8 {
        let Some(c) = self.rx.pop_front() else { return 0 };
        self.frame_ended |= c.ends_frame;
        c.byte
    }

    fn rx_interrupt(&self) -> bool {
        !self.rx.is_empty() && self.rx_enabled() && self.wr[1] & 0x18 != 0
    }

    fn interrupt(&self) -> bool {
        self.tx_int_pending || self.external_int_pending || self.rx_interrupt()
    }

    /// The causes pending, the most urgent first.
    fn causes(&self) -> impl Iterator<Item = Cause> {
        let rx = match self.rx.front() {
            Some(c) if self.rx_interrupt() => Some(if c.ends_frame { Cause::EndOfFrame } else { Cause::RxCharacter }),
            _ => None,
        };
        [rx, self.tx_int_pending.then_some(Cause::TxEmpty), self.external_int_pending.then_some(Cause::External)].into_iter().flatten()
    }
}

#[derive(Clone, Debug, Default)]
pub struct I8274 {
    pub part: Part,
    pub a: Channel,
    pub b: Channel,
    /// DUNNOCK_8274_LOG: log register accesses.
    pub log: bool,
    now: u64,
    /// The 8274's interrupt acknowledged by reading RR2 and not ended yet:
    /// the chip asks for no other until then, and so makes a new edge.
    in_service: bool,
}

impl I8274 {
    pub fn new() -> I8274 {
        I8274 { log: std::env::var_os("DUNNOCK_8274_LOG").is_some(), ..I8274::default() }
    }

    pub fn reset(&mut self) {
        self.a.reset();
        self.b.reset();
        self.in_service = false;
    }

    /// A Z80-SIO, as on the 8010's RS232C option.
    pub fn z80_sio() -> I8274 {
        I8274 { part: Part::Z80Sio, ..I8274::new() }
    }

    /// The time an asynchronous character takes (ns): 160 of the baud-rate
    /// generator's clocks.
    pub fn set_char_time(&mut self, ns: u64) {
        self.a.char_ns = ns;
        self.b.char_ns = ns;
    }

    pub fn handles(port: u16) -> bool {
        matches!(port, 0x40 | 0x42 | 0x44 | 0x46)
    }

    /// RR2 of channel B: the interrupt vector (WR2B), with the cause of the
    /// highest-priority pending interrupt in it when WR1B "status affects
    /// vector" is set: V2-V0 in 8086 mode, V4-V2 in the 8085 modes (WR2A
    /// bits 3-4). Codes: a channel's [`Cause`], and 4 more for channel A.
    fn rr2(&self) -> u8 {
        let vector = self.b.wr[2];
        if self.b.wr[1] & 0x04 == 0 {
            return vector;
        }
        // Receive before transmit before external status.  Channel A goes
        // before B in all of them on the Z80-SIO; on the 8274 only within
        // each, its transmitter before B's receiver when WR2A bit 2 is 0.
        let a = self.a.causes().map(|c| (true, c));
        let b = self.b.causes().map(|c| (false, c));
        let rank = |&(channel_a, cause): &(bool, Cause)| {
            let kind = match cause {
                Cause::RxCharacter | Cause::EndOfFrame => 0,
                Cause::TxEmpty => 1,
                Cause::External => 2,
            };
            let channel = u8::from(!channel_a);
            match self.part {
                Part::Z80Sio => channel * 3 + kind,
                Part::I8274 if kind == 2 => 4 + channel,
                Part::I8274 if self.a.wr[2] & 0x04 == 0 => channel * 2 + kind,
                Part::I8274 => kind * 2 + channel,
            }
        };
        let code = a.chain(b).min_by_key(rank).map(|(channel_a, cause)| cause as u8 | if channel_a { 4 } else { 0 });
        match self.part {
            Part::Z80Sio => (vector & !0x0e) | (code.unwrap_or(3) << 1),
            Part::I8274 if self.a.wr[2] & 0x18 == 0x10 => (vector & !0x07) | code.unwrap_or(7),
            Part::I8274 => (vector & !0x1c) | (code.unwrap_or(7) << 2),
        }
    }

    pub fn read(&mut self, port: u16) -> u8 {
        let vector = self.rr2();
        match port {
            0x40 => self.a.read_data(),
            0x42 => self.b.read_data(),
            // RR0's interrupt-pending bit (channel A only) ORs every pending
            // interrupt of the chip (IOPKernl.asm ClearAndDismissInterrupt).
            0x44 => {
                let reg = self.a.pointer;
                let v = self.a.read_status(0);
                if reg == 0 && self.b.interrupt() { v | 0x02 } else { v }
            }
            _ => {
                let acknowledges = self.b.pointer == 2 && self.part == Part::I8274;
                self.in_service |= acknowledges && self.interrupt();
                self.b.read_status(vector)
            }
        }
    }

    pub fn write(&mut self, port: u16, v: u8) {
        match port {
            0x40 => self.a.write_data(v, self.now),
            0x42 => self.b.write_data(v, self.now),
            0x44 => {
                // End of interrupt, or a reset of channel A.
                if self.a.pointer == 0 && matches!(v >> 3 & 7, 3 | 7) {
                    self.in_service = false;
                }
                self.a.write_control(v);
            }
            _ => self.b.write_control(v),
        }
    }

    /// Advance the transmitters to `now` (ns).
    pub fn tick(&mut self, now: u64) {
        self.now = now;
        self.a.tick(now);
        self.b.tick(now);
    }

    /// Characters waiting to be read on channel A (`false`) or B (`true`).
    pub fn rx_pending(&self, channel_b: bool) -> usize {
        if channel_b { self.b.rx.len() } else { self.a.rx.len() }
    }

    /// A character arrives on channel A (`false`) or B (`true`).
    pub fn receive(&mut self, channel_b: bool, v: u8) {
        let c = if channel_b { &mut self.b } else { &mut self.a };
        if c.rx.len() < 256 {
            c.rx.push_back(Received { byte: v, ends_frame: false });
        }
    }

    fn channel(&mut self, channel_b: bool) -> &mut Channel {
        if channel_b { &mut self.b } else { &mut self.a }
    }

    /// Whether the guest put channel A (`false`) or B (`true`) into the
    /// bit-synchronous mode, in which frames cross the line, not characters.
    pub fn synchronous(&self, channel_b: bool) -> bool {
        if channel_b { self.b.synchronous() } else { self.a.synchronous() }
    }

    /// The frames sent since the last call, without their check sequences.
    pub fn take_frames(&mut self, channel_b: bool) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.channel(channel_b).frames)
    }

    /// Whether the line is free for the next frame to arrive.
    pub fn wants_frame(&self, channel_b: bool) -> bool {
        if channel_b { self.b.rx_line.is_empty() } else { self.a.rx_line.is_empty() }
    }

    /// A frame arrives, at the line's speed.
    pub fn receive_frame(&mut self, channel_b: bool, frame: &[u8]) {
        let c = self.channel(channel_b);
        let fcs = frame_check(frame).to_le_bytes();
        c.rx_line.extend(frame.iter().take(MAX_FRAME).chain(&fcs).map(|&byte| Received { byte, ends_frame: false }));
        if let Some(last) = c.rx_line.back_mut() {
            last.ends_frame = true;
        }
    }

    /// The modem's carrier and clear to send.
    pub fn set_carrier(&mut self, channel_b: bool, on: bool) {
        self.channel(channel_b).set_carrier(on);
    }

    /// The RS232CIntReq line (master 8259 IR4).
    pub fn interrupt(&self) -> bool {
        !self.in_service && (self.a.interrupt() || self.b.interrupt())
    }
}

/// The HDLC frame check sequence (ISO 3309).
fn frame_check(frame: &[u8]) -> u16 {
    !frame.iter().fold(0xffff, |crc, &b| (0..8).fold(crc ^ u16::from(b), |c, _| if c & 1 != 0 { c >> 1 ^ 0x8408 } else { c >> 1 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 6085's IOP as it sets channel A up for VP RemoteCom.
    fn synchronous() -> I8274 {
        let mut m = I8274::new();
        for v in [0x02, 0x14, 0x04, 0x20, 0x01, 0x13, 0x03, 0xd9, 0x05, 0xeb, 0x07, 0x7e, 0x50, 0x90, 0x30] {
            m.write(0x44, v);
        }
        m.write(0x46, 0x01);
        m.write(0x46, 0x04);
        m
    }

    fn cause(m: &mut I8274) -> u8 {
        m.write(0x46, 0x02);
        let cause = m.read(0x46) & 7;
        assert!(!m.interrupt(), "one at a time");
        m.write(0x44, 0x38);
        cause
    }

    #[test]
    fn a_frame_ends_when_the_transmitter_runs_dry() {
        let mut m = synchronous();
        m.write(0x44, 0x80);
        m.write(0x40, 0x00);
        m.write(0x44, 0xc0); // reset the underrun/EOM latch
        m.tick(FRAME_CHAR_NS);
        assert_eq!(cause(&mut m), 4, "transmit buffer empty");
        m.write(0x40, 0x0a);
        m.tick(2 * FRAME_CHAR_NS);
        m.write(0x44, 0x28); // no more characters
        assert!(!m.interrupt() && m.take_frames(false).is_empty());
        m.tick(3 * FRAME_CHAR_NS);
        assert_eq!(cause(&mut m), 5, "external status: the frame has been ended");
        assert_eq!(m.read(0x44) & 0x40, 0x40);
        assert_eq!(m.take_frames(false), [[0x00, 0x0a]]);
        assert!(m.a.output.is_empty(), "nothing goes out as characters");
        m.write(0x44, 0x10);
        assert!(!m.interrupt());
        assert_eq!(m.read(0x44) & 0x04, 0, "the check sequence is going out");
        m.tick(5 * FRAME_CHAR_NS);
        assert_eq!(m.read(0x44) & 0x04, 0x04);
        assert_eq!(cause(&mut m), 4, "ready for the next frame");
        m.write(0x44, 0x28);
        m.tick(9 * FRAME_CHAR_NS);
        assert!(!m.interrupt() && m.take_frames(false).is_empty(), "and only once");
    }

    #[test]
    fn a_received_frame_comes_at_the_lines_speed_and_its_last_character_says_so() {
        let mut m = synchronous();
        m.receive_frame(false, b"123456789");
        let mut got = Vec::new();
        for i in 0..11u64 {
            m.tick(i * FRAME_CHAR_NS);
            let last = i == 10;
            assert_eq!(cause(&mut m), if last { 7 } else { 6 });
            m.write(0x44, 0x01);
            assert_eq!(m.read(0x44) & 0x80 != 0, last, "RR1: end of frame");
            got.push(m.read(0x40));
            m.tick(i * FRAME_CHAR_NS + 1);
            assert!(!m.interrupt(), "the next character is not in yet");
        }
        assert_eq!(got, b"123456789\x6e\x90", "the check value of ISO 3309");
        assert!(m.wants_frame(false));
    }

    #[test]
    fn an_error_reset_makes_a_frames_last_character_an_ordinary_one() {
        let mut m = synchronous();
        m.receive_frame(false, &[]);
        m.tick(0);
        let first = m.read(0x40);
        m.tick(FRAME_CHAR_NS);
        assert_eq!(cause(&mut m), 7);
        // The 6085's IOP: error reset, then reset Rx CRC checker.
        m.write(0x44, 0x30);
        m.write(0x44, 0x40);
        assert_eq!(cause(&mut m), 6);
        assert_eq!(u16::from_le_bytes([first, m.read(0x40)]), frame_check(&[]));
        assert!(!m.interrupt());
    }

    /// The 8010's IOP reads a frame's last character and then asks RR1 what
    /// it was; told nothing, it took the frame for one still coming, and
    /// the Services Mail Gateway stalled.
    #[test]
    fn the_end_of_a_frame_can_be_asked_for_after_its_last_character_was_read() {
        let mut m = synchronous();
        m.receive_frame(false, &[]);
        for (at, last) in [(0, false), (FRAME_CHAR_NS, true)] {
            m.tick(at);
            m.read(0x40);
            m.write(0x44, 0x01);
            assert_eq!(m.read(0x44) & 0x80 != 0, last);
        }
        m.write(0x44, 0x30);
        m.write(0x44, 0x01);
        assert_eq!(m.read(0x44) & 0x80, 0, "until an error reset");
    }

    /// Services 11.0 loads its generator with 192 for 9600 bits a second,
    /// which came out as 600.
    #[test]
    fn a_synchronous_character_takes_eight_clocks_of_the_generator() {
        let mut m = synchronous();
        m.set_char_time(192 * 160 * 1_000_000_000 / 1_843_200);
        m.receive_frame(false, &[1, 2]);
        m.tick(0);
        assert_eq!(m.read(0x40), 1);
        m.tick(8 * 1_000_000_000 / 9600);
        assert_eq!(m.read(0x40), 2);
    }

    #[test]
    fn losing_the_carrier_interrupts_the_guest_and_drops_the_frame_on_the_line() {
        let mut m = synchronous();
        m.receive_frame(false, b"half");
        m.set_carrier(false, false);
        assert_eq!(cause(&mut m), 5);
        assert_eq!(m.read(0x44) & 0x28, 0, "no carrier, not clear to send");
        m.write(0x44, 0x10);
        m.tick(FRAME_CHAR_NS);
        assert!(!m.interrupt());
        m.set_carrier(false, true);
        assert_eq!(m.read(0x44) & 0x28, 0x28);
    }

    #[test]
    fn registers_and_transmit() {
        let mut m = I8274::new();
        m.write(0x46, 0x18); // channel B reset
        m.write(0x46, 0x05); // pointer 5
        m.write(0x46, 0x68); // Tx enable, 8 bits
        m.write(0x46, 0x02); // pointer 2
        m.write(0x46, 0x40); // vector
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46), 0x40);
        assert_eq!(m.read(0x46) & 0x04, 0x04, "Tx empty");
        m.write(0x42, b'A');
        assert_eq!(m.b.output, b"A");
        m.receive(true, 0x55);
        assert_eq!(m.read(0x46) & 1, 1);
        assert_eq!(m.read(0x42), 0x55);
    }

    /// The 8010's handler masks the vector with 0EH and jumps on it:
    /// 0 B transmit, 4 B receive, 6 nothing, 8 A transmit, C A receive.
    /// Read as an 8274's, a received character dispatched to "B transmit".
    #[test]
    fn a_z80_sio_puts_the_cause_in_vector_bits_three_to_one() {
        let mut m = I8274::z80_sio();
        m.write(0x46, 0x02);
        m.write(0x46, 0x00); // vector 0
        m.write(0x46, 0x01);
        m.write(0x46, 0x04 | 0x02); // status affects vector, Tx int enable
        m.write(0x44, 0x03);
        m.write(0x44, 0x01); // channel A Rx enable
        m.write(0x44, 0x01);
        m.write(0x44, 0x10); // channel A interrupt on all Rx characters
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46) & 0x0e, 0x06, "nothing pending");
        m.receive(false, b'x');
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46) & 0x0e, 0x0c, "channel A receive");
        assert_eq!(m.read(0x40), b'x');
        m.write(0x46, 0x05);
        m.write(0x46, 0x08); // channel B Tx enable
        m.write(0x42, b'y');
        m.tick(TX_CHAR_NS);
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46) & 0x0e, 0x00, "channel B transmit buffer empty");
    }

    #[test]
    fn the_character_time_follows_the_baud_rate() {
        let mut m = I8274::new();
        m.set_char_time(10 * TX_CHAR_NS);
        m.write(0x46, 0x01);
        m.write(0x46, 0x02);
        m.write(0x46, 0x05);
        m.write(0x46, 0x08);
        m.write(0x42, b'A');
        m.tick(TX_CHAR_NS);
        assert!(!m.interrupt(), "still sending at a tenth of the speed");
        m.tick(10 * TX_CHAR_NS);
        assert!(m.interrupt());
    }

    #[test]
    fn status_affects_vector_reports_the_cause() {
        let mut m = I8274::new();
        // As the 6085's IOP sets it up: 8086 mode, non-vectored, vector 0,
        // status affects vector; channel A Tx interrupts on.
        m.write(0x44, 0x02);
        m.write(0x44, 0x14);
        m.write(0x46, 0x02);
        m.write(0x46, 0x00);
        m.write(0x46, 0x01);
        m.write(0x46, 0x04);
        m.write(0x44, 0x05);
        m.write(0x44, 0x68); // Tx enable
        m.write(0x44, 0x01);
        m.write(0x44, 0x02); // Tx interrupt enable
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46), 0x07, "nothing pending");
        m.write(0x40, b'H');
        assert!(!m.interrupt(), "sending");
        m.tick(TX_CHAR_NS);
        assert!(m.interrupt(), "sent");
        m.write(0x46, 0x02);
        assert_eq!(m.read(0x46), 0x04, "channel A transmit buffer empty");
        m.write(0x44, 0x28); // reset Tx interrupt pending
        assert!(!m.interrupt());
    }
}
