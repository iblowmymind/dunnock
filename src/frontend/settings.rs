//! A machine's Settings window: its pages in a list down the left, OK and
//! Cancel at the foot. The machine's configuration is edited as a copy
//! and saved to its file on OK.

use crate::config::{Config, DateTime, NetInterface, TodMode};
use crate::machine::daybreak::sysconfig::{self, Kind};
use crate::machine::{self, Model};
use super::{style, widgets};
use eframe::egui;
use super::file_dialog::FileDialog;
use std::path::PathBuf;
use std::time::Duration;

mod instructions;

#[cfg(test)]
mod display_tests {
    use super::*;

    #[test]
    fn display_options_fit_the_narrow_settings_page() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut settings = Settings::new("test".into(), &Config::default(), Page::Display, true, PathBuf::new());
        for free in [false, true] {
            settings.edit.display.free_stretch = free;
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(400.);
                settings.display(ui);
                assert!(ui.min_size().x <= 401., "{:?}", ui.min_size());
            }).textures_delta.clear();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    System,
    Display,
    Storage,
    Network,
    Time,
    Instructions,
}

impl Page {
    fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::System => "System",
            Page::Display => "Display",
            Page::Storage => "Storage",
            Page::Network => "Connectivity",
            Page::Time => "Time",
            Page::Instructions => "Instructions",
        }
    }

    /// The pages a machine of `model` has.
    fn all(model: Model) -> Vec<Page> {
        let mut v = vec![Page::General, Page::System, Page::Display, Page::Storage, Page::Network];
        if model == Model::Dandelion {
            v.push(Page::Time);
        }
        v.push(Page::Instructions);
        v
    }
}

