//! Xerox Dorado (D1): processor, memory system, IFU and I/O.

pub mod baseboard;
pub mod cpu;
pub mod display;
pub mod devices;
pub mod disk;
pub mod eb;
pub mod ether;
pub mod genio;
pub mod ifu;
pub mod io;
pub mod mb;
pub mod mem;
pub mod system;

use cpu::Cpu;

/// Load an .eb image into the control store, IFUM and RM.
pub fn load_image(cpu: &mut Cpu, img: &eb::Image) {
    for it in &img.items {
        match *it {
            eb::Item::Im { addr, word } => cpu.im[addr as usize & 0o7777] = word,
            eb::Item::Ifum { addr, lh, rh } => {
                let i = (((addr >> 8) & 3) as usize) << 8 | (addr & 0xFF) as usize;
                cpu.ifu.ifum_lh[i] = lh;
                cpu.ifu.ifum_rh[i] = rh;
            }
            eb::Item::Rm { addr, value } => cpu.rm[addr as usize & 0xFF] = value,
        }
    }
}

#[cfg(test)]
mod tests;
