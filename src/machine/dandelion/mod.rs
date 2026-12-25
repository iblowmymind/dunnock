//! The Xerox 8010 "Dandelion": an AM2901-based microcoded central processor
//! (CP) with 4K words of writable control store, an Intel 8085 I/O processor
//! (IOP), SA1000-interface rigid disk, 8" floppy, 10 Mb Ethernet and a
//! 1024x808 bitmapped display refreshed by CP microcode.  The Options card
//! adds the RS232C/RS366 port (`rs232`) and the laser printer controller
//! (`lsep`).

pub mod cp;
pub mod devices;
pub mod disk;
pub mod display;
pub mod ethernet;
pub mod fdc;
pub mod format;
pub mod iopdev;
pub mod lsep;
pub mod memory;
pub mod acu;
pub mod rs232;
pub mod trident;

use crate::config::Config;
use crate::cpu::i8085::I8085;
use crate::cpu::Bus8085;
use crate::input::{Key, MouseButton};
use crate::machine::{Machine, Failures};
use crate::host::media::floppy::FloppyImage;
use crate::video::Framebuffer;
use cp::DlionCp;
use devices::Devices;
use std::io;
use std::path::Path;

/// One CP microcycle.
pub const CP_CYCLE_NS: u64 = 137;
/// CP microcycles per 8085 T-state, as a fraction.  The CP clock is the
/// 51.04 MHz master oscillator divided by 7; the 8085's T-state clock is
/// its 6 MHz clock divided by 2.
const CP_PER_IOP_T_NUM: u32 = 1276;
const CP_PER_IOP_T_DEN: u32 = 525;

/// Scheduled hardware events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    HRetrace,
    RefreshPulse,
    LostSync,
    DiskWord,
    DiskSeekDone,
    TridentWord,
    FloppyIndex,
    FdcIndexReset,
    Fdc(fdc::FdcOp),
    EtherDefer,
    EtherTx,
    EtherRx,
    EtherPoll,
    TodTick,
}

pub struct Dandelion {
    pub iop: I8085,
    pub cp: DlionCp,
    pub dev: Devices,
    iop_debt: i64,
    cp_cycle_rem: u32,
    trace_from: Option<u64>,
}

/// The IOP's view of the world.
struct IopBus<'a> {
    cp: &'a mut DlionCp,
    dev: &'a mut Devices,
}

impl IopBus<'_> {
    fn port_in(&mut self, port: u8) -> u8 {
        let v = self.port_in_inner(port);
        if self.dev.trace_ports {
            eprintln!("[{:.6}] pc={:04x} IN  {port:02x} -> {v:02x}", self.dev.sched.now() as f64 / 1e9, self.dev.iop_pc);
        }
        v
    }

    fn port_in_inner(&mut self, port: u8) -> u8 {
        let d = &mut *self.dev;
        match port {
            0x84..=0x87 => d.fdc.read_port(port, d.dma.tc()),
            0xe8 => d.fdc.read_port(port, d.dma.tc()),
            0x88 | 0x89 => d.tty.read(port),
            0x90..=0x92 => d.lsep.read(port),
            0x94..=0x96 => d.opt_timer_read(port),
            0x98..=0x9c => d.rs232_read(port),
            0xa8 => d.dma.read_status(),
            0x8c..=0x8e | 0xd0 | 0xe9 | 0xea | 0xed | 0xee | 0xef => d.misc_read(port),
            0xeb | 0xec | 0xf8..=0xff => self.cp.iop_port_read(port, &mut d.wake),
            _ => 0,
        }
    }

    fn port_out(&mut self, port: u8, v: u8) {
        if self.dev.trace_ports {
            eprintln!("[{:.6}] pc={:04x} OUT {port:02x} <- {v:02x}", self.dev.sched.now() as f64 / 1e9, self.dev.iop_pc);
        }
        let d = &mut *self.dev;
        match port {
            0x84..=0x87 | 0xe8 => d.fdc.write_port(port, v, &mut d.sched),
            0x88 | 0x89 => d.tty.write(port, v),
            0x90 | 0x91 => d.lsep.write(port, v),
            0x94..=0x97 => {
                let now = d.sched.now();
                d.opt_timer.write(port - 0x94, v, now);
            }
            0x98..=0x9c => d.rs232_write(port, v),
            0xa0..=0xa8 => d.dma.write_port(port, v),
            0x8c..=0x8f | 0xd0 | 0xe9 | 0xea | 0xed | 0xef => d.misc_write(port, v),
            0xeb | 0xec | 0xee | 0xf8..=0xfd | 0xfe | 0xff => self.cp.iop_port_write(port, v, &mut d.wake),
            _ => {}
        }
    }
}

