//! The LSEP (Low-Speed Electronic Printer) controller on the 8010's Options
//! card, and the Raven laser printer behind it: what an 8010 print server
//! prints on.
//!
//! The controller has two halves (Dandelion Hardware Manual, "LSEP"):
//!
//! * a command/status UART, an 8251A at IOP ports 90/91 (92 repeats the
//!   status), clocked by the Options card's 8253 counter 0.  The IOP's
//!   LSEPTask (Domino LSEPTask.asm) sets it to 7 bits, odd parity, 9600
//!   baud, sends the command bytes Mesa leaves in the IO page and posts the
//!   status bytes that come back;
//! * a one-word video buffer the CP fills: the Raven microcode (Raven.mc)
//!   runs as task 1 in click 4, writes PCtl to follow the printer's line
//!   syncs and POData to send each word of a scan line, reading the band
//!   buffers in the display bank.
//!
//! PCtl bits (Raven.mc): 8 ~ClearLineActive (low: no data wakeups until the
//! next line sync), 4 ForceRequest (a wakeup every round), 2 VideoWhite,
//! 1 EnablePrinter (with memory refresh).  The wakeup request is level:
//! printer enabled and (forced, or the line active).  The microcode starts a
//! scan line by clearing LineActive and waiting for the line sync, so it
//! polls the IO page once per line between pages and sends one word per
//! round within a line.  VideoWhite is not modelled (the microcode sets it
//! together with the active area, so it cannot mean what its name says);
//! nor is the tab, the white run between line sync and the first word, so
//! registration is not reproduced.
//!
//! The Raven's commands and status bytes are RavenCodes.mesa's; how it
//! sequences a page is what RavenDriverImpl.mesa waits for: solicit status
//! until standBy or readyToFeed, feed, wait for pageSync, image the page,
//! wait for the last band to empty.  The timings below are this model's,
//! chosen to be comfortably longer than the microcode needs, not measured.
//! A line is one scan across the page's long edge (11 in at 300 dpi), and
//! the lines run across the short edge: "a line goes in portrait mode from
//! bottom to top of page; lines are scanned from left to right across the
//! page" (RavenFace.mesa).

use super::iopdev::Usart;
use crate::host::print::{Job, Page, Paper, MAX_JOB_PAGES};
use std::collections::VecDeque;

/// One scan line of the printer's polygon mirror.
pub const LINE_NS: u64 = 1_000_000;
/// From power-on (or waking) to ready.
const WARM_UP_NS: u64 = 2_000_000_000;
/// From a feed command to the sheet reaching the imaging point.
const FEED_NS: u64 = 300_000_000;
/// From the last line to the sheet in the output tray.
const EXIT_NS: u64 = 1_500_000_000;
/// Between two status bytes: LSEPTask reports a status that comes before
/// Mesa has taken the last one as an overrun.
const STATUS_GAP_NS: u64 = 20_000_000;
/// A job ends when no page has come for this long (machine time).
const JOB_IDLE_NS: u64 = 5_000_000_000;

/// Scan lines in a page (8.5 in) and dots in a line (11 in), at 300 dpi.
pub const PAGE_LINES: usize = 2550;
const LINE_DOTS: usize = 3300;
/// The most words a line holds: one 256-word page of a band.
const LINE_WORDS: usize = 256;

/// PCtl bits.
const ENABLE_PRINTER: u16 = 0x1;
const FORCE_REQUEST: u16 = 0x4;
const NOT_CLEAR_LINE_ACTIVE: u16 = 0x8;

/// Raven commands (RavenCodes.mesa PrinterCommand).
mod command {
    pub const SOLICIT_STATUS: u8 = 0x20;
    pub const BEEP_SHORT: u8 = 0x21;
    pub const BEEP_LONG: u8 = 0x22;
    pub const DISPLAY_F: u8 = 0x2f;
    pub const DISPLAY_BLANK: u8 = 0x3f;
    pub const FEED: u8 = 0x40;
    pub const FEED_OFFSET: u8 = 0x41;
    pub const FEED_TOP: u8 = 0x50;
    pub const FEED_TOP_OFFSET: u8 = 0x51;
    pub const SOLICIT_PAPER_SIZE: u8 = 0x54;
    pub const GO_TO_SLEEP: u8 = 0x5a;
}

