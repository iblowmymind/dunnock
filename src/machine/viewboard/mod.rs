//! Xerox ViewBoard I, II and III: the Mesa processor boards of the XGV-PC
//! (GlobalView for the PC, internally "Bounty").
//!
//! A ViewBoard is a 6085 Mesa processor (the Daybreak CP, with 4 MB of its
//! own memory) on a PC card: ISA for ViewBoard I and II, Micro Channel for
//! ViewBoard III.  It has no I/O processor; the PC, running OS/2 and
//! TCALLEE.EXE, does every device's work through shared memory.  Dunnock
//! emulates the board at the register level (`board`) and re-implements
//! the PC's side (`host`), including the PC programs GlobalView talks to
//! over streams (`streams`): BFT, the file server behind PC File Access
//! (`bft`), serving `viewboard.pc_folder` as drive C: (and
//! `viewboard.pc_drive_X` as drive X:).
//!
//! * ViewBoard I: ISA, with its own 19-inch 1152 x 864 display (DSP19IN).
//! * ViewBoard II: ISA, the display on the PC's VGA (DSPVGA).
//! * ViewBoard III: Micro Channel (PS/2), the display on the PC's VGA.

mod bft;
pub mod board;
pub mod host;
pub mod keyboard;
mod streams;
#[cfg(test)]
mod tests;

use crate::config::{BootDevice, Config, NetInterface};
use crate::input::{Key, MouseButton};
use crate::host::media::floppy::FloppyImage;
use crate::video::Framebuffer;
use board::{Board, Bus};
use host::{Boot, DiskFile, Display, Host, HostConfig, State};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Nanoseconds per microcycle (the 6085's 8 MHz processor clock).
pub const NS_PER_CLOCK: u64 = 125;
/// Microcycles between visits of the host.
const SLICE: u32 = 512;
/// The longest one call waits in real time for a network reply (see
/// `Host::await_reply`) before returning to its caller.
const MAX_HOLD: std::time::Duration = std::time::Duration::from_millis(2);
/// Emulated time carried over a reply wait, at most.
const MAX_DEBT_NS: i64 = 100_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    One,
    Two,
    Three,
}

impl Variant {
    pub fn name(self) -> &'static str {
        match self {
            Variant::One => "Xerox ViewBoard I",
            Variant::Two => "Xerox ViewBoard II",
            Variant::Three => "Xerox ViewBoard III",
        }
    }

    /// The folder of the board's installation-disk files.
    pub fn rom_dir(self) -> PathBuf {
        let sub = match self {
            Variant::One => "vb1",
            Variant::Two => "vb2",
            Variant::Three => "vb3",
        };
        crate::config::rom_dir().join("viewboard").join(sub)
    }

    pub fn bus(self) -> Bus {
        if self == Variant::Three { Bus::Mca } else { Bus::Isa }
    }

    /// The display the board drives unless configured otherwise.
    pub fn default_display(self) -> Display {
        match self {
            Variant::One => Display::Internal,
            _ => Display::Vga { width: 1024, height: 768 },
        }
    }
}

/// `viewboard.display`: "19in" (ViewBoard I only) or WIDTHxHEIGHT for the
/// PC's display (640x480, 800x600, 1024x768).
pub fn display_for(variant: Variant, cfg: &Config) -> Display {
    match cfg.option("viewboard.display").map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("19in") || s.eq_ignore_ascii_case("internal") => {
            if variant == Variant::One { Display::Internal } else { variant.default_display() }
        }
        Some(s) => match s.split_once(['x', 'X']).and_then(|(w, h)| Some((w.trim().parse::<u16>().ok()?, h.trim().parse::<u16>().ok()?))) {
            Some((w, h)) if w % 16 == 0 && (320..=1600).contains(&w) && (200..=1200).contains(&h) => Display::Vga { width: w, height: h },
            _ => variant.default_display(),
        },
        None => variant.default_display(),
    }
}

