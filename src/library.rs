//! The machine library: every machine the manager knows, one folder each.
//!
//! ```text
//! dunnock/                     (data folder, see `data_dir`)
//!   gui.cfg                    manager preferences: order, selection
//!   machines/
//!     my-star/
//!       my-star.cfg            the machine's configuration
//!       disks/                 disks made for it by Settings or New Machine
//! ```
//!
//! Paths inside a machine's folder are saved relative to its configuration
//! file, so the folder can be moved or copied whole. Disks elsewhere are
//! used where they are.

use crate::config::Config;
use crate::machine::Model;
use std::io;
use std::path::{Path, PathBuf};

/// The data folder: `DUNNOCK_DATA_DIR` if set; otherwise
/// `~/Library/Application Support/dunnock` on macOS, the folder holding
/// `dunnock.exe` on Windows (portable), and `$XDG_DATA_HOME/dunnock` or
/// `~/.local/share/dunnock` elsewhere.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DUNNOCK_DATA_DIR") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        if let Some(h) = home {
            return h.join("Library/Application Support/dunnock");
        }
    } else if cfg!(windows) {
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
            return dir;
        }
    } else if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("dunnock");
    } else if let Some(h) = home {
        return h.join(".local/share/dunnock");
    }
    PathBuf::from("dunnock-data")
}

/// One machine of the library.
#[derive(Clone, Debug)]
pub struct Profile {
    /// The folder's name, unique in the library.
    pub id: String,
    /// Its configuration (`config.path` is the file).
    pub config: Config,
}

impl Profile {
    pub fn folder(&self) -> PathBuf {
        self.config.dir().unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        self.config.save(None)
    }
}

pub struct Library {
    pub root: PathBuf,
    pub profiles: Vec<Profile>,
    /// Problems met reading the library (a file that does not parse).
    pub warnings: Vec<String>,
    /// The id selected in the manager when it was last closed.
    pub selected: Option<String>,
    /// Last normal (windowed) size for each freely resized machine, in points.
    pub window_sizes: std::collections::BTreeMap<String, [f32; 2]>,
}

/// A folder name from a machine name: lower case letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "machine".into() } else { s }
}

impl Library {
    pub fn machines_dir(&self) -> PathBuf {
        self.root.join("machines")
    }

    fn prefs_path(&self) -> PathBuf {
        self.root.join("gui.cfg")
    }

