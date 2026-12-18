//! Boot files numbered as in Portola's BootDirectory and BootFileNumbers.
//! The mirror tool reads the same catalogue. Boot and FTP both use the
//! enabled volumes in the machine's Pup File server table.
use super::services::Services;
#[cfg(any(feature = "gui", test))]
use super::services::ShareRow;
use super::store::FileStore;
use super::BootFile;
use crate::config::Config;
use crate::machine::Model;
use std::io;
use std::path::PathBuf;

const CATALOGUE: &str = include_str!("../../scripts/boot-presets.txt");

pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    rows: &'static str,
}

impl Preset {
    #[cfg(any(feature = "gui", test))]
    pub fn cedar_install(&self) -> bool {
        matches!(self.id, "1132-cedar61" | "8010-cedar61")
    }

    #[cfg(any(feature = "gui", test))]
    pub fn mirror_command(&self) -> Option<String> {
        if self.rows.lines().all(|row| row.contains(" <Boot>")) {
            return None;
        }
        let trees = if self.cedar_install() {
            " --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts"
        } else {
            ""
        };
        Some(format!("python3 parc-mirror.py -o archive --preset {}{trees}", self.id))
    }

    /// The numbered rows plus the startup files fetched by preset_files
    /// in parc-mirror.py. Preserve the case of the published volume names.
    #[cfg(any(feature = "gui", test))]
    fn mirror_volumes(&self) -> Vec<(&'static str, &'static str)> {
        let mut volumes = Vec::new();
        for row in self.rows.lines() {
            if let Some((_, path)) = row.split_once(" [") {
                let (server, rest) = path.split_once("]<").unwrap();
                let (volume, _) = rest.split_once('>').unwrap();
                if !volumes.contains(&(server, volume)) {
                    volumes.push((server, volume));
                }
            }
        }
        if self.id.starts_with("1132-") {
            volumes.push(("_CD8_", "dorado"));
        }
        if matches!(self.id, "1132-lisp" | "1100-alto") {
            volumes.push(("_CD8_", "alto"));
        }
        if self.id.starts_with("alto-") || self.id.starts_with("1100-") || self.id.starts_with("1132-") {
            volumes.push(("Indigo", "PupGateway"));
        }
        if self.cedar_install() {
            volumes.extend([("Cyan", "CedarChest6.1"), ("Cyan", "CedarFonts")]);
        }
        volumes
    }

    #[cfg(any(feature = "gui", test))]
    pub fn own_media(&self) -> impl Iterator<Item = &'static str> {
        self.rows.lines().filter_map(|row| row.split_once(" <Boot>").map(|(_, file)| file))
    }

    #[cfg(any(feature = "gui", test))]
    pub fn volume_folders(&self) -> Vec<(&'static str, &'static str, String)> {
        let mut folders: Vec<_> = self.mirror_volumes().into_iter()
            .map(|(server, name)| (server, name, format!("archive/{server}/{name}")))
            .collect();
        if self.cedar_install() {
            folders.push(("Ivy", "CedarUser", "An empty writable folder".into()));
        }
        if self.own_media().next().is_some() {
            folders.push(("Dunnock", "Boot", "Your boot files folder".into()));
        }
        folders
    }

    /// Leave paths blank until the user chooses each local folder.
    #[cfg(any(feature = "gui", test))]
    pub fn add_volume_rows(&self, rows: &mut Vec<ShareRow>) {
        for (server, name, _) in self.volume_folders() {
            let key = format!("{server}:{name}");
            if !rows.iter().any(|r| r.key().eq_ignore_ascii_case(&key)) {
                rows.push(ShareRow { on: true, server: server.into(), name: name.into(), dir: String::new() });
            }
        }
    }

    pub fn rows(&self) -> Vec<String> {
        self.rows.lines().map(str::to_owned).collect()
    }

    /// Swap a stock mapping when changing OS, keeping user edits in place.
    #[cfg(any(feature = "gui", test))]
    pub fn add_to(&self, model: Model, rows: &mut Vec<String>) {
        for row in self.rows.lines() {
            let Some(file) = BootFile::parse(row) else { continue };
            let existing = rows.iter_mut().find(|r| {
                BootFile::parse(r).is_some_and(|other| other.xns == file.xns && other.number == file.number)
            });
            match existing {
                None => rows.push(row.to_owned()),
                Some(old) if for_model(model).any(|p| p.rows.lines().any(|r| r == old)) => {
                    *old = row.to_owned();
                }
                _ => {}
            }
        }
    }
}

