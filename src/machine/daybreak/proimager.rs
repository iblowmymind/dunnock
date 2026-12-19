//! The Xerox 7650 Pro Imager, the scanner on the SPO's second port ("Inca"
//! and "IIT" in the sources).
//!
//! The host talks to it in packets over the port's control lines: a command
//! byte, a length byte, that many data bytes and an XOR checksum of the
//! bytes before it.  The scanner acknowledges a packet with `FA` and may
//! follow it with a reply packet of the same form whose command byte is the
//! request's with bit 4 set.  It holds the port's Attention line while it
//! has bytes for the host, which strobes them in one at a time.
//!
//! Derived from mesa-archive `APilot/15.0.1/DukeDiagMicrocode/MoonPPO.asm`
//! (the boot diagnostics' soft-reset and Initialize-WS-Communication tests,
//! with the B0 and P1 scanners' packets) and `DoveMicrocode/.../PPOHndlr.asm`
//! (the IOP handler's attention-driven control input), and from the offline
//! Pro Imager diagnostics (bitsavers `Xerox/1186/1186_floppies.zip`,
//! OfflineScannerDiagnosticsConfigDove: IncaDriverImpl, IncaCommandImpl,
//! IncaCommunicationImpl and IncaDiagImpl), which reset, calibrate and loop
//! video back through the scanner's controller.

use std::collections::VecDeque;

/// The scanner's acknowledgement of a well-formed packet.
pub const ACK: u8 = 0xfa;

/// How long the scanner takes to answer a packet, in IOP clocks (8 MHz).
const ANSWER_CLOCKS: u64 = 8_000;

/// The byte that ends the scanner's answer to Initialize-WS-Communication
/// (the P1 scanner's reply in MoonPPO.asm).  It is not one of the states
/// below, so the offline diagnostics go on to ask for the control info.
const IDLE_STATE: u8 = 0x3a;

/// The scanner's state, as its control info reports it (IncaCommandImpl
/// maps 0 to 7 and treats anything else as unknown).  IncaDriverImpl's
/// initialization downloads the firmware in state 1 and starts a scanner in
/// state 3 or 4; state 3 is a scanner whose firmware is running.
const STATE_READY: u8 = 3;

/// How long a reset takes before the scanner reports in, in IOP clocks.
const RESET_CLOCKS: u64 = 80_000;

/// After a hardware reset the diagnostics download the controller's
/// firmware, an Intel 8051 object module (OMF-51), a record at a time: its
/// header (02), its contents (06) and its end (04).  A record is its type, a
/// length (low byte first) and that many bytes, the last of them making the
/// sum of the record's bytes zero.  The host sends each record whole and
/// waits for the scanner's ACK (IncaDriverImpl and IncaCommunicationImpl);
/// the host never sends a command with one of these numbers.
const DOWNLOAD_RECORDS: [u8; 3] = [0x02, 0x04, 0x06];

pub struct ProImager {
    /// The glass, and whatever page the user has put on it.
    pub glass: std::sync::Arc<crate::host::scan::Glass>,
    /// The packet being received from the host.
    packet: Vec<u8>,
    /// Bytes for the host, sent once `answer_in` has run out.
    pending: VecDeque<u8>,
    answer_in: u64,
    /// Bytes waiting for the host to strobe them in; the scanner holds
    /// Attention while there are any.
    control: VecDeque<u8>,
    /// Packets the scanner did not understand, for the log.
    pub unknown: Vec<Vec<u8>>,
    state: u8,
    /// The option flags the scanner reports (none installed).
    options: u8,
    /// The scan window's size (8A) and origin (8B), across and down, in
    /// 1200ths of an inch.
    window: (u32, u32),
    origin: (u32, u32),
    /// The scale (88), in percent across and down.
    scale: (u8, u8),
    /// The video source (11): 0 for the scan head, F0 or FF for the
    /// controller's loopback.
    source: u8,
    /// The loopback image's size (85): lines and pixels per line.
    loopback: (u16, u16),
    /// The tone table (8C): the grey each grey becomes before the video is
    /// cut to a bit a pixel.
    tone: [u8; 256],
    /// Whether the video goes out a bit to a pixel (after an 8C) or as
    /// grey, a byte to a pixel (after an 8E).
    binary: bool,
    /// Video the host has sent since the last line went back, for the
    /// loopback.
    sent: Vec<u8>,
    /// The line of video going to the host, while one is.
    line: Option<VecDeque<u8>>,
    /// Lines ready for the host: the scan head's, or the loopback's as the
    /// host's video comes back through the pipeline.
    lines: VecDeque<Vec<u8>>,
    /// Lines of the current scan the host has still to take.
    scan_lines: u32,
    /// A reset is under way: the scanner reports it done (03) once the
    /// host has asked for the image size.
    resetting: bool,
}

