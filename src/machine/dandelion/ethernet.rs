//! Dandelion Ethernet controller (the 10 Mb/s option card driven by the
//! Ethernet microcode task through EOData/EIData/EOCtl/EICtl/EStatus).

use super::cp::T_ETHER;
use super::Ev;
use crate::host::net::{Crc32, PacketLink};
use crate::machine::sched::{EventId, Scheduler};
use std::collections::VecDeque;

const DEFER_NS: u64 = 51_200;
/// 16 bits at 10 Mb/s. Any faster and the FIFO runs dry before the microcode,
/// which is paced for this rate, has handed over the end of the packet.
const TX_WORD_NS: u64 = 1600;
const IPG_NS: u64 = 9600;
const RX_WORD_NS: u64 = 1600;
const RX_LOOPBACK_NS: u64 = 25_600;
pub const RX_POLL_NS: u64 = 51_200;
/// How long the receiver may be off, in polls (about 10 ms), before what
/// arrives is lost.
const RX_OFF_POLLS: u32 = 200;
/// Polls after which the next packet comes in though the last was not purged.
const RX_PURGE_POLLS: u32 = 2;
/// The CRC residue Darkstar's loopback diagnostics were tuned against.
const GOOD_CRC: u32 = 0x2144_df1c;

/// Where the receiver is with a packet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reception {
    /// Ready for the next one.
    Idle,
    /// Its words are coming in.
    Arriving,
    /// The microcode has read it to the end and is still putting it away. Its
    /// last step purges the receiver, which would take a packet that began
    /// meanwhile with it. Counts the polls since.
    Read(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RxState {
    Preamble,
    Data,
}

pub struct Ethernet {
    pub link: Box<dyn PacketLink>,
    turn_off_n: bool,
    rx_even_len: bool,
    rx_good_crc: bool,
    rx_overrun_n: bool,
    rx_good_align: bool,
    tx_underrun: bool,
    tx_collision_n: bool,
    rx_mode_n: bool,
    enable_tx: bool,
    last_word: bool,
    enable_rcv: bool,
    local_loop: bool,
    loop_back: bool,
    defer: bool,
    tick_elapsed: bool,
    out_attn: bool,
    in_attn: bool,
    last_rword: bool,
    tx_running: bool,
    reception: Reception,
    even_len: bool,
    out_data: u16,
    out_latched: bool,
    fifo: VecDeque<u16>,
    fifo_head: u16,
    input: VecDeque<u16>,
    output: Vec<u16>,
    rx_state: RxState,
    crc: Crc32,
    defer_ev: EventId,
    tx_ev: EventId,
    rx_ev: EventId,
    /// Polls in a row that found the receiver off.
    off_polls: u32,
}

impl Ethernet {
    pub fn new(link: Box<dyn PacketLink>) -> Ethernet {
        let mut e = Ethernet {
            link,
            turn_off_n: false,
            rx_even_len: false,
            rx_good_crc: false,
            rx_overrun_n: true,
            rx_good_align: false,
            tx_underrun: false,
            tx_collision_n: true,
            rx_mode_n: true,
            enable_tx: false,
            last_word: false,
            enable_rcv: false,
            local_loop: false,
            loop_back: false,
            defer: false,
            tick_elapsed: false,
            out_attn: false,
            in_attn: false,
            last_rword: false,
            tx_running: false,
            reception: Reception::Idle,
            even_len: false,
            out_data: 0,
            out_latched: false,
            fifo: VecDeque::with_capacity(16),
            fifo_head: 0,
            input: VecDeque::new(),
            output: Vec::new(),
            rx_state: RxState::Preamble,
            crc: Crc32::default(),
            defer_ev: EventId::NONE,
            tx_ev: EventId::NONE,
            rx_ev: EventId::NONE,
            off_polls: 0,
        };
        e.reset();
        e
    }

    pub fn reset(&mut self) {
        self.turn_off_n = false;
        self.rx_even_len = false;
        self.rx_good_crc = false;
        self.rx_overrun_n = true;
        self.tx_underrun = false;
        self.tx_collision_n = true;
        self.rx_mode_n = true;
        self.enable_tx = false;
        self.last_word = false;
        self.enable_rcv = false;
        self.local_loop = false;
        self.loop_back = false;
        self.defer = false;
        self.tick_elapsed = false;
        self.out_attn = false;
        self.in_attn = false;
        self.last_rword = false;
        self.tx_running = false;
        self.reception = Reception::Idle;
        self.even_len = false;
        self.out_data = 0;
        self.out_latched = false;
        self.fifo.clear();
        self.fifo_head = 0;
        self.input.clear();
        self.crc.reset();
    }

    pub fn ether_disp(&self) -> u16 {
        if self.turn_off_n && (self.out_attn || self.in_attn) {
            1
        } else {
            0
        }
    }

    pub fn estatus(&self) -> u16 {
        !((self.turn_off_n as u16)
            | (self.rx_even_len as u16) << 1
            | (self.rx_good_crc as u16) << 2
            | (self.rx_overrun_n as u16) << 3
            | (self.rx_good_align as u16) << 4
            | (!self.tx_underrun as u16) << 5
            | (self.tx_collision_n as u16) << 6
            | (self.rx_mode_n as u16) << 7
            | (self.enable_tx as u16) << 8
            | (self.last_word as u16) << 9
            | (self.enable_rcv as u16) << 10
            | (self.local_loop as u16) << 11
            | (self.loop_back as u16) << 12)
    }

    pub fn eoctl(&mut self, v: u16, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        self.enable_tx = v & 1 != 0;
        self.last_word = v & 2 != 0;
        self.defer = v & 4 != 0;
        self.out_attn = false;
        self.tx_underrun = false;
        self.tx_collision_n = true;
        self.tick_elapsed = false;
        sched.cancel(self.defer_ev);
        if self.defer {
            self.defer_ev = sched.schedule(DEFER_NS, Ev::EtherDefer);
        } else if self.enable_tx && !self.tx_running && !self.last_word {
            self.crc.reset();
            self.start_tx(sched);
        }
        if !self.enable_tx {
            self.fifo.clear();
            self.fifo_head = 0;
            sched.cancel(self.tx_ev);
            self.tx_running = false;
        }
        self.update_wakeup(wake);
    }

    pub fn eictl(&mut self, v: u16, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        let _ = sched;
        self.enable_rcv = v & 1 != 0;
        self.turn_off_n = v & 2 == 0;
        self.local_loop = v & 4 != 0;
        self.loop_back = v & 8 != 0;
        if !self.enable_rcv {
            self.rx_mode_n = true;
            self.rx_state = RxState::Preamble;
            self.in_attn = false;
            self.last_rword = false;
            self.rx_good_crc = true;
            self.rx_good_align = true;
            self.rx_overrun_n = true;
            self.rx_even_len = true;
            if !self.loop_back {
                self.fifo.clear();
                self.fifo_head = 0;
            }
            self.input.clear();
            self.crc.reset();
            // An abandoned packet must not leave the receiver busy.
            sched.cancel(self.rx_ev);
            self.reception = Reception::Idle;
        }
        self.update_wakeup(wake);
    }

    pub fn eodata(&mut self, v: u16) {
        self.out_data = v;
        self.out_latched = true;
    }

    pub fn estrobe(&mut self, cycle: u8, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        if (cycle == 1 || cycle == 3) && !self.last_word {
            if !self.out_latched {
                self.out_attn = false;
            }
            if self.fifo.len() < 16 {
                self.fifo.push_back(self.out_data);
                self.out_latched = false;
                self.out_attn = false;
                self.update_wakeup(wake);
            } else {
                self.fifo.pop_front();
                self.fifo.push_back(self.out_data);
            }
        } else if cycle == 2 {
            self.input.clear();
            self.fifo.clear();
            self.fifo_head = 0;
            self.in_attn = false;
            self.last_rword = false;
            self.rx_mode_n = true;
            sched.cancel(self.rx_ev);
            self.reception = Reception::Idle;
            self.update_wakeup(wake);
        }
    }

    pub fn eidata(&mut self, cycle: u8, _sched: &mut Scheduler<Ev>, wake: &mut u8) -> u16 {
        let mut value = 0;
        if !self.fifo.is_empty() {
            if cycle == 2 {
                self.fifo_head = self.fifo.pop_front().unwrap();
            }
            value = self.fifo_head;
        }
        if self.fifo.is_empty() && (self.last_rword || self.loop_back || self.local_loop) {
            self.reception = if self.loop_back || self.local_loop { Reception::Idle } else { Reception::Read(0) };
            self.last_rword = false;
            self.in_attn = true;
            self.rx_mode_n = false;
            self.rx_good_crc = if self.loop_back || self.local_loop { self.crc.value() == GOOD_CRC } else { true };
            self.rx_even_len = if self.loop_back || self.local_loop { true } else { self.even_len };
            // A last byte alone also leaves the word unaligned. Pilot's head
            // takes a packet with neither mark or with both; the length's
            // alone it refuses, as stray bits.
            self.rx_good_align = self.rx_even_len;
        }
        self.signal_last_word();
        self.update_wakeup(wake);
        value
    }

    /// Attention comes with the last word of a packet, not after it: the
    /// input loop (EtherDLion.mc EInLoop) tests it in the click that stores
    /// that word. A word late, the loop stores one too many, and a packet
    /// that fills its buffer is taken for too long.
    fn signal_last_word(&mut self) {
        if self.last_rword && self.fifo.len() == 1 && !self.loop_back && !self.local_loop {
            self.in_attn = true;
        }
    }

    fn start_tx(&mut self, sched: &mut Scheduler<Ev>) {
        if !self.tx_running {
            sched.cancel(self.tx_ev);
            self.tx_ev = sched.schedule(IPG_NS, Ev::EtherTx);
            self.output.clear();
            self.tx_running = true;
        }
    }

    pub fn defer_done(&mut self, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        self.tick_elapsed = true;
        self.update_wakeup(wake);
        self.tick_elapsed = false;
        if self.enable_tx && !self.tx_running {
            self.start_tx(sched);
        }
    }

    pub fn tx_tick(&mut self, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        if let Some(w) = self.fifo.pop_front() {
            if self.local_loop || self.loop_back {
                self.input.push_back(w);
                self.run_receiver(sched);
            } else {
                self.output.push(w);
            }
        } else if !self.last_word {
            self.tx_underrun = true;
        }
        if self.last_word && self.fifo.is_empty() {
            self.tx_running = false;
            self.out_attn = true;
            self.complete_tx();
        } else if self.tx_underrun {
            self.tx_running = false;
        } else {
            self.tx_ev = sched.schedule(TX_WORD_NS, Ev::EtherTx);
        }
        self.update_wakeup(wake);
    }

    fn complete_tx(&mut self) {
        if self.output.len() < 4 {
            return;
        }
        // Strip the preamble/SFD words the microcode sends.
        if self.output[3] != 0x55d5 {
            return;
        }
        let words = &self.output[4..];
        if words.is_empty() {
            return;
        }
        let mut frame = Vec::with_capacity(words.len() * 2);
        for &w in words {
            frame.push((w >> 8) as u8);
            frame.push(w as u8);
        }
        self.link.send(&frame);
    }

    fn run_receiver(&mut self, sched: &mut Scheduler<Ev>) {
        self.rx_mode_n = false;
        if self.reception != Reception::Arriving && self.enable_rcv {
            let d = if self.local_loop || self.loop_back { RX_LOOPBACK_NS } else { RX_WORD_NS };
            self.rx_ev = sched.schedule(d, Ev::EtherRx);
            self.reception = Reception::Arriving;
        }
    }

    /// The microcode turns the receiver off and on again after every packet.
    /// The link hands over packets the moment they are sent, so the next one
    /// may already be here, though on the wire it would still be on its way:
    /// it waits, and is lost only when the receiver stays off.
    pub fn rx_poll(&mut self, sched: &mut Scheduler<Ev>) {
        let off = !self.enable_rcv || !self.turn_off_n;
        self.off_polls = if off { self.off_polls.saturating_add(1) } else { 0 };
        if let Reception::Read(polls) = self.reception {
            self.reception = if polls + 1 < RX_PURGE_POLLS { Reception::Read(polls + 1) } else { Reception::Idle };
        }
        if !(off || self.enable_tx || self.tx_running || self.local_loop || self.loop_back)
            && self.reception == Reception::Idle
        {
            if let Some(pkt) = self.link.poll() {
                // The hardware also hands the microcode the 4 CRC bytes; the
                // head subtracts them from the received length.
                let mut pkt = pkt;
                pkt.extend_from_slice(&[0; 4]);
                for c in pkt.chunks(2) {
                    let w = if c.len() == 2 { (c[0] as u16) << 8 | c[1] as u16 } else { (c[0] as u16) << 8 };
                    self.input.push_back(w);
                }
                self.fifo.clear();
                self.fifo_head = 0;
                self.rx_state = RxState::Data;
                self.even_len = pkt.len() % 2 == 0;
                self.run_receiver(sched);
            }
        } else if self.off_polls > RX_OFF_POLLS {
            while self.link.poll().is_some() {}
        }
        sched.schedule(RX_POLL_NS, Ev::EtherPoll);
    }

    pub fn rx_tick(&mut self, sched: &mut Scheduler<Ev>, wake: &mut u8) {
        if let Some(&w) = self.input.front() {
            match self.rx_state {
                RxState::Preamble => {
                    self.input.pop_front();
                    if w == 0x55d5 {
                        self.rx_state = RxState::Data;
                    }
                }
                RxState::Data => {
                    if self.fifo.len() < 16 {
                        self.input.pop_front();
                        self.fifo.push_back(w);
                        self.crc.add_word(w);
                        self.update_wakeup(wake);
                    }
                }
            }
        }
        if !self.input.is_empty() {
            self.rx_ev = sched.schedule(RX_WORD_NS, Ev::EtherRx);
        } else {
            self.last_rword = true;
            self.signal_last_word();
            self.update_wakeup(wake);
        }
    }

    fn update_wakeup(&mut self, wake: &mut u8) {
        let tx = self.enable_tx && self.fifo.len() < 16 && !self.defer && !self.last_word;
        let defer = self.defer && self.tick_elapsed;
        let rx = !self.rx_mode_n && (self.fifo.len() > 2 || self.last_rword);
        // TurnOff is how another task gets the Ethernet task's attention
        // (the boot microcode starts and times out its Ethernet boot that way).
        if tx || defer || rx || self.out_attn || self.in_attn || !self.turn_off_n {
            *wake |= 1 << T_ETHER;
        } else {
            *wake &= !(1 << T_ETHER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Sender, channel};

    /// A wire that brings one packet.
    struct Incoming(Option<Vec<u8>>);

    impl PacketLink for Incoming {
        fn send(&mut self, _: &[u8]) {}
        fn poll(&mut self) -> Option<Vec<u8>> {
            self.0.take()
        }
    }

    /// EtherDLion.mc's receive loop: the words it reports as used, or None
    /// for a packet too long for a buffer of `size` words.
    fn receive(packet: &[u8], size: usize) -> Option<(usize, Vec<u16>)> {
        let mut eth = Ethernet::new(Box::new(Incoming(Some(packet.to_vec()))));
        let (mut sched, mut wake) = (Scheduler::new(), 0u8);
        eth.eictl(1, &mut sched, &mut wake);
        eth.rx_poll(&mut sched);
        let mut stored = Vec::new();
        let mut left = size;
        for _ in 0..20_000 {
            sched.advance(400);
            while let Some((ev, _)) = sched.pop_due() {
                if matches!(ev, Ev::EtherRx) {
                    eth.rx_tick(&mut sched, &mut wake);
                }
            }
            if wake & 1 << T_ETHER == 0 {
                continue;
            }
            // The first three words are the destination, read before the loop.
            let end = stored.len() >= 3 && eth.ether_disp() != 0;
            if left == 0 {
                return None;
            }
            stored.push(eth.eidata(2, &mut sched, &mut wake));
            if end {
                return Some((size - left - 1, stored));
            }
            left -= 1;
        }
        panic!("the packet never ended");
    }

    /// EthernetHeadDLion's test of the receive status: good CRC, no overrun,
    /// and either a whole last word or an odd byte at its end.
    #[test]
    fn a_packet_of_an_odd_length_is_a_good_one() {
        for (len, marks) in [(60, 0), (61, 18), (62, 0), (63, 18)] {
            let mut eth = Ethernet::new(Box::new(Incoming(Some(vec![7; len]))));
            let (mut sched, mut wake) = (Scheduler::new(), 0u8);
            eth.eictl(0, &mut sched, &mut wake);
            eth.eictl(1, &mut sched, &mut wake);
            eth.rx_poll(&mut sched);
            while eth.reception == Reception::Arriving {
                sched.advance(400);
                while let Some((ev, _)) = sched.pop_due() {
                    if matches!(ev, Ev::EtherRx) {
                        eth.rx_tick(&mut sched, &mut wake);
                    }
                }
                eth.eidata(2, &mut sched, &mut wake);
            }
            assert_eq!(eth.estatus() & 30, marks, "{len} bytes");
        }
    }

    #[test]
    fn a_packet_that_fills_its_buffer_is_taken_whole() {
        // 576 bytes of XNS, the most there is, and 14 of header. Pilot gives
        // the receiver room for that and the 4 CRC bytes. The 8010 Installer
        // never took the list of scripts, whose packets are this long.
        for bytes in [60, 458, 590] {
            let packet: Vec<u8> = (0..bytes).map(|i| i as u8).collect();
            let (used, stored) = receive(&packet, 297).expect("it fits");
            assert_eq!(used * 2, bytes, "the length leaves the CRC out");
            let data: Vec<u8> = stored.iter().flat_map(|w| w.to_be_bytes()).take(bytes).collect();
            assert_eq!(data, packet);
        }
        assert_eq!(receive(&[0; 592], 297), None);
    }

    #[test]
    fn a_packet_waits_while_the_receiver_is_reset_but_not_while_it_stays_off() {
        // Drongo answers Star 5.2 with two packets at once; the second came
        // while the microcode reset the receiver after the first, and Star
        // waited a second for it to be sent again.
        let taken_after = |polls_off: u32| {
            let mut eth = Ethernet::new(Box::new(Incoming(Some(vec![0; 60]))));
            let (mut sched, mut wake) = (Scheduler::new(), 0u8);
            eth.eictl(0, &mut sched, &mut wake);
            for _ in 0..polls_off {
                eth.rx_poll(&mut sched);
            }
            eth.eictl(1, &mut sched, &mut wake);
            eth.rx_poll(&mut sched);
            eth.reception == Reception::Arriving
        };
        assert!(taken_after(1));
        assert!(taken_after(RX_OFF_POLLS));
        assert!(!taken_after(RX_OFF_POLLS + 1), "nothing old is left for a machine that starts listening");
    }

    /// A wire with packets one right behind the other.
    struct Queue(VecDeque<Vec<u8>>);

    impl PacketLink for Queue {
        fn send(&mut self, _: &[u8]) {}
        fn poll(&mut self) -> Option<Vec<u8>> {
            self.0.pop_front()
        }
    }

    #[test]
    fn a_packet_right_behind_another_of_any_length_is_not_purged_with_it() {
        // Star 5.2 hung a minute listing a drawer with one document in it: the
        // answer was 170 bytes, the packet behind it began while the microcode
        // was putting that one away, and every retransmission went the same way.
        const PUT_AWAY_NS: u64 = 16_000;
        for bytes in (60..=590).step_by(2) {
            let mut eth = Ethernet::new(Box::new(Queue([vec![1; bytes], vec![2; 60]].into())));
            let (mut sched, mut wake) = (Scheduler::new(), 0u8);
            eth.eictl(1, &mut sched, &mut wake);
            sched.schedule(RX_POLL_NS, Ev::EtherPoll);
            let (mut read, mut purge_at) = (Vec::new(), None);
            for now in (0..1_000_000).step_by(400) {
                sched.advance(400);
                while let Some((ev, _)) = sched.pop_due() {
                    match ev {
                        Ev::EtherRx => eth.rx_tick(&mut sched, &mut wake),
                        Ev::EtherPoll => eth.rx_poll(&mut sched),
                        _ => {}
                    }
                }
                if purge_at.is_some_and(|t| now >= t) {
                    eth.estrobe(2, &mut sched, &mut wake);
                    purge_at = None;
                } else if purge_at.is_none() && wake & 1 << T_ETHER != 0 {
                    let last = eth.ether_disp() != 0;
                    read.push(eth.eidata(2, &mut sched, &mut wake));
                    purge_at = last.then_some(now + PUT_AWAY_NS);
                }
            }
            assert!(read.contains(&0x0202), "the packet behind one of {bytes} bytes");
        }
    }

    struct Wire(Sender<Vec<u8>>);

    impl PacketLink for Wire {
        fn send(&mut self, frame: &[u8]) {
            self.0.send(frame.to_vec()).unwrap();
        }
        fn poll(&mut self) -> Option<Vec<u8>> {
            None
        }
    }

    /// The microcode's share of the clicks is a little over 10 Mb/s, so it can
    /// only just keep ahead of the transmitter.
    #[test]
    fn a_long_packet_filled_at_wire_speed_goes_out_whole() {
        const FILL_NS: u64 = 1500;
        let (tx, wire) = channel();
        let mut eth = Ethernet::new(Box::new(Wire(tx)));
        let (mut sched, mut wake) = (Scheduler::new(), 0u8);
        let preamble = [0x5555, 0x5555, 0x5555, 0x55d5];
        let packet: Vec<u16> = (0..300).collect();
        eth.eictl(0, &mut sched, &mut wake);
        eth.eoctl(1, &mut sched, &mut wake);
        let mut run = |eth: &mut Ethernet, wake: &mut u8, ns: u64| {
            for _ in 0..ns / 100 {
                sched.advance(100);
                while let Some((ev, _)) = sched.pop_due() {
                    assert!(matches!(ev, Ev::EtherTx));
                    eth.tx_tick(&mut sched, wake);
                }
            }
        };
        for &word in preamble.iter().chain(&packet) {
            if wake & 1 << T_ETHER == 0 {
                run(&mut eth, &mut wake, TX_WORD_NS);
            }
            eth.eodata(word);
            eth.estrobe(1, &mut Scheduler::new(), &mut wake);
            run(&mut eth, &mut wake, FILL_NS);
        }
        eth.eoctl(3, &mut Scheduler::new(), &mut wake);
        run(&mut eth, &mut wake, 20 * TX_WORD_NS);
        let sent: Vec<u8> = packet.iter().flat_map(|w| w.to_be_bytes()).collect();
        assert_eq!(wire.try_recv(), Ok(sent));
    }
}
