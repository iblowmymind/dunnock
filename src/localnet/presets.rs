//! What each machine's instructions say about its boot files: Drongo's
//! presets (`drongo::boot_service::presets`), and the paths that Mirror from
//! PARC Archive in the Drongo Manager takes to fetch them. The Manager's
//! Add from Preset maps them.

pub use drongo::boot_service::presets::Preset;
use crate::machine::Model;

/// What Cedar 6.1 is installed from.
const CEDAR: [&str; 5] = ["[Cyan]<Cedar6.1>", "[Cyan]<CedarChest6.1>", "[Cyan]<CedarFonts>", "[Cyan]<Fonts>", "[Cyan]<PressFonts>"];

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

/// The paths of the boot files of all of `model`'s presets, but Cedar 6.1's.
pub fn boot_paths(model: Model) -> Option<String> {
    let mut paths: Vec<String> = Vec::new();
    for path in for_model(model).filter(|p| !cedar_install(p)).flat_map(|p| p.parc_paths()) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    (!paths.is_empty()).then(|| paths.join(", "))
}

/// The paths of Cedar with its fonts.
pub fn cedar_paths(p: &Preset) -> String {
    let own = p.parc_paths().into_iter().filter(|path| !CEDAR.iter().any(|c| path.starts_with(c)));
    CEDAR.into_iter().map(String::from).chain(own).collect::<Vec<_>>().join(", ")
}

/// The volumes that paths are on.
pub fn volumes(paths: &str) -> Vec<&str> {
    let mut volumes: Vec<&str> = paths.split(", ").filter_map(|p| Some(p.strip_prefix('[')?.split_once(']')?.0)).collect();
    volumes.sort_unstable();
    volumes.dedup();
    volumes
}

#[cfg(test)]
mod tests {
    use super::*;
    use drongo::parc::Wanted;

    #[test]
    fn one_list_of_paths_fetches_all_of_a_machines_boot_files() {
        let alto = boot_paths(Model::Alto).unwrap();
        assert!(alto.starts_with("[IO]<Murray>DMT.boot, [IO]<Murray>NetExec.boot, ") && alto.matches("NetExec.boot").count() == 2, "{alto}: MesaNetExec too, none twice");
        assert_eq!(volumes(&alto), ["IO"]);
        assert_eq!(volumes(&boot_paths(Model::Dorado).unwrap()), ["IO", "_CD8_", "eris"]);
        assert_eq!(volumes(&boot_paths(Model::Dolphin).unwrap()), ["Cyan", "IO", "_CD8_"]);
        assert_eq!(boot_paths(Model::Duke), None, "every file is from the user's own floppies");
    }

    #[test]
    fn cedar_is_fetched_with_its_fonts_on_its_own() {
        let cedar = for_model(Model::Dorado).find(cedar_install).unwrap();
        assert!(!boot_paths(Model::Dorado).unwrap().contains("Cedar6.1"));
        assert_eq!(
            cedar_paths(&cedar),
            "[Cyan]<Cedar6.1>, [Cyan]<CedarChest6.1>, [Cyan]<CedarFonts>, [Cyan]<Fonts>, [Cyan]<PressFonts>, [IO]<Murray>NetExec.boot, [IO]<Murray>CedarNetExec.boot"
        );
    }

    #[test]
    fn drongo_reads_every_list_of_paths() {
        for model in Model::ALL {
            let cedar = for_model(model).filter(cedar_install).map(|p| cedar_paths(&p));
            for paths in boot_paths(model).into_iter().chain(cedar) {
                assert!(Wanted::parse(&paths).is_ok(), "{paths}");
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
