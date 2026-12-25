//! Menus and their shortcuts. One table, `menus`, built from what the
//! menus need to know (`MenuState`), drives both the macOS application
//! menu (through `muda`) and the in-window menu bar other platforms draw;
//! each action's shortcut is written once (`MenuAction::accelerator`) and
//! serves the native menu, the in-window labels and the in-window key
//! handling alike.

use super::display::Zoom;
use super::session::{file_name, PackDrive, PackRow};
use super::widgets;
use crate::config::{Config, DisplaySettings};
use crate::host::media::floppy::FloppyType;
use crate::machine::{FloppyDrive, Model};
use eframe::egui;

/// On macOS the menu lives in the system menu bar.
pub const NATIVE_MENU: bool = cfg!(target_os = "macos");

/// The in-window menu bar's height (none where the menu is the system's).
pub(crate) fn menu_bar_height(ctx: &egui::Context) -> f32 {
    if NATIVE_MENU {
        0.0
    } else {
        let style = ctx.global_style();
        style.spacing.interact_size.y + egui::Frame::side_top_panel(&style).inner_margin.sum().y
    }
}

/// A menu command (from a machine window's menu bar or the macOS menu bar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuAction {
    /// Start the machine, or bring its window up if it is on.
    Start,
    /// Pause or resume.
    StartStop,
    Reset,
    PowerOff,
    /// Push the boot button this many times.
    BootButton(u32),
    /// Choose the alternate boot (a `Model::alternate_boots` key).
    Boot(&'static str),
    FloppyLoad(FloppyDrive),
    FloppyNew(FloppyDrive, &'static FloppyType),
    FloppyUnload(FloppyDrive),
    FloppyWriteProtect,
    DiskLoad,
    DiskUnload,
    PackLoad(PackDrive),
    PackUnload(PackDrive),
    Configuration,
    /// The machine's settings, at the Storage page.
    StorageSettings,
    DisplaySettings,
    FullScreen,
    Zoom(Zoom),
    Scale(u8),
    FreeStretch,
    PreserveAspect,
    Linear(bool),
    StatusBar,
    Screenshot,
    ShowManager,
    NewMachine,
    Exit,
    /// Type the host clipboard's text on the guest's keyboard, or stop.
    TypeClipboard,
    Keyboard,
    About,
    ScanPlace,
    ScanRemove,
    Import,
    Remove,
    /// Open (or bring forward) a serial console's window, by its
    /// position in the View menu.
    Console(usize),
    /// Open the colour monitor's window again.
    ColourMonitor,
    /// Make an Alto pack into a Dorado or Dolphin disk (a utility, there
    /// whatever the machine).
    ConvertAltoPack(crate::machine::altoconv::AltoDisk),
}

impl MenuAction {
    /// The action's shortcut in `muda` accelerator syntax (`CmdOrCtrl` is
    /// ⌘ on macOS and Ctrl elsewhere). The native menu parses it as is; the
    /// in-window menu shows and handles it as `shortcut`.
    pub fn accelerator(self) -> Option<&'static str> {
        let mac = cfg!(target_os = "macos");
        Some(match self {
            MenuAction::NewMachine => "CmdOrCtrl+Shift+N",
            MenuAction::ShowManager => "CmdOrCtrl+Shift+M",
            MenuAction::Start => "CmdOrCtrl+Shift+S",
            MenuAction::Reset => "CmdOrCtrl+Shift+R",
            MenuAction::PowerOff => "CmdOrCtrl+Shift+P",
            MenuAction::Zoom(Zoom::Actual) => "CmdOrCtrl+0",
            MenuAction::Zoom(Zoom::In) => "CmdOrCtrl+=",
            MenuAction::Zoom(Zoom::Out) => "CmdOrCtrl+-",
            MenuAction::StatusBar => "CmdOrCtrl+Shift+B",
            MenuAction::TypeClipboard => "CmdOrCtrl+Shift+V",
            MenuAction::Console(index) => return CONSOLE_KEYS.get(index).copied(),
            MenuAction::FullScreen if mac => "Ctrl+Cmd+F",
            MenuAction::FullScreen => "F11",
            // The application menu's standard keys; in the window, Ctrl+Q
            // and Ctrl+, belong to the guest.
            MenuAction::Configuration if mac => "CmdOrCtrl+,",
            MenuAction::Exit if mac => "CmdOrCtrl+Q",
            _ => return None,
        })
    }

    /// The same shortcut for egui's key handling and menu labels.
    pub fn shortcut(self) -> Option<egui::KeyboardShortcut> {
        parse_accelerator(self.accelerator()?)
    }

    /// Commands macOS keeps in the application menu instead of the bar.
    fn in_app_menu(self) -> bool {
        matches!(self, MenuAction::About | MenuAction::Configuration | MenuAction::Exit)
    }
}

/// The serial consoles' shortcuts, by their position in the View menu.
const CONSOLE_KEYS: [&str; 9] = ["CmdOrCtrl+1", "CmdOrCtrl+2", "CmdOrCtrl+3", "CmdOrCtrl+4", "CmdOrCtrl+5", "CmdOrCtrl+6", "CmdOrCtrl+7", "CmdOrCtrl+8", "CmdOrCtrl+9"];

/// Further keys for an action besides its menu shortcut.
const ALIASES: [(MenuAction, egui::Modifiers, egui::Key); 1] = [(MenuAction::Zoom(Zoom::In), egui::Modifiers::COMMAND, egui::Key::Plus)];

fn parse_accelerator(accelerator: &str) -> Option<egui::KeyboardShortcut> {
    let mut modifiers = egui::Modifiers::NONE;
    let mut key = accelerator;
    loop {
        let (name, rest) = match key.split_once('+') {
            // "CmdOrCtrl+=" or a key that is itself '+' after a modifier.
            Some((name, rest)) if !name.is_empty() => (name, rest),
            _ => break,
        };
        modifiers |= match name {
            "CmdOrCtrl" => egui::Modifiers::COMMAND,
            "Cmd" => egui::Modifiers::MAC_CMD,
            "Ctrl" => egui::Modifiers::CTRL,
            "Shift" => egui::Modifiers::SHIFT,
            "Alt" => egui::Modifiers::ALT,
            _ => return None,
        };
        key = rest;
    }
    Some(egui::KeyboardShortcut::new(modifiers, egui::Key::from_name(key)?))
}

