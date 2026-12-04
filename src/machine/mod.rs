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
