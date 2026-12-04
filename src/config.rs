//! Machine configuration.
//!
//! A configuration is loaded from a file at start-up (`-config FILE`, or the
//! default `dunnock.cfg`), can be changed from the configuration dialog or
//! overridden on the command line, and is written back when the dialog is
//! closed with OK.  The file is a small sectioned `key = value` text format:
//!
//! ```text
//! # Dunnock configuration
//! [system]
//! type = 8010
//! memory = 768
//! host_id = 00:00:aa:01:23:45
//! [disks]
//! rigid = /path/to/disk.img
//! ```

use crate::machine::daybreak::sysconfig::SysConfig;
use crate::machine::Model;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// How the time-of-day clock is set at power-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodMode {
    /// The host's current time.
    HostTime,
    /// The host's current time moved back 28 years, which keeps the weekday
    /// and leap-year cycle but avoids the guests' Y2K trouble.
    HostTimeY2k,
    /// A fixed date and time (`Config::tod_date_time`).
    DateTime,
    /// A fixed date (`Config::tod_date`) with the host's time of day.
    Date,
    /// Leave the clock unset, as after a power loss; the guest asks for the time.
    Unset,
}

impl TodMode {
    pub const ALL: [TodMode; 5] = [TodMode::HostTime, TodMode::HostTimeY2k, TodMode::DateTime, TodMode::Date, TodMode::Unset];

    pub fn key(self) -> &'static str {
        match self {
            TodMode::HostTime => "host",
            TodMode::HostTimeY2k => "host-y2k",
            TodMode::DateTime => "date-time",
            TodMode::Date => "date",
            TodMode::Unset => "unset",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TodMode::HostTime => "Current time/date",
            TodMode::HostTimeY2k => "Current time/date with Y2K compensation (-28 years)",
            TodMode::DateTime => "Specified date/time",
            TodMode::Date => "Specified date only (current time of day)",
            TodMode::Unset => "Leave unset (the system asks for the time)",
        }
    }

    pub fn from_key(s: &str) -> Option<TodMode> {
        TodMode::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(s)).or(match s.to_ascii_lowercase().as_str() {
            "y2k" => Some(TodMode::HostTimeY2k),
            "nochange" | "none" => Some(TodMode::Unset),
            _ => None,
        })
    }
}

/// Where the machine boots from.  On the 8010 this is the AltBoot sequence
/// held on the maintenance panel at power-up; on the 6085 it is the boot icon
/// selected with the function keys during the power-on self-test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootDevice {
    /// The normal boot: rigid disk, with diagnostics where the machine runs them.
    Default,
    RigidDiagnostics,
    Rigid,
    Floppy,
    Ethernet,
    EthernetDiagnostics,
    FloppyDiagnostics,
    AlternateEthernet,
    /// 8010 only: Trident disk diagnostics 1-3 and head cleaning.
    TridentDiagnostics1,
    TridentDiagnostics2,
    TridentDiagnostics3,
    HeadCleaning,
}

impl BootDevice {
    pub const ALL: [BootDevice; 12] = [
        BootDevice::Default,
        BootDevice::RigidDiagnostics,
        BootDevice::Rigid,
        BootDevice::Floppy,
        BootDevice::Ethernet,
        BootDevice::EthernetDiagnostics,
        BootDevice::FloppyDiagnostics,
        BootDevice::AlternateEthernet,
        BootDevice::TridentDiagnostics1,
        BootDevice::TridentDiagnostics2,
        BootDevice::TridentDiagnostics3,
        BootDevice::HeadCleaning,
    ];

    /// Whether the device exists on the 8010 only.
    pub fn dandelion_only(self) -> bool {
        matches!(
            self,
            BootDevice::AlternateEthernet | BootDevice::TridentDiagnostics1 | BootDevice::TridentDiagnostics2 | BootDevice::TridentDiagnostics3 | BootDevice::HeadCleaning
        )
    }

