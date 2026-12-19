//! The Dorado 3 Mbit/s Experimental Ethernet controller (DskEth board):
//! tasks EOT = 6 (output) and EIT = 7 (input), slow-I/O registers
//! EData = 15 and EControl = 16, attached to a simulated wire that carries
//! the Dolphin emulator's built-in Pup host (boot server, name/time/RIP,
//! FTP: `dolphin::ether3::BootServer`), reused unchanged through the
//! `Ether3Node` trait.
//!
//! Sources (HM = `txt/Dorado_Hardware_Manual_Sep1981.txt`, line numbers of
//! the OCR; A/ = `norm/AemuSources.dm!82_/`, M/ = `norm/DMesaSources.dm!85_/`,
//! B/ = `norm/BootstrapSources.dm!11_/`):
//!
//! - Wakeups are removed when Next names the task and are not requested
//!   again until the task has blocked (HM 6576-6583). EIT wakes when an
//!   "interesting" word is in the receive bus register: one that emerged
//!   from the Fifo while RxOn and RxBOP were true (HM 6689-6698). EOT wakes
//!   when the transmit bus register is empty, TxOn is true and TxEOP,
//!   TxCntDwn and NoWakeups are false (HM 6705-6708).
//! - Fifos: 16 locations, full at 15 (HM 6587-6590); 17 words of buffering
//!   counting the bus register and shift register (HM 6748-6751); one word
//!   per 5.44 us (85 cycles of 64 ns).
//! - Receiver: data words, then the CRC word, then a status word marked
//!   EthData.18, which is what IOAtten tests (HM 6630-6634, 6852-6862).
//!   Status bits RxCollision 200, RxDataLate 40, RxCRCError 10,
//!   RxIncTrans 1 (A/EtherDefs.mc 17-22). A receiver data late loses the
//!   word; RxDataLate is reported in the next status word written
//!   (HM 6679-6683). RxBOP is set after a status word is discarded; the EIT
//!   clears it to discard the rest of a packet (HM 6692-6698).
//! - Transmitter: sends one packet per TxOn, starting when the Fifo is full
//!   or TxEOP is set; ends when the Fifo is empty and TxEOP is set; data late
//!   (Fifo empty without TxEOP) aborts; TxGone clears TxEOP to wake EOT at
//!   the end of each packet; IOAtten = transmitter aborted (HM 6700-6741).
//!   TxCntDwn is cleared by the next rising edge of Pendulum, 16 us
//!   (HM 6712-6721).
//! - EControl output fields TxCmdEnbl' 100000, STxOn 40000, STxEOP 20000,
//!   STxCntDown 10000; RxCmdEnbl' 4000, SRxOn 2000, SRxBOP' 1000;
//!   TestCmdEnbl' 200, SLoopBack 100, SSingleStep 40, SNoWakeups 20,
//!   SEtherClk 10, SCollision' 4, SPDInput 2, SReportCollisions 1
//!   (A/EtherDefs.mc 40-68; HM 6865-6906). EControl input: host address in
//!   the left byte, RxOn 200, TxOn 100, LoopBack 40, TxCollision 20,
//!   NoWakeups 10, TxDataLate 4, SingleStep 2, TxFifoPE 1
//!   (A/EtherDefs.mc 24-33; HM 6910-6919).
//! - The microcode that must work: A/AltoEther.mc (EIIdle 72-105, main
//!   loops 114-115 and 234-235, EOEnd 238-245), A/AltoEtherEmu.mc (EBoot,
//!   Breath of Life), M/PilotEther.mc (EIIdle 111-118, EOIdle 207-296),
//!   B/InitialEther.mc (EtherMicrocodeBoot 31-106, EIIdle 160-168).
//!
//! The Initial Ether boot (B/InitialEther.mc 61-76) broadcasts a Pup of type
//! 264 with ID (1, file number 110-114) to socket 4, and stores the data of
//! the 265 replies (sequence number in ID.low) from location 1000 on; it
//! then checksums all the words loaded (B/InitialMain.mc 374-392), so the
//! .eb overhead page must not be sent. `BootServer` already does exactly
//! this for the Dolphin: it answers with file `<bfi+3000>.eb` (so 3110.eb ..
//! 3114.eb, the Dorado boot file numbers of BOOTIMPL) minus its first 256
//! words, 252 words a packet, then an empty packet.
//!
//! - CRC: both receiver (`DskEth.pdf` `Ether04.sil` j05) and transmitter
//!   (`Ether08.sil` g17) use a Fairchild F9401 wired with `(S2,S1,S0) = (H,H,L)`
//!   (CRC-CCITT, x^16 + x^12 + x^5 + 1 = 0x1021), `P'` tied high, `MR` active
//!   high (initial value 0), MSB first (`Ether03.sil`/`Ether07.sil`), start bit
//!   excluded (`Ether17.sil`/`Ether18.sil`), no output inversion.
//! - Unmodelled diagnostic-only sub-bit hooks: `SingleStep`/`SEtherClk`/
//!   `SPDInput` (42.5 ns EtherClk phase-decoder stepping). `HOST_GAP` is the
//!   simulated remote host's inter-packet spacing.

use super::io::Device;
use crate::machine::dolphin::ether3::{BootServer, Ether3Node, Frame};
use std::collections::VecDeque;
use std::path::PathBuf;

/// Ethernet output task.
pub const EOT: u8 = 6;
/// Ethernet input task.
pub const EIT: u8 = 7;
/// TIOA of the data register (A/EtherDefs.mc 12).
pub const EDATA: u8 = 0o15;
/// TIOA of the control/status register (A/EtherDefs.mc 13).
pub const ECONTROL: u8 = 0o16;

/// One 16-bit word at 2.94 Mbit/s: 5.44 us = 85 cycles of 64 ns.
pub const WORD_CYCLES: u64 = 85;
/// Pendulum period, 16 us (HM 6720) = 250 cycles.
pub const PENDULUM_CYCLES: u64 = 250;
/// Fifo capacity: full when (WritePtr+1) mod 16 = ReadPtr (HM 6588).
const FIFO: usize = 15;
/// Status word follows the CRC word after > 1.5 bit times of silence
/// (end-of-packet detection: HM 6047, `Ether18.sil` ShutDown): 510 ns ≈ 8 cycles.
const STATUS_DELAY: u64 = 8;
/// Inter-packet gap left by the simulated remote host before sending
/// (50 us; hardware receiver minimum is 510 ns, HM 6102; Alto microcode
/// `MinPktSpc` is ~500 us, A/AltoEther.mc 31).
const HOST_GAP: u64 = 780;
/// Bound on frames queued from the host side.
const RXQ_MAX: usize = 64;

