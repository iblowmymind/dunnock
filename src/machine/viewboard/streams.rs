//! The streams agent ("sta", TCALLEE seg31 staagent.c): byte streams
//! between Mesa's CoProcessorStream and PC programs using STREAMS.DLL.
//!
//! Mesa keeps a list of connection records (18 words each) whose head is
//! in the agent's IORegion block, and gives the agent commands through the
//! block: connect a record to a PC server (1), add a listening record (2),
//! remove a record (3).  PC programs register with STRACCEPT (or connect
//! with STRCREATE) and exchange 512-byte transfers with the record's two
//! buffers.  Each transfer carries a subsequence type and end flags
//! (1 end of record, 2 end of stream).
//!
//! The PC programs here are built in: BFT, the file server that PC File
//! Access talks to (server ID 1), registered when a host folder is
//! configured.  Everything runs when Mesa raises the agent's cause (slot
//! 10): the agent does what TCALLEE's thread would, and the PC programs
//! run until they wait for Mesa, as their threads would.

use super::bft;
use super::board::Board;
use super::host::{read_lp, translate, vread, vwrite, write_lp, Va, STA};
use std::collections::VecDeque;

pub const END_RECORD: u8 = 1;
pub const END_OF_STREAM: u8 = 2;
/// Transfer buffer size, both directions.
const XFER: usize = 512;

/// One buffer's worth of a stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transfer {
    pub sst: u8,
    pub flags: u8,
    pub data: Vec<u8>,
}

/// Mesa→PC slot (the transfer segment's toAT).
#[derive(Debug)]
enum Rx {
    /// status 1: the program has taken the last transfer.
    Want,
    /// status 0: a transfer, read up to the offset.
    Full(Transfer, usize),
    /// status 2.
    Closed,
}

/// A program's STRGET in progress: its buffer size, terminate flags and
/// what it has so far.
#[derive(Debug)]
pub struct Get {
    size: usize,
    terminate: u8,
    buf: Vec<u8>,
    comp: u8,
}

impl Get {
    pub fn new(size: usize, terminate: u8) -> Get {
        Get { size, terminate, buf: Vec::new(), comp: 0 }
    }

    fn take(&mut self) -> Option<(u16, u8, Vec<u8>)> {
        let r = (0, self.comp, std::mem::take(&mut self.buf));
        self.comp = 0;
        Some(r)
    }
}

/// The PC end of a stream: STREAMS.DLL's transfer segment.
#[derive(Debug)]
pub struct PcIo {
    rx: Rx,
    last_sst: u8,
    /// toMesa: transfers sent and not yet taken by the agent.
    ready: VecDeque<Transfer>,
    /// toMesa's buffer being filled.
    cur: Transfer,
    closed: bool,
}

impl PcIo {
    fn new() -> PcIo {
        PcIo { rx: Rx::Want, last_sst: 0, ready: VecDeque::new(), cur: Transfer::default(), closed: false }
    }

    pub fn closed(&self) -> bool {
        self.closed || matches!(self.rx, Rx::Closed)
    }

    /// STRGET, resumable: Some((rc, compCode, data)) when it returns, None
    /// while it waits for Mesa.  compCode: 1 end of record, 2 SST change,
    /// 4 end of stream; rc 3 when the stream is closed.
    pub fn get(&mut self, g: &mut Get) -> Option<(u16, u8, Vec<u8>)> {
        loop {
            let (t, mut pos) = match std::mem::replace(&mut self.rx, Rx::Want) {
                Rx::Want => return None,
                Rx::Closed => {
                    self.rx = Rx::Closed;
                    g.buf.clear();
                    g.comp = 0;
                    return Some((3, 0, Vec::new()));
                }
                Rx::Full(t, pos) => (t, pos),
            };
            if t.flags & END_OF_STREAM != 0 {
                // The data of an end-of-stream transfer is dropped.
                g.comp |= 4;
                return g.take();
            }
            if t.sst != self.last_sst {
                g.comp |= 2;
                self.last_sst = t.sst;
                if g.terminate & 2 != 0 {
                    // Keep the data for the next STRGET (with the new SST).
                    self.rx = Rx::Full(t, pos);
                    return g.take();
                }
            }
            let n = (t.data.len() - pos).min(g.size - g.buf.len());
            g.buf.extend_from_slice(&t.data[pos..pos + n]);
            pos += n;
            if pos == t.data.len() {
                if t.flags & END_RECORD != 0 {
                    g.comp |= 1;
                    if g.terminate & 1 != 0 {
                        return g.take();
                    }
                }
            } else {
                self.rx = Rx::Full(t, pos);
            }
            if g.buf.len() >= g.size {
                return g.take();
            }
        }
    }

