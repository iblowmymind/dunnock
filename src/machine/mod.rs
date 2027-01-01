//! The emulated machines and the interface front ends use to drive them.

pub mod alto;
pub mod alto_keyboard;
pub mod bitline;
pub mod altoconv;
pub mod ctl;
pub mod key_watch;
pub mod pace;
pub mod sched;
mod typist;
pub use typist::{Input, Progress, Typist};
pub mod dandelion;
pub mod dolphin;
pub mod dorado;
pub mod daybreak;
pub mod duke;
pub mod viewboard;
pub mod x860;

use crate::host::media::floppy::{FloppyImage, FloppyType};
use crate::input::{Key, MouseButton};
use crate::video::Framebuffer;

/// The host-attachable serial ports a machine has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialPorts {
    None,
    /// One line whose bits the guest times itself (`rs232` at `line_baud`).
    BitLine,
    /// A serial port (`rs232`) and a printer port (`dce`) on UARTs.
    PortAndPrinter,
}

/// Which Xerox workstation to emulate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// Xerox 8010 / 1108 "Dandelion".
    Dandelion,
    /// Xerox 6085 / 1186 "Daybreak" (internally "Dove").
    Daybreak,
    /// Xerox 6085-2 "Duke".
    Duke,
    /// Xerox 1100 "Dolphin" (D0).
    Dolphin,
    /// Xerox 1132 "Dorado" (D1).
    Dorado,
    /// Xerox Alto I or Alto II XM.
    Alto,
    /// An XGV-PC ViewBoard, a Mesa processor on a card: I (ISA, with its
    /// own 19-inch display), II (ISA, on the PC's VGA) or III (Micro Channel).
    ViewBoard(viewboard::Variant),
    /// Xerox 860 Information Processing System, a word processor.
    X860,
}

/// A floppy drive: the only one of most machines, or the second of an 860.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloppyDrive {
    First,
    Second,
}

impl FloppyDrive {
    pub const ALL: [FloppyDrive; 2] = [FloppyDrive::First, FloppyDrive::Second];
}

/// One alternate boot: how the configuration stores it and its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AltBoot {
    pub key: &'static str,
    pub label: &'static str,
}

impl Model {
    pub const ALL: [Model; 10] = [
        Model::Alto,
        Model::Dorado,
        Model::Dolphin,
        Model::Dandelion,
        Model::Daybreak,
        Model::Duke,
        Model::ViewBoard(viewboard::Variant::One),
        Model::ViewBoard(viewboard::Variant::Two),
        Model::ViewBoard(viewboard::Variant::Three),
        Model::X860,
    ];

    /// Whether this is one of the XGV-PC's ViewBoards.
    pub fn is_viewboard(self) -> bool {
        matches!(self, Model::ViewBoard(_))
    }

