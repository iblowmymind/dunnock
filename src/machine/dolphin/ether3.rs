//! The D0 3 Mb Ethernet controller and a Pup boot server on its wire.
//!
//! The board is full duplex and uses two microcode tasks: an output task
//! (unit 0, first on the controller address chain) and an input task
//! (unit 1).  The register map, state command bits and status bits come from
//! the microcode that drives the board (EtherBoot.mc in the boot EPROMs,
//! E3Load.mc in Initial, and Ether.mc in the Alto emulator):
//!
//! | task   | reg | read             | write        |
//! |--------|-----|------------------|--------------|
//! | either | 0   | device ID        | state        |
//! | input  | 1   | host number      |              |
//! | either | 2   | status           |              |
//! | input  | 3   | receive data     |              |
//! | output | 1   |                  | send data    |
//!
//! State word: 200 selects the input half (20 = enable, 40 = purge mode),
//! 100 selects the output half (2 = enable, 4 = OutputEOP, 1 = jam enable).
//! Status (left byte): 200 input collision (jam), 100 output data late,
//! 40 input data late, 20 output collision, 10 bad CRC, 4 output data fault,
//! 2 output parity, 1 incorrectly terminated packet; bits 8-9 hold the
//! count of reads made past the end of the received packet (so that the
//! microcode can account for a partially filled IOStore4).
//!
//! Input wakes its task when four words are buffered or the packet has
//! ended; IOAttn means the packet has ended and the buffer is empty.  The
//! last word of a received packet is the hardware CRC.  Output wakes its
//! task while there is room for two quadwords, and again once an OutputEOP
//! packet has gone; IOAttn on output signals an error.

use super::Controller;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

/// Word time on a 2.94 Mb/s Experimental Ethernet.
const WORD_NS: u64 = 5_440;
const FIFO: usize = 16;
/// Longest input wakeup hold-off when the task runs without reading.
const HOLD_NS: u64 = 5_000;

pub const ID_OUTPUT: u16 = 0o3000;
pub const ID_INPUT: u16 = 0o3400;

const ST_ICOLL: u16 = 0o100000;
const ST_IDL: u16 = 0o020000;

/// A 3 Mb Ethernet frame: `dst<<8 | src` first, then the type word and data.
pub type Frame = Vec<u16>;

/// A node on the emulated 3 Mb segment besides the D0.
pub trait Ether3Node: Send {
    /// A frame sent by the D0 at `now_ns`.
    fn receive(&mut self, frame: &[u16], now_ns: u64);
    /// A frame for the D0 that is ready by `now_ns`.
    fn poll(&mut self, now_ns: u64) -> Option<Frame>;
    fn next_event(&self) -> u64 {
        u64::MAX
    }
}

pub struct Ether3 {
    host: u8,
    node: Box<dyn Ether3Node>,
    status: u16,
    // Input half.
    in_enable: bool,
    rx_fifo: VecDeque<u16>,
    /// Words of the packet being received that are still on the wire.
    rx_wire: VecDeque<u16>,
    rx_next_word: u64,
    rx_overrun: bool,
    rx_ended: bool,
    excess: u16,
    /// Purge mode with no packet in progress: the next packet is thrown
    /// away (p2 a10a, p7); the boot EPROM and E3Load use this to skip the
    /// echo of their own request.
    purge: bool,
    /// Loopback and jam-enable bits of the input state (status bits 10, 1).
    in_state: u16,
    rx_queue: VecDeque<Frame>,
    // Output half.
    out_enable: bool,
    out_eop: bool,
    /// The OutputEOP state bit as last written (the state register is a
    /// latch: EDPackets StateTest writes 375 with Enable clear and reads
    /// back 75), cleared when the packet it ended has gone out.
    eop_bit: bool,
    /// Board time as of the last sync or tick.
    clock: u64,
    /// Input wakeup hold-off: from the time the input task is dispatched
    /// until it next reads the board or the processor switches to another
    /// task (or `in_hold`, a safety timeout).
    in_holding: bool,
    in_hold: u64,
    tx_fifo: VecDeque<u16>,
    tx_packet: Vec<u16>,
    tx_next_word: u64,
    tx_done: bool,
    now: u64,
}

impl Ether3 {
    pub fn new(host: u8, node: Box<dyn Ether3Node>) -> Ether3 {
        Ether3 {
            host,
            node,
            status: 0,
            in_enable: false,
            rx_fifo: VecDeque::new(),
            rx_wire: VecDeque::new(),
            rx_next_word: u64::MAX,
            rx_ended: false,
            rx_overrun: false,
            excess: 0,
            purge: false,
            in_state: 0,
            rx_queue: VecDeque::new(),
            out_enable: false,
            out_eop: false,
            eop_bit: false,
            clock: 0,
            in_holding: false,
            in_hold: 0,
            tx_fifo: VecDeque::new(),
            tx_packet: Vec::new(),
            tx_next_word: u64::MAX,
            tx_done: false,
            now: 0,
        }
    }

    fn input_state(&mut self, v: u16) {
        if std::env::var_os("D0ETHERLOG").is_some() {
            eprintln!("ether3 {}: input state {:o} (fifo {} wire {} ended {})", self.now, v, self.rx_fifo.len(), self.rx_wire.len(), self.rx_ended);
        }
        let in_progress = !self.rx_wire.is_empty() || !self.rx_fifo.is_empty();
        if v & 0o40 != 0 || v & 0o20 == 0 {
            // Purge mode (or disable) throws away the packet in progress;
            // purge with none in progress lasts until the next one ends.
            self.rx_fifo.clear();
            self.rx_wire.clear();
            self.rx_next_word = u64::MAX;
            // An end of packet still latched (rx_ended) ends it at once:
            // the boot EPROM rewrites purge+enable after each packet it takes.
            self.purge = v & 0o40 != 0 && !in_progress && !self.rx_ended;
        }
        let redundant = self.in_enable && v & 0o60 == 0o20;
        self.in_enable = v & 0o20 != 0;
        self.in_state = v & 0o11;
        if !redundant {
            // A repeated enable (220B, as Pilot's QueueInput may issue)
            // leaves the end-of-packet state of a received packet alone.
            self.rx_ended = false;
            self.excess = 0;
            self.status &= !0o124400;
        }
        self.start_receive();
    }

