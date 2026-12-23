//! The XGV-PC host side, re-implemented: what TCALLEE.EXE (with BDD.SYS,
//! ETHDD.SYS and the DSP*.EXE display programs) does for the ViewBoard
//! under OS/2.
//!
//! TCALLEE prepares board memory (the page map, the IORegion with its
//! agent blocks, the germ and its boot request), loads and runs BTYINIT,
//! loads BTYMESA and starts the processor; thereafter each "agent" serves
//! one device to Mesa through a block in the IORegion.  Mesa asks for
//! service by setting cause bits in the system block and interrupting the
//! PC (`SetMPIntIOP`); the host answers by ORing Mesa's chosen bits into
//! the system block's notify word and ringing the doorbell (the processor's
//! Mesa interrupt).  Memory words are big-endian Mesa words throughout;
//! offsets below are Mesa word offsets.
//!
//! Everything here follows XGV-PC 3.2's TCALLEE (ISA and MCA builds, which
//! differ only in how they reach the board's registers).

use super::board::{Board, Bus, MEMORY_PAGES};
use crate::host::media::floppy::{FloppyImage, Mode, Track};
use crate::video::Framebuffer;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// Board memory layout

/// Real page of the IORegion (virtual page 0FEh).
pub const IOR_PAGE: u32 = 0xfe;
pub const IOR: u32 = IOR_PAGE * 256;
/// Agent blocks, as word offsets in the IORegion.
pub const PRC: u32 = IOR + 0x22;
pub const SYS: u32 = IOR + 0x25;
pub const FPY: u32 = IOR + 0x36;
pub const DSK: u32 = IOR + 0x66;
pub const KBD: u32 = IOR + 0x77;
pub const MOU: u32 = IOR + 0x7e;
pub const ETH: u32 = IOR + 0x83;
pub const BEP: u32 = IOR + 0xa0;
pub const PLL: u32 = IOR + 0xa2;
pub const STA: u32 = IOR + 0xaf;
pub const SRL: u32 = IOR + 0xba;
pub const TTY: u32 = IOR + 0xdf;
/// The page map: one word per virtual page from real page 400h (the
/// processor's `MAPA` default).
pub const MAP: u32 = 0x400 * 256;
/// Virtual pages of map (cfg 860h): 100h pages of map = 64K virtual pages.
pub const MAP_PAGES: u32 = 0x100;
/// Memory size in 128 KB units.
const UNITS: u32 = (MEMORY_PAGES / 256) as u32;
/// The display's dirty-region FIFO descriptor (host-VGA display).
pub const FIFO: u32 = 0xf400;

/// Mesa->host cause bits (slot = index*8 + log2(mask) of each agent's
/// descriptor; bit n%16 of system-block word 2+n/16).
mod cause {
    pub const DISK: u32 = 0;
    pub const FLOPPY: u32 = 1;
    pub const ETHER_RX: u32 = 2;
    pub const ETHER_TX: u32 = 3;
    pub const PARALLEL: u32 = 4;
    pub const MP: u32 = 5;
    pub const BEEPER: u32 = 6;
    pub const MOUSE: u32 = 7;
    pub const SET_TIME: u32 = 8;
    pub const SHUTDOWN: u32 = 9;
    pub const STREAMS: u32 = 10;
    pub const SERIAL_RX: u32 = 11;
    pub const SERIAL_TX: u32 = 12;
    pub const SERIAL_CMD: u32 = 13;
    pub const TTY: u32 = 14;
    pub const DISPLAY: u32 = 15;
}

/// The PC's shortest turnaround between Mesa posting a receive buffer and
/// ETHDD filling it.
const RX_TURNAROUND_NS: u64 = 200_000;

/// bepagent sounds the beeper in DosBeep slices of this long, re-reading
/// the frequency between slices.
const BEEP_SLICE_NS: u64 = 80_000_000;

/// The longest real time emulated time stands still for a network reply.
const REPLY_WAIT: std::time::Duration = std::time::Duration::from_millis(100);
/// Emulated time without reply waits once `UNANSWERED_LIMIT` waits in a row
/// go unanswered, doubling each time up to the maximum.
const WAITS_OFF_NS: u64 = 2_000_000_000;
const MAX_WAITS_OFF_NS: u64 = 32_000_000_000;
/// Unanswered waits in a row that turn waits off.
const UNANSWERED_LIMIT: u32 = 3;

/// The 19-inch display's cursor origin: DCB w1/w2 hold the cursor position
/// plus these (TCALLEE seg67's power-up values, which put the cursor at the
/// top-left corner).
const INTERNAL_ORIGIN: (i32, i32) = (0x118, 0x1e);

/// The MP-code font (TCALLEE DS:0D0Eh): 5x7 digits in bits 7-3.
const DIGITS: [[u8; 8]; 10] = [
    [0x70, 0x88, 0x88, 0x88, 0x88, 0x88, 0x70, 0],
    [0x20, 0x60, 0xa0, 0x20, 0x20, 0x20, 0xf8, 0],
    [0x70, 0x88, 0x10, 0x20, 0x40, 0x80, 0xf8, 0],
    [0x70, 0x88, 0x08, 0x30, 0x08, 0x88, 0x70, 0],
    [0x90, 0x90, 0x90, 0xf8, 0x10, 0x10, 0x10, 0],
    [0xf8, 0x80, 0x80, 0x70, 0x08, 0x88, 0x70, 0],
    [0x70, 0x88, 0x80, 0xf0, 0x88, 0x88, 0x70, 0],
    [0xf8, 0x08, 0x10, 0x20, 0x40, 0x40, 0x40, 0],
    [0x70, 0x88, 0x88, 0x70, 0x88, 0x88, 0x70, 0],
    [0x70, 0x88, 0x88, 0x78, 0x08, 0x88, 0x70, 0],
];

/// Where the display goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    /// The ViewBoard's own 19-inch display (ViewBoard I; DSP19IN):
    /// 1152 x 864, scanned by the board from real word 0.
    Internal,
    /// The PC's VGA, refreshed by a DSP program from the dirty-region FIFO.
    Vga { width: u16, height: u16 },
}

impl Display {
    pub fn size(self) -> (usize, usize) {
        match self {
            Display::Internal => (1152, 864),
            Display::Vga { width, height } => (width as usize, height as usize),
        }
    }

    /// Bitmap pages (seg12: (w*h >> 12) + 1; the 19-inch display has F4h).
    pub fn pages(self) -> u32 {
        match self {
            Display::Internal => 0xf4,
            Display::Vga { width, height } => ((width as u32 * height as u32) >> 12) + 1,
        }
    }

    /// Real word address of the display control block.
    pub fn dcb(self) -> u32 {
        match self {
            Display::Internal => 0xff * 256,
            Display::Vga { .. } => self.pages() * 256 + 8,
        }
    }
}

/// Boot device letter on TCALLEE's command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boot {
    Floppy,
    Disk,
    Ether,
    Other,
}

/// What the host is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    /// Mesa asked to power off (cause 9); TCALLEE has exited.
    Shutdown,
    /// TCALLEE stopped with a fatal error.
    Failed,
}

pub struct HostConfig {
    pub display: Display,
    pub boot: Boot,
    pub id: [u8; 6],
    pub ether: bool,
    pub serial: bool,
    pub printer: bool,
    pub fifo_depth: u32,
    /// Host folders served to PC File Access as the PC's drives.
    pub pc_drives: super::bft::Drives,
}

/// The rigid disk: a PC file, BTYDSK01.DSK, 2 heads x 16 sectors per
/// cylinder of 512 bytes, ending with the board's 6-byte processor ID.
pub struct DiskFile {
    pub path: PathBuf,
    file: File,
    pub cylinders: u32,
}

impl DiskFile {
    pub fn open(path: &std::path::Path) -> std::io::Result<DiskFile> {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        let len = file.metadata()?.len();
        Ok(DiskFile { path: path.to_path_buf(), file, cylinders: (len >> 14) as u32 })
    }

    /// The last six bytes: the encoded processor ID of the board the disk
    /// belongs to; all zeros until TCALLEE first runs with it.
    pub fn trailer(&mut self) -> std::io::Result<[u8; 6]> {
        let mut id = [0u8; 6];
        self.file.seek(SeekFrom::End(-6))?;
        self.file.read_exact(&mut id)?;
        Ok(id)
    }

    /// TCALLEE's check (20:008C): bind a new disk to this board, refuse a
    /// disk bound to another.
    pub fn bind(&mut self, id: [u8; 6]) -> Result<(), String> {
        let t = self.trailer().map_err(|e| e.to_string())?;
        if t == [0; 6] {
            self.file.seek(SeekFrom::End(-6)).and_then(|_| self.file.write_all(&encode_id(id))).map_err(|e| e.to_string())?;
            return Ok(());
        }
        if decode_id(t) != id {
            return Err(format!(
                "{} belongs to another ViewBoard (processor ID {}); re-bind it to this machine in Settings ▸ Storage or with --rebind-disk",
                self.path.display(),
                decode_id(t).iter().map(|b| format!("{b:02X}")).collect::<String>()
            ));
        }
        Ok(())
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(lba * 512))?;
        self.file.read_exact(buf)
    }

    fn write(&mut self, lba: u64, buf: &[u8]) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(lba * 512))?;
        self.file.write_all(buf)
    }

    /// Make a new disk file as INSTALL.EXE does: BOOTPAGE.DAT at the start,
    /// MB megabytes in all, then a six-byte trailer of zeros (TCALLEE binds
    /// the disk to the board on its first run).
    pub fn create(path: &std::path::Path, megabytes: u32, bootpage: &[u8]) -> std::io::Result<()> {
        let len = megabytes as u64 * 1024 * 1024;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        f.set_len(len + 6)?;
        f.write_all(bootpage)?;
        Ok(())
    }
}

/// The nibble substitution of TCALLEE's trailer codec (17:0000).
const NIBBLE: [u8; 16] = [6, 1, 0xb, 4, 0, 8, 2, 3, 0xa, 7, 9, 0xe, 0xd, 0xf, 0xc, 5];

/// Encode a processor ID for the disk trailer (17:0108).
pub fn encode_id(id: [u8; 6]) -> [u8; 6] {
    let d = id.map(|b| NIBBLE[(b >> 4) as usize] << 4 | NIBBLE[(b & 15) as usize]);
    [d[1], !d[3], d[5], !d[4], d[2], !d[0]]
}

pub fn decode_id(t: [u8; 6]) -> [u8; 6] {
    let d = [!t[5], t[0], t[4], !t[1], !t[3], t[2]];
    let inv = |n: u8| NIBBLE.iter().position(|&x| x == n).unwrap() as u8;
    d.map(|b| inv(b >> 4) << 4 | inv(b & 15))
}

/// A Mesa long pointer, as a virtual word address (0 = NIL).
pub(super) type Va = u32;

/// One of the agents' work lists (seg73 / seg62): 8 words, the host's
/// "current" pointer at +4, the lock bit at +6, an in-use flag at +7.
#[derive(Clone, Copy)]
struct Queue(u32);

impl Queue {
    fn init(self, b: &mut Board, lock: u16) {
        for i in 0..8 {
            b.set_word(self.0 + i, 0);
        }
        b.set_word(self.0 + 6, lock);
    }

    fn lock_mask(self, b: &Board) -> u16 {
        b.word(self.0 + 6)
    }

    fn current(self, b: &Board) -> Va {
        read_lp(b, self.0 + 4)
    }
}

pub(super) fn read_lp(b: &Board, a: u32) -> Va {
    ((b.word(a + 1) as u32 & 0xff) << 16) | b.word(a) as u32
}

pub(super) fn write_lp(b: &mut Board, a: u32, va: Va) {
    b.set_word(a, va as u16);
    b.set_word(a + 1, (va >> 16) as u16);
}

/// The real word address of virtual word `va`, through the page map.
pub fn translate(b: &Board, va: Va) -> Option<u32> {
    let vp = va >> 8;
    if vp >= MAP_PAGES * 256 {
        return None;
    }
    let e = b.word(MAP + vp);
    if e & 0xe0 == 0x60 {
        return None;
    }
    let rp = ((e as u32 & 0x1f) << 8) | (e as u32 >> 8);
    Some(rp * 256 + (va & 0xff))
}

/// Read `n` bytes of Mesa virtual memory from byte offset `off` of the
/// buffer at word `va` (bytes in Mesa order: high byte first).
pub(super) fn vread(b: &Board, va: Va, off: usize, n: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(n);
    for i in off..off + n {
        let a = translate(b, va + (i / 2) as u32)?;
        let w = b.word(a);
        out.push(if i & 1 == 0 { (w >> 8) as u8 } else { w as u8 });
    }
    Some(out)
}

