//! The host end of an emulated serial port.
//!
//! * `none`               no connection: output is dropped, nothing arrives
//! * `listen:PORT`        a TCP server on 127.0.0.1:PORT; one client at a time
//!                        (connect with `nc localhost PORT` or telnet)
//! * `connect:HOST:PORT`  a TCP client, dialling again if the peer goes away
//! * `file:PATH`          output appended to a file; nothing arrives
//! * `printer[:PAPER]`    a character printer: output is laid out on pages
//!                        (Letter unless PAPER names another size) and printed
//!                        through the print pipeline when the host goes quiet
//! * `4045[:PAPER]`       a Xerox 4045 Laser CP in Diablo 630 emulation
//!                        (ViewPoint's Local Character Printing 630)
//! * `console`            a terminal window the GUI opens when the machine
//!                        starts (a VT100-style console on the port)
//!
//! All sockets are non-blocking and connections are made on a thread of
//! their own; the machine polls the link from its emulation loop and is
//! never held up by it.  What a slow TCP peer has not taken yet waits for it.

pub mod framing;

use std::io::{ErrorKind, Read, Write};
use std::collections::VecDeque;
use crate::host::net::Dialer;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub enum Link {
    None,
    Tcp(Socket),
    File(std::fs::File),
    Printer(crate::host::print::text::TextPrinter),
    Laser(crate::host::print::diablo::DiabloPrinter),
    Console(Arc<ConsolePipe>),
}

/// How a TCP link gets its peer.
enum Source {
    Listen(TcpListener),
    Dial(Dialer),
}

/// A connected peer, and what it has not taken yet.
struct Peer {
    stream: TcpStream,
    unsent: VecDeque<u8>,
}

/// The TCP side of a `listen:` or `connect:` link: one peer at a time,
/// taken on again after it goes away.
pub struct Socket {
    source: Source,
    peer: Option<Peer>,
}

impl Peer {
    /// What a peer that is not reading may leave waiting; the guest's
    /// output beyond it is dropped, as on a line with no flow control.
    const MAX_UNSENT: usize = 1 << 20;

    fn new(stream: TcpStream) -> Peer {
        let _ = stream.set_nonblocking(true);
        let _ = stream.set_nodelay(true);
        Peer { stream, unsent: VecDeque::new() }
    }