/// What the menus show: the commands that apply, ticks, the media names.
#[derive(Clone, PartialEq)]
pub(crate) struct MenuState {
    /// The machine the menus act on is on (its window's commands apply).
    pub has_machine: bool,
    /// There is a machine to act on (Start and Settings apply to it).
    pub selected: bool,
    pub running: bool,
    /// A text is being typed on the machine's keyboard.
    pub typing: bool,
    pub model: Model,
    /// The alternate boot (its key).
    pub boot: String,
    pub floppies: Vec<FloppyRow>,
    pub hard_disk: Option<String>,
    /// The rigid disk is attached (not on an 8010 with Trident drives).
    pub rigid_disk: bool,
    /// Drives with removable packs beyond the rigid disk (see `PackDrive`).
    pub pack_drives: Vec<PackRow>,
    pub write_protect: bool,
    pub fullscreen: bool,
    pub display: DisplaySettings,
    /// With an SPO fitted: the page on the scanner glass, if any.
    pub scanner: Option<Option<String>>,
    /// The names of the machine's serial ports set to `console`, in View
    /// menu order; `MenuAction::Console` takes the position.
    pub consoles: Vec<&'static str>,
    /// The machine has a colour monitor.
    pub colour: bool,
}

/// A floppy drive and the name of the disk in it, for the Storage menu.
#[derive(Clone, PartialEq)]
pub(crate) struct FloppyRow {
    pub drive: FloppyDrive,
    pub disk: Option<String>,
    /// What a new disk for the drive can be.
    pub types: &'static [FloppyType],
}

impl FloppyRow {
    pub fn all(cfg: &Config) -> Vec<FloppyRow> {
        cfg.model.floppy_drives().iter().map(|&drive| FloppyRow { drive, disk: cfg.floppy_in(drive).map(file_name), types: crate::machine::floppy_types(cfg) }).collect()
    }
}

impl MenuState {
    /// No machine is on: the manager's commands, with the selected machine's
    /// configuration shown in the disabled media rows.
    pub fn idle(cfg: Option<&Config>) -> MenuState {
        let mut state = MenuState {
            has_machine: false,
            selected: cfg.is_some(),
            running: false,
            typing: false,
            model: cfg.map(|c| c.model).unwrap_or(Model::Dandelion),
            boot: String::new(),
            floppies: Vec::new(),
            hard_disk: None,
            rigid_disk: true,
            pack_drives: Vec::new(),
            write_protect: false,
            fullscreen: false,
            display: DisplaySettings::default(),
            scanner: None,
            consoles: Vec::new(),
            colour: false,
        };
        if let Some(cfg) = cfg {
            state.boot = cfg.alternate_boot();
            state.floppies = FloppyRow::all(cfg);
            state.hard_disk = cfg.hard_disk.as_ref().map(|p| file_name(p));
            state.rigid_disk = !cfg.uses_trident();
            state.pack_drives = PackDrive::menu_rows(cfg);
            state.write_protect = cfg.floppy_write_protect;
            state.display = cfg.display;
        }
        state
    }
}

/// How an item shows its state.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    None,
    /// A check box: on or off.
    Check(bool),
    /// One of a set (a radio button in the window, a tick in the native menu).
    Radio(bool),
}

/// One row of a menu, rendered by both the native and the in-window menus.
#[derive(Clone, Debug, PartialEq)]
enum Node {
    Item { action: MenuAction, text: String, enabled: bool, mark: Mark },
    /// A small heading over the rows that follow.
    Heading(String),
    /// A row that only informs.
    Note(String),
    Submenu { text: String, enabled: bool, children: Vec<Node> },
    Separator,
}

fn item(action: MenuAction, text: impl Into<String>, enabled: bool) -> Node {
    Node::Item { action, text: text.into(), enabled, mark: Mark::None }
}
fn check(action: MenuAction, text: impl Into<String>, enabled: bool, on: bool) -> Node {
    Node::Item { action, text: text.into(), enabled, mark: Mark::Check(on) }
}
fn radio(action: MenuAction, text: impl Into<String>, enabled: bool, on: bool) -> Node {
    Node::Item { action, text: text.into(), enabled, mark: Mark::Radio(on) }
}
fn submenu(text: impl Into<String>, enabled: bool, children: Vec<Node>) -> Node {
    Node::Submenu { text: text.into(), enabled, children }
}

/// The menu bar, left to right, for the machine the menus act on. macOS
/// adds its application, Edit and Window menus and takes the commands
/// `in_app_menu` names into the first.
fn menus(st: &MenuState) -> Vec<(&'static str, Vec<Node>)> {
    let on = st.has_machine;
    let mut machine = vec![
        item(MenuAction::Start, if on { "Show" } else { "Start" }, st.selected),
        item(MenuAction::StartStop, if on && !st.running { "Resume" } else { "Pause" }, on),
        item(MenuAction::Reset, "Reset", on),
        item(MenuAction::PowerOff, "Power Off", on),
    ];
    if st.selected && !st.model.boot_pushes().is_empty() {
        let pushes = st.model.boot_pushes().map(|n| item(MenuAction::BootButton(n), format!("{n}-Boot"), st.running)).collect();
        machine.push(submenu("Boot Button", st.running, pushes));
    }
    if st.selected && st.model.has_alternate_boot() {
        let devices = st.model.alternate_boots().into_iter().map(|b| radio(MenuAction::Boot(b.key), b.label, on, st.boot == b.key)).collect();
        machine.push(submenu("Alternate Boot", on, devices));
    }
    machine.extend([Node::Separator, item(MenuAction::Configuration, "Settings…", st.selected), item(MenuAction::Remove, "Remove…", st.selected && !on)]);

    let fixed = on && !st.display.free_stretch;
    let d = st.display;
    let scales = (1..=4).map(|s| radio(MenuAction::Scale(s), format!("{s}×"), fixed, fixed && d.scale == f32::from(s))).collect();
    let mut view = vec![
        item(MenuAction::Zoom(Zoom::Actual), "Actual Size", fixed),
        item(MenuAction::Zoom(Zoom::In), "Zoom In", fixed),
        item(MenuAction::Zoom(Zoom::Out), "Zoom Out", fixed),
        submenu("Scale", fixed, scales),
        check(MenuAction::FreeStretch, "Free Stretch", on, on && d.free_stretch),
        check(MenuAction::PreserveAspect, "Preserve Aspect Ratio", on, on && d.preserve_aspect_ratio),
        Node::Separator,
        check(MenuAction::Linear(false), "Nearest-Neighbour Filtering", on, on && !d.linear),
        check(MenuAction::Linear(true), "Linear Filtering", on, on && d.linear),
        Node::Separator,
    ];
    // Each serial console on its own row, with its own key, set off above
    // the status bar.
    if !st.consoles.is_empty() {
        view.extend(st.consoles.iter().enumerate().map(|(i, name)| item(MenuAction::Console(i), *name, on)));
        view.push(Node::Separator);
    }
    view.extend([
        check(MenuAction::StatusBar, "Status Bar", on, on && d.status_bar),
        Node::Separator,
        item(MenuAction::FullScreen, if st.fullscreen { "Exit Full Screen" } else { "Enter Full Screen" }, on),
        item(MenuAction::Screenshot, "Save Screenshot…", on),
        item(MenuAction::ColourMonitor, "Colour Monitor", on && st.colour),
        item(MenuAction::DisplaySettings, "Display Settings…", st.selected),
    ]);

    vec![
        (
            "File",
            vec![
                item(MenuAction::NewMachine, "New Machine…", true),
                item(MenuAction::Import, "Import Configuration…", true),
                Node::Separator,
                item(MenuAction::ShowManager, "Show Manager", true),
                Node::Separator,
                item(MenuAction::Exit, "Quit Dunnock", true),
            ],
        ),
        ("Machine", machine),
        ("Storage", storage(st)),
        ("View", view),
        ("Help", vec![item(MenuAction::Keyboard, "Keyboard…", on), Node::Separator, item(MenuAction::About, "About Dunnock", true)]),
    ]
}

