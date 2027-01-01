//! Machine configuration.
//!
//! A configuration is loaded from a file at start-up (`-config FILE`, or the
//! default `dunnock.cfg`), can be changed in the Settings window or
//! overridden on the command line, and is written back when Settings applies
//! a change.  The file is a small sectioned `key = value` text format:
//!
//! ```text
//! # Dunnock configuration
//! [machine]
//! type = 8010
//! memory = 768
//! host_id = 00:00:aa:01:23:45
//! [disks]
//! rigid = /path/to/disk.img
//! ```
//!
//! An 8010 has either the standard rigid-disk controller with one drive
//! (`rigid`) or the large-disk controller with up to four Trident drives
//! (`controller = trident`, `trident0` .. `trident3`); never both.

mod speed;

pub use xerox_wire::time::{host_utc_offset, ClockOffset, DateTime};
pub use speed::SpeedLimit;
use crate::machine::daybreak::sysconfig::SysConfig;
use crate::machine::{FloppyDrive, Model};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

/// How the time-of-day clock is set at power-up: the host's local
/// time, that time shifted by an offset, or a fixed date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodMode {
    Host,
    /// Host local time moved by `Config::tod_offset`.
    Offset,
    /// `Config::tod_date_time`.
    Fixed,
}

impl TodMode {
    pub const ALL: [TodMode; 3] = [TodMode::Host, TodMode::Offset, TodMode::Fixed];

    pub fn key(self) -> &'static str {
        match self {
            TodMode::Host => "host",
            TodMode::Offset => "offset",
            TodMode::Fixed => "fixed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TodMode::Host => "Host local time",
            TodMode::Offset => "Offset from host local time",
            TodMode::Fixed => "Fixed date and time",
        }
    }

    /// A mode key; older names are accepted (`host-y2k` is an offset of
    /// -28 years, see `ClockOffset::Y2K`).
    pub fn from_key(s: &str) -> Option<TodMode> {
        TodMode::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(s)).or(match s.to_ascii_lowercase().as_str() {
            "host-y2k" | "y2k" => Some(TodMode::Offset),
            "date-time" | "date" => Some(TodMode::Fixed),
            "unset" | "nochange" | "none" => Some(TodMode::Host),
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

    /// Each device's configuration key and name, in declaration order
    /// (which is also the 8010's AltBoot order).
    const NAMES: [(&'static str, &'static str); 12] = [
        ("default", "Normal"),
        ("rigid-diagnostics", "Rigid disk diagnostics"),
        ("rigid", "Rigid disk"),
        ("floppy", "Floppy"),
        ("ethernet", "Ethernet"),
        ("ethernet-diagnostics", "Ethernet diagnostics"),
        ("floppy-diagnostics", "Floppy diagnostics"),
        ("alternate-ethernet", "Alternate Ethernet"),
        ("trident1-diagnostics", "Trident 1 diagnostics"),
        ("trident2-diagnostics", "Trident 2 diagnostics"),
        ("trident3-diagnostics", "Trident 3 diagnostics"),
        ("head-cleaning", "Floppy head cleaning"),
    ];

    /// Whether the device exists on the 8010 only.
    pub fn dandelion_only(self) -> bool {
        self as usize >= BootDevice::AlternateEthernet as usize
    }

    pub fn key(self) -> &'static str {
        Self::NAMES[self as usize].0
    }

    pub fn label(self) -> &'static str {
        Self::NAMES[self as usize].1
    }

    pub fn from_key(s: &str) -> Option<BootDevice> {
        BootDevice::ALL.into_iter().find(|m| m.key().eq_ignore_ascii_case(s))
    }

    /// The 8010 AltBoot count (seconds the button is held), -1 for none.
    pub fn alt_boot_count(self) -> i32 {
        self as i32 - 1
    }
}

/// The Ethernet attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetInterface {
    /// No network.
    None,
    /// A Dodo NetHub server (`Config::nethub_host`, `Config::nethub_port`).
    NetHub,
    /// The network of the Drongo server on the machine's services prefix
    /// (`crate::localnet`, `localnet.prefix`).
    Local,
    /// A host Ethernet adapter through libpcap or Npcap
    /// (`Config::pcap_device`).
    Pcap,
}

/// Seconds between the Xerox epoch (1901-01-01) and the Unix epoch.
/// The largest 8010 memory: 768 KW on Xerox's own boards; the XSIS 1108's
/// MCC-P2 fitted 3584 KB (1792 KW).
pub const MAX_MEMORY_KW: usize = 1792;