/// What a file dialog in Settings was opened for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Pick {
    Rigid,
    RigidNew(&'static str),
    Diablo1,
    Trident(usize, Option<&'static str>),
    BootFolder(&'static str),
    PupFile(usize),
    AltoFile(&'static str),
    Floppy,
    Eeprom,
    /// A folder for a machine's Pup File server (the machine's option
    /// prefix, e.g. "dorado"): for the share in that row of its table, or
    /// a new share at the end (usize::MAX).
    FtpDir(usize),
}

/// How the window was left this frame.
pub enum Outcome {
    /// OK: the edited configuration, checked.
    Apply(Config),
    Cancel,
}

pub struct Settings {
    /// The library machine being edited (its id).
    pub id: String,
    pub edit: Config,
    pub page: Page,
    pub(super) raise: bool,
    /// The machine is running: its type cannot change.
    pub running: bool,
    host_id_text: String,
    bad_pages_text: String,
    dialog: FileDialog,
    pick: Option<Pick>,
    /// Where new disks are made (the machine's own `disks` folder).
    disk_dir: PathBuf,
    error: Option<String>,
    /// The selected row of the Pup File server's table.
    share_sel: Option<usize>,
    /// The selected row of the boot file table.
    boot_sel: Option<usize>,
    account_sel: Option<usize>,
    trident_unit: usize,
}

impl Settings {
    /// Reflect menu actions without discarding unrelated edits in the open form.
    pub(super) fn sync_display(&mut self, old: crate::config::DisplaySettings, new: crate::config::DisplaySettings) {
        let edit = &mut self.edit.display;
        if old.scale != new.scale {
            edit.scale = new.scale;
        }
        if old.free_stretch != new.free_stretch {
            edit.free_stretch = new.free_stretch;
        }
        if old.preserve_aspect_ratio != new.preserve_aspect_ratio {
            edit.preserve_aspect_ratio = new.preserve_aspect_ratio;
        }
        if old.linear != new.linear {
            edit.linear = new.linear;
        }
        if old.status_bar != new.status_bar {
            edit.status_bar = new.status_bar;
        }
    }

    pub fn new(id: String, cfg: &Config, page: Page, running: bool, disk_dir: PathBuf) -> Settings {
        Settings {
            id,
            host_id_text: crate::config::format_host_id(cfg.host_id),
            bad_pages_text: cfg.daybreak.bad_pages().iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", "),
            edit: cfg.clone(),
            page,
            raise: false,
            running,
            dialog: FileDialog::new(),
            pick: None,
            disk_dir,
            error: None,
            share_sel: None,
            boot_sel: None,
            account_sel: None,
            trident_unit: 0,
        }
    }

    /// Draw the window as its own viewport; returns how it was left, if it was.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Outcome> {
        let title = format!("{} – Settings", self.edit.display_name());
        let vid = egui::ViewportId::from_hash_of(("settings", &self.id));
        let builder = egui::ViewportBuilder::default().with_title(title).with_inner_size([780.0, 560.0]).with_min_inner_size([640.0, 440.0]);
        ctx.show_viewport_immediate(vid, builder, |root, _| self.ui(root))
    }

    fn ui(&mut self, root: &mut egui::Ui) -> Option<Outcome> {
        let ctx = root.ctx().clone();
        if std::mem::take(&mut self.raise) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        #[cfg(target_os = "macos")]
        super::macmenu::edit_events(&ctx);
        let mut out = None;
        if ctx.input(|i| i.viewport().close_requested()) {
            out = Some(Outcome::Cancel);
        }
        self.dialog.update(&ctx);
        if let Some(path) = self.dialog.take_picked() {
            if let Some(p) = self.pick.take() {
                self.picked(p, path);
            }
        }
        let choosing = self.pick.is_some();
        if !self.dialog.is_open() {
            self.pick = None;
        }
        // A key that dismissed the picker belongs to that picker.
        let typing = ctx.egui_wants_keyboard_input();
        if !choosing && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            out = Some(Outcome::Cancel);
        }
        let confirm = !choosing && !typing && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        egui::Panel::bottom("settings-buttons").frame(egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(egui::Margin::symmetric(style::PAD as i8, 10))).show(root, |ui| {
            ui.horizontal(|ui| {
                // The buttons at the right; what there is to say in the
                // space left of them.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let answer = widgets::dialog_buttons_here(ui, "OK", true, false).or(confirm.then_some(true));
                    match answer {
                        Some(true) => match self.checked() {
                            Ok(c) => out = Some(Outcome::Apply(c)),
                            Err(e) => self.error = Some(e),
                        },
                        Some(false) => out = Some(Outcome::Cancel),
                        None => {}
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        if let Some(e) = &self.error {
                            ui.add(egui::Label::new(egui::RichText::new(e).color(ui.visuals().error_fg_color)).wrap());
                        }
                    });
                });
            });
        });
        egui::Panel::left("settings-pages").resizable(false).exact_size(160.0).show(root, |ui| {
            ui.add_space(4.);
            let pages: Vec<(Page, &str)> = Page::all(self.edit.model).into_iter().map(|p| (p, p.label())).collect();
            widgets::nav(ui, &pages, &mut self.page, true);
        });
        if !Page::all(self.edit.model).contains(&self.page) {
            self.page = Page::General;
        }
        let frame = style::page_frame(&ctx.global_style()).inner_margin(style::PAGE_MARGIN);
        egui::CentralPanel::default().frame(frame).show(root, |ui| {
            widgets::page(ui, |ui| match self.page {
                Page::General => self.general(ui),
                Page::System => self.system(ui),
                Page::Display => self.display(ui),
                Page::Storage => self.storage(ui),
                Page::Network => self.network(ui),
                Page::Time => self.time(ui),
                Page::Instructions => instructions::show(ui, self.edit.model),
            });
        });
        out
    }

    /// The edited configuration with its text fields parsed.
    fn checked(&self) -> Result<Config, String> {
        let mut e = self.edit.clone();
        e.host_id = crate::config::parse_host_id(&self.host_id_text).ok_or("The host ID must be 12 hexadecimal digits")?;
        if matches!(e.model, Model::Daybreak | Model::Duke) {
            e.daybreak.set("bad_pages", &self.bad_pages_text)?;
            e.daybreak.normalize();
        }
        if e.name.trim().is_empty() {
            return Err("The machine needs a name".into());
        }
        for (what, v) in [("RS232C port", &e.rs232), ("printer port", &e.dce)] {
            crate::serial::Link::check(v).map_err(|err| format!("{what}: {err}"))?;
        }
        Ok(e)
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        self.error = None;
        match pick {
            Pick::Rigid => {
                self.edit.hard_disk = Some(path);
                self.edit.daybreak.disk_auto = true;
            }
            Pick::Trident(unit, kind) => {
                if let Some(kind) = kind {
                    if let Err(error) = machine::new_disk(Model::Dorado, kind, &path, self.edit.host_id) {
                        self.error = Some(error);
                        return;
                    }
                }
                self.edit.options.insert(format!("alto.trident{unit}"), path.display().to_string());
            }
            Pick::Diablo1 => {
                self.edit.options.insert("alto.disk1".into(), path.display().to_string());
            }
            Pick::BootFolder(key) => {
                self.edit.options.insert(key.into(), path.display().to_string());
            }
            Pick::PupFile(index) => {
                let mut rows = crate::localnet::presets::boot_rows(&self.edit);
                if let Some(row) = rows.get_mut(index) {
                    let mut fields = row.split_whitespace();
                    let kind = fields.next().unwrap_or("pup");
                    let number = fields.next().unwrap_or("0");
                    *row = format!("{kind} {number} {}", path.display());
                    crate::localnet::services::set_boot_rows(&mut self.edit.options, &rows);
                }
            }
            Pick::AltoFile(prefix) => {
                let name = path.display().to_string();
                if name.contains(',') {
                    self.error = Some("Please choose a file whose path contains no commas.".into());
                    return;
                }
                let list = self.edit.options.entry(format!("{prefix}.alto_add")).or_default();
                if !list.is_empty() {
                    list.push(',');
                }
                list.push_str(&name);
            }
            Pick::RigidNew(kind) => match machine::new_disk(self.edit.model, kind, &path, self.edit.host_id) {
                Ok(_) => {
                    self.edit.options.remove("dolphin.import_alto");
                    self.edit.hard_disk = Some(path);
                    self.edit.daybreak.disk_auto = true;
                }
                Err(e) => self.error = Some(e),
            },
            Pick::Floppy => self.edit.floppy = Some(path),
            Pick::Eeprom => self.edit.eeprom = Some(path),
            Pick::FtpDir(row) => {
                use crate::localnet::services;
                use crate::machine::dolphin::pupftp::Share;
                let mut rows = services::share_rows(&self.edit.options);
                let dir = path.display().to_string();
                match rows.get_mut(row) {
                    Some(r) => {
                        if r.name.trim().is_empty() {
                            r.name = Share::default_name(&path);
                        }
                        r.dir = dir;
                    }
                    None => {
                        rows.push(services::ShareRow { on: true, server: String::new(), name: Share::default_name(&path), dir });
                        self.share_sel = Some(rows.len() - 1);
                    }
                }
                services::set_share_rows(&mut self.edit.options, &rows);
            }
        }
    }

    fn open(&mut self, pick: Pick) {
        if self.dialog.is_open() {
            return;
        }
        self.pick = Some(pick);
        match pick {
            Pick::RigidNew(_) | Pick::Trident(_, Some(_)) => {
                let _ = std::fs::create_dir_all(&self.disk_dir);
                self.dialog = FileDialog::new().initial_directory(self.disk_dir.clone()).default_file_name("disk.rd");
                self.dialog.save_file();
            }
            Pick::BootFolder(_) => {
                self.dialog = FileDialog::new().title("Pup boot files");
                self.dialog.pick_directory();
            }
            Pick::FtpDir(row) => {
                let rows = crate::localnet::services::share_rows(&self.edit.options);
                let cur = rows.get(row).or(rows.last()).map(|r| PathBuf::from(&r.dir)).filter(|p| p.is_dir());
                let mut d = FileDialog::new().title("Folder to share on the Pup File server");
                if let Some(c) = cur {
                    d = d.initial_directory(c);
                }
                self.dialog = d;
                self.dialog.pick_directory();
            }
            _ => {
                self.dialog = FileDialog::new();
                self.dialog.pick_file();
            }
        }
    }

    // ---- Pages ----

    fn general(&mut self, ui: &mut egui::Ui) {
        let running = self.running;
        widgets::card(ui, "Machine", |ui| {
            widgets::form(ui, "general", |ui| {
                widgets::row(ui, "Name", |ui| {
                    ui.add(widgets::text_edit(&mut self.edit.name).desired_width(280.0));
                });
                widgets::row(ui, "Type", |ui| {
                    ui.add_enabled_ui(!running, |ui| {
                        egui::ComboBox::from_id_salt("model").width(280.0).selected_text(self.edit.model.label()).show_ui(ui, |ui| {
                            for m in Model::ALL {
                                ui.selectable_value(&mut self.edit.model, m, m.label());
                            }
                        });
                    })
                    .response
                    .on_disabled_hover_text("Power the machine off to change its type");
                });
                widgets::row(ui, "Host ID", |ui| {
                    ui.add(widgets::text_edit(&mut self.host_id_text).desired_width(280.0));
                });
            });
        });
        widgets::card(ui, "Running", |ui| {
            ui.checkbox(&mut self.edit.start, "Start this machine when Dunnock opens");
            ui.checkbox(&mut self.edit.throttle, "Cap speed to 100%");
        });
    }

    fn system(&mut self, ui: &mut egui::Ui) {
        match self.edit.model {
            Model::Dandelion => {
                widgets::card(ui, "Processor", |ui| {
                    widgets::form(ui, "sys", |ui| {
                        widgets::row(ui, "Memory", |ui| {
                            egui::ComboBox::from_id_salt("mem").width(200.0).selected_text(format!("{} KW", self.edit.memory_kw)).show_ui(ui, |ui| {
                                for kw in (128..=crate::config::MAX_MEMORY_KW).step_by(128) {
                                    let label = if kw > 768 { format!("{kw} KW (XSIS 1108)") } else { format!("{kw} KW") };
                                    ui.selectable_value(&mut self.edit.memory_kw, kw, label);
                                }
                            });
                        });
                        widgets::row(ui, "Control store", |ui| {
                            egui::ComboBox::from_id_salt("cs").width(200.0).selected_text(format!("{}K", self.edit.control_store_kw)).show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.edit.control_store_kw, 4, "4K (standard CP)");
                                for kw in [8, 12, 16] {
                                    ui.selectable_value(&mut self.edit.control_store_kw, kw, format!("{kw}K (extended CP)"));
                                }
                            });
                        });
                    });
                    ui.checkbox(&mut self.edit.print_server, "Print-server (LSEP) wakeups");
                });
            }
            Model::Dolphin => self.dolphin_system(ui),
            Model::Dorado => self.dorado_system(ui),
            Model::Alto => self.alto_system(ui),
            Model::Daybreak | Model::Duke => {
                let duke = self.edit.model == Model::Duke;
                if duke {
                    widgets::hint(ui, "Fixed hardware: MPB-2 with a 16K control store, DCM-2 with 4 MB.");
                    ui.add_space(style::GAP);
                }
                self.section_memory(ui, duke);
                self.section_options(ui, duke);
                self.section_console_and_boot(ui);
                self.section_advanced(ui, duke);
                self.edit.daybreak.normalize();
            }
        }
    }

    fn dolphin_system(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.edit.options;
        let get = |o: &std::collections::BTreeMap<String, String>, k: &str, d: &str| o.get(&format!("dolphin.{k}")).cloned().unwrap_or_else(|| d.to_string());
        let mut boards = get(opts, "storage_boards", "6");
        let mut crystal = get(opts, "crystal_mhz", "40");
        let mut kw = get(opts, "storage_card_kwords", "96");
        let mut terminal = get(opts, "terminal", "lf");
        let mut boot = get(opts, "boot", "default");
        widgets::card(ui, "Processor", |ui| {
            widgets::form(ui, "d0sys", |ui| {
                widgets::row(ui, "Memory boards", |ui| {
                    egui::ComboBox::from_id_salt("d0mem").width(240.0).selected_text(format!("{} boards", boards)).show_ui(ui, |ui| {
                        for n in 1..=8 {
                            ui.selectable_value(&mut boards, n.to_string(), format!("{n} boards"));
                        }
                    });
                });
                widgets::row(ui, "Board size", |ui| {
                    egui::ComboBox::from_id_salt("d0card").width(240.0).selected_text(format!("{kw}K words")).show_ui(ui, |ui| {
                        for k in ["64", "96", "128"] {
                            ui.selectable_value(&mut kw, k.to_string(), format!("{k}K words"));
                        }
                    });
                });
                widgets::row(ui, "Crystal", |ui| {
                    egui::ComboBox::from_id_salt("d0xtal").width(240.0).selected_text(format!("{crystal} MHz")).show_ui(ui, |ui| {
                        for f in ["40", "44.5", "50"] {
                            ui.selectable_value(&mut crystal, f.to_string(), format!("{f} MHz"));
                        }
                    });
                });
            });
            widgets::hint(ui, "Smalltalk-80 needs four 128K-word boards.");
        });
        widgets::card(ui, "Terminal", |ui| {
            widgets::form(ui, "d0term", |ui| {
                widgets::row(ui, "Monitor", |ui| {
                    egui::ComboBox::from_id_salt("d0mon").width(240.0).selected_text(if terminal == "csl" { "CSL (608 × 808)" } else { "Large format (1024 × 808)" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut terminal, "lf".to_string(), "Large format (1024 × 808)");
                        ui.selectable_value(&mut terminal, "csl".to_string(), "CSL (608 × 808)");
                    });
                });
            });
        });
        widgets::card(ui, "Boot", |ui| {
            widgets::form(ui, "d0boot", |ui| {
                widgets::row(ui, "Power-on keys", |ui| {
                    let label = |b: &str| -> String {
                        match crate::machine::dolphin::BOOT_SELECTIONS.iter().find(|s| s.0 == b) {
                            Some((n, k, _)) => format!("{n} (keys {k})"),
                            None => "None (Initial's default)".to_string(),
                        }
                    };
                    egui::ComboBox::from_id_salt("d0bootsel").width(240.0).selected_text(label(&boot)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut boot, "default".to_string(), label("default"));
                        for (n, _, _) in crate::machine::dolphin::BOOT_SELECTIONS.iter() {
                            ui.selectable_value(&mut boot, n.to_string(), label(n));
                        }
                    });
                });
            });
            widgets::hint(ui, "Keys held down when the machine is switched on, with the keyboard's boot button (Pause) pressed once the microcode is up, as on a real Dolphin (D = Alto disk, P = Pilot disk, BS = Ethernet). Later boots: hold the keys and press Pause.");
        });
        opts.insert("dolphin.boot".into(), boot);
        opts.insert("dolphin.storage_boards".into(), boards);
        opts.insert("dolphin.storage_card_kwords".into(), kw);
        opts.insert("dolphin.crystal_mhz".into(), crystal);
        opts.insert("dolphin.terminal".into(), terminal);
    }

    fn dorado_system(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.edit.options;
        let get = |o: &std::collections::BTreeMap<String, String>, k: &str, d: &str| o.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string());
        let mut mem = get(opts, "memory_mw", "1");
        let mut dispm = get(opts, "dispm", "false");
        let mut monitor = get(opts, "monitor", "alto");
        let mut keys = get(opts, "boot_keys", "").trim().to_ascii_uppercase();
        let mut pkey = get(opts, "partition_key", "").trim().to_string();
        widgets::card(ui, "Processor", |ui| {
            widgets::form(ui, "d1sys", |ui| {
                widgets::row(ui, "Memory", |ui| {
                    egui::ComboBox::from_id_salt("d1mem").width(240.0).selected_text(format!("{mem}M words")).show_ui(ui, |ui| {
                        for n in ["1", "2", "4"] {
                            ui.selectable_value(&mut mem, n.to_string(), format!("{n}M words"));
                        }
                    });
                });
            });
        });
        widgets::card(ui, "Boot", |ui| {
            widgets::form(ui, "d1boot", |ui| {
                widgets::row(ui, "Power-on keys", |ui| {
                    let label = |k: &str| -> String {
                        if k == "BS QUOTE" {
                            return "NetExec (Backspace + quote)".into();
                        }
                        match crate::machine::dorado::system::BOOT_KEYS.iter().find(|b| b.0 == k) {
                            Some((k, what, bfn)) => format!("{what} (key {k}, boot file {bfn:o})"),
                            None => "None (disk, then Ethernet 110)".to_string(),
                        }
                    };
                    egui::ComboBox::from_id_salt("d1keys").width(240.0).selected_text(label(&keys)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut keys, String::new(), label(""));
                        ui.selectable_value(&mut keys, "BS QUOTE".into(), label("BS QUOTE"));
                        for (k, _, _) in crate::machine::dorado::system::BOOT_KEYS {
                            ui.selectable_value(&mut keys, k.to_string(), label(k));
                        }
                    });
                });
            });
            widgets::form(ui, "d1partkey", |ui| {
                widgets::row(ui, "Partition key", |ui| {
                    let label = |k: &str| -> String {
                        match crate::machine::dorado::system::PARTITION_KEYS.iter().find(|p| p.0 == k) {
                            Some((k, n)) => format!("{k} (partition {n})"),
                            None => "None (the emulator's default)".to_string(),
                        }
                    };
                    egui::ComboBox::from_id_salt("d1pkey").width(240.0).selected_text(label(&pkey)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut pkey, String::new(), label(""));
                        for (k, _) in crate::machine::dorado::system::PARTITION_KEYS {
                            ui.selectable_value(&mut pkey, k.to_string(), label(k));
                        }
                    });
                });
            });
            widgets::hint(ui, "Keys held down when the machine is switched on or reset; Initial reads them and boots that microcode from the Ethernet. With none held it boots the microcode in the disk's Initial region, if the disk has one, else Alto/Mesa from the Ethernet. Ethernet boots need a boot server on the wire (Connectivity). A partition key is held a moment longer, for the Alto emulator's disk boot: AltoMesaDorado and DoradoLispMC take 1 to 9, the 1981 Smalltalk microcode only 1 to 5.");
        });
        widgets::card(ui, "Display", |ui| {
            widgets::form(ui, "d1disp", |ui| {
                widgets::row(ui, "Boards", |ui| {
                    egui::ComboBox::from_id_salt("d1dispm").width(240.0).selected_text(if dispm == "true" { "DispY + DispM" } else { "DispY only" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut dispm, "false".to_string(), "DispY only");
                        ui.selectable_value(&mut dispm, "true".to_string(), "DispY + DispM");
                    });
                });
                widgets::row(ui, "Monitor", |ui| {
                    egui::ComboBox::from_id_salt("d1mon").width(240.0).selected_text(if monitor == "lf" { "Large format" } else { "Alto format" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut monitor, "alto".to_string(), "Alto format");
                        ui.selectable_value(&mut monitor, "lf".to_string(), "Large format");
                    });
                });
            });
            widgets::hint(ui, "Cedar needs the DispM board. Interlisp-D needs the large-format monitor.");
        });
        opts.insert("dorado.memory_mw".into(), mem);
        opts.insert("dorado.dispm".into(), dispm);
        opts.insert("dorado.monitor".into(), monitor);
        opts.insert("dorado.boot_keys".into(), keys);
        opts.insert("dorado.partition_key".into(), pkey);
        opts.remove("dorado.microcode");
        opts.remove("dorado.start");
        opts.remove("dorado.boot");
    }

    fn alto_system(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.edit.options;
        let get = |o: &std::collections::BTreeMap<String, String>, k: &str, d: &str| o.get(&format!("alto.{k}")).cloned().unwrap_or_else(|| d.to_string());
        let mut banks = get(opts, "memory_banks", "4");
        let mut ram = get(opts, "ram", "3k");
        let mut keys = get(opts, "boot_keys", "").trim().to_ascii_uppercase();
        widgets::card(ui, "Processor", |ui| {
            widgets::form(ui, "altosys", |ui| {
                widgets::row(ui, "Memory", |ui| {
                    egui::ComboBox::from_id_salt("altomem").width(240.0).selected_text(format!("{}K words", 64 * banks.parse::<u32>().unwrap_or(4))).show_ui(ui, |ui| {
                        ui.selectable_value(&mut banks, "1".to_string(), "64K words (standard)");
                        ui.selectable_value(&mut banks, "4".to_string(), "256K words (extended memory)");
                    });
                });
                widgets::row(ui, "Control RAM", |ui| {
                    egui::ComboBox::from_id_salt("altoram").width(240.0).selected_text(ram.to_uppercase()).show_ui(ui, |ui| {
                        ui.selectable_value(&mut ram, "1k".to_string(), "1K RAM");
                        ui.selectable_value(&mut ram, "3k".to_string(), "3K RAM, 8 S-register banks");
                    });
                });
            });
            widgets::hint(ui, "Alto II options: the extended memory board and the 3K control RAM (needed by Smalltalk and later Mesa microcode).");
        });
        widgets::card(ui, "Boot", |ui| {
            widgets::form(ui, "altoboot", |ui| {
                widgets::row(ui, "Power-on keys", |ui| {
                    let label = |k: &str| -> String {
                        match crate::machine::alto::system::BOOT_KEYS.iter().find(|b| b.0 == k) {
                            Some((k, what)) => format!("{what} (keys {k})"),
                            None => "None (boot from the disk)".to_string(),
                        }
                    };
                    egui::ComboBox::from_id_salt("altokeys").width(240.0).selected_text(label(&keys)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut keys, String::new(), label(""));
                        for (k, _) in crate::machine::alto::system::BOOT_KEYS {
                            ui.selectable_value(&mut keys, k.to_string(), label(k));
                        }
                    });
                });
            });
            widgets::hint(ui, "Keys held down when the machine is switched on or reset, as on a real Alto: BS boots from the Ethernet (the boot server's Breath of Life loader), which needs a boot server on the wire (Connectivity). Later boots: hold the keys and press Pause.");
        });
        opts.insert("alto.boot_keys".into(), keys);
        opts.insert("alto.memory_banks".into(), banks);
        opts.insert("alto.ram".into(), ram);
    }

    fn display(&mut self, ui: &mut egui::Ui) {
        let display = &mut self.edit.display;
        widgets::card(ui, "Window", |ui| {
            widgets::form(ui, "disp", |ui| {
                widgets::row(ui, "Sizing", |ui| {
                    ui.checkbox(&mut display.free_stretch, "Free stretch");
                    ui.checkbox(&mut display.preserve_aspect_ratio, "Preserve aspect ratio");
                });
                widgets::row(ui, "Scale", |ui| {
                    ui.add_enabled_ui(!display.free_stretch, |ui| {
                        super::display::scale_slider(ui, &mut display.scale);
                    });
                });
                widgets::row(ui, "Filtering", |ui| {
                    ui.radio_value(&mut display.linear, false, "Nearest neighbour");
                    ui.radio_value(&mut display.linear, true, "Linear");
                });
            });
            widgets::hint(ui, "Free stretch follows the window size. Whole-number scales always use nearest neighbour.");
            ui.checkbox(&mut display.status_bar, "Show status bar");
            ui.checkbox(&mut self.edit.slow_phosphor, "Slow phosphor simulation");
        });
    }

    fn alto_import(&mut self, ui: &mut egui::Ui, prefix: &'static str) {
        widgets::card(ui, "Alto pack import", |ui| {
            if prefix == "dolphin" {
                let mut import = self.edit.option("dolphin.import_alto") == Some("true");
                if ui.checkbox(&mut import, "Build an SA4000 from the selected Alto pack").changed() {
                    self.edit.options.insert("dolphin.import_alto".into(), import.to_string());
                }
                if !import {
                    return;
                }
                widgets::hint(ui, "The first boot creates a .sa4000 beside the pack with InitialAltoD0 and partition 1. Later boots reuse that disk.");
            } else {
                let mut two = self.edit.option("dorado.alto_disks") == Some("2");
                if ui.checkbox(&mut two, "Extend the Alto file system onto a second drive").changed() {
                    self.edit.options.insert("dorado.alto_disks".into(), if two { "2" } else { "1" }.into());
                }
            }
            widgets::hint(ui, "These options apply once, when importing into an empty partition. Leave them blank to copy the pack as supplied.");
            widgets::form(ui, "altoimport", |ui| {
                for (key, label, hint) in [
                    ("keep", "Keep only", "Alto file names, comma separated"),
                    ("del", "Remove", "Alto file names, comma separated"),
                    ("add", "Add files", "Host paths, comma separated"),
                    ("vmem", "Lisp.VirtualMem", "Pages or max"),
                ] {
                    widgets::row(ui, label, |ui| {
                        let option = format!("{prefix}.alto_{key}");
                        let mut value = self.edit.option(&option).unwrap_or_default().to_owned();
                        if ui.add(widgets::text_edit(&mut value).hint_text(hint)).changed() {
                            self.edit.options.insert(option, value);
                        }
                        if key == "add" && ui.button("Choose…").clicked() {
                            self.open(Pick::AltoFile(prefix));
                        }
                    });
                }
            });
        });
    }

    fn storage(&mut self, ui: &mut egui::Ui) {
        let name = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "None".into());
        let model = self.edit.model;
        widgets::card(ui, "Rigid disk", |ui| {
            ui.add(egui::Label::new(name(&self.edit.hard_disk)).wrap());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Choose…").clicked() {
                    self.open(Pick::Rigid);
                }
                let types = machine::disk_types(model);
                ui.add_enabled_ui(!types.is_empty(), |ui| {
                    ui.menu_button("New Disk", |ui| {
                        for (key, desc) in types {
                            if ui.button(desc).clicked() {
                                self.open(Pick::RigidNew(key));
                                ui.close();
                            }
                        }
                    });
                });
                if ui.add_enabled(self.edit.hard_disk.is_some(), egui::Button::new("Remove")).clicked() {
                    self.edit.hard_disk = None;
                }
            });
            if matches!(model, Model::Daybreak | Model::Duke) {
                widgets::divider(ui, style::GAP);
                self.section_disk(ui, model == Model::Duke);
            }
            if model == Model::Dorado {
                widgets::divider(ui, style::GAP);
                let opts = &mut self.edit.options;
                let mut part = opts.get("dorado.alto_partition").cloned().unwrap_or_else(|| "19".into());
                widgets::form(ui, "d1part", |ui| {
                    widgets::row(ui, "Alto pack goes in", |ui| {
                        let label = if part == "all" { "All empty partitions".to_owned() } else { format!("Partition {part}") };
                        egui::ComboBox::from_id_salt("d1altopart").width(200.0).selected_text(label).show_ui(ui, |ui| {
                            ui.selectable_value(&mut part, "all".to_owned(), "All empty partitions");
                            for n in 1..=19 {
                                ui.selectable_value(&mut part, n.to_string(), format!("Partition {n}"));
                            }
                        });
                    });
                });
                widgets::hint(ui, "An Alto pack (.dsk or .bfs) chosen as the rigid disk is copied onto this Alto partition of a T-300 image beside it (.dorado). AltoMesaDorado and DoradoLispMC boot partition 19 unless a partition key is held; the 1981 Smalltalk microcode knows only partitions 1 to 5 and boots 5. Choosing another partition later copies the pack there too, if that partition is still empty.");
                opts.insert("dorado.alto_partition".into(), part);
            }
        });
        match model {
            Model::Alto => widgets::card(ui, "Diablo drive 1", |ui| {
                ui.add(egui::Label::new(self.edit.option("alto.disk1").unwrap_or("None")).wrap());
                ui.horizontal(|ui| {
                    if ui.button("Choose…").clicked() {
                        self.open(Pick::Diablo1);
                    }
                    if ui.add_enabled(self.edit.option("alto.disk1").is_some(), egui::Button::new("Remove")).clicked() {
                        self.edit.options.remove("alto.disk1");
                    }
                });
                widgets::hint(ui, "For a two-drive CopyDisk dump, choose the dump as the rigid disk and leave drive 1 empty.");
            }),
            Model::Dolphin => self.alto_import(ui, "dolphin"),
            Model::Dorado => self.alto_import(ui, "dorado"),
            _ => {}
        }
        if model == Model::Alto {
            widgets::card(ui, "Trident drives", |ui| {
                egui::ComboBox::from_id_salt("trident_unit")
                    .selected_text(format!("Unit {}", self.trident_unit))
                    .show_ui(ui, |ui| {
                        for unit in 0..machine::alto::trident::MAX_DRIVES {
                            ui.selectable_value(&mut self.trident_unit, unit, format!("Unit {unit}"));
                        }
                    });
                let unit = self.trident_unit;
                let key = format!("alto.trident{unit}");
                ui.add(egui::Label::new(self.edit.option(&key).unwrap_or("None")).wrap());
                ui.horizontal(|ui| {
                    if ui.button("Choose…").clicked() {
                        self.open(Pick::Trident(unit, None));
                    }
                    ui.menu_button("New Disk", |ui| {
                        for (kind, label) in [("t80-tfs", "T-80 (Alto TFS)"), ("t300-tfs", "T-300 (Alto TFS)")] {
                            if ui.button(label).clicked() {
                                self.open(Pick::Trident(unit, Some(kind)));
                                ui.close();
                            }
                        }
                    });
                    if ui.add_enabled(self.edit.option(&key).is_some(), egui::Button::new("Remove")).clicked() {
                        self.edit.options.remove(&key);
                    }
                });
            });
        }
        if model.has_floppy() {
            widgets::card(ui, "Floppy disk", |ui| {
                ui.add(egui::Label::new(name(&self.edit.floppy)).wrap());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Choose…").clicked() {
                        self.open(Pick::Floppy);
                    }
                    if ui.add_enabled(self.edit.floppy.is_some(), egui::Button::new("Eject")).clicked() {
                        self.edit.floppy = None;
                    }
                    ui.checkbox(&mut self.edit.floppy_write_protect, "Write protected");
                });
            });
        }
        widgets::card(ui, "Timing", |ui| {
            ui.checkbox(&mut self.edit.fast_disks, "Uncap disk and floppy speed");
        });
    }

    fn network(&mut self, ui: &mut egui::Ui) {
        widgets::card(ui, "Ethernet", |ui| {
            ui.radio_value(&mut self.edit.net_interface, NetInterface::None, "Not attached");
            ui.radio_value(&mut self.edit.net_interface, NetInterface::NetHub, "Dodo NetHub");
            ui.add_enabled_ui(self.edit.net_interface == NetInterface::NetHub, |ui| {
                widgets::form(ui, "hub", |ui| {
                    widgets::row(ui, "Host", |ui| {
                        ui.add(widgets::text_edit(&mut self.edit.nethub_host));
                    });
                    widgets::row(ui, "Port", |ui| {
                        ui.add(egui::DragValue::new(&mut self.edit.nethub_port).range(1..=65535));
                    });
                });
            });
            ui.radio_value(&mut self.edit.net_interface, NetInterface::Local, "Local network services");
            widgets::hint(ui, "The emulator's own boot, file and name servers for this machine. Each service below that is turned on answers on this machine's Ethernet.");
        });
        if self.edit.net_interface == NetInterface::Local {
            self.local_services(ui);
        }
        if !self.edit.model.has_serial() {
            return;
        }
        let d = self.edit.model == Model::Dandelion;
        widgets::card(ui, "Serial ports", |ui| {
            widgets::form(ui, "serial", |ui| {
                for (label, v) in [(if d { "RS232C (option)" } else { "RS232C port A" }, &mut self.edit.rs232), (if d { "Printer port" } else { "DCE port" }, &mut self.edit.dce)] {
                    widgets::row(ui, label, |ui| {
                        ui.add(widgets::text_edit(v));
                        if crate::serial::Link::check(v).is_err() {
                            ui.colored_label(ui.visuals().error_fg_color, "Not understood");
                        }
                    });
                }
            });
            widgets::hint(ui, "none, printer[:PAPER], 4045[:PAPER], listen:PORT, connect:HOST:PORT or file:PATH");
        });
    }

    fn download_instructions(ui: &mut egui::Ui, model: Model, rows: &mut Vec<crate::localnet::services::ShareRow>) {
        ui.label("Downloads and volumes by operating system");
        for preset in crate::localnet::presets::for_model(model) {
            egui::CollapsingHeader::new(preset.label).id_salt(preset.id).show(ui, |ui| {
                if let Some(command) = preset.mirror_command() {
                    widgets::hint(ui, "Run in the folder containing parc-mirror.py and boot-presets.txt.");
                    widgets::command(ui, &command);
                } else {
                    widgets::hint(ui, "Supply the boot files from your own media.");
                }
                let folders = preset.volume_folders();
                let media = preset.own_media().collect::<Vec<_>>();
                egui::Grid::new(("volumes", preset.id)).spacing([12., 3.]).show(ui, |ui| {
                    for title in ["Server", "Volume", "Folder"] {
                        widgets::quiet(ui, title);
                    }
                    ui.end_row();
                    for (server, volume, folder) in &folders {
                        ui.label(*server);
                        ui.label(*volume);
                        ui.label(folder);
                        ui.end_row();
                    }
                });
                if ui.button("Add missing rows").clicked() {
                    preset.add_volume_rows(rows);
                }
                widgets::hint(ui, "Choose a folder for each row below and check On.");
                if !media.is_empty() {
                    widgets::hint(ui, &format!("Put {} in Boot, or select each <Boot> row under Boot server and click Choose file.", media.join(", ")));
                }
                if preset.cedar_install() {
                    widgets::hint(ui, "Enable Share folders over Pup FTP for installation. The command adds the installer fonts to CedarFonts.");
                } else if preset.id == "1100-klamath" {
                    widgets::hint(ui, "Enable Pup boot and Share folders over Pup FTP. Choose alphamesa-ether (BS V) for the September Othello installer.");
                }
            });
        }
    }

    /// The machine's local network services, shown when its Ethernet is
    /// set to Local network services.  A real machine boots
    /// the same way with or without them; they stand in for the boot, file
    /// and name servers that were on the PARC and Xerox networks.
    fn local_services(&mut self, ui: &mut egui::Ui) {
        use crate::localnet::services;
        let ten = !matches!(self.edit.model, Model::Dolphin | Model::Dorado | Model::Alto);
        let key = |k: &str| format!("localnet.{k}");
        let flag = |o: &mut services::Options, ui: &mut egui::Ui, k: &str, label: &str| {
            let mut v = services::flag(o, k);
            if ui.checkbox(&mut v, label).changed() {
                o.insert(key(k), v.to_string());
            }
        };

        widgets::card(ui, "Boot server", |ui| {
            flag(&mut self.edit.options, ui, "pup_boot", "Pup boot server");
            if !ten && services::flag(&self.edit.options, "pup_boot") {
                let key = match self.edit.model {
                    Model::Dorado => "dorado.boot_dir",
                    Model::Dolphin => "dolphin.boot_dir",
                    _ => "alto.boot_dir",
                };
                ui.add(egui::Label::new(self.edit.option(key).unwrap_or("Optional numbered boot folder")).wrap());
                ui.horizontal(|ui| {
                    if ui.button("Choose folder…").clicked() {
                        self.open(Pick::BootFolder(key));
                    }
                    if ui.add_enabled(self.edit.option(key).is_some(), egui::Button::new("Clear folder")).clicked() {
                        self.edit.options.remove(key);
                    }
                });
            }
            if ten {
                flag(&mut self.edit.options, ui, "xns_boot", "XNS boot server");
            }
            {
                let mut rows = crate::localnet::presets::boot_rows(&self.edit);
                let before = rows.clone();
                egui::ComboBox::from_id_salt("network_boot_presets")
                    .selected_text("Network boot presets…")
                    .show_ui(ui, |ui| {
                        for preset in crate::localnet::presets::for_model(self.edit.model) {
                            let help = match preset.mirror_command() {
                                Some(command) => format!("Add boot files and keep custom rows. See Pup File server for volumes.\n{command}"),
                                None => "Supply your own files. See Pup File server for the list.".to_owned(),
                            };
                            if ui.selectable_label(false, preset.label).on_hover_text(help).clicked() {
                                preset.add_to(self.edit.model, &mut rows);
                                self.edit.options.insert("localnet.boot_preset".into(), preset.id.into());
                                self.boot_sel = None;
                                ui.close();
                            }
                        }
                    });
                let mut sel = self.boot_sel.filter(|&k| k < rows.len());
                style::group_frame(ui.visuals()).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if rows.is_empty() {
                        widgets::quiet(ui, "No boot files. Press + to add one.");
                        return;
                    }
                    egui::Grid::new("bootfiles").num_columns(3).spacing([6., 4.]).show(ui, |ui| {
                        for (k, r) in rows.iter_mut().enumerate() {
                            if ui.selectable_label(sel == Some(k), format!("{}", k + 1)).clicked() {
                                sel = Some(k);
                            }
                            let t = ui.add_sized([420., style::CONTROL], widgets::text_edit(r));
                            if t.gained_focus() {
                                sel = Some(k);
                            }
                            let valid = crate::localnet::BootFile::parse(r)
                                .is_some_and(|b| ten || (!b.xns && b.number <= u16::MAX as u64));
                            if !valid {
                                ui.colored_label(ui.visuals().error_fg_color, "Not understood");
                            } else {
                                ui.label("");
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    if ui.button(" + ").on_hover_text("Add a boot file").clicked() {
                        rows.push(if ten { "xns 0 " } else { "pup 0 " }.into());
                        sel = Some(rows.len() - 1);
                    }
                    if ui.add_enabled(sel.is_some(), egui::Button::new(" − ")).on_hover_text("Remove the selected boot file").clicked() {
                        if let Some(k) = sel.take() {
                            rows.remove(k);
                        }
                    }
                    if ui.add_enabled(sel.is_some(), egui::Button::new("Choose file…")).clicked() {
                        if let Some(index) = sel {
                            self.open(Pick::PupFile(index));
                        }
                    }
                });
                if rows != before {
                    services::set_boot_rows(&mut self.edit.options, &rows);
                }
                self.boot_sel = sel;
                if ten {
                    widgets::hint(
                        ui,
                        "xns NUMBER FILE answers an Ethernet boot for the 48-bit boot file number (hexadecimal); pup NUMBER FILE answers an EFTP boot file request (octal). FILE is a shared file such as [Cyan]<Cedar6.1>Top>DLion.germ (highest version) or a path on this computer. Germs are sent with their checksum set, as BootSmash did.",
                    );
                } else {
                    widgets::hint(ui, "pup NUMBER FILE uses an octal number and a shared IFS name or local file. The first row wins. Expand the matching preset under Pup File server for downloads and volumes.");
                }
            }
        });

        let mut rows = services::share_rows(&self.edit.options);
        let before = rows.clone();
        let mut sel = self.share_sel.filter(|&k| k < rows.len());
        let mut pick: Option<usize> = None;
        widgets::card(ui, "Pup File server", |ui| {
            flag(&mut self.edit.options, ui, "file_server", "Share folders over Pup FTP");
            Self::download_instructions(ui, self.edit.model, &mut rows);
            style::group_frame(ui.visuals()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if rows.is_empty() {
                    widgets::quiet(ui, "No folders shared. Press + to add one.");
                    return;
                }
                egui::Grid::new("shares").num_columns(6).spacing([6., 4.]).show(ui, |ui| {
                    ui.label("");
                    widgets::quiet(ui, "On").on_hover_text("Shared");
                    widgets::quiet(ui, "Server");
                    widgets::quiet(ui, "Volume");
                    widgets::quiet(ui, "Folder");
                    ui.end_row();
                    for (k, r) in rows.iter_mut().enumerate() {
                        if ui.selectable_label(sel == Some(k), format!("{}", k + 1)).clicked() {
                            sel = Some(k);
                        }
                        ui.checkbox(&mut r.on, "");
                        let sv = ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            ui.label("[");
                            let r = ui.add_sized([70., style::CONTROL], widgets::text_edit(&mut r.server).hint_text("Dunnock"));
                            ui.label("]");
                            r
                        });
                        let n = ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            ui.label("<");
                            let r = ui.add_sized([84., style::CONTROL], widgets::text_edit(&mut r.name));
                            ui.label(">");
                            r
                        });
                        let d = ui.add_sized([200., style::CONTROL], widgets::text_edit(&mut r.dir));
                        let c = ui.button("Choose…");
                        if c.clicked() {
                            pick = Some(k);
                        }
                        if sv.inner.gained_focus() || n.inner.gained_focus() || d.gained_focus() || c.clicked() {
                            sel = Some(k);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                if ui.button(" + ").on_hover_text("Share a folder").clicked() {
                    pick = Some(usize::MAX);
                }
                if ui.add_enabled(sel.is_some(), egui::Button::new(" − ")).on_hover_text("Stop sharing the selected folder").clicked() {
                    if let Some(k) = sel.take() {
                        rows.remove(k);
                    }
                }
            });
            let keys: Vec<String> = rows.iter().map(|r| r.key().to_ascii_lowercase()).collect();
            for (k, n) in keys.iter().enumerate() {
                let r = &rows[k];
                if keys[..k].contains(n) {
                    widgets::warning(ui, &format!("Two folders are shared as [{}]<{}>: only the first is reachable.", r.server.trim(), r.name.trim()));
                } else if r.name.contains(['<', '>', '*', '!', ';', ' ']) {
                    widgets::warning(ui, &format!("<{}>: a volume name cannot hold < > * ! ; or spaces.", r.name.trim()));
                } else if r.server.contains(['[', ']', '<', '>', ' ', '#']) {
                    widgets::warning(ui, &format!("[{}]: a server name cannot hold [ ] < > # or spaces.", r.server.trim()));
                }
            }
            widgets::hint(
                ui,
                if ten {
                    "Each folder is a volume of the server named, and every server name is a Pup host of its own: /tmp/a shared as [Cyan]<TEST1> makes /tmp/a/b/c.txt [Cyan]<TEST1>b>c.txt. A folder with no server is on Dunnock. A folder exported from an IFS with a MANIFEST.tsv is served as the archive describes it, read-only, title-case names included; any other folder by its own file names, versions written name!N. Names match without regard to case."
                } else {
                    "Share an ordinary writable folder for user files. Mirrors with MANIFEST.tsv are read-only. All server names reach the same Pup host, so give each volume a distinct name. With /tmp/a shared as <TEST1>, /tmp/a/b/c.txt is {Dunnock}<TEST1>b>c.txt. Names match without regard to case."
                },
            );
        });
        if rows != before {
            services::set_share_rows(&mut self.edit.options, &rows);
        }
        self.share_sel = sel;
        if let Some(row) = pick {
            self.open(Pick::FtpDir(row));
        }

        widgets::card(ui, "Grapevine", |ui| {
            flag(&mut self.edit.options, ui, "grapevine", "Grapevine registration server");
            let mut rows = services::accounts(&self.edit.options);
            let before = rows.clone();
            let mut sel = self.account_sel.filter(|&k| k < rows.len());
            style::group_frame(ui.visuals()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if rows.is_empty() {
                    widgets::quiet(ui, "No accounts. Press + to add one.");
                    return;
                }
                egui::Grid::new("gv_accounts").num_columns(4).spacing([6., 4.]).show(ui, |ui| {
                    ui.label("");
                    widgets::quiet(ui, "On");
                    widgets::quiet(ui, "User");
                    widgets::quiet(ui, "Password");
                    ui.end_row();
                    for (k, row) in rows.iter_mut().enumerate() {
                        let number = ui.selectable_label(sel == Some(k), (k + 1).to_string());
                        let enabled = ui.checkbox(&mut row.on, "");
                        let user = ui.add_sized([165., style::CONTROL], widgets::text_edit(&mut row.user).hint_text("CedarUser.pa"));
                        let password = ui.add_sized([165., style::CONTROL], widgets::text_edit(&mut row.password).password(true));
                        if number.clicked() || enabled.clicked() || user.gained_focus() || password.gained_focus() {
                            sel = Some(k);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                if ui.button(" + ").on_hover_text("Add an account").clicked() {
                    sel = Some(rows.len());
                    rows.push(services::Account { on: true, ..Default::default() });
                }
                if ui.add_enabled(sel.is_some(), egui::Button::new(" − ")).on_hover_text("Remove the selected account").clicked() {
                    if let Some(k) = sel.take() {
                        rows.remove(k);
                    }
                }
            });
            let mut names = std::collections::HashSet::new();
            for row in rows.iter().filter(|r| r.on && !r.user.trim().is_empty()) {
                if !names.insert(row.user.trim().to_ascii_lowercase()) {
                    widgets::warning(ui, &format!("{} appears twice. The first enabled account is used.", row.user.trim()));
                }
            }
            widgets::hint(ui, "Use full names such as CedarUser.pa. Passwords are stored in plain text in this machine’s configuration.");
            if rows != before {
                services::set_accounts(&mut self.edit.options, &rows);
            }
            self.account_sel = sel;
        });

        if ten {
            widgets::card(ui, "Names and time", |ui| {
                widgets::form(ui, "names", |ui| {
                    widgets::row(ui, "Workstation name", |ui| {
                        let mut v = self.edit.options.get(&key("client_name")).cloned().unwrap_or_default();
                        if ui.add(widgets::text_edit(&mut v).hint_text("Workstation")).changed() {
                            self.edit.options.insert(key("client_name"), v);
                        }
                    });
                });
                widgets::hint(ui, "Always answered: the time (from this machine's clock setting), name and address lookups for the servers above, and the workstation's Pup host number.");
            });
        }
    }

    /// The clock: host local time, host time shifted by a signed offset, or
    /// a fixed date, with where the clock starts.
    fn time(&mut self, ui: &mut egui::Ui) {
        widgets::card(ui, "Clock", |ui| self.clock(ui));
    }

    fn clock(&mut self, ui: &mut egui::Ui) {
        let before = self.edit.tod_mode;
        for m in TodMode::ALL {
            ui.radio_value(&mut self.edit.tod_mode, m, m.label());
        }
        if self.edit.tod_mode != before && self.edit.tod_mode == TodMode::Fixed {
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
            ui.label(format!("The guest's clock starts at {weekday} {}", DateTime::from_unix(start)));
            if self.edit.tod_mode == TodMode::Offset && ui.add_enabled(!self.edit.tod_offset.is_zero(), egui::Button::new("Reset")).clicked() {
                self.edit.tod_offset = Default::default();
            }
        });
        if !(1901..=2036).contains(&DateTime::from_unix(start).year) {
            ui.label(egui::RichText::new("Out of range: the date must be between 1901 and 2036").color(egui::Color32::from_rgb(220, 170, 90)));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    // ---- 6085 sections ----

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
    /// Pilot is told about.
    fn section_memory(&mut self, ui: &mut egui::Ui, duke: bool) {
        const CODES: [u16; 6] = [2, 4, 6, 8, 10, 12];
        let name = |c: u16| if duke { format!("{:.1} MB", 1.0 + c as f32 * 0.25) } else { format!("{} MB", sysconfig::memory_key(c).unwrap_or("?")) };
        let field = sysconfig::field_by_key("memory");
        let seen = self.edit.daybreak.field(field);
        let mut installed = if duke { 12 } else { self.edit.installed_memory.unwrap_or(seen) };
        let mut reserve = self.edit.installed_memory.is_some();
        let mut pilot = if reserve { seen.min(installed) } else { installed };
        widgets::card(ui, "Memory", |ui| egui::Grid::new("memory").num_columns(2).show(ui, |ui| {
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
        }));
        if reserve {
            self.edit.installed_memory = Some(installed);
            self.edit.daybreak.set_field(field, pilot.min(installed));
        } else {
            self.edit.installed_memory = None;
            self.edit.daybreak.set_field(field, installed);
        }
    }

    fn section_disk(&mut self, ui: &mut egui::Ui, duke: bool) {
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
        ui.horizontal(|ui| {
            ui.label("Drive type (EEPROM):");
            egui::ComboBox::from_id_salt("disk").width(340.0).selected_text(current).show_ui(ui, |ui| {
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
        });
    }

    /// The option boards. Which slot a board goes in, its interrupt and the
    /// control store it needs are worked out from the choice.
    fn section_options(&mut self, ui: &mut egui::Ui, duke: bool) {
        let sys = &mut self.edit.daybreak;
        let pc = sysconfig::field_by_key("pc_board");
        widgets::card(ui, "Options", |ui| egui::Grid::new("options").num_columns(2).show(ui, |ui| {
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
        }));
    }

    fn section_console_and_boot(&mut self, ui: &mut egui::Ui) {
        let sys = &mut self.edit.daybreak;
        widgets::card(ui, "Display, keyboard and floppy", |ui| egui::Grid::new("console").num_columns(2).show(ui, |ui| {
            let colour = sys.flag(sysconfig::field_by_key("display_color"));
            let large = sysconfig::field_by_key("display_large");
            let mut on = sys.flag(large);
            let size = |large: bool| match (colour, large) {
                (false, false) => "15 inch (B&W)",
                (false, true) => "19 inch (B&W)",
                (true, false) => "13 inch (colour)",
                (true, true) => "15 inch (colour)",
            };
            ui.label("Screen size:");
            egui::ComboBox::from_id_salt("screen").selected_text(size(on)).show_ui(ui, |ui| {
                ui.selectable_value(&mut on, false, size(false));
                ui.selectable_value(&mut on, true, size(true));
            });
            sys.set_flag(large, on);
            ui.end_row();
            Self::field_row(ui, sys, "keyboard", "Keyboard");
            Self::field_row(ui, sys, "floppy0", "Floppy drive");
        }));
        widgets::card(ui, "Boot", |ui| egui::Grid::new("boot").num_columns(2).show(ui, |ui| {
            Self::field_row(ui, sys, "boot_device", "Default boot device");
            Self::field_row(ui, sys, "boot_icons", "Icons at boot");
            Self::field_row(ui, sys, "boot_diagnostics", "Default boot diagnostics");
        }));
    }

    /// The rest of the System Configuration Utility's settings, the bad
    /// page map and the EEPROM image.
    fn section_advanced(&mut self, ui: &mut egui::Ui, duke: bool) {
        widgets::card(ui, "", |ui| egui::CollapsingHeader::new("Advanced").id_salt("advanced").show(ui, |ui| {
            let sys = &mut self.edit.daybreak;
            egui::Grid::new("advanced").num_columns(2).show(ui, |ui| {
                Self::field_row(ui, sys, "boot_rigid", "Rigid disk boot allowed");
                Self::field_row(ui, sys, "boot_floppy", "Floppy disk boot allowed");
                Self::field_row(ui, sys, "boot_ethernet", "Ethernet boot allowed");
                Self::field_row(ui, sys, "boot_rs232c", "RS232C boot allowed");
                Self::field_row(ui, sys, "virtual_memory", "Virtual memory size");
                let color = sysconfig::field_by_key("display_color");
                let mut colour = sys.flag(color);
                ui.label("Colour display:");
                if ui.checkbox(&mut colour, "").changed() {
                    sys.set_flag(color, colour);
                }
                ui.end_row();
                if !duke {
                    Self::field_row(ui, sys, "control_store", "Control store size");
                    Self::field_row(ui, sys, "hardware_version", "Hardware version");
                }
                ui.label("RAM bad pages (up to 26):");
                ui.text_edit_singleline(&mut self.bad_pages_text);
                ui.end_row();
            });
            let mut use_file = self.edit.eeprom.is_some();
            ui.horizontal(|ui| {
                ui.checkbox(&mut use_file, "Use an EEPROM image file instead:");
                if let Some(p) = &self.edit.eeprom {
                    ui.label(p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                }
                if ui.button("Browse…").clicked() {
                    self.open(Pick::Eeprom);
                }
            });
            if !use_file {
                self.edit.eeprom = None;
            }
            if ui.button("Restore manufacturing defaults").clicked() {
                let auto = self.edit.daybreak.disk_auto;
                self.edit.daybreak = sysconfig::SysConfig { disk_auto: auto, ..Default::default() };
                self.edit.installed_memory = None;
                self.bad_pages_text.clear();
            }
        }));
    }
}

/// Whether going from `a` to `b` needs a power cycle to take effect (the
/// rest, speed and display, apply at once).
pub fn needs_restart(a: &Config, b: &Config) -> bool {
    a.model != b.model
        || a.memory_kw != b.memory_kw
        || a.host_id != b.host_id
        || a.daybreak != b.daybreak
        || a.eeprom != b.eeprom
        || a.boot_rom != b.boot_rom
        || a.net_interface != b.net_interface
        || a.nethub_host != b.nethub_host
        || a.nethub_port != b.nethub_port
        || a.rs232 != b.rs232
        || a.dce != b.dce
        || a.tod_mode != b.tod_mode
        || a.tod_offset != b.tod_offset
        || a.tod_date_time != b.tod_date_time
        || a.print_server != b.print_server
        || a.control_store_kw != b.control_store_kw
        || a.fast_disks != b.fast_disks
        || a.installed_memory != b.installed_memory
        || a.hard_disk != b.hard_disk
        || a.options != b.options
}