// Receive status bits (A/EtherDefs.mc 17-22).
pub const RX_COLLISION: u16 = 0o200;
pub const RX_DATA_LATE: u16 = 0o40;
pub const RX_CRC_ERROR: u16 = 0o10;
pub const RX_INC_TRANS: u16 = 0o1;

// EControl status bits (A/EtherDefs.mc 26-33).
pub const ST_RX_ON: u16 = 0o200;
pub const ST_TX_ON: u16 = 0o100;
pub const ST_LOOPBACK: u16 = 0o40;
pub const ST_TX_COLLISION: u16 = 0o20;
pub const ST_NO_WAKEUPS: u16 = 0o10;
pub const ST_TX_DATA_LATE: u16 = 0o4;
pub const ST_SINGLE_STEP: u16 = 0o2;
pub const ST_TX_FIFO_PE: u16 = 0o1;

// EControl command bits (A/EtherDefs.mc 40-68).
const C_TX_CMD_ENBL_N: u16 = 0o100000;
const C_STX_ON: u16 = 0o40000;
const C_STX_EOP: u16 = 0o20000;
const C_STX_CNTDOWN: u16 = 0o10000;
const C_RX_CMD_ENBL_N: u16 = 0o4000;
const C_SRX_ON: u16 = 0o2000;
const C_SRX_BOP_N: u16 = 0o1000;
const C_TEST_CMD_ENBL_N: u16 = 0o200;
const C_SLOOPBACK: u16 = 0o100;
const C_SSINGLE_STEP: u16 = 0o40;
const C_SNO_WAKEUPS: u16 = 0o20;
const C_SCOLLISION_N: u16 = 0o4;
const C_SREPORT_COLL: u16 = 0o1;

/// Commands as the microcode writes them (A/EtherDefs.mc 46-58).
pub const TURN_OFF_TX: u16 = 0o007777;
pub const TURN_ON_TX: u16 = 0o047777;
pub const COUNT_DOWN: u16 = 0o057777;
pub const SEND_EOP: u16 = 0o067777;
pub const TURN_ON_RX: u16 = 0o173377;
pub const TURN_OFF_RX: u16 = 0o170377;
pub const WAIT_FOR_BOP: u16 = 0o172377;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tx {
    /// Waiting for the Fifo to fill or TxEOP.
    Idle,
    /// Shifting out: the next word is loaded into the shift register at
    /// `next` (the first load waits for the wire to be free).
    Sending { next: u64 },
    /// Last word and CRC on the wire; TxGone at `at`.
    Ending { at: u64 },
    /// Packet over (sent or aborted); restart needs TxOn off and on.
    Gone,
}

/// A word arriving at the receiver's shift register output.
#[derive(Clone, Copy, Debug)]
struct RxEvent {
    at: u64,
    word: u16,
    status: bool,
}

pub struct Ether {
    host: u8,
    node: Box<dyn Ether3Node>,
    now: u64,
    // Control state.
    rx_on: bool,
    rx_bop: bool,
    loopback: bool,
    single_step: bool,
    no_wakeups: bool,
    report_coll: bool,
    tx_on: bool,
    tx_eop: bool,
    tx_cntdwn: bool,
    /// Pendulum edge that clears TxCntDwn.
    cntdwn_until: u64,
    tx_coll: bool,
    tx_late: bool,
    tx_pe: bool,
    /// Wakeup enables: cleared by Next = task, set by Block (HM 6579-6583).
    armed_eit: bool,
    armed_eot: bool,
    // Receiver.
    rx_events: VecDeque<RxEvent>,
    rx_fifo: VecDeque<(u16, bool)>,
    rx_late: bool,
    /// Receive bus register: (word, is status). Holds only interesting words.
    rx_bus: Option<(u16, bool)>,
    /// Latched `EthData.18` (EOP) of the last word read from RxFifo into
    /// RxBusReg (`Ether03.sil` l7c), used by `RxBOP` (`Ether05.sil` k4a).
    last_eop: bool,
    /// An Input emptied the bus register in the current cycle; it reloads
    /// at the next call. Until then IOAtten reports the word just read
    /// (the processor evaluates IOAtten after Input in the same cycle).
    read_pending: bool,
    read_flag: bool,
    // Transmitter.
    tx_bus: Option<u16>,
    tx_fifo: VecDeque<u16>,
    tx: Tx,
    tx_packet: Vec<u16>,
    // Wire.
    wire_busy_until: u64,
    host_q: VecDeque<Frame>,
    /// Frames the Dorado sent, newest last (bounded), for tests and logs.
    pub sent: VecDeque<Frame>,
    log: bool,
}

/// Compute the Dorado 3 Mbit/s Ethernet CRC-16 as generated by the Fairchild
/// F9401 (`DskEth.pdf` `Ether04.sil` j05 / `Ether08.sil` g17):
/// `(S2,S1,S0) = (H,H,L)` -> CRC-CCITT `x^16 + x^12 + x^5 + 1` (`0x1021`),
/// initial value 0 (`MR` clears, `P'` tied high), MSB first (`TxFifo.00` /
/// `RxSR.00` = bit 15 first), start bit excluded (`Ether17.sil`/`Ether18.sil`).
pub fn crc16_ccitt(words: &[u16]) -> u16 {
    let mut crc: u16 = 0;
    for &w in words {
        for b in (0..16).rev() {
            let fb = ((crc >> 15) ^ (w >> b)) & 1;
            crc = (crc << 1) ^ if fb != 0 { 0x1021 } else { 0 };
        }
    }
    crc
}

fn ns(c: u64) -> u64 {
    c.saturating_mul(super::cpu::CYCLE_NS)
}

fn cycles(n: u64) -> u64 {
    if n == u64::MAX {
        u64::MAX
    } else {
        n.div_ceil(super::cpu::CYCLE_NS)
    }
}

