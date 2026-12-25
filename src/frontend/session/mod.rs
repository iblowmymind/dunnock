//! A running machine: the machine itself, the thread that runs it, and its
//! window. Closing the window hides it while the machine keeps running;
//! the manager's Show brings it back and Power Off ends the session.

use super::display::{STATUS_HEIGHT, WindowSizing};
pub use super::display::Zoom;
use super::settings::Page;
use super::{style, widgets};
use crate::config::{Config, DateTime};
use crate::frontend::console;
use crate::input::{Key, MouseButton};
use crate::host::media::floppy::{FloppyImage, FloppyType};
use crate::machine::{self, FloppyDrive, Machine, Model};
use crate::host::media::{ImageLocks, WriteBack};
use eframe::egui;
use super::file_dialog::FileDialog;
use super::host_keys::{HostKeys, Shortcuts};
use parking_lot::FairMutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod colour_monitor;
pub(super) mod console_window;
mod pack_drive;

use colour_monitor::ColourMonitor;
use console_window::ConsoleWindow;
pub(crate) use pack_drive::trident_type;
pub use pack_drive::{PackDrive, PackRow};
pub use super::menu::{MenuAction, NATIVE_MENU};
pub(crate) use super::menu::{FloppyRow, MenuState};
use super::menu::menu_bar_height;

/// The runner releases the machine between short slices. A fair lock lets
/// input and display requests through without sleeping between slices.
struct Core {
    machine: Option<Box<dyn Machine>>,
    running: bool,
    throttle: bool,
    /// Set by the UI when the timing should start afresh (new machine, start).
    restart_timing: bool,
    last_tick: Instant,
    speed: f64,
    speed_window: (Instant, u64),
    stop: bool,
    /// Set when the machine's emulation panicked: the message, for the UI.
    crashed: Option<String>,
    /// Console input waiting its turn; fed as the machine runs, so a
    /// paused machine gets none of it.
    typist: machine::Typist,
    /// When the machine's disks are next saved while it runs.
    checkpoint: WriteBack,
    /// The machine has run since its disks were last saved.
    ran: bool,
    /// A save that failed, for the UI to tell the user (once).
    unsaved: Option<String>,
}

/// How often a running machine's disks are saved.  Some machines write
/// their packs back as they go; for the others this is what the host
/// failing can cost.
const CHECKPOINT: Duration = Duration::from_secs(15);

/// The longest text typed from the clipboard, in characters: over an hour.
const TYPING_MAX: usize = 100_000;

/// What the status bar says when a text has been typed without `left_out`.
fn typed_note(left_out: &[char]) -> String {
    const NAMED: usize = 8;
    // The window's font has no pictures for most scripts.
    let name = |c: &char| if *c < '\u{250}' && !c.is_control() { c.to_string() } else { format!("U+{:04X}", u32::from(*c)) };
    let named: Vec<String> = left_out.iter().take(NAMED).map(name).collect();
    match left_out.len() {
        0 => "Clipboard text typed".into(),
        1..=NAMED => format!("Clipboard text typed, without {} (not on this keyboard)", named.join(" ")),
        n => format!("Clipboard text typed, without {} and {} more characters (not on this keyboard)", named.join(" "), n - NAMED),
    }
}

impl Core {
    /// Save the machine's disks where they stand.
    fn save(&mut self) {
        let Some(m) = self.machine.as_mut() else { return };
        let saved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.save())).unwrap_or_else(|e| Err(panic_text(e.as_ref())));
        self.ran = false;
        if let Some(failure) = self.checkpoint.done(saved) {
            self.unsaved = Some(failure);
        }
    }
}

fn panic_text(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| e.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".into())
}

/// The runner thread: runs the machine in real time (or flat out).
fn runner(core: Arc<FairMutex<Core>>, beep: Arc<AtomicU32>) {
    const SLICE: Duration = Duration::from_millis(2);
    loop {
        let mut g = core.lock();
        if g.stop {
            return;
        }
        if !g.running || g.machine.is_none() {
            beep.store(0f32.to_bits(), Ordering::Relaxed);
            // Paused: what it wrote is saved now, not at the next resume.
            if g.ran {
                g.save();
            }
            drop(g);
            std::thread::park();
            continue;
        }
        let now = Instant::now();
        if g.restart_timing {
            g.restart_timing = false;
            g.last_tick = now;
            g.speed_window = (now, g.machine.as_ref().unwrap().now_ns());
        }
        let mut budget = SLICE;
        if g.throttle {
            // Carry outstanding time across slices, capping catch-up after
            // a host stall. Sleep only when we are ahead of the next tick.
            let due = now.duration_since(g.last_tick).min(Duration::from_millis(100));
            if due < Duration::from_millis(1) {
                drop(g);
                std::thread::park_timeout(Duration::from_millis(1) - due);
                continue;
            }
            budget = due.min(SLICE);
            g.last_tick = now - (due - budget);
        }
        let (t0, ns0) = g.speed_window;
        let Core { machine, typist, .. } = &mut *g;
        let m = machine.as_mut().unwrap();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            typist.feed(m.as_mut());
            m.run_for_deferred(budget.as_nanos() as u64);
        }));
        if let Err(e) = ran {
            let failure = panic_text(e.as_ref());
            g.running = false;
            beep.store(0f32.to_bits(), Ordering::Relaxed);
            let m = g.machine.take().unwrap();
            drop(g);
            let saved = machine::shutdown_after_panic(m);
            let unsaved = saved.err().map(|e| format!("\nNot saved: {e}")).unwrap_or_default();
            core.lock().crashed = Some(format!("{failure}{unsaved}"));
            continue;
        }
        beep.store((m.beeper().unwrap_or(0.0) as f32).to_bits(), Ordering::Relaxed);
        g.ran = true;
        if g.checkpoint.due(true) {
            g.save();
        }
        let m = g.machine.as_mut().unwrap();
        let end = Instant::now();
        let dt = end.duration_since(t0).as_secs_f64();
        if dt >= 1.0 {
            let ns = m.now_ns();
            g.speed = ns.saturating_sub(ns0) as f64 / 1e9 / dt;
            g.speed_window = (end, ns);
        }
    }
}

