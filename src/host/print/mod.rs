//! Printing: every emulated printer hands its output to this module as a
//! [`Job`] of pages (raster pages from a laser printer, text pages from a
//! character printer on a serial or parallel port).
//!
//! A finished job becomes a PDF at the paper size the job asked for. With a
//! window, the frontend takes the job from the queue and shows the system print
//! dialog, where the user can print it or save it as a PDF; the temporary PDF
//! is deleted once the dialog is done. Without a system print dialog (Linux,
//! or a headless run) the PDF is saved on the Desktop instead.

pub mod daisy;
pub mod diablo;
pub mod laser4045;
pub mod pdf;
pub mod raster;
pub mod text;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A sheet size in PDF points (1/72 inch), portrait.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub name: &'static str,
    pub width: f32,
    pub height: f32,
}

impl Paper {
    pub const LETTER: Paper = Paper { name: "Letter", width: 612.0, height: 792.0 };
    pub const LEGAL: Paper = Paper { name: "Legal", width: 612.0, height: 1008.0 };
    pub const A4: Paper = Paper { name: "A4", width: 595.28, height: 841.89 };
    pub const A3: Paper = Paper { name: "A3", width: 841.89, height: 1190.55 };
    pub const LEDGER: Paper = Paper { name: "Ledger", width: 792.0, height: 1224.0 };
    pub const B4: Paper = Paper { name: "B4", width: 728.5, height: 1031.8 };

    pub const ALL: [Paper; 6] = [Paper::LETTER, Paper::LEGAL, Paper::A4, Paper::A3, Paper::LEDGER, Paper::B4];

    pub fn by_name(name: &str) -> Option<Paper> {
        Paper::ALL.into_iter().find(|p| p.name.eq_ignore_ascii_case(name.trim()))
    }

    /// The sheet nearest to `width` x `height` inches.
    pub fn nearest(width_in: f32, height_in: f32) -> Paper {
        let (w, h) = (width_in * 72.0, height_in * 72.0);
        let (w, h) = if w > h { (h, w) } else { (w, h) };
        Paper::ALL
            .into_iter()
            .min_by(|a, b| {
                let da = (a.width - w).abs() + (a.height - h).abs();
                let db = (b.width - w).abs() + (b.height - h).abs();
                da.partial_cmp(&db).unwrap()
            })
            .unwrap()
    }
}

/// Tells a character printer that its job has ended: nothing has come from
/// the host for `idle`, on a clock that stops while the machine is paused
/// (on the host's clock, resuming a machine paused in the middle of a job
/// printed the job in two).
pub struct Quiet {
    pub idle: std::time::Duration,
    clock: crate::host::clock::RunClock,
    /// When the last of the job arrived, while one is under way.
    last: Option<std::time::Duration>,
}

impl Quiet {
    pub fn new(idle: std::time::Duration) -> Quiet {
        Quiet { idle, clock: Default::default(), last: None }
    }

    /// Something for the job arrived.
    pub fn touch(&mut self) {
        self.clock.tick();
        self.last = Some(self.clock.now());
    }

    /// The job was taken: nothing is under way.
    pub fn clear(&mut self) {
        self.last = None;
    }

    /// Whether a job is under way and the host has been quiet for `idle`.
    pub fn poll(&mut self) -> bool {
        self.clock.tick();
        self.last.is_some_and(|last| self.clock.now() - last >= self.idle)
    }
}

/// The most pages one job holds.  A guest that prints without ever
/// pausing (or sends a printer nonsense) would otherwise build a job, in
/// memory, for as long as it ran; past this the job goes out and the
/// pages that follow start another.
pub const MAX_JOB_PAGES: usize = 500;

/// One printed page.
#[derive(Clone, Debug)]
pub enum Page {
    /// A bilevel raster image covering the sheet: `width` x `height` pixels at
    /// `dpi`, rows of `(width + 7) / 8` bytes, most significant bit first,
    /// 1 = black.
    Raster { width: u32, height: u32, dpi: f32, bits: Vec<u8> },
    /// Lines of text in a fixed-pitch face at `cpi` characters per inch and
    /// `lpi` lines per inch, starting at the top-left margin.
    Text { lines: Vec<String>, cpi: f32, lpi: f32 },
    /// Characters placed one by one (a printer that positions its print
    /// head, such as the 4045 in Diablo 630 emulation).
    Glyphs { glyphs: Vec<Glyph> },
}

/// The typeface of a [`Glyph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Courier: the character pitch is 0.6 of the size.
    Fixed,
    /// Times, for a print wheel with characters of their own widths.
    Proportional,
}

impl Face {
    /// How wide `ch` is, in parts of the size.
    pub fn width(self, ch: char) -> f32 {
        /// Times-Roman's metrics from the space to the tilde, in thousandths.
        const TIMES: [u16; 95] = [
            250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, //
            921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500, //
            333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
        ];
        match self {
            Face::Fixed => 0.6,
            Face::Proportional => match ch {
                ' '..='~' => f32::from(TIMES[ch as usize - 0x20]) / 1000.0,
                '¼' | '½' => 0.75,
                _ => 0.5,
            },
        }
    }
}

