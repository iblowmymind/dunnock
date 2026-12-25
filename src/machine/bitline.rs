//! A bit-serial asynchronous line whose bits the guest's own code times:
//! the Alto's EIA bit (177700B out, 177701B in, sampled by the interval
//! timer microcode, Alto HM 3.3) and the Dolphin's RS-232 TxD/RxD (timer
//! task, D0 HM 3.9.3).  The host end is a `host::serial::Link`.
//!
//! The guest's output level is turned back into characters by sampling it
//! at the middle of each bit time; characters from the host are played out
//! as levels the guest samples.  Frames are 1 start bit, 8 data bits LSB
//! first, no parity and at least 1 stop bit, at a fixed baud rate the
//! machine's configuration gives (the guest has no way to tell the host
//! its rate).  A program using 7 data bits and parity sends its parity
//! bit as bit 7 of each byte.  Times are emulated nanoseconds.

use std::collections::VecDeque;

use crate::host::serial::Link;

/// Baud rates a line may be set to (the EIA board's own list, Alto EIA
/// kit drawing 217406 sheet 3, and the Dolphin's usual rates).
pub const BAUD_RATES: [u32; 12] = [50, 75, 110, 134, 150, 300, 600, 1200, 1800, 2400, 4800, 9600];

/// How often the host link is polled, in emulated ns.
const POLL_NS: u64 = 1_000_000;
/// Edges kept for characters not yet decoded; beyond this the guest is
/// not sending characters and the oldest are dropped.
const MAX_EDGES: usize = 1024;
/// Host bytes waiting to be played out to the guest.
const MAX_RX: usize = 4096;

/// What the receive side is playing to the guest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rx {
    /// Marking, nothing to send.
    Idle,
    /// A character whose start bit began at `start`.
    Frame { start: u64, byte: u8 },
}

pub struct BitLine {
    link: Link,
    bit_ns: u64,
    /// The guest's output: the level before the first kept edge, and the
    /// edges (time, marking) since.
    tx_base: bool,
    tx_edges: VecDeque<(u64, bool)>,
    rx: Rx,
    rx_queue: VecDeque<u8>,
    next_poll: u64,
}

