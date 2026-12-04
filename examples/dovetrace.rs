//! Debug: step the 6085 and print IOP addresses.
use dunnock::config::Config;
use dunnock::machine::Model;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let skip: u64 = a[1].parse().unwrap();
    let n: u64 = a[2].parse().unwrap();
    let mut cfg = Config::default();
    cfg.model = Model::Daybreak;
    cfg.rom_dir = "roms".into();
    let mut m = dunnock::machine::daybreak::Daybreak::new(&cfg).unwrap();
    for _ in 0..skip { m.step(); }
    let mut last = 0;
    for _ in 0..n {
        let pc = m.iop.pc();
        if pc != last + 1 || true { print!("{:05x} ", pc); }
        last = pc;
        m.step();
    }
    println!("\nhalted={} flags={:04x} regs={:04x?} sregs={:04x?}", m.iop.halted(), m.iop.flags(), m.iop.regs, m.iop.sregs);
}