    fn output_state(&mut self, v: u16) {
        let enable = v & 2 != 0;
        if !enable {
            // A packet already marked OutputEOP still goes out.
            if !self.out_eop {
                self.tx_fifo.clear();
                self.tx_packet.clear();
                self.tx_next_word = u64::MAX;
            }
            self.tx_done = false;
            self.status &= !0o053000;
        } else if !self.out_enable {
            self.tx_done = false;
            self.status &= !0o053000;
        }
        self.out_enable = enable;
        self.eop_bit = v & 4 != 0;
        if enable && v & 4 != 0 && !self.out_eop {
            self.out_eop = true;
            if self.tx_next_word == u64::MAX {
                self.tx_next_word = self.now + WORD_NS;
            }
        }
    }

    fn start_receive(&mut self) {
        if self.in_enable && self.rx_wire.is_empty() && self.rx_fifo.is_empty() && !self.rx_ended {
            while self.purge {
                match self.rx_queue.pop_front() {
                    Some(_) => self.purge = false,
                    None => return,
                }
            }
            if let Some(f) = self.rx_queue.pop_front() {
                if std::env::var_os("D0ETHERLOG").is_some() {
                    let head: Vec<String> = f.iter().take(12).map(|w| format!("{w:o}")).collect();
                    eprintln!("ether3 {}: D0 receiving {} words: {}", self.now, f.len(), head.join(" "));
                }
                self.rx_wire.extend(f.iter().copied());
                // The last word is the sender's CRC-16 (F9401, p6/p11):
                // x^16+x^15+x^2+1, initial 0, msb first.  Nothing checks it.
                let mut crc: u16 = 0;
                for &w in f.iter() {
                    for b in (0..16).rev() {
                        let fb = ((crc >> 15) ^ (w >> b)) & 1;
                        crc = (crc << 1) ^ if fb != 0 { 0x8005 } else { 0 };
                    }
                }
                self.rx_wire.push_back(crc);
                self.rx_overrun = false;
                self.rx_next_word = self.now + WORD_NS;
            }
        }
    }

    fn step_receive(&mut self, now: u64) {
        while self.rx_next_word <= now {
            let t = self.rx_next_word;
            match self.rx_wire.pop_front() {
                Some(w) => {
                    if self.rx_fifo.len() >= FIFO || self.rx_overrun {
                        // OverRun inhibits the write pointer for the rest of
                        // the packet (p3 g7a/g7b), not just this word.
                        if std::env::var_os("D0ETHERLOG").is_some() && !self.rx_overrun {
                            eprintln!("ether3 {t}: input data late");
                        }
                        self.rx_overrun = true;
                        self.status |= ST_IDL;
                    } else {
                        self.rx_fifo.push_back(w);
                    }
                    if self.rx_wire.is_empty() {
                        self.rx_ended = true;
                        self.rx_next_word = u64::MAX;
                    } else {
                        self.rx_next_word = t + WORD_NS;
                    }
                }
                None => self.rx_next_word = u64::MAX,
            }
        }
    }

    fn step_transmit(&mut self, now: u64) {
        while self.tx_next_word <= now {
            let t = self.tx_next_word;
            match self.tx_fifo.pop_front() {
                Some(w) => {
                    self.tx_packet.push(w);
                    self.tx_next_word = t + WORD_NS;
                }
                None => {
                    if self.out_eop {
                        let pkt = std::mem::take(&mut self.tx_packet);
                        if !pkt.is_empty() {
                            self.node.receive(&pkt, t);
                            // The receiver listens to the transceiver, so the
                            // board hears its own packets (p15); Pilot's
                            // EthernetOneHeadD0 sets hearSelf and relies on it.
                            if self.rx_queue.len() < 64 {
                                self.rx_queue.push_back(pkt.into());
                            }
                        }
                        self.out_eop = false;
                        self.eop_bit = false;
                        self.tx_done = true;
                    } else if !self.tx_packet.is_empty() {
                        // The buffer ran dry in mid-packet: output data
                        // late (underrun) aborts the packet and raises
                        // IOAttn (EDPackets subtest 11B, UnBuzz).
                        if std::env::var_os("D0ETHERLOG").is_some() {
                            eprintln!("ether3 {t}: output underrun after {} words", self.tx_packet.len());
                        }
                        self.tx_packet.clear();
                        self.status |= 0o040000;
                    }
                    self.tx_next_word = u64::MAX;
                }
            }
        }
    }
}

impl Controller for Ether3 {
    fn units(&self) -> usize {
        2
    }

    fn id(&self, unit: usize) -> u16 {
        if unit == 0 {
            ID_OUTPUT
        } else {
            ID_INPUT
        }
    }

    fn input(&mut self, unit: usize, reg: u8) -> u16 {
        if unit == 1 {
            self.in_holding = false;
        }
        match (unit, reg & 3) {
            (_, 1) => self.host as u16,
            // Low byte: the state bits (p8): 40 purge, 20 input enabled, 10
            // loopback, 4 end of packet, 2 output enabled, 1 jam enable.
            (_, 2) => {
                self.status
                    | (self.excess & 3) << 6
                    | if self.purge { 0o40 } else { 0 }
                    | if self.in_enable { 0o20 } else { 0 }
                    | self.in_state
                    | if self.eop_bit { 0o4 } else { 0 }
                    | if self.out_enable { 0o2 } else { 0 }
            }
            (1, 3) => match self.rx_fifo.pop_front() {
                Some(w) => w,
                None => {
                    if std::env::var_os("D0ETHERLOG").is_some() {
                        eprintln!("ether3 {}: input read on empty buffer (ended {} wire {})", self.now, self.rx_ended, self.rx_wire.len());
                    }
                    if self.rx_ended {
                        self.excess = (self.excess + 1) & 3;
                    }
                    0
                }
            },
            _ => 0,
        }
    }

