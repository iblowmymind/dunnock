//! Alto headless session (debugging aid), like dorado_session.

use crate::machine::Machine;

/// ALCTL=<control dir>, ALDISK=<Diablo image>, ALSECS=<emulated seconds>.
#[test]
#[ignore]
fn alto_session() {
    let mut cfg = crate::config::Config::default();
    cfg.model = crate::machine::Model::Dorado;
    for (env, key) in [("ALRAM", "alto.ram"), ("ALBANKS", "alto.memory_banks"), ("D0FTPDIR", "alto.ftpdir"), ("ALBOOTDIR", "alto.bootdir")] {
        if let Ok(v) = std::env::var(env) {
            cfg.options.insert(key.into(), v);
        }
    }
    cfg.hard_disk = std::env::var_os("ALDISK").map(Into::into);
    let mut a = super::system::Alto::new(&cfg).unwrap();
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
        "dev" => Some(format!("display {}; wake {:o}", a.cpu.dev.display.debug_state(), a.cpu.dev.wakeups())),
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
