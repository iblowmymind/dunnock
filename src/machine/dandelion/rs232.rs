//! The RS232C/RS366 communications option on the 8010's Options card: a
//! Z80-SIO/2 at IOP ports 98-9B, the RS366 (automatic calling unit)
//! register at 9C, and the host link the line goes to.
//!
//! The wiring is the IOP software's (Domino SysDefs.asm, RS232C*.asm,
//! SIOSubs.asm): the SIO's channel A receives (98 data, 9A control) and its
//! channel B transmits (99 data, 9B control); the interrupt vector is read
//! from channel B and dispatched on bits 3-1; the baud clock is the Options
//! card's 8253 counter 1.  The RS366 register's bits:
//!
//! | bit | written              | read                    |
//! |-----|----------------------|-------------------------|
//! | 80  | SIO loopback         | TimeUp (8253 counter 2) |
//! | 40  | local timing         | data set ready          |
//! | 20  | call request         | ring                    |
//! | 10  | digit present        | data line occupied      |
//! | 0F  | the digit to dial    | PND, COS, ACR, PWI      |
//!
//! Call request and digit present are active low (Domino inverts them).
//! An automatic calling unit that answers every call drives the low status
//! bits (see `acu`).  Data set ready follows the host link (a TCP client
//! connected; files and printers always are).
//!
//! In the bit-synchronous mode (HDLC, as the Services Mail Gateway uses)
//! frames cross the link instead of characters, as `framing` has them.

use super::acu::{Acu, Event};
use crate::host::serial::framing::Framer;
use crate::host::serial::Link;
use crate::machine::daybreak::chips::i8274::{I8274, MAX_FRAME, TX_CHAR_NS};

/// RS366 register bits (Domino SysDefs.asm).
const SIO_LOOPBACK: u8 = 0x80;
const TIME_UP: u8 = 0x80;
const DATA_SET_READY: u8 = 0x40;

pub struct Rs232Option {
    pub sio: I8274,
    pub link: Link,
    /// Frames from the host, in the bit-synchronous mode.
    frames: Framer,
    /// The RS366 register as last written.
    rs366: u8,
    acu: Acu,
    /// When the line next moves a character between the SIO and the host.
    next_ns: u64,
}

impl Rs232Option {
    pub fn new(link: Link) -> Rs232Option {
        Rs232Option { sio: I8274::z80_sio(), link, frames: Framer::default(), rs366: 0, acu: Acu::Idle, next_ns: 0 }
    }

    /// The SIO's registers in the 8274 model's port numbering.
    fn sio_port(port: u8) -> u16 {
        match port {
            0x98 => 0x40,
            0x99 => 0x42,
            0x9a => 0x44,
            _ => 0x46,
        }
    }

    /// Ports 98-9C; `time_up` is the Options card's 8253 counter 2.
    pub fn read(&mut self, port: u8, time_up: bool) -> u8 {
        if port == 0x9c {
            return if time_up { TIME_UP } else { 0 } | if self.link.connected() { DATA_SET_READY } else { 0 } | self.acu.status();
        }
        self.sio.read(Self::sio_port(port))
    }

    pub fn write(&mut self, port: u8, v: u8) {
        if port == 0x9c {
            self.rs366 = v;
            let event = self.acu.write(v);
            self.tell(event);
        } else {
            self.sio.write(Self::sio_port(port), v);
        }
    }

    /// Show a call that went through on the port's console.
    fn tell(&mut self, event: Event) {
        match event {
            Event::None => {}
            Event::Connected => {
                let number = self.acu.number().unwrap_or_default();
                self.link.note(&format!("Dialled {number}"));
            }
        }
    }

    /// The call on the dialler, for the machine status.
    pub fn describe(&self) -> Option<String> {
        match &self.acu {
            Acu::Idle => None,
            Acu::Dialling { number, .. } => Some(format!("dialling {number}")),
            Acu::Connected { number } => Some(format!("called {number}")),
        }
    }

