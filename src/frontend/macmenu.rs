//! The macOS menu bar: the same commands as the in-window menu, in the
//! system menu bar where Mac applications keep them.

use super::session::MenuAction;
use crate::config::BootDevice;
use crate::machine::{self, Model};
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use std::collections::HashMap;

/// What the menu shows; refreshed from the application each frame.
#[derive(Clone, PartialEq)]
pub struct MenuState {
    pub has_machine: bool,
    pub running: bool,
    pub model: Model,
    pub boot: BootDevice,
    pub floppy: Option<String>,
    pub hard_disk: Option<String>,
    pub write_protect: bool,
    pub fullscreen: bool,
    /// With an SPO fitted: the page on the scanner glass, if any.
    pub scanner: Option<Option<String>>,
}

impl MenuState {
    /// No machine window is active: the manager's own commands.
    pub fn idle(model: Model) -> MenuState {
        MenuState { has_machine: false, running: false, model, boot: BootDevice::Default, floppy: None, hard_disk: None, write_protect: false, fullscreen: false, scanner: None }
    }
}

pub struct NativeMenu {
    _menu: Menu,
    actions: HashMap<MenuId, MenuAction>,
    start: MenuItem,
    machine_items: Vec<MenuItem>,
    boot: Vec<(BootDevice, CheckMenuItem)>,
    floppy_label: MenuItem,
    floppy_unload: MenuItem,
    write_protect: CheckMenuItem,
    disk_label: MenuItem,
    disk_unload: MenuItem,
    disk_new: Submenu,
    scanner: Submenu,
    scan_label: MenuItem,
    scan_remove: MenuItem,
    fullscreen: CheckMenuItem,
    state: Option<MenuState>,
}

