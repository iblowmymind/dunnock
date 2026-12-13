//! The TMS1000 time-of-day and power controller on the Dolphin's misc board.
//!
//! The protocol is the one EDTMP.mc (EDmicroDiagnostics Rev 1.1) documents:
//!
//! - Once a second the TMS1000 broadcasts a 1000-bit frame on its output
//!   (the processor's TimeOut branch condition), one bit per millisecond: a
//!   start bit (1), 56 data bits of which the last 32 are the selected
//!   register (TimeOfDay, or PowerOnTime or AlarmClockTime when asked), and
//!   943 stop bits (0).
//! - It "sets the output, waits 1 millisecond, then samples the input"
//!   (RS232 output bit 0o20, its SetTime input), so it reads one 56-bit
//!   message per frame: a 16-bit password (hex A1F5), an 8-bit command and
//!   32 bits of data. A message without the password is ignored.
//! - Command bits, most significant first: TimeOfDay _ Data, PowerOnHours _
//!   Data, AlarmClockTime _ Data, Fudge _ Data (low 16 bits), clear the
//!   alarm latch, transmit PowerOnTime, transmit AlarmClockTime, clear the
//!   power-on latch.
//! - TimeOfDay counts seconds whether or not the D0 is powered; PowerOnTime
//!   only while it is. When TimeOfDay reaches AlarmClockTime the TMS1000
//!   turns the D0 on.

const PASSWORD: u16 = 0xa1f5;
const NS_PER_MS: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transmit {
    TimeOfDay,
    PowerOnTime,
    AlarmClockTime,
}

#[derive(Clone, Debug)]
pub struct Tms1000 {
    pub time_of_day: u32,
    pub power_on_time: u32,
    pub alarm_clock_time: u32,
    pub fudge: u16,
    pub alarm_latch: bool,
    transmit: Transmit,
    /// Emulated time (ns) at which the next millisecond slot starts, and
    /// the slot number within the current second (0 is the start bit).
    next_slot_ns: u64,
    slot: u32,
    /// The 56 data bits being sent this second.
    frame: u64,
    /// The message being received, most significant bit first.
    rx: u64,
    /// The output line level for the current slot.
    pub line: bool,
}

impl Default for Tms1000 {
    fn default() -> Self {
        Tms1000 {
            time_of_day: 0,
            power_on_time: 0,
            alarm_clock_time: u32::MAX,
            fudge: 0,
            alarm_latch: false,
            transmit: Transmit::TimeOfDay,
            next_slot_ns: 0,
            slot: 999,
            frame: 0,
            rx: 0,
            line: false,
        }
    }
}

impl Tms1000 {
    /// Advance to emulated time `now_ns`. `input` is the SetTime line
    /// (RS232 output bit 0o20) and `powered` whether the D0 is on. Returns
    /// true when the alarm turns the D0 on.
    #[inline]
    pub fn tick(&mut self, now_ns: u64, input: bool, powered: bool) -> bool {
        let mut wake = false;
        while now_ns >= self.next_slot_ns {
            self.next_slot_ns += NS_PER_MS;
            wake |= self.slot_boundary(input, powered);
        }
        wake
    }

    /// The start of a millisecond slot: sample the input for the previous
    /// bit, then set the output for this one.
    fn slot_boundary(&mut self, input: bool, powered: bool) -> bool {
        let mut wake = false;
        // The input for data bit k is sampled 1 ms after bit k is put out:
        // at the end of slot k.
        if (1..=56).contains(&self.slot) {
            self.rx = (self.rx << 1) | input as u64;
            if self.slot == 56 {
                self.message(self.rx & ((1 << 56) - 1));
            }
        }
        self.slot = (self.slot + 1) % 1000;
        if self.slot == 0 {
            self.time_of_day = self.time_of_day.wrapping_add(1);
            if powered {
                self.power_on_time = self.power_on_time.wrapping_add(1);
            }
            if self.time_of_day == self.alarm_clock_time {
                self.alarm_latch = true;
                wake = !powered;
            }
            let v = match self.transmit {
                Transmit::TimeOfDay => self.time_of_day,
                Transmit::PowerOnTime => self.power_on_time,
                Transmit::AlarmClockTime => self.alarm_clock_time,
            };
            self.frame = v as u64;
            self.rx = 0;
        }
        self.line = match self.slot {
            0 => true,
            1..=56 => (self.frame >> (56 - self.slot)) & 1 != 0,
            _ => false,
        };
        wake
    }

