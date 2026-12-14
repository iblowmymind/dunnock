//! A Pup FTP file server serving a host directory, on the emulated host that
//! also answers boot requests.  Lisp.run retrieves sysouts with it
//! (`Lisp {HOST}<dir>LISP.SYSOUT`), as 1100s did from IFS servers, since an
//! AltoD0 partition cannot hold both a sysout and the virtual memory file.
//!
//! Built from the protocol descriptions in the PARC archive: the File
//! Transfer Protocol memo (<Pup>FTPSpec), Rendezvous/Termination and Byte
//! Stream Protocol as implemented by the Alto Pup package (PupRTP.decl,
//! PupRTPOpenClose.bcpl, PupBSP.decl, PupBSPProt.bcpl) and the Alto FTP
//! package (FtpProt.decl, FtpUserProt*.bcpl, FtpServProt*.bcpl):
//!
//! - RTP: a user sends an RFC (type 10b) to the server's rendezvous socket
//!   (FTP: 3) with the connection ID in the Pup ID and its connection port
//!   (net/host byte pair, 32-bit socket) as contents.  The server answers
//!   from the rendezvous socket with an RFC carrying the same ID and the
//!   port of a fresh connection socket.  End (12b) is answered by EndReply
//!   (13b); Abort (11b) drops the connection.
//! - BSP: the byte stream starts at the connection ID in both directions.
//!   Data (20b) and AData (21b) Pups carry bytes, with the Pup ID the
//!   stream position of the first byte; Mark (23b) and AMark (26b) carry a
//!   single mark byte that takes one position.  An A-type Pup asks for an
//!   Ack (22b): Pup ID the first position not yet received, contents bytes
//!   per Pup, Pups allocated and bytes allocated beyond that position.
//!   Interrupt (24b) is answered by InterruptReply (25b) with the same ID.
//! - FTP: commands are a mark byte (with a subcode byte for Yes, No and
//!   Version) followed by data up to the next mark: Version (10b),
//!   Retrieve (1), Store (2), New-Store (11b), Enumerate (12b),
//!   New-Enumerate (14b), Delete (16b), Yes (3), No (4), Here-Is-File (5),
//!   End-Of-Command (6), Comment (7), Here-Is-Property-List (13b).
//!   Property lists are `((Name value)...)` with ' quoting.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use crate::localnet::store::{self, FileStore, Request};

pub type Frame = Vec<u16>;

const PUP: u16 = 0o1000;
pub const FTP_SOCKET: u16 = 3;
const T_RFC: u16 = 0o10;
const T_ABORT: u16 = 0o11;
const T_END: u16 = 0o12;
const T_END_REPLY: u16 = 0o13;
const T_DATA: u16 = 0o20;
const T_ADATA: u16 = 0o21;
const T_ACK: u16 = 0o22;
const T_MARK: u16 = 0o23;
const T_INTERRUPT: u16 = 0o24;
const T_INTERRUPT_REPLY: u16 = 0o25;
const T_AMARK: u16 = 0o26;

const M_RETRIEVE: u8 = 1;
const M_STORE: u8 = 2;
const M_YES: u8 = 3;
const M_NO: u8 = 4;
const M_HERE_IS_FILE: u8 = 5;
const M_EOC: u8 = 6;
const M_COMMENT: u8 = 7;
const M_VERSION: u8 = 0o10;
const M_NEW_STORE: u8 = 0o11;
const M_ENUMERATE: u8 = 0o12;
const M_HERE_IS_PLIST: u8 = 0o13;
const M_NEW_ENUMERATE: u8 = 0o14;
const M_DELETE: u8 = 0o16;
const FTP_VERSION: u8 = 1;

/// Bytes of data in a full Pup.
const MAX_PUP_DATA: usize = 532;
/// Pups and bytes this server lets a user have outstanding.
const OUR_PUP_ALLOC: u16 = 8;
/// Time between the frames of a burst beyond their wire time, and the
/// server's turnaround before answering.
const GAP_NS: u64 = 300_000;
const TURNAROUND_NS: u64 = 1_000_000;
/// Retransmission interval for unacknowledged data.
const RETRY_NS: u64 = 400_000_000;
const WORD_NS: u64 = 5_440;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Byte(u8),
    Mark(u8),
}

/// A complete FTP command: its mark, the subcode for marks that have one,
/// and the bytes up to the next mark.
struct Command {
    mark: u8,
    sub: u8,
    data: Vec<u8>,
}

#[derive(PartialEq)]
enum Phase {
    /// Waiting for the next top-level command.
    Idle,
    /// Retrieve: the property list of `file` has been offered; waiting for
    /// Yes, No or End-Of-Command.
    RetrieveOffered(PathBuf),
    /// Delete: likewise.
    DeleteOffered(PathBuf),
    /// Store or New-Store accepted: waiting for Here-Is-File.
    StoreReady(PathBuf),
    /// Receiving file data, ended by Yes or No.
    StoreData(PathBuf),
}

struct Conn {
    peer_host: u8,
    peer_socket: [u16; 2],
    local_socket: u16,
    conn_id: u32,
    /// Next stream position expected from the user.
    rcv: u32,
    rx: Vec<Item>,
    /// Stream position of the first item in `tx` (the oldest unacknowledged).
    tx_base: u32,
    tx: VecDeque<Item>,
    /// Items of `tx` already transmitted at least once since the last
    /// acknowledgement or retransmission.
    sent: usize,
    /// The user's last allocation: bytes per Pup, Pups and bytes beyond the
    /// acknowledged position.
    bytes_per_pup: usize,
    pup_alloc: usize,
    byte_alloc: usize,
    retry_at: u64,
    phase: Phase,
    store: Vec<u8>,
    closed: bool,
}

/// A host folder the server publishes as one of its directories: `<name>`
/// on the server is the folder itself, and `<name>sub>file` is the file
/// `sub/file` in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub name: String,
    pub dir: PathBuf,
}

