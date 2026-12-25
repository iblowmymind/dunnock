//! Everything in the 8010 apart from the two processors.

use super::disk::ShugartController;
use super::display::Display;
use super::ethernet::Ethernet;
use super::fdc::Fdc;
use super::iopdev::{Dma8257, Keyboard, Mouse, Pit, TodClock, Usart};
use super::lsep::Lsep;
use super::rs232::Rs232Option;
use super::memory::Memory;
use super::Ev;
use crate::machine::sched::Scheduler;
use crate::video::Framebuffer;
use std::collections::VecDeque;

pub struct Devices {
    pub sched: Scheduler<Ev>,
    /// CP task wakeup requests, one bit per task.
    pub wake: u8,
    pub mem: Memory,
    pub display: Display,
    pub fb: Framebuffer,
    pub disk: ShugartController,
    /// The large-disk (Trident) controller, fitted in place of the Shugart
    /// one when the rigid disk is a Trident pack.
    pub trident: Option<super::trident::TridentController>,
    pub eth: Ethernet,

    // IOP side
    pub rom: Vec<u8>,
    pub ram: Vec<u8>,
    pub host_prom: [u8; 16],
    pub fdc: Fdc,
    pub dma: Dma8257,
    pub kbd: Keyboard,
    pub mouse: Mouse,
    pub tod: TodClock,
    /// The IOP board's 8253 (8C-8F): TTY baud clock, keyboard tone, misc timer.
    pub timer: Pit,
    /// The keyboard tone's gate (EF bit 5).
    pub tone_on: bool,
    pub tty: Usart,
    /// The Options card's 8253 (94-97): LSEP and SIO baud clocks, RS366 timer.
    pub opt_timer: Pit,
    /// The RS232C/RS366 communications option; `None` when not fitted
    /// (no host link configured), and its ports read 0.
    pub rs232: Option<Rs232Option>,
    /// Host end of the IOP's printer port (the 8251 at 88h/89h), where the
    /// 8010's draft printer attaches.
    pub printer: crate::host::serial::Link,
    /// Printer-port output not yet shown on the console (headless runs).
    pub tty_echo: Vec<u8>,
    printer_next: u64,
    /// Characters on their way in on the printer port's line: the USART gets
    /// one per character time (9600 baud), and only once it has been read.
    pub tty_in: VecDeque<u8>,
    tty_rx_next: u64,
    /// The laser printer controller (ports 90-92, PCtl and POData).
    pub lsep: Lsep,
    pub mp: u16,
    pub mp_blank: bool,
    pub alt_boot: i32,
    pub alt_boot_counter: i32,
    last_clock: u8,
    dma_test: u8,
    /// Debug: log IOP port traffic (set from DUNNOCK_TRACE_PORTS).
    pub trace_ports: bool,
    pub iop_pc: u16,
}

impl Devices {
    pub fn new(mem: Memory, rom: Vec<u8>, host_id: u64, eth: Ethernet, tod: TodClock) -> Devices {
        let mut d = Devices {
            sched: Scheduler::new(),
            wake: 0,
            mem,
            display: Display::new(),
            fb: Framebuffer::new(super::display::WIDTH, super::display::HEIGHT),
            disk: ShugartController::new(),
            trident: None,
            eth,
            rom,
            ram: vec![0; 0x6000],
            host_prom: [0; 16],
            fdc: Fdc::new(),
            dma: Dma8257::default(),
            kbd: Keyboard::new(),
            mouse: Mouse::default(),
            tod,
            timer: Pit::default(),
            tone_on: false,
            tty: Usart::default(),
            opt_timer: Pit::default(),
            rs232: None,
            printer: crate::host::serial::Link::None,
            tty_echo: Vec::new(),
            printer_next: 0,
            tty_in: VecDeque::new(),
            tty_rx_next: 0,
            lsep: Lsep::unconnected(),
            mp: 0,
            mp_blank: true,
            alt_boot: -1,
            alt_boot_counter: -1,
            last_clock: 0,
            dma_test: 0,
            trace_ports: false,
            iop_pc: 0,
        };
        d.dma.reset();
        d.set_host_id(host_id);
        d
    }

    /// Program the Ethernet host-address PROM: 6 address bytes, then a
    /// rotating-XOR checksum and its complement, stored as nibbles.
    pub fn set_host_id(&mut self, id: u64) {
        let mut bytes = [0u8; 8];
        for (i, b) in bytes.iter_mut().enumerate().take(6) {
            *b = (id >> ((5 - i) * 8)) as u8;
        }
        let mut ck = (bytes[0] ^ bytes[1]).rotate_left(1);
        for b in &bytes[2..6] {
            ck ^= b;
            ck = ck.rotate_left(1);
        }
        bytes[6] = ck;
        bytes[7] = !ck;
        for (i, b) in bytes.iter().enumerate() {
            self.host_prom[i * 2] = b & 0xf;
            self.host_prom[i * 2 + 1] = b >> 4;
        }
    }

