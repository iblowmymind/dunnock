//! Intel 8251A USART: the Dove IOP's keyboard/mouse serial link (data at
//! 0x30, status/control at 0x32; IOP-TR §9).  RxRDY drives KbrdInputReq on
//! master 8259 IR3.
//!
//! Register semantics follow Doovke: after reset the first control write is
//! the mode word (always treated as asynchronous, so no sync characters), and
//! later writes are commands (IR = internal reset back to expecting a mode,
//! ER = clear the error flags).  Status reports DSR always asserted, RxRDY
//! and OE.  Added: Send Break (SBRK) on the looped-back line is a break at
//! the receiver, which takes a 00 character with a framing error and shows
//! break detect while SBRK is held.  No parity error occurs: the receiver
//! hears characters framed by its own mode word.  An external reset (WriteResetReg bit 3)
//! is [`I8251::reset`].
//!
//! **Loopback.**  The boot-ROM self-test (ROMBoot @ FF81C) writes a byte and
//! expects it to arrive at the receiver, then writes a second unread byte and
//! expects an overrun; on the board the keyboard link hears its own
//! transmissions.  So every transmitted byte is copied into the receive
//! holding register at once (overwriting an unread byte and setting OE), as
//! in the reference.  [`I8251::loopback`] turns it off; set
//! [`I8251::loopback_timed`] to deliver the echo at the end of the
//! character's transmission instead of immediately.
//!
//! **Receive timing (deviation from Doovke).**  The real link runs at 9600
//! baud, about 1.04 ms per 10-bit character.  Doovke hands the guest a new
//! byte as soon as it reads the previous one, which floods it with input
//! interrupts during continuous mouse motion.  Here host input goes into a
//! queue ([`I8251::push_rx`]) and a byte reaches the receive holding register
//! only once a full character time has passed since the previous one started
//! (or since it was queued on an idle line).  A finished byte waits on the
//! wire while RxRDY is still set, so a slow guest loses nothing; only when
//! the backlog exceeds [`RX_BACKLOG_LIMIT`] does the chip behave like real
//! hardware and overwrite the unread byte, setting OE.
//!
//! **Transmit timing.**  A written byte moves to the transmit shift register
//! if it is free (TxRDY stays high) or waits in the holding register (TxRDY
//! low).  Each character takes one character time on the wire; TxEMPTY is
//! high only when both registers are empty.  Transmitted bytes are queued for
//! the keyboard model to consume with [`I8251::pop_tx`].
//!
//! Time base: `tick(clocks)` takes IOP clocks at [`I8251::clock_hz`]
//! (default 8 MHz); timing is computed exactly in integer arithmetic.

/// Host input bytes allowed to pile up before the receiver starts
/// overrunning a guest that is not reading.
pub const RX_BACKLOG_LIMIT: usize = 64;

const RX_QUEUE_CAP: usize = 256;
const TX_QUEUE_CAP: usize = 64;

// Status register bits.
pub const ST_TXRDY: u8 = 0x01;
pub const ST_RXRDY: u8 = 0x02;
pub const ST_TXEMPTY: u8 = 0x04;
pub const ST_PE: u8 = 0x08;
pub const ST_OE: u8 = 0x10;
pub const ST_FE: u8 = 0x20;
/// SYNDET/BRKDET: break detect in asynchronous mode.
pub const ST_SYNDET: u8 = 0x40;
pub const ST_DSR: u8 = 0x80;

/// Fixed-capacity byte FIFO (no allocation after construction).
#[derive(Clone, Debug)]
struct Fifo<const N: usize> {
    buf: [u8; N],
    head: usize,
    len: usize,
}

impl<const N: usize> Fifo<N> {
    fn new() -> Self {
        Fifo { buf: [0; N], head: 0, len: 0 }
    }
    fn len(&self) -> usize {
        self.len
    }
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// Push; when full the oldest byte is discarded.  Returns false if so.
    fn push(&mut self, b: u8) -> bool {
        let ok = self.len < N;
        if !ok {
            self.head = (self.head + 1) % N;
            self.len -= 1;
        }
        self.buf[(self.head + self.len) % N] = b;
        self.len += 1;
        ok
    }
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let b = self.buf[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some(b)
    }
    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
}

#[derive(Clone, Debug)]
pub struct I8251 {
    // Programming state.
    expect_mode: bool,
    mode: u8,
    command: u8,

    // Receiver.
    rx_data: u8,
    rx_ready: bool,
    overrun: bool,
    framing: bool,
    rx_queue: Fifo<RX_QUEUE_CAP>,
    /// Time since the character now on the wire started, in units of
    /// clock/(baud): a character is complete at `clock_hz * bits_per_char`.
    rx_elapsed: u64,