impl BitLine {
    pub fn new(link: Link, baud: u32) -> BitLine {
        let mut line = BitLine {
            link,
            bit_ns: 0,
            tx_base: true,
            tx_edges: VecDeque::new(),
            rx: Rx::Idle,
            rx_queue: VecDeque::new(),
            next_poll: 0,
        };
        line.set_baud(baud);
        line
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    pub fn link_mut(&mut self) -> &mut Link {
        &mut self.link
    }

    /// The rate the guest times the line's bits at.
    pub fn set_baud(&mut self, baud: u32) {
        self.bit_ns = 1_000_000_000 / u64::from(baud.max(1));
    }

    /// The guest set its output to `marking` (true = 1 = idle) at `now`.
    pub fn set_tx(&mut self, marking: bool, now: u64) {
        if self.tx_level() != marking {
            if self.tx_edges.len() >= MAX_EDGES {
                if let Some((_, l)) = self.tx_edges.pop_front() {
                    self.tx_base = l;
                }
            }
            self.tx_edges.push_back((now, marking));
        }
    }

    /// The level the guest reads at `now` (true = marking).
    pub fn rx(&mut self, now: u64) -> bool {
        if self.rx == Rx::Idle {
            match self.rx_queue.pop_front() {
                Some(byte) => self.rx = Rx::Frame { start: now, byte },
                None => return true,
            }
        }
        let Rx::Frame { start, byte } = self.rx else { return true };
        match now.saturating_sub(start) / self.bit_ns {
            0 => false,
            k @ 1..=8 => byte >> (k - 1) & 1 != 0,
            9 => true,
            // A second stop bit, then the next character.
            _ => {
                self.rx = Rx::Idle;
                true
            }
        }
    }

    /// Exchange characters with the host link (every millisecond or so).
    pub fn poll(&mut self, now: u64) {
        if now < self.next_poll {
            return;
        }
        self.next_poll = now + POLL_NS;
        let out = self.decode(now);
        if !out.is_empty() {
            self.link.send(&out);
        }
        self.link.poll(now);
        let room = MAX_RX.saturating_sub(self.rx_queue.len());
        if room > 0 {
            self.rx_queue.extend(self.link.receive(room));
        }
    }

    #[cfg(test)]
    pub fn decoded_for_test(&mut self, now: u64) -> Vec<u8> {
        self.decode(now)
    }

    #[cfg(test)]
    pub fn tx_marking_for_test(&self) -> bool {
        self.tx_level()
    }

    #[cfg(test)]
    pub fn queue_rx_for_test(&mut self, bytes: &[u8]) {
        self.rx_queue.extend(bytes);
    }

    fn tx_level(&self) -> bool {
        self.tx_edges.back().map_or(self.tx_base, |&(_, l)| l)
    }

    fn level_at(&self, t: u64) -> bool {
        self.tx_edges.iter().take_while(|&&(at, _)| at <= t).last().map_or(self.tx_base, |&(_, l)| l)
    }

    /// Drop the edges at or before `t`, keeping the level they leave.
    fn forget_until(&mut self, t: u64) {
        while let Some(&(at, l)) = self.tx_edges.front() {
            if at > t {
                break;
            }
            self.tx_base = l;
            self.tx_edges.pop_front();
        }
    }

    /// The characters the guest has finished sending by `now`.  A frame
    /// whose stop bit is spacing (a framing error or a break) is dropped.
    fn decode(&mut self, now: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            // A start bit is a fall from marking.
            while let Some(&(at, l)) = self.tx_edges.front() {
                if self.tx_base && !l {
                    break;
                }
                self.forget_until(at);
            }
            let Some(&(start, _)) = self.tx_edges.front() else { break };
            let stop_at = start + self.bit_ns * 19 / 2;
            if now < stop_at {
                break;
            }
            let byte = (0..8).fold(0u8, |b, i| {
                let t = start + self.bit_ns * (3 + 2 * i) / 2;
                b | u8::from(self.level_at(t)) << i
            });
            if self.level_at(stop_at) {
                out.push(byte);
            }
            self.forget_until(stop_at);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIT: u64 = 1_000_000_000 / 300;

    /// Drive the guest's output with one 8N1 frame starting at `t`.
    fn send_frame(l: &mut BitLine, t: u64, byte: u8) {
        l.set_tx(false, t);
        for i in 0..8 {
            l.set_tx(byte >> i & 1 != 0, t + BIT * (1 + i));
        }
        l.set_tx(true, t + BIT * 9);
    }

    #[test]
    fn the_guests_bit_timed_frames_come_out_as_bytes() {
        let mut l = BitLine::new(Link::None, 300);
        send_frame(&mut l, 1_000, b'H');
        send_frame(&mut l, 1_000 + BIT * 10, b'i');
        assert_eq!(l.decode(1_000 + BIT * 10), b"H");
        assert_eq!(l.decode(1_000 + BIT * 30), b"i");
        assert!(l.tx_edges.is_empty());
    }

    #[test]
    fn a_break_is_not_taken_for_a_character() {
        let mut l = BitLine::new(Link::None, 300);
        l.set_tx(false, 0);
        l.set_tx(true, BIT * 30);
        send_frame(&mut l, BIT * 31, b'A');
        assert_eq!(l.decode(BIT * 60), b"A");
    }

    #[test]
    fn host_bytes_play_out_as_start_data_and_stop_bits() {
        let mut l = BitLine::new(Link::None, 300);
        l.rx_queue.push_back(0b1010_0110);
        let t0 = 5_000;
        let levels: Vec<bool> = (0..11).map(|k| l.rx(t0 + k * BIT + BIT / 2)).collect();
        assert_eq!(levels, [false, false, true, true, false, false, true, false, true, true, true]);
        assert!(l.rx(t0 + BIT * 12));
    }

    #[test]
    fn a_line_with_nothing_to_send_marks() {
        let mut l = BitLine::new(Link::None, 9600);
        assert!(l.rx(0));
        assert!(l.decode(1_000_000_000).is_empty());
    }
}
