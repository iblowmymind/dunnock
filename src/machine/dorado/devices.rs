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
    let dir = std::env::var_os("D1BOOTDIR").map(std::path::PathBuf::from).unwrap_or_else(|| crate::config::rom_dir().join("1132").join("boot"));
    let files = std::env::var_os("D0FTPDIR")
        .map(std::path::PathBuf::from)
        .or_else(|| cfg.options.get("dorado.file_server_dir").filter(|s| !s.is_empty()).map(Into::into));
    let host = (cfg.host_id & 0o377) as u8;
    cpu.io.push(Box::new(super::ether::Ether::with_boot_server(host, dir, files)));
    let o = |k: &str, d: &str| cfg.options.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string());
    let dc = DisplayConfig { dispm: o("dispm", "false") == "true", lf_monitor: o("monitor", "alto") == "lf" };
    cpu.io.push(Box::new(Display::with_config(dc)));
    let drive = match &cfg.hard_disk {
        Some(p) => Some(open_drive(p).map_err(|e| std::io::Error::other(format!("{}: {e}", p.display())))?),
        None => None,
    };
    let mut dc = DiskController::new();
    if let Some(d) = drive {
        dc.attach(0, d);
    }
    cpu.io.push(Box::new(dc));
    Ok(())
}

/// Open a Trident image; an Alto Diablo pack (.dsk/.bfs) is imported into a
/// T-300 image beside it (`<name>.dorado`, created on first use), as the
/// highest Alto partition (19), which AEmu boots from by default (AEm0.mc
/// 155-156, AltoDiabloDisk.mc 96), mapped the way AltoDiabloDisk.mc does.
fn open_drive(p: &Path) -> Result<DiskDrive, String> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "dsk" && ext != "bfs" && ext != "diablo" {
        return DiskDrive::load(p);
    }
    let img = p.with_extension("dorado");
    if img.exists() {
        return DiskDrive::load(&img);
    }
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    let pack = AltoPack::parse(&bytes)?;
    let mut d = DiskDrive::create(&img, DriveKind::T300)?;
    d.import_diablo(DriveKind::T300.heads() as u16, 0, &pack)?;
    d.flush()?;
    Ok(d)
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