/// What the Edit menu has for the machine, after the text fields' commands.
/// Whether the clipboard has text is found out when it is chosen: asking
/// all the time would make the system report Dunnock reading it.
fn type_clipboard(st: &MenuState) -> Node {
    item(MenuAction::TypeClipboard, if st.typing { "Stop Typing" } else { "Type Clipboard Text" }, st.running || st.typing)
}

/// The Storage menu: each drive on a row, "unit: medium (drive)"; a drive
/// that takes removable media has a submenu to change or eject it,
/// unswappable ones are only shown.
fn storage(st: &MenuState) -> Vec<Node> {
    let on = st.has_machine;
    let name = |m: &Option<String>, none: &str| m.clone().unwrap_or_else(|| none.into());
    let mut nodes = Vec::new();
    if !st.floppies.is_empty() {
        nodes.push(Node::Heading(if st.floppies.len() > 1 { "Floppy Drives" } else { "Floppy Drive" }.into()));
        for FloppyRow { drive, disk, types } in &st.floppies {
            let text = format!("    {}: {} ({})", st.model.floppy_name(*drive), name(disk, "No disk"), st.model.floppy_kind());
            nodes.push(submenu(
                text,
                on,
                vec![
                    item(MenuAction::FloppyLoad(*drive), if disk.is_some() { "Change Disk…" } else { "Insert Disk…" }, on),
                    submenu("New Disk", on, types.iter().map(|t| item(MenuAction::FloppyNew(*drive, t), format!("{}…", t.label), on)).collect()),
                    item(MenuAction::FloppyUnload(*drive), "Eject", on && disk.is_some()),
                    check(MenuAction::FloppyWriteProtect, "Write Protect", on, st.write_protect),
                ],
            ));
        }
    }
    if !st.model.has_rigid_disk() {
        return nodes;
    }
    if !nodes.is_empty() {
        nodes.push(Node::Separator);
    }
    if st.rigid_disk {
        nodes.push(Node::Heading("Rigid Disk".into()));
        let removable = st.model.rigid_disk_removable();
        let text = format!("    0: {} ({})", name(&st.hard_disk, if removable { "No pack" } else { "No image" }), st.model.rigid_disk_kind());
        if removable {
            nodes.push(submenu(
                text,
                on,
                vec![
                    item(MenuAction::DiskLoad, if st.hard_disk.is_some() { "Change Pack…" } else { "Insert Pack…" }, on),
                    item(MenuAction::DiskUnload, "Eject", on && st.hard_disk.is_some()),
                ],
            ));
        } else {
            nodes.push(Node::Note(text));
        }
    } else {
        nodes.push(Node::Heading("Trident Disks".into()));
    }
    for pack in &st.pack_drives {
        let loaded = pack.image.is_some();
        nodes.push(submenu(
            pack.text(),
            on,
            vec![
                item(MenuAction::PackLoad(pack.drive), if loaded { "Change Pack…" } else { "Insert Pack…" }, on),
                item(MenuAction::PackUnload(pack.drive), "Eject", on && loaded),
            ],
        ));
    }
    if let Some(page) = &st.scanner {
        nodes.push(Node::Separator);
        nodes.push(Node::Heading("Scanner".into()));
        nodes.push(Node::Note(name(page, "No page on the glass")));
        nodes.push(item(MenuAction::ScanPlace, "Place Page…", true));
        nodes.push(item(MenuAction::ScanRemove, "Remove Page", page.is_some()));
    }
    nodes.push(Node::Separator);
    let conversions = crate::machine::altoconv::AltoDisk::ALL.into_iter().map(|d| item(MenuAction::ConvertAltoPack(d), d.menu_label(), true)).collect();
    nodes.push(submenu("Convert Alto Pack", true, conversions));
    nodes.push(item(MenuAction::StorageSettings, "Storage Settings…", st.selected));
    nodes
}

/// Every item that can be chosen now, submenus' included.
fn enabled_items(nodes: &[Node], out: &mut Vec<MenuAction>) {
    for node in nodes {
        match node {
            Node::Item { action, enabled: true, .. } => out.push(*action),
            Node::Submenu { enabled: true, children, .. } => enabled_items(children, out),
            _ => {}
        }
    }
}

/// The in-window menus' shortcut pressed in this frame, if any. Only where
/// the menu is in the window: the native menu handles its own keys. None
/// while the mouse and keyboard are captured by the guest.
pub(crate) fn shortcut(ctx: &egui::Context, st: &MenuState, captured: bool) -> Option<MenuAction> {
    if NATIVE_MENU || captured {
        return None;
    }
    let mut actions = Vec::new();
    for (_, nodes) in menus(st) {
        enabled_items(&nodes, &mut actions);
    }
    enabled_items(&[type_clipboard(st)], &mut actions);
    let mut keys: Vec<_> = actions.iter().filter_map(|&a| Some((a, a.shortcut()?))).collect();
    keys.extend(ALIASES.iter().filter(|(a, ..)| actions.contains(a)).map(|&(a, m, k)| (a, egui::KeyboardShortcut::new(m, k))));
    // egui matches a shortcut without Shift to a key pressed with Shift
    // too, so the shifted ones are tried first.
    keys.sort_by_key(|(_, s)| !s.modifiers.shift);
    ctx.input_mut(|i| keys.iter().find(|(_, s)| i.consume_shortcut(s)).map(|(a, _)| *a))
}

