//! The Alto as a whole machine, driven by a front end through the
//! `Machine` trait.

use std::io;

use super::cpu::{Cpu, CYCLE_NS};
use super::io::Devices;
use super::SystemType;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;

/// Power-on key choices: keys held down while the boot button is pressed
/// (BS: boot from the Ethernet; the other keys spell the boot file number,
/// EtherBoot memo: 3 2 W Q S A 9 I X O L , " ] BLANK-MIDDLE BLANK-TOP, most
/// significant bit first).  None held: boot from the disk.
/// The keys held at power-on and the boot's name: BS boots boot file 0
/// (DMT) from the Ethernet, BS ' boot file 10 (NetExec).
pub const BOOT_KEYS: [(&str, &str); 2] = [("BS", "Ethernet"), ("BS '", "NetExec")];

/// Power-on keys are let go after this long, or as soon as a real key is
/// pressed.  The boot loader reads them only when a Breath of Life packet
/// has come (a gateway sends one every 5 s), so they stay down past that,
/// as a user holds them until the small square appears.
const KEY_HOLD_NS: u64 = 8_000_000_000;

/// Visible raster: 606 x 808.
pub const WIDTH: usize = 606;
pub const HEIGHT: usize = 808;

pub struct Alto {
    pub cpu: Cpu,
    fb: Framebuffer,
    now_ns: u64,
    /// Power-on keys, those held now, and when to let them go.
    boot_keys: Vec<Key>,
    held: Vec<Key>,
    release_at: u64,
}

fn opt(cfg: &Config, k: &str, d: &str) -> String {
    cfg.options.get(&format!("alto.{k}")).cloned().unwrap_or_else(|| d.to_string())
}

impl Alto {
    pub fn new(cfg: &Config) -> io::Result<Alto> {
        let dir = crate::config::rom_dir().join("alto");
        let system = SystemType::from_config(cfg);
        let (mi, k) = super::rom::load_for(&dir, system)?;
        let banks = system.memory_banks(cfg);
        let dev = Devices::new(cfg)?;
        let cpu = Cpu::new(mi, k, system, banks * 65536, dev);
        let mut a = Alto { cpu, fb: Framebuffer::new(WIDTH, HEIGHT), now_ns: 0, boot_keys: Key::chord(&opt(cfg, "boot_keys", "")), held: Vec::new(), release_at: 0 };
        a.hold_boot_keys();
        Ok(a)
    }

    /// Hold the power-on keys down, as the user would while pressing the
    /// boot button.
    fn hold_boot_keys(&mut self) {
        self.release_keys();
        for &k in &self.boot_keys {
            self.cpu.dev.key(k, true);
        }
        self.held = self.boot_keys.clone();
        self.release_at = self.now_ns + KEY_HOLD_NS;
    }

    fn release_keys(&mut self) {
        for k in std::mem::take(&mut self.held) {
            self.cpu.dev.key(k, false);
        }
    }

    pub fn sync_time(&mut self) {
        self.now_ns = self.cpu.cycle * CYCLE_NS;
        self.cpu.dev.copy_framebuffer(&mut self.fb);
    }
}

impl Machine for Alto {
    fn name(&self) -> &'static str {
        self.cpu.system.name()
    }
    fn run_for(&mut self, ns: u64) {
        self.run_for_deferred(ns);
        self.refresh_display();
    }
    fn run_for_deferred(&mut self, ns: u64) {
        let end = (self.now_ns + ns) / CYCLE_NS;
        while self.cpu.cycle < end {
            self.cpu.step();
        }
        self.now_ns += ns;
        if !self.held.is_empty() && self.now_ns >= self.release_at {
            self.release_keys();
        }
    }
    fn now_ns(&self) -> u64 {
        self.now_ns
    }
    fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }
    fn refresh_display(&mut self) {
        self.cpu.dev.copy_framebuffer(&mut self.fb);
    }
    fn key(&mut self, key: Key, down: bool) {
        // The boot button: whatever keys the user holds choose the boot.
        if key == Key::Pause {
            if down {
                self.cpu.reset();
            }
            return;
        }
        if down && !self.held.is_empty() {
            self.release_keys();
        }
        self.cpu.dev.key(key, down);
    }
    fn key_for(&self, c: char) -> Option<(Key, bool)> {
        crate::machine::alto_keyboard::key_for(c)
    }
    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        Some(&self.cpu.dev.key_watch)
    }

    fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.cpu.dev.mouse_move(dx, dy);
    }
    fn mouse_button(&mut self, button: MouseButton, down: bool) {
        self.cpu.dev.mouse_button(button, down);
    }
    fn mp_code(&self) -> Option<u16> {
        None
    }
    fn insert_floppy(&mut self, _drive: crate::machine::FloppyDrive, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn save(&mut self) -> Result<(), String> {
        self.cpu.dev.flush()
    }
    fn reconnect(&mut self, old: &crate::config::Config, new: &crate::config::Config) -> Result<(), String> {
        self.cpu.dev.reconnect(old, new)
    }
    fn consoles(&self) -> Vec<(&'static str, std::sync::Arc<crate::host::serial::ConsolePipe>)> {
        self.cpu.dev.eia.link().console().map(|p| ("EIA line", p)).into_iter().collect()
    }
    fn status(&self) -> String {
        format!("task {} mpc {:?}", self.cpu.mir_task, self.cpu.mir_addr)
    }
    fn reset(&mut self) {
        self.cpu.reset();
        self.hold_boot_keys();
    }
}
