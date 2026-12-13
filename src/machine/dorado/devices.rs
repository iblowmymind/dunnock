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
        .unwrap_or_else(|| crate::config::rom_dir().join("1132/boot"));
    let (boot, files) = crate::machine::dolphin::ether3::servers_from_config(cfg);
    let host = (cfg.host_id & 0o377) as u8;
    let mut server = crate::machine::dolphin::ether3::BootServer::configured(1, dir, boot, files);
    if boot {
        server.configure_boot_files(cfg);
    }
    cpu.io.push(Box::new(super::ether::Ether::with_server(host, server)));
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
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if !matches!(ext.as_str(), "dsk" | "bfs" | "diablo" | "disk") {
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
