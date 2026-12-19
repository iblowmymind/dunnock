//! Leaf random-access file service over Pup Sequin.
//!
//! Leaf is the protocol Interlisp-D uses for ordinary remote file I/O.  It
//! is distinct from the sequential Pup FTP service: clients connect to Pup
//! socket 43b with packet type 260b, sequenced by Sequin, and issue random
//! access open/read/close operations.  The protocol formats here follow the
//! IFS declarations (`IfsLeaf.decl`) and Jeffrey Mogul's Leaf specification.

use super::store::{ftp_date, now_unix, pup_time, Entry, FileStore, Request};
use super::{Pup, PupAddr, PupNet};
use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

pub const SOCKET: u32 = 0o43;
const PTYPE: u8 = 0o260;

const SEQUIN_DATA: u8 = 0;
const SEQUIN_ACK: u8 = 1;
const SEQUIN_NOP: u8 = 2;
const SEQUIN_RESTART: u8 = 3;
const SEQUIN_OPEN: u8 = 5;
const SEQUIN_BREAK: u8 = 6;
const SEQUIN_CLOSE: u8 = 7;
const SEQUIN_DESTROY: u8 = 9;
const SEQUIN_DALLYING: u8 = 10;
const SEQUIN_QUIT: u8 = 11;
const SEQUIN_BROKEN: u8 = 12;

const OP_ERROR: u16 = 0;
const OP_OPEN: u16 = 1;
const OP_CLOSE: u16 = 2;
const OP_DELETE: u16 = 3;
const OP_LENGTH: u16 = 4;
const OP_TRUNCATE: u16 = 5;
const OP_READ: u16 = 6;
const OP_WRITE: u16 = 7;
const OP_RESET: u16 = 8;
const OP_NOOP: u16 = 9;
const OP_PARAMS: u16 = 11;

const ERR_NAME_MALFORMED: u16 = 201;
const ERR_FILE_NOT_FOUND: u16 = 207;
const ERR_ACCESS_DENIED: u16 = 208;
const ERR_DIR_NOT_FOUND: u16 = 210;
const ERR_UNIMPLEMENTED_OP: u16 = 1010;
const ERR_BAD_HANDLE: u16 = 1011;
const ERR_FILE_TOO_LONG: u16 = 1012;
const ERR_ILLEGAL_READ: u16 = 1015;
const ERR_ILLEGAL_WRITE: u16 = 1016;

const ANSWER: u16 = 0o2000;
const MAX_LEAF_OP: usize = 532;
const MAX_READ_CHUNK: usize = 512;
const LEADER_BYTES: usize = 2048;
const INPUT_ALLOCATION: u8 = 0o12;

#[derive(Default)]
struct Conn {
    recv_seq: u8,
    send_seq: u8,
    next_handle: u16,
    handles: HashMap<u16, OpenFile>,
    last_answer: Option<(u8, Vec<u8>)>,
}

struct OpenFile {
    entry: Entry,
    data: Vec<u8>,
    leader: Vec<u8>,
    writable: bool,
}

pub struct Leaf {
    store: Arc<FileStore>,
    server: Option<String>,
    conns: Mutex<HashMap<(u8, u8, u32), Conn>>,
}

fn be16(b: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}

fn put16(out: &mut Vec<u8>, w: u16) {
    out.extend_from_slice(&w.to_be_bytes());
}

fn op_word(op: u16, answer: bool, len: usize) -> u16 {
    (op << 11) | if answer { ANSWER } else { 0 } | len as u16
}

fn encode_addr(addr: i32) -> [u8; 4] {
    let v = addr as u32;
    let hi = ((v >> 16) & 0x7ff) as u16;
    [((hi >> 8) & 0x07) as u8, hi as u8, (v >> 8) as u8, v as u8]
}

fn decode_addr(b: &[u8], off: usize) -> i32 {
    let hi = (be16(b, off) & 0x7ff) as i32;
    let low = be16(b, off + 2) as i32;
    let v = (hi << 16) | low;
    if v & (1 << 26) != 0 {
        v - (1 << 27)
    } else {
        v
    }
}

