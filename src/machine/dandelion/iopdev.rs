//! Small IOP-side devices of the 8010: the i8257 DMA controller, the
//! miscellaneous I/O block (maintenance panel, TOD clock, keyboard and mouse
//! latches, alternate-boot switch, beeper timer), and the printer-port USART
//! used as the maintenance TTY.

use std::collections::VecDeque;

// ---------------------------------------------------------------------------
// i8257 DMA controller (as used on the IOP: channel 0 = floppy, 1 = CP).

#[derive(Clone, Copy, Default, Debug)]
pub struct DmaChannel {
    pub enabled: bool,
    pub completed: bool,
    pub addr: u16,
    pub count: i32,
    /// 0 = verify, 1 = write (device -> memory), 2 = read (memory -> device)
    pub kind: u8,
}

#[derive(Default)]
pub struct Dma8257 {
    pub ch: [DmaChannel; 4],
    first: bool,
    rotating: bool,
    tc_stop: bool,
    next_service: usize,
    pub last_channel: usize,
}

impl Dma8257 {
    pub fn reset(&mut self) {
        *self = Dma8257 { first: true, ..Default::default() };
        for c in &mut self.ch {
            c.count = -1;
            c.kind = 3;
        }
    }

    pub fn tc(&self) -> bool {
        self.ch[self.last_channel].count == 0
    }

    pub fn write_port(&mut self, port: u8, v: u8) {
        match port {
            0xa8 => {
                self.first = true;
                for i in 0..4 {
                    self.ch[i].enabled = v & (1 << i) != 0;
                }
                self.rotating = v & 0x10 != 0;
                self.tc_stop = v & 0x40 != 0;
            }
            0xa0..=0xa7 => {
                let ch = ((port - 0xa0) / 2) as usize;
                if port & 1 == 0 {
                    if self.first {
                        self.ch[ch].addr = v as u16;
                    } else {
                        self.ch[ch].addr |= (v as u16) << 8;
                    }
                } else if self.first {
                    self.ch[ch].count = v as i32;
                } else {
                    self.ch[ch].count = (self.ch[ch].count | (((v & 0x3f) as i32) << 8)) + 1;
                    self.ch[ch].kind = v >> 6;
                }
                self.first = !self.first;
            }
            _ => {}
        }
    }

    pub fn read_status(&mut self) -> u8 {
        let mut v = 0;
        for i in 0..4 {
            if self.ch[i].completed {
                v |= 1 << i;
            }
            self.ch[i].completed = false;
        }
        v
    }

    /// Choose the channel to service given each channel's DRQ.
    pub fn select(&mut self, drq: [bool; 4]) -> Option<usize> {
        if !self.rotating {
            (0..4).find(|&i| self.ch[i].enabled && drq[i])
        } else {
            for i in 0..4 {
                let j = (i + self.next_service) % 4;
                if self.ch[j].enabled && drq[j] {
                    self.next_service = j + 1;
                    return Some(j);
                }
            }
            None
        }
    }