impl Default for ProImager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProImager {
    pub fn new() -> ProImager {
        ProImager { glass: Default::default(), packet: Vec::new(), pending: VecDeque::new(), answer_in: 0, control: VecDeque::new(), unknown: Vec::new(), state: STATE_READY,
            options: 0,
            window: (0, 0),
            origin: (0, 0),
            tone: std::array::from_fn(|g| 0xff - g as u8),
            binary: false,
            scale: (100, 100),
            source: 0,
            loopback: (0, 0),
            sent: Vec::new(),
            line: None,
            lines: VecDeque::new(),
            scan_lines: 0,
            resetting: false,
        }
    }

    /// The reset line: drop whatever is in progress.
    pub fn reset(&mut self) {
        self.packet.clear();
        self.pending.clear();
        self.control.clear();
        self.answer_in = 0;
        self.sent.clear();
        self.line = None;
        self.lines.clear();
        self.scan_lines = 0;
        self.resetting = false;
    }

    /// True while the scanner holds Attention.
    pub fn attention(&self) -> bool {
        !self.control.is_empty()
    }

    /// The next control byte for the host (the board strobing it in).
    pub fn take(&mut self) -> Option<u8> {
        self.control.pop_front()
    }

    /// Video from the host (the board's data output on this port).  The
    /// controller's loopback sends it back as the next line.
    pub fn put_video(&mut self, bytes: &[u8]) {
        self.sent.extend(bytes);
    }

    /// The next byte of the line of video going to the host, while a scan
    /// is under way.  The first byte starts the line.
    pub fn take_video(&mut self) -> Option<u8> {
        if self.line.is_none() {
            if self.scan_lines == 0 {
                return None;
            }
            if self.source != 0 {
                self.loop_back();
            }
            self.line = Some(self.lines.pop_front()?.into());
        }
        self.line.as_mut().and_then(|l| l.pop_front())
    }

    /// Runs the host's video, a loopback line at a time, through the
    /// window, the scale and the tone table.
    fn loop_back(&mut self) {
        let width = match self.loopback.1 as usize {
            0 => self.sent.len(),
            n => n,
        };
        while width > 0 && self.sent.len() >= width {
            let input: Vec<u8> = self.sent.drain(..width).collect();
            let line = self.render(|x| input.get(x as usize).copied());
            self.lines.push_back(line);
        }
    }

    /// One line of the image: the window's pixels across, picked from the
    /// 400 dpi source by the scale, as grey or a bit to a pixel.  `source`
    /// gives the grey (0 black, FF white) of a pixel across the source's
    /// line; outside it the video is white.  A bit is set where the tone
    /// table takes the grey to 80 or above (with the table the scanner
    /// starts with, where the grey is darker than 80: 1 is black).
    fn render(&self, source: impl Fn(u32) -> Option<u8>) -> Vec<u8> {
        let (_, pixels) = self.image_size();
        let x0 = self.origin.0 / 3;
        let grey = |i: u32| source(x0 + i * 100 / self.scale.0.max(1) as u32).unwrap_or(0xff);
        if !self.binary {
            return (0..pixels as u32).map(grey).collect();
        }
        let mut out = vec![0u8; (pixels as usize).div_ceil(8)];
        for i in 0..pixels as u32 {
            if self.tone[grey(i) as usize] >= 0x80 {
                out[i as usize / 8] |= 0x80 >> (i % 8);
            }
        }
        out
    }

    /// True once the host has taken the whole of a line: the scanner's
    /// ScanLineSync, which turns the board off.  After the scan's last line
    /// the scanner reports that the scan is done.
    pub fn end_of_line(&mut self) -> bool {
        if !self.line.as_ref().is_some_and(|l| l.is_empty()) {
            return false;
        }
        self.line = None;
        self.scan_lines -= 1;
        if self.scan_lines == 0 {
            self.answer_in = ANSWER_CLOCKS;
            self.packet(0x03, &[]);
        }
        true
    }

    pub fn tick(&mut self, clocks: u64) {
        if self.pending.is_empty() {
            return;
        }
        if self.answer_in > clocks {
            self.answer_in -= clocks;
        } else {
            self.answer_in = 0;
            self.control.extend(self.pending.drain(..));
        }
    }