/// Raven status bytes (RavenCodes.mesa PrinterStatus).
mod status {
    pub const WARMING: u8 = 0x40;
    pub const STAND_BY: u8 = 0x41;
    pub const FEEDING: u8 = 0x4a;
    pub const READY_TO_FEED: u8 = 0x4b;
    pub const DISPLAY_ACKNOWLEDGE: u8 = 0x4c;
    pub const UNRECOGNIZED_COMMAND: u8 = 0x4e;
    pub const ILLEGAL_SEQUENCE: u8 = 0x4f;
    pub const PAGE_SYNC: u8 = 0x52;
    pub const PAGE_AT_OUTPUT_TRAY: u8 = 0x53;
    pub const ABOUT_TO_DOZE_OFF: u8 = 0x59;
    /// Letter paper in both trays.
    pub const PAPER_SMALL_SMALL: u8 = 0x60;
}

/// What the print engine is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Fuser and scanner off; a solicit-status command wakes it.
    Asleep,
    Warming { ready_at: u64 },
    StandBy,
    /// A sheet is on its way to the imaging point.
    Feeding { sync_at: u64 },
    /// The sheet is passing the drum: `line` line syncs since page sync.
    Imaging { line: usize },
}

/// The Raven: its engine, the replies on their way to the UART, the page
/// being imaged and the job it belongs to.
pub struct Raven {
    pub engine: Engine,
    /// The character on the front-panel display.
    pub panel: char,
    replies: VecDeque<(u64, u8)>,
    next_reply_ns: u64,
    next_line_ns: u64,
    /// Sheets on their way to the output tray, by arrival time.
    exits: VecDeque<u64>,
    /// Scan lines of the page under way.
    page: Vec<Vec<u16>>,
    job: Vec<Page>,
    last_page_ns: u64,
}

impl Raven {
    fn new(now: u64) -> Raven {
        Raven {
            engine: Engine::Warming { ready_at: now + WARM_UP_NS },
            panel: ' ',
            replies: VecDeque::new(),
            next_reply_ns: 0,
            next_line_ns: now + LINE_NS,
            exits: VecDeque::new(),
            page: Vec::new(),
            job: Vec::new(),
            last_page_ns: 0,
        }
    }

    fn reply(&mut self, at: u64, status: u8) {
        if self.replies.len() < 16 {
            self.replies.push_back((at, status));
        }
    }

    /// The status a solicit-status command gets.
    fn current_status(&self) -> u8 {
        match self.engine {
            Engine::Asleep => status::ABOUT_TO_DOZE_OFF,
            Engine::Warming { .. } => status::WARMING,
            Engine::StandBy => status::STAND_BY,
            Engine::Feeding { .. } | Engine::Imaging { .. } => status::FEEDING,
        }
    }

    fn command(&mut self, c: u8, now: u64) {
        let at = now + 2 * LINE_NS;
        match c {
            command::SOLICIT_STATUS => {
                if self.engine == Engine::Asleep {
                    self.engine = Engine::Warming { ready_at: now + WARM_UP_NS };
                    self.next_line_ns = now + LINE_NS;
                }
                self.reply(at, self.current_status());
            }
            // What a beep answers is not documented; nothing, here.
            command::BEEP_SHORT | command::BEEP_LONG => {}
            command::DISPLAY_F..=command::DISPLAY_BLANK => {
                self.panel = match c {
                    command::DISPLAY_F => 'F',
                    0x30..=0x39 => (c - 0x30 + b'0') as char,
                    0x3a => 'A',
                    0x3b => 'L',
                    0x3c => 'C',
                    0x3d => 'd',
                    0x3e => 'E',
                    _ => ' ',
                };
                self.reply(at, status::DISPLAY_ACKNOWLEDGE);
            }
            command::FEED | command::FEED_OFFSET | command::FEED_TOP | command::FEED_TOP_OFFSET => {
                if self.engine == Engine::StandBy {
                    self.engine = Engine::Feeding { sync_at: now + FEED_NS };
                } else {
                    self.reply(at, status::ILLEGAL_SEQUENCE);
                }
            }
            command::SOLICIT_PAPER_SIZE => self.reply(at, status::PAPER_SMALL_SMALL),
            command::GO_TO_SLEEP => {
                self.engine = Engine::Asleep;
                self.reply(at, status::ABOUT_TO_DOZE_OFF);
            }
            _ => self.reply(at, status::UNRECOGNIZED_COMMAND),
        }
    }

