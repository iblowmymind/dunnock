//! Everything in the 8010 apart from the two processors.

use super::disk::ShugartController;
use super::display::Display;
use super::ethernet::Ethernet;
use super::fdc::Fdc;
use super::iopdev::{Beeper, Dma8257, Keyboard, Mouse, TodClock, Usart};
use super::memory::Memory;
use super::Ev;
use crate::sched::Scheduler;
use crate::video::Framebuffer;

pub struct Devices {
    pub sched: Scheduler<Ev>,
    /// CP task wakeup requests, one bit per task.
    pub wake: u8,
    pub mem: Memory,
    pub display: Display,
    pub fb: Framebuffer,
    pub disk: ShugartController,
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
    #[allow(clippy::too_many_arguments)]
    pub fn new(mem: Memory, rom: Vec<u8>, host_id: u64, eth: Ethernet, tod: TodClock) -> Devices {
        let mut d = Devices {
            sched: Scheduler::new(),
            wake: 0,
            mem,
            display: Display::new(),
            fb: Framebuffer::new(super::display::WIDTH, super::display::HEIGHT),
            disk: ShugartController::new(),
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
                    | (self.tty.rx_request() as u8) << 4)
            }
            0xea => !self.kbd.data(),
            0xed => self.mouse.x as u8,
            0xee => self.mouse.y as u8,
            _ => 0,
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
