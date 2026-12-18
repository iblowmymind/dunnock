//! The macOS menu bar: the same commands as the in-window menu bar other
//! platforms draw (Machine, Storage, View, Help), in the system menu bar
//! where Mac applications keep them, with the application, Edit and
//! Window menus a Mac application has.

pub(crate) use super::session::MenuState;
use super::session::{MenuAction, PackRow, Zoom};
use crate::config::BootDevice;
use crate::machine::Model;
use eframe::egui;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem as P, Submenu};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

/// The Edit menu's commands, delivered to the text field that has focus.
#[derive(Clone, Copy, PartialEq, Debug)]
enum EditAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

const EDIT_ITEMS: [(EditAction, &str, &str, Code, bool); 6] = [
    (EditAction::Undo, "edit-undo", "Undo", Code::KeyZ, false),
    (EditAction::Redo, "edit-redo", "Redo", Code::KeyZ, true),
    (EditAction::Cut, "edit-cut", "Cut", Code::KeyX, false),
    (EditAction::Copy, "edit-copy", "Copy", Code::KeyC, false),
    (EditAction::Paste, "edit-paste", "Paste", Code::KeyV, false),
    (EditAction::SelectAll, "edit-select-all", "Select All", Code::KeyA, false),
];

/// Where the viewport that last had focus is kept, for the Edit menu.
fn last_viewport_id() -> egui::Id {
    egui::Id::unique("dunnock-last-edit-viewport")
}

fn pending_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("dunnock-native-edit", viewport))
}

/// Call at the start of every window's frame: remembers which window has
/// focus and hands it the Edit menu commands chosen for it.
pub fn edit_events(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    if ctx.input(|i| i.viewport().focused.unwrap_or(false)) {
        ctx.data_mut(|d| d.insert_temp(last_viewport_id(), viewport));
    }
    let events: Vec<egui::Event> = ctx.data_mut(|d| d.remove_temp(pending_id(viewport))).unwrap_or_default();
    if !events.is_empty() {
        ctx.input_mut(|i| i.events.extend(events));
    }
}

fn dispatch_edit(ctx: &egui::Context, action: EditAction) {
    let Some(viewport) = ctx.data(|d| d.get_temp::<egui::ViewportId>(last_viewport_id())) else { return };
    let key = |key: egui::Key, shift: bool| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers { mac_cmd: true, command: true, shift, ..Default::default() },
    };
    let event = match action {
        EditAction::Paste => {
            ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::RequestPaste);
            return;
        }
        EditAction::Cut => egui::Event::Cut,
        EditAction::Copy => egui::Event::Copy,
        EditAction::Undo => key(egui::Key::Z, false),
        EditAction::Redo => key(egui::Key::Z, true),
        EditAction::SelectAll => key(egui::Key::A, false),
    };
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Event>>(pending_id(viewport)).push(event));
    ctx.request_repaint_of(viewport);
}

pub struct NativeMenu {
    _menu: Menu,
    receiver: Receiver<MenuId>,
    actions: HashMap<MenuId, MenuAction>,
    start: MenuItem,
    pause: MenuItem,
    remove: MenuItem,
    settings: MenuItem,
    /// Enabled only while a machine's window is active.
    machine_items: Vec<MenuItem>,
    machine_menu: Submenu,
    boot_menu: Submenu,
    boot_menu_visible: bool,
    boot: Vec<(BootDevice, CheckMenuItem)>,
    zoom: [MenuItem; 3],
    scale_menu: Submenu,
    scales: Vec<(u8, CheckMenuItem)>,
    view_checks: Vec<CheckMenuItem>,
    display: MenuItem,
    consoles: MenuItem,
    fullscreen: MenuItem,
    /// The Storage menu, rebuilt whenever the drives or their media change.
    storage: Submenu,
    state: Option<MenuState>,
}

fn action_item(actions: &mut HashMap<MenuId, MenuAction>, text: &str, enabled: bool, a: MenuAction) -> MenuItem {
    let i = MenuItem::new(text, enabled, None);
    actions.insert(i.id().clone(), a);
    i
}

/// What the Storage menu shows; it is rebuilt when this changes.
type StorageKey = (Model, bool, bool, Option<String>, Option<String>, bool, Vec<PackRow>, bool, Option<Option<String>>);

fn storage_key(s: &MenuState) -> StorageKey {
    (s.model, s.has_machine, s.selected, s.floppy.clone(), s.hard_disk.clone(), s.rigid_disk, s.pack_drives.clone(), s.write_protect, s.scanner.clone())
}