pub(super) fn vwrite(b: &mut Board, va: Va, off: usize, data: &[u8]) -> Option<()> {
    for (k, &d) in data.iter().enumerate() {
        let i = off + k;
        let a = translate(b, va + (i / 2) as u32)?;
        let w = b.word(a);
        b.set_word(a, if i & 1 == 0 { (w & 0x00ff) | (d as u16) << 8 } else { (w & 0xff00) | d as u16 });
    }
    Some(())
}

/// Advance a data pointer by `words`, carrying from the word offset into
/// the page number as the agents do.
fn advance(va: Va, words: u32) -> Va {
    (va + words) & 0xff_ffff
}

// ---------------------------------------------------------------------------

/// Serial (RS-232C) agent state, COM-port semantics.
struct Serial {
    link: crate::host::serial::Link,
    /// Command 0200h (start) given, and not stopped since: both threads
    /// process their lists only while started.
    started: bool,
    /// setParameters chose an asynchronous line: the rx thread reads.
    async_line: bool,
    abort_rx: bool,
    /// w1Bh's low byte as of setParameters: 4 makes short reads succeed.
    correspondent: u8,
    /// The DCB's read timeout, ns.
    rx_timeout: u64,
    /// An rx pass is running (w15h = 0 meanwhile).
    rx_pass: bool,
    /// Bytes received so far into the current receive IOCB, and when the
    /// read times out.
    rx_fill: usize,
    rx_deadline: Option<u64>,
    /// The next device-status poll.
    status_at: u64,
}

pub struct Host {
    pub cfg: HostConfig,
    pub state: State,
    pub message: String,
    /// Cause bits taken from the board but not yet served.
    pending: u32,
    /// Notify bits waiting for the system-block lock.
    notify_pending: u16,
    /// Emulated time, nanoseconds.
    now: u64,
    /// Pilot time at `now` = 0.
    clock_base: i64,
    last_clock_second: i64,
    // processor agent
    pub mp: Option<u16>,
    mp_until: Option<u64>,
    // keyboard and mouse
    ctrl_alt: u8,
    pub mouse: (i32, i32),
    mouse_dirty: bool,
    /// The latest positions written to the mouse block, to tell when
    /// Pilot's cursor is following the mouse.
    mouse_seen: VecDeque<(i32, i32)>,
    pub buttons: [bool; 3],
    // storage
    pub floppy: Option<FloppyImage>,
    pub disk: Option<DiskFile>,
    // ether
    link: Box<dyn crate::host::net::PacketLink>,
    pub station: [u8; 6],
    rx_ring: VecDeque<Vec<u8>>,
    rx_posted: bool,
    missed: u16,
    /// When Mesa last transmitted, if the host may wait for the answer.
    awaiting: Option<u64>,
    /// No frame goes into a freshly posted receive buffer before this time.
    rx_ready_at: u64,
    /// While Mesa waits for a reply: the real time the hold ends.
    hold_until: Option<std::time::Instant>,
    /// After unanswered waits, no waits before this emulated time.
    waits_off_until: u64,
    /// How long waits are turned off for next time.
    waits_off: u64,
    /// Unanswered waits since the last answered one.
    unanswered: u32,
    ether_running: bool,
    pub frames_sent: u64,
    // beeper
    pub beep: Option<f64>,
    /// The end of the current DosBeep slice.
    beep_until: u64,
    // parallel
    printer: crate::host::serial::Link,
    printer_open: bool,
    // serial
    serial: Option<Serial>,
    // streams
    streams: super::streams::Streams,
    // display
    pub fb: Framebuffer,
    /// Host-VGA image of the bitmap as DSP has copied it (0/1 per pixel).
    vga: Vec<u16>,
    cursor: [u16; 16],
    cursor_at: (i32, i32),
    ink_black: bool,
    /// What `render` last drew: the bitmap words (without the cursor), the
    /// cursor (shape, clamped position) and the polarity.
    shown: Vec<u16>,
    shown_cursor: Option<([u16; 16], (i32, i32))>,
    shown_ink: Option<bool>,
    pub frame_dirty: bool,
    /// DUNNOCK_VB_TRACE: log the host's traffic with the board.
    trace: bool,
    /// DUNNOCK_VB_DISKLOG: log every disk IOCB.
    disk_log: bool,
}

impl Host {
    /// Plug the host ends of the printer, serial and Ethernet lines in
    /// again where `new` changes them from `old`. A serial port the board
    /// was not told of at its start stays away until the next reset.
    pub fn replug(&mut self, failures: &mut crate::machine::Failures, old: &crate::config::Config, new: &crate::config::Config) {
        crate::machine::replug(failures, "Printer", &old.dce, &new.dce, &mut self.printer);
        if let Some(s) = self.serial.as_mut() {
            crate::machine::replug(failures, "Serial", &old.rs232, &new.rs232, &mut s.link);
        }
        if old.network_differs(new) {
            self.link = Box::new(crate::host::net::NullLink);
            self.link = crate::host::net::link_for(new, self.cfg.id);
        }
    }

    pub fn new(cfg: HostConfig, now: u64, tod: i64, link: Box<dyn crate::host::net::PacketLink>, printer: crate::host::serial::Link, serial: Option<crate::host::serial::Link>) -> Host {
        let (w, h) = cfg.display.size();
        let station = cfg.id;
        Host {
            serial: serial.filter(|_| cfg.serial).map(|link| Serial { link, started: false, async_line: false, abort_rx: false, correspondent: 0, rx_timeout: 4_010_000_000, rx_pass: false, rx_fill: 0, rx_deadline: None, status_at: 0 }),
            streams: super::streams::Streams::new(cfg.pc_drives.clone(), std::env::var_os("DUNNOCK_VB_TRACE").is_some()),
            cfg,
            state: State::Running,
            message: String::new(),
            pending: 0,
            notify_pending: 0,
            now,
            clock_base: tod - (now / 1_000_000_000) as i64,
            last_clock_second: 0,
            mp: None,
            mp_until: None,
            ctrl_alt: 0,
            mouse: (0, 0),
            mouse_dirty: false,
            mouse_seen: VecDeque::new(),
            buttons: [false; 3],
            floppy: None,
            disk: None,
            link,
            station,
            rx_ring: VecDeque::new(),
            rx_posted: false,
            missed: 0,
            awaiting: None,
            rx_ready_at: 0,
            hold_until: None,
            waits_off_until: 0,
            waits_off: WAITS_OFF_NS,
            unanswered: 0,
            ether_running: true,
            frames_sent: 0,
            beep: None,
            beep_until: 0,
            printer,
            printer_open: false,
            fb: Framebuffer::new(w, h),
            vga: vec![0; w * h / 16],
            cursor: [0xffff; 16],
            cursor_at: (0, 0),
            ink_black: false,
            shown: Vec::new(),
            shown_cursor: None,
            shown_ink: None,
            frame_dirty: true,
            trace: std::env::var_os("DUNNOCK_VB_TRACE").is_some(),
            disk_log: std::env::var_os("DUNNOCK_VB_DISKLOG").is_some(),
        }
    }

    fn pilot_time(&self) -> i64 {
        self.clock_base + (self.now / 1_000_000_000) as i64
    }

    fn fail(&mut self, msg: String) {
        if self.state == State::Running {
            eprintln!("viewboard: {msg}");
            self.message = msg;
            self.state = State::Failed;
        }
    }

    // --- board register sequences (TCALLEE seg2's routines) ---

    /// ord15 / ord7: stop the processor, disable host interrupts.
    fn halt(b: &mut Board) {
        match b.bus {
            Bus::Isa => {
                b.write_target(0xe020, 0x0080);
                b.write_target(0xe104, 0x0001);
            }
            Bus::Mca => {
                b.write_target(0xf010, 0x0100);
                b.write_data(0);
                b.write_target(0xf010, 0x0001);
            }
        }
    }

    /// ord18 / ord10: before loading microcode.
    fn preload(b: &mut Board) {
        match b.bus {
            Bus::Isa => {
                b.write_target(0xe104, 1);
                b.write_target(0xe014, 0x44);
                b.write_target(0xe400, 0xc000);
            }
            Bus::Mca => {
                b.write_target(0xf010, 1);
                b.write_target(0xe200, 0);
            }
        }
    }

    /// ord17 / ord9 (init microcode) and ord16 / ord8 (Mesa): release the
    /// processor at microaddress 0.
    fn start(b: &mut Board, mesa: bool) {
        match b.bus {
            Bus::Isa => {
                for (r, v) in [(0xe020, 0x8000), (0xe106, 0x1000), (0xc206, 0x8000), (0xe014, 0x40), (0xe104, 1), (0xe104, 9), (0xe104, 0)] {
                    b.write_target(r, v);
                }
            }
            Bus::Mca if mesa => {
                for (r, v) in [(0xf001, 0), (0xe040, 0x1f), (0xe080, 0x40), (0xf010, 0x8001), (0xf010, 0x0009), (0xf010, 0x4000)] {
                    b.write_target(r, v);
                }
            }
            Bus::Mca => {
                for (r, v) in [(0xf001, 0), (0xe200, 0), (0xe002, 0), (0xe040, 0x1f), (0xe080, 0x44), (0xf010, 0x4001), (0xf010, 0xc001), (0xf010, 0x4009), (0xf010, 0x4008)] {
                    b.write_target(r, v);
                }
            }
        }
    }

    /// ord24 / ord11: the doorbell (the processor's Mesa interrupt).
    fn doorbell(b: &mut Board) {
        match b.bus {
            Bus::Isa => {
                b.write_target(0xe020, 0x4000);
                b.write_target(0xe020, 0x0040);
            }
            Bus::Mca => {
                b.write_target(0xf010, 0x6000);
                b.write_target(0xf010, 0x4000);
            }
        }
    }

    /// BDD's interrupt acknowledge.
    fn ack(b: &mut Board) {
        match b.bus {
            Bus::Isa => b.write_target(0xe020, 0x0020),
            Bus::Mca => {
                b.write_target(0xf010, 0xc000);
                b.write_target(0xf010, 0x4000);
            }
        }
    }

    /// Whether Mesa holds IORegion lock bit(s) `mask`.
    fn mesa_holds(b: &Board, mask: u16) -> bool {
        b.word(IOR) & mask != 0
    }

    /// btycom07: OR `bits` into the system block's notify word under its
    /// lock, then ring the doorbell.
    fn notify(&mut self, b: &mut Board, bits: u16) {
        self.notify_pending |= bits;
        self.flush_notify(b);
    }

    fn flush_notify(&mut self, b: &mut Board) {
        if self.notify_pending == 0 {
            return;
        }
        let lock = b.word(SYS);
        if Self::mesa_holds(b, lock) {
            if self.trace {
                eprintln!("  [{:.4}] notify {:04x} postponed: Mesa holds lock", self.now as f64 / 1e9, self.notify_pending);
            }
            return;
        }
        let w = b.word(SYS + 1);
        if self.trace {
            eprintln!("  [{:.4}] notify {:04x} (w1 was {w:04x}, IOR {:04x})", self.now as f64 / 1e9, self.notify_pending, b.word(IOR));
        }
        b.set_word(SYS + 1, w | self.notify_pending);
        self.notify_pending = 0;
        Self::doorbell(b);
    }

    // -----------------------------------------------------------------
    // Boot (mgrmain)

