use super::board::*;

fn rom(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms/viewboard/vb2").join(name)).unwrap()
}

/// TCALLEE's MOONSUN diagnostics (mgr1dgn1, 9:0162): load, start, let run
/// 500 ms, halt, and compare the halt address.
fn moonsun(bus: Bus, n: u16) -> u16 {
    let mut b = Board::new(bus, [0, 0, 0xaa, 1, 2, 3]);
    match bus {
        Bus::Isa => {
            b.write_target(0xe104, 1);
            b.load_mmc(&rom(&format!("moonsun{n}.mmc"))).unwrap();
            for (r, v) in [(0xe014, 0x44), (0xe202, 0x8000), (0xe106, 0x1000), (0xe400, 0xc000), (0xe104, 9), (0xe104, 0)] {
                b.write_target(r, v);
            }
        }
        Bus::Mca => {
            b.write_target(0xf010, 0x100);
            b.write_data(0);
            b.write_target(0xf010, 1);
            b.load_mmc(&rom(&format!("moonsun{n}.mmc"))).unwrap();
            for (r, v) in [(0xf001, 0), (0xe200, 0), (0xe002, 0), (0xe040, 0x1f), (0xe080, 0x44), (0xf010, 0x4001), (0xf010, 0xc001), (0xf010, 0x4009), (0xf010, 0x4008)] {
                b.write_target(r, v);
            }
        }
    }
    for _ in 0..4000 {
        b.run(1000);
    }
    match bus {
        Bus::Isa => {
            b.write_target(0xe104, 1);
            b.read_target(0xe400) >> 1
        }
        Bus::Mca => {
            b.write_target(0xf010, 1);
            b.read_target(0xe200)
        }
    }
}

#[test]
fn moonsun_diagnostics_halt_where_tcallee_expects() {
    for bus in [Bus::Isa, Bus::Mca] {
        for n in [1u16, 2, 3, 5] {
            assert_eq!(moonsun(bus, n), 0xff0 + n, "{bus:?} MOONSUN{n}");
        }
    }
}

/// MOONSUN4, the interrupt test (9:027c): the microcode interrupts the PC,
/// waits for the PC's doorbell, interrupts again, waits again, and halts
/// at FF4.
#[test]
fn moonsun4_interrupt_handshake() {
    let mut b = Board::new(Bus::Isa, [0, 0, 0xaa, 1, 2, 3]);
    b.write_target(0xe104, 1);
    b.load_mmc(&rom("moonsun4.mmc")).unwrap();
    for (r, v) in [(0xe014, 0x44), (0xe202, 0x8000), (0xe106, 0x1000), (0xe400, 0xc000), (0xe104, 9), (0xe020, 0x8000), (0xe020, 0x20), (0xe020, 0x40), (0xe104, 0)] {
        b.write_target(r, v);
    }
    for round in 0..2 {
        let mut n = 0;
        while !b.irq_line() {
            b.run(100);
            n += 1;
            assert!(n < 100_000, "no interrupt in round {round}");
        }
        b.write_target(0xe020, 0x20);
        b.write_target(0xe020, 0x4000);
        b.write_target(0xe020, 0x40);
    }
    for _ in 0..4000 {
        b.run(1000);
    }
    b.write_target(0xe104, 1);
    assert_eq!(b.read_target(0xe400) >> 1, 0xff4);
}

#[test]
fn disk_trailer_codec_matches_secure_exe() {
    use super::host::{decode_id, encode_id};
    // SECURE.EXE / TCALLEE 17:0000-0108.
    assert_eq!(encode_id([1, 2, 3, 4, 5, 6]), [0x6b, 0x9f, 0x62, 0x97, 0x64, 0x9e]);
    for id in [[0u8, 0, 0xaa, 1, 0x23, 0x45], [0xff, 0x10, 0x7e, 0x99, 0, 0xc3]] {
        assert_eq!(decode_id(encode_id(id)), id);
    }
}