impl Ether {
    /// A controller with host address `host` (the backplane jumpers, read in
    /// the left byte of EControl) on a wire shared with `node`.
    pub fn new(host: u8, node: Box<dyn Ether3Node>) -> Ether {
        Ether {
            host,
            node,
            now: 0,
            rx_on: false,
            rx_bop: false,
            loopback: false,
            single_step: false,
            no_wakeups: false,
            report_coll: false,
            tx_on: false,
            tx_eop: false,
            tx_cntdwn: false,
            cntdwn_until: 0,
            tx_coll: false,
            tx_late: false,
            tx_pe: false,
            armed_eit: true,
            armed_eot: true,
            rx_events: VecDeque::new(),
            rx_fifo: VecDeque::new(),
            rx_late: false,
            rx_bus: None,
            last_eop: true,
            read_pending: false,
            read_flag: false,
            tx_bus: None,
            tx_fifo: VecDeque::new(),
            tx: Tx::Idle,
            tx_packet: Vec::new(),
            wire_busy_until: 0,
            host_q: VecDeque::new(),
            sent: VecDeque::new(),
            log: std::env::var_os("DORADOETHERLOG").is_some(),
        }
    }

    /// A controller whose wire carries the built-in Pup host (host 1, as on
    /// the Dolphin): microcode boot files `<n>.eb` from `boot_dir`, Alto boot
    /// files / Breath of Life / BootDirectory as for the Dolphin, and, if
    /// `files` names any, a Pup FTP server publishing those folders.
    pub fn with_boot_server(host: u8, boot_dir: PathBuf, files: Vec<crate::localnet::store::Share>) -> Ether {
        Ether::with_servers(host, boot_dir, true, files)
    }

    /// As `with_boot_server`, with the boot service switched on or off.
    pub fn with_servers(host: u8, boot_dir: PathBuf, boot: bool, files: Vec<crate::localnet::store::Share>) -> Ether {
        let s = BootServer::configured(0o1, boot_dir, boot, files);
        Self::with_server(host, s)
    }

    pub(super) fn with_server(host: u8, s: BootServer) -> Ether {
        // Host numbers 0 (broadcast/promiscuous), 1 (the server) and 377
        // are not usable for the Dorado itself; use 100 as the Dolphin does.
        let host = if host == 0 || host == 0o1 || host == 0o377 { 0o100 } else { host };
        Ether::new(host, Box::new(s))
    }

    /// Plug the wire into `node` in place of the one it was on.
    pub fn set_node(&mut self, node: Box<dyn Ether3Node>) {
        self.node = node;
    }

    pub fn host(&self) -> u8 {
        self.host
    }

    /// ReportCollisions (no collisions happen on the simulated wire).
    pub fn report_collisions(&self) -> bool {
        self.report_coll
    }

    /// The node on the wire.
    pub fn node_mut(&mut self) -> &mut dyn Ether3Node {
        self.node.as_mut()
    }

    fn status(&self) -> u16 {
        (self.host as u16) << 8
            | if self.rx_on { ST_RX_ON } else { 0 }
            | if self.tx_on { ST_TX_ON } else { 0 }
            | if self.loopback { ST_LOOPBACK } else { 0 }
            | if self.tx_coll { ST_TX_COLLISION } else { 0 }
            | if self.no_wakeups { ST_NO_WAKEUPS } else { 0 }
            | if self.tx_late { ST_TX_DATA_LATE } else { 0 }
            | if self.single_step { ST_SINGLE_STEP } else { 0 }
            | if self.tx_pe { ST_TX_FIFO_PE } else { 0 }
    }

    fn tx_abort(&self) -> bool {
        self.tx_coll || self.tx_late || self.tx_pe
    }

    /// Move words from the receive Fifo into the bus register, discarding
    /// the uninteresting ones (HM 6200-6208; `Ether03.sil` l7c, `Ether05.sil` k4a/k4b).
    fn emerge(&mut self) {
        self.read_pending = false;
        while self.rx_bus.is_none() {
            let Some((w, st)) = self.rx_fifo.pop_front() else { break };
            self.last_eop = st;
            if self.rx_on && self.rx_bop {
                self.rx_bus = Some((w, st));
            } else if st && self.rx_on {
                // RxBOP is set by EthData.18' after a status word is discarded.
                self.rx_bop = true;
            }
        }
    }

    fn rx_word(&mut self, e: RxEvent) {
        if e.status {
            let st = e.word | if self.rx_late { RX_DATA_LATE } else { 0 };
            if self.rx_fifo.len() < FIFO {
                self.rx_fifo.push_back((st, true));
                self.rx_late = false;
            } else {
                // Ether04.sil i5a/l6a: any RxSRDump while RxFifoFull sets RxDataLate.
                if self.log {
                    eprintln!("dorado ether {}: receiver data late (status)", e.at);
                }
                self.rx_late = true;
            }
        } else if self.rx_fifo.len() < FIFO {
            self.rx_fifo.push_back((e.word, false));
        } else {
            if self.log {
                eprintln!("dorado ether {}: receiver data late", e.at);
            }
            self.rx_late = true;
        }
        self.emerge();
    }

    fn tx_fill(&mut self) {
        if self.tx_fifo.len() < FIFO {
            if let Some(w) = self.tx_bus.take() {
                self.tx_fifo.push_back(w);
            }
        }
    }

    /// The packet on the wire was cut short at `t`: the receiver hears a
    /// runt with a bad CRC (and `RX_COLLISION` if a collision jam occurred
    /// while `ReportCollisions` is enabled).
    fn tx_truncate(&mut self, t: u64) {
        if !self.tx_packet.is_empty() {
            let at = t + STATUS_DELAY;
            let mut st = RX_CRC_ERROR | RX_INC_TRANS;
            if self.tx_coll && self.report_coll {
                st |= RX_COLLISION;
            }
            self.rx_events.push_back(RxEvent { at, word: st, status: true });
            self.wire_busy_until = self.wire_busy_until.max(at);
        }
        self.tx_packet.clear();
    }