    // Transmitter.
    tx_hold: Option<u8>,
    tx_shift: Option<u8>,
    tx_elapsed: u64,
    tx_queue: Fifo<TX_QUEUE_CAP>,

    /// Copy transmitted bytes into the receiver (the board's link does).
    pub loopback: bool,
    /// Deliver the loopback copy after one character time rather than
    /// immediately (Doovke: immediately).
    pub loopback_timed: bool,
    /// Line rate in bits per second.
    pub baud: u32,
    /// Bits per character including start/stop bits (8N1 = 10).
    pub bits_per_char: u32,
    /// Clock rate of the `tick` argument.
    pub clock_hz: u64,
}

impl Default for I8251 {
    fn default() -> Self {
        Self::new()
    }
}

impl I8251 {
    pub fn new() -> I8251 {
        I8251 {
            expect_mode: true,
            mode: 0,
            command: 0,
            rx_data: 0,
            rx_ready: false,
            overrun: false,
            framing: false,
            rx_queue: Fifo::new(),
            rx_elapsed: 0,
            tx_hold: None,
            tx_shift: None,
            tx_elapsed: 0,
            tx_queue: Fifo::new(),
            loopback: true,
            loopback_timed: false,
            baud: 9600,
            bits_per_char: 10,
            clock_hz: super::IOP_CLOCK_HZ,
        }
    }

    /// External / internal reset: back to expecting a mode word, receiver
    /// and transmitter cleared.  Host input still queued in the keyboard is
    /// kept (it simply has not been sent yet).
    pub fn reset(&mut self) {
        self.expect_mode = true;
        self.rx_ready = false;
        self.overrun = false;
        self.framing = false;
        self.rx_data = 0;
        self.tx_hold = None;
        self.tx_shift = None;
        self.tx_elapsed = 0;
        self.rx_elapsed = 0;
    }

    /// Clocks x baud for one character.
    fn char_units(&self) -> u64 {
        self.clock_hz * self.bits_per_char as u64
    }

    /// One character time in IOP clocks (rounded up).
    pub fn char_clocks(&self) -> u64 {
        self.char_units().div_ceil(self.baud.max(1) as u64)
    }

    // ---- Port access ----

    /// Port read: `c_d` false = data (0x30), true = status (0x32).
    pub fn read(&mut self, c_d: bool) -> u8 {
        if c_d {
            self.read_status()
        } else {
            self.read_data()
        }
    }

    /// Port write: `c_d` false = data (0x30), true = control (0x32).
    pub fn write(&mut self, c_d: bool, v: u8) {
        if c_d {
            self.write_control(v)
        } else {
            self.write_data(v)
        }
    }

    /// Control port: the mode word after reset, then command words.
    pub fn write_control(&mut self, v: u8) {
        if self.expect_mode {
            self.mode = v;
            self.expect_mode = false;
            return;
        }
        let was_break = self.sending_break();
        self.command = v;
        if v & 0x40 != 0 {
            self.reset();
            return;
        }
        if v & 0x10 != 0 {
            self.overrun = false;
            self.framing = false;
        }
        if self.sending_break() && !was_break {
            // The line held at space: a 00 character with no stop bit.
            self.latch_rx(0);
            self.framing = true;
        }
    }

    /// Data port write: transmit a byte.
    pub fn write_data(&mut self, v: u8) {
        if self.loopback && !self.loopback_timed {
            self.latch_rx(v);
        }
        if self.tx_shift.is_none() {
            self.tx_shift = Some(v);
            self.tx_elapsed = 0;
        } else {
            // A write while TxRDY is low overwrites the holding register.
            self.tx_hold = Some(v);
        }
    }

    /// Data port read: the received byte; clears RxRDY.
    pub fn read_data(&mut self) -> u8 {
        self.rx_ready = false;
        self.rx_data
    }

    /// Status port read.
    pub fn read_status(&self) -> u8 {
        let mut s = ST_DSR;
        if self.tx_hold.is_none() {
            s |= ST_TXRDY;
        }
        if self.tx_hold.is_none() && self.tx_shift.is_none() {
            s |= ST_TXEMPTY;
        }
        if self.rx_ready {
            s |= ST_RXRDY;
        }
        if self.overrun {
            s |= ST_OE;
        }
        if self.framing {
            s |= ST_FE;
        }
        if self.sending_break() {
            s |= ST_SYNDET;
        }
        s
    }

    /// SBRK on a line that loops back to the receiver.
    fn sending_break(&self) -> bool {
        self.loopback && self.command & 0x08 != 0
    }