/// The page map (6:0A0C) for both display kinds: the special pages, the
/// germ swap, and the count of mapped pages.
#[test]
fn page_map_follows_tcallee() {
    use super::host::{translate, MAP};
    for (variant, disp_page) in [(super::Variant::One, 0xffu32), (super::Variant::Two, 0xc1)] {
        let dir = std::env::temp_dir().join(format!("dunnock-vb-map-{}-{variant:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = crate::config::Config { model: crate::machine::Model::ViewBoard2, ..Default::default() };
        if variant == super::Variant::One {
            cfg.model = crate::machine::Model::ViewBoard1;
        }
        let m = super::ViewBoard::new(variant, &cfg).unwrap();
        let b = m.board();
        // vpage 0xFE is the IORegion; the display control block's page.
        assert_eq!(translate(b, 0xfe00), Some(0xfe00));
        let dvp = if variant == super::Variant::One { 0xff } else { 0xfd };
        assert_eq!(translate(b, dvp << 8).map(|a| a >> 8), Some(disp_page));
        // Germ page 0 (the GFT) went to vpage 0x200; vpage 0 took its page.
        assert_eq!(translate(b, 0x20000), Some(0x10000));
        // Pages after the map itself skip it.
        let mapped = (0..0x10000u32).filter(|&v| b.word(MAP + v) & 0xe0 != 0x60).count();
        let n = if variant == super::Variant::One { 1 } else { 2 };
        assert_eq!(mapped as u32, 31 * 256 - 256 + n + 1);
        assert!((0..0x10000u32).all(|v| translate(b, v << 8).map_or(true, |a| !(0x40000..0x50000).contains(&a))));
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// From power-on to the germ: BTYINIT leaves the processor's start-up
/// state in its registers, BTYMESA starts the germ, and the germ reads the
/// virtual disk's first sectors and shows maintenance-panel codes.
#[test]
fn germ_boots_from_the_virtual_disk() {
    use crate::machine::Machine;
    for (model, variant) in [
        (crate::machine::Model::ViewBoard1, super::Variant::One),
        (crate::machine::Model::ViewBoard2, super::Variant::Two),
        (crate::machine::Model::ViewBoard3, super::Variant::Three),
    ] {
        let dir = std::env::temp_dir().join(format!("dunnock-vb-boot-{}-{variant:?}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("btydsk01.dsk");
        let _ = std::fs::remove_file(&disk);
        super::new_disk(variant, "20mb", &disk).unwrap();
        let cfg = crate::config::Config { model, hard_disk: Some(disk.clone()), ..Default::default() };
        let mut m = super::ViewBoard::new(variant, &cfg).unwrap();
        m.run_for(4_000_000_000);
        let mp = m.mp_code();
        assert!(matches!(mp, Some(900..=999)), "{variant:?}: MP {mp:?}, {}", m.status());
        // The disk is now bound to this board.
        let mut d = super::host::DiskFile::open(&disk).unwrap();
        assert_eq!(super::host::decode_id(d.trailer().unwrap()), cfg.host_mac());
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Each board runs its own disk's microcode: ViewBoard I's is the earlier
/// revision.
#[test]
fn boards_use_their_own_installation_disk_files() {
    let read = |v: super::Variant, n: &str| std::fs::read(v.rom_dir().join(n)).unwrap();
    use super::Variant::*;
    assert_ne!(read(One, "btymesa.mmc"), read(Two, "btymesa.mmc"));
    assert_ne!(read(One, "btyinit.mmc"), read(Two, "btyinit.mmc"));
    for n in ["btyinit.mmc", "btymesa.mmc", "btygerm.dat", "bootpage.dat"] {
        assert_eq!(read(Two, n), read(Three, n), "{n}");
    }
    assert_eq!(read(One, "btygerm.dat"), read(Two, "btygerm.dat"));
}

/// The 19-inch display's cursor: Pilot's DCB w1/w2 carry the board's
/// display-timing origin (280, 30), so (280, 30) is the top-left corner.
/// The host VGA's DCB holds screen coordinates, and its cursor moves with
/// the DCB alone (no FIFO command).
#[test]
fn cursor_position_follows_the_dcb() {
    use crate::machine::Machine;
    for (model, variant) in [(crate::machine::Model::ViewBoard1, super::Variant::One), (crate::machine::Model::ViewBoard2, super::Variant::Two)] {
        let cfg = crate::config::Config { model, ..Default::default() };
        let mut m = super::ViewBoard::new(variant, &cfg).unwrap();
        m.run_for(100_000_000);
        let dcb = m.host.cfg.display.dcb();
        let origin = if variant == super::Variant::One { (280, 30) } else { (0, 0) };
        let (w, h) = m.host.cfg.display.size();
        for a in 0..(w * h / 16) as u32 {
            m.board.set_word(a, 0);
        }
        m.board.set_word(dcb, 0);
        for i in 0..16 {
            m.board.set_word(dcb + 0x80 + i, if i == 0 { 0x8000 } else { 0 });
        }
        for (x, y) in [(0, 0), (100, 50), (517, 300)] {
            m.board.set_word(dcb + 1, (x + origin.0) as u16);
            m.board.set_word(dcb + 2, (y + origin.1) as u16);
            m.refresh_display();
            let fb = m.framebuffer();
            let lit: Vec<(usize, usize)> = (0..fb.height).flat_map(|py| (0..fb.width).map(move |px| (px, py))).filter(|&(px, py)| fb.pixels[py * fb.width + px] != fb.pixels[fb.width * fb.height - 1]).collect();
            assert_eq!(lit, vec![(x, y)], "{variant:?}");
        }
    }
}
