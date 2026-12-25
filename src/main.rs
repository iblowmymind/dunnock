//! Dunnock command-line entry point.

// A program with windows of its own: Windows opens no console beside it (see
// `host::terminal`).  A debug build keeps the console, for panics.
#![cfg_attr(all(windows, feature = "gui", not(debug_assertions)), windows_subsystem = "windows")]

use dunnock::frontend::console::{self, Command};
use dunnock::config::{BootDevice, Config, DateTime, NetInterface, TodMode};
use dunnock::host::terminal;
use dunnock::input::Key;
use dunnock::machine::{self, Machine, Model};
use std::path::PathBuf;
use std::time::Instant;

const USAGE: &str = "\
Dunnock - Xerox D-machine multisystem emulator

usage: dunnock [--machine NAME | -config FILE] [-start] [options]

With no arguments, the machine manager is opened.

  -m, --machine NAME   a machine from the manager
  -config FILE         a configuration file outside the manager
  -start               start the machine as soon as the window opens
  --list-machines      list the library's machines and exit
  --type M             system type: 8010 (default), 6085, 6085-II, 1100, 1132, alto,
                       viewboard1, viewboard2, viewboard3 (XGV-PC), 860
  --set alto.system_type=AltoI|OneKRom|TwoKRom|ThreeKRam (default ThreeKRam)
  --hd PATH            rigid disk image (on the 8010, a Trident pack is Trident unit 0)
  --floppy PATH        floppy image (.imd or .dmk)
  --floppy2 PATH       (860) the disc in the right disc station
  --memory KW          memory in kilowords (128..768..1792 for 8010)
  --host-id ID         Ethernet host address, e.g. 00:00:aa:01:23:45
  --net SPEC           none | nethub:HOST:PORT | local (Drongo; --set localnet.prefix=DIR) |
                       pcap:ADAPTER (a host Ethernet adapter through libpcap or Npcap)
  --list-adapters      list the host Ethernet adapters for --net pcap: and exit
  --tod TIME           host | OFFSET (y mo d h m s with +/-) |
                       YYYY-MM-DD [HH:MM:SS] (fixed)
  --boot-key CODE      hold keyboard scan code at boot
  --fast               uncap processor speed
  --fast-disks         uncap disk speed
  --set S.KEY=VALUE    set any configuration key, e.g. --set 6085.word13=220c
  --save-config        write the configuration (with overrides) back to FILE
  --print-config       print the effective configuration and exit
  --list-disk-types    list the disk and floppy types for each system and exit

machine specific:
  --boot DEVICE        (8010) default | rigid | floppy | ethernet | rigid-diagnostics |
   floppy-diagnostics | ethernet-diagnostics | alternate-ethernet |
   trident1..3-diagnostics | head-cleaning
  --trident N PATH     (8010) Trident pack in unit N (0..3) of the large-disk
                       controller, which replaces the rigid disk (repeatable)
  --print-server       (8010) attach a Raven laser printer to the LSEP
  --eeprom PATH        (6085) use this EEPROM image instead of the configuration
  --boot-rom PATH      (6085) boot ROM image
  --disk-type T        (6085) rigid disk type (see --list-disk-types)

disks:
  --new-disk TYPE PATH create a new, formatted rigid disk image and exit
  --new-floppy TYPE PATH
                       create a new, unformatted floppy image and exit
  --rebind-disk PATH   (ViewBoards) bind a BTYDSK01.DSK to this machine's processor
                       ID (--host-id), as SECURE.EXE does, and exit
  --alto-pack N PACK DISK
                       1100: install a 12- or 14-sector Alto pack into partition
                       N (1 or 2) of SA4000 DISK. For a new disk use Storage >
                       Convert Alto Pack in the window.

