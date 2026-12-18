//! The host end of an emulated serial port.
//!
//! * `none`               no connection: output is dropped, nothing arrives
//! * `listen:PORT`        a TCP server on 127.0.0.1:PORT; one client at a time
//!                        (connect with `nc localhost PORT` or telnet)
//! * `connect:HOST:PORT`  a TCP client, reconnecting if the peer goes away
//! * `file:PATH`          output appended to a file; nothing arrives
//! * `printer[:PAPER]`    a character printer: output is laid out on pages
//!                        (Letter unless PAPER names another size) and printed
//!                        through the print pipeline when the host goes quiet
//! * `4045[:PAPER]`       a Xerox 4045 Laser CP in Diablo 630 emulation
//!                        (ViewPoint's Local Character Printing 630)
//! * `console`            a terminal window the GUI opens when the machine
//!                        starts (a VT100-style console on the port)
//!
//! All sockets are non-blocking; the machine polls the link from its
//! emulation loop.

use std::io::{ErrorKind, Read, Write};
use std::collections::VecDeque;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Link {
    None,
    Listen { listener: TcpListener, client: Option<TcpStream> },
    Connect { addr: String, stream: Option<TcpStream>, retry_at: Instant },
    File(std::fs::File),
    Printer(crate::print::text::TextPrinter),
    Laser(crate::print::diablo::DiabloPrinter),
    Console(Arc<ConsolePipe>),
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
}

/// Whether `spec` names a console link.
pub fn is_console(spec: &str) -> bool {
    spec.trim().eq_ignore_ascii_case("console")
}

