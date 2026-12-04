//! Fast power-on smoke tests using the firmware in `roms/`.

use dunnock::config::Config;
use dunnock::machine::{self, Model};

fn cfg(model: Model) -> Config {
    let mut c = Config::default();
    c.model = model;
    c.rom_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/roms").into();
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

/// The 6085-II is reserved: asking for it reports why rather than running.
#[test]
fn duke_is_reserved() {
    assert!(machine::create(&cfg(Model::Duke)).is_err());
}