/// The microcode and boot files of XGV-PC 3.2, from each board's own
/// installation disk: ViewBoard I's (300E11503) has an earlier BTYINIT and
/// BTYMESA (1990-91) than the ViewBoard II and III disks (300E25161,
/// 300E38310, 1991-09); the germ and the rest are the same on all three.
struct Roms {
    btyinit: Vec<u8>,
    btymesa: Vec<u8>,
    germ: Vec<u8>,
}

impl Roms {
    fn load(variant: Variant) -> io::Result<Roms> {
        let dir = variant.rom_dir();
        let read = |n: &str| std::fs::read(dir.join(n)).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.join(n).display())));
        Ok(Roms { btyinit: read("btyinit.mmc")?, btymesa: read("btymesa.mmc")?, germ: read("btygerm.dat")? })
    }
}

/// BOOTPAGE.DAT: the first pages of a new BTYDSK01.DSK.
pub fn bootpage(variant: Variant) -> io::Result<Vec<u8>> {
    std::fs::read(variant.rom_dir().join("bootpage.dat"))
}

pub struct ViewBoard {
    variant: Variant,
    board: Board,
    host: Host,
    roms: Roms,
    now: u64,
    debt: i64,
    clock_frac: u64,
    last_render: Option<Instant>,
    disk_path: Option<PathBuf>,
    floppy_path: Option<PathBuf>,
    floppy_wp: bool,
    hcfg: HostConfigTemplate,
}

/// What a reset rebuilds the host from.
#[derive(Clone)]
struct HostConfigTemplate {
    display: Display,
    boot: Boot,
    id: [u8; 6],
    ether: bool,
    printer: bool,
    tod: i64,
    /// The machine's configuration, for its Ethernet attachment (a NetHub
    /// or the local network services, rebuilt at each reset).
    net: (std::sync::Arc<Config>, [u8; 6]),
    dce: String,
    rs232: Option<String>,
    pc_drives: bft::Drives,
}

impl ViewBoard {
    /// What the host software is started with at each reset.
    fn template(variant: Variant, cfg: &Config) -> HostConfigTemplate {
        let id = cfg.host_mac();
        let boot = match cfg.boot {
            BootDevice::Floppy | BootDevice::FloppyDiagnostics => Boot::Floppy,
            BootDevice::Ethernet | BootDevice::EthernetDiagnostics | BootDevice::AlternateEthernet => Boot::Ether,
            _ => Boot::Disk,
        };
        let rs232 = cfg.rs232.trim();
        HostConfigTemplate {
            display: display_for(variant, cfg),
            boot,
            id,
            ether: cfg.net_interface != NetInterface::None,
            printer: !cfg.dce.trim().is_empty() && !cfg.dce.trim().eq_ignore_ascii_case("none"),
            tod: cfg.tod_seconds().map(|t| t as i64).unwrap_or(0),
            net: (std::sync::Arc::new(cfg.clone()), id),
            dce: cfg.dce.clone(),
            rs232: (!rs232.is_empty() && !rs232.eq_ignore_ascii_case("none")).then(|| rs232.to_string()),
            pc_drives: bft::Drives::from_options(|k| cfg.option(k).map(str::to_string)),
        }
    }

    pub fn new(variant: Variant, cfg: &Config) -> io::Result<ViewBoard> {
        let id = cfg.host_mac();
        let hcfg = Self::template(variant, cfg);
        let mut m = ViewBoard {
            variant,
            board: Board::new(variant.bus(), id),
            host: Self::make_host(&hcfg, 0),
            roms: Roms::load(variant)?,
            now: 0,
            debt: 0,
            clock_frac: 0,
            last_render: None,
            disk_path: cfg.hard_disk.clone(),
            floppy_path: cfg.floppy.clone(),
            floppy_wp: cfg.floppy_write_protect,
            hcfg,
        };
        m.power_on()?;
        Ok(m)
    }

