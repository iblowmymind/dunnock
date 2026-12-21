//! Machines boot from the Ethernet through Drongo, end to end: a prefix's
//! File Service holds Xerox's Standard Etherboot Files, and a 6085 or an
//! 8010 on Local network services boots from it.
//!
//! The files are Xerox software and not in the repository: these run when
//! DUNNOCK_ETHERBOOT_DIR names a folder of them, taken off their floppies
//! (bitsavers bits/Xerox/Services/Standard_Etherboot_Files_*.zip), as
//! `cargo test --test drongo_netboot -- --ignored --nocapture`.  The
//! Dorado's boot button is tried the same way on the Alto NetExec, from
//! the folder DUNNOCK_DORADO_BOOT_DIR names (`IO/Murray` of
//! `crates/drongo/scripts/parc-mirror.py --preset 1132-alto`).

use dunnock::config::{BootDevice, Config, NetInterface};
use dunnock::machine::{self, Model};
use std::path::{Path, PathBuf};

/// A prefix set up by genesis, with its ports picked by the system, that has
/// `files` (name, contents) in a file drawer and `keys` (boot number, file)
/// mapped to them, and runs the Boot and Pup services.
fn boot_prefix(name: &str, files: &[(String, Vec<u8>)], keys: &[(String, String)]) -> PathBuf {
    use drongo::prefix::profile::{NETWORK, SERVER};
    let dir = std::env::temp_dir().join(format!("dunnock-netboot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let p = drongo::prefix::Prefix::open(&dir).unwrap();
    for (section, entry) in [(NETWORK, "NetHub Address"), (SERVER, "Executive Address"), (SERVER, "Management Address")] {
        p.set(section, entry, "127.0.0.1:0").unwrap();
    }
    use drongo::genesis::{Admin, Genesis};
    let admin = Admin { name: "Admin".into(), password: "testpass".into(), description: String::new() };
    let genesis = Genesis { network: 1, server: "Dunnock:Test:Xerox".into(), description: String::new(), admin, file_service: "Files".into() };
    drongo::genesis::run(&p, &genesis).unwrap();
    // A new prefix runs no service until it is told to.
    for service in [drongo::catalog::Service::Boot, drongo::catalog::Service::Pup] {
        p.set_active(service, true).unwrap();
    }
    let volumes = drongo::volumes::Volumes::open(&dir.join("fs")).unwrap();
    volumes.create("Test").unwrap();
    volumes.set_state("Test", drongo::volumes::State::Online).unwrap();
    volumes.add_drawer("Test", "Boot Files", "Admin", 0).unwrap();
    let drawer = volumes.drawer_dir("Test", "Boot Files");
    for (file, data) in files {
        std::fs::write(drawer.join(file), data).unwrap();
    }
    let profile: String = keys.iter().map(|(key, file)| format!("Key: {key} [Test]<Boot Files>{file}\n")).collect();
    std::fs::create_dir_all(dir.join("boot")).unwrap();
    std::fs::write(dir.join("boot").join(drongo::boot_service::PROFILE_FILE), profile).unwrap();
    dir
}

/// A prefix with the Standard Etherboot Files of `folder`, mapped to the
/// numbers their BootService.profile gives them.
fn etherboot_prefix(folder: &Path, name: &str) -> PathBuf {
    let (mut files, mut keys) = (Vec::new(), Vec::new());
    for f in std::fs::read_dir(folder).unwrap().flatten() {
        let (file, data) = (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap());
        if file == drongo::boot_service::PROFILE_FILE {
            let text = String::from_utf8_lossy(&data).replace('\r', "\n");
            keys.extend(text.lines().filter_map(|l| l.strip_prefix("Key:")).map(|entry| {
                let (key, file) = entry.trim().rsplit_once(' ').unwrap();
                (key.to_owned(), file.to_owned())
            }));
        } else {
            files.push((file, data));
        }
    }
    assert!(!keys.is_empty(), "no BootService.profile in {}", folder.display());
    boot_prefix(name, &files, &keys)
}

/// The MP codes a machine shows on its way through `seconds` of
/// emulated time, each once in a row.
fn mp_codes(m: &mut dyn machine::Machine, seconds: u64) -> Vec<u16> {
    let mut seen: Vec<u16> = Vec::new();
    while m.now_ns() < seconds * 1_000_000_000 {
        m.run_for(10_000_000);
        if let Some(mp) = m.mp_code() {
            if seen.last() != Some(&mp) {
                seen.push(mp);
            }
        }
    }
    seen
}

fn netboot(model: Model, seconds: u64) -> Vec<u16> {
    let Some(files) = std::env::var_os("DUNNOCK_ETHERBOOT_DIR") else {
        panic!("set DUNNOCK_ETHERBOOT_DIR to a folder of the Standard Etherboot Files");
    };
    let prefix = etherboot_prefix(Path::new(&files), &format!("{model:?}"));
    let mut cfg = Config { model, net_interface: NetInterface::Local, ..Config::default() };
    cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
    cfg.set_alternate_boot(BootDevice::Ethernet.key());
    let mut m = machine::create(&cfg).expect("machine");
    let seen = mp_codes(m.as_mut(), seconds);
    m.refresh_display();
    let fb = m.framebuffer();
    let mut ppm = format!("P6 {} {} 255\n", fb.width, fb.height).into_bytes();
    ppm.extend(fb.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
    let shot = prefix.join("screen.ppm");
    std::fs::write(&shot, ppm).unwrap();
    eprintln!("{model:?}: {seen:?}\nscreen: {}", shot.display());
    seen
}

#[test]
#[ignore = "needs DUNNOCK_ETHERBOOT_DIR"]
fn a_6085_boots_the_network_executive_from_drongo() {
    let seen = netboot(Model::Daybreak, 120);
    // With no boot server the 6085 stops at 329 asking for its microcode
    // ([0, 256, 329]); a stalled boot file stops at 201.  Booting goes
    // through many more codes (11 to several hundred, seen with drongo
    // 32c575d and 0f4e313, both ending at the Executive's menu).
    assert!(seen.len() >= 10 && !seen.ends_with(&[329]) && !seen.ends_with(&[201]), "stalled: {seen:?}");
}

#[test]
#[ignore = "needs DUNNOCK_ETHERBOOT_DIR"]
fn an_8010_boots_the_network_executive_from_drongo() {
    let seen = netboot(Model::Dandelion, 400);
    // 928 is the germ fetching the boot file over SPP; once the Network
    // Executive's menu is up, the machine cycles through 920 waiting for
    // a key (seen with drongo 65f2106; a stalled fetch never shows 920).
    let germ = seen.iter().position(|&mp| mp == 928).expect("germ never ran");
    assert!(seen[germ..].contains(&920), "stalled loading the boot file: {seen:?}");
}

#[test]
#[ignore = "needs DUNNOCK_DORADO_BOOT_DIR"]
fn each_boot_button_count_restarts_a_running_dorado_as_the_manual_says() {
    use dunnock::input::Key;
    let Some(files) = std::env::var_os("DUNNOCK_DORADO_BOOT_DIR") else {
        panic!("set DUNNOCK_DORADO_BOOT_DIR to a folder with AltoMesaDorado.eb and NetExec.boot");
    };
    let read = |name: &str| (name.to_owned(), std::fs::read(Path::new(&files).join(format!("{name}!1"))).unwrap());
    let key = |key: &str, name: &str| (key.to_owned(), name.to_owned());
    let prefix = boot_prefix(
        "dorado-button",
        &[read("AltoMesaDorado.eb"), read("NetExec.boot")],
        &[key("Dorado Microcode 3110", "AltoMesaDorado.eb"), key("Alto Boot 10", "NetExec.boot")],
    );
    let server = dunnock::localnet::run::server(&prefix).unwrap();
    let mut cfg = Config { model: Model::Dorado, net_interface: NetInterface::Local, ..Config::default() };
    cfg.options.insert("localnet.prefix".into(), prefix.display().to_string());
    let mut m = machine::create(&cfg).unwrap();
    let sent = || {
        let read = |n: &std::sync::atomic::AtomicU64| n.load(std::sync::atomic::Ordering::Relaxed);
        (read(&server.boot.stats.microcode_sent), read(&server.boot.stats.boot_sent))
    };
    eprintln!("screens in {}", prefix.display());
    // Push, with BS and QUOTE (the NetExec) held as a user would hold them,
    // and tell whether the machine was sent microcode, and the NetExec.
    let boot = |m: &mut Box<dyn machine::Machine>, step: &str, pushes: u32| {
        let before = sent();
        let keys = [Key::Backspace, Key::Quote];
        for key in keys {
            m.key(key, true);
        }
        m.push_boot_button(pushes);
        for slice in 0..3_000 {
            m.run_for_deferred(10_000_000);
            if slice == 1_500 {
                for key in keys {
                    m.key(key, false);
                }
            }
            // The server answers in real time.
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        m.refresh_display();
        std::fs::write(prefix.join(format!("{step}.ppm")), m.framebuffer().to_ppm()).unwrap();
        let after = sent();
        eprintln!("{step}: microcode {}, NetExec {}; {}", after.0 - before.0, after.1 - before.1, m.status());
        (after.0 > before.0, after.1 > before.1)
    };
    assert_eq!(boot(&mut m, "power-on", 0), (true, true));
    assert_eq!(boot(&mut m, "1-boot", 1), (false, true), "the running microcode boots");
    assert_eq!(boot(&mut m, "2-boot", 2), (false, true), "the microcode there is starts over");
    assert_eq!(boot(&mut m, "3-boot", 3), (true, true), "new microcode");
    assert_eq!(boot(&mut m, "4-boot", 4), (false, false));
    assert!(m.halted().is_some(), "four pushes shut it down");
    assert_eq!(boot(&mut m, "1-boot-when-off", 1), (true, true), "one push starts it again");
}