    fn output(&mut self, unit: usize, reg: u8, v: u16) {
        match (unit, reg & 3) {
            (_, 0) => {
                if std::env::var_os("D0ETHERLOG").is_some() {
                    eprintln!("ether3 {}: unit {unit} state <- {v:o}", self.now);
                }
                // A Rev O board acts on the half selected by the task.
                if unit == 1 && v & 0o200 != 0 {
                    self.input_state(v);
                }
                if unit == 0 && v & 0o100 != 0 {
                    self.output_state(v);
                }
                if unit == 0 && v & 0o200 != 0 {
                    self.input_state(v);
                }
                if v & 0o300 == 0 {
                    // General reset (LoadEOF stores 0 here).
                    self.reset();
                }
            }
            (0, 1) => {
                if !(self.out_enable && !self.out_eop && self.tx_fifo.len() < FIFO) && std::env::var_os("D0ETHERLOG").is_some() {
                    eprintln!("ether3 {}: output word {v:o} dropped (enable {} eop {} fifo {})", self.now, self.out_enable, self.out_eop, self.tx_fifo.len());
                }
                if self.out_enable && !self.out_eop && self.tx_fifo.len() < FIFO {
                    self.tx_fifo.push_back(v);
                    // Hardware starts at 12 words (p11 e8d/f7c) but also wakes
                    // the task at <= 11; without the wakeup hold-off timers
                    // (p13) the wakeup here is at <= 8, so start at 9, the
                    // first count at which the task is no longer woken (a
                    // 9-11 word packet would otherwise never get its
                    // end-of-packet).  Starting any earlier underruns a slow
                    // producer such as EDPackets' single-word tail.
                    if self.tx_next_word == u64::MAX && self.tx_fifo.len() > FIFO - 8 {
                        self.tx_next_word = self.now + WORD_NS;
                    }
                }
            }
            _ => {}
        }
    }

    fn io_fetch(&mut self, unit: usize, reg: u8, words: &[u16]) {
        for &w in words {
            self.output(unit, reg, w);
        }
    }

    fn io_store(&mut self, unit: usize, reg: u8, words: &mut [u16]) {
        for w in words.iter_mut() {
            *w = self.input(unit, reg);
        }
    }

    fn attn(&self, unit: usize) -> bool {
        if unit == 1 {
            self.rx_ended && self.rx_fifo.is_empty()
        } else {
            // Output IOAttn rises at the end of every packet and stays up
            // until output is reset (p11).
            self.status & 0o050000 != 0 || self.tx_done
        }
    }

    fn wakeup(&self, unit: usize) -> bool {
        if unit == 1 {
            // The processor samples wakeups an instruction or more ahead
            // of the IOStore4 that drains the buffer, so the board holds
            // its request off for a few cycles each time the task runs
            // (D0en hold-off timers): otherwise the task is dispatched
            // again on the request it is already serving and stores a
            // short quadword (EDPackets BadInCount).
            self.in_enable && !(self.in_holding && self.clock < self.in_hold) && (self.rx_fifo.len() >= 4 || self.rx_ended)
        } else {
            // A wakeup change reaches the processor at least three
            // instructions late (Hardware Manual 6.2, "Wakeup Latency"), so
            // the task, which does one IOFetch4 and Returns per wakeup
            // (Ether.mc eoQuad), may run once more after filling the
            // buffer: request only while two quadwords fit.
            self.out_enable && ((!self.out_eop && self.tx_fifo.len() <= FIFO - 8) || self.tx_done)
        }
    }

    fn reset(&mut self) {
        self.in_enable = false;
        self.out_enable = false;
        self.out_eop = false;
        self.eop_bit = false;
        self.rx_fifo.clear();
        self.rx_wire.clear();
        self.rx_ended = false;
        self.rx_next_word = u64::MAX;
        self.excess = 0;
        self.purge = false;
        self.in_state = 0;
        self.tx_fifo.clear();
        self.tx_packet.clear();
        self.tx_next_word = u64::MAX;
        self.tx_done = false;
        self.status = 0;
    }

    fn sync(&mut self, now: u64) {
        // Pending word times are all later than this (the backplane ticks
        // the board whenever one falls due), so this only brings the time
        // that new transfers are scheduled from up to date.
        self.now = now;
        self.clock = now;
    }

    fn task_run(&mut self, unit: usize) {
        if unit == 1 {
            self.in_holding = true;
            self.in_hold = self.clock + HOLD_NS;
        }
    }

    fn task_left(&mut self, unit: usize) {
        if unit == 1 {
            self.in_holding = false;
        }
    }

    fn tick(&mut self, now: u64) {
        self.now = now;
        self.clock = now;
        self.step_transmit(now);
        while let Some(f) = self.node.poll(now) {
            if self.rx_queue.len() < 64 {
                self.rx_queue.push_back(f);
            }
        }
        self.start_receive();
        self.step_receive(now);
        let _ = ST_ICOLL;
    }

    fn next_event(&self) -> u64 {
        let hold = if self.in_holding && self.in_hold > self.clock { self.in_hold } else { u64::MAX };
        hold.min(self.rx_next_word).min(self.tx_next_word).min(self.node.next_event()).min(if self.rx_queue.is_empty() { u64::MAX } else { self.now + WORD_NS })
    }
}

/// A machine's own File server folders from before the shared local
/// services (`<prefix>.file_share.<n>.name` and `.dir`, or the single
/// `<prefix>.file_server_dir`), for moving them to the shared ones.
pub fn legacy_share_rows(opts: &std::collections::BTreeMap<String, String>, prefix: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for n in 1.. {
        let name = opts.get(&format!("{prefix}.file_share.{n}.name"));
        let dir = opts.get(&format!("{prefix}.file_share.{n}.dir"));
        if name.is_none() && dir.is_none() {
            break;
        }
        rows.push((name.cloned().unwrap_or_default(), dir.cloned().unwrap_or_default()));
    }
    if rows.is_empty() {
        if let Some(d) = opts.get(&format!("{prefix}.file_server_dir")).filter(|d| !d.trim().is_empty()) {
            rows.push((super::pupftp::Share::default_name(std::path::Path::new(d.trim())), d.clone()));
        }
    }
    rows.retain(|(_, d)| !d.trim().is_empty());
    rows
}