    /// A control byte from the host.  Returns a finished packet, for the
    /// log.
    pub fn receive(&mut self, b: u8) -> Option<Vec<u8>> {
        // Between packets the host acknowledges each reply packet with a
        // lone ACK.
        if self.packet.is_empty() && b == ACK {
            return Some(vec![b]);
        }
        self.packet.push(b);
        let download = DOWNLOAD_RECORDS.contains(&self.packet[0]);
        let need = match (download, &self.packet[1..]) {
            (true, &[lo, hi, ..]) => u16::from_le_bytes([lo, hi]) as usize + 3,
            (false, &[n, ..]) => n as usize + 3,
            _ => return None,
        };
        if self.packet.len() < need {
            return None;
        }
        let p = std::mem::take(&mut self.packet);
        if download {
            self.download(&p);
        } else {
            self.command(&p);
        }
        Some(p)
    }

    /// A record of the controller's firmware: acknowledged and dropped, as
    /// the emulated controller needs none.
    fn download(&mut self, p: &[u8]) {
        if p.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0 {
            self.unknown.push(p.to_vec());
            return;
        }
        self.answer_in = ANSWER_CLOCKS;
        self.pending.push_back(ACK);
    }

    fn command(&mut self, p: &[u8]) {
        let (body, sum) = p.split_at(p.len() - 1);
        if body.iter().fold(0, |a, b| a ^ b) != sum[0] {
            self.unknown.push(p.to_vec());
            return;
        }
        let data = &body[2..];
        self.answer_in = ANSWER_CLOCKS;
        self.pending.push_back(ACK);
        match (body[0], data.len()) {
            // Soft reset as the boot diagnostics send it: acknowledged, no
            // reply.
            (0xe1, 0) => {
                self.pending.clear();
                self.control.clear();
                self.pending.push_back(ACK);
            }
            // Reset as the offline diagnostics send it, with the kind of
            // reset in its data.  IncaDriverImpl's reset waits for an 02 and
            // the control info (32), asks for the options (24) and the image
            // size (E3), and then waits for the 03 that ends the reset.
            (0xe1, _) => {
                self.answer_in = RESET_CLOCKS;
                self.packet(0x02, &[]);
                self.control_info();
                self.resetting = true;
            }
            // Initialize-WS-Communication (E0 on the B0 scanner, E2 on the
            // P1): the data comes back followed by the scanner's state.
            (0xe0, _) | (0xe2, 2) => self.packet(body[0] | 0x10, &data.iter().copied().chain([IDLE_STATE]).collect::<Vec<_>>()),
            // The B0 scanner's go-ahead once its firmware is running: it
            // answers with its control info.
            (0xe2, 0) => self.control_info(),
            // Request for control info.
            (0x22, 0) => self.control_info(),
            // Request for faults: a byte of fault flags and four more bytes
            // (IncaCommandImpl reads a 33 with five data bytes).
            (0x23, 0) => self.packet(0x33, &[0; 5]),
            // Request for the installed options: two flag bits and a byte
            // (IncaCommandImpl reads a 34 with two data bytes).
            (0x24, 0) => self.packet(0x34, &[self.options, 0]),
            // Video source.
            (0x11, 1) => self.source = data[0],
            // Loopback image size: lines, then pixels per line.
            (0x85, 4) => self.loopback = (u16::from_be_bytes([data[0], data[1]]), u16::from_be_bytes([data[2], data[3]])),
            // Window size, then window origin, each across and down in
            // 1200ths of an inch.
            (0x8a, 8) => self.window = (u32::from_be_bytes(data[0..4].try_into().unwrap()), u32::from_be_bytes(data[4..8].try_into().unwrap())),
            (0x8b, 8) => self.origin = (u32::from_be_bytes(data[0..4].try_into().unwrap()), u32::from_be_bytes(data[4..8].try_into().unwrap())),
            // Scale across and down, in percent.
            (0x88, 2) => self.scale = (data[0], data[1]),
            // Halftone settings (two bytes, 10 10 in the diagnostics):
            // acknowledged, not modeled.
            (0x89, 2) => {}
            // Sixteen entries of the tone table: the first entry's number
            // (its low nibble F), then the entries.  The video goes out a
            // bit to a pixel.
            (0x8c, 17) => {
                let first = (data[0] & 0xf0) as usize;
                self.tone[first..first + 16].copy_from_slice(&data[1..]);
                self.binary = true;
            }
            // Grey video, a byte to a pixel.
            (0x8e, 0) => self.binary = false,
            // Image size: lines, then pixels per line (IncaDiagImpl checks
            // them against its loopback tables).
            (0xe3, 0) => {
                let (lines, pixels) = self.image_size();
                let mut d = lines.to_be_bytes().to_vec();
                d.extend(pixels.to_be_bytes());
                self.packet(0x38, &d);
                if std::mem::take(&mut self.resetting) {
                    self.packet(0x03, &[]);
                }
            }
            // Scan so many lines.  The scanner answers with the number of
            // lines its video runs behind the host's (IncaDriverImpl sends
            // that many loopback lines ahead), then that it is starting;
            // the lines follow on the video side, each ended by
            // ScanLineSync.
            (0xe4, 2) => {
                self.scan_lines = u16::from_be_bytes([data[0], data[1]]) as u32;
                self.sent.clear();
                self.line = None;
                self.lines = if self.source != 0 { VecDeque::new() } else { self.scan() };
                self.packet(0x39, &[0, 0]);
                self.packet(0x05, &[]);
            }
            _ => self.unknown.push(p.to_vec()),
        }
    }

