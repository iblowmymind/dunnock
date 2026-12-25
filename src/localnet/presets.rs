//! What each machine's instructions say about its boot files: Drongo's
//! presets (`drongo::boot_service::presets`), the commands that fetch them
//! from the PARC archive as archives the File Service restores, and the
//! volumes to restore them to. The Drongo Manager's Add from Preset maps them.

pub use drongo::boot_service::presets::Preset;
use crate::machine::Model;

/// The script, in the folder of Drongo's source, that fetches files of the
/// PARC archive.
const MIRROR: &str = "python3 scripts/parc-mirror.py -o archives";

/// The volumes named after the PARC archive's servers, as it writes them.
const VOLUMES: [&str; 6] = ["Cyan", "IO", "_CD8_", "eris", "Indigo", "phylum"];

/// The presets for `model`'s machines (`1132-cedar61` for a Dorado).
pub fn for_model(model: Model) -> impl Iterator<Item = Preset> {
    drongo::boot_service::presets::all().into_iter().filter(move |p| p.id.rsplit_once('-').is_some_and(|(key, _)| key == model.key()))
}

/// The preset's name in the Manager's Add from Preset.
pub fn title(p: &Preset) -> String {
    format!("{} · {}", p.machine(), p.label)
}

/// Whether the preset installs Cedar 6.1, which is fetched on its own: it
/// is large, and needs its fonts and a user volume.
pub fn cedar_install(p: &Preset) -> bool {
    matches!(p.id, "1132-cedar61" | "8010-cedar61")
}

/// The files the PARC archive doesn't have, which the user copies to a file
/// drawer.
pub fn own_media(p: &Preset) -> impl Iterator<Item = &str> {
    p.files.iter().filter_map(|f| f.file.strip_prefix("<Boot>"))
}

/// Whether any of the preset's files come from the PARC archive.
fn from_archive(p: &Preset) -> bool {
    own_media(p).count() < p.files.len()
}

/// The machine's presets that one run of parc-mirror.py fetches.
fn boot_presets(model: Model) -> impl Iterator<Item = Preset> {
    for_model(model).filter(|p| from_archive(p) && !cedar_install(p))
}

/// The command that fetches the boot files of all of `model`'s presets
/// from the PARC archive. Its folder is the machine's own: another
/// machine's selection from the same volume has the same archive name.
pub fn mirror_command(model: Model) -> Option<String> {
    let presets: String = boot_presets(model).map(|p| format!(" --preset {}", p.id)).collect();
    (!presets.is_empty()).then(|| format!("{MIRROR}/{}{presets}", model.key()))
}

/// The command that fetches Cedar with its fonts.
pub fn cedar_command(p: &Preset) -> String {
    format!("{MIRROR}/{id} --preset {id} --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts", id = p.id)
}

/// The command that fetches whole folders of the PARC archive.
pub fn trees_command(trees: &str) -> String {
    format!("{MIRROR} {trees}")
}

/// The volumes `mirror_command`'s archives are restored to.
pub fn mirror_volumes(model: Model) -> Vec<&'static str> {
    volumes(|v| boot_presets(model).any(|p| on_volume(&p, v)))
}

/// The volumes `cedar_command`'s archives are restored to.
pub fn cedar_volumes(p: &Preset) -> Vec<&'static str> {
    volumes(|v| on_volume(p, v))
}

/// The volumes `trees_command`'s archives are restored to.
pub fn tree_volumes(trees: &str) -> Vec<&'static str> {
    volumes(|v| trees.split_whitespace().any(|t| t.split('/').next().is_some_and(|server| server.eq_ignore_ascii_case(v))))
}

fn volumes(wanted: impl Fn(&str) -> bool) -> Vec<&'static str> {
    VOLUMES.into_iter().filter(|v| wanted(v)).collect()
}

/// Whether the preset has files on `volume`: its boot files, or the Alto
/// programs parc-mirror.py's preset_files adds for NewOs.
fn on_volume(p: &Preset, volume: &str) -> bool {
    let alto_programs = matches!(p.id, "1132-lisp" | "1100-alto") && volume == "_CD8_";
    alto_programs || p.files.iter().any(|f| f.file.strip_prefix('[').and_then(|f| f.split_once(']')).is_some_and(|(server, _)| server == volume))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_command_fetches_all_of_a_machines_boot_files_as_archives() {
        assert_eq!(
            mirror_command(Model::Alto).unwrap(),
            "python3 scripts/parc-mirror.py -o archives/alto --preset alto-netexec --preset alto-diagnostics --preset alto-mesa"
        );
        assert_eq!(mirror_volumes(Model::Alto), ["IO"]);
        assert_eq!(mirror_volumes(Model::Dorado), ["IO", "_CD8_", "eris"]);
        assert_eq!(mirror_volumes(Model::Dolphin), ["Cyan", "IO", "_CD8_"]);
        assert_eq!(mirror_command(Model::Duke), None, "every file is from the user's own floppies");
        for model in Model::ALL {
            assert_eq!(mirror_command(model).is_none(), mirror_volumes(model).is_empty(), "{model:?}");
        }
    }

    #[test]
    fn cedar_is_fetched_with_its_fonts_into_a_folder_of_its_own() {
        let cedar = for_model(Model::Dorado).find(cedar_install).unwrap();
        assert!(!mirror_command(Model::Dorado).unwrap().contains(cedar.id));
        assert_eq!(
            cedar_command(&cedar),
            "python3 scripts/parc-mirror.py -o archives/1132-cedar61 --preset 1132-cedar61 --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts"
        );
        assert_eq!(cedar_volumes(&cedar), ["Cyan", "IO"]);
    }

    #[test]
    fn every_presets_archive_files_are_on_a_volume_the_instructions_name() {
        for preset in Model::ALL.into_iter().flat_map(for_model) {
            for file in &preset.files {
                let Some((server, _)) = file.file.strip_prefix('[').and_then(|f| f.split_once(']')) else { continue };
                assert!(VOLUMES.contains(&server), "{}: {}", preset.id, file.file);
            }
        }
    }

    #[test]
    fn every_machine_on_a_network_has_presets_in_drongos_catalogue() {
        // The 860 starts only from a disc.
        for model in Model::ALL.into_iter().filter(|m| *m != Model::X860) {
            assert!(for_model(model).count() > 0, "{model:?}");
        }
    }
}
