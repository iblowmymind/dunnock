//! The Xerox 1100 "Dolphin" (D0): a microprogrammed processor with sixteen
//! microcode tasks, 4K x 36 writable control store, a pipelined memory
//! system with a 16K-entry map, and I/O controllers that share the processor
//! (UTVFC display/keyboard, RDC rigid disk, Ethernet).
//!
//! Primary sources: the D0 Hardware Manual (May 1979), D0Lang.mc and the
//! Xerox microcode (Boot, Initial, AMesa, Pilot) from the Xerox PARC archive
//! at the Computer History Museum, and the boot EPROMs on bitsavers.

pub mod altofs;
pub mod altopack;
pub mod cdc;
pub mod cpu;
pub mod disasm;
pub mod ether3;
pub mod mem;
pub mod rdc;
pub mod tms1000;
pub mod microcode;
pub mod utvfc;

use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;
use cpu::{BootReason, Cpu, IoBus, CYCLE_NS};

/// Crystal frequencies Dolphins were built with, in MHz; a microinstruction
/// cycle is four crystal periods (40 MHz: 100 ns).
pub const CRYSTALS: [f64; 3] = [40.0, 44.5, 50.0];
/// The option naming the boot server's folder.
const BOOT_DIR: &str = "dolphin.boot_dir";
use mem::Storage;
use std::io;

/// An I/O controller board on the D0 backplane (section 6).  A board may
/// serve several tasks (the Ethernet has an output and an input task); each
/// such "unit" has its own CAddr' register on the controller address chain,
/// in the order given by the unit numbers.
pub trait Controller: Send {
    /// Number of task (CAddr) registers on the board.
    fn units(&self) -> usize {
        1
    }
    /// Input register 0 of `unit`: the identification number.
    fn id(&self, unit: usize) -> u16;
    fn input(&mut self, unit: usize, reg: u8) -> u16;
    fn output(&mut self, unit: usize, reg: u8, v: u16);
    fn io_fetch(&mut self, _unit: usize, _reg: u8, _words: &[u16]) {}
    fn io_store(&mut self, _unit: usize, _reg: u8, words: &mut [u16]) {
        words.fill(0);
    }
    fn strobe(&mut self, _unit: usize) {}
    fn attn(&self, _unit: usize) -> bool {
        false
    }
    fn wakeup(&self, _unit: usize) -> bool {
        false
    }
    fn reset(&mut self) {}
    /// The board, if it is the Ethernet controller.
    fn as_ether3(&mut self) -> Option<&mut ether3::Ether3> {
        None
    }
    /// Advance the controller to emulated time `now_ns`.
    fn tick(&mut self, _now_ns: u64) {}
    /// Earliest emulated time at which the controller needs `tick` again.
    fn next_event(&self) -> u64 {
        u64::MAX
    }
    /// Bring the controller up to `now_ns` before the processor accesses it.
    fn sync(&mut self, _now_ns: u64) {}
    /// The processor has dispatched this unit's task (see IoBus::task_run).
    fn task_run(&mut self, _unit: usize) {}
    /// The processor has switched from this unit's task to another.
    fn task_left(&mut self, _unit: usize) {}
    /// Keyboard and mouse events from the host.
    fn host_input(&mut self, _ev: &HostInput) {}
    /// One-line state summary for debugging.
    fn debug_state(&self) -> String {
        String::new()
    }
    /// The picture, for a display controller.
    fn framebuffer(&self) -> Option<&Framebuffer> {
        None
    }
    /// The picture, for a colour display controller (a second monitor).
    fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        None
    }
    /// Write persistent state (disk packs) back to its files.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A host keyboard or mouse event delivered to the controllers.
pub enum HostInput {
    Key(Key, bool),
    MouseMove(i32, i32),
    Button(MouseButton, bool),
}

/// The backplane: controllers with their CAddr' registers in chain order.
pub struct Backplane {
    pub boards: Vec<Box<dyn Controller>>,
    /// (board, unit, CAddr') for each register on the address chain.
    chain: Vec<(usize, usize, u8)>,
    /// Tasks with a controller on the chain, updated on address shifts.
    addressed: u16,
    pub now_ns: u64,
    /// Cached wakeup mask; recomputed after every controller access.
    wake: u16,
    next_event: u64,
    /// The task the processor last dispatched.
    cur_task: u8,
}

impl Backplane {
    pub fn new(boards: Vec<Box<dyn Controller>>) -> Backplane {
        let mut chain = Vec::new();
        for (k, b) in boards.iter().enumerate() {
            for u in 0..b.units() {
                chain.push((k, u, 0xf));
            }
        }
        let addressed = u16::from(!chain.is_empty()); // All CAddr' initially 0xf.
        let mut bp = Backplane { boards, chain, addressed, now_ns: 0, wake: 0, next_event: 0, cur_task: 0 };
        bp.refresh();
        bp
    }

    fn find(&mut self, task: u8) -> Option<(usize, usize)> {
        let r = self.chain.iter().find(|c| !c.2 & 0xf == task).map(|c| (c.0, c.1));
        if let Some((k, _)) = r {
            self.boards[k].sync(self.now_ns);
        }
        r
    }

    fn refresh(&mut self) {
        let mut w = 0u16;
        let mut next = u64::MAX;
        for &(k, u, c) in self.chain.iter() {
            if self.boards[k].wakeup(u) {
                w |= 1 << (!c & 0xf);
            }
        }
        for b in self.boards.iter() {
            next = next.min(b.next_event());
        }
        self.wake = w;
        self.next_event = next;
    }

    /// Bring every controller up to `now_ns`.
    pub fn advance(&mut self, now_ns: u64) {
        self.now_ns = now_ns;
        if now_ns >= self.next_event {
            for b in self.boards.iter_mut() {
                b.tick(now_ns);
            }
            self.refresh();
        }
    }
}

impl IoBus for Backplane {
    fn input(&mut self, addr: u8) -> u16 {
        let v = match self.find(addr >> 4) {
            Some((k, u)) => {
                if addr & 0xf == 0 {
                    self.boards[k].id(u)
                } else {
                    self.boards[k].input(u, addr & 0xf)
                }
            }
            None => 0xffff,
        };
        self.refresh();
        v
    }

    fn output(&mut self, addr: u8, v: u16) {
        if let Some((k, u)) = self.find(addr >> 4) {
            self.boards[k].output(u, addr & 0xf, v);
            self.refresh();
        }
    }

    fn io_fetch(&mut self, addr: u8, words: &[u16]) {
        if let Some((k, u)) = self.find(addr >> 4) {
            self.boards[k].io_fetch(u, addr & 0xf, words);
            self.refresh();
        }
    }

    fn io_store(&mut self, addr: u8, words: &mut [u16]) {
        match self.find(addr >> 4) {
            Some((k, u)) => {
                self.boards[k].io_store(u, addr & 0xf, words);
                self.refresh();
            }
            None => words.fill(0xffff),
        }
    }

    fn task_run(&mut self, task: u8) {
        let prev = self.cur_task;
        self.cur_task = task;
        if self.addressed & ((1 << task) | (1 << prev)) == 0 {
            return;
        }
        let mut any = false;
        for i in 0..self.chain.len() {
            let (k, u, c) = self.chain[i];
            let t = !c & 0xf;
            if t == prev && prev != task {
                self.boards[k].sync(self.now_ns);
                self.boards[k].task_left(u);
                any = true;
            }
            if t == task {
                self.boards[k].sync(self.now_ns);
                self.boards[k].task_run(u);
                any = true;
            }
        }
        if any {
            self.refresh();
        }
    }

    fn io_strobe(&mut self, task: u8) {
        for i in 0..self.chain.len() {
            let (k, u, c) = self.chain[i];
            if !c & 0xf == task {
                self.boards[k].sync(self.now_ns);
                self.boards[k].strobe(u);
            }
        }
        self.refresh();
    }

    fn io_attn(&mut self, task: u8) -> bool {
        if self.addressed & (1 << task) == 0 {
            return false;
        }
        let now = self.now_ns;
        let (boards, chain) = (&mut self.boards, &self.chain);
        chain.iter().any(|&(k, u, c)| {
            !c & 0xf == task && {
                boards[k].sync(now);
                boards[k].attn(u)
            }
        })
    }

    fn wakeups(&self) -> u16 {
        self.wake
    }

    fn sr_clock(&mut self, bit: bool) {
        // Each CAddr' register shifts toward its low-order bit; SROut' (the
        // bit shifted out) feeds the next register's SRIn'.
        let mut inb = bit as u8;
        self.addressed = 0;
        for c in self.chain.iter_mut() {
            let out = c.2 & 1;
            c.2 = (c.2 >> 1) | (inb << 3);
            self.addressed |= 1 << (!c.2 & 0xf);
            inb = out;
        }
        self.refresh();
    }

    fn reset(&mut self) {
        for b in self.boards.iter_mut() {
            b.reset();
        }
        self.refresh();
    }
}

