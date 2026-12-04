//! 80186-specific instructions checked against the SingleStepTests 80286
//! real-mode suite (<https://github.com/SingleStepTests/80286>,
//! `v1_real_mode/*.MOO.gz`).  There is no published 80186 suite, and the 286
//! in real mode implements the 186 additions (PUSHA/POPA, BOUND, PUSH imm,
//! IMUL imm, INS/OUTS, shifts by imm8, ENTER/LEAVE) and the 5-bit shift-count
//! mask the same way.
//!
//! Data is downloaded into `target/sst/80286/` on first use (`SST_OFFLINE=1`
//! to disable; missing files are skipped).  Each 286 test ends with an
//! injected `HLT`, so the expected IP is the final IP minus one.
//!
//! Excluded as 286-specific: tests touching memory above 1 MB (the 286 has
//! 24 address lines; the 80186 wraps at 1 MB), tests raising exceptions other
//! than 0/5/6 (the 286's segment-limit #GP/#SS at offset FFFFh; the 80186
//! wraps within the segment), INS/OUTS with DX in the 80186 PCB window
//! (FF00h-FFFFh), and the /6 forms of C0/C1/D2/D3 (undocumented).  Bits 12-15
//! of FLAGS differ between the CPUs and are ignored, as are flags marked
//! undefined in the suite's metadata.

mod common;

use common::*;
use dunnock::cpu::i80186::*;

const URL: &str = "https://raw.githubusercontent.com/SingleStepTests/80286/main/v1_real_mode";

#[derive(Default, Debug, Clone)]
struct State {
    regs: [Option<u16>; 14],
    ram: Vec<(u32, u8)>,
}

