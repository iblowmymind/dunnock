//! The Alto's 3 Mb/s Ethernet interface, as the Alto Hardware Manual
//! (section 9) describes it and as ContrAlto models it: a 16-word FIFO
//! shared by input and output, the Ether task's wakeup (driven by the
//! FIFO, by STARTF, and in countdown mode by SWAKMRT), and its functions:
//!
//! - F1 EILFCT (13) look at the next input word, EPFCT (14) post (status
//!   onto the bus, interface reset), EWFCT (15) countdown wakeup.
//! - F2 EODFCT (10) output data, EOSFCT (11) start output, ERBFCT (12)
//!   branch on IOCMD, EEFCT (13) end of output, EBFCT (14) branch on
//!   done/late/IOCMD and collision, ECBFCT (15) branch on FIFO not empty,
//!   EISFCT (16) start input.
//! - BS 4 EIDFCT: the next input word.
//!
//! Up to two extra boards (the Alto gateway's, HM appendix D's second and
//! third Ethernet control blocks) are the same interface on another task:
//! the gateway's ExtraEther.mu runs them on tasks 2 and 3, and its driver
//! (AltoEthernetDefs.mesa) commands them with SIO bits 12-13 and 10-11
//! (input 10B and output 4B; input 40B and output 20B) where the standard
//! board takes 14-15.  Each has its own wire: a host Ethernet adapter, or
//! nothing.
//!
//! Every frame on the simulated wire reaches the receiver while it is
//! listening, with one extra word for the CRC; the microcode filters by
//! destination as on the real machine.  The other end of the wire is the
//! built-in Pup host (boot server and FTP server) of the shared local
//! network services, when the machine's Ethernet is set to them; a host
//! Ethernet adapter, carrying the 3 Mb packets as ContrAlto does
//! (`crate::host::net::ether3`), when it is set to one; otherwise the wire is
//! silent.

use std::collections::VecDeque;

use super::cpu::CYCLE_NS;
use crate::config::Config;
use crate::machine::dolphin::ether3::Ether3Node;

/// One 16-bit word at 3 Mb/s.
const WORD_NS: u64 = 5_400;
/// Sending a FIFO's worth (16 words) with no collision.
const FIFO_TX_NS: u64 = 87_075;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rx {
    Off,
    Waiting,
    Receiving,
    Done,
}

/// Which board: the task it wakes and where its SIO command bits sit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Board {
    Standard,
    Second,
    Third,
}

impl Board {
    pub fn task(self) -> u8 {
        match self {
            Board::Standard => super::io::T_ETHER,
            Board::Second => 2,
            Board::Third => 3,
        }
    }

    /// The SIO command for this board (1 output, 2 input, 3 reset), if
    /// `bus` is one and nothing else.
    fn command(self, bus: u16) -> Option<u16> {
        let shift = match self {
            Board::Standard => 0,
            Board::Second => 2,
            Board::Third => 4,
        };
        let cmd = (bus >> shift) & 3;
        (cmd != 0 && bus == cmd << shift).then_some(cmd)
    }
}

/// The far end of an extra board's wire with no adapter: nothing.
pub struct SilentWire;

impl Ether3Node for SilentWire {
    fn receive(&mut self, _frame: &[u16], _now_ns: u64) {}
    fn poll(&mut self, _now_ns: u64) -> Option<crate::machine::dolphin::ether3::Frame> {
        None
    }
}

pub struct Ether {
    pub host: u8,
    pub board: Board,
    node: Box<dyn Ether3Node>,
    node_next: u64,
    now: u64,
    fifo: VecDeque<u16>,
    io_cmd: u16,
    data_late: bool,
    collision: bool,
    crc_bad: bool,
    incomplete: bool,
    o_busy: bool,
    i_busy: bool,
    in_gone: bool,
    countdown: bool,
    wake: bool,
    /// Output words already gone from the FIFO onto the wire.
    out: Vec<u16>,
    /// A FIFO transmission under way: when it ends, and whether it is the
    /// end of the packet.
    tx: Option<(u64, bool)>,
    rx: Rx,
    rx_packet: VecDeque<u16>,
    rx_next: u64,
    pub log: bool,
}

impl Ether {
    pub fn new(cfg: &Config) -> Ether {
        // 0 is broadcast, 1 the built-in server, 377 unusable.
        let host = crate::machine::dolphin::ether3::machine_host(cfg);
        Ether::with_node(host, Self::node(cfg))
    }

