//! The windowed front end (egui/eframe), modelled on Darkstar's: a System
//! menu to start, stop and reset the machine, choose the alternate boot
//! device, load floppies and rigid disks (or create new ones), open the
//! configuration dialog and go full screen; a status bar with the
//! maintenance-panel code, run state and speed; click the display to capture
//! the mouse and keyboard, press Ctrl+Alt (Cmd+Alt on macOS) to release them.

use crate::config::{BootDevice, Config, DateTime, NetInterface, TodMode};
use crate::frontend::console;
use crate::input::{Key, MouseButton};
use crate::machine::daybreak::sysconfig::{self, Kind};
use crate::machine::{self, Machine, Model};
use eframe::egui;
use egui_file_dialog::FileDialog;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The machine and its run state, shared with the runner thread.  The UI
/// takes the machine for the length of a frame and puts it back; between
/// frames the runner runs it, so it keeps running when the window gets no
/// frames (hidden, minimised or covered).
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
}

/// The runner thread: runs the machine in real time (or flat out).
fn runner(core: Arc<std::sync::Mutex<Core>>, beep: Arc<AtomicU32>) {
    loop {
        let throttle;
        {
            let mut g = core.lock().unwrap();
            if g.stop {
                return;
            }
            let now = Instant::now();
            if g.restart_timing {
                g.restart_timing = false;
                g.last_tick = now;
                g.speed_window = (now, g.machine.as_ref().map(|m| m.now_ns()).unwrap_or(0));
            }
            throttle = g.throttle;
            let running = g.running;
            if running && g.machine.is_none() {
                // The UI has the machine for a frame: the time it holds it
                // is run when it comes back.
                drop(g);
                std::thread::sleep(Duration::from_micros(200));
                continue;
            }
            let real = now.duration_since(g.last_tick).min(Duration::from_millis(100));
            g.last_tick = now;
            let (t0, ns0) = g.speed_window;
            if let (true, Some(m)) = (running, g.machine.as_mut()) {
                if throttle {
                    m.run_for(real.as_nanos() as u64);
                } else {
                    let budget = Instant::now() + Duration::from_millis(10);
                    while Instant::now() < budget {
                        m.run_for(2_000_000);
                    }
                }
                beep.store((m.beeper().unwrap_or(0.0) as f32).to_bits(), Ordering::Relaxed);
                let dt = t0.elapsed().as_secs_f64();
                if dt >= 1.0 {
                    let ns = m.now_ns();
                    g.speed = ns.saturating_sub(ns0) as f64 / 1e9 / dt;
                    g.speed_window = (Instant::now(), ns);
                }
            } else {
                beep.store(0f32.to_bits(), Ordering::Relaxed);
            }
        }
        // Let the UI in; in real time, wake about every millisecond.
        std::thread::sleep(if throttle { Duration::from_millis(1) } else { Duration::from_micros(50) });
    }
}

/// On macOS the menu lives in the system menu bar.
const NATIVE_MENU: bool = cfg!(target_os = "macos");

/// A menu command.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MenuAction {
    StartStop,
    Reset,
    Boot(BootDevice),
    FloppyLoad,
    FloppyUnload,
    FloppyWriteProtect,
    DiskLoad,
    DiskNew(&'static str),
    DiskUnload,
    Configuration,
    FullScreen,
    Screenshot,
    Exit,
    Keyboard,
    About,
    ScanPlace,
    ScanRemove,
}

/// Start the window with `cfg`; returns when the window is closed.
pub fn run(cfg: Config) {
    console::catch_signals();
    let scale = cfg.display_scale.max(1) as f32;
    let (w, h) = match cfg.model {
        Model::Dandelion => (1088.0, 860.0),
        _ => (1216.0, 925.0),
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title("Dunnock")
        .with_inner_size([w * scale, h * scale + 52.0])
        .with_min_inner_size([480.0, 360.0]);
    // On macOS the Dock shows the bundle's icon, and the window sets none
    // (eframe would otherwise replace it with its own at run time).
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_icon(egui::IconData::default());
    #[cfg(not(target_os = "macos"))]
    let viewport = viewport.with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../../packaging/icon-256.png")).unwrap_or_default());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    if let Err(e) = eframe::run_native("Dunnock", options, Box::new(move |cc| Ok(Box::new(App::new(cc, cfg))))) {
        eprintln!("dunnock: cannot open a window ({e}); use --headless");
        std::process::exit(1);
    }
}

/// What a file dialog was opened for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Floppy,
    RigidLoad,
    RigidNew(&'static str),
    RomDir,
    Eeprom,
    ScanPage,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    System,
    Ethernet,
    Display,
    Time,
    Daybreak,
}

struct App {
    cfg: Config,
    machine: Option<Box<dyn Machine>>,
    running: bool,
    error: Option<String>,
    message: Option<(String, Instant)>,
    tex: Option<egui::TextureHandle>,
    phosphor: Vec<f32>,
    last_frame_ns: u64,
    speed: f64,
    core: Arc<std::sync::Mutex<Core>>,
    runner: Option<std::thread::JoinHandle<()>>,
    /// macOS: the activity that keeps App Nap away while the window is open.
    #[cfg(target_os = "macos")]
    _activity: Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>,
    captured: bool,
    mods: egui::Modifiers,
    fullscreen: bool,
    pending_resize: Option<egui::Vec2>,
    /// Height of the menu and status bars, as last drawn.
    chrome: f32,
    /// The display size the window was last fitted to.
    fitted: Option<(usize, usize, u32)>,
    dialog: FileDialog,
    pick: Option<Pick>,
    // Configuration dialog state: an edited copy of the configuration.
    config_open: bool,
    edit: Config,
    tab: Tab,
    host_id_text: String,
    bad_pages_text: String,
    // Confirmation for actions that power-cycle the machine.
    confirm: Option<(String, Box<dyn FnOnce(&mut App)>)>,
    about_open: bool,
    keyboard_open: bool,
    #[cfg(target_os = "macos")]
    native_menu: Option<super::macmenu::NativeMenu>,
    cmds: std::sync::mpsc::Receiver<console::Command>,
    beep: Arc<AtomicU32>,
    _audio: Option<cpal::Stream>,
}