/// The shares D0FTPDIR names, if it is set.
pub fn env_shares() -> Option<Vec<super::pupftp::Share>> {
    let v = std::env::var_os("D0FTPDIR")?;
    Some(std::env::split_paths(&v).filter_map(|p| super::pupftp::Share::parse(&p.to_string_lossy())).collect())
}

/// A Pup "MiscServices" boot server answering D0 microcode requests
/// (pupType 264b) with the boot file `BFI + 3000b`, sent as data packets of
/// 3N words (pupType 265b, PupID = 1,,packet number) and an empty end packet.
pub struct BootServer {
    pub host: u8,
    pub dir: PathBuf,
    overrides: BTreeMap<u16, crate::localnet::BootFile>,
    boot_store: Option<crate::localnet::store::FileStore>,
    /// Frames to send: time due, frame, and whether it is an EFTP packet
    /// to resend until acknowledged.
    pending: VecDeque<(u64, Frame, bool)>,
    pub log: Vec<String>,
    eftp: Option<Eftp>,
    /// The Pup FTP server, when a directory is shared.
    pub ftp: Option<super::pupftp::FtpServer>,
    grapevine: Option<crate::localnet::gv::Registration3>,
    /// Name the server answers to in name and address lookups.
    pub name: String,
    /// The Alto Ethernet boot loader (EtherBoot.asm, 254 words starting with
    /// its encapsulation), when the boot directory has one as
    /// `BreathOfLife`: broadcast as a Breath of Life packet every five
    /// seconds, as a Pup gateway's Breather does, for Altos (and Alto
    /// emulators) that were booted from the Ethernet.
    bol: Option<Vec<u16>>,
    bol_next: u64,
    /// The boot service is switched on: microcode and boot-file requests,
    /// the boot directory and Breath of Life are answered.  Off, the
    /// host can still serve FTP and Grapevine if enabled.
    pub boot: bool,
}

/// An EFTP transfer of a boot file in answer to a BootFileRequest (Pup type
/// 244b), as the Pilot germ makes for the boot file it should run.  The
/// server sends EFTPData (30b) packets of up to 512 bytes, each acknowledged
/// by an EFTPAck (31b) carrying the same sequence number in the Pup ID, and
/// finishes with EFTPEnd (32b); unacknowledged packets are resent.
struct Eftp {
    dst: u8,
    socket: [u16; 2],
    data: Vec<u16>,
    seq: u16,
    /// The end packet has been sent (and is what awaits an ack).
    ending: bool,
    tries: u32,
}

const PUP: u16 = 0o1000;
const MICROCODE_REQUEST: u16 = 0o264;
const MICROCODE_ANSWER: u16 = 0o265;
const BOOT_FILE_REQUEST: u16 = 0o244;
const EFTP_DATA: u16 = 0o30;
const EFTP_ACK: u16 = 0o31;
const EFTP_END: u16 = 0o32;
/// The server's socket for EFTP boot transfers.
const EFTP_SOCKET: u16 = 0o1234;
/// Words of file data per EFTP packet (512 bytes).
const EFTP_CHUNK: usize = 256;
/// How long the server takes to answer an acknowledgement.  A real server
/// (an Alto or IFS) took milliseconds, and the germ arms its receiver only
/// after its own packet has gone, so an instant answer would be missed.
const EFTP_TURNAROUND_NS: u64 = 10_000_000;
/// Retransmission interval for unacknowledged EFTP packets.
const EFTP_RETRY_NS: u64 = 1_000_000_000;
const MISC_SOCKET: u16 = 4;
/// Gateway information socket, and the Pup network number of the wire.
const GATEWAY_SOCKET: u16 = 2;
const PUP_NET: u16 = 1;
/// 3 Mb Ethernet type of a Breath of Life packet.
const BREATH_OF_LIFE: u16 = 0o602;
/// Interval between Breath of Life packets.
const BOL_PERIOD_NS: u64 = 5_000_000_000;
/// 3 Mb Ethernet type of Xerox Network Systems (Internet Datagram Protocol)
/// packets, which Pilot 11 and later use beside Pup.
const NS: u16 = 0o3000;
const IDP_PEX: u16 = 4;
/// The packet type Pilot 10 (Othello 10.0) gives its time requests: a
/// Packet Exchange of client type 1 with no request body, from before
/// the Packet Exchange type was fixed at 4.  The answer carries
/// TimeServerFormatOld.TimeFormat (cyan PupGateway sources).
const IDP_OLD_PEX: u16 = 0o173;
const NS_TIME_SOCKET: u16 = 8;
/// Routing Information Protocol: IDP packet type 1 to socket 1.  Pilot
/// broadcasts a request at start-up to learn its network's number and
/// waits (the hourglass) until a router answers.
const IDP_RIP: u16 = 1;
const NS_RIP_SOCKET: u16 = 1;
const RIP_REQUEST: u16 = 1;
const RIP_RESPONSE: u16 = 2;
/// The emulated Ethernet's NS network number (32 bits).
const NS_NET: [u16; 2] = [0, 0o1];
const PEX_CLIENT_TIME: u16 = 1;
/// The server's 48-bit NS host number (a made-up processor ID).
const NS_HOST: [u16; 3] = [0x0000, 0xaa00, 0x0001];
/// Seconds from 1 January 1901 (the NS and Pilot epoch) to 1 January 1970.
const EPOCH_1901_TO_1970: u64 = 2_177_452_800;

/// The 14610 days (40 years, ten leap days) from 1986 to 2026: the
/// emulated network's clock runs this far behind the host's, keeping the
/// month, day and time of day.
const PERIOD_SHIFT_SECS: u64 = 14_610 * 86_400;

/// Unix time as this emulated network's time servers give it: the host's
/// clock moved back 40 years. Pilot's universal IDs carry the seconds
/// since 1 January 1968 as their sequence, and a Dolphin's packed page
/// label keeps only bit 2 of the three high bits of it (RDC.PackedLabel:
/// sequence0Bit2, sequence0Bits3Thru15), so a volume made after 2001 gets
/// labels that no longer match its root page's ID and cannot be asserted.
pub fn period_unix_time() -> u64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    unix.saturating_sub(PERIOD_SHIFT_SECS)
}
const BFI_OFFSET: u16 = 0o3000;
/// Words of file data per answer packet (3N for the EPROM loader).
const CHUNK: usize = 3 * 84;