    /// The node on the standard board's wire as `cfg` sets it.
    pub fn node(cfg: &Config) -> Box<dyn Ether3Node> {
        crate::machine::dolphin::ether3::node_from(cfg, "alto.boot_dir")
    }

    /// Plug the wire into `node` in place of the one it was on.
    pub fn set_node(&mut self, node: Box<dyn Ether3Node>) {
        self.node = node;
        self.node_next = self.node.next_event();
    }

    /// An extra board: its wire goes to the host adapter `adapter` names,
    /// or nowhere.
    pub fn extra(board: Board, cfg: &Config, adapter: Option<&str>) -> std::io::Result<Ether> {
        let host = crate::machine::dolphin::ether3::machine_host(cfg);
        let node: Box<dyn Ether3Node> = match adapter {
            Some(name) => Box::new(crate::host::net::ether3::HostEther3::open(name, host).map_err(|e| {
                std::io::Error::other(format!("Ethernet board {}: cannot open network adapter {name}: {e}", board.task()))
            })?),
            None => Box::new(SilentWire),
        };
        let mut e = Ether::with_node(host, node);
        e.board = board;
        Ok(e)
    }

    pub fn with_node(host: u8, node: Box<dyn Ether3Node>) -> Ether {
        let mut e = Ether {
            host,
            board: Board::Standard,
            node_next: node.next_event(),
            node,
            now: 0,
            fifo: VecDeque::with_capacity(16),
            io_cmd: 0,
            data_late: false,
            collision: false,
            crc_bad: false,
            incomplete: false,
            o_busy: false,
            i_busy: false,
            in_gone: false,
            countdown: false,
            wake: false,
            out: Vec::new(),
            tx: None,
            rx: Rx::Off,
            rx_packet: VecDeque::new(),
            rx_next: u64::MAX,
            log: std::env::var_os("ALETHERLOG").is_some(),
        };
        e.reset_interface();
        e
    }

    /// Hardware reset (the boot button).
    pub fn reset(&mut self) {
        self.countdown = false;
        self.out.clear();
        self.tx = None;
        self.reset_interface();
    }

    fn status(&self) -> u16 {
        0xffc0
            | if self.data_late { 0 } else { 0x20 }
            | if self.collision { 0 } else { 0x10 }
            | if self.crc_bad { 0 } else { 0x08 }
            | 0b110
            | if self.incomplete { 0 } else { 1 }
    }

    fn reset_interface(&mut self) {
        self.io_cmd = 0;
        self.o_busy = false;
        self.i_busy = false;
        self.data_late = false;
        self.collision = false;
        self.crc_bad = false;
        self.incomplete = false;
        self.fifo.clear();
        self.rx_packet.clear();
        self.in_gone = false;
        self.rx = Rx::Off;
        self.rx_next = u64::MAX;
        self.wake = false;
    }

    pub fn clock(&mut self, cycle: u64) {
        self.now = cycle * CYCLE_NS;
        let now = self.now;
        if let Some((at, end)) = self.tx {
            if now >= at {
                self.tx = None;
                self.fifo_sent(end);
            }
        }
        if now >= self.node_next {
            while let Some(f) = self.node.poll(now) {
                self.frame_arrives(f);
            }
            self.node_next = self.node.next_event().max(now + 1);
        }
        while now >= self.rx_next {
            self.receive_word();
        }
    }

    /// SWAKMRT: the memory refresh wakeup, once a scan line.  In countdown
    /// mode it wakes the Ether task.
    pub fn swakmrt(&mut self) {
        if self.countdown {
            self.wake = true;
        }
    }

    /// The Ether task is executing an instruction: a countdown wakeup has
    /// been answered.
    pub fn executing(&mut self) {
        if self.countdown {
            self.countdown = false;
            self.wake = false;
        }
    }

    pub fn wakeups(&self) -> u16 {
        (self.wake as u16) << self.board.task()
    }

    /// A frame from the other end of the wire.
    fn frame_arrives(&mut self, f: Vec<u16>) {
        if self.log {
            let head: Vec<String> = f.iter().take(8).map(|w| format!("{w:o}")).collect();
            eprintln!("alto ether {}: frame of {} words ({}) rx {:?}", self.now, f.len(), head.join(" "), self.rx);
        }
        if self.rx != Rx::Waiting {
            // Nobody listening: the packet goes by.
            return;
        }
        self.rx_packet = f.into();
        // The CRC word follows the data into the FIFO.
        self.rx_packet.push_back(0);
        self.rx = Rx::Receiving;
        self.rx_next = self.now + WORD_NS;
    }

