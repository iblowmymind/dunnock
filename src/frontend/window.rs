//! The desktop front end / machine manager.
//!
//! The manager window lists the machines of the library (`crate::library`)
//! down the left and shows the selected one's settings and picture on the
//! right, under a toolbar to make, start, pause, reset, power off and set
//! up machines. Each running machine has a window of its own
//! (`session::Session`); closing it hides it while the machine runs on,
//! and Show brings it back. Quitting with machines running asks first.

use super::host_keys::{HostKeys, Keyboard};
use super::overview::{network_rows, storage_rows, system_rows};
use super::session::{self, MenuAction, MenuState, Power, Request, Session};
use super::settings::{self, Page, Settings};
use super::{icons::Icon, style, widgets};
use crate::config::Config;
use crate::frontend::console;
use crate::library::{Library, Profile};
use crate::machine::altoconv::AltoDisk;
use crate::machine::{self, Model};
use drongo_manager::ui::about::{About, Product};
use eframe::egui;
use super::file_dialog::FileDialog;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ICON: &[u8] = include_bytes!("../../packaging/icon-256.png");

const ABOUT: Product = Product { title: "About Dunnock", version: concat!("Dunnock ", env!("CARGO_PKG_VERSION")), logo: ICON };

/// How the window starts.
#[derive(Default)]
pub struct Launch {
    /// A configuration file named on the command line: shown in the
    /// list for this run, its settings saved back to it.
    pub external: Option<Config>,
    /// Start the external machine, or the library machine of this name.
    pub start: Option<String>,
}

/// Open the manager; returns when it is closed.
pub fn run(launch: Launch) {
    console::catch_signals();
    let viewport = egui::ViewportBuilder::default().with_title("Dunnock").with_inner_size([860.0, 600.0]).with_min_inner_size([640.0, 420.0]);
    // On macOS the Dock shows the bundle's icon, and the window sets none
    // (eframe would otherwise replace it with its own at run time).
    #[cfg(target_os = "macos")]
    let viewport = viewport.with_icon(egui::IconData::default());
    #[cfg(not(target_os = "macos"))]
    let viewport = viewport.with_icon(eframe::icon_data::from_png_bytes(ICON).unwrap_or_default());
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    if let Err(e) = run_app(options, launch) {
        crate::host::terminal::tell(&format!("dunnock: cannot open a window ({e}); use --headless"));
        std::process::exit(1);
    }
}

/// eframe's event loop, with the keyboard read before it (`host_keys`).
fn run_app(options: eframe::NativeOptions, launch: Launch) -> Result<(), winit::error::EventLoopError> {
    let event_loop = winit::event_loop::EventLoop::with_user_event().build()?;
    let keys = HostKeys::default();
    let windows = keys.clone();
    let app = eframe::create_native(
        "Dunnock",
        options,
        Box::new(move |cc| {
            windows.install(&cc.egui_ctx);
            Ok(Box::new(App::new(cc, launch)))
        }),
        &event_loop,
    );
    event_loop.run_app(&mut Keyboard::new(app, keys))
}

/// The New Machine dialog's choices.
struct NewMachine {
    name: String,
    model: Model,
    alto_type: machine::alto::SystemType,
    /// Make a blank disk of this type in the machine's folder.
    disk: Option<&'static str>,
    error: Option<String>,
    /// Put the cursor in the name field at the next frame.
    focus: bool,
}

/// Where Convert Alto Pack is: choosing the pack, choosing where to save
/// the disk, or converting (on a thread of its own: a T-300 image is
/// large).  Each carries the machine window it was asked from, to tell it
/// the result.
enum Convert {
    Pack(AltoDisk, Option<String>),
    Output(AltoDisk, PathBuf, Option<String>),
    Running(Option<String>, std::thread::JoinHandle<Result<String, String>>),
}

/// A question the manager is waiting on.
enum Ask {
    Remove(String),
    Quit,
    /// A machine's disks could not be saved (what was not): power it off
    /// anyway?
    PowerOffUnsaved(String, String),
    /// The same, for the machines still on after Quit.
    QuitUnsaved(String),
}

struct App {
    library: Library,
    selected: usize,
    sessions: Vec<Session>,
    settings: Option<Settings>,
    /// Drongo Manager windows, one per prefix folder.
    managers: Vec<super::manager_window::ManagerWindow>,
    new_machine: Option<NewMachine>,
    ask: Option<Ask>,
    about: About,
    message: Option<(String, Instant)>,
    /// The machine whose window last had the focus (for the console and
    /// the macOS menu).
    active: Option<String>,
    dialog: FileDialog,
    /// Storage ▸ Convert Alto Pack: its file pickers and the step it is at.
    convert_dialog: FileDialog,
    convert: Option<Convert>,
    /// Quit once the question has been answered.
    quitting: bool,
    cmds: std::sync::mpsc::Receiver<console::Command>,
    beeps: Arc<Mutex<Vec<Arc<AtomicU32>>>>,
    _audio: Option<cpal::Stream>,
    #[cfg(target_os = "macos")]
    native_menu: Option<super::menu::NativeMenu>,
    /// The machine whose window was last in front (none: the manager's).
    #[cfg(target_os = "macos")]
    menu_target: Option<String>,
    /// macOS: the activity that keeps App Nap away while the window is open.
    #[cfg(target_os = "macos")]
    _activity: Option<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>>,
}

impl App {
    /// Open the Drongo Manager on the Drongo server of `prefix`, or bring
    /// its window forward.
    fn open_manager(&mut self, ctx: &egui::Context, prefix: PathBuf) {
        match self.managers.iter().find(|w| w.prefix == prefix) {
            Some(w) => w.bring_forward(ctx),
            None => self.managers.push(super::manager_window::ManagerWindow::new(prefix)),
        }
    }

    /// The Drongo Manager windows.
    fn manager_windows(&mut self, ctx: &egui::Context) {
        self.managers.retain(|w| w.open);
        for w in &mut self.managers {
            w.window(ctx);
        }
    }

