//! The emulated machines and the interface front ends use to drive them.

pub mod dandelion;
pub mod daybreak;
pub mod duke;

use crate::input::{Key, MouseButton};
use crate::video::Framebuffer;

/// Which Xerox workstation to emulate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// Xerox 8010 / 1108 "Dandelion".
    Dandelion,
    /// Xerox 6085 / 1186 "Daybreak" (internally "Dove").
    Daybreak,
    /// Xerox 6085-II "Duke" (reserved; not yet emulated).
    Duke,
}

impl Model {
    pub const ALL: [Model; 3] = [Model::Dandelion, Model::Daybreak, Model::Duke];

    /// The name used in configuration files and on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Model::Dandelion => "8010",
            Model::Daybreak => "6085",
            Model::Duke => "6085-II",
        }
    }

    /// The name shown in the user interface.
    pub fn label(self) -> &'static str {
        match self {
            Model::Dandelion => "Xerox 8010 (Dandelion)",
            Model::Daybreak => "Xerox 6085 (Daybreak)",
            Model::Duke => "Xerox 6085-II (Duke) - not yet emulated",
        }
    }

    pub fn from_name(s: &str) -> Option<Model> {
        match s.to_ascii_lowercase().as_str() {
            "8010" | "1108" | "dandelion" | "dlion" | "star" => Some(Model::Dandelion),
            "6085" | "1186" | "daybreak" | "dove" => Some(Model::Daybreak),
            "6085-ii" | "6085ii" | "6085-2" | "duke" => Some(Model::Duke),
            _ => None,
        }
    }
}

/// A running workstation, as seen by a front end.
/// Host chords shared by the machines: Ctrl together with Meta (Win/Cmd)
/// is the Xerox AGAIN key.  Ctrl and Meta on their own are not keys.
#[derive(Default)]
pub struct Chords {
    ctrl: u8,
    meta: u8,
    again: bool,
}

impl Chords {
    /// Feed a host key.  Returns `Some(down)` when AGAIN goes down or up.
    pub fn again(&mut self, key: Key, down: bool) -> Option<bool> {
        let count = match key {
            Key::LCtrl | Key::RCtrl => &mut self.ctrl,
            Key::LMeta | Key::RMeta => &mut self.meta,
            _ => return None,
        };
        *count = if down { (*count + 1).min(2) } else { count.saturating_sub(1) };
        let both = self.ctrl > 0 && self.meta > 0;
        if both != self.again {
            self.again = both;
            return Some(both);
        }
        None
    }

    pub fn is_chord_key(key: Key) -> bool {
        matches!(key, Key::LCtrl | Key::RCtrl | Key::LMeta | Key::RMeta)
    }
}

pub trait Machine {
    /// Human-readable model name.
    fn name(&self) -> &'static str;
    /// Run for (approximately) `ns` nanoseconds of emulated time.
    fn run_for(&mut self, ns: u64);
    /// Current emulated time in nanoseconds.
    fn now_ns(&self) -> u64;
    fn framebuffer(&self) -> &Framebuffer;
    /// Bring the framebuffer up to date (machines that render lazily).
    fn refresh_display(&mut self) {}
    fn key(&mut self, key: Key, down: bool);
    /// Press or release a raw keyboard code of the emulated keyboard
    /// (for keys with no host equivalent); ignored where unsupported.
    fn raw_key(&mut self, _code: u8, _down: bool) {}
    /// Write the machine's memories to PATH.* files (debugging aid).
    fn dump_memory(&mut self, _path: &str) {}
    fn mouse_move(&mut self, dx: i32, dy: i32);
    /// Absolute pointer position in framebuffer coordinates, for machines whose
    /// guest software can be steered to it; default falls back to relative motion.
    fn mouse_button(&mut self, button: MouseButton, down: bool);
    /// The maintenance-panel (MP) code currently displayed, if lit.
    fn mp_code(&self) -> Option<u16>;
    /// Swap the floppy disk (None ejects).
    fn insert_floppy(&mut self, path: Option<&std::path::Path>) -> std::io::Result<()>;
    /// Flush disks and other persistent state.
    fn shutdown(&mut self);
    /// One-line status for the window title / logs.
    fn status(&self) -> String;
    /// Text the guest has written to its maintenance TTY since the last call.
    fn take_tty_output(&mut self) -> Vec<u8> {
        Vec::new()
    }
    /// Hard reset (power cycle) preserving loaded media.
    fn reset(&mut self);
    /// Keyboard bell / speaker tone currently sounding, in Hz.
    fn beeper(&self) -> Option<f64> {
        None
    }
}

