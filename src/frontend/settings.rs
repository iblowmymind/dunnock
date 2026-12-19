//! A machine's Settings window: its pages in a list down the left, OK and
//! Cancel at the foot. The machine's configuration is edited as a copy
//! and saved to its file on OK.

use crate::config::{ClockOffset, Config, DateTime, NetInterface, TodMode};
use crate::machine::alto::SystemType;
use crate::machine::daybreak::sysconfig::{self, Kind};
use crate::machine::dandelion::trident;
use crate::machine::{self, Model, SerialPorts};
use super::session::file_name;
use super::{style, widgets};
use eframe::egui;
use super::file_dialog::FileDialog;
use std::path::PathBuf;
use std::time::Duration;

mod instructions;

pub(super) fn alto_type_row(ui: &mut egui::Ui, system: &mut SystemType, width: f32) {
    widgets::row(ui, "Hardware", |ui| {
        egui::ComboBox::from_id_salt("alto-type")
            .width(width)
            .selected_text(system.label())
            .show_ui(ui, |ui| {
                for ty in SystemType::ALL {
                    ui.selectable_value(system, ty, ty.label());
                }
            });
    });
}

fn signed_offset_field(ui: &mut egui::Ui, v: &mut i64) -> bool {
    ui.add(
        egui::DragValue::new(v)
            .speed(0.1)
            .custom_formatter(|n, _| format!("{:+}", n as i64))
            .custom_parser(|s| s.trim().parse::<i64>().ok().map(|n| n as f64)),
    )
    .changed()
}

fn clock_offset_grid(ui: &mut egui::Ui, id: &str, o: &mut ClockOffset) -> bool {
    let mut changed = false;
    egui::Grid::new(id).num_columns(6).show(ui, |ui| {
        ui.label("Years");
        changed |= signed_offset_field(ui, &mut o.years);
        ui.label("Months");
        changed |= signed_offset_field(ui, &mut o.months);
        ui.label("Days");
        changed |= signed_offset_field(ui, &mut o.days);
        ui.end_row();
        ui.label("Hours");
        changed |= signed_offset_field(ui, &mut o.hours);
        ui.label("Minutes");
        changed |= signed_offset_field(ui, &mut o.minutes);
        ui.label("Seconds");
        changed |= signed_offset_field(ui, &mut o.seconds);
        ui.end_row();
    });
    changed
}

