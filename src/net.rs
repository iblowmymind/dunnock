//! Host network attachment for the emulated Ethernet controllers.
//!
//! Supported back ends:
//! * none — transmitted frames are discarded;
//! * Dodo "NetHub" — a TCP connection carrying length-prefixed frames
//!   (2-byte big-endian length, then the frame), as used by the Dodo XNS
//!   services emulator and other Xerox emulators;
//! * a host Ethernet adapter through libpcap or Npcap (`pcap`).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

pub mod ether3;
pub mod pcap;

pub trait PacketLink: Send {
    /// Send one Ethernet frame (destination address first, no preamble or FCS).
    fn send(&mut self, frame: &[u8]);
    /// Fetch a received frame, if one is waiting.
    fn poll(&mut self) -> Option<Vec<u8>>;
}

/// No network: everything sent vanishes.
pub struct NullLink;

impl PacketLink for NullLink {
    fn send(&mut self, _frame: &[u8]) {}
    fn poll(&mut self) -> Option<Vec<u8>> {
        None
    }
}

pub struct NethubLink {
    stream: TcpStream,
    rx: Receiver<Vec<u8>>,
    local: [u8; 6],
}

impl NethubLink {
    pub fn connect(addr: &str, local: [u8; 6]) -> std::io::Result<NethubLink> {
        let stream = TcpStream::connect(addr)?;
        stream.set_nodelay(true).ok();
        let mut reader = stream.try_clone()?;
        let (tx, rx) = channel();
        thread::spawn(move || loop {
            let mut len = [0u8; 2];
            if reader.read_exact(&mut len).is_err() {
                return;
            }
            let n = u16::from_be_bytes(len) as usize;
            let mut buf = vec![0u8; n];
            if reader.read_exact(&mut buf).is_err() {
                return;
            }
            if tx.send(buf).is_err() {
                return;
            }
        });
        Ok(NethubLink { stream, rx, local })
    }
}

impl PacketLink for NethubLink {
    fn send(&mut self, frame: &[u8]) {
        let n = frame.len().min(0xffff);
        let mut buf = Vec::with_capacity(n + 2);
        buf.extend_from_slice(&(n as u16).to_be_bytes());
        buf.extend_from_slice(&frame[..n]);
        let _ = self.stream.write_all(&buf);
    }

    fn poll(&mut self) -> Option<Vec<u8>> {
        loop {
            match self.rx.try_recv() {
                Ok(f) => {
                    if f.len() >= 6 {
                        let dst = &f[0..6];
                        if dst == self.local || dst == [0xff; 6] || dst[0] & 1 != 0 {
                            return Some(f);
                        }
                        continue;
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => return None,
            }
        }
    }
}

/// Build a link from a configuration string: "" / "none", "nethub:host:port"
/// or "pcap:DEVICE".
pub fn open_link(spec: &str, local: [u8; 6]) -> Box<dyn PacketLink> {
    let s = spec.trim();
    if let Some(rest) = s.strip_prefix("nethub:") {
        match NethubLink::connect(rest, local) {
            Ok(l) => return Box::new(l),
            Err(e) => eprintln!("dunnock: cannot connect to NetHub at {rest}: {e}; network disabled"),
        }
    } else if let Some(dev) = s.strip_prefix("pcap:") {
        match pcap::PcapLink::open(dev, local) {
            Ok(l) => return Box::new(l),
            Err(e) => eprintln!("dunnock: cannot open network adapter {dev}: {e}; network disabled"),
        }
    }
    Box::new(NullLink)
}

/// The machine's Ethernet as its configuration sets it: none, a NetHub,
/// or the local network services it selected.
pub fn link_for(cfg: &crate::config::Config, local: [u8; 6]) -> Box<dyn PacketLink> {
    match cfg.net_interface {
        crate::config::NetInterface::Local => Box::new(crate::localnet::LocalLink::for_machine(cfg, local)),
        _ => open_link(&cfg.network_spec(), local),
    }
}

/// Ethernet CRC-32 (IEEE 802.3, reflected).
#[derive(Clone, Copy)]
pub struct Crc32(u32);

impl Default for Crc32 {
    fn default() -> Self {
        Crc32(0xffff_ffff)
    }
}

impl Crc32 {
    pub fn reset(&mut self) {
        self.0 = 0xffff_ffff;
    }
    pub fn add_byte(&mut self, b: u8) {
        let mut c = self.0 ^ b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        self.0 = c;
    }
    pub fn add_word(&mut self, w: u16) {
        self.add_byte((w >> 8) as u8);
        self.add_byte(w as u8);
    }
    pub fn value(&self) -> u32 {
        !self.0
    }
}
