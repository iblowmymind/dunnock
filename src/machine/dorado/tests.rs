//! Dorado tests, and the developer harnesses (`#[ignore]`, driven by
//! environment variables) used to bring its software up.

use super::cpu::Cpu;
use super::eb::{ImWord, Item};
use super::*;

/// Assemble an IM word from fields.
fn mi(rstk: u8, aluf: u8, bsel: u8, lc: u8, asel: u8, block: bool, ff: u8, jcn: u8) -> ImWord {
    let left = ((rstk as u32 & 15) << 13) | ((aluf as u32) << 9) | ((bsel as u32) << 6) | ((lc as u32) << 3) | asel as u32;
    let right = ((block as u32) << 16) | ((ff as u32) << 8) | jcn as u32;
    ImWord { left, right, lh_bad: false, rh_bad: false }
}

fn std_alufm(c: &mut Cpu) {
    // ALU 38-77: B, A, A+B, A+B+1, A-B, A-B-1, AND, OR, XOR, 0, A+1, A-1, NOT B, A AND NOT B, NOT A, 2A
    let tab = [0o25, 0o0, 0o14, 0o214, 0o222, 0o22, 0o35, 0o27, 0o23, 0o31, 0o200, 0o36, 0o13, 0o33, 0o1, 0o6];
    for (i, w) in tab.iter().enumerate() {
        c.alufm[i] = (((w >> 7) & 1) << 5) as u8 | (w & 0x1F) as u8;
    }
}

#[test]
fn alu_functions() {
    let mut c = Cpu::new(1 << 18);
    std_alufm(&mut c);
    // T ← 5 (B = 0,,FF const, ALU B, LC T←Pd), local jump to 1.
    c.im[0] = mi(0, 0, 4, 1, 6, false, 5, 0o201);
    // RM[0] ← T + 3 : A = T (ASEL 6), B = const 3, ALUF 2 (A+B), LC 6 (RM←Pd)
    c.im[1] = mi(0, 2, 4, 6, 6, false, 3, 0o202);
    // T ← RM[0] - T  (ASEL 4 = RM, BSEL 2 = T, ALUF 4)
    c.im[2] = mi(0, 4, 2, 1, 4, false, 0o77, 0o203);
    c.im[3] = mi(0, 0, 4, 0, 4, false, 0, 0o203);
    c.start(0);
    for _ in 0..4 {
        c.step();
    }
    assert_eq!(c.rm[0], 8);
    assert_eq!(c.t[0], 3);
}

#[test]
fn the_cedar_netexec_chord_keeps_bs_and_x_down_for_altomesa_and_lets_return_go() {
    use crate::input::Key;
    // Cedar 6.1 ReleaseMessage: "triple-boot holding down the BS, RETURN and
    // X keys" reaches the CedarNetExec once disk Initial microcode is
    // installed.  RETURN makes Initial Ethernet-boot AltoMesaDorado; BS and
    // X then ask it for boot file 200.
    let keys = Key::chord("BS RETURN X");
    assert_eq!(keys, [Key::Backspace, Key::Return, Key::X]);
    let kept: Vec<Key> = keys.into_iter().filter(|k| system::kept_after_initial(*k, true)).collect();
    assert_eq!(kept, [Key::Backspace, Key::X]);
    assert_eq!(Key::chord("BS QUOTE"), [Key::Backspace, Key::Quote]);
    let alone: Vec<Key> = Key::chord("C 3").into_iter().filter(|k| system::kept_after_initial(*k, false)).collect();
    assert_eq!(alone, [Key::Num3], "without BS only the partition digit stays down");
}

#[test]
fn an_ethernet_boot_chord_stays_down_while_initial_fetches_the_microcode() {
    use crate::input::Key;
    // A diskless Dorado on a NetHub: Initial was still taking
    // AltoMesaDorado off the Ethernet 3 s after power-on. Keys let go then
    // made EtherBoot ask for boot file 0 (DMT) instead of 10 (NetExec).
    assert!(system::initial_hold_ns(&Key::chord("BS QUOTE")) >= 15_000_000_000);
    assert_eq!(system::initial_hold_ns(&Key::chord("C 3")), 3_000_000_000);
}