impl Bus8085 for IopBus<'_> {
    #[inline]
    fn mem_read(&mut self, a: u16) -> u8 {
        match a {
            0x0000..=0x1fff => self.dev.rom[a as usize],
            0x2000..=0x5fff => self.dev.ram[a as usize],
            0x80b0..=0x80bf => self.dev.host_prom[(a - 0x80b0) as usize],
            0x8001..=0x80ff => self.port_in(a as u8),
            _ => 0xff,
        }
    }
    #[inline]
    fn mem_write(&mut self, a: u16, v: u8) {
        match a {
            0x2000..=0x5fff => self.dev.ram[a as usize] = v,
            0x8001..=0x80ff => self.port_out(a as u8, v),
            _ => {}
        }
    }
    fn io_read(&mut self, port: u8) -> u8 {
        self.port_in(port)
    }
    fn io_write(&mut self, port: u8, v: u8) {
        self.port_out(port, v)
    }
}

/// Load the four 2 KB IOP PROMs (rev 3.1 set: U129-U132).
fn load_proms(dir: &Path) -> io::Result<Vec<u8>> {
    let mut rom = vec![0xffu8; 0x2000];
    for (name, at) in [("537P03029.bin", 0x0000), ("537P03030.bin", 0x0800), ("537P03700.bin", 0x1000), ("537P03032.bin", 0x1800)]
    {
        let p = dir.join(name);
        let d = std::fs::read(&p).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
        if d.len() != 0x800 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{}: expected 2048 bytes", p.display())));
        }
        rom[at..at + 0x800].copy_from_slice(&d);
    }
    Ok(rom)
}