/// The in-window menu bar, the same in the manager and in every machine's
/// window, with the Edit menu after File (on macOS the system menu bar has
/// the same menus instead).
pub(crate) fn menu_bar(ui: &mut egui::Ui, st: &MenuState) -> Option<MenuAction> {
    let mut chosen = None;
    egui::MenuBar::new().ui(ui, |ui| {
        for (index, (title, nodes)) in menus(st).into_iter().enumerate() {
            ui.menu_button(title, |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                for node in nodes {
                    egui_node(ui, node, &mut chosen);
                }
            });
            // Edit, for the text fields, after File as on every platform.
            if index == 0 {
                edit_menu(ui, |ui| {
                    ui.separator();
                    egui_node(ui, type_clipboard(st), &mut chosen);
                });
            }
        }
    });
    chosen
}

fn egui_node(ui: &mut egui::Ui, node: Node, chosen: &mut Option<MenuAction>) {
    match node {
        Node::Item { action, text, enabled, mark } => {
            let clicked = match mark {
                Mark::None => {
                    let shortcut = action.shortcut().map(|s| ui.ctx().format_shortcut(&s)).unwrap_or_default();
                    ui.add_enabled(enabled, egui::Button::new(text).shortcut_text(shortcut)).clicked()
                }
                Mark::Check(mut on) => ui.add_enabled(enabled, egui::Checkbox::new(&mut on, text)).clicked(),
                Mark::Radio(on) => ui.add_enabled(enabled, egui::RadioButton::new(on, text)).clicked(),
            };
            if clicked {
                *chosen = Some(action);
                ui.close();
            }
        }
        Node::Heading(text) => widgets::caption(ui, &text),
        Node::Note(text) => {
            widgets::quiet(ui, text);
        }
        Node::Separator => {
            ui.separator();
        }
        Node::Submenu { text, enabled, children } => {
            ui.add_enabled_ui(enabled, |ui| {
                ui.menu_button(text, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    for child in children {
                        egui_node(ui, child, chosen);
                    }
                });
            });
        }
    }
}

/// A menu as the native menu bar shows it: without what the application
/// menu has, and with no separator first, last or after another.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only the macOS menu bar uses this"))]
fn native_nodes(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for node in nodes {
        match node {
            Node::Item { action, .. } if action.in_app_menu() => {}
            Node::Separator if out.is_empty() || matches!(out.last(), Some(Node::Separator)) => {}
            Node::Submenu { text, enabled, children } => out.push(Node::Submenu { text, enabled, children: native_nodes(children) }),
            node => out.push(node),
        }
    }
    if matches!(out.last(), Some(Node::Separator)) {
        out.pop();
    }
    out
}

#[cfg(target_os = "macos")]
pub use native::NativeMenu;

/// The Edit menu's commands, delivered to the text field (or console) that
/// has focus. The native menu and the in-window one share them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Find,
}

struct EditItem {
    action: EditAction,
    /// Native menu identifier.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only the macOS menu bar uses this"))]
    id: &'static str,
    title: &'static str,
    /// The command's key, with ⌘/Ctrl, and whether Shift is held too.
    key: egui::Key,
    shift: bool,
}

const fn edit_item(action: EditAction, id: &'static str, title: &'static str, key: egui::Key, shift: bool) -> EditItem {
    EditItem { action, id, title, key, shift }
}

const EDIT_ITEMS: [EditItem; 7] = [
    edit_item(EditAction::Undo, "edit-undo", "Undo", egui::Key::Z, false),
    edit_item(EditAction::Redo, "edit-redo", "Redo", egui::Key::Z, true),
    edit_item(EditAction::Cut, "edit-cut", "Cut", egui::Key::X, false),
    edit_item(EditAction::Copy, "edit-copy", "Copy", egui::Key::C, false),
    edit_item(EditAction::Paste, "edit-paste", "Paste", egui::Key::V, false),
    edit_item(EditAction::SelectAll, "edit-select-all", "Select All", egui::Key::A, false),
    edit_item(EditAction::Find, "edit-find", "Find…", egui::Key::F, false),
];

/// A separator comes before these items.
const EDIT_SEPARATORS: [usize; 2] = [2, 6];

impl EditItem {
    fn shortcut(&self) -> egui::KeyboardShortcut {
        let shift = if self.shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | shift, self.key)
    }

    /// The event that performs the command in the focused widget: the
    /// clipboard's own events, or the command's key as the platform sends
    /// it. Paste has none: `queue_edit` reads the clipboard for it.
    fn event(&self) -> Option<egui::Event> {
        let command = if cfg!(target_os = "macos") { egui::Modifiers::MAC_CMD } else { egui::Modifiers::CTRL };
        match self.action {
            EditAction::Cut => Some(egui::Event::Cut),
            EditAction::Copy => Some(egui::Event::Copy),
            EditAction::Paste => None,
            EditAction::Undo | EditAction::Redo | EditAction::SelectAll | EditAction::Find => Some(egui::Event::Key {
                key: self.key,
                physical_key: Some(self.key),
                pressed: true,
                repeat: false,
                modifiers: self.shortcut().modifiers | command,
            }),
        }
    }
}

/// Where the viewport that last had focus is kept, for the native Edit menu.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only the macOS menu bar uses this"))]
fn last_viewport_id() -> egui::Id {
    egui::Id::unique("dunnock-last-edit-viewport")
}
/// The Edit commands waiting for a viewport's next frame.
fn pending_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("dunnock-edit-events", viewport))
}
/// The widget the in-window Edit menu acts on, while it is open.
fn focus_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("dunnock-edit-focus", viewport))
}
/// The selection of the text field the in-window Edit menu acts on.
fn selection_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("dunnock-edit-selection", viewport))
}
/// The widget that gets the focus back with the command.
fn refocus_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("dunnock-edit-refocus", viewport))
}

/// Queue an Edit command for `viewport`'s next frame. Paste reads the
/// clipboard here: eframe answers `RequestPaste` only in the root viewport,
/// so it would do nothing in Settings, a machine's window or a console (nor
/// would the key on macOS, where ⌘V is the native menu's).
fn queue_edit(ctx: &egui::Context, viewport: egui::ViewportId, item: &EditItem) {
    let event = item.event().or_else(|| clipboard_text().map(|text| egui::Event::Paste(text.replace("\r\n", "\n"))));
    match event {
        Some(event) => {
            ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<egui::Event>>(pending_id(viewport)).push(event));
            ctx.request_repaint_of(viewport);
        }
        // The clipboard could not be read here: let eframe try.
        None => ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::RequestPaste),
    }
}

/// The host clipboard's text, if it has any.
#[cfg(not(test))]
pub(super) fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok().filter(|t| !t.is_empty())
}

/// Tests paste from their own clipboard, not the host's.
#[cfg(test)]
pub(super) fn clipboard_text() -> Option<String> {
    tests::CLIPBOARD.with(|c| c.borrow().clone())
}

