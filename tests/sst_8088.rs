//! SingleStepTests 8088 (v2) conformance run against the 80186 core.
//!
//! Data: <https://github.com/SingleStepTests/8088> `v2/*.json.gz`, downloaded
//! with curl into `target/sst/8088/` on first use (set `SST_OFFLINE=1` to
//! never download; missing files are skipped).  By default a representative
//! subset of opcode files is run; `SST_ALL=1` runs every file listed in the
//! suite's `metadata.json`.  `SST_FILES=00,F7.6,...` selects files.
//!
//! The suite was captured on an 8088.  Documented 8088-vs-80186 differences
//! are excluded rather than counted as failures:
//!
//! * 60-6F, C0, C1, C8, C9: 80186 instructions (aliases on the 8088);
//! * D0-D3 /6: `SETMO`/`SETMOC` on the 8088, `SHL` on the 80186;
//! * D2/D3 with CL >= 32: the 80186 masks the count to 5 bits;
//! * FF /7, 8F /1-7: undefined forms (80186: int 6 / POP);
//! * F6/F7 /7 with a REP prefix: 8088 microcode quirk (negated quotient);
//! * IN/OUT via DX in FF00-FFFF: that is the 80186 PCB window at reset;
//! * divide exceptions: the 80186 pushes the faulting instruction's address,
//!   the 8088 the next one - checked as such rather than against the file.
//!
//! Undefined flags are masked with the suite's `metadata.json` masks.

mod common;

use common::*;
use dunnock::cpu::i80186::*;
use serde_json::Value;
use std::collections::BTreeMap;

const URL: &str = "https://raw.githubusercontent.com/SingleStepTests/8088/main/v2";

const DEFAULT_FILES: &[&str] = &[
    "00", "01", "03", "05", "10", "1B", "27", "2F", "31", "37", "3F", "40", "50", "54", "58", "70",
    "7F", "80.0", "81.2", "83.3", "86", "89", "8B", "8C", "8D", "8E", "8F.0", "9A", "9D", "9E",
    "A4", "A5", "A6", "AF", "C2", "C4", "CB", "CD", "CF", "D0.0", "D1.3", "D2.4", "D3.7", "D4",
    "D5", "E0", "E3", "E8", "EA", "ED", "F6.4", "F6.5", "F6.6", "F7.7", "FE.0", "FF.2", "FF.3",
    "FF.5",
];

const REGS: [&str; 14] = [
    "ax", "bx", "cx", "dx", "cs", "ss", "ds", "es", "sp", "bp", "si", "di", "ip", "flags",
];

fn get_reg(c: &I80186, r: &str) -> u16 {
    match r {
        "ax" => c.regs[AX],
        "bx" => c.regs[BX],
        "cx" => c.regs[CX],
        "dx" => c.regs[DX],
        "sp" => c.regs[SP],
        "bp" => c.regs[BP],
        "si" => c.regs[SI],
        "di" => c.regs[DI],
        "cs" => c.sregs[CS],
        "ss" => c.sregs[SS],
        "ds" => c.sregs[DS],
        "es" => c.sregs[ES],
        "ip" => c.ip,
        _ => c.flags(),
    }
}

fn set_reg(c: &mut I80186, r: &str, v: u16) {
    match r {
        "ax" => c.regs[AX] = v,
        "bx" => c.regs[BX] = v,
        "cx" => c.regs[CX] = v,
        "dx" => c.regs[DX] = v,
        "sp" => c.regs[SP] = v,
        "bp" => c.regs[BP] = v,
        "si" => c.regs[SI] = v,
        "di" => c.regs[DI] = v,
        "cs" => c.sregs[CS] = v,
        "ss" => c.sregs[SS] = v,
        "ds" => c.sregs[DS] = v,
        "es" => c.sregs[ES] = v,
        "ip" => c.ip = v,
        _ => c.set_flags(v),
    }
}

/// Flags mask for a file from metadata.json (opcode "XX" or "XX.r").
fn flags_mask(meta: &Value, file: &str) -> u16 {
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

fn file_list(meta: &Value) -> Vec<String> {
    if let Ok(s) = std::env::var("SST_FILES") {
        return s.split(',').map(|x| x.trim().to_string()).collect();
    }
    if std::env::var_os("SST_ALL").is_none() {
        return DEFAULT_FILES.iter().map(|s| s.to_string()).collect();
    }
    let mut v = Vec::new();
    for (op, e) in meta["opcodes"].as_object().unwrap() {
        if e["status"] == "prefix" {
            continue;
        }
        if let Some(regs) = e["reg"].as_object() {
            for r in regs.keys() {
                v.push(format!("{op}.{r}"));
            }
        } else {
            v.push(op.clone());
        }
    }
    v
}

/// Whole files excluded as documented 8088/80186 differences.
fn file_excluded(file: &str) -> Option<&'static str> {
    let op = u8::from_str_radix(&file[..2], 16).ok()?;
    let reg: Option<u8> = file.get(3..).and_then(|r| r.parse().ok());
    match (op, reg) {
        (0x60..=0x6F, _) | (0xC0 | 0xC1 | 0xC8 | 0xC9, _) => Some("80186 instruction"),
        (0x0F, _) => Some("POP CS (int 6 on 80186)"),
        (0xD0..=0xD3, Some(6)) => Some("SETMO (SHL on 80186)"),
        (0xFF, Some(7)) | (0x8F, Some(1..=7)) | (0xFE, Some(2..=7)) => Some("undefined form"),
        (0xF1 | 0xF4 | 0x9B, _) | (0xF0 | 0xF2 | 0xF3 | 0x26 | 0x2E | 0x36 | 0x3E, _) => {
            Some("not tested")
        }
        _ => None,
    }
}

