//! The host's end of the emulated devices: what a machine's disks, wires
//! and paper are made of on the computer running it.  Machines call down
//! into these; nothing here knows about a particular machine or about the
//! frontend.
//!
//! * [`media`]: disk and floppy images, saving them whole, holding them
//!   against other machines
//! * [`net`]: Ethernet links (a NetHub, a host adapter, none)
//! * [`serial`]: serial links (TCP, a file, a printer, a console window)
//! * [`print`](mod@print): printers and the queue of finished jobs
//! * [`scan`]: the page on a scanner's glass
//! * [`terminal`]: the terminal Dunnock was started from
//! * [`clock`]: host time that stops while the machine is paused

pub use drongo::clock;
pub mod media;
pub mod net;
pub mod print;
pub mod scan;
pub mod serial;
pub mod terminal;