fn read_string(b: &[u8], pos: &mut usize) -> Option<String> {
    if *pos + 2 > b.len() {
        return None;
    }
    let len = be16(b, *pos) as usize;
    *pos += 2;
    if *pos + len > b.len() {
        return None;
    }
    let s = String::from_utf8_lossy(&b[*pos..*pos + len]).into_owned();
    *pos += len + (len & 1);
    Some(s)
}

fn error_answer(request_op: u16, handle: u16, error: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    put16(&mut out, op_word(OP_ERROR, true, 8));
    put16(&mut out, error);
    put16(&mut out, request_op);
    put16(&mut out, handle);
    out
}

fn generic_answer(op: u16, handle: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(4);
    put16(&mut out, op_word(op, true, 4));
    put16(&mut out, handle);
    out
}

fn bcpl_string(out: &mut [u8], off: usize, max: usize, s: &str) {
    let n = s.len().min(max);
    out[off] = n as u8;
    out[off + 1..off + 1 + n].copy_from_slice(&s.as_bytes()[..n]);
}

/// The 2048-byte IFS leader page exposed at negative Leaf addresses.
fn leader_page(e: &Entry) -> Vec<u8> {
    let mut out = vec![0u8; LEADER_BYTES];
    let t = pup_time(&e.date);
    for off in [0, 4, 8] {
        out[off..off + 4].copy_from_slice(&t.to_be_bytes());
    }
    let path = format!("<{}>{}!{}", e.dirs.join(">"), e.name, e.version);
    bcpl_string(&mut out, 512, 99, &path);
    // Read/write/append protections: owner and world allowed.
    for w in 0..12 {
        out[612 + 2 * w] = 0xff;
        out[613 + 2 * w] = 0xff;
    }
    bcpl_string(&mut out, 636, 39, &e.author);
    out[676..680].copy_from_slice(&t.to_be_bytes());
    let (ftype, bytesize) = match e.file_type() {
        "Text" => (1u16, 8u16),
        _ => (2u16, 8u16),
    };
    out[680..682].copy_from_slice(&ftype.to_be_bytes());
    out[682..684].copy_from_slice(&bytesize.to_be_bytes());
    out
}

fn parse_file_name(name: &str) -> Option<Request> {
    let trimmed = name.trim().trim_matches('\0');
    if trimmed.is_empty() {
        return None;
    }
    let owned;
    let mut body = trimmed;
    if let Some(rest) = body.strip_prefix('{') {
        body = rest.split_once('}').map_or(rest, |(_, x)| x);
    }
    if !body.starts_with('<') {
        owned = format!("<{body}");
        body = &owned;
    }
    Request::parse(None, body, None, None)
}

impl OpenFile {
    fn open(entry: Entry, writable: bool) -> std::io::Result<OpenFile> {
        let data = std::fs::read(&entry.path)?;
        let leader = leader_page(&entry);
        Ok(OpenFile {
            entry,
            data,
            leader,
            writable,
        })
    }

    fn read_at(&self, addr: i32, len: usize) -> Result<Vec<u8>, u16> {
        if len == 0 {
            return Ok(Vec::new());
        }
        if addr < 0 {
            let start = addr + LEADER_BYTES as i32;
            if start < 0 {
                return Err(ERR_FILE_TOO_LONG);
            }
            let start = start as usize;
            if start >= LEADER_BYTES {
                return Ok(Vec::new());
            }
            let end = (start + len).min(LEADER_BYTES);
            return Ok(self.leader[start..end].to_vec());
        }
        let start = addr as usize;
        if start > self.data.len() {
            return Err(ERR_FILE_TOO_LONG);
        }
        let end = (start + len).min(self.data.len());
        Ok(self.data[start..end].to_vec())
    }

