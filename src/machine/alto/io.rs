//! The Alto's devices as the microengine sees them: wakeups, the
//! task-specific bus sources and functions, and the memory-mapped I/O page
//! (keyboard 177034-177037B, UTILIN 177030B: mouse buttons and keyset;
//! the EIA line bit, 177700B out and 177701B in, Alto HM 3.3; UTILOUT
//! 177016B and UTILIN bits 0-5, the Diablo HyType printer, HM 5.4.1).

use std::io;

use super::cpu::CYCLE_NS;
use super::disk::Disk;
use super::display::Display;
use super::ether::{Board, Ether, SilentWire};
use super::hytype::{self, HyType};
use super::versatec::{self, Versatec};
use super::orbit::Orbit;
use super::trident::{Trident, T_TRIDENT_RD, T_TRIDENT_WR};
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::alto_keyboard;
use crate::machine::key_watch::KeyWatch;
use crate::machine::bitline::BitLine;
use crate::video::Framebuffer;

pub const T_ORBIT: u8 = 1;
pub const T_KSEC: u8 = 4;
pub const T_ETHER: u8 = 7;
pub const T_KWD: u8 = 14;

pub struct Devices {
    pub display: Display,
    pub disk: Disk,
    pub ether: Ether,
    /// The gateway's extra Ethernet boards (`alto.extra_ethernets`), on
    /// tasks 2 and 3.
    pub extra_ethers: Vec<Ether>,
    pub orbit: Orbit,
    pub trident: Trident,
    /// The EIA line: bit 15 of 177700B is the guest's output, of 177701B
    /// its input (1 = marking).
    pub eia: BitLine,
    /// What is on the UTILOUT port (`alto.utilout`).
    pub utilout: UtilOut,
    /// Keyboard words 177034-177037B, active low.
    pub kb: [u16; 4],
    pub key_watch: KeyWatch,
    /// UTILIN: keyset and mouse buttons, active low.
    pub utilin: u16,
    mouse_dx: i32,
    mouse_dy: i32,
    last_addr: u16,
}

/// The device on the UTILOUT/UTILIN printer port (HM 5.4).
pub enum UtilOut {
    Nothing,
    HyType(HyType),
    Versatec(Versatec),
}

impl UtilOut {
    /// What `alto.utilout` puts on the port.
    fn from_config(cfg: &Config) -> io::Result<UtilOut> {
        Ok(match cfg.option("alto.utilout") {
            None | Some("" | "none") => UtilOut::Nothing,
            Some("hytype") => UtilOut::HyType(HyType::default()),
            Some("versatec") => UtilOut::Versatec(Versatec::default()),
            Some(other) => return Err(io::Error::other(format!("UTILOUT port: {other} is not none, hytype or versatec"))),
        })
    }
}

impl Devices {
    /// Plug in what `new` changes from `old` (see `Machine::reconnect`).
    pub fn reconnect(&mut self, old: &Config, new: &Config) -> Result<(), String> {
        let mut failures = crate::machine::Failures::default();
        crate::machine::replug(&mut failures, "Serial", &old.rs232, &new.rs232, self.eia.link_mut());
        self.eia.set_baud(new.line_baud);
        if old.option("alto.utilout") != new.option("alto.utilout") {
            self.utilout = UtilOut::Nothing;
            failures.check("UTILOUT port", UtilOut::from_config(new).map(|u| self.utilout = u));
        }
        self.disk.fast = new.fast_disks;
        self.trident.fast = new.fast_disks;
        if old.network_differs(new) {
            self.ether.set_node(Box::new(SilentWire));
            self.ether.set_node(Ether::node(new));
        }
        failures.finish()
    }

