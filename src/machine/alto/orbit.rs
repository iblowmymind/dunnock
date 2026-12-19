//! The Alto Orbit printer controller (task 1) and attached TTL ROS adapter /
//! Dover engine, as specified by Xerox PARC's *Orbit Hardware Guide*
//! (`orbitguide-1..3.bravo`), `orbitmc.mu`, `orbit.d`, `orbittest.bravo`, and
//! `SprucePrinDover.bcpl`.
//!
//! Orbit maintains two 16×4096-bit band buffers (A and B), a 16×16-bit ink
//! halftone memory, a 16-bit Read Output Buffer (ROB), character image
//! generation hardware, a ~2 ms dynamic-RAM refresh timer, and a serial
//! command/status interface to the ROS adapter.
//!
//! Task 1 functions:
//! - F1=3   `OrbitBlock`: clear RUN (block task 1 until next `StartIO(4)`).
//! - F1=14B `OrbitDeltaWC`: drive 16-bit Delta Word Count onto BUS.
//! - F1=15B `OrbitDBCWidthRead`: drive `DBC[0..3] | Width-1[4..15]` onto BUS.
//! - F1=16B `OrbitOutputData`: drive ROB onto BUS, reload ROB from output
//!   buffer (clearing that word) and advance output address / switch buffers.
//! - F1=17B `OrbitStatus`: drive status word onto BUS and branch (`NEXT[7]`,
//!   offset 4) if `IACS == 0`.
//! - F2=10B `OrbitDBCWidthSet`: load DBC & Width-1, zero DWC, start character
//!   segment (`IACS = 1`).
//! - F2=11B `OrbitXY`: load X (bits 0..3) and Y (bits 4..15).
//! - F2=12B `OrbitHeight`: load 12-bit two's-complement height and branch
//!   (`NEXT[7]`, offset 4) if refresh is needed.
//! - F2=13B `OrbitFontData`: merge 16-bit font raster word through INK into
//!   the current image band buffer.
//! - F2=14B `OrbitInk`: write INK word for current X.
//! - F2=15B `OrbitControl`: control/reset/FA/ROS status nibble address.
//! - F2=16B `OrbitROSCommand`: send 16-bit command (4-bit opcode + 12-bit arg)
//!   to the ROS adapter.

use super::cpu::CYCLE_NS;
use super::io::T_ORBIT;
use crate::config::Config;
use crate::host::print::raster::{bottom_up_page, PageRun};

/// Refresh timer period: ~2 ms (`orbitguide-2.bravo`, `orbittest.bravo` Test 1).
const REFRESH_CYCLES: u64 = 2_000_000 / CYCLE_NS;

/// Dover scan-line period: ~285 us (~3500 scan-lines/sec at 384 spi / 9.1 ips).
const SCAN_LINE_CYCLES: u64 = 285_000 / CYCLE_NS;

/// A print job ends when no sheet has come for this long (machine time).
const JOB_IDLE_NS: u64 = 5_000_000_000;

/// The most scan lines kept for one page: a VideoGate of 0 gives 16384.
const MAX_PAGE_LINES: usize = 4 * 4096;

/// Default Dover II serial number (>= #400 indicates the scan-line mod).
const DOVER_SERIAL: u16 = 0o401;

/// Band buffer geometry: 2 buffers × 16 scan-lines × 256 16-bit words (4096 bits).
type BandBuffers = [[[u16; 256]; 16]; 2];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PagePhase {
    Idle,
    /// Counting down `PageSyncDelay` scan-lines after CS-5 / TestPageSync
    /// before asserting `SendVideo`.
    Delay(u32),
    /// `SendVideo` asserted; counts scan-lines remaining in `VideoGate` window.
    Video { done: u32, total: u32 },
}

/// TTL ROS adapter + Dover printing engine state (`orbitguide-3.bravo`,
/// `orbit.d`, `SprucePrinDover.bcpl`).
struct RosAdapter {
    loopback: bool,
    last_command: u16,
    bit_scale: u8,
    motor_scale: u8,
    extend_video: bool,
    test_page_sync_n: bool,
    test_page_sync_armed: bool,
    command_local: bool,
    command_beam_on: bool,
    test_mode: bool,
    bit_clock: u16,
    motor_speed: u16,
    line_sync_delay: u16,
    page_sync_delay: u16,
    external_cmd1: u16,
    video_gate: u16,
    buffer_underflow: bool,
    packets_ok: bool,
    line_count: u8,
    send_video: bool,
    count_h: bool,
    phase: PagePhase,
    sheets_queued: u32,
    pages_completed: u64,
}

impl RosAdapter {
    fn new(loopback: bool) -> RosAdapter {
        RosAdapter {
            loopback,
            last_command: 0,
            bit_scale: 0,
            motor_scale: 0,
            extend_video: false,
            test_page_sync_n: true,
            test_page_sync_armed: true,
            command_local: false,
            command_beam_on: false,
            test_mode: false,
            bit_clock: 0,
            motor_speed: 0,
            line_sync_delay: 0,
            page_sync_delay: 0,
            external_cmd1: 0,
            video_gate: 0,
            buffer_underflow: false,
            packets_ok: true,
            line_count: 0,
            send_video: false,
            count_h: false,
            phase: PagePhase::Idle,
            sheets_queued: 0,
            pages_completed: 0,
        }
    }