    /// The size of the image a scan would make: lines and pixels per line.
    /// The scan head reads 400 dots to the inch, 3 of the window's units;
    /// the loopback's video goes through the same window.
    fn image_size(&self) -> (u16, u16) {
        let px = |units: u32, scale: u8| (units / 3 * scale as u32 / 100).min(u16::MAX as u32) as u16;
        (px(self.window.1, self.scale.1), px(self.window.0, self.scale.0))
    }

    /// The scan head's lines: the page on the glass, read at 400 dots to
    /// the inch (the glass keeps it at 300), white where there is none.
    fn scan(&self) -> VecDeque<Vec<u8>> {
        let page = self.glass.page();
        let dpi = crate::host::scan::DPI;
        (0..self.scan_lines)
            .map(|y| {
                let row = self.origin.1 / 3 + y * 100 / self.scale.1.max(1) as u32;
                self.render(|x| {
                    let p = page.as_ref()?;
                    let (px, py) = (x * dpi / 400, row * dpi / 400);
                    (px < p.width && py < p.height).then(|| if p.black(px, py) { 0 } else { 0xff })
                })
            })
            .collect()
    }

    /// The control info: a byte of flags and the scanner's state.
    fn control_info(&mut self) {
        self.packet(0x32, &[0, self.state]);
    }