impl App {
    fn new(cc: &eframe::CreationContext, cfg: Config) -> App {
        // Menu and status bars follow the host's light or dark theme.
        cc.egui_ctx.set_theme(egui::ThemePreference::System);
        let beep = Arc::new(AtomicU32::new(0));
        let audio = start_audio(beep.clone());
        let mut app = App {
            edit: cfg.clone(),
            cfg,
            machine: None,
            running: false,
            error: None,
            message: None,
            tex: None,
            phosphor: Vec::new(),
            last_frame_ns: u64::MAX,
            core: Arc::new(std::sync::Mutex::new(Core {
                machine: None,
                running: false,
                throttle: true,
                restart_timing: true,
                last_tick: Instant::now(),
                speed: 0.0,
                speed_window: (Instant::now(), 0),
                stop: false,
            })),
            runner: None,
            #[cfg(target_os = "macos")]
            _activity: {
                use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
                let reason = NSString::from_str("Emulating a Xerox workstation");
                Some(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &reason))
            },
            speed: 0.0,
            captured: false,
            mods: egui::Modifiers::NONE,
            fullscreen: false,
            pending_resize: None,
            chrome: 0.0,
            fitted: None,
            dialog: FileDialog::new(),
            pick: None,
            config_open: false,
            tab: Tab::System,
            host_id_text: String::new(),
            bad_pages_text: String::new(),
            confirm: None,
            about_open: false,
            keyboard_open: false,
            #[cfg(target_os = "macos")]
            native_menu: super::macmenu::NativeMenu::install(),
            cmds: console::spawn_stdin(),
            beep,
            _audio: audio,
        };
        app.power_on();
        if app.cfg.start && app.machine.is_some() {
            app.running = true;
        }
        app
    }

    /// (Re)create the machine from the configuration: a power cycle.
    fn power_on(&mut self) {
        if let Some(m) = self.machine.as_mut() {
            m.shutdown();
        }
        self.machine = None;
        self.last_frame_ns = u64::MAX;
        match machine::create(&self.cfg) {
            Ok(m) => {
                self.machine = Some(m);
                self.error = None;
            }
            Err(e) => {
                self.running = false;
                self.error = Some(e.to_string());
            }
        }
        self.core.lock().unwrap().restart_timing = true;
    }

    fn note(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    fn save_config(&mut self) {
        if let Err(e) = self.cfg.save(None) {
            self.note(format!("Could not save the configuration: {e}"));
        }
    }

    /// Run the machine for the real time elapsed since the last frame (or as
    /// much as fits in a frame when unthrottled).
    fn handle_console(&mut self, ctx: &egui::Context) {
        if console::stop_requested() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        while let Ok(c) = self.cmds.try_recv() {
            match c {
                console::Command::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                console::Command::EndOfInput => {}
                console::Command::Reset => self.power_on(),
                c => {
                    if let Some(m) = self.machine.as_mut() {
                        console::apply(m.as_mut(), c);
                    }
                }
            }
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context) {
        let Some(m) = self.machine.as_mut() else { return };
        let fb = m.framebuffer();
        let n = fb.width * fb.height;
        let mut rgba = Vec::with_capacity(n * 4);
        if self.cfg.slow_phosphor {
            if self.phosphor.len() != n {
                self.phosphor = vec![0.0; n];
            }
            for (p, &px) in self.phosphor.iter_mut().zip(&fb.pixels) {
                let v = (px & 0xff) as f32;
                *p = if v >= *p { v } else { *p * 0.55 + v * 0.45 };
                let b = *p as u8;
                rgba.extend_from_slice(&[b, b, b, 255]);
            }
        } else {
            for &px in &fb.pixels {
                rgba.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, px as u8, 255]);
            }
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([fb.width, fb.height], &rgba);
        match &mut self.tex {
            Some(t) => t.set(img, egui::TextureOptions::NEAREST),
            None => self.tex = Some(ctx.load_texture("screen", img, egui::TextureOptions::NEAREST)),
        }
    }

    // ---- Input ----

    fn set_capture(&mut self, ctx: &egui::Context, on: bool) {
        self.captured = on;
        // macOS can only lock the pointer, not confine it (a confined
        // grab is ignored there and the pointer leaves at the window's
        // edge); movement arrives as raw deltas either way.
        let grab = if cfg!(target_os = "macos") { egui::CursorGrab::Locked } else { egui::CursorGrab::Confined };
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if on { grab } else { egui::CursorGrab::None }));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!on));
    }

    fn input(&mut self, ctx: &egui::Context) {
        if self.config_open || self.confirm.is_some() || *self.dialog.state() == egui_file_dialog::DialogState::Open {
            return;
        }
        let (events, mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let Some(m) = self.machine.as_mut() else { return };
        // Ctrl+Alt (Cmd+Alt on macOS) lets go of the mouse.
        let chord = |m: &egui::Modifiers| m.alt && (m.ctrl || m.mac_cmd);
        let release_chord = chord(&mods) && !chord(&self.mods);
        self.mods = mods;
        let mut release = false;
        for e in events {
            match e {
                egui::Event::Key { key, physical_key, pressed, repeat, .. } => {
                    if repeat {
                        continue;
                    }
                    if let Some(k) = map_key(physical_key.unwrap_or(key)) {
                        m.key(k, pressed);
                    }
                }
                egui::Event::MouseMoved(d) if self.captured => {
                    m.mouse_move(d.x.round() as i32, d.y.round() as i32);
                }
                egui::Event::PointerButton { button, pressed, .. } if self.captured => {
                    let b = match button {
                        egui::PointerButton::Primary => MouseButton::Left,
                        egui::PointerButton::Secondary => MouseButton::Right,
                        egui::PointerButton::Middle => MouseButton::Middle,
                        _ => continue,
                    };
                    m.mouse_button(b, pressed);
                }
                _ => {}
            }
        }
        if release_chord && self.captured {
            release = true;
        }
        if release {
            self.set_capture(ctx, false);
        }
    }

    // ---- Menus ----

    /// Keep the macOS menu bar in step and carry out what was chosen there.
    #[cfg(target_os = "macos")]
    fn native_menu_frame(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.native_menu.as_mut() else { return };
        let actions = menu.take_actions();
        menu.refresh(super::macmenu::MenuState {
            has_machine: self.machine.is_some(),
            running: self.running,
            model: self.cfg.model,
            boot: self.cfg.boot,
            floppy: self.cfg.floppy.as_ref().map(|p| file_name(p)),
            hard_disk: self.cfg.hard_disk.as_ref().map(|p| file_name(p)),
            write_protect: self.cfg.floppy_write_protect,
            fullscreen: self.fullscreen,
            scanner: (self.cfg.model != Model::Dandelion && self.cfg.daybreak.laser_option() == sysconfig::LaserOption::Spo).then(|| crate::scan::page().map(|p| p.name)),
        });
        for a in actions {
            self.act(ctx, a);
        }
    }

    /// Carry out a menu command (from the in-window menu or the macOS menu bar).
    fn act(&mut self, ctx: &egui::Context, a: MenuAction) {
        match a {
            MenuAction::StartStop => {
                if self.machine.is_some() {
                    self.running = !self.running;
                    self.core.lock().unwrap().restart_timing = true;
                }
            }
            MenuAction::Reset => self.power_on(),
            MenuAction::Boot(b) => {
                self.cfg.boot = b;
                self.save_config();
                self.note(format!("Alternate boot: {} (at the next reset)", b.label()));
            }
            MenuAction::FloppyLoad => {
                self.pick = Some(Pick::Floppy);
                self.dialog.pick_file();
            }
            MenuAction::FloppyUnload => {
                if let Some(m) = self.machine.as_mut() {
                    let _ = m.insert_floppy(None);
                }
                self.cfg.floppy = None;
                self.save_config();
            }
            MenuAction::FloppyWriteProtect => {
                self.cfg.floppy_write_protect = !self.cfg.floppy_write_protect;
                self.save_config();
                self.note("Write protection applies to the next floppy loaded");
            }
            MenuAction::DiskLoad => {
                self.pick = Some(Pick::RigidLoad);
                self.dialog.pick_file();
            }
            MenuAction::DiskNew(key) => {
                self.pick = Some(Pick::RigidNew(key));
                self.dialog.save_file();
            }
            MenuAction::DiskUnload => {
                self.confirm("Unloading the rigid disk restarts the system.", |a| {
                    a.cfg.hard_disk = None;
                    a.save_config();
                    a.power_on();
                });
            }
            MenuAction::Configuration => self.open_config(),
            MenuAction::FullScreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            MenuAction::Screenshot => self.screenshot(),
            MenuAction::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            MenuAction::Keyboard => self.keyboard_open = true,
            MenuAction::About => self.about_open = true,
            MenuAction::ScanPlace => {
                self.pick = Some(Pick::ScanPage);
                self.dialog.pick_file();
            }
            MenuAction::ScanRemove => {
                crate::scan::place(None);
                self.note("Scanner glass cleared".to_string());
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut chosen = None;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.add_enabled(self.machine.is_some(), egui::Button::new(if self.running { "Stop" } else { "Start" })).clicked() {
                    chosen = Some(MenuAction::StartStop);
                    ui.close();
                }
                if ui.button("Reset").clicked() {
                    chosen = Some(MenuAction::Reset);
                    ui.close();
                }
                ui.menu_button("Alternate Boot", |ui| {
                    for b in BootDevice::ALL {
                        if self.cfg.model != Model::Dandelion && b.dandelion_only() {
                            continue;
                        }
                        if ui.radio(self.cfg.boot == b, b.label()).clicked() {
                            chosen = Some(MenuAction::Boot(b));
                            ui.close();
                        }
                    }
                });
                ui.separator();
                ui.menu_button("Floppy Disk", |ui| {
                    let label = self.cfg.floppy.as_ref().map(|p| file_name(p)).unwrap_or_else(|| "No floppy loaded".into());
                    ui.label(egui::RichText::new(label).weak());
                    if ui.button("Load...").clicked() {
                        chosen = Some(MenuAction::FloppyLoad);
                        ui.close();
                    }
                    if ui.add_enabled(self.cfg.floppy.is_some(), egui::Button::new("Unload")).clicked() {
                        chosen = Some(MenuAction::FloppyUnload);
                        ui.close();
                    }
                    let mut wp = self.cfg.floppy_write_protect;
                    if ui.checkbox(&mut wp, "Write Protect").changed() {
                        chosen = Some(MenuAction::FloppyWriteProtect);
                    }
                });
                ui.menu_button("Hard Disk", |ui| {
                    let label = self.cfg.hard_disk.as_ref().map(|p| file_name(p)).unwrap_or_else(|| "No hard drive loaded".into());
                    ui.label(egui::RichText::new(label).weak());
                    if ui.button("Load...").clicked() {
                        chosen = Some(MenuAction::DiskLoad);
                        ui.close();
                    }
                    ui.menu_button("New", |ui| {
                        for (key, desc) in machine::disk_types(self.cfg.model) {
                            if ui.button(desc).clicked() {
                                chosen = Some(MenuAction::DiskNew(key));
                                ui.close();
                            }
                        }
                    });
                    if ui.add_enabled(self.cfg.hard_disk.is_some(), egui::Button::new("Unload")).clicked() {
                        chosen = Some(MenuAction::DiskUnload);
                        ui.close();
                    }
                });
                if self.cfg.model != Model::Dandelion && self.cfg.daybreak.laser_option() == sysconfig::LaserOption::Spo {
                    ui.menu_button("Scanner", |ui| {
                        let label = crate::scan::page().map(|p| p.name).unwrap_or_else(|| "No page on the glass".into());
                        ui.label(egui::RichText::new(label).weak());
                        if ui.button("Place Page...").clicked() {
                            chosen = Some(MenuAction::ScanPlace);
                            ui.close();
                        }
                        if ui.add_enabled(crate::scan::page().is_some(), egui::Button::new("Remove Page")).clicked() {
                            chosen = Some(MenuAction::ScanRemove);
                            ui.close();
                        }
                    });
                }
                ui.separator();
                if ui.button("Configuration...").clicked() {
                    chosen = Some(MenuAction::Configuration);
                    ui.close();
                }
                let mut fs = self.fullscreen;
                if ui.checkbox(&mut fs, "Full Screen").clicked() {
                    chosen = Some(MenuAction::FullScreen);
                    ui.close();
                }
                if ui.button("Save Screenshot").clicked() {
                    chosen = Some(MenuAction::Screenshot);
                    ui.close();
                }
                ui.separator();
                if ui.button("Exit").clicked() {
                    chosen = Some(MenuAction::Exit);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("Keyboard...").clicked() {
                    chosen = Some(MenuAction::Keyboard);
                    ui.close();
                }
                if ui.button("About...").clicked() {
                    chosen = Some(MenuAction::About);
                    ui.close();
                }
            });
        });
        if let Some(a) = chosen {
            self.act(ctx, a);
        }
    }

    fn confirm(&mut self, msg: &str, f: impl FnOnce(&mut App) + 'static) {
        if self.machine.is_some() && self.running {
            self.confirm = Some((format!("{msg} Continue?"), Box::new(f)));
        } else {
            f(self);
        }
    }

    fn screenshot(&mut self) {
        let Some(m) = self.machine.as_mut() else { return };
        m.refresh_display();
        let name = format!("dunnock-{}.png", DateTime::now().to_string().replace([' ', ':'], "-"));
        match std::fs::write(&name, m.framebuffer().to_png()) {
            Ok(()) => self.note(format!("Saved {name}")),
            Err(e) => self.note(format!("Screenshot: {e}")),
        }
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        match pick {
            Pick::ScanPage => match crate::scan::load(&path) {
                Ok(p) => {
                    let (w, h) = p.inches();
                    self.note(format!("On the scanner: {} ({w:.1} x {h:.1} in)", p.name));
                    crate::scan::place(Some(p));
                }
                Err(e) => self.note(format!("Cannot place {}: {e}", path.display())),
            },
            Pick::Floppy => {
                let r = match self.machine.as_mut() {
                    Some(m) => m.insert_floppy(Some(&path)),
                    None => Ok(()),
                };
                match r {
                    Ok(()) => {
                        self.cfg.floppy = Some(path);
                        self.save_config();
                    }
                    Err(e) => self.note(format!("Cannot load {}: {e}", path.display())),
                }
            }
            Pick::RigidLoad => self.confirm("Loading a rigid disk restarts the system.", move |a| {
                a.cfg.hard_disk = Some(path);
                if a.cfg.model != Model::Dandelion {
                    a.cfg.daybreak.disk_auto = true;
                }
                a.save_config();
                a.power_on();
            }),
            Pick::RigidNew(kind) => match machine::new_disk(self.cfg.model, kind, &path, self.cfg.host_id) {
                Ok(desc) => {
                    self.note(format!("Created {}: {desc}", file_name(&path)));
                    self.confirm("Loading the new rigid disk restarts the system.", move |a| {
                        a.cfg.hard_disk = Some(path);
                        if a.cfg.model != Model::Dandelion {
                            a.cfg.daybreak.disk_auto = true;
                        }
                        a.save_config();
                        a.power_on();
                    });
                }
                Err(e) => self.note(e),
            },
            Pick::RomDir => self.edit.rom_dir = path,
            Pick::Eeprom => self.edit.eeprom = Some(path),
        }
    }

    // ---- Configuration dialog ----

    fn open_config(&mut self) {
        self.edit = self.cfg.clone();
        self.host_id_text = crate::config::format_host_id(self.edit.host_id);
        self.bad_pages_text = self.edit.daybreak.bad_pages().iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
        self.config_open = true;
    }

    fn config_window(&mut self, ctx: &egui::Context) {
        let mut open = self.config_open;
        let mut done: Option<bool> = None;
        egui::Window::new("System Configuration").open(&mut open).collapsible(false).resizable(true).default_width(560.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::System, "System");
                ui.selectable_value(&mut self.tab, Tab::Ethernet, "Ethernet");
                ui.selectable_value(&mut self.tab, Tab::Display, "Display");
                ui.selectable_value(&mut self.tab, Tab::Time, "Time");
                match self.edit.model {
                    Model::Dandelion => {}
                    Model::Daybreak => drop(ui.selectable_value(&mut self.tab, Tab::Daybreak, "6085 Configuration")),
                    Model::Duke => drop(ui.selectable_value(&mut self.tab, Tab::Daybreak, "6085-II Configuration")),
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| match self.tab {
                Tab::System => self.tab_system(ui),
                Tab::Ethernet => self.tab_ethernet(ui),
                Tab::Display => self.tab_display(ui),
                Tab::Time => self.tab_time(ui),
                Tab::Daybreak if self.edit.model == Model::Duke => self.tab_duke(ui),
                Tab::Daybreak => self.tab_daybreak(ui),
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
                if let Some(p) = &self.cfg.path {
                    ui.label(egui::RichText::new(format!("Saved to {}", p.display())).weak().small());
                }
            });
        });
        if !open {
            done = Some(false);
        }
        match done {
            Some(true) => self.apply_config(),
            Some(false) => self.config_open = false,
            None => {}
        }
    }

    fn apply_config(&mut self) {
        let mut e = self.edit.clone();
        match crate::config::parse_host_id(&self.host_id_text) {
            Some(id) => e.host_id = id,
            None => {
                self.note("Invalid host ID");
                return;
            }
        }
        if e.model != Model::Dandelion {
            if let Err(err) = e.daybreak.set("bad_pages", &self.bad_pages_text) {
                self.note(err);
                return;
            }
        }
        let needs_restart = e.model != self.cfg.model
            || e.memory_kw != self.cfg.memory_kw
            || e.host_id != self.cfg.host_id
            || e.daybreak != self.cfg.daybreak
            || e.eeprom != self.cfg.eeprom
            || e.rom_dir != self.cfg.rom_dir
            || e.net_interface != self.cfg.net_interface
            || e.nethub_host != self.cfg.nethub_host
            || e.nethub_port != self.cfg.nethub_port
            || e.rs232 != self.cfg.rs232
            || e.dce != self.cfg.dce
            || e.tod_mode != self.cfg.tod_mode
            || e.tod_offset != self.cfg.tod_offset
            || e.tod_date_time != self.cfg.tod_date_time
            || e.print_server != self.cfg.print_server
            || e.control_store_kw != self.cfg.control_store_kw
            || e.fast_disks != self.cfg.fast_disks
            || e.installed_memory != self.cfg.installed_memory;
        let model_changed = e.model != self.cfg.model;
        let scale_changed = e.display_scale != self.cfg.display_scale;
        self.cfg = e;
        self.config_open = false;
        self.save_config();
        if model_changed || self.machine.is_none() {
            // A different system: build it now (stopped), as on a fresh start.
            self.running = false;
            self.power_on();
        } else if needs_restart {
            self.note("Changes take effect when the system is reset.");
        }
        if scale_changed {
            // Refit at the next frame.
            self.fitted = None;
        }
    }

    fn tab_system(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("sys").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("System type:");
            egui::ComboBox::from_id_salt("model").selected_text(self.edit.model.label()).show_ui(ui, |ui| {
                for m in Model::ALL {
                    ui.selectable_value(&mut self.edit.model, m, m.label());
                }
            });
            ui.end_row();
            if self.edit.model == Model::Dandelion {
                ui.label("Memory size:");
                egui::ComboBox::from_id_salt("mem").selected_text(format!("{}KW", self.edit.memory_kw)).show_ui(ui, |ui| {
                    for kw in (128..=crate::config::MAX_MEMORY_KW).step_by(128) {
                        let label = if kw > 768 { format!("{kw}KW (XSIS 1108)") } else { format!("{kw}KW") };
                        ui.selectable_value(&mut self.edit.memory_kw, kw, label);
                    }
                });
                ui.end_row();
                ui.label("Control store:");
                egui::ComboBox::from_id_salt("cs").selected_text(format!("{}K", self.edit.control_store_kw)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.edit.control_store_kw, 4, "4K (standard CP)");
                    for kw in [8, 12, 16] {
                        ui.selectable_value(&mut self.edit.control_store_kw, kw, format!("{kw}K (extended CP)"));
                    }
                });
                ui.end_row();
            } else {
            }
            ui.label("Host ID (Ethernet address / serial):");
            ui.text_edit_singleline(&mut self.host_id_text);
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut self.edit.throttle, "Throttle execution speed");
            ui.end_row();
            if self.edit.model != Model::Dandelion {
                ui.label("");
                ui.checkbox(&mut self.edit.fast_disks, "Uncap disk and floppy speed")
                    .on_hover_text("Off: seeks, rotation and transfers take as long as on a real drive.  On: they finish at once.");
                ui.end_row();
            }
            ui.label("");
            ui.checkbox(&mut self.edit.start, "Start the system when Dunnock opens");
            ui.end_row();
            if self.edit.model == Model::Dandelion {
                ui.label("");
                ui.checkbox(&mut self.edit.print_server, "Print-server (LSEP) wakeups");
                ui.end_row();
            }
            ui.label("ROM directory:");
            ui.horizontal(|ui| {
                ui.label(self.edit.rom_dir.display().to_string());
                if ui.button("Browse...").clicked() {
                    self.pick = Some(Pick::RomDir);
                    self.dialog.pick_directory();
                }
            });
            ui.end_row();
        });
    }

    fn tab_ethernet(&mut self, ui: &mut egui::Ui) {
        ui.label("Select the network interface to use with Dunnock:");
        ui.radio_value(&mut self.edit.net_interface, NetInterface::None, "No network adapter");
        ui.radio_value(&mut self.edit.net_interface, NetInterface::NetHub, "Network adapter to Dodo NetHub");
        ui.add_enabled_ui(self.edit.net_interface == NetInterface::NetHub, |ui| {
            egui::Grid::new("hub").num_columns(2).show(ui, |ui| {
                ui.label("NetHub host:");
                ui.text_edit_singleline(&mut self.edit.nethub_host);
                ui.end_row();
                ui.label("Port:");
                ui.add(egui::DragValue::new(&mut self.edit.nethub_port).range(1..=65535));
                ui.end_row();
            });
        });
        {
            ui.separator();
            ui.label(if self.edit.model == Model::Dandelion { "RS232C port (communications option):" } else { "RS232C port A:" });
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut self.edit.rs232);
                if crate::serial::Link::check(&self.edit.rs232).is_err() {
                    ui.colored_label(egui::Color32::RED, "?");
                }
            });
            ui.label(if self.edit.model == Model::Dandelion { "Printer port (local printer):" } else { "DCE port (local printer):" });
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut self.edit.dce);
                if crate::serial::Link::check(&self.edit.dce).is_err() {
                    ui.colored_label(egui::Color32::RED, "?");
                }
            });
            ui.small("none, printer or printer:PAPER (a draft printer), 4045 or 4045:PAPER (a 4045 Laser CP in Diablo 630 emulation; pages go to the print dialog as PDF), listen:PORT (connect with nc localhost PORT), connect:HOST:PORT or file:PATH");
        }
    }

    fn tab_display(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("disp").num_columns(2).show(ui, |ui| {
            ui.label("Display scale:");
            egui::ComboBox::from_id_salt("scale").selected_text(format!("{}x", self.edit.display_scale)).show_ui(ui, |ui| {
                for s in 1..=4 {
                    ui.selectable_value(&mut self.edit.display_scale, s, format!("{s}x"));
                }
            });
            ui.end_row();
        });
        ui.checkbox(&mut self.edit.slow_phosphor, "Slow phosphor simulation");
        ui.checkbox(&mut self.edit.fullscreen_stretch, "Stretch screen in full-screen mode");
    }

    /// The Time tab, as VSEmu's Clock group: host local time, host time
    /// shifted by a signed offset, or a fixed date, with a preview of where
    /// the clock starts.
    fn tab_time(&mut self, ui: &mut egui::Ui) {
        ui.label("At power up/reset, set the time-of-day clock to:");
        let before = self.edit.tod_mode;
        for m in TodMode::ALL {
            ui.radio_value(&mut self.edit.tod_mode, m, m.label());
        }
        if self.edit.tod_mode != before && self.edit.tod_mode == TodMode::Fixed {
            // Start the fixed fields at where the clock would have started.
            let at = DateTime::from_unix(self.edit.tod_start_unix());
            self.edit.tod_date_time = DateTime { year: at.year.clamp(1901, 2036), ..at };
        }
        ui.add_space(4.0);
        match self.edit.tod_mode {
            TodMode::Offset => {
                let o = &mut self.edit.tod_offset;
                let signed = |ui: &mut egui::Ui, v: &mut i64| {
                    ui.add(
                        egui::DragValue::new(v)
                            .speed(0.1)
                            .custom_formatter(|n, _| format!("{:+}", n as i64))
                            .custom_parser(|s| s.trim().parse::<i64>().ok().map(|n| n as f64)),
                    );
                };
                egui::Grid::new("tod-offset").num_columns(6).show(ui, |ui| {
                    ui.label("Years");
                    signed(ui, &mut o.years);
                    ui.label("Months");
                    signed(ui, &mut o.months);
                    ui.label("Days");
                    signed(ui, &mut o.days);
                    ui.end_row();
                    ui.label("Hours");
                    signed(ui, &mut o.hours);
                    ui.label("Minutes");
                    signed(ui, &mut o.minutes);
                    ui.label("Seconds");
                    signed(ui, &mut o.seconds);
                    ui.end_row();
                });
            }
            TodMode::Fixed => {
                let d = &mut self.edit.tod_date_time;
                egui::Grid::new("tod-fixed").num_columns(6).show(ui, |ui| {
                    ui.label("Year");
                    ui.add(egui::DragValue::new(&mut d.year).range(1901..=2036).speed(0.1));
                    ui.label("Month");
                    ui.add(egui::DragValue::new(&mut d.month).range(1..=12).speed(0.1));
                    ui.label("Day");
                    let days = DateTime::days_in_month(d.year, d.month);
                    ui.add(egui::DragValue::new(&mut d.day).range(1..=days).speed(0.1));
                    ui.end_row();
                    ui.label("Hour");
                    ui.add(egui::DragValue::new(&mut d.hour).range(0..=23).speed(0.1));
                    ui.label("Minute");
                    ui.add(egui::DragValue::new(&mut d.minute).range(0..=59).speed(0.1));
                    ui.label("Second");
                    ui.add(egui::DragValue::new(&mut d.second).range(0..=59).speed(0.1));
                    ui.end_row();
                });
                d.day = d.day.min(DateTime::days_in_month(d.year, d.month));
            }
            TodMode::Host => {}
        }
        let start = self.edit.tod_start_unix();
        let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][start.div_euclid(86_400).rem_euclid(7) as usize];
        ui.horizontal(|ui| {
            ui.label(format!("Guest clock starts at {weekday} {}", DateTime::from_unix(start)));
            if self.edit.tod_mode == TodMode::Offset && ui.add_enabled(!self.edit.tod_offset.is_zero(), egui::Button::new("Reset")).clicked() {
                self.edit.tod_offset = Default::default();
            }
        });
        if !(1901..=2036).contains(&DateTime::from_unix(start).year) {
            ui.label(egui::RichText::new("Out of range: the Xerox clock holds 1901 to 2036.").color(egui::Color32::from_rgb(220, 170, 90)));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        if self.edit.model != Model::Dandelion {
            ui.add_space(6.0);
            ui.label(egui::RichText::new("The 6085 has no battery clock: its software asks for the time or gets it from a time server.").weak());
        }
    }

    /// One EEPROM field as a row: label and its control.
    fn field_row(ui: &mut egui::Ui, sys: &mut sysconfig::SysConfig, key: &str, label: &str) {
        let f = sysconfig::field_by_key(key);
        ui.label(format!("{label}:"));
        match f.kind {
            Kind::Flag { .. } => {
                let mut on = sys.flag(f);
                if ui.checkbox(&mut on, "").changed() {
                    sys.set_flag(f, on);
                }
            }
            Kind::Choice(list) => {
                let v = sys.field(f);
                let text = list.iter().find(|c| c.0 == v).map(|c| c.2.to_string()).unwrap_or_else(|| format!("({v})"));
                egui::ComboBox::from_id_salt(f.key).selected_text(text).show_ui(ui, |ui| {
                    for c in list {
                        if ui.selectable_label(v == c.0, c.2).clicked() {
                            sys.set_field(f, c.0);
                        }
                    }
                });
            }
            Kind::Number => {
                let mut v = sys.field(f);
                let max = f.mask() >> f.shift;
                if ui.add(egui::DragValue::new(&mut v).range(0..=max)).changed() {
                    sys.set_field(f, v);
                }
            }
        }
        ui.end_row();
    }

    /// Memory: what is installed, and (for Smalltalk-80) how much of it
    /// Pilot is told about. `fixed` is the 6085-2's one memory size.
    fn section_memory(&mut self, ui: &mut egui::Ui, duke: bool) {
        const CODES: [u16; 6] = [2, 4, 6, 8, 10, 12];
        let name = |c: u16| if duke { format!("{:.1} MB", 1.0 + c as f32 * 0.25) } else { format!("{} MB", sysconfig::memory_key(c).unwrap_or("?")) };
        let field = sysconfig::field_by_key("memory");
        let seen = self.edit.daybreak.field(field);
        let mut installed = if duke { 12 } else { self.edit.installed_memory.unwrap_or(seen) };
        let mut reserve = self.edit.installed_memory.is_some();
        let mut pilot = if reserve { seen.min(installed) } else { installed };
        ui.heading("Memory");
        egui::Grid::new("memory").num_columns(2).show(ui, |ui| {
            ui.label("Installed memory:");
            if duke {
                ui.label("4.0 MB (DCM-2)");
            } else {
                egui::ComboBox::from_id_salt("installed").selected_text(name(installed)).show_ui(ui, |ui| {
                    for c in CODES {
                        ui.selectable_value(&mut installed, c, name(c));
                    }
                });
            }
            ui.end_row();
            ui.label("Reserve memory for Smalltalk-80:");
            ui.checkbox(&mut reserve, "").on_hover_text("Pilot is told about less memory than is installed; Smalltalk-80 keeps its objects in the rest.");
            ui.end_row();
            if reserve {
                ui.label("Pilot sees:");
                egui::ComboBox::from_id_salt("pilot").selected_text(name(pilot.min(installed))).show_ui(ui, |ui| {
                    for c in CODES.into_iter().filter(|c| *c <= installed) {
                        ui.selectable_value(&mut pilot, c, name(c));
                    }
                });
                ui.end_row();
            }
        });
        if reserve {
            self.edit.installed_memory = Some(installed);
            self.edit.daybreak.set_field(field, pilot.min(installed));
        } else {
            self.edit.installed_memory = None;
            self.edit.daybreak.set_field(field, installed);
        }
    }

    fn section_disk(&mut self, ui: &mut egui::Ui, duke: bool) {
        ui.heading("Rigid disk");
        let sys = &mut self.edit.daybreak;
        let current = if sys.disk_auto {
            "Automatic (from the loaded disk)".to_string()
        } else {
            sys.drive_type().map(|d| d.label.to_string()).unwrap_or_else(|| {
                let (c, h, s) = sys.disk_geometry();
                format!("Custom: {c} cylinders, {h} heads, {s} sectors")
            })
        };
        // The 6085-2's own drives lead its list.
        let big = |d: &&sysconfig::DriveType| matches!(d.key, "355-100" | "xt2190");
        let drives = sysconfig::DRIVE_TYPES.iter().filter(|d| duke && big(d)).chain(sysconfig::DRIVE_TYPES.iter().filter(|d| !(duke && big(d))));
        egui::ComboBox::from_id_salt("disk").width(360.0).selected_text(current).show_ui(ui, |ui| {
            if ui.selectable_label(sys.disk_auto, "Automatic (from the loaded disk)").clicked() {
                sys.disk_auto = true;
            }
            for d in drives {
                let on = !sys.disk_auto && sys.drive_type() == Some(d);
                if ui.selectable_label(on, format!("{}  ({} cyl, {} heads)", d.label, d.cylinders, d.heads)).clicked() {
                    sys.set_drive_type(d);
                    sys.disk_auto = false;
                }
            }
        });
    }

    /// The option boards. Which slot a board goes in, its interrupt and the
    /// control store it needs are worked out from the choice.
    fn section_options(&mut self, ui: &mut egui::Ui, duke: bool) {
        ui.heading("Options");
        let sys = &mut self.edit.daybreak;
        let pc = sysconfig::field_by_key("pc_board");
        egui::Grid::new("options").num_columns(2).show(ui, |ui| {
            let mut on = sys.flag(pc);
            if duke {
                ui.label("PC option:");
                egui::ComboBox::from_id_salt("pc").width(300.0).selected_text(if on { "PC Emulation (80186)" } else { "None" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut on, false, "None");
                    ui.selectable_value(&mut on, true, "PC Emulation (80186)");
                    ui.add_enabled(false, egui::Button::selectable(false, "Companion 386 (PCX; not emulated)"));
                });
            } else {
                ui.label("PC Emulation (80186):");
                ui.checkbox(&mut on, "");
            }
            sys.set_flag(pc, on);
            ui.end_row();
            ui.label("Laser printer:");
            let cur = sys.laser_option();
            egui::ComboBox::from_id_salt("laser").width(300.0).selected_text(cur.label()).show_ui(ui, |ui| {
                for o in sysconfig::LaserOption::ALL {
                    if ui.selectable_label(cur == o, o.label()).clicked() {
                        sys.set_laser_option(o);
                    }
                }
            });
            ui.end_row();
        });
    }

    fn section_console_and_boot(&mut self, ui: &mut egui::Ui) {
        let sys = &mut self.edit.daybreak;
        ui.heading("Keyboard and floppy");
        egui::Grid::new("console").num_columns(2).show(ui, |ui| {
            Self::field_row(ui, sys, "keyboard", "Keyboard");
            Self::field_row(ui, sys, "floppy0", "Floppy drive");
        });
        ui.add_space(6.0);
        ui.heading("Boot");
        egui::Grid::new("boot").num_columns(2).show(ui, |ui| {
            Self::field_row(ui, sys, "boot_device", "Default boot device");
            Self::field_row(ui, sys, "boot_icons", "Icons at boot");
            Self::field_row(ui, sys, "boot_diagnostics", "Default boot diagnostics");
        });
    }

    /// The rest of the System Configuration Utility's settings, the bad
    /// page map and the EEPROM image. `fixed` fields are the 6085-2's.
    fn section_advanced(&mut self, ui: &mut egui::Ui, duke: bool) {
        egui::CollapsingHeader::new("Advanced").id_salt("advanced").show(ui, |ui| {
            let sys = &mut self.edit.daybreak;
            egui::Grid::new("advanced").num_columns(2).show(ui, |ui| {
                Self::field_row(ui, sys, "boot_rigid", "Rigid disk boot allowed");
                Self::field_row(ui, sys, "boot_floppy", "Floppy disk boot allowed");
                Self::field_row(ui, sys, "boot_ethernet", "Ethernet boot allowed");
                Self::field_row(ui, sys, "boot_rs232c", "RS232C boot allowed");
                Self::field_row(ui, sys, "virtual_memory", "Virtual memory size");
                let color = sysconfig::field_by_key("display_color");
                let large = sysconfig::field_by_key("display_large");
                let mut colour = sys.flag(color);
                ui.label("Colour display:");
                if ui.checkbox(&mut colour, "").changed() {
                    sys.set_flag(color, colour);
                }
                ui.end_row();
                let mut large_screen = sys.flag(large);
                let size = |large: bool| match (colour, large) {
                    (false, false) => "15 inch (B&W)",
                    (false, true) => "19 inch (B&W)",
                    (true, false) => "13 inch (colour)",
                    (true, true) => "15 inch (colour)",
                };
                ui.label("Screen size:");
                egui::ComboBox::from_id_salt("screen").selected_text(size(large_screen)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut large_screen, false, size(false));
                    ui.selectable_value(&mut large_screen, true, size(true));
                });
                sys.set_flag(large, large_screen);
                ui.end_row();
                if !duke {
                    Self::field_row(ui, sys, "control_store", "Control store size");
                    Self::field_row(ui, sys, "hardware_version", "Hardware version");
                }
                ui.label("RAM bad pages (up to 26):");
                ui.text_edit_singleline(&mut self.bad_pages_text);
                ui.end_row();
            });
            ui.horizontal(|ui| {
                let mut use_file = self.edit.eeprom.is_some();
                ui.checkbox(&mut use_file, "Use an EEPROM image file instead:");
                if !use_file {
                    self.edit.eeprom = None;
                }
                if let Some(p) = &self.edit.eeprom {
                    ui.label(file_name(p));
                }
                if ui.button("Browse...").clicked() {
                    self.pick = Some(Pick::Eeprom);
                    self.dialog.pick_file();
                }
            });
            if ui.button("Restore manufacturing defaults").clicked() {
                let auto = self.edit.daybreak.disk_auto;
                self.edit.daybreak = sysconfig::SysConfig { disk_auto: auto, ..Default::default() };
                self.edit.installed_memory = None;
                self.bad_pages_text.clear();
            }
        });
    }

    /// The 6085's page.
    fn tab_daybreak(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("The hardware of the 6085. Dunnock writes the matching configuration EEPROM at power-up.").weak());
        ui.add_space(4.0);
        self.section_memory(ui, false);
        ui.add_space(6.0);
        self.section_disk(ui, false);
        ui.add_space(6.0);
        self.section_options(ui, false);
        ui.add_space(6.0);
        self.section_console_and_boot(ui);
        ui.add_space(6.0);
        self.section_advanced(ui, false);
        self.edit.daybreak.normalize();
    }

    /// The 6085-II's page.
    fn tab_duke(&mut self, ui: &mut egui::Ui) {
        ui.label(egui::RichText::new("The hardware of the 6085-II. Dunnock writes the matching configuration EEPROM at power-up.").weak());
        ui.add_space(4.0);
        ui.label("Fixed hardware: IOP-2, MPB-2 with the 16K control store, rigid disk controller with track read.");
        ui.add_space(4.0);
        self.section_memory(ui, true);
        ui.add_space(6.0);
        self.section_disk(ui, true);
        ui.add_space(6.0);
        self.section_options(ui, true);
        ui.add_space(6.0);
        self.section_console_and_boot(ui);
        ui.add_space(6.0);
        self.section_advanced(ui, true);
        self.edit.daybreak.normalize();
    }
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
        // Finished print jobs: the system print dialog (or the Desktop).
        crate::print::set_interactive(true);
        for job in crate::print::take_jobs() {
            let msg = super::printdlg::present(&job);
            self.note(msg);
        }
        // Take the machine from the runner for this frame.
        {
            let mut g = self.core.lock().unwrap();
            if self.machine.is_none() {
                self.machine = g.machine.take();
            }
            self.speed = g.speed;
        }
        if self.runner.is_none() {
            let (core, beep) = (self.core.clone(), self.beep.clone());
            self.runner = std::thread::Builder::new().name("emulator".into()).spawn(move || runner(core, beep)).ok();
        }
        self.frame(root, frame);
        let mut g = self.core.lock().unwrap();
        g.machine = self.machine.take();
        g.running = self.running;
        g.throttle = self.cfg.throttle;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let mut g = self.core.lock().unwrap();
        g.stop = true;
        if let Some(m) = g.machine.as_mut().or(self.machine.as_mut()) {
            m.shutdown();
        }
    }
}