impl Share {
    /// `NAME=folder`, or a bare folder published under its own name.
    pub fn parse(spec: &str) -> Option<Share> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        match spec.split_once('=') {
            Some((n, d)) if !n.contains(['/', '\\']) && !d.trim().is_empty() => Some(Share::new(n.trim(), PathBuf::from(d.trim()))),
            _ => Some(Share::new("", PathBuf::from(spec))),
        }
    }

    /// A share of `dir` named `name`, or after the folder when `name` is
    /// empty.
    pub fn new(name: &str, dir: PathBuf) -> Share {
        let name = if name.trim().is_empty() { Share::default_name(&dir) } else { name.trim().to_string() };
        Share { name, dir }
    }

    /// The name a folder is published under when none is given: its own.
    pub fn default_name(dir: &Path) -> String {
        dir.file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty()).unwrap_or("Files").to_string()
    }
}

pub struct FtpServer {
    host: u8,
    shares: Vec<Share>,
    archives: Vec<Option<FileStore>>,
    conn: Option<Conn>,
    next_socket: u16,
    out: VecDeque<(u64, Frame)>,
    /// The time the last queued frame finishes on the wire.
    wire_free: u64,
    pub log: Vec<String>,
}

/// The Pup software checksum of the words from the length word through the
/// last data word: a ones-complement add-and-left-cycle, with 177777 (no
/// checksum) turned into 0.
pub fn pup_checksum(words: &[u16]) -> u16 {
    let mut sum: u16 = 0;
    for &w in words {
        let (t, c) = sum.overflowing_add(w);
        sum = t.wrapping_add(c as u16);
        sum = sum.rotate_left(1);
    }
    if sum == 0xffff {
        0
    } else {
        sum
    }
}

fn plist(props: &[(&str, String)]) -> Vec<u8> {
    let mut s = String::from("(");
    for (k, v) in props {
        s.push('(');
        s.push_str(k);
        s.push(' ');
        for c in v.chars() {
            if matches!(c, '(' | ')' | '\'') {
                s.push('\'');
            }
            s.push(c);
        }
        s.push(')');
    }
    s.push(')');
    s.into_bytes()
}

/// Parse a property list into (lower-case name, value) pairs.
fn parse_plist(b: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    // Skip to the outer '('.
    while i < b.len() && b[i] != b'(' {
        i += 1;
    }
    i += 1;
    while i < b.len() {
        if b[i] != b'(' {
            i += 1;
            continue;
        }
        i += 1;
        let mut name = String::new();
        while i < b.len() && b[i] != b' ' && b[i] != b')' {
            name.push(b[i] as char);
            i += 1;
        }
        if i < b.len() && b[i] == b' ' {
            i += 1;
        }
        let mut val = String::new();
        while i < b.len() && b[i] != b')' {
            if b[i] == b'\'' && i + 1 < b.len() {
                i += 1;
            }
            val.push(b[i] as char);
            i += 1;
        }
        i += 1;
        out.push((name.to_ascii_lowercase(), val));
    }
    out
}

fn prop<'a>(pl: &'a [(String, String)], name: &str) -> Option<&'a str> {
    pl.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// Day-month-year time in the form FTP property lists use.
fn ftp_date(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{}-{}-{:02} {:02}:{:02}:{:02} GMT", d, MON[(m - 1) as usize], y % 100, rem / 3600, rem / 60 % 60, rem % 60)
}

/// Does `name` match the pattern `pat` (case-insensitive, `*` any run)?
fn glob(pat: &str, name: &str) -> bool {
    fn go(p: &[u8], n: &[u8]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some(b'*') => (0..=n.len()).any(|k| go(&p[1..], &n[k..])),
            Some(&c) => n.first().is_some_and(|&d| d.eq_ignore_ascii_case(&c)) && go(&p[1..], &n[1..]),
        }
    }
    go(pat.as_bytes(), name.as_bytes())
}

impl FtpServer {
    pub fn new(host: u8, shares: Vec<Share>) -> FtpServer {
        let archives = shares.iter().map(|share| {
            share.dir.join("MANIFEST.tsv").is_file().then(|| FileStore::new(vec![store::Share {
                server: String::new(), volume: share.name.clone(), dir: share.dir.clone(),
            }]))
        }).collect();
        FtpServer { host, shares, archives, conn: None, next_socket: 0o400, out: VecDeque::new(), wire_free: 0, log: Vec::new() }
    }