    /// The machine's floppy drives.
    pub fn floppy_drives(self) -> &'static [FloppyDrive] {
        match self {
            Model::Dolphin | Model::Dorado | Model::Alto => &[],
            Model::Dandelion | Model::Daybreak | Model::Duke | Model::ViewBoard(_) => &[FloppyDrive::First],
            Model::X860 => &FloppyDrive::ALL,
        }
    }

    /// Whether the machine has a floppy drive.
    pub fn has_floppy(self) -> bool {
        !self.floppy_drives().is_empty()
    }

    /// Which drive `drive` is, as the Storage menu numbers it: the 860
    /// tells its operator of the left and the right one.
    pub fn floppy_name(self, drive: FloppyDrive) -> &'static str {
        match (self, drive) {
            (Model::X860, FloppyDrive::First) => "Left",
            (Model::X860, FloppyDrive::Second) => "Right",
            (_, FloppyDrive::First) => "0",
            (_, FloppyDrive::Second) => "1",
        }
    }

    /// Whether the machine has a rigid disk, or a controller for one.
    pub fn has_rigid_disk(self) -> bool {
        self != Model::X860
    }

    /// The floppy drive, as the Storage menu names it.
    pub fn floppy_kind(self) -> &'static str {
        match self {
            Model::Dandelion | Model::X860 => "8-inch floppy",
            m if m.is_viewboard() => "3½-inch floppy",
            _ => "5¼-inch floppy",
        }
    }

    /// The rigid disk drive, as the Storage menu names it.
    pub fn rigid_disk_kind(self) -> &'static str {
        match self {
            Model::Dolphin => "Shugart SA4000",
            Model::Dorado => "Trident",
            Model::Alto => "Diablo",
            m if m.is_viewboard() => "BTYDSK01.DSK",
            _ => "Rigid disk",
        }
    }

    /// Whether the rigid disk takes removable packs (the Dorado's Trident
    /// and the Alto's Diablo cartridges); the others are sealed drives,
    /// changed only in the machine's storage settings.
    pub fn rigid_disk_removable(self) -> bool {
        matches!(self, Model::Dorado | Model::Alto)
    }

    /// Whether the machine has an alternate boot: the 8010's boot devices,
    /// the device letter on a ViewBoard's TCALLEE command line, or the keys
    /// held at power-on on the Alto, Dolphin and Dorado.  Settings, the Machine ▸
    /// Alternate Boot menu and the overview all offer the same choices.
    pub fn has_alternate_boot(self) -> bool {
        !self.alternate_boots().is_empty()
    }

    /// The alternate boots, the normal boot first: each one's configuration
    /// key and its name.
    pub fn alternate_boots(self) -> Vec<AltBoot> {
        use crate::config::BootDevice;
        let device = |b: BootDevice| AltBoot { key: b.key(), label: b.label() };
        match self {
            Model::Dandelion => BootDevice::ALL.into_iter().map(device).collect(),
            m if m.is_viewboard() => [BootDevice::Default, BootDevice::Floppy, BootDevice::Ethernet].into_iter().map(device).collect(),
            Model::Dolphin => std::iter::once(AltBoot { key: "default", label: "Normal" })
                .chain(dolphin::BOOT_SELECTIONS.iter().map(|s| AltBoot { key: s.0, label: s.3 }))
                .collect(),
            Model::Dorado => [
                AltBoot { key: "", label: "Normal" },
                AltBoot { key: "BS QUOTE", label: "NetExec" },
                AltBoot { key: "BS RETURN X", label: "Cedar NetExec" },
            ]
                .into_iter()
                .chain(dorado::system::BOOT_KEYS.iter().map(|b| AltBoot { key: b.0, label: b.1 }))
                .collect(),
            Model::Alto => std::iter::once(AltBoot { key: "", label: "Normal" })
                .chain(alto::system::BOOT_KEYS.iter().map(|b| AltBoot { key: b.0, label: b.1 }))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The numbers of boot-button pushes that each restart the machine in
    /// their own way: the Dorado's baseboard counts them.
    pub fn boot_pushes(self) -> std::ops::RangeInclusive<u32> {
        match self {
            Model::Dorado => 1..=4,
            Model::Alto | Model::Dolphin | Model::Dandelion | Model::Daybreak | Model::Duke | Model::ViewBoard(_) | Model::X860 => std::ops::RangeInclusive::new(1, 0),
        }
    }

    /// Which serial ports the host can attach to.
    pub fn serial_ports(self) -> SerialPorts {
        match self {
            Model::Dorado | Model::X860 => SerialPorts::None,
            Model::Alto | Model::Dolphin => SerialPorts::BitLine,
            Model::Dandelion | Model::Daybreak | Model::Duke | Model::ViewBoard(_) => SerialPorts::PortAndPrinter,
        }
    }

    /// Whether the machine has a four-digit maintenance panel to show. The
    /// 6085s and ViewBoards have none: their codes appear on the screen.
    pub fn has_mp(self) -> bool {
        matches!(self, Model::Dandelion | Model::Dolphin | Model::X860)
    }

    /// The four figures of a maintenance panel code, or dashes for a dark
    /// panel. The 6085s' and the 860's codes are hexadecimal ("E599").
    pub fn mp_figures(self, code: Option<u16>) -> String {
        match (self, code) {
            (_, None) => "----".into(),
            (Model::X860, Some(code)) => format!("{code:04X}"),
            (Model::Daybreak | Model::Duke, Some(code)) => format!("{code:04x}"),
            (Model::Alto | Model::Dorado | Model::Dolphin | Model::Dandelion | Model::ViewBoard(_), Some(code)) => format!("{code:04}"),
        }
    }

    /// The name used in configuration files and on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Model::Dandelion => "8010",
            Model::Daybreak => "6085",
            Model::Duke => "6085-II",
            Model::Dolphin => "1100",
            Model::Dorado => "1132",
            Model::Alto => "alto",
            Model::ViewBoard(viewboard::Variant::One) => "viewboard1",
            Model::ViewBoard(viewboard::Variant::Two) => "viewboard2",
            Model::ViewBoard(viewboard::Variant::Three) => "viewboard3",
            Model::X860 => "860",
        }
    }

    /// The name shown in the user interface.
    pub fn label(self) -> &'static str {
        match self {
            Model::Dandelion => "Xerox 8010 (Dandelion)",
            Model::Daybreak => "Xerox 6085 (Daybreak)",
            Model::Duke => "Xerox 6085-2 (Duke)",
            Model::Dolphin => "Xerox 1100 (Dolphin)",
            Model::Dorado => "Xerox 1132 (Dorado)",
            Model::Alto => "Xerox Alto",
            Model::ViewBoard(viewboard::Variant::One) => "Xerox ViewBoard I (XGV-PC)",
            Model::ViewBoard(viewboard::Variant::Two) => "Xerox ViewBoard II (XGV-PC)",
            Model::ViewBoard(viewboard::Variant::Three) => "Xerox ViewBoard III (XGV-PC)",
            Model::X860 => "Xerox 860",
        }
    }

    pub fn from_name(s: &str) -> Option<Model> {
        match s.to_ascii_lowercase().as_str() {
            "8010" | "1108" | "dandelion" | "dlion" | "star" => Some(Model::Dandelion),
            "6085" | "1186" | "daybreak" | "dove" => Some(Model::Daybreak),
            "6085-ii" | "6085ii" | "6085-2" | "duke" => Some(Model::Duke),
            "1100" | "dolphin" | "d0" => Some(Model::Dolphin),
            "1132" | "dorado" | "d1" => Some(Model::Dorado),
            "alto" | "alto2" | "altoii" | "alto-ii" => Some(Model::Alto),
            "viewboard1" | "viewboard-i" | "viewboardi" | "vb1" | "xgv-pc" => Some(Model::ViewBoard(viewboard::Variant::One)),
            "viewboard2" | "viewboard-ii" | "viewboardii" | "vb2" => Some(Model::ViewBoard(viewboard::Variant::Two)),
            "viewboard3" | "viewboard-iii" | "viewboardiii" | "vb3" => Some(Model::ViewBoard(viewboard::Variant::Three)),
            "860" | "860ips" | "860-ips" => Some(Model::X860),
            _ => None,
        }
    }
}