    fn message(&mut self, m: u64) {
        if (m >> 40) as u16 != PASSWORD {
            self.transmit = Transmit::TimeOfDay;
            return;
        }
        let cmd = (m >> 32) as u8;
        let data = m as u32;
        if cmd & 0x80 != 0 {
            self.time_of_day = data;
        }
        if cmd & 0x40 != 0 {
            self.power_on_time = data;
        }
        if cmd & 0x20 != 0 {
            self.alarm_clock_time = data;
        }
        if cmd & 0x10 != 0 {
            self.fudge = data as u16;
        }
        if cmd & 0x08 != 0 {
            self.alarm_latch = false;
        }
        self.transmit = if cmd & 0x04 != 0 {
            Transmit::PowerOnTime
        } else if cmd & 0x02 != 0 {
            Transmit::AlarmClockTime
        } else {
            Transmit::TimeOfDay
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drive the input the way EDTMP's SetTMS does: find the start bit,
    /// wait 0.5 ms, then change the input 1 ms apart.
    fn send(t: &mut Tms1000, now: &mut u64, msg: u64) {
        // Wait for a start bit.
        loop {
            *now += 100_000;
            t.tick(*now, false, true);
            if t.line && t.slot == 0 {
                break;
            }
        }
        let start = *now;
        let mut input = false;
        for k in 1..=56u64 {
            let set_at = start + 500_000 + k * NS_PER_MS;
            while *now < set_at {
                *now += 100_000;
                t.tick(*now, input, true);
            }
            input = (msg >> (56 - k)) & 1 != 0;
        }
        // Finish the second.
        for _ in 0..30 {
            *now += 100_000;
            t.tick(*now, input, true);
        }
    }

    fn sample(t: &mut Tms1000, now: &mut u64) -> u32 {
        loop {
            *now += 100_000;
            t.tick(*now, false, true);
            if t.line && t.slot == 0 {
                break;
            }
        }
        let start = *now;
        let mut v = 0u64;
        for k in 1..=56u64 {
            let at = start + 500_000 + k * NS_PER_MS;
            while *now < at {
                *now += 100_000;
                t.tick(*now, false, true);
            }
            v = (v << 1) | t.line as u64;
        }
        v as u32
    }

    #[test]
    fn set_and_read_time_of_day() {
        let mut t = Tms1000::default();
        let mut now = 0;
        let msg = (PASSWORD as u64) << 40 | 0x80u64 << 32 | 0o12525252525;
        send(&mut t, &mut now, msg);
        assert_eq!(t.time_of_day, 0o12525252525);
        let v = sample(&mut t, &mut now);
        assert!(v.wrapping_sub(0o12525252525) <= 2, "{v:o}");
    }

    #[test]
    fn alarm_turns_power_on() {
        let mut t = Tms1000::default();
        let mut now = 0;
        send(&mut t, &mut now, (PASSWORD as u64) << 40 | 0x20u64 << 32 | 5);
        send(&mut t, &mut now, (PASSWORD as u64) << 40 | 0x80u64 << 32);
        let mut woke = false;
        for _ in 0..10_000 {
            now += 1_000_000;
            woke |= t.tick(now, false, false);
        }
        assert!(woke && t.alarm_latch);
    }

    #[test]
    fn message_without_password_is_ignored() {
        let mut t = Tms1000::default();
        let mut now = 0;
        send(&mut t, &mut now, 0x1234u64 << 40 | 0x80u64 << 32 | 77);
        assert_ne!(t.time_of_day, 77);
    }
}
