//! Shared helpers for the 80186 tests: a flat 1 MB bus and the
//! SingleStepTests data fetcher.
#![allow(dead_code, reason = "each test binary uses its own part of these helpers")]

use dunnock::cpu::Bus186;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 1 MB of RAM, I/O reads return all ones, writes are recorded.
pub struct FlatBus {
    pub mem: Vec<u8>,
    pub io_writes: Vec<(u16, u16, bool)>,
    pub io_in: u16,
}

impl FlatBus {
    pub fn new() -> Self {
        FlatBus {
            mem: vec![0; 0x10_0000],
            io_writes: Vec::new(),
            io_in: 0xFFFF,
        }
    }
    pub fn load(&mut self, addr: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            self.mem[(addr as usize + i) & 0xF_FFFF] = *b;
        }
    }
    pub fn w16(&self, addr: u32) -> u16 {
        self.mem[addr as usize & 0xF_FFFF] as u16
            | (self.mem[(addr as usize + 1) & 0xF_FFFF] as u16) << 8
    }
}

impl Bus186 for FlatBus {
    fn mem_read8(&mut self, addr: u32) -> u8 {
        self.mem[(addr & 0xF_FFFF) as usize]
    }
    fn mem_write8(&mut self, addr: u32, value: u8) {
        self.mem[(addr & 0xF_FFFF) as usize] = value;
    }
    fn io_read8(&mut self, _port: u16) -> u8 {
        self.io_in as u8
    }
    fn io_write8(&mut self, port: u16, value: u8) {
        self.io_writes.push((port, value as u16, false));
    }
    fn io_read16(&mut self, _port: u16) -> u16 {
        self.io_in
    }
    fn io_write16(&mut self, port: u16, value: u16) {
        self.io_writes.push((port, value, true));
    }
}

/// Directory for downloaded test data (`target/sst/<suite>`).
pub fn data_dir(suite: &str) -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("target"));
    base.join("sst").join(suite)
}

/// Make sure `dir/name` exists, downloading `url_base/name` with curl unless
/// `SST_OFFLINE` is set.  Returns false if the file is unavailable.
pub fn ensure_file(dir: &Path, url_base: &str, name: &str) -> bool {
    let path = dir.join(name);
    if path.exists() {
        return true;
    }
    if std::env::var_os("SST_OFFLINE").is_some() {
        return false;
    }
    let _ = std::fs::create_dir_all(dir);
    let tmp = dir.join(format!("{name}.part"));
    let ok = Command::new("curl")
        .args(["-sSfL", "--retry", "2", "-o"])
        .arg(&tmp)
        .arg(format!("{url_base}/{name}"))
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok && std::fs::rename(&tmp, &path).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&tmp);
        false
    }
}

pub fn gunzip(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let f = std::fs::File::open(path).expect("open");
    let mut d = flate2::read::GzDecoder::new(std::io::BufReader::new(f));
    let mut out = Vec::new();
    d.read_to_end(&mut out).expect("gunzip");
    out
}

#[derive(Default, Clone, Copy)]
pub struct Tally {
    pub pass: usize,
    pub fail: usize,
    pub skip: usize,
}
