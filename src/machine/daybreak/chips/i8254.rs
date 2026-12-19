//! Intel 8254 programmable interval timer: the Dove IOP's external timer
//! (counters at 0x20/0x22/0x24, control word at 0x26; IOP-TR Table 2.3).
//!
//! Follows Doovke: control word, LSB/MSB/word access sequencing, the
//! counter-latch and read-back (count + status) commands, and free-running
//! counters started by loading a count.  Counting is simplified exactly as
//! in the reference:
//!
//! * the count is `period - phase`, where `phase` advances by input clocks
//!   modulo the period (a loaded value of 0 means 65536), so every mode is
//!   periodic and BCD is recorded but not honoured;
//! * mode 3 OUT is high for the first `(period+1)/2` clocks of each period;
//! * mode 0 OUT goes high at the first terminal count and stays high; a low
//!   GATE stops the count (the PC option board's diagnostic checks both);
//! * every other mode sets OUT to `count == 0`, which the modular count
//!   never reaches, so OUT reads low after the first tick (mode 2 still
//!   reports an edge per period).  The boot-ROM
//!   timer test only needs mode 3's OUT to toggle via the read-back status.
//!
//! Clocking: Doovke feeds the counters raw IOP clocks one-for-one
//! (`DoveIOPIO.Tick` -> `I8254.Tick(clocks)`).  [`I8254::divisor`] defaults to
//! 1 to match; set it if a documented input frequency turns up.
//!
//! Nothing on the reference board consumes the OUT pins (the Mesa-side
//! 8254 that drives Pilot's timer lives with the CP, not here).  `tick`
//! still reports rising OUT edges so the machine can wire one if needed.

#[derive(Clone, Debug)]
struct Counter {
    count: u32,
    reload: u32,
    phase: u32,
    mode: u8,
    rw: u8,
    bcd: bool,
    output: bool,
    running: bool,
    gate: bool,
    null_count: bool,
    write_msb_next: bool,
    read_msb_next: bool,
    count_latched: bool,
    latched_count: u32,
    status_latched: bool,
    latched_status: u8,
}

impl Counter {
    fn new() -> Counter {
        Counter {
            count: 0,
            reload: 0,
            phase: 0,
            mode: 0,
            rw: 3,
            bcd: false,
            output: false,
            running: false,
            gate: true,
            null_count: false,
            write_msb_next: false,
            read_msb_next: false,
            count_latched: false,
            latched_count: 0,
            status_latched: false,
            latched_status: 0,
        }
    }

    fn period(&self) -> u32 {
        if self.reload == 0 {
            0x10000
        } else {
            self.reload
        }
    }

    fn load(&mut self) {
        self.count = self.period();
        self.phase = 0;
        self.running = true;
        self.null_count = false;
        self.output = self.mode != 0;
    }

    fn status(&self) -> u8 {
        (if self.output { 0x80 } else { 0 })
            | (if self.null_count { 0x40 } else { 0 })
            | (self.rw << 4)
            | (self.mode << 1)
            | self.bcd as u8
    }
}

#[derive(Clone, Debug)]
pub struct I8254 {
    c: [Counter; 3],
    /// Input clocks per IOP clock passed to `tick` (1 = Doovke).
    pub divisor: u32,
    accum: u32,
}

impl Default for I8254 {
    fn default() -> Self {
        Self::new()
    }
}

impl I8254 {
    pub fn new() -> I8254 {
        I8254 { c: [Counter::new(), Counter::new(), Counter::new()], divisor: 1, accum: 0 }
    }

    pub fn reset(&mut self) {
        let d = self.divisor;
        *self = I8254::new();
        self.divisor = d;
    }

    /// Port read: `reg` = (port - 0x20) / 2, i.e. 0..=2 counters, 3 control
    /// (which is write-only and reads as 0x00, the board's undecoded value).
    pub fn read(&mut self, reg: usize) -> u8 {
        if reg < 3 {
            self.read_counter(reg)
        } else {
            0x00
        }
    }

