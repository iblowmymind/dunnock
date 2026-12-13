//! The Alto II as a whole machine, driven by a front end through the
//! `Machine` trait.

use std::io;

use super::cpu::{Cpu, RamConfig, CYCLE_NS};
use super::io::Devices;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;

/// Visible raster: 606 x 808.
pub const WIDTH: usize = 606;
pub const HEIGHT: usize = 808;

pub struct Alto {
    pub cpu: Cpu,
    fb: Framebuffer,
    now_ns: u64,
}

fn opt(cfg: &Config, k: &str, d: &str) -> String {
    cfg.options.get(&format!("alto.{k}")).cloned().unwrap_or_else(|| d.to_string())
}

impl Alto {
    pub fn new(cfg: &Config) -> io::Result<Alto> {
        let dir = crate::config::rom_dir().join("alto");
        let (mi, k) = super::rom::load(&dir)?;
        let ram = if opt(cfg, "ram", "3k") == "1k" { RamConfig::Ram1K } else { RamConfig::Ram3K };
        let banks: usize = opt(cfg, "memory_banks", "4").parse().unwrap_or(4).clamp(1, 4);
        let dev = Devices::new(cfg)?;
        let cpu = Cpu::new(mi, k, ram, banks * 65536, dev);
        Ok(Alto { cpu, fb: Framebuffer::new(WIDTH, HEIGHT), now_ns: 0 })
    }

    pub fn sync_time(&mut self) {
        self.now_ns = self.cpu.cycle * CYCLE_NS;
        self.cpu.dev.copy_framebuffer(&mut self.fb);
    }
}

impl Machine for Alto {
    fn name(&self) -> &'static str {
        "Xerox Alto II"
    }
    fn run_for(&mut self, ns: u64) {
        let end = (self.now_ns + ns) / CYCLE_NS;
        while self.cpu.cycle < end {
            self.cpu.step();
        }
        self.now_ns += ns;
        self.cpu.dev.copy_framebuffer(&mut self.fb);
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
        if key == Key::Pause {
            if down {
                self.cpu.reset();
            }
            return;
        }
        self.cpu.dev.key(key, down);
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
    fn insert_floppy(&mut self, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) {
        self.cpu.dev.flush();
    }
    fn status(&self) -> String {
        format!("task {} mpc {:?}", self.cpu.mir_task, self.cpu.mir_addr)
    }
    fn reset(&mut self) {
        self.cpu.reset();
    }
}