    /// STRPUT: fill 512-byte transfers; send when full or at the end of a
    /// record.
    pub fn put(&mut self, data: &[u8], end_record: bool) -> Result<(), u16> {
        let mut done = 0;
        loop {
            if self.closed() {
                return Err(3);
            }
            let n = (XFER - self.cur.data.len()).min(data.len() - done);
            self.cur.data.extend_from_slice(&data[done..done + n]);
            done += n;
            if done == data.len() && end_record {
                self.cur.flags |= END_RECORD;
            }
            if self.cur.data.len() == XFER || self.cur.flags & END_RECORD != 0 {
                self.send();
            }
            if done >= data.len() {
                return Ok(());
            }
        }
    }

    fn send(&mut self) {
        let sst = self.cur.sst;
        let t = std::mem::replace(&mut self.cur, Transfer { sst, flags: 0, data: Vec::new() });
        self.ready.push_back(t);
    }

    /// STRDELETE's first step: send a partly filled buffer.
    pub fn flush(&mut self) {
        if !self.cur.data.is_empty() || self.cur.flags & END_RECORD != 0 {
            self.send();
        }
    }

    /// An empty transfer with `flags` (STRDELETE's end of stream).
    pub fn send_flags(&mut self, flags: u8) {
        self.flush();
        self.cur.flags = flags;
        self.send();
    }

    /// Whether sent transfers wait for the agent.
    pub fn busy(&self) -> bool {
        !self.ready.is_empty()
    }

    pub fn queued(&self) -> usize {
        self.ready.len()
    }
}

/// The program on a stream's PC end.
enum Client {
    /// BFTMAIN waiting in STRACCEPT.
    BftListener,
    Bft(Box<bft::Session>),
    /// Nothing runs on it (tests).
    #[cfg(test)]
    None,
}

/// A PC stream (STREAMS.DLL's transfer segment as TCALLEE sees it).
struct PcStream {
    /// What the Mesa record's w16 holds for it.
    key: u16,
    id: u16,
    /// 0 registered, 1 connected, 2 closed.
    state: u8,
    /// The connected record; None while Mesa is suspended.
    rec: Option<Va>,
    io: PcIo,
    client: Client,
    /// The program has asked to close it (StrClose).
    closing: bool,
}

/// Connection record word offsets.
mod rec {
    pub const ID: u32 = 0;
    pub const STATE: u32 = 1;
    pub const RX_BUF: u32 = 2;
    pub const RX_SST: u32 = 4;
    pub const RX_COUNT: u32 = 5;
    pub const RX_W6: u32 = 6;
    pub const RX_STATE: u32 = 7;
    pub const TX_BUF: u32 = 8;
    pub const TX_SST: u32 = 10;
    pub const TX_COUNT: u32 = 11;
    pub const TX_OFFSET: u32 = 12;
    pub const TX_STATE: u32 = 13;
    pub const NEXT: u32 = 14;
    pub const STREAM: u32 = 16;
}

fn rget(b: &Board, r: Va, w: u32) -> u16 {
    translate(b, r + w).map_or(0, |a| b.word(a))
}

fn rset(b: &mut Board, r: Va, w: u32, v: u16) {
    if let Some(a) = translate(b, r + w) {
        b.set_word(a, v);
    }
}

fn rget_lp(b: &Board, r: Va, w: u32) -> Va {
    translate(b, r + w).map_or(0, |a| read_lp(b, a))
}

fn rset_lp(b: &mut Board, r: Va, w: u32, v: Va) {
    rset(b, r, w, v as u16);
    rset(b, r, w + 1, (v >> 16) as u16);
}

