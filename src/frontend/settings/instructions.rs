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

struct Category {
    title: &'static str,
    setup: &'static str,
    releases: &'static [Release],
}

struct Release {
    name: &'static str,
    steps: &'static str,
    preset: Option<&'static str>,
    command: Option<&'static str>,
    extra_trees: &'static str,
    media: &'static [(&'static str, &'static str)],
}

const fn release(name: &'static str, steps: &'static str) -> Release {
    Release {
        name,
        steps,
        preset: None,
        command: None,
        extra_trees: "",
        media: &[],
    }
}

impl Release {
    const fn media(mut self, media: &'static [(&'static str, &'static str)]) -> Self {
        self.media = media;
        self
    }

    const fn trees(mut self, trees: &'static str) -> Self {
        self.extra_trees = trees;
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
    }
}

pub(super) fn show(ui: &mut egui::Ui, model: Model) {
    for category in categories(model) {
        widgets::card(ui, category.title, |ui| {
            if !category.setup.is_empty() {
                for line in category.setup.lines() {
                    widgets::hint(ui, line);
                }
                ui.add_space(4.0);
            }
            for entry in category.releases {
                egui::CollapsingHeader::new(entry.name)
                    .id_salt(("instructions", model.key(), category.title, entry.name))
                    .show(ui, |ui| {
                        if !entry.media.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for &(label, url) in entry.media {
                                    if ui
                                        .button(format!("Copy {label} URL"))
                                        .on_hover_text(url)
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(url.to_owned());
                                    }
                                }
                            });
                        }
                        if let Some(preset) = entry
                            .preset
                            .and_then(|id| presets::for_model(model).find(|p| p.id == id))
                        {
                            network_setup(ui, &preset, entry.extra_trees);
                        }
                        for step in entry.steps.lines() {
                            ui.add(egui::Label::new(step).wrap().selectable(true));
                        }
                        if let Some(command) = entry.command {
                            if command.starts_with("python3 parc-mirror.py") {
                                widgets::hint(ui, MIRROR_FOLDER);
                            }
                            widgets::command(ui, command);
                        }
                    });
            }
        });
    }
}

/// Where parc-mirror.py runs from: Drongo's scripts, in the source folder.
const MIRROR_FOLDER: &str = "Run from crates/drongo/scripts in the Dunnock source folder.";

fn network_setup(ui: &mut egui::Ui, preset: &presets::Preset, extra_trees: &str) {
    if let Some(mut command) = presets::mirror_command(preset) {
        if !extra_trees.is_empty() {
            command.push(' ');
            command.push_str(extra_trees);
        }
        widgets::hint(ui, MIRROR_FOLDER);
        widgets::command(ui, &command);
    }
    let files = presets::own_media(preset).collect::<Vec<_>>();
    if !files.is_empty() {
        widgets::hint(ui, &format!("Put {} in a file drawer of the File Service, and map it in the Drongo Manager's Boot Service page.", files.join(", ")));
    }
    widgets::hint(ui, &format!(
        "In Connectivity → Open Drongo Manager, go to its Console and type Boot Service, then Add Boot Preset {}. \
         Then, in File Service, Add Host File Drawer for each volume below: the volume, the file drawer, and its folder.",
        preset.id
    ));
    ui.collapsing("Required volumes", |ui| {
        for (server, volume, folder) in presets::volume_folders(preset) {
            ui.add(egui::Label::new(format!("{server} / {volume} → {folder}")).wrap().selectable(true));
        }
    });
}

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
                    if !entry.extra_trees.is_empty() {
                        assert!(entry.preset.is_some(), "{}", entry.name);
                    }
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
}