    fn receive_word(&mut self) {
        if self.rx != Rx::Receiving {
            self.rx_next = u64::MAX;
            return;
        }
        let t = self.rx_next;
        if self.fifo.len() < 16 {
            if let Some(w) = self.rx_packet.pop_front() {
                self.fifo.push_back(w);
            }
        } else {
            self.data_late = true;
        }
        if self.rx_packet.is_empty() {
            self.in_gone = true;
            self.rx = Rx::Done;
            self.rx_next = u64::MAX;
            self.wake = true;
        } else {
            self.rx_next = t + WORD_NS;
        }
        if self.fifo.len() >= 2 {
            self.wake = true;
        }
    }

    fn read_fifo(&mut self, look: bool) -> u16 {
        let Some(&w) = self.fifo.front() else { return 0 };
        if !look {
            self.fifo.pop_front();
            if self.fifo.len() < 2 {
                if self.in_gone {
                    self.i_busy = false;
                    self.wake = true;
                } else {
                    self.wake = false;
                }
            }
        }
        w
    }

    fn write_fifo(&mut self, w: u16) {
        if self.fifo.len() == 16 {
            self.fifo.pop_front();
        }
        self.fifo.push_back(w);
        if self.fifo.len() == 15 {
            if self.o_busy {
                self.transmit_fifo(false);
            }
            self.wake = false;
        }
    }

    fn transmit_fifo(&mut self, end: bool) {
        self.tx = Some((self.now + FIFO_TX_NS, end));
    }

    fn fifo_sent(&mut self, end: bool) {
        if !self.o_busy {
            return;
        }
        self.out.extend(self.fifo.drain(..));
        self.wake = true;
        if end {
            self.o_busy = false;
            let pkt = std::mem::take(&mut self.out);
            if self.log {
                let head: Vec<String> = pkt.iter().take(8).map(|w| format!("{w:o}")).collect();
                eprintln!("alto ether {}: sent {} words ({})", self.now, pkt.len(), head.join(" "));
            }
            self.node.receive(&pkt, self.now);
            self.node_next = self.node.next_event();
        }
    }

    /// BS 4 (EIDFCT): the next input word.
    pub fn input_data(&mut self, _cycle: u64) -> u16 {
        self.read_fifo(false)
    }

    /// F1 functions that drive the bus (EILFCT, EPFCT): the bus bits, ANDed
    /// in before the ALU.
    pub fn f1_bus(&mut self, f1: u8) -> u16 {
        match f1 {
            0o13 => self.read_fifo(true),
            0o14 => {
                let s = self.status();
                self.reset_interface();
                s
            }
            _ => 0xffff,
        }
    }

    pub fn f1(&mut self, f1: u8, _bus: u16, _cycle: u64) {
        match f1 {
            // BLOCK.
            3 => self.wake = false,
            0o15 => self.countdown = true,
            _ => {}
        }
    }

    pub fn f2(&mut self, f2: u8, bus: u16, _cycle: u64) -> u16 {
        match f2 {
            0o10 => {
                self.write_fifo(bus);
                0
            }
            0o11 => {
                self.o_busy = true;
                self.wake = true;
                0
            }
            0o12 => self.io_cmd << 2,
            0o13 => {
                self.transmit_fifo(true);
                self.wake = false;
                0
            }
            0o14 => {
                let done = !self.o_busy && !self.i_busy;
                (if self.data_late || self.io_cmd != 0 || done { 4 } else { 0 }) | if self.collision { 8 } else { 0 }
            }
            0o15 => {
                if self.fifo.is_empty() {
                    0
                } else {
                    4
                }
            }
            0o16 => {
                if self.i_busy {
                    self.rx_packet.clear();
                }
                self.rx = Rx::Waiting;
                self.rx_next = u64::MAX;
                self.i_busy = true;
                self.wake = false;
                0
            }
            _ => 0,
        }
    }

    /// STARTF from the emulator (SIO): the standard board's device codes
    /// are 1-3 (bus bits 14-15), the extra boards' the same two bits
    /// further left; one sets IOCMD and wakes the board's task.  Any other
    /// value (0, a soft boot, another device's code) leaves it alone.
    pub fn startf(&mut self, bus: u16, _cycle: u64) {
        let Some(cmd) = self.board.command(bus) else { return };
        if self.log {
            eprintln!("alto ether {}: SIO {:o}", self.now, bus);
        }
        self.io_cmd = cmd;
        self.wake = true;
    }

    pub fn present(&self) -> bool {
        true
    }
}
