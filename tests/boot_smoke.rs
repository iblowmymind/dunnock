//! Fast power-on smoke tests using the firmware in `roms/`.

use dunnock::config::Config;
use dunnock::machine::{self, Model};

fn cfg(model: Model) -> Config {
    let mut c = Config::default();
    c.model = model;
    if model != Model::Dandelion {
        c.memory_kw = 0;
    }
    c
}

/// The 8010 IOP PROMs pass their self-tests, load the boot microcode into
/// the CP, and start probing for a boot device (MP 0149 with no disk).
#[test]
fn dandelion_reaches_boot_device_probe() {
    let mut m = machine::create(&cfg(Model::Dandelion)).expect("8010");
    let mut seen = Vec::new();
    while m.now_ns() < 8_000_000_000 {
        m.run_for(10_000_000);
        if let Some(mp) = m.mp_code() {
            if seen.last() != Some(&mp) {
                seen.push(mp);
            }
        }
    }
    assert!(seen.contains(&8888), "lamp test: {seen:?}");
    assert!(seen.contains(&135) && seen.contains(&149), "boot sequence: {seen:?}");
}

/// With the Options card's devices fitted (the RS232C port, and a laser
/// printer on the LSEP) the PROMs still reach the boot-device probe, and
/// the printer warms up.
#[test]
fn dandelion_with_the_options_card_reaches_boot_device_probe() {
    let mut c = cfg(Model::Dandelion);
    c.rs232 = "console".into();
    c.print_server = true;
    let mut m = machine::create(&c).expect("8010");
    let mut seen = Vec::new();
    while m.now_ns() < 8_000_000_000 {
        m.run_for(10_000_000);
        if let Some(mp) = m.mp_code() {
            if seen.last() != Some(&mp) {
                seen.push(mp);
            }
        }
    }
    assert!(seen.contains(&149), "boot sequence: {seen:?}");
    let status = m.status();
    assert!(status.contains("laser printer ready"), "{status}");
}

/// The 6085 boot ROM passes its PIC/PIT/USART/timer self-tests and puts up
/// the boot-icon screen (video on, with the gate-array mix it programs).
#[test]
fn daybreak_reaches_boot_selection() {
    let mut m = machine::create(&cfg(Model::Daybreak)).expect("6085");
    m.run_for(12_000_000_000);
    let status = m.status();
    assert!(status.contains("DCtl ca"), "{status}");
    m.refresh_display();
    let fb = m.framebuffer();
    // The icons along the bottom of the 19" screen leave black pixels.
    let dark = fb.pixels.iter().filter(|&&p| p == 0).count();
    assert!(dark > 1000 && dark < fb.pixels.len() / 2, "dark pixels {dark}");
}

/// The 6085-2 starts from its own 32 KB IOP-2 boot ROM.
#[test]
fn duke_boots_its_rom() {
    let mut m = machine::create(&cfg(Model::Duke)).expect("6085-2");
    m.run_for(200_000_000);
    // The ROM's power-on MP codes run past its first self-tests.
    let s = m.status();
    assert!(s.contains("IOP f8"), "{s}");
}