/// What a session asks of the manager.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// A command for the manager (machines, the application).
    Menu(MenuAction),
    Settings(Page),
    ShowManager,
    NewMachine,
    PowerOff,
    About,
    Quit,
}

/// What a file dialog was opened for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Floppy(FloppyDrive),
    FloppyNew(FloppyDrive, &'static FloppyType),
    RigidLoad,
    ScanPage,
    Screenshot,
    Pack(PackDrive),
}

/// What a session's machine is doing.  `Stopped` is the only state with no
/// machine: it could not be started, or its emulation failed (the reason).
#[derive(Clone, Debug, PartialEq)]
pub enum Power {
    Running,
    Paused,
    Stopped(String),
}

type Confirm = Box<dyn FnOnce(&mut Session)>;

/// A key or mouse button the guest sees held down.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// The host key, and the one the guest was given for it.
    Key { host: Key, guest: Key },
    Button(MouseButton),
}

pub struct Session {
    /// The library machine this is (its id).
    pub id: String,
    pub cfg: Config,
    /// The window is open (closing it only hides it).
    pub visible: bool,
    pub power: Power,
    /// The machine's picture, shared with the manager's preview.
    pub texture: Option<egui::TextureHandle>,
    /// The configuration was changed from the window (media) and saved.
    pub config_changed: bool,
    /// The window had the focus last frame.
    pub focused: bool,
    /// Requests for the manager, taken each frame.
    pub requests: Vec<Request>,
    pub beep: Arc<AtomicU32>,
    mp: Option<u16>,
    /// What the guest said when it stopped itself, for the status bar.
    halted: Option<String>,
    /// The files the floppies in the drives are saved to, as last seen.
    floppy_files: Vec<(FloppyDrive, PathBuf)>,
    pixels: Vec<u32>,
    core: Arc<FairMutex<Core>>,
    /// The machine's hold on its disk images, against other machines.
    locks: ImageLocks,
    /// The configuration the running machine was made with, and has taken
    /// since (`Config::live_differs`). `cfg` may since have been given
    /// other packs, memory and so on in Settings, for the next reset.
    made_with: Config,
    runner: Option<std::thread::JoinHandle<()>>,
    message: Option<(String, Instant)>,
    phosphor: Vec<f32>,
    last_frame: u64,
    speed: f64,
    /// How far the text being typed on the guest's keyboard is.
    typing: Option<machine::Progress>,
    /// The characters of it that the keyboard has nothing for.
    left_out: Vec<char>,
    captured: bool,
    /// What the guest has been told is down, to be let go when the window
    /// stops hearing about it.
    held: Vec<Held>,
    mods: egui::Modifiers,
    fullscreen: bool,
    sizing: WindowSizing,
    pub(super) stretch_size: Option<egui::Vec2>,
    sampling: egui::TextureOptions,
    dialog: FileDialog,
    pick: Option<Pick>,
    confirm: Option<(String, Confirm)>,
    keyboard_open: bool,
    /// Ask the window to come to the front at the next frame.
    raise: bool,
    /// The picture a screenshot dialog is open for.
    shot: Option<Vec<u8>>,
    /// Terminal windows on the serial ports set to `console`.
    consoles: Vec<ConsoleWindow>,
    /// The second monitor, with a colour display controller.
    colour: ColourMonitor,
    /// The glass of the machine's scanner, if it has one.
    scanner: Option<Arc<crate::host::scan::Glass>>,
}

impl Session {
    /// Power on the machine `cfg` describes, running.
    pub fn start(id: String, cfg: Config) -> Session {
        let beep = Arc::new(AtomicU32::new(0));
        let core = Arc::new(FairMutex::new(Core {
            machine: None,
            running: false,
            throttle: cfg.throttle,
            restart_timing: true,
            last_tick: Instant::now(),
            speed: 0.0,
            speed_window: (Instant::now(), 0),
            stop: false,
            crashed: None,
            typist: machine::Typist::default(),
            checkpoint: WriteBack::every(CHECKPOINT),
            ran: false,
            unsaved: None,
        }));
        let runner = {
            let (core, beep) = (core.clone(), beep.clone());
            std::thread::Builder::new().name(format!("machine {id}")).spawn(move || runner(core, beep)).ok()
        };
        let mut s = Session {
            id,
            cfg,
            visible: true,
            power: Power::Running,
            texture: None,
            config_changed: false,
            focused: false,
            requests: Vec::new(),
            beep,
            mp: None,
            halted: None,
            floppy_files: Vec::new(),
            pixels: Vec::new(),
            core,
            locks: ImageLocks::default(),
            made_with: Config::default(),
            runner,
            message: None,
            phosphor: Vec::new(),
            last_frame: u64::MAX,
            speed: 0.0,
            typing: None,
            left_out: Vec::new(),
            captured: false,
            held: Vec::new(),
            mods: egui::Modifiers::NONE,
            fullscreen: false,
            sizing: WindowSizing::default(),
            stretch_size: None,
            sampling: egui::TextureOptions::NEAREST,
            dialog: FileDialog::new(),
            pick: None,
            confirm: None,
            keyboard_open: false,
            raise: true,
            shot: None,
            consoles: Vec::new(),
            colour: ColourMonitor::default(),
            scanner: None,
        };
        s.power_on();
        s
    }

    pub fn name(&self) -> String {
        self.cfg.display_name()
    }

    pub fn running(&self) -> bool {
        self.power == Power::Running
    }

    /// Why there is no machine, if there is none.
    pub fn error(&self) -> Option<&str> {
        match &self.power {
            Power::Stopped(why) => Some(why),
            Power::Running | Power::Paused => None,
        }
    }

    /// Save the machine's disks and take it from the runner.  If something
    /// cannot be saved the machine goes back as it was (what it wrote is
    /// only in its memory) and the error says what.
    fn retire(&mut self) -> Result<(), String> {
        let Some(mut m) = self.core.lock().machine.take() else { return Ok(()) };
        m.shutdown().inspect_err(|_| {
            self.core.lock().machine = Some(m);
            self.wake_runner();
        })
    }

