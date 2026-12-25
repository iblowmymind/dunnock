//! The Dorado as a whole machine: processor, memory, IFU and the standard
//! I/O complement (terminal/display, Trident disk, Ethernet), driven by a
//! front end through the `Machine` trait.
//!
//! Booting follows the real machine (BootstrapMain.mc, InitialMain.mc).
//! At power-on, on Reset and on a full boot the baseboard puts Bootstrap
//! (IM 7700-7777) and Initial (IM 6000-7677, with LoadRam on page 76)
//! into the control store and starts Initial.  The real baseboard jams
//! Bootstrap through Midas's path and streams Initial to it over CPReg;
//! here both come straight from the archive's MicroD files
//! (Bootstrap.mb, Initial.mb) and Initial is entered at
//! InitialDebug (InitialLoc+3), the entry for "Initial loaded by other
//! means", which skips only the CPReg checksum word.  Initial then chooses
//! the microcode itself: a software-boot parameter left in the stack, else
//! a boot key held down (M, S, L, C, T: boot files 110-114 from the
//! Ethernet), else the Initial region of the disk (cylinder 0, head 0,
//! sector 4), else Alto/Mesa (110) from the Ethernet.
//!
//! The baseboard also counts boot-button pushes (`baseboard`): one is the
//! running microcode's own software boot, two restart the microcode at
//! InitMap (1076), three reload Bootstrap and Initial, four shut the
//! machine down until the button is pushed again.
//! A software boot is the microcode writing manifold 2264: the baseboard
//! reloads Initial, which finds the boot parameter in the stack.

use std::io;

use super::baseboard::{self, BootButton};
use super::cpu::{Cpu, CYCLE_NS};
use super::{eb, mb};
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;

/// Keys Initial reads at boot (InitialMain.mc ReadBootKeys): the key, what
/// it boots, and the Ethernet boot file (110-114).
pub const BOOT_KEYS: [(&str, &str, u16); 5] = [
    ("M", "Alto/Mesa", 0o110),
    ("S", "Smalltalk", 0o111),
    ("L", "Lisp", 0o112),
    ("C", "Cedar", 0o113),
    ("T", "Test", 0o114),
];

/// IM address of InitialDebug (InitialLoc 7500 + 3).
const INITIAL_DEBUG: u16 = 0o7503;
/// The microcode's restart entry, InitMap (BOOT 302-303).
const INIT_MAP: u16 = 0o1076;
/// Manifold address of the software-boot request.
const SOFTWARE_BOOT: u16 = 0o2264;
/// Boot keys are let go this long after Initial started, unless Initial
/// has handed over to the loaded microcode before then (it reads the keys
/// about 100 ms after it starts the terminal).
const KEY_HOLD_NS: u64 = 3_000_000_000;
/// With BS down Initial fetches the microcode over the Ethernet before it
/// hands over, which alone takes longer than `KEY_HOLD_NS`; the keys then
/// stay down this long for it.
const ETHER_INITIAL_HOLD_NS: u64 = 30_000_000_000;
/// AltoMesaDorado samples the keyboard after initializing memory
/// (AEm0.mc ABoot, 158-166). With 4 MW this takes over a second.
const ALTO_KEY_HOLD_NS: u64 = 2_000_000_000;
/// EtherBoot reads the boot file number from the keys when it receives
/// the first Breath of Life, broadcast every five seconds, and listens only
/// once the microcode has initialized memory.
const ETHER_KEY_HOLD_NS: u64 = 8_000_000_000;
const BREATH_OF_LIFE_PERIOD_NS: u64 = 5_000_000_000;
const _: () = assert!(ETHER_KEY_HOLD_NS >= ALTO_KEY_HOLD_NS + BREATH_OF_LIFE_PERIOD_NS, "a Breath of Life comes while the keys are down");

/// The Alto emulator's partition keys (AEm0.mc 180-193): 1-5 select
/// partitions 1-5, 6-9 partitions 16-19.  (key, partition)
pub const PARTITION_KEYS: [(&str, u16); 9] =
    [("1", 1), ("2", 2), ("3", 3), ("4", 4), ("5", 5), ("6", 16), ("7", 17), ("8", 18), ("9", 19)];

