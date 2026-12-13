//! The Dorado as a whole machine: processor, memory, IFU and the standard
//! I/O complement (terminal/display, Trident disk, Ethernet), driven by a
//! front end through the `Machine` trait.

use std::io;
use std::path::PathBuf;

use super::cpu::{Cpu, CYCLE_NS};
use super::eb;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;

/// Microcode the Dorado can be started with (file in roms/1132).
pub const MICROCODES: [(&str, &str); 3] = [
    ("AltoMesaDorado.eb", "Alto emulator with Mesa (Alto/Mesa world)"),
    ("CedarDorado.eb", "Cedar (Pilot-based)"),
    ("TestDorado.eb", "Test microcode"),
];

pub struct Dorado {
    pub cpu: Cpu,
    image: eb::Image,
    fb: Framebuffer,
    now_ns: u64,
}

fn opt(cfg: &Config, k: &str, d: &str) -> String {
    cfg.options.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string())
}

impl Dorado {
    pub fn new(cfg: &Config) -> io::Result<Dorado> {
        let dir = crate::config::rom_dir().join("1132");
        let name = std::env::var("DORADO_MICROCODE").unwrap_or_else(|_| opt(cfg, "microcode", "AltoMesaDorado.eb"));
        let path: PathBuf = if std::path::Path::new(&name).is_absolute() { name.clone().into() } else { dir.join(&name) };
        let bytes = std::fs::read(&path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        let image = eb::parse(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
        let mb: usize = opt(cfg, "memory_mw", "1").parse().unwrap_or(1).clamp(1, 4);
        let cpu = Cpu::new(mb << 20);
        // dorado.start=<octal IM address>: where to start the microcode
        // instead of the .eb file's own starting address.  Alto-mode
        // overlays (AltoD1MC.eb, DoradoLispMC.eb) start at 1070, the
        // emulator soft restart; a cold boot enters at InitMapLoc, 1076.
        let mut image = image;
        if let Some(s) = cfg.options.get("dorado.start").and_then(|v| u16::from_str_radix(v, 8).ok()) {
            image.start = s;
        }
        let mut d = Dorado { cpu, image, fb: Framebuffer::new(656, 838), now_ns: 0 };
        super::devices::attach(&mut d.cpu, cfg)?;
        d.boot();
        Ok(d)
    }

    fn boot(&mut self) {
        super::load_image(&mut self.cpu, &self.image);
        let start = self.image.start;
        self.cpu.start(start);
    }
}

impl Dorado {
    /// Bring the clock and picture up to date after stepping the CPU directly.
    pub fn sync_time(&mut self) {
        self.now_ns = self.cpu.cycle * CYCLE_NS;
        super::devices::copy_framebuffer(&mut self.cpu, &mut self.fb);
    }
}

impl Machine for Dorado {
    fn name(&self) -> &'static str {
        "Xerox 1132 (Dorado)"
    }
    fn run_for(&mut self, ns: u64) {
        let n = ns / CYCLE_NS;
        for _ in 0..n {
            self.cpu.step();
        }
        self.now_ns += n * CYCLE_NS;
        super::devices::copy_framebuffer(&mut self.cpu, &mut self.fb);
    }
    fn now_ns(&self) -> u64 {
        self.now_ns
    }
    fn framebuffer(&self) -> &Framebuffer {
        &self.fb
    }
    fn refresh_display(&mut self) {
        super::devices::copy_framebuffer(&mut self.cpu, &mut self.fb);
    }
    fn key(&mut self, key: Key, down: bool) {
        super::devices::key(&mut self.cpu, key, down);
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
    fn insert_floppy(&mut self, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) {
        super::devices::flush(&mut self.cpu);
    }
    fn status(&self) -> String {
        format!("task {} pc {:04o}{}", self.cpu.ctask, self.cpu.pc, if self.cpu.halted.is_some() { " halted" } else { "" })
    }
    fn reset(&mut self) {
        for d in self.cpu.io.iter_mut() {
            d.reset();
        }
        self.boot();
    }
}