    pub fn new(cfg: &Config) -> io::Result<Devices> {
        Ok(Devices {
            display: Display::new(),
            disk: Disk::new(cfg)?,
            ether: Ether::new(cfg),
            extra_ethers: Self::extra_ethers(cfg)?,
            orbit: Orbit::new(cfg),
            trident: Trident::new(cfg)?,
            eia: BitLine::new(
                crate::host::serial::Link::open(&cfg.rs232).map_err(|e| io::Error::other(format!("Serial: {e}")))?,
                cfg.line_baud,
            ),
            utilout: UtilOut::from_config(cfg)?,
            kb: [0xffff; 4],
            key_watch: KeyWatch::new(alto_keyboard::KEYBOARD),
            // Bit 6 is the memory configuration switch (HM 5.6): 0 normal,
            // 1 alternate.  The alternate position exchanges the first two
            // 32K of memory, which fault-free memory cannot show, so only
            // the bit is modelled.
            utilin: if cfg.option("alto.memory_switch") == Some("alternate") { 0o177777 } else { 0o176777 },
            mouse_dx: 0,
            mouse_dy: 0,
            last_addr: 0,
        })
    }

    /// The extra Ethernet boards the configuration asks for.  The third
    /// board's task is the Trident's write task, so the two exclude each
    /// other.
    fn extra_ethers(cfg: &Config) -> io::Result<Vec<Ether>> {
        let boards: &[Board] = match cfg.option("alto.extra_ethernets") {
            None | Some("" | "0") => &[],
            Some("1") => &[Board::Second],
            Some("2") => &[Board::Second, Board::Third],
            Some(n) => return Err(io::Error::other(format!("Extra Ethernet boards: {n} is not 0, 1 or 2"))),
        };
        let trident = (0..super::trident::MAX_DRIVES).any(|i| cfg.option(&format!("alto.trident{i}")).is_some());
        if boards.contains(&Board::Third) && trident {
            return Err(io::Error::other(
                "The third Ethernet board runs on task 3, the Trident controller's: remove the Trident drives or use one extra board",
            ));
        }
        boards
            .iter()
            .map(|&b| {
                let key = format!("alto.ether{}.adapter", b.task());
                Ether::extra(b, cfg, cfg.option(&key).filter(|a| !a.is_empty()))
            })
            .collect()
    }

    /// The Ethernet board whose task is `task`, if any.
    pub fn ether_for(&mut self, task: u8) -> Option<&mut Ether> {
        if task == T_ETHER {
            return Some(&mut self.ether);
        }
        self.extra_ethers.iter_mut().find(|e| e.board.task() == task)
    }

    pub fn clock(&mut self, cycle: u64, _mem: &mut [u16]) {
        self.display.clock();
        if self.display.swakmrt() {
            self.ether.swakmrt();
            for e in &mut self.extra_ethers {
                e.swakmrt();
            }
        }
        self.disk.clock(cycle);
        self.ether.clock(cycle);
        for e in &mut self.extra_ethers {
            e.clock(cycle);
        }
        self.orbit.clock(cycle);
        self.trident.clock(cycle);
        self.eia.poll(cycle * CYCLE_NS);
        match &mut self.utilout {
            UtilOut::Nothing => {}
            UtilOut::HyType(p) => p.poll(cycle * CYCLE_NS),
            UtilOut::Versatec(p) => p.poll(cycle * CYCLE_NS),
        }
    }

    pub fn wakeups(&self) -> u16 {
        self.display.wakeups()
            | self.disk.wakeups()
            | self.ether.wakeups()
            | self.extra_ethers.iter().fold(0, |w, e| w | e.wakeups())
            | self.trident.wakeups()
            | self.orbit.wakeups()
    }

    /// Hardware reset (boot).
    pub fn reset(&mut self) {
        self.disk.reset();
        self.ether.reset();
        for e in &mut self.extra_ethers {
            e.reset();
        }
        self.orbit.reset();
        self.trident.reset();
    }

    /// The task switch selected `task`.
    pub fn task_started(&mut self, task: u8) {
        self.display.task_started(task);
    }