/// A command from the native Edit menu: for the window that last had focus.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, reason = "only the macOS menu bar uses this"))]
fn dispatch_native_edit(ctx: &egui::Context, item: &EditItem) {
    if let Some(viewport) = ctx.data(|d| d.get_temp::<egui::ViewportId>(last_viewport_id())) {
        queue_edit(ctx, viewport, item);
    }
}

/// A command from the in-window Edit menu. The click that chose it may have
/// pressed and released in one frame, and egui takes focus from a widget,
/// later in such a frame, for a press anywhere else. So the focus comes
/// back, with its selection, and the command's event arrives, at the start
/// of the viewport's next frame (`edit_events`), as a Paste does (the
/// window reads the clipboard between frames). With nothing focused (a machine's own
/// window) there is nothing to act on.
fn dispatch_edit(ctx: &egui::Context, item: &EditItem) {
    let viewport = ctx.viewport_id();
    let Some(widget) = ctx.data(|d| d.get_temp::<Option<egui::Id>>(focus_id(viewport)).flatten()) else { return };
    ctx.data_mut(|d| d.insert_temp(refocus_id(viewport), Some(widget)));
    queue_edit(ctx, viewport, item);
    ctx.request_repaint();
}

/// Call at the start of every window's frame: remembers which window has
/// focus (for the native Edit menu), gives the in-window Edit menu's target
/// its focus back, and hands the window the Edit commands chosen for it.
pub fn edit_events(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    if NATIVE_MENU && ctx.input(|i| i.viewport().focused.unwrap_or(false)) {
        ctx.data_mut(|d| d.insert_temp(last_viewport_id(), viewport));
    }
    if let Some(widget) = ctx.data_mut(|d| d.remove_temp::<Option<egui::Id>>(refocus_id(viewport)).flatten()) {
        ctx.memory_mut(|m| m.request_focus(widget));
        // egui narrows a text field's selection to its cursor once the field
        // has lost focus; the command acts on the selection it had.
        if let Some(range) = ctx.data_mut(|d| d.remove_temp::<egui::text::CCursorRange>(selection_id(viewport))) {
            if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, widget) {
                state.cursor.set_char_range(Some(range));
                state.store(ctx, widget);
            }
        }
    }
    let events: Vec<egui::Event> = ctx.data_mut(|d| d.remove_temp(pending_id(viewport))).unwrap_or_default();
    if !events.is_empty() {
        ctx.input_mut(|i| i.events.extend(events));
    }
}

/// The in-window Edit menu. Its keys are the platform's own, handled by the
/// focused widget; only clicks need dispatching. `more` adds the rows after
/// them.
fn edit_menu(ui: &mut egui::Ui, more: impl FnOnce(&mut egui::Ui)) {
    let ctx = ui.ctx().clone();
    let focus_before_open = ctx.memory(|m| m.focused());
    let response = ui.menu_button("Edit", |ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        for (index, item) in EDIT_ITEMS.iter().enumerate() {
            if EDIT_SEPARATORS.contains(&index) {
                ui.separator();
            }
            let button = egui::Button::new(item.title).shortcut_text(ctx.format_shortcut(&item.shortcut()));
            if ui.add(button).clicked() {
                dispatch_edit(&ctx, item);
                ui.close();
            }
        }
        more(ui);
    });
    // Remember the focused widget, and its selection, when the pointer goes
    // down on Edit: egui takes the focus away later in that same frame, and
    // the menu bar comes before the window's widgets, so it is still named
    // here. A press that
    // finds nothing focused (Edit pressed again to close the menu) keeps
    // the earlier target.
    let pressed = response.response.contains_pointer() && ctx.input(|i| i.pointer.any_pressed());
    if focus_before_open.is_some() && pressed {
        let viewport = ctx.viewport_id();
        let selection = focus_before_open.and_then(|w| egui::text_edit::TextEditState::load(&ctx, w)).and_then(|s| s.cursor.char_range());
        ctx.data_mut(|d| {
            d.insert_temp(focus_id(viewport), focus_before_open);
            match selection {
                Some(range) => {
                    d.insert_temp(selection_id(viewport), range);
                }
                None => d.remove::<egui::text::CCursorRange>(selection_id(viewport)),
            }
        });
    }
}

/// The menu bar of a window that has only text to edit (a serial console):
/// Edit alone. On macOS the system menu bar has it.
pub(crate) fn edit_window_bar(root: &mut egui::Ui) {
    if NATIVE_MENU {
        return;
    }
    let height = menu_bar_height(root.ctx());
    egui::Panel::top("menu").exact_size(height).show(root, |ui| {
        egui::MenuBar::new().ui(ui, |ui| edit_menu(ui, |_| {}));
    });
}