    /// Send as much of what is waiting as the peer takes now.  A peer
    /// that is slow keeps its connection: the rest goes later.
    fn flush(&mut self) -> std::io::Result<()> {
        while !self.unsent.is_empty() {
            match self.stream.write(self.unsent.as_slices().0) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(n) => drop(self.unsent.drain(..n)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn read(&mut self, max: usize) -> std::io::Result<Vec<u8>> {
        let mut buf = vec![0u8; max];
        match self.stream.read(&mut buf) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf.truncate(n),
            Err(e) if e.kind() == ErrorKind::WouldBlock => buf.clear(),
            Err(e) => return Err(e),
        }
        Ok(buf)
    }
}

impl Socket {
    fn new(source: Source) -> Socket {
        Socket { source, peer: None }
    }

    /// The peer, taking one on if none is connected and one is there.
    fn peer(&mut self) -> Option<&mut Peer> {
        if self.peer.is_none() {
            let stream = match &mut self.source {
                Source::Listen(listener) => listener.accept().ok().map(|(stream, _)| stream),
                Source::Dial(dialer) => dialer.poll(),
            };
            self.peer = stream.map(Peer::new);
        }
        self.peer.as_mut()
    }

    /// Do `io` with the peer; one that has gone away is let go of.
    fn with_peer<T: Default>(&mut self, io: impl FnOnce(&mut Peer) -> std::io::Result<T>) -> T {
        match self.peer().map(io) {
            Some(Ok(done)) => done,
            Some(Err(_)) => {
                self.peer = None;
                T::default()
            }
            None => T::default(),
        }
    }

    fn send(&mut self, data: &[u8]) {
        self.with_peer(|peer| {
            let room = Peer::MAX_UNSENT.saturating_sub(peer.unsent.len());
            peer.unsent.extend(&data[..data.len().min(room)]);
            peer.flush()
        })
    }

    fn receive(&mut self, max: usize) -> Vec<u8> {
        self.with_peer(|peer| {
            peer.flush()?;
            peer.read(max)
        })
    }
}

/// The two directions of a `console` link, shared between the machine and
/// the terminal window that shows it.
#[derive(Default)]
pub struct ConsolePipe {
    /// What the guest sent, not yet shown.
    to_host: Mutex<Vec<u8>>,
    /// What was typed, not yet received by the guest.
    to_guest: Mutex<VecDeque<u8>>,
}

impl ConsolePipe {
    /// Take what the guest sent since the last call.
    pub fn take_output(&self) -> Vec<u8> {
        std::mem::take(&mut *self.to_host.lock().unwrap())
    }

    /// Queue typed bytes for the guest.
    pub fn type_bytes(&self, bytes: &[u8]) {
        let mut q = self.to_guest.lock().unwrap();
        if q.len() < 1 << 16 {
            q.extend(bytes);
        }
    }

    /// The far end (the guest, or a program on the host) sends `data`
    /// to the window.
    pub fn show(&self, data: &[u8]) {
        let mut out = self.to_host.lock().unwrap();
        if out.len() < 1 << 20 {
            out.extend_from_slice(data);
        }
    }

    /// The far end takes what was typed (at most `max` bytes).
    pub fn take_typed(&self, max: usize) -> Vec<u8> {
        let mut q = self.to_guest.lock().unwrap();
        let n = q.len().min(max);
        q.drain(..n).collect()
    }
}

/// Whether `spec` names a console link.
pub fn is_console(spec: &str) -> bool {
    spec.trim().eq_ignore_ascii_case("console")
}

/// A link specification, parsed but not opened.
enum Spec<'a> {
    None,
    Console,
    Listen(u16),
    Connect(&'a str),
    File(&'a str),
    Printer(crate::host::print::Paper),
    Laser(crate::host::print::Paper),
}

impl Spec<'_> {
    fn parse(spec: &str) -> Result<Spec<'_>, String> {
        let s = spec.trim();
        let (kind, rest) = s.split_once(':').unwrap_or((s, ""));
        let paper = || match rest {
            "" => Ok(crate::host::print::Paper::LETTER),
            name => crate::host::print::Paper::by_name(name).ok_or_else(|| format!("unknown paper size in '{s}'")),
        };
        match kind.to_ascii_lowercase().as_str() {
            "" | "none" if rest.is_empty() => Ok(Spec::None),
            "console" if rest.is_empty() => Ok(Spec::Console),
            "listen" => rest.parse().map(Spec::Listen).map_err(|_| format!("bad port in '{s}'")),
            "connect" => match rest.rsplit_once(':') {
                Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => Ok(Spec::Connect(rest)),
                _ => Err(format!("expected connect:HOST:PORT, got '{s}'")),
            },
            "file" if !rest.is_empty() => Ok(Spec::File(rest)),
            "printer" => paper().map(Spec::Printer),
            "4045" => paper().map(Spec::Laser),
            _ => Err(format!("expected none, console, listen:PORT, connect:HOST:PORT, file:PATH, printer[:PAPER] or 4045[:PAPER], got '{s}'")),
        }
    }
}

impl Link {
    /// Validate a specification without opening anything.
    pub fn check(spec: &str) -> Result<(), String> {
        Spec::parse(spec).map(|_| ())
    }

    pub fn open(spec: &str) -> Result<Link, String> {
        let failed = |e: std::io::Error| format!("rs232 {}: {e}", spec.trim());
        Ok(match Spec::parse(spec)? {
            Spec::None => Link::None,
            Spec::Console => Link::Console(Arc::new(ConsolePipe::default())),
            Spec::Laser(paper) => Link::Laser(crate::host::print::diablo::DiabloPrinter::new("4045 Laser CP", paper)),
            Spec::Printer(paper) => Link::Printer(crate::host::print::text::TextPrinter::new("Serial printer", paper)),
            Spec::Listen(port) => {
                let listener = TcpListener::bind(("127.0.0.1", port)).map_err(failed)?;
                listener.set_nonblocking(true).map_err(failed)?;
                Link::Tcp(Socket::new(Source::Listen(listener)))
            }
            Spec::Connect(addr) => Link::Tcp(Socket::new(Source::Dial(Dialer::new(addr)))),
            Spec::File(path) => Link::File(std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(failed)?),
        })
    }

    /// The TCP port a `listen:` link is listening on.
    pub fn listening_port(&self) -> Option<u16> {
        match self {
            Link::Tcp(Socket { source: Source::Listen(listener), .. }) => listener.local_addr().ok().map(|a| a.port()),
            _ => None,
        }
    }