    /// Everything TCALLEE does from start-up to releasing the processor
    /// into BTYMESA.  `roms` supplies BTYINIT.MMC, BTYMESA.MMC and
    /// BTYGERM.DAT.
    pub fn boot(&mut self, b: &mut Board, btyinit: &[u8], btymesa: &[u8], germ: &[u8]) -> Result<(), String> {
        Self::halt(b);
        // The memory test leaves memory zeroed.
        b.ram.iter_mut().for_each(|x| *x = 0);
        self.build_map(b);
        self.build_ioregion(b);
        if let Display::Vga { .. } = self.cfg.display {
            self.dsp_preinit(b);
        }
        // btyinit (6:0CF8).
        b.set_word(SYS, 0x0100);
        b.set_word(SYS + 1, 0);
        b.set_word(SYS + 2, 0);
        b.set_word(SYS + 3, 0);
        b.set_word(SYS + 15, 0x0101);
        b.set_word(SYS + 16, 0x0201);
        Self::preload(b);
        b.load_mmc(btyinit)?;
        // Preset the shutdown cause, which the semaphore the manager waits
        // on also answers.
        b.set_word(SYS + 2, b.word(SYS + 2) | 1 << cause::SHUTDOWN);
        Self::start(b, false);
        let mut n = 0;
        while !b.irq_line() {
            b.run(256);
            n += 1;
            if n > 400_000 {
                return Err("BTYINIT microcode did not interrupt the PC".into());
            }
        }
        Self::ack(b);
        b.set_word(SYS + 2, 0);
        b.set_word(SYS + 3, 0);
        Self::halt(b);
        // 6:0E00: the Mesa microcode.
        b.load_mmc(btymesa)?;
        // 6:04F8: the germ, then its boot request.
        for (vp, page) in germ.chunks(512).enumerate() {
            let a = translate(b, (vp as u32) << 8).ok_or("germ page unmapped")?;
            for (i, w) in page.chunks(2).enumerate() {
                b.set_word(a + i as u32, u16::from_be_bytes([w[0], *w.get(1).unwrap_or(&0)]));
            }
        }
        let (m0, m200) = (b.word(MAP), b.word(MAP + 0x200));
        b.set_word(MAP, m200);
        b.set_word(MAP + 0x200, m0);
        self.boot_request(b)?;
        // Agents, in mgrmain's order.
        self.init_floppy(b);
        self.init_disk(b);
        self.init_prc(b);
        for i in 0..7 {
            b.set_word(KBD + i, 0xffff);
        }
        b.set_word(MOU, 0);
        b.set_word(MOU + 1, 0);
        b.set_word(MOU + 2, 0x8000);
        Queue(PLL + 4).init(b, 0x2000);
        b.set_word(PLL, 0x1000);
        b.set_word(PLL + 12, self.cfg.printer as u16);
        b.set_word(BEP, 0);
        b.set_word(BEP + 1, 0x4000);
        self.init_ether(b);
        if self.serial.is_some() {
            self.init_serial(b);
        }
        self.streams.boot(b);
        self.dsp_init(b);
        // ord16: run Mesa.
        Self::start(b, true);
        Ok(())
    }

    /// 6:0A0C: the page map.
    fn build_map(&self, b: &mut Board) {
        let entry = |r: u32| ((r & 0xff) << 8 | r >> 8) as u16;
        let (disp_v, n, disp_real) = match self.cfg.display {
            Display::Internal => (0xffu32, 1u32, 0xffu32),
            Display::Vga { .. } => (0xfd, 2, self.cfg.display.pages()),
        };
        let io_start = if self.cfg.display.pages() + 2 <= 0xff || n == 1 { IOR_PAGE } else { 0x100 };
        let mapped = (UNITS - 1) * 256 - MAP_PAGES + n + 1;
        let total = MAP_PAGES * 256;
        let (mut r, mut v) = (0x100u32, 0u32);
        while v < mapped {
            if r == 0x400 {
                r = 0x400 + MAP_PAGES;
                continue;
            }
            if io_start >= 0x100 && r == io_start {
                r += n;
                continue;
            }
            if v == disp_v {
                b.set_word(MAP + v, entry(disp_real));
                v += 1;
                continue;
            }
            if v == IOR_PAGE {
                for x in io_start..io_start + n {
                    b.set_word(MAP + v, entry(x));
                    v += 1;
                }
                continue;
            }
            b.set_word(MAP + v, entry(r));
            v += 1;
            r += 1;
        }
        while v < total {
            b.set_word(MAP + v, 0x0060);
            v += 1;
        }
    }

    /// 6:0000: the IORegion header.
    fn build_ioregion(&self, b: &mut Board) {
        for i in 0..0xfc {
            b.set_word(IOR + i, 0);
        }
        let lp = |off: u32| (IOR_PAGE << 8) | off;
        let blocks: [(u32, u32); 10] = [(2, 0x22), (4, 0x25), (6, 0x36), (8, 0x66), (10, 0x77), (12, 0x7e), (14, 0x83), (16, 0xa0), (18, 0xa2), (22, 0xaf)];
        for (h, off) in blocks {
            write_lp(b, IOR + h, lp(off));
        }
        if self.cfg.serial {
            write_lp(b, IOR + 24, lp(0xba));
        }
        let dcb = match self.cfg.display {
            Display::Internal => 0xff00,
            Display::Vga { .. } => 0xfd08,
        };
        write_lp(b, IOR + 20, dcb);
    }

    /// The germ's boot request at virtual page 3, word A0h (6:0636).
    fn boot_request(&mut self, b: &mut Board) -> Result<(), String> {
        let a = translate(b, 0x3a0).ok_or("boot request page unmapped")?;
        let mut set = |i: u32, v: u16| b.set_word(a + i, v);
        set(0, 0x072e);
        match self.cfg.boot {
            Boot::Floppy => {
                set(1, 0);
                set(2, 0x0001);
                set(9, 0);
                set(10, 0);
                // 6:0752: bytes 44h-47h of cylinder 4, head 0, sector 1.
                let s = self.floppy.as_ref().and_then(|f| f.track(4, 0)).and_then(|t| t.find(1).map(|i| t.sectors[i].data.clone()));
                let Some(s) = s.filter(|s| s.len() >= 0x48) else {
                    return Err("no floppy to boot from".into());
                };
                b.set_word(a + 11, u16::from_be_bytes([s[0x44], s[0x45]]));
                b.set_word(a + 12, u16::from_be_bytes([s[0x46], s[0x47]]));
            }
            Boot::Disk => {
                for (i, v) in [(1, 0x0002), (2, 0x0040), (9, 0), (10, 0), (11, 0), (12, 0)] {
                    set(i, v);
                }
            }
            Boot::Ether => {
                for (i, v) in [(1, 0), (2, 6), (4, 0), (5, 0xaa00), (6, 0x0e20), (7, 0), (8, 0), (9, 0xffff), (10, 0xffff), (11, 0xffff), (12, 0x000a)] {
                    set(i, v);
                }
            }
            Boot::Other => {
                for (i, v) in [(1, 0), (2, 7), (4, 0), (5, 0), (6, 0)] {
                    set(i, v);
                }
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // Service

    /// Advance host time; serve the board's interrupt and the periodic
    /// work of the agents.  Called between slices of processor time.
    pub fn service(&mut self, b: &mut Board, now: u64) {
        self.now = now;
        if self.state != State::Running {
            return;
        }
        if b.irq_line() {
            // BDD's interrupt handler: acknowledge, take the cause bits under
            // the system block's lock.
            let lock = b.word(SYS);
            if !Self::mesa_holds(b, lock) {
                Self::ack(b);
                self.pending |= b.word(SYS + 2) as u32 | (b.word(SYS + 3) as u32) << 16;
                b.set_word(SYS + 2, 0);
                b.set_word(SYS + 3, 0);
            }
        }
        self.flush_notify(b);
        let mut p = self.pending;
        while p != 0 {
            let n = p.trailing_zeros();
            p &= !(1 << n);
            if self.serve(b, n) {
                self.pending &= !(1 << n);
            }
        }
        self.tick(b);
    }

    /// Serve cause `n`; false to retry later (a lock Mesa holds).
    fn serve(&mut self, b: &mut Board, n: u32) -> bool {
        if self.trace {
            eprintln!("[{:.3}] cause {n} (NIA {:03x}, cycles {})", self.now as f64 / 1e9, b.nia(), b.cycles);
        }
        match n {
            cause::DISK => self.disk_pass(b),
            cause::FLOPPY => self.floppy_pass(b),
            cause::ETHER_RX => self.ether_rx_kick(b),
            cause::ETHER_TX => self.ether_tx_pass(b),
            cause::PARALLEL => self.parallel_pass(b),
            cause::MP => {
                self.mp_update(b);
                true
            }
            cause::BEEPER => {
                // bepagent: DosBeep(w0, 80 ms) while w0 is not 0.
                let f = b.word(BEP);
                if f != 0 && self.beep.is_none() {
                    self.beep = Some(f as f64);
                    self.beep_until = self.now + BEEP_SLICE_NS;
                }
                true
            }
            cause::MOUSE => {
                // Set the mouse position: copy newX/newY.
                let (x, y) = (b.word(MOU + 3), b.word(MOU + 4));
                b.set_word(MOU, x);
                b.set_word(MOU + 1, y);
                self.mouse = (x as i16 as i32, y as i16 as i32);
                self.note_mouse();
                true
            }
            cause::SET_TIME => {
                let t = (b.word(SYS + 13) as u32 | (b.word(SYS + 14) as u32) << 16) as i64;
                self.clock_base = t - (self.now / 1_000_000_000) as i64;
                b.set_word(SYS + 11, b.word(SYS + 13));
                b.set_word(SYS + 12, b.word(SYS + 14));
                true
            }
            cause::SHUTDOWN => {
                Self::halt(b);
                self.state = State::Shutdown;
                self.message = "XGV has shut down".into();
                true
            }
            cause::STREAMS => self.streams_command(b),
            cause::SERIAL_RX => self.serial_rx_kick(b),
            cause::SERIAL_TX => self.serial_tx_pass(b),
            cause::SERIAL_CMD => self.serial_command(b),
            cause::DISPLAY => {
                self.drain_fifo(b);
                true
            }
            // TTY: TCALLEE's ttymain only re-arms its semaphore on this kick
            // (37:016e); the command dispatcher (seg38:0000) is never
            // called, so the TTY port (which Pilot's TTYPortHeadBounty and
            // the local draft printer's "Serial" interface would use) never
            // works, and the host presents no TTY block.
            cause::TTY => true,
            _ => true,
        }
    }

    /// Periodic host work: the clock, the MP-code timer, the beeper, the
    /// mouse and the network.
    fn tick(&mut self, b: &mut Board) {
        let t = self.pilot_time();
        if t != self.last_clock_second {
            self.last_clock_second = t;
            if self.trace {
                eprintln!("[{:.3}] NIA {:03x} macro {} cycles {} IOR {:04x}/{:04x} sys {:04x} {:04x} {:04x} {:04x} mp {:04x} irq {}", self.now as f64 / 1e9, b.nia(), b.cp.instructions, b.cycles, b.word(IOR), b.word(IOR + 1), b.word(SYS), b.word(SYS + 1), b.word(SYS + 2), b.word(SYS + 3), b.word(PRC), b.irq_line());
            }
            b.set_word(SYS + 11, t as u16);
            b.set_word(SYS + 12, (t >> 16) as u16);
        }
        if let Some(u) = self.mp_until {
            if self.now >= u {
                self.mp_until = None;
                b.set_word(PRC + 2, 0);
            }
        }
        if self.beep.is_some() && self.now >= self.beep_until {
            let f = b.word(BEP);
            self.beep = (f != 0).then_some(f as f64);
            self.beep_until = self.now + BEEP_SLICE_NS;
        }
        if self.mouse_dirty {
            self.mouse_dirty = false;
            b.set_word(MOU, self.mouse.0 as u16);
            b.set_word(MOU + 1, self.mouse.1 as u16);
            self.note_mouse();
        }
        self.ether_poll(b);
        self.printer.poll();
        self.serial_poll(b);
        if let Display::Vga { .. } = self.cfg.display {
            self.drain_fifo(b);
        }
    }

    // -----------------------------------------------------------------
    // Processor agent and clock

    fn init_prc(&mut self, b: &mut Board) {
        b.set_word(SYS, 0x0100);
        for i in 1..4 {
            b.set_word(SYS + i, 0);
        }
        let id = self.cfg.id;
        for i in 0..3 {
            b.set_word(SYS + 4 + i as u32, u16::from_be_bytes([id[2 * i], id[2 * i + 1]]));
        }
        b.set_word(SYS + 7, MAP_PAGES as u16);
        b.set_word(SYS + 8, (UNITS * 256) as u16);
        b.set_word(SYS + 10, 1);
        b.set_word(SYS + 15, 0x0101);
        b.set_word(SYS + 16, 0x0201);
        let t = self.pilot_time();
        self.last_clock_second = t;
        b.set_word(SYS + 11, t as u16);
        b.set_word(SYS + 12, (t >> 16) as u16);
        b.set_word(PRC + 1, 0x2000);
        b.set_word(PRC + 2, 0);
    }

    /// The MP thread: show the 4-digit code in the cursor for 5 seconds.
    fn mp_update(&mut self, b: &mut Board) {
        b.set_word(PRC + 2, 1);
        // TCALLEE reads the word as a PC word.
        let v = b.word(PRC).swap_bytes();
        self.mp = Some(v);
        if self.trace {
            eprintln!("  MP {v:04}");
        }
        let d = [(v / 1000) % 10, (v / 100) % 10, (v / 10) % 10, v % 10];
        let dcb = self.cfg.display.dcb();
        for j in 0..8 {
            let top = (DIGITS[d[0] as usize][j] as u16) << 8 | DIGITS[d[1] as usize][j] as u16;
            let bottom = ((DIGITS[d[2] as usize][j] >> 3) as u16) << 8 | (DIGITS[d[3] as usize][j] >> 3) as u16;
            b.set_word(dcb + 0x80 + j as u32, top);
            b.set_word(dcb + 0x88 + j as u32, bottom);
        }
        // Mntshape: the display program redraws the cursor.
        self.load_cursor(b);
        self.mp_until = Some(self.now + 5_000_000_000);
    }

    // -----------------------------------------------------------------
    // Keyboard and mouse

    /// A PC key: kbdmon's translation into the Level V bitmap.
    pub fn key(&mut self, b: &mut Board, key: crate::input::Key, down: bool) {
        use crate::input::Key::*;
        let bit = match key {
            LCtrl | RCtrl => Some(1),
            LAlt | RAlt => Some(2),
            _ => None,
        };
        if let Some(m) = bit {
            if down {
                self.ctrl_alt |= m;
            } else {
                self.ctrl_alt &= !m;
            }
            return;
        }
        // Makes while Ctrl or Alt is held go to OS/2.
        if down && self.ctrl_alt != 0 {
            return;
        }
        let Some((e0, code)) = super::keyboard::scan_code(key) else { return };
        let Some((n, toggle)) = super::keyboard::translate(e0, code) else { return };
        let a = KBD + n as u32 / 16;
        let mask = 0x8000u16 >> (n % 16);
        let w = b.word(a);
        b.keys.changed(a);
        if toggle {
            if down {
                b.set_word(a, w ^ mask);
            }
        } else if down {
            b.set_word(a, w & !mask);
        } else {
            b.set_word(a, w | mask);
        }
    }

    /// Remember a mouse position Mesa has been given.
    fn note_mouse(&mut self) {
        if self.mouse_seen.len() >= 64 {
            self.mouse_seen.pop_front();
        }
        self.mouse_seen.push_back(self.mouse);
    }

    /// Mouse motion in mickeys: added as is, clamped at 0.
    pub fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.mouse.0 = ((self.mouse.0 + dx) as i16).max(0) as i32;
        self.mouse.1 = ((self.mouse.1 + dy) as i16).max(0) as i32;
        self.mouse_dirty = true;
    }

    /// Buttons: left = Point; right and middle = Adjust (Menu is never
    /// pressed).  They live in the keyboard bitmap, bits 13-15.
    pub fn mouse_button(&mut self, b: &mut Board, i: usize, down: bool) {
        self.buttons[i] = down;
        let mut w = b.word(KBD) | 0x0007;
        if self.buttons[0] {
            w &= !0x0004;
        }
        if self.buttons[1] || self.buttons[2] {
            w &= !0x0002;
        }
        b.set_word(KBD, w);
    }

    // -----------------------------------------------------------------
    // Floppy agent

    fn init_floppy(&mut self, b: &mut Board) {
        b.set_word(FPY, 0x0200);
        b.set_word(FPY + 2, 0);
        b.set_word(FPY + 3, 0);
        Queue(FPY + 4).init(b, 0x0400);
        // Drive A, 1.44 MB, owned by Bounty; B takes A's type; C and D none.
        let open = self.floppy.is_some();
        let units: [[u16; 9]; 4] = [
            [0x17, 80, 2, 18, 1, 0, 1, 2, if open { 0x0d } else { 0x05 }],
            [0x17, 80, 2, 18, 0, 1, 1, 2, 0],
            [0x15, 80, 2, 15, 0, 1, 1, 2, 0],
            [0x15, 80, 2, 15, 0, 1, 1, 2, 0],
        ];
        for (u, d) in units.iter().enumerate() {
            for (i, &v) in d.iter().enumerate() {
                b.set_word(FPY + 12 + 9 * u as u32 + i as u32, v);
            }
        }
    }

    /// The drive's open flag follows the image.
    pub fn floppy_changed(&mut self, b: &mut Board) {
        let d = FPY + 12;
        let f = b.word(d + 8);
        b.set_word(d + 8, if self.floppy.is_some() { f | 0x08 } else { f & !0x08 });
        if self.floppy.is_none() {
            b.set_word(d + 4, 0);
            b.set_word(d + 5, 1);
        }
    }

    fn floppy_pass(&mut self, b: &mut Board) -> bool {
        let q = Queue(FPY + 4);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return false;
        }
        b.set_word(FPY + 3, 0);
        let mut iocb = q.current(b);
        if self.trace {
            eprintln!("  floppy pass: head {iocb:06x} stop {} mask {:04x}", b.word(FPY + 2), b.word(FPY + 1));
        }
        while iocb != 0 && b.word(FPY + 2) != 1 {
            let Some(base) = translate(b, iocb) else {
                self.fail(format!("floppy IOCB at {iocb:#x} unmapped"));
                return true;
            };
            let unit = b.word(base);
            if unit >= 4 {
                self.fail(format!("floppy IOCB for unit {unit}"));
                return true;
            }
            let d = FPY + 12 + 9 * unit as u32;
            let owned = b.word(d + 8) & 1 != 0;
            let status = if !owned || unit != 0 || self.floppy.is_none() {
                3
            } else {
                match b.word(base + 1) {
                    0 | 3 => {
                        b.set_word(base + 12, 0);
                        b.set_word(base + 15, 0);
                        1
                    }
                    1 => self.floppy_rw(b, base, d, false),
                    2 => self.floppy_rw(b, base, d, true),
                    4 => self.floppy_probe(b, base, d),
                    5 => self.floppy_format(b, base, d),
                    _ => 0x0c,
                }
            };
            if status == 3 {
                b.set_word(d + 4, 0);
                b.set_word(d + 5, 1);
            } else {
                b.set_word(d + 4, 1);
            }
            if self.trace {
                let w: Vec<String> = (0..16).map(|i| format!("{:04x}", b.word(base + i))).collect();
                eprintln!("  floppy IOCB {iocb:06x} -> status {status}: {}", w.join(" "));
            }
            let next = read_lp(b, base + 13);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 11, status);
            let bits = b.word(FPY + 1);
            self.notify(b, bits);
            iocb = next;
        }
        b.set_word(FPY + 3, b.word(FPY + 2));
        true
    }