    fn persist_range(&self, start: usize, end: usize) -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(&self.entry.path)?;
        if end > start {
            f.seek(SeekFrom::Start(start as u64))?;
            f.write_all(&self.data[start..end])?;
        }
        f.set_len(self.data.len() as u64)
    }

    fn persist_len(&self) -> std::io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&self.entry.path)?
            .set_len(self.data.len() as u64)
    }

    fn write_at(&mut self, addr: i32, bytes: &[u8], eof: bool) -> Result<usize, u16> {
        if !self.writable {
            return Err(ERR_ACCESS_DENIED);
        }
        if addr < 0 {
            let start = addr + LEADER_BYTES as i32;
            if start < 0 {
                return Err(ERR_ILLEGAL_WRITE);
            }
            let start = start as usize;
            let end = start + bytes.len();
            // IFS permits leader writes only for the creation date and the
            // type/byte-size pair; Interlisp uses those to preserve metadata.
            let allowed = (start == 0 && bytes.len() == 4) || (start == 680 && bytes.len() == 4);
            if !allowed || end > LEADER_BYTES {
                return Err(ERR_ILLEGAL_WRITE);
            }
            self.leader[start..end].copy_from_slice(bytes);
            return Ok(bytes.len());
        }
        let start = addr as usize;
        if start > self.data.len() {
            return Err(ERR_FILE_TOO_LONG);
        }
        let end = start + bytes.len();
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[start..end].copy_from_slice(bytes);
        if eof {
            self.data.truncate(end);
        }
        // Keep the leader page's write date roughly current.  Leaf servers use
        // the Alto/Pup epoch (seconds since 1901); the leader stores the high
        // and low halves as consecutive big-endian words.
        let t = (now_unix() + 2_177_452_800) as u32;
        self.leader[4..8].copy_from_slice(&t.to_be_bytes());
        self.entry.size = self.data.len() as u64;
        self.persist_range(start, end)
            .map_err(|_| ERR_ILLEGAL_WRITE)?;
        Ok(bytes.len())
    }
}

impl Leaf {
    pub fn new(store: Arc<FileStore>, server: Option<String>) -> Leaf {
        Leaf {
            store,
            server,
            conns: Mutex::new(HashMap::new()),
        }
    }

    fn open_file(&self, conn: &mut Conn, body: &[u8], request_op: u16) -> Vec<u8> {
        if body.len() < 6 {
            return error_answer(request_op, 0, ERR_NAME_MALFORMED);
        }
        let mode = be16(body, 4);
        let mut pos = 6;
        let mut strings = Vec::new();
        for _ in 0..5 {
            let Some(s) = read_string(body, &mut pos) else {
                return error_answer(request_op, 0, ERR_NAME_MALFORMED);
            };
            strings.push(s);
        }
        let name = &strings[4];
        let opened = (|| {
            let req = parse_file_name(name).ok_or(ERR_NAME_MALFORMED)?;
            let write = mode & 0o40000 != 0;
            let create = mode & 0o4000 != 0;
            let vdefault_next = mode & 0o600 == 0o600;
            let files = self.store.lookup(self.server.as_deref(), &req);
            let entry = if create && (files.is_empty() || vdefault_next) {
                let Some((_, target)) = self.store.store_target(self.server.as_deref(), &req)
                else {
                    if !self
                        .store
                        .volume_exists(self.server.as_deref(), &req.comps[0])
                    {
                        return Err(ERR_DIR_NOT_FOUND);
                    }
                    return Err(if files.is_empty() {
                        ERR_FILE_NOT_FOUND
                    } else {
                        ERR_ACCESS_DENIED
                    });
                };
                let date = ftp_date(now_unix());
                self.store
                    .store(target, &[], &date)
                    .map_err(|_| ERR_ACCESS_DENIED)?
            } else if let Some(entry) = files.into_iter().next() {
                entry
            } else if !self
                .store
                .volume_exists(self.server.as_deref(), &req.comps[0])
            {
                return Err(ERR_DIR_NOT_FOUND);
            } else {
                return Err(ERR_FILE_NOT_FOUND);
            };
            let writable = write && self.store.writable(&entry);
            if write && !writable {
                return Err(ERR_ACCESS_DENIED);
            }
            OpenFile::open(entry, writable).map_err(|_| ERR_FILE_NOT_FOUND)
        })();
        match opened {
            Ok(file) => {
                conn.next_handle = conn.next_handle.wrapping_add(1);
                if conn.next_handle == 0 {
                    conn.next_handle = 1;
                }
                let handle = conn.next_handle;
                let eof = file.data.len() as i32;
                conn.handles.insert(handle, file);
                let mut out = Vec::with_capacity(10);
                put16(&mut out, op_word(OP_OPEN, true, 10));
                put16(&mut out, handle);
                out.extend_from_slice(&encode_addr(eof));
                put16(&mut out, mode);
                out
            }
            Err(e) => error_answer(request_op, 0, e),
        }
    }