    fn latch_rx(&mut self, v: u8) {
        if self.rx_ready {
            self.overrun = true;
        }
        self.rx_data = v;
        self.rx_ready = true;
    }

    // ---- Host side ----

    /// Queue a byte from the keyboard/mouse for paced delivery.
    pub fn push_rx(&mut self, b: u8) {
        if self.rx_queue.is_empty() {
            // Line idle: this character starts now.
            self.rx_elapsed = 0;
        }
        self.rx_queue.push(b);
    }

    /// Bytes queued by the host and not yet delivered.
    pub fn rx_backlog(&self) -> usize {
        self.rx_queue.len()
    }

    /// Discard queued host input.
    pub fn clear_rx_queue(&mut self) {
        self.rx_queue.clear();
    }

    /// Next byte the guest has transmitted to the keyboard, if any.
    pub fn pop_tx(&mut self) -> Option<u8> {
        self.tx_queue.pop()
    }

    /// The RxRDY output (KbrdInputReq -> master 8259 IR3).
    pub fn rx_ready(&self) -> bool {
        self.rx_ready
    }

    /// The TxRDY status bit (transmit holding register empty).
    pub fn tx_ready(&self) -> bool {
        self.tx_hold.is_none()
    }

    pub fn mode(&self) -> u8 {
        self.mode
    }
    pub fn command(&self) -> u8 {
        self.command
    }
    /// Transmitter enable bit of the last command.
    pub fn tx_enabled(&self) -> bool {
        self.command & 0x01 != 0
    }
    /// Receiver enable bit of the last command.
    pub fn rx_enabled(&self) -> bool {
        self.command & 0x04 != 0
    }