    /// Read (or write) sectors; returns the status.  OS/2 errors: 21 not
    /// ready, 27 sector not found, 19 write protected.
    fn floppy_rw(&mut self, b: &mut Board, base: u32, d: u32, write: bool) -> u16 {
        let (cyls, heads) = (b.word(d + 1) as u32, b.word(d + 2) as u32);
        let mut cyl = b.word(base + 2) as u32;
        let hs = b.word(base + 3);
        let (mut head, mut sec) = ((hs >> 8) as u32, (hs & 0xff) as u32);
        let mut ptr = read_lp(b, base + 4);
        let ctl = b.word(base + 6);
        let adv = ctl & 0x8000 != 0;
        let mut count = b.word(base + 7) as u32;
        let wps = b.word(base + 9) as usize;
        let spt = b.word(base + 10) as u32;
        let (mut status, mut err) = (1u16, 0u16);
        if wps > 256 {
            self.fail("floppy transfer longer than a sector".into());
            return 0x0e;
        }
        let img = self.floppy.as_mut().unwrap();
        while count != 0 {
            if !(cyl < cyls && head < heads && sec >= 1 && sec <= spt) {
                status = 0x0c;
                break;
            }
            let n = count.min(spt - sec + 1);
            if write {
                if img.write_protected {
                    err = 19;
                    status = 0x0a;
                    break;
                }
                let save = ptr;
                let mut ok = true;
                let mut p = ptr;
                for i in 0..n {
                    let data = vread(b, p, 0, wps * 2).unwrap_or_default();
                    let Some(t) = img.track_mut(cyl as usize, head as usize) else {
                        ok = false;
                        break;
                    };
                    let Some(k) = t.find((sec + i) as u8) else {
                        ok = false;
                        break;
                    };
                    let s = &mut t.sectors[k];
                    let len = data.len().min(s.data.len());
                    s.data[..len].copy_from_slice(&data[..len]);
                    s.crc_error = false;
                    if adv {
                        p = advance(p, wps as u32);
                    }
                }
                img.modified = true;
                if !ok {
                    ptr = save;
                    err = 27;
                    status = 0x0e;
                    break;
                }
                ptr = p;
            } else {
                let mut bad = false;
                for i in 0..n {
                    let s = img.track(cyl as usize, head as usize).and_then(|t| t.find((sec + i) as u8).map(|k| t.sectors[k].clone()));
                    let data = match s {
                        Some(s) if !s.crc_error => s.data,
                        Some(s) => {
                            err = 23;
                            bad = true;
                            s.data
                        }
                        None => {
                            err = 27;
                            bad = true;
                            break;
                        }
                    };
                    let mut buf = vec![0u8; wps * 2];
                    let len = buf.len().min(data.len());
                    buf[..len].copy_from_slice(&data[..len]);
                    vwrite(b, ptr, 0, &buf);
                    if adv {
                        ptr = advance(ptr, wps as u32);
                    }
                }
                if bad {
                    status = 7;
                    break;
                }
            }
            count -= n;
            sec += n;
            if sec > spt {
                sec -= spt;
                head += 1;
            }
            if head >= heads {
                head = 0;
                cyl += 1;
            }
        }
        write_lp(b, base + 4, ptr);
        b.set_word(base + 15, err.swap_bytes());
        b.set_word(base + 12, 0);
        b.set_word(base + 7, count as u16);
        b.set_word(base + 2, cyl as u16);
        b.set_word(base + 3, (head << 8 | sec) as u16);
        status
    }

    fn floppy_probe(&mut self, b: &mut Board, base: u32, d: u32) -> u16 {
        let (cyl, head) = (b.word(base + 2) as usize, (b.word(base + 3) >> 8) as usize);
        if !(cyl < b.word(d + 1) as usize && head < b.word(d + 2) as usize) {
            return 0x0c;
        }
        let ok = self.floppy.as_ref().unwrap().track(cyl, head).map(|t| t.find(1).is_some()).unwrap_or(false);
        b.set_word(base + 15, if ok { 0 } else { 27u16.swap_bytes() });
        b.set_word(base + 12, 0);
        if ok { 1 } else { 0x0e }
    }

    fn floppy_format(&mut self, b: &mut Board, base: u32, d: u32) -> u16 {
        let (cyls, heads) = (b.word(d + 1) as u32, b.word(d + 2) as u32);
        let mut cyl = b.word(base + 2) as u32;
        let mut head = (b.word(base + 3) >> 8) as u32;
        let mut count = b.word(base + 7) as u32;
        let nsec = b.word(base + 10) as usize;
        if nsec > 18 {
            self.fail("floppy format with more than 18 sectors".into());
            return 0x0e;
        }
        let img = self.floppy.as_mut().unwrap();
        let (mut status, mut err) = (1u16, 0u16);
        while count != 0 {
            if !(cyl < cyls && head < heads) {
                status = 0x0c;
                break;
            }
            if img.write_protected {
                status = 0x0a;
                err = 19;
                break;
            }
            img.set_track(cyl as usize, head as usize, Track::formatted(Mode::Mfm500, cyl as u8, head as u8, nsec, 512, 0xf6));
            img.modified = true;
            count -= 1;
            head += 1;
            if head >= heads {
                head = 0;
                cyl += 1;
            }
        }
        b.set_word(base + 15, err.swap_bytes());
        b.set_word(base + 12, 0);
        b.set_word(base + 7, count as u16);
        b.set_word(base + 2, cyl as u16);
        b.set_word(base + 3, (b.word(base + 3) & 0xff) | (head << 8) as u16);
        status
    }

    // -----------------------------------------------------------------
    // Disk agent

    fn init_disk(&mut self, b: &mut Board) {
        b.set_word(DSK, 0x0100);
        b.set_word(DSK + 2, 0);
        b.set_word(DSK + 3, 0);
        Queue(DSK + 4).init(b, 0x0200);
        let cyls = self.disk.as_ref().map(|d| d.cylinders).unwrap_or(0);
        for (i, v) in [0x0040, cyls as u16, 2, 16, 2].into_iter().enumerate() {
            b.set_word(DSK + 12 + i as u32, v);
        }
    }