    pub fn io_read(&mut self, a: u16, cycle: u64) -> u16 {
        self.last_addr = a;
        match a {
            0o177030..=0o177033 => match self.utilout {
                UtilOut::Nothing => self.utilin,
                UtilOut::HyType(_) => (self.utilin & 0o1777) | hytype::STATUS_READY,
                UtilOut::Versatec(_) => (self.utilin & 0o1777) | versatec::STATUS_READY,
            },
            0o177034..=0o177037 => {
                self.key_watch.read(u32::from(a));
                self.kb[(a - 0o177034) as usize]
            }
            0o177024 => self.last_addr,
            0o177025 => 0xffff,
            0o177701 => u16::from(self.eia.rx(cycle * CYCLE_NS)),
            _ => 0xffff,
        }
    }

    pub fn io_write(&mut self, a: u16, v: u16, cycle: u64) {
        match a {
            0o177700 => self.eia.set_tx(v & 1 != 0, cycle * CYCLE_NS),
            0o177016 => match &mut self.utilout {
                UtilOut::Nothing => {}
                UtilOut::HyType(p) => p.write(v, cycle * CYCLE_NS),
                UtilOut::Versatec(p) => p.write(v, cycle * CYCLE_NS),
            },
            _ => {}
        }
    }

    /// Task-specific bus sources (BS 3 and 4 outside the RAM-related tasks).
    pub fn bus_source(&mut self, task: u8, bs: u8, cycle: u64) -> u16 {
        match task {
            T_KSEC | T_KWD => self.disk.bus_source(bs, cycle),
            _ if bs == 4 => self.ether_for(task).map_or(0xffff, |e| e.input_data(cycle)),
            _ => 0xffff,
        }
    }

    /// The _MOUSE bus source: one unit step of pending motion, encoded as
    /// 3*xc + yc (xc, yc: 0 none, 1 minus, 2 plus), as the MRT microcode
    /// decodes it.  Code 5 (left and down) is never presented: the
    /// microcode moves Y by 2 for it, so that diagonal goes as two steps.
    pub fn mouse_bits(&mut self) -> u16 {
        let xc = match self.mouse_dx.signum() {
            1 => 2,
            -1 => 1,
            _ => 0,
        };
        let mut yc = match self.mouse_dy.signum() {
            1 => 2,
            -1 => 1,
            _ => 0,
        };
        if xc == 1 && yc == 2 {
            yc = 0;
        }
        if xc == 2 {
            self.mouse_dx -= 1;
        } else if xc == 1 {
            self.mouse_dx += 1;
        }
        if yc == 2 {
            self.mouse_dy -= 1;
        } else if yc == 1 {
            self.mouse_dy += 1;
        }
        3 * xc + yc
    }

    pub fn host_address(&self) -> u8 {
        self.ether.host
    }

    pub fn f1(&mut self, task: u8, f1: u8, bus: u16, cycle: u64) {
        match task {
            T_ORBIT => self.orbit.f1(f1, cycle),
            T_KSEC | T_KWD => self.disk.f1(task, f1, bus, cycle),
            _ if self.ether_for(task).is_some() => {
                if let Some(e) = self.ether_for(task) {
                    e.f1(f1, bus, cycle);
                }
            }
            _ => {
                if f1 == 3 {
                    self.display.block(task);
                }
            }
        }
    }

    pub fn f2(&mut self, task: u8, f2: u8, bus: u16, cycle: u64) -> u16 {
        match task {
            T_ORBIT => self.orbit.f2(f2, bus, cycle),
            T_KSEC | T_KWD => self.disk.f2(task, f2, bus, cycle),
            _ if self.ether_for(task).is_some() => self.ether_for(task).map_or(0, |e| e.f2(f2, bus, cycle)),
            T_TRIDENT_WR | T_TRIDENT_RD => self.trident.f2(task, f2, bus, cycle),
            _ => self.display.f2(task, f2, bus),
        }
    }

    /// STARTF (SIO): returns true when the command asks for a boot.
    pub fn startf(&mut self, bus: u16, cycle: u64) -> bool {
        self.ether.startf(bus, cycle);
        for e in &mut self.extra_ethers {
            e.startf(bus, cycle);
        }
        self.orbit.startf(bus, cycle);
        self.trident.startf(bus, cycle);
        bus & 0x8000 != 0 && self.ether.present()
    }