impl Dandelion {
    pub fn new(cfg: &Config) -> io::Result<Dandelion> {
        let rom_root = crate::config::rom_dir();
        let rom = load_proms(&rom_root.join("8010")).or_else(|_| load_proms(&rom_root))?;
        let kw = cfg.memory_kw.clamp(128, crate::config::MAX_MEMORY_KW);
        let link = crate::host::net::link_for(cfg, cfg.host_mac());
        let mut dev = Devices::new(
            memory::Memory::new(kw),
            rom,
            cfg.host_id,
            ethernet::Ethernet::new(link),
            iopdev::TodClock::new(cfg.tod_seconds()),
        );
        let rs232 = crate::host::serial::Link::open(&cfg.rs232).unwrap_or_else(|e| {
            eprintln!("dunnock: {e}; RS232C not connected");
            crate::host::serial::Link::None
        });
        if !matches!(rs232, crate::host::serial::Link::None) {
            dev.rs232 = Some(rs232::Rs232Option::new(rs232));
        }
        if cfg.print_server {
            dev.lsep = lsep::Lsep::with_printer(0);
        }
        dev.printer = crate::host::serial::Link::open(&cfg.dce).unwrap_or_else(|e| {
            eprintln!("dunnock: serial.dce: {e}");
            crate::host::serial::Link::None
        });
        dev.alt_boot = cfg.boot.alt_boot_count();
        dev.alt_boot_counter = dev.alt_boot;
        // The large-disk controller with its Trident drives, or the rigid
        // disk; never both.  A rigid disk that is a Trident pack (a
        // configuration not loaded from a file) is Trident unit 0.
        let mut disks = cfg.clone();
        disks.adopt_trident_rigid_disk();
        if disks.uses_trident() {
            let mut t = trident::TridentController::new();
            for (unit, path) in disks.trident_disks.iter().enumerate() {
                if let Some(path) = path {
                    let pack = trident::TridentPack::open(path).map_err(|e| io::Error::new(e.kind(), format!("Trident unit {unit}: {}: {e}", path.display())))?;
                    t.attach(unit, pack);
                }
            }
            dev.trident = Some(t);
        } else if let Some(hd) = &cfg.hard_disk {
            if hd.exists() {
                dev.disk.drive.load(hd)?;
            } else {
                eprintln!("dunnock: creating new Q2040 pack {}", hd.display());
                dev.disk.drive.new_pack(disk::DriveType::Q2040, hd);
            }
        }
        if let Some(fd) = &cfg.floppy {
            dev.fdc.insert(FloppyImage::open(fd, cfg.floppy_write_protect)?)?;
        }
        let mut m = Dandelion { iop: I8085::new(), cp: DlionCp::new(), dev, iop_debt: 0, cp_cycle_rem: 0, trace_from: std::env::var("DUNNOCK_TRACE_PORTS").ok().and_then(|v| v.parse::<f64>().ok()).map(|s| (s * 1e9) as u64) };
        m.cp.extended_round = m.dev.trident.is_some();
        m.cp.banks = (cfg.control_store_kw / 4).clamp(1, 4);
        m.cp.rh_mask = if kw > 1024 { 0x8f } else { 0xf };
        m.start_events();
        Ok(m)
    }

    fn start_events(&mut self) {
        let s = &mut self.dev.sched;
        if self.dev.trident.is_some() {
            s.schedule(trident::WORD_NS, Ev::TridentWord);
        } else {
            s.schedule(self.dev.disk.drive.kind.word_ns(), Ev::DiskWord);
        }
        s.schedule(fdc::INDEX_INTERVAL_NS, Ev::FloppyIndex);
        s.schedule(ethernet::RX_POLL_NS, Ev::EtherPoll);
        s.schedule(display::HRETRACE_NS, Ev::RefreshPulse);
        s.schedule(1_000_000_000, Ev::TodTick);
    }

    fn dispatch(&mut self, ev: Ev, late_ns: u64) {
        let d = &mut self.dev;
        match ev {
            Ev::HRetrace => d.display.hretrace(&d.mem, &mut d.sched, &mut d.wake, &mut d.fb),
            Ev::RefreshPulse => {
                // Memory-refresh scan timing is independent of whether
                // the display itself is enabled; the refresh task is
                // also the CP time base.
                if self.cp.refresh_enabled {
                    d.wake |= 1 << cp::T_REFRESH;
                }
                d.sched.schedule(display::HRETRACE_NS, Ev::RefreshPulse);
            }
            Ev::LostSync => d.display.lost_sync(&mut d.sched, &mut d.fb),
            Ev::DiskWord => {
                d.disk.disk_word(&mut d.sched, &mut d.wake);
                // Counted from when this one was due, so that rounding to CP
                // cycles does not slow the disk down.
                d.sched.schedule(d.disk.drive.kind.word_ns().saturating_sub(late_ns), Ev::DiskWord);
            }
            Ev::DiskSeekDone => d.disk.seek_done(&mut d.wake),
            Ev::TridentWord => {
                if let Some(t) = d.trident.as_mut() {
                    t.word_tick(d.sched.now(), &mut d.wake);
                }
                d.sched.schedule(trident::WORD_NS, Ev::TridentWord);
            }
            Ev::FloppyIndex => d.fdc.index_event(&mut d.sched),
            Ev::FdcIndexReset => d.fdc.index_reset_done(),
            Ev::Fdc(op) => d.fdc.event(op, &mut d.sched),
            Ev::EtherDefer => d.eth.defer_done(&mut d.sched, &mut d.wake),
            Ev::EtherTx => d.eth.tx_tick(&mut d.sched, &mut d.wake),
            Ev::EtherRx => d.eth.rx_tick(&mut d.sched, &mut d.wake),
            Ev::EtherPoll => d.eth.rx_poll(&mut d.sched),
            Ev::TodTick => {
                d.tod.tick();
                d.sched.schedule(1_000_000_000, Ev::TodTick);
            }
        }
        if self.dev.fdc.irq_edge {
            self.dev.fdc.irq_edge = false;
            self.iop.pulse_rst75();
        }
    }