impl BootServer {
    pub fn new(host: u8, dir: PathBuf) -> BootServer {
        let bol = dir.is_dir().then(|| std::fs::read(dir.join("BreathOfLife")).ok()).flatten().map(|b| b.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect());
        BootServer {
            host, dir, overrides: BTreeMap::new(), boot_store: None,
            pending: VecDeque::new(), log: Vec::new(), eftp: None, ftp: None, grapevine: None,
            name: "Dunnock".into(), bol, bol_next: BOL_PERIOD_NS, boot: true,
        }
    }

    /// All three 3 Mb machines expose the same optional services. D0FTPDIR
    /// can supply folders independently for the hardware test harness.
    pub fn for_machine(cfg: &crate::config::Config, dir: PathBuf) -> Self {
        let services = crate::localnet::services::Services::for_machine(cfg);
        let files = env_shares().unwrap_or_else(|| {
            services.shares.iter().filter(|_| services.file_server)
                .map(|s| super::pupftp::Share { name: s.volume.clone(), dir: s.dir.clone() })
                .collect()
        });
        let mut server = Self::configured(1, dir, services.pup_boot, files);
        if services.grapevine {
            server.grapevine = Some(crate::localnet::gv::Registration3::new(PUP_NET as u8, server.host, &services));
        }
        if server.boot {
            server.configure_boot_files(services);
        }
        server
    }

    fn configure_boot_files(&mut self, services: crate::localnet::services::Services) {
        use crate::localnet::{store::FileStore, BootFile};
        for file in services.boot_files {
            if !file.xns {
                if let Ok(number) = u16::try_from(file.number) {
                    self.overrides.entry(number).or_insert(file);
                }
            }
        }
        let store = FileStore::new(services.boot_shares);
        if self.boot && self.bol.is_none() {
            let source = "[Indigo]<PupGateway>Calaveras>Private>EtherBoot.mesa";
            self.bol = BootFile::resolve(source, &store)
                .and_then(|path| std::fs::read(path).ok())
                .and_then(|bytes| Self::ether_boot(&bytes));
        }
        self.boot_store = Some(store);
    }

    /// EtherBoot.mesa's bootLoaderProgram is an octal array with a
    /// commented address before each word. Check every address so an
    /// incomplete source cannot put a truncated loader on the wire.
    fn ether_boot(bytes: &[u8]) -> Option<Vec<u16>> {
        let mut packet = Vec::new();
        let text = String::from_utf8_lossy(bytes);
        for line in text.split(['\r', '\n']) {
            let Some((address, data)) = line.trim().strip_prefix("--").and_then(|s| s.split_once("--")) else { continue };
            let Ok(index) = usize::from_str_radix(address.trim(), 8) else { continue };
            if index != 0o31 + packet.len() {
                return None;
            }
            let (word, _) = data.trim().split_once('B')?;
            packet.push(u16::from_str_radix(word, 8).ok()?);
        }
        (packet.len() == 0o426 - 0o31 + 1 && packet.starts_with(&[0, 0o602])).then_some(packet)
    }

    /// The built-in Pup host as configured: the boot service if `boot`,
    /// the Pup FTP server sharing `files` if given.  With neither, the
    /// host answers nothing, as on a wire with no servers.
    pub fn configured(host: u8, dir: PathBuf, boot: bool, files: Vec<super::pupftp::Share>) -> BootServer {
        let mut s = BootServer::new(host, dir);
        s.boot = boot;
        if !boot {
            s.bol = None;
        }
        if !files.is_empty() {
            s = s.with_files(files);
        }
        s
    }

    /// Whether the host answers anything at all.
    fn on(&self) -> bool {
        self.boot || self.ftp.is_some() || self.grapevine.is_some()
    }

    /// The Breath of Life packet: broadcast, from this host, of type 602b,
    /// carrying the loader after its own two encapsulation words, 256 words
    /// in all.
    fn breath_of_life(&self, loader: &[u16]) -> Frame {
        let mut f = vec![self.host as u16, BREATH_OF_LIFE];
        f.extend_from_slice(&loader[2.min(loader.len())..]);
        f.resize(256, 0);
        f
    }

    /// Publish `shares` through the Pup FTP server.
    pub fn with_files(mut self, shares: Vec<super::pupftp::Share>) -> BootServer {
        self.ftp = Some(super::pupftp::FtpServer::new(self.host, shares));
        self
    }

    /// Answer Miscellaneous Services requests (socket 4) other than boot:
    /// name lookup (220b: every name is this host, since it is the only
    /// server on the wire), address lookup (223b) and the new-standard Alto
    /// time (206b).  Returns true if the Pup was one of these.
    fn misc_receive(&mut self, frame: &[u16], now: u64) -> bool {
        let ptype = frame[3] & 0xff;
        if frame[8] != MISC_SOCKET || frame[7] != 0 || !matches!(ptype, 0o206 | 0o220 | 0o223 | 0o257) || (ptype == 0o257 && !self.boot) {
            return false;
        }
        let from = frame[0] as u8;
        let socket = [frame[10], frame[11]];
        let id = [frame[4], frame[5]];
        let n = (frame[2] as usize).saturating_sub(22);
        let bytes: Vec<u8> = (0..n).map(|k| if k % 2 == 0 { (frame[12 + k / 2] >> 8) as u8 } else { frame[12 + k / 2] as u8 }).collect();
        let words = |b: &[u8]| -> Vec<u16> { b.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect() };
        let (rtype, data, len) = match ptype {
            0o220 => {
                let name = String::from_utf8_lossy(&bytes).into_owned();
                self.log.push(format!("name lookup {name:?} from {from:o}"));
                if self.grapevine.is_some() && name.eq_ignore_ascii_case("GrapevineRServer") {
                    (0o221, vec![PUP_NET << 8 | self.host as u16, 0, crate::localnet::gv::ENQUIRY as u16], 6)
                } else {
                    (0o221, vec![self.host as u16, 0, 0], 6)
                }
            }
            0o257 => {
                // A directory longer than one Pup goes out as several
                // replies, 5 ms apart; the NetExec takes every reply that
                // comes while it listens.
                let packets = self.boot_directory();
                self.log.push(format!("boot directory request from {from:o}: {} packets", packets.len()));
                for (k, data) in packets.into_iter().enumerate() {
                    let mut f = self.pup(from, socket, MISC_SOCKET, 0o260, id, &data);
                    f[2] = (data.len() * 2 + 22) as u16;
                    self.pending.push_back((now + 2_000_000 + k as u64 * 5_000_000, f, false));
                }
                return true;
            }
            0o223 => {
                if bytes.len() >= 2 && bytes[1] == self.host {
                    let b = self.name.clone().into_bytes();
                    (0o224, words(&b), b.len())
                } else {
                    let b = b"Unknown address".to_vec();
                    (0o222, words(&b), b.len())
                }
            }
            _ => {
                let unix = period_unix_time();
                let t = unix + EPOCH_1901_TO_1970;
                (0o207, vec![(t >> 16) as u16, t as u16, 0, 366, 366], 10)
            }
        };
        let mut f = self.pup(from, socket, MISC_SOCKET, rtype, id, &data);
        f[2] = (len + 22) as u16;
        self.pending.push_back((now + 2_000_000, f, false));
        true
    }