impl NativeMenu {
    /// Build the menu bar and install it as the application's.
    pub fn install() -> Option<NativeMenu> {
        let mut actions = HashMap::new();
        fn item(actions: &mut HashMap<MenuId, MenuAction>, text: &str, a: MenuAction, acc: Option<Accelerator>) -> MenuItem {
            let i = MenuItem::new(text, true, acc);
            actions.insert(i.id().clone(), a);
            i
        }
        let cmd = |c: Code| Some(Accelerator::new(Some(Modifiers::SUPER), c));

        let about = item(&mut actions, "About Dunnock", MenuAction::About, None);
        let quit = item(&mut actions, "Quit Dunnock", MenuAction::Exit, cmd(Code::KeyQ));
        let app = Submenu::with_items("Dunnock", true, &[&about, &PredefinedMenuItem::separator(), &PredefinedMenuItem::hide(None), &PredefinedMenuItem::hide_others(None), &PredefinedMenuItem::show_all(None), &PredefinedMenuItem::separator(), &quit]).ok()?;

        let new_machine = item(&mut actions, "New Machine…", MenuAction::NewMachine, cmd(Code::KeyN));
        let manager = item(&mut actions, "Show Manager", MenuAction::ShowManager, cmd(Code::Digit0));
        let start = item(&mut actions, "Start", MenuAction::StartStop, None);
        let reset = item(&mut actions, "Reset", MenuAction::Reset, None);
        let power_off = item(&mut actions, "Power Off", MenuAction::PowerOff, None);
        let boot_menu = Submenu::new("Alternate Boot", true);
        let mut boot = Vec::new();
        for b in BootDevice::ALL {
            let c = CheckMenuItem::new(b.label(), true, false, None);
            actions.insert(c.id().clone(), MenuAction::Boot(b));
            boot_menu.append(&c).ok()?;
            boot.push((b, c));
        }
        let floppy_label = MenuItem::new("No floppy loaded", false, None);
        let floppy_load = item(&mut actions, "Load...", MenuAction::FloppyLoad, None);
        let floppy_unload = item(&mut actions, "Unload", MenuAction::FloppyUnload, None);
        let write_protect = CheckMenuItem::new("Write Protect", true, false, None);
        actions.insert(write_protect.id().clone(), MenuAction::FloppyWriteProtect);
        let floppy = Submenu::with_items("Floppy Disk", true, &[&floppy_label, &floppy_load, &floppy_unload, &write_protect]).ok()?;
        let disk_label = MenuItem::new("No hard drive loaded", false, None);
        let disk_load = item(&mut actions, "Load...", MenuAction::DiskLoad, None);
        let disk_new = Submenu::new("New", true);
        let disk_unload = item(&mut actions, "Unload", MenuAction::DiskUnload, None);
        let disk = Submenu::with_items("Hard Disk", true, &[&disk_label, &disk_load, &disk_new, &disk_unload]).ok()?;
        let scan_label = MenuItem::new("No page on the glass", false, None);
        let scan_place = item(&mut actions, "Place Page...", MenuAction::ScanPlace, None);
        let scan_remove = item(&mut actions, "Remove Page", MenuAction::ScanRemove, None);
        let scanner = Submenu::with_items("Scanner", false, &[&scan_label, &scan_place, &scan_remove]).ok()?;
        let config = item(&mut actions, "Settings…", MenuAction::Configuration, cmd(Code::Comma));
        let fullscreen = CheckMenuItem::new("Full Screen", true, false, None);
        actions.insert(fullscreen.id().clone(), MenuAction::FullScreen);
        let shot = item(&mut actions, "Save Screenshot", MenuAction::Screenshot, None);
        let file = Submenu::with_items(
            "Machine",
            true,
            &[&new_machine, &manager, &PredefinedMenuItem::separator(), &start, &reset, &power_off, &boot_menu, &PredefinedMenuItem::separator(), &floppy, &disk, &scanner, &PredefinedMenuItem::separator(), &config, &fullscreen, &shot],
        )
        .ok()?;

        let keyboard = item(&mut actions, "Keyboard...", MenuAction::Keyboard, None);
        let help = Submenu::with_items("Help", true, &[&keyboard]).ok()?;

        let menu = Menu::with_items(&[&app, &file, &help]).ok()?;
        menu.init_for_nsapp();
        help.set_as_help_menu_for_nsapp();
        Some(NativeMenu {
            _menu: menu,
            actions,
            start,
            machine_items: vec![reset, power_off, floppy_load, disk_load, shot],
            boot,
            floppy_label,
            floppy_unload,
            write_protect,
            disk_label,
            disk_unload,
            disk_new,
            scanner,
            scan_label,
            scan_remove,
            fullscreen,
            state: None,
        })
    }

    /// Bring the items up to date with the application.
    pub fn refresh(&mut self, s: MenuState) {
        if self.state.as_ref() == Some(&s) {
            return;
        }
        self.start.set_text(if !s.has_machine { "Start" } else if s.running { "Pause" } else { "Resume" });
        for i in &self.machine_items {
            i.set_enabled(s.has_machine);
        }
        for (b, c) in &self.boot {
            c.set_checked(*b == s.boot);
            c.set_enabled(s.model == Model::Dandelion || !b.dandelion_only());
        }
        self.floppy_label.set_text(s.floppy.as_deref().unwrap_or("No floppy loaded"));
        self.floppy_unload.set_enabled(s.floppy.is_some());
        self.write_protect.set_checked(s.write_protect);
        self.disk_label.set_text(s.hard_disk.as_deref().unwrap_or("No hard drive loaded"));
        self.disk_unload.set_enabled(s.hard_disk.is_some());
        self.fullscreen.set_checked(s.fullscreen);
        self.scanner.set_enabled(s.scanner.is_some());
        let page = s.scanner.clone().flatten();
        self.scan_label.set_text(page.as_deref().unwrap_or("No page on the glass"));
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
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if let Some(a) = self.actions.get(&e.id) {
                out.push(*a);
            }
            // Check items toggle themselves when chosen; the next `refresh`
            // puts them back to the application's state.
            self.state = None;
        }
        out
    }
}
