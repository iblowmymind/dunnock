//! The drives with removable packs that the Storage menu lists.

use super::file_name;
use crate::config::Config;
use crate::machine::{self, Model};
use std::path::{Path, PathBuf};

/// Drives with removable packs listed in the Storage menu: an Alto's
/// beyond the Diablo in unit 0, and the Trident drives on an 8010's
/// large-disk controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackDrive {
    Diablo1,
    /// An Alto Trident (`alto.tridentN`).
    Trident(usize),
    /// A Trident on the 8010's large-disk controller (`[disks] tridentN`).
    DlionTrident(usize),
}

/// A Storage menu row: the drive, the file name of its pack, if one is
/// in, and the drive's kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackRow {
    pub drive: PackDrive,
    pub image: Option<String>,
    pub kind: &'static str,
}

impl PackRow {
    pub(crate) fn text(&self) -> String {
        format!("    {}: {} ({})", self.drive.unit(), self.image.as_deref().unwrap_or("No pack"), self.kind)
    }
}

impl PackDrive {
    /// The machine's drive slots.  Alto: Diablo drive 1 is part of the
    /// machine; a Trident is present for its configuration key, with an
    /// empty value meaning its pack is out.  8010: with the large-disk
    /// controller, its four Trident units.
    pub(crate) fn configured(cfg: &Config) -> Vec<PackDrive> {
        match cfg.model {
            Model::Alto => {
                let mut drives = vec![PackDrive::Diablo1];
                for unit in 0..machine::alto::trident::MAX_DRIVES {
                    if cfg.options.contains_key(&format!("alto.trident{unit}")) {
                        drives.push(PackDrive::Trident(unit));
                    }
                }
                drives
            }
            Model::Dandelion if cfg.trident_controller => (0..crate::config::TRIDENT_UNITS).map(PackDrive::DlionTrident).collect(),
            _ => Vec::new(),
        }
    }

    /// The pack in the drive, if one is in.
    pub(crate) fn image(self, cfg: &Config) -> Option<PathBuf> {
        match self {
            PackDrive::Diablo1 => cfg.option("alto.disk1").filter(|path| !path.is_empty()).map(PathBuf::from),
            PackDrive::Trident(unit) => cfg.option(&format!("alto.trident{unit}")).filter(|path| !path.is_empty()).map(PathBuf::from),
            PackDrive::DlionTrident(unit) => cfg.trident_disks[unit].clone(),
        }
    }

    /// Put a pack in the drive, or take it out (None).
    pub(crate) fn set(self, cfg: &mut Config, pack: Option<PathBuf>) {
        let text = || pack.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        match self {
            PackDrive::Diablo1 => {
                cfg.options.insert("alto.disk1".into(), text());
            }
            PackDrive::Trident(unit) => {
                cfg.options.insert(format!("alto.trident{unit}"), text());
            }
            PackDrive::DlionTrident(unit) => cfg.trident_disks[unit] = pack,
        }
    }

    /// Why `path` cannot go in this drive, if it cannot.
    pub(crate) fn refuse(self, path: &Path) -> Option<String> {
        match self {
            PackDrive::DlionTrident(_) if !machine::dandelion::trident::is_trident_image(path) => {
                Some(format!("{} is not a Trident pack. Make one with New Disk (T-80 or T-300).", file_name(path)))
            }
            _ => None,
        }
    }

    /// The configured drives as menu rows.
    pub(crate) fn menu_rows(cfg: &Config) -> Vec<PackRow> {
        Self::configured(cfg)
            .into_iter()
            .map(|drive| {
                let path = drive.image(cfg);
                let kind = match drive {
                    PackDrive::Diablo1 => "Diablo",
                    PackDrive::Trident(_) => "Trident",
                    PackDrive::DlionTrident(_) => match path.as_deref().and_then(trident_type) {
                        Some(machine::dandelion::trident::TridentType::T80) => "T-80",
                        Some(machine::dandelion::trident::TridentType::T300) => "T-300",
                        None => "Trident",
                    },
                };
                PackRow { drive, image: path.as_deref().map(file_name), kind }
            })
            .collect()
    }

    pub(crate) fn label(self) -> String {
        match self {
            PackDrive::Diablo1 => "Diablo 1".into(),
            PackDrive::Trident(unit) | PackDrive::DlionTrident(unit) => format!("Trident {unit}"),
        }
    }

    fn unit(self) -> usize {
        match self {
            PackDrive::Diablo1 => 1,
            PackDrive::Trident(unit) | PackDrive::DlionTrident(unit) => unit,
        }
    }
}

/// The type of the Trident pack at `path`, remembered: the menus ask
/// every frame.
pub(crate) fn trident_type(path: &Path) -> Option<machine::dandelion::trident::TridentType> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    static KNOWN: Mutex<Option<HashMap<PathBuf, machine::dandelion::trident::TridentType>>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let known = known.get_or_insert_with(HashMap::new);
    if let Some(&t) = known.get(path) {
        return Some(t);
    }
    let t = machine::dandelion::trident::image_type(path)?;
    known.insert(path.to_path_buf(), t);
    Some(t)
}
