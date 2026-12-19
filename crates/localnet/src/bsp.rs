//! Pup Rendezvous/Termination and Byte Stream Protocol, server side, for
//! the local services' FTP and Grapevine servers.  Each connection runs its
//! server on a thread of its own, reading tokens (bytes or marks) and
//! writing with a small window, as Cedar 6.1's PupStreamImpl expects.

use super::{Pup, PupAddr, PupNet};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub const RFC: u8 = 0o10;
pub const ABORT: u8 = 0o11;
pub const END: u8 = 0o12;
pub const END_REPLY: u8 = 0o13;
pub const DATA: u8 = 0o20;
pub const ADATA: u8 = 0o21;
pub const ACK: u8 = 0o22;
pub const MARK: u8 = 0o23;
pub const INT: u8 = 0o24;
pub const INT_REPLY: u8 = 0o25;
pub const AMARK: u8 = 0o26;

const MAX_BYTES_PER_PUP: usize = 532;
const MAX_PUPS_AHEAD: u16 = 8;
/// Pups sent before asking for an acknowledgement: the DLion's Pup driver
/// has few receive buffers.
const WINDOW: usize = 4;
// These are measured on the network's clock (`PupNet::clock`), which stands
// still while the machine is paused.
const RETRANSMIT: Duration = Duration::from_millis(500);
const IDLE: Duration = Duration::from_secs(120);
/// How often a waiting server looks at that clock.
const POLL: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub struct Closed;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Bytes(Vec<u8>),
    Mark(u8),
}

struct Unacked {
    id: u32,
    mark: bool,
    payload: Vec<u8>,
    /// When, on the network's clock.
    sent: Duration,
}

struct State {
    pull_id: u32,
    push_id: u32,
    peer_max_bytes: usize,
    peer_max_pups: usize,
    inq: VecDeque<Token>,
    closed: bool,
    unacked: Vec<Unacked>,
}

pub struct Conn {
    net: Arc<PupNet>,
    local_host: u8,
    local_socket: u32,
    pub remote: PupAddr,
    conn_id: u32,
    st: Mutex<State>,
    cv: Condvar,
}

impl Conn {
    fn on_packet(&self, p: &Pup) {
        let mut st = self.st.lock().unwrap();
        match p.ptype {
            DATA | ADATA | MARK | AMARK => {
                if !p.data.is_empty() && p.id == st.pull_id {
                    if matches!(p.ptype, MARK | AMARK) {
                        st.inq.push_back(Token::Mark(p.data[0]));
                    } else {
                        st.inq.push_back(Token::Bytes(p.data.clone()));
                    }
                    st.pull_id = st.pull_id.wrapping_add(p.data.len() as u32);
                    self.cv.notify_all();
                }
                if matches!(p.ptype, ADATA | AMARK) {
                    self.send_ack(&st);
                }
            }
            ACK => {
                if p.data.len() >= 6 {
                    let mb = u16::from_be_bytes([p.data[0], p.data[1]]) as usize;
                    let mp = u16::from_be_bytes([p.data[2], p.data[3]]) as usize;
                    st.peer_max_bytes = mb.clamp(1, MAX_BYTES_PER_PUP);
                    st.peer_max_pups = mp.max(1);
                }
                let id = p.id;
                st.unacked.retain(|u| id.wrapping_sub(u.id.wrapping_add(u.payload.len() as u32)) >= 0x8000_0000);
                self.cv.notify_all();
            }
            END => {
                self.net.send(END_REPLY, self.conn_id, self.remote, self.local_host, self.local_socket, &[]);
                st.closed = true;
                self.cv.notify_all();
            }
            END_REPLY | ABORT => {
                st.closed = true;
                self.cv.notify_all();
            }
            INT => self.net.send(INT_REPLY, p.id, self.remote, self.local_host, self.local_socket, &[]),
            _ => {}
        }
    }