/// One character on a [`Page::Glyphs`] page.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Left edge and baseline, in points from the sheet's top-left corner.
    pub x: f32,
    pub y: f32,
    pub ch: char,
    pub face: Face,
    /// Point size.
    pub size: f32,
    pub bold: bool,
    pub underline: bool,
}

/// A finished print job.
#[derive(Clone, Debug)]
pub struct Job {
    /// Shown in the print dialog and used for the file name.
    pub title: String,
    pub paper: Paper,
    pub pages: Vec<Page>,
}

impl Job {
    pub fn to_pdf(&self) -> Vec<u8> {
        pdf::write(self)
    }
}

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static INTERACTIVE: Mutex<bool> = Mutex::new(false);

/// The frontend calls this when it can show a print dialog; until then jobs
/// are saved on the Desktop as they finish.
pub fn set_interactive(yes: bool) {
    *INTERACTIVE.lock().unwrap() = yes;
}

/// Hand a finished job over. With a window it waits in the queue for the
/// frontend; otherwise it is saved on the Desktop at once.
pub fn submit(job: Job) {
    if job.pages.is_empty() {
        return;
    }
    if *INTERACTIVE.lock().unwrap() {
        QUEUE.lock().unwrap().push(job);
    } else {
        match save_to_desktop(&job) {
            Ok(p) => eprintln!("dunnock: printed \"{}\" to {}", job.title, p.display()),
            Err(e) => eprintln!("dunnock: printing \"{}\": {e}", job.title),
        }
    }
}

/// Jobs waiting for the frontend.
pub fn take_jobs() -> Vec<Job> {
    std::mem::take(&mut *QUEUE.lock().unwrap())
}

/// The frontend is closing: no more print dialogs.  Jobs still waiting, and
/// those the machines finish as they are shut down, go to the Desktop.
pub fn close_interactive() {
    set_interactive(false);
    take_jobs().into_iter().for_each(submit);
}

/// The user's Desktop folder (XDG_DESKTOP_DIR on Linux), else the home folder.
pub fn desktop_dir() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if let Some(d) = std::env::var_os("XDG_DESKTOP_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(s) = std::fs::read_to_string(home.join(".config/user-dirs.dirs")) {
        for line in s.lines() {
            if let Some(v) = line.strip_prefix("XDG_DESKTOP_DIR=") {
                let v = v.trim().trim_matches('"').replace("$HOME", &home.to_string_lossy());
                let p = PathBuf::from(v);
                if p.is_dir() {
                    return p;
                }
            }
        }
    }
    let d = home.join("Desktop");
    if d.is_dir() {
        d
    } else {
        home
    }
}

/// A file name for `job` that does not exist yet in `dir`.
pub fn unique_path(dir: &Path, job: &Job) -> PathBuf {
    let base: String = job.title.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' }).collect();
    let base = if base.trim().is_empty() { "Dunnock print".to_string() } else { base.trim().to_string() };
    let mut p = dir.join(format!("{base}.pdf"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base} {n}.pdf"));
        n += 1;
    }
    p
}

/// Save `job` as a PDF on the Desktop.
pub fn save_to_desktop(job: &Job) -> std::io::Result<PathBuf> {
    let p = unique_path(&desktop_dir(), job);
    std::fs::write(&p, job.to_pdf())?;
    Ok(p)
}

/// Write `job` to a temporary PDF for the print dialog.
pub fn temp_pdf(job: &Job) -> std::io::Result<PathBuf> {
    let p = unique_path(&std::env::temp_dir(), job);
    std::fs::write(&p, job.to_pdf())?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resuming a machine paused in the middle of a job must not end the
    /// job: the pause doesn't count as the host going quiet.
    #[test]
    fn a_pause_is_not_the_host_going_quiet() {
        use std::time::Duration;
        let mut quiet = Quiet::new(Duration::from_millis(200));
        assert!(!quiet.poll(), "no job under way");
        quiet.touch();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!quiet.poll(), "the machine was not running");
        let polled_from = std::time::Instant::now();
        while !quiet.poll() {
            assert!(polled_from.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(polled_from.elapsed() >= Duration::from_millis(90));
        quiet.clear();
        assert!(!quiet.poll());
    }

    /// A job queued for a print dialog that will never come (the window
    /// is closing) is not dropped.
    #[test]
    fn jobs_waiting_when_the_window_closes_are_saved() {
        let dir = std::env::temp_dir().join(format!("dunnock-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("XDG_DESKTOP_DIR", &dir);
        let job = |title: &str| Job { title: title.into(), paper: Paper::LETTER, pages: vec![Page::Text { lines: vec!["hi".into()], cpi: 10.0, lpi: 6.0 }] };
        set_interactive(true);
        submit(job("Queued"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        close_interactive();
        // A printer flushing as its machine is dropped, after the last frame.
        submit(job("At shutdown"));
        assert!(dir.join("Queued.pdf").is_file() && dir.join("At shutdown.pdf").is_file());
        assert!(take_jobs().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
