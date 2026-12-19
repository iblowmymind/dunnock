//! Glue between the Dorado machine and its I/O devices: which devices are
//! attached, and front-end access (framebuffer, keyboard, mouse, disks).

use std::path::Path;

use super::cpu::Cpu;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use super::disk::{DiskController, DiskDrive};
use super::display::{Display, DisplayConfig};
use crate::video::Framebuffer;

/// The node on the Ethernet's wire as `cfg` sets it.
fn network_node(cfg: &Config) -> Box<dyn crate::machine::dolphin::ether3::Ether3Node> {
    // D1BOOTDIR: boot-server files from there instead (debugging aid).
    let dir = cfg.option("dorado.boot_dir").filter(|s| !s.is_empty()).map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("D1BOOTDIR").map(Into::into))
        .unwrap_or_default();
    crate::machine::dolphin::ether3::node_for(cfg, dir)
}

/// Plug the Ethernet into the wire `new` sets, if it differs from `old`'s.
pub fn reconnect(cpu: &mut Cpu, old: &Config, new: &Config) {
    if !old.network_differs(new) {
        return;
    }
    for d in cpu.io.iter_mut() {
        if let Some(e) = d.as_any().downcast_mut::<super::ether::Ether>() {
            e.set_node(Box::new(crate::machine::alto::ether::SilentWire));
            e.set_node(network_node(new));
        }
    }
}

pub fn attach(cpu: &mut Cpu, cfg: &Config) -> std::io::Result<()> {
    let host = crate::machine::dolphin::ether3::machine_host(cfg);
    cpu.io.push(Box::new(super::ether::Ether::new(host, network_node(cfg))));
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

/// Open a Trident image. (Alto packs are made into one with Storage ▸
/// Convert Alto Pack; see `crate::machine::altoconv`.)
fn open_drive(p: &Path, _cfg: &Config) -> Result<DiskDrive, String> {
    DiskDrive::load(p)
}

pub fn display(cpu: &mut Cpu) -> Option<&mut Display> {
    cpu.io.iter_mut().find_map(|d| d.as_any().downcast_mut::<Display>())
}

/// Copy the display's pictures into `fb` (the terminal) and `colour` (the
/// colour monitor, with DispM) where a new field was drawn.
pub fn copy_framebuffer(cpu: &mut Cpu, fb: &mut Framebuffer, colour: &mut Option<Framebuffer>) {
    if let Some(d) = display(cpu) {
        copy_picture(d.framebuffer(), fb);
        match (d.colour_framebuffer(), colour.as_mut()) {
            (Some(src), Some(dst)) => copy_picture(src, dst),
            (Some(src), None) => {
                let mut fb = Framebuffer::new(src.width, src.height);
                copy_picture(src, &mut fb);
                *colour = Some(fb);
            }
            (None, _) => *colour = None,
        }
    }
}

fn copy_picture(src: &Framebuffer, fb: &mut Framebuffer) {
    if src.frames != fb.frames || src.width != fb.width || src.height != fb.height {
        fb.width = src.width;
        fb.height = src.height;
        fb.pixels.clear();
        fb.pixels.extend_from_slice(&src.pixels);
        fb.frames = src.frames;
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

pub fn flush(cpu: &mut Cpu) -> Result<(), String> {
    let mut unsaved = crate::machine::Failures::default();
    for d in cpu.io.iter_mut() {
        if let Some(c) = d.as_any().downcast_mut::<DiskController>() {
            unsaved.check("disk", c.flush());
        }
    }
    unsaved.finish()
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
        super::super::disk::new_disk("t80", &p).unwrap();
        assert!(super::super::disk::is_image(&p));
        let cfg = Config { model: crate::machine::Model::Dorado, ..Config::default() };
        assert!(open_drive(&p, &cfg).is_ok());
        assert!(!p.with_extension("dorado").exists(), "not imported as an Alto pack");
        let _ = std::fs::remove_dir_all(dir);
    }
}