    fn tx_service(&mut self, now: u64) {
        loop {
            match self.tx {
                Tx::Idle => {
                    if !self.tx_on || !(self.tx_eop || self.tx_fifo.len() >= FIFO) {
                        return;
                    }
                    // Defer to traffic already on the wire.
                    self.tx = Tx::Sending { next: self.wire_busy_until.max(now) };
                    self.tx_packet.clear();
                }
                Tx::Sending { next } => {
                    if next > now {
                        return;
                    }
                    if let Some(w) = self.tx_fifo.pop_front() {
                        self.tx_fill();
                        self.tx_packet.push(w);
                        // The receiver hears the transmitter (HM 6556-6560).
                        self.rx_events.push_back(RxEvent { at: next + WORD_CYCLES, word: w, status: false });
                        self.wire_busy_until = next + WORD_CYCLES;
                        self.tx = Tx::Sending { next: next + WORD_CYCLES };
                    } else if self.tx_eop {
                        if self.tx_packet.is_empty() {
                            self.tx_eop = false;
                            self.tx = Tx::Gone;
                            continue;
                        }
                        // F9401 CRC-CCITT word, then good status.
                        let end = next + WORD_CYCLES;
                        let crc = crc16_ccitt(&self.tx_packet);
                        self.rx_events.push_back(RxEvent { at: end, word: crc, status: false });
                        self.rx_events.push_back(RxEvent { at: end + STATUS_DELAY, word: 0, status: true });
                        self.wire_busy_until = end + STATUS_DELAY;
                        self.tx = Tx::Ending { at: end };
                    } else {
                        if self.log {
                            eprintln!("dorado ether {next}: transmitter data late after {} words", self.tx_packet.len());
                        }
                        self.tx_late = true;
                        self.tx_truncate(next);
                        self.tx_eop = false;
                        self.tx = Tx::Gone;
                    }
                }
                Tx::Ending { at } => {
                    if at > now {
                        return;
                    }
                    let pkt = std::mem::take(&mut self.tx_packet);
                    if self.log {
                        let head: Vec<String> = pkt.iter().take(16).map(|w| format!("{w:o}")).collect();
                        eprintln!("dorado ether {at}: sent {} words: {}", pkt.len(), head.join(" "));
                    }
                    if !self.loopback {
                        self.node.receive(&pkt, ns(at));
                    }
                    if self.sent.len() >= 16 {
                        self.sent.pop_front();
                    }
                    self.sent.push_back(pkt);
                    // TxGone clears TxEOP, waking EOT (HM 6730).
                    self.tx_eop = false;
                    self.tx = Tx::Gone;
                }
                Tx::Gone => return,
            }
        }
    }

    fn host_service(&mut self, now: u64) {
        let now_ns = ns(now);
        if self.node.next_event() <= now_ns {
            while let Some(f) = self.node.poll(now_ns) {
                // In loopback the transceiver is disconnected (HM 6872).
                if !self.loopback && !f.is_empty() && self.host_q.len() < RXQ_MAX {
                    self.host_q.push_back(f);
                }
            }
        }
        let busy = matches!(self.tx, Tx::Sending { .. } | Tx::Ending { .. });
        if !busy && !self.host_q.is_empty() && now >= self.wire_busy_until + HOST_GAP {
            let f = self.host_q.pop_front().unwrap();
            if self.log {
                let head: Vec<String> = f.iter().take(16).map(|w| format!("{w:o}")).collect();
                eprintln!("dorado ether {now}: receiving {} words: {}", f.len(), head.join(" "));
            }
            let mut t = now;
            for &w in &f {
                t += WORD_CYCLES;
                self.rx_events.push_back(RxEvent { at: t, word: w, status: false });
            }
            t += WORD_CYCLES;
            let crc = crc16_ccitt(&f);
            self.rx_events.push_back(RxEvent { at: t, word: crc, status: false });
            self.rx_events.push_back(RxEvent { at: t + STATUS_DELAY, word: 0, status: true });
            self.wire_busy_until = t + STATUS_DELAY;
        }
    }

    /// Bring the controller up to cycle `now`.
    fn advance(&mut self, now: u64) {
        let now = now.max(self.now);
        self.now = now;
        if self.read_pending {
            self.emerge();
        }
        if self.tx_cntdwn && now >= self.cntdwn_until {
            self.tx_cntdwn = false;
        }
        // Interleave transmitter, receiver and host by time.
        loop {
            self.tx_service(now);
            self.host_service(now);
            match self.rx_events.front() {
                Some(e) if e.at <= now => {
                    let e = self.rx_events.pop_front().unwrap();
                    self.rx_word(e);
                }
                _ => break,
            }
        }
    }

    fn control(&mut self, v: u16) {
        if self.log {
            eprintln!("dorado ether {}: EControl <- {v:o}", self.now);
        }
        if v & C_TX_CMD_ENBL_N == 0 {
            let on = v & C_STX_ON != 0;
            if !on {
                if matches!(self.tx, Tx::Sending { .. } | Tx::Ending { .. }) {
                    // Shuts down the PE within 2 bit times (HM 6710).
                    let now = self.now;
                    self.tx_truncate(now);
                }
                self.tx_fifo.clear();
                self.tx_bus = None;
                self.tx_eop = false;
                self.tx_cntdwn = false;
                self.tx_coll = false;
                self.tx_late = false;
                self.tx_pe = false;
                self.tx = Tx::Idle;
            }
            self.tx_on = on;
            if on {
                // Ether06.sil l4c / j4b: TxEOP and TxCntDwn are D flip-flops
                // loaded from bIOB.02 and bIOB.03 on every TxCtrlClk'.
                self.tx_eop = (v & C_STX_EOP != 0) && self.tx != Tx::Gone;
                let cntdwn = v & C_STX_CNTDOWN != 0;
                self.tx_cntdwn = cntdwn;
                if cntdwn {
                    // Ether08.sil sPendulum: next rising edge of the free-running 16 us Pendulum.
                    self.cntdwn_until = (self.now / PENDULUM_CYCLES + 1) * PENDULUM_CYCLES;
                }
            }
        }
        if v & C_RX_CMD_ENBL_N == 0 {
            let on = v & C_SRX_ON != 0;
            let bop = v & C_SRX_BOP_N != 0;
            if !on {
                self.rx_on = false;
                self.rx_bop = false;
                self.rx_bus = None;
            } else if !bop {
                // WaitForBOP (Ether05.sil k4a/k4b): clear RxBOP and discard the
                // bus register; if EthData.18 (last_eop) is set, J' immediately
                // re-sets RxBOP for the next packet.
                self.rx_on = true;
                self.rx_bus = None;
                self.rx_bop = self.last_eop;
            } else if !self.rx_on {
                // TurnOnRx from off (Ether05.sil k4a/l4b): releasing RxOff lets
                // J' = EthData.18' set RxBOP iff the last word read from RxFifo
                // was a status word (between packets); a partial packet already
                // in flight has last_eop == false and is discarded through its
                // status word.
                self.rx_on = true;
                self.rx_bop = self.last_eop;
            }
            // TurnOnRx while already on leaves RxBOP unchanged (Ether05.sil i6b/k4a).
            self.emerge();
        }
        if v & C_TEST_CMD_ENBL_N == 0 {
            let was_loopback = self.loopback;
            self.loopback = v & C_SLOOPBACK != 0;
            self.single_step = v & C_SSINGLE_STEP != 0;
            self.no_wakeups = v & C_SNO_WAKEUPS != 0;
            self.report_coll = v & C_SREPORT_COLL != 0;
            // Ether11.sil k5c/g7d & Ether10.sil l20b: TestColl' (active low)
            // injects a collision pulse when LoopBack is already set (HM 6466-6467).
            if was_loopback && (v & C_SCOLLISION_N == 0) && self.tx_on {
                self.tx_coll = true;
                if matches!(self.tx, Tx::Sending { .. } | Tx::Ending { .. }) {
                    let now = self.now;
                    self.tx_truncate(now);
                }
                self.tx_eop = false;
                self.tx = Tx::Gone;
            }
        }
        let now = self.now;
        self.advance(now);
    }
}