headless / automation:
  --headless           no window
  --seconds S          emulated seconds to run (0 = until 'quit' on stdin)
  --screenshot PATH    write the screen as PNG at the end
  --shot-every S       also write PATH.<n>.png every S emulated seconds
  --type-text TEXT@T   type TEXT at emulated time T (repeatable; \\n = Return)
  --key NAME@T         press and release key NAME at time T (repeatable)
  --tty-text TEXT@T    send TEXT to the maintenance TTY / server terminal at time T
                       (8010 printer port; \\n = Return)
  --swap PATH@T        change the floppy at time T (repeatable)
  --print-mp           log maintenance-panel code changes
  --realtime           headless: run at the real machine's speed (for network peers
                       that keep wall-clock time, e.g. a Dodo boot service)

While running (window or headless), commands can be typed on stdin:
  floppy PATH | eject | floppy2 PATH | eject2 | type TEXT | tty TEXT | key NAME | keydown NAME | keyup NAME | scan CODE | scandown CODE | scanup CODE |
  dumpmem PATH |
  mouse DX DY | click [BUTTON] | press [BUTTON] | release [BUTTON] |
  screenshot PATH | reset | status | quit
";

/// `TEXT@SECONDS`: the text and its time in emulated nanoseconds.
fn parse_at(s: &str) -> Option<(String, u64)> {
    let (text, at) = s.rsplit_once('@')?;
    let at: f64 = at.parse().ok()?;
    (at.is_finite() && at >= 0.0).then(|| (text.to_string(), (at * 1e9) as u64))
}

/// Say what went wrong; the exit status to end with.
fn failed(msg: impl std::fmt::Display, status: i32) -> i32 {
    eprintln!("dunnock: {msg}");
    status
}

fn die(msg: impl std::fmt::Display) -> ! {
    terminal::tell(&format!("dunnock: {msg}"));
    std::process::exit(2)
}