/// A running workstation, as seen by a front end.
pub trait Machine: Send {
    /// Human-readable model name.
    fn name(&self) -> &'static str;
    /// Run for (approximately) `ns` nanoseconds of emulated time.
    fn run_for(&mut self, ns: u64);
    /// Run without eagerly rendering a screen. Front ends using this call
    /// must request refresh_display before reading the framebuffer.
    fn run_for_deferred(&mut self, ns: u64) {
        self.run_for(ns);
    }
    /// Current emulated time in nanoseconds.
    fn now_ns(&self) -> u64;
    fn framebuffer(&self) -> &Framebuffer;
    /// A colour monitor beside the main display, when one is fitted.
    fn colour_framebuffer(&self) -> Option<&Framebuffer> {
        None
    }
    /// Bring the framebuffer up to date (machines that render lazily).
    fn refresh_display(&mut self) {}
    fn key(&mut self, key: Key, down: bool);
    /// The key that types `c` on this keyboard, and whether with Shift.
    fn key_for(&self, c: char) -> Option<(Key, bool)> {
        Key::from_char(c)
    }
    /// The watch on the guest's reads of its keyboard; None where Dunnock
    /// cannot tell.
    fn key_watch(&self) -> Option<&crate::machine::key_watch::KeyWatch> {
        None
    }
    /// Press or release a raw keyboard code of the emulated keyboard
    /// (for keys with no host equivalent); ignored where unsupported.
    fn raw_key(&mut self, _code: u8, _down: bool) {}
    /// Write the machine's memories to PATH.* files (debugging aid).
    fn dump_memory(&mut self, _path: &str) {}
    /// Debugging: `len` bytes of the I/O processor's address space at `addr`.
    fn peek(&mut self, _addr: u32, _len: usize) -> Vec<u8> {
        Vec::new()
    }
    /// Push the boot button this many times (see `Model::boot_pushes`).
    fn push_boot_button(&mut self, _pushes: u32) {}
    /// Relative mouse motion, in the guest's units.
    fn mouse_move(&mut self, dx: i32, dy: i32);
    fn mouse_button(&mut self, button: MouseButton, down: bool);
    /// The maintenance-panel (MP) code currently displayed, if lit (see
    /// `Model::mp_figures`).
    fn mp_code(&self) -> Option<u16>;
    /// Swap the floppy disk in one of `Model::floppy_drives` (None ejects).
    fn insert_floppy(&mut self, _drive: FloppyDrive, _floppy: Option<FloppyImage>) -> std::io::Result<()> {
        Ok(())
    }
    /// The file the floppy in `drive` is saved to, which is not always
    /// the one it was loaded from (see `FloppyImage::save_if_modified`).
    fn floppy_file(&self, _drive: FloppyDrive) -> Option<std::path::PathBuf> {
        None
    }
    /// Write what the guest has changed on its disks to their files.  The
    /// machine may run on afterwards: whoever runs it calls this from time
    /// to time, so that the host failing costs minutes of the guest's
    /// work, not the session.  The error says what could not be saved.
    fn save(&mut self) -> Result<(), String>;
    /// The machine is going away: `save`, for the last time.
    fn shutdown(&mut self) -> Result<(), String> {
        self.save()
    }
    /// One-line status for the window title / logs.
    fn status(&self) -> String;
    /// Text the guest has written to its maintenance TTY since the last call.
    fn take_tty_output(&mut self) -> Vec<u8> {
        Vec::new()
    }
    /// Characters typed at the maintenance TTY (the 8000 server terminal),
    /// or else at the first serial port set to `console`.
    fn tty_input(&mut self, bytes: &[u8]) {
        if let Some((_, pipe)) = self.consoles().first() {
            pipe.type_bytes(bytes);
        }
    }
    /// The machine's serial ports set to `console`: each port's name and
    /// the pipe a terminal window exchanges its characters through.
    fn consoles(&self) -> Vec<(&'static str, std::sync::Arc<crate::host::serial::ConsolePipe>)> {
        Vec::new()
    }
    /// What the guest said when it stopped itself (it powered off, or its
    /// host software gave up); None while it runs.
    fn halted(&self) -> Option<String> {
        None
    }
    /// The glass of the machine's scanner, if it has one, for the window
    /// to put pages on.
    fn scanner(&self) -> Option<std::sync::Arc<crate::host::scan::Glass>> {
        None
    }
    /// Take what `new` changes from `old` among the settings a running
    /// machine takes at once (`Config::live_differs`): plug the host ends
    /// of its serial lines, its Ethernet and its printers in again, and
    /// set the disk speed cap. The guest sees a cable swapped, as on the
    /// real machine. The error says what could not be plugged in.
    fn reconnect(&mut self, old: &crate::config::Config, new: &crate::config::Config) -> Result<(), String>;
    /// Hard reset (power cycle) preserving loaded media.
    fn reset(&mut self);
    /// Keyboard bell / speaker tone currently sounding, in Hz.
    fn beeper(&self) -> Option<f64> {
        None
    }
}