    fn read_file(&self, conn: &mut Conn, body: &[u8], request_op: u16) -> Vec<Vec<u8>> {
        if body.len() < 10 {
            return vec![error_answer(request_op, 0, ERR_ILLEGAL_READ)];
        }
        let handle = be16(body, 2);
        let addr = decode_addr(body, 4);
        let requested = be16(body, 8) as usize;
        let Some(file) = conn.handles.get(&handle) else {
            return vec![error_answer(request_op, handle, ERR_BAD_HANDLE)];
        };
        // Interlisp-D never requests more than one 512-byte page and expects
        // exactly one Leaf answer packet for each request packet.  Don't start
        // a multi-packet answer it cannot correlate.
        let chunk_len = requested.min(MAX_READ_CHUNK).min(MAX_LEAF_OP - 10);
        let data = match file.read_at(addr, chunk_len) {
            Ok(d) => d,
            Err(e) => return vec![error_answer(request_op, handle, e)],
        };
        let mut out = Vec::with_capacity(10 + data.len());
        put16(&mut out, op_word(OP_READ, true, 10 + data.len()));
        put16(&mut out, handle);
        out.extend_from_slice(&encode_addr(addr));
        put16(&mut out, requested as u16);
        out.extend_from_slice(&data);
        vec![out]
    }

    fn write_file(&self, conn: &mut Conn, body: &[u8], request_op: u16) -> Vec<Vec<u8>> {
        if body.len() < 10 {
            return vec![error_answer(request_op, 0, ERR_ILLEGAL_WRITE)];
        }
        let handle = be16(body, 2);
        let addr = decode_addr(body, 4);
        let requested = be16(body, 8) as usize;
        if body.len() < 10 + requested {
            return vec![error_answer(request_op, handle, ERR_NAME_MALFORMED)];
        }
        let eof = be16(body, 4) & 0o20000 != 0;
        let Some(file) = conn.handles.get_mut(&handle) else {
            return vec![error_answer(request_op, handle, ERR_BAD_HANDLE)];
        };
        match file.write_at(addr, &body[10..10 + requested], eof) {
            Ok(_) => {
                let mut out = Vec::with_capacity(12);
                put16(&mut out, op_word(OP_WRITE, true, 12));
                put16(&mut out, handle);
                out.extend_from_slice(&encode_addr(addr));
                put16(&mut out, requested as u16);
                put16(&mut out, 0);
                vec![out]
            }
            Err(e) => vec![error_answer(request_op, handle, e)],
        }
    }

