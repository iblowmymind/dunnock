//! Machine configuration (from the command line and/or a config file).

use crate::machine::Model;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodMode {
    /// Host time moved back 28 years (keeps weekdays; avoids Y2K trouble in the guest).
    HostY2k,
    /// Host time as is.
    Host,
    /// Leave the clock unset (power-loss): the guest asks for the time.
    Unset,
    /// A fixed number of seconds since 1901-01-01.
    Fixed(u32),
}

#[derive(Clone, Debug)]
pub struct Config {
    pub model: Model,
    /// Main memory in kilowords (8010: up to 768; 6085: up to 2048 = 4 MB... see machine).
    pub memory_kw: usize,
    pub hard_disk: Option<PathBuf>,
    pub floppy: Option<PathBuf>,
    /// Directory holding ROM images.
    pub rom_dir: PathBuf,
    /// 6085: boot ROM image (merged U196/U223), overrides the default in `rom_dir`.
    pub boot_rom: Option<PathBuf>,
    /// 6085: 93C46 configuration EEPROM image.
    pub eeprom: Option<PathBuf>,
    pub host_id: u64,
    /// "none" or "nethub:host:port".
    pub network: String,
    pub tod: TodMode,
    /// 8010: alternate-boot selection (number of seconds the AltBoot button is held;
    /// 2 = floppy, 3 = ethernet).  -1 = normal boot from rigid disk.
    pub alt_boot: i32,
    /// 6085: a key held down at power-on (e.g. F2 to boot from floppy), as a
    /// keyboard scan code.
    pub boot_keys: Vec<u8>,
    /// Run as fast as possible instead of at real speed.
    pub unthrottled: bool,
    /// 8010: emulate the LSEP print-server wakeup chain (for Services print-server
    /// software); off for workstations, where it would confuse the diagnostics.
    pub print_server: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: Model::Dandelion,
            memory_kw: 768,
            hard_disk: None,
            floppy: None,
            rom_dir: PathBuf::from("roms"),
            boot_rom: None,
            eeprom: None,
            host_id: 0x0000_aa01_2345,
            network: "none".into(),
            tod: TodMode::HostY2k,
            alt_boot: -1,
            boot_keys: Vec::new(),
            unthrottled: false,
            print_server: false,
        }
    }
}

impl Config {
    /// Seconds since the Xerox epoch (1901-01-01 00:00 local... we use UTC) for the TOD clock.
    pub fn tod_seconds(&self) -> Option<u32> {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let x = now + 2_177_452_800;
        match self.tod {
            TodMode::Host => Some(x as u32),
            // 28 years = 10227 days keeps the day of the week and the leap-year cycle.
            TodMode::HostY2k => Some((x - 10_227 * 86_400) as u32),
            TodMode::Unset => None,
            TodMode::Fixed(v) => Some(v),
        }
    }

    pub fn host_mac(&self) -> [u8; 6] {
        let mut m = [0u8; 6];
        for (i, b) in m.iter_mut().enumerate() {
            *b = (self.host_id >> ((5 - i) * 8)) as u8;
        }
        m
    }
}