impl App {
    fn frame(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.handle_console(ctx);
        #[cfg(target_os = "macos")]
        self.native_menu_frame(ctx);
        self.input(ctx);
        if let Some(size) = self.pending_resize.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }

        // File dialog.
        self.dialog.update(ctx);
        if let Some(path) = self.dialog.take_picked() {
            if let Some(p) = self.pick.take() {
                self.picked(p, path);
            }
        }

        if !self.fullscreen {
            let mut chrome = 0.0;
            if !NATIVE_MENU {
                chrome += egui::Panel::top("menu").show(root, |ui| self.menu_bar(ui, ctx)).response.rect.height();
            }
            chrome += egui::Panel::bottom("status").show(root, |ui| {
                ui.horizontal(|ui| {
                    // The 8010's maintenance panel; the 6085 shows its codes
                    // on the display instead.
                    if self.cfg.model == Model::Dandelion {
                        let mp = self.machine.as_ref().and_then(|m| m.mp_code());
                        ui.monospace(mp.map(|v| format!("MP: {v:04}")).unwrap_or_else(|| "MP: ----".into()));
                        ui.separator();
                    }
                    let state = if let Some(e) = &self.error {
                        format!("Cannot start: {e}")
                    } else if self.running {
                        format!("System is running ({:.0}%).", self.speed * 100.0)
                    } else {
                        "System is stopped.".to_string()
                    };
                    ui.label(state);
                    ui.separator();
                    ui.label(if self.captured { if cfg!(target_os = "macos") { "Mouse captured. Press Cmd+Alt to release." } else { "Mouse captured. Press Ctrl+Alt to release." } } else { "Click on the display to capture the mouse." });
                    if let Some((msg, t)) = &self.message {
                        if t.elapsed() < Duration::from_secs(8) {
                            ui.separator();
                            ui.label(egui::RichText::new(msg).strong());
                        }
                    }
                });
            }).response.rect.height();
            self.chrome = chrome;
            // Fit the window to the display whenever its size or the scale
            // changes (the guest can switch display sizes).
            if let Some(m) = &self.machine {
                let fb = m.framebuffer();
                let key = (fb.width, fb.height, self.cfg.display_scale);
                if self.fitted != Some(key) && chrome > 0.0 {
                    self.fitted = Some(key);
                    let s = self.cfg.display_scale.max(1) as f32;
                    self.pending_resize = Some(egui::vec2(fb.width as f32 * s, fb.height as f32 * s + chrome));
                }
            }
        }