pub fn for_model(model: Model) -> impl Iterator<Item = Preset> {
    let separator = if CATALOGUE.contains("\r\n") { "\r\n\r\n" } else { "\n\n" };
    CATALOGUE.trim().split(separator).filter_map(move |block| {
        let (header, rows) = block.split_once('\n')?;
        let header = header.trim_end();
        let (id, label) = header.split_once(' ')?;
        let (key, _) = id.rsplit_once('-')?;
        (key == model.key()).then_some(Preset { id, label, rows })
    })
}

pub fn boot_rows(cfg: &Config) -> Vec<String> {
    let custom = super::services::custom_boot_rows(&cfg.options);
    if !custom.is_empty() || cfg.option("localnet.boot_files_set").is_some() {
        return custom;
    }
    // Older 8010 profiles relied on the implicit Cedar table.
    let id = cfg.option("localnet.boot_preset").unwrap_or_else(|| {
        if cfg.model == Model::Dandelion && super::services::flag(&cfg.options, "xns_boot") {
            "8010-cedar61"
        } else {
            ""
        }
    });
    for_model(cfg.model).find(|p| p.id == id).map(|p| p.rows()).unwrap_or_default()
}

/// Power-on images and the SA4000 preparation file are needed even with
/// Ethernet disconnected. A manually selected boot folder can supply them.
pub(crate) fn startup_file(cfg: &Config, name: &str) -> io::Result<PathBuf> {
    let (key, folder, preset) = match cfg.model {
        Model::Dolphin => ("dolphin.boot_dir", "[Cyan]<D0>Klamath>", "1100-alto"),
        _ => ("dorado.boot_dir", "[_CD8_]<dorado>bootstrap.dm!20>", "1132-alto"),
    };
    if let Some(dir) = cfg.option(key).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(dir).join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    let services = Services::from_options(&cfg.options);
    let store = FileStore::new(services.shares);
    let file = format!("{folder}{name}");
    BootFile::resolve(&file, &store).ok_or_else(|| {
        // Previously the GUI saved only the rows, without a preset id.
        // Every Dorado preset includes Bootstrap and Initial. Only 1100-alto
        // supplies the Initial file used to prepare a Dolphin Alto disk.
        let preset = if cfg.model == Model::Dorado {
            let rows = boot_rows(cfg);
            for_model(cfg.model).find(|p| cfg.option("localnet.boot_preset") == Some(p.id))
                .or_else(|| for_model(cfg.model).find(|p| {
                    p.rows.lines().all(|line| rows.iter().any(|row| row == line))
                }))
                .map_or(preset, |p| p.id)
        } else {
            preset
        };
        let volume = if cfg.model == Model::Dolphin { "Cyan/D0" } else { "_CD8_/dorado" };
        io::Error::new(io::ErrorKind::NotFound, format!(
            "Missing {file}. Run this from the Dunnock source folder.\npython3 scripts/parc-mirror.py -o archive --preset {preset}\nUnder Connectivity → Pup File server, expand the download instructions for the volume list. Add archive/{volume} and check On."
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dorado_power_on_uses_the_explicit_volume_even_when_ftp_is_off() {
        let root = std::env::temp_dir().join(format!("dunnock-mirror-{}", std::process::id()));
        let cedar = root.join("Cyan/Cedar6.1");
        let dorado = root.join("_CD8_/dorado");
        let path = dorado.join("bootstrap.dm!20/Bootstrap.mb!1");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&cedar).unwrap();
        std::fs::write(cedar.join("MANIFEST.tsv"), "").unwrap();
        std::fs::write(&path, [0, 1]).unwrap();
        std::fs::write(dorado.join("MANIFEST.tsv"),
            "bootstrap.dm!20/Bootstrap.mb!1\tBinary\t2\t05-Jun-1986 22:03:18 PDT\tUNKNOWN\t2\tok\n").unwrap();
        let mut cfg = Config { model: Model::Dorado, ..Config::default() };
        crate::localnet::services::set_share_rows(&mut cfg.options, &[crate::localnet::services::ShareRow {
            on: true, server: "Cyan".into(), name: "Cedar6.1".into(), dir: cedar.display().to_string(),
        }]);
        assert!(startup_file(&cfg, "Bootstrap.mb").is_err());
        crate::localnet::services::set_share_rows(&mut cfg.options, &[crate::localnet::services::ShareRow {
            on: true, server: "_CD8_".into(), name: "dorado".into(), dir: dorado.display().to_string(),
        }]);
        assert_eq!(startup_file(&cfg, "Bootstrap.mb").unwrap(), path);
        let cedar_rows = for_model(Model::Dorado).find(|p| p.id == "1132-cedar61").unwrap().rows();
        crate::localnet::services::set_boot_rows(&mut cfg.options, &cedar_rows);
        let message = startup_file(&cfg, "Initial.mb").unwrap_err().to_string();
        assert!(message.contains("--preset 1132-cedar61"));
        assert!(message.contains("archive/_CD8_/dorado"));
        cfg.options.insert("localnet.file_share.1.on".into(), "false".into());
        let error = startup_file(&cfg, "Bootstrap.mb").unwrap_err();
        assert!(error.to_string().contains("Pup File server"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn adding_a_preset_keeps_custom_entries_and_replaces_stock_conflicts() {
        let model = Model::Dorado;
        let mut rows = vec!["pup 10 my.boot".to_string(), "pup 777 extra.boot".to_string()];
        let cedar = for_model(model).find(|p| p.id == "1132-cedar61").unwrap();
        for_model(model).find(|p| p.id == "1132-alto").unwrap().add_to(model, &mut rows);
        cedar.add_to(model, &mut rows);
        let once = rows.clone();
        cedar.add_to(model, &mut rows);
        assert_eq!(once, rows);
        assert_eq!(&rows[..2], ["pup 10 my.boot", "pup 777 extra.boot"]);
        assert_eq!(rows.iter().filter(|r| r.starts_with("pup 10 ")).count(), 1);
        assert!(rows.iter().any(|r| r.starts_with("pup 3110 [Cyan]")));
    }

    #[test]
    fn adding_volumes_preserves_existing_folders_and_disabled_rows() {
        let mut rows = vec![
            ShareRow { on: false, server: "cyan".into(), name: "cedar6.1".into(), dir: "/existing".into() },
            ShareRow { on: true, server: "Ivy".into(), name: "Notes".into(), dir: "/notes".into() },
        ];
        let before = rows.clone();
        let cedar = for_model(Model::Dorado).find(|p| p.id == "1132-cedar61").unwrap();
        cedar.add_volume_rows(&mut rows);
        cedar.add_volume_rows(&mut rows);
        assert_eq!(&rows[..2], &before);
        assert_eq!(rows.len(), 8);
        assert!(rows[2..].iter().all(|r| r.on && r.dir.is_empty()));
        let mut opts = super::super::services::Options::new();
        super::super::services::set_share_rows(&mut opts, &rows);
        assert_eq!(Services::from_options(&opts).shares.len(), 1);
    }

    #[test]
    fn download_instructions_cover_each_machines_boot_and_install_volumes() {
        for model in Model::ALL {
            for preset in for_model(model) {
                let volumes = preset.mirror_volumes();
                assert_eq!(volumes.is_empty(), preset.mirror_command().is_none());
                let folders = preset.volume_folders();
                assert!(!folders.is_empty());
                if preset.cedar_install() {
                    assert_eq!(folders.len(), volumes.len() + 1);
                    assert!(folders.iter().any(|(s, v, _)| (*s, *v) == ("Ivy", "CedarUser")));
                    assert!(preset.mirror_command().unwrap().contains("--cedar-fonts"));
                }
                assert_eq!(folders.iter().any(|(_, name, _)| *name == "Boot"), preset.own_media().next().is_some());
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
        assert_eq!(cedar.mirror_command().unwrap(),
            "python3 parc-mirror.py -o archive --preset 1132-cedar61 --cedar-fonts cyan/cedar6.1 cyan/cedarchest6.1 cyan/cedarfonts");
        assert_eq!(cedar.mirror_volumes(), [
            ("Cyan", "Cedar6.1"), ("IO", "Murray"), ("_CD8_", "dorado"),
            ("Indigo", "PupGateway"), ("Cyan", "CedarChest6.1"), ("Cyan", "CedarFonts"),
        ]);
    }

    #[test]
    fn catalogue_has_unique_valid_numbers_for_each_model() {
        for model in Model::ALL {
            // No network installation catalogue for the XGV-PC.
            assert_eq!(for_model(model).count() > 0, !model.is_viewboard(), "{model:?}");
            for preset in for_model(model) {
                let mut seen = std::collections::HashSet::new();
                for row in preset.rows() {
                    let file = BootFile::parse(&row).unwrap();
                    assert!(seen.insert((file.xns, file.number)), "{row}");
                    assert!(file.file.starts_with(['[', '<']));
                    assert!(file.number < if file.xns { 1 << 48 } else { 1 << 16 });
                }
            }
        }
    }
}
