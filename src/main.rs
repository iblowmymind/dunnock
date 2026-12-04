//! Dunnock command-line entry point.

use dunnock::config::{Config, TodMode};
use dunnock::input::Key;
use dunnock::machine::{self, Machine, Model};
use std::path::PathBuf;
use std::time::Instant;

const USAGE: &str = "\
Dunnock — Xerox 8010 / 6085 workstation emulator

usage: dunnock [options]

  --model M          8010 (Dandelion, default), 6085 (Daybreak), 6085-ii (Duke, reserved)
  --hd PATH          rigid disk image (created if missing)
  --floppy PATH      floppy image (.imd or .dmk)
  --roms DIR         ROM directory (default: ./roms; machine ROMs in DIR/8010, DIR/6085)
  --boot-rom PATH    6085 boot ROM (merged U196/U223 image)
  --eeprom PATH      6085 configuration EEPROM (93C46, 128 bytes)
  --memory KW        main memory in kilowords
  --host-id HEX      48-bit Ethernet host address
  --net SPEC         none | nethub:HOST:PORT
  --tod MODE         host | y2k (host time - 28 years, default) | unset | SECONDS
  --alt-boot N       8010: hold AltBoot for N seconds (2 = floppy, 3 = Ethernet)
  --boot-floppy      boot from floppy (8010: AltBoot 2; 6085: hold F2 at power-on)
  --boot-key CODE    6085: keyboard scan code (decimal) held at power-on
  --fast             do not throttle to real time
  --print-server     8010: emulate the LSEP print-server wakeups (Services print servers)

headless / testing:
  --headless         no window
  --seconds S        emulated seconds to run (headless)
  --screenshot PATH  write the screen as PNG at the end (headless)
  --shot-every S     also write PATH.<n>.png every S emulated seconds
  --type TEXT@T      type TEXT at emulated time T seconds (repeatable; \\n = Return)
  --key NAME@T       press and release key NAME at time T (repeatable)
  --swap PATH@T      change the floppy at time T (repeatable)
  --print-mp         log maintenance-panel code changes
";

struct Script {
    at: f64,
    action: Action,
}

enum Action {
    Type(String),
    Key(Key),
    Floppy(String),
}

fn parse_at(s: &str) -> Option<(String, f64)> {
    let i = s.rfind('@')?;
    Some((s[..i].to_string(), s[i + 1..].parse().ok()?))
}

fn main() {
    let mut cfg = Config::default();
    let mut headless = false;
    let mut seconds = 60.0f64;
    let mut shot: Option<PathBuf> = None;
    let mut shot_every: Option<f64> = None;
    let mut print_mp = false;
    let mut script: Vec<Script> = Vec::new();
    let mut boot_floppy = false;
    let mut memory_set = false;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    let need = |i: &mut usize| -> String {
        *i += 1;
        match args.get(*i) {
            Some(v) => v.clone(),
            None => {
                eprintln!("missing value for {}", args[*i - 1]);
                std::process::exit(2)
            }
        }
    };
    while i < args.len() {
        let a = args[i].clone();
        match a.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return;
            }
            "--model" => {
                let v = need(&mut i);
                cfg.model = Model::from_name(&v).unwrap_or_else(|| {
                    eprintln!("unknown model {v}");
                    std::process::exit(2)
                })
            }
            "--hd" => cfg.hard_disk = Some(need(&mut i).into()),
            "--floppy" => cfg.floppy = Some(need(&mut i).into()),
            "--roms" => cfg.rom_dir = need(&mut i).into(),
            "--boot-rom" => cfg.boot_rom = Some(need(&mut i).into()),
            "--eeprom" => cfg.eeprom = Some(need(&mut i).into()),
            "--memory" => {
                cfg.memory_kw = need(&mut i).parse().expect("--memory");
                memory_set = true;
            }
            "--host-id" => cfg.host_id = u64::from_str_radix(need(&mut i).trim_start_matches("0x"), 16).expect("--host-id"),
            "--net" => cfg.network = need(&mut i),
            "--tod" => {
                let v = need(&mut i);
                cfg.tod = match v.as_str() {
                    "host" => TodMode::Host,
                    "y2k" => TodMode::HostY2k,
                    "unset" => TodMode::Unset,
                    n => TodMode::Fixed(n.parse().expect("--tod")),
                }
            }
            "--alt-boot" => cfg.alt_boot = need(&mut i).parse().expect("--alt-boot"),
            "--boot-floppy" => boot_floppy = true,
            "--boot-key" => cfg.boot_keys.push(need(&mut i).parse().expect("--boot-key")),
            "--fast" => cfg.unthrottled = true,
            "--print-server" => cfg.print_server = true,
            "--headless" => headless = true,
            "--seconds" => seconds = need(&mut i).parse().expect("--seconds"),
            "--screenshot" => shot = Some(need(&mut i).into()),
            "--shot-every" => shot_every = Some(need(&mut i).parse().expect("--shot-every")),
            "--print-mp" => print_mp = true,
            "--type" => {
                let (t, at) = parse_at(&need(&mut i)).expect("--type TEXT@SECONDS");
                script.push(Script { at, action: Action::Type(t.replace("\\n", "\n")) });
            }
            "--swap" => {
                let (p, at) = parse_at(&need(&mut i)).expect("--swap PATH@SECONDS");
                script.push(Script { at, action: Action::Floppy(p) });
            }
            "--key" => {
                let (k, at) = parse_at(&need(&mut i)).expect("--key NAME@SECONDS");
                let key = Key::from_name(&k).unwrap_or_else(|| panic!("unknown key {k}"));
                script.push(Script { at, action: Action::Key(key) });
            }
            other => {
                eprintln!("unknown option {other}\n\n{USAGE}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    if boot_floppy {
        match cfg.model {
            Model::Dandelion => cfg.alt_boot = 2,
            _ => cfg.boot_keys.push(100),
        }
    }
    if !memory_set && cfg.model != Model::Dandelion {
        cfg.memory_kw = 0;
    }

    let mut m = match machine::create(&cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("dunnock: {e}");
            std::process::exit(1);
        }
    };

    if headless || !cfg!(feature = "gui") {
        run_headless(m.as_mut(), seconds, shot, shot_every, print_mp, script);
    } else {
        #[cfg(feature = "gui")]
        dunnock::frontend::window::run(m, &cfg);
    }
}