    fn handle_op(&self, conn: &mut Conn, op: u16, body: &[u8], request_op: u16) -> Vec<Vec<u8>> {
        match op {
            OP_RESET => {
                conn.handles.clear();
                vec![generic_answer(OP_RESET, 0)]
            }
            OP_NOOP | OP_PARAMS => vec![generic_answer(op, 0)],
            OP_OPEN => vec![self.open_file(conn, body, request_op)],
            OP_CLOSE => {
                let handle = if body.len() >= 4 { be16(body, 2) } else { 0 };
                if conn.handles.remove(&handle).is_none() {
                    vec![error_answer(request_op, handle, ERR_BAD_HANDLE)]
                } else {
                    vec![generic_answer(op, handle)]
                }
            }
            OP_DELETE => {
                let handle = if body.len() >= 4 { be16(body, 2) } else { 0 };
                let Some(file) = conn.handles.get(&handle) else {
                    return vec![error_answer(request_op, handle, ERR_BAD_HANDLE)];
                };
                match self.store.delete(&file.entry) {
                    Ok(()) => {
                        conn.handles.remove(&handle);
                        vec![generic_answer(op, handle)]
                    }
                    Err(_) => vec![error_answer(request_op, handle, ERR_ACCESS_DENIED)],
                }
            }
            OP_LENGTH => {
                let handle = if body.len() >= 4 { be16(body, 2) } else { 0 };
                match conn.handles.get(&handle) {
                    Some(file) => {
                        let mut out = Vec::with_capacity(8);
                        put16(&mut out, op_word(OP_LENGTH, true, 8));
                        put16(&mut out, handle);
                        out.extend_from_slice(&encode_addr(file.data.len() as i32));
                        vec![out]
                    }
                    None => vec![error_answer(request_op, handle, ERR_BAD_HANDLE)],
                }
            }
            OP_READ => self.read_file(conn, body, request_op),
            OP_WRITE => self.write_file(conn, body, request_op),
            OP_TRUNCATE => {
                let handle = if body.len() >= 4 { be16(body, 2) } else { 0 };
                if body.len() < 8 {
                    return vec![error_answer(request_op, handle, ERR_ILLEGAL_WRITE)];
                }
                let addr = decode_addr(body, 4);
                let Some(file) = conn.handles.get_mut(&handle) else {
                    return vec![error_answer(request_op, handle, ERR_BAD_HANDLE)];
                };
                if !file.writable || addr < 0 {
                    vec![error_answer(request_op, handle, ERR_ACCESS_DENIED)]
                } else {
                    file.data.truncate(addr as usize);
                    file.entry.size = file.data.len() as u64;
                    match file.persist_len() {
                        Ok(()) => vec![generic_answer(op, handle)],
                        Err(_) => vec![error_answer(request_op, handle, ERR_ILLEGAL_WRITE)],
                    }
                }
            }
            _ => vec![error_answer(request_op, 0, ERR_UNIMPLEMENTED_OP)],
        }
    }

    fn ops(&self, conn: &mut Conn, payload: &[u8]) -> Vec<Vec<u8>> {
        let mut answers = Vec::new();
        let mut pos = 0;
        while pos + 2 <= payload.len() {
            let first = be16(payload, pos);
            let op = first >> 11;
            let len = (first & 0o1777) as usize;
            if len < 2 || pos + len > payload.len() {
                answers.push(error_answer(first, 0, ERR_NAME_MALFORMED));
                break;
            }
            answers.extend(self.handle_op(conn, op, &payload[pos..pos + len], first));
            pos += len;
        }
        answers
    }

    fn send_data_seq(
        &self,
        net: &Arc<PupNet>,
        host: u8,
        remote: PupAddr,
        conn: &Conn,
        seq: u8,
        data: &[u8],
    ) {
        let id = ((INPUT_ALLOCATION as u32) << 24)
            | ((conn.recv_seq as u32) << 16)
            | ((SEQUIN_DATA as u32) << 8)
            | seq as u32;
        net.send(PTYPE, id, remote, host, SOCKET, data);
    }

    fn send_data(
        &self,
        net: &Arc<PupNet>,
        host: u8,
        remote: PupAddr,
        conn: &mut Conn,
        data: &[u8],
    ) {
        let seq = conn.send_seq;
        conn.send_seq = conn.send_seq.wrapping_add(1);
        self.send_data_seq(net, host, remote, conn, seq, data);
    }

    fn send_control(&self, net: &Arc<PupNet>, host: u8, remote: PupAddr, conn: &Conn, control: u8) {
        let id = ((INPUT_ALLOCATION as u32) << 24)
            | ((conn.recv_seq as u32) << 16)
            | ((control as u32) << 8)
            | conn.send_seq as u32;
        net.send(PTYPE, id, remote, host, SOCKET, &[]);
    }