    fn frame(&self, dst: u8, dsock: [u16; 2], ssock: u16, ptype: u16, id: u32, data: &[u8]) -> Frame {
        let mut f = vec![(dst as u16) << 8 | self.host as u16, PUP];
        f.push((data.len() + 22) as u16);
        f.push(ptype);
        f.push((id >> 16) as u16);
        f.push(id as u16);
        f.push(dst as u16);
        f.extend_from_slice(&dsock);
        f.push(self.host as u16);
        f.push(0);
        f.push(ssock);
        for c in data.chunks(2) {
            f.push(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
        }
        f.push(pup_checksum(&f[2..]));
        f
    }

    fn send(&mut self, now: u64, f: Frame) {
        let t = self.wire_free.max(now + TURNAROUND_NS);
        self.wire_free = t + (f.len() as u64 + 4) * WORD_NS + GAP_NS;
        self.out.push_back((t, f));
    }

    pub fn poll(&mut self, now: u64) -> Option<Frame> {
        if !self.log.is_empty() && std::env::var_os("D0FTPLOG").is_some() {
            for l in self.log.drain(..) {
                eprintln!("{now}: {l}");
            }
        }
        self.retransmit(now);
        if self.out.front().is_some_and(|p| p.0 <= now) {
            self.out.pop_front().map(|p| p.1)
        } else {
            None
        }
    }

    pub fn next_event(&self) -> u64 {
        let r = self.conn.as_ref().filter(|c| !c.tx.is_empty()).map_or(u64::MAX, |c| c.retry_at);
        self.out.front().map_or(u64::MAX, |p| p.0).min(r)
    }

    /// A Pup for this host (frame words after the 3 Mb header: length, type,
    /// ID, destination port, source port, data).  Returns true if it was for
    /// the FTP server.
    pub fn receive(&mut self, frame: &[u16], now: u64) -> bool {
        if frame.len() < 13 || frame[1] != PUP {
            return false;
        }
        let len = frame[2] as usize;
        if len < 22 || frame.len() < 2 + len.div_ceil(2) {
            return false;
        }
        let ptype = frame[3] & 0xff;
        let id = (frame[4] as u32) << 16 | frame[5] as u32;
        let dsock = frame[7] as u32 * 65536 + frame[8] as u32;
        let from = frame[0] as u8;
        let ssock = [frame[10], frame[11]];
        let mut data = Vec::with_capacity(len - 22);
        for k in 0..len - 22 {
            let w = frame[12 + k / 2];
            data.push(if k % 2 == 0 { (w >> 8) as u8 } else { w as u8 });
        }
        if dsock == FTP_SOCKET as u32 {
            if ptype == T_RFC {
                self.rfc(from, ssock, id, &data, now);
            }
            return true;
        }
        let Some(c) = &self.conn else { return false };
        if dsock != c.local_socket as u32 || from != c.peer_host {
            return false;
        }
        match ptype {
            T_DATA | T_ADATA | T_MARK | T_AMARK => {
                let c = self.conn.as_mut().unwrap();
                if id == c.rcv {
                    if ptype == T_MARK || ptype == T_AMARK {
                        if let Some(&m) = data.first() {
                            c.rx.push(Item::Mark(m));
                            c.rcv = c.rcv.wrapping_add(1);
                        }
                    } else {
                        c.rx.extend(data.iter().map(|&b| Item::Byte(b)));
                        c.rcv = c.rcv.wrapping_add(data.len() as u32);
                    }
                }
                if ptype == T_ADATA || ptype == T_AMARK {
                    self.ack(now);
                }
                self.process(now);
            }
            T_ACK => {
                let c = self.conn.as_mut().unwrap();
                let acked = id.wrapping_sub(c.tx_base) as usize;
                if acked <= c.tx.len() {
                    c.tx.drain(..acked);
                    c.tx_base = id;
                    c.sent = c.sent.saturating_sub(acked);
                    if data.len() >= 6 {
                        c.bytes_per_pup = (u16::from_be_bytes([data[0], data[1]]) as usize).clamp(1, MAX_PUP_DATA);
                        c.pup_alloc = u16::from_be_bytes([data[2], data[3]]) as usize;
                        c.byte_alloc = u16::from_be_bytes([data[4], data[5]]) as usize;
                    }
                    c.retry_at = now + RETRY_NS;
                }
                self.transmit(now);
            }
            T_INTERRUPT => {
                let c = self.conn.as_ref().unwrap();
                let f = self.frame(c.peer_host, c.peer_socket, c.local_socket, T_INTERRUPT_REPLY, id, &[]);
                self.send(now, f);
            }
            T_END => {
                let c = self.conn.as_ref().unwrap();
                let f = self.frame(c.peer_host, c.peer_socket, c.local_socket, T_END_REPLY, c.conn_id, &[]);
                self.send(now, f);
                self.log.push("ftp: connection ended".into());
                self.conn = None;
            }
            T_ABORT => {
                self.log.push("ftp: connection aborted by user".into());
                self.conn = None;
            }
            _ => {}
        }
        true
    }

    fn rfc(&mut self, from: u8, rendezvous_reply: [u16; 2], id: u32, data: &[u8], now: u64) {
        if data.len() < 6 {
            return;
        }
        let peer_host = if data[1] == 0 { from } else { data[1] };
        let peer_socket = [u16::from_be_bytes([data[2], data[3]]), u16::from_be_bytes([data[4], data[5]])];
        let same = self.conn.as_ref().is_some_and(|c| c.conn_id == id && c.peer_host == peer_host && c.peer_socket == peer_socket);
        if !same {
            self.next_socket = if self.next_socket >= 0o7000 { 0o400 } else { self.next_socket + 1 };
            self.log.push(format!("ftp: connection from {peer_host:o}#{:o}#{:o}", peer_socket[0], peer_socket[1]));
            self.conn = Some(Conn {
                peer_host,
                peer_socket,
                local_socket: self.next_socket,
                conn_id: id,
                rcv: id,
                rx: Vec::new(),
                tx_base: id,
                tx: VecDeque::new(),
                sent: 0,
                bytes_per_pup: MAX_PUP_DATA,
                pup_alloc: 1,
                byte_alloc: MAX_PUP_DATA,
                retry_at: u64::MAX,
                phase: Phase::Idle,
                store: Vec::new(),
                closed: false,
            });
        }
        let c = self.conn.as_ref().unwrap();
        let port = [0, self.host, 0, 0, (c.local_socket >> 8) as u8, c.local_socket as u8];
        let f = self.frame(from, rendezvous_reply, FTP_SOCKET, T_RFC, id, &port);
        self.send(now, f);
    }

    fn ack(&mut self, now: u64) {
        let c = self.conn.as_ref().unwrap();
        let alloc = OUR_PUP_ALLOC;
        let mut d = Vec::new();
        d.extend_from_slice(&(MAX_PUP_DATA as u16).to_be_bytes());
        d.extend_from_slice(&alloc.to_be_bytes());
        d.extend_from_slice(&((MAX_PUP_DATA as u16) * alloc).to_be_bytes());
        let f = self.frame(c.peer_host, c.peer_socket, c.local_socket, T_ACK, c.rcv, &d);
        self.send(now, f);
    }

    /// Send what the user's allocation allows of the unsent stream; the
    /// last Pup of a burst asks for an acknowledgement.
    fn transmit(&mut self, now: u64) {
        let Some(c) = &self.conn else { return };
        let mut pups = Vec::new();
        let (mut sent, mut in_pups, mut in_bytes) = (0usize, 0usize, 0usize);
        // What is already in flight counts against the allocation.
        {
            let mut k = 0;
            while k < c.sent {
                let n = Self::pup_len(c, k);
                in_pups += 1;
                in_bytes += n;
                k += n;
            }
            sent += c.sent;
        }
        while sent < c.tx.len() && in_pups < c.pup_alloc.max(1) && in_bytes < c.byte_alloc.max(1) {
            let n = Self::pup_len(c, sent);
            let id = c.tx_base.wrapping_add(sent as u32);
            let (t, bytes) = match c.tx[sent] {
                Item::Mark(m) => (T_MARK, vec![m]),
                Item::Byte(_) => (T_DATA, c.tx.range(sent..sent + n).map(|i| if let Item::Byte(b) = i { *b } else { 0 }).collect()),
            };
            pups.push((t, id, bytes));
            sent += n;
            in_pups += 1;
            in_bytes += n;
        }
        if pups.is_empty() {
            return;
        }
        let last = pups.len() - 1;
        pups[last].0 = if pups[last].0 == T_MARK { T_AMARK } else { T_ADATA };
        let (host, sock, local) = (c.peer_host, c.peer_socket, c.local_socket);
        for (t, id, bytes) in pups {
            let f = self.frame(host, sock, local, t, id, &bytes);
            self.send(now, f);
        }
        let c = self.conn.as_mut().unwrap();
        c.sent = sent;
        c.retry_at = self.wire_free + RETRY_NS;
    }

    /// Items in the Pup that starts at `k` of the transmit queue: one mark,
    /// or a run of bytes up to the next mark or the Pup size.
    fn pup_len(c: &Conn, k: usize) -> usize {
        if let Item::Mark(_) = c.tx[k] {
            return 1;
        }
        let mut n = 0;
        while k + n < c.tx.len() && n < c.bytes_per_pup && matches!(c.tx[k + n], Item::Byte(_)) {
            n += 1;
        }
        n
    }

    fn retransmit(&mut self, now: u64) {
        let Some(c) = &mut self.conn else { return };
        if c.tx.is_empty() || now < c.retry_at {
            return;
        }
        // Go back to the oldest unacknowledged position.
        c.sent = 0;
        c.pup_alloc = c.pup_alloc.max(1);
        self.transmit(now);
        if let Some(c) = &mut self.conn {
            if c.sent == 0 {
                c.retry_at = now + RETRY_NS;
            }
        }
    }

    fn put_mark(&mut self, m: u8, sub: Option<u8>, text: &[u8]) {
        let c = self.conn.as_mut().unwrap();
        c.tx.push_back(Item::Mark(m));
        if let Some(s) = sub {
            c.tx.push_back(Item::Byte(s));
        }
        c.tx.extend(text.iter().map(|&b| Item::Byte(b)));
    }

    /// Take the next complete command from the received stream.  A command
    /// is complete when the next mark has arrived, or at once for EOC.
    fn next_command(&mut self) -> Option<Command> {
        let c = self.conn.as_mut()?;
        // Bytes before the first mark are not part of any command.
        let start = c.rx.iter().position(|i| matches!(i, Item::Mark(_)))?;
        c.rx.drain(..start);
        let Item::Mark(mark) = c.rx[0] else { unreachable!() };
        let end = if mark == M_EOC { 1 } else { 1 + c.rx[1..].iter().position(|i| matches!(i, Item::Mark(_)))? };
        let items: Vec<Item> = c.rx.drain(..end).collect();
        let mut bytes: Vec<u8> = items[1..].iter().map(|i| if let Item::Byte(b) = i { *b } else { 0 }).collect();
        let sub = if matches!(mark, M_YES | M_NO | M_VERSION) && !bytes.is_empty() { bytes.remove(0) } else { 0 };
        Some(Command { mark, sub, data: bytes })
    }

    fn process(&mut self, now: u64) {
        while let Some(cmd) = self.next_command() {
            self.command(cmd);
        }
        self.transmit(now);
    }

    fn command(&mut self, cmd: Command) {
        if cmd.mark == M_COMMENT {
            return;
        }
        let phase = std::mem::replace(&mut self.conn.as_mut().unwrap().phase, Phase::Idle);
        match phase {
            Phase::Idle => self.top_command(cmd),
            Phase::RetrieveOffered(path) => match cmd.mark {
                M_YES => match std::fs::read(&path) {
                    Ok(bytes) => {
                        self.log.push(format!("ftp: sending {} ({} bytes)", path.display(), bytes.len()));
                        self.put_mark(M_HERE_IS_FILE, None, &bytes);
                        self.put_mark(M_YES, Some(0), b"Transfer complete");
                        self.put_mark(M_EOC, None, &[]);
                    }
                    Err(e) => {
                        self.put_mark(M_NO, Some(0o106), format!("{e}").as_bytes());
                        self.put_mark(M_EOC, None, &[]);
                    }
                },
                M_NO => self.put_mark(M_EOC, None, &[]),
                // The EOC ending the user's Retrieve command: the offer
                // (Here-Is-Property-List, EOC) stands.
                _ => self.conn.as_mut().unwrap().phase = Phase::RetrieveOffered(path),
            },
            Phase::DeleteOffered(path) => match cmd.mark {
                M_YES => {
                    match std::fs::remove_file(&path) {
                        Ok(()) => self.put_mark(M_YES, Some(0), b"Deleted"),
                        Err(e) => self.put_mark(M_NO, Some(0o106), format!("{e}").as_bytes()),
                    }
                    self.put_mark(M_EOC, None, &[]);
                }
                M_NO => self.put_mark(M_EOC, None, &[]),
                _ => self.conn.as_mut().unwrap().phase = Phase::DeleteOffered(path),
            },
            Phase::StoreReady(path) => match cmd.mark {
                M_HERE_IS_FILE => {
                    let c = self.conn.as_mut().unwrap();
                    c.store = cmd.data;
                    c.phase = Phase::StoreData(path);
                }
                M_EOC => self.conn.as_mut().unwrap().phase = Phase::StoreReady(path),
                _ => {}
            },
            Phase::StoreData(path) => match cmd.mark {
                M_YES => {
                    let data = std::mem::take(&mut self.conn.as_mut().unwrap().store);
                    let made = path.parent().map_or(Ok(()), std::fs::create_dir_all);
                    match made.and_then(|()| std::fs::write(&path, &data)) {
                        Ok(()) => {
                            self.log.push(format!("ftp: stored {} ({} bytes)", path.display(), data.len()));
                            self.put_mark(M_YES, Some(0), b"Transfer complete");
                        }
                        Err(e) => self.put_mark(M_NO, Some(0o106), format!("{e}").as_bytes()),
                    }
                    self.put_mark(M_EOC, None, &[]);
                    // The user's EOC after its Yes needs no answer.
                }
                M_NO => {
                    self.conn.as_mut().unwrap().store.clear();
                    self.put_mark(M_NO, Some(0), b"Transfer abandoned");
                    self.put_mark(M_EOC, None, &[]);
                }
                _ => self.conn.as_mut().unwrap().phase = Phase::StoreData(path),
            },
        }
    }

    fn top_command(&mut self, cmd: Command) {
        match cmd.mark {
            M_VERSION => {
                self.log.push(format!("ftp: version {} {}", cmd.sub, String::from_utf8_lossy(&cmd.data)));
                self.put_mark(M_VERSION, Some(FTP_VERSION), b"Dunnock Pup FTP server");
                self.put_mark(M_EOC, None, &[]);
            }
            M_RETRIEVE | M_DELETE => {
                let pl = parse_plist(&cmd.data);
                let operation = if cmd.mark == M_RETRIEVE { "retrieve" } else { "delete" };
                self.log.push(format!("ftp: {operation} {}", prop(&pl, "name-body").unwrap_or_default()));
                let found = self.lookup(&pl).into_iter().next();
                match found {
                    Some((k, _, _)) if cmd.mark == M_DELETE && self.archives[k].is_some() => {
                        self.put_mark(M_NO, Some(0o101), b"Read-only archive");
                        self.put_mark(M_EOC, None, &[]);
                    }
                    Some((_, p, props)) => {
                        self.put_mark(M_HERE_IS_PLIST, None, &props);
                        self.put_mark(M_EOC, None, &[]);
                        self.conn.as_mut().unwrap().phase =
                            if cmd.mark == M_RETRIEVE { Phase::RetrieveOffered(p) } else { Phase::DeleteOffered(p) };
                    }
                    None => {
                        self.put_mark(M_NO, Some(0o103), b"File not found");
                        self.put_mark(M_EOC, None, &[]);
                    }
                }
            }
            M_ENUMERATE | M_NEW_ENUMERATE => {
                let pl = parse_plist(&cmd.data);
                let files = self.lookup(&pl);
                if files.is_empty() {
                    self.put_mark(M_NO, Some(0o103), b"File not found");
                } else if cmd.mark == M_NEW_ENUMERATE {
                    self.put_mark(M_HERE_IS_PLIST, None, &[]);
                    for (_, _, props) in files {
                        self.conn.as_mut().unwrap().tx.extend(props.iter().map(|&b| Item::Byte(b)));
                    }
                } else {
                    for (_, _, props) in files {
                        self.put_mark(M_HERE_IS_PLIST, None, &props);
                    }
                }
                self.put_mark(M_EOC, None, &[]);
            }
            M_STORE | M_NEW_STORE => {
                let pl = parse_plist(&cmd.data);
                self.log.push(format!("ftp: store {}", prop(&pl, "name-body").unwrap_or_default()));
                match self.store_path(&pl) {
                    Some((k, p)) => {
                        if cmd.mark == M_NEW_STORE {
                            let mut props = self.name_props(k, &p);
                            props.push(("Type", prop(&pl, "type").unwrap_or("Binary").to_string()));
                            let pl = plist(&props);
                            self.put_mark(M_HERE_IS_PLIST, None, &pl);
                        } else {
                            self.put_mark(M_YES, Some(0), b"Ready");
                        }
                        self.put_mark(M_EOC, None, &[]);
                        self.conn.as_mut().unwrap().phase = Phase::StoreReady(p);
                    }
                    None => {
                        self.put_mark(M_NO, Some(0o101), b"Illegal file name");
                        self.put_mark(M_EOC, None, &[]);
                    }
                }
            }
            M_EOC | M_YES | M_NO => {}
            _ => {
                self.put_mark(M_NO, Some(1), b"Command not implemented");
                self.put_mark(M_EOC, None, &[]);
            }
        }
    }

    fn requested_name(pl: &[(String, String)]) -> Option<Request> {
        let default = prop(pl, "connect-name").or_else(|| prop(pl, "user-name"));
        let version = prop(pl, "version");
        let body = prop(pl, "name-body").or_else(|| prop(pl, "server-filename"))?;
        Request::parse(prop(pl, "directory"), body, version, default)
    }

    /// The share named `name` (names are compared without regard to case,
    /// as IFS names are).
    fn share(&self, name: &str) -> Option<usize> {
        self.shares.iter().position(|s| s.name.eq_ignore_ascii_case(name))
    }

    fn find_entry(dir: &Path, name: &str, want_dir: bool) -> Option<PathBuf> {
        let exact = dir.join(name);
        if exact.is_dir() == want_dir && exact.exists() {
            return Some(exact);
        }
        std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.is_dir() == want_dir && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
    }

    /// Every file under `dir`, with its name relative to it (`sub>file`).
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            let rel = if prefix.is_empty() { name } else { format!("{prefix}>{name}") };
            match e.file_type() {
                Ok(t) if t.is_dir() => Self::walk(&e.path(), &rel, out),
                Ok(_) if e.path().is_file() => out.push((rel, e.path())),
                _ => {}
            }
        }
    }

    fn lookup_in_share(&self, k: usize, request: &Request) -> Vec<(usize, PathBuf, Vec<u8>)> {
        if let Some(archive) = &self.archives[k] {
            return archive.lookup(None, request).into_iter().map(|entry| {
                let props = crate::localnet::ftp::plist_for(&entry, &[]);
                (k, entry.path, props)
            }).collect();
        }
        let plain = |path: PathBuf| {
            let props = self.file_plist(k, &path);
            (k, path, props)
        };
        let rest = &request.comps[1..];
        if rest.iter().any(|c| c.contains('*')) {
            let pat = rest.join(">");
            let mut all = Vec::new();
            Self::walk(&self.shares[k].dir, "", &mut all);
            return all.into_iter().filter(|(rel, _)| glob(&pat, rel)).map(|(_, p)| plain(p)).collect();
        }
        let mut p = self.shares[k].dir.clone();
        for d in &rest[..rest.len() - 1] {
            match Self::find_entry(&p, d, true) {
                Some(q) => p = q,
                None => return Vec::new(),
            }
        }
        Self::find_entry(&p, &rest[rest.len() - 1], false).map(|p| vec![plain(p)]).unwrap_or_default()
    }

    /// The files a request names, with the share each is in.  A name with
    /// `*` matches every file in the share whose path under it fits, `*`
    /// spanning `>` as on an IFS; any other name is exactly one path.
    fn lookup(&self, pl: &[(String, String)]) -> Vec<(usize, PathBuf, Vec<u8>)> {
        let Some(request) = Self::requested_name(pl) else { return Vec::new() };
        // One archive can publish several IFS volumes via dircase.tsv, and
        // several shares (such as eris/Lisp and phylum/LISP) may share a
        // volume name. Check explicitly configured shares first.
        let volume = &request.comps[0];
        let mut out = Vec::new();
        for (k, share) in self.shares.iter().enumerate() {
            if share.name.eq_ignore_ascii_case(volume) {
                out.extend(self.lookup_in_share(k, &request));
            }
        }
        if !out.is_empty() {
            return out;
        }
        for (k, archive) in self.archives.iter().enumerate() {
            if !self.shares[k].name.eq_ignore_ascii_case(volume)
                && archive.as_ref().is_some_and(|a| a.volume_exists(None, volume))
            {
                out.extend(self.lookup_in_share(k, &request));
            }
        }
        out
    }

    /// Where a stored file goes: the path named, under its share, through
    /// subdirectories that exist (matched without regard to case) and then
    /// as given.  Missing subdirectories are made when the file is written.
    fn store_path(&self, pl: &[(String, String)]) -> Option<(usize, PathBuf)> {
        let comps = Self::requested_name(pl)?.comps;
        let k = self.share(&comps[0])?;
        if self.archives[k].is_some() {
            return None;
        }
        let rest = &comps[1..];
        if rest.iter().any(|c| c.contains('*')) {
            return None;
        }
        let mut p = self.shares[k].dir.clone();
        let mut exists = true;
        for d in &rest[..rest.len() - 1] {
            p = match exists.then(|| Self::find_entry(&p, d, true)).flatten() {
                Some(q) => q,
                None => {
                    exists = false;
                    p.join(d)
                }
            };
        }
        let name = &rest[rest.len() - 1];
        let file = exists.then(|| Self::find_entry(&p, name, false)).flatten().unwrap_or_else(|| p.join(name));
        Some((k, file))
    }

    /// Server-Filename, Directory and Name-Body for the file `p` of share
    /// `k`: `<SHARE>sub>name!1`, `SHARE>sub` and `name`.
    fn name_props(&self, k: usize, p: &Path) -> Vec<(&'static str, String)> {
        let share = &self.shares[k];
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let mut dir = share.name.clone();
        if let Some(rel) = p.parent().and_then(|d| d.strip_prefix(&share.dir).ok()) {
            for c in rel.iter() {
                dir.push('>');
                dir.push_str(&c.to_string_lossy());
            }
        }
        vec![
            ("Server-Filename", format!("<{dir}>{name}!1")),
            ("Directory", dir),
            ("Name-Body", name),
            ("Version", "1".into()),
        ]
    }

    fn file_plist(&self, k: usize, p: &Path) -> Vec<u8> {
        let mut props = self.name_props(k, p);
        let md = std::fs::metadata(p).ok();
        let size = md.as_ref().map_or(0, |m| m.len());
        let text = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "cm" | "txt" | "mesa" | "bcpl" | "mc" | "bravo"));
        props.push(("Type", if text { "Text" } else { "Binary" }.into()));
        if !text {
            props.push(("Byte-Size", "8".into()));
        }
        props.push(("Size", size.to_string()));
        if let Some(t) = md.and_then(|m| m.modified().ok()) {
            props.push(("Creation-Date", ftp_date(t)));
        }
        plist(&props)
    }

    /// Whether a connection is open (for tests).
    pub fn connected(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| !c.closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A user Pup to the server.
    fn user(ptype: u16, id: u32, dsock: u16, ssock: u16, data: &[u8]) -> Frame {
        let mut f = vec![0o1 << 8 | 0o100, PUP, (data.len() + 22) as u16, ptype, (id >> 16) as u16, id as u16, 1, 0, dsock, 0o100, 0, ssock];
        for c in data.chunks(2) {
            f.push(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]));
        }
        f.push(0xffff);
        f
    }

    fn bytes_of(f: &Frame) -> Vec<u8> {
        let n = f[2] as usize - 22;
        (0..n).map(|k| if k % 2 == 0 { (f[12 + k / 2] >> 8) as u8 } else { f[12 + k / 2] as u8 }).collect()
    }

    fn drain(s: &mut FtpServer, now: &mut u64) -> Vec<Frame> {
        let mut v = Vec::new();
        for _ in 0..100000 {
            *now += 100_000;
            while let Some(f) = s.poll(*now) {
                v.push(f);
            }
            if s.out.is_empty() {
                break;
            }
        }
        v
    }

    #[test]
    fn retrieve_round_trip() {
        let dir = std::env::temp_dir().join(format!("dunnock-ftp-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Current")).unwrap();
        let content: Vec<u8> = (0..3000u32).map(|k| (k * 7) as u8).collect();
        std::fs::write(dir.join("Current").join("Lisp.sysout"), &content).unwrap();
        check_retrieve(&dir, &content);
        std::fs::rename(dir.join("Current/Lisp.sysout"), dir.join("Current/Lisp.sysout!3")).unwrap();
        std::fs::write(dir.join("MANIFEST.tsv"),
            "Current/Lisp.sysout!3\tBinary\t3000\t05-Jun-1986 22:03:18 PDT\tMurray.PA\t3000\tok\n").unwrap();
        check_retrieve(&dir, &content);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn check_retrieve(dir: &Path, content: &[u8]) {
        let mut s = FtpServer::new(1, vec![Share::new("LISP", dir.to_owned())]);
        let mut now = 0;
        let conn = 0o12345u32;
        let usock = 0o7777;
        assert!(s.receive(&user(T_RFC, conn, FTP_SOCKET, 0o500, &[0, 0o100, 0, 0, (usock >> 8) as u8, usock as u8]), now));
        let f = drain(&mut s, &mut now);
        assert_eq!(f[0][3], T_RFC);
        let sock = f[0][14];
        let mut pos = conn;
        let mut send = |s: &mut FtpServer, now: u64, items: &[Item]| {
            for (k, it) in items.iter().enumerate() {
                let last = k == items.len() - 1;
                let fr = match it {
                    Item::Mark(m) => user(if last { T_AMARK } else { T_MARK }, pos, sock, usock, &[*m]),
                    Item::Byte(b) => user(if last { T_ADATA } else { T_DATA }, pos, sock, usock, &[*b]),
                };
                pos += 1;
                s.receive(&fr, now);
            }
        };
        let mut cmd = vec![Item::Mark(M_VERSION), Item::Byte(1)];
        cmd.extend(b"Test".iter().map(|&b| Item::Byte(b)));
        cmd.push(Item::Mark(M_EOC));
        send(&mut s, now, &cmd);
        let mut rx: Vec<Item> = Vec::new();
        let collect = |s: &mut FtpServer, now: &mut u64, rx: &mut Vec<Item>, rpos: &mut u32| {
            for _ in 0..200 {
                let frames = drain(s, now);
                let mut any = false;
                for f in frames {
                    let t = f[3];
                    let id = (f[4] as u32) << 16 | f[5] as u32;
                    if matches!(t, T_DATA | T_ADATA | T_MARK | T_AMARK) {
                        any = true;
                        if id == *rpos {
                            let b = bytes_of(&f);
                            if t == T_MARK || t == T_AMARK {
                                rx.push(Item::Mark(b[0]));
                                *rpos += 1;
                            } else {
                                rx.extend(b.iter().map(|&x| Item::Byte(x)));
                                *rpos += b.len() as u32;
                            }
                        }
                        if t == T_ADATA || t == T_AMARK {
                            let mut d = vec![];
                            d.extend_from_slice(&532u16.to_be_bytes());
                            d.extend_from_slice(&3u16.to_be_bytes());
                            d.extend_from_slice(&1596u16.to_be_bytes());
                            s.receive(&user(T_ACK, *rpos, sock, usock, &d), *now);
                        }
                    }
                }
                if !any && s.out.is_empty() {
                    *now += RETRY_NS;
                    if s.conn.as_ref().unwrap().tx.is_empty() {
                        break;
                    }
                }
            }
        };
        let mut rpos = conn;
        collect(&mut s, &mut now, &mut rx, &mut rpos);
        assert_eq!(rx[0], Item::Mark(M_VERSION));
        assert_eq!(*rx.last().unwrap(), Item::Mark(M_EOC));
        rx.clear();
        let mut cmd = vec![Item::Mark(M_RETRIEVE)];
        cmd.extend(b"((Server-Filename <Lisp>Current>LISP.SYSOUT))".iter().map(|&b| Item::Byte(b)));
        cmd.push(Item::Mark(M_EOC));
        send(&mut s, now, &cmd);
        collect(&mut s, &mut now, &mut rx, &mut rpos);
        assert_eq!(rx[0], Item::Mark(M_HERE_IS_PLIST));
        let text: String = rx.iter().filter_map(|i| if let Item::Byte(b) = i { Some(*b as char) } else { None }).collect();
        assert!(text.contains("(Size 3000)"), "{text}");
        rx.clear();
        let mut cmd = vec![Item::Mark(M_YES), Item::Byte(0)];
        cmd.extend(b"ok".iter().map(|&b| Item::Byte(b)));
        cmd.push(Item::Mark(M_EOC));
        send(&mut s, now, &cmd);
        collect(&mut s, &mut now, &mut rx, &mut rpos);
        assert_eq!(rx[0], Item::Mark(M_HERE_IS_FILE));
        let got: Vec<u8> = rx[1..1 + content.len()].iter().map(|i| if let Item::Byte(b) = i { *b } else { panic!() }).collect();
        assert_eq!(got, content);
        assert_eq!(rx[1 + content.len()], Item::Mark(M_YES));
        assert_eq!(*rx.last().unwrap(), Item::Mark(M_EOC));
        if dir.join("MANIFEST.tsv").is_file() {
            assert!(text.contains("(Version 3)"));
            for mark in [M_DELETE, M_STORE, M_NEW_STORE] {
                rx.clear();
                let mut cmd = vec![Item::Mark(mark)];
                cmd.extend(b"((Server-Filename <LISP>Current>Lisp.sysout!3))".iter().copied().map(Item::Byte));
                cmd.push(Item::Mark(M_EOC));
                send(&mut s, now, &cmd);
                collect(&mut s, &mut now, &mut rx, &mut rpos);
                assert_eq!(rx[0], Item::Mark(M_NO));
            }
        }
    }

    #[test]
    fn shares_are_directories_and_paths_are_literal() {
        let base = std::env::temp_dir().join(format!("dunnock-ftp-shares-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("b")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("b").join("c.txt"), b"x").unwrap();
        std::fs::write(a.join("top.txt"), b"y").unwrap();
        std::fs::write(b.join("top.txt"), b"z").unwrap();
        let s = FtpServer::new(1, vec![Share::new("TEST1", a.clone()), Share::new("TEST2", b.clone())]);
        let find = |plist: &str| s.lookup(&parse_plist(plist.as_bytes())).into_iter().map(|(k, p, _)| (s.shares[k].name.clone(), p)).collect::<Vec<_>>();
        let t1 = |p: PathBuf| vec![("TEST1".to_string(), p)];
        assert_eq!(find("((Server-Filename <TEST1>b>c.txt!1))"), t1(a.join("b").join("c.txt")));
        assert_eq!(find("((Server-Filename <test1>B>C.TXT))"), t1(a.join("b").join("c.txt")));
        assert_eq!(find("((Directory TEST1>b)(Name-Body c.txt))"), t1(a.join("b").join("c.txt")));
        assert_eq!(find("((Directory TEST1)(Server-Filename top.txt))"), t1(a.join("top.txt")));
        assert_eq!(find("((Directory TEST1>b)(Server-Filename c.txt))"), t1(a.join("b").join("c.txt")));
        assert_eq!(find("((Name-Body <TEST1>b>c.txt))"), t1(a.join("b").join("c.txt")));
        assert!(find("((Name-Body c.txt))").is_empty());
        assert_eq!(find("((Server-Filename <TEST2>top.txt))"), vec![("TEST2".to_string(), b.join("top.txt"))]);
        // No guessing: the share's own folder name, a missing level or a
        // missing directory find nothing.
        assert!(find("((Server-Filename <TEST1>a>b>c.txt))").is_empty());
        assert!(find("((Server-Filename <TEST1>c.txt))").is_empty());
        assert!(find("((Server-Filename <b>c.txt))").is_empty());
        assert!(find("((Server-Filename top.txt))").is_empty());
        assert!(find("((Server-Filename <TEST1>..>b>top.txt))").is_empty());
        // A name without a directory is in the connected (or login) one.
        assert_eq!(find("((Connect-Name TEST1)(Server-Filename top.txt))"), t1(a.join("top.txt")));
        assert_eq!(find("((User-Name TEST2)(Server-Filename top.txt))"), vec![("TEST2".to_string(), b.join("top.txt"))]);
        // * spans subdirectories, as on an IFS.
        assert_eq!(find("((Server-Filename <TEST1>*))").len(), 2);
        assert_eq!(find("((Server-Filename <TEST1>b>*))"), t1(a.join("b").join("c.txt")));
        // Names given back keep the share and the path.
        let props = s.name_props(0, &a.join("b").join("c.txt"));
        assert_eq!(props[0], ("Server-Filename", "<TEST1>b>c.txt!1".to_string()));
        assert_eq!(props[1], ("Directory", "TEST1>b".to_string()));
        // A store into a new subdirectory goes where it says.
        let (k, p) = s.store_path(&parse_plist(b"((Server-Filename <TEST2>new>sub>f.txt))")).unwrap();
        assert_eq!((k, p), (1, b.join("new").join("sub").join("f.txt")));
        assert!(s.store_path(&parse_plist(b"((Server-Filename <NOPE>f.txt))")).is_none());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn archive_ftp_uses_ifs_versions_and_metadata() {
        let dir = std::env::temp_dir().join(format!("dunnock-ftp-archive-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Top")).unwrap();
        let manifest = [2, 11].map(|n| {
            format!("Top/Test.pb!{n}\tBinary\t12\t05-Jun-1986 22:03:18 PDT\tMurray.PA\t12\tok\n")
        }).concat();
        std::fs::write(dir.join("MANIFEST.tsv"), manifest).unwrap();
        let server = FtpServer::new(1, vec![Share::new("Cedar6.1", dir.clone())]);
        let request = parse_plist(b"((Server-Filename <cedar6.1>top>Test.pb))");
        let (_, path, props) = server.lookup(&request).pop().unwrap();
        assert_eq!(path, dir.join("Top/Test.pb!11"));
        let props = parse_plist(&props);
        assert_eq!(prop(&props, "version"), Some("11"));
        assert_eq!(prop(&props, "author"), Some("Murray.PA"));
        assert!(server.store_path(&request).is_none());
        let old = parse_plist(b"((Server-Filename <Cedar6.1>Top>Test.pb!2))");
        assert_eq!(server.lookup(&old)[0].1, dir.join("Top/Test.pb!2"));
        let all = parse_plist(b"((Server-Filename <Cedar6.1>*!*))");
        assert_eq!(server.lookup(&all).len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn archive_ftp_resolves_secondary_volumes_from_the_directory_table() {
        let dir = std::env::temp_dir().join(format!("dunnock-ftp-fonts-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Fonts/TiogaFonts")).unwrap();
        std::fs::write(dir.join("dircase.tsv"),
            "\t[Cyan]<CedarFonts>\nFonts/TiogaFonts\t[Cyan]<Fonts>TiogaFonts>\n").unwrap();
        let file = "Fonts/TiogaFonts/Tioga10I.ks!3";
        std::fs::write(dir.join(file), b"data").unwrap();
        std::fs::write(dir.join("MANIFEST.tsv"),
            format!("{file}\tBinary\t4\t25-May-85 09:01:34 PDT\tUNKNOWN\t4\tok\n")).unwrap();
        let server = FtpServer::new(1, vec![Share::new("CedarFonts", dir.clone())]);
        let request = parse_plist(b"((Server-Filename <Fonts>TiogaFonts>Tioga10I.ks!3))");
        let (_, path, props) = server.lookup(&request).pop().unwrap();
        assert_eq!(path, dir.join(file));
        assert_eq!(prop(&parse_plist(&props), "creation-date"), Some("25-May-85 09:01:34 PDT"));
        assert!(server.store_path(&request).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn share_specs() {
        assert_eq!(Share::parse("TEST1=/tmp/a"), Some(Share { name: "TEST1".into(), dir: "/tmp/a".into() }));
        assert_eq!(Share::parse("/tmp/stuff"), Some(Share { name: "stuff".into(), dir: "/tmp/stuff".into() }));
        assert_eq!(Share::parse(" "), None);
    }

    #[test]
    fn plist_parsing_and_dates() {
        let pl = parse_plist(b"((Server-Filename <LISP>CURRENT>LISP.SYSOUT!3)(Don't 'x)(Type Binary))");
        assert_eq!(prop(&pl, "server-filename"), Some("<LISP>CURRENT>LISP.SYSOUT!3"));
        assert_eq!(prop(&pl, "type"), Some("Binary"));
        let comps = FtpServer::requested_name(&pl).unwrap().comps;
        assert_eq!(comps, vec!["LISP", "CURRENT", "LISP.SYSOUT"]);
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        assert_eq!(ftp_date(t), "9-Sep-01 01:46:40 GMT");
        assert!(glob("lisp.*", "LISP.SYSOUT"));
    }
}