    /// Answer a Gateway Information Request (200b to socket 2), as a Pup
    /// gateway does: the reply (201b) comes from this network's number, which
    /// is how a host learns its Pup network (Cedar's FindPupAddress, MP 861),
    /// and carries the routing table: one entry per network, of target net,
    /// gateway net, gateway host and hop count (Pup Gateway Information
    /// Protocol).  The emulated wire is the only network.
    fn gateway_receive(&mut self, frame: &[u16], now: u64) -> bool {
        if frame[3] & 0xff != 0o200 || frame[7] != 0 || frame[8] != GATEWAY_SOCKET {
            return false;
        }
        let from = frame[0] as u8;
        let socket = [frame[10], frame[11]];
        let id = [frame[4], frame[5]];
        let entry = [PUP_NET << 8 | PUP_NET, (self.host as u16) << 8];
        let mut f = self.pup(from, socket, GATEWAY_SOCKET, 0o201, id, &entry);
        // Addressed as the request was (net 0: the requester does not know
        // its network yet); the source port names this network.
        f[9] = PUP_NET << 8 | self.host as u16;
        self.log.push(format!("gateway information request from {from:o}"));
        self.pending.push_back((now + 2_000_000, f, false));
        true
    }

    /// The boot file directory (BootDirReply, 260b): for each boot file
    /// this server has, its number, creation date (Alto time, seconds since
    /// 1901) and name as a BCPL string, padded to a word.  The names come
    /// from a `BootDirectory` file in the boot directory, in the format of
    /// [Indigo]<Portola>BootDirectory.txt: lines of an octal boot file
    /// number and a name, `;` and `--` starting comments.  Split into
    /// packets of at most 532 bytes of data.
    fn boot_directory(&self) -> Vec<Vec<u16>> {
        let mut packets = Vec::new();
        let mut out = Vec::new();
        let text = if self.dir.is_dir() {
            std::fs::read_to_string(self.dir.join("BootDirectory")).unwrap_or_default()
        } else {
            String::new()
        };
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.split(';').next().unwrap_or("").split("--").next().unwrap_or("");
            let mut it = line.split_whitespace();
            let (Some(n), Some(name)) = (it.next(), it.next()) else { continue };
            let Ok(bfn) = u16::from_str_radix(n, 8) else { continue };
            if !self.overrides.contains_key(&bfn) {
                entries.push((bfn, name));
            }
        }
        for (&bfn, file) in &self.overrides {
            let leaf = file.file.rsplit(['>', '/', '\\']).next().unwrap_or_default();
            let name = leaf.split('!').next().unwrap_or_default();
            // CedarNetExec's name would also match its "Cedar" command.
            let name = if bfn == 0o200 && name.eq_ignore_ascii_case("CedarNetExec.boot") { "NetCedar.boot" } else { name };
            entries.push((bfn, name));
        }
        for (bfn, name) in entries {
            let Some(meta) = self.path(bfn).and_then(|p| std::fs::metadata(p).ok()) else { continue };
            let name = name.as_bytes();
            let record = 3 + 1 + name.len() / 2;
            if name.len() > 255 {
                continue;
            }
            if (out.len() + record) * 2 > 532 {
                packets.push(std::mem::take(&mut out));
            }
            let unix = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            // Mirrored archive dates are already in the guest's era.
            let t = if unix < PERIOD_SHIFT_SECS { unix } else { unix - PERIOD_SHIFT_SECS } + EPOCH_1901_TO_1970;
            out.extend_from_slice(&[bfn, (t >> 16) as u16, t as u16]);
            let mut b = vec![name.len() as u8];
            b.extend_from_slice(name);
            if b.len() % 2 == 1 {
                b.push(0);
            }
            out.extend(b.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])));
        }
        packets.push(out);
        packets
    }

    /// Boot file `bfn` (octal): `<bfn>.eb` (microcode and Pilot boot files
    /// in Ethernet format) or `<bfn>.boot` (an Alto boot file, sent as is).
    fn path(&self, bfn: u16) -> Option<std::path::PathBuf> {
        if let Some(file) = self.overrides.get(&bfn) {
            return file.path(self.boot_store.as_ref()?);
        }
        if self.dir.as_os_str().is_empty() {
            return None;
        }
        ["eb", "boot"].iter().map(|x| self.dir.join(format!("{bfn:o}.{x}"))).find(|p| p.is_file())
    }

    fn file(&self, bfn: u16) -> Option<Vec<u16>> {
        let b = std::fs::read(self.path(bfn)?).ok()?;
        Some(b.chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect())
    }

    /// A Pup from this host's `src_socket` to `dst`'s `socket`.
    fn pup(&self, dst: u8, socket: [u16; 2], src_socket: u16, ptype: u16, id: [u16; 2], data: &[u16]) -> Frame {
        let mut f = vec![(dst as u16) << 8 | self.host as u16, PUP];
        f.push(((data.len() * 2) as u16) + 0o26);
        f.push(ptype);
        f.extend_from_slice(&id);
        f.push(dst as u16);
        f.extend_from_slice(&socket);
        f.push(self.host as u16);
        f.push(0);
        f.push(src_socket);
        f.extend_from_slice(data);
        f.push(0xffff);
        f
    }

    /// Answer an NS Time Protocol request (Packet Exchange to socket 8) with
    /// the host's clock, so Pilot need not ask for the date and time.
    /// IDP layout after the 3 Mb header: checksum, length (bytes), transport
    /// control/packet type, destination net (2) host (3) socket, source net
    /// (2) host (3) socket; PEX adds ID (2) and client type.
    fn ns_receive(&mut self, frame: &[u16], now: u64) {
        let dst = (frame[0] >> 8) as u8;
        if dst != 0 && dst != self.host {
            return;
        }
        let words = frame.len().min(2 + frame[3] as usize / 2);
        let f = &frame[..words];
        let ptype = f[4] & 0xff;
        if f.len() >= 18 && ptype == IDP_RIP && f[10] == NS_RIP_SOCKET && f[17] == RIP_REQUEST {
            // Answer as the network's router: the local net is one hop away.
            let from = frame[0] as u8;
            let mut r = vec![(from as u16) << 8 | self.host as u16, NS, 0xffff, 0, IDP_RIP];
            r.extend_from_slice(&NS_NET);
            r.extend_from_slice(&f[13..17]); // requester's host and socket
            r.extend_from_slice(&NS_NET);
            r.extend_from_slice(&NS_HOST);
            r.push(NS_RIP_SOCKET);
            r.extend_from_slice(&[RIP_RESPONSE, NS_NET[0], NS_NET[1], 1]);
            r[3] = ((r.len() - 2) * 2) as u16;
            self.log.push(format!("routing request from {from:o}"));
            self.pending.push_back((now + 2_000_000, r, false));
            return;
        }
        if f.len() < 20 || !matches!(ptype, IDP_PEX | IDP_OLD_PEX) || f[10] != NS_TIME_SOCKET {
            return;
        }
        // Client type Time; Time Protocol version 2, request (1), or the
        // old exchange's bare client type.
        let old = ptype == IDP_OLD_PEX && f[19] == PEX_CLIENT_TIME;
        if !old && (f.len() < 22 || f[19] != PEX_CLIENT_TIME || f[20] != 2 || f[21] != 1) {
            return;
        }
        let unix = period_unix_time();
        let t = unix + EPOCH_1901_TO_1970;
        let from = frame[0] as u8;
        let mut r = vec![(from as u16) << 8 | self.host as u16, NS, 0xffff, 0, ptype];
        r.extend_from_slice(&f[11..17]); // requester's net, host, socket
        r.extend_from_slice(&f[5..7]); // the net it addressed
        r.extend_from_slice(&NS_HOST);
        r.push(NS_TIME_SOCKET);
        // The old exchange's third word is request (1) / response (2).
        r.extend_from_slice(&[f[17], f[18], if old { 2 } else { PEX_CLIENT_TIME }]);
        if old {
            // TimeServerFormatOld (PupGateway, 1982): time, then zone
            // (west, hours 0, minutes 0), DST start and end (none), three
            // spare words.
            r.extend_from_slice(&[(t >> 16) as u16, t as u16, 0, 0, 0, 0, 0, 0]);
        } else {
            // Version 2, response; time; zone west 0:00; no daylight
            // saving; tolerance 10 ms.
            r.extend_from_slice(&[2, 2, (t >> 16) as u16, t as u16, 0, 0, 0, 0, 0, 1, 0, 10]);
        }
        r[3] = ((r.len() - 2) * 2) as u16;
        self.log.push(format!("time request from {from:o}"));
        self.pending.push_back((now + 2_000_000, r, false));
    }

    /// Queue the EFTP packet the transfer is waiting to have acknowledged.
    fn eftp_send(&mut self, now: u64) {
        let Some(e) = &self.eftp else { return };
        let off = e.seq as usize * EFTP_CHUNK;
        let f = if off < e.data.len() {
            let end = (off + EFTP_CHUNK).min(e.data.len());
            self.pup(e.dst, e.socket, EFTP_SOCKET, EFTP_DATA, [0, e.seq], &e.data[off..end])
        } else {
            self.pup(e.dst, e.socket, EFTP_SOCKET, EFTP_END, [0, e.seq], &[])
        };
        let ending = off >= e.data.len();
        let e = self.eftp.as_mut().unwrap();
        e.ending = ending;
        e.tries = 0;
        self.pending.retain(|p| !p.2);
        self.pending.push_back((now + EFTP_TURNAROUND_NS, f, true));
    }

    fn eftp_receive(&mut self, frame: &[u16], now: u64) {
        let ptype = frame[3] & 0xff;
        let from = frame[0] as u8;
        if ptype == BOOT_FILE_REQUEST {
            let bfn = frame[5];
            let socket = [frame[10], frame[11]];
            let Some(words) = self.file(bfn) else {
                self.log.push(format!("boot file request for {bfn:o} from {from:o}: no such file"));
                return;
            };
            // A repeated request restarts a transfer to the same requester.
            self.log.push(format!("boot file request for {bfn:o} from {from:o}: {} words", words.len()));
            self.eftp = Some(Eftp { dst: from, socket, data: words, seq: 0, ending: false, tries: 0 });
            self.eftp_send(now);
            return;
        }
        let Some(e) = &mut self.eftp else { return };
        if from != e.dst || frame[7..9] != [0, EFTP_SOCKET] || frame[5] != e.seq {
            return;
        }
        if ptype == EFTP_ACK {
            if e.ending {
                self.log.push(format!("boot file sent to {from:o}"));
                self.eftp = None;
                self.pending.retain(|p| !p.2);
            } else {
                e.seq += 1;
                self.eftp_send(now);
            }
        }
    }

    fn answer(&self, dst: u8, socket: [u16; 2], id: u16, seq: u16, data: &[u16]) -> Frame {
        let mut f = vec![(dst as u16) << 8 | self.host as u16, PUP];
        f.push(((data.len() * 2) as u16) + 0o26);
        f.push(MICROCODE_ANSWER);
        f.push(id);
        f.push(seq);
        f.push(dst as u16);
        f.push(socket[0]);
        f.push(socket[1]);
        f.push(self.host as u16);
        f.push(0);
        f.push(MISC_SOCKET);
        f.extend_from_slice(data);
        f.push(0xffff);
        f
    }
}