    fn make_host(t: &HostConfigTemplate, now: u64) -> Host {
        let cfg = HostConfig {
            display: t.display,
            boot: t.boot,
            id: t.id,
            ether: t.ether,
            serial: t.rs232.is_some(),
            printer: t.printer,
            fifo_depth: 0x14,
            pc_drives: t.pc_drives.clone(),
        };
        let link = crate::host::net::link_for(&t.net.0, t.net.1);
        let printer = crate::host::serial::Link::open(&t.dce).unwrap_or(crate::host::serial::Link::None);
        let serial = t.rs232.as_deref().map(|s| crate::host::serial::Link::open(s).unwrap_or(crate::host::serial::Link::None));
        Host::new(cfg, now, t.tod + (now / 1_000_000_000) as i64, link, printer, serial)
    }

    /// TCALLEE's start: open the disk and floppy, load the board, start Mesa.
    fn power_on(&mut self) -> io::Result<()> {
        if let Some(p) = &self.disk_path {
            match DiskFile::open(p) {
                Ok(mut d) => match d.bind(self.hcfg.id) {
                    Ok(()) => self.host.disk = Some(d),
                    Err(e) => self.fail(e),
                },
                Err(e) => self.fail(format!("{}: {e}", p.display())),
            }
        }
        if let Some(p) = &self.floppy_path {
            let mut img = FloppyImage::load(p)?;
            img.write_protected |= self.floppy_wp;
            self.host.floppy = Some(img);
        }
        if self.host.state == State::Running {
            if let Err(e) = self.host.boot(&mut self.board, &self.roms.btyinit, &self.roms.btymesa, &self.roms.germ) {
                self.fail(e);
            }
        }
        Ok(())
    }

    fn fail(&mut self, msg: String) {
        eprintln!("viewboard: {msg}");
        self.host.message = msg;
        self.host.state = State::Failed;
    }

    pub fn key_label(key: Key) -> Option<&'static str> {
        keyboard::key_label(key)
    }

    pub fn board(&self) -> &Board {
        &self.board
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Run the processor and the host for the time owed (`debt`).  While
    /// Mesa waits for a network reply emulated time stands still; with
    /// `yield_on_hold` the call returns after a couple of milliseconds of
    /// that, keeping what is still owed, instead of waiting it out.
    fn run_debt(&mut self, yield_on_hold: bool) {
        if let Some(f) = self.host.floppy.as_mut() {
            f.flush_due();
        }
        if let Some((t, path)) = std::env::var("DUNNOCK_VB_DUMP_AT").ok().and_then(|v| v.split_once(':').map(|(a, b)| (a.parse::<f64>().unwrap_or(0.0), b.to_string()))) {
            if self.now as f64 / 1e9 >= t && !std::path::Path::new(&path).exists() {
                let _ = std::fs::write(&path, &self.board.ram);
            }
        }
        let mut held: Option<Instant> = None;
        while self.debt > 0 {
            if self.host.state == State::Running {
                if !self.host.await_reply() {
                    // Mesa waits for a network reply: emulated time stands
                    // still.  Poll for it briefly, then give the caller its
                    // thread back and resume on the next call, keeping the
                    // time owed (bounded, like the front ends' catch-up).
                    let t = *held.get_or_insert_with(Instant::now);
                    if yield_on_hold && t.elapsed() >= MAX_HOLD {
                        self.debt = self.debt.min(MAX_DEBT_NS);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_micros(100));
                    continue;
                }
                self.board.run(SLICE);
            }
            let ns = SLICE as u64 * NS_PER_CLOCK + self.clock_frac;
            self.clock_frac = 0;
            self.now += ns;
            self.debt -= ns as i64;
            self.host.service(&mut self.board, self.now);
        }
    }

    fn render(&mut self) {
        self.host.render(&self.board);
        self.last_render = Some(Instant::now());
    }
}

