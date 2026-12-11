//! The Xerox 1100 "Dolphin" (D0): a microprogrammed processor with sixteen
//! microcode tasks, 4K x 36 writable control store, a pipelined memory
//! system with a 16K-entry map, and I/O controllers that share the processor
//! (UTVFC display/keyboard, RDC rigid disk, Ethernet).
//!
//! Primary sources: the D0 Hardware Manual (May 1979), D0Lang.mc and the
//! Xerox microcode (Boot, Initial, AMesa, Pilot) from the Xerox PARC archive
//! at the Computer History Museum, and the boot EPROMs on bitsavers.

pub mod cpu;
pub mod disasm;
pub mod mem;
pub mod microcode;

use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use crate::video::Framebuffer;
use cpu::{BootReason, Cpu, IoBus, CYCLE_NS};
use mem::Storage;
use std::io;

/// An I/O controller board on the D0 backplane (section 6).
pub trait Controller: Send {
    /// Input register 0: the board's identification number.
    fn id(&self) -> u16;
    fn input(&mut self, reg: u8) -> u16;
    fn output(&mut self, reg: u8, v: u16);
    fn io_fetch(&mut self, _reg: u8, _words: &[u16]) {}
    fn io_store(&mut self, _reg: u8, words: &mut [u16]) {
        words.fill(0);
    }
    fn strobe(&mut self) {}
    fn attn(&self) -> bool {
        false
    }
    fn wakeup(&self) -> bool {
        false
    }
    fn reset(&mut self) {}
    /// Advance the controller to emulated time `now_ns`.
    fn tick(&mut self, _now_ns: u64) {}
}

/// The backplane: controllers in slot order with their CAddr' registers.
pub struct Backplane {
    pub boards: Vec<Box<dyn Controller>>,
    /// CAddr' (complemented task number) of each board.
    caddr_n: Vec<u8>,
    pub now_ns: u64,
}

impl Backplane {
    pub fn new(boards: Vec<Box<dyn Controller>>) -> Backplane {
        let n = boards.len();
        Backplane { boards, caddr_n: vec![0xf; n], now_ns: 0 }
    }

    fn task_of(&self, k: usize) -> u8 {
        !self.caddr_n[k] & 0xf
    }

    fn find(&self, addr: u8) -> Option<usize> {
        let task = addr >> 4;
        (0..self.boards.len()).find(|&k| self.task_of(k) == task)
    }
}

impl IoBus for Backplane {
    fn input(&mut self, addr: u8) -> u16 {
        match self.find(addr) {
            Some(k) => {
                if addr & 0xf == 0 {
                    self.boards[k].id()
                } else {
                    self.boards[k].input(addr & 0xf)
                }
            }
            None => 0xffff,
        }
    }

    fn output(&mut self, addr: u8, v: u16) {
        if let Some(k) = self.find(addr) {
            self.boards[k].output(addr & 0xf, v);
        }
    }

    fn io_fetch(&mut self, addr: u8, words: &[u16]) {
        if let Some(k) = self.find(addr) {
            self.boards[k].io_fetch(addr & 0xf, words);
        }
    }

    fn io_store(&mut self, addr: u8, words: &mut [u16]) {
        match self.find(addr) {
            Some(k) => self.boards[k].io_store(addr & 0xf, words),
            None => words.fill(0xffff),
        }
    }

    fn io_strobe(&mut self, task: u8) {
        for k in 0..self.boards.len() {
            if self.task_of(k) == task {
                self.boards[k].strobe();
            }
        }
    }

    fn io_attn(&mut self, task: u8) -> bool {
        (0..self.boards.len()).any(|k| self.task_of(k) == task && self.boards[k].attn())
    }

    fn wakeups(&self) -> u16 {
        let mut w = 0u16;
        for (k, b) in self.boards.iter().enumerate() {
            if b.wakeup() {
                w |= 1 << self.task_of(k);
            }
        }
        w
    }

    fn sr_clock(&mut self, bit: bool) {
        // Each CAddr' register shifts toward its low-order bit; SROut' (the
        // bit shifted out) feeds the next slot's SRIn'.
        let mut inb = bit as u8;
        for c in self.caddr_n.iter_mut() {
            let out = *c & 1;
            *c = (*c >> 1) | (inb << 3);
            inb = out;
        }
    }

    fn reset(&mut self) {
        for b in self.boards.iter_mut() {
            b.reset();
        }
    }
}

pub struct Dolphin {
    pub cpu: Cpu,
    pub bus: Backplane,
    fb: Framebuffer,
    now_ns: u64,
}

pub fn load_boot_rom(dir: &std::path::Path) -> io::Result<Vec<u64>> {
    let hi = std::fs::read(dir.join("cs-u35.bin"))?;
    let lo = std::fs::read(dir.join("cs-u37.bin"))?;
    if hi.len() != 2048 || lo.len() != 2048 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "D0 boot EPROMs must be 2048 bytes each"));
    }
    Ok(microcode::boot_rom_from_eproms(&hi, &lo))
}

impl Dolphin {
    pub fn with_parts(rom: Vec<u64>, cards: &[u32], boards: Vec<Box<dyn Controller>>) -> Dolphin {
        let mut d = Dolphin { cpu: Cpu::new(Storage::new(cards), rom), bus: Backplane::new(boards), fb: Framebuffer::new(1024, 808), now_ns: 0 };
        d.cpu.boot(BootReason::Panel, &mut d.bus);
        d
    }

    pub fn new(cfg: &Config) -> io::Result<Dolphin> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/1100");
        let rom = load_boot_rom(&dir)?;
        let cards = vec![96u32; (cfg.memory_kw / 96).clamp(1, 8)];
        Ok(Dolphin::with_parts(rom, &cards, Vec::new()))
    }

    /// Run microinstructions until `ns` of emulated time have passed.
    pub fn run_ns(&mut self, ns: u64) {
        let target = self.now_ns + ns;
        while self.now_ns < target {
            let c = self.cpu.step(&mut self.bus) as u64;
            self.now_ns += c * CYCLE_NS;
            self.bus.now_ns = self.now_ns;
        }
        for b in self.bus.boards.iter_mut() {
            b.tick(self.now_ns);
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
        &self.fb
    }
    fn key(&mut self, _key: Key, _down: bool) {}
    fn mouse_move(&mut self, _dx: i32, _dy: i32) {}
    fn mouse_button(&mut self, _button: MouseButton, _down: bool) {}
    fn mp_code(&self) -> Option<u16> {
        if self.cpu.powered {
            Some(self.cpu.mpanel)
        } else {
            None
        }
    }
    fn insert_floppy(&mut self, _path: Option<&std::path::Path>) -> io::Result<()> {
        Ok(())
    }
    fn shutdown(&mut self) {}
    fn status(&self) -> String {
        format!("MP {:04}", self.cpu.mpanel)
    }
    fn reset(&mut self) {
        self.cpu.boot(BootReason::Panel, &mut self.bus);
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
            d.cpu.step(&mut d.bus);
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
            d.cpu.step(&mut d.bus);
        }
    }
}
