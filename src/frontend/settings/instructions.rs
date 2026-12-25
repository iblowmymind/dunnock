//! Offline installation notes for the machine being configured.
use crate::frontend::widgets;
use crate::localnet::presets;
use crate::machine::Model;
use eframe::egui;

mod alto;
mod dandelion;
mod daybreak;
mod dolphin;
mod dorado;
mod duke;
mod viewboard;
mod x860;

struct Category {
    title: &'static str,
    setup: &'static str,
    releases: &'static [Release],
}

struct Release {
    name: &'static str,
    steps: &'static str,
    /// The boot preset the topic boots from.
    preset: Option<&'static str>,
    command: Option<&'static str>,
    /// Folders of the PARC archive that it needs besides its preset's files.
    trees: &'static str,
    media: &'static [(&'static str, &'static str)],
}

const fn release(name: &'static str, steps: &'static str) -> Release {
    Release {
        name,
        steps,
        preset: None,
        command: None,
        trees: "",
        media: &[],
    }
}

impl Release {
    const fn media(mut self, media: &'static [(&'static str, &'static str)]) -> Self {
        self.media = media;
        self
    }

    const fn trees(mut self, trees: &'static str) -> Self {
        self.trees = trees;
        self
    }

    const fn network(mut self, preset: &'static str) -> Self {
        self.preset = Some(preset);
        self
    }

    const fn command(mut self, command: &'static str) -> Self {
        self.command = Some(command);
        self
    }
}

fn categories(model: Model) -> &'static [Category] {
    match model {
        Model::Alto => alto::CATEGORIES,
        Model::Dandelion => dandelion::CATEGORIES,
        Model::Daybreak => daybreak::CATEGORIES,
        Model::Duke => duke::CATEGORIES,
        Model::Dolphin => dolphin::CATEGORIES,
        Model::Dorado => dorado::CATEGORIES,
        Model::ViewBoard(crate::machine::viewboard::Variant::One) => viewboard::CATEGORIES_1,
        Model::ViewBoard(crate::machine::viewboard::Variant::Two) => viewboard::CATEGORIES_2,
        Model::ViewBoard(crate::machine::viewboard::Variant::Three) => viewboard::CATEGORIES_3,
        Model::X860 => x860::CATEGORIES,
    }
}

pub(super) fn show(ui: &mut egui::Ui, model: Model) {
    drongo(ui, model);
    for category in categories(model) {
        widgets::card(ui, category.title, |ui| {
            if !category.setup.is_empty() {
                for line in category.setup.lines() {
                    widgets::hint(ui, line);
                }
                ui.add_space(4.0);
            }
            for entry in category.releases {
                section(ui, model, category.title, entry.name, |ui| release_steps(ui, model, entry));
            }
        });
    }
}

/// A part of a card that opens when it is clicked.
fn section(ui: &mut egui::Ui, model: Model, card: &str, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(title).id_salt(("instructions", model.key(), card, title)).show(ui, content);
}

fn line(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap().selectable(true));
}

/// Buttons that copy the addresses of what to download.
fn downloads(ui: &mut egui::Ui, media: &[(&str, &str)]) {
    ui.horizontal_wrapped(|ui| {
        for &(label, url) in media {
            if ui.button(format!("Copy {label} URL")).on_hover_text(url).clicked() {
                ui.ctx().copy_text(url.to_owned());
            }
        }
    });
}

fn release_steps(ui: &mut egui::Ui, model: Model, entry: &Release) {
    if !entry.media.is_empty() {
        downloads(ui, entry.media);
    }
    if let Some(preset) = entry.preset.and_then(|id| presets::for_model(model).find(|p| p.id == id)) {
        boot_preset(ui, &preset);
    }
    if !entry.trees.is_empty() {
        fetch(ui, &presets::trees_command(entry.trees), &presets::tree_volumes(entry.trees));
    }
    for step in entry.steps.lines() {
        line(ui, step);
    }
    if let Some(command) = entry.command {
        widgets::command(ui, command);
    }
}

/// The preset a topic boots from, and what it needs beyond the Drongo card.
fn boot_preset(ui: &mut egui::Ui, preset: &presets::Preset) {
    line(ui, &format!("Boot preset: {}", presets::title(preset)));
    if presets::cedar_install(preset) {
        fetch(ui, &presets::cedar_command(preset), &presets::cedar_volumes(preset));
    }
    let own: Vec<_> = presets::own_media(preset).collect();
    if preset.from.is_none() && !own.is_empty() {
        line(ui, &format!("Copy {} to a file drawer, and choose it as Files are on.", own.join(", ")));
    }
}

/// A command that writes archives, and where to restore them.
fn fetch(ui: &mut egui::Ui, command: &str, volumes: &[&str]) {
    widgets::hint(ui, "In the drongo folder:");
    widgets::command(ui, command);
    line(ui, &match volumes {
        [volume] => format!("Restore the archive to the volume {volume}, as in Drongo above."),
        _ => format!("Restore the archives to the volumes {}, as in Drongo above.", volumes.join(" and ")),
    });
}

const DRONGO_SOURCE: (&str, &str) = ("Drongo source", "https://github.com/iblowmymind/drongo/archive/refs/heads/main.zip");