const XEROX_EPOCH_OFFSET: i64 = 2_177_452_800;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplaySettings {
    /// Physical pixels per guest pixel in a fixed-size window.
    pub scale: f32,
    pub free_stretch: bool,
    pub preserve_aspect_ratio: bool,
    pub linear: bool,
    pub status_bar: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self { scale: 1.0, free_stretch: false, preserve_aspect_ratio: true, linear: false, status_bar: true }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    // [machine] (older files: [system])
    pub model: Model,
    /// The machine's name in the manager (empty: the model's label).
    pub name: String,
    /// 8010 main memory in kilowords (128..768, multiples of 128).  The 6085's
    /// memory size is part of its system configuration (`daybreak`).
    pub memory_kw: usize,
    /// 48-bit Ethernet host address (the machine's processor ID / serial).
    pub host_id: u64,
    /// How fast the machine's window runs it.
    pub speed_limit: SpeedLimit,
    /// Start running as soon as the window opens.
    pub start: bool,
    /// 8010: a Raven laser printer on the LSEP (what an 8010 print server
    /// prints on); its pages go to the host's print dialog.  The key keeps
    /// its old name so existing configurations still load.
    pub print_server: bool,
    /// 8010: no monitor attached (a server run from its TTY console); the
    /// window shows no picture.
    pub headless: bool,
    /// 8010 control store in K words: 4 (the standard CP) or 8, 12 or 16
    /// (the extended "CPE" CP of the XSIS 1108/1109 and Cedar Dandelions,
    /// banked through `Bank<-`).
    pub control_store_kw: usize,

    // [disks]
    pub hard_disk: Option<PathBuf>,
    /// 8010: the large-disk (Trident) controller is fitted instead of the
    /// rigid-disk controller; `trident_disks` are attached and `hard_disk`
    /// is not used.
    pub trident_controller: bool,
    /// 8010: the Trident packs in units 0..3 (None: no pack in that unit).
    pub trident_disks: [Option<PathBuf>; TRIDENT_UNITS],
    pub floppy: Option<PathBuf>,
    /// The second floppy drive's, on the machine that has one (the 860).
    pub floppy2: Option<PathBuf>,
    pub floppy_write_protect: bool,
    /// Disk and floppy operations complete at once instead of taking a real
    /// drive's seek, rotation and transfer times.
    pub fast_disks: bool,

    // [network]
    pub net_interface: NetInterface,
    pub nethub_host: String,
    pub nethub_port: u16,
    /// The host adapter for `NetInterface::Pcap`, by its pcap name.
    pub pcap_device: String,
    // [serial]
    /// Host end of the 6085's RS232C port A: "none", "listen:PORT",
    /// "connect:HOST:PORT" or "file:PATH" (output only).
    pub rs232: String,
    /// Host end of the local printer port, where draft and character
    /// printers attach: the 6085's DCE port (8274 channel B), the 8010's
    /// printer port (the IOP's 8251); same choices as `rs232`.
    pub dce: String,
    /// Baud rate of a bit-timed line (the Alto's EIA bit, the Dolphin's
    /// RS-232), whose rate only the guest program knows: one of
    /// `machine::bitline::BAUD_RATES`.
    pub line_baud: u32,

    // [time]
    pub tod_mode: TodMode,
    pub tod_offset: ClockOffset,
    pub tod_date_time: DateTime,

    // [display]
    pub display: DisplaySettings,
    pub slow_phosphor: bool,

    // [boot]
    pub boot: BootDevice,

    // [6085]
    /// The 6085 system configuration (what the diagnostics' System
    /// Configuration Utility stores in the 93C46 EEPROM).  Dunnock builds the
    /// EEPROM from it at power-up.
    pub daybreak: SysConfig,
    /// 6085: memory actually fitted, as a memory-size code (None = what the
    /// EEPROM describes).  Fitting more than the EEPROM describes leaves the
    /// rest outside Pilot's map, which is how Smalltalk-80 gets its object
    /// memory ("Must reboot with less memory for Pilot").
    pub installed_memory: Option<u16>,
    /// 6085: use this EEPROM image instead of building one from `daybreak`.
    pub eeprom: Option<PathBuf>,
    /// 6085: boot ROM image overriding the default in the ROM directory.
    pub boot_rom: Option<PathBuf>,

    /// Settings of machines without a typed section of their own, as text
    /// keyed `section.key` (the `[dorado]`, `[dolphin]`, `[alto]` and `[localnet]` sections); the
    /// machine modules parse them.
    pub options: std::collections::BTreeMap<String, String>,

    /// Not stored: extra 6085 keys held down at power-on (scan codes).
    pub boot_keys: Vec<u8>,
    /// Not stored: the file this configuration was loaded from / saves to.
    pub path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: Model::Dandelion,
            name: String::new(),
            memory_kw: 768,
            host_id: 0x0000_aa01_2345,
            speed_limit: SpeedLimit::REAL,
            start: false,
            print_server: false,
            headless: false,
            control_store_kw: 4,
            hard_disk: None,
            trident_controller: false,
            trident_disks: Default::default(),
            floppy: None,
            floppy2: None,
            floppy_write_protect: false,
            fast_disks: false,
            net_interface: NetInterface::None,
            nethub_host: "localhost".into(),
            nethub_port: 3333,
            pcap_device: String::new(),
            rs232: "none".to_string(),
            dce: "printer".to_string(),
            line_baud: 300,
            tod_mode: TodMode::Offset,
            tod_offset: ClockOffset::Y2K,
            tod_date_time: DateTime::new(1979, 12, 10, 0, 0, 0),
            display: DisplaySettings::default(),
            slow_phosphor: false,
            boot: BootDevice::Default,
            daybreak: SysConfig::default(),
            installed_memory: None,
            eeprom: None,
            boot_rom: None,
            options: Default::default(),
            boot_keys: Vec::new(),
            path: None,
        }
    }
}

/// Trident drives on the 8010's large-disk controller.
pub const TRIDENT_UNITS: usize = 4;

/// The unit of a `[disks] tridentN` key.
fn trident_unit_key(k: &str) -> Option<usize> {
    k.strip_prefix("trident").and_then(|n| n.parse().ok()).filter(|&n| n < TRIDENT_UNITS)
}

/// The ROM directory. Bundled layouts are tried first: `roms` next to the
/// executable (Windows and portable Linux), `Contents/Resources/roms` in a
/// macOS app bundle, and `share/dunnock/roms` under a Unix or AppImage
/// prefix. A source checkout's `roms` follows, then `./roms`.
pub fn rom_dir() -> PathBuf {
    let exe = std::env::current_exe().ok().map(|p| p.canonicalize().unwrap_or(p));
    resolve_rom_dir(exe.as_deref(), Some(Path::new(env!("CARGO_MANIFEST_DIR"))))
}

fn bundled_rom_dir(exe: &Path) -> Option<PathBuf> {
    let exe_dir = exe.parent()?;
    let mut candidates = vec![exe_dir.join("roms"), exe_dir.join("usr/share/dunnock/roms")];
    if exe_dir.file_name() == Some(std::ffi::OsStr::new("MacOS")) {
        if let Some(contents) = exe_dir.parent() {
            candidates.push(contents.join("Resources/roms"));
        }
    }
    if exe_dir.file_name() == Some(std::ffi::OsStr::new("bin")) {
        if let Some(prefix) = exe_dir.parent() {
            candidates.push(prefix.join("share/dunnock/roms"));
        }
    }
    candidates.into_iter().find(|p| p.is_dir())
}

fn source_tree_rom_dir(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().skip(1).take(6).map(|dir| dir.join("roms")).find(|p| p.is_dir())
}

fn resolve_rom_dir(exe: Option<&Path>, source_root: Option<&Path>) -> PathBuf {
    if let Some(exe) = exe {
        if let Some(dir) = bundled_rom_dir(exe) {
            return dir;
        }
        if let Some(dir) = source_tree_rom_dir(exe) {
            return dir;
        }
    }
    if let Some(root) = source_root {
        let dir = root.join("roms");
        if dir.is_dir() {
            return dir;
        }
    }
    PathBuf::from("roms")
}

/// Parse a 48-bit host ID written as 12 hex digits, optionally separated by
/// colons, dashes or spaces (`00:00:aa:01:23:45`, `0000aa012345`).
/// What a running machine takes at once among `options`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveOption {
    /// Sets up the Ethernet (see `Config::network_differs`).
    Network,
    /// The Alto's UTILOUT printer.
    UtilOut,
}

/// Whether option `key` applies while the machine runs, and how; None for
/// those read as it starts.
pub fn live_option(key: &str) -> Option<LiveOption> {
    if key.starts_with("localnet.") || key.ends_with(".boot_dir") {
        Some(LiveOption::Network)
    } else if key == "alto.utilout" {
        Some(LiveOption::UtilOut)
    } else {
        None
    }
}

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