    fn new(cc: &eframe::CreationContext, launch: Launch) -> App {
        style::install(&cc.egui_ctx);
        // View shortcuts zoom the guest picture, never the entire interface.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        cc.egui_ctx.set_theme(egui::ThemePreference::System);
        let beeps = Arc::new(Mutex::new(Vec::new()));
        let mut app = App {
            library: Library::open(&crate::library::data_dir()),
            selected: 0,
            sessions: Vec::new(),
            settings: None,
            managers: Vec::new(),
            new_machine: None,
            ask: None,
            about: About::default(),
            message: None,
            active: None,
            dialog: FileDialog::new(),
            convert_dialog: FileDialog::new(),
            convert: None,
            quitting: false,
            cmds: console::spawn_stdin(),
            _audio: start_audio(beeps.clone()),
            beeps,
            #[cfg(target_os = "macos")]
            native_menu: super::menu::NativeMenu::install(&cc.egui_ctx),
            #[cfg(target_os = "macos")]
            menu_target: None,
            #[cfg(target_os = "macos")]
            _activity: {
                use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
                let reason = NSString::from_str("Emulating Xerox workstations");
                Some(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &reason))
            },
        };
        for w in std::mem::take(&mut app.library.warnings) {
            eprintln!("dunnock: {w}");
            app.note(w);
        }
        // The first time: bring in the configuration of a Dunnock from
        // before the manager.
        if app.library.profiles.is_empty() && launch.external.is_none() {
            let old = Config::default_path();
            if old.is_file() {
                match app.library.import(&old) {
                    Ok(_) => app.note(format!("Imported {}", old.display())),
                    Err(e) => app.note(format!("Could not import {}: {e}", old.display())),
                }
            }
        }
        if let Some(sel) = &app.library.selected {
            app.selected = app.library.profiles.iter().position(|p| &p.id == sel).unwrap_or(0);
        }
        let mut to_start: Vec<usize> = app.library.profiles.iter().enumerate().filter(|(_, p)| p.config.start).map(|(i, _)| i).collect();
        if let Some(cfg) = launch.external {
            let id = cfg.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "command line".into());
            app.library.profiles.push(Profile { id, config: cfg });
            app.selected = app.library.profiles.len() - 1;
            if launch.start.is_some() {
                to_start.push(app.selected);
            }
        } else if let Some(name) = &launch.start {
            match app.library.profiles.iter().position(|p| p.id == *name || p.config.display_name().eq_ignore_ascii_case(name)) {
                Some(i) => {
                    app.selected = i;
                    to_start.push(i);
                }
                None => app.note(format!("No machine named {name}")),
            }
        }
        to_start.dedup();
        for i in to_start {
            app.start(i);
        }
        app
    }

    fn note(&mut self, msg: impl Into<String>) {
        self.message = Some((msg.into(), Instant::now()));
    }

    fn profile(&self) -> Option<&Profile> {
        self.library.profiles.get(self.selected)
    }

    fn session_index(&self, id: &str) -> Option<usize> {
        self.sessions.iter().position(|s| s.id == id)
    }

    fn is_external(&self, p: &Profile) -> bool {
        p.config.dir().as_deref().and_then(|d| d.parent()) != Some(self.library.machines_dir().as_path())
    }

    // ---- Actions ----

    /// Start machine `index`, or show its window if it runs.
    fn start(&mut self, index: usize) {
        let Some(p) = self.library.profiles.get(index) else { return };
        if let Some(s) = self.session_index(&p.id) {
            self.sessions[s].show();
            return;
        }
        let mut s = Session::start(p.id.clone(), p.config.clone());
        s.stretch_size = self.library.window_sizes.get(&p.id).copied().map(Into::into);
        if let Some(e) = s.error() {
            self.note(format!("{} cannot start: {e}", s.name()));
        }
        self.beeps.lock().unwrap().push(s.beep.clone());
        self.active = Some(s.id.clone());
        self.sessions.push(s);
    }

    /// Power machine `id` off.  If its disks cannot be saved it stays on
    /// and the user is asked.
    fn power_off(&mut self, id: &str) {
        let Some(i) = self.session_index(id) else { return };
        match self.sessions[i].power_off() {
            Ok(()) => self.forget_session(i),
            Err(e) => self.ask = Some(Ask::PowerOffUnsaved(id.to_string(), e)),
        }
    }

    /// Power machine `id` off as it stands, whether or not its disks save.
    fn power_off_unsaved(&mut self, id: &str) {
        if let Some(i) = self.session_index(id) {
            self.sessions[i].power_off_unsaved();
            self.forget_session(i);
        }
    }

    /// Drop the session at `index`, which has been powered off.
    fn forget_session(&mut self, index: usize) {
        let s = self.sessions.remove(index);
        self.remember_window(&s);
        self.beeps.lock().unwrap().retain(|b| !Arc::ptr_eq(b, &s.beep));
        if self.active.as_deref() == Some(s.id.as_str()) {
            self.active = None;
        }
    }

    /// Power every machine off; the ones whose disks could not be saved
    /// stay on, and the error says which and why.
    fn power_off_all(&mut self) -> Result<(), String> {
        let mut unsaved = Vec::new();
        for i in (0..self.sessions.len()).rev() {
            match self.sessions[i].power_off() {
                Ok(()) => self.forget_session(i),
                Err(e) => unsaved.push(format!("{}: {e}", self.sessions[i].name())),
            }
        }
        if unsaved.is_empty() {
            Ok(())
        } else {
            Err(unsaved.join("\n"))
        }
    }

    fn remember_window(&mut self, session: &Session) {
        if let Some(size) = session.stretch_size {
            let size = [size.x, size.y];
            if self.library.window_sizes.get(&session.id) != Some(&size) {
                self.library.window_sizes.insert(session.id.clone(), size);
                let _ = self.library.save_prefs();
            }
        }
    }

    fn open_settings(&mut self, id: &str, page: Page) {
        if let Some(st) = self.settings.as_mut().filter(|s| s.id == id) {
            st.page = page;
            st.raise = true;
            return;
        }
        let Some(i) = self.library.profiles.iter().position(|p| p.id == id) else { return };
        let p = &self.library.profiles[i];
        let running = self.session_index(id).is_some();
        // A running machine's window may have changed its media since.
        let cfg = self.session_index(id).map(|s| self.sessions[s].cfg.clone()).unwrap_or_else(|| p.config.clone());
        self.settings = Some(Settings::new(id.to_string(), &cfg, page, running, p.folder().join("disks")));
    }

    fn apply_settings(&mut self, id: &str, cfg: Config) {
        let Some(i) = self.library.profiles.iter().position(|p| p.id == id) else { return };
        if let Err(e) = cfg.save(None) {
            self.note(format!("Could not save settings: {e}"));
            return;
        }
        self.library.profiles[i].config = cfg.clone();
        if let Some(s) = self.session_index(id) {
            self.sessions[s].apply_settings(cfg);
        }
    }

    fn create_machine(&mut self) {
        let Some(n) = self.new_machine.as_mut() else { return };
        let mut cfg = Library::template(n.model, n.name.trim());
        if n.model == Model::Alto {
            n.alto_type.store(&mut cfg);
        }
        let disk = n.disk;
        match self.library.create(cfg.clone()) {
            Ok(i) => {
                if let Some(kind) = disk {
                    let dir = self.library.disk_dir(i);
                    let _ = std::fs::create_dir_all(&dir);
                    let path = dir.join(super::settings::new_image_name(&dir, "disk", "dsk"));
                    cfg = self.library.profiles[i].config.clone();
                    match machine::new_disk(cfg.model, kind, &path, cfg.host_id) {
                        Ok(_) => {
                            cfg.hard_disk = Some(path);
                            cfg.daybreak.disk_auto = true;
                            cfg.adopt_trident_rigid_disk();
                            if let Err(e) = cfg.save(None) {
                                self.note(format!("Could not save the configuration: {e}"));
                            }
                            self.library.profiles[i].config = cfg;
                        }
                        Err(e) => self.note(format!("Could not create disk: {e}")),
                    }
                }
                self.selected = i;
                self.new_machine = None;
                self.remember_selection();
            }
            Err(e) => {
                if let Some(n) = self.new_machine.as_mut() {
                    n.error = Some(e.to_string());
                }
            }
        }
    }

    fn remove_machine(&mut self, id: &str) {
        // Its disks go with it, or are left as they were last saved.
        self.power_off_unsaved(id);
        if self.settings.as_ref().is_some_and(|s| s.id == id) {
            self.settings = None;
        }
        let Some(i) = self.library.profiles.iter().position(|p| p.id == id) else { return };
        let external = self.is_external(&self.library.profiles[i]);
        let r = if external {
            self.library.profiles.remove(i);
            Ok(())
        } else {
            self.library.remove(i)
        };
        if let Err(e) = r {
            self.note(format!("Could not delete machine folder: {e}"));
        }
        self.selected = self.selected.min(self.library.profiles.len().saturating_sub(1));
        self.remember_selection();
    }

    fn remember_selection(&mut self) {
        let sel = self.profile().filter(|p| !self.is_external(p)).map(|p| p.id.clone());
        if sel.is_some() {
            self.library.selected = sel;
            let _ = self.library.save_prefs();
        }
    }

    fn reveal(&mut self, folder: PathBuf) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(windows) {
            "explorer"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(opener).arg(&folder).spawn() {
            self.note(format!("Cannot open {}: {e}", folder.display()));
        }
    }

    /// A request from a machine's window.
    fn request(&mut self, ctx: &egui::Context, id: &str, r: Request) {
        match r {
            Request::Menu(a) => self.menu_action(ctx, a, self.session_index(id)),
            Request::Settings(page) => self.open_settings(id, page),
            Request::ShowManager => {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
            }
            Request::NewMachine => self.new_machine_dialog(),
            Request::PowerOff => self.power_off(id),
            Request::About => self.about.open(),
            Request::Quit => self.quit(ctx),
        }
    }

    fn new_machine_dialog(&mut self) {
        self.new_machine = Some(NewMachine {
            name: String::new(),
            model: Model::Daybreak,
            alto_type: Default::default(),
            disk: None,
            error: None,
            focus: true,
        });
    }

    fn quit(&mut self, ctx: &egui::Context) {
        if self.sessions.is_empty() {
            self.quitting = true;
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        } else {
            self.ask = Some(Ask::Quit);
        }
    }

    fn handle_console(&mut self, ctx: &egui::Context) {
        if console::stop_requested() {
            self.quitting = true;
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        }
        while let Ok(c) = self.cmds.try_recv() {
            match c {
                console::Command::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                console::Command::EndOfInput => {}
                c => {
                    let target = self.active.clone().and_then(|id| self.session_index(&id)).or((!self.sessions.is_empty()).then_some(0));
                    if let Some(i) = target {
                        self.sessions[i].console(c);
                    }
                }
            }
        }
    }

    /// Keep the macOS menu bar in step with the active machine and carry
    /// out what was chosen there.
    #[cfg(target_os = "macos")]
    fn native_menu_frame(&mut self, ctx: &egui::Context) {
        let Some(mut menu) = self.native_menu.take() else { return };
        let actions = menu.take_actions();
        // The menu is the active machine window's; with the manager (or
        // another of its windows) in front, the selected machine's.
        let target = self.menu_target.clone().and_then(|id| self.session_index(&id));
        menu.refresh(self.menu_state(target));
        self.native_menu = Some(menu);
        for a in actions {
            self.menu_action(ctx, a, target);
        }
    }

    /// What the menus show for machine window `target`, or with none, for
    /// the manager's selected machine.
    fn menu_state(&self, target: Option<usize>) -> MenuState {
        let target = target.or_else(|| self.profile().and_then(|p| self.session_index(&p.id)));
        match target {
            Some(i) => self.sessions[i].menu_state(),
            None => MenuState::idle(self.profile().map(|p| &p.config)),
        }
    }

    /// Carry out a menu command, for machine window `target`, or with none,
    /// for the manager's selected machine.
    fn menu_action(&mut self, ctx: &egui::Context, a: MenuAction, target: Option<usize>) {
        let target = target.or_else(|| self.profile().and_then(|p| self.session_index(&p.id)));
        match (a, target) {
            (MenuAction::NewMachine, _) => self.new_machine_dialog(),
            (MenuAction::Import, _) => self.tool(ctx, Tool::Import),
            (MenuAction::ShowManager, _) => self.request(ctx, "", Request::ShowManager),
            (MenuAction::About, _) => self.about.open(),
            (MenuAction::ConvertAltoPack(disk), target) => {
                let from = target.map(|i| self.sessions[i].id.clone());
                self.convert_pack(disk, from);
            }
            (MenuAction::Exit, _) => self.quit(ctx),
            (MenuAction::Remove, None) => self.tool(ctx, Tool::Remove),
            (MenuAction::Configuration, Some(i)) => {
                let id = self.sessions[i].id.clone();
                self.open_settings(&id, Page::General);
            }
            (MenuAction::Configuration, None) => self.tool(ctx, Tool::Settings),
            (MenuAction::DisplaySettings, None) => {
                if let Some(id) = self.profile().map(|p| p.id.clone()) {
                    self.open_settings(&id, Page::Display);
                }
            }
            (MenuAction::StorageSettings, Some(i)) => {
                let id = self.sessions[i].id.clone();
                self.open_settings(&id, Page::Storage);
            }
            (MenuAction::StorageSettings, None) => {
                if let Some(id) = self.profile().map(|p| p.id.clone()) {
                    self.open_settings(&id, Page::Storage);
                }
            }
            (MenuAction::Start, None) => {
                if !self.library.profiles.is_empty() {
                    self.start(self.selected);
                }
            }
            (a, Some(i)) => self.sessions[i].act(ctx, a),
            _ => {}
        }
    }

    // ---- Drawing ----

    fn manager(&mut self, root: &mut egui::Ui) {
        let ctx = root.ctx().clone();
        let selected_id = self.profile().map(|p| p.id.clone());
        let session = selected_id.as_deref().and_then(|id| self.session_index(id));
        let running = session.is_some_and(|s| self.sessions[s].running());
        let mut chosen: Option<Tool> = None;

        if !super::menu::NATIVE_MENU {
            let state = self.menu_state(None);
            let mut picked = None;
            egui::Panel::top("menu").show(root, |ui| picked = super::menu::menu_bar(ui, &state));
            if ctx.input(|i| i.focused) && self.ask.is_none() && self.new_machine.is_none() && !self.dialog.is_open() {
                picked = picked.or_else(|| super::menu::shortcut(&ctx, &state, false));
            }
            if let Some(a) = picked {
                self.menu_action(&ctx, a, None);
            }
        }
        egui::Panel::top("manager-toolbar").frame(egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin::symmetric(8, 6))).show(root, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let has = selected_id.is_some();
                let on = session.is_some();
                let groups: [&[(Icon, &str, bool, Tool)]; 3] = [
                    &[(Icon::Plus, "New", true, Tool::New)],
                    &[
                        if on { (Icon::Desktop, "Show", true, Tool::Start) } else { (Icon::Play, "Start", has, Tool::Start) },
                        if on && !running { (Icon::Play, "Resume", true, Tool::Pause) } else { (Icon::Pause, "Pause", on, Tool::Pause) },
                        (Icon::Refresh, "Reset", on, Tool::Reset),
                        (Icon::Power, "Power Off", on, Tool::PowerOff),
                    ],
                    &[(Icon::Gear, "Settings", has, Tool::Settings)],
                ];
                for (index, group) in groups.into_iter().enumerate() {
                    if index > 0 {
                        ui.add_space(4.);
                        ui.add(egui::Separator::default().shrink(8.));
                        ui.add_space(4.);
                    }
                    for &(icon, label, enabled, tool) in group {
                        if toolbar_button(ui, icon, label, enabled) {
                            chosen = Some(tool);
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toolbar_button(ui, Icon::Info, "About", true) {
                        chosen = Some(Tool::About);
                    }
                    if toolbar_button(ui, Icon::Download, "Import", true) {
                        chosen = Some(Tool::Import);
                    }
                });
            });
        });
        if let Some((msg, t)) = &self.message {
            if t.elapsed() < Duration::from_secs(10) {
                let msg = msg.clone();
                egui::Panel::bottom("manager-status").show(root, |ui| {
                    ui.add(egui::Label::new(msg).truncate());
                });
            }
        }
        let reorderable = self.library.profiles.iter().all(|p| !self.is_external(p));
        let mut drag_move = None;
        egui::Panel::left("manager-machine-list").default_size(230.).min_size(180.).resizable(true).show(root, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for index in 0..self.library.profiles.len() {
                    let p = &self.library.profiles[index];
                    let s = self.session_index(&p.id).map(|i| &self.sessions[i]);
                    let model = if self.is_external(p) { format!("{} - file", p.config.model_label()) } else { p.config.model_label().to_string() };
                    let (name, state, lamp, on) = (p.config.display_name(), state_text(s), s.map(Session::running), s.is_some());
                    let response = machine_row(ui, &name, &model, state, lamp, self.selected == index);
                    if reorderable {
                        response.dnd_set_drag_payload(MachineDrag(index));
                        if let Some(drag) = response.dnd_hover_payload::<MachineDrag>() {
                            if let Some(pos) = ui.ctx().pointer_latest_pos() {
                                let before = pos.y < response.rect.center().y;
                                if reorder_drop_index(drag.0, index, before).is_some() {
                                    let y = if before { response.rect.top() } else { response.rect.bottom() };
                                    let line = egui::Rect::from_min_size(egui::pos2(response.rect.left() + 6., y - 1.), egui::vec2((response.rect.width() - 12.).max(0.), 2.));
                                    ui.painter().rect_filled(line, 1., ui.visuals().selection.bg_fill);
                                }
                            }
                        }
                        if let Some(drag) = response.dnd_release_payload::<MachineDrag>() {
                            if let Some(pos) = ui.ctx().pointer_latest_pos() {
                                let before = pos.y < response.rect.center().y;
                                if let Some(to) = reorder_drop_index(drag.0, index, before) {
                                    drag_move = Some((drag.0, to));
                                }
                            }
                        }
                    }
                    if (response.clicked() || response.double_clicked() || response.secondary_clicked())
                        && self.selected != index {
                            self.selected = index;
                            self.remember_selection();
                        }
                    if response.double_clicked() {
                        chosen = Some(Tool::Start);
                    }
                    let count = self.library.profiles.len();
                    response.context_menu(|ui| {
                        if ui.button(if on { "Show" } else { "Start" }).clicked() {
                            chosen = Some(Tool::Start);
                            ui.close();
                        }
                        if ui.add_enabled(on, egui::Button::new("Power Off")).clicked() {
                            chosen = Some(Tool::PowerOff);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Settings…").clicked() {
                            chosen = Some(Tool::Settings);
                            ui.close();
                        }
                        if ui.button(reveal_label()).clicked() {
                            chosen = Some(Tool::Reveal);
                            ui.close();
                        }
                        ui.separator();
                        if ui.add_enabled(index > 0, egui::Button::new("Move Up")).clicked() {
                            chosen = Some(Tool::Move(index, index - 1));
                            ui.close();
                        }
                        if ui.add_enabled(index + 1 < count, egui::Button::new("Move Down")).clicked() {
                            chosen = Some(Tool::Move(index, index + 1));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Remove…").clicked() {
                            chosen = Some(Tool::Remove);
                            ui.close();
                        }
                    });
                }
            });
        });
        if let Some((from, to)) = drag_move {
            chosen = Some(Tool::Move(from, to));
        }
        let frame = style::page_frame(&ctx.global_style()).inner_margin(style::PAGE_MARGIN);
        egui::CentralPanel::default().frame(frame).show(root, |ui| {
            widgets::page(ui, |ui| {
                let Some(p) = self.profile() else {
                    ui.add_space(ui.available_height() / 3.);
                    ui.vertical_centered(|ui| {
                        ui.heading("No machines yet");
                        ui.add_space(style::GAP);
                        if ui.add(widgets::primary_button(ui, "New Machine…", false)).clicked() {
                            chosen = Some(Tool::New);
                        }
                    });
                    return;
                };
                let s = self.session_index(&p.id).map(|i| &self.sessions[i]);
                let preview = 180.;
                ui.horizontal_top(|ui| {
                    let details_width = (ui.available_width() - preview - style::SECTION).max(220.);
                    ui.allocate_ui_with_layout(egui::vec2(details_width, 0.), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.heading(p.config.display_name());
                        widgets::quiet(ui, p.config.model_label());
                        ui.add_space(style::PAD);
                        widgets::card(ui, "System", |ui| details(ui, "system", &system_rows(&p.config)));
                    });
                    ui.add_space(style::SECTION - ui.spacing().item_spacing.x);
                    ui.allocate_ui_with_layout(egui::vec2(preview, 0.), egui::Layout::top_down(egui::Align::Min), |ui| monitor(ui, s, &p.config.display_name()));
                });
                widgets::card(ui, "Storage", |ui| details(ui, "storage", &storage_rows(&p.config)));
                widgets::card(ui, "Peripherals", |ui| details(ui, "network", &network_rows(&p.config)));
                widgets::card(ui, "Properties", |ui| {
                    let folder = p.folder();
                    details(ui, "files", &[("Machine directory".to_string(), folder.display().to_string())]);
                    ui.add_space(style::GAP);
                    if ui.button(reveal_label()).clicked() {
                        chosen = Some(Tool::Reveal);
                    }
                });
            });
        });

        if let Some(t) = chosen {
            self.tool(&ctx, t);
        }
    }

    fn tool(&mut self, ctx: &egui::Context, t: Tool) {
        let id = self.profile().map(|p| p.id.clone());
        match t {
            Tool::New => self.new_machine_dialog(),
            Tool::Import => {
                if self.dialog.is_open() {
                    return;
                }
                self.dialog = FileDialog::new().title("Import Configuration");
                self.dialog.pick_file();
            }
            Tool::About => self.about.open(),
            Tool::Move(from, to) => {
                if self.library.profiles.iter().all(|p| !self.is_external(p)) {
                    self.library.reorder(from, to);
                    self.selected = to;
                    self.remember_selection();
                }
            }
            _ => {
                let Some(id) = id else { return };
                let s = self.session_index(&id);
                match t {
                    Tool::Start => self.start(self.selected),
                    Tool::Pause => {
                        if let Some(i) = s {
                            let on = self.sessions[i].running();
                            self.sessions[i].set_running(!on);
                        }
                    }
                    Tool::Reset => {
                        if let Some(i) = s {
                            self.sessions[i].reset();
                        }
                    }
                    Tool::PowerOff => self.power_off(&id),
                    Tool::Settings => self.open_settings(&id, Page::General),
                    Tool::Reveal => {
                        let folder = self.profile().map(|p| p.folder()).unwrap_or_default();
                        self.reveal(folder);
                    }
                    Tool::Remove => self.ask = Some(Ask::Remove(id)),
                    _ => {}
                }
            }
        }
        let _ = ctx;
    }

    /// Storage ▸ Convert Alto Pack: first pick the pack.
    fn convert_pack(&mut self, disk: AltoDisk, from: Option<String>) {
        match self.convert {
            Some(Convert::Running(..)) => self.tell(from.as_deref(), "A conversion is already running".into()),
            Some(Convert::Pack(..) | Convert::Output(..)) => {}
            None => {
                self.convert_dialog = FileDialog::new().title("Alto Pack to Convert");
                self.convert_dialog.pick_file();
                self.convert = Some(Convert::Pack(disk, from));
            }
        }
    }

    /// Show `msg` in machine window `from`, if it is still open, and in the manager.
    fn tell(&mut self, from: Option<&str>, msg: String) {
        if let Some(i) = from.and_then(|id| self.session_index(id)) {
            self.sessions[i].note(msg.clone());
        }
        self.note(msg);
    }

    /// Take Convert Alto Pack one step on: a picker answered, or the
    /// conversion finished.
    fn convert_steps(&mut self, ctx: &egui::Context) {
        self.convert_dialog.update(ctx);
        let picked = self.convert_dialog.take_picked();
        self.convert = match (self.convert.take(), picked) {
            (Some(Convert::Pack(disk, from)), Some(pack)) => {
                let dir = pack.parent().map(PathBuf::from).unwrap_or_default();
                let stem = pack.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "pack".into());
                let name = format!("{stem}-{}.img", match disk {
                    AltoDisk::T300 => "t300",
                    AltoDisk::T80 => "t80",
                    AltoDisk::Sa4000 => "sa4000",
                });
                self.convert_dialog = FileDialog::new().title(&format!("Save {} Disk", disk.name())).initial_directory(dir).default_file_name(&name);
                self.convert_dialog.save_file();
                Some(Convert::Output(disk, pack, from))
            }
            (Some(Convert::Output(disk, pack, from)), Some(out)) => {
                // The selected machine first, for the Dolphin's microcode.
                let mut machines: Vec<Config> = self.profile().map(|p| p.config.clone()).into_iter().collect();
                machines.extend(self.library.profiles.iter().map(|p| p.config.clone()));
                self.tell(from.as_deref(), format!("Converting {} to a {}…", session::file_name(&pack), disk.name()));
                Some(Convert::Running(from, std::thread::spawn(move || machine::altoconv::convert(&pack, disk, &out, &machines))))
            }
            (Some(Convert::Running(from, job)), _) if job.is_finished() => {
                let msg = match job.join() {
                    Ok(Ok(done)) => done,
                    Ok(Err(e)) => format!("Cannot convert: {e}"),
                    Err(_) => "Cannot convert: the conversion failed".into(),
                };
                self.tell(from.as_deref(), msg);
                None
            }
            (Some(running @ Convert::Running(..)), _) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                Some(running)
            }
            // A picker still open; once closed with nothing picked, cancelled.
            (step, None) if self.convert_dialog.is_open() => step,
            _ => None,
        };
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.convert_steps(ctx);
        // Import.
        self.dialog.update(ctx);
        if let Some(path) = self.dialog.take_picked() {
            match self.library.import(&path) {
                Ok(i) => {
                    self.selected = i;
                    self.remember_selection();
                    self.note(format!("Imported {}", path.display()));
                }
                Err(e) => self.note(format!("Cannot import {}: {e}", path.display())),
            }
        }
        // New Machine.
        let mut create = false;
        if let Some(n) = self.new_machine.as_mut() {
            let mut open = true;
            let mut cancel = false;
            widgets::dialog("New Machine", &mut open).show(ctx, |ui| {
                ui.set_width(440.0);
                widgets::form(ui, "new-machine", |ui| {
                    widgets::row(ui, "Name", |ui| {
                        let hint = if n.model == Model::Alto { n.alto_type.name() } else { n.model.label() };
                        let r = ui.add(widgets::text_edit(&mut n.name).hint_text(hint).desired_width(300.0));
                        if std::mem::take(&mut n.focus) {
                            r.request_focus();
                        }
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            create = true;
                        }
                    });
                    widgets::row(ui, "Type", |ui| {
                        egui::ComboBox::from_id_salt("new-model").width(300.0).selected_text(n.model.label()).show_ui(ui, |ui| {
                            for m in Model::ALL {
                                if ui.selectable_value(&mut n.model, m, m.label()).changed() {
                                    n.disk = None;
                                }
                            }
                        });
                    });
                    if n.model == Model::Alto {
                        settings::alto_type_row(ui, &mut n.alto_type, 300.0);
                    }
                    let types = machine::disk_types(n.model);
                    widgets::row(ui, "Rigid disk", |ui| {
                        let text = n.disk.and_then(|k| types.iter().find(|t| t.0 == k)).map(|t| t.1.clone()).unwrap_or_else(|| "None".into());
                        egui::ComboBox::from_id_salt("new-disk").width(300.0).selected_text(text).show_ui(ui, |ui| {
                            ui.selectable_value(&mut n.disk, None, "None");
                            for (k, d) in &types {
                                ui.selectable_value(&mut n.disk, Some(*k), d);
                            }
                        });
                    });
                });
                if let Some(e) = &n.error {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                ui.add_space(style::PAD);
                match widgets::dialog_buttons(ui, "Create", true, false) {
                    Some(true) => create = true,
                    Some(false) => cancel = true,
                    None => {}
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                }
            });
            if !open || cancel {
                self.new_machine = None;
            }
        }
        if create {
            self.create_machine();
        }
        // Questions.
        let mut answer = None;
        if let Some(ask) = &self.ask {
            let (title, text, button, destructive) = match ask {
                Ask::Remove(id) => {
                    let p = self.library.profiles.iter().find(|p| &p.id == id);
                    let name = p.map(|p| p.config.display_name()).unwrap_or_default();
                    if p.is_some_and(|p| self.is_external(p)) {
                        ("Remove Machine", format!("Remove {name} from machines? The machine folder is kept."), "Remove", false)
                    } else {
                        ("Delete Machine", format!("Delete {name} and all of its contents? (Disks stored elsewhere are kept)"), "Delete", true)
                    }
                }
                Ask::Quit => {
                    let n = self.sessions.len();
                    ("Quit Dunnock", format!("{n} machine{} running. Power {} off and quit?", if n == 1 { " is" } else { "s are" }, if n == 1 { "it" } else { "them" }), "Quit", false)
                }
                Ask::PowerOffUnsaved(id, unsaved) => {
                    let name = self.session_index(id).map(|i| self.sessions[i].name()).unwrap_or_default();
                    ("Power Off", format!("{name} could not be saved ({unsaved}). Power it off anyway? What it wrote since its last save will be lost."), "Power Off", true)
                }
                Ask::QuitUnsaved(unsaved) => ("Quit Dunnock", format!("Not saved:\n{unsaved}\nQuit anyway? What these machines wrote since their last save will be lost."), "Quit", true),
            };
            let mut open = true;
            widgets::dialog(title, &mut open).show(ctx, |ui| {
                ui.set_max_width(400.0);
                ui.add(egui::Label::new(text).wrap());
                ui.add_space(style::PAD);
                answer = widgets::dialog_buttons(ui, button, true, destructive);
            });
            if !open {
                answer = Some(false);
            }
        }
        if let Some(a) = answer {
            match self.ask.take() {
                Some(Ask::Remove(id)) if a => self.remove_machine(&id),
                Some(Ask::Quit) if a => match self.power_off_all() {
                    Ok(()) => {
                        self.quitting = true;
                        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                    }
                    Err(unsaved) => self.ask = Some(Ask::QuitUnsaved(unsaved)),
                },
                Some(Ask::PowerOffUnsaved(id, _)) if a => self.power_off_unsaved(&id),
                Some(Ask::QuitUnsaved(_)) if a => {
                    // `on_exit` powers off what is left, as it stands.
                    self.quitting = true;
                    ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                }
                Some(Ask::Remove(_) | Ask::Quit | Ask::PowerOffUnsaved(..) | Ask::QuitUnsaved(_)) | None => {}
            }
        }
        self.about.show(ctx, &ABOUT);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    New,
    Import,
    About,
    Start,
    Pause,
    Reset,
    PowerOff,
    Settings,
    Reveal,
    Remove,
    Move(usize, usize),
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        // Finished print jobs: the system print dialog (or the Desktop).
        crate::host::print::set_interactive(true);
        for job in crate::host::print::take_jobs() {
            let msg = super::printdlg::present(&job);
            self.note(msg);
        }
        let selected = self.library.profiles.get(self.selected);
        for s in &mut self.sessions {
            s.begin_frame(&ctx, selected.is_some_and(|p| p.id == s.id));
        }
        self.handle_console(&ctx);
        #[cfg(target_os = "macos")]
        {
            super::menu::edit_events(&ctx);
            if ctx.input(|i| i.viewport().focused.unwrap_or(false)) {
                self.menu_target = None;
            }
            self.native_menu_frame(&ctx);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && !self.sessions.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask = Some(Ask::Quit);
        }

        self.manager(root);
        self.dialogs(&ctx);

        // The machines' windows, and what they ask for.
        for i in 0..self.sessions.len() {
            self.sessions[i].ui(&ctx);
            if self.sessions[i].focused {
                self.active = Some(self.sessions[i].id.clone());
                #[cfg(target_os = "macos")]
                {
                    self.menu_target = Some(self.sessions[i].id.clone());
                }
            }
            if std::mem::take(&mut self.sessions[i].config_changed) {
                let (id, cfg) = (self.sessions[i].id.clone(), self.sessions[i].cfg.clone());
                if let Some(p) = self.library.profiles.iter_mut().find(|p| p.id == id) {
                    if let Some(st) = self.settings.as_mut().filter(|s| s.id == id) {
                        st.sync(&p.config, &cfg);
                    }
                    p.config = cfg;
                }
            }
        }
        let requests: Vec<(String, Request)> = self.sessions.iter_mut().flat_map(|s| s.requests.drain(..).map(|r| (s.id.clone(), r)).collect::<Vec<_>>()).collect();
        for (id, r) in requests {
            self.request(&ctx, &id, r);
        }

        // Settings.
        if let Some(prefix) = self.settings.as_mut().and_then(|s| s.open_manager.take()) {
            self.open_manager(&ctx, prefix);
        }
        self.manager_windows(&ctx);
        if let Some(st) = self.settings.as_mut() {
            st.running = self.sessions.iter().any(|s| s.id == st.id);
            if let Some(out) = st.show(&ctx) {
                let id = st.id.clone();
                self.settings = None;
                if let settings::Outcome::Apply(cfg) = out {
                    self.apply_settings(&id, cfg);
                }
            }
        }

        HostKeys::of(&ctx).end_frame(self.sessions.iter().any(Session::has_keyboard));

        if self.sessions.iter().any(Session::running) {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Printers finish their last job as their machine shuts down.
        crate::host::print::close_interactive();
        // A conversion under way finishes its disk rather than leave part of one.
        if let Some(Convert::Running(_, job)) = self.convert.take() {
            let _ = job.join();
        }
        // The window is closing: what cannot be saved now (the user was
        // asked, unless a signal is closing it) is reported and let go.
        if let Err(unsaved) = self.power_off_all() {
            eprintln!("dunnock: not saved:\n{unsaved}");
        }
        for mut s in std::mem::take(&mut self.sessions) {
            self.remember_window(&s);
            s.power_off_unsaved();
        }
    }
}

fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in File Manager"
    }
}

fn state_text(s: Option<&Session>) -> &'static str {
    match s.map(|s| &s.power) {
        Some(Power::Stopped(_)) => "Cannot start",
        Some(Power::Running) => "Running",
        Some(Power::Paused) => "Paused",
        None => "Powered off",
    }
}

/// The machine-list row being dragged.
struct MachineDrag(usize);

/// The list position for a drop before or after row `target`; `None` when
/// the drop leaves the dragged row where it is.
fn reorder_drop_index(from: usize, target: usize, before: bool) -> Option<usize> {
    let mut to = target + usize::from(!before);
    if to == from || to == from + 1 {
        return None;
    }
    if to > from {
        to -= 1;
    }
    Some(to)
}

/// One entry of the machine list: its lamp (lit while it is on), then the
/// name over the model, both left-aligned at the same inset.
fn machine_row(ui: &mut egui::Ui, name: &str, detail: &str, state: &str, running: Option<bool>, selected: bool) -> egui::Response {
    let inset = 26.;
    let width = ui.available_width();
    let text_width = (width - inset - 8.).max(0.);
    let line = |text: egui::RichText| egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Truncate), text_width, egui::TextStyle::Body);
    let (name, detail) = (line(widgets::strong(ui, name)), line(egui::RichText::new(detail).small()));
    let gap = 1.;
    let height = (name.size().y + gap + detail.size().y + 12.).max(44.);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, format!("{} {} {state}", name.text(), detail.text())));
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let (fill, name_color, detail_color) = if selected {
            (visuals.selection.bg_fill, visuals.selection.stroke.color, visuals.selection.stroke.color)
        } else {
            (if response.hovered() { visuals.widgets.hovered.bg_fill } else { egui::Color32::TRANSPARENT }, visuals.strong_text_color(), style::secondary(visuals))
        };
        ui.painter().rect_filled(rect, style::RADIUS, fill);
        widgets::lamp(ui.painter(), egui::pos2(rect.left() + 13., rect.center().y), running.map(|r| style::tally(visuals, r)), detail_color);
        let block = name.size().y + gap + detail.size().y;
        let top = rect.center().y - block / 2.;
        let left = rect.left() + inset;
        ui.painter().galley_with_override_text_color(egui::pos2(left, top), name.clone(), name_color);
        ui.painter().galley_with_override_text_color(egui::pos2(left, top + name.size().y + gap), detail, detail_color);
    }
    response
}