fn main() {
    #[cfg(feature = "gui")]
    let joined = terminal::attach();
    let args: Vec<String> = std::env::args().skip(1).collect();

    // The configuration comes first (a file, or a machine of the
    // library); everything else overrides it.
    let value_of = |names: &[&str]| args.iter().position(|a| names.contains(&a.as_str())).map(|i| args.get(i + 1).cloned().unwrap_or_else(|| die(format!("{} needs a value", args[i]))));
    let explicit_config = value_of(&["-config", "--config"]).map(PathBuf::from);
    let machine_name = value_of(&["-m", "--machine"]);
    let cfg_path = match (&explicit_config, &machine_name) {
        (Some(p), _) => p.clone(),
        (None, Some(name)) => {
            let lib = dunnock::library::Library::open(&dunnock::library::data_dir());
            match lib.profiles.iter().find(|p| p.id == *name || p.config.display_name().eq_ignore_ascii_case(name)) {
                Some(p) => p.config.path.clone().unwrap(),
                None => die(format!("there is no machine called {name} in {}", lib.root.display())),
            }
        }
        (None, None) => Config::default_path(),
    };
    let (mut cfg, warnings) = Config::load(&cfg_path);
    for w in warnings {
        eprintln!("dunnock: {w}");
    }

    let mut headless = false;
    let mut realtime = false;
    let mut seconds = 60.0f64;
    let mut shot: Option<PathBuf> = None;
    let mut shot_every: Option<f64> = None;
    let mut print_mp = false;
    let mut script: Vec<(u64, Command)> = Vec::new();
    let mut save = false;
    let mut rigid_given = false;
    let mut print_config = false;
    let mut trident_given = false;

    let mut i = 0;
    let need = |i: &mut usize| -> String {
        *i += 1;
        args.get(*i).cloned().unwrap_or_else(|| die(format!("missing value for {}", args[*i - 1])))
    };
    while i < args.len() {
        let a = args[i].clone();
        match a.as_str() {
            "-h" | "-help" | "--help" => {
                print!("{USAGE}");
                return;
            }
            "-config" | "--config" | "-m" | "--machine" => {
                need(&mut i);
            }
            "--list-machines" => {
                let lib = dunnock::library::Library::open(&dunnock::library::data_dir());
                println!("Machines in {}:", lib.root.display());
                for p in &lib.profiles {
                    println!("  {:<24} {:<28} {}", p.id, p.config.display_name(), p.config.model_label());
                }
                return;
            }
            "--list-adapters" => {
                match dunnock::host::net::pcap::devices() {
                    Ok(list) if list.is_empty() => println!("No Ethernet adapters found (capture may need administrator rights)."),
                    Ok(list) => {
                        for d in list {
                            println!("  {:<40} {}", d.name, d.description);
                        }
                    }
                    Err(e) => die(format!("cannot list adapters: {e}")),
                }
                return;
            }
            "-start" | "--start" => cfg.start = true,
            "--type" | "--model" => {
                let v = need(&mut i);
                cfg.model = Model::from_name(&v).unwrap_or_else(|| die(format!("unknown system type {v}")))
            }
            "--hd" => {
                cfg.hard_disk = Some(need(&mut i).into());
                rigid_given = true;
            }
            "--trident" => {
                let unit: usize = need(&mut i).parse().ok().filter(|&u| u < dunnock::config::TRIDENT_UNITS).unwrap_or_else(|| die("--trident N PATH (N = 0..3)"));
                let path = PathBuf::from(need(&mut i));
                if !dunnock::machine::dandelion::trident::is_trident_image(&path) {
                    die(format!("{} is not a Trident pack (create one with --new-disk t80|t300 PATH)", path.display()));
                }
                cfg.trident_controller = true;
                cfg.trident_disks[unit] = Some(path);
                trident_given = true;
            }
            "--floppy" => cfg.floppy = Some(need(&mut i).into()),
            "--floppy2" => cfg.floppy2 = Some(need(&mut i).into()),
            "--eeprom" => cfg.eeprom = Some(need(&mut i).into()),
            "--boot-rom" => cfg.boot_rom = Some(need(&mut i).into()),
            "--memory" => {
                let v = need(&mut i);
                cfg.set("system", "memory", &v).unwrap_or_else(|e| die(e))
            }
            "--host-id" => {
                let v = need(&mut i);
                cfg.set("system", "host_id", &v).unwrap_or_else(|e| die(e))
            }
            "--net" => {
                let v = need(&mut i);
                if v == "none" {
                    cfg.net_interface = NetInterface::None;
                } else if v == "local" {
                    cfg.net_interface = NetInterface::Local;
                } else if let Some(rest) = v.strip_prefix("nethub:") {
                    let (h, p) = rest.rsplit_once(':').unwrap_or((rest, "3333"));
                    cfg.net_interface = NetInterface::NetHub;
                    cfg.nethub_host = h.to_string();
                    cfg.nethub_port = p.parse().unwrap_or_else(|_| die(format!("bad port in {v}")));
                } else if let Some(dev) = v.strip_prefix("pcap:") {
                    cfg.net_interface = NetInterface::Pcap;
                    cfg.pcap_device = dev.to_string();
                } else {
                    die(format!("--net: expected none, local, nethub:HOST:PORT or pcap:ADAPTER, not {v}"));
                }
            }
            "--tod" => {
                let v = need(&mut i);
                if let Some(m) = TodMode::from_key(&v) {
                    cfg.tod_mode = m;
                    if matches!(v.to_ascii_lowercase().as_str(), "host-y2k" | "y2k") {
                        cfg.tod_offset = dunnock::config::ClockOffset::Y2K;
                    }
                } else if let Some(d) = DateTime::parse(&v) {
                    cfg.tod_mode = TodMode::Fixed;
                    cfg.tod_date_time = d;
                } else if let Some(o) = dunnock::config::ClockOffset::parse(&v) {
                    cfg.tod_mode = TodMode::Offset;
                    cfg.tod_offset = o;
                } else {
                    die(format!("--tod: bad mode, date or offset {v}"));
                }
            }
            "--boot" => {
                let v = need(&mut i);
                cfg.boot = BootDevice::from_key(&v).unwrap_or_else(|| die(format!("unknown boot device {v}")))
            }
            "--boot-floppy" => cfg.boot = BootDevice::Floppy,
            "--alt-boot" => {
                let n: i32 = need(&mut i).parse().unwrap_or_else(|_| die("--alt-boot N"));
                cfg.boot = BootDevice::ALL.into_iter().find(|b| b.alt_boot_count() == n).unwrap_or(BootDevice::Default);
            }
            "--boot-key" => cfg.boot_keys.push(need(&mut i).parse().unwrap_or_else(|_| die("--boot-key CODE"))),
            "--fast" => cfg.speed_limit = dunnock::config::SpeedLimit::Unlimited,
            "--fast-disks" => cfg.fast_disks = true,
            "--print-server" => cfg.print_server = true,
            "--disk-type" => {
                let v = need(&mut i);
                cfg.daybreak.set("disk_type", &v).unwrap_or_else(|e| die(e))
            }
            "--set" => {
                let v = need(&mut i);
                let (k, val) = v.split_once('=').unwrap_or_else(|| die("--set SECTION.KEY=VALUE"));
                let (sec, key) = k.split_once('.').unwrap_or_else(|| die("--set SECTION.KEY=VALUE"));
                cfg.set(sec.trim(), key.trim(), val.trim()).unwrap_or_else(|e| die(e));
            }
            "--save-config" => save = true,
            "--print-config" => print_config = true,
            "--list-disk-types" => {
                print!("{}", dunnock::machine::disk_types_text());
                return;
            }
            "--new-disk" => {
                let t = need(&mut i);
                let p = PathBuf::from(need(&mut i));
                match dunnock::machine::new_disk(cfg.model, &t, &p, cfg.host_id) {
                    Ok(desc) => {
                        println!("created {}: {desc}", p.display());
                        return;
                    }
                    Err(e) => die(e),
                }
            }
            "--new-floppy" => {
                let t = need(&mut i);
                let path = PathBuf::from(need(&mut i));
                let types = dunnock::machine::floppy_types(&cfg);
                let kind = types.iter().find(|kind| kind.key == t).unwrap_or_else(|| die(format!("unknown floppy type {t} for the {} (see --list-disk-types)", cfg.model.label())));
                let path = dunnock::host::media::floppy::FloppyType::file(path);
                kind.create(&path).unwrap_or_else(|e| die(e));
                println!("created {}: {}, unformatted", path.display(), kind.label);
                return;
            }
            "--rebind-disk" => {
                let p = PathBuf::from(need(&mut i));
                if !cfg.model.is_viewboard() {
                    die("--rebind-disk is for the ViewBoards (--type viewboard1/2/3)");
                }
                match dunnock::machine::viewboard::rebind_disk(&p, cfg.host_mac()) {
                    Ok(msg) => {
                        println!("{msg}");
                        return;
                    }
                    Err(e) => die(e),
                }
            }
            "--alto-pack" => {
                let n: usize = need(&mut i).parse().unwrap_or_else(|_| die("--alto-pack N PACK DISK"));
                let pack = PathBuf::from(need(&mut i));
                let disk = PathBuf::from(need(&mut i));
                let run = || -> Result<String, String> {
                    let bytes = std::fs::read(&pack).map_err(|e| format!("{}: {e}", pack.display()))?;
                    let p = dunnock::machine::dolphin::altopack::AltoPack::parse(&bytes)?;
                    let mut d = dunnock::machine::dolphin::rdc::Sa4000::load(&disk).map_err(|e| format!("{}: {e}", disk.display()))?;
                    let pages = d.install_alto_partition(n, &p)?;
                    d.save_as(&disk).map_err(|e| e.to_string())?;
                    Ok(format!("{pages} pages ({}x{}x{} pack) into partition {n}", p.cylinders, p.heads, p.sectors))
                };
                match run() {
                    Ok(m) => {
                        println!("installed {}: {m}", pack.display());
                        return;
                    }
                    Err(e) => die(e),
                }
            }
            "--headless" => headless = true,
            "--realtime" => realtime = true,
            "--seconds" => seconds = need(&mut i).parse().ok().filter(|s: &f64| s.is_finite()).unwrap_or_else(|| die("--seconds S")),
            "--screenshot" => shot = Some(need(&mut i).into()),
            // (An interval of nothing would write a picture every slice.)
            "--shot-every" => shot_every = Some(need(&mut i).parse().ok().filter(|s: &f64| s.is_finite() && *s >= 0.01).unwrap_or_else(|| die("--shot-every S (at least 0.01)"))),
            "--print-mp" => print_mp = true,
            "--tty-text" => {
                let (t, at) = parse_at(&need(&mut i)).unwrap_or_else(|| die("--tty-text TEXT@SECONDS"));
                script.push((at, Command::Tty(t.replace("\\n", "\n"))));
            }
            "--type-text" | "--typein" => {
                let (t, at) = parse_at(&need(&mut i)).unwrap_or_else(|| die("--type-text TEXT@SECONDS"));
                script.push((at, Command::Type(t.replace("\\n", "\n"))));
            }
            "--swap" => {
                let (p, at) = parse_at(&need(&mut i)).unwrap_or_else(|| die("--swap PATH@SECONDS"));
                script.push((at, Command::Floppy(machine::FloppyDrive::First, p)));
            }
            "--key" => {
                let (k, at) = parse_at(&need(&mut i)).unwrap_or_else(|| die("--key NAME@SECONDS"));
                if Key::from_name(&k).is_none() {
                    die(format!("unknown key {k}"));
                }
                script.push((at, Command::Key(k)));
            }
            other => die(format!("unknown option {other}\n\n{USAGE}")),
        }
        i += 1;
    }
    if cfg.model == Model::Dandelion {
        // --hd with a Trident pack is unit 0; with any other image it
        // selects the rigid disk, which cannot go with Trident drives.
        if rigid_given {
            if cfg.hard_disk.as_deref().is_some_and(dunnock::machine::dandelion::trident::is_trident_image) {
                cfg.trident_controller = true;
                cfg.trident_disks[0] = cfg.hard_disk.take();
            } else if trident_given {
                die("--hd with a rigid disk image cannot be combined with --trident: an 8010 has either the rigid disk or Trident drives");
            } else {
                cfg.trident_controller = false;
            }
        }
        cfg.adopt_trident_rigid_disk();
    }
    if print_config {
        print!("{}", cfg.to_text());
        return;
    }
    if save {
        match cfg.save(None) {
            Ok(()) => eprintln!("dunnock: saved configuration to {}", cfg.path.as_ref().unwrap().display()),
            Err(e) => die(format!("saving configuration: {e}")),
        }
    }

    if headless || !cfg!(feature = "gui") {
        // The run's exit status.  (Worked out in a block of its own, so
        // that the hold on the disks is let go before the process exits.)
        let status = (|| {
            // Held to the end of the run: no other machine may write these.
            let _images = match dunnock::host::media::ImageLocks::acquire(cfg.images()) {
                Ok(images) => images,
                Err(e) => return failed(e, 2),
            };
            let mut m = match machine::create(&cfg) {
                Ok(m) => m,
                Err(e) => return failed(e, 2),
            };
            // If the emulation panics, what the guest wrote to its disks
            // is still good: save it before going down.
            let run = std::panic::AssertUnwindSafe(|| run_headless(m.as_mut(), cfg.floppy_write_protect, seconds, shot, shot_every, print_mp.then_some(cfg.model), realtime, script));
            match std::panic::catch_unwind(run) {
                Ok(Ok(())) => 0,
                Ok(Err(unsaved)) => failed(format!("not saved: {unsaved}"), 1),
                Err(_) => {
                    eprintln!("dunnock: the emulation failed; saving the disks");
                    if let Err(e) = machine::shutdown_after_panic(m) {
                        eprintln!("dunnock: not saved: {e}");
                    }
                    101
                }
            }
        })();
        if status != 0 {
            std::process::exit(status);
        }
    } else {
        #[cfg(feature = "gui")]
        {
            // A configuration file named on the command line runs as it
            // is, beside the library's machines; a library machine starts.
            let start = cfg.start;
            let launch = match (explicit_config, machine_name) {
                (Some(_), _) => dunnock::frontend::window::Launch { start: start.then(String::new), external: Some(cfg) },
                (None, Some(name)) => dunnock::frontend::window::Launch { start: Some(name), external: None },
                (None, None) => dunnock::frontend::window::Launch::default(),
            };
            if let Some(joined) = joined {
                joined.leave();
            }
            dunnock::frontend::window::run(launch);
        }
    }
}