/// Plug serial line `what`'s host end in again if its setting changed
/// from `old` to `new`: the old end goes first, so a listening port can be
/// listened on again. A setting that cannot be opened leaves the line
/// unconnected, noted in `failures`.
pub fn replug(failures: &mut Failures, what: &str, old: &str, new: &str, link: &mut crate::host::serial::Link) {
    if old == new {
        return;
    }
    *link = crate::host::serial::Link::None;
    failures.check(what, crate::host::serial::Link::open(new).map(|l| *link = l));
}

/// Save what a machine whose emulation panicked had on its disks: the
/// guest's writes up to that point are as good as any, and for the machines
/// that write a pack back only at shutdown they are the whole session.
pub fn shutdown_after_panic(mut m: Box<dyn Machine>) -> Result<(), String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| m.shutdown())) {
        Ok(saved) => saved,
        Err(_) => {
            // Its state is too far gone to save, or to drop.
            std::mem::forget(m);
            Err("the disks could not be saved".into())
        }
    }
}

/// What a save or a reconnect could not do, gathered as it goes: one
/// failure does not stop the rest from being done.
#[derive(Default)]
pub struct Failures(Vec<String>);

impl Failures {
    /// Note `done`'s failure, if it is one, as "`what`: the error".
    pub fn check<E: std::fmt::Display>(&mut self, what: &str, done: Result<(), E>) {
        if let Err(e) = done {
            self.0.push(format!("{what}: {e}"));
        }
    }

