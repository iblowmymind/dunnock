//! The Ethernet board, which the software of the Ethernet discs drives and
//! the diagnostics disc tests; everything here is read off those two.
//!
//! | Port | |
//! |---|---|
//! | 40 | out: the receiver, 80 on, 40 interrupts; in: the same high half, 04 a packet is in, 02 its CRC was wrong |
//! | 41 | out: the transmitter, 80 go, 40 interrupts; in: the same high half, 08 sent, 04 it collided |
//! | 43 | in: what interrupted, 80 the receiver, 40 the transmitter; reading ends the interrupt |
//! | 48-4F | in: the machine's address, a check byte, and its complement |
//!
//! Packets go through the second DMA chip: channel 0 receives and channel 1
//! sends.  The software sends the preamble itself, and the board adds the
//! CRC.  It receives the packet with the CRC and no preamble.

use crate::host::net::{Crc32, PacketLink};
use std::collections::VecDeque;

const ON: u8 = 0x80;
const INTERRUPTS: u8 = 0x40;
const RECEIVED: u8 = 0x04;
const BAD_CRC: u8 = 0x02;
const SENT: u8 = 0x08;
const BY_RECEIVER: u8 = 0x80;
const BY_TRANSMITTER: u8 = 0x40;

const SHORTEST: usize = 60;
const CRC: usize = 4;
/// The last byte of the preamble.
const START: u8 = 0xd5;
/// Packets kept for a receiver that is not on: the hosts of today send
/// their answers sooner than it is again.
const KEPT: usize = 16;

/// What the transmitter is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sending {
    Nothing,
    /// Waiting for the DMA chip to have a packet: the software sets the
    /// transmitter going first.
    Fetching,
    OnTheWire,
}

pub struct Ethernet {
    link: Box<dyn PacketLink>,
    address: [u8; 6],
    receiver: u8,
    transmitter: u8,
    sending: Sending,
    interrupts: u8,
    waiting: VecDeque<Vec<u8>>,
}

impl Ethernet {
    pub fn new(link: Box<dyn PacketLink>, address: [u8; 6]) -> Ethernet {
        Ethernet { link, address, receiver: 0, transmitter: 0, sending: Sending::Nothing, interrupts: 0, waiting: VecDeque::new() }
    }

    /// RESTART: the wire and the address stay.
    pub fn reset(self) -> Ethernet {
        Ethernet::new(self.link, self.address)
    }

    pub fn read(&mut self, port: u8) -> u8 {
        let check = !self.address.iter().fold(0, |sum, byte| sum ^ byte);
        match port {
            0x40 => self.receiver,
            0x41 => self.transmitter,
            0x43 => std::mem::take(&mut self.interrupts),
            0x48..=0x4d => self.address[usize::from(port - 0x48)],
            0x4e => check,
            0x4f => !check,
            _ => 0xff,
        }
    }

    /// Port 40: turn the receiver on or off, which forgets the last packet.
    pub fn control_receiver(&mut self, v: u8) {
        self.receiver = v & 0xf0;
    }

    /// Port 41: send a packet, or be done with the last.
    pub fn control_transmitter(&mut self, v: u8) {
        self.transmitter = v & 0xf0;
        self.sending = if v & ON != 0 { Sending::Fetching } else { Sending::Nothing };
    }

    /// Whether there is a packet to fetch and [`send`](Self::send).
    pub fn wants_packet(&self) -> bool {
        self.sending == Sending::Fetching
    }

    /// Send what the software put together: preamble, then the packet.
    /// Returns how long the wire takes, in nanoseconds.
    pub fn send(&mut self, bytes: &[u8]) -> u64 {
        const NS_PER_BYTE: u64 = 800;
        self.sending = Sending::OnTheWire;
        if let Some(start) = bytes.iter().position(|b| *b == START) {
            let mut packet = bytes[start + 1..].to_vec();
            packet.resize(packet.len().max(SHORTEST), 0);
            self.link.send(&packet);
        }
        (bytes.len() + CRC) as u64 * NS_PER_BYTE
    }

    /// The transmitter is done, unless the software stopped it.
    pub fn sent(&mut self) {
        if self.sending != Sending::OnTheWire {
            return;
        }
        self.sending = Sending::Nothing;
        self.transmitter |= SENT;
        if self.transmitter & INTERRUPTS != 0 {
            self.interrupts |= BY_TRANSMITTER;
        }
    }

    /// The next packet for this machine with its CRC, if the receiver is on
    /// and has none yet.
    pub fn next_packet(&mut self) -> Option<Vec<u8>> {
        while let Some(packet) = self.link.poll() {
            let group = packet.first().is_some_and(|b| b & 1 != 0);
            if packet.len() > 14 && (group || packet.starts_with(&self.address)) && self.waiting.len() < KEPT {
                self.waiting.push_back(packet);
            }
        }
        if self.receiver & (ON | RECEIVED) != ON {
            return None;
        }
        let mut packet = self.waiting.pop_front()?;
        packet.resize(packet.len().max(SHORTEST), 0);
        let mut crc = Crc32::default();
        packet.iter().for_each(|b| crc.add_byte(*b));
        packet.extend(crc.value().to_le_bytes());
        Some(packet)
    }

    /// The packet is in memory, `whole` or cut off.
    pub fn received(&mut self, whole: bool) {
        self.receiver |= if whole { RECEIVED } else { RECEIVED | BAD_CRC };
        if self.receiver & INTERRUPTS != 0 {
            self.interrupts |= BY_RECEIVER;
        }
    }

    pub fn interrupt(&self) -> bool {
        self.interrupts != 0
    }

    pub fn connect(&mut self, link: Box<dyn PacketLink>) {
        self.link = link;
    }
}
