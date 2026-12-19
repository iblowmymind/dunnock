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
use crate::machine::{self, Machine, Model};
use crate::media::ImageLocks;
use eframe::egui;
use super::file_dialog::FileDialog;
use parking_lot::FairMutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use super::menu::{MenuAction, NATIVE_MENU};
pub(crate) use super::menu::MenuState;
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
            g.crashed = Some(panic_text(e.as_ref()));
            g.running = false;
            beep.store(0f32.to_bits(), Ordering::Relaxed);
            let m = g.machine.take().unwrap();
            drop(g);
            machine::shutdown_after_panic(m);
            continue;
        }
        beep.store((m.beeper().unwrap_or(0.0) as f32).to_bits(), Ordering::Relaxed);
        let end = Instant::now();
        let dt = end.duration_since(t0).as_secs_f64();
        if dt >= 1.0 {
            let ns = m.now_ns();
            g.speed = ns.saturating_sub(ns0) as f64 / 1e9 / dt;
            g.speed_window = (end, ns);
        }
    }
}

/// Drives with removable packs listed in the Storage menu: an Alto's
/// beyond the Diablo in unit 0, and the Trident drives on an 8010's
/// large-disk controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackDrive {
    Diablo1,
    /// An Alto Trident (`alto.tridentN`).
    Trident(usize),
    /// A Trident on the 8010's large-disk controller (`[disks] tridentN`).
    DlionTrident(usize),
}

/// A Storage menu row: the drive, the file name of its pack, if one is
/// in, and the drive's kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRow {
    pub drive: PackDrive,
    pub image: Option<String>,
    pub kind: &'static str,
}

impl PackRow {
    pub(crate) fn text(&self) -> String {
        format!("    {}: {} ({})", self.drive.unit(), self.image.as_deref().unwrap_or("No pack"), self.kind)
    }
}

impl PackDrive {
    /// The machine's drive slots.  Alto: Diablo drive 1 is part of the
    /// machine; a Trident is present for its configuration key, with an
    /// empty value meaning its pack is out.  8010: with the large-disk
    /// controller, its four Trident units.
    pub(crate) fn configured(cfg: &Config) -> Vec<PackDrive> {
        match cfg.model {
            Model::Alto => {
                let mut drives = vec![PackDrive::Diablo1];
                for unit in 0..machine::alto::trident::MAX_DRIVES {
                    if cfg.options.contains_key(&format!("alto.trident{unit}")) {
                        drives.push(PackDrive::Trident(unit));
                    }
                }
                drives
            }
            Model::Dandelion if cfg.trident_controller => (0..crate::config::TRIDENT_UNITS).map(PackDrive::DlionTrident).collect(),
            _ => Vec::new(),
        }
    }

    /// The pack in the drive, if one is in.
    pub(crate) fn image(self, cfg: &Config) -> Option<PathBuf> {
        match self {
            PackDrive::Diablo1 => cfg.option("alto.disk1").filter(|path| !path.is_empty()).map(PathBuf::from),
            PackDrive::Trident(unit) => cfg.option(&format!("alto.trident{unit}")).filter(|path| !path.is_empty()).map(PathBuf::from),
            PackDrive::DlionTrident(unit) => cfg.trident_disks[unit].clone(),
        }
    }

    /// Put a pack in the drive, or take it out (None).
    pub(crate) fn set(self, cfg: &mut Config, pack: Option<PathBuf>) {
        let text = || pack.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        match self {
            PackDrive::Diablo1 => {
                cfg.options.insert("alto.disk1".into(), text());
            }
            PackDrive::Trident(unit) => {
                cfg.options.insert(format!("alto.trident{unit}"), text());
            }
            PackDrive::DlionTrident(unit) => cfg.trident_disks[unit] = pack,
        }
    }

    /// Why `path` cannot go in this drive, if it cannot.
    pub(crate) fn refuse(self, path: &Path) -> Option<String> {
        match self {
            PackDrive::DlionTrident(_) if !machine::dandelion::trident::is_trident_image(path) => {
                Some(format!("{} is not a Trident pack. Make one with New Disk (T-80 or T-300).", file_name(path)))
            }
            _ => None,
        }
    }

