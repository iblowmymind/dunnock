//! Startup microcode files a machine reads locally:
//! the Dorado's `Bootstrap.mb` and `Initial.mb` at power-on, and the
//! Dolphin's `InitialAltoD0.eb` when preparing an Alto disk.  They come
//! from the machine's boot folder (`dorado.boot_dir`, `dolphin.boot_dir`)
//! if one is configured and has them, else from Dunnock's bundled ROMs
//! (`roms/1132/` and `roms/1100/`).

use crate::config::Config;
use crate::machine::Model;
use std::io;
use std::path::PathBuf;

pub fn startup_file(cfg: &Config, name: &str) -> io::Result<PathBuf> {
    let (key, rom_sub) = match cfg.model {
        Model::Dolphin => ("dolphin.boot_dir", "1100"),
        _ => ("dorado.boot_dir", "1132"),
    };
    if let Some(dir) = cfg.option(key).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(dir).join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    let bundled = crate::config::rom_dir().join(rom_sub).join(name);
    if bundled.is_file() {
        return Ok(bundled);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("Missing bundled startup file {name} (expected at {}).", bundled.display()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dorado_and_dolphin_find_bundled_startup_roms() {
        let dorado = Config { model: Model::Dorado, ..Config::default() };
        assert!(startup_file(&dorado, "Bootstrap.mb").unwrap().is_file());
        assert!(startup_file(&dorado, "Initial.mb").unwrap().is_file());
        let dolphin = Config { model: Model::Dolphin, ..Config::default() };
        assert!(startup_file(&dolphin, "InitialAltoD0.eb").unwrap().is_file());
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