#[derive(Default)]
pub struct Streams {
    streams: Vec<PcStream>,
    next_key: u16,
    drives: bft::Drives,
    trace: bool,
}

impl Streams {
    pub fn new(drives: bft::Drives, trace: bool) -> Streams {
        Streams { streams: Vec::new(), next_key: 0, drives, trace }
    }

    /// TCALLEE start: the block's initial values (31:000b); BFTMAIN, started
    /// with OS/2, registers its listener.
    pub fn boot(&mut self, b: &mut Board) {
        for i in 0..11 {
            b.set_word(STA + i, 0);
        }
        b.set_word(STA + 5, 1);
        b.set_word(STA + 6, 0x0401);
        b.set_word(STA + 10, 0x0024);
        self.streams.clear();
        if !self.drives.is_empty() {
            self.accept(bft::SERVER_ID, Client::BftListener);
        }
    }

    /// STRACCEPT: register a stream (request 2: linked, state 0).
    fn accept(&mut self, id: u16, client: Client) -> u16 {
        self.next_key = self.next_key.wrapping_add(1).max(1);
        let key = self.next_key;
        // TCALLEE links new streams at the head of its list.
        self.streams.insert(0, PcStream { key, id, state: 0, rec: None, io: PcIo::new(), client, closing: false });
        key
    }

    /// Register a stream with no program on it (tests).
    #[cfg(test)]
    pub fn accept_raw(&mut self, id: u16) -> u16 {
        self.accept(id, Client::None)
    }

    #[cfg(test)]
    pub fn io(&mut self, key: u16) -> Option<&mut PcIo> {
        self.streams.iter_mut().find(|s| s.key == key).map(|s| &mut s.io)
    }

    #[cfg(test)]
    pub fn state_of(&self, key: u16) -> Option<u8> {
        self.streams.iter().find(|s| s.key == key).map(|s| s.state)
    }

    /// Mesa raised the agent's cause.  True to interrupt Mesa (block w7).
    pub fn kick(&mut self, b: &mut Board) -> bool {
        // Suspended: forget the records (the world may be swapped out).
        if b.word(STA + 8) == 1 {
            if b.word(STA + 9) == 0 {
                for s in &mut self.streams {
                    s.rec = None;
                }
                b.set_word(STA + 9, 1);
            }
            return false;
        }
        let mut irq = false;
        let mut flag_pc = false;
        if b.word(STA + 9) == 1 {
            // Resumed: find the connected records again.
            for r in self.records(b) {
                if rget(b, r, rec::STATE) == 1 {
                    let key = rget(b, r, rec::STREAM);
                    if let Some(s) = self.streams.iter_mut().find(|s| s.key == key) {
                        s.rec = Some(r);
                    }
                }
            }
            b.set_word(STA + 9, 0);
            flag_pc = true;
        }
        if b.word(STA + 5) == 0 {
            flag_pc |= self.command(b);
            irq = true;
        }
        irq |= self.settle(b, flag_pc, true);
        irq
    }

    /// The Mesa record list.
    fn records(&self, b: &Board) -> Vec<Va> {
        let mut v = Vec::new();
        let mut r = read_lp(b, STA);
        while r != 0 && v.len() < 256 && !v.contains(&r) {
            v.push(r);
            r = rget_lp(b, r, rec::NEXT);
        }
        v
    }