    fn send_ack(&self, st: &State) {
        let mut d = Vec::with_capacity(6);
        d.extend_from_slice(&(MAX_BYTES_PER_PUP as u16).to_be_bytes());
        d.extend_from_slice(&MAX_PUPS_AHEAD.to_be_bytes());
        d.extend_from_slice(&((MAX_PUPS_AHEAD as usize * MAX_BYTES_PER_PUP).min(32000) as u16).to_be_bytes());
        self.net.send(ACK, st.pull_id, self.remote, self.local_host, self.local_socket, &d);
    }

    /// Wait until `ready`, resending what the user has not acknowledged
    /// meanwhile.  Gives up when the connection closes, the machine lets go
    /// of its network, or `IDLE` of the network's time passes.
    fn wait_until<'a>(&'a self, mut st: MutexGuard<'a, State>, ready: impl Fn(&State) -> bool) -> Result<MutexGuard<'a, State>, Closed> {
        let deadline = self.net.clock.now() + IDLE;
        loop {
            if ready(&st) {
                return Ok(st);
            }
            if st.closed || self.net.gone() || self.net.clock.now() > deadline {
                return Err(Closed);
            }
            st = self.cv.wait_timeout(st, POLL).unwrap().0;
            self.retransmit_if_due(&mut st);
        }
    }

    /// The next token from the user.
    pub fn next_token(&self) -> Result<Token, Closed> {
        let mut st = self.wait_until(self.st.lock().unwrap(), |st| !st.inq.is_empty())?;
        Ok(st.inq.pop_front().expect("waited for a token"))
    }

    fn window(st: &State) -> usize {
        st.peer_max_pups.clamp(1, WINDOW)
    }

    fn retransmit_if_due(&self, st: &mut State) {
        let now = self.net.clock.now();
        if st.unacked.last().is_some_and(|u| now.saturating_sub(u.sent) > RETRANSMIT) {
            for u in st.unacked.iter_mut() {
                let t = if u.mark { AMARK } else { ADATA };
                self.net.send(t, u.id, self.remote, self.local_host, self.local_socket, &u.payload);
                u.sent = now;
            }
        }
    }

    fn send_unit(&self, mark: bool, payload: Vec<u8>) -> Result<(), Closed> {
        let mut st = self.wait_until(self.st.lock().unwrap(), |st| !st.closed && st.unacked.len() < Self::window(st))?;
        let id = st.push_id;
        st.push_id = st.push_id.wrapping_add(payload.len() as u32);
        let full = st.unacked.len() + 1 >= Self::window(&st);
        let t = match (mark, full) {
            (true, true) => AMARK,
            (true, false) => MARK,
            (false, true) => ADATA,
            (false, false) => DATA,
        };
        self.net.send(t, id, self.remote, self.local_host, self.local_socket, &payload);
        st.unacked.push(Unacked { id, mark, payload, sent: self.net.clock.now() });
        Ok(())
    }

    pub fn write(&self, data: &[u8]) -> Result<(), Closed> {
        let mb = self.st.lock().unwrap().peer_max_bytes;
        for c in data.chunks(mb) {
            self.send_unit(false, c.to_vec())?;
        }
        Ok(())
    }

    pub fn mark(&self, m: u8) -> Result<(), Closed> {
        self.send_unit(true, vec![m])
    }

    /// Wait until everything written has been acknowledged.
    pub fn flush(&self) -> Result<(), Closed> {
        let st = self.st.lock().unwrap();
        if !st.unacked.is_empty() {
            // An empty AData makes the user acknowledge.
            self.net.send(ADATA, st.push_id, self.remote, self.local_host, self.local_socket, &[]);
        }
        self.wait_until(st, |st| st.unacked.is_empty()).map(drop)
    }

    /// End the connection: what was written first, then End, repeated
    /// each second of the network's time until the user answers.
    fn close(&self) {
        let _ = self.flush();
        let mut ends: Vec<Duration> = Vec::new();
        let mut st = self.st.lock().unwrap();
        while !st.closed && !self.net.gone() {
            let now = self.net.clock.now();
            if ends.last().is_none_or(|sent| now.saturating_sub(*sent) >= Duration::from_secs(1)) {
                if ends.len() == 10 {
                    break;
                }
                self.net.send(END, self.conn_id, self.remote, self.local_host, self.local_socket, &[]);
                ends.push(now);
            }
            st = self.cv.wait_timeout(st, POLL).unwrap().0;
        }
        st.closed = true;
    }
}