/// The reg field of the test's ModRM byte (after prefixes).
fn modrm_reg(t: &Value) -> Option<u8> {
    let b: Vec<u8> = t["bytes"]
        .as_array()?
        .iter()
        .map(|b| b.as_u64().unwrap() as u8)
        .collect();
    let p = b
        .iter()
        .position(|b| !matches!(b, 0x26 | 0x2E | 0x36 | 0x3E | 0xF0 | 0xF2 | 0xF3))?;
    b.get(p + 1).map(|m| (m >> 3) & 7)
}

/// Per-test exclusion.
fn test_excluded(file: &str, t: &Value) -> bool {
    let bytes: Vec<u8> = t["bytes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b.as_u64().unwrap() as u8)
        .collect();
    let r = &t["initial"]["regs"];
    let op_pos = bytes
        .iter()
        .position(|b| !matches!(b, 0x26 | 0x2E | 0x36 | 0x3E | 0xF0 | 0xF2 | 0xF3))
        .unwrap_or(0);
    let has_rep = bytes[..op_pos].iter().any(|b| *b == 0xF2 || *b == 0xF3);
    let op = bytes[op_pos];
    match op {
        0xD2 | 0xD3 => (r["cx"].as_u64().unwrap() & 0xFF) >= 32,
        0xF6 | 0xF7 if file.ends_with(".7") => has_rep,
        0xEC..=0xEF => r["dx"].as_u64().unwrap() >= 0xFF00,
        // r,r forms of far CALL/JMP are undefined on the 8088 and int 6 on the 80186.
        0xFF if (bytes[op_pos + 1] >> 6) == 3 && matches!((bytes[op_pos + 1] >> 3) & 7, 3 | 5) => {
            true
        }
        _ => false,
    }
}

fn run_file(
    cpu: &mut I80186,
    bus: &mut FlatBus,
    file: &str,
    tests: &Value,
    fmask: u16,
    verbose: usize,
) -> Tally {
    let mut tally = Tally::default();
    let mut shown = 0;
    let is_div = matches!(file, "D4" | "F6.6" | "F6.7" | "F7.6" | "F7.7");
    for t in tests.as_array().unwrap() {
        if test_excluded(file, t) {
            tally.skip += 1;
            continue;
        }
        let init = &t["initial"];
        let fin = &t["final"];
        cpu.reset();
        let mut init_regs = BTreeMap::new();
        for r in REGS {
            let v = init["regs"][r].as_u64().unwrap() as u16;
            init_regs.insert(r, v);
            set_reg(cpu, r, v);
        }
        let ram_init = init["ram"].as_array().unwrap();
        for e in ram_init {
            bus.mem[e[0].as_u64().unwrap() as usize] = e[1].as_u64().unwrap() as u8;
        }
        let mut guard = 0;
        loop {
            cpu.step(bus);
            guard += 1;
            if !cpu.rep_pending() || guard > 100_000 {
                break;
            }
        }
        let mut errs: Vec<String> = Vec::new();
        for r in REGS {
            let exp = fin["regs"][r]
                .as_u64()
                .map(|v| v as u16)
                .unwrap_or(init_regs[r]);
            let got = get_reg(cpu, r);
            let (e, g) = if r == "flags" {
                (exp & fmask, got & fmask)
            } else {
                (exp, got)
            };
            if e != g {
                errs.push(format!("{r}: exp {e:04X} got {g:04X}"));
            }
        }
        // Divide exception frame: IP at SS:SP is the faulting instruction on the 80186.
        let mut special: BTreeMap<u32, ()> = BTreeMap::new();
        if is_div && lin(cpu.sregs[CS], cpu.ip) == 0x400 {
            let sp_addr = lin(cpu.sregs[SS], cpu.regs[SP]);
            let pushed_ip = bus.w16(sp_addr);
            if pushed_ip != init_regs["ip"] {
                errs.push(format!(
                    "div fault pushed IP {pushed_ip:04X}, want {:04X}",
                    init_regs["ip"]
                ));
            }
            let fl_addr = lin(cpu.sregs[SS], cpu.regs[SP].wrapping_add(4));
            for a in [
                sp_addr,
                lin(cpu.sregs[SS], cpu.regs[SP].wrapping_add(1)),
                fl_addr,
                lin(cpu.sregs[SS], cpu.regs[SP].wrapping_add(5)),
            ] {
                special.insert(a, ());
            }
            let mut want = 0u16;
            let mut have = [false; 2];
            for e in fin["ram"].as_array().unwrap() {
                let a = e[0].as_u64().unwrap() as u32;
                if a == fl_addr {
                    want |= e[1].as_u64().unwrap() as u16;
                    have[0] = true;
                } else if a == (fl_addr + 1) & 0xF_FFFF {
                    want |= (e[1].as_u64().unwrap() as u16) << 8;
                    have[1] = true;
                }
            }
            if have[0] && have[1] && (want & fmask) != (bus.w16(fl_addr) & fmask) {
                errs.push(format!(
                    "pushed flags exp {:04X} got {:04X}",
                    want & fmask,
                    bus.w16(fl_addr) & fmask
                ));
            }
        }
        for e in fin["ram"].as_array().unwrap() {
            let a = e[0].as_u64().unwrap() as u32;
            if special.contains_key(&a) {
                continue;
            }
            let exp = e[1].as_u64().unwrap() as u8;
            let got = bus.mem[a as usize];
            if exp != got {
                errs.push(format!("ram[{a:05X}]: exp {exp:02X} got {got:02X}"));
            }
        }
        // Clean up RAM for the next test.
        for e in ram_init.iter().chain(fin["ram"].as_array().unwrap()) {
            bus.mem[e[0].as_u64().unwrap() as usize] = 0;
        }
        // Frames pushed by faults may land outside the listed RAM; clear them.
        let (ss, sp) = (cpu.sregs[SS], cpu.regs[SP]);
        for i in 0..6u16 {
            bus.mem[lin(ss, sp.wrapping_add(i)) as usize] = 0;
        }
        if errs.is_empty() {
            tally.pass += 1;
        } else {
            tally.fail += 1;
            if shown < verbose {
                shown += 1;
                eprintln!(
                    "  FAIL {file} #{} '{}' {:?}: {}",
                    t["idx"],
                    t["name"].as_str().unwrap_or(""),
                    t["bytes"],
                    errs.join("; ")
                );
            }
        }
    }
    tally
}

#[test]
fn sst_8088_v2() {
    let dir = data_dir("8088");
    if !ensure_file(&dir, URL, "metadata.json") {
        eprintln!("SingleStepTests 8088 data unavailable; skipping");
        return;
    }
    let meta: Value =
        serde_json::from_slice(&std::fs::read(dir.join("metadata.json")).unwrap()).unwrap();
    let verbose: usize = std::env::var("SST_VERBOSE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let mut cpu = I80186::new();
    let mut bus = FlatBus::new();
    let mut total = Tally::default();
    let mut failed_files = Vec::new();
    let mut ran = 0;
    for file in file_list(&meta) {
        if let Some(why) = file_excluded(&file) {
            eprintln!("{file:>5}: excluded ({why})");
            continue;
        }
        // Some grouped opcodes (8F, C6, C7, FE) are published as one
        // unsplit file; fall back to it and select the reg field.
        let name = format!("{file}.json.gz");
        let tests: Value = if ensure_file(&dir, URL, &name) {
            serde_json::from_slice(&gunzip(&dir.join(&name))).unwrap()
        } else if let Some((op, reg)) = file.split_once('.') {
            let whole = format!("{op}.json.gz");
            if !ensure_file(&dir, URL, &whole) {
                eprintln!("{file:>5}: data unavailable");
                continue;
            }
            let reg: u8 = reg.parse().unwrap();
            let all: Value = serde_json::from_slice(&gunzip(&dir.join(&whole))).unwrap();
            Value::Array(
                all.as_array()
                    .unwrap()
                    .iter()
                    .filter(|t| modrm_reg(t) == Some(reg))
                    .cloned()
                    .collect(),
            )
        } else {
            eprintln!("{file:>5}: data unavailable");
            continue;
        };
        let t = run_file(
            &mut cpu,
            &mut bus,
            &file,
            &tests,
            flags_mask(&meta, &file),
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
            failed_files.push(file.clone());
        }
        total.pass += t.pass;
        total.fail += t.fail;
        total.skip += t.skip;
    }
    eprintln!(
        "8088 suite: {ran} files, {} pass, {} fail, {} skipped; failing files: {:?}",
        total.pass, total.fail, total.skip, failed_files
    );
    assert_eq!(total.fail, 0, "failing files: {failed_files:?}");
}
