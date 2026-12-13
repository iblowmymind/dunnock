//! Xerox Alto II: the microcoded processor and its standard devices,
//! written from the Alto Hardware Manual and the Alto II PROM dumps.

pub mod cpu;
pub mod disk;
pub mod display;
pub mod ether;
pub mod io;
pub mod rom;
pub mod system;

#[cfg(test)]
mod tests;