fn run_headless(
    m: &mut dyn Machine,
    seconds: f64,
    shot: Option<PathBuf>,
    shot_every: Option<f64>,
    print_mp: bool,
    mut script: Vec<Script>,
) {
    script.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap());
    let start = Instant::now();
    let slice = 10_000_000u64; // 10 ms
    let end = (seconds * 1e9) as u64;
    let mut last_mp = None;
    let mut next_shot = shot_every.map(|s| (s * 1e9) as u64);
    let mut shot_n = 0;
    let mut pending: std::collections::VecDeque<(Key, bool)> = Default::default();
    let mut si = 0;
    let cmds = dunnock::frontend::console::spawn_stdin();
    let end = if seconds <= 0.0 { u64::MAX } else { end };
    'outer: while m.now_ns() < end {
        while let Ok(c) = cmds.try_recv() {
            match c {
                dunnock::frontend::console::Command::Quit => break 'outer,
                dunnock::frontend::console::Command::Type(t) => script.push(Script { at: m.now_ns() as f64 / 1e9, action: Action::Type(t) }),
                dunnock::frontend::console::Command::Key(k) => match Key::from_name(&k) {
                    Some(k) => script.push(Script { at: m.now_ns() as f64 / 1e9, action: Action::Key(k) }),
                    None => eprintln!("unknown key {k}"),
                },
                dunnock::frontend::console::Command::Screenshot(p) => {
                    m.refresh_display();
                    if let Err(e) = std::fs::write(&p, m.framebuffer().to_png()) {
                        eprintln!("screenshot: {e}");
                    }
                    eprintln!("[{:.1}s] screenshot {p}  {}", m.now_ns() as f64 / 1e9, m.status());
                }
                other => {
                    dunnock::frontend::console::apply(m, other);
                }
            }
            script.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap());
        }
        let t = m.now_ns();
        while si < script.len() && (script[si].at * 1e9) as u64 <= t {
            match &script[si].action {
                Action::Key(k) => {
                    pending.push_back((*k, true));
                    pending.push_back((*k, false));
                }
                Action::Floppy(p) => {
                    if let Err(e) = m.insert_floppy(Some(std::path::Path::new(p))) {
                        eprintln!("floppy {p}: {e}");
                    }
                }
                Action::Type(s) => {
                    for c in s.chars() {
                        if let Some((k, shift)) = Key::from_char(c) {
                            if shift {
                                pending.push_back((Key::LShift, true));
                            }
                            pending.push_back((k, true));
                            pending.push_back((k, false));
                            if shift {
                                pending.push_back((Key::LShift, false));
                            }
                        }
                    }
                }
            }
            si += 1;
        }
        // Feed queued key transitions at a human pace (one per 30 ms).
        if let Some((k, d)) = pending.pop_front() {
            m.key(k, d);
            m.run_for(30_000_000);
        } else {
            m.run_for(slice);
        }
        if print_mp {
            let mp = m.mp_code();
            if mp != last_mp {
                println!("[{:9.3}s] MP {}", m.now_ns() as f64 / 1e9, mp.map(|v| if m.name().contains("6085") { format!("{v:04x}") } else { format!("{v:04}") }).unwrap_or("----".into()));
                last_mp = mp;
            }
        }
        let tty = m.take_tty_output();
        if !tty.is_empty() {
            print!("{}", String::from_utf8_lossy(&tty));
        }
        if let (Some(ns), Some(p)) = (next_shot, &shot) {
            if m.now_ns() >= ns {
                m.refresh_display();
                let path = p.with_extension(format!("{shot_n}.png"));
                std::fs::write(&path, m.framebuffer().to_png()).ok();
                shot_n += 1;
                next_shot = Some(ns + (shot_every.unwrap() * 1e9) as u64);
            }
        }
    }
    let el = start.elapsed().as_secs_f64();
    eprintln!("ran {:.1} emulated s in {:.1} s ({:.2}x)  {}", seconds, el, seconds / el, m.status());
    if let Some(p) = shot {
        m.refresh_display();
        std::fs::write(&p, m.framebuffer().to_png()).expect("screenshot");
        eprintln!("screenshot: {}", p.display());
    }
    m.shutdown();
}