/// Whether a power-on key stays down after Initial hands over, for the
/// emulator it loaded to read.  With BS down, AltoMesaDorado Ethernet-boots
/// and the other keys spell the boot file number (BS RETURN X is boot file
/// 200, the Cedar NetExec), so only Initial's own alternate selectors
/// (InitialMain.mc EtherBooting: RETURN, right SHIFT, [, =, T) go up.
/// Without BS, the partition digit and QUOTE stay.
pub(super) fn kept_after_initial(k: Key, ether: bool) -> bool {
    if ether {
        !matches!(k, Key::Return | Key::RShift | Key::LBracket | Key::Equals | Key::T)
    } else {
        is_digit(k) || k == Key::Quote
    }
}

/// How long the power-on keys stay down for Initial if it does not hand over.
pub(super) fn initial_hold_ns(keys: &[Key]) -> u64 {
    if keys.contains(&Key::Backspace) { ETHER_INITIAL_HOLD_NS } else { KEY_HOLD_NS }
}

fn is_digit(k: Key) -> bool {
    matches!(k, Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9)
}

/// What the baseboard loads at a full boot: Bootstrap and Initial, and the
/// keys held down at power-on.
struct Boot {
    bootstrap: mb::Mb,
    initial: mb::Mb,
    keys: Vec<Key>,
}

/// The main power supplies, which the baseboard switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    On,
    /// Shut down by the boot button; any number of pushes boots it again.
    ShutDown,
}

pub struct Dorado {
    pub cpu: Cpu,
    power: Power,
    boot: Boot,
    fb: Framebuffer,
    /// The colour monitor's picture (DispM fitted).
    colour_fb: Option<Framebuffer>,
    now_ns: u64,
    /// Keys held for Initial, and when to let them go.
    held: Vec<Key>,
    release_at: u64,
    /// Initial has handed over since the keys went down.
    handed_over: bool,
    manifold_seen: u64,
    button: BootButton,
    /// How the last boot was started.
    pub last_boot: String,
}

fn opt(cfg: &Config, k: &str, d: &str) -> String {
    cfg.options.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string())
}

fn read(path: &std::path::Path) -> io::Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

fn bad(path: &std::path::Path, e: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display()))
}

impl Dorado {
    fn run_cycles(&mut self, ns: u64) {
        let n = ns / CYCLE_NS;
        if self.power == Power::On {
            for _ in 0..n {
                self.cpu.step();
            }
        }
        self.now_ns += n * CYCLE_NS;
    }

    pub fn new(cfg: &Config) -> io::Result<Dorado> {
        let load = |n: &str| -> io::Result<mb::Mb> {
            let p = crate::localnet::startup::startup_file(cfg, n)?;
            mb::parse(&read(&p)?).map_err(|e| bad(&p, e))
        };
        // dorado.boot_keys: keys held down at power-on ("M", "S", ...;
        // empty for none); dorado.partition_key: a digit held with them
        // for the Alto emulator's disk boot.
        let mut keys = Key::chord(&opt(cfg, "boot_keys", ""));
        keys.extend(Key::from_name(opt(cfg, "partition_key", "").trim()).filter(|k| is_digit(*k)));
        let boot = Boot { bootstrap: load("Bootstrap.mb")?, initial: load("Initial.mb")?, keys };
        let mw: usize = opt(cfg, "memory_mw", "1").parse().unwrap_or(1).clamp(1, 4);
        let cpu = Cpu::new(mw << 20);
        let mut d = Dorado {
            cpu,
            power: Power::On,
            boot,
            fb: Framebuffer::new(656, 838),
            colour_fb: None,
            now_ns: 0,
            held: Vec::new(),
            release_at: 0,
            handed_over: false,
            manifold_seen: 0,
            button: BootButton::new(),
            last_boot: String::new(),
        };
        super::devices::attach(&mut d.cpu, cfg)?;
        d.cool_boot(true);
        Ok(d)
    }