    /// The configured drives as menu rows.
    pub(crate) fn menu_rows(cfg: &Config) -> Vec<PackRow> {
        Self::configured(cfg)
            .into_iter()
            .map(|drive| {
                let path = drive.image(cfg);
                let kind = match drive {
                    PackDrive::Diablo1 => "Diablo",
                    PackDrive::Trident(_) => "Trident",
                    PackDrive::DlionTrident(_) => match path.as_deref().and_then(trident_type) {
                        Some(machine::dandelion::trident::TridentType::T80) => "T-80",
                        Some(machine::dandelion::trident::TridentType::T300) => "T-300",
                        None => "Trident",
                    },
                };
                PackRow { drive, image: path.as_deref().map(file_name), kind }
            })
            .collect()
    }

    pub(crate) fn label(self) -> String {
        match self {
            PackDrive::Diablo1 => "Diablo 1".into(),
            PackDrive::Trident(unit) | PackDrive::DlionTrident(unit) => format!("Trident {unit}"),
        }
    }

    fn unit(self) -> usize {
        match self {
            PackDrive::Diablo1 => 1,
            PackDrive::Trident(unit) | PackDrive::DlionTrident(unit) => unit,
        }
    }
}

/// The type of the Trident pack at `path`, remembered: the menus ask
/// every frame.
pub(crate) fn trident_type(path: &Path) -> Option<machine::dandelion::trident::TridentType> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static KNOWN: Mutex<Option<HashMap<PathBuf, machine::dandelion::trident::TridentType>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(&t) = known.get(path) {
        return Some(t);
    }
    let t = machine::dandelion::trident::image_type(path)?;
    known.insert(path.to_path_buf(), t);
    Some(t)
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
    Floppy,
    RigidLoad,
    RigidNew(&'static str),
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
    Key(Key),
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
    pixels: Vec<u32>,
    core: Arc<FairMutex<Core>>,
    /// The machine's hold on its disk images, against other machines.
    locks: ImageLocks,
    runner: Option<std::thread::JoinHandle<()>>,
    message: Option<(String, Instant)>,
    phosphor: Vec<f32>,
    last_frame: u64,
    speed: f64,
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
    /// The glass of the machine's scanner, if it has one.
    scanner: Option<Arc<crate::scan::Glass>>,
}

/// A terminal window on a serial port set to `console`.
struct ConsoleWindow {
    port: &'static str,
    pipe: Arc<crate::serial::ConsolePipe>,
    terminal: super::terminal::Terminal,
    view: super::terminal::View,
    open: bool,
}

impl ConsoleWindow {
    fn new(port: &'static str, pipe: Arc<crate::serial::ConsolePipe>) -> Self {
        ConsoleWindow { port, pipe, terminal: super::terminal::Terminal::default(), view: super::terminal::View::new(), open: true }
    }

    /// Show what the guest sent since the last frame.
    fn pump(&mut self) -> bool {
        let out = self.pipe.take_output();
        if out.is_empty() {
            return false;
        }
        // The guests' terminals are 7-bit; drop parity and NULs.
        let text: Vec<u8> = out.iter().map(|b| b & 0x7f).filter(|&b| b != 0).collect();
        self.terminal.feed(&text);
        true
    }