/// The macOS application menu, built from the same table, with the
/// application, Edit and Window menus a Mac application has.
#[cfg(target_os = "macos")]
mod native {
    use super::{dispatch_native_edit, menus, native_nodes, type_clipboard, MenuAction, MenuState, Node, EDIT_ITEMS, EDIT_SEPARATORS};
    use eframe::egui;
    use muda::accelerator::Accelerator;
    use muda::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem as P, Submenu};
    use std::sync::mpsc::{channel, Receiver};

    /// A built row of a native menu, matching a `Node`.
    enum Entry {
        Item(MenuAction, MenuItem),
        Check(MenuAction, CheckMenuItem),
        Label(MenuItem),
        Separator,
        Submenu(Submenu, Vec<Entry>),
    }

    fn accelerator(action: MenuAction) -> Option<Accelerator> {
        action.accelerator().and_then(|a| a.parse().ok())
    }

    fn build(menu: &Submenu, nodes: &[Node]) -> Vec<Entry> {
        let mut entries = Vec::new();
        for node in nodes {
            let entry = match node {
                Node::Item { action, text, enabled, mark: super::Mark::None } => {
                    let item = MenuItem::new(text, *enabled, accelerator(*action));
                    let _ = menu.append(&item);
                    Entry::Item(*action, item)
                }
                Node::Item { action, text, enabled, mark: super::Mark::Check(on) | super::Mark::Radio(on) } => {
                    let item = CheckMenuItem::new(text, *enabled, *on, accelerator(*action));
                    let _ = menu.append(&item);
                    Entry::Check(*action, item)
                }
                Node::Heading(text) | Node::Note(text) => {
                    let item = MenuItem::new(text, false, None);
                    let _ = menu.append(&item);
                    Entry::Label(item)
                }
                Node::Separator => {
                    let _ = menu.append(&P::separator());
                    Entry::Separator
                }
                Node::Submenu { text, enabled, children } => {
                    let sub = Submenu::new(text, *enabled);
                    let children = build(&sub, children);
                    let _ = menu.append(&sub);
                    Entry::Submenu(sub, children)
                }
            };
            entries.push(entry);
        }
        entries
    }

    /// The built rows have the same kinds, actions and submenus as `nodes`,
    /// so they can be brought up to date in place.
    fn same_shape(nodes: &[Node], entries: &[Entry]) -> bool {
        nodes.len() == entries.len()
            && nodes.iter().zip(entries).all(|(node, entry)| match (node, entry) {
                (Node::Item { action, mark: super::Mark::None, .. }, Entry::Item(a, _)) => action == a,
                (Node::Item { action, mark: super::Mark::Check(_) | super::Mark::Radio(_), .. }, Entry::Check(a, _)) => action == a,
                (Node::Heading(_) | Node::Note(_), Entry::Label(_)) | (Node::Separator, Entry::Separator) => true,
                (Node::Submenu { children, .. }, Entry::Submenu(_, entries)) => same_shape(children, entries),
                _ => false,
            })
    }

    fn update(nodes: &[Node], entries: &[Entry]) {
        for (node, entry) in nodes.iter().zip(entries) {
            match (node, entry) {
                (Node::Item { text, enabled, .. }, Entry::Item(_, item)) => {
                    item.set_text(text);
                    item.set_enabled(*enabled);
                }
                (Node::Item { text, enabled, mark: super::Mark::Check(on) | super::Mark::Radio(on), .. }, Entry::Check(_, item)) => {
                    item.set_text(text);
                    item.set_enabled(*enabled);
                    item.set_checked(*on);
                }
                (Node::Heading(text) | Node::Note(text), Entry::Label(item)) => item.set_text(text),
                (Node::Submenu { text, enabled, children }, Entry::Submenu(sub, entries)) => {
                    sub.set_text(text);
                    sub.set_enabled(*enabled);
                    update(children, entries);
                }
                _ => {}
            }
        }
    }

    fn find(entries: &[Entry], id: &MenuId) -> Option<MenuAction> {
        entries.iter().find_map(|entry| match entry {
            Entry::Item(action, item) if item.id() == id => Some(*action),
            Entry::Check(action, item) if item.id() == id => Some(*action),
            Entry::Submenu(_, entries) => find(entries, id),
            _ => None,
        })
    }

    fn find_node(nodes: &[Node], action: MenuAction) -> Option<&Node> {
        nodes.iter().find_map(|node| match node {
            Node::Item { action: a, .. } if *a == action => Some(node),
            Node::Submenu { children, .. } => find_node(children, action),
            _ => None,
        })
    }

    pub struct NativeMenu {
        _menu: Menu,
        receiver: Receiver<MenuId>,
        /// The commands in menus not from the table: About, Settings, Quit
        /// and Edit's Type Clipboard Text.
        app: Vec<(MenuAction, MenuItem)>,
        /// The table's menus, in order, with their built rows.
        bar: Vec<(Submenu, Vec<Entry>)>,
        state: Option<MenuState>,
    }

    impl NativeMenu {
        /// Build the menu bar and install it as the application's.
        pub fn install(ctx: &egui::Context) -> Option<NativeMenu> {
            let menu = Menu::new();
            let table = menus(&MenuState::idle(None));
            let all: Vec<Node> = table.iter().flat_map(|(_, nodes)| nodes.clone()).chain([type_clipboard(&MenuState::idle(None))]).collect();
            let app_item = |action: MenuAction| {
                let (text, enabled) = match find_node(&all, action) {
                    Some(Node::Item { text, enabled, .. }) => (text.clone(), *enabled),
                    _ => (String::new(), true),
                };
                (action, MenuItem::new(text, enabled, accelerator(action)))
            };
            let app = vec![app_item(MenuAction::About), app_item(MenuAction::Configuration), app_item(MenuAction::Exit), app_item(MenuAction::TypeClipboard)];
            let app_menu = Submenu::with_items(
                "Dunnock",
                true,
                &[&app[0].1, &P::separator(), &app[1].1, &P::separator(), &P::services(None), &P::separator(), &P::hide(None), &P::hide_others(None), &P::show_all(None), &P::separator(), &app[2].1],
            )
            .ok()?;
            menu.append(&app_menu).ok()?;

            // Edit, for the text fields (machine names, paths): after File,
            // as on every Mac.
            let edit = Submenu::new("Edit", true);
            for (n, item) in EDIT_ITEMS.iter().enumerate() {
                if EDIT_SEPARATORS.contains(&n) {
                    edit.append(&P::separator()).ok()?;
                }
                let accelerator = format!("CmdOrCtrl+{}{}", if item.shift { "Shift+" } else { "" }, item.key.name()).parse().ok();
                edit.append(&MenuItem::with_id(item.id, item.title, true, accelerator)).ok()?;
            }
            edit.append_items(&[&P::separator(), &app[3].1]).ok()?;
            let window = Submenu::with_items("Window", true, &[&P::minimize(None), &P::maximize(None), &P::separator(), &P::close_window(None)]).ok()?;

            let count = table.len();
            let mut bar = Vec::new();
            let mut help = None;
            for (index, (title, nodes)) in table.into_iter().enumerate() {
                if index == count - 1 {
                    menu.append(&window).ok()?;
                }
                let submenu = Submenu::new(title, true);
                let entries = build(&submenu, &native_nodes(nodes));
                menu.append(&submenu).ok()?;
                if index == 0 {
                    menu.append(&edit).ok()?;
                }
                if index == count - 1 {
                    help = Some(submenu.clone());
                }
                bar.push((submenu, entries));
            }

            menu.init_for_nsapp();
            // AppKit lists the open windows in the Window menu once the menu
            // is installed; it finds the menu through the application's main
            // menu.
            window.set_as_windows_menu_for_nsapp();
            if let Some(help) = help {
                help.set_as_help_menu_for_nsapp();
            }

            let (sender, receiver) = channel();
            let repaint = ctx.clone();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                if let Some(item) = EDIT_ITEMS.iter().find(|e| e.id == event.id.0) {
                    dispatch_native_edit(&repaint, item);
                } else {
                    let _ = sender.send(event.id);
                }
                repaint.request_repaint();
            }));

            Some(NativeMenu { _menu: menu, receiver, app, bar, state: None })
        }

        /// Bring the menus up to date with the application: in place where
        /// only texts, ticks and enabled states changed, rebuilt where rows
        /// came or went.
        pub fn refresh(&mut self, s: MenuState) {
            if self.state.as_ref() == Some(&s) {
                return;
            }
            let table = menus(&s);
            for ((_, nodes), (submenu, entries)) in table.iter().zip(&mut self.bar) {
                let nodes = native_nodes(nodes.clone());
                if same_shape(&nodes, entries) {
                    update(&nodes, entries);
                } else {
                    while submenu.remove_at(0).is_some() {}
                    *entries = build(submenu, &nodes);
                }
            }
            let all: Vec<Node> = table.into_iter().flat_map(|(_, nodes)| nodes).chain([type_clipboard(&s)]).collect();
            for (action, item) in &self.app {
                if let Some(Node::Item { text, enabled, .. }) = find_node(&all, *action) {
                    item.set_text(text);
                    item.set_enabled(*enabled);
                }
            }
            self.state = Some(s);
        }

        /// Commands chosen since the last call.
        pub fn take_actions(&mut self) -> Vec<MenuAction> {
            let mut out = Vec::new();
            while let Ok(id) = self.receiver.try_recv() {
                let app = self.app.iter().find(|(_, item)| item.id() == &id).map(|(a, _)| *a);
                if let Some(a) = app.or_else(|| self.bar.iter().find_map(|(_, entries)| find(entries, &id))) {
                    out.push(a);
                }
                // Check items toggle themselves when chosen; the next
                // `refresh` puts them back to the application's state.
                self.state = None;
            }
            out
        }
    }
}