    pub fn key(self) -> &'static str {
        match self {
            BootDevice::Default => "default",
            BootDevice::RigidDiagnostics => "rigid-diagnostics",
            BootDevice::Rigid => "rigid",
            BootDevice::Floppy => "floppy",
            BootDevice::Ethernet => "ethernet",
            BootDevice::EthernetDiagnostics => "ethernet-diagnostics",
            BootDevice::FloppyDiagnostics => "floppy-diagnostics",
            BootDevice::AlternateEthernet => "alternate-ethernet",
            BootDevice::TridentDiagnostics1 => "trident1-diagnostics",
            BootDevice::TridentDiagnostics2 => "trident2-diagnostics",
            BootDevice::TridentDiagnostics3 => "trident3-diagnostics",
            BootDevice::HeadCleaning => "head-cleaning",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BootDevice::Default => "Normal",
            BootDevice::RigidDiagnostics => "Rigid disk diagnostics",
            BootDevice::Rigid => "Rigid disk",
            BootDevice::Floppy => "Floppy",
            BootDevice::Ethernet => "Ethernet",
            BootDevice::EthernetDiagnostics => "Ethernet diagnostics",
            BootDevice::FloppyDiagnostics => "Floppy diagnostics",
            BootDevice::AlternateEthernet => "Alternate Ethernet",
            BootDevice::TridentDiagnostics1 => "Trident 1 diagnostics",
            BootDevice::TridentDiagnostics2 => "Trident 2 diagnostics",
            BootDevice::TridentDiagnostics3 => "Trident 3 diagnostics",
            BootDevice::HeadCleaning => "Floppy head cleaning",
        }
    }

    pub fn from_key(s: &str) -> Option<BootDevice> {
        BootDevice::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(s))
    }

    /// The 8010 AltBoot count (seconds the button is held), -1 for none.
    pub fn alt_boot_count(self) -> i32 {
        match self {
            BootDevice::Default => -1,
            BootDevice::RigidDiagnostics => 0,
            BootDevice::Rigid => 1,
            BootDevice::Floppy => 2,
            BootDevice::Ethernet => 3,
            BootDevice::EthernetDiagnostics => 4,
            BootDevice::FloppyDiagnostics => 5,
            BootDevice::AlternateEthernet => 6,
            BootDevice::TridentDiagnostics1 => 7,
            BootDevice::TridentDiagnostics2 => 8,
            BootDevice::TridentDiagnostics3 => 9,
            BootDevice::HeadCleaning => 10,
        }
    }
}