fn run_headless(
    m: &mut dyn Machine,
    write_protect: bool,
    seconds: f64,
    shot: Option<PathBuf>,
    shot_every: Option<f64>,
    print_mp: Option<Model>,
    realtime: bool,
    mut script: Vec<(u64, Command)>,
) -> Result<(), String> {
    // Latest first, so the next one due is popped off the end (reversed
    // first, so that entries for the same time keep their order).
    script.reverse();
    script.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let start = Instant::now();
    let mut last_mp = None;
    let consoles = m.consoles();
    let mut next_shot = shot_every.map(|s| (s * 1e9) as u64);
    let mut shot_n = 0;
    let mut typist = machine::Typist::default();
    // The disks are saved as the machine runs, as in the window.
    let mut checkpoint = dunnock::host::media::WriteBack::every(std::time::Duration::from_secs(15));
    let cmds = console::spawn_stdin();
    console::catch_signals();
    let until_quit = seconds <= 0.0;
    let end = if until_quit { u64::MAX } else { (seconds * 1e9) as u64 };
    'outer: while m.now_ns() < end {
        if console::stop_requested() {
            eprintln!("dunnock: signal received; saving and exiting");
            break;
        }
        while let Ok(c) = cmds.try_recv() {
            // With no time limit, stdin is the only way to stop the run:
            // once it closes, save and exit rather than run forever.
            if matches!(c, Command::EndOfInput) && until_quit {
                eprintln!("dunnock: end of input; saving and exiting");
                break 'outer;
            }
            if !console::apply(m, &mut typist, c, write_protect) {
                break 'outer;
            }
        }
        while script.last().is_some_and(|(at, _)| *at <= m.now_ns()) {
            let (_, c) = script.pop().unwrap();
            console::apply(m, &mut typist, c, write_protect);
        }
        typist.feed(m);
        // Typing goes at the guest's pace only if it is fed often enough.
        m.run_for_deferred(if typist.is_empty() { 10_000_000 } else { 1_000_000 });
        if checkpoint.due(true) {
            if let Some(e) = checkpoint.done(m.save()) {
                eprintln!("dunnock: not saved: {e}; trying again");
            }
        }
        if realtime {
            let ahead = std::time::Duration::from_nanos(m.now_ns()).saturating_sub(start.elapsed());
            if !ahead.is_zero() {
                std::thread::sleep(ahead);
            }
        }
        if let Some(model) = print_mp {
            let mp = m.mp_code();
            if mp != last_mp {
                println!("[{:9.3}s] MP {}", m.now_ns() as f64 / 1e9, model.mp_figures(mp));
                last_mp = mp;
            }
        }
        let mut tty = m.take_tty_output();
        if tty.is_empty() {
            // Without a window, `console` ports print here.
            for (_, pipe) in &consoles {
                tty.extend(pipe.take_output());
            }
        }
        if !tty.is_empty() {
            print!("{}", String::from_utf8_lossy(&tty));
            let _ = std::io::Write::flush(&mut std::io::stdout());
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
    let ran = m.now_ns() as f64 / 1e9;
    eprintln!("ran {:.1} emulated s in {:.1} s ({:.2}x)  {}", ran, el, ran / el, m.status());
    if let Some(p) = shot {
        m.refresh_display();
        match std::fs::write(&p, m.framebuffer().to_png()) {
            Ok(()) => eprintln!("screenshot: {}", p.display()),
            Err(e) => eprintln!("screenshot {}: {e}", p.display()),
        }
    }
    m.shutdown()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "nan" parses as a number; sorting the script by it would panic.
    #[test]
    fn script_times_are_finite_and_not_negative() {
        assert_eq!(parse_at("a@b@1.5"), Some(("a@b".into(), 1_500_000_000)));
        for bad in ["x@nan", "x@inf", "x@-1", "x@", "x"] {
            assert_eq!(parse_at(bad), None, "{bad}");
        }
    }
}
