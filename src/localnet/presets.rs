//! Boot files numbered as in Portola's BootDirectory and BootFileNumbers.
//! The mirror tool reads the same catalogue. Only explicit file shares
//! reach FTP. Other volumes of a mirror supply boot media locally.
use super::services::{Options, Services};
use super::store::{FileStore, Share};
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
    #[cfg(feature = "gui")]
    pub fn requires_own_media_only(&self) -> bool {
        self.rows.lines().all(|row| row.contains(" <Boot>"))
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

fn mirror_roots<'a>(o: &Options, shares: &'a [Share]) -> impl Iterator<Item = PathBuf> + 'a {
    let explicit = o.get("localnet.archive_dir").filter(|s| !s.is_empty()).map(PathBuf::from);
    // A volume selected under <mirror>/<server>/<volume> also identifies
    // the mirror. Only look for known dependencies with a manifest.
    explicit.into_iter().chain(shares.iter().filter_map(|sh| {
        sh.dir.join("MANIFEST.tsv").is_file().then_some(sh.dir.parent()?.parent()?.to_owned())
    }))
}

pub(super) fn boot_shares(o: &Options, shares: &[Share]) -> Vec<Share> {
    let mut volumes = shares.to_vec();
    for root in mirror_roots(o, shares) {
        for (server, volume) in [
            ("_CD8_", "dorado"), ("_CD8_", "portola"), ("Indigo", "PupGateway"),
            ("Indigo", "daybreak"), ("IO", "Murray"), ("Cyan", "D0"),
            ("Cyan", "Cedar6.1"), ("eris", "Lisp"),
        ] {
            if volumes.iter().any(|v| v.server.eq_ignore_ascii_case(server) && v.volume.eq_ignore_ascii_case(volume)) {
                continue;
            }
            let dir = root.join(server).join(volume);
            if dir.join("MANIFEST.tsv").is_file() {
                volumes.push(Share { server: server.into(), volume: volume.into(), dir });
            }
        }
    }
    volumes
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
    let store = FileStore::new(services.boot_shares);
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
        let root = mirror_roots(&cfg.options, &services.shares).next();
        let (output, hint) = match root {
            Some(path) => {
                let escaped = if cfg!(windows) {
                    path.to_string_lossy().replace('\'', "''")
                } else {
                    path.to_string_lossy().replace('\'', "'\\''")
                };
                (format!("'{escaped}'"), "Then start the machine again.")
            }
            None => ("archive".into(), "Then choose the archive folder under System → PARC archive."),
        };
        io::Error::new(io::ErrorKind::NotFound, format!(
            "Missing {file}. Run this from the Dunnock source folder.\npython3 scripts/parc-mirror.py -o {output} --preset {preset}\n{hint}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dorado_power_on_finds_sibling_volume_without_system_root_or_ftp() {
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
        assert_eq!(startup_file(&cfg, "Bootstrap.mb").unwrap(), path);
        assert_eq!(Services::from_options(&cfg.options).shares.len(), 1);
        let cedar_rows = for_model(Model::Dorado).find(|p| p.id == "1132-cedar61").unwrap().rows();
        crate::localnet::services::set_boot_rows(&mut cfg.options, &cedar_rows);
        let message = startup_file(&cfg, "Initial.mb").unwrap_err().to_string();
        assert!(message.contains("--preset 1132-cedar61"));
        assert!(message.contains(root.to_str().unwrap()));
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
    fn catalogue_has_unique_valid_numbers_for_each_model() {
        for model in Model::ALL {
            assert!(for_model(model).count() > 0);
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