        // The display.
        let frame_ns = self.machine.as_ref().map(|m| m.now_ns() / 16_000_000).unwrap_or(0);
        if frame_ns != self.last_frame_ns || self.tex.is_none() {
            self.last_frame_ns = frame_ns;
            if let Some(m) = self.machine.as_mut() {
                m.refresh_display();
            }
            self.update_texture(ctx);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::from_gray(48))).show(root, |ui| {
            let avail = ui.available_size();
            if let Some(tex) = &self.tex {
                let ts = tex.size_vec2();
                let size = if self.fullscreen && self.cfg.fullscreen_stretch {
                    avail
                } else {
                    let s = (avail.x / ts.x).min(avail.y / ts.y);
                    // Whole-number scaling, up to the configured scale (a
                    // window a pixel or two short still gets it).
                    let want = self.cfg.display_scale.max(1) as f32;
                    let s = if self.fullscreen || s < 1.0 { s } else if s + 0.02 >= want { want } else { s.floor().max(1.0) };
                    ts * s
                };
                let resp = ui.centered_and_justified(|ui| ui.add(egui::Image::new((tex.id(), size)).sense(egui::Sense::click()))).inner;
                if resp.clicked() && !self.captured && self.running {
                    self.set_capture(ctx, true);
                }
            } else if let Some(e) = &self.error {
                ui.centered_and_justified(|ui| ui.label(egui::RichText::new(e).color(egui::Color32::WHITE)));
            }
        });

        if self.config_open {
            self.config_window(ctx);
        }
        if let Some((msg, _)) = &self.confirm {
            let msg = msg.clone();
            let mut answer = None;
            egui::Window::new("Dunnock").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(msg);
                ui.horizontal(|ui| {
                    if ui.button("Yes").clicked() {
                        answer = Some(true);
                    }
                    if ui.button("No").clicked() {
                        answer = Some(false);
                    }
                });
            });
            if let Some(a) = answer {
                let (_, f) = self.confirm.take().unwrap();
                if a {
                    f(self);
                }
            }
        }
        if self.keyboard_open {
            let model = self.cfg.model;
            super::keyboard::window(ctx, &mut self.keyboard_open, model);
        }
        if self.about_open {
            egui::Window::new("About Dunnock").open(&mut self.about_open).collapsible(false).show(ctx, |ui| {
                ui.heading("Dunnock");
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label("An emulator for the Xerox 8010 (Dandelion) and 6085 (Daybreak) workstations.");
            });
        }
        if self.fullscreen && !self.captured && ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            self.fullscreen = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }

        if self.running {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

fn file_name(p: &std::path::Path) -> String {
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

/// A square-wave beeper on the default audio output, if there is one.
fn start_audio(freq: Arc<AtomicU32>) -> Option<cpal::Stream> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let dev = host.default_output_device()?;
    let cfg = dev.default_output_config().ok()?;
    let rate = cfg.sample_rate() as f32;
    let channels = cfg.channels() as usize;
    let mut phase = 0.0f32;
    let stream = dev
        .build_output_stream(
            cfg.into(),
            move |data: &mut [f32], _| {
                let f = f32::from_bits(freq.load(Ordering::Relaxed));
                for frame in data.chunks_mut(channels) {
                    let v = if f > 0.0 {
                        phase = (phase + f / rate) % 1.0;
                        if phase < 0.5 { 0.15 } else { -0.15 }
                    } else {
                        0.0
                    };
                    frame.iter_mut().for_each(|s| *s = v);
                }
            },
            |_| {},
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}
