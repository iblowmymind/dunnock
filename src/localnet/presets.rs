//! The boot presets for each machine: Drongo's catalogue of boot files
//! (`drongo::boot_service::presets`), numbered as Portola's BootDirectory
//! and BootFileNumbers number them, and the PARC volumes they come from,
//! for each machine's instructions.  Add Boot Preset in the Services
//! Executive puts a preset into the prefix's Boot Service.

pub use drongo::boot_service::presets::Preset;
use crate::machine::Model;

/// The presets for `model`'s machines (`1132-cedar61` for a Dorado).
pub fn for_model(model: Model) -> impl Iterator<Item = Preset> {
    drongo::boot_service::presets::all().into_iter().filter(move |p| p.id.rsplit_once('-').is_some_and(|(key, _)| key == model.key()))
}

/// Whether the preset installs Cedar, which needs its fonts and a user volume.
pub fn cedar_install(p: &Preset) -> bool {
    matches!(p.id, "1132-cedar61" | "8010-cedar61")
}

/// The files the user supplies in the Boot Service's working directory.
pub fn own_media(p: &Preset) -> impl Iterator<Item = &str> {
    p.files.iter().filter_map(|f| f.file.strip_prefix("<Boot>"))
}

/// The command that fetches the preset's volumes from the PARC archive.
pub fn mirror_command(p: &Preset) -> Option<String> {
    if own_media(p).count() == p.files.len() {
        return None;
    }
    let trees = if cedar_install(p) { " --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts" } else { "" };
    Some(format!("python3 parc-mirror.py -o archive --preset {}{trees}", p.id))
}

/// The volumes the preset's files are on, plus the startup files
/// parc-mirror.py's preset_files fetches, with the case they were
/// published in.
fn mirror_volumes(p: &Preset) -> Vec<(&str, &str)> {
    let mut volumes = Vec::new();
    for f in &p.files {
        let Some(path) = f.file.strip_prefix('[') else { continue };
        let Some((server, rest)) = path.split_once("]<") else { continue };
        let Some((volume, _)) = rest.split_once('>') else { continue };
        if !volumes.contains(&(server, volume)) {
            volumes.push((server, volume));
        }
    }
    if p.id.starts_with("1132-") {
        volumes.push(("_CD8_", "dorado"));
    }
    if matches!(p.id, "1132-lisp" | "1100-alto") {
        volumes.push(("_CD8_", "alto"));
    }
    if p.id.starts_with("alto-") || p.id.starts_with("1100-") || p.id.starts_with("1132-") {
        volumes.push(("Indigo", "PupGateway"));
    }
    if cedar_install(p) {
        volumes.extend([("Cyan", "CedarChest6.1"), ("Cyan", "CedarFonts")]);
    }
    volumes
}

/// Each File Service volume and file drawer the preset needs, with the
/// host folder that serves it (Add Host File Drawer).
pub fn volume_folders(p: &Preset) -> Vec<(&str, &str, String)> {
    let mut folders: Vec<_> = mirror_volumes(p).into_iter().map(|(server, name)| (server, name, format!("archive/{server}/{name}"))).collect();
    if cedar_install(p) {
        folders.push(("Ivy", "CedarUser", "An empty writable folder".into()));
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_instructions_cover_each_machines_boot_and_install_volumes() {
        for model in Model::ALL {
            for preset in for_model(model) {
                let volumes = mirror_volumes(&preset);
                assert_eq!(volumes.is_empty(), mirror_command(&preset).is_none(), "{}", preset.id);
                if cedar_install(&preset) {
                    assert_eq!(volume_folders(&preset).len(), volumes.len() + 1);
                    assert!(mirror_command(&preset).unwrap().contains("--cedar-fonts"));
                }
                for (server, volume) in &volumes {
                    assert_eq!(volumes.iter().filter(|v| **v == (*server, *volume)).count(), 1);
                }
                if matches!(model, Model::Dorado | Model::Alto | Model::Dolphin) {
                    assert!(volumes.contains(&("Indigo", "PupGateway")));
                }
                if model == Model::Dorado {
                    assert!(volumes.contains(&("_CD8_", "dorado")));
                }
            }
        }
        let cedar = for_model(Model::Dorado).find(|p| p.id == "1132-cedar61").unwrap();
        assert_eq!(mirror_command(&cedar).unwrap(),
            "python3 parc-mirror.py -o archive --preset 1132-cedar61 --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts");
        assert_eq!(mirror_volumes(&cedar), [
            ("Cyan", "Cedar6.1"), ("IO", "Murray"), ("_CD8_", "dorado"),
            ("Indigo", "PupGateway"), ("Cyan", "CedarChest6.1"), ("Cyan", "CedarFonts"),
        ]);
    }

    #[test]
    fn every_machine_has_presets_in_drongos_catalogue() {
        for model in Model::ALL {
            assert!(for_model(model).count() > 0, "{model:?}");
        }
    }
}