impl Ether3Node for BootServer {
    fn receive(&mut self, frame: &[u16], now: u64) {
        if std::env::var_os("D0ETHERLOG").is_some() {
            let head: Vec<String> = frame.iter().take(40).map(|w| format!("{w:o}")).collect();
            eprintln!("ether3 {now}: D0 sent {} words: {}", frame.len(), head.join(" "));
        }
        if !self.on() {
            return;
        }
        if frame.len() >= 17 && frame[1] == NS {
            self.ns_receive(frame, now);
            return;
        }
        if frame.len() < 13 || frame[1] != PUP {
            return;
        }
        let dst = (frame[0] >> 8) as u8;
        if dst != 0 && dst != self.host {
            return;
        }
        if self.grapevine.as_ref().is_some_and(|gv| gv.receive(frame)) {
            return;
        }
        if let Some(ftp) = &mut self.ftp {
            if dst == self.host && ftp.receive(frame, now) {
                return;
            }
        }
        if self.misc_receive(frame, now) || self.gateway_receive(frame, now) {
            return;
        }
        if !self.boot {
            return;
        }
        if frame[3] & 0xff != MICROCODE_REQUEST {
            self.eftp_receive(frame, now);
            return;
        }
        let from = frame[0] as u8;
        let id = frame[4];
        let bfi = frame[5];
        let socket = [frame[10], frame[11]];
        let bfn = bfi.wrapping_add(BFI_OFFSET);
        let Some(words) = self.file(bfn) else {
            self.log.push(format!("request for {bfn:o} from {from:o}: no such file"));
            return;
        };
        self.log.push(format!("request for {bfn:o} from {from:o}: {} words", words.len()));
        self.pending.clear();
        let body = &words[words.len().min(256)..];
        let mut t = now + 1_000_000;
        for (k, c) in body.chunks(CHUNK).enumerate() {
            self.pending.push_back((t, self.answer(from, socket, id, k as u16, c), false));
            t += (c.len() as u64 + 20) * WORD_NS + 2_000_000;
        }
        let n = body.len().div_ceil(CHUNK) as u16;
        self.pending.push_back((t, self.answer(from, socket, id, n, &[]), false));
    }