    /// Port write: `reg` as for [`I8254::read`].
    pub fn write(&mut self, reg: usize, v: u8) {
        if reg < 3 {
            self.write_counter(reg, v)
        } else {
            self.write_control(v)
        }
    }

    /// Control word (port 0x26).
    pub fn write_control(&mut self, v: u8) {
        let sc = (v >> 6) & 3;
        if sc == 3 {
            // Read-back: CNT'=0 latches count, STAT'=0 latches status.
            let latch_count = v & 0x20 == 0;
            let latch_status = v & 0x10 == 0;
            for (i, c) in self.c.iter_mut().enumerate() {
                if v & (2 << i) == 0 {
                    continue;
                }
                if latch_status && !c.status_latched {
                    c.status_latched = true;
                    c.latched_status = c.status();
                }
                if latch_count && !c.count_latched {
                    c.count_latched = true;
                    c.latched_count = c.count;
                }
            }
            return;
        }
        let c = &mut self.c[sc as usize];
        let rw = (v >> 4) & 3;
        if rw == 0 {
            // Counter-latch command.
            if !c.count_latched {
                c.count_latched = true;
                c.latched_count = c.count;
            }
        } else {
            c.rw = rw;
            c.mode = (v >> 1) & 7;
            c.bcd = v & 1 != 0;
            c.write_msb_next = false;
            c.read_msb_next = false;
            c.running = false;
            c.null_count = true;
            c.output = c.mode != 0;
        }
    }

    /// Count register write (ports 0x20/0x22/0x24).
    pub fn write_counter(&mut self, n: usize, v: u8) {
        let c = &mut self.c[n];
        let v = v as u32;
        match c.rw {
            1 => {
                c.reload = (c.reload & 0xFF00) | v;
                c.load();
            }
            2 => {
                c.reload = (c.reload & 0x00FF) | (v << 8);
                c.load();
            }
            _ => {
                if !c.write_msb_next {
                    c.reload = (c.reload & 0xFF00) | v;
                    c.write_msb_next = true;
                } else {
                    c.reload = (c.reload & 0x00FF) | (v << 8);
                    c.write_msb_next = false;
                    c.load();
                }
            }
        }
    }

    /// Count register read: latched status, then latched count, else live.
    pub fn read_counter(&mut self, n: usize) -> u8 {
        let c = &mut self.c[n];
        if c.status_latched {
            c.status_latched = false;
            return c.latched_status;
        }
        let val = if c.count_latched { c.latched_count } else { c.count };
        match c.rw {
            1 => {
                c.count_latched = false;
                val as u8
            }
            2 => {
                c.count_latched = false;
                (val >> 8) as u8
            }
            _ => {
                if !c.read_msb_next {
                    c.read_msb_next = true;
                    val as u8
                } else {
                    c.read_msb_next = false;
                    c.count_latched = false;
                    (val >> 8) as u8
                }
            }
        }
    }

    /// Advance by `clocks` IOP clocks.  Returns a bit mask (bit n = counter
    /// n) of counters whose OUT rose during the interval.
    pub fn tick(&mut self, clocks: u32) -> u8 {
        if clocks == 0 {
            return 0;
        }
        let inputs = if self.divisor <= 1 {
            clocks
        } else {
            self.accum += clocks;
            let n = self.accum / self.divisor;
            self.accum %= self.divisor;
            n
        };
        if inputs == 0 {
            return 0;
        }
        let mut edges = 0;
        for (i, c) in self.c.iter_mut().enumerate() {
            if !c.running || (c.mode == 0 && !c.gate) {
                continue;
            }
            let period = c.period();
            let before = c.output;
            let phase = c.phase as u64 + inputs as u64;
            let wrapped = phase >= period as u64;
            c.phase = if wrapped { (phase % period as u64) as u32 } else { phase as u32 };
            c.count = period - c.phase;
            if c.mode == 3 {
                c.output = c.phase < period.div_ceil(2);
                // A wrap restarts the high half; with period >= 2 OUT was low
                // just before it.
                if (wrapped && period >= 2) || (c.output && !before) {
                    edges |= 1 << i;
                }
            } else if c.mode == 0 {
                // OUT goes high at terminal count and stays there.
                if wrapped && !before {
                    c.output = true;
                    edges |= 1 << i;
                }
            } else {
                c.output = c.count == 0;
                if (c.output && !before) || (wrapped && c.mode == 2) {
                    edges |= 1 << i;
                }
            }
        }
        edges
    }