/// Setting up Drongo and its Boot Service for the machine, which every
/// topic with a boot preset builds on.
fn drongo(ui: &mut egui::Ui, model: Model) {
    widgets::card(ui, "Drongo", |ui| {
        section(ui, model, "Drongo", "Set up the server", |ui| {
            for step in SERVER_STEPS {
                line(ui, step);
            }
        });
        if let Some(command) = presets::mirror_command(model) {
            section(ui, model, "Drongo", "Boot files from the PARC archive", |ui| {
                downloads(ui, &[DRONGO_SOURCE]);
                line(ui, "1. Unpack the Drongo source. In its folder, with Python 3.9 or later, run:");
                widgets::command(ui, &command);
                let volumes = presets::mirror_volumes(model);
                line(ui, &format!("2. In File Service → Volumes, use Add Volume… for each of these: {}.", volumes.join(", ")));
                for step in ARCHIVE_STEPS {
                    line(ui, step);
                }
            });
        }
        if let Some(floppies) = presets::for_model(model).find_map(|p| p.from) {
            section(ui, model, "Drongo", "Boot files from the Standard Etherboot floppies", |ui| {
                downloads(ui, &[("Standard Etherboot Files", floppies)]);
                for step in FLOPPY_STEPS {
                    line(ui, step);
                }
            });
        }
    });
}

const SERVER_STEPS: &[&str] = &[
    "1. In Connectivity choose Local network services, then Open Drongo Manager.",
    "2. Choose The first server on its network, fill in the page and choose Set Up Server.",
    "3. In Services, choose Enable for each of Clearinghouse, File, Boot, Time and Pup Service.",
];

const ARCHIVE_STEPS: &[&str] = &[
    "3. For each volume, choose Properties…, set State to Online and Save.",
    "4. In File Service → Backup & Restore, under Restore, choose an archive as Archive file, Everything in it, \
     and the volume its name starts with. Choose Restore…, then Restore. Repeat for each archive.",
    "5. In Boot Service choose + Add Mapping → Add from Preset…, the boot preset named in the topic below, then Add.",
];

const FLOPPY_STEPS: &[&str] = &[
    "1. Unpack the zip.",
    "2. In File Service → Volumes, use Add Volume… to make Files. In Properties… set State to Online and Save. \
     Use Add Drawer… to make Etherboot, with the user from Set Up Server as Owner.",
    "3. In File Manager open Etherboot on one side and the unpacked folder on the other. Open each .IMD file and \
     copy its files to Etherboot.",
    "4. In Boot Service choose + Add Mapping → Add from Preset…, the boot preset named in the topic below, \
     [Files]<Etherboot> as Files are on, then Add.",
];

#[cfg(test)]
mod tests {
    use super::super::Page;
    use super::*;

    #[test]
    fn expanded_instructions_fit_a_narrow_settings_page() {
        let ctx = egui::Context::default();
        crate::frontend::style::install(&ctx);
        ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
        for model in Model::ALL {
            ctx.run_ui(Default::default(), |ui| {
                ui.set_width(400.0);
                show(ui, model);
                assert!(ui.min_size().x <= 401.0, "{model:?}: {:?}", ui.min_size());
            })
            .textures_delta
            .clear();
        }
    }

    #[test]
    fn instructions_cover_every_machine_and_resolve_its_presets() {
        for model in Model::ALL {
            assert!(Page::all(model).contains(&Page::Instructions));
            let mut headers = std::collections::HashSet::new();
            let mut covered = std::collections::HashSet::new();
            assert!(!categories(model).is_empty());
            for category in categories(model) {
                assert!(!category.releases.is_empty());
                for entry in category.releases {
                    assert!(
                        headers.insert((category.title, entry.name)),
                        "{}",
                        entry.name
                    );
                    assert!(!entry.steps.is_empty());
                    for (_, url) in entry.media {
                        assert!(url.starts_with("https://"), "{url}");
                    }
                    let servers: Vec<_> = entry.trees.split_whitespace().map(|t| t.split('/').next().unwrap()).collect();
                    let volumes = presets::tree_volumes(entry.trees);
                    assert_eq!(volumes.len(), servers.len(), "{}: one archive a volume, each named after its folder", entry.name);
                    if let Some(id) = entry.preset {
                        covered.insert(id);
                        assert!(
                            presets::for_model(model).any(|p| p.id == id),
                            "{model:?} {id}"
                        );
                    }
                }
            }
            for preset in presets::for_model(model) {
                assert!(covered.contains(preset.id), "missing {}", preset.id);
            }
        }
    }

    /// Steps of the services before Drongo, or of its earlier Console.
    #[test]
    fn no_step_sends_the_user_to_a_boot_folder_or_a_console_command() {
        const GONE: [&str; 7] = ["Enable XNS boot", "Enable Pup boot", "host file drawer", "--plain-dir", "archive/", "into Boot ", "Pup row"];
        for category in Model::ALL.into_iter().flat_map(categories) {
            for text in category.releases.iter().flat_map(|r| [r.steps, r.command.unwrap_or("")]).chain([category.setup]) {
                for gone in GONE {
                    assert!(!text.contains(gone), "{}: {gone}", category.title);
                }
            }
        }
    }
}