pub struct Dolphin {
    pub cpu: Cpu,
    pub bus: Backplane,
    fb: Framebuffer,
    now_ns: u64,
    /// Emulated time in picoseconds, and the cycle time.
    now_ps: u64,
    cycle_ps: u64,
    /// Power-on keys (KB0 with those keys down, see Settings::boot_keys),
    /// and where the keyboard boot that hands them to Initial has got to.
    pub boot_keys: Option<u16>,
    kb_boot: KbBoot,
    kb_check_ns: u64,
    /// The misc board's time-of-day and power controller.
    pub tms: tms1000::Tms1000,
}

/// The settings of the [dolphin] configuration section.
pub struct Settings {
    /// Storage boards (1..8: memory boards go in backplane slots 5-12, and
    /// "the Dolphin can be configured with a maximum of eight memory
    /// boards", Dolphin Site Guide; the 1100 was sold with six).
    pub storage_boards: usize,
    /// Words per storage board, in K: 64, 96 or 128 (HM 5.9: 64K and 96K
    /// boards, 128K planned; each slot decodes a 128K
    /// region, so a 96K board leaves a 32K hole, 5.9).  Smalltalk-80 needs
    /// four 128K boards.
    pub card_kwords: u32,
    pub crystal_mhz: f64,
    pub terminal: utvfc::Terminal,
    /// Keyboard-boot selection, as KB0 (0 bits = keys down), or None for
    /// the default boot of the initial microcode.
    pub boot_keys: Option<u16>,
    /// A CDC colour display controller is fitted (`dolphin.colour`).
    pub colour: bool,
}

/// The power-on keyboard boot (Dolphin::select_boot).
#[derive(Clone, Copy, Debug, PartialEq)]
enum KbBoot {
    /// Waiting for microcode that reads the keyboard; since when it has.
    Waiting { since: Option<u64> },
    /// Keys down; the boot button goes down shortly.
    Holding { at: u64 },
    /// Boot button down.
    Pressing { at: u64 },
    /// Boot button up; the keys come up shortly.
    Letting { at: u64 },
    Done,
}

/// Keyboard boot selections decoded by Initial (Initial.mc): name, keys
/// held, KB0 value, and the name menus and settings show.
pub const BOOT_SELECTIONS: [(&str, &str, u16, &str); 7] = [
    ("alto-disk", "D", 0o175777, "Alto disk"),
    ("alto-disk-2", "0", 0o177577, "Alto disk 2"),
    ("pilot-disk", "P", 0o177757, "Pilot disk"),
    ("alto-ether", "BS", 0o177776, "Alto Ethernet"),
    ("pilot-ether", "BS P", 0o177756, "Pilot Ethernet"),
    ("alphamesa-ether", "BS V", 0o177376, "AlphaMesa Ethernet"),
    ("storage-test", "7", 0o173777, "Storage test"),
];

impl Settings {
    pub fn from_config(cfg: &Config) -> Result<Settings, String> {
        let opt = |k: &str| cfg.options.get(&format!("dolphin.{k}")).map(|v| v.trim().to_ascii_lowercase());
        let storage_boards = match opt("storage_boards") {
            Some(v) => v.parse().ok().filter(|n| (1..=8).contains(n)).ok_or("dolphin.storage_boards must be 1 to 8")?,
            None => 6,
        };
        let card_kwords = match opt("storage_card_kwords") {
            Some(v) => v.parse().ok().filter(|n| matches!(*n, 64 | 96 | 128)).ok_or("dolphin.storage_card_kwords must be 64, 96 or 128")?,
            None => 96,
        };
        let crystal_mhz = match opt("crystal_mhz") {
            Some(v) => v.parse().ok().filter(|f| CRYSTALS.contains(f)).ok_or("dolphin.crystal_mhz must be 40, 44.5 or 50")?,
            None => 40.0,
        };
        let terminal = match opt("terminal").as_deref() {
            Some("csl") => utvfc::Terminal::Csl,
            None | Some("lf") => utvfc::Terminal::LfCsl,
            Some(_) => return Err("dolphin.terminal must be csl or lf".into()),
        };
        let boot_keys = match opt("boot").as_deref() {
            None | Some("") | Some("default") => None,
            Some(b) => Some(
                BOOT_SELECTIONS
                    .iter()
                    .find(|s| s.0 == b)
                    .map(|s| s.2)
                    .ok_or("dolphin.boot must be default, alto-disk, alto-disk-2, pilot-disk, alto-ether, pilot-ether, alphamesa-ether or storage-test")?,
            ),
        };
        let colour = opt("colour").as_deref() == Some("true");
        Ok(Settings { storage_boards, card_kwords, crystal_mhz, terminal, boot_keys, colour })
    }
}

pub fn load_boot_rom(dir: &std::path::Path) -> io::Result<Vec<u64>> {
    let hi = std::fs::read(dir.join("cs-u35.bin"))?;
    let lo = std::fs::read(dir.join("cs-u37.bin"))?;
    if hi.len() != 2048 || lo.len() != 2048 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "D0 boot EPROMs must be 2048 bytes each"));
    }
    Ok(microcode::boot_rom_from_eproms(&hi, &lo))
}

/// The standard board complement: a 3 Mb Ethernet with a boot server and a
/// UTVFC display/keyboard controller.
pub fn default_boards(rom_dir: &std::path::Path) -> Vec<Box<dyn Controller>> {
    boards_with_disk(rom_dir, None, Vec::new())
}

/// The standard boards plus an RDC, with `disk` mounted as drive 0.
/// `files`, if any, are published by the Pup FTP server.
pub fn boards_with_disk(rom_dir: &std::path::Path, disk: Option<rdc::Sa4000>, files: Vec<crate::localnet::store::Share>) -> Vec<Box<dyn Controller>> {
    let mut server = ether3::BootServer::new(0o1, rom_dir.join("boot"));
    if !files.is_empty() {
        server = server.with_files(files);
    }
    let mut v: Vec<Box<dyn Controller>> =
        vec![Box::new(ether3::Ether3::new(0o100, Box::new(server))), Box::new(utvfc::Utvfc::new(utvfc::Terminal::Csl))];
    if let Some(d) = disk {
        v.push(Box::new(rdc::Rdc::new(Some(d))));
    }
    v
}

impl Dolphin {
    pub fn with_parts(rom: Vec<u64>, cards: &[u32], boards: Vec<Box<dyn Controller>>) -> Dolphin {
        let mut d = Dolphin {
            cpu: Cpu::new(Storage::new(cards), rom),
            bus: Backplane::new(boards),
            fb: Framebuffer::new(1024, 808),
            now_ns: 0,
            now_ps: 0,
            tms: tms1000::Tms1000::default(),
            cycle_ps: CYCLE_NS * 1000,
            boot_keys: None,
            kb_boot: KbBoot::Done,
            kb_check_ns: 0,
        };
        d.cpu.boot(BootReason::Panel, &mut d.bus);
        d
    }