    /// Ask whether to go on with `action` although `unsaved` could not be
    /// saved; `forced` does it.
    fn ask_unsaved(&mut self, action: &str, unsaved: &str, forced: impl FnOnce(&mut Session) + 'static) {
        self.show();
        let question = format!("Not saved: {unsaved}.\n{action} anyway? What the machine wrote since its last save will be lost.");
        self.confirm = Some((question, Box::new(forced)));
    }

    /// A power cycle: save the disks, then make the machine again from the
    /// configuration.  If the disks cannot be saved the machine runs on and
    /// the user is asked.
    fn power_on(&mut self) {
        match self.retire() {
            Ok(()) => self.restart(),
            Err(e) => self.ask_unsaved("Reset", &e, Session::restart),
        }
    }

    /// Make the machine from the configuration, in place of the one there
    /// is (which is dropped as it stands).
    fn restart(&mut self) {
        self.core.lock().machine = None;
        // The old machine's images are free again; take the new one's.
        self.locks = ImageLocks::default();
        self.made_with = self.cfg.clone();
        let created = ImageLocks::acquire(self.cfg.images()).and_then(|locks| {
            self.locks = locks;
            // A machine that panics while being put together (a disk image
            // its loader did not expect) must not take the window, and the
            // other machines running in it, down with it.
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| machine::create(&self.cfg)));
            made.map_err(|e| format!("The machine could not be made: {}", panic_text(e.as_ref())))?.map_err(|e| e.to_string())
        });
        let machine = match created {
            // After a failed start or a crash the machine is not paused by
            // anyone's choice: it comes back running.
            Ok(m) => {
                if self.error().is_some() {
                    self.power = Power::Running;
                }
                Some(m)
            }
            Err(e) => {
                self.locks = ImageLocks::default();
                self.power = Power::Stopped(e);
                None
            }
        };
        // Each serial port set to `console` gets a window, open from the start.
        self.consoles = machine.as_ref().map(|m| m.consoles().into_iter().map(|(port, pipe)| ConsoleWindow::new(port, pipe)).collect()).unwrap_or_default();
        // A page left on the scanner is still there after a power cycle.
        let scanner = machine.as_ref().and_then(|m| m.scanner());
        if let (Some(old), Some(new)) = (&self.scanner, &scanner) {
            new.place(old.page());
        }
        self.scanner = scanner;
        {
            let mut g = self.core.lock();
            g.machine = machine;
            g.ran = false;
            g.running = self.running();
            g.crashed = None;
            g.typist = machine::Typist::default();
            g.restart_timing = true;
        }
        self.wake_runner();
        self.typing = None;
        self.last_frame = u64::MAX;
        self.mp = None;
        self.halted = None;
        self.texture = None;
        self.phosphor.clear();
    }

    fn wake_runner(&self) {
        if let Some(t) = &self.runner {
            t.thread().unpark();
        }
    }

    fn with_machine<R>(&mut self, f: impl FnOnce(&mut dyn Machine) -> R) -> Option<R> {
        self.core.lock().machine.as_mut().map(|m| f(m.as_mut()))
    }

    /// Stop the machine for good: save its disks and end its thread.  If
    /// the disks cannot be saved the machine runs on, and the error says
    /// what was not saved.
    pub fn power_off(&mut self) -> Result<(), String> {
        self.retire()?;
        self.power_off_unsaved();
        Ok(())
    }

    /// Stop the machine for good as it stands, without saving its disks.
    pub fn power_off_unsaved(&mut self) {
        {
            let mut g = self.core.lock();
            g.stop = true;
            g.machine = None;
        }
        self.wake_runner();
        self.locks = ImageLocks::default();
        if let Some(t) = self.runner.take() {
            let _ = t.join();
        }
    }

    pub fn reset(&mut self) {
        self.power_on();
    }

    pub fn set_running(&mut self, on: bool) {
        let mut g = self.core.lock();
        if g.machine.is_some() {
            self.power = if on { Power::Running } else { Power::Paused };
            g.running = on;
            g.restart_timing = true;
            self.wake_runner();
        }
    }

    /// The emulated speed, as a fraction of the real machine's.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Bring the window up (or back).
    pub fn show(&mut self) {
        self.visible = true;
        self.raise = true;
    }

    /// New settings from the Settings window: what can change now does;
    /// the rest waits for a reset. Returns whether a reset is needed.
    pub fn apply_settings(&mut self, cfg: Config) -> bool {
        let restart = self.made_with.restart_differs(&cfg);
        if self.made_with.live_differs(&cfg) {
            self.reconnect(&cfg);
        }
        if self.cfg.throttle != cfg.throttle {
            let mut g = self.core.lock();
            g.throttle = cfg.throttle;
            g.restart_timing = true;
            self.wake_runner();
        }
        if self.cfg.slow_phosphor != cfg.slow_phosphor {
            self.phosphor.clear();
            self.texture = None;
        }
        let mut floppies = cfg.clone();
        self.cfg = Config { floppy: self.cfg.floppy.take(), floppy2: self.cfg.floppy2.take(), ..cfg };
        for drive in FloppyDrive::ALL {
            let floppy = floppies.floppy_mut(drive).take();
            if floppy != *self.cfg.floppy_mut(drive) {
                if let Err(e) = self.set_floppy(drive, floppy) {
                    self.note(format!("Cannot load the floppy: {e}"));
                }
            }
        }
        if restart {
            self.note("Changes take effect when the machine is reset");
        }
        restart
    }

    /// Plug in what `cfg` changes among the settings a running machine
    /// takes at once; a console window comes or goes with its port.
    fn reconnect(&mut self, cfg: &Config) {
        let live = self.made_with.with_live_from(cfg);
        let done = self.core.lock().machine.as_mut().map(|m| (m.reconnect(&self.made_with, &live), m.consoles()));
        let Some((plugged, consoles)) = done else { return };
        self.made_with = live;
        if let Err(e) = plugged {
            self.note(format!("Not connected: {e}"));
        }
        let mut old = std::mem::take(&mut self.consoles);
        self.consoles = consoles
            .into_iter()
            .map(|(port, pipe)| match old.iter().position(|c| c.port == port && c.same_pipe(&pipe)) {
                Some(i) => old.swap_remove(i),
                None => ConsoleWindow::new(port, pipe),
            })
            .collect();
    }

    /// Put `floppy` in `drive` (None ejects), unless another running
    /// machine has that image; the configuration follows the drive.
    fn set_floppy(&mut self, drive: FloppyDrive, floppy: Option<PathBuf>) -> Result<(), String> {
        let others = self.cfg.model.floppy_drives().iter().filter(|other| **other != drive).filter_map(|other| self.cfg.floppy_in(*other));
        // The lock lets a machine name a disk twice, and it cannot be in two drives.
        if floppy.is_some() && others.into_iter().any(|other| Some(other) == floppy.as_deref()) {
            return Err("this disk is in the other drive".into());
        }
        // A lock is per holder, so the old hold goes before the new one is
        // taken, and comes back if the new one is refused.
        self.locks = ImageLocks::default();
        let loaded = ImageLocks::acquire(self.images_with(drive, floppy.clone())).and_then(|locks| {
            self.locks = locks;
            let write_protect = self.cfg.floppy_write_protect;
            let insert = |m: &mut dyn Machine| {
                let floppy = floppy.as_deref().map(|path| FloppyImage::open(path, write_protect)).transpose()?;
                m.insert_floppy(drive, floppy)
            };
            self.with_machine(insert).unwrap_or(Ok(())).map_err(|e| e.to_string())
        });
        // What was seen in the drive before this is no longer what is in it.
        self.floppy_files.clear();
        if loaded.is_ok() {
            *self.cfg.floppy_mut(drive) = floppy;
        } else {
            self.lock_images();
        }
        loaded
    }

    /// Make a floppy and put it in `drive`, ready to be written.  One that
    /// cannot go in leaves no file.
    fn new_floppy(&mut self, drive: FloppyDrive, kind: &FloppyType, path: PathBuf) -> Result<String, String> {
        kind.create(&path)?;
        let protect = std::mem::take(&mut self.cfg.floppy_write_protect);
        if let Err(e) = self.set_floppy(drive, Some(path.clone())) {
            self.cfg.floppy_write_protect = protect;
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        self.save_config();
        Ok(file_name(&path))
    }

    /// The images the running machine writes to, with `floppy` in `drive`.
    fn images_with(&self, drive: FloppyDrive, floppy: Option<PathBuf>) -> Vec<PathBuf> {
        let mut cfg = self.cfg.clone();
        *cfg.floppy_mut(drive) = floppy;
        self.made_with.packs().into_iter().chain(cfg.floppies()).collect()
    }

    /// Hold the images the running machine writes to.
    fn lock_images(&mut self) {
        self.locks = ImageLocks::default();
        self.locks = ImageLocks::acquire(self.made_with.packs().into_iter().chain(self.cfg.floppies())).unwrap_or_default();
    }

    /// A floppy that could not be written in the format it came in is
    /// saved in a new file (see `FloppyImage::save_if_modified`): the
    /// configuration follows it there, or the next start would load the
    /// original, without what the guest wrote.
    fn follow_floppy(&mut self) {
        for (drive, file) in std::mem::take(&mut self.floppy_files) {
            if self.cfg.floppy_mut(drive).as_ref().is_none_or(|configured| *configured == file) {
                continue;
            }
            self.note(format!("The floppy's changes are saved as {}", file_name(&file)));
            *self.cfg.floppy_mut(drive) = Some(file);
            self.lock_images();
            self.save_config();
        }
    }

    pub(crate) fn note(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    fn save_config(&mut self) {
        match self.cfg.save(None) {
            Ok(()) => self.config_changed = true,
            Err(e) => self.note(format!("Could not save the configuration: {e}")),
        }
    }

    /// A command from the control console (stdin).
    pub fn console(&mut self, c: console::Command) {
        match c {
            console::Command::Reset => self.power_on(),
            // The drive's door is the session's: it knows who else has the disk.
            console::Command::Floppy(drive, path) => {
                if let Err(e) = self.set_floppy(drive, Some(PathBuf::from(&path))) {
                    eprintln!("floppy {path}: {e}");
                }
            }
            console::Command::Eject(drive) => drop(self.set_floppy(drive, None)),
            c => {
                let Core { machine, typist, .. } = &mut *self.core.lock();
                if let Some(m) = machine {
                    console::apply(m.as_mut(), typist, c, self.cfg.floppy_write_protect);
                }
            }
        }
    }

    // ---- Each frame ----

    /// Snapshot only the changed rows. All colour conversion, texture uploads
    /// and window drawing run concurrently with the emulator.
    pub fn begin_frame(&mut self, ctx: &egui::Context, preview: bool) {
        let unsaved = self.core.lock().unsaved.take();
        if let Some(e) = unsaved {
            self.note(format!("Not saved: {e}. Dunnock will keep trying."));
        }
        let texture_size = self.texture.as_ref().map(|t| t.size());
        let headless = self.headless();
        let mut g = self.core.lock();
        self.speed = g.speed;
        if let Some(e) = g.crashed.take() {
            self.power = Power::Stopped(format!("Emulation stopped: {e}\nPower off and start the machine again."));
            g.typist = machine::Typist::default();
            self.typing = None;
        }
        let typing = std::mem::replace(&mut self.typing, g.typist.progress());
        if typing.is_some() && self.typing.is_none() {
            let note = typed_note(&std::mem::take(&mut self.left_out));
            self.message = Some((note, Instant::now()));
        }
        if !self.visible && !preview {
            return;
        }
        let Some(m) = g.machine.as_mut() else { return };
        self.mp = m.mp_code();
        self.halted = m.halted();
        self.floppy_files = self.cfg.model.floppy_drives().iter().filter_map(|drive| Some((*drive, m.floppy_file(*drive)?))).collect();
        if headless {
            // No monitor: nothing to show.
            return;
        }
        let frame = m.now_ns() / 16_000_000;
        if frame == self.last_frame && self.texture.is_some() {
            return;
        }
        self.last_frame = frame;
        m.refresh_display();
        self.colour.capture(ctx, m.colour_framebuffer(), &self.id);
        let fb = m.framebuffer();
        let (w, h) = (fb.width, fb.height);
        let mut rows = 0..h;
        if !self.cfg.slow_phosphor && texture_size == Some([w, h]) {
            let pairs = self.pixels.chunks_exact(w).zip(fb.pixels.chunks_exact(w));
            let mut changed = pairs.enumerate().filter(|(_, (old, new))| old != new);
            let Some((first, _)) = changed.next() else { return };
            let last = changed.next_back().map_or(first, |(i, _)| i);
            rows = first..last + 1;
        }
        let range = rows.start * w..rows.end * w;
        self.pixels.resize(w * h, 0);
        self.pixels[range.clone()].copy_from_slice(&fb.pixels[range.clone()]);
        drop(g);

        let src = &self.pixels[range];
        let pixels = if self.cfg.slow_phosphor {
            if texture_size != Some([w, h]) {
                self.phosphor = vec![0.0; src.len()];
            }
            self.phosphor.iter_mut().zip(src).map(|(p, &px)| {
                let v = (px & 0xff) as f32;
                *p = if v >= *p { v } else { *p * 0.55 + v * 0.45 };
                egui::Color32::from_gray(*p as u8)
            }).collect()
        } else {
            src.iter().map(|&px| egui::Color32::from_rgb((px >> 16) as u8, (px >> 8) as u8, px as u8)).collect()
        };
        let img = egui::ColorImage::new([w, rows.len()], pixels);
        let options = self.sampling;
        match &mut self.texture {
            Some(t) if rows.len() < h => t.set_partial([0, rows.start], img, options),
            Some(t) => t.set(img, options),
            None => self.texture = Some(ctx.load_texture(format!("screen-{}", self.id), img, options)),
        }
    }

    /// An 8010 run without a monitor, from its serial console.
    fn headless(&self) -> bool {
        self.cfg.headless && self.cfg.model == Model::Dandelion
    }

    /// The window's size for the picture at the configured scale.
    fn fit_size(&self, ctx: &egui::Context) -> egui::Vec2 {
        let raster = self.texture.as_ref().map(|t| t.size_vec2()).unwrap_or(egui::vec2(1024., 808.));
        self.cfg.display.window_size(raster, ctx.pixels_per_point(), menu_bar_height(ctx))
    }

    /// Draw the machine's window, if it is open, and its console windows.
    pub fn ui(&mut self, ctx: &egui::Context) {
        self.follow_floppy();
        let name = self.name();
        let mut output = false;
        for c in &mut self.consoles {
            output |= c.pump();
            if c.open {
                c.window(ctx, &name, &self.id);
            }
        }
        if !self.consoles.is_empty() {
            // Keep the consoles fed while the guest runs.
            ctx.request_repaint_after(std::time::Duration::from_millis(if output { 16 } else { 50 }));
        }
        self.colour.ui(ctx, &name, &self.id);
        if !self.visible {
            return;
        }
        // The manager can start or reset a session after begin_frame.
        if self.texture.is_none() {
            self.begin_frame(ctx, false);
        }
        let vid = egui::ViewportId::from_hash_of(("machine", &self.id));
        let title = format!("{} – Dunnock", self.name());
        let free = self.cfg.display.free_stretch;
        let opening = self.stretch_size.filter(|_| free).unwrap_or_else(|| self.fit_size(ctx));
        let builder = self.sizing.builder(opening, free).with_title(title);
        ctx.show_viewport_immediate(vid, builder, |root, _| self.window(root));
    }

    fn window(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        if std::mem::take(&mut self.raise) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            // Hidden, still running.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.captured {
                self.set_capture(&ctx, false);
            }
            self.release_held();
            self.visible = false;
            self.sizing = WindowSizing::default();
            self.fullscreen = false;
            self.focused = false;
            return;
        }
        self.focused = ctx.input(|i| i.focused);
        let (fullscreen, expanded) = ctx.input(|i| {
            let v = i.viewport();
            let fullscreen = v.fullscreen == Some(true);
            let expanded = self.sizing.expanded(v);
            if self.cfg.display.free_stretch && !expanded && v.minimized != Some(true) {
                if let Some(rect) = v.inner_rect.filter(|r| r.is_positive()) {
                    self.stretch_size = Some(rect.size());
                }
            }
            (fullscreen, expanded)
        });
        self.fullscreen = fullscreen;
        super::menu::edit_events(&ctx);
        if self.focused && self.confirm.is_none() && !self.dialog.is_open() {
            if let Some(action) = super::menu::shortcut(&ctx, &self.menu_state(), self.captured) {
                // The shortcut's own keys are not for the guest.
                HostKeys::of(&ctx).take();
                self.act(&ctx, action);
            }
        }
        self.input(&ctx);
        self.dialog.update(&ctx);
        if let Some(path) = self.dialog.take_picked() {
            if let Some(p) = self.pick.take() {
                self.picked(p, path);
            }
        }

        if !NATIVE_MENU {
            egui::Panel::top("menu").exact_size(menu_bar_height(&ctx)).show(root, |ui| self.menu_bar(ui, &ctx));
        }
        let display = self.cfg.display;
        if display.status_bar {
            egui::Panel::bottom("status").exact_size(STATUS_HEIGHT).show(root, |ui| self.status_bar(ui));
        }
        self.sizing.resize(&ctx, self.fit_size(&ctx), display.free_stretch, expanded);

        let headless = self.headless();
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(root, |ui| {
            if let Power::Stopped(e) = &self.power {
                ui.centered_and_justified(|ui| ui.label(egui::RichText::new(e).color(egui::Color32::WHITE)));
            } else if headless {
                // No monitor: the screen area stays dark.
                let text = egui::RichText::new("(Screen disabled, use serial console)").color(egui::Color32::from_gray(150));
                ui.centered_and_justified(|ui| ui.label(text));
            } else if let Some(tex) = &mut self.texture {
                let (rect, sampling) = display.picture(ui.max_rect(), tex.size_vec2(), ctx.pixels_per_point(), expanded);
                if self.sampling != sampling {
                    // Texture options travel with an upload. Re-send one cached
                    // pixel so a paused machine also switches filters immediately.
                    let color = if self.cfg.slow_phosphor {
                        egui::Color32::from_gray(self.phosphor[0] as u8)
                    } else {
                        let px = self.pixels[0];
                        egui::Color32::from_rgb((px >> 16) as u8, (px >> 8) as u8, px as u8)
                    };
                    tex.set_partial([0, 0], egui::ColorImage::filled([1, 1], color), sampling);
                    self.sampling = sampling;
                }
                ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
                let resp = ui.interact(rect, ui.scope_id().with("picture"), egui::Sense::click());
                if resp.clicked() && !self.captured && self.power == Power::Running {
                    self.set_capture(&ctx, true);
                }
            }
        });

        if let Some((msg, _)) = &self.confirm {
            let msg = msg.clone();
            let mut open = true;
            let mut answer = None;
            widgets::dialog("Dunnock", &mut open).show(&ctx, |ui| {
                ui.set_max_width(360.0);
                ui.label(msg);
                ui.add_space(style::PAD);
                answer = widgets::dialog_buttons(ui, "Continue", true, false);
            });
            if !open {
                answer = Some(false);
            }
            if let Some(a) = answer {
                let (_, f) = self.confirm.take().unwrap();
                if a {
                    f(self);
                }
            }
        }
        if self.keyboard_open {
            self.keyboard_open = super::keyboard::window(&ctx, &self.id, &self.cfg.display_name(), self.cfg.model);
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            let running = self.running();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(10., 12.), egui::Sense::hover());
            super::icons::paint(
                ui.painter(),
                if running { super::icons::Icon::Play } else { super::icons::Icon::Pause },
                rect.center(),
                10.,
                if running { ui.visuals().text_color() } else { style::tally(ui.visuals(), false) },
            );
            if running {
                ui.label(format!("{:.0}%", self.speed * 100.0));
            }
            // The full error is already in the picture area.
            let status = match (&self.power, self.mp_label()) {
                (Power::Stopped(_), _) => "Stopped".into(),
                _ if self.halted.is_some() => self.halted.clone().unwrap_or_default(),
                (_, Some(mp)) => mp,
                (Power::Paused, None) => "Paused".into(),
                (Power::Running, None) => String::new(),
            };
            ui.add(egui::Label::new(status).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let note = self.message.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(8));
                if let Some(p) = self.typing {
                    widgets::quiet(ui, format!("Typing {} of {} characters, Esc to stop", p.typed, p.total));
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                } else if let Some((msg, t)) = note {
                    widgets::quiet(ui, msg.clone());
                    ui.ctx().request_repaint_after(Duration::from_secs(8).saturating_sub(t.elapsed()));
                } else if self.captured {
                    let release = if cfg!(target_os = "macos") { "Cmd-Alt" } else { "Ctrl-Alt" };
                    let system = match HostKeys::of(ui.ctx()).shortcuts() {
                        Shortcuts::Refused => " (this desktop keeps its own shortcuts)",
                        Shortcuts::Machine | Shortcuts::Desktop => "",
                    };
                    widgets::quiet(ui, format!("{release} to release mouse{system}"));
                } else if running && ui.available_width() >= 140. {
                    widgets::quiet(ui, "Click to capture mouse");
                }
            });
        });
    }

    fn set_capture(&mut self, ctx: &egui::Context, on: bool) {
        self.captured = on;
        // macOS can only lock the pointer, not confine it; movement
        // arrives as raw deltas either way.
        let grab = if cfg!(target_os = "macos") { egui::CursorGrab::Locked } else { egui::CursorGrab::Confined };
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if on { grab } else { egui::CursorGrab::None }));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!on));
    }

    /// Whether every key goes to this machine: Dunnock's shortcuts and the
    /// desktop's do nothing until the mouse is released.
    pub(crate) fn has_keyboard(&self) -> bool {
        self.captured && self.listening()
    }

    /// Whether the window takes keys for the guest.
    fn listening(&self) -> bool {
        self.focused && self.confirm.is_none() && !self.dialog.is_open()
    }

    /// Let go of everything the guest sees held down.  No release arrives
    /// for a key that comes up while the window is not listening (a dialog
    /// in front, the focus elsewhere, the window hidden), and the guest
    /// would see it held for good.
    fn release_held(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let held = std::mem::take(&mut self.held);
        self.with_machine(|m| {
            for h in held {
                match h {
                    Held::Key { guest, .. } => m.key(guest, false),
                    Held::Button(b) => m.mouse_button(b, false),
                }
            }
        });
    }

    fn input(&mut self, ctx: &egui::Context) {
        if !self.listening() {
            self.release_held();
            return;
        }
        let mut keys = HostKeys::of(ctx).take();
        let (mut events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let captured = self.captured;
        // Ctrl+Alt (Cmd+Alt on macOS) lets go of the mouse.
        let chord = |m: &egui::Modifiers| m.alt && (m.ctrl || m.mac_cmd);
        let release = chord(&mods) && !chord(&self.mods) && captured;
        self.mods = mods;
        if release {
            // The key that completes the chord is not for the guest, where
            // it may well open something.
            keys.retain(|&(key, down)| !(down && matches!(key, Key::LCtrl | Key::RCtrl | Key::LAlt | Key::RAlt | Key::LMeta | Key::RMeta)));
        }
        if keys.is_empty() && events.is_empty() && !release {
            return;
        }
        if self.typing.is_some() {
            // The user's own keys would come out between the text's.
            if keys.contains(&(Key::Escape, true)) {
                self.stop_typing();
            }
            keys.clear();
            events.retain(|e| matches!(e, egui::Event::MouseMoved(_)));
        }
        let mut g = self.core.lock();
        let Some(m) = g.machine.as_mut() else { return };
        let held = &mut self.held;
        for (host, down) in keys {
            // A release is of the key the guest saw go down, if it did.
            let was = held.iter().position(|h| matches!(h, Held::Key { host: k, .. } if *k == host)).map(|i| held.remove(i));
            if down {
                let command = captured && held.iter().any(|h| matches!(h, Held::Key { host: Key::LMeta | Key::RMeta, .. }));
                let guest = if command { host.with_command().unwrap_or(host) } else { host };
                held.push(Held::Key { host, guest });
                m.key(guest, true);
            } else if let Some(Held::Key { guest, .. }) = was {
                m.key(guest, false);
            }
        }
        for e in events {
            match e {
                egui::Event::MouseMoved(d) if captured => {
                    m.mouse_move(d.x.round() as i32, d.y.round() as i32);
                }
                egui::Event::PointerButton { button, pressed, .. } if captured => {
                    let b = match button {
                        egui::PointerButton::Primary => MouseButton::Left,
                        egui::PointerButton::Secondary => MouseButton::Right,
                        egui::PointerButton::Middle => MouseButton::Middle,
                        _ => continue,
                    };
                    let was_down = held.contains(&Held::Button(b));
                    held.retain(|h| *h != Held::Button(b));
                    if pressed {
                        held.push(Held::Button(b));
                    }
                    if pressed || was_down {
                        m.mouse_button(b, pressed);
                    }
                }
                _ => {}
            }
        }
        drop(g);
        if release {
            // The chord's own keys and any button still down stay with the
            // host from here.
            self.release_held();
            self.set_capture(ctx, false);
        }
    }

    /// Type the host clipboard's text on the guest's keyboard.
    fn type_clipboard(&mut self) {
        let Some(text) = super::menu::clipboard_text() else { return self.note("There is no text on the clipboard") };
        let length = text.chars().count();
        if length > TYPING_MAX {
            return self.note(format!("The clipboard's text is too long to type ({length} characters, at most {TYPING_MAX})"));
        }
        // The menu's own shortcut is still held down.
        self.release_held();
        let Core { machine, typist, .. } = &mut *self.core.lock();
        let Some(m) = machine else { return };
        self.left_out = typist.text(m.as_ref(), &text);
        self.typing = typist.progress();
        if self.typing.is_none() {
            self.message = Some(("This machine's keyboard has none of the clipboard's characters".into(), Instant::now()));
        }
    }

    fn stop_typing(&mut self) {
        {
            let Core { machine, typist, .. } = &mut *self.core.lock();
            if let Some(m) = machine {
                typist.stop(m.as_mut());
            }
        }
        if let Some(p) = self.typing.take() {
            self.note(format!("Typing stopped after {} of {} characters", p.typed, p.total));
        }
    }

    /// The maintenance panel as the status bar and the manager's machine
    /// card show it: "MP 0150", "MP ----" before the guest has set it, and
    /// None on a machine without one or that could not start.
    pub(crate) fn mp_label(&self) -> Option<String> {
        match self.power {
            Power::Stopped(_) => None,
            Power::Running | Power::Paused => self.cfg.model.has_mp().then(|| format!("MP {}", self.cfg.model.mp_figures(self.mp))),
        }
    }

    // ---- Menus ----

    /// What the menus show for this machine.
    pub(crate) fn menu_state(&self) -> MenuState {
        MenuState {
            has_machine: true,
            selected: true,
            running: self.running(),
            typing: self.typing.is_some(),
            model: self.cfg.model,
            boot: self.cfg.alternate_boot(),
            floppies: FloppyRow::all(&self.cfg),
            hard_disk: self.cfg.hard_disk.as_ref().map(|p| file_name(p)),
            rigid_disk: !self.cfg.uses_trident(),
            pack_drives: PackDrive::menu_rows(&self.cfg),
            write_protect: self.cfg.floppy_write_protect,
            fullscreen: self.fullscreen,
            display: self.cfg.display,
            scanner: self.scanner.as_ref().map(|glass| glass.page().map(|p| p.name)),
            consoles: self.consoles.iter().map(|c| c.port).collect(),
            colour: self.colour.fitted(),
        }
    }

    /// Carry out a menu command.
    pub(crate) fn act(&mut self, ctx: &egui::Context, a: MenuAction) {
        let old_display = self.cfg.display;
        match a {
            MenuAction::StartStop => self.set_running(!self.running()),
            MenuAction::ColourMonitor => self.colour.open = true,
            MenuAction::Console(index) => {
                if let Some(c) = self.consoles.get_mut(index) {
                    c.bring_forward(ctx, &self.id);
                }
            }
            MenuAction::Reset => self.power_on(),
            MenuAction::PowerOff => self.requests.push(Request::PowerOff),
            MenuAction::BootButton(pushes) => {
                if let Some(m) = self.core.lock().machine.as_mut() {
                    m.push_boot_button(pushes);
                }
                self.note(match pushes {
                    1 => "Boot button pushed once".into(),
                    n => format!("Boot button pushed {n} times"),
                });
            }
            MenuAction::Boot(b) => {
                self.cfg.set_alternate_boot(b);
                self.save_config();
                self.note(format!("Alternate boot: {} (at the next reset)", self.cfg.alternate_boot_label().unwrap_or(b)));
            }
            MenuAction::FloppyLoad(drive) => self.open(Pick::Floppy(drive)),
            MenuAction::FloppyNew(drive, kind) => self.open(Pick::FloppyNew(drive, kind)),
            MenuAction::FloppyUnload(drive) => {
                let _ = self.set_floppy(drive, None);
                self.save_config();
            }
            MenuAction::FloppyWriteProtect => {
                self.cfg.floppy_write_protect = !self.cfg.floppy_write_protect;
                self.save_config();
                self.note("Write protection applies to the next floppy loaded");
            }
            MenuAction::DiskLoad => self.open(Pick::RigidLoad),
            MenuAction::DiskUnload => {
                self.confirm("Removing the rigid disk restarts the machine.", |s| {
                    s.cfg.hard_disk = None;
                    s.save_config();
                    s.power_on();
                });
            }
            MenuAction::PackLoad(drive) => self.open(Pick::Pack(drive)),
            MenuAction::PackUnload(drive) => {
                self.confirm("Removing the pack restarts the machine.", move |s| {
                    drive.set(&mut s.cfg, None);
                    s.save_config();
                    s.power_on();
                });
            }
            MenuAction::Configuration => self.requests.push(Request::Settings(Page::General)),
            MenuAction::StorageSettings => self.requests.push(Request::Settings(Page::Storage)),
            MenuAction::DisplaySettings => self.requests.push(Request::Settings(Page::Display)),
            MenuAction::FullScreen => {
                if !self.visible {
                    self.show();
                }
                let id = egui::ViewportId::from_hash_of(("machine", &self.id));
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Fullscreen(!self.fullscreen));
            }
            MenuAction::Zoom(direction) => self.cfg.display.zoom(direction),
            MenuAction::Scale(scale) => {
                if !old_display.free_stretch {
                    self.cfg.display.scale = f32::from(scale);
                }
            }
            MenuAction::FreeStretch => self.cfg.display.free_stretch = !old_display.free_stretch,
            MenuAction::PreserveAspect => self.cfg.display.preserve_aspect_ratio = !old_display.preserve_aspect_ratio,
            MenuAction::Linear(linear) => self.cfg.display.linear = linear,
            MenuAction::StatusBar => self.cfg.display.status_bar = !old_display.status_bar,
            MenuAction::Screenshot => self.open(Pick::Screenshot),
            MenuAction::ShowManager => self.requests.push(Request::ShowManager),
            MenuAction::NewMachine => self.requests.push(Request::NewMachine),
            MenuAction::Exit => self.requests.push(Request::Quit),
            MenuAction::TypeClipboard if self.typing.is_some() => self.stop_typing(),
            MenuAction::TypeClipboard => self.type_clipboard(),
            MenuAction::Keyboard => {
                if self.keyboard_open {
                    ctx.send_viewport_cmd_to(super::keyboard::viewport(&self.id), egui::ViewportCommand::Focus);
                }
                self.keyboard_open = true;
            }
            MenuAction::About => self.requests.push(Request::About),
            MenuAction::Start => self.show(),
            MenuAction::Import | MenuAction::Remove | MenuAction::ConvertAltoPack(_) => self.requests.push(Request::Menu(a)),
            MenuAction::ScanPlace => self.open(Pick::ScanPage),
            MenuAction::ScanRemove => {
                if let Some(glass) = &self.scanner {
                    glass.place(None);
                    self.note("Scanner glass cleared");
                }
            }
        }
        if self.cfg.display != old_display {
            self.save_config();
        }
    }

    fn open(&mut self, pick: Pick) {
        if self.dialog.is_open() {
            return;
        }
        self.pick = Some(pick);
        let folder = self.cfg.dir().unwrap_or_else(|| PathBuf::from("."));
        match pick {
            Pick::FloppyNew(..) => {
                let disks = folder.join("disks");
                let _ = std::fs::create_dir_all(&disks);
                let name = super::settings::new_image_name(&disks, "floppy", "imd");
                self.dialog = FileDialog::new().title("New Floppy Disk").initial_directory(disks).default_file_name(&name);
                self.dialog.save_file();
            }
            Pick::Screenshot => {
                let name = format!("{}-{}.png", crate::library::slug(&self.name()), DateTime::now().to_string().replace([' ', ':'], "-"));
                self.dialog = FileDialog::new().title("Save Screenshot").initial_directory(folder).default_file_name(&name);
                // The picture is taken now, not when the dialog closes.
                self.shot = self.with_machine(|m| {
                    m.refresh_display();
                    m.framebuffer().to_png()
                });
                self.dialog.save_file();
            }
            _ => {
                self.dialog = FileDialog::new();
                self.dialog.pick_file();
            }
        }
    }

    fn confirm(&mut self, msg: &str, f: impl FnOnce(&mut Session) + 'static) {
        if self.running() {
            self.confirm = Some((msg.to_string(), Box::new(f)));
        } else {
            f(self);
        }
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        match pick {
            Pick::ScanPage => match (crate::host::scan::load(&path), &self.scanner) {
                (Ok(p), Some(glass)) => {
                    let (w, h) = p.inches();
                    let placed = format!("On the scanner: {} ({w:.1} x {h:.1} in)", p.name);
                    glass.place(Some(p));
                    self.note(placed);
                }
                (Ok(_), None) => self.note("This machine has no scanner"),
                (Err(e), _) => self.note(format!("Cannot place {}: {e}", path.display())),
            },
            Pick::Floppy(drive) => match self.set_floppy(drive, Some(path.clone())) {
                Ok(()) => self.save_config(),
                Err(e) => self.note(format!("Cannot load {}: {e}", file_name(&path))),
            },
            Pick::RigidLoad => self.confirm("Changing the rigid disk restarts the machine.", move |s| s.load_rigid(path)),
            Pick::Pack(drive) => match drive.refuse(&path) {
                Some(why) => self.note(why),
                None => self.confirm("Changing the pack restarts the machine.", move |s| {
                    drive.set(&mut s.cfg, Some(path));
                    s.save_config();
                    s.power_on();
                }),
            },
            Pick::FloppyNew(drive, kind) => match self.new_floppy(drive, kind, FloppyType::file(path)) {
                Ok(name) => self.note(format!("{name} is in the drive, unformatted")),
                Err(e) => self.note(e),
            },
            Pick::Screenshot => match self.shot.take() {
                Some(png) => match std::fs::write(&path, png) {
                    Ok(()) => self.note(format!("Saved {}", file_name(&path))),
                    Err(e) => self.note(format!("Screenshot: {e}")),
                },
                None => self.note("There is no picture to save"),
            },
        }
    }

    fn load_rigid(&mut self, path: PathBuf) {
        self.cfg.hard_disk = Some(path);
        // On the 8010 a Trident pack goes in Trident unit 0.
        self.cfg.adopt_trident_rigid_disk();
        if matches!(self.cfg.model, Model::Daybreak | Model::Duke) {
            self.cfg.daybreak.disk_auto = true;
        }
        self.save_config();
        self.power_on();
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if let Some(a) = super::menu::menu_bar(ui, &self.menu_state()) {
            self.act(ctx, a);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Err(e) = self.power_off() {
            eprintln!("dunnock: {}: not saved: {e}", self.name());
            self.power_off_unsaved();
        }
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

#[cfg(test)]
mod tests;