    /// The GATE input of counter `n` (high unless wired otherwise); low
    /// stops a mode 0 count.
    pub fn set_gate(&mut self, n: usize, high: bool) {
        self.c[n].gate = high;
    }

    /// Current OUT pin of counter `n`.
    pub fn output(&self, n: usize) -> bool {
        self.c[n].output
    }

    /// The count loaded into counter `n` (65536 for 0), once one has been.
    pub fn reload(&self, n: usize) -> Option<u32> {
        let c = &self.c[n];
        c.running.then(|| c.period())
    }

    /// Live count of counter `n` (no latch side effects).
    pub fn count(&self, n: usize) -> u32 {
        self.c[n].count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_word(p: &mut I8254, n: usize) -> u16 {
        let lo = p.read(n) as u16;
        let hi = p.read(n) as u16;
        lo | (hi << 8)
    }

    #[test]
    fn mode3_square_wave_and_readback() {
        let mut p = I8254::new();
        p.write(3, 0x36); // counter 0, LSB+MSB, mode 3
        // Read-back status before load: null count, OUT high.
        p.write(3, 0xE2);
        assert_eq!(p.read(0), 0x80 | 0x40 | 0x30 | 0x06);
        p.write(0, 100);
        p.write(0, 0);
        assert!(p.output(0));
        assert_eq!(p.tick(10), 0);
        assert_eq!(p.count(0), 90);
        assert!(p.output(0));
        p.tick(45); // phase 55 >= 50
        assert!(!p.output(0));
        p.write(3, 0xE2);
        assert_eq!(p.read(0) & 0xC0, 0x00, "OUT low, count valid");
        // Wrap: rising edge reported.
        assert_eq!(p.tick(50), 0x01);
        assert!(p.output(0));
        assert_eq!(p.count(0), 95);
        // Several periods in one tick still report an edge.
        assert_eq!(p.tick(1000), 0x01);
    }

    #[test]
    fn mode2_counts_down_and_latches() {
        let mut p = I8254::new();
        p.write(3, 0x74); // counter 1, LSB+MSB, mode 2
        p.write(1, 0x10);
        p.write(1, 0x27); // 10000
        p.tick(1234);
        assert_eq!(p.count(1), 10000 - 1234);
        // Latch, advance, read the latched value.
        p.write(3, 0x40);
        p.tick(100);
        assert_eq!(read_word(&mut p, 1), 10000 - 1234);
        assert_eq!(read_word(&mut p, 1), 10000 - 1334, "latch released");
        // Wraps around modulo the period.
        p.tick(10000);
        assert_eq!(p.count(1), 10000 - 1334);
        // Reference quirk: non-mode-3 OUT is low once counting.
        assert!(!p.output(1));
    }

    #[test]
    fn lsb_only_msb_only_and_zero_reload() {
        let mut p = I8254::new();
        p.write(3, 0x90); // counter 2, LSB only, mode 0
        assert!(!p.output(2));
        p.write(2, 0x20);
        p.tick(0x10);
        assert_eq!(p.read(2), 0x10);
        p.write(3, 0xA0); // MSB only
        p.write(2, 0x00); // MSB-only write keeps the LSB: reload stays 0x0020
        assert_eq!(p.count(2), 0x20);
        let mut q = I8254::new();
        q.write(3, 0x30);
        q.write(0, 0);
        q.write(0, 0);
        assert_eq!(q.count(0), 0x10000);
        q.tick(1);
        assert_eq!(q.count(0), 0xFFFF);
    }

    #[test]
    fn divisor_scales_input() {
        let mut p = I8254::new();
        p.divisor = 4;
        p.write(3, 0x36);
        p.write(0, 100);
        p.write(0, 0);
        p.tick(3);
        assert_eq!(p.count(0), 100);
        p.tick(5);
        assert_eq!(p.count(0), 98);
    }
}