    fn reset(&mut self) {
        let loopback = self.loopback;
        *self = RosAdapter::new(loopback);
    }

    fn command(&mut self, word: u16) {
        self.last_command = word;
        if self.loopback {
            return;
        }
        let op = (word >> 12) & 0xf;
        let arg = word & 0x0fff;
        match op {
            0 => {
                // Buffer reset
                self.buffer_underflow = false;
                self.packets_ok = true;
            }
            1 => {
                // Set scales and adapter flags (orbitguide-3.bravo, orbit.d)
                self.bit_scale = ((arg >> 9) & 7) as u8;
                self.motor_scale = ((arg >> 6) & 7) as u8;
                self.extend_video = (arg & (1 << 5)) != 0;
                let prev_tps_n = self.test_page_sync_n;
                self.test_page_sync_n = (arg & (1 << 3)) != 0;
                self.command_local = (arg & (1 << 2)) != 0;
                self.command_beam_on = (arg & (1 << 1)) != 0;
                self.test_mode = (arg & 1) != 0;
                if self.test_page_sync_n {
                    self.test_page_sync_armed = true;
                }
                if self.test_mode
                    && !self.test_page_sync_n
                    && (prev_tps_n || self.test_page_sync_armed)
                    && self.phase == PagePhase::Idle
                {
                    self.test_page_sync_armed = false;
                    self.start_page_cycle(false);
                }
            }
            2 => self.bit_clock = arg,
            3 => self.motor_speed = arg,
            4 => self.line_sync_delay = arg,
            5 => self.page_sync_delay = arg,
            6 => {
                // ExternalCommand1: Dover PrintRequest is a 0->1 edge on bit 15.
                let prev_req = self.external_cmd1 & 1;
                self.external_cmd1 = arg;
                if !self.test_mode && prev_req == 0 && (arg & 1) != 0 {
                    self.sheets_queued = self.sheets_queued.saturating_add(1);
                    if self.phase == PagePhase::Idle {
                        self.sheets_queued -= 1;
                        self.start_page_cycle(true);
                    }
                }
            }
            7 => self.video_gate = arg,
            _ => {}
        }
    }

    fn start_page_cycle(&mut self, dover_sheet: bool) {
        // PageSyncDelay is 4096 - delay_lines (`orbitguide-3.bravo`).
        // Give Dover sheets a realistic CS-5 lead-in so fSlot finishes
        // imaging Band 0 before SendVideo rises.
        let delay = (4096u32.saturating_sub(self.page_sync_delay as u32)).max(1);
        let delay = if dover_sheet { delay.max(64) } else { delay };
        self.count_h = false;
        self.send_video = false;
        self.phase = PagePhase::Delay(delay);
    }

    /// Advance one scan-line. Returns true if `SendVideo` is active on this
    /// scan-line and the adapter should fetch a scan-line from Orbit.
    fn tick_scan_line(&mut self) -> bool {
        self.line_count = self.line_count.wrapping_add(1) & 0xf;
        match self.phase {
            PagePhase::Idle => {
                if self.sheets_queued > 0 && !self.test_mode {
                    self.sheets_queued -= 1;
                    self.start_page_cycle(true);
                }
                false
            }
            PagePhase::Delay(rem) => {
                if rem <= 1 {
                    let total = 4 * (4096u32.saturating_sub(self.video_gate as u32));
                    if total == 0 {
                        self.send_video = false;
                        self.phase = PagePhase::Idle;
                        false
                    } else {
                        // This scan-line is the window's first.
                        self.send_video = true;
                        self.phase = PagePhase::Video { done: 1, total };
                        true
                    }
                } else {
                    self.phase = PagePhase::Delay(rem - 1);
                    false
                }
            }
            PagePhase::Video { done, total } => {
                let next_done = done + 1;
                // On Dover, COUNT-H asserts when the sheet passes the fuser
                // switch (around the midpoint of the page) and persists until
                // the next CS-5 (`orbitguide-3.bravo`, `SprucePrinDover.bcpl`).
                if !self.test_mode && next_done >= total / 2 {
                    self.count_h = true;
                }
                if next_done >= total {
                    self.send_video = false;
                    self.pages_completed += 1;
                    self.phase = PagePhase::Idle;
                } else {
                    self.phase = PagePhase::Video { done: next_done, total };
                }
                true
            }
        }
    }