/// Reads bytes across tokens, ignoring marks (for Grapevine).
pub struct Reader<'a> {
    pub c: &'a Conn,
    buf: Vec<u8>,
}

impl<'a> Reader<'a> {
    pub fn new(c: &'a Conn) -> Reader<'a> {
        Reader { c, buf: Vec::new() }
    }
    pub fn get(&mut self, n: usize) -> Result<Vec<u8>, Closed> {
        while self.buf.len() < n {
            if let Token::Bytes(b) = self.c.next_token()? {
                self.buf.extend(b);
            }
        }
        Ok(self.buf.drain(..n).collect())
    }
    pub fn word(&mut self) -> Result<u16, Closed> {
        let b = self.get(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
}

pub type Worker = Arc<dyn Fn(&Conn) -> Result<(), Closed> + Send + Sync>;

/// Accept RFCs on a well-known socket of `host` and run the worker for each
/// connection.
pub fn listen(net: &Arc<PupNet>, host: u8, socket: u32, worker: Worker) {
    let conns: Arc<Mutex<HashMap<(u8, u32, u32), u32>>> = Arc::new(Mutex::new(HashMap::new()));
    let next = Arc::new(Mutex::new(0o1000u32));
    let net2 = net.clone();
    net.listen(host, socket, Arc::new(move |p: &Pup| {
        if p.ptype != RFC {
            return;
        }
        let remote = if p.data.len() >= 6 {
            PupAddr {
                net: if p.data[0] != 0 { p.data[0] } else { p.src.net },
                host: if p.data[1] != 0 { p.data[1] } else { p.src.host },
                socket: u32::from_be_bytes([p.data[2], p.data[3], p.data[4], p.data[5]]),
            }
        } else {
            p.src
        };
        let key = (remote.host, remote.socket, p.id);
        let local = {
            let mut cs = conns.lock().unwrap();
            match cs.get(&key) {
                Some(&l) => l,
                None => {
                    let mut n = next.lock().unwrap();
                    *n = if *n >= 0o177777 { 0o1001 } else { *n + 1 };
                    let local = (socket & 0xff) << 16 | *n;
                    cs.insert(key, local);
                    let conn = Arc::new(Conn {
                        net: net2.clone(),
                        local_host: host,
                        local_socket: local,
                        remote,
                        conn_id: p.id,
                        st: Mutex::new(State {
                            pull_id: p.id,
                            push_id: p.id,
                            // Alto BSP sends its first ACK only in reply to
                            // AData/AMark; start with a 1-Pup window so the
                            // server's first unit goes out as AData/AMark.
                            peer_max_bytes: MAX_BYTES_PER_PUP,
                            peer_max_pups: 1,
                            inq: VecDeque::new(),
                            closed: false,
                            unacked: Vec::new(),
                        }),
                        cv: Condvar::new(),
                    });
                    let c2 = conn.clone();
                    net2.listen(host, local, Arc::new(move |p: &Pup| {
                        if p.src.host == c2.remote.host {
                            c2.on_packet(p)
                        }
                    }));
                    let mut reply = vec![net2.pup_net, host];
                    reply.extend_from_slice(&local.to_be_bytes());
                    net2.send(RFC, p.id, p.src, host, socket, &reply);
                    let (worker, net3, conns2) = (worker.clone(), net2.clone(), conns.clone());
                    std::thread::spawn(move || {
                        {
                            let st = conn.st.lock().unwrap();
                            conn.send_ack(&st);
                        }
                        let _ = worker(&conn);
                        conn.close();
                        std::thread::sleep(Duration::from_secs(5));
                        conns2.lock().unwrap().remove(&key);
                        net3.unlisten(host, local);
                    });
                    return;
                }
            }
        };
        let mut reply = vec![net2.pup_net, host];
        reply.extend_from_slice(&local.to_be_bytes());
        net2.send(RFC, p.id, p.src, host, socket, &reply);
    }));
}