    /// Queues a packet for the host.
    fn packet(&mut self, cmd: u8, data: &[u8]) {
        let mut pkt = vec![cmd, data.len() as u8];
        pkt.extend(data);
        pkt.push(pkt.iter().fold(0, |a, b| a ^ b));
        self.pending.extend(pkt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(s: &mut ProImager, pkt: &[u8]) -> Vec<u8> {
        for &b in pkt {
            s.receive(b);
        }
        assert!(!s.attention(), "answers take a moment");
        s.tick(ANSWER_CLOCKS);
        std::iter::from_fn(|| s.take()).collect()
    }

    #[test]
    fn the_boot_diagnostics_packets_get_their_replies() {
        let mut s = ProImager::new();
        assert_eq!(answer(&mut s, &[0xe1, 0x00, 0xe1]), [ACK]);
        // B0 scanner: only the first five bytes are compared.
        assert_eq!(answer(&mut s, &[0xe0, 0x02, 0xaa, 0x55, 0x1d])[..5], [0xfa, 0xf0, 0x03, 0xaa, 0x55]);
        // P1 scanner, the whole reply as MoonPPO.asm gives it.
        assert_eq!(answer(&mut s, &[0xe2, 0x02, 0xaa, 0x55, 0x1f]), [0xfa, 0xf2, 0x03, 0xaa, 0x55, 0x3a, 0x34]);
        assert!(!s.attention());
        assert!(s.unknown.is_empty());
    }

    /// A packet from the host, with its checksum.
    fn pkt(cmd: u8, data: &[u8]) -> Vec<u8> {
        let mut p = vec![cmd, data.len() as u8];
        p.extend(data);
        p.push(p.iter().fold(0, |a, b| a ^ b));
        p
    }

    #[test]
    fn a_reset_reports_in_and_ends_once_the_host_has_the_image_size() {
        let mut s = ProImager::new();
        for &b in &pkt(0xe1, &[0x03]) {
            s.receive(b);
        }
        s.tick(ANSWER_CLOCKS);
        assert!(!s.attention(), "a reset takes longer than an answer");
        s.tick(RESET_CLOCKS);
        let got: Vec<u8> = std::iter::from_fn(|| s.take()).collect();
        assert_eq!(got, [ACK, 0x02, 0x00, 0x02, 0x32, 0x02, 0x00, STATE_READY, 0x33]);
        assert_eq!(answer(&mut s, &pkt(0x24, &[])), [ACK, 0x34, 0x02, 0x00, 0x00, 0x36]);
        // No window set: an empty image, then the end of the reset.
        assert_eq!(answer(&mut s, &pkt(0xe3, &[])), [ACK, 0x38, 0x04, 0, 0, 0, 0, 0x3c, 0x03, 0x00, 0x03]);
        // The next image size is only that.
        assert_eq!(answer(&mut s, &pkt(0xe3, &[])), [ACK, 0x38, 0x04, 0, 0, 0, 0, 0x3c]);
        assert!(s.unknown.is_empty());
    }

    #[test]
    fn the_firmware_download_is_acknowledged_a_record_at_a_time() {
        let mut s = ProImager::new();
        // A module header naming the module, a content record of 0x102
        // bytes (its length's high byte set) and the module end.
        let header = [&[0x02, 0x07, 0x00, 0x04][..], b"TEST", &[0x00, 0x00]].concat();
        let mut content = vec![0x06, 0x02, 0x01, 0x00, 0x00, 0x00];
        content.extend(std::iter::repeat_n(0x55, 0xff));
        let end = vec![0x04, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        for mut r in [header, content, end] {
            let n = r.len() - 1;
            r[n] = r[..n].iter().fold(0u8, |a, &b| a.wrapping_sub(b));
            assert_eq!(answer(&mut s, &r), [ACK]);
        }
        // A record that does not add up gets no ACK.
        assert!(answer(&mut s, &[0x04, 0x01, 0x00, 0x01]).is_empty());
        assert_eq!(s.unknown.len(), 1);
        // Packets carry on as before.
        assert_eq!(answer(&mut s, &pkt(0x22, &[])), [ACK, 0x32, 0x02, 0x00, STATE_READY, 0x33]);
    }

    /// Sets up a loopback of `lines` lines of `pixels` pixels, at full
    /// scale from the line's start, and starts the scan.
    fn loopback(s: &mut ProImager, lines: u16, pixels: u16) {
        let units = |n: u16| (n as u32 * 3).to_be_bytes();
        for p in [
            pkt(0x11, &[0xff]),
            pkt(0x85, &[lines.to_be_bytes(), pixels.to_be_bytes()].concat()),
            pkt(0x8a, &[units(pixels), units(lines)].concat()),
            pkt(0x8b, &[0; 8]),
            pkt(0x88, &[100, 100]),
        ] {
            assert_eq!(answer(s, &p), [ACK]);
        }
        assert_eq!(answer(s, &pkt(0xe4, &lines.to_be_bytes())), [ACK, 0x39, 0x02, 0x00, 0x00, 0x3b, 0x05, 0x00, 0x05]);
    }

    fn line(s: &mut ProImager) -> Vec<u8> {
        std::iter::from_fn(|| s.take_video()).collect()
    }

    #[test]
    fn the_loopback_sends_the_host_video_back_a_line_at_a_time() {
        let mut s = ProImager::new();
        loopback(&mut s, 2, 4);
        assert_eq!(s.take_video(), None, "no line until the host has sent one");
        s.put_video(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(line(&mut s), [1, 2, 3, 4]);
        assert!(s.end_of_line());
        assert!(!s.end_of_line(), "the next line has not started");
        s.put_video(&[7, 8]);
        assert_eq!(line(&mut s), [5, 6, 7, 8]);
        assert!(s.end_of_line());
        // The scan is done.
        s.tick(ANSWER_CLOCKS);
        assert_eq!(std::iter::from_fn(|| s.take()).collect::<Vec<_>>(), [0x03, 0x00, 0x03]);
        assert_eq!(s.take_video(), None);
    }

    #[test]
    fn after_a_tone_table_the_video_goes_out_a_bit_to_a_pixel() {
        let mut s = ProImager::new();
        // Entries 00 to 0F: the darkest greys become white.
        assert_eq!(answer(&mut s, &pkt(0x8c, &[[0x0f].as_slice(), &[0x00; 16]].concat())), [ACK]);
        loopback(&mut s, 2, 16);
        // Black (with the table the scanner started with) is 1; the greys
        // the table now takes to white are 0.
        let video = [0x00, 0x05, 0xff, 0x80, 0x7f, 0x10, 0x00, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
        s.put_video(&video);
        assert_eq!(line(&mut s), [0b0000_1100, 0b0000_0000]);
        assert!(s.end_of_line());
        // Grey again.
        assert_eq!(answer(&mut s, &pkt(0x8e, &[])), [ACK]);
        s.put_video(&video);
        assert_eq!(line(&mut s), video);
    }
}