    fn status_word(&self, word: u8) -> u16 {
        if self.loopback {
            // Jumpered adapter cable (`orbittest.bravo` Tests 2 and 3):
            // word 0 = last command, word 1 = complement, words 2..15 = 0.
            return match word {
                0 => self.last_command,
                1 => !self.last_command,
                _ => 0,
            };
        }
        match word {
            0 => {
                let mut w = 0u16;
                if self.send_video {
                    w |= 0x8000; // bit 0: SendVideo
                }
                if self.phase != PagePhase::Idle || self.sheets_queued > 0 {
                    w |= 0x4000; // bit 1: PrintMode
                }
                if self.command_local {
                    w |= 0x2000; // bit 2: Local
                }
                w |= 0x1000; // bit 3: BeamEnable (interlocks closed)
                if self.command_beam_on {
                    w |= 0x0800; // bit 4: StatusBeamOn
                }
                w
            }
            1 => self.last_command,
            2 => ((self.bit_scale as u16 & 7) << 12) | (self.bit_clock & 0x0fff),
            3 => ((self.motor_scale as u16 & 7) << 12) | (self.motor_speed & 0x0fff),
            4 => {
                let mut w = self.line_sync_delay & 0x0fff;
                if self.extend_video {
                    w |= 1 << 13;
                }
                if self.test_page_sync_n {
                    w |= 1 << 12;
                }
                w
            }
            5 => {
                let mut w = self.page_sync_delay & 0x0fff;
                if self.command_local {
                    w |= 1 << 14;
                }
                if self.command_beam_on {
                    w |= 1 << 13;
                }
                if self.test_mode {
                    w |= 1 << 12;
                }
                w
            }
            6 => {
                let mut w = self.external_cmd1 & 0x0fff;
                if self.buffer_underflow {
                    w |= 1 << 13;
                }
                if self.packets_ok {
                    w |= 1 << 12;
                }
                w
            }
            7 => ((self.line_count as u16 & 0xf) << 12) | (self.video_gate & 0x0fff),
            8 => {
                // Dover status word 0: COUNT-H (bit 3), LS4 paper OK (bit 8),
                // LaserOn (bit 11), ReadyTemp fuser warm (bit 13), PTDisorder=0.
                let mut w = 0x0080 | 0x0010 | 0x0004;
                if self.count_h {
                    w |= 0x1000;
                }
                w
            }
            9 => {
                // Dover status word 1: ACMonitor power on (bit 5 = #2000),
                // LS24&LS31 tray in place (bit 13), Malfunction=0.
                0x0404
            }
            11 => DOVER_SERIAL,
            _ => 0,
        }
    }

    fn status_nibble(&self, addr: u8) -> u16 {
        let word = (addr >> 2) & 0xf;
        let nib = addr & 3;
        (self.status_word(word) >> (12 - 4 * nib)) & 0xf
    }
}

pub struct Orbit {
    buf: Box<BandBuffers>,
    ink: [u16; 16],

    // Control & status state
    run: bool,
    goaway: bool,
    refresh: bool,
    iacs: bool,
    incon: bool,
    behind: bool,
    slot_take: bool,
    fa: u8,
    ros_addr: u8,

    // Output readout (ROB + next fetch address in output buffer)
    rob: u16,
    out_x: u8,
    out_yw: u8,

    // Image generation state
    height_neg: u16,
    x: u8,
    y_start: u16,
    y_cur: u16,
    h_rem: u32,
    dbc: u8,
    width_m1: u16,
    dwc: u16,

    // Timers (in Alto microcycles)
    ever_started: bool,
    refresh_due: u64,
    scan_due: u64,
    next_event: u64,

    // Attached ROS adapter / Dover engine
    ros: RosAdapter,

    /// The scan lines of the Dover sheet being imaged (words FA..255 of
    /// each, the first at the bottom of the sheet), and the sheets printed.
    page_lines: Vec<Vec<u16>>,
    pages_seen: u64,
    job: PageRun,

    // Observability counters
    pub buffer_switches: u64,
    pub log: bool,
}

impl Orbit {
    pub fn new(cfg: &Config) -> Orbit {
        let loopback = cfg
            .options
            .get("alto.orbit_loopback")
            .map(|v| v == "true" || v == "1")
            .unwrap_or(false);
        Orbit {
            buf: Box::new([[[0u16; 256]; 16]; 2]),
            ink: [0; 16],
            run: false,
            goaway: false,
            refresh: false,
            iacs: false,
            incon: false,
            behind: false,
            slot_take: false,
            fa: 0,
            ros_addr: 0,
            rob: 0,
            out_x: 0,
            out_yw: 0,
            height_neg: 0,
            x: 0,
            y_start: 0,
            y_cur: 0,
            h_rem: 4096,
            dbc: 0,
            width_m1: 0,
            dwc: 0,
            ever_started: false,
            refresh_due: REFRESH_CYCLES,
            scan_due: SCAN_LINE_CYCLES,
            next_event: SCAN_LINE_CYCLES,
            ros: RosAdapter::new(loopback),
            page_lines: Vec::new(),
            pages_seen: 0,
            job: PageRun::new("Alto Dover printer", JOB_IDLE_NS),
            buffer_switches: 0,
            log: std::env::var_os("ALORBITLOG").is_some(),
        }
    }

