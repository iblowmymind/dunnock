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

/// A link specification, parsed but not opened.
enum Spec<'a> {
    None,
    Console,
    Listen(u16),
    Connect(&'a str),
    File(&'a str),
    Printer(crate::print::Paper),
    Laser(crate::print::Paper),
}

impl Spec<'_> {
    fn parse(spec: &str) -> Result<Spec<'_>, String> {
        let s = spec.trim();
        let (kind, rest) = s.split_once(':').unwrap_or((s, ""));
        let paper = || match rest {
            "" => Ok(crate::print::Paper::LETTER),
            name => crate::print::Paper::by_name(name).ok_or_else(|| format!("unknown paper size in '{s}'")),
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
            Spec::Laser(paper) => Link::Laser(crate::print::diablo::DiabloPrinter::new("4045 Laser CP", paper)),
            Spec::Printer(paper) => Link::Printer(crate::print::text::TextPrinter::new("Serial printer", paper)),
            Spec::Listen(port) => {
                let listener = TcpListener::bind(("127.0.0.1", port)).map_err(failed)?;
                listener.set_nonblocking(true).map_err(failed)?;
                Link::Listen { listener, client: None }
            }
            Spec::Connect(addr) => Link::Connect { addr: addr.to_string(), stream: None, retry_at: Instant::now() },
            Spec::File(path) => Link::File(std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(failed)?),
        })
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
        match self {
            Link::None => {}
            Link::File(f) => drop(f.write_all(data)),
            Link::Printer(p) => p.write(data),
            Link::Laser(p) => p.write(data),
            Link::Console(p) => {
                let mut out = p.to_host.lock().unwrap();
                if out.len() < 1 << 20 {
                    out.extend_from_slice(data);
                }
            }
            Link::Listen { .. } | Link::Connect { .. } => {
                if self.stream().is_some_and(|s| s.write_all(data).is_err()) {
                    self.drop_stream();
                }
            }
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
            Link::Console(p) => {
                let mut q = p.to_guest.lock().unwrap();
                let n = q.len().min(max);
                q.drain(..n).collect()
            }
            Link::Listen { .. } | Link::Connect { .. } => {
                let mut buf = vec![0u8; max];
                match self.stream().map(|s| s.read(&mut buf)) {
                    Some(Ok(n)) if n > 0 => buf.truncate(n),
                    Some(Err(e)) if e.kind() == ErrorKind::WouldBlock => buf.clear(),
                    // The peer hung up, or the connection failed.
                    Some(_) => {
                        self.drop_stream();
                        buf.clear();
                    }
                    None => buf.clear(),
                }
                buf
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
