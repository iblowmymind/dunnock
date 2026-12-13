//! Glue between the Dorado machine and its I/O devices: which devices are
//! attached, and front-end access (framebuffer, keyboard, mouse, disks).

use std::path::Path;

use super::cpu::Cpu;
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::video::Framebuffer;

pub fn attach(cpu: &mut Cpu, cfg: &Config) -> std::io::Result<()> {
    let dir = crate::config::rom_dir().join("1132").join("boot");
    let files = std::env::var_os("D0FTPDIR")
        .map(std::path::PathBuf::from)
        .or_else(|| cfg.options.get("dorado.file_server_dir").filter(|s| !s.is_empty()).map(Into::into));
    let host = (cfg.host_id & 0o377) as u8;
    cpu.io.push(Box::new(super::ether::Ether::with_boot_server(host, dir, files)));
    Ok(())
}

pub fn framebuffer(_cpu: &Cpu) -> Option<&Framebuffer> {
    None
}

pub fn refresh(_cpu: &mut Cpu) {}

pub fn key(_cpu: &mut Cpu, _key: Key, _down: bool) {}

pub fn mouse_move(_cpu: &mut Cpu, _dx: i32, _dy: i32) {}

pub fn mouse_button(_cpu: &mut Cpu, _b: MouseButton, _down: bool) {}

pub fn flush(_cpu: &mut Cpu) {}

pub fn key_label(_key: Key) -> Option<&'static str> {
    None
}

pub fn disk_types() -> Vec<(&'static str, String)> {
    vec![("t80", "80MB Trident T-80 (815 cyl, 5 heads, 9 sectors)".to_string()), ("t300", "300MB Trident T-300 (815 cyl, 19 heads, 9 sectors)".to_string())]
}

pub fn new_disk(kind: &str, _path: &Path) -> Result<String, String> {
    Err(format!("1132 {kind} disks are not available yet"))
}