#[test]
fn conditional_branch_and_call() {
    let mut c = Cpu::new(1 << 18);
    std_alufm(&mut c);
    // 0: T ← 0 ; then 1: branch on ALU=0 (JCN 0o020 → false target 4, true 5)
    c.im[0] = mi(0, 9, 4, 1, 6, false, 0, 0o201);
    c.im[1] = mi(0, 0, 4, 0, 6, false, 0o77, 0o020);
    c.im[5] = mi(0, 0, 4, 0, 6, false, 0o77, 0o220); // local call to 020
    c.im[0o20] = mi(0, 0, 4, 0, 6, false, 0o77, 0o107); // return
    c.im[6] = mi(0, 0, 4, 0, 6, false, 0o77, 0o206);
    c.start(0);
    let mut seen = vec![];
    for _ in 0..6 {
        seen.push(c.pc);
        c.step();
    }
    assert_eq!(seen, vec![0, 1, 5, 0o20, 6, 6]);
}

#[test]
fn memory_map_and_fetch() {
    let mut c = Cpu::new(1 << 18);
    std_alufm(&mut c);
    c.mem.map[0] = mem::MapEntry { rp: 3, wp: false, dirty: false, refd: false };
    c.mem.storage[3 * 256 + 7] = 0o1234;
    // 0: Fetch←T (ASEL 3, not FFok: JCN local) with T = 7 already
    c.t[0] = 7;
    c.im[0] = mi(0, 0, 4, 0, 3, false, 0, 0o201);
    // 1: T ← Md (LC 3)
    c.im[1] = mi(0, 0, 4, 3, 6, false, 0, 0o202);
    c.im[2] = mi(0, 0, 4, 0, 6, false, 0o77, 0o202);
    c.start(0);
    for _ in 0..60 {
        c.step();
    }
    assert_eq!(c.t[0], 0o1234);
    assert!(c.mem.map[0].refd);
}

#[test]
fn shifter_lsh_rsh() {
    let mut c = Cpu::new(1 << 18);
    std_alufm(&mut c);
    c.rm[0] = 0o100001;
    // FF-controlled shift: ASEL 7, BSEL 4 (SHA=R,SHB=R since BSEL[1:2]=00), ALUF 2<<1 (RMask), count 3, LMask 0
    // → LSH[R,3]: cycle left 3, mask low 3 bits.
    c.im[0] = mi(0, 2 << 1, 4, 1, 7, false, 0x03, 0o201);
    c.im[1] = mi(0, 0, 4, 0, 6, false, 0o77, 0o201);
    c.start(0);
    c.step();
    assert_eq!(c.t[0], 0o000010);
}

