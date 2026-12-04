//! Runs classic 8080/8085 CPU test programs on the 8085 core under a minimal
//! CP/M environment (BDOS functions 2 and 9 only).
//!
//! Test programs in `tests/data/` (CP/M .COM images):
//! * `TST8080.COM`  – Microcosm Associates 8080/8085 CPU diagnostic (1980).
//! * `8080PRE.COM`  – Ian Bartholomew / Frank Cringle preliminary exerciser.
//! * `CPUTEST.COM`  – SuperSoft Associates Diagnostics II CPU test.
//! * `8085EXM.COM`  – Ian Bartholomew's 8085 port of Frank Cringle's
//!   instruction exerciser, with CRCs taken from real 8085 silicon
//!   (flag mask 0xD5, so the undocumented V/K bits and bit 3 are ignored).
//!   From altairclone.com/downloads/cpu_tests (GPL, like the original zexlax).
//!
//! The first three come from the superzazu/8080 repository.

use dunnock::cpu::i8085::I8085;
use dunnock::cpu::Bus8085;

struct CpmBus {
    mem: Vec<u8>,
}

impl Bus8085 for CpmBus {
    fn mem_read(&mut self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }
    fn mem_write(&mut self, addr: u16, value: u8) {
        self.mem[addr as usize] = value;
    }
    fn io_read(&mut self, _port: u8) -> u8 {
        0
    }
    fn io_write(&mut self, _port: u8, _value: u8) {}
}

/// Load `image` at 0x0100 and run it until it warm-boots (jumps to 0x0000).
/// Returns the console output and the number of T-states executed.
fn run_cpm(image: &[u8], max_tstates: u64) -> (String, u64) {
    let mut mem = vec![0u8; 0x10000];
    mem[0x0100..0x0100 + image.len()].copy_from_slice(image);
    // 0x0000: warm boot -> HLT.  0x0005: BDOS entry -> RET (calls are
    // intercepted below).  0x0006/7 hold the top of the TPA for programs
    // that set SP from it.
    mem[0x0000] = 0x76;
    mem[0x0005] = 0xC9;
    mem[0x0006] = 0x00;
    mem[0x0007] = 0xFE;
    let mut bus = CpmBus { mem };

    let mut cpu = I8085::new();
    cpu.set_pc(0x0100);
    cpu.set_sp(0xFE00);

    let mut out = String::new();
    let mut tstates: u64 = 0;
    loop {
        match cpu.pc() {
            0x0000 => break,
            0x0005 => {
                let r = cpu.regs();
                match r.c {
                    2 => out.push(r.e as char),
                    9 => {
                        let mut addr = u16::from_be_bytes([r.d, r.e]);
                        loop {
                            let ch = bus.mem[addr as usize];
                            if ch == b'$' {
                                break;
                            }
                            out.push(ch as char);
                            addr = addr.wrapping_add(1);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        tstates += cpu.step(&mut bus) as u64;
        assert!(
            !cpu.halted(),
            "CPU halted at {:04X}; output so far:\n{out}",
            cpu.pc()
        );
        assert!(tstates < max_tstates, "timed out; output so far:\n{out}");
    }
    (out, tstates)
}

fn image(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("reading {path}: {e}"))
}

#[test]
fn tst8080() {
    let (out, _) = run_cpm(&image("TST8080.COM"), 10_000_000);
    println!("{out}");
    assert!(out.contains("CPU IS OPERATIONAL"), "{out}");
}

#[test]
fn pre8080() {
    let (out, _) = run_cpm(&image("8080PRE.COM"), 10_000_000);
    println!("{out}");
    assert!(out.contains("8080 Preliminary tests complete"), "{out}");
    assert!(!out.to_lowercase().contains("error"), "{out}");
}

/// CPUTEST was written for the 8080, where bit 1 of the PSW always reads 1.
/// On the 8085 that bit is the (undocumented) V flag, so the one check that
/// looks at it fails on real 8085 silicon as well.  Accept failures that are
/// confined to bits 1 and 5 (V and K) of the flag register; anything else is
/// an error.
#[test]
fn cputest() {
    let (out, _) = run_cpm(&image("CPUTEST.COM"), 1_000_000_000);
    println!("{out}");
    assert!(out.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ"), "{out}");
    assert!(out.contains("CPU IS 8080/8085"), "{out}");
    assert!(out.contains("END TIMING TEST"), "{out}");

    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    let mut flag_only_failures = 0;
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("REGISTER ") && line.contains(" CONTAINS ") {
            let rest = &line["REGISTER ".len()..];
            assert!(rest.starts_with("f CONTAINS "), "non-flag failure:\n{out}");
            let hex = |s: &str| u8::from_str_radix(s.trim_end_matches('H'), 16).unwrap();
            let got = hex(rest.rsplit(' ').next().unwrap());
            let want = hex(lines[i + 1].rsplit(' ').next().unwrap());
            assert_eq!(
                got & !0x22,
                want & !0x22,
                "documented flag mismatch:\n{out}"
            );
            flag_only_failures += 1;
        }
    }
    if out.contains("CPU FAILED") {
        let count = out
            .lines()
            .find_map(|l| l.trim().strip_prefix("ERROR COUNT "))
            .map(|c| usize::from_str_radix(c.trim_end_matches('H'), 16).unwrap())
            .unwrap();
        assert_eq!(count, flag_only_failures, "{out}");
    }
}

/// About 24 billion T-states: a few seconds in release builds.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow without optimisation; run with --release"
)]
fn exm8085() {
    let (out, t) = run_cpm(&image("8085EXM.COM"), 100_000_000_000);
    println!("{out}\n({t} T-states)");
    assert!(out.contains("Tests complete"), "{out}");
    assert!(!out.contains("ERROR"), "{out}");
    assert_eq!(out.matches("PASS!").count(), 25, "{out}");
}