impl crate::machine::Machine for ViewBoard {
    fn name(&self) -> &'static str {
        self.variant.name()
    }

    fn run_for(&mut self, ns: u64) {
        // Scripted callers (the console, tests) expect the whole time to
        // pass, so this one waits out a network reply.
        self.debt += ns as i64;
        self.run_debt(false);
        // Rendering redraws only what changed, so it runs at every frame
        // time: the cursor moves through the DCB without marking the frame.
        let due = self.last_render.map(|t| t.elapsed().as_millis() >= 15).unwrap_or(true);
        if due {
            self.render();
        }
    }

    fn run_for_deferred(&mut self, ns: u64) {
        self.debt += ns as i64;
        self.run_debt(true);
    }

    fn now_ns(&self) -> u64 {
        self.now
    }

    fn framebuffer(&self) -> &Framebuffer {
        &self.host.fb
    }

    fn refresh_display(&mut self) {
        self.render();
    }

    fn key(&mut self, key: Key, down: bool) {
        self.host.key(&mut self.board, key, down);
    }

    fn peek(&mut self, addr: u32, len: usize) -> Vec<u8> {
        (0..len).map(|i| self.board.ram[(addr as usize + i) % self.board.ram.len()]).collect()
    }

    fn dump_memory(&mut self, p: &str) {
        let _ = std::fs::write(format!("{p}.ram"), &self.board.ram);
    }

    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        Some(&self.board.keys)
    }

    fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.host.mouse_move(dx, dy);
    }

    fn mouse_button(&mut self, b: MouseButton, down: bool) {
        let i = match b {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
        };
        self.host.mouse_button(&mut self.board, i, down);
    }

    fn mp_code(&self) -> Option<u16> {
        self.host.mp
    }

    fn insert_floppy(&mut self, _drive: super::FloppyDrive, path: Option<&Path>) -> io::Result<()> {
        if let Some(f) = self.host.floppy.as_mut() {
            f.save_if_modified()?;
        }
        self.host.floppy = match path {
            Some(p) => {
                let mut img = FloppyImage::load(p)?;
                img.write_protected |= self.floppy_wp;
                Some(img)
            }
            None => None,
        };
        self.floppy_path = path.map(Path::to_path_buf);
        self.host.floppy_changed(&mut self.board);
        Ok(())
    }

    fn floppy_file(&self, _drive: super::FloppyDrive) -> Option<std::path::PathBuf> {
        self.host.floppy.as_ref().map(|f| f.path.clone())
    }

    fn save(&mut self) -> Result<(), String> {
        self.host.floppy.as_mut().map_or(Ok(()), |f| f.save_if_modified()).map_err(|e| format!("floppy: {e}"))
    }

    /// The last save, after the developer's traces and counts, if any
    /// were asked for, are printed.
    fn shutdown(&mut self) -> Result<(), String> {
        // Debugging aids shared with the 6085 (DUNNOCK_OPCOUNT, DUNNOCK_OPHIST).
        if let Some(c) = &self.board.cp.op_count {
            eprintln!("opcode dispatch counts (opcode=count):");
            for (i, n) in c.iter().enumerate().filter(|(_, n)| **n > 0) {
                eprint!("{i:02x}={n} ");
            }
            eprintln!();
        }
        if let Some(h) = &self.board.cp.map_hist {
            eprintln!("last {} Map<- references (uPC vpage=entry):", h.len());
            for (i, (pc, va, e)) in h.iter().enumerate() {
                eprint!("{pc:03x}:{va:05x}={e:04x}{}", if i % 8 == 7 { "\n" } else { " " });
            }
            eprintln!();
        }
        if let Some(h) = &self.board.cp.op_hist {
            eprintln!("last {} opcode dispatches (uPC: opcode):", h.len());
            for (i, (pc, op, ib)) in h.iter().enumerate() {
                eprint!("{pc:03x}:{op:02x}@{ib:05x}{}", if i % 8 == 7 { "\n" } else { " " });
            }
            eprintln!();
        }
        self.save()
    }

    fn halted(&self) -> Option<String> {
        (self.host.state != State::Running).then(|| self.host.message.clone())
    }

    fn status(&self) -> String {
        let s = match self.host.state {
            State::Running => match self.host.mp {
                Some(mp) => format!("MP {mp:04}"),
                None => "running".to_string(),
            },
            _ => self.host.message.clone(),
        };
        format!("{}: {s}", self.variant.name())
    }

    fn reconnect(&mut self, old: &Config, new: &Config) -> Result<(), String> {
        let mut failures = crate::machine::Failures::default();
        self.host.replug(&mut failures, old, new);
        // What the host software tells the board is fitted follows at the
        // next reset.
        self.hcfg = Self::template(self.variant, new);
        failures.finish()
    }

    fn reset(&mut self) {
        if let Err(e) = self.save() {
            eprintln!("viewboard: {e}");
        }
        self.board = Board::new(self.variant.bus(), self.hcfg.id);
        self.host = Self::make_host(&self.hcfg, self.now);
        if let Err(e) = self.power_on() {
            self.fail(e.to_string());
        }
    }

    fn beeper(&self) -> Option<f64> {
        self.host.beep
    }
}

