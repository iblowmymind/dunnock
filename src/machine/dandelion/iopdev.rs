//! Small IOP-side devices of the 8010: the i8257 DMA controller, the
//! miscellaneous I/O block (maintenance panel, TOD clock, keyboard and mouse
//! latches, alternate-boot switch), the 8253 interval timers, and the 8251
//! USARTs (the printer port, used as the maintenance TTY, and the LSEP's).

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
// 8253 interval timers, clocked at 1.8432 MHz.  The IOP board's (8C-8F):
// counter 0 the TTY USART's baud clock, 1 the keyboard tone, 2 the
// "misc timer" read at E9 bit 3 (Domino SIOSubs.asm times async RS232C
// frames with it, 18430 counts = 10 ms).  The Options card's (94-97):
// counter 0 the LSEP UART's baud clock, 1 the SIO's, 2 the RS366 register's
// TimeUp bit (Domino SysDefs.asm, LSEPTask.asm).

/// The timers' input clock.
pub const PIT_HZ: u64 = 1_843_200;

#[derive(Default)]
pub struct Pit {
    pub chip: crate::machine::daybreak::chips::i8254::I8254,
    /// Emulated time the counters have been advanced to, and the part of an
    /// input clock left over (in ns x PIT_HZ).
    at_ns: u64,
    rem: u64,
}

impl Pit {
    /// Advance the counters to `now` (ns).
    pub fn sync(&mut self, now: u64) {
        if now <= self.at_ns {
            return;
        }
        let scaled = (now - self.at_ns) * PIT_HZ + self.rem;
        self.at_ns = now;
        self.rem = scaled % 1_000_000_000;
        self.chip.tick(u32::try_from(scaled / 1_000_000_000).unwrap_or(u32::MAX));
    }

    /// Port access: `reg` 0-2 a counter, 3 the mode register.
    pub fn read(&mut self, reg: u8, now: u64) -> u8 {
        self.sync(now);
        self.chip.read(reg as usize & 3)
    }
    pub fn write(&mut self, reg: u8, v: u8, now: u64) {
        self.sync(now);
        self.chip.write(reg as usize & 3, v)
    }

    /// Counter `n` as a 16x baud clock: one asynchronous character (ten
    /// bits) in ns, once the counter has been loaded.
    pub fn char_ns(&self, n: usize) -> Option<u64> {
        self.chip.reload(n).map(|d| d as u64 * 16 * 10 * 1_000_000_000 / PIT_HZ)
    }

    /// Counter `n`'s square wave in Hz, once loaded.
    pub fn frequency(&self, n: usize) -> Option<f64> {
        self.chip.reload(n).map(|d| PIT_HZ as f64 / d as f64)
    }

    /// Counter `n` has reached terminal count (mode 0: OUT high).
    pub fn out(&self, n: usize) -> bool {
        self.chip.output(n)
    }
}

// ---------------------------------------------------------------------------
// i8251 USART: the printer port (88/89), used as the maintenance TTY, and the
// LSEP's command/status UART (90/91).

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