impl Link {
    /// Validate a specification without opening anything.
    pub fn check(spec: &str) -> Result<(), String> {
        let s = spec.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") || is_console(s) {
            return Ok(());
        }
        match s.split_once(':') {
            Some(("listen", p)) => p.parse::<u16>().map(|_| ()).map_err(|_| format!("bad port in '{s}'")),
            Some(("connect", hp)) => match hp.rsplit_once(':') {
                Some((h, p)) if !h.is_empty() && p.parse::<u16>().is_ok() => Ok(()),
                _ => Err(format!("expected connect:HOST:PORT, got '{s}'")),
            },
            Some(("file", p)) if !p.is_empty() => Ok(()),
            Some(("printer" | "4045", p)) => crate::print::Paper::by_name(p).map(|_| ()).ok_or_else(|| format!("unknown paper size in '{s}'")),
            None if s.eq_ignore_ascii_case("printer") || s == "4045" => Ok(()),
            _ => Err(format!("expected none, console, listen:PORT, connect:HOST:PORT, file:PATH, printer[:PAPER] or 4045[:PAPER], got '{s}'")),
        }
    }

    pub fn open(spec: &str) -> Result<Link, String> {
        Self::check(spec)?;
        let s = spec.trim();
        if s.is_empty() || s.eq_ignore_ascii_case("none") {
            return Ok(Link::None);
        }
        if is_console(s) {
            return Ok(Link::Console(Arc::new(ConsolePipe::default())));
        }
        if s == "4045" || s.starts_with("4045:") {
            let paper = s.split_once(':').and_then(|(_, p)| crate::print::Paper::by_name(p)).unwrap_or(crate::print::Paper::LETTER);
            return Ok(Link::Laser(crate::print::diablo::DiabloPrinter::new("4045 Laser CP", paper)));
        }
        if s.eq_ignore_ascii_case("printer") || s.to_ascii_lowercase().starts_with("printer:") {
            let paper = s.split_once(':').and_then(|(_, p)| crate::print::Paper::by_name(p)).unwrap_or(crate::print::Paper::LETTER);
            return Ok(Link::Printer(crate::print::text::TextPrinter::new("Serial printer", paper)));
        }
        let (kind, rest) = s.split_once(':').unwrap();
        match kind {
            "listen" => {
                let l = TcpListener::bind(("127.0.0.1", rest.parse::<u16>().unwrap())).map_err(|e| format!("rs232 {s}: {e}"))?;
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                Ok(Link::Listen { listener: l, client: None })
            }
            "connect" => Ok(Link::Connect { addr: rest.to_string(), stream: None, retry_at: Instant::now() }),
            _ => {
                let f = std::fs::OpenOptions::new().create(true).append(true).open(rest).map_err(|e| format!("rs232 {s}: {e}"))?;
                Ok(Link::File(f))
            }
        }
    }

    /// The pipe of a console link.
    pub fn console(&self) -> Option<Arc<ConsolePipe>> {
        match self {
            Link::Console(p) => Some(p.clone()),
            _ => None,
        }
    }

    fn stream(&mut self) -> Option<&mut TcpStream> {
        match self {
            Link::Listen { listener, client } => {
                if client.is_none() {
                    if let Ok((c, _)) = listener.accept() {
                        let _ = c.set_nonblocking(true);
                        let _ = c.set_nodelay(true);
                        *client = Some(c);
                    }
                }
                client.as_mut()
            }
            Link::Connect { addr, stream, retry_at } => {
                if stream.is_none() && Instant::now() >= *retry_at {
                    *retry_at = Instant::now() + Duration::from_secs(2);
                    if let Ok(c) = TcpStream::connect(addr.as_str()) {
                        let _ = c.set_nonblocking(true);
                        let _ = c.set_nodelay(true);
                        *stream = Some(c);
                    }
                }
                stream.as_mut()
            }
            _ => None,
        }
    }

    fn drop_stream(&mut self) {
        match self {
            Link::Listen { client, .. } => *client = None,
            Link::Connect { stream, .. } => *stream = None,
            _ => {}
        }
    }

    /// Send bytes the guest transmitted.
    pub fn send(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if let Link::File(f) = self {
            let _ = f.write_all(data);
            return;
        }
        if let Link::Printer(p) = self {
            p.write(data);
            return;
        }
        if let Link::Laser(p) = self {
            p.write(data);
            return;
        }
        if let Link::Console(p) = self {
            let mut out = p.to_host.lock().unwrap();
            if out.len() < 1 << 20 {
                out.extend_from_slice(data);
            }
            return;
        }
        let failed = match self.stream() {
            Some(s) => s.write_all(data).is_err(),
            None => false,
        };
        if failed {
            self.drop_stream();
        }
    }

    /// Whether a peer is attached (a TCP client connected; files and
    /// printers always are): the modem inputs a serial port would see.
    pub fn connected(&mut self) -> bool {
        match self {
            Link::None => false,
            Link::Listen { .. } | Link::Connect { .. } => self.stream().is_some(),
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
        if let Link::Printer(p) = self {
            p.poll();
            return Vec::new();
        }
        if let Link::Laser(p) = self {
            p.poll();
            return p.take_replies(max.max(1));
        }
        if let Link::Console(p) = self {
            let mut q = p.to_guest.lock().unwrap();
            let n = q.len().min(max.max(1));
            return q.drain(..n).collect();
        }
        let mut buf = vec![0u8; max.max(1)];
        let r = match self.stream() {
            Some(s) => s.read(&mut buf),
            None => return Vec::new(),
        };
        match r {
            Ok(0) => {
                self.drop_stream();
                Vec::new()
            }
            Ok(n) => {
                buf.truncate(n);
                buf
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => Vec::new(),
            Err(_) => {
                self.drop_stream();
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs() {
        assert!(Link::check("none").is_ok());
        assert!(Link::check("listen:2323").is_ok());
        assert!(Link::check("connect:localhost:23").is_ok());
        assert!(Link::check("file:/tmp/x").is_ok());
        assert!(Link::check("listen:x").is_err());
        assert!(Link::check("serial").is_err());
        assert!(Link::check("console").is_ok());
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

    #[test]
    fn listen_round_trip() {
        let mut l = Link::open("listen:0").unwrap();
        let port = match &l {
            Link::Listen { listener, .. } => listener.local_addr().unwrap().port(),
            _ => unreachable!(),
        };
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