    /// Alto hardware reset (boot button or `SIO(#100000)`).
    pub fn reset(&mut self) {
        self.run = false;
        self.orbit_reset(0);
        self.ros.reset();
        self.ever_started = false;
        self.refresh_due = REFRESH_CYCLES;
        self.scan_due = SCAN_LINE_CYCLES;
        self.next_event = SCAN_LINE_CYCLES;
    }

    /// Orbit-internal reset (`OrbitControl` bit 15 = 1).
    fn orbit_reset(&mut self, cycle: u64) {
        self.goaway = false;
        self.refresh = false;
        self.iacs = false;
        self.incon = false;
        self.behind = false;
        self.slot_take = false;
        self.fa = 0;
        self.ros_addr = 0;
        self.rob = 0;
        self.out_x = 0;
        self.out_yw = 0;
        self.dwc = 0;
        self.refresh_due = cycle.saturating_add(REFRESH_CYCLES);
        self.update_next_event();
    }

    fn update_next_event(&mut self) {
        self.next_event = self.refresh_due.min(self.scan_due);
    }

    fn activate(&mut self, cycle: u64) {
        if !self.ever_started {
            self.ever_started = true;
            self.refresh_due = cycle.saturating_add(REFRESH_CYCLES);
            self.scan_due = cycle.saturating_add(SCAN_LINE_CYCLES);
            self.update_next_event();
        }
    }

    /// `StartIO` (`STARTF`, F1=17B in Emulator): bit 13 (`0o4`) wakes Orbit.
    pub fn startf(&mut self, bus: u16, cycle: u64) {
        if bus & 0o4 != 0 {
            if self.log {
                eprintln!("[orbit] startf cyc={cycle}");
            }
            self.activate(cycle);
            self.run = true;
            self.iacs = false;
            self.goaway = false;
        }
    }

    pub fn wakeups(&self) -> u16 {
        if self.run && (!self.goaway || self.refresh) {
            1 << T_ORBIT
        } else {
            0
        }
    }

    pub fn clock(&mut self, cycle: u64) {
        if !self.ever_started || cycle < self.next_event {
            return;
        }
        if cycle >= self.refresh_due {
            self.refresh = true;
            self.refresh_due = cycle.saturating_add(REFRESH_CYCLES);
        }
        if cycle >= self.scan_due {
            self.scan_due = cycle.saturating_add(SCAN_LINE_CYCLES);
            let video = self.ros.tick_scan_line();
            let mut line = Vec::new();
            if video && self.slot_take {
                // Consume one scan-line (`out_yw..=255`) from the output buffer.
                loop {
                    let end_of_line = self.out_yw == 255;
                    line.push(self.next_output_word());
                    self.take_output_word();
                    if end_of_line {
                        break;
                    }
                }
            }
            if video && !self.ros.test_mode && self.page_lines.len() < MAX_PAGE_LINES {
                self.page_lines.push(line);
            }
            if self.ros.pages_completed != self.pages_seen {
                self.pages_seen = self.ros.pages_completed;
                self.finish_page(cycle * CYCLE_NS);
            }
            self.job.poll(cycle * CYCLE_NS, self.ros.phase != PagePhase::Idle || self.ros.sheets_queued > 0);
        }
        self.update_next_event();
    }

    /// The word the next output read takes from the output buffer.
    fn next_output_word(&self) -> u16 {
        self.buf[if self.incon { 0 } else { 1 }][self.out_x as usize][self.out_yw as usize]
    }

    /// The Dover sheet's last scan line has gone: it becomes a page of
    /// the job.  The VideoGate window spans the sheet's 8.5-inch width,
    /// which gives the resolution (350 lines per inch with the Orbit
    /// guide's VideoGate of 3352, section 3.1); scan lines run up the
    /// sheet's 11 inches from the bottom edge (section 1.1).
    fn finish_page(&mut self, now: u64) {
        let lines = std::mem::take(&mut self.page_lines);
        if lines.is_empty() {
            return;
        }
        let dpi = (lines.len() as f32 / 8.5).clamp(72.0, 1200.0);
        let height = (11.0 * dpi).round() as usize;
        self.job.add(bottom_up_page(&lines, lines.len(), height, dpi), now);
    }

    /// Read current ROB, reload ROB from output band buffer (clearing that
    /// word to 0), and advance `(out_x, out_yw)`, switching buffers at the
    /// end of scan-line 15 (`orbitguide-2.bravo` lines 88-110).
    fn take_output_word(&mut self) -> u16 {
        let out = self.rob;
        let out_buf = if self.incon { 0 } else { 1 };
        let x = self.out_x as usize;
        let yw = self.out_yw as usize;
        self.rob = self.buf[out_buf][x][yw];
        self.buf[out_buf][x][yw] = 0;

        if self.out_yw < 255 {
            self.out_yw += 1;
        } else {
            self.out_yw = self.fa;
            if self.out_x < 15 {
                self.out_x += 1;
            } else {
                self.out_x = 0;
                self.incon = !self.incon;
                self.buffer_switches += 1;
                if !self.goaway {
                    self.behind = true;
                }
                self.goaway = false;
            }
        }
        out
    }