    /// The SIO's interrupt line (RST6.5, E9 bit 2).
    pub fn interrupt(&self) -> bool {
        self.sio.interrupt()
    }

    /// Advance the SIO to `now` and move one character each way per
    /// character time (`char_ns`, from the baud clock; 9600 baud until the
    /// guest sets one).  With loopback set, what channel B sends arrives
    /// on channel A instead of going to the host.
    pub fn poll(&mut self, now: u64, char_ns: Option<u64>) {
        let char_ns = char_ns.unwrap_or(TX_CHAR_NS).max(1);
        self.sio.set_char_time(char_ns);
        self.sio.tick(now);
        let event = self.acu.poll(now);
        self.tell(event);
        if now < self.next_ns {
            return;
        }
        self.next_ns = now + char_ns;
        self.link.poll(now);
        // Channel A's transmitter is not wired to the line.
        self.sio.a.output.clear();
        let out = std::mem::take(&mut self.sio.b.output);
        if self.sio.synchronous(true) {
            self.move_frames();
            return;
        }
        if self.rs366 & SIO_LOOPBACK != 0 {
            for b in out {
                self.sio.receive(false, b);
            }
            return;
        }
        self.link.send(&out);
        if self.sio.rx_pending(false) == 0 {
            if let Some(&b) = self.link.receive(1).first() {
                self.sio.receive(false, b);
            }
        }
    }