    /// The pipe of a console link.
    pub fn console(&self) -> Option<Arc<ConsolePipe>> {
        match self {
            Link::Console(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// Send bytes the guest transmitted.
    pub fn send(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        match self {
            Link::None => {}
            Link::File(f) => drop(f.write_all(data)),
            Link::Printer(p) => p.write(data),
            Link::Laser(p) => p.write(data),
            Link::Console(p) => p.show(data),
            Link::Tcp(socket) => socket.send(data),
        }
    }

    /// A note for the user on a console link, on a line of its own, as a
    /// modem would print one; other links carry only the guest's bytes.
    pub fn note(&mut self, text: &str) {
        if let Link::Console(p) = self {
            p.show(format!("\r\n[{text}]\r\n").as_bytes());
        }
    }

    /// Whether a peer is attached (a TCP client connected; files and
    /// printers always are): the modem inputs a serial port would see.
    pub fn connected(&mut self) -> bool {
        match self {
            Link::None => false,
            Link::Tcp(socket) => socket.peer().is_some(),
            _ => true,
        }
    }

    /// Let a printer hand over a finished job (for links nothing is read
    /// from, such as a printer on an output-only port).
    pub fn poll(&mut self) {
        match self {
            Link::Printer(p) => p.poll(),
            Link::Laser(p) => p.poll(),
            _ => {}
        }
    }

    /// Bytes waiting from the host (at most `max`).
    pub fn receive(&mut self, max: usize) -> Vec<u8> {
        let max = max.max(1);
        match self {
            Link::None | Link::File(_) => Vec::new(),
            Link::Printer(p) => {
                p.poll();
                Vec::new()
            }
            Link::Laser(p) => {
                p.poll();
                p.take_replies(max)
            }
            Link::Console(p) => p.take_typed(max),
            Link::Tcp(socket) => socket.receive(max),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn specs() {
        assert!(Link::check("none").is_ok());
        assert!(Link::check("listen:2323").is_ok());
        assert!(Link::check("connect:localhost:23").is_ok());
        assert!(Link::check("file:/tmp/x").is_ok());
        assert!(Link::check("listen:x").is_err());
        assert!(Link::check("serial").is_err());
        assert!(Link::check("console").is_ok());
        for ok in ["", " None ", "printer", "Printer:a4", "4045", "4045:legal", "connect:[::1]:23"] {
            assert!(Link::check(ok).is_ok(), "{ok}");
        }
        for bad in ["printer:foolscap", "connect:host", "connect::23", "file:", "none:1", "console:x", "tty"] {
            assert!(Link::check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn console_round_trip() {
        let mut l = Link::open("console").unwrap();
        let pipe = l.console().unwrap();
        l.send(b"login: ");
        assert_eq!(pipe.take_output(), b"login: ");
        assert!(pipe.take_output().is_empty());
        pipe.type_bytes(b"ab");
        assert_eq!(l.receive(1), b"a");
        assert_eq!(l.receive(8), b"b");
    }

    /// A peer that stops reading is not disconnected at the first write its
    /// socket will not take whole.
    #[test]
    fn a_slow_peer_keeps_its_connection_and_gets_everything() {
        let mut l = Link::open("listen:0").unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", l.listening_port().unwrap())).unwrap();
        let chunk: Vec<u8> = (0..=255).collect();
        let total = 600_000;
        for _ in 0..200 {
            if l.connected() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // More than the socket buffers hold, with nobody reading.
        (0..total / chunk.len()).for_each(|_| l.send(&chunk));
        assert!(l.connected());
        c.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 65536];
        for _ in 0..2000 {
            if got.len() >= total / chunk.len() * chunk.len() {
                break;
            }
            l.receive(1);
            if let Ok(n) = c.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
            }
        }
        assert_eq!(got.len(), total / chunk.len() * chunk.len());
        assert!(got.chunks(256).all(|part| part == chunk));
    }

    #[test]
    fn listen_round_trip() {
        let mut l = Link::open("listen:0").unwrap();
        let port = l.listening_port().unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"hi").unwrap();
        let mut got = Vec::new();
        for _ in 0..200 {
            got.extend(l.receive(16));
            if got.len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, b"hi");
        l.send(b"ok");
        let mut b = [0u8; 2];
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"ok");
    }
}