    /// Run the DMA controller once; returns true if it took the bus.
    fn run_dma(&mut self) -> bool {
        let drq = [self.dev.fdc.dma_drq(), self.cp.dma_drq(), false, false];
        if !drq[0] && !drq[1] {
            return false;
        }
        let Some(ch) = self.dev.dma.select(drq) else { return false };
        let c = self.dev.dma.ch[ch];
        match c.kind {
            2 => {
                // memory -> device
                let v = IopBus { cp: &mut self.cp, dev: &mut self.dev }.mem_read(c.addr);
                match ch {
                    0 => self.dev.fdc.dma_write(v),
                    _ => self.cp.dma_write(v, &mut self.dev.wake),
                }
            }
            1 => {
                let v = match ch {
                    0 => self.dev.fdc.dma_read(),
                    _ => self.cp.dma_read(&mut self.dev.wake),
                };
                IopBus { cp: &mut self.cp, dev: &mut self.dev }.mem_write(c.addr, v);
            }
            _ => {}
        }
        if self.dev.dma.advance(ch) {
            match ch {
                0 => self.dev.fdc.dma_complete(),
                _ => self.cp.chan.dma_complete_n = true,
            }
        }
        true
    }

    /// Execute one IOP instruction (or DMA cycle) and the CP cycles that fit in it.
    #[inline]
    pub fn step(&mut self) -> u64 {
        if self.trace_from.is_some_and(|t| self.dev.sched.now() >= t) {
            self.dev.trace_ports = true;
            self.dev.iop_pc = self.iop.pc();
        }
        self.cp.trace_mp = self.dev.mp;
        let t = if self.run_dma() {
            4
        } else {
            let mut bus = IopBus { cp: &mut self.cp, dev: &mut self.dev };
            self.iop.step(&mut bus)
        };
        if self.dev.fdc.irq_edge {
            self.dev.fdc.irq_edge = false;
            self.iop.pulse_rst75();
        }
        let scaled = t * CP_PER_IOP_T_NUM + self.cp_cycle_rem;
        let cycles = scaled / CP_PER_IOP_T_DEN;
        self.cp_cycle_rem = scaled % CP_PER_IOP_T_DEN;
        // While the IOP holds the CP, only scheduler events can do work.
        // Keep cycle-by-cycle dispatch whenever this interval includes one.
        if self.cp.held_by_iop() && !self.dev.sched.due_within(cycles as u64 * CP_CYCLE_NS) {
            self.dev.sched.advance(cycles as u64 * CP_CYCLE_NS);
        } else {
            self.run_cp(cycles);
        }
        // RST5.5 is wired to CPAttn (OR the mouse-halt switch, not modelled);
        // RST6.5 to the RS232C option's SIO.
        self.iop.set_rst55(self.cp.chan.cp_attn);
        self.dev.poll_serial();
        self.iop.set_rst65(self.dev.sio_interrupt());
        cycles as u64 * CP_CYCLE_NS
    }

    #[inline]
    fn run_cp(&mut self, cycles: u32) {
        for _ in 0..cycles {
            self.dev.sched.advance(CP_CYCLE_NS);
            if self.dev.sched.due() {
                while let Some((ev, late_ns)) = self.dev.sched.pop_due() {
                    self.dispatch(ev, late_ns);
                }
            }
            self.cp.step(&mut self.dev);
        }
    }