/// The machine's monitor: a dark case around its picture while it runs
/// (its name on the dark screen while it is off), and under the screen
/// the lamp and the state.
fn monitor(ui: &mut egui::Ui, session: Option<&Session>, name: &str) {
    let (edge, strip) = (6., 22.);
    let width = ui.available_width();
    let screen_size = egui::vec2(width - 2. * edge, (width - 2. * edge) * 0.75);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, edge + screen_size.y + strip), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, 6., style::BEZEL, if ui.visuals().dark_mode { style::line(ui.visuals()) } else { egui::Stroke::NONE }, egui::StrokeKind::Inside);
    let screen = egui::Rect::from_min_size(rect.min + egui::vec2(edge, edge), screen_size);
    painter.rect_filled(screen, 2., egui::Color32::BLACK);
    if let Some(texture) = session.and_then(|s| s.texture.as_ref()) {
        // The picture's own proportions, centred on the screen.
        let ts = texture.size_vec2();
        let s = (screen.width() / ts.x).min(screen.height() / ts.y);
        let r = egui::Rect::from_center_size(screen.center(), ts * s);
        painter.image(texture.id(), r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
    } else {
        painter.text(screen.center(), egui::Align2::CENTER_CENTER, name, egui::TextStyle::Body.resolve(ui.style()), style::ON_BEZEL);
    }
    let label = egui::pos2(screen.left() + 4., (screen.bottom() + rect.bottom()) / 2.);
    widgets::lamp(painter, label + egui::vec2(4., 0.), session.filter(|s| s.error().is_none()).map(|s| style::tally_on_bezel(s.running())), style::ON_BEZEL.gamma_multiply(0.5));
    let small = egui::TextStyle::Small.resolve(ui.style());
    let state = painter.text(label + egui::vec2(15., 0.), egui::Align2::LEFT_CENTER, state_text(session), small.clone(), style::ON_BEZEL);
    // The maintenance panel beside the state, in figures that keep their
    // width as the code changes.
    if let Some(mp) = session.and_then(Session::mp_label) {
        painter.text(egui::pos2(state.right() + 12., label.y), egui::Align2::LEFT_CENTER, mp, egui::FontId::monospace(small.size), style::ON_BEZEL);
    }
}