/// `p` relative to `dir` when it lies inside it, else `p` unchanged.
pub fn relative_to(p: &Path, dir: Option<&Path>) -> PathBuf {
    let Some(dir) = dir else { return p.to_path_buf() };
    let abs = |q: &Path| std::path::absolute(q).unwrap_or_else(|_| q.to_path_buf());
    match abs(p).strip_prefix(abs(dir)) {
        Ok(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        _ => p.to_path_buf(),
    }
}

/// `p` as the configuration file has it.  One inside the machine folder
/// `dir` is written with `/`, which Windows reads too, so that the folder
/// works on every system it is copied to.
fn written(p: &Path, dir: Option<&Path>) -> String {
    let p = relative_to(p, dir);
    let relative = p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir));
    if relative {
        p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    } else {
        p.display().to_string()
    }
}

/// File selectors stored in the machine-specific option map. Like the
/// rigid disk, paths inside the machine folder travel with its profile.
fn map_option_paths(key: &str, value: &str, map: impl Fn(&Path) -> String) -> String {
    let one = |path: &str| map(Path::new(path));
    match key {
        "alto.trident0" | "alto.trident1" | "alto.trident2" | "alto.trident3" |
        "alto.trident4" | "alto.trident5" | "alto.trident6" | "alto.trident7" |
        "alto.disk1" | "alto.boot_dir" | "dorado.boot_dir" | "dolphin.boot_dir" if !value.is_empty() => one(value),
        "dorado.alto_add" | "dolphin.alto_add" => value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(one).collect::<Vec<_>>().join(","),
        _ => value.to_owned(),
    }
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
        cfg.resolve_paths();
        cfg.adopt_trident_rigid_disk();
        (cfg, warnings)
    }

    /// Set one key (as found in `section` of the file, or given on the command
    /// line as `section.key=value`).
    pub fn set(&mut self, section: &str, key: &str, v: &str) -> Result<(), String> {
        let key_l = key.to_ascii_lowercase().replace('-', "_");
        let bad = || format!("bad value '{v}' for {section}.{key}");
        let path = |v: &str| if v.is_empty() { None } else { Some(PathBuf::from(v)) };
        let section = if section == "machine" { "system" } else { section };
        // Values may be quoted, TOML style.
        let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
        match (section, key_l.as_str()) {
            ("system", "type") => self.model = Model::from_name(v).ok_or_else(bad)?,
            ("system", "name") => self.name = v.to_string(),
            ("alto", "system_type") => {
                crate::machine::alto::SystemType::parse(v).ok_or_else(bad)?.store(self);
            }
            ("alto", "ram") => {
                // A legacy command-line override can also select the original
                // 1K or 3K machine on a profile saved with system_type.
                self.options.remove("alto.system_type");
                self.options.insert("alto.ram".into(), v.to_string());
            }
            ("dolphin", "import_alto") => {
                self.options.insert("dolphin.import_alto".into(), parse_bool(v).ok_or_else(bad)?.to_string());
            }
            ("x860", "page") => crate::machine::x860::Page::from_key(v).ok_or_else(bad)?.store(self),
            // Older profiles have a mirror root, which nothing uses.
            ("localnet", "archive_dir") => {}
            ("localnet", "time_offset") => {
                ClockOffset::parse(v).ok_or_else(bad)?;
                self.options.insert("localnet.time_offset".into(), v.to_string());
            }
            ("dorado" | "dolphin" | "alto" | "localnet" | "viewboard", k) => {
                self.options.insert(format!("{section}.{k}"), v.to_string());
            }
            ("system", "memory") => {
                let kw: usize = v.trim_end_matches(|c: char| c.is_alphabetic()).trim().parse().map_err(|_| bad())?;
                if kw == 0 || kw > MAX_MEMORY_KW || !kw.is_multiple_of(128) {
                    return Err(format!("{section}.{key}: memory must be 128..{MAX_MEMORY_KW} KW in steps of 128"));
                }
                self.memory_kw = kw;
            }
            ("system", "host_id") => self.host_id = parse_host_id(v).ok_or_else(bad)?,
            ("system", "speed_limit") => self.speed_limit = SpeedLimit::parse(v).ok_or_else(bad)?,
            ("system", "start") => self.start = parse_bool(v).ok_or_else(bad)?,
            // Older configurations; the ROM directory is located automatically now.
            ("system", "rom_dir") => {}
            ("system", "print_server") => self.print_server = parse_bool(v).ok_or_else(bad)?,
            ("system", "headless") => self.headless = parse_bool(v).ok_or_else(bad)?,
            ("system", "control_store") => {
                let kw: usize = v.trim_end_matches(|c: char| c.is_alphabetic()).trim().parse().map_err(|_| bad())?;
                if !matches!(kw, 4 | 8 | 12 | 16) {
                    return Err(format!("{section}.{key}: control store must be 4, 8, 12 or 16 KW"));
                }
                self.control_store_kw = kw;
            }
            ("disks", "rigid") => self.hard_disk = path(v),
            ("disks", "controller") => {
                self.trident_controller = match v.to_ascii_lowercase().as_str() {
                    "rigid" | "" => false,
                    "trident" | "large-disk" => true,
                    _ => return Err(bad()),
                }
            }
            ("disks", k) if trident_unit_key(k).is_some() => self.trident_disks[trident_unit_key(k).unwrap()] = path(v),
            ("disks", "floppy") => self.floppy = path(v),
            ("disks", "floppy2") => self.floppy2 = path(v),
            ("disks", "floppy_write_protect") => self.floppy_write_protect = parse_bool(v).ok_or_else(bad)?,
            ("disks", "fast_disks") => self.fast_disks = parse_bool(v).ok_or_else(bad)?,
            ("network", "interface") => {
                self.net_interface = match v.to_ascii_lowercase().as_str() {
                    "none" | "" => NetInterface::None,
                    "nethub" => NetInterface::NetHub,
                    "local" => NetInterface::Local,
                    "pcap" => NetInterface::Pcap,
                    _ => return Err(bad()),
                }
            }
            ("network", "nethub_host") => self.nethub_host = v.to_string(),
            ("network", "nethub_port") => self.nethub_port = v.parse().map_err(|_| bad())?,
            ("network", "pcap_device") => self.pcap_device = v.to_string(),
            ("serial", "rs232") => {
                crate::host::serial::Link::check(v).map_err(|e| format!("{section}.{key}: {e}"))?;
                self.rs232 = v.to_string();
            }
            ("serial", "baud") => {
                let b: u32 = v.parse().map_err(|_| bad())?;
                if !crate::machine::bitline::BAUD_RATES.contains(&b) {
                    return Err(bad());
                }
                self.line_baud = b;
            }
            ("serial", "dce") => {
                crate::host::serial::Link::check(v).map_err(|e| format!("{section}.{key}: {e}"))?;
                self.dce = v.to_string();
            }
            ("time", "mode") => {
                self.tod_mode = TodMode::from_key(v).ok_or_else(bad)?;
                if matches!(v.to_ascii_lowercase().as_str(), "host-y2k" | "y2k") {
                    self.tod_offset = ClockOffset::Y2K;
                }
            }
            ("time", "offset") => self.tod_offset = ClockOffset::parse(v).ok_or_else(bad)?,
            ("time", "date_time") | ("time", "fixed") => self.tod_date_time = DateTime::parse(v).ok_or_else(bad)?,
            // Older files: the date of the "date" mode.
            ("time", "date") => {
                let d = DateTime::parse(v).ok_or_else(bad)?;
                self.tod_date_time = DateTime { year: d.year, month: d.month, day: d.day, ..self.tod_date_time };
            }
            ("display", "scale") => {
                let scale: f32 = v.trim_end_matches(['x', '×']).parse().map_err(|_| bad())?;
                if !scale.is_finite() {
                    return Err(bad());
                }
                self.display.scale = scale.clamp(0.5, 5.0);
            }
            // Older configurations only offered stretching in full screen.
            ("display", "fullscreen_stretch") => self.display.preserve_aspect_ratio = !parse_bool(v).ok_or_else(bad)?,
            ("display", "free_stretch") => self.display.free_stretch = parse_bool(v).ok_or_else(bad)?,
            ("display", "preserve_aspect_ratio") => self.display.preserve_aspect_ratio = parse_bool(v).ok_or_else(bad)?,
            ("display", "status_bar") => self.display.status_bar = parse_bool(v).ok_or_else(bad)?,
            ("display", "filter") => self.display.linear = match v.to_ascii_lowercase().as_str() {
                "nearest" => false,
                "linear" => true,
                _ => return Err(bad()),
            },
            ("display", "slow_phosphor") => self.slow_phosphor = parse_bool(v).ok_or_else(bad)?,
            ("boot", "device") => self.boot = BootDevice::from_key(v).ok_or_else(bad)?,
            ("6085", "eeprom") => self.eeprom = path(v),
            ("6085", "boot_rom") => self.boot_rom = path(v),
            ("6085", "installed_memory") => {
                self.installed_memory = if v.trim().eq_ignore_ascii_case("auto") {
                    None
                } else {
                    Some(crate::machine::daybreak::sysconfig::memory_code(v).ok_or_else(bad)?)
                }
            }
            ("6085", k) => self.daybreak.set(k, v)?,
            _ => return Err(format!("unknown setting {section}.{key}")),
        }
        Ok(())
    }

    /// The configuration file text.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let dir = self.dir();
        // A value is one line of the file: a line end inside one (pasted
        // into a name, or in a file's name) would start another setting.
        let one_line = |v: &str| v.replace(['\r', '\n'], " ");
        let p = |p: &Option<PathBuf>| one_line(&p.as_ref().map(|p| written(p, dir.as_deref())).unwrap_or_default());
        let _ = writeln!(s, "# Dunnock machine configuration. Paths are relative to this file.");
        let _ = writeln!(s, "\n[machine]");
        let _ = writeln!(s, "name = {}", one_line(&self.name));
        let _ = writeln!(s, "type = {}", self.model.key());
        let _ = writeln!(s, "memory = {}", self.memory_kw);
        let _ = writeln!(s, "host_id = {}", format_host_id(self.host_id));
        let _ = writeln!(s, "speed_limit = {}", self.speed_limit.label().to_lowercase());
        let _ = writeln!(s, "start = {}", self.start);
        let _ = writeln!(s, "print_server = {}", self.print_server);
        if self.headless {
            let _ = writeln!(s, "headless = true");
        }
        let _ = writeln!(s, "control_store = {}", self.control_store_kw);
        let _ = writeln!(s, "\n[disks]");
        let _ = writeln!(s, "rigid = {}", p(&self.hard_disk));
        if self.trident_controller || self.trident_disks.iter().any(Option::is_some) {
            let _ = writeln!(s, "controller = {}", if self.trident_controller { "trident" } else { "rigid" });
            for (unit, disk) in self.trident_disks.iter().enumerate() {
                if disk.is_some() {
                    let _ = writeln!(s, "trident{unit} = {}", p(disk));
                }
            }
        }
        let _ = writeln!(s, "floppy = {}", p(&self.floppy));
        let _ = writeln!(s, "floppy2 = {}", p(&self.floppy2));
        let _ = writeln!(s, "floppy_write_protect = {}", self.floppy_write_protect);
        let _ = writeln!(s, "fast_disks = {}", self.fast_disks);
        let _ = writeln!(s, "\n[network]");
        let iface = match self.net_interface {
            NetInterface::None => "none",
            NetInterface::NetHub => "nethub",
            NetInterface::Local => "local",
            NetInterface::Pcap => "pcap",
        };
        let _ = writeln!(s, "interface = {iface}");
        let _ = writeln!(s, "nethub_host = {}", one_line(&self.nethub_host));
        let _ = writeln!(s, "nethub_port = {}", self.nethub_port);
        let _ = writeln!(s, "pcap_device = {}", one_line(&self.pcap_device));
        let _ = writeln!(s, "\n[serial]");
        let _ = writeln!(s, "rs232 = {}", one_line(&self.rs232));
        let _ = writeln!(s, "dce = {}", one_line(&self.dce));
        let _ = writeln!(s, "baud = {}", self.line_baud);
        let _ = writeln!(s, "\n[time]");
        let _ = writeln!(s, "mode = {}", self.tod_mode.key());
        let _ = writeln!(s, "offset = {}", self.tod_offset);
        let _ = writeln!(s, "date_time = {}", self.tod_date_time);
        let _ = writeln!(s, "\n[display]");
        let _ = writeln!(s, "scale = {}", self.display.scale);
        let _ = writeln!(s, "free_stretch = {}", self.display.free_stretch);
        let _ = writeln!(s, "preserve_aspect_ratio = {}", self.display.preserve_aspect_ratio);
        let _ = writeln!(s, "filter = {}", if self.display.linear { "linear" } else { "nearest" });
        let _ = writeln!(s, "status_bar = {}", self.display.status_bar);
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
        let _ = writeln!(
            s,
            "installed_memory = {}",
            self.installed_memory.and_then(crate::machine::daybreak::sysconfig::memory_key).unwrap_or("auto")
        );
        self.daybreak.write(&mut s);
        let mut last = "";
        for (k, v) in &self.options {
            let Some((sec, key)) = k.split_once('.') else { continue };
            if sec != last {
                let _ = writeln!(s, "\n[{sec}]");
                last = sec;
            }
            let value = map_option_paths(k, v, |path| written(path, dir.as_deref()));
            let _ = writeln!(s, "{key} = {}", one_line(&value));
        }
        s
    }

    /// The folder holding the configuration file, which relative paths in
    /// it are taken from.
    pub fn dir(&self) -> Option<PathBuf> {
        let d = self.path.as_ref()?.parent()?;
        Some(if d.as_os_str().is_empty() { PathBuf::from(".") } else { d.to_path_buf() })
    }

    /// Make the file's relative paths absolute: relative to the file's own
    /// folder, or (configurations written before machine folders, where
    /// that finds nothing) to the current directory.
    fn resolve_paths(&mut self) {
        let Some(dir) = self.dir() else { return };
        let resolve = |p: &Path| {
            if p.is_relative() {
                let joined = dir.join(p);
                if joined.exists() || !p.exists() {
                    return joined;
                }
            }
            p.to_path_buf()
        };
        for p in self.paths_mut() {
            *p = resolve(p);
        }
        for (key, value) in &mut self.options {
            *value = map_option_paths(key, value, |p| resolve(p).display().to_string());
        }
    }

    /// The disk and ROM image paths of the typed settings.
    pub fn paths_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        [&mut self.hard_disk, &mut self.floppy, &mut self.floppy2, &mut self.eeprom, &mut self.boot_rom].into_iter().chain(self.trident_disks.iter_mut()).flatten()
    }

    /// Every file the configuration names: disks, floppies and ROM images.
    pub fn files(&self) -> Vec<PathBuf> {
        let files = std::cell::RefCell::new(self.clone().paths_mut().map(std::mem::take).collect::<Vec<_>>());
        for (key, value) in self.options.iter().filter(|(key, _)| !key.ends_with(".boot_dir")) {
            let _ = map_option_paths(key, value, |p| {
                files.borrow_mut().push(p.to_path_buf());
                String::new()
            });
        }
        files.into_inner()
    }

    /// The disk images a machine made from this configuration writes to,
    /// apart from its floppies: the rigid disk and the packs, which stay in
    /// until it is reset (see `media::ImageLocks`).
    pub fn packs(&self) -> Vec<PathBuf> {
        let packs = self.options.iter().filter(|(key, value)| (key.starts_with("alto.trident") || *key == "alto.disk1") && !value.is_empty());
        std::iter::once(&self.hard_disk).chain(&self.trident_disks).flatten().cloned().chain(packs.map(|(_, value)| PathBuf::from(value))).collect()
    }

    /// Every disk image the machine writes to: the packs and the floppies.
    pub fn images(&self) -> Vec<PathBuf> {
        self.packs().into_iter().chain(self.floppies()).collect()
    }

    /// The image in one of the machine's floppy drives; none for a drive
    /// this model does not have.
    pub fn floppy_in(&self, drive: FloppyDrive) -> Option<&Path> {
        let image = match drive {
            FloppyDrive::First => &self.floppy,
            FloppyDrive::Second => &self.floppy2,
        };
        image.as_deref().filter(|_| self.model.floppy_drives().contains(&drive))
    }

    pub fn floppy_mut(&mut self, drive: FloppyDrive) -> &mut Option<PathBuf> {
        match drive {
            FloppyDrive::First => &mut self.floppy,
            FloppyDrive::Second => &mut self.floppy2,
        }
    }

    /// The images in the machine's floppy drives.
    pub fn floppies(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.model.floppy_drives().iter().filter_map(|drive| self.floppy_in(*drive).map(Path::to_path_buf))
    }

    /// Whether the machine uses the 8010's large-disk (Trident) controller.
    pub fn uses_trident(&self) -> bool {
        self.model == Model::Dandelion && self.trident_controller
    }

    /// An 8010 rigid disk that is a Trident pack becomes Trident unit 0
    /// (configurations from before multi-drive support, `--hd` and new
    /// disks made as the rigid disk): the large-disk controller is
    /// selected, and the pack moves to unit 0 unless that unit is taken.
    pub fn adopt_trident_rigid_disk(&mut self) {
        if self.model != Model::Dandelion {
            return;
        }
        let Some(hd) = self.hard_disk.as_deref() else { return };
        if !crate::machine::dandelion::trident::is_trident_image(hd) {
            return;
        }
        self.trident_controller = true;
        if self.trident_disks[0].is_none() {
            self.trident_disks[0] = self.hard_disk.take();
        }
    }

    /// A machine-specific setting (`section.key`), if set.
    pub fn option(&self, key: &str) -> Option<&str> {
        self.options.get(key).map(String::as_str)
    }

    pub fn model_label(&self) -> &'static str {
        if self.model == Model::Alto {
            crate::machine::alto::SystemType::from_config(self).name()
        } else {
            self.model.label()
        }
    }

    /// The machine's name, or its model's when it has none.
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() { self.model_label().to_string() } else { self.name.clone() }
    }

    /// Write the configuration back to the file it came from (or `path`).
    pub fn save(&self, path: Option<&Path>) -> std::io::Result<()> {
        let path = path.map(Path::to_path_buf).or_else(|| self.path.clone()).unwrap_or_else(Config::default_path);
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        // Paths are written relative to the file being written.
        let text = Config { path: Some(path.clone()), ..self.clone() }.to_text();
        crate::host::media::write_atomic(&path, text.as_bytes())
    }

    /// Where the guest's clock starts, in Unix seconds of local time.
    pub fn tod_start_unix(&self) -> i64 {
        let now = DateTime::now().unix_seconds();
        match self.tod_mode {
            TodMode::Host => now,
            TodMode::Offset => self.tod_offset.apply(now),
            TodMode::Fixed => self.tod_date_time.unix_seconds(),
        }
    }

    /// The time-of-day clock's power-up value, in Xerox time.  It is GMT:
    /// the software adds its own time zone to it.
    pub fn tod_seconds(&self) -> Option<u32> {
        Some(self.tod_seconds_in_zone(host_utc_offset()))
    }

    /// `tod_seconds` for a host `east` seconds ahead of GMT.
    fn tod_seconds_in_zone(&self, east: i64) -> u32 {
        (self.tod_start_unix() - east + XEROX_EPOCH_OFFSET).clamp(0, u32::MAX as i64) as u32
    }

    pub fn host_mac(&self) -> [u8; 6] {
        let mut m = [0u8; 6];
        for (i, b) in m.iter_mut().enumerate() {
            *b = (self.host_id >> ((5 - i) * 8)) as u8;
        }
        m
    }

    /// The machine's alternate boot, as the key `Model::alternate_boots`
    /// gives it: the 8010's and ViewBoards' boot device, the Dolphin's
    /// keyboard boot selection, the Alto's and Dorado's power-on keys.
    pub fn alternate_boot(&self) -> String {
        match self.model {
            Model::Dolphin => match self.option("dolphin.boot").map(str::trim) {
                None | Some("") => "default".into(),
                Some(b) => b.to_ascii_lowercase(),
            },
            Model::Dorado => self.option("dorado.boot_keys").unwrap_or("").trim().to_ascii_uppercase(),
            Model::Alto => self.option("alto.boot_keys").unwrap_or("").trim().to_ascii_uppercase(),
            m if m.is_viewboard() => match self.boot {
                BootDevice::Floppy | BootDevice::FloppyDiagnostics => BootDevice::Floppy.key().into(),
                BootDevice::Ethernet | BootDevice::EthernetDiagnostics | BootDevice::AlternateEthernet => BootDevice::Ethernet.key().into(),
                _ => BootDevice::Default.key().into(),
            },
            _ => self.boot.key().into(),
        }
    }

    /// Choose the alternate boot by its key (see `alternate_boot`).
    pub fn set_alternate_boot(&mut self, key: &str) {
        match self.model {
            Model::Dolphin => {
                self.options.insert("dolphin.boot".into(), key.into());
            }
            Model::Dorado => {
                self.options.insert("dorado.boot_keys".into(), key.into());
            }
            Model::Alto => {
                self.options.insert("alto.boot_keys".into(), key.into());
            }
            _ => {
                if let Some(b) = BootDevice::from_key(key) {
                    self.boot = b;
                }
            }
        }
    }

    /// The alternate boot's name, if the machine has one.
    pub fn alternate_boot_label(&self) -> Option<&'static str> {
        let key = self.alternate_boot();
        let boots = self.model.alternate_boots();
        boots.iter().find(|b| b.key == key).or(boots.first()).map(|b| b.label)
    }

    /// The options that set up the machine's Ethernet: the services
    /// prefix (`localnet.*`) and the startup file folders (`*.boot_dir`).
    fn network_options(&self) -> impl Iterator<Item = (&String, &String)> {
        self.options.iter().filter(|(k, _)| live_option(k) == Some(LiveOption::Network))
    }

    /// Whether the machine's Ethernet is attached differently in `other`:
    /// another interface, hub or adapter, or other local services.
    pub fn network_differs(&self, other: &Config) -> bool {
        self.net_interface != other.net_interface
            || self.nethub_host != other.nethub_host
            || self.nethub_port != other.nethub_port
            || self.pcap_device != other.pcap_device
            || !self.network_options().eq(other.network_options())
    }

    /// Whether `other` changes what a running machine takes at once
    /// (`Machine::reconnect`): the host ends of its serial lines, its
    /// Ethernet and its printers, and the disk speed cap.
    pub fn live_differs(&self, other: &Config) -> bool {
        self.rs232 != other.rs232
            || self.dce != other.dce
            || self.line_baud != other.line_baud
            || self.print_server != other.print_server
            || self.fast_disks != other.fast_disks
            || self.network_differs(other)
            || self.option("alto.utilout") != other.option("alto.utilout")
    }

    /// This configuration with what a running machine takes at once
    /// (`live_differs`) taken from `other`.
    pub fn with_live_from(&self, other: &Config) -> Config {
        let mut options = self.options.clone();
        options.retain(|k, _| live_option(k).is_none());
        options.extend(other.options.iter().filter(|(k, _)| live_option(k).is_some()).map(|(k, v)| (k.clone(), v.clone())));
        Config {
            rs232: other.rs232.clone(),
            dce: other.dce.clone(),
            line_baud: other.line_baud,
            print_server: other.print_server,
            fast_disks: other.fast_disks,
            net_interface: other.net_interface,
            nethub_host: other.nethub_host.clone(),
            nethub_port: other.nethub_port,
            pcap_device: other.pcap_device.clone(),
            options,
            ..self.clone()
        }
    }

    /// Whether `other` changes what the machine is built with or reads
    /// as it starts, which takes effect at the next reset.
    pub fn restart_differs(&self, other: &Config) -> bool {
        let at_start = |c: &Config| c.options.iter().filter(|(k, _)| live_option(k).is_none()).map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>();
        self.model != other.model
            || self.memory_kw != other.memory_kw
            || self.host_id != other.host_id
            || self.daybreak != other.daybreak
            || self.eeprom != other.eeprom
            || self.boot_rom != other.boot_rom
            // The guest reads the clock as it boots and keeps its own time.
            || self.tod_mode != other.tod_mode
            || self.tod_offset != other.tod_offset
            || self.tod_date_time != other.tod_date_time
            || self.control_store_kw != other.control_store_kw
            || self.installed_memory != other.installed_memory
            || self.hard_disk != other.hard_disk
            || self.trident_controller != other.trident_controller
            || self.trident_disks != other.trident_disks
            || at_start(self) != at_start(other)
    }

    /// The network attachment as `crate::host::net::open_link` takes it.
    pub fn network_spec(&self) -> String {
        match self.net_interface {
            NetInterface::None => "none".into(),
            NetInterface::NetHub => format!("nethub:{}:{}", self.nethub_host, self.nethub_port),
            NetInterface::Local => "local".into(),
            NetInterface::Pcap => format!("pcap:{}", self.pcap_device),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The split between what a running machine takes and what waits for
    /// a reset: each setting is on exactly one side.
    #[test]
    fn lines_and_services_apply_live_and_the_machine_s_build_waits() {
        let base = Config::default();
        let mut live = base.clone();
        live.rs232 = "listen:2300".into();
        live.dce = "console".into();
        live.print_server = true;
        live.fast_disks = true;
        live.net_interface = NetInterface::Local;
        live.options.insert("localnet.pup_boot".into(), "true".into());
        live.options.insert("alto.utilout".into(), "hytype".into());
        assert!(base.live_differs(&live) && !base.restart_differs(&live));
        let mut built = base.clone();
        built.memory_kw += 128;
        built.options.insert("alto.memory_switch".into(), "alternate".into());
        assert!(base.restart_differs(&built) && !base.live_differs(&built));
        // The running machine's configuration takes only the live part.
        let both = Config { memory_kw: built.memory_kw, ..live.clone() };
        let taken = base.with_live_from(&both);
        assert!(!taken.live_differs(&both) && !taken.restart_differs(&base));
        assert_eq!(taken.option("localnet.pup_boot"), Some("true"));
    }

    /// Every model's configuration reads back as it was written, and a
    /// line end in a value (pasted into a name) cannot start a setting
    /// of its own.
    #[test]
    fn every_model_round_trips_and_a_value_stays_on_its_line() {
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-models-{}", std::process::id()));
        for model in Model::ALL {
            let f = dir.join(format!("{}.cfg", model.key()));
            let mut c = Config { model, name: "Desk\n[disks]\nrigid = /etc/passwd".into(), ..Config::default() };
            c.options.insert("alto.boot_keys".into(), "BS\rtype = alto".into());
            c.save(Some(&f)).unwrap();
            let (d, warnings) = Config::load(&f);
            assert!(warnings.is_empty(), "{model:?}: {warnings:?}");
            assert_eq!((d.model, d.hard_disk.clone()), (model, None), "{model:?}");
            assert_eq!(d.name, "Desk [disks] rigid = /etc/passwd");
            d.save(Some(&f)).unwrap();
            let (again, _) = Config::load(&f);
            assert_eq!(again.to_text(), d.to_text(), "{model:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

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
    fn a_machine_that_adds_the_hosts_zone_to_its_clock_shows_the_time_that_was_set() {
        let set = DateTime::new(1998, 12, 26, 9, 41, 0);
        let c = Config { tod_mode: TodMode::Fixed, tod_date_time: set, ..Config::default() };
        for hours in [3, 0, -8] {
            let east = hours * 3600;
            let gmt = c.tod_seconds_in_zone(east) as i64 - XEROX_EPOCH_OFFSET;
            assert_eq!(DateTime::from_unix(gmt + east), set, "GMT{hours:+}");
        }
    }

    #[test]
    fn clock_offsets() {
        let o = ClockOffset::parse("-28y +1mo -1d 2h").unwrap();
        assert_eq!(o, ClockOffset { years: -28, months: 1, days: -1, hours: 2, minutes: 0, seconds: 0 });
        assert_eq!(ClockOffset::parse(&o.to_string()), Some(o));
        // 2024-01-31 + 1 month = 2024-02-29 (the month's last day).
        let t = DateTime::new(2024, 1, 31, 12, 0, 0).unix_seconds();
        let one_month = ClockOffset { months: 1, ..Default::default() };
        assert_eq!(DateTime::from_unix(one_month.apply(t)), DateTime::new(2024, 2, 29, 12, 0, 0));
        // 28 years back keeps the weekday.
        let back = ClockOffset::Y2K.apply(t);
        assert_eq!(back.div_euclid(86_400).rem_euclid(7), t.div_euclid(86_400).rem_euclid(7));
        assert_eq!(ClockOffset::parse("3x"), None);
    }

    #[test]
    fn the_860s_screen_round_trips_and_no_other_name_is_taken() {
        use crate::machine::x860::Page;
        let file = std::env::temp_dir().join(format!("dunnock-860-{}.cfg", std::process::id()));
        for (key, page) in [("partial", Page::Partial), ("Full", Page::Full)] {
            let mut cfg = Config { model: Model::X860, ..Default::default() };
            cfg.set("x860", "page", key).unwrap();
            cfg.save(Some(&file)).unwrap();
            let (loaded, warnings) = Config::load(&file);
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(Page::from_config(&loaded), page);
        }
        std::fs::remove_file(file).unwrap();
        assert!(Config::default().set("x860", "page", "half").is_err());
    }

    #[test]
    fn alto_system_types_round_trip_and_accept_legacy_ram_settings() {
        use crate::machine::alto::SystemType;
        let mut cfg = Config { model: Model::Alto, ..Default::default() };
        assert_eq!(SystemType::from_config(&cfg), SystemType::Ram3K);
        let file = std::env::temp_dir().join(format!("dunnock-alto-{}.cfg", std::process::id()));
        for ty in SystemType::ALL {
            cfg.set("alto", "system_type", ty.key()).unwrap();
            cfg.save(Some(&file)).unwrap();
            let (loaded, warnings) = Config::load(&file);
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(SystemType::from_config(&loaded), ty);
            assert_eq!(loaded.model_label(), ty.name());
            assert_eq!(ty.memory_banks(&loaded), if ty == SystemType::AltoI { 1 } else { 4 });
        }
        std::fs::remove_file(file).unwrap();
        assert!(cfg.set("alto", "system_type", "unknown").is_err());
        cfg.set("alto", "ram", "1k").unwrap();
        assert_eq!(SystemType::from_config(&cfg), SystemType::Ram1K);
        cfg.set("alto", "ram", "3k").unwrap();
        assert_eq!(SystemType::from_config(&cfg), SystemType::Ram3K);
    }

    #[test]
    fn config_round_trips() {
        let mut c = Config::default();
        c.set("display", "scale", "2x").unwrap();
        c.set("display", "fullscreen_stretch", "true").unwrap();
        assert_eq!(c.display.scale, 2.);
        assert!(!c.display.preserve_aspect_ratio);
        assert!(c.set("display", "scale", "NaN").is_err());
        c.set("display", "scale", "1.25").unwrap();
        assert!(c.set("serial", "baud", "1234").is_err());
        c.set("serial", "baud", "1200").unwrap();
        c.display.free_stretch = true;
        c.display.linear = true;
        c.display.status_bar = false;
        c.model = Model::Daybreak;
        c.host_id = 0x0000_aa00_1234;
        c.net_interface = NetInterface::NetHub;
        c.nethub_host = "hub".into();
        c.nethub_port = 4000;
        c.tod_mode = TodMode::Fixed;
        c.tod_offset = ClockOffset { days: 3, hours: -2, ..ClockOffset::Y2K };
        c.hard_disk = Some("vp.img".into());
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-{}", std::process::id()));
        let f = dir.join("t.cfg");
        c.options.insert("alto.disk1".into(), "drive1.dsk".into());
        c.options.insert("dorado.alto_add".into(), "Lisp.run,My Files/AltoD1MC.eb".into());
        c.options.insert("dolphin.boot_dir".into(), "boot".into());
        c.set("localnet", "time_offset", "-40y+2d").unwrap();
        assert!(c.set("localnet", "time_offset", "40x").is_err());
        c.save(Some(&f)).unwrap();
        let (d, w) = Config::load(&f);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(Path::new(d.option("alto.disk1").unwrap()), dir.join("drive1.dsk"));
        assert_eq!(Path::new(d.option("dolphin.boot_dir").unwrap()), dir.join("boot"));
        assert_eq!(d.option("dorado.alto_add").unwrap(), format!("{},{}", dir.join("Lisp.run").display(), dir.join("My Files/AltoD1MC.eb").display()));
        assert_eq!(d.line_baud, 1200);
        assert_eq!(d.to_text(), c.to_text());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pcap_attachment_round_trips() {
        let mut c = Config::default();
        c.set("network", "interface", "pcap").unwrap();
        c.set("network", "pcap_device", r"\Device\NPF_{0A1B2C3D-0000-1111-2222-333344445555}").unwrap();
        assert_eq!(c.net_interface, NetInterface::Pcap);
        assert_eq!(c.network_spec(), r"pcap:\Device\NPF_{0A1B2C3D-0000-1111-2222-333344445555}");
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-pcap-{}", std::process::id()));
        let f = dir.join("t.cfg");
        c.save(Some(&f)).unwrap();
        let (d, w) = Config::load(&f);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(d.net_interface, NetInterface::Pcap);
        assert_eq!(d.pcap_device, c.pcap_device);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn trident_units_round_trip() {
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-trident-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("disks")).unwrap();
        // Only the header is looked at.
        std::fs::write(dir.join("disks/a.dsk"), b"DUNTRID1\x01").unwrap();
        std::fs::write(dir.join("disks/b.dsk"), b"DUNTRID1\x02").unwrap();
        let f = dir.join("t.cfg");
        let mut c = Config { model: Model::Dandelion, path: Some(f.clone()), ..Config::default() };
        c.hard_disk = Some(dir.join("q2040.rd"));
        c.trident_controller = true;
        c.trident_disks[0] = Some(dir.join("disks/a.dsk"));
        c.trident_disks[3] = Some(dir.join("disks/b.dsk"));
        c.save(None).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("controller = trident\ntrident0 = disks/a.dsk\ntrident3 = disks/b.dsk\n"), "{text}");
        let (d, w) = Config::load(&f);
        assert!(w.is_empty(), "{w:?}");
        assert!(d.uses_trident());
        assert_eq!(d.trident_disks, [Some(dir.join("disks/a.dsk")), None, None, Some(dir.join("disks/b.dsk"))]);
        // The rigid disk is kept for going back to it.
        assert_eq!(d.hard_disk, Some(dir.join("q2040.rd")));
        assert_eq!(d.to_text(), c.to_text());
        // Rigid mode keeps the Trident packs too.
        let mut e = d.clone();
        e.trident_controller = false;
        e.save(None).unwrap();
        let (e2, _) = Config::load(&f);
        assert!(!e2.uses_trident());
        assert_eq!(e2.trident_disks, d.trident_disks);
        assert!(c.clone().set("disks", "trident4", "x").is_err());
        assert!(c.clone().set("disks", "controller", "smd").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_trident_rigid_disk_becomes_unit_0() {
        let dir = std::env::temp_dir().join(format!("dunnock-cfg-trident-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("t300.dsk"), b"DUNTRID1\x02").unwrap();
        std::fs::write(dir.join("q2040.rd"), [0u8; 16]).unwrap();
        let f = dir.join("old.cfg");
        // A configuration from before multi-drive support.
        std::fs::write(&f, "[machine]\ntype = 8010\n[disks]\nrigid = t300.dsk\n").unwrap();
        let (c, w) = Config::load(&f);
        assert!(w.is_empty(), "{w:?}");
        assert!(c.uses_trident());
        assert_eq!(c.trident_disks[0], Some(dir.join("t300.dsk")));
        assert_eq!(c.hard_disk, None);
        // Saving writes it in the new form.
        c.save(None).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("rigid = \ncontroller = trident\ntrident0 = t300.dsk\n"), "{text}");
        // A rigid disk image stays the rigid disk; other machines are left alone.
        std::fs::write(&f, "[machine]\ntype = 8010\n[disks]\nrigid = q2040.rd\n").unwrap();
        let (c, _) = Config::load(&f);
        assert!(!c.uses_trident());
        assert_eq!(c.hard_disk, Some(dir.join("q2040.rd")));
        std::fs::write(&f, "[machine]\ntype = 1132\n[disks]\nrigid = t300.dsk\n").unwrap();
        let (c, _) = Config::load(&f);
        assert!(!c.trident_controller && c.hard_disk.is_some());
        // With unit 0 taken, the controller is selected and the rigid disk left as it is.
        let mut c = Config { model: Model::Dandelion, hard_disk: Some(dir.join("t300.dsk")), ..Config::default() };
        c.trident_disks[0] = Some(dir.join("other.dsk"));
        c.adopt_trident_rigid_disk();
        assert!(c.uses_trident());
        assert_eq!(c.trident_disks[0], Some(dir.join("other.dsk")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_ids() {
        assert_eq!(parse_host_id("00:00:aa:01:23:45"), Some(0xaa012345));
        assert_eq!(parse_host_id("0000AA012345"), Some(0xaa012345));
        assert_eq!(format_host_id(0xaa012345), "00:00:aa:01:23:45");
        assert_eq!(parse_host_id("1234567890abc"), None);
    }

    fn rom_layout(name: &str, dirs: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("dunnock-roms-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in dirs {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        root
    }

    #[test]
    fn bundled_windows_roms_next_to_the_executable() {
        let root = rom_layout("windows", &["Dunnock/roms"]);
        let exe = root.join("Dunnock/Dunnock.exe");
        assert_eq!(bundled_rom_dir(&exe), Some(root.join("Dunnock/roms")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bundled_macos_roms_in_contents_resources() {
        let root = rom_layout("macos", &["Dunnock.app/Contents/MacOS", "Dunnock.app/Contents/Resources/roms"]);
        let exe = root.join("Dunnock.app/Contents/MacOS/dunnock");
        assert_eq!(bundled_rom_dir(&exe), Some(root.join("Dunnock.app/Contents/Resources/roms")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bundled_linux_roms_under_the_unix_prefix() {
        let root = rom_layout("linux", &["AppDir/usr/bin", "AppDir/usr/share/dunnock/roms"]);
        let exe = root.join("AppDir/usr/bin/dunnock");
        assert_eq!(bundled_rom_dir(&exe), Some(root.join("AppDir/usr/share/dunnock/roms")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn files_are_all_the_disks_and_roms_a_configuration_names() {
        let mut c = Config::default();
        for (section, key, value) in [
            ("machine", "type", "alto"),
            ("disks", "rigid", "a.dsk"),
            ("disks", "floppy", "b.imd"),
            ("alto", "disk1", "c.dsk"),
            ("alto", "boot_dir", "boot"),
        ] {
            c.set(section, key, value).unwrap();
        }
        let mut files = c.files();
        files.sort();
        assert_eq!(files, ["a.dsk", "b.imd", "c.dsk"].map(PathBuf::from));
    }

    #[test]
    fn source_tree_roms_are_the_fallback() {
        let root = rom_layout("source", &["target/release", "roms"]);
        let exe = root.join("target/release/dunnock");
        assert_eq!(resolve_rom_dir(Some(&exe), None), root.join("roms"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bundled_roms_win_over_source_tree_roms() {
        let root = rom_layout("priority", &["Dunnock/roms", "checkout/roms"]);
        let exe = root.join("Dunnock/Dunnock.exe");
        assert_eq!(resolve_rom_dir(Some(&exe), Some(&root.join("checkout"))), root.join("Dunnock/roms"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn source_root_is_used_when_no_bundled_roms_are_found() {
        let root = rom_layout("source-root", &["Dunnock", "checkout/roms"]);
        let exe = root.join("Dunnock/Dunnock.exe");
        assert_eq!(resolve_rom_dir(Some(&exe), Some(&root.join("checkout"))), root.join("checkout/roms"));
        let _ = std::fs::remove_dir_all(root);
    }
}