    fn packet(&self, net: &Arc<PupNet>, host: u8, p: &Pup) {
        if p.ptype != PTYPE {
            return;
        }
        let key = (p.src.net, p.src.host, p.src.socket);
        let allocate = (p.id >> 24) as u8;
        let control = ((p.id >> 8) & 0xff) as u8;
        let send_seq = p.id as u8;
        net.log(format!(
            "leaf: control {control} seq {send_seq}, {} bytes from {:o}#{:o}#{:o}",
            p.data.len(),
            p.src.net,
            p.src.host,
            p.src.socket
        ));
        let _ = allocate;
        let mut conns = self.conns.lock().unwrap();
        // An Open that is neither the next packet nor the last one again
        // starts a connection over: the guest restarted and is using the
        // same socket.  Its old connection, files and sequence numbers go;
        // held against them, the Open would be answered Restart for ever.
        let in_sequence = |c: &Conn| send_seq == c.recv_seq || send_seq.wrapping_add(1) == c.recv_seq;
        if control == SEQUIN_OPEN && conns.get(&key).is_some_and(|c| !in_sequence(c)) {
            conns.remove(&key);
        }
        let conn = conns.entry(key).or_default();
        match control {
            SEQUIN_OPEN | SEQUIN_CLOSE | SEQUIN_DATA => {
                if send_seq == conn.recv_seq {
                    conn.recv_seq = conn.recv_seq.wrapping_add(1);
                    let answers = self.ops(conn, &p.data);
                    conn.last_answer = if answers.len() == 1 {
                        Some((conn.send_seq, answers[0].clone()))
                    } else {
                        None
                    };
                    for answer in answers {
                        self.send_data(net, host, p.src, conn, &answer);
                    }
                } else if send_seq.wrapping_add(1) == conn.recv_seq {
                    // A retransmission of the previous request: retransmit its
                    // answer with the original sequence number rather than
                    // executing the operation a second time.
                    if let Some((seq, answer)) = conn.last_answer.clone() {
                        self.send_data_seq(net, host, p.src, conn, seq, &answer);
                    } else {
                        self.send_control(net, host, p.src, conn, SEQUIN_ACK);
                    }
                } else {
                    self.send_control(net, host, p.src, conn, SEQUIN_RESTART);
                }
            }
            SEQUIN_ACK | SEQUIN_NOP | SEQUIN_RESTART => {
                if control == SEQUIN_RESTART {
                    self.send_control(net, host, p.src, conn, SEQUIN_ACK);
                }
            }
            SEQUIN_DESTROY => {
                self.send_control(net, host, p.src, conn, SEQUIN_DALLYING);
                conns.remove(&key);
            }
            SEQUIN_QUIT => {
                conns.remove(&key);
            }
            SEQUIN_BREAK => {
                self.send_control(net, host, p.src, conn, SEQUIN_BROKEN);
                conns.remove(&key);
            }
            _ => {}
        }
    }
}