    /// Advance by `clocks` IOP clocks.  Returns true if a byte was latched
    /// into the receive holding register (RxRDY may have risen).
    pub fn tick(&mut self, clocks: u32) -> bool {
        let units = clocks as u64 * self.baud as u64;
        let full = self.char_units();
        let mut delivered = false;

        // Transmitter.
        if self.tx_shift.is_some() {
            self.tx_elapsed += units;
            while let Some(b) = self.tx_shift {
                if self.tx_elapsed < full {
                    break;
                }
                self.tx_elapsed -= full;
                self.tx_queue.push(b);
                if self.loopback && self.loopback_timed {
                    self.latch_rx(b);
                    delivered = true;
                }
                self.tx_shift = self.tx_hold.take();
            }
            if self.tx_shift.is_none() {
                self.tx_elapsed = 0;
            }
        }

        // Receiver.
        if !self.rx_queue.is_empty() {
            let mut elapsed = self.rx_elapsed + units;
            while elapsed >= full && (!self.rx_ready || self.rx_queue.len() > RX_BACKLOG_LIMIT) {
                let Some(b) = self.rx_queue.pop() else { break };
                self.latch_rx(b);
                delivered = true;
                // The next queued character started when this one ended.
                elapsed -= full;
            }
            // A finished character waits on the wire while RxRDY is set.
            self.rx_elapsed = elapsed.min(full);
        }
        delivered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn programmed() -> I8251 {
        let mut u = I8251::new();
        u.write(true, 0x4E); // async x16, 8 bits, no parity, 1 stop
        u.write(true, 0x15); // TxEN, RxE, ER
        u
    }

    #[test]
    fn mode_command_and_status() {
        let mut u = programmed();
        assert_eq!(u.mode(), 0x4E);
        assert!(u.tx_enabled() && u.rx_enabled());
        assert_eq!(u.read(true), ST_DSR | ST_TXRDY | ST_TXEMPTY);
        // Internal reset goes back to expecting a mode word.
        u.write(true, 0x40);
        u.write(true, 0x0E);
        assert_eq!(u.mode(), 0x0E);
    }

    #[test]
    fn loopback_and_overrun_selftest() {
        let mut u = programmed();
        u.write(false, 0xA5);
        assert!(u.rx_ready());
        assert_eq!(u.read(true) & (ST_RXRDY | ST_OE), ST_RXRDY);
        u.write(false, 0x5A);
        assert_ne!(u.read(true) & ST_OE, 0, "second unread byte overruns");
        assert_eq!(u.read(false), 0x5A);
        assert!(!u.rx_ready());
        u.write(true, 0x15); // ER clears OE
        assert_eq!(u.read(true) & ST_OE, 0);
        // Echoes are also offered to the keyboard model, at line rate.
        let ct = u.char_clocks() as u32;
        u.tick(ct);
        assert_eq!(u.pop_tx(), Some(0xA5));
        assert_eq!(u.pop_tx(), None);
        u.tick(ct);
        assert_eq!(u.pop_tx(), Some(0x5A));
    }

    #[test]
    fn receive_paced_at_9600_baud() {
        let mut u = programmed();
        u.loopback = false;
        assert_eq!(u.char_clocks(), 8334); // 1.0417 ms at 8 MHz
        for b in 1..=5u8 {
            u.push_rx(b);
        }
        // Step in 100 us slices, reading whatever arrives.
        let mut got = Vec::new();
        let mut at = Vec::new();
        let mut t = 0u32;
        while t < 8_000 * 10 {
            u.tick(800);
            t += 800;
            if u.read(true) & ST_RXRDY != 0 {
                got.push(u.read(false));
                at.push(t);
            }
        }
        assert_eq!(got, vec![1, 2, 3, 4, 5]);
        // ~1.04 ms apart, never faster.
        assert!(at[0] >= 8334 && at[0] < 8334 + 800);
        for w in at.windows(2) {
            assert!(w[1] - w[0] >= 8000 && w[1] - w[0] <= 8800, "{:?}", at);
        }
        // Only one byte becomes readable in the first 2 ms.
        let mut v = programmed();
        v.loopback = false;
        for b in 0..5u8 {
            v.push_rx(b);
        }
        v.tick(16_000);
        assert_eq!(v.rx_backlog(), 4);
    }

    #[test]
    fn slow_guest_loses_nothing() {
        let mut u = programmed();
        u.loopback = false;
        for b in 10..20u8 {
            u.push_rx(b);
        }
        // Ten character times pass with nobody reading.
        u.tick(100_000);
        assert!(u.rx_ready());
        assert_eq!(u.read(true) & ST_OE, 0);
        assert_eq!(u.rx_backlog(), 9);
        // Once read, the next (already on the wire) arrives promptly.
        assert_eq!(u.read(false), 10);
        u.tick(1);
        assert_eq!(u.read(false), 11);
    }

    #[test]
    fn backlog_overflow_overruns() {
        let mut u = programmed();
        u.loopback = false;
        for i in 0..(RX_BACKLOG_LIMIT as u32 + 3) {
            u.push_rx(i as u8);
        }
        let ct = u.char_clocks() as u32;
        u.tick(ct); // byte 0 delivered
        u.tick(ct); // backlog still > limit: byte 1 overwrites
        assert_ne!(u.read(true) & ST_OE, 0);
        assert_eq!(u.read(false), 1);
    }

    #[test]
    fn transmit_timing() {
        let mut u = programmed();
        u.loopback = false;
        let ct = u.char_clocks() as u32;
        u.write(false, 0x01);
        // Moved straight to the shift register: TxRDY high, TxEMPTY low.
        assert_eq!(u.read(true) & (ST_TXRDY | ST_TXEMPTY), ST_TXRDY);
        u.write(false, 0x02);
        assert_eq!(u.read(true) & (ST_TXRDY | ST_TXEMPTY), 0);
        u.tick(ct - 10);
        assert_eq!(u.pop_tx(), None);
        u.tick(10);
        assert_eq!(u.pop_tx(), Some(0x01));
        assert_eq!(u.read(true) & (ST_TXRDY | ST_TXEMPTY), ST_TXRDY);
        u.tick(ct);
        assert_eq!(u.pop_tx(), Some(0x02));
        assert_eq!(u.read(true) & (ST_TXRDY | ST_TXEMPTY), ST_TXRDY | ST_TXEMPTY);
    }

    #[test]
    fn timed_loopback() {
        let mut u = programmed();
        u.loopback_timed = true;
        u.write(false, 0x77);
        assert!(!u.rx_ready());
        assert!(u.tick(u.char_clocks() as u32));
        assert_eq!(u.read(false), 0x77);
    }

    #[test]
    fn reset_keeps_host_queue() {
        let mut u = programmed();
        u.loopback = false;
        u.push_rx(9);
        u.reset();
        assert_eq!(u.rx_backlog(), 1);
        u.tick(u.char_clocks() as u32);
        assert!(u.rx_ready());
    }

    /// A break used to pass unseen: framing errors and break detect never
    /// showed in the status.
    #[test]
    fn a_looped_back_break_shows_a_framing_error_and_break_detect_until_error_reset() {
        let mut u = programmed();
        u.write(true, 0x15 | 0x08); // SBRK
        assert_eq!(u.read(true) & (ST_RXRDY | ST_FE | ST_SYNDET), ST_RXRDY | ST_FE | ST_SYNDET);
        assert_eq!(u.read(false), 0x00);
        u.write(true, 0x05); // break off
        assert_eq!(u.read(true) & (ST_FE | ST_SYNDET), ST_FE, "framing error stays");
        u.write(true, 0x15); // ER
        assert_eq!(u.read(true) & ST_FE, 0);
    }
}
