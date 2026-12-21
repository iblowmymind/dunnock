//! The D0 3 Mb Ethernet controller, and what is on its wire.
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
use std::collections::VecDeque;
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
    /// Plug the wire into `node` in place of the one it was on.
    pub fn set_node(&mut self, node: Box<dyn Ether3Node>) {
        self.node = node;
    }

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
                                self.rx_queue.push_back(pkt);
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
    fn as_ether3(&mut self) -> Option<&mut Ether3> {
        Some(self)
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

/// The 3 Mb host number of the machine `cfg` describes: the low byte of its
/// host ID, but 100 for 0 (broadcast), 1 (the built-in server) and 377.
pub fn machine_host(cfg: &crate::config::Config) -> u8 {
    match (cfg.host_id & 0o377) as u8 {
        0 | 0o1 | 0o377 => 0o100,
        h => h,
    }
}

/// What is on the other end of the machine's 3 Mb wire, as `cfg` sets
/// it: a host Ethernet adapter, carrying it as ContrAlto does; the Pup
/// services and boot server of the Drongo server on the machine's prefix;
/// or nothing.
pub fn node_for(cfg: &crate::config::Config) -> Box<dyn Ether3Node> {
    match cfg.net_interface {
        crate::config::NetInterface::Pcap => match crate::host::net::ether3::HostEther3::open(&cfg.pcap_device, machine_host(cfg)) {
            Ok(n) => Box::new(n),
            Err(e) => {
                eprintln!("dunnock: cannot open network adapter {}: {e}; network disabled", cfg.pcap_device);
                Box::new(Quiet)
            }
        },
        crate::config::NetInterface::Local => Box::new(Drongo::new(crate::localnet::run::pup3_for(cfg))),
        crate::config::NetInterface::NetHub => {
            let host = machine_host(cfg);
            let link = crate::host::net::open_link(&cfg.network_spec(), crate::host::net::ether3::mac(host));
            Box::new(crate::host::net::ether3::HostEther3::new(host, link))
        }
        crate::config::NetInterface::None => Box::new(Quiet),
    }
}

/// A wire with nothing else on it.
pub struct Quiet;

impl Ether3Node for Quiet {
    fn receive(&mut self, _frame: &[u16], _now_ns: u64) {}
    fn poll(&mut self, _now_ns: u64) -> Option<Frame> {
        None
    }
}

/// Drongo's Pup services on the wire: FTP, Leaf, LookupFile, Grapevine,
/// name, time, gateway, and its 3 Mb boot server (microcode, EFTP boot
/// files, BootDirectory, Breath of Life).
impl Ether3Node for drongo::Pup3 {
    fn receive(&mut self, frame: &[u16], now_ns: u64) {
        if std::env::var_os("D0ETHERLOG").is_some() {
            let head: Vec<String> = frame.iter().take(40).map(|w| format!("{w:o}")).collect();
            eprintln!("ether3 {now_ns}: D0 sent {} words: {}", frame.len(), head.join(" "));
        }
        match frame.get(1) {
            Some(&NS) if frame.len() >= 17 => drop(self.receive_ns(frame, now_ns)),
            Some(&PUP) if frame.len() >= 13 => drop(self.receive(frame, now_ns)),
            _ => {}
        }
    }
    fn poll(&mut self, now_ns: u64) -> Option<Frame> {
        if let Some(boot) = self.boot.as_mut().filter(|_| std::env::var_os("D0FTPLOG").is_some()) {
            for l in boot.log.drain(..) {
                eprintln!("{now_ns}: {l}");
            }
        }
        drongo::Pup3::poll(self, now_ns)
    }
    fn next_event(&self) -> u64 {
        drongo::Pup3::next_event(self)
    }
}

/// How often `Drongo` checks whether its server thread has finished starting
/// (in emulated time), so Alto/Dolphin/Dorado controllers keep polling
/// instead of parking at `u64::MAX`.
const DRONGO_WAIT_POLL_NS: u64 = 100_000;

/// The Drongo server's Pup services, once it is up.
pub struct Drongo {
    pending: crate::localnet::run::Pending<drongo::Pup3>,
    now: u64,
    /// Frames transmitted by the machine while the server was still starting;
    /// replayed as soon as `Pup3` is ready so power-on boot requests are not lost.
    queued: VecDeque<(Frame, u64)>,
}

impl Drongo {
    fn new(pending: crate::localnet::run::Pending<drongo::Pup3>) -> Self {
        Self { pending, now: 0, queued: VecDeque::new() }
    }

    fn ready_mut(&mut self) -> Option<&mut drongo::Pup3> {
        let p = self.pending.get()?;
        while let Some((frame, at)) = self.queued.pop_front() {
            Ether3Node::receive(p, &frame, at.max(self.now));
        }
        Some(p)
    }
}

impl Ether3Node for Drongo {
    fn receive(&mut self, frame: &[u16], now_ns: u64) {
        self.now = self.now.max(now_ns);
        if let Some(p) = self.ready_mut() {
            Ether3Node::receive(p, frame, now_ns);
        } else if self.pending.failure().is_none() {
            if self.queued.len() >= 16 {
                self.queued.pop_front();
            }
            self.queued.push_back((frame.to_vec(), now_ns));
        }
    }
    fn poll(&mut self, now_ns: u64) -> Option<Frame> {
        self.now = self.now.max(now_ns);
        Ether3Node::poll(self.ready_mut()?, now_ns)
    }
    fn next_event(&self) -> u64 {
        if let Some(p) = self.pending.ready() {
            Ether3Node::next_event(p)
        } else if self.pending.failure().is_some() {
            u64::MAX
        } else {
            self.now.saturating_add(DRONGO_WAIT_POLL_NS)
        }
    }
}

/// A Pup boot server alone on a wire, serving the boot files in `dir`
/// (`<octal>.eb`, `<octal>.boot`, BootDirectory, BreathOfLife), for the
/// machines' test harnesses.
pub fn boot_server(dir: PathBuf) -> drongo::Pup3 {
    let services = drongo::services::Services { pup_boot: true, boot_dir: Some(dir), ..Default::default() };
    drongo::Pup3::new(1, services, -(PERIOD_SHIFT_SECS as i64))
}

/// The 3 Mb Ethernet types the services answer.
const PUP: u16 = 0o1000;
/// Xerox Network Systems (Internet Datagram Protocol) packets, which
/// Pilot 11 and later use beside Pup.
const NS: u16 = 0o3000;

/// The 14610 days (40 years, ten leap days) from 1986 to 2026: the
/// emulated network's clock runs this far behind the host's, keeping the
/// month, day and time of day.
const PERIOD_SHIFT_SECS: u64 = 14_610 * 86_400;