    /// Read the library at `root` (missing folders are an empty library).
    pub fn open(root: &Path) -> Library {
        let mut lib = Library { root: root.to_path_buf(), profiles: Vec::new(), warnings: Vec::new(), selected: None, window_sizes: Default::default() };
        let mut order: Vec<String> = Vec::new();
        if let Ok(t) = std::fs::read_to_string(lib.prefs_path()) {
            for line in t.lines() {
                let Some((k, v)) = line.split_once('=') else { continue };
                match k.trim() {
                    "order" => order = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
                    "selected" => lib.selected = Some(v.trim().to_string()).filter(|s| !s.is_empty()),
                    key if key.starts_with("size.") => {
                        if let Some((w, h)) = v.trim().split_once(',') {
                            if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                                if w.is_finite() && h.is_finite() && w > 0. && h > 0. {
                                    lib.window_sizes.insert(key[5..].into(), [w, h]);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut found = Vec::new();
        if let Ok(rd) = std::fs::read_dir(lib.machines_dir()) {
            for e in rd.flatten() {
                let id = e.file_name().to_string_lossy().into_owned();
                let file = e.path().join(format!("{id}.cfg"));
                if !file.is_file() {
                    continue;
                }
                let (config, warnings) = Config::load(&file);
                lib.warnings.extend(warnings);
                found.push(Profile { id, config });
            }
        }
        // Pup servers set up before the local network services move to them.
        for p in &mut found {
            if crate::localnet::services::migrate(&mut p.config) {
                if let Err(e) = p.save() {
                    lib.warnings.push(format!("{}: {e}", p.id));
                }
            }
        }
        // The saved order first, then the rest by name.
        found.sort_by(|a, b| {
            let pos = |p: &Profile| order.iter().position(|o| *o == p.id).unwrap_or(usize::MAX);
            pos(a).cmp(&pos(b)).then_with(|| a.config.display_name().to_lowercase().cmp(&b.config.display_name().to_lowercase()))
        });
        lib.profiles = found;
        lib
    }

    /// Save the manager's preferences (order and selection).
    pub fn save_prefs(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let order: Vec<&str> = self.profiles.iter().map(|p| p.id.as_str()).collect();
        let mut text = format!("# Dunnock manager\n[gui]\norder = {}\nselected = {}\n", order.join(","), self.selected.as_deref().unwrap_or(""));
        for (id, [width, height]) in &self.window_sizes {
            text.push_str(&format!("size.{id} = {width},{height}\n"));
        }
        crate::host::media::write_atomic(&self.prefs_path(), text.as_bytes())
    }

    fn unique_id(&self, name: &str) -> String {
        let base = slug(name);
        let taken = |id: &str| self.profiles.iter().any(|p| p.id == id) || self.machines_dir().join(id).exists();
        if !taken(&base) {
            return base;
        }
        (2..).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap()
    }

    /// Add a machine made from `config` (its name and settings), in a new
    /// folder; returns its index.
    pub fn create(&mut self, mut config: Config) -> io::Result<usize> {
        if config.name.trim().is_empty() {
            config.name = config.model_label().to_string();
        }
        let id = self.unique_id(&config.name);
        let dir = self.machines_dir().join(&id);
        std::fs::create_dir_all(dir.join("disks"))?;
        config.path = Some(dir.join(format!("{id}.cfg")));
        config.start = false;
        let p = Profile { id, config };
        if let Err(e) = p.save() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        self.profiles.push(p);
        let _ = self.save_prefs();
        Ok(self.profiles.len() - 1)
    }

    /// Add a machine from a configuration file elsewhere (an older
    /// `dunnock.cfg`): its settings are copied, its disks used where they are.
    pub fn import(&mut self, file: &Path) -> Result<usize, String> {
        let (mut config, warnings) = Config::load(file);
        if !file.is_file() {
            return Err(format!("{} does not exist", file.display()));
        }
        if let Some(w) = warnings.first() {
            return Err(w.clone());
        }
        // Make every path absolute before the configuration moves.
        for p in config.paths_mut() {
            *p = std::path::absolute(&*p).unwrap_or_else(|_| p.clone());
        }
        if config.name.trim().is_empty() {
            config.name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| s != "dunnock").unwrap_or_else(|| config.model_label().to_string());
        }
        self.create(config).map_err(|e| e.to_string())
    }

    /// Delete machine `index` and its folder, with everything in it.
    /// If the folder cannot be deleted the machine stays in the list: it
    /// is still there on disk and would be back at the next start.
    pub fn remove(&mut self, index: usize) -> io::Result<()> {
        let dir = self.profiles[index].folder();
        // Only ever a folder of the library.
        if dir.parent() == Some(self.machines_dir().as_path()) && dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        let p = self.profiles.remove(index);
        self.window_sizes.remove(&p.id);
        let _ = self.save_prefs();
        Ok(())
    }

    /// Move machine `from` to position `to` in the list.
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from < self.profiles.len() && to < self.profiles.len() {
            let p = self.profiles.remove(from);
            self.profiles.insert(to, p);
            let _ = self.save_prefs();
        }
    }

    /// A new machine's default settings for `model`.
    pub fn template(model: Model, name: &str) -> Config {
        let mut c = Config { model, name: name.to_string(), ..Config::default() };
        // A random locally administered host ID keeps machines on one
        // network apart (Xerox's own block, 00:00:AA, as Darkstar uses).
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x2345);
        c.host_id = 0x0000_aa00_0000 | (seed ^ (seed >> 24)) & 0xff_ffff;
        if model == Model::Duke {
            c.daybreak.set("memory", "3.7").ok();
        }
        c
    }

    /// The folder new disks for machine `index` go in.
    pub fn disk_dir(&self, index: usize) -> PathBuf {
        self.profiles[index].folder().join("disks")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dunnock-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("My Star 8010!"), "my-star-8010");
        assert_eq!(slug("  "), "machine");
        assert_eq!(slug("Dorado (CSL)"), "dorado-csl");
    }

    #[test]
    fn machines_are_created_listed_and_removed() {
        let root = temp("crud");
        let mut lib = Library::open(&root);
        assert!(lib.profiles.is_empty());
        let a = lib.create(Library::template(Model::Daybreak, "Desk")).unwrap();
        let b = lib.create(Library::template(Model::Dandelion, "Desk")).unwrap();
        assert_eq!(lib.profiles[a].id, "desk");
        assert_eq!(lib.profiles[b].id, "desk-2");
        lib.reorder(1, 0);
        lib.selected = Some("desk".into());
        lib.window_sizes.insert("desk".into(), [880., 600.]);
        lib.save_prefs().unwrap();
        let again = Library::open(&root);
        assert!(again.warnings.is_empty(), "{:?}", again.warnings);
        assert_eq!(again.profiles.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["desk-2", "desk"]);
        assert_eq!(again.profiles[0].config.model, Model::Dandelion);
        assert_eq!(again.selected.as_deref(), Some("desk"));
        assert_eq!(again.window_sizes["desk"], [880., 600.]);
        let mut lib = again;
        let dir = lib.profiles[0].folder();
        lib.remove(0).unwrap();
        assert!(!dir.exists());
        assert_eq!(Library::open(&root).profiles.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_machine_folder_can_be_moved() {
        let root = temp("move");
        let mut lib = Library::open(&root);
        let i = lib.create(Library::template(Model::Daybreak, "Mover")).unwrap();
        let disk = lib.disk_dir(i).join("a.rd");
        std::fs::write(&disk, b"x").unwrap();
        lib.profiles[i].config.hard_disk = Some(disk);
        lib.profiles[i].config.options.insert("dolphin.x".into(), "1".into());
        lib.profiles[i].save().unwrap();
        let text = std::fs::read_to_string(lib.profiles[i].config.path.as_ref().unwrap()).unwrap();
        assert!(text.contains("rigid = disks/a.rd") || text.contains("rigid = disks\\a.rd"), "{text}");
        assert!(text.contains("[dolphin]\nx = 1"), "{text}");
        let moved = temp("moved");
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::rename(root.join("machines"), moved.join("machines")).unwrap();
        let lib = Library::open(&moved);
        let hd = lib.profiles[0].config.hard_disk.clone().unwrap();
        assert!(hd.starts_with(&moved) && hd.is_file(), "{}", hd.display());
        assert_eq!(lib.profiles[0].config.name, "Mover");
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(moved);
    }

    #[test]
    fn an_old_configuration_is_imported_with_its_disks_where_they_are() {
        let root = temp("import");
        std::fs::create_dir_all(&root).unwrap();
        let old = root.join("star.cfg");
        let disk = root.join("star.rd");
        std::fs::write(&disk, b"x").unwrap();
        std::fs::write(&old, "[system]\ntype = 8010\nmemory = 384\n[disks]\nrigid = star.rd\n").unwrap();
        let mut lib = Library::open(&root.join("lib"));
        let i = lib.import(&old).unwrap();
        let p = &lib.profiles[i];
        assert_eq!(p.config.name, "star");
        assert_eq!(p.config.memory_kw, 384);
        assert_eq!(p.config.hard_disk.as_deref().map(|d| d.canonicalize().unwrap()), Some(disk.canonicalize().unwrap()));
        let _ = std::fs::remove_dir_all(root);
    }
}
