//! A character printer (draft, daisy-wheel or dot-matrix) on a serial or
//! parallel port. It lays the byte stream out on pages and hands the job to
//! the print pipeline when the guest has been quiet for a while.
//!
//! Understood: CR, LF, FF (new page), BS (overstrike: the later character
//! wins unless it is a space or an underscore), HT (every 8 columns) and
//! two-byte ESC sequences, which are skipped (Diablo and Epson both use them
//! for pitch, spacing and emphasis).

use super::{Job, Page, Paper};

pub struct TextPrinter {
    name: String,
    pub paper: Paper,
    pub cpi: f32,
    pub lpi: f32,
    /// Ends the job when the guest goes quiet.
    pub quiet: super::Quiet,
    pages: Vec<Page>,
    lines: Vec<Vec<char>>,
    row: usize,
    col: usize,
    escape: bool,
}

impl TextPrinter {
    pub fn new(name: &str, paper: Paper) -> TextPrinter {
        TextPrinter {
            name: name.to_string(),
            paper,
            cpi: 10.0,
            lpi: 6.0,
            quiet: super::Quiet::default(),
            pages: Vec::new(),
            lines: Vec::new(),
            row: 0,
            col: 0,
            escape: false,
        }
    }

    fn lines_per_page(&self) -> usize {
        ((self.paper.height / 72.0) * self.lpi).floor().max(1.0) as usize
    }

    fn columns(&self) -> usize {
        (((self.paper.width - 36.0) / 72.0) * self.cpi).floor().max(1.0) as usize
    }

    fn end_page(&mut self) {
        let lines: Vec<String> = self.lines.drain(..).map(|l| l.into_iter().collect::<String>().trim_end().to_string()).collect();
        self.pages.push(Page::Text { lines, cpi: self.cpi, lpi: self.lpi });
        self.row = 0;
        self.col = 0;
    }

    fn put(&mut self, c: char) {
        if self.col >= self.columns() {
            self.newline();
        }
        while self.lines.len() <= self.row {
            self.lines.push(Vec::new());
        }
        let line = &mut self.lines[self.row];
        while line.len() <= self.col {
            line.push(' ');
        }
        if line[self.col] == ' ' || (c != ' ' && c != '_') {
            line[self.col] = c;
        }
        self.col += 1;
    }

    fn newline(&mut self) {
        self.row += 1;
        self.col = 0;
        if self.row >= self.lines_per_page() {
            self.end_page();
        }
    }

    /// Bytes from the host.
    pub fn write(&mut self, data: &[u8]) {
        for &b in data {
            if self.escape {
                self.escape = false;
                continue;
            }
            match b {
                0x1b => self.escape = true,
                b'\r' => self.col = 0,
                b'\n' | 0x0b => self.newline(),
                0x0c => {
                    while self.lines.len() < self.row {
                        self.lines.push(Vec::new());
                    }
                    self.end_page();
                }
                0x08 => self.col = self.col.saturating_sub(1),
                b'\t' => {
                    // To the next stop, or the line's end if that is nearer:
                    // a stop past the last column is never reached, and
                    // looking for it filled page after page.
                    if self.col >= self.columns() {
                        self.newline();
                    }
                    let next = ((self.col / 8 + 1) * 8).min(self.columns());
                    while self.col < next {
                        self.put(' ');
                    }
                }
                0x20..=0x7e => self.put(b as char),
                0xa0..=0xff => self.put(char::from(b)),
                _ => {}
            }
        }
        if !data.is_empty() {
            self.quiet.touch();
        }
        if self.pages.len() >= super::MAX_JOB_PAGES {
            if let Some(job) = self.take_job() {
                super::submit(job);
            }
        }
    }

    /// The job so far, if there is anything on it (the printer is reset).
    pub fn take_job(&mut self) -> Option<Job> {
        if self.lines.iter().any(|l| l.iter().any(|c| *c != ' ')) {
            self.end_page();
        }
        self.lines.clear();
        self.row = 0;
        self.col = 0;
        self.quiet.clear();
        let pages = std::mem::take(&mut self.pages);
        if pages.iter().all(|p| matches!(p, Page::Text { lines, .. } if lines.iter().all(|l| l.is_empty()))) {
            return None;
        }
        Some(Job { title: self.name.clone(), paper: self.paper, pages })
    }

    /// Hand the job to the print pipeline once the guest has gone quiet at
    /// machine time `now`.
    pub fn poll(&mut self, now: u64) {
        if self.quiet.poll(now) {
            if let Some(job) = self.take_job() {
                super::submit(job);
            }
        }
    }
}

impl Drop for TextPrinter {
    fn drop(&mut self) {
        if let Some(job) = self.take_job() {
            super::submit(job);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lays_out_pages() {
        let mut p = TextPrinter::new("t", Paper::LETTER);
        p.write(b"one\r\ntwo\x1bXthree\x0cnext page\r\nbo\x08bold__\x08\x08ok");
        let job = p.take_job().unwrap();
        assert_eq!(job.pages.len(), 2);
        match &job.pages[0] {
            Page::Text { lines, .. } => assert_eq!(lines, &vec!["one".to_string(), "twothree".to_string()]),
            _ => panic!(),
        }
        match &job.pages[1] {
            Page::Text { lines, .. } => assert_eq!(lines, &vec!["next page".to_string(), "bboldok".to_string()]),
            _ => panic!(),
        }
        assert!(p.take_job().is_none());
    }

    /// A tab on a full line looked for a stop past the last column for
    /// ever, filling page after page until memory ran out.
    #[test]
    fn a_tab_at_the_end_of_a_line_wraps() {
        let mut p = TextPrinter::new("t", Paper::LETTER);
        p.write(&[b'x'; 80]);
        p.write(b"\ty\r\n");
        p.write(&[b'x'; 78]);
        p.write(b"\tz");
        let job = p.take_job().unwrap();
        let Page::Text { lines, .. } = &job.pages[0] else { panic!() };
        assert_eq!((job.pages.len(), lines.len()), (1, 4));
        assert_eq!(lines[1], "        y");
        // The tab stops at the line's end; what follows starts the next.
        assert_eq!((lines[2].len(), lines[3].as_str()), (78, "z"));
    }

    #[test]
    fn breaks_pages_at_66_lines() {
        let mut p = TextPrinter::new("t", Paper::LETTER);
        for i in 0..70 {
            p.write(format!("line {i}\r\n").as_bytes());
        }
        let job = p.take_job().unwrap();
        assert_eq!(job.pages.len(), 2);
    }
}