/// Construct the configured machine.
pub fn create(cfg: &crate::config::Config) -> std::io::Result<Box<dyn Machine>> {
    match cfg.model {
        Model::Dandelion => Ok(Box::new(dandelion::Dandelion::new(cfg)?)),
        Model::Daybreak => Ok(Box::new(daybreak::Daybreak::new(cfg)?)),
        Model::Duke => duke::create(cfg),
    }
}

/// What a host key does on the emulated keyboard, for Help ▸ Keyboard:
/// None = not mapped, "" = the key printed on the host key, otherwise the
/// emulated key's name (lines separated by \n).
pub fn key_label(model: Model, key: Key) -> Option<&'static str> {
    match model {
        Model::Dandelion => dandelion::Dandelion::key_label(key),
        Model::Daybreak | Model::Duke => daybreak::Daybreak::key_label(key),
    }
}

/// The rigid disk types a new disk can be created as, per system:
/// (key, description).
pub fn disk_types(model: Model) -> Vec<(&'static str, String)> {
    match model {
        Model::Dandelion => vec![
            ("sa1004", "10MB Shugart SA1004 (256 cyl, 4 heads)".to_string()),
            ("q2040", "40MB Quantum Q2040 (512 cyl, 8 heads)".to_string()),
            ("q2080", "80MB Quantum Q2080 (1172 cyl, 7 heads)".to_string()),
        ],
        Model::Daybreak | Model::Duke => daybreak::sysconfig::DRIVE_TYPES
            .iter()
            .map(|d| {
                (d.key, format!("{} ({} cyl, {} heads, {} sectors, {:.1} MB formatted)", d.label, d.cylinders, d.heads, d.sectors, d.capacity() as f64 / 1e6))
            })
            .collect(),
    }
}

pub fn disk_types_text() -> String {
    let mut s = String::new();
    for m in [Model::Dandelion, Model::Daybreak] {
        s.push_str(&format!("{}:\n", m.label()));
        for (k, d) in disk_types(m) {
            s.push_str(&format!("  {k:<10} {d}\n"));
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
    match model {
        Model::Dandelion => {
            let t = match kind.to_ascii_lowercase().as_str() {
                "sa1004" => dandelion::disk::DriveType::Sa1004,
                "q2040" => dandelion::disk::DriveType::Q2040,
                "q2080" => dandelion::disk::DriveType::Q2080,
                _ => return Err(format!("unknown 8010 disk type {kind} (sa1004, q2040, q2080)")),
            };
            let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1);
            let mut d = dandelion::format::diag_formatted(t, host_id, seq, path);
            d.save().map_err(|e| e.to_string())?;
            Ok(format!("8010 {kind} pack, formatted with physical volume Rd0"))
        }
        Model::Daybreak | Model::Duke => {
            let t = daybreak::sysconfig::drive_type(kind).ok_or_else(|| format!("unknown 6085 disk type {kind} (see --list-disk-types)"))?;
            let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1);
            let mut d = daybreak::format::diag_formatted(t, host_id, seq, path);
            d.save().map_err(|e| e.to_string())?;
            Ok(format!("6085 {} pack, formatted with physical volume RD0", t.label))
        }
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
            LShift, RShift, LAlt, RAlt, F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
            Up, Down, Left, Right, Home, End, PageUp, PageDown, Insert, Delete,
            PrintScreen, ScrollLock, Pause, NumLock,
        ];
        for k in all {
            assert_eq!(super::dandelion::Dandelion::key_label(k).is_some(), super::dandelion::Dandelion::key_code_for_test(k).is_some(), "8010 {k:?}");
            assert_eq!(super::daybreak::Daybreak::key_label(k).is_some(), super::daybreak::Daybreak::key_code_for_test(k).is_some(), "6085 {k:?}");
        }
    }

    use super::*;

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
