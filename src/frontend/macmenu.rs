//! The macOS menu bar: the same commands as the in-window menu bar other
//! platforms draw (Machine, Media, View, Help), in the system menu bar
//! where Mac applications keep them, with the application, Edit and
//! Window menus a Mac application has.

pub(crate) use super::session::MenuState;
use super::session::MenuAction;
use crate::config::BootDevice;
use crate::machine::{self, Model};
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
    boot_menu: Submenu,
    boot: Vec<(BootDevice, CheckMenuItem)>,
    floppy_label: MenuItem,
    floppy_unload: MenuItem,
    write_protect: CheckMenuItem,
    disk_label: MenuItem,
    disk_unload: MenuItem,
    disk_new: Submenu,
    scanner: Vec<Box<dyn muda::IsMenuItem>>,
    scan_label: MenuItem,
    scan_place: MenuItem,
    scan_remove: MenuItem,
    scales: Vec<(u32, CheckMenuItem)>,
    fullscreen: CheckMenuItem,
    media: Submenu,
    scanner_shown: bool,
    state: Option<MenuState>,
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
        // application menu has. Shortcuts stay off the machine's own
        // commands: Command is a key of the emulated keyboard while a
        // machine's window is in front.
        let new_machine = item(&mut actions, "New Machine…", MenuAction::NewMachine, cmd(Code::KeyN));
        let import = item(&mut actions, "Import Configuration…", MenuAction::Import, None);
        let manager = item(&mut actions, "Show Manager", MenuAction::ShowManager, cmd(Code::Digit0));
        let file = Submenu::with_items("File", true, &[&new_machine, &import, &P::separator(), &manager]).ok()?;
        menu.append(&file).ok()?;
        let start = item(&mut actions, "Start", MenuAction::Start, None);
        let pause = item(&mut actions, "Pause", MenuAction::StartStop, None);
        let remove = item(&mut actions, "Remove…", MenuAction::Remove, None);
        let reset = item(&mut actions, "Reset", MenuAction::Reset, None);
        let power_off = item(&mut actions, "Power Off", MenuAction::PowerOff, None);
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

        // Media.
        let floppy_caption = MenuItem::new("Floppy Disk", false, None);
        let floppy_label = MenuItem::new("Empty", false, None);
        let floppy_load = item(&mut actions, "Insert Floppy…", MenuAction::FloppyLoad, None);
        let floppy_unload = item(&mut actions, "Eject Floppy", MenuAction::FloppyUnload, None);
        let write_protect = check(&mut actions, "Write Protect", MenuAction::FloppyWriteProtect, None);
        let disk_caption = MenuItem::new("Rigid Disk", false, None);
        let disk_label = MenuItem::new("None", false, None);
        let disk_load = item(&mut actions, "Choose Rigid Disk…", MenuAction::DiskLoad, None);
        let disk_new = Submenu::new("New Rigid Disk", true);
        let disk_unload = item(&mut actions, "Remove Rigid Disk", MenuAction::DiskUnload, None);
        let media = Submenu::with_items(
            "Media",
            true,
            &[&floppy_caption, &floppy_label, &floppy_load, &floppy_unload, &write_protect, &P::separator(), &disk_caption, &disk_label, &disk_load, &disk_new, &disk_unload],
        )
        .ok()?;
        menu.append(&media).ok()?;
        // The scanner's items join the Media menu when an SPO is fitted.
        let scan_label = MenuItem::new("No page on the glass", false, None);
        let scan_place = item(&mut actions, "Place Page…", MenuAction::ScanPlace, None);
        let scan_remove = item(&mut actions, "Remove Page", MenuAction::ScanRemove, None);
        let scanner: Vec<Box<dyn muda::IsMenuItem>> =
            vec![Box::new(P::separator()), Box::new(MenuItem::new("Scanner", false, None)), Box::new(scan_label.clone()), Box::new(scan_place.clone()), Box::new(scan_remove.clone())];

        // View.
        let view = Submenu::new("View", true);
        let mut scales = Vec::new();
        for s in 1..=4 {
            let c = check(&mut actions, &format!("{s}×"), MenuAction::Scale(s), None);
            view.append(&c).ok()?;
            scales.push((s, c));
        }
        view.append(&P::separator()).ok()?;
        let fullscreen = check(&mut actions, "Full Screen", MenuAction::FullScreen, cmd_with(Modifiers::CONTROL, Code::KeyF));
        let shot = item(&mut actions, "Save Screenshot…", MenuAction::Screenshot, None);
        view.append_items(&[&fullscreen, &shot]).ok()?;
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
            machine_items: vec![reset, power_off, floppy_load, disk_load, shot, keyboard_item],
            boot_menu,
            boot,
            floppy_label,
            floppy_unload,
            write_protect,
            disk_label,
            disk_unload,
            disk_new,
            scanner,
            scan_label,
            scan_place,
            scan_remove,
            scales,
            fullscreen,
            media,
            scanner_shown: false,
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
        self.boot_menu.set_enabled(m);
        for (b, c) in &self.boot {
            c.set_checked(m && *b == s.boot);
            c.set_enabled(m && (s.model == Model::Dandelion || !b.dandelion_only()));
        }
        self.floppy_label.set_text(s.floppy.as_deref().unwrap_or("Empty"));
        self.floppy_unload.set_enabled(m && s.floppy.is_some());
        self.write_protect.set_enabled(m);
        self.write_protect.set_checked(s.write_protect);
        self.disk_label.set_text(s.hard_disk.as_deref().unwrap_or("None"));
        self.disk_unload.set_enabled(m && s.hard_disk.is_some());
        self.disk_new.set_enabled(m && !machine::disk_types(s.model).is_empty());
        for (n, c) in &self.scales {
            c.set_enabled(m);
            c.set_checked(m && *n == s.scale);
        }
        self.fullscreen.set_enabled(m);
        self.fullscreen.set_checked(s.fullscreen);
        // The scanner's items, while the active machine has one.
        if s.scanner.is_some() != self.scanner_shown {
            self.scanner_shown = s.scanner.is_some();
            for i in &self.scanner {
                if self.scanner_shown {
                    let _ = self.media.append(i.as_ref());
                } else {
                    let _ = self.media.remove(i.as_ref());
                }
            }
        }
        let page = s.scanner.clone().flatten();
        self.scan_label.set_text(page.as_deref().unwrap_or("No page on the glass"));
        self.scan_place.set_enabled(s.scanner.is_some());
        self.scan_remove.set_enabled(page.is_some());
        if self.state.as_ref().map(|o| o.model) != Some(s.model) {
            while self.disk_new.remove_at(0).is_some() {}
            for (key, desc) in machine::disk_types(s.model) {
                let i = MenuItem::new(desc, true, None);
                self.actions.insert(i.id().clone(), MenuAction::DiskNew(key));
                let _ = self.disk_new.append(&i);
            }
        }
        self.state = Some(s);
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