/// A toolbar button: the icon over its label, flat until the pointer is
/// over it.
fn toolbar_button(ui: &mut egui::Ui, icon: Icon, label: &str, enabled: bool) -> bool {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let label_width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::WHITE).size().x;
    let size = egui::vec2((label_width + 16.).max(56.), 46.);
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let visuals = ui.visuals();
        let (fill, color) = if !enabled {
            (egui::Color32::TRANSPARENT, visuals.weak_text_color())
        } else if response.is_pointer_button_down_on() {
            (visuals.widgets.active.bg_fill, visuals.strong_text_color())
        } else if response.hovered() {
            (visuals.widgets.hovered.bg_fill, visuals.strong_text_color())
        } else {
            (egui::Color32::TRANSPARENT, visuals.text_color())
        };
        let painter = ui.painter();
        painter.rect_filled(rect, style::RADIUS, fill);
        super::icons::paint(painter, icon, rect.center_top() + egui::vec2(0., 16.), 20., color);
        painter.text(rect.center_bottom() - egui::vec2(0., 5.), egui::Align2::CENTER_BOTTOM, label, font, color);
    }
    response.clicked()
}

/// Rows of a label and its value: the labels in one column, quieter than
/// the values, which wrap in what is left; a hairline between rows, so
/// that a value is read against its own label in a long list.
fn details(ui: &mut egui::Ui, id: &str, rows: &[(String, String)]) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_width = rows
        .iter()
        .map(|(l, _)| ui.painter().layout_no_wrap(l.clone(), font.clone(), ui.visuals().text_color()).size().x)
        .fold(0.0_f32, f32::max)
        .ceil()
        // One column across the cards of a page, unless a label is longer.
        .max(112.0)
        .min((ui.available_width() - DETAIL_GAP).max(0.0) / 2.0);
    ui.push_id(id, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        for (n, (label, value)) in rows.iter().enumerate() {
            if n > 0 {
                widgets::divider(ui, 4.);
            }
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = DETAIL_GAP;
                ui.allocate_ui_with_layout(egui::vec2(label_width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(label_width);
                    let color = style::secondary(ui.visuals());
                    ui.add(egui::Label::new(egui::RichText::new(label.as_str()).color(color)).wrap());
                });
                ui.add(egui::Label::new(value.as_str()).wrap());
            });
        }
    });
}

