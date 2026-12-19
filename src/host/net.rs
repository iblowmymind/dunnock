//! Host network attachment for the emulated Ethernet controllers.
//!
//! Supported back ends:
//! * none — transmitted frames are discarded;
//! * Dodo "NetHub" — a TCP connection carrying length-prefixed frames
//!   (2-byte big-endian length, then the frame), as used by the Dodo XNS
//!   services emulator and other Xerox emulators; connected when the hub
//!   answers, and again whenever it comes back;
//! * a host Ethernet adapter through libpcap or Npcap (`pcap`).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub mod ether3;
pub mod pcap;

pub trait PacketLink: Send {
    /// Send one Ethernet frame (destination address first, no preamble or FCS).
    fn send(&mut self, frame: &[u8]);
    /// Fetch a received frame, if one is waiting.
    fn poll(&mut self) -> Option<Vec<u8>>;
}

impl PacketLink for crate::localnet::LocalLink {
    fn send(&mut self, frame: &[u8]) {
        crate::localnet::LocalLink::send(self, frame);
    }
    fn poll(&mut self) -> Option<Vec<u8>> {
        crate::localnet::LocalLink::poll(self)
    }
}

/// No network: everything sent vanishes.
pub struct NullLink;

impl PacketLink for NullLink {
    fn send(&mut self, _frame: &[u8]) {}
    fn poll(&mut self) -> Option<Vec<u8>> {
        None
    }
}

/// Connects to `addr` without holding up whoever asks: each attempt runs
/// on a thread of its own (a host that does not answer can take a minute to
/// say so), and a failed one is followed by another after `RETRY`.
pub struct Dialer {
    addr: String,
    attempt: Option<JoinHandle<std::io::Result<TcpStream>>>,
    retry_at: Instant,
}

impl Dialer {
    const RETRY: Duration = Duration::from_secs(2);

    pub fn new(addr: &str) -> Dialer {
        Dialer { addr: addr.to_string(), attempt: None, retry_at: Instant::now() }
    }

    /// The connection, once an attempt has made one.  Call it again after
    /// losing the connection to have another made.
    pub fn poll(&mut self) -> Option<TcpStream> {
        match self.attempt.take() {
            Some(attempt) if !attempt.is_finished() => self.attempt = Some(attempt),
            Some(attempt) => match attempt.join() {
                Ok(Ok(stream)) => return Some(stream),
                Ok(Err(_)) | Err(_) => self.retry_at = Instant::now() + Self::RETRY,
            },
            None if Instant::now() >= self.retry_at => {
                let addr = self.addr.clone();
                self.attempt = thread::Builder::new().spawn(move || TcpStream::connect(addr)).ok();
            }
            None => {}
        }
        None
    }
}

/// The connection to a NetHub: up, with a thread reading its frames, or
/// down and being dialled again.
enum Hub {
    Down,
    Up { stream: TcpStream, frames: Receiver<Vec<u8>> },
}

pub struct NethubLink {
    dialer: Dialer,
    hub: Hub,
    local: [u8; 6],
}

impl NethubLink {
    /// A link to the hub at `addr`, connected as soon as the hub answers
    /// and again whenever it comes back.
    pub fn new(addr: &str, local: [u8; 6]) -> NethubLink {
        NethubLink { dialer: Dialer::new(addr), hub: Hub::Down, local }
    }

    fn up(stream: TcpStream) -> Hub {
        stream.set_nodelay(true).ok();
        let Ok(mut reader) = stream.try_clone() else { return Hub::Down };
        let (tx, frames) = channel();
        thread::spawn(move || loop {
            let mut len = [0u8; 2];
            if reader.read_exact(&mut len).is_err() {
                return;
            }
            let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
            if reader.read_exact(&mut buf).is_err() || tx.send(buf).is_err() {
                return;
            }
        });
        Hub::Up { stream, frames }
    }

    fn hang_up(&mut self) {
        if let Hub::Up { stream, .. } = std::mem::replace(&mut self.hub, Hub::Down) {
            // Ends the reader thread's wait.
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Drop for NethubLink {
    fn drop(&mut self) {
        self.hang_up();
    }
}

impl PacketLink for NethubLink {
    fn send(&mut self, frame: &[u8]) {
        let Hub::Up { stream, .. } = &mut self.hub else { return };
        let n = frame.len().min(0xffff);
        let mut buf = Vec::with_capacity(n + 2);
        buf.extend_from_slice(&(n as u16).to_be_bytes());
        buf.extend_from_slice(&frame[..n]);
        if stream.write_all(&buf).is_err() {
            self.hang_up();
        }
    }

    fn poll(&mut self) -> Option<Vec<u8>> {
        loop {
            match &self.hub {
                Hub::Down => {
                    self.hub = Self::up(self.dialer.poll()?);
                }
                Hub::Up { frames, .. } => match frames.try_recv() {
                    Ok(f) if f.len() >= 6 && (f[0..6] == self.local || f[0] & 1 != 0) => return Some(f),
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => return None,
                    // The hub went away: dial again.
                    Err(TryRecvError::Disconnected) => self.hang_up(),
                },
            }
        }
    }
}

/// Build a link from a configuration string: "" / "none", "nethub:host:port"
/// or "pcap:DEVICE".
pub fn open_link(spec: &str, local: [u8; 6]) -> Box<dyn PacketLink> {
    let s = spec.trim();
    if let Some(rest) = s.strip_prefix("nethub:") {
        return Box::new(NethubLink::new(rest, local));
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
        crate::config::NetInterface::Local => Box::new(crate::localnet::link_for(cfg, local)),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn poll_until(link: &mut NethubLink) -> Vec<u8> {
        for _ in 0..1000 {
            if let Some(frame) = link.poll() {
                return frame;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("no frame");
    }

    /// A hub that was not up yet, or went away, used to leave the machine
    /// without a network until it was reset.
    #[test]
    fn a_nethub_link_connects_late_and_again_after_the_hub_restarts() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let me = [0, 0, 0xaa, 1, 2, 3];
        let mut link = NethubLink::new(&listener.local_addr().unwrap().to_string(), me);
        let frame = |tag: u8| [&me[..], &[tag; 10]].concat();
        let wire = |tag: u8| [&[0u8, 16][..], &frame(tag)].concat();
        listener.set_nonblocking(true).unwrap();
        for tag in [1, 2] {
            // The machine keeps polling; in time the hub sees it connect.
            let mut hub = (0..2000)
                .find_map(|_| {
                    assert!(link.poll().is_none());
                    thread::sleep(Duration::from_millis(5));
                    listener.accept().ok()
                })
                .expect("the link dials the hub")
                .0;
            hub.set_nonblocking(false).unwrap();
            hub.write_all(&wire(tag)).unwrap();
            assert_eq!(poll_until(&mut link), frame(tag));
            link.send(&frame(9));
            let mut echoed = [0u8; 18];
            hub.read_exact(&mut echoed).unwrap();
            assert_eq!(echoed[..], wire(9)[..]);
            // The hub goes away; the next poll notices and dials again.
        }
    }
}