#[derive(Default, Debug)]
struct Test {
    idx: u32,
    name: String,
    init: State,
    fin: State,
    flags_mask: Option<u16>,
    excp: Option<(u8, u32)>,
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn chunks(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut v = Vec::new();
    let mut o = 0;
    while o + 8 <= b.len() {
        let id = &b[o..o + 4];
        let len = u32le(b, o + 4) as usize;
        let end = (o + 8 + len).min(b.len());
        v.push((id, &b[o + 8..end]));
        o = end;
    }
    v
}

fn parse_regs(p: &[u8]) -> [Option<u16>; 14] {
    let mask = u16::from_le_bytes([p[0], p[1]]);
    let mut r = [None; 14];
    let mut o = 2;
    for (i, slot) in r.iter_mut().enumerate() {
        if mask & (1 << i) != 0 {
            *slot = Some(u16::from_le_bytes([p[o], p[o + 1]]));
            o += 2;
        }
    }
    r
}

fn parse_state(p: &[u8], t_mask: &mut Option<u16>) -> State {
    let mut s = State::default();
    for (id, d) in chunks(p) {
        match id {
            b"REGS" => s.regs = parse_regs(d),
            b"RMSK" => {
                if let Some(m) = parse_regs(d)[13] {
                    *t_mask = Some(m);
                }
            }
            b"RAM " => {
                let n = u32le(d, 0) as usize;
                for i in 0..n {
                    let o = 4 + i * 5;
                    s.ram.push((u32le(d, o), d[o + 4]));
                }
            }
            _ => {}
        }
    }
    s
}

fn parse_moo(b: &[u8]) -> (Option<u16>, Vec<Test>) {
    let mut file_mask = None;
    let mut tests = Vec::new();
    for (id, d) in chunks(b) {
        match id {
            b"RMSK" => file_mask = parse_regs(d)[13],
            b"TEST" => {
                let mut t = Test {
                    idx: u32le(d, 0),
                    ..Default::default()
                };
                let mut m = None;
                for (sid, sd) in chunks(&d[4..]) {
                    match sid {
                        b"NAME" => {
                            let n = u32le(sd, 0) as usize;
                            t.name = String::from_utf8_lossy(&sd[4..4 + n]).into_owned();
                        }
                        b"INIT" => t.init = parse_state(sd, &mut m),
                        b"FINA" => t.fin = parse_state(sd, &mut m),
                        b"EXCP" => t.excp = Some((sd[0], u32le(sd, 1))),
                        _ => {}
                    }
                }
                t.flags_mask = m;
                tests.push(t);
            }
            _ => {}
        }
    }
    (file_mask, tests)
}

// MOO register order: ax bx cx dx cs ss ds es sp bp si di ip flags.
fn set_regs(c: &mut I80186, r: &[Option<u16>; 14]) {
    let g = |i: usize| r[i].unwrap_or(0);
    c.regs[AX] = g(0);
    c.regs[BX] = g(1);
    c.regs[CX] = g(2);
    c.regs[DX] = g(3);
    c.sregs[CS] = g(4);
    c.sregs[SS] = g(5);
    c.sregs[DS] = g(6);
    c.sregs[ES] = g(7);
    c.regs[SP] = g(8);
    c.regs[BP] = g(9);
    c.regs[SI] = g(10);
    c.regs[DI] = g(11);
    c.ip = g(12);
    c.set_flags(g(13));
}

fn get_regs(c: &I80186) -> [u16; 14] {
    [
        c.regs[AX],
        c.regs[BX],
        c.regs[CX],
        c.regs[DX],
        c.sregs[CS],
        c.sregs[SS],
        c.sregs[DS],
        c.sregs[ES],
        c.regs[SP],
        c.regs[BP],
        c.regs[SI],
        c.regs[DI],
        c.ip,
        c.flags(),
    ]
}

const NAMES: [&str; 14] = [
    "ax", "bx", "cx", "dx", "cs", "ss", "ds", "es", "sp", "bp", "si", "di", "ip", "flags",
];

/// Undefined-flag mask for a file ("XX" or "XX.r") from metadata.json.
fn meta_mask(meta: &serde_json::Value, file: &str) -> u16 {
    let (op, reg) = match file.split_once('.') {
        Some((o, r)) => (o, Some(r)),
        None => (file, None),
    };
    let mut e = &meta["opcodes"][op];
    if let Some(r) = reg {
        if !e["reg"][r].is_null() {
            e = &e["reg"][r];
        }
    }
    e["flags-mask"].as_u64().unwrap_or(0xFFFF) as u16
}

fn run_file(
    cpu: &mut I80186,
    bus: &mut FlatBus,
    file: &str,
    data: &[u8],
    mmask: u16,
    verbose: usize,
) -> Tally {
    let (file_mask, tests) = parse_moo(data);
    let mut tally = Tally::default();
    let mut shown = 0;
    let is_io_string = matches!(&file[..2], "6C" | "6D" | "6E" | "6F");
    for t in &tests {
        let high = t
            .init
            .ram
            .iter()
            .chain(&t.fin.ram)
            .any(|(a, _)| *a >= 0x10_0000);
        let bad_exc = matches!(t.excp, Some((n, _)) if !matches!(n, 0 | 5 | 6));
        let pcb_port = is_io_string && t.init.regs[3].unwrap_or(0) >= 0xFF00;
        // C8 #904 (ENTER with SP=BP=FFFFh, 22 levels): the 286 copies FF00h
        // frame words where re-reading the just-pushed BP gives FFFFh; an
        // odd-stack 286 bus quirk, not 80186 behaviour.
        let quirk = file == "C8" && t.idx == 904;
        if high || bad_exc || pcb_port || quirk {
            tally.skip += 1;
            continue;
        }
        let fmask = 0x0FD5 & mmask & file_mask.unwrap_or(0xFFFF) & t.flags_mask.unwrap_or(0xFFFF);
        cpu.reset();
        set_regs(cpu, &t.init.regs);
        for &(a, v) in &t.init.ram {
            bus.mem[a as usize] = v;
        }
        let mut guard = 0;
        loop {
            cpu.step(bus);
            guard += 1;
            if !cpu.rep_pending() || guard > 100_000 {
                break;
            }
        }
        let got = get_regs(cpu);
        let mut errs = Vec::new();
        for i in 0..14 {
            let mut exp = t.fin.regs[i].or(t.init.regs[i]).unwrap_or(0);
            let mut g = got[i];
            if i == 12 {
                exp = exp.wrapping_sub(1); // injected HLT
            }
            if i == 13 {
                exp &= fmask;
                g &= fmask;
            }
            if exp != g {
                errs.push(format!("{}: exp {exp:04X} got {g:04X}", NAMES[i]));
            }
        }
        let flag_addr = t.excp.map(|(_, a)| a);
        for &(a, v) in &t.fin.ram {
            let got = bus.mem[a as usize];
            let m = match flag_addr {
                Some(fa) if a == fa => (fmask & 0xFF) as u8,
                Some(fa) if a == fa + 1 => (fmask >> 8) as u8,
                _ => 0xFF,
            };
            if v & m != got & m {
                errs.push(format!("ram[{a:05X}]: exp {v:02X} got {got:02X}"));
            }
        }
        for &(a, _) in t.init.ram.iter().chain(&t.fin.ram) {
            bus.mem[a as usize] = 0;
        }
        let (ss, sp) = (cpu.sregs[SS], cpu.regs[SP]);
        for i in 0..8u16 {
            bus.mem[lin(ss, sp.wrapping_add(i)) as usize] = 0;
        }
        if errs.is_empty() {
            tally.pass += 1;
        } else {
            tally.fail += 1;
            if shown < verbose {
                shown += 1;
                eprintln!("  FAIL {file} #{} '{}': {}", t.idx, t.name, errs.join("; "));
            }
        }
    }
    tally
}

#[test]
fn sst_80286_real_mode_186_opcodes() {
    let dir = data_dir("80286");
    let mut files: Vec<String> = [
        "60", "61", "62", "68", "69", "6A", "6B", "6C", "6D", "6E", "6F", "C8", "C9",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for op in ["C0", "C1", "D2", "D3"] {
        for r in [0, 1, 2, 3, 4, 5, 7] {
            files.push(format!("{op}.{r}"));
        }
    }
    if let Ok(s) = std::env::var("SST_FILES_286") {
        files = s.split(',').map(|x| x.trim().to_string()).collect();
    }
    if !ensure_file(&dir, URL, "metadata.json") {
        eprintln!("SingleStepTests 80286 data unavailable; skipping");
        return;
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("metadata.json")).unwrap()).unwrap();
    let verbose: usize = std::env::var("SST_VERBOSE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut cpu = I80186::new();
    let mut bus = FlatBus::new();
    let mut total = Tally::default();
    let mut failed = Vec::new();
    let mut ran = 0;
    for file in &files {
        let name = format!("{file}.MOO.gz");
        if !ensure_file(&dir, URL, &name) {
            eprintln!("{file:>5}: data unavailable");
            continue;
        }
        let t = run_file(
            &mut cpu,
            &mut bus,
            file,
            &gunzip(&dir.join(&name)),
            meta_mask(&meta, file),
            verbose,
        );
        ran += 1;
        let n = t.pass + t.fail;
        eprintln!(
            "{file:>5}: {:>5}/{:<5} pass ({:6.2}%), {} skipped",
            t.pass,
            n,
            100.0 * t.pass as f64 / n.max(1) as f64,
            t.skip
        );
        if t.fail > 0 {
            failed.push(file.clone());
        }
        total.pass += t.pass;
        total.fail += t.fail;
        total.skip += t.skip;
    }
    eprintln!(
        "80286 real-mode (186 opcodes): {ran} files, {} pass, {} fail, {} skipped; failing: {failed:?}",
        total.pass, total.fail, total.skip
    );
    assert_eq!(total.fail, 0, "failing files: {failed:?}");
}