/// The space between a label and its value.
const DETAIL_GAP: f32 = 16.;

/// A square-wave beeper on the default audio output, if there is one:
/// the first machine sounding its bell is heard.
fn start_audio(beeps: Arc<Mutex<Vec<Arc<AtomicU32>>>>) -> Option<cpal::Stream> {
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
                let f = beeps.lock().map(|b| b.iter().map(|f| f32::from_bits(f.load(Ordering::Relaxed))).find(|f| *f > 0.0).unwrap_or(0.0)).unwrap_or(0.0);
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

#[cfg(test)]
mod tests {
    use super::{reorder_drop_index, About, ABOUT};
    use eframe::egui;

    #[test]
    fn about_shows_dunnocks_logo_centered_above_its_version() {
        let ctx = egui::Context::default();
        let mut about = About::default();
        about.open();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let mut out = ctx.run_ui(Default::default(), |ui| about.show(ui.ctx(), &ABOUT));
            out.textures_delta.clear();
            shapes = out.shapes;
        }
        let logo = shapes.iter().find(|s| s.shape.texture_id() != egui::TextureId::default()).unwrap().shape.visual_bounding_rect();
        let version = shapes.iter().find(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == ABOUT.version)).unwrap().shape.visual_bounding_rect();
        assert!(logo.bottom() < version.top() && (logo.center().x - version.center().x).abs() < 2., "{logo:?} {version:?}");
    }

    #[test]
    fn reorder_drop_positions() {
        assert_eq!(reorder_drop_index(0, 0, true), None);
        assert_eq!(reorder_drop_index(0, 0, false), None);
        assert_eq!(reorder_drop_index(0, 1, true), None);
        assert_eq!(reorder_drop_index(0, 1, false), Some(1));
        assert_eq!(reorder_drop_index(2, 0, true), Some(0));
        assert_eq!(reorder_drop_index(2, 0, false), Some(1));
        assert_eq!(reorder_drop_index(2, 1, true), Some(1));
        assert_eq!(reorder_drop_index(2, 1, false), None);
    }
}