    fn window(&mut self, ctx: &egui::Context, machine: &str, id: &str) {
        let vid = egui::ViewportId::from_hash_of(("console", id, self.port));
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{machine} – {} console", self.port))
            .with_inner_size([660., 420.])
            .with_min_inner_size([240., 120.]);
        ctx.show_viewport_immediate(vid, builder, |root, _| {
            let ctx = root.ctx().clone();
            if ctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
                return;
            }
            super::menu::edit_events(&ctx);
            super::menu::edit_window_bar(root);
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::from_rgb(15, 17, 20))).show(root, |ui| {
                for input in self.view.show(ui, &mut self.terminal) {
                    self.pipe.type_bytes(&input.serial_bytes(false, false));
                }
            });
        });
    }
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
            pixels: Vec::new(),
            core,
            locks: ImageLocks::default(),
            runner,
            message: None,
            phosphor: Vec::new(),
            last_frame: u64::MAX,
            speed: 0.0,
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

    /// (Re)create the machine from the configuration: a power cycle.
    fn power_on(&mut self) {
        let old = self.core.lock().machine.take();
        if let Some(mut m) = old {
            m.shutdown();
        }
        // The old machine's images are free again; take the new one's.
        self.locks = ImageLocks::default();
        let created = ImageLocks::acquire(self.cfg.images()).and_then(|locks| {
            self.locks = locks;
            machine::create(&self.cfg).map_err(|e| e.to_string())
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
            g.running = self.running();
            g.crashed = None;
            g.restart_timing = true;
        }
        self.wake_runner();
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

    /// Stop the machine for good: save its disks and end its thread.
    pub fn power_off(&mut self) {
        let machine = {
            let mut g = self.core.lock();
            g.stop = true;
            g.machine.take()
        };
        self.wake_runner();
        if let Some(mut m) = machine {
            m.shutdown();
        }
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
        let restart = super::settings::needs_restart(&self.cfg, &cfg);
        let floppy_changed = cfg.floppy != self.cfg.floppy;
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
        let (floppy, old_floppy) = (cfg.floppy.clone(), self.cfg.floppy.clone());
        self.cfg = Config { floppy: old_floppy, ..cfg };
        if floppy_changed {
            if let Err(e) = self.set_floppy(floppy) {
                self.note(format!("Cannot load the floppy: {e}"));
            }
        }
        if restart {
            self.note("Changes take effect when the machine is reset");
        }
        restart
    }

    /// Put `floppy` in the drive (None ejects), unless another running
    /// machine has that image; the configuration follows the drive.
    fn set_floppy(&mut self, floppy: Option<PathBuf>) -> Result<(), String> {
        let wanted = Config { floppy, ..self.cfg.clone() };
        // A lock is per holder, so the old hold goes before the new one is
        // taken, and comes back if the new one is refused.
        self.locks = ImageLocks::default();
        let loaded = ImageLocks::acquire(wanted.images()).and_then(|locks| {
            self.locks = locks;
            self.with_machine(|m| m.insert_floppy(wanted.floppy.as_deref())).unwrap_or(Ok(())).map_err(|e| e.to_string())
        });
        if loaded.is_ok() {
            self.cfg.floppy = wanted.floppy;
        } else {
            self.locks = ImageLocks::default();
            self.locks = ImageLocks::acquire(self.cfg.images()).unwrap_or_default();
        }
        loaded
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
            c => {
                let Core { machine, typist, .. } = &mut *self.core.lock();
                if let Some(m) = machine {
                    console::apply(m.as_mut(), typist, c);
                }
            }
        }
    }

    // ---- Each frame ----

    /// Snapshot only the changed rows. All colour conversion, texture uploads
    /// and window drawing run concurrently with the emulator.
    pub fn begin_frame(&mut self, ctx: &egui::Context, preview: bool) {
        let texture_size = self.texture.as_ref().map(|t| t.size());
        let headless = self.headless();
        let mut g = self.core.lock();
        self.speed = g.speed;
        if let Some(e) = g.crashed.take() {
            self.power = Power::Stopped(format!("Emulation stopped: {e}\nPower off and start the machine again."));
        }
        if !self.visible && !preview {
            return;
        }
        let Some(m) = g.machine.as_mut() else { return };
        self.mp = m.mp_code();
        self.halted = m.halted();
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
            super::keyboard::window(&ctx, &mut self.keyboard_open, self.cfg.model);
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
            let status = match (&self.power, self.mp) {
                (Power::Stopped(_), _) => "Stopped".into(),
                _ if self.halted.is_some() => self.halted.clone().unwrap_or_default(),
                (_, Some(mp)) => format!("MP {mp:04}"),
                (_, None) if self.cfg.model.has_mp() => "MP ----".into(),
                (Power::Paused, None) => "Paused".into(),
                (Power::Running, None) => String::new(),
            };
            ui.add(egui::Label::new(status).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let note = self.message.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(8));
                if let Some((msg, t)) = note {
                    widgets::quiet(ui, msg.clone());
                    ui.ctx().request_repaint_after(Duration::from_secs(8).saturating_sub(t.elapsed()));
                } else if self.captured {
                    let release = if cfg!(target_os = "macos") { "Cmd-Alt" } else { "Ctrl-Alt" };
                    widgets::quiet(ui, format!("{release} to release mouse"));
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
                    Held::Key(k) => m.key(k, false),
                    Held::Button(b) => m.mouse_button(b, false),
                }
            }
        });
    }

    fn input(&mut self, ctx: &egui::Context) {
        if self.confirm.is_some() || self.dialog.is_open() || !self.focused {
            self.release_held();
            return;
        }
        let (events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let captured = self.captured;
        // Ctrl+Alt (Cmd+Alt on macOS) lets go of the mouse.
        let chord = |m: &egui::Modifiers| m.alt && (m.ctrl || m.mac_cmd);
        let release = chord(&mods) && !chord(&self.mods) && captured;
        self.mods = mods;
        if events.is_empty() && !release {
            return;
        }
        let mut g = self.core.lock();
        let Some(m) = g.machine.as_mut() else { return };
        let held = &mut self.held;
        let mut hold = |h: Held, down: bool| {
            held.retain(|x| *x != h);
            if down {
                held.push(h);
            }
        };
        for e in events {
            match e {
                egui::Event::Key { key, physical_key, pressed, repeat: false, .. } => {
                    if let Some(k) = map_key(physical_key.unwrap_or(key)) {
                        hold(Held::Key(k), pressed);
                        m.key(k, pressed);
                    }
                }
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
                    hold(Held::Button(b), pressed);
                    m.mouse_button(b, pressed);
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

    // ---- Menus ----

    /// What the menus show for this machine.
    pub(crate) fn menu_state(&self) -> MenuState {
        MenuState {
            has_machine: true,
            selected: true,
            running: self.running(),
            model: self.cfg.model,
            boot: self.cfg.alternate_boot(),
            floppy: self.cfg.floppy.as_ref().map(|p| file_name(p)),
            hard_disk: self.cfg.hard_disk.as_ref().map(|p| file_name(p)),
            rigid_disk: !self.cfg.uses_trident(),
            pack_drives: PackDrive::menu_rows(&self.cfg),
            write_protect: self.cfg.floppy_write_protect,
            fullscreen: self.fullscreen,
            display: self.cfg.display,
            scanner: self.scanner.as_ref().map(|glass| glass.page().map(|p| p.name)),
            consoles: !self.consoles.is_empty(),
        }
    }

    /// Carry out a menu command.
    pub(crate) fn act(&mut self, ctx: &egui::Context, a: MenuAction) {
        let old_display = self.cfg.display;
        match a {
            MenuAction::StartStop => self.set_running(!self.running()),
            MenuAction::Consoles => {
                for c in &mut self.consoles {
                    c.open = true;
                    c.view.request_focus();
                }
            }
            MenuAction::Reset => self.power_on(),
            MenuAction::PowerOff => self.requests.push(Request::PowerOff),
            MenuAction::Boot(b) => {
                self.cfg.set_alternate_boot(b);
                self.save_config();
                self.note(format!("Alternate boot: {} (at the next reset)", self.cfg.alternate_boot_label().unwrap_or(b)));
            }
            MenuAction::FloppyLoad => self.open(Pick::Floppy),
            MenuAction::FloppyUnload => {
                let _ = self.set_floppy(None);
                self.save_config();
            }
            MenuAction::FloppyWriteProtect => {
                self.cfg.floppy_write_protect = !self.cfg.floppy_write_protect;
                self.save_config();
                self.note("Write protection applies to the next floppy loaded");
            }
            MenuAction::DiskLoad => self.open(Pick::RigidLoad),
            MenuAction::DiskNew(key) => self.open(Pick::RigidNew(key)),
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
            MenuAction::Keyboard => self.keyboard_open = true,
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
            Pick::RigidNew(_) => {
                let disks = folder.join("disks");
                let _ = std::fs::create_dir_all(&disks);
                let name = super::settings::new_disk_name(&disks);
                self.dialog = FileDialog::new().title("New Rigid Disk").initial_directory(disks).default_file_name(&name);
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
            Pick::ScanPage => match (crate::scan::load(&path), &self.scanner) {
                (Ok(p), Some(glass)) => {
                    let (w, h) = p.inches();
                    let placed = format!("On the scanner: {} ({w:.1} x {h:.1} in)", p.name);
                    glass.place(Some(p));
                    self.note(placed);
                }
                (Ok(_), None) => self.note("This machine has no scanner"),
                (Err(e), _) => self.note(format!("Cannot place {}: {e}", path.display())),
            },
            Pick::Floppy => match self.set_floppy(Some(path.clone())) {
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
            Pick::RigidNew(kind) => match machine::new_disk(self.cfg.model, kind, &path, self.cfg.host_id) {
                Ok(desc) => {
                    self.note(format!("Created {}: {desc}", file_name(&path)));
                    self.confirm("Loading the new rigid disk restarts the machine.", move |s| s.load_rigid(path));
                }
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
        self.power_off();
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Host key (by position, US layout) to Dunnock key.
fn map_key(k: egui::Key) -> Option<Key> {
    use egui::Key as E;
    Some(match k {
        E::A => Key::A, E::B => Key::B, E::C => Key::C, E::D => Key::D, E::E => Key::E, E::F => Key::F,
        E::G => Key::G, E::H => Key::H, E::I => Key::I, E::J => Key::J, E::K => Key::K, E::L => Key::L,
        E::M => Key::M, E::N => Key::N, E::O => Key::O, E::P => Key::P, E::Q => Key::Q, E::R => Key::R,
        E::S => Key::S, E::T => Key::T, E::U => Key::U, E::V => Key::V, E::W => Key::W, E::X => Key::X,
        E::Y => Key::Y, E::Z => Key::Z,
        E::Num0 => Key::Num0, E::Num1 => Key::Num1, E::Num2 => Key::Num2, E::Num3 => Key::Num3, E::Num4 => Key::Num4,
        E::Num5 => Key::Num5, E::Num6 => Key::Num6, E::Num7 => Key::Num7, E::Num8 => Key::Num8, E::Num9 => Key::Num9,
        E::Minus => Key::Minus, E::Equals | E::Plus => Key::Equals, E::OpenBracket => Key::LBracket, E::CloseBracket => Key::RBracket,
        E::Semicolon => Key::Semicolon, E::Quote => Key::Quote, E::Backtick => Key::Backquote, E::Backslash => Key::Backslash,
        E::Comma => Key::Comma, E::Period => Key::Period, E::Slash => Key::Slash, E::Space => Key::Space,
        E::Enter => Key::Return, E::Backspace => Key::Backspace, E::Tab => Key::Tab, E::Escape => Key::Escape,
        E::F1 => Key::F1, E::F2 => Key::F2, E::F3 => Key::F3, E::F4 => Key::F4, E::F5 => Key::F5, E::F6 => Key::F6,
        E::F7 => Key::F7, E::F8 => Key::F8, E::F9 => Key::F9, E::F10 => Key::F10, E::F11 => Key::F11, E::F12 => Key::F12,
        E::ArrowUp => Key::Up, E::ArrowDown => Key::Down, E::ArrowLeft => Key::Left, E::ArrowRight => Key::Right,
        E::Home => Key::Home, E::End => Key::End, E::PageUp => Key::PageUp, E::PageDown => Key::PageDown,
        E::Insert => Key::Insert, E::Delete => Key::Delete,
        // Modifier keys arrive as their own physical keys, left and right apart.
        E::ShiftLeft => Key::LShift, E::ShiftRight => Key::RShift,
        E::ControlLeft => Key::LCtrl, E::ControlRight => Key::RCtrl,
        E::AltLeft => Key::LAlt, E::AltRight => Key::RAlt,
        E::SuperLeft => Key::LMeta, E::SuperRight => Key::RMeta,
        E::CapsLock => Key::CapsLock, E::Pause => Key::Pause,
        E::PrintScreen => Key::PrintScreen, E::ScrollLock => Key::ScrollLock, E::NumLock => Key::NumLock,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a stand-in machine was asked to do, in order.
    #[derive(Clone, Debug, PartialEq)]
    enum Seen {
        Key(Key, bool),
        Button(MouseButton, bool),
        Shutdown,
    }

    /// A machine that only keeps time and a record; `fail` makes its
    /// emulation panic.
    struct Fake {
        now: u64,
        fb: crate::video::Framebuffer,
        seen: Arc<parking_lot::Mutex<Vec<Seen>>>,
        fail: bool,
    }

    impl Machine for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn run_for(&mut self, ns: u64) {
            assert!(!self.fail, "emulation failed");
            self.now += ns;
        }
        fn now_ns(&self) -> u64 {
            self.now
        }
        fn framebuffer(&self) -> &crate::video::Framebuffer {
            &self.fb
        }
        fn key(&mut self, key: Key, down: bool) {
            self.seen.lock().push(Seen::Key(key, down));
        }
        fn mouse_move(&mut self, _: i32, _: i32) {}
        fn mouse_button(&mut self, button: MouseButton, down: bool) {
            self.seen.lock().push(Seen::Button(button, down));
        }
        fn mp_code(&self) -> Option<u16> {
            None
        }
        fn insert_floppy(&mut self, _: Option<&Path>) -> std::io::Result<()> {
            Ok(())
        }
        fn shutdown(&mut self) {
            self.seen.lock().push(Seen::Shutdown);
        }
        fn status(&self) -> String {
            String::new()
        }
        fn reset(&mut self) {}
    }

    /// A paused session whose machine is a `Fake`, and the fake's record.
    fn fake_session(name: &str, fail: bool) -> (Session, Arc<parking_lot::Mutex<Vec<Seen>>>) {
        let mut session = Session::start(name.into(), Config { throttle: false, ..Config::default() });
        session.set_running(false);
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let fake = Fake { now: 0, fb: crate::video::Framebuffer::new(8, 8), seen: seen.clone(), fail };
        session.core.lock().machine = Some(Box::new(fake));
        (session, seen)
    }

    fn wait_for(what: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !what() {
            assert!(Instant::now() < deadline, "timed out");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_crashed_machine_saves_its_disks_and_reset_brings_it_back_running() {
        let (mut session, seen) = fake_session("crash-test", true);
        session.set_running(true);
        wait_for(|| session.core.lock().crashed.is_some());
        wait_for(|| *seen.lock() == [Seen::Shutdown]);
        session.begin_frame(&egui::Context::default(), false);
        assert!(session.error().is_some_and(|e| e.contains("emulation failed")));
        session.reset();
        assert!(session.power == Power::Running && session.core.lock().running);
        session.power_off();
    }

    /// Two library entries naming one disk could both be started, each
    /// saving over the other.
    #[test]
    fn a_second_machine_cannot_start_on_a_disk_in_use() {
        let dir = std::env::temp_dir().join(format!("dunnock-shared-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("shared.dsk");
        machine::new_disk(Model::Daybreak, "st4026", &disk, 0xaa01_2345).unwrap();
        let cfg = || Config { model: Model::Daybreak, hard_disk: Some(disk.clone()), throttle: false, ..Config::default() };
        let mut first = Session::start("lock-first".into(), cfg());
        assert_eq!(first.power, Power::Running);
        let mut second = Session::start("lock-second".into(), cfg());
        assert_eq!(second.error(), Some("shared.dsk is in use by another running machine"));
        // A floppy in the other machine's drive is refused the same way.
        let floppy = dir.join("f.img");
        std::fs::write(&floppy, vec![0u8; 368_640]).unwrap();
        let mut third = Session::start("lock-third".into(), Config { model: Model::Daybreak, throttle: false, ..Config::default() });
        first.set_floppy(Some(floppy.clone())).unwrap();
        assert!(third.set_floppy(Some(floppy.clone())).is_err() && third.cfg.floppy.is_none());
        first.set_floppy(None).unwrap();
        third.set_floppy(Some(floppy)).unwrap();
        // Power off frees the disk: the second machine starts on a reset.
        first.power_off();
        second.reset();
        assert_eq!(second.power, Power::Running);
        second.power_off();
        third.power_off();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The glass was one for the whole application: a page placed from
    /// one machine's window lay on every machine's scanner.
    #[test]
    fn each_machine_has_its_own_scanner_glass() {
        use crate::machine::daybreak::sysconfig::LaserOption;
        let scanner = |name: &str| {
            let mut cfg = Config { model: Model::Daybreak, throttle: false, ..Config::default() };
            cfg.daybreak.set_laser_option(LaserOption::Spo);
            let mut session = Session::start(name.into(), cfg);
            session.set_running(false);
            session
        };
        let (mut a, mut b) = (scanner("glass-a"), scanner("glass-b"));
        let page = crate::scan::ScanPage { name: "memo.pbm".into(), width: 8, height: 1, bits: vec![0xff] };
        a.scanner.as_ref().unwrap().place(Some(page));
        assert_eq!(a.menu_state().scanner, Some(Some("memo.pbm".into())));
        assert_eq!(b.menu_state().scanner, Some(None));
        a.reset();
        assert_eq!(a.menu_state().scanner, Some(Some("memo.pbm".into())), "the page stays through a power cycle");
        let mut plain = Session::start("glass-none".into(), Config { model: Model::Daybreak, ..Config::default() });
        assert_eq!(plain.menu_state().scanner, None);
        for s in [&mut a, &mut b, &mut plain] {
            s.power_off();
        }
    }

    #[test]
    fn console_input_waits_while_the_machine_is_paused() {
        let (mut session, seen) = fake_session("typist-test", false);
        session.console(console::Command::Type("aB".into()));
        session.console(console::Command::Click(MouseButton::Left));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(session.with_machine(|m| m.now_ns()), Some(0), "a paused machine does not run");
        assert!(seen.lock().is_empty());
        session.set_running(true);
        wait_for(|| seen.lock().len() == 8);
        let (k, b) = (Seen::Key, Seen::Button);
        let typed = [k(Key::A, true), k(Key::A, false), k(Key::LShift, true), k(Key::B, true), k(Key::B, false), k(Key::LShift, false)];
        assert_eq!(seen.lock()[..6], typed);
        assert_eq!(seen.lock()[6..], [b(MouseButton::Left, true), b(MouseButton::Left, false)]);
        session.power_off();
    }

    #[test]
    fn keys_held_are_released_when_the_window_stops_listening() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let (mut session, seen) = fake_session("held-test", false);
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let frame = |session: &mut Session, focused, events| {
            let input = egui::RawInput { focused, events, ..Default::default() };
            ctx.run_ui(input, |ui| session.window(ui)).textures_delta.clear();
        };
        // The focus goes elsewhere with keys down: no release will come.
        frame(&mut session, true, vec![press(egui::Key::AltLeft), press(egui::Key::A)]);
        assert_eq!(*seen.lock(), [Seen::Key(Key::LAlt, true), Seen::Key(Key::A, true)]);
        frame(&mut session, false, vec![]);
        assert_eq!(seen.lock()[2..], [Seen::Key(Key::LAlt, false), Seen::Key(Key::A, false)]);
        // A question in front of the machine takes the keyboard the same way.
        frame(&mut session, true, vec![press(egui::Key::B)]);
        session.confirm = Some(("Sure?".into(), Box::new(|_| {})));
        frame(&mut session, true, vec![]);
        assert_eq!(seen.lock()[4..], [Seen::Key(Key::B, true), Seen::Key(Key::B, false)]);
        frame(&mut session, true, vec![]);
        assert_eq!(seen.lock().len(), 6, "released once");
        session.power_off();
    }

    #[test]
    fn pack_drive_rows_follow_their_configuration() {
        let row = |drive, image: Option<&str>, kind| PackRow { drive, image: image.map(String::from), kind };
        let mut cfg = Config { model: Model::Alto, ..Default::default() };
        assert_eq!(PackDrive::configured(&cfg), vec![PackDrive::Diablo1]);
        cfg.options.insert("alto.trident2".into(), "packs/ifs.dk".into());
        cfg.options.insert("alto.trident0".into(), String::new());
        assert_eq!(PackDrive::configured(&cfg), vec![PackDrive::Diablo1, PackDrive::Trident(0), PackDrive::Trident(2)]);
        assert_eq!(
            PackDrive::menu_rows(&cfg),
            vec![row(PackDrive::Diablo1, None, "Diablo"), row(PackDrive::Trident(0), None, "Trident"), row(PackDrive::Trident(2), Some("ifs.dk"), "Trident")]
        );
        assert_eq!(row(PackDrive::Trident(2), Some("ifs.dk"), "Trident").text(), "    2: ifs.dk (Trident)");
        cfg.model = Model::Dandelion;
        assert!(PackDrive::configured(&cfg).is_empty());
    }

    #[test]
    fn dandelion_trident_units_are_menu_rows_in_trident_mode() {
        let dir = std::env::temp_dir().join(format!("dunnock-packrows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t300 = dir.join("big.dsk");
        // Only the header is looked at.
        std::fs::write(&t300, b"DUNTRID1\x02").unwrap();
        let mut cfg = Config { model: Model::Dandelion, ..Default::default() };
        cfg.trident_disks[1] = Some(t300.clone());
        assert!(PackDrive::configured(&cfg).is_empty(), "rigid mode lists no Trident units");
        cfg.trident_controller = true;
        let rows = PackDrive::menu_rows(&cfg);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].text(), "    0: No pack (Trident)");
        assert_eq!(rows[1].text(), "    1: big.dsk (T-300)");
        assert_eq!(PackDrive::DlionTrident(1).image(&cfg), Some(t300.clone()));
        assert!(PackDrive::DlionTrident(0).refuse(&t300).is_none());
        let rigid = dir.join("rigid.rd");
        std::fs::write(&rigid, [0u8; 64]).unwrap();
        assert!(PackDrive::DlionTrident(0).refuse(&rigid).unwrap().contains("not a Trident pack"));
        PackDrive::DlionTrident(1).set(&mut cfg, None);
        assert_eq!(cfg.trident_disks[1], None);
        let st = MenuState::idle(Some(&cfg));
        assert!(!st.rigid_disk);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn view_menu_and_display_settings_share_a_saved_profile() {
        let ctx = egui::Context::default();
        let path = std::env::temp_dir().join(format!("dunnock-display-{}.cfg", std::process::id()));
        let cfg = Config { path: Some(path.clone()), ..Default::default() };
        let mut session = Session::start("menu-test".into(), cfg);
        session.set_running(false);
        session.act(&ctx, MenuAction::Scale(3));
        session.act(&ctx, MenuAction::Linear(true));
        session.act(&ctx, MenuAction::FreeStretch);
        session.act(&ctx, MenuAction::StatusBar);
        let (mut saved, warnings) = Config::load(&path);
        std::fs::remove_file(path).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(saved.display.scale, 3.);
        assert!(saved.display.linear && saved.display.free_stretch && !saved.display.status_bar);
        assert_eq!(session.menu_state().display, saved.display);
        saved.display.linear = false;
        saved.display.free_stretch = false;
        saved.display.scale = 1.25;
        let options = saved.display;
        assert!(!session.apply_settings(saved));
        assert_eq!(session.menu_state().display, options);
    }

    #[test]
    fn window_paints_the_guest_at_physical_scale_and_tracks_native_fullscreen() {
        use egui::{pos2, vec2, Rect, TextureOptions, ViewportCommand};
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut session = Session::start("display-test".into(), Config::default());
        session.set_running(false);
        session.begin_frame(&ctx, false);
        let texture = session.texture.as_ref().unwrap();
        let id = texture.id();
        let raster = texture.size_vec2();
        session.cfg.display.linear = true;
        let draw = |session: &mut Session, dpi, size, fullscreen| {
            let mut input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0., 0.), size)),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.native_pixels_per_point = Some(dpi);
            viewport.fullscreen = Some(fullscreen);
            let mut output = ctx.run_ui(input, |ui| session.window(ui));
            let image = output.shapes.iter().find(|s| s.shape.texture_id() == id).unwrap();
            let rect = image.shape.visual_bounding_rect();
            let clip = image.clip_rect;
            let commands = output.viewport_output[&egui::ViewportId::ROOT].commands.clone();
            output.textures_delta.clear();
            assert_eq!(session.fullscreen, fullscreen);
            (rect, clip, commands)
        };
        let menu = menu_bar_height(&ctx);
        for dpi in [1., 1.25, 2.] {
            for scale in [0.5, 1., 1.25, 1.5, 2., 3., 4., 5.] {
                session.cfg.display.scale = scale;
                let size = session.cfg.display.window_size(raster, dpi, menu);
                let (picture, clip, _) = draw(&mut session, dpi, size, false);
                assert!((picture.size() * dpi - (raster * scale).round()).abs().max_elem() < 0.1);
                assert!(clip.expand(1.0 / dpi).contains_rect(picture), "{clip:?} clips {picture:?}");
                assert_eq!(session.sampling == TextureOptions::NEAREST, scale.fract() == 0.);
            }
        }
        session.cfg.display.scale = 2.;
        session.cfg.display.status_bar = false;
        session.cfg.display.preserve_aspect_ratio = false;
        let size = vec2(983., 721.);
        let (picture, _, commands) = draw(&mut session, 1., size, true);
        assert_eq!(picture.size(), size - vec2(0., menu));
        assert!(commands.iter().all(|c| !matches!(c, ViewportCommand::InnerSize(_))));
        let fixed = session.cfg.display.window_size(raster, 1., menu);
        let (_, _, commands) = draw(&mut session, 1., fixed, false);
        assert!(commands.contains(&ViewportCommand::InnerSize(fixed)));
        session.cfg.display.free_stretch = true;
        let (picture, _, commands) = draw(&mut session, 1., size, false);
        assert_eq!(picture.size(), size - vec2(0., menu));
        assert!(commands.contains(&ViewportCommand::Resizable(true)));
        session.cfg.display.preserve_aspect_ratio = true;
        let (picture, _, _) = draw(&mut session, 1., size, false);
        assert!((picture.aspect_ratio() - raster.x / raster.y).abs() < 0.003);
        assert!((picture.center().x - size.x / 2.).abs() <= 0.5);
    }

    #[test]
    fn runner_progresses_during_a_frame_and_parks_on_pause() {
        let cfg = Config { throttle: false, ..Config::default() };
        let mut session = Session::start("runner-test".into(), cfg);
        let ctx = egui::Context::default();
        session.begin_frame(&ctx, false);
        let time = |s: &mut Session| s.with_machine(|m| m.now_ns()).unwrap();
        let start = time(&mut session);
        let deadline = Instant::now() + Duration::from_secs(5);
        while time(&mut session) == start {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        session.set_running(false);
        let paused = time(&mut session);
        session.begin_frame(&ctx, false);
        assert_eq!(time(&mut session), paused);
        session.set_running(true);
        while time(&mut session) == paused {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        session.power_off();
    }
}
