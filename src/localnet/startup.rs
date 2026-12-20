//! The files a machine reads at power-on from its network's file servers:
//! the Dorado's Bootstrap and Initial microcode, and the Dolphin's
//! InitialAltoD0 for preparing an Alto disk.  They come from the machine's
//! boot folder (`dorado.boot_dir`, `dolphin.boot_dir`) if it has them, else
//! from the file drawers of the Drongo prefix the machine uses, by their
//! names on the PARC servers.

use super::store::FileStore;
use super::BootFile;
use crate::config::Config;
use crate::machine::Model;
use std::io;
use std::path::PathBuf;

pub fn startup_file(cfg: &Config, name: &str) -> io::Result<PathBuf> {
    let (key, server, volume, folder, preset) = match cfg.model {
        Model::Dolphin => ("dolphin.boot_dir", "Cyan", "D0", "Klamath>", "1100-alto"),
        _ => ("dorado.boot_dir", "_CD8_", "dorado", "bootstrap.dm!20>", "1132-alto"),
    };
    if let Some(dir) = cfg.option(key).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(dir).join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    let file = format!("[{server}]<{volume}>{folder}{name}");
    let fs = super::run::prefix_for(cfg).join("fs");
    // A prefix not made yet has no drawers; looking must not make one.
    let shares = match fs.is_dir() {
        true => drongo::volumes::Volumes::open(&fs).map(|v| v.shares()).unwrap_or_default(),
        false => Vec::new(),
    };
    BootFile::resolve(&file, &FileStore::new(shares)).ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, format!(
            "Missing {file}. Get it from the Dunnock source folder with\n\
             python3 crates/drongo/scripts/parc-mirror.py -o archive --preset {preset}\n\
             then, in Connectivity → Open Drongo Manager, serve it from its Console with Add Host File Drawer: \
             volume {server}, file drawer {volume}, host folder archive/{server}/{volume}."
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NetInterface;

    #[test]
    fn dorado_power_on_finds_its_microcode_in_the_prefixs_file_drawers() {
        let prefix = crate::localnet::run::test_prefix("startup");
        let mut cfg = Config { model: Model::Dorado, net_interface: NetInterface::Local, ..Config::default() };
        cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
        let error = startup_file(&cfg, "Bootstrap.mb").unwrap_err().to_string();
        assert!(error.contains("--preset 1132-alto") && error.contains("Add Host File Drawer"), "{error}");

        let volumes = drongo::volumes::Volumes::open(&prefix.join("fs")).unwrap();
        volumes.create("_CD8_").unwrap();
        volumes.set_state("_CD8_", drongo::volumes::State::Online).unwrap();
        volumes.add_drawer("_CD8_", "dorado", "Dunnock", 0).unwrap();
        let dorado = volumes.drawer_dir("_CD8_", "dorado");
        let path = dorado.join("bootstrap.dm!20/Bootstrap.mb!1");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0, 1]).unwrap();
        std::fs::write(dorado.join("MANIFEST.tsv"),
            "bootstrap.dm!20/Bootstrap.mb!1\tBinary\t2\t05-Jun-1986 22:03:18 PDT\tUNKNOWN\t2\tok\n").unwrap();
        assert_eq!(startup_file(&cfg, "Bootstrap.mb").unwrap(), path);
        let _ = std::fs::remove_dir_all(prefix);
    }

    #[test]
    fn a_boot_folder_with_the_file_comes_first() {
        let dir = std::env::temp_dir().join(format!("dunnock-bootdir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("InitialAltoD0.eb"), [1]).unwrap();
        let mut cfg = Config { model: Model::Dolphin, ..Config::default() };
        cfg.options.insert("dolphin.boot_dir".into(), dir.display().to_string());
        assert_eq!(startup_file(&cfg, "InitialAltoD0.eb").unwrap(), dir.join("InitialAltoD0.eb"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