    pub fn new(cfg: &Config) -> io::Result<Dolphin> {
        let set = Settings::from_config(cfg).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let dir = crate::config::rom_dir().join("1100");
        let rom = load_boot_rom(&dir)?;
        let disk = match &cfg.hard_disk {
            Some(p) => Some(rdc::Sa4000::load(p).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", p.display())))?),
            None => None,
        };
        let boards: Vec<Box<dyn Controller>> = vec![
            Box::new(ether3::Ether3::new(ether3::machine_host(cfg), ether3::node_from(cfg, BOOT_DIR))),
            Box::new(utvfc::Utvfc::new(set.terminal)),
            // The RDC is fitted whether or not a pack is mounted.
            Box::new(rdc::Rdc::new(disk)),
        ];
        let mut boards = boards;
        if set.colour {
            boards.push(Box::new(cdc::Cdc::default()));
        }
        let mut d = Dolphin::with_parts(rom, &vec![set.card_kwords; set.storage_boards], boards);
        d.cycle_ps = (4.0e6 / set.crystal_mhz).round() as u64;
        d.cpu.rs232 = crate::machine::bitline::BitLine::new(
            crate::host::serial::Link::open(&cfg.rs232).map_err(|e| io::Error::other(format!("Serial: {e}")))?,
            cfg.line_baud,
        );
        d.boot_keys = set.boot_keys;
        d.select_boot();
        Ok(d)
    }

    /// Arm the power-on keys: a keyboard boot with those keys held, done
    /// as a user would on a real Dolphin. Initial takes the boot keys only
    /// from a keyboard boot (the running microcode's display task puts KB0
    /// in BootTask's T1 when it sees the boot button on the keyboard's back
    /// channel), so the machine first boots as it would anyway, and once
    /// the running microcode keeps the keyboard words up to date the keys
    /// go down and the boot button is pressed.
    pub fn select_boot(&mut self) {
        self.kb_boot = if self.boot_keys.is_some() { KbBoot::Waiting { since: None } } else { KbBoot::Done };
    }

    /// Whether the running microcode is keeping the Alto keyboard words
    /// (177034-177037) in step with the keyboard, i.e. is reading the back
    /// channel, where a keyboard boot is noticed.
    fn keyboard_serviced(&self) -> bool {
        (0o177034..=0o177037u32).all(|va| self.cpu.mem.translate(va).and_then(|r| self.cpu.mem.read(r)) == Some(0xffff))
    }

    fn kb0_keys(word: u16) -> Vec<Key> {
        utvfc::kb0_keys(word)
    }

    /// Step the power-on keyboard boot along (see `select_boot`).
    fn kb_boot_step(&mut self) {
        const SETTLED_NS: u64 = 1_000_000_000;
        const GIVE_UP_NS: u64 = 120_000_000_000;
        let now = self.now_ns;
        let Some(word) = self.boot_keys else { return };
        match self.kb_boot {
            KbBoot::Done => {}
            KbBoot::Waiting { since } => {
                if now > GIVE_UP_NS {
                    self.kb_boot = KbBoot::Done;
                } else if !self.keyboard_serviced() {
                    self.kb_boot = KbBoot::Waiting { since: None };
                } else if let Some(t) = since {
                    if now >= t + SETTLED_NS {
                        for k in Self::kb0_keys(word) {
                            self.host_input(HostInput::Key(k, true));
                        }
                        self.kb_boot = KbBoot::Holding { at: now };
                    }
                } else {
                    self.kb_boot = KbBoot::Waiting { since: Some(now) };
                }
            }
            KbBoot::Holding { at } if now >= at + 200_000_000 => {
                self.host_input(HostInput::Key(utvfc::BOOT_KEY, true));
                self.kb_boot = KbBoot::Pressing { at: now };
            }
            KbBoot::Pressing { at } if now >= at + 500_000_000 => {
                self.host_input(HostInput::Key(utvfc::BOOT_KEY, false));
                self.kb_boot = KbBoot::Letting { at: now };
            }
            KbBoot::Letting { at } if now >= at + 300_000_000 => {
                for k in Self::kb0_keys(word) {
                    self.host_input(HostInput::Key(k, false));
                }
                self.kb_boot = KbBoot::Done;
            }
            _ => {}
        }
    }

    fn host_input(&mut self, ev: HostInput) {
        for b in self.bus.boards.iter_mut() {
            b.host_input(&ev);
        }
    }

    /// Execute one microinstruction and advance the controllers.
    pub fn step(&mut self) {
        self.cpu.now_ns = self.now_ns;
        let c = self.cpu.step(&mut self.bus) as u64;
        self.now_ps += c * self.cycle_ps;
        self.now_ns = self.now_ps / 1000;
        self.bus.advance(self.now_ns);
        self.cpu.rs232.poll(self.now_ns);
        if self.kb_boot != KbBoot::Done && self.now_ns >= self.kb_check_ns {
            self.kb_check_ns = self.now_ns + 1_000_000;
            self.kb_boot_step();
        }
        // The TMS1000's SetTime input is RS232 output bit 0o20; its output
        // is the TimeOut branch condition. Its alarm turns the D0 on.
        if self.tms.tick(self.now_ns, self.cpu.rs232_out & 0o20 != 0, self.cpu.powered) {
            self.cpu.boot(cpu::BootReason::Power, &mut self.bus);
        }
        self.cpu.tod_line = self.tms.line;
    }

    /// Let `ns` of emulated time pass with the processor stopped (halted by
    /// Midas at a breakpoint, or an operator waiting): the controllers and
    /// the TMS1000 keep running.
    pub fn wait_halted(&mut self, ns: u64) {
        let target = self.now_ns + ns;
        while self.now_ns < target {
            self.now_ns += 1000;
            self.now_ps = self.now_ns * 1000;
            self.bus.advance(self.now_ns);
            if self.tms.tick(self.now_ns, self.cpu.rs232_out & 0o20 != 0, self.cpu.powered) {
                self.cpu.boot(cpu::BootReason::Power, &mut self.bus);
            }
            self.cpu.tod_line = self.tms.line;
        }
    }

    /// Run microinstructions until `ns` of emulated time have passed.
    pub fn run_ns(&mut self, ns: u64) {
        let target = self.now_ns + ns;
        while self.now_ns < target {
            self.step();
        }
    }
}

impl Machine for Dolphin {
    fn name(&self) -> &'static str {
        "Xerox 1100 (Dolphin)"
    }
    fn run_for(&mut self, ns: u64) {
        self.run_ns(ns);
    }
    fn now_ns(&self) -> u64 {
        self.now_ns
    }
    fn framebuffer(&self) -> &Framebuffer {
        self.bus.boards.iter().find_map(|b| b.framebuffer()).unwrap_or(&self.fb)
    }
    fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        self.bus.boards.iter().find_map(|b| b.colour_framebuffer())
    }
    fn key(&mut self, key: Key, down: bool) {
        self.host_input(HostInput::Key(key, down));
    }
    fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.host_input(HostInput::MouseMove(dx, dy));
    }
    fn mouse_button(&mut self, button: MouseButton, down: bool) {
        self.host_input(HostInput::Button(button, down));
    }
    fn mp_code(&self) -> Option<u16> {
        if self.cpu.powered {
            Some(self.cpu.mp_display())
        } else {
            None
        }
    }
    fn insert_floppy(&mut self, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn reconnect(&mut self, old: &Config, new: &Config) -> Result<(), String> {
        let mut failures = crate::machine::Failures::default();
        crate::machine::replug(&mut failures, "Serial", &old.rs232, &new.rs232, self.cpu.rs232.link_mut());
        self.cpu.rs232.set_baud(new.line_baud);
        if old.network_differs(new) {
            for e in self.bus.boards.iter_mut().filter_map(|b| b.as_ether3()) {
                e.set_node(Box::new(crate::machine::alto::ether::SilentWire));
                e.set_node(ether3::node_from(new, BOOT_DIR));
            }
        }
        failures.finish()
    }
    fn consoles(&self) -> Vec<(&'static str, std::sync::Arc<crate::host::serial::ConsolePipe>)> {
        self.cpu.rs232.link().console().map(|p| ("RS-232 line", p)).into_iter().collect()
    }
    fn save(&mut self) -> Result<(), String> {
        let mut unsaved = crate::machine::Failures::default();
        for b in self.bus.boards.iter_mut() {
            unsaved.check("disk", b.flush());
        }
        unsaved.finish()
    }
    fn status(&self) -> String {
        format!("MP {:04}", self.cpu.mp_display())
    }
    fn reset(&mut self) {
        self.cpu.boot(BootReason::Panel, &mut self.bus);
        self.select_boot();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine() -> Dolphin {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100");
        Dolphin::with_parts(load_boot_rom(&dir).unwrap(), &[96, 96, 96, 96], Vec::new())
    }

    #[test]
    fn boot_prom_self_test_passes() {
        let mut d = machine();
        let mut seen = vec![];
        for _ in 0..2_000_000 {
            d.step();
            if seen.last() != Some(&d.cpu.mpanel) {
                seen.push(d.cpu.mpanel);
            }
        }
        eprintln!("MP sequence: {seen:?} {}", d.cpu.state_line());
        assert!(seen.contains(&2), "CPU self test did not finish: {seen:?}");
    }
}

#[cfg(test)]
mod trace_tests {
    #[test]
    #[ignore]
    fn trace_boot() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100");
        let mut d = super::Dolphin::with_parts(super::load_boot_rom(&dir).unwrap(), &[96, 96, 96, 96], Vec::new());
        d.cpu.trace = true;
        let n: usize = std::env::var("D0STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
        for _ in 0..n {
            d.step();
        }
    }

    /// Queue key transitions typing text from emulated time t ('|' is
    /// Return, '^X' Ctrl-X, '←' the Alto ← key); returns the time after.
    fn queue_text(typing: &mut std::collections::VecDeque<(u64, crate::input::Key, bool)>, mut t: u64, text: &str) -> u64 {
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            // '^X' types Ctrl-X.
            if c == '^' {
                let k = chars.next().and_then(crate::input::Key::from_char).map(|(k, _)| k).unwrap();
                typing.push_back((t, crate::input::Key::LCtrl, true));
                typing.push_back((t + 40_000_000, k, true));
                typing.push_back((t + 80_000_000, k, false));
                typing.push_back((t + 120_000_000, crate::input::Key::LCtrl, false));
                t += 160_000_000;
                continue;
            }
            let Some((k, shift)) = (match c {
                '|' => Some((crate::input::Key::Return, false)),
                _ => crate::input::Key::from_char(c),
            }) else {
                eprintln!("cannot type {c:?}");
                continue;
            };
            // Shift leads and trails the key by 40 ms, so the keyboard
            // scan (Lisp's runs every few ms) sees it alone.
            if shift {
                typing.push_back((t, crate::input::Key::LShift, true));
            }
            typing.push_back((t + 40_000_000, k, true));
            typing.push_back((t + 80_000_000, k, false));
            if shift {
                typing.push_back((t + 120_000_000, crate::input::Key::LShift, false));
            }
            t += 160_000_000;
        }
        t
    }

    #[test]
    #[ignore]
    fn mp_history() {
        // D0ROMDIR=<dir>: ROMs and boot-server files from there instead.
        let dir = std::env::var_os("D0ROMDIR").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100"));
        // D0BOOTFILE=<.eb>: mount an SA4000 with that file as its boot chain.
        let disk = std::env::var("D0BOOTFILE").ok().map(|f| {
            let mut d = super::rdc::Sa4000::formatted();
            let bytes = std::fs::read(dir.join("boot").join(f)).unwrap();
            let words: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            d.install_boot_file(&words);
            // D0ALTODISK=<Alto .dsk>: install it as Alto partition 1.
            if let Ok(a) = std::env::var("D0ALTODISK") {
                let mut pack = super::altopack::AltoPack::parse(&std::fs::read(a).unwrap()).unwrap();
                // D0ALTOKEEP=<name>,<name>...: delete every other file
                // (SysDir and DiskDescriptor are always kept).
                if let Ok(keep) = std::env::var("D0ALTOKEEP") {
                    let keep: Vec<String> = keep.split(',').map(|k| k.trim_end_matches('.').to_ascii_lowercase()).collect();
                    for e in pack.directory().unwrap() {
                        let n = e.name.trim_end_matches('.').to_ascii_lowercase();
                        if n == "sysdir" || n == "diskdescriptor" || keep.contains(&n) {
                            continue;
                        }
                        pack.delete_file(&e.name).unwrap();
                    }
                    eprintln!("kept {:?}; free pages: {}", keep, pack.free_pages().unwrap());
                }
                // D0ALTODEL=<name>,<name>...: delete these files.
                if let Ok(del) = std::env::var("D0ALTODEL") {
                    for n in del.split(',') {
                        pack.delete_file(n).unwrap();
                    }
                    eprintln!("deleted {del}; free pages: {}", pack.free_pages().unwrap());
                }
                // D0ALTOLS: list the files and their sizes in pages.
                if std::env::var_os("D0ALTOLS").is_some() {
                    for e in pack.directory().unwrap() {
                        eprintln!("{:6} {}", pack.chain(&e.fp).unwrap().len(), e.name);
                    }
                }
                // D0ALTOADD=<file>,<file>...: add files (an archive's ".1"
                // version suffix dropped) to the Alto partition.
                if let Ok(list) = std::env::var("D0ALTOADD") {
                    for f in list.split(',') {
                        let base = std::path::Path::new(f).file_name().unwrap().to_string_lossy().to_string();
                        let name = base.strip_suffix(".1").unwrap_or(&base);
                        pack.add_file(name, &std::fs::read(f).unwrap()).unwrap();
                        let ch = pack.chain(&pack.lookup(name).unwrap().unwrap().fp).unwrap();
                        eprintln!("added {name} ({} extents, pages {}..={})", pack.extents(name).unwrap(), ch[0], ch[ch.len() - 1]);
                    }
                    eprintln!("free pages: {}", pack.free_pages().unwrap());
                }
                // D0ALTOVMEM=<pages>|max: a Lisp.VirtualMem of that many
                // pages (as "CreateFile Lisp.VirtualMem <pages>" makes);
                // "max" takes the two longest free runs (the DiskDescriptor
                // sits mid-pack), less the leader and the empty last page,
                // leaving at least 200 pages free.
                if let Ok(v) = std::env::var("D0ALTOVMEM") {
                    let n = if v == "max" {
                        (pack.largest_free_runs(2).unwrap().saturating_sub(2)).min(pack.free_pages().unwrap().saturating_sub(200))
                    } else {
                        v.parse().unwrap()
                    };
                    pack.add_file("Lisp.VirtualMem", &vec![0u8; n * 512]).unwrap();
                    eprintln!("Lisp.VirtualMem: {n} pages; free pages: {}", pack.free_pages().unwrap());
                }
                let n = d.install_alto_partition(1, &pack).unwrap();
                eprintln!("Alto partition 1: {n} pages");
            }
            d
        });
        // D0BLANKDISK: mount a freshly formatted SA4000 with nothing on it.
        let disk = disk.or_else(|| std::env::var_os("D0BLANKDISK").map(|_| super::rdc::Sa4000::formatted()));
        // D0LOADDISK=<path>: mount an SA4000 a previous run saved.
        let disk = disk.or_else(|| std::env::var_os("D0LOADDISK").map(|p| super::rdc::Sa4000::load(std::path::Path::new(&p)).unwrap()));
        // D0CARDS=<K>,<K>...: storage cards (default four 96K cards).
        let cards: Vec<u32> = std::env::var("D0CARDS").map(|v| v.split(',').map(|k| k.parse().unwrap()).collect()).unwrap_or(vec![96, 96, 96, 96]);
        // D0SAVEDISK=<path>: write the SA4000 there at the end of the run.
        let disk = disk.map(|mut dk| {
            if let Some(p) = std::env::var_os("D0SAVEDISK") {
                dk.set_path(std::path::Path::new(&p));
            }
            dk
        });
        let mut d = super::Dolphin::with_parts(super::load_boot_rom(&dir).unwrap(), &cards, super::boards_with_disk(&dir, disk, super::ether3::env_shares().unwrap_or_default()));
        // D0TERM=lf: the large-format monitor instead of the CSL one.
        if std::env::var("D0TERM").as_deref() == Ok("lf") {
            for b in d.bus.boards.iter_mut() {
                if b.framebuffer().is_some() {
                    *b = Box::new(super::utvfc::Utvfc::new(super::utvfc::Terminal::LfCsl));
                }
            }
        }
        // D0BOOT=<selection>: keyboard boot selection (see BOOT_SELECTIONS).
        if let Ok(b) = std::env::var("D0BOOT") {
            d.boot_keys = super::BOOT_SELECTIONS.iter().find(|s| s.0 == b).map(|s| s.2);
            d.select_boot();
        }
        // D0CTL=<dir>: a persistent session.  Runs until told to quit,
        // taking commands from <dir>/cmd (one per line; the file is removed
        // once read): "type <text>", "key <name> down|up", "shot <png>",
        // "mouse <dx> <dy>", "click|press|release l|m|r" (a click holds the
        // button 150 ms), "dump <file>" (real memory, then the map),
        // "save" (write the disk), "state" (the disk's position), "mesa on|off" (trace Mesa
        // opcodes to stderr), "mesa mp <n>" (trace from when the MP shows n), "quit".  Each command done is appended
        // to <dir>/log; <dir>/status holds the emulated time and MP.
        let ctl: Option<std::path::PathBuf> = std::env::var_os("D0CTL").map(Into::into);
        // "mesa mp <n>": start the Mesa trace when the MP shows n.
        let mut mesa_at_mp: Option<u16> = None;
        let n: usize = std::env::var("D0STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(if ctl.is_some() { usize::MAX } else { 5_000_000 });
        let mut last = u16::MAX;
        // Runs of IncMPanel count-ups: (step, final value, task, pc).
        let mut runs: Vec<(usize, u16, u8, u16)> = Vec::new();
        let from: usize = std::env::var("D0TRACEFROM").ok().and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
        let mut trace_left = 0usize;
        // D0TRACENS=<from>,<count>: trace count instructions from emulated time.
        let trace_ns: Option<(u64, usize)> = std::env::var("D0TRACENS").ok().map(|s| {
            let (a, b) = s.split_once(',').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        });
        // D0TYPE=<ms>:<text>: type text (| for Return, ^X for Ctrl-X) from that emulated time.
        let mut typing: std::collections::VecDeque<(u64, crate::input::Key, bool)> = Default::default();
        let mut clicks: std::collections::VecDeque<(u64, crate::input::MouseButton)> = Default::default();
        // Several "<ms>:<text>" may be given, separated by ";".
        for spec in std::env::var("D0TYPE").unwrap_or_default().split(';').filter(|s| !s.is_empty()) {
            let (ms, text) = spec.split_once(':').unwrap();
            queue_text(&mut typing, ms.parse::<u64>().unwrap() * 1_000_000, text);
        }
        // D0SHOTS=<ms>,<ms>,...: screenshots to D0PNG with the time appended.
        let mut shots: std::collections::VecDeque<u64> =
            std::env::var("D0SHOTS").map(|s| s.split(',').map(|v| v.parse::<u64>().unwrap() * 1_000_000).collect()).unwrap_or_default();
        // D0HOLD=<key>+<key>...:<ms>: hold keys from power-on until then.
        if let Ok(spec) = std::env::var("D0HOLD") {
            use crate::machine::Machine;
            let (keys, ms) = spec.split_once(':').unwrap();
            let until: u64 = ms.parse::<u64>().unwrap() * 1_000_000;
            for k in keys.split('+') {
                let key = crate::input::Key::from_name(k).unwrap();
                d.key(key, true);
                typing.push_back((until, key, false));
            }
            typing.make_contiguous().sort_by_key(|e| e.0);
        }
        // D0KEYS="<ms> <key> down|up;...": scripted key transitions.
        if let Ok(spec) = std::env::var("D0KEYS") {
            for ev in spec.split(';').filter(|e| !e.trim().is_empty()) {
                let f: Vec<&str> = ev.split_whitespace().collect();
                let t = f[0].parse::<u64>().unwrap() * 1_000_000;
                typing.push_back((t, crate::input::Key::from_name(f[1]).unwrap(), f[2] == "down"));
            }
            typing.make_contiguous().sort_by_key(|e| e.0);
        }
        // D0MESATRACE=<mp>: log Mesa opcodes once the MP shows that code.
        let mesa_from: Option<u16> = std::env::var("D0MESATRACE").ok().and_then(|v| v.parse().ok());
        // D0MESANS=<ns>: log Mesa opcodes from that emulated time.
        let mesa_ns: Option<u64> = std::env::var("D0MESANS").ok().and_then(|v| v.parse().ok());
        let dcblog = std::env::var("D0DCBLOG").is_ok();
        // D0WATCH=<va>[-<va>] (octal): report every change of those words.
        let watch: Option<(u32, u32)> = std::env::var("D0WATCH").ok().map(|v| {
            let (a, b) = v.split_once('-').unwrap_or((&v, &v));
            (u32::from_str_radix(a, 8).unwrap(), u32::from_str_radix(b, 8).unwrap())
        });
        let mut watch_last: Vec<Option<u16>> = vec![None; watch.map_or(0, |w| (w.1 - w.0 + 1) as usize)];
        let trace_op: Option<(u8, u16)> = std::env::var("D0TRACEOP").ok().map(|v| {
            let (a, b) = v.split_once(',').unwrap();
            (u8::from_str_radix(a, 8).unwrap(), u16::from_str_radix(b, 8).unwrap())
        });
        let mut last_dcb = 0u16;
        // D0OPRING=<ms>,<va>: from then on, keep the last 40000 task-0
        // NextInst dispatches, frozen at the first fault on va (octal);
        // with va "-", only dispatches outside the Alto MDS (PCBhi # 0).
        let op_ring: Option<(u64, Option<u32>)> = std::env::var("D0OPRING").ok().map(|v| {
            let (a, b) = v.split_once(',').unwrap();
            (a.parse::<u64>().unwrap() * 1_000_000, u32::from_str_radix(b, 8).ok())
        });
        let pc_sample_ns: Option<u64> = std::env::var("D0PCSAMPLE").ok().and_then(|v| v.parse::<u64>().ok()).map(|ms| ms * 1_000_000);
        let mut pc_hist: std::collections::HashMap<u16, u32> = std::collections::HashMap::new();
        let mut upc_hist: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        let rm_watch: Option<usize> = std::env::var("D0RMWATCH").ok().map(|v| usize::from_str_radix(&v, 8).unwrap());
        let mut rm_last = 0u16;
        // D0PCHIT=<task>,<addr> (octal): when that task first reaches that
        // microaddress, print the last 2000 microinstructions executed.
        // D0PCHIT=mp,<n> (decimal) instead stops when the MP shows n.
        let pc_hit: Option<(u8, u16)> = std::env::var("D0PCHIT").ok().map(|v| {
            let (a, b) = v.split_once(',').unwrap();
            if a == "mp" {
                return (0xff, b.parse().unwrap());
            }
            (u8::from_str_radix(a, 8).unwrap(), u16::from_str_radix(b, 8).unwrap())
        });
        let mut ring: std::collections::VecDeque<(u64, u8, u16, u16, u16)> = Default::default();
        for k in 0..n {
            if let Some((t, a)) = pc_hit {
                if ring.len() == 2000 {
                    ring.pop_front();
                }
                ring.push_back((d.now_ns, d.cpu.ctask, d.cpu.cia, d.cpu.t[d.cpu.ctask as usize], d.cpu.mpanel));
                // (An MP value counted up to by IncMPanel does not count.)
                let mp_hit = t == 0xff && d.cpu.mpanel == a && ring.iter().rev().nth(1).is_some_and(|r| r.4 != a && r.4 != a.wrapping_sub(1));
                // D0PCHITAFTER=<step>: ignore hits before that step.
                let after = std::env::var("D0PCHITAFTER").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                if k >= after && (mp_hit || (d.cpu.ctask == t && d.cpu.cia == a)) {
                    for (ns, task, cia, tv, mp) in ring.drain(..) {
                        let w = d.cpu.cs[cia as usize];
                        eprintln!("HIT {ns} t{task:o} {cia:04o} T={tv:o} mp {mp}: {w:012o} {}", super::disasm::disasm(&super::cpu::Inst::decode(w)));
                    }
                    eprintln!("HIT reached at step {k}");
                    break;
                }
            }
            if k == from {
                d.cpu.trace = true;
            }
            if let Some((t, c)) = trace_ns {
                if d.now_ns >= t && trace_left == 0 && !d.cpu.trace {
                    d.cpu.trace = true;
                    trace_left = c;
                }
            }
            // D0RMWATCH=<reg> (octal): report changes of that RM register.
            if let Some(r) = rm_watch {
                let v = d.cpu.rm[r];
                if v != rm_last {
                    eprintln!("RMWATCH step {k} t={} rm[{r:o}] {rm_last:o} -> {v:o} task {} cia {:o}", d.now_ns, d.cpu.ctask, d.cpu.cia);
                    rm_last = v;
                }
            }
            if let Ok(spec) = std::env::var("D0TRACEREG") {
                // "reg=value" in octal: trace 300 instructions once it holds.
                let (r, v) = spec.split_once('=').unwrap();
                let (r, v) = (u8::from_str_radix(r, 8).unwrap(), u16::from_str_radix(v, 8).unwrap());
                if !d.cpu.trace && d.cpu.rm[r as usize] == v && trace_left == 0 {
                    d.cpu.trace = true;
                    trace_left = 300;
                }
            }
            if trace_left > 0 {
                trace_left -= 1;
                if trace_left == 0 {
                    d.cpu.trace = false;
                    trace_left = usize::MAX;
                }
            }
            if let Some(dir) = ctl.as_ref().filter(|_| k % 65_536 == 0) {
                use crate::machine::Machine;
                let cmdf = dir.join("cmd");
                if let Ok(text) = std::fs::read_to_string(&cmdf) {
                    let _ = std::fs::remove_file(&cmdf);
                    let mut quit = false;
                    for line in text.lines().filter(|l| !l.trim().is_empty()) {
                        let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
                        let result = match cmd {
                            "type" => {
                                let from = typing.back().map_or(d.now_ns, |e| e.0.max(d.now_ns) + 40_000_000);
                                queue_text(&mut typing, from, arg);
                                "queued".to_string()
                            }
                            "key" => match arg.split_once(' ').and_then(|(k, s)| crate::input::Key::from_name(k).map(|k| (k, s == "down"))) {
                                Some((key, down)) => {
                                    d.key(key, down);
                                    "ok".into()
                                }
                                None => "bad key".into(),
                            },
                            "mouse" => match arg.split_once(' ').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                                Some((dx, dy)) => {
                                    d.mouse_move(dx, dy);
                                    "ok".into()
                                }
                                None => "bad move".into(),
                            },
                            "click" | "press" | "release" => {
                                let b = match arg {
                                    "l" => Some(crate::input::MouseButton::Left),
                                    "m" => Some(crate::input::MouseButton::Middle),
                                    "r" => Some(crate::input::MouseButton::Right),
                                    _ => None,
                                };
                                match b {
                                    Some(b) => {
                                        if cmd != "release" {
                                            d.mouse_button(b, true);
                                        }
                                        if cmd == "click" {
                                            clicks.push_back((d.now_ns + 150_000_000, b));
                                        } else if cmd == "release" {
                                            d.mouse_button(b, false);
                                        }
                                        "ok".into()
                                    }
                                    None => "bad button".into(),
                                }
                            }
                            "shot" => std::fs::write(arg, d.framebuffer().to_png()).map_or_else(|e| e.to_string(), |_| "ok".into()),
                            "save" => {
                                let r: Vec<String> = d.bus.boards.iter_mut().filter_map(|b| b.flush().err().map(|e| e.to_string())).collect();
                                if r.is_empty() { "ok".into() } else { r.join("; ") }
                            }
                            "dump" => {
                                // Real memory, big-endian words, then the map (one word per page).
                                let mut b = Vec::with_capacity(2 << 20);
                                for a in 0..(1u32 << 20) {
                                    b.extend_from_slice(&d.cpu.mem.read(a).unwrap_or(0).to_be_bytes());
                                }
                                for m in &d.cpu.mem.map {
                                    b.extend_from_slice(&m.0.to_be_bytes());
                                }
                                std::fs::write(arg, b).map_or_else(|e| e.to_string(), |_| "ok".into())
                            }
                            "state" => d.bus.boards.iter().map(|b| b.debug_state()).filter(|s| s.starts_with("rdc")).collect::<Vec<_>>().join("; "),
                            "mesa" if arg.starts_with("mp ") => {
                                mesa_at_mp = arg[3..].trim().parse().ok();
                                format!("armed {mesa_at_mp:?}")
                            }
                            "mesa" => {
                                d.cpu.mesa_trace = arg == "on";
                                format!("task {} cia {:o}", d.cpu.ctask, d.cpu.cia)
                            }
                            "quit" => {
                                quit = true;
                                "ok".into()
                            }
                            _ => "unknown command".into(),
                        };
                        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("log")).unwrap();
                        use std::io::Write;
                        writeln!(log, "{} ms MP {}: {line} -> {result}", d.now_ns / 1_000_000, d.cpu.mpanel).unwrap();
                    }
                    if quit {
                        break;
                    }
                }
                if k % (65_536 * 16) == 0 {
                    let _ = std::fs::write(dir.join("status"), format!("{} ms MP {} typing {}\n", d.now_ns / 1_000_000, d.cpu.mpanel, typing.len()));
                }
            }
            while clicks.front().is_some_and(|e| e.0 <= d.now_ns) {
                use crate::machine::Machine;
                let (_, b) = clicks.pop_front().unwrap();
                d.mouse_button(b, false);
            }
            while typing.front().is_some_and(|e| e.0 <= d.now_ns) {
                use crate::machine::Machine;
                let (_, key, down) = typing.pop_front().unwrap();
                d.key(key, down);
            }
            if shots.front().is_some_and(|&t| t <= d.now_ns) {
                use crate::machine::Machine;
                let t = shots.pop_front().unwrap() / 1_000_000;
                let base = std::env::var("D0PNG").unwrap_or("/tmp/d0".into());
                std::fs::write(format!("{base}.{t}.png"), d.framebuffer().to_png()).unwrap();
            }
            if mesa_at_mp.is_some_and(|m| d.cpu.mpanel == m) {
                mesa_at_mp = None;
                d.cpu.mesa_trace = true;
            }
            if mesa_from.is_some_and(|m| d.cpu.mpanel == m) || mesa_ns.is_some_and(|t| d.now_ns >= t) {
                d.cpu.mesa_trace = true;
            }
            if let Some((t, va)) = op_ring {
                if d.cpu.op_ring.is_none() && d.now_ns >= t {
                    d.cpu.op_ring = Some(Default::default());
                    d.cpu.ring_freeze_va = va;
                }
            }
            d.step();
            // D0PCSAMPLE=<ms>: from then on, histogram the emulator's word PC
            // (PCB + PCF.word) in task 0, printed at the end.
            if let Some(t) = pc_sample_ns {
                if k % 997 == 0 && d.now_ns >= t && d.cpu.ctask == 0 {
                    let pc = d.cpu.rm[0o30].wrapping_add((d.cpu.pcf as u16 & 7) >> 1);
                    *pc_hist.entry(pc).or_insert(0u32) += 1;
                }
                if k % 89 == 0 && d.now_ns >= t {
                    *upc_hist.entry(((d.cpu.ctask as u32) << 16) | d.cpu.cia as u32).or_insert(0u32) += 1;
                }
            }
            if let Some((wa, wb)) = watch.filter(|_| k % 8 == 0) {
              for va in wa..=wb {
                let v = d.cpu.mem.translate(va).and_then(|r| d.cpu.mem.read(r));
                let watch_last = &mut watch_last[(va - wa) as usize];
                if v != *watch_last {
                    let (pcb, code) = (d.cpu.rm[0o30] as i32, d.cpu.rm[0o42] as i32);
                    eprintln!(
                        "WATCH {} {va:o}: {:?} -> {:?}  op {:03o} code {:o} bpc {:o} L {:o} G {:o}",
                        d.now_ns, *watch_last, v, d.cpu.bytecode, code, (pcb - code) * 2 + (d.cpu.pcf & 7) as i32, d.cpu.rm[0o34], d.cpu.rm[0o56]
                    );
                    *watch_last = v;
                }
              }
            }
            // D0TRACEOP=<op>,<pcb> (octal): microtrace 250 steps of that bytecode.
            if let Some((op, pcb)) = trace_op {
                if d.cpu.mesa_trace && !d.cpu.trace && trace_left == 0 && d.cpu.bytecode == op && d.cpu.rm[0o30] == pcb {
                    d.cpu.trace = true;
                    trace_left = 250;
                }
            }
            if dcblog && k % 64 == 0 {
                // Alto disk command block chain at 521b.
                let rd = |d: &super::Dolphin, va: u32| d.cpu.mem.translate(va).and_then(|ra| d.cpu.mem.read(ra)).unwrap_or(0);
                let p = rd(&d, 0o521);
                if p != last_dcb {
                    if p != 0 {
                        let w: Vec<String> = (0..10).map(|i| format!("{:o}", rd(&d, p as u32 + i))).collect();
                        eprintln!("+{k} t={}us DCB {p:o}: {}", d.now_ns / 1000, w.join(" "));
                    } else {
                        eprintln!("+{k} DCB idle, status {:o}", rd(&d, 0o522));
                    }
                    last_dcb = p;
                }
            }
            let mp = d.cpu.mpanel;
            if mp != last {
                match runs.last_mut() {
                    Some(r) if mp == r.1.wrapping_add(1) => *r = (k, mp, d.cpu.ctask, d.cpu.next),
                    _ => runs.push((k, mp, d.cpu.ctask, d.cpu.next)),
                }
                last = mp;
            }
        }
        for r in runs.iter().filter(|r| r.1 != 0) {
            eprintln!("step {:>10} MP {:>4} task {} pc {:04o}", r.0, r.1, r.2, r.3);
        }
        eprintln!("end: task {} pc {:04o}", d.cpu.ctask, d.cpu.next);
        if let Some(ring) = d.cpu.op_ring.as_ref() {
            let path = std::env::var("D0OPRINGOUT").unwrap_or("/tmp/d0opring.txt".into());
            let mut out = format!("frozen {}\n", d.cpu.ring_frozen);
            for e in ring {
                let w: Vec<String> = e.iter().map(|x| format!("{x:o}")).collect();
                out.push_str(&w.join(" "));
                out.push('\n');
            }
            // Function headers and their FRAMENAME pnames (PNPspace 20b).
            let rd = |va: u32| d.cpu.mem.translate(va).and_then(|r| d.cpu.mem.read(r));
            let mut fns: Vec<(u16, u16)> = ring.iter().map(|e| (e[5] & 0xff, e[4])).collect();
            fns.sort();
            fns.dedup();
            for (hi, lo) in fns {
                let base = ((hi as u32) << 16) | lo as u32;
                let hdr: Vec<String> = (0..8).map(|i| rd(base + i).map_or("---".into(), |w| format!("{w:o}"))).collect();
                let name = (|| {
                    let atom = rd(base + 5)? as u32;
                    let ph = rd((0o20 << 16) + 2 * atom)? as u32;
                    let pl = rd((0o20 << 16) + 2 * atom + 1)? as u32;
                    let pa = ((ph & 0xff) << 16) | pl;
                    let byte = |i: u32| rd(pa + i / 2).map(|w| if i.is_multiple_of(2) { (w >> 8) as u8 } else { w as u8 });
                    let n = byte(0)?;
                    Some((1..=n as u32).filter_map(byte).map(|b| b as char).collect::<String>())
                })();
                out.push_str(&format!("fn {hi:o}/{lo:06o} hdr {} name {:?}\n", hdr.join(" "), name));
            }
            std::fs::write(path, out).unwrap();
        }
        let lf = d.cpu.last_fault;
        eprintln!("last fault: va {:o} (page {:o}) task {} type {}", lf.0, lf.0 >> 8, lf.1, lf.2);
        if !pc_hist.is_empty() {
            let mut h: Vec<(u16, u32)> = pc_hist.into_iter().collect();
            h.sort_by_key(|e| std::cmp::Reverse(e.1));
            let top: Vec<String> = h.iter().take(40).map(|(pc, n)| format!("{pc:o}:{n}")).collect();
            eprintln!("PC samples: {}", top.join(" "));
            let mut h: Vec<(u32, u32)> = upc_hist.into_iter().collect();
            h.sort_by_key(|e| std::cmp::Reverse(e.1));
            let top: Vec<String> = h.iter().take(40).map(|(a, n)| format!("t{}:{:o}:{n}", a >> 16, a & 0xffff)).collect();
            eprintln!("microcode samples: {}", top.join(" "));
        }
        for b in d.bus.boards.iter() {
            eprintln!("{}", b.debug_state());
        }
        if std::env::var_os("D0SAVEDISK").is_some() {
            for b in d.bus.boards.iter_mut() {
                b.flush().unwrap();
            }
        }
        let rm: Vec<String> = d.cpu.rm[..64].iter().map(|v| format!("{v:o}")).collect();
        eprintln!("RM0-77: {}", rm.join(" "));
        if std::env::var_os("D0RMALL").is_some() {
            for b in (64..256).step_by(64) {
                let rm: Vec<String> = d.cpu.rm[b..b + 64].iter().map(|v| format!("{v:o}")).collect();
                eprintln!("RM{:o}-{:o}: {}", b, b + 63, rm.join(" "));
            }
        }
        let mut pages: Vec<u16> = d.cpu.mem.map.iter().filter(|e| !e.vacant()).map(|e| e.page()).collect();
        pages.sort();
        let mut ranges = Vec::new();
        for p in pages {
            match ranges.last_mut() {
                Some((_, b)) if *b + 1 == p => *b = p,
                _ => ranges.push((p, p)),
            }
        }
        let r: Vec<String> = ranges.iter().map(|(a, b)| format!("{a:o}-{b:o}")).collect();
        eprintln!("mapped real pages: {}", r.join(" "));
        // D0MAPENT=<vpage> (octal): show that map entry.
        if let Some(vp) = std::env::var("D0MAPENT").ok().and_then(|v| usize::from_str_radix(&v, 8).ok()) {
            let e = d.cpu.mem.map[vp];
            eprintln!("map[{vp:o}] = {:o} page {:o} vacant {}", e.0, e.page(), e.vacant());
        }
        // D0DUMP=<va>,<count> (octal): dump virtual memory.
        // Several ranges may be given, separated by ';'.
        for spec in std::env::var("D0DUMP").unwrap_or_default().split(';').filter(|s| !s.is_empty()) {
            let (a, c) = spec.split_once(',').unwrap();
            let (a, c) = (u32::from_str_radix(a, 8).unwrap(), u32::from_str_radix(c, 8).unwrap());
            for row in (a..a + c).step_by(8) {
                let ws: Vec<String> = (row..row + 8)
                    .map(|va| d.cpu.mem.translate(va).map(|ra| format!("{:6o}", d.cpu.mem.read(ra).unwrap_or(0))).unwrap_or("   ---".into()))
                    .collect();
                eprintln!("{row:7o}: {}", ws.join(" "));
            }
        }
        // D0FIND=<w>,<w>,... (octal): print each virtual address in the
        // first 64K where that word sequence starts, and the 16 words there.
        if let Ok(spec) = std::env::var("D0FIND") {
            let pat: Vec<u16> = spec.split(',').map(|w| u16::from_str_radix(w, 8).unwrap()).collect();
            let rd = |va: u32| d.cpu.mem.translate(va).and_then(|ra| d.cpu.mem.read(ra));
            // D0FINDALL: search all 4M words of virtual memory, not the first 64K.
            let top = if std::env::var_os("D0FINDALL").is_some() { 0x40_0000u32 } else { 0x10000 };
            for va in 0..top {
                if pat.iter().enumerate().all(|(i, &w)| rd(va + i as u32) == Some(w)) {
                    let ws: Vec<String> = (va..va + 16).map(|a| format!("{:o}", rd(a).unwrap_or(0))).collect();
                    eprintln!("found {va:o}: {}", ws.join(" "));
                }
            }
        }
        if let Ok(out) = std::env::var("D0PNG") {
            use crate::machine::Machine;
            std::fs::write(out, d.framebuffer().to_png()).unwrap();
        }
    }

    /// List the Alto partition 1 files of a saved SA4000 (D0DISK, as
    /// written by D0SAVEDISK); copy those named in D0ALTOFILES
    /// (comma-separated) into the directory D0ALTOOUT.
    #[test]
    #[ignore]
    fn alto_extract() {
        let disk = super::rdc::Sa4000::load(std::path::Path::new(&std::env::var("D0DISK").unwrap())).unwrap();
        let pack = disk.alto_partition(1);
        let want: Vec<String> = std::env::var("D0ALTOFILES").unwrap_or_default().split(',').map(|s| s.to_ascii_lowercase()).collect();
        let out = std::env::var("D0ALTOOUT").unwrap_or("/tmp".into());
        for e in pack.directory().unwrap() {
            let bytes = pack.read_file(&e.fp).unwrap_or_default();
            eprintln!("{:40} {:8}", e.name, bytes.len());
            if want.contains(&e.name.trim_end_matches('.').to_ascii_lowercase()) {
                std::fs::write(std::path::Path::new(&out).join(e.name.trim_end_matches('.')), &bytes).unwrap();
            }
        }
    }

    /// Boot AltoD0 to its Ethernet-boot wait, then hand the display a DCB
    /// and a test bitmap and write the picture to D0PNG (default
    /// /tmp/d0display.png).
    #[test]
    #[ignore]
    fn display_dcb() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100");
        let mut d = super::Dolphin::with_parts(super::load_boot_rom(&dir).unwrap(), &[96, 96, 96, 96], super::default_boards(&dir));
        let mut k = 0;
        // MP 114 must hold for a while: Initial's count-ups pass through it.
        let mut stable = 0;
        while stable < 200_000 && k < 40_000_000 {
            d.step();
            k += 1;
            stable = if d.cpu.mpanel == 114 { stable + 1 } else { 0 };
        }
        assert_eq!(d.cpu.mpanel, 114, "AltoD0 did not reach EtherBoot");
        let nopoke = std::env::var("D0NOPOKE").is_ok();
        let poke = |d: &mut super::Dolphin, va: u32, v: u16| {
            if nopoke {
                return;
            }
            let ra = d.cpu.mem.translate(va).expect("unmapped");
            d.cpu.mem.write(ra, v);
        };
        let (dcb, bm) = (0o1000u32, 0o2000u32);
        poke(&mut d, dcb, 0);
        poke(&mut d, dcb + 1, 38);
        poke(&mut d, dcb + 2, bm as u16);
        poke(&mut d, dcb + 3, 404);
        for y in 0..808u32 {
            for x in 0..38u32 {
                let w = if x < 19 { if y % 100 == 0 { 0xffff } else { 0 } } else if (y / 16 + x) % 2 == 0 { 0xffff } else { 0 };
                poke(&mut d, bm + y * 38 + x, w);
            }
        }
        for i in 0..16 {
            poke(&mut d, 0o431 + i, 0xffff >> i);
        }
        poke(&mut d, 0o426, 100);
        poke(&mut d, 0o427, 100);
        if std::env::var("D0NOPOKE").is_err() { poke(&mut d, 0o420, dcb as u16); }
        let mut last = d.cpu.mpanel;
        for k in 0..2_000_000 {
            d.step();
            if d.cpu.mpanel != last {
                if d.cpu.mpanel != last + 1 {
                    eprintln!("+{k} MP {last} -> {} task {} pc {:04o}", d.cpu.mpanel, d.cpu.ctask, d.cpu.next);
                }
                last = d.cpu.mpanel;
            }
        }
        use crate::machine::Machine;
        let fb = d.framebuffer();
        eprintln!("frames {} mp {}", fb.frames, d.cpu.mpanel);
        for b in d.bus.boards.iter() {
            eprintln!("{}", b.debug_state());
        }
        let out = std::env::var("D0PNG").unwrap_or("/tmp/d0display.png".into());
        std::fs::write(out, fb.to_png()).unwrap();
    }

    /// Run a Xerox microdiagnostic (.MB) the way its Midas command file
    /// does: Boot, load, start at GO in task 0, and stop at the first
    /// instruction marked as a breakpoint (PASSED-xxx-TEST on success).
    /// D0DIAG=<path to .MB>, D0STEPS=<instruction limit>.
    #[test]
    #[ignore]
    fn microdiag() {
        let path: String = std::env::var("D0DIAG").expect("D0DIAG=<file.MB>").split([';', '?', '@']).next().unwrap().to_string();
        let mb = crate::machine::dolphin::microcode::parse_mb(&std::fs::read(&path).unwrap()).unwrap();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100");
        let mut d = super::Dolphin::with_parts(super::load_boot_rom(&dir).unwrap(), &[96, 96, 96, 96], super::default_boards(&dir));
        d.cpu.boot(super::cpu::BootReason::Tester, &mut d.bus);
        d.cpu.trace = std::env::var_os("D0KTRACE").is_some();
        // Midas loads kernel.mb (from the diagnostic's directory) and starts
        // it at 7000; its initialization clears RM and the timers, starts
        // the refresh timer task (16) and leaves task 17 waiting for a
        // Midas command at NextCom (7404).
        let kpath = std::path::Path::new(&path).with_file_name("kernel.MB");
        let load_kernel = |d: &mut super::Dolphin| {
            if std::env::var_os("D0NOKERNEL").is_some() || !kpath.exists() {
                return;
            }
            let k = crate::machine::dolphin::microcode::parse_mb(&std::fs::read(&kpath).unwrap()).unwrap();
            for &(a, w) in &k.im {
                d.cpu.write_cs(a as usize, w);
            }
            for &(a, v) in &k.rm {
                d.cpu.rm[a as usize & 0xff] = v;
            }
            // Midas is attached and idle: no mouse-halt request on Printer.
            d.cpu.printer_in = 0;
            d.cpu.next = 0o7000;
            d.cpu.page = (0o7000 >> 8) as u8;
            let mut n = 0;
            while !(d.cpu.ctask == 15 && d.cpu.next & 0xfff == 0o7460) {
                d.step();
                n += 1;
                assert!(n < 1_000_000, "kernel did not reach Send: {}", d.cpu.state_line());
            }
            eprintln!("kernel up after {n} instructions");
            // The Go overlay hands the processor to task 0 at the start address.
            d.cpu.tpc[15] = 0o7404;
            d.cpu.ctask = 0;
        };
        load_kernel(&mut d);
        // D0DIAGWAIT=LABEL=seconds,...: an operator waits that long at the
        // breakpoint (EDTMP's Wait1min); the TMS1000 keeps counting.
        let waits: Vec<(String, u64)> = std::env::var("D0DIAGWAIT")
            .unwrap_or_default()
            .split(',')
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_ascii_uppercase(), v.parse().unwrap())))
            .collect();
        // D0DIAGRESTART=LABEL: when the program turns the D0 off, wait for
        // the TMS1000 alarm to turn it on, then Boot, load the program again
        // and start it there (EDTMP2.midas starts EDTMP at D0POWERON).
        let restart = std::env::var("D0DIAGRESTART").ok();
        // D0DIAG is a ';'-separated chain, each "file.MB[?SYM=val,...][@STOPLABEL]",
        // run in order as a Midas command file would (e.g. EDMEMEX sizes
        // memory for EDMEMABORT).  Each runs from GO to a breakpoint.
        let dir0 = std::path::Path::new(&path).parent().unwrap().to_path_buf();
        let limit: u64 = std::env::var("D0STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(200_000_000);
        let entries: Vec<String> = std::env::var("D0DIAG").unwrap().split(';').map(String::from).collect();
        for (k, entry) in entries.iter().enumerate() {
            let (entry, stop) = match entry.split_once('@') {
                Some((e, s)) => (e.to_string(), Some(s.to_string())),
                None => (entry.clone(), None),
            };
            let (file, sets) = match entry.split_once('?') {
                Some((f, s)) => (f.to_string(), s.to_string()),
                None => (entry, String::new()),
            };
            let fp = if std::path::Path::new(&file).is_absolute() { std::path::PathBuf::from(&file) } else { dir0.join(&file) };
            let mb = if k == 0 { mb.clone() } else { crate::machine::dolphin::microcode::parse_mb(&std::fs::read(&fp).unwrap()).unwrap() };
            for &(a, w) in &mb.im {
                d.cpu.write_cs(a as usize, w);
            }
            for &(a, v) in &mb.rm {
                d.cpu.rm[a as usize & 0xff] = v;
            }
            for kv in sets.split(',').filter(|x| !x.is_empty()) {
                let (name, v) = kv.split_once('=').unwrap();
                let v = u16::from_str_radix(v, 8).unwrap();
                // "VMnnn=val": the Midas command file's "Addr VM nnn; Val v"
                // memory preload (octal virtual address, through the map).
                if let Some(va) = name.strip_prefix("VM").or_else(|| name.strip_prefix("vm")).and_then(|a| u32::from_str_radix(a, 8).ok()) {
                    let e = d.cpu.mem.map[(va >> 8) as usize];
                    d.cpu.mem.write(((e.page() as u32) << 8) | (va & 0xff), v);
                    continue;
                }
                let sym = mb.symbols.iter().find(|s| s.0.eq_ignore_ascii_case(name) && s.1 == 2).unwrap_or_else(|| panic!("no RM symbol {name}"));
                d.cpu.rm[sym.2 as usize & 0xff] = v;
            }
            let im_sym = |name: &str| mb.symbols.iter().find(|s| s.0.eq_ignore_ascii_case(name) && s.1 == 1).map(|s| mb.im_addr[s.2 as usize]);
            let name_of = |a: u16| mb.symbols.iter().filter(|s| s.1 == 1 && mb.im_addr.get(s.2 as usize) == Some(&a)).map(|s| s.0.clone()).collect::<Vec<_>>().join("/");
            let start = im_sym("GO").or_else(|| im_sym("START")).expect("no GO/START");
            d.cpu.ctask = 0;
            d.cpu.next = start;
            d.cpu.tpc[0] = start;
            d.cpu.page = (start >> 8) as u8;
            d.cpu.trace = std::env::var_os("D0TRACE").is_some();
            let mut bps: std::collections::HashSet<u16> = mb.breakpoints.iter().copied().collect();
            // "Break LABEL" in the command file: stop there, and continue
            // through the program's own breakpoints on the way.
            let stop_addr = stop.as_ref().map(|st| im_sym(st).unwrap_or_else(|| panic!("no label {st}")));
            if let Some(sa) = stop_addr {
                bps.insert(sa);
            }
            let mut skip_bp = None;
            let mut n = 0u64;
            let file_name = fp.file_name().unwrap().to_string_lossy().into_owned();
            loop {
                d.step();
                n += 1;
                if !d.cpu.powered {
                    if let Some(r) = &restart {
                        let t0 = d.now_ns;
                        while !d.cpu.powered {
                            d.wait_halted(1_000_000);
                            assert!(d.now_ns - t0 < 600_000_000_000, "the D0 stayed off");
                        }
                        eprintln!("{file_name}: powered off; the TMS1000 alarm turned it on after {} ms", (d.now_ns - t0) / 1_000_000);
                        load_kernel(&mut d);
                        for &(a, w) in &mb.im {
                            d.cpu.write_cs(a as usize, w);
                        }
                        for &(a, v) in &mb.rm {
                            d.cpu.rm[a as usize & 0xff] = v;
                        }
                        let ra = im_sym(r).unwrap_or_else(|| panic!("no label {r}"));
                        d.cpu.ctask = 0;
                        d.cpu.next = ra;
                        d.cpu.tpc[0] = ra;
                        d.cpu.page = (ra >> 8) as u8;
                        continue;
                    }
                }
                let a = d.cpu.next & 0xfff;
                // The Midas Go overlay's BPEntry (d0go.mc, 7505): a fault
                // with Parity # 0 goes to the user's fault handler at 120
                // when FFAULT < 0; anything else stops with Midas.
                if d.cpu.ctask == 15 && a == 0o7505 {
                    let (rxppb, ffault) = (d.cpu.rm[0o373], d.cpu.rm[0o366]);
                    if (rxppb >> 8) & 0xf != 0 && ffault & 0x8000 != 0 {
                        d.cpu.next = 0o120;
                        d.cpu.page = 0;
                        continue;
                    }
                    eprintln!(
                        "{file_name}: FAULT to Midas after {n}: CTask.NCIA {:o} APC {:o} PPB {:o} STK {:o} ALU {:o} FFAULT {:o}",
                        d.cpu.rm[0o374], d.cpu.rm[0o375], rxppb, d.cpu.rm[0o372], d.cpu.rm[0o376], ffault
                    );
                    return;
                }
                if bps.contains(&a) && skip_bp != Some(a) {
                    let nm = name_of(a);
                    if stop_addr.is_some() && stop_addr != Some(a) {
                        eprintln!("{file_name}: passing breakpoint {a:o} {nm} after {n}, MP {:04}", d.cpu.mp_display());
                        if let Some(&(_, secs)) = waits.iter().find(|(w, _)| nm.to_ascii_uppercase().split('/').any(|x| x == w)) {
                            eprintln!("{file_name}: operator waits {secs} s");
                            d.wait_halted(secs * 1_000_000_000);
                        }
                        skip_bp = Some(a);
                        continue;
                    }
                    eprintln!("{file_name}: BREAK at {a:o} {nm} after {n} instructions, task {} MP {} {}", d.cpu.ctask, d.cpu.mpanel, d.cpu.state_line());
                    let r: Vec<String> = (0..256).map(|i| format!("{:o}", d.cpu.rm[i])).collect();
                    eprintln!("RM: {}", r.join(" "));
                    eprintln!("T: {:?}", d.cpu.t.iter().map(|v| format!("{v:o}")).collect::<Vec<_>>());
                    break;
                }
                if skip_bp.is_some() && skip_bp != Some(a) {
                    skip_bp = None;
                }
                if n >= limit {
                    eprintln!("{file_name}: TIMEOUT after {n}: next {a:o} {} {}", name_of(a), d.cpu.state_line());
                    return;
                }
            }
        }
    }
}