/// The Ethernet attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetInterface {
    /// No network.
    None,
    /// A Dodo NetHub server (`Config::nethub_host`, `Config::nethub_port`).
    NetHub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    pub const fn new(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        DateTime { year, month, day, hour, minute, second }
    }

    /// Days since 1970-01-01 of a civil date (proleptic Gregorian).
    fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y } as i64;
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let m = m as i64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn civil_from_days(z: i64) -> (i32, u32, u32) {
        let z = z + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
    }

    pub fn unix_seconds(&self) -> i64 {
        Self::days_from_civil(self.year, self.month, self.day) * 86_400
            + (self.hour * 3600 + self.minute * 60 + self.second) as i64
    }

    pub fn from_unix(s: i64) -> DateTime {
        let (year, month, day) = Self::civil_from_days(s.div_euclid(86_400));
        let r = s.rem_euclid(86_400) as u32;
        DateTime { year, month, day, hour: r / 3600, minute: r / 60 % 60, second: r % 60 }
    }

    /// The host's local time (UTC offset from the TZ environment is not
    /// consulted; Dunnock uses the host's UTC time).
    pub fn now() -> DateTime {
        use std::time::{SystemTime, UNIX_EPOCH};
        let s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        Self::from_unix(s as i64)
    }

    pub fn valid(&self) -> bool {
        (1901..=2036).contains(&self.year)
            && (1..=12).contains(&self.month)
            && self.day >= 1
            && self.day <= Self::days_in_month(self.year, self.month)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    pub fn days_in_month(y: i32, m: u32) -> u32 {
        match m {
            2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// Parse `YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS]` (or with a `T`).
    pub fn parse(s: &str) -> Option<DateTime> {
        let s = s.trim();
        let (date, time) = match s.split_once(|c| c == ' ' || c == 'T') {
            Some((d, t)) => (d, Some(t.trim())),
            None => (s, None),
        };
        let mut d = date.split('-');
        let year = d.next()?.parse().ok()?;
        let month = d.next()?.parse().ok()?;
        let day = d.next()?.parse().ok()?;
        let (mut hour, mut minute, mut second) = (0, 0, 0);
        if let Some(t) = time {
            let mut p = t.split(':');
            hour = p.next()?.parse().ok()?;
            minute = p.next()?.parse().ok()?;
            second = p.next().map(|v| v.parse().ok()).unwrap_or(Some(0))?;
        }
        let dt = DateTime { year, month, day, hour, minute, second };
        dt.valid().then_some(dt)
    }

    pub fn date_string(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl std::fmt::Display for DateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

/// Seconds between the Xerox epoch (1901-01-01) and the Unix epoch.
const XEROX_EPOCH_OFFSET: i64 = 2_177_452_800;

#[derive(Clone, Debug)]
pub struct Config {
    // [system]
    pub model: Model,
    /// 8010 main memory in kilowords (128..768, multiples of 128).  The 6085's
    /// memory size is part of its system configuration (`daybreak`).
    pub memory_kw: usize,
    /// 48-bit Ethernet host address (the machine's processor ID / serial).
    pub host_id: u64,
    /// Run at the real machine's speed (false = as fast as possible).
    pub throttle: bool,
    /// Start running as soon as the window opens.
    pub start: bool,
    /// Directory holding ROM images (machine ROMs in DIR/8010, DIR/6085).
    pub rom_dir: PathBuf,
    /// 8010: emulate the LSEP print-server wakeup chain (Services print servers).
    pub print_server: bool,

    // [disks]
    pub hard_disk: Option<PathBuf>,
    pub floppy: Option<PathBuf>,
    pub floppy_write_protect: bool,
    /// Disk and floppy operations complete at once instead of taking a real
    /// drive's seek, rotation and transfer times.
    pub fast_disks: bool,

    // [network]
    pub net_interface: NetInterface,
    pub nethub_host: String,
    pub nethub_port: u16,
    // [serial]
    /// Host end of the 6085's RS232C port A: "none", "listen:PORT",
    /// "connect:HOST:PORT" or "file:PATH" (output only).
    pub rs232: String,

    // [time]
    pub tod_mode: TodMode,
    pub tod_date_time: DateTime,
    pub tod_date: DateTime,

    // [display]
    pub display_scale: u32,
    pub fullscreen_stretch: bool,
    pub slow_phosphor: bool,

    // [boot]
    pub boot: BootDevice,

    // [6085]
    /// The 6085 system configuration (what the diagnostics' System
    /// Configuration Utility stores in the 93C46 EEPROM).  Dunnock builds the
    /// EEPROM from it at power-up.
    pub daybreak: SysConfig,
    /// 6085: use this EEPROM image instead of building one from `daybreak`.
    pub eeprom: Option<PathBuf>,
    /// 6085: boot ROM image overriding the default in `rom_dir`.
    pub boot_rom: Option<PathBuf>,

    /// Not stored: extra 6085 keys held down at power-on (scan codes).
    pub boot_keys: Vec<u8>,
    /// Not stored: the file this configuration was loaded from / saves to.
    pub path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: Model::Dandelion,
            memory_kw: 768,
            host_id: 0x0000_aa01_2345,
            throttle: true,
            start: false,
            rom_dir: default_rom_dir(),
            print_server: false,
            hard_disk: None,
            floppy: None,
            floppy_write_protect: false,
            fast_disks: false,
            net_interface: NetInterface::None,
            nethub_host: "localhost".into(),
            nethub_port: 3333,
            rs232: "none".to_string(),
            tod_mode: TodMode::HostTimeY2k,
            tod_date_time: DateTime::new(1979, 12, 10, 0, 0, 0),
            tod_date: DateTime::new(1955, 11, 5, 0, 0, 0),
            display_scale: 1,
            fullscreen_stretch: false,
            slow_phosphor: false,
            boot: BootDevice::Default,
            daybreak: SysConfig::default(),
            eeprom: None,
            boot_rom: None,
            boot_keys: Vec::new(),
            path: None,
        }
    }
}

/// `roms` next to the executable if it exists there, else `./roms`.
fn default_rom_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1).take(4) {
            let r = dir.join("roms");
            if r.is_dir() {
                return r;
            }
        }
    }
    PathBuf::from("roms")
}