    /// What a host key is on the 8010, for Help ▸ Keyboard ("" = the key
    /// the host key is labelled with).
    pub fn key_label(key: Key) -> Option<&'static str> {
        use Key::*;
        let key = key.without_keypad();
        Some(match key {
            Backspace => "BACK\nSPACE",
            // Cedar 6.1 TerminalDefs.Arrow (61) and TIPMatcher.AsciiAction.
            Backquote => "`\n←",
            Return => "RETURN",
            Tab => "PARA\nTAB",
            LShift | RShift => "SHIFT",
            CapsLock => "LOCK",
            Backslash => "FONT\n(\\ |)",
            Escape => "STOP",
            Delete => "DELETE",
            RAlt | Left => "DEF'N/\nEXPAND",
            LAlt | F11 => "KEYBOARD",
            LCtrl | RCtrl => "PROP'S\n(CTRL)",
            F12 => "PROP'S",
            Up => "OPEN",
            Down => "UNDO",
            Right => "SKIP/\nNEXT",
            PageUp => "COPY",
            PageDown => "MOVE",
            Home => "SAME",
            End => "FIND",
            Insert => "AGAIN",
            ScrollLock => "HELP",
            F1 => "CENTER",
            F2 => "BOLD",
            F3 => "ITALICS",
            F4 => "DEFAULTS",
            F5 => "SUB-\nSCRIPT",
            F6 => "UNDER-\nLINE",
            F7 => "SUPER-\nSCRIPT",
            F8 => "LARGER/\nSMALLER",
            F9 => "MARGINS",
            F10 => "FONT",
            ArrowTab => "TAB",
            Space => "",
            _ if Self::key_code(key).is_some() => "",
            _ => return None,
        })
    }

    /// Host key to 8010 keyboard code (Darkstar's code chart).  The layout
    /// is GVWin's, as the 6085's and the ViewBoards' is; Ctrl and Alt are
    /// what Lisp takes for them (1108 User's Guide).
    pub(crate) fn key_code(key: Key) -> Option<u8> {
        use Key::*;
        Some(match key.without_keypad() {
            A => 0x5c, B => 0x48, C => 0x4a, D => 0x5a, E => 0x6a, F => 0x59, G => 0x58, H => 0x57,
            I => 0x65, J => 0x56, K => 0x55, L => 0x54, M => 0x46, N => 0x47, O => 0x64, P => 0x63,
            Q => 0x6c, R => 0x69, S => 0x5b, T => 0x68, U => 0x66, V => 0x49, W => 0x6b, X => 0x4b,
            Y => 0x67, Z => 0x4c,
            Num0 => 0x73, Num1 => 0x7c, Num2 => 0x7b, Num3 => 0x7a, Num4 => 0x79, Num5 => 0x78,
            Num6 => 0x77, Num7 => 0x76, Num8 => 0x75, Num9 => 0x74,
            Minus => 0x72, Equals => 0x71, Return => 0x50, Space => 0x36, Backspace => 0x70,
            LBracket => 0x62, RBracket => 0x61, Period => 0x44, Comma => 0x45, Slash => 0x43,
            Semicolon => 0x53, Quote => 0x52, Backquote => 0x51, Tab => 0x6d,
            CapsLock => 0x5e, LShift => 0x5f, RShift => 0x42,
            Backslash => 0x33,        // FONT, which is also \ | on this keyboard
            Escape => 0x35,           // STOP
            Delete => 0x3b,           // DELETE
            RAlt | Left => 0x30,      // DEF'N/EXPAND
            LAlt | F11 => 0x32,       // KEYBOARD
            LCtrl | RCtrl | F12 => 0x17, // PROP'S: Lisp's CTRL
            Up => 0x37,               // OPEN: Lisp's META
            Down => 0x15,             // UNDO
            Right => 0x22,            // SKIP/NEXT
            PageUp => 0x19,           // COPY
            PageDown => 0x18,         // MOVE
            Home => 0x38,             // SAME, as Star takes it (the chart says 28)
            End => 0x39,              // FIND
            Insert => 0x3a,           // AGAIN
            ScrollLock => 0x23,       // HELP
            F1 => 0x1d,               // CENTER
            F2 => 0x1c,               // BOLD
            F3 => 0x1b,               // ITALICS
            F4 => 0x12,               // DEFAULTS
            F5 => 0x14,               // SUBSCRIPT
            F6 => 0x1a,               // UNDERLINE
            F7 => 0x16,               // SUPERSCRIPT
            F8 => 0x13,               // LARGER/SMALLER
            F9 => 0x24,               // MARGINS
            F10 => 0x33,              // FONT
            ArrowTab => 0x7d,         // the single-arrow TAB
            _ => return None,
        })
    }
}

