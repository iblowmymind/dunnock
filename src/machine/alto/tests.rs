//! Alto headless session (debugging aid), like dorado_session.

use crate::machine::Machine;

/// ALCTL=<control dir>, ALDISK=<Diablo image>, ALSECS=<emulated seconds>.
#[test]
#[ignore]
fn alto_session() {
    let mut cfg = crate::config::Config::default();
    cfg.model = crate::machine::Model::Alto;
    for (env, key) in [("ALRAM", "alto.ram"), ("ALBANKS", "alto.memory_banks"), ("D0FTPDIR", "alto.ftpdir"), ("ALBOOTDIR", "alto.bootdir")] {
        if let Ok(v) = std::env::var(env) {
            cfg.options.insert(key.into(), v);
        }
    }
    cfg.hard_disk = std::env::var_os("ALDISK").map(Into::into);
    let mut a = super::system::Alto::new(&cfg).unwrap();
    if let Ok(t) = std::env::var("ALUTRACE") {
        let v: Vec<&str> = t.split_whitespace().collect();
        utrace(&mut a, v[0].parse().unwrap_or(1000), u32::from_str_radix(v.get(1).unwrap_or(&"177777"), 8).unwrap_or(0o177777));
    }
    if let Ok(w) = std::env::var("ALWATCH") {
        a.cpu.watch = w.split_whitespace().filter_map(|x| u32::from_str_radix(x, 8).ok()).collect();
    }
    let dir: std::path::PathBuf = std::env::var_os("ALCTL").map(Into::into).unwrap_or("/tmp/alctl".into());
    let secs: u64 = std::env::var("ALSECS").ok().and_then(|s| s.parse().ok()).unwrap_or(3600);
    crate::machine::ctl::run(&mut a, &dir, secs * 1_000_000_000, |a: &mut super::system::Alto, cmd, arg| match cmd {
        "pc" => Some(format!(
            "task {} at {:?} ctask {} R6(PC)={:o} recent {:?}",
            a.cpu.mir_task,
            a.cpu.mir_addr,
            a.cpu.ctask,
            a.cpu.r[6],
            a.cpu.recent().iter().rev().take(16).map(|(t, b, p)| format!("{t}:{b}:{p:o}")).collect::<Vec<_>>()
        )),
        "dev" => Some(format!("display {}; disk {}; wake {:o}", a.cpu.dev.display.debug_state(), a.cpu.dev.disk.debug_state(), a.cpu.dev.wakeups())),
        "mem" => {
            let x = usize::from_str_radix(arg.trim(), 8).ok()?;
            Some((0..8).map(|i| format!("{:06o}", a.cpu.mem[(x + i) & 0x3ffff])).collect::<Vec<_>>().join(" "))
        }
        "regs" => Some(format!(
            "R {:?} T {:o} L {:o} IR {:o} C {} SKIP {}",
            a.cpu.r.iter().map(|x| format!("{x:o}")).collect::<Vec<_>>(),
            a.cpu.t,
            a.cpu.l,
            a.cpu.ir,
            a.cpu.carry,
            a.cpu.skip
        )),
        "itrace" => {
            // itrace N: the next N emulated instructions (PC, word, ACs).
            let n: usize = arg.trim().parse().unwrap_or(200);
            let mut out = String::new();
            let mut k = 0;
            let mut steps = 0u64;
            while k < n && steps < 50_000_000 {
                steps += 1;
                if a.cpu.mir_task == 0 && a.cpu.mir_addr == (0, 0o20) {
                    let c = &a.cpu;
                    let pc = c.r[6];
                    out += &format!("{:06o}: {:06o}  ac0={:06o} ac1={:06o} ac2={:06o} ac3={:06o} c={}\n", pc, c.mem[pc as usize], c.r[3], c.r[2], c.r[1], c.r[0], c.carry as u8);
                    k += 1;
                }
                a.cpu.step();
            }
            a.sync_time();
            let _ = std::fs::write("/tmp/claude-0/s/972004144638/scratchpad/alitrace.txt", &out);
            Some(format!("{k} instructions to alitrace.txt"))
        }
        "utrace" | "utracew" => {
            // utrace N MASK(octal): N microinstructions of the tasks in MASK.
            // utracew ADDR VAL N MASK: first run until mem[ADDR] == VAL.
            let mut it = arg.split_whitespace();
            if cmd == "utracew" {
                let ad = it.next().and_then(|x| u32::from_str_radix(x, 8).ok()).unwrap_or(0);
                let v = it.next().and_then(|x| u16::from_str_radix(x, 8).ok()).unwrap_or(0);
                let mut g = 0u64;
                while a.cpu.mem[ad as usize] != v && g < 100_000_000 {
                    a.cpu.step();
                    g += 1;
                }
            }
            let n: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(500);
            let mask = it.next().and_then(|x| u32::from_str_radix(x, 8).ok()).unwrap_or(0o177777);
            let k = utrace(a, n, mask);
            Some(format!("{k} microinstructions to alutrace.txt"))
        }
        "watch" => {
            a.cpu.watch = arg.split_whitespace().filter_map(|x| u32::from_str_radix(x, 8).ok()).collect();
            a.cpu.watch_log.clear();
            Some(format!("watching {:?}", a.cpu.watch))
        }
        "wlog" => Some(a.cpu.watch_log.join("\n")),
        "boot" => {
            a.cpu.reset();
            Some("ok".into())
        }
        _ => {
            let _ = arg;
            None
        }
    });
    a.shutdown();
}

/// Trace `n` microinstructions of the tasks in `mask` to the scratch file.
fn utrace(a: &mut super::system::Alto, n: usize, mask: u32) -> usize {
    let mut out = String::new();
    let mut k = 0;
    let mut steps = 0u64;
    while k < n && steps < 200_000_000 {
        steps += 1;
        let c = &a.cpu;
        if mask >> c.mir_task & 1 != 0 {
            let (b, ad) = c.mir_addr;
            let w = c.rom_raw.get(ad as usize).copied().unwrap_or(0);
            out += &format!("{:>9} t{:<2} {}:{:04o} {:08x} T={:06o} L={:06o} R31={:o} R32={:o} R33={:o} R34={:o} {}\n", c.cycle, c.mir_task, b, ad, w, c.t, c.l, c.r[0o31], c.r[0o32], c.r[0o33], c.r[0o34], c.dev.disk.debug_state());
            k += 1;
        }
        a.cpu.step();
    }
    a.sync_time();
    let _ = std::fs::write("/tmp/claude-0/s/972004144638/scratchpad/alutrace.txt", &out);
    k
}
