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
