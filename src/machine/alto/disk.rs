//! Diablo 31/44 disk and controller (placeholder).
use crate::config::Config;
pub struct Disk {}
impl Disk {
    pub fn new(_cfg: &Config) -> std::io::Result<Disk> { Ok(Disk {}) }
    pub fn clock(&mut self, _cycle: u64) {}
    pub fn wakeups(&self) -> u16 { 0 }
    pub fn bus_source(&mut self, _bs: u8, _cycle: u64) -> u16 { 0xffff }
    pub fn f1(&mut self, _task: u8, _f1: u8, _bus: u16, _cycle: u64) {}
    pub fn f2(&mut self, _task: u8, _f2: u8, _bus: u16, _cycle: u64) -> u16 { 0 }
    pub fn flush(&mut self) {}
}
pub fn disk_types() -> Vec<(&'static str, String)> {
    vec![
        ("diablo31", "2.5MB Diablo 31 (203 cyl, 2 heads, 12 sectors)".to_string()),
        ("diablo44", "5MB Diablo 44 (406 cyl, 2 heads, 12 sectors)".to_string()),
    ]
}
pub fn new_disk(_kind: &str, _path: &std::path::Path) -> Result<String, String> {
    Err("not yet".into())
}