    /// The command in the block (31:0b66).
    fn command(&mut self, b: &mut Board) -> bool {
        let r = read_lp(b, STA + 3);
        let mut flag_pc = false;
        let status = match b.word(STA + 2) {
            // Connect to a PC server: a registered stream with the ID.
            1 => {
                let id = rget(b, r, rec::ID);
                match self.streams.iter_mut().find(|s| s.id == id && s.state == 0) {
                    Some(s) => {
                        let head = read_lp(b, STA);
                        rset_lp(b, r, rec::NEXT, head);
                        write_lp(b, STA, r);
                        rset(b, r, rec::STATE, 1);
                        rset(b, r, rec::STREAM, s.key);
                        rset(b, r, rec::STREAM + 1, 0);
                        s.rec = Some(r);
                        s.state = 1;
                        if self.trace {
                            eprintln!("  sta: record {r:06x} connected to PC server {id}");
                        }
                        1
                    }
                    None => 2,
                }
            }
            // A listening record.
            2 => {
                let head = read_lp(b, STA);
                rset_lp(b, r, rec::NEXT, head);
                write_lp(b, STA, r);
                rset(b, r, rec::STATE, 0);
                rset(b, r, rec::STREAM, 0);
                rset(b, r, rec::STREAM + 1, 0);
                1
            }
            // Remove a record.
            3 => {
                let list = self.records(b);
                match list.iter().position(|&x| x & 0xff_ffff == r & 0xff_ffff) {
                    None => 2,
                    Some(i) => {
                        let next = rget_lp(b, r, rec::NEXT);
                        if i == 0 {
                            write_lp(b, STA, next);
                        } else {
                            rset_lp(b, list[i - 1], rec::NEXT, next);
                        }
                        if rget(b, r, rec::STATE) == 1 {
                            let key = rget(b, r, rec::STREAM);
                            if let Some(s) = self.streams.iter_mut().find(|s| s.key == key) {
                                s.state = 2;
                                s.rec = None;
                            }
                        }
                        flag_pc = true;
                        1
                    }
                }
            }
            _ => 2,
        };
        if self.trace {
            eprintln!("  sta: command {} record {r:06x} -> {status}", b.word(STA + 2));
        }
        b.set_word(STA + 5, status);
        flag_pc
    }

    /// Move data until nothing more can move; the PC programs run in
    /// between, as TCALLEE's thread and theirs would take turns.
    fn settle(&mut self, b: &mut Board, mut flag_pc: bool, mut flag_mesa: bool) -> bool {
        let mut irq = false;
        for _ in 0..10_000 {
            flag_mesa |= self.requests(b);
            if flag_pc {
                irq |= self.pass_pc(b);
            }
            if flag_mesa {
                irq |= self.pass_mesa(b);
            }
            if !self.run_clients() {
                break;
            }
            flag_pc = true;
            flag_mesa = false;
        }
        irq
    }