    /// The baseboard's LoadDoradoCode: I/O reset, Bootstrap and Initial
    /// into IM, start Initial.  `keys`: hold the configured boot keys (power
    /// on and Reset; a software boot passes its choice in the stack).
    fn cool_boot(&mut self, keys: bool) {
        self.power = Power::On;
        if keys {
            self.release_keys(true);
        }
        for d in self.cpu.io.iter_mut() {
            d.reset();
        }
        self.cpu.halted = None;
        self.cpu.ifu.reset();
        self.manifold_seen = self.cpu.manifold_ops;
        {
            let Boot { bootstrap, initial, keys: k } = &self.boot;
            {
                for (i, w) in self.cpu.im.iter_mut().enumerate() {
                    *w = eb::ImWord::self_loop(i as u16);
                }
                for m in [bootstrap, initial] {
                    for it in &m.im {
                        if let eb::Item::Im { addr, word } = *it {
                            self.cpu.im[addr as usize & 0o7777] = word;
                        }
                    }
                }
                // The Baseboard loads ALUFM[0] = B and Bootstrap the
                // functions it uses; Initial then writes the standard table
                // (Initial.mb's ALUFM block) itself.
                for &(a, v) in &initial.alufm {
                    self.cpu.alufm[a as usize & 0xF] = v;
                }
                let k = if keys { k.clone() } else { Vec::new() };
                if let Some(disp) = super::devices::display(&mut self.cpu) {
                    for &key in &k {
                        disp.key(key, true);
                    }
                }
                self.release_at = self.now_ns + initial_hold_ns(&k);
                self.last_boot = if k.is_empty() { "Initial".into() } else { format!("Initial, keys held: {k:?}") };
                self.held = k;
                self.handed_over = false;
                self.cpu.start(INITIAL_DEBUG);
            }
        }
    }

    /// Initial reads letters. AltoMesaDorado reads the partition digit or
    /// Ethernet boot chord after the handover.
    fn release_keys(&mut self, all: bool) {
        let held = std::mem::take(&mut self.held);
        let ether = held.contains(&Key::Backspace);
        let (go, keep): (Vec<Key>, Vec<Key>) = held.into_iter().partition(|k| all || !kept_after_initial(*k, ether));
        if std::env::var_os("D1DISKLOG").is_some() {
            eprintln!("keys up at {} ms: {go:?} (pc {:o})", self.now_ns / 1_000_000, self.cpu.pc);
        }
        if let Some(disp) = super::devices::display(&mut self.cpu) {
            for k in go {
                disp.key(k, false);
            }
        }
        if !keep.is_empty() {
            let hold = if keep.contains(&Key::Backspace) { ETHER_KEY_HOLD_NS } else { ALTO_KEY_HOLD_NS };
            self.release_at = self.now_ns + hold;
        }
        self.held = keep;
    }

    /// Baseboard housekeeping between slices of processor time.
    fn baseboard(&mut self) {
        if !self.held.is_empty() {
            if self.now_ns >= self.release_at {
                self.release_keys(true);
            } else if !self.handed_over && self.cpu.ctask == 0 && self.cpu.pc < 0o6000 {
                self.handed_over = true;
                self.release_keys(false);
            }
        }
        if self.cpu.manifold_ops != self.manifold_seen {
            let n = (self.cpu.manifold_ops - self.manifold_seen).min(self.cpu.manifold.len() as u64) as usize;
            let soft = self.cpu.manifold[self.cpu.manifold.len() - n..].contains(&SOFTWARE_BOOT);
            self.manifold_seen = self.cpu.manifold_ops;
            if soft {
                self.cool_boot(false);
                self.last_boot = "Initial (software boot)".into();
                return;
            }
        }
        if let Some(down) = self.button.due(self.now_ns) {
            self.move_boot_button(down);
        }
        match (self.power, self.button.settled(self.now_ns)) {
            (_, None) => {}
            (Power::ShutDown, Some(_)) => self.cool_boot(true),
            // The microcode has timed the push itself (DisplayMain.mc,
            // BootCheck).
            (Power::On, Some(baseboard::Boot::Software)) => self.last_boot = "one push, left to the microcode".into(),
            (Power::On, Some(baseboard::Boot::Microcode)) => self.restart_microcode(),
            (Power::On, Some(baseboard::Boot::Full)) => self.cool_boot(true),
            (Power::On, Some(baseboard::Boot::ShutDown)) => self.shut_down(),
        }
    }

