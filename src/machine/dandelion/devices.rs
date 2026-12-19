//! Everything in the 8010 apart from the two processors.

use super::disk::ShugartController;
use super::display::Display;
use super::ethernet::Ethernet;
use super::fdc::Fdc;
use super::iopdev::{Beeper, Dma8257, Keyboard, Mouse, TodClock, Usart};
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
    pub beeper: Beeper,
    pub tty: Usart,
    /// The RS232C/RS366 communications option: a Z80A-SIO/2 (the 8274
    /// model is register-compatible) at IOP ports 98-9B, and its host link.
    pub sio: crate::machine::daybreak::chips::i8274::I8274,
    pub rs232: crate::host::serial::Link,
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
    pub rs232_next: u64,
    /// The option is fitted (only when a host link is configured; without
    /// it the ports read 0, as on an 8010 without the option).
    pub sio_fitted: bool,
    /// The LSEP's command/status UART (ports 90-92).  No printer engine is
    /// attached: DSR stays low and nothing answers; what the software sends
    /// is logged with DUNNOCK_LSEP_LOG.
    pub lsep: Usart,
    pub lsep_log: bool,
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
            beeper: Beeper::default(),
            tty: Usart::default(),
            sio: Default::default(),
            rs232: crate::host::serial::Link::None,
            printer: crate::host::serial::Link::None,
            tty_echo: Vec::new(),
            printer_next: 0,
            tty_in: VecDeque::new(),
            tty_rx_next: 0,
            rs232_next: 0,
            sio_fitted: false,
            lsep: Usart::unconnected(),
            lsep_log: std::env::var_os("DUNNOCK_LSEP_LOG").is_some(),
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
    }

    pub fn misc_read(&mut self, port: u8) -> u8 {
        match port {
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
                !((self.fdc.interrupt as u8) << 7
                    | (self.kbd.ready() as u8) << 6
                    | (self.tty.tx_request() as u8) << 5
                    | (self.tty.rx_request() as u8) << 4
                    | (self.sio_interrupt() as u8) << 2
                    | (self.lsep.rx_request() as u8) << 1
                    | self.lsep.tx_request() as u8)
            }
            0xea => !self.kbd.data(),
            0xed => self.mouse.x as u8,
            0xee => self.mouse.y as u8,
            _ => 0,
        }
    }

    pub fn lsep_read(&mut self, port: u8) -> u8 {
        // 92 repeats the status register.
        self.lsep.read(if port == 0x92 { 0x91 } else { port })
    }

    pub fn lsep_write(&mut self, port: u8, v: u8) {
        if port > 0x91 {
            return; // 94-97: the LSEP baud/timer counters
        }
        self.lsep.write(port, v);
        if port == 0x90 {
            if self.lsep_log {
                eprintln!("LSEP UART <- {v:02x}");
            }
            self.lsep.tx.clear();
        }
    }

    /// SIO port: 98/99 channel A/B data, 9A/9B channel A/B control.
    fn sio_port(port: u8) -> u16 {
        [0x40, 0x42, 0x44, 0x46][(port - 0x98) as usize]
    }

    pub fn sio_read(&mut self, port: u8) -> u8 {
        if !self.sio_fitted {
            return 0;
        }
        self.sio.read(Self::sio_port(port))
    }

    pub fn sio_write(&mut self, port: u8, v: u8) {
        if self.sio_fitted {
            self.sio.write(Self::sio_port(port), v)
        }
    }

    /// The SIO's interrupt line (RST6.5, E9 bit 2).
    pub fn sio_interrupt(&self) -> bool {
        self.sio_fitted && self.sio.interrupt()
    }

    /// Exchange characters with the host link, about one per millisecond
    /// (a 9600-baud line); RS232C is the SIO's channel A.
    pub fn poll_rs232(&mut self) {
        // The printer port: its output goes to the printer and to the console.
        let now = self.sched.now();
        if !self.tty.tx.is_empty() || now >= self.printer_next {
            self.printer_next = now + 1_000_000;
            let out = std::mem::take(&mut self.tty.tx);
            self.printer.send(&out);
            if self.tty_echo.len() < 1 << 16 {
                self.tty_echo.extend_from_slice(&out);
            }
            let room = 16usize.saturating_sub(self.tty_in.len());
            self.tty_in.extend(self.printer.receive(room.min(1)));
        }
        if self.tty.rx.is_empty() && now >= self.tty_rx_next {
            if let Some(b) = self.tty_in.pop_front() {
                self.tty.rx.push_back(b);
                self.tty_rx_next = now + 1_000_000;
            }
        }
        if !self.sio_fitted {
            return;
        }
        if now < self.rs232_next {
            return;
        }
        self.rs232_next = now + 1_000_000;
        let out = std::mem::take(&mut self.sio.a.output);
        if matches!(self.rs232, crate::host::serial::Link::None) {
            return;
        }
        self.rs232.send(&out);
        if self.sio.rx_pending(false) == 0 {
            if let Some(&b) = self.rs232.receive(1).first() {
                self.sio.receive(false, b);
            }
        }
    }

    pub fn misc_write(&mut self, port: u8, v: u8) {
        match port {
            0x8d => self.beeper.load(v),
            0x8f => {}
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
                self.beeper.enabled = v & 0x20 != 0;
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
mod sio_tests {
    use super::*;

    fn devices() -> Devices {
        Devices::new(Memory::new(128), vec![0; 0x2000], 0, Ethernet::new(crate::host::net::open_link("none", [0; 6])), TodClock::new(None))
    }

    #[test]
    fn rs232_option_is_fitted_only_with_a_link() {
        let mut d = devices();
        d.sio_write(0x9a, 0x18);
        assert_eq!(d.sio_read(0x9a), 0, "no option: the ports read 0");
        d.sio_fitted = true;
        d.sio_write(0x9a, 0x18); // channel A reset
        d.sio_write(0x9a, 0x05);
        d.sio_write(0x9a, 0x68); // Tx enable, 8 bits
        d.sio_write(0x98, b'X');
        assert_eq!(d.sio.a.output, b"X");
        d.sio.receive(false, 0x41);
        assert_eq!(d.sio_read(0x9a) & 1, 1, "Rx character available");
        assert_eq!(d.sio_read(0x98), 0x41);
    }
}