impl Machine for Dandelion {
    fn name(&self) -> &'static str {
        "Xerox 8010 (Dandelion)"
    }

    fn run_for(&mut self, ns: u64) {
        self.iop_debt += ns as i64;
        while self.iop_debt > 0 {
            self.iop_debt -= self.step() as i64;
        }
        self.dev.disk.drive.flush_due();
        if let Some(t) = self.dev.trident.as_mut() {
            t.flush_due();
        }
        self.dev.fdc.flush_due();
    }

    fn now_ns(&self) -> u64 {
        self.dev.sched.now()
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.dev.fb
    }

    fn key(&mut self, key: Key, down: bool) {
        if let Some(c) = Self::key_code(key) {
            self.dev.kbd.key(c, down);
        }
    }

    fn raw_key(&mut self, code: u8, down: bool) {
        self.dev.kbd.key(code & 0x7f, down);
    }

    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        Some(&self.dev.mem.keys)
    }

    fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.dev.mouse.moved(dx, dy);
    }

    fn mouse_button(&mut self, b: MouseButton, down: bool) {
        let bit = match b {
            MouseButton::Left => 4,
            MouseButton::Right => 2,
            MouseButton::Middle => 1,
        };
        if down {
            self.dev.mouse.buttons |= bit;
        } else {
            self.dev.mouse.buttons &= !bit;
        }
    }

    /// `dumpmem PATH`: CP main memory as big-endian words (PATH.main), the
    /// IOP's RAM (PATH.iopram), the control store (PATH.cs) and the CP's
    /// registers as text (PATH.regs).
    fn dump_memory(&mut self, p: &str) {
        let main: Vec<u8> = self.dev.mem.words.iter().flat_map(|w| w.to_be_bytes()).collect();
        let _ = std::fs::write(format!("{p}.main"), main);
        let _ = std::fs::write(format!("{p}.iopram"), &self.dev.ram);
        // The microcode as the machine loaded it, eight bytes a word.
        let control_store: Vec<u8> = self.cp.cs.iter().flat_map(|w| w.to_be_bytes()).collect();
        let _ = std::fs::write(format!("{p}.cs"), control_store);
        let _ = std::fs::write(format!("{p}.regs"), self.cp.registers());
    }

    fn mp_code(&self) -> Option<u16> {
        if self.dev.mp_blank {
            None
        } else {
            Some(self.dev.mp)
        }
    }

    fn insert_floppy(&mut self, _drive: super::FloppyDrive, floppy: Option<FloppyImage>) -> io::Result<()> {
        match floppy {
            Some(floppy) => self.dev.fdc.insert(floppy),
            None => self.dev.fdc.eject(),
        }
    }

    fn floppy_file(&self, _drive: super::FloppyDrive) -> Option<std::path::PathBuf> {
        self.dev.fdc.disk_file()
    }

    fn save(&mut self) -> Result<(), String> {
        let mut unsaved = Failures::default();
        // The tracks that changed, in place: this is called as the machine runs.
        unsaved.check("rigid disk", self.dev.disk.drive.flush());
        unsaved.check("Trident disk", self.dev.trident.as_mut().map_or(Ok(()), |t| t.save()));
        unsaved.check("floppy", self.dev.fdc.save());
        unsaved.finish()
    }

    fn status(&self) -> String {
        let printer = self.dev.lsep.describe().map(|s| format!("  laser printer {s}")).unwrap_or_default();
        let call = self.dev.rs232.as_ref().and_then(|o| o.describe()).map(|s| format!("  RS366 {s}")).unwrap_or_default();
        format!(
            "8010  MP {}  CP {}M uinstr  IOP pc {:04x}{printer}{call}",
            self.mp_code().map(|v| format!("{v:04}")).unwrap_or_else(|| "----".into()),
            self.cp.instructions / 1_000_000,
            self.iop.pc()
        )
    }

    fn beeper(&self) -> Option<f64> {
        self.dev.tone()
    }

    fn take_tty_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.dev.tty_echo)
    }

    fn tty_input(&mut self, bytes: &[u8]) {
        self.dev.tty_in.extend(bytes.iter().copied());
    }

    fn consoles(&self) -> Vec<(&'static str, std::sync::Arc<crate::host::serial::ConsolePipe>)> {
        let rs232 = self.dev.rs232.as_ref().map(|o| &o.link);
        let ports = [("Printer port (TTY)", Some(&self.dev.printer)), ("RS232C port", rs232)];
        ports.into_iter().filter_map(|(name, l)| l.and_then(|l| l.console()).map(|p| (name, p))).collect()
    }

    fn reconnect(&mut self, old: &crate::config::Config, new: &crate::config::Config) -> Result<(), String> {
        use crate::host::serial::Link;
        let mut failures = Failures::default();
        crate::machine::replug(&mut failures, "Printer", &old.dce, &new.dce, &mut self.dev.printer);
        match self.dev.rs232.as_mut() {
            Some(o) => crate::machine::replug(&mut failures, "Serial", &old.rs232, &new.rs232, &mut o.link),
            // The Options card is fitted with its first connected line.
            None => {
                let mut link = Link::None;
                crate::machine::replug(&mut failures, "Serial", &old.rs232, &new.rs232, &mut link);
                if !matches!(link, Link::None) {
                    self.dev.rs232 = Some(rs232::Rs232Option::new(link));
                }
            }
        }
        self.dev.lsep.set_printer(new.print_server, self.now_ns());
        if old.network_differs(new) {
            self.dev.eth.link = Box::new(crate::host::net::NullLink);
            self.dev.eth.link = crate::host::net::link_for(new, new.host_mac());
        }
        failures.finish()
    }

    fn reset(&mut self) {
        self.iop.reset();
        self.cp.reset();
        self.dev.dma.reset();
        self.dev.fdc.reset();
        self.dev.reset_misc();
        self.dev.disk.reset();
        if let Some(t) = self.dev.trident.as_mut() {
            t.reset();
        }
        self.dev.eth.reset();
        self.dev.wake = 0;
        let Devices { display, fb, .. } = &mut self.dev;
        display.reset(fb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack header (`TridentPack::open` reads only that at first).
    fn pack(path: &std::path::Path, kind: u8) {
        let mut h = b"DUNTRID1".to_vec();
        h.resize(16, 0);
        h[8] = kind;
        std::fs::write(path, h).unwrap();
    }

    /// Boot diagnostic 0705 times the revolution of a 29 MB disk.
    #[test]
    fn an_sa4008_turns_at_2964_rpm() {
        let mut m = Dandelion::new(&Config { model: crate::machine::Model::Dandelion, ..Config::default() }).unwrap();
        m.dev.disk.drive.new_pack(disk::DriveType::Sa4008, std::path::Path::new("/dev/null"));
        let mut index_at = Vec::new();
        while index_at.len() < 3 {
            m.step();
            if !m.dev.disk.read_kstatus() & 0x80 != 0 {
                index_at.push(m.dev.sched.now());
                m.dev.disk.clr_kflags(&mut m.dev.wake);
            }
        }
        let revolution = index_at[2] - index_at[1];
        assert!((20_190_000..=20_290_000).contains(&revolution), "{revolution} ns");
    }

    #[test]
    fn trident_units_attach_and_replace_the_rigid_disk() {
        let dir = std::env::temp_dir().join(format!("dunnock-dlion-trident-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        pack(&dir.join("a.dsk"), 1);
        pack(&dir.join("b.dsk"), 2);
        let mut cfg = Config { model: crate::machine::Model::Dandelion, ..Config::default() };
        cfg.hard_disk = Some(dir.join("rigid.rd"));
        cfg.trident_controller = true;
        cfg.trident_disks[0] = Some(dir.join("a.dsk"));
        cfg.trident_disks[2] = Some(dir.join("b.dsk"));
        let m = Dandelion::new(&cfg).unwrap();
        let t = m.dev.trident.as_ref().unwrap();
        let kinds: Vec<_> = t.drives.iter().map(|d| d.pack.as_ref().map(|p| p.kind)).collect();
        assert_eq!(kinds, [Some(trident::TridentType::T80), None, Some(trident::TridentType::T300), None]);
        assert!(m.cp.extended_round);
        assert!(!dir.join("rigid.rd").exists(), "the rigid disk is not attached");
        // A Trident pack given as the rigid disk is unit 0.
        let cfg = Config { model: crate::machine::Model::Dandelion, hard_disk: Some(dir.join("b.dsk")), ..Config::default() };
        let m = Dandelion::new(&cfg).unwrap();
        assert_eq!(m.dev.trident.as_ref().unwrap().drives[0].pack.as_ref().map(|p| p.kind), Some(trident::TridentType::T300));
        // A rigid disk image is not a Trident pack.
        let mut cfg = Config { model: crate::machine::Model::Dandelion, trident_controller: true, ..Config::default() };
        std::fs::write(dir.join("q.rd"), [0u8; 64]).unwrap();
        cfg.trident_disks[1] = Some(dir.join("q.rd"));
        assert!(Dandelion::new(&cfg).err().unwrap().to_string().contains("Trident unit 1"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Serial port settings need no reset: a console comes with its port,
    /// and the Options card is fitted with its first line.
    #[test]
    fn a_running_8010_takes_its_serial_lines_and_raven_at_once() {
        let old = Config { model: crate::machine::Model::Dandelion, ..Config::default() };
        let mut m = Dandelion::new(&old).unwrap();
        assert!(m.consoles().is_empty() && m.dev.rs232.is_none() && m.dev.lsep.raven.is_none());
        let new = Config { dce: "console".into(), rs232: "console".into(), print_server: true, ..old.clone() };
        m.reconnect(&old, &new).unwrap();
        let ports: Vec<_> = m.consoles().into_iter().map(|(name, _)| name).collect();
        assert_eq!(ports, ["Printer port (TTY)", "RS232C port"]);
        assert!(m.dev.lsep.raven.is_some() && m.dev.lsep.uart.dsr, "the Raven answers");
        // Unchanged lines keep their ends (a console keeps its window).
        let pipe = m.consoles()[0].1.clone();
        let later = Config { rs232: "none".into(), ..new.clone() };
        m.reconnect(&new, &later).unwrap();
        assert!(std::sync::Arc::ptr_eq(&m.consoles()[0].1, &pipe));
        assert_eq!(m.consoles().len(), 1);
        // A line that cannot be opened is left unconnected and said so.
        let bad = Config { dce: "listen:notaport".into(), print_server: false, ..later.clone() };
        assert!(m.reconnect(&later, &bad).unwrap_err().starts_with("Printer:"));
        assert!(m.consoles().is_empty() && m.dev.lsep.raven.is_none());
    }
}
