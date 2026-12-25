//! Intel 8237A DMA controller, as far as the 860 uses it: the address and
//! count registers behind their byte flip-flop, the masks, and the terminal
//! count status.  The devices ask for whole blocks with [`I8237::take`].

#[derive(Clone, Copy, Default)]
struct Channel {
    address: u16,
    /// Bytes to go, less one.
    count: u16,
}

pub struct I8237 {
    channels: [Channel; 4],
    masked: u8,
    terminal_count: u8,
    high_byte_next: bool,
}

impl I8237 {
    pub fn new() -> I8237 {
        I8237 { channels: [Channel::default(); 4], masked: 0x0f, terminal_count: 0, high_byte_next: false }
    }

    /// Register `reg` (0-15): the channels' addresses and counts, the status.
    pub fn read(&mut self, reg: u8) -> u8 {
        match reg {
            0..=7 => {
                let channel = self.channels[usize::from(reg / 2)];
                let [low, high] = if reg & 1 == 0 { channel.address } else { channel.count }.to_le_bytes();
                self.high_byte_next = !self.high_byte_next;
                if self.high_byte_next { low } else { high }
            }
            8 => std::mem::take(&mut self.terminal_count),
            _ => 0xff,
        }
    }

    pub fn write(&mut self, reg: u8, v: u8) {
        match reg {
            0..=7 => {
                let channel = &mut self.channels[usize::from(reg / 2)];
                let word = if reg & 1 == 0 { &mut channel.address } else { &mut channel.count };
                let [low, high] = word.to_le_bytes();
                *word = u16::from_le_bytes(if self.high_byte_next { [low, v] } else { [v, high] });
                self.high_byte_next = !self.high_byte_next;
            }
            0x0a => {
                let bit = 1 << (v & 3);
                if v & 4 != 0 {
                    self.masked |= bit;
                } else {
                    self.masked &= !bit;
                }
            }
            0x0c => self.high_byte_next = false,
            0x0d => *self = I8237::new(),
            0x0f => self.masked = v & 0x0f,
            // Command, request and mode: the devices know which way they
            // transfer, and nothing on the 860 uses the other modes.
            _ => {}
        }
    }

    /// The device on `channel` transfers up to `most` bytes at once:
    /// where from, how many, and whether that was all the channel was set
    /// up for.  None while the channel is masked.
    pub fn take(&mut self, channel: usize, most: usize) -> Option<Transfer> {
        let bit = 1 << channel;
        if self.masked & bit != 0 {
            return None;
        }
        let c = &mut self.channels[channel];
        let wanted = usize::from(c.count) + 1;
        let len = wanted.min(most);
        let transfer = Transfer { address: c.address, len, complete: len == wanted };
        c.address = c.address.wrapping_add(len as u16);
        c.count = c.count.wrapping_sub(len as u16);
        if transfer.complete {
            self.terminal_count |= bit;
            self.masked |= bit;
        }
        Some(transfer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub address: u16,
    pub len: usize,
    /// The channel reached its terminal count.
    pub complete: bool,
}