    /// The PC programs' requests: StrClose of finished streams (31:0876
    /// request 3).  True if records changed.
    fn requests(&mut self, b: &mut Board) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < self.streams.len() {
            let s = &self.streams[i];
            if !s.closing {
                i += 1;
                continue;
            }
            if s.state == 1 {
                let Some(r) = s.rec else {
                    // Mesa suspended: try again later.
                    i += 1;
                    continue;
                };
                rset(b, r, rec::STATE, 2);
                rset(b, r, rec::STREAM, 0);
                rset(b, r, rec::STREAM + 1, 0);
                changed = true;
            }
            if self.trace {
                eprintln!("  sta: PC stream {} closed", s.key);
            }
            self.streams.remove(i);
        }
        changed
    }

    fn find(&self, key: u16) -> Option<usize> {
        self.streams.iter().position(|s| s.key == key)
    }

    /// Each PC stream (31:0576).
    fn pass_pc(&mut self, b: &mut Board) -> bool {
        let mut irq = false;
        for i in 0..self.streams.len() {
            match self.streams[i].state {
                1 => {
                    let Some(r) = self.streams[i].rec else { continue };
                    if self.streams[i].io.busy() && rget(b, r, rec::TX_STATE) == 1 {
                        irq |= self.tx(b, i, r);
                    }
                    if matches!(self.streams[i].io.rx, Rx::Want) && rget(b, r, rec::RX_STATE) == 0 {
                        irq |= self.rx(b, i, r);
                    }
                }
                2 => {
                    let io = &mut self.streams[i].io;
                    if io.busy() {
                        io.closed = true;
                    }
                    if matches!(io.rx, Rx::Want) {
                        io.rx = Rx::Closed;
                    }
                }
                _ => {}
            }
        }
        irq
    }

    /// Each Mesa record (31:045c).
    fn pass_mesa(&mut self, b: &mut Board) -> bool {
        let mut irq = false;
        for r in self.records(b) {
            match rget(b, r, rec::STATE) {
                1 => {
                    let Some(i) = self.find(rget(b, r, rec::STREAM)) else { continue };
                    if rget(b, r, rec::RX_STATE) == 0 && matches!(self.streams[i].io.rx, Rx::Want) {
                        irq |= self.rx(b, i, r);
                    }
                    if rget(b, r, rec::TX_STATE) == 1 && self.streams[i].io.busy() {
                        irq |= self.tx(b, i, r);
                    }
                }
                2 => {
                    if rget(b, r, rec::RX_STATE) == 0 {
                        rset(b, r, rec::RX_STATE, 2);
                        irq = true;
                    }
                    if rget(b, r, rec::TX_STATE) == 1 {
                        rset(b, r, rec::TX_STATE, 2);
                        irq = true;
                    }
                }
                _ => {}
            }
        }
        irq
    }

    /// Mesa → PC (31:06c6).
    fn rx(&mut self, b: &mut Board, i: usize, r: Va) -> bool {
        let w4 = rget(b, r, rec::RX_SST);
        let n = (rget(b, r, rec::RX_COUNT) as usize).min(XFER);
        let data = vread(b, rget_lp(b, r, rec::RX_BUF), 0, n).unwrap_or_default();
        let t = Transfer { sst: (w4 >> 8) as u8, flags: w4 as u8, data };
        if self.trace {
            eprintln!("  sta: Mesa -> PC {} bytes sst {} flags {} {:02x?}", t.data.len(), t.sst, t.flags, &t.data[..t.data.len().min(24)]);
        }
        self.streams[i].io.rx = Rx::Full(t, 0);
        rset(b, r, rec::RX_SST, w4 & 0xff00);
        rset(b, r, rec::RX_COUNT, 0);
        rset(b, r, rec::RX_W6, 0);
        rset(b, r, rec::RX_STATE, 1);
        true
    }

    /// PC → Mesa (31:07a4).
    fn tx(&mut self, b: &mut Board, i: usize, r: Va) -> bool {
        let Some(t) = self.streams[i].io.ready.pop_front() else { return false };
        if self.trace {
            eprintln!("  sta: PC -> Mesa {} bytes sst {} flags {} {:02x?}", t.data.len(), t.sst, t.flags, &t.data[..t.data.len().min(24)]);
        }
        let buf = rget_lp(b, r, rec::TX_BUF);
        vwrite(b, buf, 0, &t.data);
        rset(b, r, rec::TX_SST, (t.sst as u16) << 8 | t.flags as u16);
        rset(b, r, rec::TX_COUNT, t.data.len() as u16);
        rset(b, r, rec::TX_OFFSET, 0);
        rset(b, r, rec::TX_STATE, 0);
        true
    }

    /// Run the PC programs; true if any did something.
    fn run_clients(&mut self) -> bool {
        let mut progress = false;
        let mut spawn = 0;
        for s in &mut self.streams {
            match &mut s.client {
                Client::BftListener => {
                    if s.state != 0 {
                        // STRACCEPT returned: start the next BFTMAIN, serve.
                        s.client = Client::Bft(Box::new(bft::Session::new(self.drives.clone(), self.trace)));
                        spawn += 1;
                        progress = true;
                    }
                }
                Client::Bft(sess) => {
                    if !s.closing {
                        progress |= sess.run(&mut s.io);
                        if sess.wants_close() {
                            s.closing = true;
                            progress = true;
                        }
                    }
                }
                #[cfg(test)]
                Client::None => {}
            }
        }
        for _ in 0..spawn {
            self.accept(bft::SERVER_ID, Client::BftListener);
        }
        progress
    }

    /// Close a stream from the PC end (tests: what STRDELETE ends with).
    #[cfg(test)]
    pub fn close(&mut self, key: u16) {
        if let Some(s) = self.streams.iter_mut().find(|s| s.key == key) {
            s.closing = true;
        }
    }

    /// Let the agent react to PC-side changes made outside `kick` (tests).
    #[cfg(test)]
    pub fn poke(&mut self, b: &mut Board) -> bool {
        if b.word(STA + 8) == 1 {
            return false;
        }
        self.settle(b, true, true)
    }
}