    fn status(&self) -> u16 {
        let mut w = self.ros.status_nibble(self.ros_addr);
        if self.behind {
            w |= 0o20; // bit 11: BEHIND
        }
        w |= 0o40; // bit 10: stableROS (1 = stable)
        if self.incon {
            w |= 0o100; // bit 9: INCON
        }
        // bit 8 (0o200): badROS = 0
        w
    }

    /// Value driven onto BUS by task 1 F1 functions 14B..=17B.
    pub fn f1_bus(&self, f1: u8) -> u16 {
        match f1 {
            0o14 => self.dwc,
            0o15 => ((self.dbc as u16) << 12) | (self.width_m1 & 0o7777),
            0o16 => self.rob,
            0o17 => self.status(),
            _ => 0xffff,
        }
    }

    /// Branch modifier (`NEXT[7]` = 4) for `OrbitStatus` (F1=17B) when `IACS == 0`.
    pub fn f1_branch(&self, f1: u8) -> u16 {
        if f1 == 0o17 && !self.iacs {
            4
        } else {
            0
        }
    }

    /// Side effects of task 1 F1 functions.
    pub fn f1(&mut self, f1: u8, cycle: u64) {
        self.activate(cycle);
        match f1 {
            3 => self.run = false, // OrbitBlock
            0o16 => {
                // OrbitOutputData: ROB was already placed on BUS by f1_bus;
                // now reload ROB and advance output addressing.
                self.take_output_word();
            }
            _ => {}
        }
    }

    /// Task 1 F2 functions 10B..=16B. Returns branch modifier (`NEXT[7]` = 4
    /// for `OrbitHeight` when refresh is needed).
    pub fn f2(&mut self, f2: u8, bus: u16, cycle: u64) -> u16 {
        self.activate(cycle);
        match f2 {
            0o10 => {
                // OrbitDBCWidthSet
                self.dbc = ((bus >> 12) & 0xf) as u8;
                self.width_m1 = bus & 0o7777;
                self.dwc = 0;
                self.y_cur = self.y_start;
                self.h_rem = self.char_height();
                self.iacs = true;
                0
            }
            0o11 => {
                // OrbitXY
                self.x = ((bus >> 12) & 0xf) as u8;
                self.y_start = bus & 0o7777;
                0
            }
            0o12 => {
                // OrbitHeight (branches on NEXT[7] if refresh needed)
                self.height_neg = bus & 0o7777;
                if self.refresh { 4 } else { 0 }
            }
            0o13 => {
                // OrbitFontData
                self.font_data(bus);
                0
            }
            0o14 => {
                // OrbitInk
                self.ink[(self.x & 0xf) as usize] = bus;
                0
            }
            0o15 => {
                // OrbitControl
                self.control(bus, cycle);
                0
            }
            0o16 => {
                // OrbitROSCommand
                if self.log {
                    eprintln!("[orbit] roscmd={bus:06o} cyc={cycle}");
                }
                self.ros.command(bus);
                0
            }
            _ => 0,
        }
    }

    fn char_height(&self) -> u32 {
        if self.height_neg == 0 {
            4096
        } else {
            4096 - self.height_neg as u32
        }
    }

    fn control(&mut self, bus: u16, cycle: u64) {
        if bus & 0o1 != 0 {
            self.orbit_reset(cycle);
        }
        if bus & 0o2 != 0 {
            self.refresh = false;
            self.refresh_due = cycle.saturating_add(REFRESH_CYCLES);
            self.update_next_event();
        }
        if bus & 0o4 != 0 {
            self.fa = (bus >> 8) as u8;
        } else if bus & 0o1 == 0 {
            self.ros_addr = ((bus >> 8) & 0x3f) as u8;
        }
        if bus & 0o10 != 0 {
            self.goaway = true;
        }
        if bus & 0o20 != 0 {
            self.behind = false;
        }
        if bus & 0o200 != 0 {
            self.slot_take = (bus & 0o100) != 0;
        }
    }

    fn font_data(&mut self, word: u16) {
        if !self.iacs {
            return;
        }
        let img = if self.incon { 1 } else { 0 };
        let mut b = self.dbc;
        while self.iacs && b < 16 {
            if (word >> (15 - b)) & 1 != 0 {
                let y = (self.y_cur & 0o7777) as usize;
                let x = (self.x & 0xf) as usize;
                let shift = 15 - (y & 15);
                let mask = 1u16 << shift;
                if (self.ink[x] >> shift) & 1 != 0 {
                    self.buf[img][x][y >> 4] |= mask;
                } else {
                    self.buf[img][x][y >> 4] &= !mask;
                }
            }
            b += 1;
            self.y_cur = (self.y_cur + 1) & 0o7777;
            self.h_rem -= 1;
            if self.h_rem == 0 {
                if self.width_m1 == 0 {
                    self.width_m1 = 0o7777;
                    self.iacs = false;
                } else {
                    self.width_m1 -= 1;
                    if self.x == 15 {
                        self.iacs = false;
                    } else {
                        self.x += 1;
                        self.y_cur = self.y_start;
                        self.h_rem = self.char_height();
                    }
                }
            }
        }
        if b == 16 {
            self.dwc = self.dwc.wrapping_add(1);
            self.dbc = 0;
        } else {
            self.dbc = b;
        }
    }