/// Listen for Leaf/Sequin packets on `host`'s well-known Leaf socket.
pub fn listen(net: &Arc<PupNet>, host: u8, leaf: Arc<Leaf>) {
    let net2 = net.clone();
    net.listen(
        host,
        SOCKET,
        Arc::new(move |p: &Pup| leaf.packet(&net2, host, p)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ifs_string(out: &mut Vec<u8>, s: &str) {
        if out.len() & 1 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&(s.len() as u16).to_be_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn open_request_mode(name: &str, mode: u16) -> Vec<u8> {
        let mut out = vec![0, 0, 0, 0, 0, 0];
        for s in ["user.pa", "password", "", "", name] {
            ifs_string(&mut out, s);
        }
        let len = out.len() as u16;
        out[0..2].copy_from_slice(&op_word(OP_OPEN, false, len as usize).to_be_bytes());
        out[4..6].copy_from_slice(&mode.to_be_bytes());
        out
    }

    #[test]
    fn open_read_leader_and_close_a_shared_file() {
        let base = std::env::temp_dir().join(format!("dunnock-leaf-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("FILEBROWSER.LCOM"), b"abcdefghijklmnopqrstuvwxyz").unwrap();
        let store = Arc::new(FileStore::new(vec![super::super::store::Share {
            server: "phylum".into(),
            volume: "LISP".into(),
            dir: base.clone(),
        }]));
        let leaf = Leaf::new(store, Some("phylum".into()));
        let mut conn = Conn::default();

        let open_req = open_request_mode("<LISP>FILEBROWSER.LCOM", 0o100000 + 0o400 + 0o3000);
        let open_op = be16(&open_req, 0);
        let open = leaf
            .handle_op(&mut conn, OP_OPEN, &open_req, open_op)
            .remove(0);
        assert_eq!(be16(&open, 0), op_word(OP_OPEN, true, 10));
        let handle = be16(&open, 2);
        assert_ne!(handle, 0);
        assert_eq!(decode_addr(&open, 4), 26);

        let mut read_req = Vec::new();
        put16(&mut read_req, op_word(OP_READ, false, 10));
        put16(&mut read_req, handle);
        read_req.extend_from_slice(&encode_addr(4));
        put16(&mut read_req, 8);
        let read_op = be16(&read_req, 0);
        let read = leaf
            .handle_op(&mut conn, OP_READ, &read_req, read_op)
            .remove(0);
        assert_eq!(be16(&read, 0), op_word(OP_READ, true, 18));
        assert_eq!(&read[10..18], b"efghijkl");

        let mut leader_req = Vec::new();
        put16(&mut leader_req, op_word(OP_READ, false, 10));
        put16(&mut leader_req, handle);
        leader_req.extend_from_slice(&encode_addr(636 - LEADER_BYTES as i32));
        put16(&mut leader_req, 1);
        let leader_op = be16(&leader_req, 0);
        let leader = leaf
            .handle_op(&mut conn, OP_READ, &leader_req, leader_op)
            .remove(0);
        assert_eq!(be16(&leader, 0), op_word(OP_READ, true, 11));
        assert_eq!(leader[10], 0); // Plain folders have no recorded author.

        let mut close_req = Vec::new();
        put16(&mut close_req, op_word(OP_CLOSE, false, 4));
        put16(&mut close_req, handle);
        let close_op = be16(&close_req, 0);
        let close = leaf
            .handle_op(&mut conn, OP_CLOSE, &close_req, close_op)
            .remove(0);
        assert_eq!(close, generic_answer(OP_CLOSE, handle));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A guest that restarted and opened its connection again from the
    /// same socket was answered Restart for ever: the server still held
    /// the old connection's sequence numbers (and its open files).
    #[test]
    fn an_open_from_a_restarted_guest_starts_the_connection_over() {
        let base = std::env::temp_dir().join(format!("dunnock-leaf-reopen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("A.TXT"), b"abc").unwrap();
        let share = super::super::store::Share { server: "phylum".into(), volume: "LISP".into(), dir: base.clone() };
        let leaf = Leaf::new(Arc::new(FileStore::new(vec![share])), Some("phylum".into()));
        let (tx, sent) = std::sync::mpsc::channel();
        let (net, _) = super::super::start_pup_services(super::super::Output::Ethernet3(tx), 0, Default::default(), 0, 0, false);
        let me = PupAddr { net: 0, host: 0o100, socket: 0o4321 };
        let packet = |control: u8, seq: u8, data: Vec<u8>| {
            let id = (control as u32) << 8 | seq as u32;
            leaf.packet(&net, 1, &Pup { ptype: PTYPE, id, dst: PupAddr { net: 0, host: 1, socket: SOCKET }, src: me, data });
            // What the server answered: the Sequin control of each packet.
            sent.try_iter().map(|frame: Vec<u16>| (frame[5] >> 8) as u8).collect::<Vec<_>>()
        };
        let open_file = || open_request_mode("<LISP>A.TXT", 0o100000 + 0o400 + 0o3000);
        assert_eq!(packet(SEQUIN_OPEN, 0, open_file()), [SEQUIN_DATA]);
        assert_eq!(packet(SEQUIN_DATA, 1, open_file()), [SEQUIN_DATA]);
        let key = (me.net, me.host, me.socket);
        assert_eq!(leaf.conns.lock().unwrap()[&key].handles.len(), 2);
        // After a restart the guest opens again, from sequence 0.
        assert_eq!(packet(SEQUIN_OPEN, 0, open_file()), [SEQUIN_DATA]);
        let conns = leaf.conns.lock().unwrap();
        assert_eq!((conns[&key].recv_seq, conns[&key].handles.len()), (1, 1));
        drop(conns);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn output_open_writes_the_next_plain_volume_version() {
        let base =
            std::env::temp_dir().join(format!("dunnock-leaf-write-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("FILEBROWSER.LCOM"), b"old").unwrap();
        let store = Arc::new(FileStore::new(vec![super::super::store::Share {
            server: "phylum".into(),
            volume: "LISP".into(),
            dir: base.clone(),
        }]));
        let leaf = Leaf::new(store, Some("phylum".into()));
        let mut conn = Conn::default();
        let output_mode = 0o40000 + 0o20000 + 0o4000 + 0o600 + 0o3000;
        let open_req = open_request_mode("<LISP>FILEBROWSER.LCOM", output_mode);
        let open_op = be16(&open_req, 0);
        let open = leaf
            .handle_op(&mut conn, OP_OPEN, &open_req, open_op)
            .remove(0);
        assert_eq!(be16(&open, 0), op_word(OP_OPEN, true, 10));
        let handle = be16(&open, 2);
        assert_eq!(decode_addr(&open, 4), 0);

        let mut write_req = Vec::new();
        put16(&mut write_req, op_word(OP_WRITE, false, 15));
        put16(&mut write_req, handle);
        write_req.extend_from_slice(&encode_addr(0));
        write_req[4] |= 0x20; // newEOF
        put16(&mut write_req, 5);
        write_req.extend_from_slice(b"hello");
        let write_op = be16(&write_req, 0);
        let write = leaf
            .handle_op(&mut conn, OP_WRITE, &write_req, write_op)
            .remove(0);
        assert_eq!(be16(&write, 0), op_word(OP_WRITE, true, 12));
        assert_eq!(
            std::fs::read(base.join("FILEBROWSER.LCOM!2")).unwrap(),
            b"hello"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn addresses_sign_extend_to_the_leader_page() {
        let b = encode_addr(-2048);
        assert_eq!(decode_addr(&b, 0), -2048);
        assert_eq!(decode_addr(&encode_addr(512), 0), 512);
    }

    #[test]
    fn ifs_strings_are_word_aligned() {
        let b = [0, 3, b'a', b'b', b'c', 0, 0, 0];
        let mut pos = 0;
        assert_eq!(read_string(&b, &mut pos), Some("abc".into()));
        assert_eq!(pos, 6);
    }

    #[test]
    fn leader_page_has_ifs_properties() {
        let e = Entry {
            server: "phylum".into(),
            dirs: vec!["LISP".into(), "Lyric".into(), "LIBRARY".into()],
            name: "FILEBROWSER.LCOM".into(),
            version: 1,
            path: "/nonexistent".into(),
            size: 0,
            date: "05-Mar-87 18:34:06 PST".into(),
            author: "Shrager.pa".into(),
            ftype: Some("Binary"),
            share: 0,
        };
        let l = leader_page(&e);
        assert_eq!(u16::from_be_bytes([l[680], l[681]]), 2);
        assert_eq!(l[636], 10);
        assert_eq!(&l[637..647], b"Shrager.pa");
        assert_eq!(
            l[512] as usize,
            "<LISP>Lyric>LIBRARY>FILEBROWSER.LCOM!1".len()
        );
    }
}