    pub fn reset_misc(&mut self) {
        self.mp = 0;
        self.mp_blank = true;
        self.last_clock = 0;
        self.dma_test = 0;
        self.alt_boot_counter = self.alt_boot;
        self.timer.chip.reset();
        self.opt_timer.chip.reset();
        self.tone_on = false;
        if let Some(o) = self.rs232.as_mut() {
            o.sio.reset();
        }
        self.lsep.reset();
    }

    pub fn misc_read(&mut self, port: u8) -> u8 {
        match port {
            0x8c..=0x8e => {
                let now = self.sched.now();
                self.timer.read(port - 0x8c, now)
            }
            0xd0 => self.dma_test,
            0xef => {
                let mut v = 0;
                if self.alt_boot_counter > 0 {
                    v = 0x80;
                    self.alt_boot_counter -= 1;
                }
                v | self.tod.read_bit()
                    | if self.tod.power_loss { 0x20 } else { 0 }
                    | if self.tod.interrupt { 0x10 } else { 0 }
                    | self.mouse.buttons
                    | 0x08 // no CS parity error (active low)
            }
            0xe9 => {
                let now = self.sched.now();
                self.timer.sync(now);
                !((self.fdc.interrupt as u8) << 7
                    | (self.kbd.ready() as u8) << 6
                    | (self.tty.tx_request() as u8) << 5
                    | (self.tty.rx_request() as u8) << 4
                    | (self.timer.out(2) as u8) << 3
                    | (self.sio_interrupt() as u8) << 2
                    | (self.lsep.uart.rx_request() as u8) << 1
                    | self.lsep.uart.tx_request() as u8)
            }
            0xea => !self.kbd.data(),
            0xed => self.mouse.x as u8,
            0xee => self.mouse.y as u8,
            _ => 0,
        }
    }

    /// The Options card's 8253 (94-97).
    pub fn opt_timer_read(&mut self, port: u8) -> u8 {
        let now = self.sched.now();
        self.opt_timer.read(port - 0x94, now)
    }

    /// Ports 98-9C: the RS232C option, or 0 without it.
    pub fn rs232_read(&mut self, port: u8) -> u8 {
        let now = self.sched.now();
        self.opt_timer.sync(now);
        let time_up = self.opt_timer.out(2);
        self.rs232.as_mut().map_or(0, |o| o.read(port, time_up))
    }

    pub fn rs232_write(&mut self, port: u8, v: u8) {
        if let Some(o) = self.rs232.as_mut() {
            o.write(port, v);
        }
    }

    /// The SIO's interrupt line (RST6.5, E9 bit 2).
    pub fn sio_interrupt(&self) -> bool {
        self.rs232.as_ref().is_some_and(Rs232Option::interrupt)
    }

    /// Move characters between the serial devices and their host ends,
    /// one per character time at the baud rate the guest set, and let the
    /// timers and the printer catch up with emulated time.
    pub fn poll_serial(&mut self) {
        let now = self.sched.now();
        self.timer.sync(now);
        self.opt_timer.sync(now);
        // The printer port: its output goes to the printer and to the console.
        let tty_char_ns = self.timer.char_ns(0).unwrap_or(1_000_000).max(1);
        if !self.tty.tx.is_empty() || now >= self.printer_next {
            self.printer_next = now + tty_char_ns;
            let out = std::mem::take(&mut self.tty.tx);
            self.printer.send(&out);
            self.printer.poll(now);
            if self.tty_echo.len() < 1 << 16 {
                self.tty_echo.extend_from_slice(&out);
            }
            let room = 16usize.saturating_sub(self.tty_in.len());
            self.tty_in.extend(self.printer.receive(room.min(1)));
        }
        if self.tty.rx.is_empty() && now >= self.tty_rx_next {
            if let Some(b) = self.tty_in.pop_front() {
                self.tty.rx.push_back(b);
                self.tty_rx_next = now + tty_char_ns;
            }
        }
        let sio_char_ns = self.opt_timer.char_ns(1);
        if let Some(o) = self.rs232.as_mut() {
            o.poll(now, sio_char_ns);
        }
        self.lsep.poll(now);
    }

    /// The keyboard tone sounding, in Hz.
    pub fn tone(&self) -> Option<f64> {
        self.timer.frequency(1).filter(|&f| self.tone_on && f > 20.0)
    }

    pub fn misc_write(&mut self, port: u8, v: u8) {
        match port {
            0x8c..=0x8f => {
                let now = self.sched.now();
                self.timer.write(port - 0x8c, v, now);
            }
            0xd0 => self.dma_test = v,
            0xe9 => self.misc_clock(v),
            0xea => self.tod.interrupt = false,
            0xed => {
                self.mouse.x = 0;
                self.mouse.y = 0;
            }
            0xef => {
                self.mp_blank = v & 0x08 != 0;
                if v & 0x40 != 0 {
                    self.kbd.next();
                }
                self.tone_on = v & 0x20 != 0;
                if v & 0x10 != 0 {
                    self.kbd.diag_mode();
                }
                if v & 0x04 != 0 {
                    self.tod.set_mode(4);
                }
                if v & 0x02 != 0 {
                    self.tod.set_mode(2);
                }
                if v & 0x01 != 0 {
                    self.tod.set_mode(1);
                }
            }
            _ => {}
        }
    }

