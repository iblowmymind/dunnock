//! Glue between the Dorado machine and its I/O devices: which devices are
//! attached, and front-end access (framebuffer, keyboard, mouse, disks).

use std::path::Path;

use super::cpu::Cpu;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use super::disk::{DiskController, DiskDrive, DriveKind};
use super::display::{Display, DisplayConfig};
use crate::machine::dolphin::altopack::AltoPack;
use crate::video::Framebuffer;

pub fn attach(cpu: &mut Cpu, cfg: &Config) -> std::io::Result<()> {
    // D1BOOTDIR: boot-server files from there instead (debugging aid).
    let dir = cfg.option("dorado.boot_dir").filter(|s| !s.is_empty()).map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("D1BOOTDIR").map(Into::into))
        .unwrap_or_default();
    use crate::machine::dolphin::ether3::{machine_host, node_for};
    cpu.io.push(Box::new(super::ether::Ether::new(machine_host(cfg), node_for(cfg, dir))));
    let o = |k: &str, d: &str| cfg.options.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string());
    let dc = DisplayConfig { dispm: o("dispm", "false") == "true", lf_monitor: o("monitor", "alto") == "lf" };
    cpu.io.push(Box::new(Display::with_config(dc)));
    let drive = match &cfg.hard_disk {
        Some(p) => Some(open_drive(p, cfg).map_err(|e| std::io::Error::other(format!("{}: {e}", p.display())))?),
        None => None,
    };
    let mut dc = DiskController::new();
    if let Some(d) = drive {
        dc.attach(0, d);
    }
    cpu.io.push(Box::new(dc));
    Ok(())
}

/// Open a Trident image; an Alto Diablo pack (.dsk/.bfs) is copied into a
/// T-300 image beside it (`<name>.dorado`, created on first use) as Alto
/// partition `partition` (dorado.alto_partition, default 19), mapped the
/// way AltoDiabloDisk.mc does, as CopyDisk onto that partition would.
/// AltoMesaDorado boots partition 19 by default (AEm0.mc 155-156,
/// AltoDiabloDisk.mc 96); the 1981 DSemu in SmalltalkDorado.eb knows only
/// partitions 1-5 and boots 5 unless a digit key picks another.  An image
/// made earlier gets the pack copied into a newly chosen partition if that
/// partition is still empty; nothing already on the disk is overwritten.
fn open_drive(p: &Path, cfg: &Config) -> Result<DiskDrive, String> {
    // A Dorado image is opened as itself, even named .dsk (as New Disk
    // names every disk); other .dsk/.bfs files are Alto packs to import.
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if super::disk::is_image(p) || !matches!(ext.as_str(), "dsk" | "bfs" | "diablo" | "disk") {
        return DiskDrive::load(p);
    }
    let img = p.with_extension("dorado");
    let top = DriveKind::T300.heads() as u16;
    let env_part = std::env::var("D1ALTOPART").ok();
    let selection = env_part.as_deref().or_else(|| cfg.option("dorado.alto_partition")).unwrap_or("19").trim();
    let partitions = if selection == "all" {
        1..=top
    } else {
        let n = selection.parse::<u16>().ok().filter(|n| (1..=top).contains(n)).ok_or("invalid Dorado Alto partition")?;
        n..=n
    };
    // Only the legacy harness requests a rebuild on every run. Settings
    // describe the initial import and must preserve the guest's changes.
    let rebuild = ["D1ALTODEL", "D1ALTOADD", "D1ALTOVMEM", "D1ALTOLS", "D1ALTODISKS", "D1ALTOPART"].iter().any(|v| std::env::var_os(v).is_some());
    let existing = img.try_exists().map_err(|e| e.to_string())?;
    let mut disk = if existing && !rebuild {
        DiskDrive::load(&img)?
    } else {
        DiskDrive::new(DriveKind::T300, super::disk::Format::STANDARD)
    };
    if *partitions.end() as usize > disk.heads {
        return Err(format!("{} has only {} heads", img.display(), disk.heads));
    }
    let empty: Vec<_> = partitions.filter(|&n| disk.diablo_partition_empty(n)).collect();
    if !empty.is_empty() {
        let pack = AltoPack::prepare(p, cfg, "dorado")?;
        for n in empty {
            disk.import_diablo(n, 0, &pack)?;
        }
        if existing && !rebuild {
            disk.flush()?;
        } else {
            disk.save_import(&img, rebuild)?;
        }
    }
    Ok(disk)
}

pub fn display(cpu: &mut Cpu) -> Option<&mut Display> {
    cpu.io.iter_mut().find_map(|d| d.as_any().downcast_mut::<Display>())
}

/// Copy the display's picture into `fb` if a new field was drawn.
pub fn copy_framebuffer(cpu: &mut Cpu, fb: &mut Framebuffer) {
    if let Some(d) = display(cpu) {
        let src = d.framebuffer();
        if src.frames != fb.frames || src.width != fb.width || src.height != fb.height {
            fb.width = src.width;
            fb.height = src.height;
            fb.pixels.clear();
            fb.pixels.extend_from_slice(&src.pixels);
            fb.frames = src.frames;
        }
    }
}

pub fn key(cpu: &mut Cpu, key: Key, down: bool) {
    if let Some(d) = display(cpu) {
        d.key(key, down);
    }
    cpu.poke_io();
}

pub fn mouse_move(cpu: &mut Cpu, dx: i32, dy: i32) {
    if let Some(d) = display(cpu) {
        d.mouse_move(dx, dy);
    }
}

pub fn mouse_button(cpu: &mut Cpu, b: MouseButton, down: bool) {
    if let Some(d) = display(cpu) {
        d.mouse_button(b, down);
    }
}

pub fn flush(cpu: &mut Cpu) {
    for d in cpu.io.iter_mut() {
        if let Some(c) = d.as_any().downcast_mut::<DiskController>() {
            if let Err(e) = c.flush() {
                eprintln!("dorado: saving disk: {e}");
            }
        }
    }
}

pub fn key_label(key: Key) -> Option<&'static str> {
    super::display::key_label(key)
}

pub fn disk_types() -> Vec<(&'static str, String)> {
    super::disk::disk_types()
}

pub fn new_disk(kind: &str, path: &Path) -> Result<String, String> {
    super::disk::new_disk(kind, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// New Disk names every disk diskN.dsk: a Dorado image so named opens
    /// as itself, not as an Alto pack to import.
    #[test]
    fn a_dorado_image_named_dsk_opens_as_itself() {
        let dir = std::env::temp_dir().join(format!("dunnock-d1dsk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("disk0.dsk");
        new_disk("t80", &p).unwrap();
        assert!(super::super::disk::is_image(&p));
        let cfg = Config { model: crate::machine::Model::Dorado, ..Config::default() };
        assert!(open_drive(&p, &cfg).is_ok());
        assert!(!p.with_extension("dorado").exists(), "not imported as an Alto pack");
        let _ = std::fs::remove_dir_all(dir);
    }
}
