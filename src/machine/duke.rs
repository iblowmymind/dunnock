//! Xerox 6085-II "Duke".
//!
//! The Duke is the later 6085 board set (codename Duke, Daybreak microcode
//! 15.x).  It is architecturally a Daybreak descendant: same 80186-class IOP
//! "Opie" environment with a revised CP (larger control store, faster memory)
//! and the 6085-II software set (XWS 3.x "6085-2" disks).  It is reserved
//! here so the multisystem plumbing (model selection, configuration, media)
//! already accounts for it; the machine itself is not yet emulated.

use crate::config::Config;
use std::io;

/// What a Duke implementation will need beyond the Daybreak.
pub const NOTES: &str = "6085-II (Duke) emulation is not implemented yet. \
It will reuse the Daybreak IOP/device model with a Duke CP (8K control store, \
Duke 15.x microcode) once firmware dumps for the 6085-II board are available.";

pub fn create(_cfg: &Config) -> io::Result<Box<dyn super::Machine>> {
    Err(io::Error::new(io::ErrorKind::Unsupported, NOTES))
}