    /// The baseboard's StartDoradoAtInitmap: I/O reset, then the microcode
    /// in the control store from the top.
    fn restart_microcode(&mut self) {
        for d in self.cpu.io.iter_mut() {
            d.reset();
        }
        self.cpu.ifu.reset();
        self.cpu.start(INIT_MAP);
        self.last_boot = "restarted at InitMap".into();
    }

    /// The baseboard's ShutDownTheDorado: the processor stops and the
    /// screen goes dark.
    fn shut_down(&mut self) {
        for d in self.cpu.io.iter_mut() {
            d.reset();
        }
        self.release_keys(true);
        self.power = Power::ShutDown;
        if let Some(disp) = super::devices::display(&mut self.cpu) {
            disp.go_dark();
        }
        self.last_boot = "shut down".into();
    }

    /// Move the boot button; the baseboard and the terminal both feel it.
    fn move_boot_button(&mut self, down: bool) {
        self.button.set(down, self.now_ns);
        super::devices::key(&mut self.cpu, super::display::BOOT_KEY, down);
    }
}

impl Dorado {
    /// Bring the clock and picture up to date after stepping the CPU directly.
    pub fn sync_time(&mut self) {
        self.now_ns = self.cpu.cycle * CYCLE_NS;
        super::devices::copy_framebuffer(&mut self.cpu, &mut self.fb, &mut self.colour_fb);
        self.baseboard();
    }
}

impl Machine for Dorado {
    fn name(&self) -> &'static str {
        "Xerox 1132 (Dorado)"
    }
    fn run_for(&mut self, ns: u64) {
        self.run_cycles(ns);
        self.refresh_display();
        self.baseboard();
    }
    fn run_for_deferred(&mut self, ns: u64) {
        self.run_cycles(ns);
        self.baseboard();
    }
    fn now_ns(&self) -> u64 {
        self.now_ns
    }
    fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }
    fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        self.colour_fb.as_ref()
    }
    fn refresh_display(&mut self) {
        super::devices::copy_framebuffer(&mut self.cpu, &mut self.fb, &mut self.colour_fb);
    }
    fn reconnect(&mut self, old: &crate::config::Config, new: &crate::config::Config) -> Result<(), String> {
        super::devices::reconnect(&mut self.cpu, old, new);
        Ok(())
    }
    fn key(&mut self, key: Key, down: bool) {
        if key == super::display::BOOT_KEY {
            self.move_boot_button(down);
        } else {
            super::devices::key(&mut self.cpu, key, down);
        }
    }
    fn push_boot_button(&mut self, pushes: u32) {
        self.button.push(pushes);
    }
    fn halted(&self) -> Option<String> {
        match self.power {
            Power::On => None,
            Power::ShutDown => Some("Shut down (push the boot button to start)".into()),
        }
    }
    fn key_for(&self, c: char) -> Option<(Key, bool)> {
        crate::machine::alto_keyboard::key_for(c)
    }
    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        Some(&self.cpu.mem.keys)
    }
    fn mouse_move(&mut self, dx: i32, dy: i32) {
        super::devices::mouse_move(&mut self.cpu, dx, dy);
    }
    fn mouse_button(&mut self, button: MouseButton, down: bool) {
        super::devices::mouse_button(&mut self.cpu, button, down);
    }
    fn mp_code(&self) -> Option<u16> {
        None
    }
    fn insert_floppy(&mut self, _drive: crate::machine::FloppyDrive, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn save(&mut self) -> Result<(), String> {
        super::devices::flush(&mut self.cpu)
    }
    fn status(&self) -> String {
        if self.power == Power::ShutDown {
            return "shut down".into();
        }
        let h = match &self.cpu.halted {
            Some(h) if self.cpu.pc >> 6 >= 0o60 => format!(" halted in Initial ({h})"),
            Some(_) => " halted".into(),
            None => String::new(),
        };
        format!("task {} pc {:04o}{h}", self.cpu.ctask, self.cpu.pc)
    }
    fn reset(&mut self) {
        self.button = BootButton::new();
        self.cool_boot(true);
    }
}
