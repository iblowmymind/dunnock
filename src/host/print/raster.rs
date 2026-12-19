//! The shared half of the laser printers whose scan lines run across the
//! sheet from its bottom edge to its top, the first line at the left edge
//! (the Alto's Dover, Orbit Hardware Guide 1.1; the 8010's Raven): turning
//! the lines into a page, and gathering pages into jobs.

use super::{Job, Page, Paper, MAX_JOB_PAGES};

/// A portrait page `width` x `height` dots at `dpi` from scan lines:
/// `lines[x]` is the line at x dots from the left edge, its words most
/// significant bit first, dot 0 at the bottom.  Lines and dots beyond the
/// page are cut off.
pub fn bottom_up_page(lines: &[Vec<u16>], width: usize, height: usize, dpi: f32) -> Page {
    let row_bytes = width.div_ceil(8);
    let mut bits = vec![0u8; row_bytes * height];
    for (x, line) in lines.iter().enumerate().take(width) {
        for (w, &word) in line.iter().enumerate().take(height.div_ceil(16)) {
            for b in 0..16 {
                let dot = w * 16 + b;
                if dot < height && word & (0x8000 >> b) != 0 {
                    let y = height - 1 - dot;
                    bits[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }
    Page::Raster { width: width as u32, height: height as u32, dpi, bits }
}

/// Pages a printer engine has delivered, handed to the host as one job
/// once the engine has stood idle for `idle_ns` of machine time, at
/// `MAX_JOB_PAGES`, or when the printer goes away.
pub struct PageRun {
    title: &'static str,
    idle_ns: u64,
    pages: Vec<Page>,
    last_ns: u64,
}

impl PageRun {
    pub fn new(title: &'static str, idle_ns: u64) -> PageRun {
        PageRun { title, idle_ns, pages: Vec::new(), last_ns: 0 }
    }

    pub fn add(&mut self, page: Page, now: u64) {
        self.pages.push(page);
        self.last_ns = now;
        if self.pages.len() >= MAX_JOB_PAGES {
            self.submit();
        }
    }

    /// Hand the job over once `idle_ns` has passed since the last page
    /// and no sheet is on its way (`busy`).
    pub fn poll(&mut self, now: u64, busy: bool) {
        if !busy && !self.pages.is_empty() && now >= self.last_ns + self.idle_ns {
            self.submit();
        }
    }

    pub fn pending(&self) -> usize {
        self.pages.len()
    }

    /// The pages not yet handed over.
    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// Take the pages instead of handing them to the host.
    pub fn take(&mut self) -> Vec<Page> {
        std::mem::take(&mut self.pages)
    }

    fn submit(&mut self) {
        let pages = std::mem::take(&mut self.pages);
        super::submit(Job { title: self.title.into(), paper: Paper::LETTER, pages });
    }
}

impl Drop for PageRun {
    /// Pages printed and not yet handed over go out as the machine goes.
    fn drop(&mut self) {
        if !self.pages.is_empty() {
            self.submit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_is_the_left_edge_and_dot_zero_the_bottom() {
        let lines = vec![vec![0x8000], vec![0, 0x0001]];
        let Page::Raster { width, height, bits, .. } = bottom_up_page(&lines, 8, 40, 300.0) else { unreachable!() };
        assert_eq!((width, height), (8, 40));
        assert_eq!(bits[39], 0x80, "line 0, dot 0: bottom left");
        assert_eq!(bits[40 - 1 - 31], 0x40, "line 1, dot 31");
        assert_eq!(bits.iter().map(|b| b.count_ones()).sum::<u32>(), 2);
    }

    #[test]
    fn a_job_waits_while_a_sheet_is_on_its_way_and_until_the_idle_time() {
        let mut run = PageRun::new("test", 100);
        run.add(Page::Text { lines: vec![], cpi: 10.0, lpi: 6.0 }, 0);
        run.poll(50, false);
        assert_eq!(run.pending(), 1, "not idle long enough");
        run.poll(500, true);
        assert_eq!(run.pending(), 1, "a sheet is on its way");
        // Take the job rather than hand it to the shared print queue.
        run.take();
    }
}