#[cfg(test)]
pub(super) fn set_clipboard(text: Option<&str>) {
    tests::CLIPBOARD.with(|c| *c.borrow_mut() = text.map(String::from));
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// What `clipboard_text` returns in tests.
        pub(super) static CLIPBOARD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    fn all_items(nodes: &[Node], out: &mut Vec<MenuAction>) {
        for node in nodes {
            match node {
                Node::Item { action, .. } => out.push(*action),
                Node::Submenu { children, .. } => all_items(children, out),
                _ => {}
            }
        }
    }

    #[test]
    fn type_clipboard_text_needs_a_running_machine_and_becomes_stop() {
        let is = |st: &MenuState, expect: (&str, bool)| match type_clipboard(st) {
            Node::Item { text, enabled, .. } => assert_eq!((text.as_str(), enabled), expect),
            _ => panic!("not an item"),
        };
        let mut st = MenuState::idle(None);
        is(&st, ("Type Clipboard Text", false));
        st.running = true;
        is(&st, ("Type Clipboard Text", true));
        st.typing = true;
        is(&st, ("Stop Typing", true));
        // A machine paused while typing can still be told to stop.
        st.running = false;
        is(&st, ("Stop Typing", true));
    }

    #[test]
    fn every_accelerator_parses_for_egui() {
        let mut actions = Vec::new();
        for (_, nodes) in menus(&MenuState::idle(None)) {
            all_items(&nodes, &mut actions);
        }
        actions.push(MenuAction::TypeClipboard);
        for a in actions {
            if let Some(acc) = a.accelerator() {
                assert!(a.shortcut().is_some(), "{a:?}: {acc}");
            }
        }
        let out = MenuAction::Zoom(Zoom::Out).shortcut().unwrap();
        assert_eq!(out.logical_key, egui::Key::Minus);
        assert!(out.modifiers.command && !out.modifiers.shift);
        let new = MenuAction::NewMachine.shortcut().unwrap();
        assert!(new.modifiers.command && new.modifiers.shift && new.logical_key == egui::Key::N);
    }

    /// eframe reads the clipboard only for the first window; the text must
    /// reach Settings, a machine's window or a console too.
    #[test]
    fn paste_reaches_a_window_other_than_the_first() {
        let ctx = egui::Context::default();
        let settings = egui::ViewportId::from_hash_of("settings");
        let paste = EDIT_ITEMS.iter().find(|i| i.action == EditAction::Paste).unwrap();
        CLIPBOARD.with(|c| *c.borrow_mut() = Some("listen:2300\r\n".into()));
        queue_edit(&ctx, settings, paste);
        let queued: Vec<egui::Event> = ctx.data_mut(|d| d.remove_temp(pending_id(settings))).unwrap_or_default();
        assert_eq!(queued, vec![egui::Event::Paste("listen:2300\n".into())]);
    }

    /// Each console has its own row and ⌘/Ctrl+number in View, in a section
    /// of its own directly above Status Bar.
    #[test]
    fn each_serial_console_has_its_own_view_item_and_key_above_the_status_bar() {
        let mut st = MenuState::idle(None);
        st.has_machine = true;
        st.selected = true;
        st.consoles = vec!["Printer port (TTY)", "RS232C port"];
        let view = menus(&st).into_iter().find(|(t, _)| *t == "View").unwrap().1;
        let at = |action| view.iter().position(|n| matches!(n, Node::Item { action: a, .. } if *a == action)).unwrap();
        let status = at(MenuAction::StatusBar);
        assert_eq!(at(MenuAction::Console(0)), status - 3);
        assert_eq!(at(MenuAction::Console(1)), status - 2);
        assert_eq!(view[status - 1], Node::Separator);
        assert_eq!(view[status - 4], Node::Separator);
        assert!(matches!(&view[status - 3], Node::Item { text, enabled: true, .. } if text == "Printer port (TTY)"));
        let key = MenuAction::Console(1).shortcut().unwrap();
        assert!(key.modifiers.command && !key.modifiers.shift && key.logical_key == egui::Key::Num2);
        assert_eq!(MenuAction::Console(9).accelerator(), None, "only nine number keys");
        // No consoles: no empty section.
        st.consoles.clear();
        let view = menus(&st).into_iter().find(|(t, _)| *t == "View").unwrap().1;
        let status = view.iter().position(|n| matches!(n, Node::Item { action: MenuAction::StatusBar, .. })).unwrap();
        assert!(view[status - 1] == Node::Separator && view[status - 2] != Node::Separator);
    }

    #[test]
    fn a_running_dorado_has_the_boot_button_above_alternate_boot() {
        let machine_menu = |model, running| {
            let mut st = MenuState::idle(None);
            (st.has_machine, st.selected, st.model, st.running) = (true, true, model, running);
            menus(&st).into_iter().find(|(t, _)| *t == "Machine").unwrap().1
        };
        let at = |nodes: &[Node], name: &str| nodes.iter().position(|n| matches!(n, Node::Submenu { text, .. } if text == name));
        for nodes in [machine_menu(Model::Dorado, true), native_nodes(machine_menu(Model::Dorado, true))] {
            let button = at(&nodes, "Boot Button").unwrap();
            assert_eq!(at(&nodes, "Alternate Boot"), Some(button + 1));
            let pushes = [(1, "1-Boot"), (2, "2-Boot"), (3, "3-Boot"), (4, "4-Boot")].map(|(n, text)| item(MenuAction::BootButton(n), text, true));
            assert_eq!(nodes[button], submenu("Boot Button", true, pushes.to_vec()));
        }
        // A paused machine cannot feel a push.
        let paused = machine_menu(Model::Dorado, false);
        assert!(matches!(paused[at(&paused, "Boot Button").unwrap()], Node::Submenu { enabled: false, .. }));
        for model in Model::ALL.into_iter().filter(|m| *m != Model::Dorado) {
            assert_eq!(at(&machine_menu(model, true), "Boot Button"), None, "{model:?}");
        }
    }

    #[test]
    fn edit_menu_commands_go_to_the_widget_focused_before_the_menu() {
        // A press on Edit, or on one of its items, takes focus from the
        // field (egui surrenders it on a press elsewhere), and a quick click
        // presses and releases in one frame. The target is remembered from
        // the press on Edit and gets focus back in the next frame, with the
        // command.
        let ctx = egui::Context::default();
        let text = std::cell::RefCell::new(String::from("abc"));
        let field = std::cell::Cell::new(None);
        let edit_at = std::cell::Cell::new(egui::Pos2::ZERO);
        let frame = |events: Vec<egui::Event>, command: Option<EditAction>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |root| {
                edit_events(root.ctx());
                egui::Panel::top("menu").show(root, |ui| {
                    egui::MenuBar::new().ui(ui, |ui| {
                        edit_at.set(ui.cursor().min + egui::vec2(8.0, 8.0));
                        edit_menu(ui, |_| {});
                    });
                });
                if let Some(action) = command {
                    let item = EDIT_ITEMS.iter().find(|i| i.action == action).unwrap();
                    dispatch_edit(root.ctx(), item);
                }
                egui::CentralPanel::default().show(root, |ui| {
                    let response = ui.text_edit_singleline(&mut *text.borrow_mut());
                    if field.get().is_none() {
                        response.request_focus();
                        field.set(Some(response.id));
                    }
                });
            });
            output.textures_delta.clear();
            (ctx.memory(|m| m.focused()), output)
        };
        frame(vec![], None);
        frame(vec![], None);
        let button = |pressed| egui::Event::PointerButton {
            pos: edit_at.get(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let click = vec![egui::Event::PointerMoved(edit_at.get()), button(true), button(false)];
        // Edit > Paste: the clipboard is read and its text arrives with
        // the focus.
        CLIPBOARD.with(|c| *c.borrow_mut() = Some("xyz".into()));
        let (focus, _) = frame(click.clone(), None);
        assert_eq!(focus, None, "the press took focus");
        let (_, output) = frame(vec![button(true), button(false)], Some(EditAction::Paste));
        assert!(!output.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::RequestPaste));
        let (focus, _) = frame(vec![], None);
        assert_eq!(focus, field.get());
        assert_eq!(*text.borrow(), "abcxyz");
        // Edit > Select All, then Cut, reach the field the same way.
        for action in [EditAction::SelectAll, EditAction::Cut] {
            frame(click.clone(), None);
            frame(vec![button(true), button(false)], Some(action));
            let (focus, _) = frame(vec![], None);
            assert_eq!(focus, field.get());
        }
        assert_eq!(*text.borrow(), "");
    }

    #[test]
    fn edit_clicks_emit_clipboard_events_or_keys_not_both() {
        let event = |action| EDIT_ITEMS.iter().find(|i| i.action == action).unwrap().event();
        assert!(matches!(event(EditAction::Cut), Some(egui::Event::Cut)));
        assert!(matches!(event(EditAction::Copy), Some(egui::Event::Copy)));
        assert!(event(EditAction::Paste).is_none());
        for (action, key, shift) in [(EditAction::Undo, egui::Key::Z, false), (EditAction::Redo, egui::Key::Z, true), (EditAction::SelectAll, egui::Key::A, false), (EditAction::Find, egui::Key::F, false)] {
            assert!(matches!(
                event(action),
                Some(egui::Event::Key { key: actual, modifiers, pressed: true, .. }) if actual == key && modifiers.command && modifiers.shift == shift
            ));
        }
    }

    #[test]
    fn edit_window_bar_takes_the_reserved_height() {
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))), ..Default::default() };
        let mut output = ctx.run_ui(input, |root| {
            let before = root.available_rect_before_wrap().top();
            edit_window_bar(root);
            let used = root.available_rect_before_wrap().top() - before;
            assert!((used - menu_bar_height(root.ctx())).abs() < 1.0, "used {used}");
        });
        output.textures_delta.clear();
    }

    #[test]
    fn native_menus_leave_the_application_menus_commands_out_and_tidy_separators() {
        for (title, nodes) in menus(&MenuState::idle(None)) {
            let nodes = native_nodes(nodes);
            assert!(!matches!(nodes.first(), Some(Node::Separator)), "{title}");
            assert!(!matches!(nodes.last(), Some(Node::Separator)), "{title}");
            assert!(nodes.windows(2).all(|w| !matches!(w, [Node::Separator, Node::Separator])), "{title}");
            let mut actions = Vec::new();
            all_items(&nodes, &mut actions);
            assert!(actions.iter().all(|a| !a.in_app_menu()), "{title}");
        }
    }

    #[test]
    fn in_window_shortcuts_come_from_the_menu_table() {
        let ctx = egui::Context::default();
        let press = |key, modifiers, st: &MenuState| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
                ..Default::default()
            };
            let mut got = None;
            let mut output = ctx.run_ui(input, |ui| got = shortcut(ui.ctx(), st, false));
            // The font atlas is uploaded once; egui checks it was taken.
            output.textures_delta.clear();
            got
        };
        let mut st = MenuState::idle(None);
        let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        if NATIVE_MENU {
            assert_eq!(press(egui::Key::N, shift, &st), None);
            return;
        }
        assert_eq!(press(egui::Key::N, shift, &st), Some(MenuAction::NewMachine));
        // Disabled without a machine on.
        assert_eq!(press(egui::Key::R, shift, &st), None);
        assert_eq!(press(egui::Key::F11, egui::Modifiers::NONE, &st), None);
        st.has_machine = true;
        st.selected = true;
        assert_eq!(press(egui::Key::R, shift, &st), Some(MenuAction::Reset));
        assert_eq!(press(egui::Key::F11, egui::Modifiers::NONE, &st), Some(MenuAction::FullScreen));
        assert_eq!(press(egui::Key::Plus, egui::Modifiers::COMMAND, &st), Some(MenuAction::Zoom(Zoom::In)));
        assert_eq!(press(egui::Key::B, shift, &st), Some(MenuAction::StatusBar));
    }
}