/// Parse a 48-bit host ID written as 12 hex digits, optionally separated by
/// colons, dashes or spaces (`00:00:aa:01:23:45`, `0000aa012345`).
pub fn parse_host_id(s: &str) -> Option<u64> {
    let hex: String = s.trim().trim_start_matches("0x").chars().filter(|c| !matches!(c, ':' | '-' | ' ' | '.')).collect();
    if hex.is_empty() || hex.len() > 12 {
        return None;
    }
    u64::from_str_radix(&hex, 16).ok()
}

pub fn format_host_id(id: u64) -> String {
    (0..6).map(|i| format!("{:02x}", (id >> ((5 - i) * 8)) as u8)).collect::<Vec<_>>().join(":")
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

impl Config {
    /// The default configuration file: `dunnock.cfg` in the current directory
    /// if there is one, else in the user's configuration directory.
    pub fn default_path() -> PathBuf {
        let local = PathBuf::from("dunnock.cfg");
        if local.exists() {
            return local;
        }
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        match base {
            Some(b) => b.join("dunnock").join("dunnock.cfg"),
            None => local,
        }
    }

    /// Load a configuration file.  Unknown keys and bad values are reported
    /// as warnings and otherwise ignored, as is a missing file.
    pub fn load(path: &Path) -> (Config, Vec<String>) {
        let mut cfg = Config { path: Some(path.to_path_buf()), ..Config::default() };
        let mut warnings = Vec::new();
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (cfg, warnings),
            Err(e) => {
                warnings.push(format!("{}: {e}", path.display()));
                return (cfg, warnings);
            }
        };
        let mut section = String::from("system");
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.trim().to_ascii_lowercase();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                warnings.push(format!("{} line {}: expected key = value", path.display(), n + 1));
                continue;
            };
            if let Err(e) = cfg.set(&section, k.trim(), v.trim()) {
                warnings.push(format!("{} line {}: {e}", path.display(), n + 1));
            }
        }
        (cfg, warnings)
    }

    /// Set one key (as found in `section` of the file, or given on the command
    /// line as `section.key=value`).
    pub fn set(&mut self, section: &str, key: &str, v: &str) -> Result<(), String> {
        let key_l = key.to_ascii_lowercase().replace('-', "_");
        let bad = || format!("bad value '{v}' for {section}.{key}");
        let path = |v: &str| if v.is_empty() { None } else { Some(PathBuf::from(v)) };
        match (section, key_l.as_str()) {
            ("system", "type") => self.model = Model::from_name(v).ok_or_else(bad)?,
            ("system", "memory") => {
                let kw: usize = v.trim_end_matches(|c: char| c.is_alphabetic()).trim().parse().map_err(|_| bad())?;
                if kw == 0 || kw > 768 || kw % 128 != 0 {
                    return Err(format!("{section}.{key}: memory must be 128..768 KW in steps of 128"));
                }
                self.memory_kw = kw;
            }
            ("system", "host_id") => self.host_id = parse_host_id(v).ok_or_else(bad)?,
            ("system", "throttle") => self.throttle = parse_bool(v).ok_or_else(bad)?,
            ("system", "start") => self.start = parse_bool(v).ok_or_else(bad)?,
            ("system", "rom_dir") => self.rom_dir = PathBuf::from(v),
            ("system", "print_server") => self.print_server = parse_bool(v).ok_or_else(bad)?,
            ("disks", "rigid") => self.hard_disk = path(v),
            ("disks", "floppy") => self.floppy = path(v),
            ("disks", "floppy_write_protect") => self.floppy_write_protect = parse_bool(v).ok_or_else(bad)?,
            ("disks", "fast_disks") => self.fast_disks = parse_bool(v).ok_or_else(bad)?,
            ("network", "interface") => {
                self.net_interface = match v.to_ascii_lowercase().as_str() {
                    "none" | "" => NetInterface::None,
                    "nethub" => NetInterface::NetHub,
                    _ => return Err(bad()),
                }
            }
            ("network", "nethub_host") => self.nethub_host = v.to_string(),
            ("network", "nethub_port") => self.nethub_port = v.parse().map_err(|_| bad())?,
            ("serial", "rs232") => {
                crate::serial::Link::check(v).map_err(|e| format!("{section}.{key}: {e}"))?;
                self.rs232 = v.to_string();
            }
            ("time", "mode") => self.tod_mode = TodMode::from_key(v).ok_or_else(bad)?,
            ("time", "date_time") => self.tod_date_time = DateTime::parse(v).ok_or_else(bad)?,
            ("time", "date") => self.tod_date = DateTime::parse(v).ok_or_else(bad)?,
            ("display", "scale") => {
                let s: u32 = v.trim_end_matches('x').parse().map_err(|_| bad())?;
                self.display_scale = s.clamp(1, 4);
            }
            ("display", "fullscreen_stretch") => self.fullscreen_stretch = parse_bool(v).ok_or_else(bad)?,
            ("display", "slow_phosphor") => self.slow_phosphor = parse_bool(v).ok_or_else(bad)?,
            ("boot", "device") => self.boot = BootDevice::from_key(v).ok_or_else(bad)?,
            ("6085", "eeprom") => self.eeprom = path(v),
            ("6085", "boot_rom") => self.boot_rom = path(v),
            ("6085", k) => self.daybreak.set(k, v)?,
            _ => return Err(format!("unknown setting {section}.{key}")),
        }
        Ok(())
    }

    /// The configuration file text.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let p = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let _ = writeln!(s, "# Dunnock configuration");
        let _ = writeln!(s, "\n[system]");
        let _ = writeln!(s, "type = {}", self.model.key());
        let _ = writeln!(s, "memory = {}", self.memory_kw);
        let _ = writeln!(s, "host_id = {}", format_host_id(self.host_id));
        let _ = writeln!(s, "throttle = {}", self.throttle);
        let _ = writeln!(s, "start = {}", self.start);
        let _ = writeln!(s, "rom_dir = {}", self.rom_dir.display());
        let _ = writeln!(s, "print_server = {}", self.print_server);
        let _ = writeln!(s, "\n[disks]");
        let _ = writeln!(s, "rigid = {}", p(&self.hard_disk));
        let _ = writeln!(s, "floppy = {}", p(&self.floppy));
        let _ = writeln!(s, "floppy_write_protect = {}", self.floppy_write_protect);
        let _ = writeln!(s, "fast_disks = {}", self.fast_disks);
        let _ = writeln!(s, "\n[network]");
        let iface = match self.net_interface {
            NetInterface::None => "none",
            NetInterface::NetHub => "nethub",
        };
        let _ = writeln!(s, "interface = {iface}");
        let _ = writeln!(s, "nethub_host = {}", self.nethub_host);
        let _ = writeln!(s, "nethub_port = {}", self.nethub_port);
        let _ = writeln!(s, "\n[serial]");
        let _ = writeln!(s, "rs232 = {}", self.rs232);
        let _ = writeln!(s, "\n[time]");
        let _ = writeln!(s, "mode = {}", self.tod_mode.key());
        let _ = writeln!(s, "date_time = {}", self.tod_date_time);
        let _ = writeln!(s, "date = {}", self.tod_date.date_string());
        let _ = writeln!(s, "\n[display]");
        let _ = writeln!(s, "scale = {}", self.display_scale);
        let _ = writeln!(s, "fullscreen_stretch = {}", self.fullscreen_stretch);
        let _ = writeln!(s, "slow_phosphor = {}", self.slow_phosphor);
        let _ = writeln!(s, "\n[boot]");
        let _ = writeln!(s, "device = {}", self.boot.key());
        let _ = writeln!(s, "\n[6085]");
        if self.eeprom.is_some() {
            let _ = writeln!(s, "eeprom = {}", p(&self.eeprom));
        }
        if self.boot_rom.is_some() {
            let _ = writeln!(s, "boot_rom = {}", p(&self.boot_rom));
        }
        self.daybreak.write(&mut s);
        s
    }

    /// Write the configuration back to the file it came from (or `path`).
    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let path = path.map(Path::to_path_buf).or_else(|| self.path.clone()).unwrap_or_else(Config::default_path);
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(&path, self.to_text())
    }

    /// Seconds since the Xerox epoch (1901-01-01) for the TOD clock at
    /// power-up, or None to leave it unset.
    pub fn tod_seconds(&self) -> Option<u32> {
        let now = DateTime::now();
        let unix = match self.tod_mode {
            TodMode::HostTime => now.unix_seconds(),
            // 28 years = 10227 days keeps the day of the week and the leap-year cycle.
            TodMode::HostTimeY2k => now.unix_seconds() - 10_227 * 86_400,
            TodMode::DateTime => self.tod_date_time.unix_seconds(),
            TodMode::Date => {
                let d = self.tod_date;
                DateTime { hour: now.hour, minute: now.minute, second: now.second, ..d }.unix_seconds()
            }
            TodMode::Unset => return None,
        };
        Some((unix + XEROX_EPOCH_OFFSET).clamp(0, u32::MAX as i64) as u32)
    }

    pub fn host_mac(&self) -> [u8; 6] {
        let mut m = [0u8; 6];
        for (i, b) in m.iter_mut().enumerate() {
            *b = (self.host_id >> ((5 - i) * 8)) as u8;
        }
        m
    }

    /// The network attachment as `crate::net::open_link` takes it.
    pub fn network_spec(&self) -> String {
        match self.net_interface {
            NetInterface::None => "none".into(),
            NetInterface::NetHub => format!("nethub:{}:{}", self.nethub_host, self.nethub_port),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        let d = DateTime::new(1979, 12, 10, 13, 45, 7);
        assert_eq!(DateTime::from_unix(d.unix_seconds()), d);
        assert_eq!(DateTime::new(1970, 1, 1, 0, 0, 0).unix_seconds(), 0);
        assert_eq!(DateTime::new(1901, 1, 1, 0, 0, 0).unix_seconds(), -XEROX_EPOCH_OFFSET);
        assert_eq!(DateTime::parse("1955-11-05"), Some(DateTime::new(1955, 11, 5, 0, 0, 0)));
        assert_eq!(DateTime::parse("1985-10-26 01:21"), Some(DateTime::new(1985, 10, 26, 1, 21, 0)));
        assert_eq!(DateTime::parse("1985-02-30"), None);
    }

    #[test]
    fn config_round_trips() {
        let mut c = Config::default();
        c.model = Model::Daybreak;
        c.host_id = 0x0000_aa00_1234;
        c.net_interface = NetInterface::NetHub;
        c.nethub_host = "hub".into();
        c.nethub_port = 4000;
        c.tod_mode = TodMode::DateTime;
        c.hard_disk = Some("vp.img".into());
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-{}", std::process::id()));
        let f = dir.join("t.cfg");
        c.save(Some(&f)).unwrap();
        let (d, w) = Config::load(&f);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(d.to_text(), c.to_text());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_ids() {
        assert_eq!(parse_host_id("00:00:aa:01:23:45"), Some(0xaa012345));
        assert_eq!(parse_host_id("0000AA012345"), Some(0xaa012345));
        assert_eq!(format_host_id(0xaa012345), "00:00:aa:01:23:45");
        assert_eq!(parse_host_id("1234567890abc"), None);
    }
}