impl NativeMenu {
    /// Build the menu bar and install it as the application's.
    pub fn install(ctx: &egui::Context) -> Option<NativeMenu> {
        let mut actions = HashMap::new();
        fn item(actions: &mut HashMap<MenuId, MenuAction>, text: &str, a: MenuAction, acc: Option<Accelerator>) -> MenuItem {
            let i = MenuItem::new(text, true, acc);
            actions.insert(i.id().clone(), a);
            i
        }
        fn check(actions: &mut HashMap<MenuId, MenuAction>, text: &str, a: MenuAction, acc: Option<Accelerator>) -> CheckMenuItem {
            let i = CheckMenuItem::new(text, true, false, acc);
            actions.insert(i.id().clone(), a);
            i
        }
        let cmd = |c: Code| Some(Accelerator::new(Some(Modifiers::SUPER), c));
        let cmd_with = |m: Modifiers, c: Code| Some(Accelerator::new(Some(Modifiers::SUPER | m), c));
        let menu = Menu::new();

        // The application menu.
        let about = item(&mut actions, "About Dunnock", MenuAction::About, None);
        let settings = item(&mut actions, "Settings…", MenuAction::Configuration, cmd(Code::Comma));
        let quit = item(&mut actions, "Quit Dunnock", MenuAction::Exit, cmd(Code::KeyQ));
        let app = Submenu::with_items(
            "Dunnock",
            true,
            &[&about, &P::separator(), &settings, &P::separator(), &P::services(None), &P::separator(), &P::hide(None), &P::hide_others(None), &P::show_all(None), &P::separator(), &quit],
        )
        .ok()?;
        menu.append(&app).ok()?;

        // File and Machine: as the in-window menus, less what the
        // application menu has.
        let new_machine = item(&mut actions, "New Machine…", MenuAction::NewMachine, cmd_with(Modifiers::SHIFT, Code::KeyN));
        let import = item(&mut actions, "Import Configuration…", MenuAction::Import, None);
        let manager = item(&mut actions, "Show Manager", MenuAction::ShowManager, cmd_with(Modifiers::SHIFT, Code::KeyM));
        let file = Submenu::with_items("File", true, &[&new_machine, &import, &P::separator(), &manager]).ok()?;
        menu.append(&file).ok()?;
        let start = item(&mut actions, "Start", MenuAction::Start, cmd_with(Modifiers::SHIFT, Code::KeyS));
        let pause = item(&mut actions, "Pause", MenuAction::StartStop, None);
        let remove = item(&mut actions, "Remove…", MenuAction::Remove, None);
        let reset = item(&mut actions, "Reset", MenuAction::Reset, cmd_with(Modifiers::SHIFT, Code::KeyR));
        let power_off = item(&mut actions, "Power Off", MenuAction::PowerOff, cmd_with(Modifiers::SHIFT, Code::KeyP));
        let boot_menu = Submenu::new("Alternate Boot", true);
        let mut boot = Vec::new();
        for b in BootDevice::ALL {
            let c = check(&mut actions, b.label(), MenuAction::Boot(b), None);
            boot_menu.append(&c).ok()?;
            boot.push((b, c));
        }
        let machine_menu = Submenu::with_items(
            "Machine",
            true,
            &[&start, &pause, &reset, &power_off, &boot_menu, &P::separator(), &remove],
        )
        .ok()?;

        // Edit, for the text fields (machine names, paths): after File, as
        // on every Mac.
        let edit = Submenu::new("Edit", true);
        for (n, (_, id, title, code, shift)) in EDIT_ITEMS.iter().enumerate() {
            if n == 2 || n == 5 {
                edit.append(&P::separator()).ok()?;
            }
            let acc = if *shift { cmd_with(Modifiers::SHIFT, *code) } else { cmd(*code) };
            edit.append(&MenuItem::with_id(*id, *title, true, acc)).ok()?;
        }
        menu.append(&edit).ok()?;
        menu.append(&machine_menu).ok()?;

        // Storage: filled in by `refresh`.
        let storage = Submenu::new("Storage", true);
        menu.append(&storage).ok()?;

        // View.
        let view = Submenu::new("View", true);
        let zoom = [
            item(&mut actions, "Actual Size", MenuAction::Zoom(Zoom::Actual), cmd(Code::Digit0)),
            item(&mut actions, "Zoom In", MenuAction::Zoom(Zoom::In), cmd(Code::Equal)),
            item(&mut actions, "Zoom Out", MenuAction::Zoom(Zoom::Out), cmd(Code::Minus)),
        ];
        for entry in &zoom {
            view.append(entry).ok()?;
        }
        let scale_menu = Submenu::new("Scale", true);
        let mut scales = Vec::new();
        for s in 1..=4 {
            let c = check(&mut actions, &format!("{s}×"), MenuAction::Scale(s), None);
            scale_menu.append(&c).ok()?;
            scales.push((s, c));
        }
        view.append(&scale_menu).ok()?;
        let mut view_checks = Vec::new();
        for (action, label, _) in MenuState::idle(None).view_checks() {
            if matches!(action, MenuAction::Linear(false) | MenuAction::StatusBar) {
                view.append(&P::separator()).ok()?;
            }
            let shortcut = if action == MenuAction::StatusBar { cmd_with(Modifiers::SHIFT, Code::KeyB) } else { None };
            let entry = check(&mut actions, label, action, shortcut);
            view.append(&entry).ok()?;
            view_checks.push(entry);
        }
        view.append(&P::separator()).ok()?;
        let fullscreen = item(&mut actions, "Enter Full Screen", MenuAction::FullScreen, cmd_with(Modifiers::CONTROL, Code::KeyF));
        let shot = item(&mut actions, "Save Screenshot…", MenuAction::Screenshot, None);
        let consoles = item(&mut actions, "Serial Consoles", MenuAction::Consoles, None);
        let display = item(&mut actions, "Display Settings…", MenuAction::DisplaySettings, None);
        view.append_items(&[&fullscreen, &shot, &consoles, &display]).ok()?;
        menu.append(&view).ok()?;

        let window = Submenu::with_items("Window", true, &[&P::minimize(None), &P::maximize(None), &P::separator(), &P::close_window(None)]).ok()?;
        menu.append(&window).ok()?;

        let keyboard = item(&mut actions, "Keyboard…", MenuAction::Keyboard, None);
        let keyboard_item = keyboard.clone();
        let help = Submenu::with_items("Help", true, &[&keyboard]).ok()?;
        menu.append(&help).ok()?;

        menu.init_for_nsapp();
        // AppKit lists the open windows in the Window menu once the menu is
        // installed; it finds the menu through the application's main menu.
        window.set_as_windows_menu_for_nsapp();
        help.set_as_help_menu_for_nsapp();

        let (sender, receiver) = channel();
        let repaint = ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some((action, ..)) = EDIT_ITEMS.iter().find(|e| e.1 == event.id.0) {
                dispatch_edit(&repaint, *action);
            } else {
                let _ = sender.send(event.id);
            }
            repaint.request_repaint();
        }));

        Some(NativeMenu {
            _menu: menu,
            receiver,
            actions,
            start,
            pause,
            remove,
            settings,
            machine_items: vec![reset, power_off, shot, keyboard_item],
            machine_menu,
            boot_menu,
            boot_menu_visible: true,
            boot,
            zoom,
            scale_menu,
            scales,
            view_checks,
            display,
            consoles,
            fullscreen,
            storage,
            state: None,
        })
    }

    /// Bring the items up to date with the application.
    pub fn refresh(&mut self, s: MenuState) {
        if self.state.as_ref() == Some(&s) {
            return;
        }
        let m = s.has_machine;
        self.start.set_text(if m { "Show" } else { "Start" });
        self.start.set_enabled(s.selected);
        self.pause.set_text(if m && !s.running { "Resume" } else { "Pause" });
        self.pause.set_enabled(m);
        self.remove.set_enabled(s.selected && !m);
        self.settings.set_enabled(m || s.selected);
        for i in &self.machine_items {
            i.set_enabled(m);
        }
        let show_boot = s.selected && s.model.has_alternate_boot();
        if show_boot != self.boot_menu_visible {
            if show_boot {
                let _ = self.machine_menu.insert(&self.boot_menu, 4);
            } else {
                let _ = self.machine_menu.remove(&self.boot_menu);
            }
            self.boot_menu_visible = show_boot;
        }
        self.boot_menu.set_enabled(m && show_boot);
        let offered = s.model.boot_devices();
        for (b, c) in &self.boot {
            c.set_checked(m && *b == s.boot);
            c.set_text(s.model.boot_label(*b));
            c.set_enabled(m && offered.contains(b));
        }
        let fixed = m && !s.display.free_stretch;
        for entry in &self.zoom {
            entry.set_enabled(fixed);
        }
        self.scale_menu.set_enabled(fixed);
        for (n, c) in &self.scales {
            c.set_checked(fixed && f32::from(*n) == s.display.scale);
        }
        for (entry, (_, _, checked)) in self.view_checks.iter().zip(s.view_checks()) {
            entry.set_enabled(m);
            entry.set_checked(m && checked);
        }
        self.display.set_enabled(s.selected);
        self.consoles.set_enabled(m && s.consoles);
        self.fullscreen.set_enabled(m);
        self.fullscreen.set_text(if s.fullscreen { "Exit Full Screen" } else { "Enter Full Screen" });
        if self.state.as_ref().map(storage_key) != Some(storage_key(&s)) {
            self.build_storage(&s);
        }
        self.state = Some(s);
    }

    /// The Storage menu, laid out as the in-window menu: each drive
    /// on a row, "unit: medium (drive)"; a drive that takes removable
    /// media has a submenu to change or eject it, unswappable ones
    /// are only shown.
    fn build_storage(&mut self, s: &MenuState) {
        let menu = &self.storage;
        while menu.remove_at(0).is_some() {}
        let a = &mut self.actions;
        let m = s.has_machine;
        let label = |t: &str| MenuItem::new(t, false, None);
        if s.model.has_floppy() {
            let _ = menu.append(&label("Floppy Drive"));
            let row = Submenu::new(format!("    0: {} ({})", s.floppy.as_deref().unwrap_or("No disk"), s.model.floppy_kind()), m);
            let _ = row.append(&action_item(a, if s.floppy.is_some() { "Change Disk…" } else { "Insert Disk…" }, m, MenuAction::FloppyLoad));
            let _ = row.append(&action_item(a, "Eject", m && s.floppy.is_some(), MenuAction::FloppyUnload));
            let wp = CheckMenuItem::new("Write Protect", m, s.write_protect, None);
            a.insert(wp.id().clone(), MenuAction::FloppyWriteProtect);
            let _ = row.append(&wp);
            let _ = menu.append(&row);
            let _ = menu.append(&P::separator());
        }
        if s.rigid_disk {
            let _ = menu.append(&label("Rigid Disk"));
            let removable = s.model.rigid_disk_removable();
            let text = format!("    0: {} ({})", s.hard_disk.as_deref().unwrap_or(if removable { "No pack" } else { "No image" }), s.model.rigid_disk_kind());
            if removable {
                let row = Submenu::new(text, m);
                let _ = row.append(&action_item(a, if s.hard_disk.is_some() { "Change Pack…" } else { "Insert Pack…" }, m, MenuAction::DiskLoad));
                let _ = row.append(&action_item(a, "Eject", m && s.hard_disk.is_some(), MenuAction::DiskUnload));
                let _ = menu.append(&row);
            } else {
                let _ = menu.append(&label(&text));
            }
        } else {
            let _ = menu.append(&label("Trident Disks"));
        }
        for pack in &s.pack_drives {
            let loaded = pack.image.is_some();
            let row = Submenu::new(pack.text(), m);
            let _ = row.append(&action_item(a, if loaded { "Change Pack…" } else { "Insert Pack…" }, m, MenuAction::PackLoad(pack.drive)));
            let _ = row.append(&action_item(a, "Eject", m && loaded, MenuAction::PackUnload(pack.drive)));
            let _ = menu.append(&row);
        }
        if let Some(page) = &s.scanner {
            let _ = menu.append(&P::separator());
            let _ = menu.append(&label("Scanner"));
            let _ = menu.append(&label(page.as_deref().unwrap_or("No page on the glass")));
            let _ = menu.append(&action_item(a, "Place Page…", true, MenuAction::ScanPlace));
            let _ = menu.append(&action_item(a, "Remove Page", page.is_some(), MenuAction::ScanRemove));
        }
        let _ = menu.append(&P::separator());
        let _ = menu.append(&action_item(a, "Storage Settings…", s.selected || m, MenuAction::StorageSettings));
    }

    /// Commands chosen since the last call.
    pub fn take_actions(&mut self) -> Vec<MenuAction> {
        let mut out = Vec::new();
        while let Ok(id) = self.receiver.try_recv() {
            if let Some(a) = self.actions.get(&id) {
                out.push(*a);
            }
            // Check items toggle themselves when chosen; the next `refresh`
            // puts them back to the application's state.
            self.state = None;
        }
        out
    }
}