fn weekday(unix: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][unix.div_euclid(86_400).rem_euclid(7) as usize]
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn populated_network_tables_fit_the_narrow_settings_page() {
        use crate::localnet::{presets, services};
        let ctx = egui::Context::default();
        style::install(&ctx);
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        for model in Model::ALL {
            let mut cfg = Config { model, ..Default::default() };
            let mut shares = Vec::new();
            let mut boot = Vec::new();
            for preset in presets::for_model(model) {
                preset.add_volume_rows(&mut shares);
                preset.add_to(model, &mut boot);
            }
            services::set_share_rows(&mut cfg.options, &shares);
            services::set_boot_rows(&mut cfg.options, &boot);
            services::set_accounts(&mut cfg.options, &[services::Account::default()]);
            let mut settings = Settings::new("test".into(), &cfg, Page::Network, true, PathBuf::new());
            let mut width = 0.;
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(440.);
                settings.local_services(ui);
                width = ui.min_size().x;
            }).textures_delta.clear();
            assert!(width <= 441., "{model:?}: {width}");
        }
    }

    /// The 8010's Raven was a checkbox on the System page, away from the
    /// ports, so it read as a duplicate of Printer = printer. It is now a
    /// choice on the Connectivity page, beside the serial ports, that
    /// leaves them alone.
    #[test]
    fn the_8010_laser_printer_is_chosen_beside_the_serial_ports() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut settings = Settings::new("test".into(), &Config::default(), Page::Network, true, PathBuf::new());
        let texts = |settings: &mut Settings, page: Page| {
            let mut width = 0.;
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(440.);
                match page {
                    Page::Network => settings.network(ui),
                    _ => settings.system(ui),
                }
                width = ui.min_size().x;
            });
            output.textures_delta.clear();
            assert!(width <= 441., "{page:?}: {width}");
            output.shapes.iter().filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            }).collect::<Vec<_>>()
        };
        let network = texts(&mut settings, Page::Network);
        assert!(network.iter().any(|t| t == "Laser printer"), "{network:?}");
        assert!(network.iter().any(|t| t == "Nothing attached"), "{network:?}");
        let system = texts(&mut settings, Page::System);
        assert!(!system.iter().any(|t| t.contains("Raven")), "{system:?}");
    }

    #[test]
    fn alto_hardware_fits_and_preserves_xm_memory() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut cfg = Config { model: Model::Alto, ..Default::default() };
        cfg.set("alto", "memory_banks", "3").unwrap();
        let mut settings = Settings::new("test".into(), &cfg, Page::System, false, PathBuf::new());
        for system in SystemType::ALL {
            system.store(&mut settings.edit);
            let mut width = 0.;
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(400.);
                settings.system(ui);
                width = ui.min_size().x;
            }).textures_delta.clear();
            assert!(width <= 401., "{system:?}: {width}");
            assert_eq!(SystemType::from_config(&settings.edit), system);
            assert_eq!(settings.edit.option("alto.memory_banks"), Some("3"));
        }
    }

    #[test]
    fn display_options_fit_the_narrow_settings_page() {
        let ctx = egui::Context::default();
        style::install(&ctx);
        let mut settings = Settings::new("test".into(), &Config::default(), Page::Display, true, PathBuf::new());
        settings.edit.display.scale = 1.33;
        for free in [false, true] {
            settings.edit.display.free_stretch = free;
            let mut width = 0.;
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(400.);
                settings.display(ui);
                width = ui.min_size().x;
            }).textures_delta.clear();
            assert!(width <= 401., "{width}");
            assert_eq!(settings.edit.display.scale, 1.33);
        }
    }

    /// Apply used to write back the media the form opened with, undoing
    /// what the machine's window had loaded in the meantime.
    #[test]
    fn an_open_form_keeps_up_with_the_machine_window() {
        let mut old = Config { model: Model::Alto, floppy: Some("a.imd".into()), ..Config::default() };
        old.options.insert("alto.disk1".into(), "games.dsk".into());
        let mut settings = Settings::new("test".into(), &old, Page::General, true, PathBuf::new());
        settings.edit.name = "Edited".into();
        settings.edit.display.linear = true;
        let mut new = old.clone();
        new.floppy = Some("b.imd".into());
        new.hard_disk = Some("new.dsk".into());
        new.floppy_write_protect = true;
        new.display.status_bar = !old.display.status_bar;
        new.options.remove("alto.disk1");
        new.set_alternate_boot("BS");
        settings.sync(&old, &new);
        let edit = &settings.edit;
        assert_eq!((edit.floppy.clone(), edit.hard_disk.clone()), (new.floppy.clone(), new.hard_disk.clone()));
        assert!(edit.floppy_write_protect && edit.display.status_bar == new.display.status_bar);
        assert_eq!(edit.options, new.options);
        assert_eq!((edit.name.as_str(), edit.display.linear), ("Edited", true), "the form's own edits stay");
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
        // The 8010's TOD clock; the ViewBoards take the time from the PC.
        if model == Model::Dandelion || model.is_viewboard() {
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
    /// An 8010 Trident unit: choose a pack, or make one of the given type.
    DlionTrident(usize, Option<&'static str>),
    BootFolder(&'static str),
    PupFile(usize),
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
    /// The host's Ethernet adapters, listed when the pcap attachment is first shown.
    adapters: Option<Result<Vec<crate::host::net::pcap::Device>, String>>,
}

impl Settings {
    /// Carry what the machine's window changed (`old` to `new`: its View
    /// menu, the media and the alternate boot) into the open form, leaving
    /// the form's other edits alone.  Without this, Apply would write back
    /// the values the form opened with: eject the floppy just loaded, bring
    /// back the previous rigid disk.
    pub(super) fn sync(&mut self, old: &Config, new: &Config) {
        let edit = &mut self.edit;
        macro_rules! carry {
            ($($field:tt)+) => {
                if old.$($field)+ != new.$($field)+ {
                    edit.$($field)+ = new.$($field)+.clone();
                }
            };
        }
        carry!(display.scale);
        carry!(display.free_stretch);
        carry!(display.preserve_aspect_ratio);
        carry!(display.linear);
        carry!(display.status_bar);
        carry!(floppy);
        carry!(floppy_write_protect);
        carry!(hard_disk);
        carry!(trident_controller);
        carry!(trident_disks);
        carry!(daybreak.disk_auto);
        carry!(boot);
        for key in old.options.keys().chain(new.options.keys()) {
            match (old.options.get(key), new.options.get(key)) {
                (was, now) if was == now => {}
                (_, Some(now)) => drop(edit.options.insert(key.clone(), now.clone())),
                (_, None) => drop(edit.options.remove(key)),
            }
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
            adapters: None,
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
        super::menu::edit_events(&ctx);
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
        e.host_id = crate::config::parse_host_id(&self.host_id_text).ok_or("Host ID must be 12 hex digits")?;
        if matches!(e.model, Model::Daybreak | Model::Duke) {
            e.daybreak.set("bad_pages", &self.bad_pages_text)?;
            e.daybreak.normalize();
        }
        if e.name.trim().is_empty() {
            return Err("Enter a machine name".into());
        }
        for (what, v) in [("Serial", &e.rs232), ("Printer", &e.dce)] {
            crate::host::serial::Link::check(v).map_err(|err| format!("{what}: {err}"))?;
        }
        Ok(e)
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        self.error = None;
        match pick {
            Pick::Rigid => {
                if self.edit.model == Model::Dandelion && trident::is_trident_image(&path) {
                    self.error = Some(format!("{} is a Trident pack. Choose Trident disks above to attach it to the large-disk controller.", file_name(&path)));
                    return;
                }
                self.edit.hard_disk = Some(path);
                self.edit.daybreak.disk_auto = true;
            }
            Pick::DlionTrident(unit, kind) => {
                match kind {
                    Some(kind) => {
                        if let Err(error) = machine::new_disk(Model::Dandelion, kind, &path, self.edit.host_id) {
                            self.error = Some(error);
                            return;
                        }
                    }
                    None if !trident::is_trident_image(&path) => {
                        self.error = Some(format!("{} is not a Trident pack. Use New Disk to make a T-80 or T-300 pack, or choose Rigid disk for this image.", file_name(&path)));
                        return;
                    }
                    None => {}
                }
                self.edit.trident_disks[unit] = Some(path);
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
            Pick::RigidNew(kind) => match machine::new_disk(self.edit.model, kind, &path, self.edit.host_id) {
                Ok(_) if machine::is_trident_disk_type(self.edit.model, kind) => {
                    // A Trident pack goes on the large-disk controller.
                    self.edit.trident_controller = true;
                    let unit = self.edit.trident_disks.iter().position(Option::is_none).unwrap_or(0);
                    self.edit.trident_disks[unit] = Some(path);
                }
                Ok(_) => {
                    self.edit.hard_disk = Some(path);
                    self.edit.daybreak.disk_auto = true;
                }
                Err(e) => self.error = Some(e),
            },
            Pick::Floppy => self.edit.floppy = Some(path),
            Pick::Eeprom => self.edit.eeprom = Some(path),
            Pick::FtpDir(row) => {
                use crate::localnet::{services, store::Share};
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
            Pick::RigidNew(_) | Pick::Trident(_, Some(_)) | Pick::DlionTrident(_, Some(_)) => {
                let _ = std::fs::create_dir_all(&self.disk_dir);
                let name = new_disk_name(&self.disk_dir);
                self.dialog = FileDialog::new().initial_directory(self.disk_dir.clone()).default_file_name(&name);
                self.dialog.save_file();
            }
            Pick::BootFolder(_) => {
                self.dialog = FileDialog::new().title("Pup boot files");
                self.dialog.pick_directory();
            }
            Pick::FtpDir(row) => {
                let rows = crate::localnet::services::share_rows(&self.edit.options);
                let cur = rows.get(row).or(rows.last()).map(|r| PathBuf::from(&r.dir)).filter(|p| p.is_dir());
                let mut d = FileDialog::new().title("Folder to Share");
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
                    .on_disabled_hover_text("Power off to change machine type");
                });
                widgets::row(ui, "Host ID", |ui| {
                    ui.add(widgets::text_edit(&mut self.host_id_text).desired_width(280.0));
                });
            });
        });
        widgets::card(ui, "Behavior", |ui| {
            ui.checkbox(&mut self.edit.start, "Start automatically on launch");
            ui.checkbox(&mut self.edit.throttle, "Cap speed to 100%");
        });
    }

    /// The machine's Boot card: its alternate boot, as the Machine ▸
    /// Alternate Boot menu offers it.
    fn alternate_boot_card(&mut self, ui: &mut egui::Ui, extra: impl FnOnce(&mut egui::Ui, &mut Config), hint: &str) {
        let mut key = self.edit.alternate_boot();
        let boots = self.edit.model.alternate_boots();
        let shown = self.edit.alternate_boot_label().unwrap_or("");
        let edit = &mut self.edit;
        widgets::card(ui, "Boot", |ui| {
            widgets::form(ui, "altboot", |ui| {
                widgets::row(ui, "Alternate boot", |ui| {
                    egui::ComboBox::from_id_salt("altbootsel").width(240.0).selected_text(shown).show_ui(ui, |ui| {
                        for b in &boots {
                            ui.selectable_value(&mut key, b.key.to_string(), b.label);
                        }
                    });
                });
                extra(ui, edit);
            });
            if !hint.is_empty() {
                widgets::hint(ui, hint);
            }
        });
        if key != self.edit.alternate_boot() {
            self.edit.set_alternate_boot(&key);
        }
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
                });
                self.alternate_boot_card(ui, |_, _| {}, "Takes effect at the next reset.");
            }
            Model::Dolphin => self.dolphin_system(ui),
            Model::ViewBoard(_) => self.viewboard_system(ui),
            Model::Dorado => self.dorado_system(ui),
            Model::Alto => self.alto_system(ui),
            Model::Daybreak | Model::Duke => {
                let duke = self.edit.model == Model::Duke;
                if duke {
                    widgets::hint(ui, "Fixed: MPB-2 with 16K control store, DCM-2 with 4 MB");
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

    /// The virtual disk's owner (TCALLEE refuses a disk bound to another
    /// board) and SECURE.EXE's re-binding.
    fn viewboard_binding(&mut self, ui: &mut egui::Ui, path: &std::path::Path) {
        let me = self.edit.host_mac();
        let hex = |i: [u8; 6]| i.iter().map(|b| format!("{b:02X}")).collect::<String>();
        match machine::viewboard::disk_owner(path) {
            Ok(None) => widgets::hint(ui, "Not yet bound to any machine"),
            Ok(Some(id)) if id == me => widgets::hint(ui, &format!("Bound to this machine (processor {}).", hex(id))),
            Ok(Some(id)) => {
                widgets::hint(ui, &format!("Bound to another machine (processor {}), this machine will refuse it unless you rebind.", hex(id)));
                if ui.button("Rebind to This Machine").clicked() {
                    if let Err(e) = machine::viewboard::rebind_disk(path, me) {
                        self.error = Some(e);
                    }
                }
            }
            Err(e) => widgets::hint(ui, &e),
        }
    }

    fn viewboard_system(&mut self, ui: &mut egui::Ui) {
        let vb1 = self.edit.model == Model::ViewBoard(crate::machine::viewboard::Variant::One);
        let key = "viewboard.display".to_string();
        let current = self.edit.options.get(&key).cloned().unwrap_or_default();
        let valid = |c: &str| matches!(c, "640x480" | "800x600" | "1024x768") || (vb1 && c == "19in");
        // A choice the board cannot show (the 19-inch display after
        // switching from ViewBoard I) falls back to the board's default.
        let mut choice = if valid(current.trim()) { current.trim().to_string() } else if vb1 { "19in".to_string() } else { "1024x768".to_string() };
        // Every display by its resolution, smallest first; the 19-inch
        // display (ViewBoard I's own, stored as "19in") is the largest.
        let label = |c: &str| match c {
            "19in" => "1152 × 864".to_string(),
            s => s.replace('x', " × "),
        };
        widgets::card(ui, "Display", |ui| {
            widgets::form(ui, "vbsys", |ui| {
                widgets::row(ui, "Screen", |ui| {
                    egui::ComboBox::from_id_salt("vbdsp").width(240.0).selected_text(label(&choice)).show_ui(ui, |ui| {
                        for s in ["640x480", "800x600", "1024x768"] {
                            ui.selectable_value(&mut choice, s.to_string(), label(s));
                        }
                        if vb1 {
                            ui.selectable_value(&mut choice, "19in".to_string(), label("19in"));
                        }
                    });
                });
            });
        });
        if choice != current {
            self.edit.options.insert(key, choice);
        }
        // TCALLEE's command line: D (the virtual disk, the normal boot), F or E.
        self.alternate_boot_card(ui, |_, _| {}, "Takes effect at the next reset.");
    }

    fn dolphin_system(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.edit.options;
        let get = |o: &std::collections::BTreeMap<String, String>, k: &str, d: &str| o.get(&format!("dolphin.{k}")).cloned().unwrap_or_else(|| d.to_string());
        let mut boards = get(opts, "storage_boards", "6");
        let mut crystal = get(opts, "crystal_mhz", "40");
        let mut kw = get(opts, "storage_card_kwords", "96");
        let mut terminal = get(opts, "terminal", "lf");
        let mut colour = get(opts, "colour", "false") == "true";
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
                    egui::ComboBox::from_id_salt("d0card").width(240.0).selected_text(format!("{kw} KW")).show_ui(ui, |ui| {
                        for k in ["64", "96", "128"] {
                            ui.selectable_value(&mut kw, k.to_string(), format!("{k} KW"));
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
                    egui::ComboBox::from_id_salt("d0mon").width(240.0).selected_text(if terminal == "csl" { "CSL (608x808)" } else { "Large format (1024x808)" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut terminal, "lf".to_string(), "Large format (1024x808)");
                        ui.selectable_value(&mut terminal, "csl".to_string(), "CSL (608x808)");
                    });
                });
            });
            ui.checkbox(&mut colour, "CDC colour display (640x481, a second window)");
            widgets::hint(ui, "Needs microcode with the colour task, such as AMesa or Cedar built with it.");
        });
        opts.insert("dolphin.storage_boards".into(), boards);
        opts.insert("dolphin.storage_card_kwords".into(), kw);
        opts.insert("dolphin.crystal_mhz".into(), crystal);
        opts.insert("dolphin.terminal".into(), terminal);
        if colour {
            opts.insert("dolphin.colour".into(), "true".into());
        } else {
            opts.remove("dolphin.colour");
        }
        self.alternate_boot_card(ui, |_, _| {}, "Takes effect at the next reset.");
    }

    fn dorado_system(&mut self, ui: &mut egui::Ui) {
        let opts = &mut self.edit.options;
        let get = |o: &std::collections::BTreeMap<String, String>, k: &str, d: &str| o.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string());
        let mut mem = get(opts, "memory_mw", "1");
        let mut dispm = get(opts, "dispm", "false");
        let mut monitor = get(opts, "monitor", "alto");
        widgets::card(ui, "Processor", |ui| {
            widgets::form(ui, "d1sys", |ui| {
                widgets::row(ui, "Memory", |ui| {
                    egui::ComboBox::from_id_salt("d1mem").width(240.0).selected_text(format!("{mem} MW")).show_ui(ui, |ui| {
                        for n in ["1", "2", "4"] {
                            ui.selectable_value(&mut mem, n.to_string(), format!("{n} MW"));
                        }
                    });
                });
            });
        });
        widgets::card(ui, "Display", |ui| {
            widgets::form(ui, "d1disp", |ui| {
                widgets::row(ui, "Boards", |ui| {
                    egui::ComboBox::from_id_salt("d1dispm").width(240.0).selected_text(if dispm == "true" { "DispY + DispM" } else { "DispY" }).show_ui(ui, |ui| {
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
            widgets::hint(ui, "Cedar and Interlisp-D need the DispM board and large format monitor.");
        });
        opts.insert("dorado.memory_mw".into(), mem);
        opts.insert("dorado.dispm".into(), dispm);
        opts.insert("dorado.monitor".into(), monitor);
        opts.remove("dorado.microcode");
        opts.remove("dorado.start");
        opts.remove("dorado.boot");
        self.alternate_boot_card(
            ui,
            |ui, edit| {
                let mut pkey = edit.option("dorado.partition_key").unwrap_or("").trim().to_string();
                widgets::row(ui, "Partition key", |ui| {
                    let label = |k: &str| -> String {
                        match crate::machine::dorado::system::PARTITION_KEYS.iter().find(|p| p.0 == k) {
                            Some((k, n)) => format!("{k} (partition {n})"),
                            None => "None (default)".to_string(),
                        }
                    };
                    egui::ComboBox::from_id_salt("d1pkey").width(240.0).selected_text(label(&pkey)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut pkey, String::new(), label(""));
                        for (k, _) in crate::machine::dorado::system::PARTITION_KEYS {
                            ui.selectable_value(&mut pkey, k.to_string(), label(k));
                        }
                    });
                });
                edit.options.insert("dorado.partition_key".into(), pkey);
            },
            "Takes effect at the next reset. Use partition keys 1-9 for AltoMesaDorado or DoradoLispMC and 1-5 for Smalltalk-80.",
        );
    }

    fn alto_system(&mut self, ui: &mut egui::Ui) {
        let mut system = SystemType::from_config(&self.edit);
        widgets::card(ui, "Processor", |ui| {
            widgets::form(ui, "altosys", |ui| {
                alto_type_row(ui, &mut system, 250.0);
                widgets::row(ui, "Memory", |ui| {
                    if system == SystemType::AltoI {
                        ui.label("64 KW");
                        return;
                    }
                    let mut banks = system.memory_banks(&self.edit);
                    egui::ComboBox::from_id_salt("altomem")
                        .width(250.0)
                        .selected_text(format!("{} KW", 64 * banks))
                        .show_ui(ui, |ui| {
                            for count in 1..=4 {
                                ui.selectable_value(&mut banks, count, format!("{} KW", 64 * count));
                            }
                        });
                    self.edit.options.insert("alto.memory_banks".into(), banks.to_string());
                });
            });
            let mut alternate = self.edit.option("alto.memory_switch") == Some("alternate");
            if ui.checkbox(&mut alternate, "Memory configuration switch in the alternate position").changed() {
                if alternate {
                    self.edit.options.insert("alto.memory_switch".into(), "alternate".into());
                } else {
                    self.edit.options.remove("alto.memory_switch");
                }
            }
            widgets::hint(ui, "The 2K ROM includes Mesa 5.0. Use 3K RAM for Smalltalk-80 and later Mesa microcode.");
        });
        system.store(&mut self.edit);
        self.alternate_boot_card(ui, |_, _| {}, "Takes effect at the next reset.");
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
            ui.checkbox(&mut display.status_bar, "Show status bar");
            ui.checkbox(&mut self.edit.slow_phosphor, "Slow phosphor simulation");
        });
    }

    fn storage(&mut self, ui: &mut egui::Ui) {
        let show_path = |ui: &mut egui::Ui, p: Option<&str>| match p {
            Some(path) if !path.is_empty() => {
                ui.add(egui::Label::new(path).wrap());
            }
            _ => {
                widgets::quiet(ui, "None");
            }
        };
        let model = self.edit.model;
        if model == Model::Dandelion {
            widgets::card(ui, "Disk controller", |ui| {
                ui.radio_value(&mut self.edit.trident_controller, false, "Rigid disk (10/29/42/80 MB)");
                ui.radio_value(&mut self.edit.trident_controller, true, "Trident disks (80/300 MB)");
            });
        }
        if self.edit.uses_trident() {
            self.dlion_tridents(ui);
        } else {
            widgets::card(ui, "Rigid disk", |ui| {
                let hard_disk = self.edit.hard_disk.as_ref().map(|p| p.display().to_string());
                show_path(ui, hard_disk.as_deref());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Choose…").clicked() {
                        self.open(Pick::Rigid);
                    }
                    // Trident packs are made in the Trident disks' rows.
                    let types: Vec<_> = machine::disk_types(model).into_iter().filter(|(key, _)| !machine::is_trident_disk_type(model, key)).collect();
                    ui.add_enabled_ui(!types.is_empty(), |ui| {
                        ui.menu_button("New Disk", |ui| {
                            egui::ScrollArea::vertical().max_height(12.0 * style::CONTROL).show(ui, |ui| {
                                for (key, desc) in types {
                                    if ui.button(desc).clicked() {
                                        self.open(Pick::RigidNew(key));
                                        ui.close();
                                    }
                                }
                            });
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
                if model.is_viewboard() {
                    if let Some(path) = self.edit.hard_disk.clone() {
                        widgets::divider(ui, style::GAP);
                        self.viewboard_binding(ui, &path);
                    }
                }
            });
        }
        if model == Model::Alto { widgets::card(ui, "Diablo drive 1", |ui| {
            show_path(ui, self.edit.option("alto.disk1"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Choose…").clicked() {
                    self.open(Pick::Diablo1);
                }
                if ui.add_enabled(self.edit.option("alto.disk1").is_some(), egui::Button::new("Remove")).clicked() {
                    self.edit.options.remove("alto.disk1");
                }
            });
            widgets::hint(ui, "For a two-drive CopyDisk dump, choose the dump as the rigid disk and leave drive 1 empty.");
        }) }
        if model == Model::Alto {
            widgets::card(ui, "Trident drives", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Drive");
                    egui::ComboBox::from_id_salt("trident_unit")
                        .selected_text(format!("Unit {}", self.trident_unit))
                        .show_ui(ui, |ui| {
                            for unit in 0..machine::alto::trident::MAX_DRIVES {
                                ui.selectable_value(&mut self.trident_unit, unit, format!("Unit {unit}"));
                            }
                        });
                });
                let unit = self.trident_unit;
                let key = format!("alto.trident{unit}");
                show_path(ui, self.edit.option(&key));
                ui.add_space(4.0);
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
                let floppy = self.edit.floppy.as_ref().map(|p| p.display().to_string());
                show_path(ui, floppy.as_deref());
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
        widgets::card(ui, "Speed", |ui| {
            ui.checkbox(&mut self.edit.fast_disks, "Uncap disk speed");
        });
    }

    /// The 8010's four Trident units.
    fn dlion_tridents(&mut self, ui: &mut egui::Ui) {
        let types: Vec<_> = machine::disk_types(Model::Dandelion).into_iter().filter(|(key, _)| machine::is_trident_disk_type(Model::Dandelion, key)).collect();
        widgets::card(ui, "Trident disks", |ui| {
            widgets::form(ui, "dlion_trident", |ui| {
                for unit in 0..crate::config::TRIDENT_UNITS {
                    widgets::row(ui, &format!("Unit {unit}"), |ui| {
                        if ui.button("Choose…").clicked() {
                            self.open(Pick::DlionTrident(unit, None));
                        }
                        ui.menu_button("New Disk", |ui| {
                            for (key, desc) in &types {
                                if ui.button(desc).clicked() {
                                    self.open(Pick::DlionTrident(unit, Some(key)));
                                    ui.close();
                                }
                            }
                        });
                        let pack = self.edit.trident_disks[unit].clone();
                        if ui.add_enabled(pack.is_some(), egui::Button::new("Remove")).clicked() {
                            self.edit.trident_disks[unit] = None;
                        }
                        match pack {
                            Some(path) => {
                                let kind = super::session::trident_type(&path).map(|t| t.label()).unwrap_or("missing");
                                ui.label(format!("{} ({kind})", file_name(&path))).on_hover_text(path.display().to_string());
                            }
                            None => {
                                widgets::quiet(ui, "None");
                            }
                        }
                    });
                }
            });
            widgets::hint(ui, "Unit 0 will be booted.");
        });
    }

    /// The Alto gateway's extra Ethernet boards and the adapter each one's
    /// wire goes to.
    fn extra_ethernets(&mut self, ui: &mut egui::Ui) {
        widgets::card(ui, "Extra Ethernet boards", |ui| {
            let mut n = self.edit.option("alto.extra_ethernets").unwrap_or("0").to_string();
            widgets::form(ui, "extra-ether", |ui| {
                widgets::row(ui, "Boards", |ui| {
                    egui::ComboBox::from_id_salt("extra-ether-count").selected_text(n.clone()).show_ui(ui, |ui| {
                        for k in ["0", "1", "2"] {
                            ui.selectable_value(&mut n, k.to_string(), k);
                        }
                    });
                });
                let boards = n.parse::<u8>().unwrap_or(0).min(2);
                let adapters = self.adapters.get_or_insert_with(crate::host::net::pcap::devices);
                for task in (2..).take(boards as usize) {
                    let key = format!("alto.ether{task}.adapter");
                    let mut chosen = self.edit.option(&key).unwrap_or("").to_string();
                    widgets::row(ui, &format!("Board on task {task}"), |ui| match adapters {
                        Ok(list) => {
                            let shown = if chosen.is_empty() { "Not attached".to_string() } else { list.iter().find(|d| d.name == chosen).map_or(format!("{chosen} (not found)"), |d| d.label()) };
                            egui::ComboBox::from_id_salt(("extra-ether-adapter", task)).width(320.0).selected_text(shown).show_ui(ui, |ui| {
                                ui.selectable_value(&mut chosen, String::new(), "Not attached");
                                for d in list.iter() {
                                    ui.selectable_value(&mut chosen, d.name.clone(), d.label());
                                }
                            });
                        }
                        Err(_) => {
                            ui.add(widgets::text_edit(&mut chosen));
                        }
                    });
                    if chosen.is_empty() {
                        self.edit.options.remove(&key);
                    } else {
                        self.edit.options.insert(key, chosen);
                    }
                }
            });
            if n == "0" {
                self.edit.options.remove("alto.extra_ethernets");
            } else {
                self.edit.options.insert("alto.extra_ethernets".into(), n);
            }
            widgets::hint(ui, "For the Alto gateway: its microcode runs the extra boards on tasks 2 and 3. Task 3 is the Trident controller's, so two boards cannot go with Trident drives.");
        });
    }

    /// The adapter choice for the pcap attachment.
    fn pcap_adapter(&mut self, ui: &mut egui::Ui) {
        let adapters = self.adapters.get_or_insert_with(crate::host::net::pcap::devices);
        let mut refresh = false;
        widgets::form(ui, "pcap", |ui| {
            widgets::row(ui, "Adapter", |ui| match adapters {
                Ok(list) => {
                    let current = list.iter().find(|d| d.name == self.edit.pcap_device).map(|d| d.label());
                    let shown = match (&current, self.edit.pcap_device.is_empty()) {
                        (Some(l), _) => l.clone(),
                        (None, true) => "Choose an adapter".into(),
                        (None, false) => format!("{} (not found)", self.edit.pcap_device),
                    };
                    egui::ComboBox::from_id_salt("pcap-adapter").width(320.0).selected_text(shown).show_ui(ui, |ui| {
                        for d in list.iter() {
                            ui.selectable_value(&mut self.edit.pcap_device, d.name.clone(), d.label());
                        }
                    });
                    refresh = ui.button("Refresh").clicked();
                }
                Err(e) => {
                    ui.add(widgets::text_edit(&mut self.edit.pcap_device));
                    refresh = ui.button("Retry").clicked();
                    ui.colored_label(ui.visuals().error_fg_color, e.as_str());
                }
            });
        });
        if refresh {
            self.adapters = None;
        }
        if matches!(self.edit.model, Model::Alto | Model::Dolphin | Model::Dorado) {
            widgets::hint(ui, "3 Mb Ethernet is carried in 10 Mb frames. (like ContrAlto and the LCM IFS server)");
        }
        widgets::hint(
            ui,
            if cfg!(windows) {
                "Needs Npcap and an Ethernet connection. (unreliable on Wi-Fi)"
            } else {
                "Needs capture rights and an Ethernet connection. (CAP_NET_RAW on Linux, ChmodBPF on macOS; unreliable on Wi-Fi)"
            },
        );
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
            ui.radio_value(&mut self.edit.net_interface, NetInterface::Pcap, "Host Ethernet adapter");
            if self.edit.net_interface == NetInterface::Pcap {
                self.pcap_adapter(ui);
            }
        });
        if self.edit.net_interface == NetInterface::Local {
            self.local_services(ui);
        }
        if self.edit.model == Model::Alto {
            self.extra_ethernets(ui);
        }
        let d = self.edit.model == Model::Dandelion;
        let ports = self.edit.model.serial_ports();
        if ports == SerialPorts::None {
            return;
        }
        widgets::card(ui, "Serial ports", |ui| {
            widgets::form(ui, "serial", |ui| {
                let rows: &mut [(&str, &mut String)] = match ports {
                    SerialPorts::PortAndPrinter => &mut [("Serial", &mut self.edit.rs232), ("Printer", &mut self.edit.dce)],
                    SerialPorts::BitLine | SerialPorts::None => &mut [("Serial", &mut self.edit.rs232)],
                };
                for (label, v) in rows.iter_mut() {
                    widgets::row(ui, label, |ui| {
                        ui.add(widgets::text_edit(v));
                        if crate::host::serial::Link::check(v).is_err() {
                            ui.colored_label(ui.visuals().error_fg_color, "Invalid");
                        }
                    });
                }
                if ports == SerialPorts::BitLine {
                    widgets::row(ui, "Baud", |ui| {
                        egui::ComboBox::from_id_salt("line_baud").selected_text(self.edit.line_baud.to_string()).show_ui(ui, |ui| {
                            for b in crate::machine::bitline::BAUD_RATES {
                                ui.selectable_value(&mut self.edit.line_baud, b, b.to_string());
                            }
                        });
                    });
                }
            });
            widgets::hint(ui, "none, console, printer[:PAPER], 4045[:PAPER], listen:PORT, connect:HOST:PORT or file:PATH");
            if ports == SerialPorts::BitLine {
                widgets::hint(ui, "The program times this line's bits itself: set Baud to the rate it uses (the Alto's EIAStream defaults to 300).");
            }
            if self.edit.model == Model::Alto {
                let mut port = self.edit.option("alto.utilout").unwrap_or("none").to_string();
                let label = |k: &str| match k {
                    "hytype" => "Diablo HyType printer",
                    "versatec" => "Versatec printer/plotter",
                    _ => "Nothing",
                };
                widgets::form(ui, "utilout", |ui| {
                    widgets::row(ui, "UTILOUT port", |ui| {
                        egui::ComboBox::from_id_salt("alto-utilout").selected_text(label(&port)).show_ui(ui, |ui| {
                            for k in ["none", "hytype", "versatec"] {
                                ui.selectable_value(&mut port, k.to_string(), label(k));
                            }
                        });
                    });
                });
                if port == "none" {
                    self.edit.options.remove("alto.utilout");
                } else {
                    self.edit.options.insert("alto.utilout".into(), port);
                }
            }
            if d {
                widgets::hint(ui, "For TTY Services operation (an 8000 server without a monitor), set Printer to console.");
            }
        });
        if d {
            widgets::card(ui, "Laser printer", |ui| {
                widgets::form(ui, "lsep", |ui| {
                    widgets::row(ui, "LSEP", |ui| {
                        let label = |on: bool| if on { "Raven laser printer" } else { "Nothing attached" };
                        egui::ComboBox::from_id_salt("lsep").width(240.0).selected_text(label(self.edit.print_server)).show_ui(ui, |ui| {
                            for on in [false, true] {
                                ui.selectable_value(&mut self.edit.print_server, on, label(on));
                            }
                        });
                    });
                });
                widgets::hint(ui, "The Options card's printer port, separate from Serial and Printer above: the Raven is fed scan lines by the processor, not characters. Its pages open in the print dialog.");
            });
            widgets::card(ui, "Monitor", |ui| {
                ui.checkbox(&mut self.edit.headless, "Headless operation");
                widgets::hint(ui, "Disables the monitor, useful for Services operation. Use a serial console on Printer.");
            });
        }
    }

    fn download_instructions(ui: &mut egui::Ui, model: Model, rows: &mut Vec<crate::localnet::services::ShareRow>) {
        widgets::divider(ui, 6.);
        ui.label("Downloads and volumes");
        for preset in crate::localnet::presets::for_model(model) {
            egui::CollapsingHeader::new(preset.label).id_salt(preset.id).show(ui, |ui| {
                if let Some(command) = preset.mirror_command() {
                    widgets::hint(ui, "Run in the folder containing parc-mirror.py and boot-presets.txt.");
                    widgets::command(ui, &command);
                } else {
                    widgets::hint(ui, "Supply boot files from your own media.");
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
                widgets::hint(ui, "Then choose the folder for each row.");
                if !media.is_empty() {
                    widgets::hint(ui, &format!("Put {} in Boot, or select each <Boot> row under Boot server and click Choose file.", media.join(", ")));
                }
                if preset.cedar_install() {
                    widgets::hint(ui, "Requires Pup FTP");
                } else if preset.id == "1100-klamath" {
                    widgets::hint(ui, "Requires Pup boot and Pup FTP");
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
        let caps = services::Capabilities::for_model(self.edit.model);
        let ten = !matches!(self.edit.model, Model::Dolphin | Model::Dorado | Model::Alto);
        let key = |k: &str| format!("localnet.{k}");
        let flag = |o: &mut services::Options, ui: &mut egui::Ui, k: &str, label: &str| {
            let mut v = services::flag(o, k);
            if ui.checkbox(&mut v, label).changed() {
                o.insert(key(k), v.to_string());
            }
        };
        let flag_default = |o: &mut services::Options, ui: &mut egui::Ui, k: &str, default: bool, label: &str| {
            let mut v = services::flag_default(o, k, default);
            if ui.checkbox(&mut v, label).changed() {
                o.insert(key(k), v.to_string());
            }
        };

        if caps.has_boot() {
            widgets::card(ui, "Boot", |ui| {
                let mut boot_on = services::boot_enabled(&self.edit.options);
                if ui.checkbox(&mut boot_on, "Enable").changed() {
                    self.edit.options.insert(key("boot_enabled"), boot_on.to_string());
                    if boot_on && !services::flag(&self.edit.options, "pup_boot") && !services::flag(&self.edit.options, "xns_boot") {
                        if caps.pup_boot && !caps.xns_boot {
                            self.edit.options.insert(key("pup_boot"), "true".into());
                        } else if caps.xns_boot && !caps.pup_boot {
                            self.edit.options.insert(key("xns_boot"), "true".into());
                        }
                    }
                }
                if boot_on {
                    ui.indent("boot_protocols", |ui| {
                        if caps.pup_boot {
                            flag(&mut self.edit.options, ui, "pup_boot", "Pup boot");
                        }
                        if caps.xns_boot {
                            flag(&mut self.edit.options, ui, "xns_boot", "XNS boot");
                        }
                    });
                    if !ten && services::flag(&self.edit.options, "pup_boot") {
                        let key = match self.edit.model {
                            Model::Dorado => "dorado.boot_dir",
                            Model::Dolphin => "dolphin.boot_dir",
                            _ => "alto.boot_dir",
                        };
                        match self.edit.option(key) {
                            Some(dir) => {
                                ui.add(egui::Label::new(dir).wrap());
                            }
                            None => {
                                widgets::quiet(ui, "Boot folder: None (optional)");
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Choose folder…").clicked() {
                                self.open(Pick::BootFolder(key));
                            }
                            if ui.add_enabled(self.edit.option(key).is_some(), egui::Button::new("Clear folder")).clicked() {
                                self.edit.options.remove(key);
                            }
                        });
                    }
                    let mut rows = crate::localnet::presets::boot_rows(&self.edit);
                    let before = rows.clone();
                    egui::ComboBox::from_id_salt("network_boot_presets")
                        .selected_text("Network boot presets…")
                        .show_ui(ui, |ui| {
                            for preset in crate::localnet::presets::for_model(self.edit.model) {
                                let help = match preset.mirror_command() {
                                    Some(command) => format!("Add boot files and keep custom rows. See File service for volumes.\n{command}"),
                                    None => "Supply your own files. See File service for the list.".to_owned(),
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
                    widgets::list_well(ui, |ui| {
                        if rows.is_empty() {
                            widgets::quiet(ui, "No boot files.");
                            return;
                        }
                        let field_width = (ui.available_width() - 95.).clamp(180., 460.);
                        egui::Grid::new("bootfiles").min_col_width(0.).num_columns(3).spacing([6., 4.]).show(ui, |ui| {
                            for (k, r) in rows.iter_mut().enumerate() {
                                if ui.selectable_label(sel == Some(k), format!("{}", k + 1)).clicked() {
                                    sel = Some(k);
                                }
                                let t = ui.add_sized([field_width, style::CONTROL], widgets::text_edit(r));
                                if t.gained_focus() {
                                    sel = Some(k);
                                }
                                let valid = crate::localnet::BootFile::parse(r).is_some_and(|b| {
                                    if b.xns {
                                        caps.xns_boot
                                    } else {
                                        caps.pup_boot && b.number <= u16::MAX as u64
                                    }
                                });
                                if !valid {
                                    ui.colored_label(ui.visuals().error_fg_color, "Invalid");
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
                            rows.push(if caps.xns_boot { "xns 0 " } else { "pup 0 " }.into());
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
                    if caps.xns_boot && caps.pup_boot {
                        widgets::hint(
                            ui,
                            "Use xns HEX48 FILE (48-bit hex) or pup OCTAL FILE with a shared File server path or local file.",
                        );
                    } else if caps.xns_boot {
                        widgets::hint(
                            ui,
                            "Use xns HEX48 FILE (48-bit hex) with a shared File server path or local file.",
                        );
                    } else {
                        widgets::hint(ui, "Use pup OCTAL FILE with a shared File server path or local file.");
                    }
                }
            });
        }

        if caps.has_file() {
            let mut rows = services::share_rows(&self.edit.options);
            let before = rows.clone();
            let mut sel = self.share_sel.filter(|&k| k < rows.len());
            let mut pick: Option<usize> = None;
            widgets::card(ui, "File", |ui| {
                let mut file_on = services::file_enabled(&self.edit.options);
                if ui.checkbox(&mut file_on, "Enable").changed() {
                    self.edit.options.insert(key("file_enabled"), file_on.to_string());
                    if file_on && caps.pup_ftp && !services::flag(&self.edit.options, "file_server") {
                        self.edit.options.insert(key("file_server"), "true".into());
                    }
                }
                if file_on {
                    ui.indent("file_protocols", |ui| {
                        if caps.pup_ftp {
                            flag(&mut self.edit.options, ui, "file_server", "Pup FTP");
                        }
                        if caps.xns_file {
                            let mut off = false;
                            ui.add_enabled(false, egui::Checkbox::new(&mut off, "XNS Filing (not implemented)"));
                        }
                    });
                    if caps.pup_ftp {
                        widgets::list_well(ui, |ui| {
                            if rows.is_empty() {
                                widgets::quiet(ui, "No volumes");
                                return;
                            }
                            let dir_width = (ui.available_width() - 320.).clamp(60., 220.);
                            egui::Grid::new("shares").min_col_width(0.).num_columns(6).spacing([6., 4.]).show(ui, |ui| {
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
                                    let server = ui.add_sized([70., style::CONTROL], widgets::text_edit(&mut r.server).hint_text("Dunnock"));
                                    let volume = ui.add_sized([84., style::CONTROL], widgets::text_edit(&mut r.name));
                                    let d = ui.add_sized([dir_width, style::CONTROL], widgets::text_edit(&mut r.dir));
                                    let c = ui.button("Choose…");
                                    if c.clicked() {
                                        pick = Some(k);
                                    }
                                    if server.gained_focus() || volume.gained_focus() || d.gained_focus() || c.clicked() {
                                        sel = Some(k);
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            if ui.button(" + ").on_hover_text("Add volume").clicked() {
                                pick = Some(usize::MAX);
                            }
                            if ui.add_enabled(sel.is_some(), egui::Button::new(" − ")).on_hover_text("Remove volume").clicked() {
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
                            "Sharing /some/path/ as [Cyan]<Test1> maps /some/path/folder/file.txt to [Cyan]<Test1>folder>file.txt.",
                        );
                        widgets::hint(ui, "Folders with MANIFEST.tsv are archive fetches and considered read-only.");
                        Self::download_instructions(ui, self.edit.model, &mut rows);
                    }
                }
            });
            if rows != before {
                services::set_share_rows(&mut self.edit.options, &rows);
            }
            self.share_sel = sel;
            if let Some(row) = pick {
                self.open(Pick::FtpDir(row));
            }
        }

        if caps.has_time() {
            widgets::card(ui, "Time", |ui| {
                let mut time_on = services::time_enabled(&self.edit.options);
                if ui.checkbox(&mut time_on, "Enable").changed() {
                    self.edit.options.insert(key("time_enabled"), time_on.to_string());
                }
                if time_on {
                    ui.indent("time_protocols", |ui| {
                        if caps.pup_time {
                            flag_default(&mut self.edit.options, ui, "pup_time", true, "Pup time");
                        }
                        if caps.xns_time {
                            flag_default(&mut self.edit.options, ui, "xns_time", true, "XNS time");
                        }
                    });

                    let offset_key = key("time_offset");
                    let mut offset = self.edit.options.get(&offset_key).and_then(|v| ClockOffset::parse(v)).unwrap_or_default();
                    ui.add_space(4.0);
                    widgets::quiet(ui, "Time offset");
                    if clock_offset_grid(ui, "service-time-offset", &mut offset) {
                        if offset.is_zero() {
                            self.edit.options.remove(&offset_key);
                        } else {
                            self.edit.options.insert(offset_key.clone(), offset.to_string());
                        }
                    }
                    let serving = offset.apply(DateTime::now().unix_seconds());
                    ui.horizontal(|ui| {
                        ui.label(format!("Serves at {} {}", weekday(serving), DateTime::from_unix(serving)));
                        if ui.add_enabled(!offset.is_zero(), egui::Button::new("Reset")).clicked() {
                            self.edit.options.remove(&offset_key);
                        }
                    });
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                }
            });
        }

        if caps.has_auth() {
            widgets::card(ui, "Authentication", |ui| {
                let mut auth_on = services::auth_enabled(&self.edit.options);
                if ui.checkbox(&mut auth_on, "Enable").changed() {
                    self.edit.options.insert(key("auth_enabled"), auth_on.to_string());
                    if auth_on && caps.pup_grapevine && !services::flag(&self.edit.options, "grapevine") {
                        self.edit.options.insert(key("grapevine"), "true".into());
                    }
                }
                if auth_on {
                    ui.indent("auth_protocols", |ui| {
                        if caps.pup_grapevine {
                            flag(&mut self.edit.options, ui, "grapevine", "Pup Grapevine");
                        }
                        if caps.xns_clearinghouse {
                            let mut off = false;
                            ui.add_enabled(false, egui::Checkbox::new(&mut off, "XNS Clearinghouse (not implemented)"));
                        }
                    });
                    if caps.pup_grapevine {
                        let mut rows = services::accounts(&self.edit.options);
                        let before = rows.clone();
                        let mut sel = self.account_sel.filter(|&k| k < rows.len());
                        widgets::list_well(ui, |ui| {
                            if rows.is_empty() {
                                widgets::quiet(ui, "No accounts.");
                                return;
                            }
                            let width = ((ui.available_width() - 85.) / 2.).clamp(90., 200.);
                            egui::Grid::new("gv_accounts").min_col_width(0.).num_columns(4).spacing([6., 4.]).show(ui, |ui| {
                                ui.label("");
                                widgets::quiet(ui, "On");
                                widgets::quiet(ui, "User");
                                widgets::quiet(ui, "Password");
                                ui.end_row();
                                for (k, row) in rows.iter_mut().enumerate() {
                                    let number = ui.selectable_label(sel == Some(k), (k + 1).to_string());
                                    let enabled = ui.checkbox(&mut row.on, "");
                                    let user = ui.add_sized([width, style::CONTROL], widgets::text_edit(&mut row.user).hint_text("CedarUser.pa"));
                                    let password = ui.add_sized([width, style::CONTROL], widgets::text_edit(&mut row.password).password(true));
                                    if number.clicked() || enabled.clicked() || user.gained_focus() || password.gained_focus() {
                                        sel = Some(k);
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            if ui.button(" + ").on_hover_text("Add account").clicked() {
                                sel = Some(rows.len());
                                rows.push(services::Account { on: true, ..Default::default() });
                            }
                            if ui.add_enabled(sel.is_some(), egui::Button::new(" − ")).on_hover_text("Remove account").clicked() {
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
                        widgets::hint(ui, "Use full names (e.g. CedarUser.pa). Passwords are saved in plain text in the machine config.");
                        if rows != before {
                            services::set_accounts(&mut self.edit.options, &rows);
                        }
                        self.account_sel = sel;
                    }
                }
            });
        }

        if ten && caps.has_pup() {
            widgets::card(ui, "Name", |ui| {
                widgets::form(ui, "names", |ui| {
                    widgets::row(ui, "Workstation name", |ui| {
                        let mut v = self.edit.options.get(&key("client_name")).cloned().unwrap_or_default();
                        if ui.add(widgets::text_edit(&mut v).hint_text("Workstation")).changed() {
                            self.edit.options.insert(key("client_name"), v);
                        }
                    });
                });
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
                clock_offset_grid(ui, "tod-offset", &mut self.edit.tod_offset);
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
        ui.horizontal(|ui| {
            ui.label(format!("Starts at {} {}", weekday(start), DateTime::from_unix(start)));
            if self.edit.tod_mode == TodMode::Offset && ui.add_enabled(!self.edit.tod_offset.is_zero(), egui::Button::new("Reset")).clicked() {
                self.edit.tod_offset = Default::default();
            }
        });
        if !(1901..=2036).contains(&DateTime::from_unix(start).year) {
            ui.colored_label(ui.visuals().warn_fg_color, "Date must be between 1901 and 2036.");
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
    }

    // ---- 6085 sections ----

    /// One EEPROM field as a row: label and its control.
    fn field_row(ui: &mut egui::Ui, sys: &mut sysconfig::SysConfig, key: &str, label: &str) {
        let f = sysconfig::field_by_key(key);
        ui.label(label);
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
        widgets::card(ui, "Memory", |ui| widgets::form(ui, "memory", |ui| {
            widgets::row(ui, "Installed memory", |ui| {
                if duke {
                    ui.label("4.0 MB (DCM-2)");
                } else {
                    egui::ComboBox::from_id_salt("installed").selected_text(name(installed)).show_ui(ui, |ui| {
                        for c in CODES {
                            ui.selectable_value(&mut installed, c, name(c));
                        }
                    });
                }
            });
            widgets::row(ui, "Reserve memory for Smalltalk-80", |ui| {
                ui.checkbox(&mut reserve, "").on_hover_text("Report less memory to Pilot so Smalltalk-80 can use it.");
            });
            if reserve {
                widgets::row(ui, "Pilot sees", |ui| {
                    egui::ComboBox::from_id_salt("pilot").selected_text(name(pilot.min(installed))).show_ui(ui, |ui| {
                        for c in CODES.into_iter().filter(|c| *c <= installed) {
                            ui.selectable_value(&mut pilot, c, name(c));
                        }
                    });
                });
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
            "Automatic (from disk)".to_string()
        } else {
            sys.drive_type().map(|d| d.description()).unwrap_or_else(|| {
                let (c, h, s) = sys.disk_geometry();
                format!("Custom ({c}C/{h}H/{s}S)")
            })
        };
        // The 6085-2's own drives lead its list.
        let big = |d: &&sysconfig::DriveType| matches!(d.key, "355-100" | "xt2190");
        let drives = sysconfig::DRIVE_TYPES.iter().filter(|d| duke && big(d)).chain(sysconfig::DRIVE_TYPES.iter().filter(|d| !(duke && big(d))));
        widgets::form(ui, "disk-eeprom", |ui| {
            widgets::row(ui, "Drive type (EEPROM)", |ui| {
                egui::ComboBox::from_id_salt("disk").width(300.0).selected_text(current).show_ui(ui, |ui| {
                    if ui.selectable_label(sys.disk_auto, "Automatic (from disk)").clicked() {
                        sys.disk_auto = true;
                    }
                    for d in drives {
                        let on = !sys.disk_auto && sys.drive_type() == Some(d);
                        if ui.selectable_label(on, d.description()).clicked() {
                            sys.set_drive_type(d);
                            sys.disk_auto = false;
                        }
                    }
                });
            });
        });
    }

    /// The option boards. Which slot a board goes in, its interrupt and the
    /// control store it needs are worked out from the choice.
    fn section_options(&mut self, ui: &mut egui::Ui, duke: bool) {
        let sys = &mut self.edit.daybreak;
        let pc = sysconfig::field_by_key("pc_board");
        widgets::card(ui, "Options", |ui| widgets::form(ui, "options", |ui| {
            let mut on = sys.flag(pc);
            if duke {
                widgets::row(ui, "PC option", |ui| {
                    egui::ComboBox::from_id_salt("pc").width(280.0).selected_text(if on { "PC Emulation (80186)" } else { "None" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut on, false, "None");
                        ui.selectable_value(&mut on, true, "PC Emulation (80186)");
                        ui.add_enabled(false, egui::Button::selectable(false, "Companion 386 (not implemented)"));
                    });
                });
            } else {
                widgets::row(ui, "PC Emulation (80186)", |ui| {
                    ui.checkbox(&mut on, "");
                });
            }
            sys.set_flag(pc, on);
            widgets::row(ui, "Laser printer", |ui| {
                let cur = sys.laser_option();
                egui::ComboBox::from_id_salt("laser").width(280.0).selected_text(cur.label()).show_ui(ui, |ui| {
                    for o in sysconfig::LaserOption::ALL {
                        if ui.selectable_label(cur == o, o.label()).clicked() {
                            sys.set_laser_option(o);
                        }
                    }
                });
            });
        }));
    }

    fn section_console_and_boot(&mut self, ui: &mut egui::Ui) {
        let sys = &mut self.edit.daybreak;
        widgets::card(ui, "Console & floppy", |ui| widgets::form(ui, "console", |ui| {
            let colour = sys.flag(sysconfig::field_by_key("display_color"));
            let large = sysconfig::field_by_key("display_large");
            let mut on = sys.flag(large);
            let size = |large: bool| match (colour, large) {
                (false, false) => "15 inch (monochrome)",
                (false, true) => "19 inch (monochrome)",
                (true, false) => "13 inch (color)",
                (true, true) => "15 inch (color)",
            };
            widgets::row(ui, "Screen size", |ui| {
                egui::ComboBox::from_id_salt("screen").selected_text(size(on)).show_ui(ui, |ui| {
                    ui.selectable_value(&mut on, false, size(false));
                    ui.selectable_value(&mut on, true, size(true));
                });
            });
            sys.set_flag(large, on);
            Self::field_row(ui, sys, "keyboard", "Keyboard");
            Self::field_row(ui, sys, "floppy0", "Floppy drive");
        }));
        widgets::card(ui, "Boot", |ui| widgets::form(ui, "boot", |ui| {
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
            widgets::form(ui, "advanced", |ui| {
                Self::field_row(ui, sys, "boot_rigid", "Rigid disk boot allowed");
                Self::field_row(ui, sys, "boot_floppy", "Floppy disk boot allowed");
                Self::field_row(ui, sys, "boot_ethernet", "Ethernet boot allowed");
                Self::field_row(ui, sys, "boot_rs232c", "RS232C boot allowed");
                Self::field_row(ui, sys, "virtual_memory", "Virtual memory size");
                let color = sysconfig::field_by_key("display_color");
                let mut colour = sys.flag(color);
                widgets::row(ui, "Color display", |ui| {
                    if ui.checkbox(&mut colour, "").changed() {
                        sys.set_flag(color, colour);
                    }
                });
                if !duke {
                    Self::field_row(ui, sys, "control_store", "Control store size");
                    Self::field_row(ui, sys, "hardware_version", "Hardware version");
                }
                widgets::row(ui, "RAM bad pages (up to 26)", |ui| {
                    ui.add(widgets::text_edit(&mut self.bad_pages_text));
                });
            });
            ui.add_space(4.0);
            let mut use_file = self.edit.eeprom.is_some();
            ui.horizontal(|ui| {
                ui.checkbox(&mut use_file, "Use EEPROM image file");
                if let Some(p) = &self.edit.eeprom {
                    widgets::quiet(ui, p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
                }
                if ui.button("Choose…").clicked() {
                    self.open(Pick::Eeprom);
                }
            });
            if !use_file {
                self.edit.eeprom = None;
            }
            ui.add_space(4.0);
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
        || a.pcap_device != b.pcap_device
        || a.rs232 != b.rs232
        || a.dce != b.dce
        || a.line_baud != b.line_baud
        || a.tod_mode != b.tod_mode
        || a.tod_offset != b.tod_offset
        || a.tod_date_time != b.tod_date_time
        || a.print_server != b.print_server
        || a.control_store_kw != b.control_store_kw
        || a.fast_disks != b.fast_disks
        || a.installed_memory != b.installed_memory
        || a.hard_disk != b.hard_disk
        || a.trident_controller != b.trident_controller
        || a.trident_disks != b.trident_disks
        || a.options != b.options
}

/// The name a new disk is offered under, whatever its type: disk0.dsk, or
/// diskN.dsk with N the first number not yet taken in `dir`.
pub(crate) fn new_disk_name(dir: &std::path::Path) -> String {
    (0..).map(|n| format!("disk{n}.dsk")).find(|name| !dir.join(name).exists()).unwrap()
}

#[cfg(test)]
mod new_disk_name_tests {
    #[test]
    fn new_disks_take_the_next_free_number() {
        let dir = std::env::temp_dir().join(format!("dunnock-newdisk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::new_disk_name(&dir), "disk0.dsk");
        std::fs::write(dir.join("disk0.dsk"), b"").unwrap();
        std::fs::write(dir.join("disk2.dsk"), b"").unwrap();
        assert_eq!(super::new_disk_name(&dir), "disk1.dsk");
        std::fs::write(dir.join("disk1.dsk"), b"").unwrap();
        assert_eq!(super::new_disk_name(&dir), "disk3.dsk");
        let _ = std::fs::remove_dir_all(dir);
    }
}
