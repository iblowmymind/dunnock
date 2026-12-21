//! Machines boot from the Ethernet through Drongo, end to end: a prefix's
//! File Service holds Xerox's Standard Etherboot Files, and a 6085 or an
//! 8010 on Local network services boots from it.
//!
//! The files are Xerox software and not in the repository: these run when
//! DUNNOCK_ETHERBOOT_DIR names a folder of them, taken off their floppies
//! (bitsavers bits/Xerox/Services/Standard_Etherboot_Files_*.zip), as
//! `cargo test --test drongo_netboot -- --ignored --nocapture`.

use dunnock::config::{BootDevice, Config, NetInterface};
use dunnock::machine::{self, Model};
use std::path::{Path, PathBuf};

/// A prefix with the boot files of `files` in a file drawer, mapped to the
/// numbers their BootService.profile gives them, set up by genesis and
/// running the Boot Service, with its ports picked by the system.
fn etherboot_prefix(files: &Path, name: &str) -> PathBuf {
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
    p.set_active(drongo::catalog::Service::Boot, true).unwrap();
    let volumes = drongo::volumes::Volumes::open(&dir.join("fs")).unwrap();
    volumes.create("Test").unwrap();
    volumes.set_state("Test", drongo::volumes::State::Online).unwrap();
    volumes.add_drawer("Test", "Boot Files", "Admin", 0).unwrap();
    let drawer = volumes.drawer_dir("Test", "Boot Files");
    let mut profile = String::new();
    for f in std::fs::read_dir(files).unwrap().flatten() {
        let data = std::fs::read(f.path()).unwrap();
        if f.file_name() == "BootService.profile" {
            let text = String::from_utf8_lossy(&data).replace('\r', "\n");
            for key in text.lines().filter(|l| l.starts_with("Key:")) {
                let (entry, file) = key.trim_end().rsplit_once(' ').unwrap();
                profile.push_str(&format!("{entry} [Test]<Boot Files>{file}\n"));
            }
        } else {
            std::fs::write(drawer.join(f.file_name()), data).unwrap();
        }
    }
    assert!(!profile.is_empty(), "no BootService.profile in {}", files.display());
    std::fs::create_dir_all(dir.join("boot")).unwrap();
    std::fs::write(dir.join("boot/BootService.profile"), profile).unwrap();
    dir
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
