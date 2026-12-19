//! Dunnock, an emulator of Xerox workstations: the Alto, the Dorado and
//! Dolphin, the 8010 and 6085, and the XGV-PC's ViewBoards.
//!
//! The crate in layers, each using only those below it:
//!
//! * [`frontend`]: the manager and machine windows, and the control
//!   console on standard input (which also serves a headless run)
//! * [`library`] and [`config`]: the machines the user has set up, one
//!   folder and one configuration file each
//! * [`machine`]: the emulated workstations behind one trait, `Machine`,
//!   with the processors they share in [`cp`] (the Mesa processor) and
//!   [`cpu`] (the Intel ones in their I/O processors)
//! * [`localnet`]: what ties a machine to the file, boot, name and time
//!   servers on its Ethernet, which Drongo (`crates/drongo`) will run;
//!   a stub until then
//! * [`host`]: the host's end of a machine's devices (disk images,
//!   network and serial links, printers, the scanner)
//! * [`input`] and [`video`]: the keys, buttons and picture that pass
//!   between a machine and whoever runs it

pub mod config;
pub mod cp;
pub mod cpu;
pub mod frontend;
pub mod host;
pub mod input;
pub mod library;
pub mod machine;
pub mod localnet;
pub mod video;