    fn poll(&mut self, now: u64) -> Option<Frame> {
        if !self.log.is_empty() && std::env::var_os("D0FTPLOG").is_some() {
            for l in self.log.drain(..) {
                eprintln!("{now}: {l}");
            }
        }
        if let Some(f) = self.grapevine.as_mut().and_then(|gv| gv.poll(now)) {
            return Some(f);
        }
        if let Some(f) = self.ftp.as_mut().and_then(|s| s.poll(now)) {
            return Some(f);
        }
        if now >= self.bol_next {
            if let Some(loader) = &self.bol {
                self.bol_next = now + BOL_PERIOD_NS;
                if self.eftp.is_none() {
                    return Some(self.breath_of_life(loader));
                }
            }
        }
        if self.pending.front().is_some_and(|p| p.0 <= now) {
            let (_, f, eftp) = self.pending.pop_front().unwrap();
            if let (true, Some(e)) = (eftp, &mut self.eftp) {
                // Keep a copy to resend if no acknowledgement comes.
                e.tries += 1;
                if e.tries <= 20 {
                    self.pending.push_back((now + EFTP_RETRY_NS, f.clone(), true));
                } else {
                    self.log.push("boot file transfer abandoned".into());
                    self.eftp = None;
                }
            }
            Some(f)
        } else {
            None
        }
    }

    fn next_event(&self) -> u64 {
        let bol = if self.bol.is_some() { self.bol_next } else { u64::MAX };
        let gv = self.grapevine.as_ref().map_or(u64::MAX, |s| s.next_poll);
        let ftp = self.ftp.as_ref().map_or(u64::MAX, |s| s.next_event());
        self.pending.front().map_or(u64::MAX, |p| p.0).min(ftp).min(gv).min(bol)
    }
}

#[cfg(test)]
mod boot_tests {
    use super::*;
    use crate::config::{Config, NetInterface};

    #[test]
    fn pup_overrides_coexist_with_folder_files_and_resolve_versions() {
        let dir = std::env::temp_dir().join(format!("dunnock-boot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("BootDirectory"), "10 NetExec.boot\n200 Old.boot\n").unwrap();
        std::fs::write(dir.join("10.boot"), [1, 2]).unwrap();
        std::fs::write(dir.join("200.boot"), [3, 4]).unwrap();
        std::fs::write(dir.join("New.boot!1"), [5, 6]).unwrap();
        std::fs::write(dir.join("New.boot!2"), [7, 8]).unwrap();
        let mut cfg = Config { net_interface: NetInterface::Local, ..Config::default() };
        cfg.options.insert("localnet.file_share.1.name".into(), "TEST".into());
        cfg.options.insert("localnet.file_share.1.dir".into(), dir.display().to_string());
        crate::localnet::services::set_boot_rows(&mut cfg.options, &[
            "pup 200 [Cyan]<TEST>New.boot".into(),
            "xns 10 missing".into(),
            format!("pup 201 {}", dir.join("New.boot!1").display()),
        ]);
        cfg.options.insert("localnet.pup_boot".into(), "true".into());
        let server = BootServer::for_machine(&cfg, dir.clone());
        assert_eq!(server.file(0o10), Some(vec![0x0102]));
        assert_eq!(server.file(0o200), Some(vec![0x0708]));
        assert_eq!(server.file(0o201), Some(vec![0x0506]));
        let names: Vec<_> = server.boot_directory().into_iter().flatten().flat_map(u16::to_be_bytes).collect();
        let names = String::from_utf8_lossy(&names);
        assert!(names.contains("NetExec.boot"));
        assert!(names.contains("New.boot"));
        assert!(!names.contains("Old.boot") && !names.contains("!1"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