    /// Account for one transferred byte; returns true on terminal count.
    pub fn advance(&mut self, ch: usize) -> bool {
        let c = &mut self.ch[ch];
        c.addr = c.addr.wrapping_add(1);
        c.count -= 1;
        self.last_channel = ch;
        if c.count == 0 {
            if self.tc_stop {
                c.enabled = false;
            }
            c.completed = true;
            true
        } else {
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Keyboard and mouse.

#[derive(Default)]
pub struct Keyboard {
    queue: VecDeque<u8>,
    data: u8,
    pub attached: bool,
}

impl Keyboard {
    pub fn new() -> Keyboard {
        Keyboard { queue: VecDeque::new(), data: 0, attached: true }
    }
    pub fn next(&mut self) {
        self.data = self.queue.pop_front().unwrap_or(0);
    }
    pub fn ready(&self) -> bool {
        !self.queue.is_empty()
    }
    pub fn data(&self) -> u8 {
        self.data
    }
    pub fn diag_mode(&mut self) {
        if self.attached {
            // "Return sequence of events should be all characters held down followed by D2, D1."
            self.queue.push_back(0x6f);
            self.queue.push_back(0x10);
        }
    }
    pub fn key(&mut self, code: u8, down: bool) {
        self.queue.push_back(if down { code & 0x7f } else { code | 0x80 });
    }
}

#[derive(Default)]
pub struct Mouse {
    pub x: i32,
    pub y: i32,
    /// bit 2 = left, bit 1 = right, bit 0 = middle
    pub buttons: u8,
}

impl Mouse {
    pub fn moved(&mut self, dx: i32, dy: i32) {
        self.x = (self.x + dx).clamp(-128, 127);
        self.y = (self.y + dy).clamp(-128, 127);
    }
}

// ---------------------------------------------------------------------------
// TOD clock: a 32-bit seconds counter (epoch 1901-01-01) shifted out serially.

pub struct TodClock {
    pub value: u32,
    read_bit: u32,
    pub interrupt: bool,
    pub power_loss: bool,
}

/// Seconds between the Xerox epoch (1901-01-01) and the Unix epoch.
pub const XEROX_EPOCH_OFFSET: u64 = 2_177_452_800;

impl TodClock {
    pub fn new(initial: Option<u32>) -> TodClock {
        TodClock { value: initial.unwrap_or(0), read_bit: 0, interrupt: false, power_loss: initial.is_none() }
    }
    pub fn tick(&mut self) {
        self.interrupt = true;
        self.value = self.value.wrapping_add(1);
    }
    pub fn set_mode(&mut self, mode: u8) {
        match mode {
            0x4 => self.read_bit = 0,
            0x2 => self.value = 0,
            _ => {}
        }
    }
    pub fn read_bit(&self) -> u8 {
        if self.value & (0x8000_0000u32 >> (self.read_bit & 0x1f)) != 0 {
            0x40
        } else {
            0
        }
    }
    pub fn clock(&mut self, which: u8) {
        match which {
            0 => self.read_bit += 1,
            1 => self.value = (self.value & 0xffff_ff00) | (self.value.wrapping_add(1) & 0xff),
            2 => self.value = (self.value & 0xffff_00ff) | (self.value.wrapping_add(0x100) & 0xff00),
            3 => self.value = (self.value & 0xff00_ffff) | (self.value.wrapping_add(0x1_0000) & 0xff_0000),
            _ => self.value = (self.value & 0x00ff_ffff) | (self.value.wrapping_add(0x100_0000) & 0xff00_0000),
        }
        if which != 0 {
            self.power_loss = false;
        }
    }
}

// ---------------------------------------------------------------------------
// Beeper: the 8253 channel 1 period plus the KBTone gate.

#[derive(Default)]
pub struct Beeper {
    lsb: u8,
    load_msb: bool,
    /// Tone frequency in Hz (0 = none programmed).
    pub frequency: f64,
    pub enabled: bool,
}

impl Beeper {
    pub fn load(&mut self, v: u8) {
        if !self.load_msb {
            self.lsb = v;
        } else {
            let period = (((v as u32) << 8) | self.lsb as u32) as f64 / 1.8432; // microseconds
            self.frequency = if period > 0.0 { 1e6 / period } else { 0.0 };
        }
        self.load_msb = !self.load_msb;
    }
}

// ---------------------------------------------------------------------------
// i8251 USART on the printer port, used as the maintenance TTY.

pub struct Usart {
    mode_expected: bool,
    pub rx: VecDeque<u8>,
    pub tx: Vec<u8>,
    rx_enable: bool,
    tx_enable: bool,
    /// DSR: something is connected at the far end.
    pub dsr: bool,
}

impl Default for Usart {
    fn default() -> Self {
        Usart { mode_expected: true, rx: VecDeque::new(), tx: Vec::new(), rx_enable: false, tx_enable: false, dsr: true }
    }
}

impl Usart {
    /// A USART with nothing connected (DSR low).
    pub fn unconnected() -> Usart {
        Usart { dsr: false, ..Usart::default() }
    }

    pub fn tx_request(&self) -> bool {
        self.tx_enable
    }
    pub fn rx_request(&self) -> bool {
        self.rx_enable && !self.rx.is_empty()
    }
    /// Even ports are the data register, odd ones command/status (the
    /// printer USART at 88/89, the LSEP one at 90/91).
    pub fn read(&mut self, port: u8) -> u8 {
        if port & 1 == 0 {
            self.rx.pop_front().unwrap_or(0)
        } else {
            // TxRDY | TxEMPTY | DSR, RxRDY when data waits.
            0x01 | 0x04 | if self.dsr { 0x80 } else { 0 } | if !self.rx.is_empty() { 0x02 } else { 0 }
        }
    }
    pub fn write(&mut self, port: u8, v: u8) {
        if port & 1 == 0 {
            self.tx.push(v);
        } else if self.mode_expected {
            // A mode byte; in synchronous mode sync characters would follow, which we ignore.
            self.mode_expected = false;
        } else {
            self.tx_enable = v & 0x01 != 0;
            self.rx_enable = v & 0x04 != 0;
            if v & 0x40 != 0 {
                self.mode_expected = true;
            }
        }
    }
}