impl Device for Ether {
    fn input(&mut self, tioa: u8, now: u64) -> Option<u16> {
        match tioa {
            EDATA => {
                self.advance(now);
                let (w, st) = self.rx_bus.take().unwrap_or((0, false));
                self.read_pending = true;
                self.read_flag = st;
                Some(w)
            }
            ECONTROL => {
                self.advance(now);
                Some(self.status())
            }
            _ => None,
        }
    }

    fn output(&mut self, tioa: u8, v: u16, now: u64) -> bool {
        match tioa {
            EDATA => {
                self.advance(now);
                if self.tx_on {
                    // Ether07.sil k14-k16 / Ether12.sil i18b: TxBusRegClk' is
                    // ungated by TxBusRegFull', so a write while full overwrites.
                    self.tx_bus = Some(v);
                    self.tx_fill();
                    self.advance(now);
                }
                true
            }
            ECONTROL => {
                self.advance(now);
                self.control(v);
                true
            }
            _ => false,
        }
    }

    fn wakeups(&self) -> u16 {
        if self.no_wakeups {
            return 0;
        }
        let eit = self.armed_eit && self.rx_on && self.rx_bus.is_some();
        let eot = self.armed_eot && self.tx_on && self.tx_bus.is_none() && !self.tx_eop && !self.tx_cntdwn;
        (eit as u16) << EIT | (eot as u16) << EOT
    }

    fn ioatten(&self, task: u8) -> Option<bool> {
        match task {
            EIT => Some(if self.read_pending { self.read_flag } else { self.rx_bus.is_some_and(|b| b.1) }),
            EOT => Some(self.tx_abort()),
            _ => None,
        }
    }

    fn next(&mut self, task: u8, now: u64) {
        self.advance(now);
        match task {
            EIT => self.armed_eit = false,
            EOT => self.armed_eot = false,
            _ => {}
        }
    }

    fn block(&mut self, task: u8, now: u64) {
        self.advance(now);
        match task {
            EIT => self.armed_eit = true,
            EOT => self.armed_eot = true,
            _ => {}
        }
    }

    fn tick(&mut self, now: u64) {
        self.advance(now);
    }

    fn next_event(&self) -> u64 {
        let mut t = cycles(self.node.next_event());
        if let Some(e) = self.rx_events.front() {
            t = t.min(e.at);
        }
        match self.tx {
            Tx::Sending { next } => t = t.min(next),
            Tx::Ending { at } => t = t.min(at),
            _ => {}
        }
        if self.tx_cntdwn {
            t = t.min(self.cntdwn_until);
        }
        if !self.host_q.is_empty() {
            t = t.min(self.wire_busy_until + HOST_GAP);
        }
        if self.read_pending {
            t = t.min(self.now + 1);
        }
        t.max(self.now + 1)
    }

    fn reset(&mut self) {
        // IOReset clears RxOn, TxOn, the test bits and the Fifo pointers
        // (HM 6589, 6866-6906).
        self.rx_on = false;
        self.rx_bop = false;
        self.loopback = false;
        self.single_step = false;
        self.no_wakeups = false;
        self.report_coll = false;
        self.tx_on = false;
        self.tx_eop = false;
        self.tx_cntdwn = false;
        self.tx_coll = false;
        self.tx_late = false;
        self.tx_pe = false;
        self.armed_eit = true;
        self.armed_eot = true;
        self.rx_fifo.clear();
        self.rx_bus = None;
        self.last_eop = true;
        self.rx_late = false;
        self.read_pending = false;
        self.tx_bus = None;
        self.tx_fifo.clear();
        if matches!(self.tx, Tx::Sending { .. } | Tx::Ending { .. }) {
            let now = self.now;
            self.tx_truncate(now);
        }
        self.tx = Tx::Idle;
    }

    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A wire node that records what it hears and sends queued frames.
    struct Probe {
        heard: Arc<Mutex<Vec<Frame>>>,
        out: VecDeque<(u64, Frame)>,
    }

    impl Ether3Node for Probe {
        fn receive(&mut self, frame: &[u16], _now: u64) {
            self.heard.lock().unwrap().push(frame.to_vec());
        }
        fn poll(&mut self, now: u64) -> Option<Frame> {
            if self.out.front().is_some_and(|f| f.0 <= now) {
                self.out.pop_front().map(|f| f.1)
            } else {
                None
            }
        }
        fn next_event(&self) -> u64 {
            self.out.front().map_or(u64::MAX, |f| f.0)
        }
    }