    fn misc_clock(&mut self, flags: u8) {
        for bit in 0..8 {
            let m = 1u8 << bit;
            if flags & m == 0 && self.last_clock & m != 0 {
                match m {
                    0x40 => self.mp = 0,
                    0x20 => self.mp = (self.mp + 1) % 10000,
                    0x10 => self.tod.clock(0),
                    0x08 => self.tod.clock(1),
                    0x04 => self.tod.clock(2),
                    0x02 => self.tod.clock(3),
                    0x01 => self.tod.clock(4),
                    _ => {}
                }
            }
        }
        self.last_clock = flags;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> Devices {
        Devices::new(Memory::new(128), vec![0; 0x2000], 0, Ethernet::new(crate::host::net::open_link("none", [0; 6])), TodClock::new(None))
    }

    #[test]
    fn rs232_option_is_fitted_only_with_a_link() {
        let mut d = devices();
        d.rs232_write(0x9a, 0x18);
        assert_eq!(d.rs232_read(0x9a), 0, "no option: the ports read 0");
        d.rs232 = Some(Rs232Option::new(crate::host::serial::Link::None));
        d.rs232_write(0x9a, 0x18); // channel A reset
        d.rs232.as_mut().unwrap().sio.receive(false, 0x41);
        assert_eq!(d.rs232_read(0x9a) & 1, 1, "Rx character available");
        assert_eq!(d.rs232_read(0x98), 0x41);
    }

    /// Domino times async RS232C frames with the misc timer: counter 2 in
    /// mode 0 loaded with 47FEh (its comment says 1840, 1 ms; the value is
    /// 18430, 10 ms at 1.8432 MHz), polled at E9 bit 3, active low.  Were
    /// the bit always "not yet", a frame of received characters would be
    /// passed on only once it filled.
    #[test]
    fn the_misc_timer_reaches_terminal_count() {
        let mut d = devices();
        d.misc_write(0x8f, 0xb0);
        d.misc_write(0x8e, 0xfe);
        d.misc_write(0x8e, 0x47);
        assert_ne!(d.misc_read(0xe9) & 0x08, 0, "counting");
        d.sched.advance(9_990_000);
        assert_ne!(d.misc_read(0xe9) & 0x08, 0, "not yet");
        d.sched.advance(20_000);
        assert_eq!(d.misc_read(0xe9) & 0x08, 0, "timed out");
    }

    /// The draft printer (PSM 6.13) hangs on the IOP's printer port, the
    /// 8251 at 88h/89h that also serves the maintenance TTY: what the guest
    /// writes there goes to the `dce` link, a character printer by default.
    #[test]
    fn what_the_guest_writes_on_the_printer_port_reaches_the_printer_link() {
        let dir = std::env::temp_dir().join(format!("dunnock-8010-draft-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("draft.txt");
        let mut d = devices();
        d.printer = crate::host::serial::Link::open(&format!("file:{}", f.display())).unwrap();
        for &b in b"Draft\r\n" {
            d.tty.write(0x88, b);
        }
        d.poll_serial();
        drop(d);
        assert_eq!(std::fs::read(&f).unwrap(), b"Draft\r\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The TTY's baud rate comes from counter 0 (16x clock); TTYTask sets
    /// 1200 baud with a divisor of 96.
    #[test]
    fn the_tty_runs_at_the_baud_rate_the_guest_set() {
        let mut d = devices();
        d.misc_write(0x8f, 0x36);
        d.misc_write(0x8c, 96);
        d.misc_write(0x8c, 0);
        assert_eq!(d.timer.char_ns(0), Some(8_333_333), "ten bits at 1200 baud");
        d.tty_in.extend(b"ab");
        d.poll_serial();
        assert_eq!(d.tty.rx.pop_front(), Some(b'a'));
        d.sched.advance(8_000_000);
        d.poll_serial();
        assert!(d.tty.rx.is_empty(), "the next character is still on the line");
        d.sched.advance(400_000);
        d.poll_serial();
        assert_eq!(d.tty.rx.pop_front(), Some(b'b'));
    }

    #[test]
    fn the_keyboard_tone_is_counter_one_while_gated_on() {
        let mut d = devices();
        d.misc_write(0x8f, 0x76);
        d.misc_write(0x8d, 0x00);
        d.misc_write(0x8d, 0x04); // 1024: 1800 Hz
        assert_eq!(d.tone(), None, "gated off");
        d.misc_write(0xef, 0x20);
        assert_eq!(d.tone(), Some(1800.0));
    }
}