    pub fn finish(self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(self.0.join("; "))
        }
    }
}

/// Construct the configured machine.
pub fn create(cfg: &crate::config::Config) -> std::io::Result<Box<dyn Machine>> {
    match cfg.model {
        Model::Dandelion => Ok(Box::new(dandelion::Dandelion::new(cfg)?)),
        Model::Daybreak => Ok(Box::new(daybreak::Daybreak::new(cfg)?)),
        Model::Duke => duke::create(cfg),
        Model::Dolphin => Ok(Box::new(dolphin::Dolphin::new(cfg)?)),
        Model::Dorado => Ok(Box::new(dorado::system::Dorado::new(cfg)?)),
        Model::Alto => Ok(Box::new(alto::system::Alto::new(cfg)?)),
        Model::ViewBoard(variant) => Ok(Box::new(viewboard::ViewBoard::new(variant, cfg)?)),
        Model::X860 => Ok(Box::new(x860::X860::new(cfg)?)),
    }
}

/// What a host key does on the emulated keyboard, for Help ▸ Keyboard:
/// None = not mapped, "" = the key printed on the host key, otherwise the
/// emulated key's name (lines separated by \n).
pub fn key_label(model: Model, key: Key) -> Option<&'static str> {
    match model {
        Model::Dandelion => dandelion::Dandelion::key_label(key),
        Model::Daybreak | Model::Duke => daybreak::Daybreak::key_label(key),
        Model::Dolphin | Model::Dorado | Model::Alto => alto_keyboard::key_label(key),
        Model::ViewBoard(_) => viewboard::ViewBoard::key_label(key),
        Model::X860 => x860::key_label(key),
    }
}

/// The number of the key a host key presses on `model`'s own keyboard: the
/// 8010's key code, the 6085's station, the Alto's word and bit
/// (`alto_keyboard::key_id`) or the Level V number.
pub fn key_id(model: Model, key: Key) -> Option<u16> {
    match model {
        Model::Dandelion => dandelion::Dandelion::key_code(key).map(u16::from),
        Model::Daybreak | Model::Duke => daybreak::Daybreak::key_code(key).map(u16::from),
        Model::Dolphin | Model::Dorado | Model::Alto => alto_keyboard::key_id(key),
        Model::ViewBoard(_) => viewboard::keyboard::level_v(key).map(|(n, _)| u16::from(n)),
        Model::X860 => x860::key_code(key).map(u16::from),
    }
}

/// The rigid disk types a new disk can be created as, per system:
/// (key, description).
pub fn disk_types(model: Model) -> Vec<(&'static str, String)> {
    match model {
        Model::Dandelion => vec![
            ("sa1004", "10MB Shugart SA1004 (256C/4H/16S)".to_string()),
            ("sa4008", "29MB Shugart SA4008 (202C/8H/28S)".to_string()),
            ("q2040", "42MB Quantum Q2040 (512C/8H/16S)".to_string()),
            ("q2080", "80MB Quantum Q2080 (1172C/7H/16S)".to_string()),
            ("t80", "80MB Trident T-80 (815C/5H/30S)".to_string()),
            ("t300", "300MB Trident T-300 (815C/19H/30S)".to_string()),
        ],
        Model::Daybreak | Model::Duke => daybreak::sysconfig::DRIVE_TYPES
            .iter()
            .map(|d| (d.key, d.description()))
            .collect(),
        Model::Dolphin => vec![
            ("sa4000", "29MB Shugart SA4008 (202C/8H/28S)".to_string()),
        ],
        Model::Dorado => dorado::disk::disk_types(),
        Model::Alto => alto::disk::disk_types(),
        Model::ViewBoard(_) => viewboard::DISK_SIZES.iter().map(|&mb| (viewboard::disk_key(mb), format!("{mb}MB virtual disk ({}C)", mb * 64))).collect(),
        Model::X860 => Vec::new(),
    }
}

