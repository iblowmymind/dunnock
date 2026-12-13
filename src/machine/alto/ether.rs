//! Alto Ethernet interface (placeholder).
use crate::config::Config;
pub struct Ether { pub host: u8 }
impl Ether {
    pub fn new(_cfg: &Config) -> Ether { Ether { host: 0o42 } }
    pub fn clock(&mut self, _cycle: u64) {}
    pub fn wakeups(&self) -> u16 { 0 }
    pub fn input_data(&mut self, _cycle: u64) -> u16 { 0xffff }
    pub fn f1(&mut self, _f1: u8, _bus: u16, _cycle: u64) {}
    pub fn f2(&mut self, _f2: u8, _bus: u16, _cycle: u64) -> u16 { 0 }
    pub fn startf(&mut self, _bus: u16, _cycle: u64) {}
    pub fn present(&self) -> bool { true }
}