/// Disk sizes offered for a new BTYDSK01.DSK (INSTALL takes any whole
/// number of megabytes from 20 to 999).
pub const DISK_SIZES: [u32; 6] = [20, 40, 80, 120, 200, 300];

pub fn disk_key(mb: u32) -> &'static str {
    match mb {
        20 => "20mb",
        40 => "40mb",
        80 => "80mb",
        120 => "120mb",
        200 => "200mb",
        _ => "300mb",
    }
}

/// Create a BTYDSK01.DSK of `kind` ("NNmb", or a bare number of megabytes)
/// as INSTALL.EXE does.
pub fn new_disk(variant: Variant, kind: &str, path: &Path) -> Result<String, String> {
    let k = kind.trim().to_ascii_lowercase();
    let mb: u32 = k.trim_end_matches("mb").trim().parse().map_err(|_| format!("unknown ViewBoard disk size {kind} (20mb..999mb)"))?;
    if !(20..=999).contains(&mb) {
        return Err(format!("ViewBoard disks are 20 to 999 MB, not {mb}"));
    }
    let bp = bootpage(variant).map_err(|e| format!("bootpage.dat: {e}"))?;
    DiskFile::create(path, mb, &bp).map_err(|e| e.to_string())?;
    Ok(format!("{mb} MB XGV-PC virtual disk (BOOTPAGE installed; bound to the board on first use)"))
}

/// The processor ID a BTYDSK01.DSK is bound to (None while unbound).
pub fn disk_owner(path: &Path) -> Result<Option<[u8; 6]>, String> {
    let mut d = DiskFile::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let t = d.trailer().map_err(|e| e.to_string())?;
    Ok((t != [0; 6]).then(|| host::decode_id(t)))
}

/// SECURE.EXE: bind a BTYDSK01.DSK to the board with processor ID `id`
/// (rewrite its trailer), so that board's TCALLEE accepts it.
pub fn rebind_disk(path: &Path, id: [u8; 6]) -> Result<String, String> {
    let before = disk_owner(path)?;
    let mut f = std::fs::OpenOptions::new().write(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    use std::io::{Seek, SeekFrom, Write};
    f.seek(SeekFrom::End(-6)).and_then(|_| f.write_all(&host::encode_id(id))).map_err(|e| e.to_string())?;
    let hex = |i: [u8; 6]| i.iter().map(|b| format!("{b:02X}")).collect::<String>();
    Ok(match before {
        Some(old) if old == id => format!("{} is already bound to processor {}", path.display(), hex(id)),
        Some(old) => format!("{} re-bound from processor {} to {}", path.display(), hex(old), hex(id)),
        None => format!("{} bound to processor {}", path.display(), hex(id)),
    })
}