    pub fn pages_completed(&self) -> u64 {
        self.ros.pages_completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_orbit() -> Orbit {
        Orbit::new(&Config::default())
    }

    #[test]
    fn test0_reset_and_status_bits() {
        let mut o = make_orbit();
        o.startf(0o4, 10);
        assert_eq!(o.wakeups(), 1 << T_ORBIT);

        // OrbitControl RESET (bit 15 = 1)
        o.f2(0o15, 0o1, 20);
        let st = o.f1_bus(0o17);
        // badROS=0 (0o200), INCON=0 (0o100), stableROS=1 (0o40), BEHIND=0 (0o20)
        assert_eq!(st & 0o360, 0o40);
        // IACS=0 -> OrbitStatus branches on NEXT[7] (offset 4)
        assert_eq!(o.f1_branch(0o17), 4);

        // OrbitBlock clears wakeup
        o.f1(3, 30);
        assert_eq!(o.wakeups(), 0);
    }

    #[test]
    fn test1_refresh_timer_and_height_branch() {
        let mut o = make_orbit();
        o.startf(0o4, 0);
        o.f2(0o15, 0o2, 100); // CLRFRESH
        assert_eq!(o.f2(0o12, 0, 100), 0); // no refresh yet

        // Advance just under 2 ms
        o.clock(100 + REFRESH_CYCLES - 1);
        assert_eq!(o.f2(0o12, 0, 100 + REFRESH_CYCLES - 1), 0);

        // Cross 2 ms: refresh asserts and wakes task 1 even with GOAWAY set
        o.f2(0o15, 0o10, 100 + REFRESH_CYCLES - 1); // setGOAWAY
        assert_eq!(o.wakeups(), 0);
        o.clock(100 + REFRESH_CYCLES);
        assert_eq!(o.f2(0o12, 0, 100 + REFRESH_CYCLES), 4);
        assert_eq!(o.wakeups(), 1 << T_ORBIT);

        // CLRFRESH clears refresh and drops wakeup while GOAWAY is still set
        o.f2(0o15, 0o2, 100 + REFRESH_CYCLES + 5);
        assert_eq!(o.f2(0o12, 0, 100 + REFRESH_CYCLES + 5), 0);
        assert_eq!(o.wakeups(), 0);
    }

    #[test]
    fn test3_loopback_adapter_cable() {
        let mut cfg = Config::default();
        cfg.options.insert("alto.orbit_loopback".into(), "true".into());
        let mut o = Orbit::new(&cfg);
        let cmd = 0x5a3c;
        o.f2(0o16, cmd, 10);

        let read_ros_word = |o: &mut Orbit, w: u8| -> u16 {
            let mut val = 0u16;
            for nib in 0..4u8 {
                let aux = ((w * 4 + nib) as u16) << 8;
                o.f2(0o15, aux, 20);
                val = (val << 4) | (o.f1_bus(0o17) & 0xf);
            }
            val
        };

        assert_eq!(read_ros_word(&mut o, 0), cmd);
        assert_eq!(read_ros_word(&mut o, 1), !cmd);
        for w in 2..12 {
            assert_eq!(read_ros_word(&mut o, w), 0);
        }
    }

    #[test]
    fn test4_fa_readout_count_and_behind() {
        let mut o = make_orbit();
        for &fa in &[0u8, 0o100, 0o370, 0o377] {
            o.f2(0o15, 0o1, 10); // RESET
            o.f2(0o15, ((fa as u16) << 8) | 0o4, 20); // set FA

            // First switch synchronizes output addressing to FA
            let mut first = 0u32;
            while (o.f1_bus(0o17) & 0o100) == 0 {
                o.f1(0o16, 30);
                first += 1;
                assert!(first <= 4096);
            }
            // Clear BEHIND and count exact words until next buffer switch
            o.f2(0o15, 0o20, 40);
            assert_eq!(o.f1_bus(0o17) & 0o20, 0);

            let mut count = 0u32;
            while (o.f1_bus(0o17) & 0o100) != 0 {
                o.f1(0o16, 50);
                count += 1;
                assert!(count <= 4096);
            }
            assert_eq!(count, (256 - fa as u32) * 16);
            assert_ne!(o.f1_bus(0o17) & 0o20, 0, "BEHIND must set when GOAWAY=0");
        }
    }

    #[test]
    fn test9_and_12_character_imaging_ink_and_dwc() {
        let mut o = make_orbit();
        o.f2(0o15, 0o1, 10); // RESET

        // Fill all 16 INK rows with solid black (-1)
        for x in 0..16u16 {
            o.f2(0o11, x << 12, 20);
            o.f2(0o14, 0xffff, 20);
        }

        // Test 9: DBC/Width round-trip and IACS
        o.f2(0o12, (-10i16 as u16) & 0o7777, 30); // height = 10
        o.f2(0o11, (15 << 12) | 0o100, 30); // x = 15, y = 64
        o.f2(0o10, (7 << 12) | 1, 30); // DBC = 7, width-1 = 1 (width=2, clipped to 1 scanline at x=15)
        assert_eq!(o.f1_bus(0o15), (7 << 12) | 1);
        assert_eq!(o.f1_branch(0o17), 0); // IACS = 1 -> no branch

        // Feed 2 font words (all 1s); 10 bits from bit 7 consumes 9 bits of word 0 and 1 bit of word 1
        o.f2(0o13, 0xffff, 40);
        assert_eq!(o.f1_branch(0o17), 0); // still in character segment (1 bit left)
        o.f2(0o13, 0xffff, 50);
        assert_eq!(o.f1_branch(0o17), 4); // IACS = 0 (hit x=15 edge)

        // Check DeltaWC = (10*1 + 7)/16 = 1, remaining DBC = 1, remaining width-1 = 0
        assert_eq!(o.f1_bus(0o14), 1);
        assert_eq!(o.f1_bus(0o15), 1 << 12);

        // Extra OrbitFontData after IACS=0 (from Alto branch-delay slot) is ignored
        o.f2(0o13, 0xffff, 60);
        assert_eq!(o.f1_bus(0o14), 1);
        assert_eq!(o.f1_bus(0o15), 1 << 12);

        // Verify the 10 bits were written at buffer A, x=15, y=64..74 (word 4: bits 0..9 = 0xffc0)
        assert_eq!(o.buf[0][15][4], 0xffc0);
    }

    #[test]
    fn test13_and_15_ros_adapter_registers_and_video_gate() {
        let mut o = make_orbit();
        let read_ros_word = |o: &mut Orbit, w: u8| -> u16 {
            let mut val = 0u16;
            for nib in 0..4u8 {
                let aux = ((w * 4 + nib) as u16) << 8;
                o.f2(0o15, aux, 10);
                val = (val << 4) | (o.f1_bus(0o17) & 0xf);
            }
            val
        };

        // Program Dover timing registers from orbitguide-3.bravo
        o.f2(0o16, 0x2000 | 3002, 10); // BitClock
        o.f2(0o16, 0x3000 | 1707, 10); // MotorSpeed
        o.f2(0o16, 0x4000 | 4046, 10); // LineSyncDelay
        o.f2(0o16, 0x5000 | 4090, 10); // PageSyncDelay (6 scan-lines)
        o.f2(0o16, 0x7000 | 4064, 10); // VideoGate -> 4*(4096-4064) = 128 scan-lines = 8 buffer switches
        assert_eq!(read_ros_word(&mut o, 2) & 0x0fff, 3002);
        assert_eq!(read_ros_word(&mut o, 3) & 0x0fff, 1707);
        assert_eq!(read_ros_word(&mut o, 4) & 0x0fff, 4046);
        assert_eq!(read_ros_word(&mut o, 5) & 0x0fff, 4090);
        assert_eq!(read_ros_word(&mut o, 7) & 0x0fff, 4064);

        // Enable slotTake and trigger TestMode + TestPageSync (bit 12 = 0, bit 15 = 1)
        o.f2(0o15, 0o300, 20); // ESS=1, SLOTTAKE=1
        o.f2(0o16, 0x1001, 20); // test_mode=1, test_page_sync_n=0

        let mut cyc = 20u64;
        let mut saw_video = false;
        for _ in 0..200 {
            cyc += SCAN_LINE_CYCLES;
            o.clock(cyc);
            let sv = (read_ros_word(&mut o, 0) & 0x8000) != 0;
            if sv {
                saw_video = true;
            } else if saw_video {
                break;
            }
        }
        assert!(saw_video, "SendVideo must assert in TestMode");
        assert_eq!(o.buffer_switches, 8, "128 scan-lines must produce 8 buffer switches");
        assert_eq!(o.pages_completed(), 1);
    }

    #[test]
    fn dover_feed_sheet_roscheck_and_count_h() {
        let mut o = make_orbit();
        let read_ros_word = |o: &mut Orbit, w: u8| -> u16 {
            let mut val = 0u16;
            for nib in 0..4u8 {
                let aux = ((w * 4 + nib) as u16) << 8;
                o.f2(0o15, aux, 10);
                val = (val << 4) | (o.f1_bus(0o17) & 0xf);
            }
            val
        };

        // Spruce ROSCheck invariants (SprucePrinDover.bcpl line 473):
        // (ros9 & #2100) == #2000, (ros8 & #2004) == 4, localMode == 0, serial >= #400.
        assert_eq!(read_ros_word(&mut o, 8) & 0o2004, 0o4);
        assert_eq!(read_ros_word(&mut o, 9) & 0o2100, 0o2000);
        assert_eq!(read_ros_word(&mut o, 0) & 0o20000, 0);
        assert!(read_ros_word(&mut o, 11) >= 0o400);

        // Configure Dover VideoGate for 64 scan-lines (4 bands) and PageSyncDelay = 4090.
        o.f2(0o16, 0x5000 | 4090, 10);
        o.f2(0o16, 0x7000 | 4080, 10);
        o.f2(0o15, 0o300, 10); // ESS=1, SLOTTAKE=1

        // Line count in word 7 bits 0..3 must advance as polygon scans.
        let lc0 = read_ros_word(&mut o, 7) & 0xf000;
        let mut cyc = 10u64 + SCAN_LINE_CYCLES;
        o.clock(cyc);
        assert_ne!(read_ros_word(&mut o, 7) & 0xf000, lc0);

        // FeedASheet: 0->1 then 1->0 on ExternalCommand1 bit 15.
        o.f2(0o16, 0x6001, cyc);
        o.f2(0o16, 0x6000, cyc);

        let mut saw_video = false;
        let mut saw_count_h = false;
        for _ in 0..200 {
            cyc += SCAN_LINE_CYCLES;
            o.clock(cyc);
            let sv = (read_ros_word(&mut o, 0) & 0x8000) != 0;
            let ch = (read_ros_word(&mut o, 8) & 0x1000) != 0;
            if sv {
                saw_video = true;
            }
            if ch {
                saw_count_h = true;
            }
            if saw_video && !sv {
                break;
            }
        }
        assert!(saw_video, "SendVideo must assert after Dover PrintRequest");
        assert!(saw_count_h, "COUNT-H must assert during Dover page cycle");
        assert_eq!(o.buffer_switches, 4);
        assert_eq!(o.pages_completed(), 1);
        // Take the page rather than hand it to the shared print queue.
        assert_eq!(o.job.take().len(), 1);
    }

    /// Orbit used to rasterise every band and drop it: no Spruce page
    /// ever reached the host.
    #[test]
    fn a_dover_sheets_scan_lines_become_a_printed_page() {
        let mut o = make_orbit();
        o.f2(0o16, 0x5000 | 4090, 10); // PageSyncDelay
        o.f2(0o16, 0x7000 | 3352, 10); // VideoGate (Orbit guide 3.1): 2976 scan-lines, 8.5 in at 350 per inch
        o.f2(0o15, 0o300, 10); // ESS=1, SLOTTAKE=1
        // A dot at the bottom of the first scan-line: buffer B (output) x=0, word 0.
        o.buf[1][0][0] = 0x8000;
        let mut cyc = 10;
        o.f2(0o16, 0x6001, cyc); // PrintRequest
        o.f2(0o16, 0x6000, cyc);
        for _ in 0..3200 {
            cyc += SCAN_LINE_CYCLES;
            o.clock(cyc);
        }
        assert_eq!(o.pages_completed(), 1);
        let pages = o.job.take();
        assert_eq!(pages.len(), 1);
        let crate::host::print::Page::Raster { width, height, bits, .. } = &pages[0] else { panic!("a raster page") };
        assert_eq!(*width, 2976, "one dot column per scan-line");
        assert_eq!(*height, 3851, "11 in at 2976 lines per 8.5 in");
        let row = (*width as usize).div_ceil(8);
        assert_eq!(bits.iter().map(|b| b.count_ones()).sum::<u32>(), 1, "one dot");
        assert_eq!(bits[(*height as usize - 1) * row], 0x80, "bottom left");
    }

    #[test]
    fn rob_readout_and_clear_on_read() {
        let mut o = make_orbit();
        o.f2(0o15, 0o1, 10); // RESET (INCON=0: image=A, out=B)
        o.f2(0o11, 0, 10); // x=0, y=0
        o.f2(0o14, 0xffff, 10); // INK[0] = all 1s
        o.f2(0o12, (-16i16 as u16) & 0o7777, 10); // height=16
        o.f2(0o11, 0o7760, 10); // x=0, y=4080 (word 255)
        o.f2(0o10, 0, 10); // DBC=0, width-1=0 (1 scanline)
        o.f2(0o13, 0xa55a, 10); // image 0xa55a into Buffer A[0][255]
        assert_eq!(o.buf[0][0][255], 0xa55a);

        // Set FA=255 and drain Buffer B (16 words per band after sync) to switch to A.
        o.f2(0o15, (255u16 << 8) | 0o4, 20);
        while (o.f1_bus(0o17) & 0o100) == 0 {
            o.f1(0o16, 30);
        }
        // Now INCON=1 (out=A). Next read loads A[0][255] into ROB; read after returns it.
        o.f1(0o16, 40);
        assert_eq!(o.f1_bus(0o16), 0xa55a);
        // Buffer A[0][255] must have been cleared on read.
        assert_eq!(o.buf[0][0][255], 0);
    }
}