/// Load the real AltoMesa microcode and run it from InitMap with no
/// devices; it must not halt on a breakpoint early.
#[test]
#[ignore]
fn altomesa_initmap_runs() {
    let p = std::env::var("D1EB").unwrap_or_else(|_| "/tmp/claude-0/s/972004144638/scratchpad/murray/AltoMesaDorado.eb".into());
    let img = eb::parse(&std::fs::read(&p).unwrap()).unwrap();
    assert!(img.items.iter().any(|i| matches!(i, Item::Ifum { .. })));
    let mut c = Cpu::new(1 << 20);
    load_image(&mut c, &img);
    c.start(img.start);
    let n: u64 = std::env::var("D1STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(2_000_000);
    let mut hist = std::collections::BTreeMap::new();
    let tr: Vec<u64> = std::env::var("D1TRACE").ok().map(|s| s.split(':').map(|x| x.parse().unwrap()).collect()).unwrap_or_default();
    for i in 0..n {
        if tr.len() == 2 && i >= tr[0] && i < tr[0] + tr[1] {
            let w = c.im[c.pc as usize];
            eprintln!(
                "{i:>9} t{:<2} {:04o}: r{:o} f{:o} b{} lc{} a{} k{} ff{:03o} j{:03o} | T={:06o} Q={:06o} RB={:o} MB={:o} cnt={} r={:06o}",
                c.ctask, c.pc, w.rstk(), w.aluf(), w.bsel(), w.lc(), w.asel(), w.block() as u8, w.ff(), w.jcn(),
                c.t[c.ctask as usize], c.q, c.rbase[c.ctask as usize], c.membase[c.ctask as usize], c.cnt,
                c.rm[((c.rbase[c.ctask as usize] as usize) << 4) | w.rstk() as usize]
            );
        }
        c.step();
        *hist.entry((c.ctask, c.pc)).or_insert(0u64) += 1;
        if c.halted.is_some() {
            break;
        }
    }
    let mut v: Vec<_> = hist.into_iter().collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    eprintln!("halted={:?} task={} pc={:04o} tasking={} ready={:o}", c.halted, c.ctask, c.pc, c.tasking, c.ready);
    for ((t, a), n) in v.iter().take(20) {
        eprintln!("  task {t:2} {a:04o}  {n}");
    }
    let pg = c.mem.map[1];
    eprintln!("map[0]={:?} map[1]={pg:?} real430={:o} junk-task tpc={:o}", c.mem.map[0], c.mem.storage[0o430], c.tpc[2]);
    eprintln!("manifold {:?}", c.manifold.iter().map(|m| format!("{m:o}")).collect::<Vec<_>>());
}

/// A persistent Dorado session: D1CTL=<dir> (commands as in machine::ctl),
/// D1KEYS=<boot keys held>, D1DISK=<Trident image>.
#[test]
#[ignore]
fn dorado_session() {
    let mut cfg = crate::config::Config::default();
    cfg.model = crate::machine::Model::Dorado;
    if let Some(path) = std::env::var_os("D1CONFIG") {
        let (saved, warnings) = crate::config::Config::load(std::path::Path::new(&path));
        assert!(warnings.is_empty(), "{warnings:?}");
        cfg.options = saved.options;
    }
    if let Ok(dir) = std::env::var("D1BOOTDIR") {
        cfg.options.insert("dorado.boot_dir".into(), dir);
    }
    // D1NOBOOTSERVER: no built-in boot server on the wire.
    if std::env::var_os("D1NOBOOTSERVER").is_none() {
        cfg.net_interface = crate::config::NetInterface::Local;
        cfg.options.insert("localnet.pup_boot".into(), "true".into());
    }
    if let Ok(k) = std::env::var("D1KEYS") {
        cfg.options.insert("dorado.boot_keys".into(), k);
    }
    if let Ok(n) = std::env::var("D1PART") {
        cfg.options.insert("dorado.alto_partition".into(), n);
    }
    if let Ok(mw) = std::env::var("D1MW") {
        cfg.options.insert("dorado.memory_mw".into(), mw);
    }
    if let Ok(m) = std::env::var("D1MONITOR") {
        cfg.options.insert("dorado.monitor".into(), m);
    }
    if let Ok(v) = std::env::var("D1DISPM") {
        cfg.options.insert("dorado.dispm".into(), v);
    }
    cfg.hard_disk = std::env::var_os("D1DISK").map(Into::into);
    let mut d = super::system::Dorado::new(&cfg).unwrap();
    let dir: std::path::PathBuf = std::env::var_os("D1CTL").map(Into::into).unwrap_or("/tmp/d1ctl".into());
    let secs: u64 = std::env::var("D1SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(3600);
    type Watch = Option<(u16, usize, std::collections::VecDeque<String>)>;
    let watch: std::rc::Rc<std::cell::RefCell<Watch>> = Default::default();
    let watch2 = watch.clone();
    let runner = move |d: &mut super::system::Dorado, ns: u64| {
        use crate::machine::Machine;
        let mut w = watch.borrow_mut();
        if w.is_none() {
            d.run_for(ns);
            return;
        }
        for _ in 0..ns / super::cpu::CYCLE_NS {
            let c = &d.cpu;
            let t = c.ctask as usize;
            let (pc, ring, q) = w.as_mut().unwrap();
            if t == 0 && c.pc == *pc {
                let out: Vec<String> = q.drain(..).collect();
                let _ = std::fs::write(std::path::Path::new(&std::env::var("D1CTL").unwrap_or_else(|_| ".".into())).join("d1until.txt"), out.join("\n"));
                *w = None;
                break;
            }
            let iw = c.im[c.pc as usize];
            q.push_back(format!(" t{:<2} {:04o}: r{:o} f{:o} b{} lc{} a{} k{} ff{:03o} j{:03o} | T={:06o} Q={:06o} RB={:o} MB={:o} stkp={:o} r={:06o}",
                t, c.pc, iw.rstk(), iw.aluf(), iw.bsel(), iw.lc(), iw.asel(), iw.block() as u8, iw.ff(), iw.jcn(), c.t[t], c.q, c.rbase[t], c.membase[t], c.stkp,
                c.rm[((c.rbase[t] as usize) << 4) | iw.rstk() as usize]));
            if q.len() > *ring {
                q.pop_front();
            }
            d.cpu.step();
        }
        d.sync_time();
    };
    crate::machine::ctl::run_with(&mut d, &dir, secs * 1_000_000_000, |d: &mut super::system::Dorado, cmd, arg| {
        match cmd {
            "pc" => Some(format!("task {} pc {:04o} ready {:o} {} recent {:?}", d.cpu.ctask, d.cpu.pc, d.cpu.ready, d.cpu.hold_state(), d.cpu.recent().iter().rev().take(12).map(|(t, p)| format!("{t}:{p:o}")).collect::<Vec<_>>())),
            "dev" => {
                let mut out = String::new();
                for x in d.cpu.io.iter_mut() {
                    if let Some(c) = x.as_any().downcast_mut::<super::disk::DiskController>() {
                        out += &format!("disk transfers {} last {:?}; ", c.transfers, c.last_sector);
                    } else if let Some(c) = x.as_any().downcast_mut::<super::display::Display>() {
                        out += &format!("display {}; ", c.debug_state());
                    }
                }
                Some(out)
            }
            "loadmc" => {
                // loadmc <.eb>: what Midas or LoadRam (flag even) does with a
                // microcode overlay: load its items with tasking off, skipping
                // the LoadRam page (7600-7677) as LoadRam does, reset the IFU
                // and jump to the image's start address.  For Alto-mode
                // overlays (DoradoLispMC.eb) that is RestartEmulator, 1070,
                // which resumes the Alto emulator without touching memory.
                let bytes = std::fs::read(arg.trim()).ok()?;
                let mut img = super::eb::parse(&bytes).ok()?;
                img.items.retain(|it| !matches!(it, super::eb::Item::Im { addr, .. } if (addr & 0o7777) >> 6 == 0o76));
                // Switch at an Alto instruction boundary, as LRJ does: run
                // until the emulator task is about to IFUJump to the next
                // opcode, and leave PCX naming the instruction before it,
                // because RestartEmulator resumes the Alto program at PCX+2.
                let mut n = 0u64;
                loop {
                    let c = &d.cpu;
                    let j = c.im[(c.pc & 0o7777) as usize].jcn();
                    if c.ctask == 0 && matches!(j, 0o047 | 0o057 | 0o067 | 0o077) && c.ifu.pc.is_some() {
                        break;
                    }
                    n += 1;
                    if n > 50_000_000 {
                        return Some("no Alto instruction boundary found".into());
                    }
                    d.cpu.step();
                }
                let next = d.cpu.ifu.pc.unwrap();
                d.cpu.ifu.pcx = next.wrapping_sub(2);
                super::load_image(&mut d.cpu, &img);
                d.cpu.ifu.reset();
                d.cpu.start(img.start);
                Some(format!("loaded {} items, start {:o}", img.items.len(), img.start))
            }
            "ifum" => {
                // ifum <set> <byte> (octal): the IFU decoding memory entry.
                let v: Vec<usize> = arg.split_whitespace().filter_map(|x| usize::from_str_radix(x, 8).ok()).collect();
                let i = ((*v.first()? & 3) << 8) | (*v.get(1)? & 255);
                Some(format!("ifum[{:o}] lh {:o} rh {:o}; insset {}", i, d.cpu.ifu.ifum_lh[i], d.cpu.ifu.ifum_rh[i], d.cpu.ifu.insset))
            }
            "rm" => {
                // rm <rbase> (octal): the sixteen RM registers of one RBase.
                let b = usize::from_str_radix(arg.trim(), 8).ok()? & 0o17;
                Some((0..16).map(|i| format!("{:06o}", d.cpu.rm[b * 16 + i])).collect::<Vec<_>>().join(" "))
            }
            "im" => {
                let a = usize::from_str_radix(arg.trim(), 8).ok()? & 0o7777;
                Some(format!("im[{:o}] {:?}", a, d.cpu.im[a]))
            }
            "mem" => {
                let a = u32::from_str_radix(arg.trim(), 8).ok()?;
                Some((0..8).map(|i| format!("{:06o}", d.cpu.mem.storage.get((a + i) as usize).copied().unwrap_or(0))).collect::<Vec<_>>().join(" "))
            }
            "va" => {
                let a = u32::from_str_radix(arg.trim(), 8).ok()?;
                Some((0..8u32).map(|i| { let v = a + i; let e = d.cpu.mem.map[(v >> 8) as usize & 0xFFFF]; format!("{:06o}", d.cpu.mem.storage.get(((e.rp as usize) << 8) | (v as usize & 255)).copied().unwrap_or(0)) }).collect::<Vec<_>>().join(" "))
            }
            "hist" => {
                let n: u64 = arg.trim().parse().unwrap_or(100000);
                let mut h = std::collections::HashMap::new();
                for _ in 0..n {
                    d.cpu.step();
                    *h.entry((d.cpu.ctask, d.cpu.pc)).or_insert(0u64) += 1;
                }
                let mut v: Vec<_> = h.into_iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                Some(v.iter().take(40).map(|((t, p), n)| format!("{t}:{p:04o}={n}")).collect::<Vec<_>>().join(" "))
            }
            "stepto" => {
                // stepto PC [MAX]: single-step until task 0 is about to run PC.
                let mut it = arg.split_whitespace();
                let pc = u16::from_str_radix(it.next()?, 8).ok()?;
                let max: u64 = it.next().and_then(|x| x.parse().ok()).unwrap_or(50_000_000);
                let mut n = 0u64;
                while !(d.cpu.ctask == 0 && d.cpu.pc == pc) && n < max {
                    d.cpu.step();
                    n += 1;
                }
                Some(format!("{} steps, task {} pc {:04o}", n, d.cpu.ctask, d.cpu.pc))
            }
            "trace" => {
                let n: u64 = arg.trim().parse().unwrap_or(200);
                let mut out = String::new();
                for _ in 0..n {
                    let c = &d.cpu;
                    let t = c.ctask as usize;
                    let w = c.im[c.pc as usize];
                    out += &format!("\n t{:<2} {:04o}: r{:o} f{:o} b{} lc{} a{} k{} ff{:03o} j{:03o} | T={:06o} Q={:06o} RB={:o} MB={:o} cnt={} stkp={:o} rdy={:o}",
                        t, c.pc, w.rstk(), w.aluf(), w.bsel(), w.lc(), w.asel(), w.block() as u8, w.ff(), w.jcn(), c.t[t], c.q, c.rbase[t], c.membase[t], c.cnt, c.stkp, c.ready);
                    d.cpu.step();
                }
                let _ = std::fs::write(std::path::Path::new(&std::env::var("D1CTL").unwrap_or_else(|_| ".".into())).join("d1trace.txt"), &out);
                Some("written d1trace.txt".into())
            }
            "br" => {
                let mut it = arg.split_whitespace();
                let n: usize = it.next()?.parse().ok()?;
                let off = u32::from_str_radix(it.next().unwrap_or("0"), 8).ok()?;
                let base = d.cpu.mem.br[n];
                let va = base.wrapping_add(off) & 0xFF_FFFF;
                let e = d.cpu.mem.map[(va >> 8) as usize & 0xFFFF];
                let w: Vec<String> = (0..8u32).map(|i| { let v = va + i; let e = d.cpu.mem.map[(v >> 8) as usize & 0xFFFF]; format!("{:06o}", d.cpu.mem.storage.get(((e.rp as usize) << 8) | (v as usize & 255)).copied().unwrap_or(0)) }).collect();
                Some(format!("br{n}={base:o} va={va:o} rp={:o}: {}", e.rp, w.join(" ")))
            }
            "until" => {
                // until PC RING: arm a watch; the runner records a ring of RING
                // lines and stops recording when task 0 reaches PC.
                let mut it = arg.split_whitespace();
                let pc = u16::from_str_radix(it.next()?, 8).ok()?;
                let ring: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(3000);
                *watch2.borrow_mut() = Some((pc, ring, std::collections::VecDeque::new()));
                Some("armed".into())
            }
            "boot" => {
                // boot [N]: push the boot button N times (default 1).
                use crate::machine::Machine;
                d.push_boot_button(arg.trim().parse().unwrap_or(1));
                Some("ok".into())
            }
            "bstat" => {
                use crate::machine::Machine;
                Some(format!("{}; {}; manifold {:?}", d.status(), d.last_boot, d.cpu.manifold.iter().rev().take(8).map(|m| format!("{m:o}")).collect::<Vec<_>>()))
            }
            _ => {
                let _ = arg;
                None
            }
        }
    }, runner);
}

/// Debugging aid: print Initial.mb's IM symbols at their real addresses
/// (D1SYMS=<name,...> to pick some; all if unset).
#[test]
#[ignore]
fn initial_symbols() {
    let p = std::path::PathBuf::from(std::env::var("D1MB").expect("set D1MB to the mirrored .mb file"));
    let mb = super::mb::parse(&std::fs::read(p).unwrap()).unwrap();
    let want = std::env::var("D1SYMS").ok();
    let mut v: Vec<(u16, String)> = mb.symbols.iter().filter(|s| s.1 == 1).filter(|s| want.as_ref().is_none_or(|w| w.split(',').any(|x| x == s.0))).filter_map(|s| Some((mb.im_symbol(&s.0)?, s.0.clone()))).collect();
    v.sort();
    for (a, n) in v {
        println!("{a:04o} {n}");
    }
}

/// A Dorado with no disk, network or keys, `ms` after power-on.
fn dorado_after(ms: u64) -> system::Dorado {
    let cfg = crate::config::Config { model: crate::machine::Model::Dorado, ..Default::default() };
    let mut d = system::Dorado::new(&cfg).unwrap();
    run_ms(&mut d, ms);
    d
}

fn run_ms(d: &mut system::Dorado, ms: u64) {
    use crate::machine::Machine;
    for _ in 0..ms / 10 {
        d.run_for_deferred(10_000_000);
    }
}

/// Every push count looked alike to the microcode, and four pushes
/// reloaded it as three do. Marks in the control store and main memory
/// tell the boots apart.
#[test]
fn one_two_and_three_boot_button_pushes_restart_the_dorado_more_and_more() {
    use crate::machine::Machine;
    const IM_MARK: usize = 0o5000;
    const MEM_MARK: usize = 0o400_000;
    // Halted: one push is the microcode's to answer, so nothing happens.
    for (pushes, runs, im_kept) in [(1, false, true), (2, true, true), (3, true, false)] {
        let mut d = dorado_after(400);
        let mark = mi(1, 2, 3, 4, 5, false, 6, 7);
        d.cpu.im[IM_MARK] = mark;
        // What two pushes start: a loop at InitMap.
        d.cpu.im[0o1076] = ImWord::self_loop(0o1076);
        d.cpu.mem.storage[MEM_MARK] = 0o1234;
        d.cpu.halted = Some("breakpoint".into());
        d.push_boot_button(pushes);
        // 0.6 s a push and 1.5 s to settle, less the last push's 0.3 s up.
        run_ms(&mut d, 600 * u64::from(pushes) + 1_000);
        assert!(d.cpu.halted.is_some(), "{pushes}: too early");
        run_ms(&mut d, 300);
        assert_eq!(d.cpu.halted.is_none(), runs, "{pushes}: {}", d.last_boot);
        assert_eq!(d.cpu.im[IM_MARK] == mark, im_kept, "{pushes}: control store");
        assert_eq!(d.cpu.pc == 0o1076, pushes == 2, "{pushes}: {}", d.status());
        if pushes < 3 {
            assert_eq!(d.cpu.mem.storage[MEM_MARK], 0o1234, "{pushes}: clearing memory is the microcode's work");
        }
    }
}

#[test]
fn four_boot_button_pushes_shut_the_dorado_down_until_the_next_push() {
    use crate::machine::Machine;
    let mut d = dorado_after(10);
    assert_eq!(d.halted(), None);
    d.push_boot_button(4);
    run_ms(&mut d, 4_000);
    assert!(d.halted().is_some_and(|h| h.contains("Shut down")));
    d.refresh_display();
    assert!(d.framebuffer().pixels.iter().all(|p| *p == crate::video::Framebuffer::new(1, 1).pixels[0]), "the screen is dark");
    let (cycle, now) = (d.cpu.cycle, d.now_ns());
    run_ms(&mut d, 1_000);
    assert_eq!(d.cpu.cycle, cycle, "the processor is off");
    assert!(d.now_ns() > now, "time goes on");
    // One push on the keyboard, not the menu: the same button.
    d.key(display::BOOT_KEY, true);
    run_ms(&mut d, 100);
    d.key(display::BOOT_KEY, false);
    run_ms(&mut d, 1_600);
    assert_eq!(d.halted(), None);
    assert!(d.cpu.cycle > cycle && d.last_boot.starts_with("Initial"), "{}", d.last_boot);
}
