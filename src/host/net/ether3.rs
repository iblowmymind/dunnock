//! The 3 Mb Experimental Ethernet of the Alto, Dolphin and Dorado carried
//! over a host's 10 Mb Ethernet adapter, as ContrAlto and the LCM+L IFS
//! server carry it, so that a machine here can talk to them and to other
//! emulators that use the same scheme:
//!
//! - each 3 Mb packet travels in one 10 Mb frame of Ethernet type `0xbeef`,
//!   sent to the 10 Mb broadcast address from `00:00:aa:01:02:<host>`, the
//!   sender's 8-bit 3 Mb host number in the last byte;
//! - the frame's data is the packet's length in words (big-endian), then the
//!   packet's words (big-endian): its `dst<<8 | src` word, its type word and
//!   the rest, without the CRC, which every receiving controller supplies;
//! - a station takes every encapsulated packet but its own, and its
//!   controller filters them by 3 Mb destination, as the real wire did.

use super::pcap::PcapLink;
use super::PacketLink;
use crate::machine::dolphin::ether3::{Ether3Node, Frame};
use std::collections::VecDeque;

/// The 10 Mb Ethernet type of an encapsulated 3 Mb packet.
pub const ETHERTYPE: u16 = 0xbeef;
/// How often the host adapter is looked at, in emulated time, when nothing
/// is waiting.
const POLL_NS: u64 = 100_000;

/// The 10 Mb source address of 3 Mb host `host`.
pub fn mac(host: u8) -> [u8; 6] {
    [0x00, 0x00, 0xaa, 0x01, 0x02, host]
}

/// A 3 Mb packet in its 10 Mb frame, sent from 3 Mb host `host`.
pub fn encapsulate(host: u8, packet: &[u16]) -> Vec<u8> {
    let mut f = Vec::with_capacity(16 + packet.len() * 2);
    f.extend_from_slice(&[0xff; 6]);
    f.extend_from_slice(&mac(host));
    f.extend_from_slice(&ETHERTYPE.to_be_bytes());
    f.extend_from_slice(&(packet.len() as u16).to_be_bytes());
    for w in packet {
        f.extend_from_slice(&w.to_be_bytes());
    }
    f
}

/// The 3 Mb packet a 10 Mb frame carries, if it carries one.
pub fn decapsulate(frame: &[u8]) -> Option<Frame> {
    if frame.len() < 16 || frame[12..14] != ETHERTYPE.to_be_bytes() {
        return None;
    }
    let n = u16::from_be_bytes([frame[14], frame[15]]) as usize;
    let data = frame.get(16..16 + 2 * n)?;
    if n == 0 {
        return None;
    }
    Some(data.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect())
}

/// The machine's 3 Mb wire, out through a host adapter.
pub struct HostEther3 {
    host: u8,
    link: Box<dyn PacketLink>,
    queue: VecDeque<Frame>,
    now: u64,
}

impl HostEther3 {
    pub fn new(host: u8, link: Box<dyn PacketLink>) -> HostEther3 {
        HostEther3 { host, link, queue: VecDeque::new(), now: 0 }
    }

    /// The machine with 3 Mb host number `host` on host adapter `device`.
    pub fn open(device: &str, host: u8) -> Result<HostEther3, String> {
        Ok(HostEther3::new(host, Box::new(PcapLink::open(device, mac(host))?)))
    }

    fn fill(&mut self) {
        let me = mac(self.host);
        while let Some(f) = self.link.poll() {
            if f.len() >= 12 && f[6..12] == me {
                continue;
            }
            if let Some(p) = decapsulate(&f) {
                if self.queue.len() < 64 {
                    self.queue.push_back(p);
                }
            }
        }
    }
}

impl Ether3Node for HostEther3 {
    fn receive(&mut self, frame: &[u16], now: u64) {
        self.now = self.now.max(now);
        if !frame.is_empty() {
            self.link.send(&encapsulate(self.host, frame));
        }
    }

    fn poll(&mut self, now: u64) -> Option<Frame> {
        self.now = self.now.max(now);
        if self.queue.is_empty() {
            self.fill();
        }
        self.queue.pop_front()
    }

    fn next_event(&self) -> u64 {
        if self.queue.is_empty() {
            self.now + POLL_NS
        } else {
            self.now
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn frames_as_contralto_builds_them() {
        let f = encapsulate(0o42, &[0o001042, 0o1000, 0x1234]);
        assert_eq!(&f[0..6], &[0xff; 6]);
        assert_eq!(&f[6..12], &[0, 0, 0xaa, 1, 2, 0o42]);
        assert_eq!(&f[12..], &[0xbe, 0xef, 0, 3, 0x02, 0x22, 0x02, 0x00, 0x12, 0x34]);
        assert_eq!(decapsulate(&f).unwrap(), vec![0o001042, 0o1000, 0x1234]);
    }

    #[test]
    fn padding_and_other_frames() {
        // A short frame padded to the 10 Mb minimum keeps only its packet.
        let mut f = encapsulate(5, &[0x0105, 0x0200]);
        f.resize(60, 0);
        assert_eq!(decapsulate(&f).unwrap(), vec![0x0105, 0x0200]);
        // A length running past the frame, or another type, carries nothing.
        let mut bad = encapsulate(5, &[1, 2]);
        bad[15] = 40;
        assert!(decapsulate(&bad).is_none());
        let mut other = encapsulate(5, &[1, 2]);
        other[12] = 0x08;
        assert!(decapsulate(&other).is_none());
    }

    /// Frames sent, and frames waiting to be received.
    type Frames = (Vec<Vec<u8>>, VecDeque<Vec<u8>>);
    struct Wire(Arc<Mutex<Frames>>);
    impl PacketLink for Wire {
        fn send(&mut self, f: &[u8]) {
            self.0.lock().unwrap().0.push(f.to_vec());
        }
        fn poll(&mut self) -> Option<Vec<u8>> {
            self.0.lock().unwrap().1.pop_front()
        }
    }

    #[test]
    fn node_sends_and_receives() {
        let wire = Arc::new(Mutex::new((Vec::new(), VecDeque::new())));
        let mut n = HostEther3::new(0o100, Box::new(Wire(wire.clone())));
        n.receive(&[0x0040, 0x0200, 7], 1_000);
        assert_eq!(wire.lock().unwrap().0[0], encapsulate(0o100, &[0x0040, 0x0200, 7]));
        assert_eq!(n.next_event(), 1_000 + POLL_NS);
        wire.lock().unwrap().1.push_back(vec![0u8; 60]);
        wire.lock().unwrap().1.push_back(encapsulate(0o40, &[0x4020, 0x0200, 9]));
        assert_eq!(n.poll(2_000).unwrap(), vec![0x4020, 0x0200, 9]);
        assert!(n.poll(3_000).is_none());
    }
}