    /// The frames sent and the next one received.
    fn move_frames(&mut self) {
        let sent = self.sio.take_frames(true);
        if self.rs366 & SIO_LOOPBACK != 0 {
            for frame in sent {
                self.sio.receive_frame(false, &frame);
            }
            return;
        }
        self.sio.set_carrier(false, self.link.connected());
        Framer::send(&mut self.link, &sent);
        if self.sio.synchronous(false) && self.sio.wants_frame(false) {
            if let Some(frame) = self.frames.receive(&mut self.link, MAX_FRAME) {
                self.sio.receive_frame(false, &frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set the SIO up as Domino's async defaults do: channel A receives
    /// with an interrupt per character, channel B transmits with an
    /// interrupt per empty buffer, status affects the vector.
    fn async_setup(o: &mut Rs232Option) {
        for (port, v) in [(0x9a, 0x18), (0x9b, 0x18), (0x9b, 0x02), (0x9b, 0x00), (0x9b, 0x01), (0x9b, 0x07), (0x9b, 0x05), (0x9b, 0x68), (0x9a, 0x03), (0x9a, 0xc1), (0x9a, 0x01), (0x9a, 0x11)] {
            o.write(port, v);
        }
    }

    fn vector(o: &mut Rs232Option) -> u8 {
        o.write(0x9b, 0x02);
        o.read(0x9b, false) & 0x0e
    }

    /// The 8010 transmits on channel B (port 99).  The transmitter's clock
    /// must run for a character to finish, or the interrupt that sends the
    /// next one never comes.
    #[test]
    fn what_the_8010_transmits_reaches_the_host_one_character_at_a_time() {
        let path = std::env::temp_dir().join(format!("dunnock-rs232-{}.txt", std::process::id()));
        let mut o = Rs232Option::new(Link::open(&format!("file:{}", path.display())).unwrap());
        async_setup(&mut o);
        o.write(0x99, b'H');
        o.poll(0, None);
        assert!(!o.interrupt(), "sending");
        o.poll(TX_CHAR_NS, None);
        assert!(o.interrupt(), "the transmit buffer emptied");
        assert_eq!(vector(&mut o), 0x00, "channel B transmit");
        o.write(0x99, b'i');
        o.write(0x9b, 0x28); // reset Tx interrupt pending
        o.poll(3 * TX_CHAR_NS, None);
        drop(o);
        assert_eq!(std::fs::read(&path).unwrap(), b"Hi");
        std::fs::remove_file(path).unwrap();
    }

    /// The Services Mail Gateway runs HDLC on this port; its frames went
    /// nowhere while only characters crossed the link.
    #[test]
    fn frames_cross_the_link_whole_in_the_bit_synchronous_mode() {
        use std::io::{Read, Write};
        let mut o = Rs232Option::new(Link::open("listen:0").unwrap());
        let mut far = std::net::TcpStream::connect(("127.0.0.1", o.link.listening_port().unwrap())).unwrap();
        for (port, v) in [(0x9a, 0x18), (0x9b, 0x18), (0x9a, 0x04), (0x9a, 0x20), (0x9b, 0x04), (0x9b, 0x20), (0x9a, 0x03), (0x9a, 0xc9), (0x9b, 0x05), (0x9b, 0xeb)] {
            o.write(port, v);
        }
        far.write_all(&[0, 2, 0x03, 0x73]).unwrap();
        let mut now = 0;
        let mut step = |o: &mut Rs232Option| {
            now += TX_CHAR_NS / 2;
            o.poll(now, None);
        };
        o.write(0x99, 0x01);
        o.write(0x9b, 0xc0);
        step(&mut o);
        o.write(0x99, 0x3f);
        let mut got = Vec::new();
        for _ in 0..5000 {
            step(&mut o);
            if o.read(0x9a, false) & 1 != 0 {
                got.push(o.read(0x98, false));
            }
            if got.len() == 4 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
        assert_eq!(got.get(..2), Some(&[0x03, 0x73][..]), "then its check sequence");
        let mut sent = [0; 4];
        far.read_exact(&mut sent).unwrap();
        assert_eq!(sent, [0, 2, 0x01, 0x3f]);
    }

    #[test]
    fn loopback_returns_what_was_sent_on_channel_a() {
        let mut o = Rs232Option::new(Link::None);
        async_setup(&mut o);
        o.write(0x9c, SIO_LOOPBACK);
        o.write(0x99, 0x5a);
        o.poll(0, None);
        assert_eq!(vector(&mut o), 0x0c, "channel A received a character");
        assert_eq!(o.read(0x98, false), 0x5a);
    }

    #[test]
    fn data_set_ready_follows_the_host_link() {
        let mut o = Rs232Option::new(Link::None);
        assert_eq!(o.read(0x9c, false) & DATA_SET_READY, 0);
        assert_eq!(o.read(0x9c, true) & TIME_UP, TIME_UP);
        o.link = Link::open("console").unwrap();
        assert_eq!(o.read(0x9c, false) & DATA_SET_READY, DATA_SET_READY);
    }

    /// The dialler shows its power indication; without it the Pilot dialler
    /// gives up with "dialer not present".
    #[test]
    fn a_number_dialled_on_rs366_shows_on_the_console_and_the_call_goes_through() {
        let mut o = Rs232Option::new(Link::open("console").unwrap());
        let pipe = o.link.console().unwrap();
        // Domino's SetRS366: call request and digit present go out inverted.
        let set = |o: &mut Rs232Option, call: bool, present: bool, digit: u8| {
            o.write(0x9c, digit | if call { 0 } else { 0x20 } | if present { 0 } else { 0x10 });
        };
        assert_eq!(o.read(0x9c, false) & 0x1f, 0x01, "power on, line free");
        set(&mut o, true, false, 0);
        for d in [4, 2, 12] {
            assert_eq!(o.read(0x9c, false) & 0x08, 0x08, "present next digit");
            set(&mut o, true, false, d);
            set(&mut o, true, true, d);
            set(&mut o, true, false, d);
        }
        assert_eq!(o.read(0x9c, false) & 0x1f, 0x15, "call origination status, line occupied");
        assert_eq!(o.describe().as_deref(), Some("called 42"));
        assert_eq!(pipe.take_output(), b"\r\n[Dialled 42]\r\n");
        set(&mut o, false, false, 0);
        assert_eq!(o.read(0x9c, false) & 0x1f, 0x01, "hung up");
    }
}
