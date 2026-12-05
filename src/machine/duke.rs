//! Xerox 6085-2 ("Duke").
//!
//! The 6085-2 is the 6085 with three boards replaced (IOP-2, DCM-2, MPB-2),
//! and the software tells it apart from a 6085 only by what those boards
//! report. Everything else is the Daybreak model; the differences, all from
//! the Xerox sources (mesa-archive APilot 15.0.1/15.2, AMesa 15.0):
//!
//! * IOP-2 boot ROM: a 32 KB EPROM at F8000h (`ROB2Duke.hex`, built from the
//!   same B2 sources as the 6085's 16 KB V2 ROM).
//! * Machine ID: port 80h reads bits 6-5 = 10 and echoes control-register
//!   bit 0800h on input bit 1000h (`MesaUpDn.asm` ReadMachineType: Duke = 4).
//! * Clock: the 80186 and the Mesa-bus 8254 run from 10 MHz instead of 8
//!   (Pilot's Duke constants: 1280 us per hundred pulses, 40 ms ticks).
//! * MPB-2: 16K control store, four 4K banks (`CPDefs.mesa`); Pilot 15 loads
//!   12K (`MesaDuke12K.db`). EEPROM control-store code 4 (one-hot).
//! * DCM-2: 4.0 MB, EEPROM memory code 0Ch.

use crate::config::Config;
use std::io;

pub fn create(cfg: &Config) -> io::Result<Box<dyn super::Machine>> {
    Ok(Box::new(super::daybreak::Daybreak::new(cfg)?))
}