/// The floppies that can be made for the machine's drive, the usual one first.
pub fn floppy_types(cfg: &crate::config::Config) -> &'static [FloppyType] {
    match cfg.model {
        Model::Dolphin | Model::Dorado | Model::Alto => &[],
        Model::Dandelion | Model::X860 => FloppyType::EIGHT_INCH,
        Model::Daybreak | Model::Duke if cfg.daybreak.high_density_floppy() => FloppyType::FIVE_INCH_HIGH_DENSITY,
        Model::Daybreak | Model::Duke => FloppyType::FIVE_INCH,
        Model::ViewBoard(_) => FloppyType::THREE_INCH,
    }
}

/// Whether a new-disk type of `model` is a pack for the 8010's large-disk
/// (Trident) controller rather than its rigid disk.
pub fn is_trident_disk_type(model: Model, kind: &str) -> bool {
    model == Model::Dandelion && dandelion::trident::TridentType::from_key(kind).is_some()
}

pub fn disk_types_text() -> String {
    let mut s = String::new();
    for m in [Model::Alto, Model::Dorado, Model::Dolphin, Model::Dandelion, Model::Daybreak, Model::ViewBoard(viewboard::Variant::One), Model::X860] {
        s.push_str(&format!("{}:\n", m.label()));
        for (k, d) in disk_types(m) {
            s.push_str(&format!("  {k:<10} {d}\n"));
        }
        // Both kinds that a 6085's drive can be.
        let mut cfg = crate::config::Config { model: m, ..Default::default() };
        cfg.daybreak.set("floppy0", "1.2m").expect("a kind of drive");
        for floppy in floppy_types(&cfg) {
            s.push_str(&format!("  {:<10} {} floppy\n", floppy.key, floppy.label));
        }
    }
    s
}

