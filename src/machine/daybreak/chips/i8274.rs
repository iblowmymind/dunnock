//! Intel 8274 multi-protocol serial controller: the 6085's two RS232C ports
//! (I/O 40h channel A data, 42h channel B data, 44h channel A command/status,
//! 46h channel B command/status).  Channel A is the DTE (modem) port,
//! channel B the DCE (local printer) port; the 8254's counters 0 and 1 make
//! their baud clocks.
//!
//! Modelled at the register level for asynchronous use: write registers
//! WR0-WR7 through the WR0 pointer, read registers RR0-RR2, transmission that
//! takes one character time (the bytes go to a host sink), and received
//! characters supplied by the host.  Interrupts (master 8259 IR4) are raised
//! for receive-character-available and transmit-buffer-empty when enabled in
//! WR1.
//!
//! The 8010's RS232C option has a Zilog Z80-SIO/2 instead, which differs only
//! where software can see it here: how "status affects vector" encodes the
//! cause ([`Part`]).

use std::collections::VecDeque;

/// Time to send one character: ten bits at 9600 baud. The IOP's handlers
/// count on it: the 6085's PC-emulation UART handler checks RR0 right after
/// its end-of-interrupt and, if the next character's interrupt is already
/// pending there, leaves the 8259's in-service bit set.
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

#[derive(Clone, Debug, Default)]
pub struct Channel {
    wr: [u8; 8],
    pointer: u8,
    rx: VecDeque<u8>,
    tx_int_pending: bool,
    /// The transmitter is sending a character until this time (ns).
    tx_busy_until: Option<u64>,
    /// Bytes the guest transmitted, for the host to collect.
    pub output: Vec<u8>,
    /// Time to send one character (ns); 0 means [`TX_CHAR_NS`].
    char_ns: u64,
}

impl Channel {
    fn rr0(&self) -> u8 {
        let mut s = 0x08 | 0x20; // DCD, CTS
        if self.tx_busy_until.is_none() {
            s |= 0x04; // Tx buffer empty
        }
        if !self.rx.is_empty() {
            s |= 0x01;
        }
        if self.tx_int_pending || !self.rx.is_empty() {
            s |= 0x02; // interrupt pending (channel A only on the real part)
        }
        s
    }

    fn rx_enabled(&self) -> bool {
        self.wr[3] & 0x01 != 0
    }
    fn tx_enabled(&self) -> bool {
        self.wr[5] & 0x08 != 0
    }

    fn write_control(&mut self, v: u8) {
        let reg = self.pointer;
        self.pointer = 0;
        if reg == 0 {
            self.pointer = v & 7;
            match (v >> 3) & 7 {
                3 => {
                    // Channel reset.
                    let out = std::mem::take(&mut self.output);
                    *self = Channel { output: out, char_ns: self.char_ns, ..Channel::default() };
                }
                5 => self.tx_int_pending = false, // reset Tx interrupt pending
                _ => {}
            }
        } else {
            self.wr[reg as usize] = v;
        }
    }

    fn read_status(&mut self, rr2: u8) -> u8 {
        let reg = self.pointer;
        self.pointer = 0;
        match reg {
            0 => self.rr0(),
            1 => 0x01, // all sent
            2 => rr2,
            _ => 0,
        }
    }

    /// A character for the transmitter: writing the buffer clears the
    /// transmit interrupt, which comes back once the character has gone, so
    /// the interrupt line makes a fresh edge for every character.
    fn write_data(&mut self, v: u8, now: u64) {
        if self.tx_enabled() {
            self.output.push(v);
        }
        if self.output.len() > 1 << 16 {
            self.output.drain(..1 << 15);
        }
        self.tx_int_pending = false;
        self.tx_busy_until = Some(now + if self.char_ns == 0 { TX_CHAR_NS } else { self.char_ns });
    }

    fn tick(&mut self, now: u64) {
        if let Some(t) = self.tx_busy_until {
            if now >= t {
                self.tx_busy_until = None;
                self.tx_int_pending = self.wr[1] & 0x02 != 0;
            }
        }
    }

    fn read_data(&mut self) -> u8 {
        self.rx.pop_front().unwrap_or(0)
    }

    fn rx_interrupt(&self) -> bool {
        !self.rx.is_empty() && self.rx_enabled() && self.wr[1] & 0x18 != 0
    }

    fn interrupt(&self) -> bool {
        self.tx_int_pending || self.rx_interrupt()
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
}

impl I8274 {
    pub fn new() -> I8274 {
        I8274 { log: std::env::var_os("DUNNOCK_8274_LOG").is_some(), ..I8274::default() }
    }

    pub fn reset(&mut self) {
        let (oa, ob) = (std::mem::take(&mut self.a.output), std::mem::take(&mut self.b.output));
        *self = I8274 { log: self.log, part: self.part, ..I8274::default() };
        self.a.output = oa;
        self.b.output = ob;
    }

    /// A Z80-SIO, as on the 8010's RS232C option.
    pub fn z80_sio() -> I8274 {
        I8274 { part: Part::Z80Sio, ..I8274::new() }
    }

    /// The line's character time, from the baud-rate generator (ns).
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
    /// bits 3-4). Causes: 0 B Tx empty, 2 B Rx character, 4 A Tx empty,
    /// 6 A Rx character, 7 none pending (ext/status and special receive
    /// conditions are not raised by this model).
    fn rr2(&self) -> u8 {
        let vector = self.b.wr[2];
        if self.b.wr[1] & 0x04 == 0 {
            return vector;
        }
        let (a, b) = (&self.a, &self.b);
        if self.part == Part::Z80Sio {
            // Channel A before B; receive before transmit.
            let order = [(a.rx_interrupt(), 6u8), (a.tx_int_pending, 4), (b.rx_interrupt(), 2), (b.tx_int_pending, 0)];
            let code = order.iter().find(|(p, _)| *p).map_or(3, |&(_, c)| c);
            return (vector & !0x0e) | (code << 1);
        }
        // WR2A bit 2: 0 = RxA > TxA > RxB > TxB, 1 = RxA > RxB > TxA > TxB.
        let order: [(bool, u8); 4] = if self.a.wr[2] & 0x04 == 0 {
            [(a.rx_interrupt(), 6), (a.tx_int_pending, 4), (b.rx_interrupt(), 2), (b.tx_int_pending, 0)]
        } else {
            [(a.rx_interrupt(), 6), (b.rx_interrupt(), 2), (a.tx_int_pending, 4), (b.tx_int_pending, 0)]
        };
        let code = order.iter().find(|(p, _)| *p).map_or(7, |&(_, c)| c);
        if self.a.wr[2] & 0x18 == 0x10 {
            (vector & !0x07) | code
        } else {
            (vector & !0x1c) | (code << 2)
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
            _ => self.b.read_status(vector),
        }
    }

    pub fn write(&mut self, port: u16, v: u8) {
        match port {
            0x40 => self.a.write_data(v, self.now),
            0x42 => self.b.write_data(v, self.now),
            0x44 => self.a.write_control(v),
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
            c.rx.push_back(v);
        }
    }

    /// The RS232CIntReq line (master 8259 IR4).
    pub fn interrupt(&self) -> bool {
        self.a.interrupt() || self.b.interrupt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
