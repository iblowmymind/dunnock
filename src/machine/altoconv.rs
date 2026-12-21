//! Storage ▸ Convert Alto Pack: an Alto Diablo pack (a raw .dsk or a
//! CopyDisk .bfs dump) made into a disk image for a machine that runs the
//! Alto software in emulation, independent of any machine:
//!
//! - a Dorado T-300, the pack in Alto partition 19, the one AltoMesaDorado
//!   (and DoradoLispMC) boots by default (AEm0.mc 155-156);
//! - a Dorado T-80, which has only five heads (partitions 1-5): the pack in
//!   partition 5, booted by holding partition key 5;
//! - a Dolphin SA4000, the pack in Alto partition 1 with the InitialAltoD0
//!   microcode on cylinder 0 for the boot PROM.
//!
//! The Dorado's partition N is its head N - 1, mapped as AltoDiabloDisk.mc
//! maps a Diablo drive (`dorado::disk::DiskDrive::import_diablo`).

use crate::config::Config;
use crate::machine::dolphin::altopack::AltoPack;
use crate::machine::Model;
use std::path::Path;

/// A disk Convert Alto Pack makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AltoDisk {
    T300,
    T80,
    Sa4000,
}

impl AltoDisk {
    pub const ALL: [AltoDisk; 3] = [AltoDisk::T300, AltoDisk::T80, AltoDisk::Sa4000];

    /// The Storage menu's item.
    pub fn menu_label(self) -> &'static str {
        match self {
            AltoDisk::T300 => "T-300 for Dorado (Partition 19)…",
            AltoDisk::T80 => "T-80 for Dorado (Partition 5)…",
            AltoDisk::Sa4000 => "SA4000 for Dolphin…",
        }
    }

    /// The disk, as messages name it.
    pub fn name(self) -> &'static str {
        match self {
            AltoDisk::T300 => "Dorado T-300",
            AltoDisk::T80 => "Dorado T-80",
            AltoDisk::Sa4000 => "Dolphin SA4000",
        }
    }

    /// The Alto partition the pack goes in.
    pub fn partition(self) -> u16 {
        match self {
            AltoDisk::T300 => 19,
            AltoDisk::T80 => 5,
            AltoDisk::Sa4000 => 1,
        }
    }
}

/// The InitialAltoD0 microcode a Dolphin disk needs, from the first of
/// `machines` whose boot folder or file server has it.
fn initial_alto_d0(machines: &[Config]) -> Result<Vec<u8>, String> {
    let mut last = None;
    for cfg in machines {
        let as_dolphin = Config { model: Model::Dolphin, ..cfg.clone() };
        match crate::localnet::startup::startup_file(&as_dolphin, "InitialAltoD0.eb") {
            Ok(path) => return std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) => last = Some(e.to_string()),
        }
    }
    match crate::localnet::startup::startup_file(&Config { model: Model::Dolphin, ..Config::default() }, "InitialAltoD0.eb") {
        Ok(path) => std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) => Err(last.unwrap_or_else(|| e.to_string())),
    }
}

/// Make the Alto pack at `pack` into `disk` at `out`, replacing any file
/// there. `machines` are searched for the Dolphin's boot microcode.
pub fn convert(pack: &Path, disk: AltoDisk, out: &Path, machines: &[Config]) -> Result<String, String> {
    let bytes = std::fs::read(pack).map_err(|e| format!("{}: {e}", pack.display()))?;
    let alto = AltoPack::parse(&bytes).map_err(|e| format!("{}: {e}", pack.display()))?;
    match disk {
        AltoDisk::T300 | AltoDisk::T80 => {
            use crate::machine::dorado::disk::{DiskDrive, DriveKind, Format};
            let kind = if disk == AltoDisk::T300 { DriveKind::T300 } else { DriveKind::T80 };
            let mut d = DiskDrive::new(kind, Format::STANDARD);
            d.import_diablo(disk.partition(), 0, &alto)?;
            d.save(out)?;
        }
        AltoDisk::Sa4000 => {
            let initial = initial_alto_d0(machines)?;
            let d = crate::machine::dolphin::rdc::Sa4000::from_alto_pack(&alto, &initial).map_err(|e| e.to_string())?;
            d.save_as(out).map_err(|e| format!("{}: {e}", out.display()))?;
        }
    }
    Ok(format!("Converted {} to a {} (Alto partition {}): {}", file_name(pack), disk.name(), disk.partition(), file_name(out)))
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_pack(dir: &Path) -> std::path::PathBuf {
        let p = dir.join("pack.dsk");
        crate::machine::alto::disk::new_disk("diablo31", &p).unwrap();
        p
    }

    #[test]
    fn dorado_packs_go_in_their_partitions() {
        let dir = std::env::temp_dir().join(format!("dunnock-altoconv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pack = blank_pack(&dir);
        for disk in [AltoDisk::T300, AltoDisk::T80] {
            let out = dir.join(format!("{disk:?}.img"));
            convert(&pack, disk, &out, &[]).unwrap();
            let d = crate::machine::dorado::disk::DiskDrive::load(&out).unwrap();
            assert!(!d.diablo_partition_empty(disk.partition()), "{disk:?}");
            for other in 1..=d.heads as u16 {
                if other != disk.partition() {
                    assert!(d.diablo_partition_empty(other), "{disk:?} partition {other}");
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn dolphin_conversion_uses_bundled_initial_microcode() {
        let dir = std::env::temp_dir().join(format!("dunnock-altoconv-d0-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pack = blank_pack(&dir);
        let out = dir.join("d0.img");
        let msg = convert(&pack, AltoDisk::Sa4000, &out, &[]).unwrap();
        assert!(msg.contains("Dolphin SA4000"), "{msg}");
        assert!(out.is_file());
        let _ = std::fs::remove_dir_all(dir);
    }
}
