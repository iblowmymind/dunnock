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
    let (boot, files) = crate::machine::dolphin::ether3::servers_from_config(cfg, "dorado");
    let host = (cfg.host_id & 0o377) as u8;
    cpu.io.push(Box::new(super::ether::Ether::with_servers(host, dir, boot, files)));
    let o = |k: &str, d: &str| cfg.options.get(&format!("dorado.{k}")).cloned().unwrap_or_else(|| d.to_string());
    let dc = DisplayConfig { dispm: o("dispm", "false") == "true", lf_monitor: o("monitor", "alto") == "lf" };
    cpu.io.push(Box::new(Display::with_config(dc)));
    let drive = match &cfg.hard_disk {
        Some(p) => Some(open_drive(p, o("alto_partition", "19").trim().parse().unwrap_or(19)).map_err(|e| std::io::Error::other(format!("{}: {e}", p.display())))?),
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
fn open_drive(p: &Path, partition: u16) -> Result<DiskDrive, String> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "dsk" && ext != "bfs" && ext != "diablo" {
        return DiskDrive::load(p);
    }
    let img = p.with_extension("dorado");
    let top = DriveKind::T300.heads() as u16;
    let partition = partition.clamp(1, top);
    let edits = ["D1ALTODEL", "D1ALTOADD", "D1ALTOVMEM", "D1ALTOLS", "D1ALTODISKS", "D1ALTOPART"].iter().any(|v| std::env::var_os(v).is_some());
    let read_pack = || -> Result<AltoPack, String> {
        let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
        AltoPack::parse(&bytes)
    };
    if img.exists() && !edits {
        let mut d = DiskDrive::load(&img)?;
        if d.get_diablo_page(partition, 0, (0, 0, 0)).iter().all(|&w| w == 0) {
            d.import_diablo(partition, 0, &read_pack()?)?;
            d.flush()?;
        }
        return Ok(d);
    }
    let mut pack = read_pack()?;
    edit_pack(&mut pack)?;
    let mut d = DiskDrive::create(&img, DriveKind::T300)?;
    // Debugging aid: D1ALTOPART=all puts the pack in every partition,
    // D1ALTOPART=<n> in partition n.
    match std::env::var("D1ALTOPART").ok().as_deref() {
        Some("all") => {
            for part in 1..=top {
                d.import_diablo(part, 0, &pack)?;
            }
        }
        Some(n) => {
            d.import_diablo(n.parse::<u16>().map_err(|e| e.to_string())?.clamp(1, top), 0, &pack)?;
        }
        None => {
            d.import_diablo(partition, 0, &pack)?;
        }
    }
    d.flush()?;
    Ok(d)
}

/// Debugging aids for building software packs from archive files:
/// D1ALTODEL=<name>,... deletes files, D1ALTOADD=<path>,... adds host
/// files (an archive's "!N" or ".1" version suffix dropped), and
/// D1ALTOVMEM=<pages>|max makes a Lisp.VirtualMem of that many pages;
/// D1ALTODISKS=2 first makes the pack a two-disk file system.
fn edit_pack(pack: &mut AltoPack) -> Result<(), String> {
    // D1ALTODISKS=2: extend the file system onto Diablo drive 1 of the
    // partition (room for a Lisp.VirtualMem as big as a large sysout).
    if std::env::var("D1ALTODISKS").is_ok_and(|v| v == "2") {
        pack.add_second_disk()?;
    }
    if let Ok(del) = std::env::var("D1ALTODEL") {
        for n in del.split(',') {
            pack.delete_file(n)?;
        }
    }
    if let Ok(list) = std::env::var("D1ALTOADD") {
        for f in list.split(',') {
            let base = Path::new(f).file_name().unwrap_or_default().to_string_lossy().to_string();
            let base = base.split('!').next().unwrap_or(&base).to_string();
            let name = base.strip_suffix(".1").unwrap_or(&base);
            if pack.lookup(name)?.is_some() {
                pack.delete_file(name)?;
            }
            pack.add_file(name, &std::fs::read(f).map_err(|e| format!("{f}: {e}"))?)?;
        }
    }
    if std::env::var_os("D1ALTOLS").is_some() {
        for e in pack.directory()? {
            eprintln!("{:6} {}", pack.chain(&e.fp)?.len(), e.name);
        }
        eprintln!("free pages: {}", pack.free_pages()?);
    }
    if let Ok(v) = std::env::var("D1ALTOVMEM") {
        let n = if v == "max" {
            pack.largest_free_runs(2)?.saturating_sub(2).min(pack.free_pages()?.saturating_sub(200))
        } else {
            v.parse().map_err(|_| format!("D1ALTOVMEM={v}"))?
        };
        pack.add_file("Lisp.VirtualMem", &vec![0u8; n * 512])?;
        eprintln!("Lisp.VirtualMem: {n} pages; free pages: {}", pack.free_pages()?);
    }
    Ok(())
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