/// Create a new rigid disk image of type `kind` for `model` at `path`.
/// 8010 packs start blank (the installer formats them, as on Darkstar);
/// 6085 packs are low-level formatted as the diagnostics' formatter leaves
/// them, ready for the installer to partition.
pub fn new_disk(model: Model, kind: &str, path: &std::path::Path, host_id: u64) -> Result<String, String> {
    if path.exists() {
        return Err(format!("{} already exists", path.display()));
    }
    // The pack's sequence number: when it was made.
    let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1);
    match model {
        Model::Dandelion => {
            if let Some(t) = dandelion::trident::TridentType::from_key(kind) {
                dandelion::trident::TridentPack::diag_formatted(t, host_id, seq, path).map_err(|e| e.to_string())?;
                return Ok(format!("8010 {} pack for the large-disk (TriDLion) controller, formatted with physical volume Rd0", t.label()));
            }
            let t = match kind.to_ascii_lowercase().as_str() {
                "sa1004" => dandelion::disk::DriveType::Sa1004,
                "q2040" => dandelion::disk::DriveType::Q2040,
                "q2080" => dandelion::disk::DriveType::Q2080,
                "sa4008" => dandelion::disk::DriveType::Sa4008,
                _ => return Err(format!("unknown 8010 disk type {kind} (sa1004, sa4008, q2040, q2080, t80, t300)")),
            };
            let mut d = dandelion::format::diag_formatted(t, host_id, seq, path);
            d.save().map_err(|e| e.to_string())?;
            Ok(format!("8010 {kind} pack, formatted with physical volume Rd0"))
        }
        Model::Daybreak | Model::Duke => {
            let t = daybreak::sysconfig::drive_type(kind).ok_or_else(|| format!("unknown 6085 disk type {kind} (see --list-disk-types)"))?;
            let duke = model == Model::Duke;
            let mut d = daybreak::format::diag_formatted(t, host_id, seq, duke, path);
            d.save().map_err(|e| e.to_string())?;
            Ok(if duke { format!("6085-2 {} pack, formatted for Pilot 15 (labelless, no volume yet)", t.label) } else { format!("6085 {} pack, formatted with physical volume RD0", t.label) })
        }
        Model::Dolphin => {
            // A pack fresh from formatting, as a real one comes: no boot
            // microcode, no volume.  Installing Alto or Pilot is the
            // software's job (Ethernet boot, then its installer).
            if !kind.eq_ignore_ascii_case("sa4000") {
                return Err(format!("unknown 1100 disk type {kind} (sa4000)"));
            }
            let d = dolphin::rdc::Sa4000::formatted();
            d.save_as(path).map_err(|e| e.to_string())?;
            Ok("1100 SA4000 pack, formatted, blank".to_string())
        }
        Model::Dorado => dorado::disk::new_disk(kind, path),
        Model::Alto => alto::disk::new_disk(kind, path),
        Model::ViewBoard(variant) => viewboard::new_disk(variant, kind, path),
        Model::X860 => Err("The 860 has no rigid disk".into()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_mapped_key_has_a_label() {
        use crate::input::Key::*;
        let all = [
            A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
            Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9,
            Minus, Equals, LBracket, RBracket, Semicolon, Quote, Backquote, Backslash,
            Comma, Period, Slash, Space, Return, Backspace, Tab, Escape, CapsLock,
            LShift, RShift, LCtrl, RCtrl, LMeta, RMeta, LAlt, RAlt, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
            Up, Down, Left, Right, Home, End, PageUp, PageDown, Insert, Delete,
            PrintScreen, ScrollLock, Pause, NumLock, ArrowTab,
            Kp0, Kp1, Kp2, Kp3, Kp4, Kp5, Kp6, Kp7, Kp8, Kp9, KpPlus, KpMinus, KpMultiply, KpDivide, KpPeriod, KpEnter,
        ];
        for k in all {
            for model in Model::ALL {
                // The arrows are no keys of the 860: they move a finger on its CAT.
                let on_the_cat = model == Model::X860 && matches!(k, Up | Down | Left | Right);
                assert_eq!(key_label(model, k).is_some(), key_id(model, k).is_some() || on_the_cat, "{model:?} {k:?}");
            }
        }
    }

    use super::*;

    /// Every machine with a floppy drive can be given a new floppy, and
    /// stands with one in it; the others are offered none.
    #[test]
    fn every_floppy_drive_takes_a_new_floppy() {
        let dir = std::env::temp_dir().join(format!("dunnock-floppy-types-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for model in Model::ALL {
            let mut cfg = crate::config::Config { model, ..Default::default() };
            assert_eq!(floppy_types(&cfg).is_empty(), !model.has_floppy(), "{model:?}");
            cfg.daybreak.set("floppy0", "1.2m").unwrap();
            for (i, kind) in floppy_types(&cfg).iter().enumerate() {
                let path = dir.join(format!("{model:?}{i}.imd"));
                kind.create(&path).unwrap();
                let mut machine = create(&cfg).unwrap();
                machine.insert_floppy(FloppyDrive::First, Some(FloppyImage::open(&path, false).unwrap())).unwrap();
                machine.run_for(5_000_000);
                machine.save().unwrap();
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn alternate_boot_is_on_all_but_the_6085s() {
        for model in Model::ALL {
            let expect = matches!(model, Model::Dandelion | Model::Dolphin | Model::Dorado | Model::Alto) || model.is_viewboard();
            assert_eq!(model.has_alternate_boot(), expect, "{model:?}");
        }
    }

    #[test]
    fn every_alternate_boot_round_trips() {
        for model in Model::ALL {
            let boots = model.alternate_boots();
            if let Some(first) = boots.first() {
                assert_eq!(first.label, "Normal", "{model:?}");
                assert_eq!(crate::config::Config { model, ..Default::default() }.alternate_boot_label(), Some("Normal"), "{model:?}");
            }
            for b in boots {
                let mut cfg = crate::config::Config { model, ..Default::default() };
                cfg.set_alternate_boot(b.key);
                assert_eq!(cfg.alternate_boot(), b.key, "{model:?}");
                assert_eq!(cfg.alternate_boot_label(), Some(b.label), "{model:?}");
            }
        }
    }

    #[test]
    fn new_6085_disks_keep_their_drive_type() {
        let dir = std::env::temp_dir().join(format!("dunnock-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for key in ["st4026", "tm702", "xt2190", "fx-mr535"] {
            let p = dir.join(format!("{key}.rd"));
            new_disk(Model::Daybreak, key, &p, 0xaa012345).unwrap();
            let t = daybreak::sysconfig::drive_type(key).unwrap();
            let d = daybreak::rdc::RigidDrive::load(&p, daybreak::rdc::Geometry::M1325, None).unwrap();
            assert_eq!(d.geom, t.geometry(), "{key}");
            assert_eq!(daybreak::sysconfig::drive_type_for(d.geom, d.code).map(|t| t.key), Some(key));
            assert!(d.is_formatted(0) && d.is_formatted(t.geometry().total_sectors() - 1));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