    pub fn copy_framebuffer(&mut self, fb: &mut Framebuffer) {
        let src = &self.display.fb;
        if src.frames != fb.frames || fb.pixels.len() != src.pixels.len() {
            fb.width = src.width;
            fb.height = src.height;
            fb.pixels.clear();
            fb.pixels.extend_from_slice(&src.pixels);
            fb.frames = src.frames;
        }
    }

    pub fn key(&mut self, key: Key, down: bool) {
        if let Some((w, b)) = alto_keyboard::alto_key(key) {
            alto_keyboard::press(&mut self.kb[w], 0x8000 >> b, down);
            self.key_watch.changed(alto_keyboard::KEYBOARD + w as u32);
        } else if let Some(m) = alto_keyboard::keyset_bit(key) {
            alto_keyboard::press(&mut self.utilin, m, down);
        }
    }

    pub fn mouse_move(&mut self, dx: i32, dy: i32) {
        self.mouse_dx = self.mouse_dx.saturating_add(dx);
        self.mouse_dy = self.mouse_dy.saturating_add(dy);
    }

    pub fn mouse_button(&mut self, b: MouseButton, down: bool) {
        alto_keyboard::press(&mut self.utilin, alto_keyboard::mouse_bit(b), down);
    }

    /// Save the packs; the error says which could not be.
    pub fn flush(&mut self) -> Result<(), String> {
        let mut unsaved = crate::machine::Failures::default();
        self.disk.flush(&mut unsaved);
        self.trident.flush(&mut unsaved);
        unsaved.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyset_paddles_and_mouse_buttons_read_in_utilin_active_low() {
        let mut d = Devices::new(&Config::default()).unwrap();
        d.key(Key::F5, true);
        d.key(Key::F9, true);
        d.mouse_button(MouseButton::Middle, true);
        assert_eq!(d.io_read(0o177030, 0), 0o176777 & !0o200 & !0o10 & !0o1);
        d.key(Key::F5, false);
        d.key(Key::F9, false);
        d.mouse_button(MouseButton::Middle, false);
        assert_eq!(d.io_read(0o177033, 0), 0o176777);
    }

    /// The Alto's EIA line, its UTILOUT printer and its disks' speed cap
    /// need no reset.
    #[test]
    fn a_running_alto_takes_its_eia_line_printer_and_disk_speed_at_once() {
        let old = Config::default();
        let mut d = Devices::new(&old).unwrap();
        let mut new = Config { rs232: "console".into(), line_baud: 1200, fast_disks: true, ..old.clone() };
        new.options.insert("alto.utilout".into(), "hytype".into());
        d.reconnect(&old, &new).unwrap();
        assert!(d.eia.link().console().is_some());
        assert_eq!(d.io_read(0o177030, 0) >> 10, 0o30, "the HyType reads ready");
        assert!(d.disk.fast && d.trident.fast);
        let mut bad = new.clone();
        bad.options.insert("alto.utilout".into(), "teletype".into());
        assert!(d.reconnect(&new, &bad).unwrap_err().starts_with("UTILOUT port:"));
        assert!(matches!(d.utilout, UtilOut::Nothing));
    }

    #[test]
    fn an_attached_hytype_reads_ready_in_utilin_and_takes_utilout() {
        let mut cfg = Config::default();
        assert_eq!(Devices::new(&cfg).unwrap().io_read(0o177030, 0) >> 10, 0o77, "no printer: bits 0-5 float high");
        cfg.options.insert("alto.utilout".into(), "hytype".into());
        let mut d = Devices::new(&cfg).unwrap();
        assert_eq!(d.io_read(0o177030, 0) >> 10, 0o30, "ready, no check");
        d.io_write(0o177016, 0x1000 | u16::from(b'x'), 0);
        d.io_write(0o177016, 0, 0);
        d.clock(10_000_000_000 / CYCLE_NS, &mut []);
        let UtilOut::HyType(p) = &mut d.utilout else { panic!("a HyType") };
        assert_eq!(p.take_pages_for_test().len(), 1);
    }

    #[test]
    fn an_attached_versatec_reads_on_line_and_ready_in_utilin() {
        let mut cfg = Config::default();
        cfg.options.insert("alto.utilout".into(), "versatec".into());
        let mut d = Devices::new(&cfg).unwrap();
        // Bits 1-3 (ONLINE*, NOPAP, READY*) low; 0, 4, 5 float high.
        assert_eq!(d.io_read(0o177030, 0) >> 10, 0o43);
        // Print mode: one character, then a line terminate.
        d.io_write(0o177016, 0x1000 | (!u16::from(b'A') & 0xff), 0);
        d.io_write(0o177016, !u16::from(b'A') & 0xff, 0);
        d.io_write(0o177016, 0x1000 | 0x2000, 0);
        d.clock(10_000_000_000 / CYCLE_NS, &mut []);
        let UtilOut::Versatec(p) = &mut d.utilout else { panic!("a Versatec") };
        assert_eq!(p.take_pages_for_test().len(), 1);
    }

    #[test]
    fn the_memory_configuration_switch_reads_in_utilin_bit_6() {
        let mut cfg = Config::default();
        assert_eq!(Devices::new(&cfg).unwrap().io_read(0o177030, 0) & 0o1000, 0, "normal");
        cfg.options.insert("alto.memory_switch".into(), "alternate".into());
        assert_ne!(Devices::new(&cfg).unwrap().io_read(0o177030, 0) & 0o1000, 0, "alternate");
    }

    #[test]
    fn the_eia_bit_marks_when_idle_and_follows_the_guests_output_frames() {
        let mut d = Devices::new(&Config::default()).unwrap();
        assert_eq!(d.io_read(0o177701, 0), 1);
        // 'U' at 300 baud, one bit every 3333 us = 19608 cycles.
        let bit = 1_000_000_000 / 300 / CYCLE_NS;
        d.io_write(0o177700, 0, 100);
        for i in 0..8 {
            d.io_write(0o177700, (0x55 >> i) & 1, 100 + bit * (1 + i));
        }
        d.io_write(0o177700, 1, 100 + bit * 9);
        assert_eq!(d.eia.decoded_for_test((100 + bit * 11) * CYCLE_NS), b"U");
    }

    /// The gateway's extra Ethernet boards wake tasks of their own, on SIO's
    /// extra command bits.
    #[test]
    fn extra_ethernet_boards_answer_their_own_sio_bits_on_tasks_2_and_3() {
        let mut cfg = Config::default();
        cfg.options.insert("alto.extra_ethernets".into(), "2".into());
        let mut d = Devices::new(&cfg).unwrap();
        assert_eq!(d.extra_ethers.len(), 2);
        d.startf(0o10, 0); // second board: input
        assert_eq!(d.wakeups() & 0b1100, 0b0100, "task 2 wakes");
        assert_eq!(d.ether.wakeups(), 0, "the standard board ignores it");
        assert_eq!(d.f2(2, 0o12, 0, 0), 2 << 2, "ERBFCT branches on its IOCMD");
        d.startf(0o20, 0); // third board: output
        assert_ne!(d.wakeups() & 0b1000, 0, "task 3 wakes");
        assert_eq!(d.f2(3, 0o12, 0, 0), 1 << 2);
        d.startf(0o14, 0); // second board: reset
        assert_eq!(d.f2(2, 0o12, 0, 0), 3 << 2);
        d.startf(2, 0);
        assert_eq!(d.ether.wakeups(), 1 << T_ETHER, "the standard board's bits");
    }

    #[test]
    fn the_third_ethernet_board_and_a_trident_cannot_share_task_3() {
        let mut cfg = Config::default();
        cfg.options.insert("alto.extra_ethernets".into(), "2".into());
        cfg.options.insert("alto.trident0".into(), String::new());
        let e = Devices::new(&cfg).err().expect("refused");
        assert!(e.to_string().contains("task 3"), "{e}");
        cfg.options.insert("alto.extra_ethernets".into(), "1".into());
        assert!(Devices::new(&cfg).is_ok());
    }
}