    fn probe(out: Vec<(u64, Frame)>) -> (Ether, Arc<Mutex<Vec<Frame>>>) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let e = Ether::new(0o42, Box::new(Probe { heard: heard.clone(), out: out.into() }));
        (e, heard)
    }

    /// Run the device the way the processor does, one cycle at a time, with
    /// a microcode-like input task that reads every word of every packet
    /// (as B/InitialEther.mc EIIdle does) and an output task that sends
    /// `tx` (as A/AltoEther.mc's output loop does). Returns the received
    /// packets as (words, status).
    fn run(e: &mut Ether, tx: &[u16], cycles: u64) -> Vec<(Vec<u16>, u16)> {
        let mut got = Vec::new();
        let mut cur = Vec::new();
        let mut sent = 0;
        let mut eop = false;
        let mut done = false;
        let mut next = 0;
        for now in 0..cycles {
            if now >= next {
                e.tick(now);
                next = e.next_event();
            }
            let w = e.wakeups();
            if w & (1 << EIT) != 0 {
                e.next(EIT, now);
                // T_ Input, Branch[EIEnd, IOAtten]
                let v = e.input(EDATA, now).unwrap();
                if e.ioatten(EIT).unwrap() {
                    got.push((std::mem::take(&mut cur), v));
                } else {
                    cur.push(v);
                }
                e.block(EIT, now);
                next = now + 1;
            } else if w & (1 << EOT) != 0 && !done {
                e.next(EOT, now);
                if eop {
                    // Wake up only when the packet is sent or aborted.
                    assert!(!e.ioatten(EOT).unwrap(), "transmitter aborted");
                    e.output(ECONTROL, TURN_OFF_TX, now);
                    done = true;
                } else if sent < tx.len() {
                    assert!(!e.ioatten(EOT).unwrap());
                    e.output(EDATA, tx[sent], now);
                    sent += 1;
                } else {
                    e.output(ECONTROL, SEND_EOP, now);
                    eop = true;
                }
                e.block(EOT, now);
                next = now + 1;
            }
        }
        got
    }

    #[test]
    fn transmit_reaches_host_and_is_heard() {
        let (mut e, heard) = probe(vec![]);
        assert_eq!(e.input(ECONTROL, 0).unwrap(), 0o42 << 8);
        e.output(ECONTROL, TURN_ON_RX, 0);
        e.output(ECONTROL, TURN_ON_TX, 0);
        assert_eq!(e.input(ECONTROL, 0).unwrap() & 0o377, ST_RX_ON | ST_TX_ON);
        let pkt: Vec<u16> = (0..40).map(|i| 0o1042 + i * 3).collect();
        let got = run(&mut e, &pkt, 20_000);
        assert_eq!(heard.lock().unwrap().as_slice(), std::slice::from_ref(&pkt));
        // The receiver hears its own packet: data, CRC, then good status.
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..40], &pkt[..]);
        assert_eq!(got[0].0.len(), 41);
        assert_eq!(got[0].0[40], crc16_ccitt(&pkt));
        assert_eq!(crc16_ccitt(&got[0].0), 0, "F9401 check remainder must be 0");
        assert_eq!(got[0].1, 0);
        assert_eq!(e.input(ECONTROL, 20_000).unwrap() & 0o377, ST_RX_ON);
    }

    #[test]
    fn short_packet_starts_on_eop() {
        let (mut e, heard) = probe(vec![]);
        e.output(ECONTROL, TURN_ON_TX, 0);
        let pkt = vec![0o1, 0o1000, 0o26, 0o264];
        run(&mut e, &pkt, 5_000);
        assert_eq!(heard.lock().unwrap().as_slice(), &[pkt]);
    }

    #[test]
    fn receive_injected_packet_with_status() {
        let frame: Frame = vec![0o42 << 8 | 1, 0o1000, 7, 8, 9];
        let (mut e, _) = probe(vec![(100_000, frame.clone())]);
        e.output(ECONTROL, TURN_ON_RX, 0);
        let got = run(&mut e, &[], 20_000);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..5], &frame[..]);
        assert_eq!(got[0].0.len(), 6, "CRC word precedes status");
        assert_eq!(got[0].0[5], crc16_ccitt(&frame));
        assert_eq!(crc16_ccitt(&got[0].0), 0, "F9401 check remainder must be 0");
        assert_eq!(got[0].1, 0);
    }

    #[test]
    fn receiver_off_and_wait_for_bop_discard() {
        let a: Frame = vec![0o42 << 8 | 1, 1, 2, 3, 4, 5, 6];
        let b: Frame = vec![0o42 << 8 | 1, 0o11, 0o12];
        let (mut e, _) = probe(vec![(0, a), (1000, b.clone())]);
        e.output(ECONTROL, TURN_ON_RX, 0);
        // First packet: read one word, then reject it (A/AltoEther.mc 86).
        let mut now = 0;
        loop {
            e.tick(now);
            if e.wakeups() & (1 << EIT) != 0 {
                break;
            }
            now += 1;
        }
        e.next(EIT, now);
        assert!(!e.ioatten(EIT).unwrap());
        assert_eq!(e.input(EDATA, now).unwrap(), 0o42 << 8 | 1);
        e.output(ECONTROL, WAIT_FOR_BOP, now + 1);
        e.block(EIT, now + 1);
        let got = run_from(&mut e, now + 2, 40_000);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..3], &b[..]);
    }

    fn run_from(e: &mut Ether, start: u64, end: u64) -> Vec<(Vec<u16>, u16)> {
        let mut got = Vec::new();
        let mut cur = Vec::new();
        for now in start..end {
            e.tick(now);
            if e.wakeups() & (1 << EIT) != 0 {
                e.next(EIT, now);
                let v = e.input(EDATA, now).unwrap();
                if e.ioatten(EIT).unwrap() {
                    got.push((std::mem::take(&mut cur), v));
                } else {
                    cur.push(v);
                }
                e.block(EIT, now);
            }
        }
        got
    }

    #[test]
    fn wakeup_dropped_by_next_until_block() {
        let (mut e, _) = probe(vec![(0, vec![0o42 << 8 | 1, 1, 2, 3])]);
        e.output(ECONTROL, TURN_ON_RX, 0);
        let mut now = 0;
        while e.wakeups() & (1 << EIT) == 0 {
            now += 1;
            e.tick(now);
        }
        e.next(EIT, now);
        assert_eq!(e.wakeups() & (1 << EIT), 0);
        // Not requested again until the task blocks, even with data waiting.
        e.input(EDATA, now);
        e.tick(now + 300);
        assert_eq!(e.wakeups() & (1 << EIT), 0);
        e.block(EIT, now + 300);
        assert_ne!(e.wakeups() & (1 << EIT), 0);
    }

    #[test]
    fn transmitter_data_late_aborts() {
        let (mut e, heard) = probe(vec![]);
        e.output(ECONTROL, TURN_ON_TX, 0);
        // Fill the Fifo (15 words) so the transmitter starts, then stop.
        for i in 0..15 {
            e.output(EDATA, i, 0);
        }
        e.tick(15 * WORD_CYCLES + 10);
        e.tick(20 * WORD_CYCLES);
        assert!(e.ioatten(EOT).unwrap());
        assert_ne!(e.input(ECONTROL, 20 * WORD_CYCLES).unwrap() & ST_TX_DATA_LATE, 0);
        assert!(heard.lock().unwrap().is_empty());
        e.output(ECONTROL, TURN_OFF_TX, 20 * WORD_CYCLES);
        assert!(!e.ioatten(EOT).unwrap());
    }

    #[test]
    fn countdown_wakes_at_pendulum() {
        let (mut e, _) = probe(vec![]);
        e.output(ECONTROL, COUNT_DOWN, 10);
        assert_eq!(e.wakeups() & (1 << EOT), 0);
        assert_eq!(e.next_event(), PENDULUM_CYCLES);
        e.tick(PENDULUM_CYCLES);
        assert_ne!(e.wakeups() & (1 << EOT), 0);
    }

    #[test]
    fn receiver_data_late_reported() {
        // Nobody services the task during a 30-word packet: the bus register
        // and Fifo keep 16 words, the rest, the CRC and the status word are
        // lost; RxDataLate is reported in the next packet's status
        // (HM 6679-6683).
        let a: Frame = (0..30).collect();
        let b: Frame = vec![0o42 << 8 | 1, 5, 6];
        let (mut e, _) = probe(vec![(0, a), (10_000_000, b.clone())]);
        e.output(ECONTROL, TURN_ON_RX, 0);
        let mut now = 0;
        while now < HOST_GAP + 40 * WORD_CYCLES {
            e.tick(now);
            now += 1;
        }
        let mut words = Vec::new();
        for _ in 0..16 {
            now += 1;
            words.push(e.input(EDATA, now).unwrap());
            assert!(!e.ioatten(EIT).unwrap());
        }
        assert_eq!(words, (0..16).collect::<Vec<u16>>());
        now += 1;
        e.tick(now);
        assert_eq!(e.wakeups() & (1 << EIT), 0);
        let got = run_from(&mut e, now + 1, now + 400_000);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..3], &b[..]);
        assert_eq!(got[0].1, RX_DATA_LATE);
    }

    #[test]
    fn microcode_boot_from_built_in_server() {
        let dir = std::env::temp_dir().join(format!("dunnock-dorado-ether-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // An .eb file: 256-word overhead page, then 300 item words.
        let words: Vec<u16> = (0..556u32).map(|i| if i < 256 { 0o7777 } else { i as u16 }).collect();
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        std::fs::write(dir.join("3110.eb"), bytes).unwrap();
        let mut e = Ether::with_boot_server(0o42, dir.clone(), Vec::new());
        e.output(ECONTROL, TURN_ON_RX, 0);
        e.output(ECONTROL, TURN_ON_TX, 0);
        // MicrocodeBootRequest as B/InitialEther.mc 64-76 builds it.
        let req = [0o42, 0o1000, 0o26, 0o264, 1, 0o110, 0, 0, 4, 0o42, 1, 1, 0o177777];
        // 1 s of simulated time.
        let got = run(&mut e, &req, 16_000_000);
        let _ = std::fs::remove_dir_all(&dir);
        let replies: Vec<&Vec<u16>> = got.iter().filter(|(p, s)| *s == 0 && p.len() > 4 && p[3] == 0o265).map(|(p, _)| p).collect();
        assert_eq!(replies.len(), 3, "two data packets and an empty end packet");
        let mut data = Vec::new();
        for (k, p) in replies.iter().enumerate() {
            assert_eq!(p[0], 0o42 << 8 | 1);
            assert_eq!(p[5], k as u16);
            let n = (p[2] as usize - 22) / 2;
            data.extend_from_slice(&p[12..12 + n]);
        }
        assert_eq!(data, words[256..]);
    }

    #[test]
    fn crc16_ccitt_f9401_vectors() {
        assert_eq!(crc16_ccitt(&[]), 0);
        // Single bit 0x0001 -> remainder after 16 shifts is the generator 0x1021.
        assert_eq!(crc16_ccitt(&[0x0001]), 0x1021);
        // "123456789" (with trailing 0 byte? Check 8-byte "12345678" and zero-remainder).
        let msg = [0x3132, 0x3334, 0x3536, 0x3738];
        let crc = crc16_ccitt(&msg);
        assert_ne!(crc, 0);
        let mut with_crc = msg.to_vec();
        with_crc.push(crc);
        assert_eq!(crc16_ccitt(&with_crc), 0);
        // Flipping any single bit yields a non-zero remainder.
        with_crc[2] ^= 0x0080;
        assert_ne!(crc16_ccitt(&with_crc), 0);
    }

    #[test]
    fn tx_eop_and_cntdwn_are_d_flipflops() {
        // Ether06.sil j4b/l4c: STxCntDown and STxEOP are loaded on every TxCtrlClk'.
        let (mut e, _) = probe(vec![]);
        e.output(ECONTROL, COUNT_DOWN, 10);
        assert_eq!(e.wakeups() & (1 << EOT), 0);
        // Writing TURN_ON_TX (STxCntDown=0) clears TxCntDwn immediately.
        e.output(ECONTROL, TURN_ON_TX, 20);
        assert_ne!(e.wakeups() & (1 << EOT), 0);
        // Writing SEND_EOP after a data word sets TxEOP (disabling EOT wakeup while
        // the word is shifting out), then TURN_ON_TX clears TxEOP immediately.
        e.output(EDATA, 0o1234, 20);
        e.output(ECONTROL, SEND_EOP, 20);
        assert_eq!(e.wakeups() & (1 << EOT), 0);
        e.output(ECONTROL, TURN_ON_TX, 21);
        assert_ne!(e.wakeups() & (1 << EOT), 0);
    }

    #[test]
    fn turn_on_rx_uses_ethdata18_last_eop() {
        // Case 1: TurnOnRx while a packet is queued on the wire (first word not yet
        // emerged) must still receive that packet (Ether05.sil k4a).
        let a: Frame = vec![0o42 << 8 | 1, 0o100, 0o200];
        let (mut e, _) = probe(vec![(0, a.clone())]);
        // Advance past HOST_GAP so host_service queues rx_events, but before word 0 arrives.
        e.tick(HOST_GAP);
        e.output(ECONTROL, TURN_ON_RX, HOST_GAP + 1);
        let got = run_from(&mut e, HOST_GAP + 2, HOST_GAP + 10_000);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..3], &a[..]);
        assert_eq!(got[0].0[3], crc16_ccitt(&a));
        assert_eq!(got[0].1, 0);

        // Case 2: TurnOffRx mid-packet, then TurnOnRx while the same packet is still
        // arriving must discard the remainder through its status word and wake on the
        // next packet (HM 6204-6208; Ether05.sil k4a).
        let p1: Frame = vec![0o42 << 8 | 1, 1, 2, 3, 4, 5, 6, 7, 8];
        let p2: Frame = vec![0o42 << 8 | 1, 0o55, 0o66];
        let (mut e2, _) = probe(vec![(0, p1), (200_000, p2.clone())]);
        // Let host_service start p1 at HOST_GAP, then let 2 words emerge and be
        // discarded while receiver is off.
        e2.tick(HOST_GAP);
        let mid = HOST_GAP + 2 * WORD_CYCLES + 5;
        e2.tick(mid);
        e2.output(ECONTROL, TURN_ON_RX, mid);
        let got2 = run_from(&mut e2, mid + 1, mid + 30_000);
        assert_eq!(got2.len(), 1);
        assert_eq!(&got2[0].0[..3], &p2[..]);
        assert_eq!(got2[0].0[3], crc16_ccitt(&p2));
        assert_eq!(got2[0].1, 0);
    }

    #[test]
    fn rx_data_late_on_status_word_overflow() {
        // 15 data words + 1 CRC = 16 words (1 in bus reg + 15 filling RxFifo), so the
        // status word itself overflows RxFifo -> Ether04.sil i5a/l6a sets RxDataLate.
        let a: Frame = (0..15).collect();
        let b: Frame = vec![0o42 << 8 | 1, 0o77];
        let (mut e, _) = probe(vec![(0, a), (10_000_000, b.clone())]);
        e.output(ECONTROL, TURN_ON_RX, 0);
        let mut now = 0;
        while now < HOST_GAP + 20 * WORD_CYCLES {
            e.tick(now);
            now += 1;
        }
        for _ in 0..16 {
            now += 1;
            e.input(EDATA, now);
            assert!(!e.ioatten(EIT).unwrap());
        }
        let got = run_from(&mut e, now + 1, now + 400_000);
        assert_eq!(got.len(), 1);
        assert_eq!(&got[0].0[..2], &b[..]);
        assert_eq!(got[0].1, RX_DATA_LATE);
    }

    #[test]
    fn loopback_test_collision_aborts_tx() {
        // Ether11.sil k5c/g7d & Ether10.sil l20b: TestColl' (SCollision'=0) while
        // LoopBack is already set aborts the transmitter with TxCollision.
        let (mut e, heard) = probe(vec![]);
        // Enable LoopBack + ReportCollisions (TestCmdEnbl'=0, SCollision'=1).
        let lb_rc = 0o177400 | C_SLOOPBACK | C_SCOLLISION_N | C_SREPORT_COLL;
        e.output(ECONTROL, lb_rc, 0);
        e.output(ECONTROL, TURN_ON_RX, 0);
        e.output(ECONTROL, TURN_ON_TX, 0);
        // Fill 15 words so transmitter starts sending.
        for i in 0..15 {
            e.output(EDATA, 0o100 + i, 0);
        }
        e.tick(3 * WORD_CYCLES);
        // Inject collision pulse (SCollision' = 0 while LoopBack is already set).
        e.output(ECONTROL, 0o177400 | C_SLOOPBACK | C_SREPORT_COLL, 3 * WORD_CYCLES);
        assert!(e.ioatten(EOT).unwrap());
        assert_ne!(e.input(ECONTROL, 3 * WORD_CYCLES).unwrap() & ST_TX_COLLISION, 0);
        assert!(heard.lock().unwrap().is_empty(), "transceiver is disconnected in loopback");
        // Looped-back receiver gets the truncated words + bad-CRC/IncTrans/RxCollision status.
        let got = run_from(&mut e, 3 * WORD_CYCLES + 1, 10 * WORD_CYCLES);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, RX_CRC_ERROR | RX_INC_TRANS | RX_COLLISION);
    }

    #[test]
    fn no_wakeups_retains_rx_bus_word() {
        // Ether05.sil h5a: NoWakeups suppresses WakeEthRx without discarding RxBusReg.
        let frame: Frame = vec![0o42 << 8 | 1, 0o123, 0o456];
        let (mut e, _) = probe(vec![(0, frame.clone())]);
        e.output(ECONTROL, 0o177400 | C_SNO_WAKEUPS | C_SCOLLISION_N, 0);
        e.output(ECONTROL, TURN_ON_RX, 0);
        e.tick(HOST_GAP);
        e.tick(HOST_GAP + 5 * WORD_CYCLES);
        assert_eq!(e.wakeups() & (1 << EIT), 0);
        assert_ne!(e.input(ECONTROL, HOST_GAP + 5 * WORD_CYCLES).unwrap() & ST_NO_WAKEUPS, 0);
        // Re-enable wakeups: the first word is still waiting in RxBusReg.
        e.output(ECONTROL, 0o177400 | C_SCOLLISION_N, HOST_GAP + 5 * WORD_CYCLES);
        assert_ne!(e.wakeups() & (1 << EIT), 0);
        assert_eq!(e.input(EDATA, HOST_GAP + 5 * WORD_CYCLES).unwrap(), frame[0]);
    }
}