    /// The page has passed the drum: it becomes a page of the job.
    fn finish_page(&mut self, now: u64) {
        let lines = std::mem::take(&mut self.page);
        let row_bytes = PAGE_LINES.div_ceil(8);
        let mut bits = vec![0u8; row_bytes * LINE_DOTS];
        for (x, line) in lines.iter().enumerate().take(PAGE_LINES) {
            for (w, &word) in line.iter().enumerate() {
                for b in 0..16 {
                    let dot = w * 16 + b;
                    if dot >= LINE_DOTS {
                        break;
                    }
                    if word & (0x8000 >> b) != 0 {
                        let y = LINE_DOTS - 1 - dot;
                        bits[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
        }
        self.job.push(Page::Raster { width: PAGE_LINES as u32, height: LINE_DOTS as u32, dpi: 300.0, bits });
        self.last_page_ns = now;
        if self.job.len() >= MAX_JOB_PAGES {
            self.submit();
        }
        self.exits.push_back(now + EXIT_NS);
    }

    /// Hand the pages printed so far to the host as one job.
    fn submit(&mut self) {
        let pages = std::mem::take(&mut self.job);
        crate::host::print::submit(Job { title: "8010 laser printer".into(), paper: Paper::LETTER, pages });
    }

    /// A line sync: the video's line ends and the next begins.
    fn line_sync(&mut self, video: &mut Video, now: u64) {
        let line = std::mem::take(&mut video.line);
        video.line_active = true;
        if let Engine::Imaging { line: n } = self.engine {
            if n > 0 {
                self.page.push(line);
            }
            if n == PAGE_LINES {
                self.finish_page(now);
                self.engine = Engine::StandBy;
                self.reply(now, status::READY_TO_FEED);
            } else {
                self.engine = Engine::Imaging { line: n + 1 };
            }
        }
    }

    fn poll(&mut self, video: &mut Video, uart: &mut Usart, now: u64) {
        for c in std::mem::take(&mut uart.tx) {
            self.command(c & 0x7f, now);
        }
        match self.engine {
            Engine::Warming { ready_at } if now >= ready_at => {
                self.engine = Engine::StandBy;
                self.reply(now, status::STAND_BY);
            }
            Engine::Feeding { sync_at } if now >= sync_at => {
                self.engine = Engine::Imaging { line: 0 };
                self.reply(now, status::PAGE_SYNC);
            }
            _ => {}
        }
        if self.engine == Engine::Asleep {
            self.next_line_ns = now + LINE_NS;
        } else {
            if now > self.next_line_ns + 16 * LINE_NS {
                self.next_line_ns = now;
            }
            while now >= self.next_line_ns {
                self.next_line_ns += LINE_NS;
                self.line_sync(video, now);
            }
        }
        while self.exits.front().is_some_and(|&t| now >= t) {
            self.exits.pop_front();
            self.reply(now, status::PAGE_AT_OUTPUT_TRAY);
        }
        if uart.rx.is_empty() && now >= self.next_reply_ns && self.replies.front().is_some_and(|&(at, _)| now >= at) {
            if let Some((_, s)) = self.replies.pop_front() {
                uart.rx.push_back(s);
                self.next_reply_ns = now + STATUS_GAP_NS;
            }
        }
        if !self.job.is_empty() && self.exits.is_empty() && now >= self.last_page_ns + JOB_IDLE_NS {
            self.submit();
        }
    }

    fn describe(&self) -> String {
        let state = match self.engine {
            Engine::Asleep => "asleep",
            Engine::Warming { .. } => "warming up",
            Engine::StandBy => "ready",
            Engine::Feeding { .. } | Engine::Imaging { .. } => "printing",
        };
        if self.panel == ' ' {
            state.to_string()
        } else {
            format!("{state}, panel {}", self.panel)
        }
    }
}

impl Drop for Raven {
    /// Pages printed and not yet handed over go out as the machine goes.
    fn drop(&mut self) {
        if !self.job.is_empty() {
            self.submit();
        }
    }
}

/// The video half: PCtl, the line-active flip-flop and the line being sent.
#[derive(Default)]
pub struct Video {
    pctl: u16,
    line_active: bool,
    line: Vec<u16>,
}

/// The LSEP, with or without a printer on it.
pub struct Lsep {
    pub uart: Usart,
    pub video: Video,
    /// The printer; `None` when no printer is attached (DSR low, nothing
    /// answers, no wakeups).
    pub raven: Option<Raven>,
    /// DUNNOCK_LSEP_LOG: print the command bytes sent.
    log: bool,
}

impl Lsep {
    /// No printer attached.
    pub fn unconnected() -> Lsep {
        Lsep { uart: Usart::unconnected(), video: Video::default(), raven: None, log: std::env::var_os("DUNNOCK_LSEP_LOG").is_some() }
    }

    /// A Raven attached, powered on at `now`.
    pub fn with_printer(now: u64) -> Lsep {
        Lsep { uart: Usart::default(), raven: Some(Raven::new(now)), ..Lsep::unconnected() }
    }

    /// Ports 90-92 (92 repeats the status register).
    pub fn read(&mut self, port: u8) -> u8 {
        self.uart.read(if port == 0x92 { 0x91 } else { port })
    }

    pub fn write(&mut self, port: u8, v: u8) {
        self.uart.write(port, v);
        if port == 0x90 {
            if self.log {
                eprintln!("LSEP UART <- {v:02x}");
            }
            if self.raven.is_none() {
                self.uart.tx.clear();
            }
        }
    }

    /// The machine was reset: the controller's video side starts idle (the
    /// printer is a machine of its own and keeps its state).
    pub fn reset(&mut self) {
        self.video = Video::default();
    }

    /// PCtl, from the CP.
    pub fn set_pctl(&mut self, v: u16) {
        self.video.pctl = v;
        if v & NOT_CLEAR_LINE_ACTIVE == 0 {
            self.video.line_active = false;
        }
    }

    /// POData, from the CP: the next word of the scan line.
    pub fn podata(&mut self, v: u16) {
        if self.raven.is_some() && self.video.line.len() < LINE_WORDS {
            self.video.line.push(v);
        }
    }

    /// The LSEP's wakeup request for task 1 (sampled in click 4).
    pub fn request(&self) -> bool {
        self.raven.is_some() && self.video.pctl & ENABLE_PRINTER != 0 && (self.video.pctl & FORCE_REQUEST != 0 || self.video.line_active)
    }

    /// Advance the printer to `now`.
    pub fn poll(&mut self, now: u64) {
        if let Some(r) = self.raven.as_mut() {
            r.poll(&mut self.video, &mut self.uart, now);
        }
    }

    /// The printer's state, for the status line.
    pub fn describe(&self) -> Option<String> {
        self.raven.as_ref().map(Raven::describe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the printer for `ns`, a millisecond at a time.
    fn run(l: &mut Lsep, now: &mut u64, ns: u64) {
        let end = *now + ns;
        while *now < end {
            *now += 1_000_000;
            l.poll(*now);
        }
    }

    /// The next status byte, as LSEPTask reads it.
    fn next_status(l: &mut Lsep, now: &mut u64) -> u8 {
        for _ in 0..10_000 {
            if l.read(0x91) & 0x02 != 0 {
                return l.read(0x90);
            }
            run(l, now, 1_000_000);
        }
        panic!("no status came");
    }

    fn send(l: &mut Lsep, c: u8) {
        l.write(0x90, c | 0x80);
    }

    #[test]
    fn without_a_printer_nothing_answers_and_nothing_wakes_the_cp() {
        let mut l = Lsep::unconnected();
        assert_eq!(l.read(0x91) & 0x80, 0, "DSR low");
        l.set_pctl(ENABLE_PRINTER | FORCE_REQUEST);
        assert!(!l.request());
        send(&mut l, command::SOLICIT_STATUS);
        l.poll(1_000_000_000);
        assert_eq!(l.read(0x91) & 0x02, 0);
    }

    #[test]
    fn the_raven_warms_up_then_answers_status_display_and_paper_size() {
        let (mut l, mut now) = (Lsep::with_printer(0), 0);
        l.write(0x91, 0x5a);
        l.write(0x91, 0x27);
        send(&mut l, command::SOLICIT_STATUS);
        assert_eq!(next_status(&mut l, &mut now), status::WARMING);
        assert_eq!(next_status(&mut l, &mut now), status::STAND_BY, "unsolicited, once warm");
        send(&mut l, 0x3b);
        assert_eq!(next_status(&mut l, &mut now), status::DISPLAY_ACKNOWLEDGE);
        assert_eq!(l.describe().unwrap(), "ready, panel L");
        send(&mut l, command::SOLICIT_PAPER_SIZE);
        assert_eq!(next_status(&mut l, &mut now), status::PAPER_SMALL_SMALL);
        send(&mut l, 0x7c);
        assert_eq!(next_status(&mut l, &mut now), status::UNRECOGNIZED_COMMAND);
        send(&mut l, command::GO_TO_SLEEP);
        assert_eq!(next_status(&mut l, &mut now), status::ABOUT_TO_DOZE_OFF);
        send(&mut l, command::FEED);
        assert_eq!(next_status(&mut l, &mut now), status::ILLEGAL_SEQUENCE, "no feeding while asleep");
    }

    /// Line syncs set LineActive, which requests task 1; clearing it with
    /// PCtl stops the requests until the next line sync.
    #[test]
    fn line_syncs_pace_the_wakeup_request() {
        let (mut l, mut now) = (Lsep::with_printer(0), 0);
        l.set_pctl(ENABLE_PRINTER);
        assert!(!l.request());
        run(&mut l, &mut now, LINE_NS);
        assert!(l.request(), "a line sync came");
        l.set_pctl(ENABLE_PRINTER);
        assert!(!l.request(), "cleared until the next one");
        l.set_pctl(ENABLE_PRINTER | NOT_CLEAR_LINE_ACTIVE | FORCE_REQUEST);
        assert!(l.request(), "forced");
        l.set_pctl(0);
        assert!(!l.request(), "printer disabled");
    }

    /// A page as RavenDriverImpl prints it: feed, page sync, one scan line
    /// of words per line sync, ready to feed again, the sheet in the tray,
    /// and a job of one page once the printer has been idle.
    #[test]
    fn a_fed_page_is_imaged_line_by_line_and_printed() {
        let (mut l, mut now) = (Lsep::with_printer(0), 0);
        while next_status(&mut l, &mut now) != status::STAND_BY {}
        send(&mut l, command::FEED);
        assert_eq!(next_status(&mut l, &mut now), status::PAGE_SYNC);
        l.set_pctl(ENABLE_PRINTER);
        let mut lines = 0;
        while matches!(l.raven.as_ref().unwrap().engine, Engine::Imaging { .. }) {
            // The microcode: wait for the line sync, send the line, clear.
            if l.video.line_active {
                l.set_pctl(ENABLE_PRINTER | NOT_CLEAR_LINE_ACTIVE);
                // The first line's first word: a dot at the bottom.
                l.podata(if lines == 0 { 0x8000 } else { 0 });
                l.set_pctl(ENABLE_PRINTER);
                lines += 1;
            }
            run(&mut l, &mut now, LINE_NS);
        }
        assert!(lines > PAGE_LINES - 50, "{lines} lines sent");
        assert_eq!(next_status(&mut l, &mut now), status::READY_TO_FEED);
        assert_eq!(next_status(&mut l, &mut now), status::PAGE_AT_OUTPUT_TRAY);
        let raven = l.raven.as_mut().unwrap();
        let Page::Raster { width, height, bits, .. } = raven.job[0].clone() else { panic!("a raster page") };
        assert_eq!((width, height), (PAGE_LINES as u32, LINE_DOTS as u32));
        let row = PAGE_LINES.div_ceil(8);
        assert_eq!(bits.iter().filter(|&&b| b != 0).count(), 1, "one dot");
        assert!(bits[(LINE_DOTS - 1) * row..].iter().any(|&b| b != 0), "on the bottom row");
        // Take the job rather than let it go to the Desktop.
        raven.job.clear();
    }

    #[test]
    fn a_guest_cannot_grow_a_scan_line_past_a_band_page() {
        let mut l = Lsep::with_printer(0);
        for _ in 0..10_000 {
            l.podata(0xffff);
        }
        assert_eq!(l.video.line.len(), LINE_WORDS);
    }
}