    fn disk_pass(&mut self, b: &mut Board) -> bool {
        let q = Queue(DSK + 4);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return false;
        }
        b.set_word(DSK + 3, 0);
        let mut iocb = q.current(b);
        while iocb != 0 && b.word(DSK + 2) != 1 {
            let Some(base) = translate(b, iocb) else {
                self.fail(format!("disk IOCB at {iocb:#x} unmapped"));
                return true;
            };
            if b.word(base + 12) != 0 {
                self.fail("disk IOCB for a unit other than 0".into());
                return true;
            }
            let cmd = b.word(base + 18);
            let status = match cmd {
                0 | 4 => {
                    b.set_word(base + 8, 0);
                    b.set_word(base + 21, 0);
                    1
                }
                1 => self.disk_xfer(b, base, Xfer::Read),
                2 => self.disk_xfer(b, base, Xfer::Write),
                3 => self.disk_xfer(b, base, Xfer::Verify),
                5 | 6 => {
                    b.set_word(base + 8, 0);
                    b.set_word(base + 21, 0);
                    b.set_word(base + 10, b.word(base + 13));
                    b.set_word(base + 11, b.word(base + 14));
                    if cmd == 6 {
                        self.disk_xfer(b, base, Xfer::Read)
                    } else {
                        1
                    }
                }
                _ => 0x0f,
            };
            if self.state != State::Running {
                return true;
            }
            if self.trace || self.disk_log {
                let w: Vec<String> = (0..24).map(|i| format!("{:04x}", b.word(base + i))).collect();
                eprintln!("  [{:.3}] disk IOCB {iocb:06x} cmd {cmd} -> status {status}: {}", self.now as f64 / 1e9, w.join(" "));
            }
            let next = read_lp(b, base + 22);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 20, status);
            let bits = b.word(DSK + 1);
            self.notify(b, bits);
            iocb = next;
        }
        b.set_word(DSK + 3, b.word(DSK + 2));
        true
    }

    fn disk_xfer(&mut self, b: &mut Board, base: u32, op: Xfer) -> u16 {
        let (heads, spt) = (2u32, 16u32);
        let Some(disk) = self.disk.as_mut() else {
            b.set_word(base + 8, 21u16.swap_bytes());
            return 2;
        };
        let cyls = disk.cylinders;
        let mut cyl = b.word(base + 13) as u32;
        let hs = b.word(base + 14);
        let (mut head, mut sec) = ((hs >> 8) as u32, (hs & 0xff) as u32);
        let mut ptr = read_lp(b, base + 15);
        if ptr & 0xff != 0 {
            self.state = State::Failed;
            self.message = "disk transfer to a buffer not on a page boundary".into();
            return 0x11;
        }
        let adv = b.word(base + 17) == 1;
        let mut count = b.word(base + 19) as u32;
        let orig = count;
        let mut lba = ((cyl * heads + head) * spt + sec) as u64;
        let (start_cyl, start_head, start_sec) = (cyl, head, sec);
        let (mut status, mut err) = (1u16, 0u16);
        while count != 0 {
            let valid = match op {
                // Reads check the starting address every chunk (27:0752).
                Xfer::Read => start_cyl < cyls && start_head < heads && start_sec < spt,
                _ => cyl < cyls && head < heads && sec < spt,
            };
            if !valid {
                status = 0x0f;
                break;
            }
            let n = count.min(16);
            let mut buf = vec![0u8; n as usize * 512];
            match op {
                Xfer::Read | Xfer::Verify => {
                    if disk.read(lba, &mut buf).is_err() {
                        status = 0x11;
                        err = 38;
                        break;
                    }
                    let save = ptr;
                    let mut mismatch = false;
                    for i in 0..n as usize {
                        let s = &buf[i * 512..(i + 1) * 512];
                        if op == Xfer::Read {
                            vwrite(b, ptr, 0, s);
                        } else if vread(b, ptr, 0, 512).as_deref() != Some(s) {
                            mismatch = true;
                            break;
                        }
                        if adv {
                            ptr = advance(ptr, 256);
                        }
                    }
                    if mismatch {
                        ptr = save;
                        status = 0x0a;
                        break;
                    }
                }
                Xfer::Write => {
                    let save = ptr;
                    for i in 0..n as usize {
                        let s = vread(b, ptr, 0, 512).unwrap_or_else(|| vec![0; 512]);
                        buf[i * 512..(i + 1) * 512].copy_from_slice(&s);
                        if adv {
                            ptr = advance(ptr, 256);
                        }
                    }
                    if disk.write(lba, &buf).is_err() {
                        ptr = save;
                        status = 0x11;
                        err = 29;
                        break;
                    }
                }
            }
            count -= n;
            lba += n as u64;
            if op != Xfer::Read {
                sec += n;
                if sec >= spt {
                    sec -= spt;
                    head += 1;
                }
                if head >= heads {
                    head = 0;
                    cyl += 1;
                }
            }
        }
        if op == Xfer::Read {
            sec += orig;
            while sec >= spt {
                sec -= spt;
                head += 1;
            }
            while head >= heads {
                head = 0;
                cyl += 1;
            }
        }
        write_lp(b, base + 15, ptr);
        b.set_word(base + 8, err.swap_bytes());
        b.set_word(base + 21, 0);
        b.set_word(base + 19, count as u16);
        b.set_word(base + 13, cyl as u16);
        b.set_word(base + 14, (head << 8 | sec) as u16);
        status
    }

    // -----------------------------------------------------------------
    // Ether agent (with ETHDD.SYS's filtering and buffering)

    fn init_ether(&mut self, b: &mut Board) {
        Queue(ETH).init(b, 0x0800);
        Queue(ETH + 8).init(b, 0x1000);
        for (i, v) in [(0x10, 0x0400), (0x11, 0x0800), (0x14, 0), (0x15, 1), (0x16, 1), (0x17, 0), (0x1b, 0), (0x1c, 0x001b)] {
            b.set_word(ETH + i, v);
        }
        // The adapter's permanent address replaces the processor ID.
        if self.cfg.ether {
            for i in 0..3 {
                b.set_word(SYS + 4 + i as u32, u16::from_be_bytes([self.station[2 * i], self.station[2 * i + 1]]));
            }
        }
    }

    fn ether_rx_kick(&mut self, b: &mut Board) -> bool {
        if Self::mesa_holds(b, Queue(ETH).lock_mask(b)) {
            return false;
        }
        b.set_word(ETH + 0x15, 0);
        let stop = b.word(ETH + 0x14) == 1;
        if !self.ether_running && !stop && self.cfg.ether {
            // Restart: SetStationAddress from the block.
            for i in 0..3 {
                let w = b.word(ETH + 0x18 + i as u32).to_be_bytes();
                self.station[2 * i] = w[0];
                self.station[2 * i + 1] = w[1];
            }
            self.ether_running = true;
        }
        if !stop && Queue(ETH).current(b) != 0 {
            self.rx_posted = true;
            // ETHDD's receive thread answers a kick no sooner than the PC
            // can switch to it; Mesa is still finishing with the queue.
            self.rx_ready_at = self.now + RX_TURNAROUND_NS;
        }
        if self.trace {
            eprintln!("  ether rx kick: head {:06x} stop {stop}", Queue(ETH).current(b));
        }
        if stop {
            self.rx_posted = false;
            self.rx_ring.clear();
            self.ether_running = false;
        }
        b.set_word(ETH + 0x15, b.word(ETH + 0x14));
        self.ether_poll(b);
        true
    }

    /// Frames ETHDD accepts: XNS (ethertype 06xxh), to us, multicast or
    /// broadcast.
    fn ether_accepts(&self, f: &[u8]) -> bool {
        f.len() >= 14 && f[12] == 0x06 && (f[0] & 1 != 0 || f[..6] == self.station)
    }

    /// Take what the network has delivered into ETHDD's five-frame ring.
    fn pull_frames(&mut self) -> bool {
        let mut got = false;
        while let Some(f) = self.link.poll() {
            if !self.ether_running || !self.ether_accepts(&f) {
                continue;
            }
            if self.rx_ring.len() >= 5 {
                self.rx_ring.pop_front();
                self.missed = self.missed.wrapping_add(1);
            }
            self.rx_ring.push_back(f);
            got = true;
        }
        got
    }

    /// Keep the network's round trip short in processor time.  On a real
    /// network a server answers within a millisecond or so, and the Bounty
    /// germ abandons a boot when a reply takes much longer than that; the
    /// emulated network answers only when the host gets to it.  So after
    /// Mesa transmits with a receive buffer posted, emulated time stands
    /// still until the answer arrives, for up to `REPLY_WAIT` of real time;
    /// when several in a row go unanswered there are no waits for a while
    /// (`WAITS_OFF_NS`, doubling): Pilot keeps a buffer posted and sends
    /// much that nobody answers.
    ///
    /// The wait never blocks: this returns false while the processor must
    /// hold, and the caller stops emulating (keeping its time owed) and
    /// asks again later.
    pub fn await_reply(&mut self) -> bool {
        if let Some(sent) = self.awaiting {
            if !self.cfg.ether || !self.rx_ring.is_empty() || self.now.saturating_sub(sent) > 20_000_000 {
                self.awaiting = None;
                return true;
            }
            if !self.rx_posted {
                // Mesa arms its receive buffer a few milliseconds later.
                return true;
            }
            self.awaiting = None;
            self.hold_until = Some(std::time::Instant::now() + REPLY_WAIT);
        }
        let Some(until) = self.hold_until else { return true };
        if self.pull_frames() {
            self.hold_until = None;
            self.unanswered = 0;
            self.waits_off = WAITS_OFF_NS;
            return true;
        }
        if std::time::Instant::now() >= until {
            // Unanswered.  After a few in a row the peer is not one that
            // replies at once (a slow first answer must not end the germ's
            // waits): run freely for a while rather than stall at every
            // transmit, the longer the more waits go unanswered.
            self.hold_until = None;
            self.unanswered += 1;
            if self.unanswered >= UNANSWERED_LIMIT {
                self.unanswered = 0;
                self.waits_off_until = self.now + self.waits_off;
                self.waits_off = (self.waits_off * 2).min(MAX_WAITS_OFF_NS);
            }
            return true;
        }
        false
    }

    fn ether_poll(&mut self, b: &mut Board) {
        if !self.cfg.ether {
            return;
        }
        self.pull_frames();
        if !self.rx_posted || self.rx_ring.is_empty() || self.now < self.rx_ready_at {
            if self.trace && !self.rx_ring.is_empty() && self.now % 1_000_000_000 < 300_000 {
                eprintln!("  ether: {} frames waiting, receive not armed (head {:06x}, stop {})", self.rx_ring.len(), Queue(ETH).current(b), b.word(ETH + 0x14));
            }
            return;
        }
        let q = Queue(ETH);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return;
        }
        b.set_word(ETH + 0x15, 0);
        while self.rx_posted {
            let Some(f) = self.rx_ring.pop_front() else { break };
            let iocb = q.current(b);
            let Some(base) = translate(b, iocb).filter(|_| iocb != 0) else {
                self.rx_posted = false;
                self.rx_ring.push_front(f);
                break;
            };
            let buf = read_lp(b, base);
            let cap = b.word(base + 2) as usize;
            let n = f.len().min(cap);
            if self.trace {
                eprintln!("  [{:.3}] ether rx {} bytes into IOCB {iocb:06x} (cap {cap}) next {:06x} {}", self.now as f64 / 1e9, f.len(), read_lp(b, base + 6), f[..f.len().min(56)].iter().map(|x| format!("{x:02x}")).collect::<String>());
            }
            vwrite(b, buf, 0, &f[..n]);
            if let Some(path) = std::env::var_os("DUNNOCK_VB_FRAMES") {
                use std::io::Write as _;
                if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let back = vread(b, buf, 0, n).unwrap_or_default();
                    let _ = writeln!(out, "{:.4} {} {}", self.now as f64 / 1e9, f.iter().map(|x| format!("{x:02x}")).collect::<String>(), if back == f[..n] { "ok" } else { "MISMATCH" });
                }
            }
            b.set_word(base + 3, n as u16);
            let missed = std::mem::take(&mut self.missed);
            b.set_word(ETH + 0x1b, b.word(ETH + 0x1b).wrapping_add(missed));
            let next = read_lp(b, base + 6);
            write_lp(b, q.0 + 4, next);
            let st = if f.len() > n { 0x20 } else { 2 };
            b.set_word(base + 4, (b.word(base + 4) & 0xff00) | st);
            self.rx_posted = next != 0 && b.word(ETH + 0x14) != 1;
            let bits = b.word(ETH + 0x12);
            self.notify(b, bits);
        }
        b.set_word(ETH + 0x15, b.word(ETH + 0x14));
    }

    fn ether_tx_pass(&mut self, b: &mut Board) -> bool {
        let q = Queue(ETH + 8);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return false;
        }
        b.set_word(ETH + 0x16, 0);
        let mut iocb = q.current(b);
        while iocb != 0 && b.word(ETH + 0x14) != 1 {
            let Some(base) = translate(b, iocb) else { break };
            if self.cfg.ether {
                let buf = read_lp(b, base);
                let len = b.word(base + 2) as usize;
                if let Some(f) = vread(b, buf, 0, len) {
                    if self.trace {
                        eprintln!("  [{:.3}] ether tx {len} bytes", self.now as f64 / 1e9);
                    }
                    self.link.send(&f);
                    self.frames_sent += 1;
                    // Wait for the answer only while waits are being
                    // answered (Pilot sends routing and time requests
                    // that often get none).  The germ's boot request is a
                    // broadcast, so broadcasts wait too.
                    if self.now >= self.waits_off_until {
                        self.awaiting = Some(self.now);
                    }
                }
            }
            let next = read_lp(b, base + 6);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 4, (b.word(base + 4) & 0xff00) | 2);
            let bits = b.word(ETH + 0x13);
            self.notify(b, bits);
            iocb = next;
        }
        b.set_word(ETH + 0x16, b.word(ETH + 0x14));
        true
    }

    // -----------------------------------------------------------------
    // Parallel agent: the local printer port.

    fn parallel_pass(&mut self, b: &mut Board) -> bool {
        let q = Queue(PLL + 4);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return false;
        }
        b.set_word(PLL + 3, 0);
        let mut iocb = q.current(b);
        while iocb != 0 && b.word(PLL + 2) != 1 {
            let Some(base) = translate(b, iocb) else { break };
            let buf = read_lp(b, base);
            let count = b.word(base + 2) as usize;
            let status = if b.word(base + 5) == 0 {
                // Control: "o" opens the configured port ("o0" too;
                // "o1".."o3" LPT1-3, all the one printer here), "c"
                // closes; anything else is ignored.
                let ctl = if buf != 0 && count != 0 { vread(b, buf, 0, count.min(2)).unwrap_or_default() } else { Vec::new() };
                match (ctl.first(), count) {
                    (Some(b'o'), _) => {
                        self.printer_open = self.cfg.printer && (count == 1 || matches!(ctl.get(1), Some(b'0'..=b'3')));
                        if self.printer_open { 1 } else { 2 }
                    }
                    (Some(b'c'), _) => {
                        self.printer_open = false;
                        1
                    }
                    _ => 1,
                }
            } else if !self.cfg.printer {
                2
            } else {
                let data = vread(b, buf, 0, count).unwrap_or_default();
                self.printer.send(&data);
                1
            };
            let next = read_lp(b, base + 6);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 8, status);
            let bits = b.word(PLL + 1);
            self.notify(b, bits);
            iocb = next;
        }
        b.set_word(PLL + 3, b.word(PLL + 2));
        true
    }

    // -----------------------------------------------------------------
    // Streams agent (see `streams`)

    fn streams_command(&mut self, b: &mut Board) -> bool {
        if self.streams.kick(b) {
            let bits = b.word(STA + 7);
            self.notify(b, bits);
        }
        true
    }

    /// The streams agent, for tests.
    #[cfg(test)]
    pub(super) fn streams(&mut self) -> &mut super::streams::Streams {
        &mut self.streams
    }

    // -----------------------------------------------------------------
    // Serial agent (COM-port semantics, asynchronous lines only)

    fn init_serial(&mut self, b: &mut Board) {
        Queue(SRL).init(b, 0x0001);
        Queue(SRL + 8).init(b, 0x8000);
        for (i, v) in [(0x10, 0x0801), (0x11, 0x1001), (0x12, 0x2001), (0x13, 0), (0x14, 1), (0x15, 1), (0x16, 1), (0x17, 1), (0x24, 0x004a)] {
            b.set_word(SRL + i, v);
        }
        for i in [0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23] {
            b.set_word(SRL + i, 0);
        }
    }

    /// The command thread (srlwklst, 33:0660): run the command word's bits
    /// in TCALLEE's order, each that notifies notifying once.
    fn serial_command(&mut self, b: &mut Board) -> bool {
        let Some(s) = self.serial.as_mut() else { return true };
        if b.word(SRL + 0x14) == 0 {
            let cmd = b.word(SRL + 0x21);
            let mut notes = 0;
            if cmd & 0x007f != 0 {
                b.set_word(SRL + 0x23, 3);
                notes += 1;
            }
            let mut abort_tx = false;
            for bit in [0x2000u16, 0x1000, 0x8000, 0x4000, 0x0400, 0x0200, 0x0800, 0x0080, 0x0100] {
                if cmd & bit == 0 {
                    continue;
                }
                match bit {
                    // Abort receive / transmit: the rx and tx threads
                    // complete what is queued, then answer.
                    0x8000 => {
                        s.abort_rx = true;
                        continue;
                    }
                    0x4000 => {
                        abort_tx = true;
                        continue;
                    }
                    0x0400 => s.started = false,
                    0x0200 => s.started = true,
                    0x0080 => {
                        // setParameters (33:0cae).  A speed COM ports lack
                        // fails without touching the command status.
                        let p = b.word(SRL + 0x19);
                        let speed = (p >> 8) & 0x1f;
                        if speed <= 13 && speed != 3 {
                            let p2 = b.word(SRL + 0x1b);
                            let line_ok = (p >> 5) & 7 <= 3 && (p >> 2) & 7 <= 4 && p & 3 < 2;
                            let ok = line_ok && p2 & 0x8000 == 0 && p & 0xe000 == 0x4000;
                            if line_ok && p2 & 0x8000 == 0 && p & 0xe000 != 0x4000 {
                                s.async_line = false;
                            }
                            if ok {
                                s.async_line = true;
                                s.correspondent = p2 as u8;
                                // The DCB's read timeout, in hundredths of
                                // a second, one more than the value set.
                                s.rx_timeout = (b.word(SRL + 0x1c) as u64 / 10 + 1) * 10_000_000;
                            }
                            b.set_word(SRL + 0x23, if ok { 1 } else { 2 });
                        }
                        Self::serial_status(s, b);
                        notes += 1;
                        continue;
                    }
                    0x0800 => Self::serial_status(s, b),
                    _ => {}
                }
                b.set_word(SRL + 0x23, 1);
                notes += 1;
            }
            let bits = b.word(SRL + 0x13);
            for _ in 0..notes {
                self.notify(b, bits);
            }
            if abort_tx {
                self.serial_abort(b, Queue(SRL));
            }
            if self.serial.as_ref().is_some_and(|s| s.abort_rx) {
                self.serial_abort(b, Queue(SRL + 8));
            }
        }
        b.set_word(SRL + 0x17, b.word(SRL + 0x14));
        true
    }

    /// The device status poll (33:0932): break, data lost and the modem
    /// inputs.  A connected host link has DCD, CTS and DSR up.
    fn serial_status(s: &mut Serial, b: &mut Board) {
        b.set_word(SRL + 0x22, if s.link.connected() { 0x1c00 } else { 0 });
    }

    /// Rx/tx abort (34:08d2, 35:0556): end the thread's pass and complete
    /// every queued IOCB with status 2 (leaving its count), then answer
    /// the command once.
    fn serial_abort(&mut self, b: &mut Board, q: Queue) {
        let Some(s) = self.serial.as_mut() else { return };
        if q.0 == SRL + 8 {
            s.abort_rx = false;
            s.rx_fill = 0;
            s.rx_deadline = None;
            if s.rx_pass {
                s.rx_pass = false;
                b.set_word(SRL + 0x15, b.word(SRL + 0x14));
            }
        }
        let mut iocb = q.current(b);
        while iocb != 0 {
            let Some(base) = translate(b, iocb) else { break };
            let next = read_lp(b, base + 5);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 4, (b.word(base + 4) & 0xff00) | 2);
            iocb = next;
        }
        b.set_word(SRL + 0x23, 1);
        let bits = b.word(SRL + 0x13);
        self.notify(b, bits);
    }

    /// The tx thread's pass (35:01c2): send each IOCB, one notification
    /// per IOCB.
    fn serial_tx_pass(&mut self, b: &mut Board) -> bool {
        let q = Queue(SRL);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return false;
        }
        let Some(s) = self.serial.as_mut() else { return true };
        if !s.started {
            return true;
        }
        b.set_word(SRL + 0x16, 0);
        let mut iocb = q.current(b);
        let mut notes = 0;
        while iocb != 0 && b.word(SRL + 0x14) != 1 {
            let Some(base) = translate(b, iocb) else { break };
            let buf = read_lp(b, base);
            let count = b.word(base + 2) as usize;
            let data = vread(b, buf, 0, count).unwrap_or_default();
            s.link.send(&data);
            b.set_word(base + 3, data.len() as u16);
            let next = read_lp(b, base + 5);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 4, (b.word(base + 4) & 0xff00) | 1);
            notes += 1;
            iocb = next;
        }
        b.set_word(SRL + 0x16, b.word(SRL + 0x14));
        let bits = b.word(SRL + 0x13);
        for _ in 0..notes {
            self.notify(b, bits);
        }
        true
    }

    /// Rx kick: the rx thread starts a pass if the channel is started (a
    /// kick while stopped is lost).
    fn serial_rx_kick(&mut self, b: &mut Board) -> bool {
        if let Some(s) = self.serial.as_mut() {
            if s.started && !s.abort_rx && !s.rx_pass {
                s.rx_pass = true;
                b.set_word(SRL + 0x15, 0);
            }
        }
        true
    }

    /// The rx thread's pass (34:022e), run from the host's polling: fill
    /// receive IOCBs, completing each when full or when no byte has come
    /// for the read timeout; the pass ends when the list is empty.
    fn serial_poll(&mut self, b: &mut Board) {
        let now = self.now;
        let Some(s) = self.serial.as_mut() else { return };
        // The COMSTAT timer: poll the device status every 500 ms.
        if now >= s.status_at {
            s.status_at = now + 500_000_000;
            Self::serial_status(s, b);
        }
        if !s.rx_pass {
            return;
        }
        let q = Queue(SRL + 8);
        if Self::mesa_holds(b, q.lock_mask(b)) {
            return;
        }
        let mut notes = 0;
        loop {
            let iocb = q.current(b);
            let base = translate(b, iocb).filter(|_| iocb != 0 && s.async_line && b.word(SRL + 0x14) != 1);
            let Some(base) = base else {
                s.rx_pass = false;
                s.rx_fill = 0;
                s.rx_deadline = None;
                b.set_word(SRL + 0x15, b.word(SRL + 0x14));
                break;
            };
            let buf = read_lp(b, base);
            let count = b.word(base + 2) as usize;
            let deadline = *s.rx_deadline.get_or_insert(now + s.rx_timeout);
            let got = s.link.receive(count.saturating_sub(s.rx_fill));
            if !got.is_empty() {
                vwrite(b, buf, s.rx_fill, &got);
                s.rx_fill += got.len();
                s.rx_deadline = Some(now + s.rx_timeout);
            }
            let full = s.rx_fill >= count;
            if !full && now < deadline {
                break;
            }
            let st = if full || s.correspondent == 4 { 1 } else { 8 };
            b.set_word(base + 3, s.rx_fill as u16);
            let next = read_lp(b, base + 5);
            write_lp(b, q.0 + 4, next);
            b.set_word(base + 4, (b.word(base + 4) & 0xff00) | st);
            s.rx_fill = 0;
            s.rx_deadline = None;
            notes += 1;
        }
        let bits = b.word(SRL + 0x13);
        for _ in 0..notes {
            self.notify(b, bits);
        }
    }

    // -----------------------------------------------------------------
    // Display

    /// dsppinit (seg63) for the host-VGA display: the control block and
    /// the dirty-region FIFO.
    fn dsp_preinit(&mut self, b: &mut Board) {
        let Display::Vga { width, height } = self.cfg.display else { return };
        let dcb = self.cfg.display.dcb();
        Self::dcb_defaults(b, dcb);
        for (i, v) in [(3, 2), (4, width), (5, height), (6, width >> 3), (7, 60)] {
            b.set_word(dcb + i, v);
        }
        let f = self.cfg.fifo_depth / 2;
        b.set_word(FIFO, 0);
        b.set_word(FIFO + 1, 0xf406);
        b.set_word(FIFO + 2, (0xf404 + f) as u16);
        b.set_word(FIFO + 3, 0x8001);
        b.set_word(SYS + 9, self.cfg.display.pages() as u16);
    }

    /// seg67: the control block's power-up contents.
    fn dcb_defaults(b: &mut Board, dcb: u32) {
        b.set_word(dcb, 0x001a);
        b.set_word(dcb + 1, 0x0118);
        b.set_word(dcb + 2, 0x001e);
        b.set_word(dcb + 0x40, 0);
        for i in 0..16 {
            b.set_word(dcb + 0x80 + i, 0xffff);
        }
    }

    /// dspinit (seg64), after the other agents: clear the bitmap; the
    /// display program then attaches (DSP sets the read pointer to the
    /// write pointer).
    fn dsp_init(&mut self, b: &mut Board) {
        let dcb = self.cfg.display.dcb();
        if self.cfg.display == Display::Internal {
            Self::dcb_defaults(b, dcb);
            b.set_word(dcb + 3, 1);
            b.set_word(SYS + 9, 0xf4);
        }
        for a in 0..self.cfg.display.pages() * 256 {
            b.set_word(a, 0);
        }
        if let Display::Vga { .. } = self.cfg.display {
            b.set_word(FIFO, b.word(FIFO + 1));
        }
        self.ink_black = b.word(dcb) & 0xe000 != 0;
        self.load_cursor(b);
        self.vga.iter_mut().for_each(|w| *w = 0);
        self.frame_dirty = true;
    }

    fn load_cursor(&mut self, b: &Board) {
        let dcb = self.cfg.display.dcb();
        for i in 0..16 {
            self.cursor[i] = b.word(dcb + 0x80 + i as u32);
        }
        self.cursor_at = self.cursor_position(b.word(dcb + 1), b.word(dcb + 2));
        self.frame_dirty = true;
    }

    /// The DSP program's main loop: consume FIFO entries.
    fn drain_fifo(&mut self, b: &mut Board) {
        let Display::Vga { width, .. } = self.cfg.display else { return };
        let depth = (self.cfg.fifo_depth / 2).max(1);
        let base = (self.cfg.display.pages() * 256) as u16;
        let stride = width as u32 / 16;
        let ring = |i: u32| FIFO + 6 + i;
        let mut guard = 0;
        loop {
            let rp = b.word(FIFO);
            let wp = b.word(FIFO + 1);
            if rp == wp || rp < 0xf406 {
                break;
            }
            guard += 1;
            if guard > 4096 {
                break;
            }
            let mut idx = (rp as u32 - 0xf406) % depth;
            let next = |idx: &mut u32| {
                let v = b.word(ring(*idx));
                *idx = (*idx + 1) % depth;
                v
            };
            let e = next(&mut idx);
            if e < base {
                let count = next(&mut idx) as u32;
                self.copy_words(b, e as u32, count);
            } else if e == 0xff00 {
                let w = (next(&mut idx) as u32).min(stride);
                let h = next(&mut idx) as u32;
                let start = next(&mut idx) as u32;
                // Only the lines that fall in the bitmap.
                let lines = (self.vga.len() as u32).saturating_sub(start).div_ceil(stride.max(1));
                for line in 0..h.min(lines) {
                    self.copy_words(b, start + line * stride, w);
                }
            } else {
                // DSP's consumer always steps one word past the entry's last
                // word read (12:0368); a command has no arguments, so it
                // takes the word after it (Pilot writes 1 there).
                next(&mut idx);
                match (e - base) >> 1 {
                    0 | 1 => self.load_cursor(b),
                    2 => {
                        self.ink_black = b.word(self.cfg.display.dcb()) & 0xe000 != 0;
                        self.frame_dirty = true;
                    }
                    _ => {
                        // DosBeep(200, 200).
                        self.beep = Some(200.0);
                        self.beep_until = self.now + 200_000_000;
                    }
                }
            }
            b.set_word(FIFO, (0xf406 + idx) as u16);
        }
    }

    fn copy_words(&mut self, b: &Board, start: u32, count: u32) {
        for a in start..(start + count).min(self.vga.len() as u32) {
            self.vga[a as usize] = b.word(a);
        }
        self.frame_dirty = true;
    }

    /// Where the cursor's top-left pixel is on the screen.  Pilot writes
    /// DCB w1/w2; for the 19-inch display (display type 1) it adds the
    /// board's display-timing origin, the power-up defaults 280, 30 (seg67):
    /// at run time w1/w2 = mouse x/y + (280, 30), so the visible position is
    /// w1 - 280, w2 - 30.  For the host VGA (type 2) w1/w2 are the mouse
    /// position itself.
    fn cursor_position(&self, w1: u16, w2: u16) -> (i32, i32) {
        let (x, y) = (w1 as i16 as i32, w2 as i16 as i32);
        match self.cfg.display {
            Display::Internal => (x - INTERNAL_ORIGIN.0, y - INTERNAL_ORIGIN.1),
            Display::Vga { .. } => (x, y),
        }
    }

    /// Draw the screen, redrawing only the rows that changed since the last
    /// call.  The cursor (position and shape) is taken from the DCB at each
    /// call on both displays: Pilot moves it by writing DCB w1/w2 and posts
    /// no FIFO command for that (the Installer of 1990 never does).
    pub fn render(&mut self, b: &Board) {
        let (w, h) = self.cfg.display.size();
        let stride = w / 16;
        let internal = self.cfg.display == Display::Internal;
        let dcb = self.cfg.display.dcb();
        if internal {
            self.ink_black = b.word(dcb) & 0xe000 != 0;
        }
        for i in 0..16 {
            self.cursor[i] = b.word(dcb + 0x80 + i as u32);
        }
        self.cursor_at = self.cursor_position(b.word(dcb + 1), b.word(dcb + 2));
        // Pilot moves the cursor to the mouse only at its process tick
        // (50 ms), which looks jerky.  While the cursor is where Pilot last
        // saw the mouse, draw it where the mouse is now, as a hardware
        // cursor would.
        let at = if self.mouse_seen.contains(&self.cursor_at) {
            (self.mouse.0.min(w as i32 - 1), self.mouse.1.min(h as i32 - 1))
        } else {
            self.cursor_at
        };
        let cursor = (self.cursor, (at.0.max(0), at.1.max(0)));
        let full = self.shown.len() != stride * h || self.shown_ink != Some(self.ink_black);
        if full {
            self.shown = vec![0; stride * h];
        }
        let old_cursor = self.shown_cursor;
        let cursor_moved = old_cursor != Some(cursor);
        let cursor_rows = |c: Option<([u16; 16], (i32, i32))>, y: usize| c.is_some_and(|(_, (_, cy))| (cy..cy + 16).contains(&(y as i32)));
        let mut row = vec![0u16; stride];
        let mut drew = false;
        for y in 0..h {
            let cached = &mut self.shown[y * stride..(y + 1) * stride];
            let fresh = if internal {
                // The board scans real word 0 on: compare the raw bytes.
                let raw = &b.ram[y * stride * 2..(y + 1) * stride * 2];
                let same = cached.iter().zip(raw.as_chunks::<2>().0.iter()).all(|(c, r)| c.to_be_bytes() == [r[0], r[1]]);
                if !same {
                    for (c, r) in cached.iter_mut().zip(raw.as_chunks::<2>().0.iter()) {
                        *c = u16::from_be_bytes([r[0], r[1]]);
                    }
                }
                !same
            } else {
                let src = &self.vga[y * stride..(y + 1) * stride];
                let same = cached == src;
                if !same {
                    cached.copy_from_slice(src);
                }
                !same
            };
            if !(full || fresh || (cursor_moved && (cursor_rows(old_cursor, y) || cursor_rows(Some(cursor), y)))) {
                continue;
            }
            row.copy_from_slice(cached);
            let (bitmap, (cx, cy)) = cursor;
            let r = y as i32 - cy;
            if (0..16).contains(&r) {
                let bits = bitmap[r as usize] as u32;
                let cx = cx as usize;
                let (wi, sh) = (cx / 16, cx % 16);
                let wide = (bits << 16) >> sh;
                if wi < stride {
                    row[wi] |= (wide >> 16) as u16;
                }
                if wi + 1 < stride {
                    row[wi + 1] |= wide as u16;
                }
            }
            self.fb.draw_words(y, 0, &row, !self.ink_black);
            drew = true;
        }
        self.shown_cursor = Some(cursor);
        self.shown_ink = Some(self.ink_black);
        if drew {
            self.fb.frames += 1;
        }
        self.frame_dirty = false;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Xfer {
    Read,
    Write,
    Verify,
}

// ---------------------------------------------------------------------------
// The serial, parallel and beeper agents, driven through board memory as
// Pilot drives them.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::serial::Link;
    use std::net::TcpStream;

    const ID: [u8; 6] = [0, 0, 0xaa, 0x0f, 0x34, 0x12];
    /// Virtual word addresses of test IOCBs and buffers.
    const IOCB_A: Va = 0x2000;
    const IOCB_B: Va = 0x2010;
    const BUF_A: Va = 0x2100;
    const BUF_B: Va = 0x2200;

    fn host(serial: Option<Link>, printer: Link) -> (Board, Host) {
        let cfg = HostConfig {
            display: Display::Internal,
            boot: Boot::Disk,
            id: ID,
            ether: false,
            serial: serial.is_some(),
            printer: !matches!(printer, Link::None),
            fifo_depth: 0x14,
            pc_drives: Default::default(),
        };
        let mut h = Host::new(cfg, 0, 0, Box::new(crate::host::net::NullLink), printer, serial);
        let mut b = Board::new(Bus::Isa, ID);
        h.build_map(&mut b);
        h.build_ioregion(&mut b);
        if h.serial.is_some() {
            h.init_serial(&mut b);
        }
        Queue(PLL + 4).init(&mut b, 0x2000);
        b.set_word(PLL, 0x1000);
        b.set_word(PLL + 12, h.cfg.printer as u16);
        b.set_word(BEP, 0);
        b.set_word(BEP + 1, 0x4000);
        (b, h)
    }

    /// A serial host with a TCP peer attached.
    fn serial() -> (Board, Host, TcpStream) {
        let l = Link::open("listen:0").unwrap();
        let port = l.listening_port().unwrap();
        let (b, h) = host(Some(l), Link::None);
        let peer = TcpStream::connect(("127.0.0.1", port)).unwrap();
        peer.set_read_timeout(Some(std::time::Duration::from_millis(500))).unwrap();
        (b, h, peer)
    }

    fn w(b: &mut Board, va: Va, i: u32, v: u16) {
        let a = translate(b, va + i).unwrap();
        b.set_word(a, v);
    }

    fn r(b: &Board, va: Va, i: u32) -> u16 {
        b.word(translate(b, va + i).unwrap())
    }

    /// A serial IOCB: buffer, count, status byte's high half, link.
    fn srl_iocb(b: &mut Board, at: Va, buf: Va, count: u16, next: Va) {
        for (i, v) in [(0, buf as u16), (1, (buf >> 16) as u16), (2, count), (3, 0xeeee), (4, 0x5a00), (5, next as u16), (6, (next >> 16) as u16)] {
            w(b, at, i, v);
        }
    }

    fn command(b: &mut Board, h: &mut Host, cmd: u16) -> u16 {
        b.set_word(SYS + 1, 0);
        b.set_word(SRL + 0x21, cmd);
        assert!(h.serve(b, cause::SERIAL_CMD));
        b.word(SRL + 0x23)
    }

    /// Open the channel, set 9600 baud 8N1 asynchronous and start it.
    fn open(b: &mut Board, h: &mut Host, timeout_ms: u16) {
        b.set_word(SRL + 0x13, 0x0400);
        b.set_word(SRL + 0x14, 0);
        b.set_word(SRL + 0x19, 0x4000 | 12 << 8 | 3 << 5);
        b.set_word(SRL + 0x1c, timeout_ms);
        assert_eq!(command(b, h, 0x0080), 1);
        assert_eq!(command(b, h, 0x0200), 1);
    }

    #[test]
    fn serial_block_starts_as_tcallee_leaves_it() {
        let (b, _h, _p) = serial();
        let expect = [(0x10, 0x0801), (0x11, 0x1001), (0x12, 0x2001), (0x13, 0), (0x14, 1), (0x15, 1), (0x16, 1), (0x17, 1), (0x22, 0), (0x23, 0), (0x24, 0x004a)];
        for (i, v) in expect {
            assert_eq!(b.word(SRL + i), v, "w{i:x}");
        }
        assert_eq!((b.word(SRL + 6), b.word(SRL + 14)), (0x0001, 0x8000));
        assert_eq!(read_lp(&b, IOR + 24), IOR_PAGE << 8 | 0xba);
        // Not configured: no block in the IORegion header.
        let (b, _) = host(None, Link::None);
        assert_eq!(read_lp(&b, IOR + 24), 0);
    }

    #[test]
    fn serial_commands_follow_srlwklst() {
        let (mut b, mut h, _p) = serial();
        // Closed channel: the command is ignored, only acknowledged.
        b.set_word(SRL + 0x23, 0x77);
        assert_eq!(command(&mut b, &mut h, 0x0800), 0x77);
        assert_eq!(b.word(SRL + 0x17), 1);
        assert_eq!(b.word(SYS + 1), 0);
        b.set_word(SRL + 0x13, 0x0400);
        b.set_word(SRL + 0x14, 0);
        assert_eq!(command(&mut b, &mut h, 0x0800), 1);
        assert_eq!(b.word(SRL + 0x17), 0);
        assert_eq!(b.word(SYS + 1), 0x0400);
        // getStatus: a connected peer raises DCD, CTS and DSR.
        assert_eq!(b.word(SRL + 0x22), 0x1c00);
        // Unknown bits fail, and the bits after them still run.
        assert_eq!(command(&mut b, &mut h, 0x0001), 3);
        assert_eq!(command(&mut b, &mut h, 0x0201), 1);
        assert!(h.serial.as_ref().unwrap().started);
        assert_eq!(command(&mut b, &mut h, 0x0400), 1);
        assert!(!h.serial.as_ref().unwrap().started);
        // setParameters: 134.5 baud (COM ports lack it) leaves the status.
        b.set_word(SRL + 0x23, 0x55);
        b.set_word(SRL + 0x19, 0x4000 | 3 << 8 | 3 << 5);
        assert_eq!(command(&mut b, &mut h, 0x0080), 0x55);
        // Nine data bits, five parities, two-and-a-half stop bits, a
        // synchronous line, the SRLDD-only flag: bad parameters.
        for (p, p2) in [(0x4000 | 12 << 8 | 4 << 5, 0), (0x4000 | 12 << 8 | 3 << 5 | 5 << 2, 0), (0x4000 | 12 << 8 | 3 << 5 | 2, 0), (12 << 8 | 3 << 5, 0), (0x4000 | 12 << 8 | 3 << 5, 0x8000)] {
            b.set_word(SRL + 0x19, p);
            b.set_word(SRL + 0x1b, p2);
            assert_eq!(command(&mut b, &mut h, 0x0080), 2, "{p:04x} {p2:04x}");
        }
        b.set_word(SRL + 0x1b, 0);
        b.set_word(SRL + 0x19, 0x4000 | 13 << 8 | 2 << 5 | 2 << 2 | 1);
        b.set_word(SRL + 0x1c, 250);
        assert_eq!(command(&mut b, &mut h, 0x0080), 1);
        let s = h.serial.as_ref().unwrap();
        assert!(s.async_line);
        assert_eq!(s.rx_timeout, 260_000_000);
    }

    #[test]
    fn serial_transmits_when_started() {
        let (mut b, mut h, mut peer) = serial();
        b.set_word(SRL + 0x13, 0x0400);
        b.set_word(SRL + 0x14, 0);
        srl_iocb(&mut b, IOCB_A, BUF_A, 5, IOCB_B);
        srl_iocb(&mut b, IOCB_B, BUF_B, 3, 0);
        assert!(vwrite(&mut b, BUF_A, 0, b"Hello").is_some());
        assert!(vwrite(&mut b, BUF_B, 0, b"!\r\n").is_some());
        write_lp(&mut b, SRL + 4, IOCB_A);
        // Not started: the kick is ignored.
        assert!(h.serve(&mut b, cause::SERIAL_TX));
        assert_eq!(read_lp(&b, SRL + 4), IOCB_A);
        open(&mut b, &mut h, 0);
        b.set_word(SYS + 1, 0);
        assert!(h.serve(&mut b, cause::SERIAL_TX));
        assert_eq!(read_lp(&b, SRL + 4), 0);
        assert_eq!((r(&b, IOCB_A, 3), r(&b, IOCB_A, 4)), (5, 0x5a01));
        assert_eq!((r(&b, IOCB_B, 3), r(&b, IOCB_B, 4)), (3, 0x5a01));
        assert_eq!(b.word(SRL + 0x16), 0);
        assert_eq!(b.word(SYS + 1), 0x0400);
        let mut got = [0u8; 8];
        peer.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"Hello!\r\n");
    }

    #[test]
    fn serial_receives_until_full_or_timeout() {
        let (mut b, mut h, mut peer) = serial();
        open(&mut b, &mut h, 100);
        srl_iocb(&mut b, IOCB_A, BUF_A, 4, IOCB_B);
        srl_iocb(&mut b, IOCB_B, BUF_B, 8, 0);
        write_lp(&mut b, SRL + 12, IOCB_A);
        peer.write_all(b"abcdef").unwrap();
        peer.flush().unwrap();
        b.set_word(SYS + 1, 0);
        assert!(h.serve(&mut b, cause::SERIAL_RX));
        assert_eq!(b.word(SRL + 0x15), 0);
        let mut t = 0;
        while read_lp(&b, SRL + 12) == IOCB_A && t < 1000 {
            t += 1;
            h.now = t * 1_000_000;
            h.serial_poll(&mut b);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(vread(&b, BUF_A, 0, 4).unwrap(), b"abcd");
        assert_eq!((r(&b, IOCB_A, 3), r(&b, IOCB_A, 4)), (4, 0x5a01));
        assert_eq!(b.word(SYS + 1), 0x0400);
        // The second IOCB gets "ef", then times out short: status 8.
        let t0 = h.now;
        while read_lp(&b, SRL + 12) == IOCB_B && h.now < t0 + 2_000_000_000 {
            h.now += 10_000_000;
            h.serial_poll(&mut b);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(vread(&b, BUF_B, 0, 2).unwrap(), b"ef");
        assert_eq!((r(&b, IOCB_B, 3), r(&b, IOCB_B, 4)), (2, 0x5a08));
        assert!(h.now - t0 >= 110_000_000);
        // The list is empty: the pass ends.
        h.serial_poll(&mut b);
        assert_eq!(b.word(SRL + 0x15), 0);
        assert!(!h.serial.as_ref().unwrap().rx_pass);
        // With correspondent 4 a short read succeeds.
        b.set_word(SRL + 0x1b, 4);
        assert_eq!(command(&mut b, &mut h, 0x0080), 1);
        srl_iocb(&mut b, IOCB_A, BUF_A, 4, 0);
        write_lp(&mut b, SRL + 12, IOCB_A);
        assert!(h.serve(&mut b, cause::SERIAL_RX));
        for _ in 0..30 {
            h.now += 10_000_000;
            h.serial_poll(&mut b);
        }
        assert_eq!((r(&b, IOCB_A, 3), r(&b, IOCB_A, 4)), (0, 0x5a01));
    }

    #[test]
    fn serial_aborts_complete_queued_iocbs() {
        let (mut b, mut h, _p) = serial();
        open(&mut b, &mut h, 0);
        srl_iocb(&mut b, IOCB_A, BUF_A, 4, IOCB_B);
        srl_iocb(&mut b, IOCB_B, BUF_B, 4, 0);
        write_lp(&mut b, SRL + 12, IOCB_A);
        assert!(h.serve(&mut b, cause::SERIAL_RX));
        h.serial_poll(&mut b);
        assert_eq!(b.word(SRL + 0x15), 0);
        b.set_word(SRL + 0x23, 0);
        assert_eq!(command(&mut b, &mut h, 0x8000), 1);
        assert_eq!(read_lp(&b, SRL + 12), 0);
        assert_eq!((r(&b, IOCB_A, 3), r(&b, IOCB_A, 4)), (0xeeee, 0x5a02));
        assert_eq!((r(&b, IOCB_B, 3), r(&b, IOCB_B, 4)), (0xeeee, 0x5a02));
        assert_eq!(b.word(SRL + 0x15), 0);
        assert_eq!(b.word(SYS + 1), 0x0400);
        // Transmit side: stopped, then aborted.
        assert_eq!(command(&mut b, &mut h, 0x0400), 1);
        srl_iocb(&mut b, IOCB_A, BUF_A, 4, 0);
        write_lp(&mut b, SRL + 4, IOCB_A);
        assert!(h.serve(&mut b, cause::SERIAL_TX));
        assert_eq!(command(&mut b, &mut h, 0x4000), 1);
        assert_eq!(read_lp(&b, SRL + 4), 0);
        assert_eq!(r(&b, IOCB_A, 4), 0x5a02);
    }

    /// A parallel IOCB: buffer, count, kind, link, status.
    fn pll_iocb(b: &mut Board, at: Va, buf: Va, count: u16, kind: u16, next: Va) {
        for (i, v) in [(0, buf as u16), (1, (buf >> 16) as u16), (2, count), (5, kind), (6, next as u16), (7, (next >> 16) as u16), (8, 0)] {
            w(b, at, i, v);
        }
    }

    #[test]
    fn parallel_prints_to_the_printer_port() {
        let dir = std::env::temp_dir().join(format!("dunnock-vb-pll-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("lpt.out");
        let _ = std::fs::remove_file(&out);
        let (mut b, mut h) = host(None, Link::open(&format!("file:{}", out.display())).unwrap());
        assert_eq!(b.word(PLL + 12), 1);
        b.set_word(PLL + 1, 0x0200);
        let c = IOCB_A + 0x40;
        let ctl = BUF_A + 0x40;
        // "o" opens the configured printer, data goes out, "c" closes.
        pll_iocb(&mut b, IOCB_A, ctl, 1, 0, IOCB_B);
        pll_iocb(&mut b, IOCB_B, BUF_A, 6, 1, c);
        pll_iocb(&mut b, c, ctl + 1, 1, 0, 0);
        vwrite(&mut b, ctl, 0, b"oc").unwrap();
        vwrite(&mut b, BUF_A, 0, b"PRINT\x0c").unwrap();
        write_lp(&mut b, PLL + 8, IOCB_A);
        assert!(h.serve(&mut b, cause::PARALLEL));
        assert_eq!(read_lp(&b, PLL + 8), 0);
        assert_eq!([r(&b, IOCB_A, 8), r(&b, IOCB_B, 8), r(&b, c, 8)], [1, 1, 1]);
        assert_eq!(b.word(SYS + 1), 0x0200);
        assert_eq!(b.word(PLL + 3), 0);
        // "o9" names no port.
        vwrite(&mut b, ctl, 0, b"o9").unwrap();
        pll_iocb(&mut b, IOCB_A, ctl, 2, 0, 0);
        write_lp(&mut b, PLL + 8, IOCB_A);
        assert!(h.serve(&mut b, cause::PARALLEL));
        assert_eq!(r(&b, IOCB_A, 8), 2);
        drop(h);
        assert_eq!(std::fs::read(&out).unwrap(), b"PRINT\x0c");
        // No printer configured: data fails.
        let (mut b, mut h) = host(None, Link::None);
        assert_eq!(b.word(PLL + 12), 0);
        pll_iocb(&mut b, IOCB_A, BUF_A, 6, 1, 0);
        write_lp(&mut b, PLL + 8, IOCB_A);
        assert!(h.serve(&mut b, cause::PARALLEL));
        assert_eq!(r(&b, IOCB_A, 8), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn beeper_sounds_in_dosbeep_slices() {
        let (mut b, mut h) = host(None, Link::None);
        assert_eq!((b.word(BEP), b.word(BEP + 1)), (0, 0x4000));
        b.set_word(BEP, 1000);
        assert!(h.serve(&mut b, cause::BEEPER));
        assert_eq!(h.beep, Some(1000.0));
        // Mesa silences it at once: the slice still sounds 80 ms.
        b.set_word(BEP, 0);
        h.now = 50_000_000;
        h.tick(&mut b);
        assert_eq!(h.beep, Some(1000.0));
        h.now = 80_000_000;
        h.tick(&mut b);
        assert_eq!(h.beep, None);
        // A changed pitch is taken at the next slice.
        b.set_word(BEP, 440);
        assert!(h.serve(&mut b, cause::BEEPER));
        b.set_word(BEP, 880);
        h.now = 160_000_000;
        h.tick(&mut b);
        assert_eq!(h.beep, Some(880.0));
        b.set_word(BEP, 0);
        h.now = 240_000_000;
        h.tick(&mut b);
        assert_eq!(h.beep, None);
    }
}
