//! ViewBoard tests: the board, the host's services (streams, BFT), booting.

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
        let mut cfg = crate::config::Config { model: crate::machine::Model::ViewBoard(super::Variant::Two), ..Default::default() };
        if variant == super::Variant::One {
            cfg.model = crate::machine::Model::ViewBoard(super::Variant::One);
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
        assert!((0..0x10000u32).all(|v| translate(b, v << 8).is_none_or(|a| !(0x40000..0x50000).contains(&a))));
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
        (crate::machine::Model::ViewBoard(super::Variant::One), super::Variant::One),
        (crate::machine::Model::ViewBoard(super::Variant::Two), super::Variant::Two),
        (crate::machine::Model::ViewBoard(super::Variant::Three), super::Variant::Three),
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
    for (model, variant) in [(crate::machine::Model::ViewBoard(super::Variant::One), super::Variant::One), (crate::machine::Model::ViewBoard(super::Variant::Two), super::Variant::Two)] {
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

// ---------------------------------------------------------------------------
// The streams agent and BFT, driven through board memory as
// CoProcessorHeadBounty and CoProcessorStreamImpl drive them.

mod streams {
    use super::super::bft::Drives;
    use super::super::board::{Board, Bus};
    use super::super::host::{read_lp, vread, vwrite, write_lp, MAP, STA};
    use super::super::streams::Streams;
    use std::path::PathBuf;

    /// Records and buffers live in virtual pages 0x100.., mapped to the same
    /// real pages.
    fn board() -> Board {
        let mut b = Board::new(Bus::Isa, [0, 0, 0xaa, 1, 2, 3]);
        for vp in 0x100u32..0x140 {
            b.set_word(MAP + vp, (((vp & 0xff) << 8) | (vp >> 8)) as u16);
        }
        b
    }

    /// A Mesa connection record as EstablishConnection makes it: record at
    /// `va`, Mesa→PC buffer one page on, PC→Mesa buffer the page after.
    #[derive(Clone, Copy)]
    struct Conn {
        rec: u32,
    }

    impl Conn {
        fn new(b: &mut Board, va: u32, id: u16) -> Conn {
            let words = [id, 0, (va + 0x100) as u16, ((va + 0x100) >> 16) as u16, 0, 0, 0, 1, (va + 0x200) as u16, ((va + 0x200) >> 16) as u16, 0, 0, 0, 1, 0, 0, 0, 0];
            for (i, w) in words.iter().enumerate() {
                b.set_word(va + i as u32, *w);
            }
            Conn { rec: va }
        }

        fn w(&self, b: &Board, i: u32) -> u16 {
            b.word(self.rec + i)
        }

        fn set(&self, b: &mut Board, i: u32, v: u16) {
            b.set_word(self.rec + i, v);
        }

        /// CPSPut: one transfer of at most 512 bytes.
        fn send(&self, b: &mut Board, s: &mut Streams, data: &[u8], sst: u8, flags: u8) -> bool {
            assert_eq!(self.w(b, 7), 1, "Mesa→PC buffer busy");
            vwrite(b, self.rec + 0x100, 0, data).unwrap();
            self.set(b, 5, data.len() as u16);
            self.set(b, 4, (sst as u16) << 8 | flags as u16);
            self.set(b, 7, 0);
            s.kick(b)
        }

        /// A whole record, in 512-byte pieces.
        fn send_record(&self, b: &mut Board, s: &mut Streams, data: &[u8]) {
            let mut chunks: Vec<&[u8]> = data.chunks(512).collect();
            if chunks.is_empty() {
                chunks.push(&[]);
            }
            let n = chunks.len();
            for (i, c) in chunks.into_iter().enumerate() {
                self.send(b, s, c, 0, if i + 1 == n { 1 } else { 0 });
            }
        }

        /// CPSGet: one transfer from the PC, if there is one.
        fn take(&self, b: &mut Board, s: &mut Streams) -> Option<(Vec<u8>, u8)> {
            if self.w(b, 13) != 0 {
                return None;
            }
            let n = self.w(b, 11) as usize;
            let data = vread(b, self.rec + 0x200, 0, n).unwrap();
            let flags = self.w(b, 10) as u8;
            self.set(b, 13, 1);
            s.kick(b);
            Some((data, flags))
        }

        /// Transfers up to the end of a record (or of the stream).
        fn record(&self, b: &mut Board, s: &mut Streams) -> Option<(Vec<u8>, u8)> {
            let mut out = Vec::new();
            loop {
                let (d, f) = self.take(b, s)?;
                out.extend_from_slice(&d);
                if f != 0 {
                    return Some((out, f));
                }
            }
        }
    }

    /// The block's command interface (InitiateConnection & co.).
    fn command(b: &mut Board, s: &mut Streams, cmd: u16, rec: u32) -> (u16, bool) {
        b.set_word(STA + 2, cmd);
        write_lp(b, STA + 3, rec);
        b.set_word(STA + 5, 0);
        let irq = s.kick(b);
        (b.word(STA + 5), irq)
    }

    fn agent(drives: Drives) -> (Board, Streams) {
        let mut b = board();
        let mut s = Streams::new(drives, false);
        s.boot(&mut b);
        b.set_word(STA + 7, 0x0010);
        (b, s)
    }

    #[test]
    fn block_starts_as_tcallee_leaves_it() {
        let (b, _) = agent(Drives::default());
        let w: Vec<u16> = (0..11).map(|i| b.word(STA + i)).collect();
        assert_eq!(w, [0, 0, 0, 0, 0, 1, 0x0401, 0x0010, 0, 0, 0x0024]);
    }

    #[test]
    fn connect_listen_and_remove() {
        let (mut b, mut s) = agent(Drives::default());
        // No PC server 7 yet.
        let a = Conn::new(&mut b, 0x10000, 7);
        assert_eq!(command(&mut b, &mut s, 1, a.rec), (2, true));
        assert_eq!(read_lp(&b, STA), 0);
        let key = s.accept_raw(7);
        assert_eq!(command(&mut b, &mut s, 1, a.rec).0, 1);
        assert_eq!(read_lp(&b, STA), a.rec);
        assert_eq!(a.w(&b, 1), 1);
        assert_eq!(a.w(&b, 16), key);
        assert_eq!(s.state_of(key), Some(1));
        // A listening record goes in front.
        let l = Conn::new(&mut b, 0x10400, 9);
        assert_eq!(command(&mut b, &mut s, 2, l.rec).0, 1);
        assert_eq!(read_lp(&b, STA), l.rec);
        assert_eq!(read_lp(&b, l.rec + 14), a.rec);
        assert_eq!(l.w(&b, 1), 0);
        // Remove the connected one: the PC end is closed.
        assert_eq!(command(&mut b, &mut s, 3, a.rec).0, 1);
        assert_eq!(read_lp(&b, l.rec + 14), 0);
        assert_eq!(s.state_of(key), Some(2));
        assert_eq!(command(&mut b, &mut s, 3, a.rec).0, 2);
        assert_eq!(command(&mut b, &mut s, 9, a.rec).0, 2);
    }

    #[test]
    fn transfers_both_ways() {
        let (mut b, mut s) = agent(Drives::default());
        let key = s.accept_raw(5);
        let c = Conn::new(&mut b, 0x10000, 5);
        command(&mut b, &mut s, 1, c.rec);
        // Mesa → PC: taken at once, the buffer handed back.
        let data: Vec<u8> = (0..300).map(|i| i as u8).collect();
        assert!(c.send(&mut b, &mut s, &data, 3, 1));
        assert_eq!((c.w(&b, 7), c.w(&b, 5), c.w(&b, 4)), (1, 0, 0x0300));
        let mut g = super::super::streams::Get::new(512, 1);
        let (rc, comp, got) = s.io(key).unwrap().get(&mut g).unwrap();
        assert_eq!((rc, comp), (0, 1 | 2));
        assert_eq!(got, data);
        assert!(s.io(key).unwrap().get(&mut g).is_none());
        // PC → Mesa: 700 bytes as a record are two transfers.
        let data: Vec<u8> = (0..700).map(|i| (i * 7) as u8).collect();
        s.io(key).unwrap().put(&data, true).unwrap();
        assert!(s.poke(&mut b));
        assert_eq!((c.w(&b, 13), c.w(&b, 11), c.w(&b, 10), c.w(&b, 12)), (0, 512, 0, 0));
        let (got, flags) = c.record(&mut b, &mut s).unwrap();
        assert_eq!((got, flags), (data, 1));
        assert_eq!(c.w(&b, 13), 1);
    }

    #[test]
    fn suspend_holds_and_resume_reconnects() {
        let (mut b, mut s) = agent(Drives::default());
        let key = s.accept_raw(5);
        let c = Conn::new(&mut b, 0x10000, 5);
        command(&mut b, &mut s, 1, c.rec);
        b.set_word(STA + 8, 1);
        assert!(!s.kick(&mut b));
        assert_eq!(b.word(STA + 9), 1);
        // Nothing moves while suspended.
        s.io(key).unwrap().put(b"hello", true).unwrap();
        assert!(!s.poke(&mut b));
        assert_eq!(c.w(&b, 13), 1);
        b.set_word(STA + 8, 0);
        assert!(s.kick(&mut b));
        assert_eq!(b.word(STA + 9), 0);
        assert_eq!(c.record(&mut b, &mut s).unwrap(), (b"hello".to_vec(), 1));
    }

    #[test]
    fn closing_from_the_pc_aborts_mesa_waits() {
        let (mut b, mut s) = agent(Drives::default());
        let key = s.accept_raw(5);
        let c = Conn::new(&mut b, 0x10000, 5);
        command(&mut b, &mut s, 1, c.rec);
        s.close(key);
        assert!(s.poke(&mut b));
        assert_eq!((c.w(&b, 1), c.w(&b, 13), c.w(&b, 16)), (2, 2, 0));
        // A later put from Mesa is aborted too.
        c.set(&mut b, 7, 0);
        assert!(s.kick(&mut b));
        assert_eq!(c.w(&b, 7), 2);
        assert_eq!(s.state_of(key), None);
    }

    // -----------------------------------------------------------------
    // BFT

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dunnock-bft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Sub Dir")).unwrap();
        std::fs::write(d.join("readme.txt"), b"hello from the PC\r\n").unwrap();
        std::fs::write(d.join("A Long File Name.document"), vec![0x55u8; 1300]).unwrap();
        std::fs::write(d.join(".hidden"), b"x").unwrap();
        std::fs::write(d.join("Sub Dir").join("INNER.DAT"), b"inner").unwrap();
        d
    }

    fn drives(d: &std::path::Path) -> Drives {
        let d = d.to_path_buf();
        Drives::from_options(move |k| (k == "viewboard.pc_folder").then(|| d.to_string_lossy().into_owned()))
    }

    /// PC File Access's session: CreateStream(1).
    fn session(d: &std::path::Path) -> (Board, Streams, Conn) {
        let (mut b, mut s) = agent(drives(d));
        let c = Conn::new(&mut b, 0x10000, 1);
        assert_eq!(command(&mut b, &mut s, 1, c.rec).0, 1, "BFT listens on server 1");
        (b, s, c)
    }

    /// Send a command, collect the replies up to the 00 that ends it.
    fn call(b: &mut Board, s: &mut Streams, c: Conn, cmd: &[u8]) -> Vec<Vec<u8>> {
        c.send_record(b, s, cmd);
        let mut out = Vec::new();
        loop {
            let (r, f) = c.record(b, s).expect("a reply");
            assert_eq!(f, 1);
            if r == [0] {
                return out;
            }
            out.push(r);
        }
    }

    fn string_cmd(code: u8, s: &str) -> Vec<u8> {
        let mut v = vec![code];
        v.extend_from_slice(&(s.len() as u16).to_le_bytes());
        v.extend_from_slice(s.as_bytes());
        v
    }

    struct Listed {
        time: u32,
        size: u32,
        attr: u8,
        name: String,
    }

    fn list(b: &mut Board, s: &mut Streams, c: Conn) -> Vec<Listed> {
        call(b, s, c, &string_cmd(4, "*.*"))
            .into_iter()
            .map(|r| {
                assert_eq!(r[0], 4);
                let u = |o: usize| u32::from_le_bytes([r[o], r[o + 1], r[o + 2], r[o + 3]]);
                Listed { time: u(5), size: u(9), attr: r[13], name: String::from_utf8(r[15..15 + r[14] as usize].to_vec()).unwrap() }
            })
            .collect()
    }

    fn file_cmd(code: u8, f: &Listed) -> Vec<u8> {
        let mut v = vec![code];
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(&f.time.to_le_bytes());
        v.extend_from_slice(&f.size.to_le_bytes());
        v.push(f.attr);
        v.push(f.name.len() as u8);
        v.extend_from_slice(f.name.as_bytes());
        v
    }

    fn error_code(r: &[u8]) -> u16 {
        assert_eq!(r[0], 0xff, "{r:02x?}");
        u16::from_le_bytes([r[1], r[2]])
    }

    /// Whatever PC File Access sends, the server neither panics nor
    /// reaches outside the folder it shares.
    #[test]
    fn bft_stays_in_its_folder_whatever_it_is_sent() {
        let outer = std::env::temp_dir().join(format!("dunnock-bft-fuzz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outer);
        std::fs::create_dir_all(outer.join("shared").join("SUB")).unwrap();
        std::fs::write(outer.join("SECRET.TXT"), b"outside").unwrap();
        std::fs::write(outer.join("shared").join("IN.TXT"), b"inside").unwrap();
        let (mut b, mut s, c) = session(&outer.join("shared"));
        let mut seed = 0x0123_4567_89ab_cdefu64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u32
        };
        let names = ["..", "..\\..", "C:\\..\\SECRET.TXT", "..\\SECRET.TXT", "C:\\", "C:\\SUB", "SUB\\..\\..\\SECRET.TXT", "/etc/passwd", "IN.TXT", "NEW.TXT", "*.*", "D:\\X", "", ".", "A\0B", "SUB/../../SECRET.TXT", "\\\\"];
        for _ in 0..4000 {
            let code = 1 + (random() % 13) as u8;
            let name = names[random() as usize % names.len()];
            let mut cmd = match random() % 3 {
                0 => string_cmd(code, name),
                1 => file_cmd(code, &Listed { time: random(), size: random() % 5000, attr: random() as u8, name: name.into() }),
                _ => std::iter::once(code).chain((0..random() % 40).map(|_| random() as u8)).collect(),
            };
            if random() % 8 == 0 {
                cmd.truncate(random() as usize % (cmd.len() + 1));
            }
            if cmd.is_empty() {
                continue;
            }
            c.send_record(&mut b, &mut s, &cmd);
            while c.record(&mut b, &mut s).is_some() {}
        }
        assert_eq!(std::fs::read(outer.join("SECRET.TXT")).unwrap(), b"outside");
        let mut outside: Vec<_> = std::fs::read_dir(&outer).unwrap().map(|e| e.unwrap().file_name()).collect();
        outside.sort();
        assert_eq!(outside, ["SECRET.TXT", "shared"], "nothing was made outside the shared folder");
        let _ = std::fs::remove_dir_all(outer);
    }

    #[test]
    fn bft_lists_and_walks_directories() {
        let d = folder("walk");
        let (mut b, mut s, c) = session(&d);
        assert_eq!(call(&mut b, &mut s, c, &string_cmd(1, "C:\\")), vec![vec![1]]);
        let l = list(&mut b, &mut s, c);
        let names: Vec<&str> = l.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["README.TXT", "ALONGF~1.DOC", "SUBDIR~1"]);
        assert_eq!((l[0].size, l[0].attr), (19, 0x20));
        assert_eq!((l[1].size, l[2].attr), (1300, 8));
        let unix = std::fs::metadata(d.join("readme.txt")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(l[0].time as u64, (unix & !1) + 2_177_452_800);
        // Into the subdirectory: "." and ".." come first, as on FAT.
        assert_eq!(call(&mut b, &mut s, c, &string_cmd(2, "SUBDIR~1")), Vec::<Vec<u8>>::new());
        let names: Vec<String> = list(&mut b, &mut s, c).into_iter().map(|f| f.name).collect();
        assert_eq!(names, [".", "..", "INNER.DAT"]);
        assert_eq!(call(&mut b, &mut s, c, &[3]), vec![vec![1]]);
        let r = call(&mut b, &mut s, c, &[3]);
        assert_eq!(error_code(&r[0]), 28);
        assert!(String::from_utf8_lossy(&r[0][5..]).contains("Cannot Pop Root Directory."));
        // Drives.
        assert_eq!(error_code(&call(&mut b, &mut s, c, &string_cmd(1, "\\"))[0]), 34);
        assert_eq!(error_code(&call(&mut b, &mut s, c, &string_cmd(1, "Q:\\"))[0]), 19);
        assert_eq!(error_code(&call(&mut b, &mut s, c, &string_cmd(2, "C:\\X"))[0]), 33);
        assert_eq!(error_code(&call(&mut b, &mut s, c, &string_cmd(2, "NOWHERE"))[0]), 20);
        // Only the 8.3 name works.
        assert_eq!(error_code(&call(&mut b, &mut s, c, &string_cmd(1, "c:\\sub dir"))[0]), 20);
        assert_eq!(call(&mut b, &mut s, c, &string_cmd(1, "c:\\subdir~1")), Vec::<Vec<u8>>::new());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn bft_reads_a_file() {
        let d = folder("read");
        let (mut b, mut s, c) = session(&d);
        call(&mut b, &mut s, c, &string_cmd(1, "C:\\"));
        let l = list(&mut b, &mut s, c);
        let f = l.iter().find(|f| f.name == "ALONGF~1.DOC").unwrap();
        assert_eq!(call(&mut b, &mut s, c, &file_cmd(6, f)), Vec::<Vec<u8>>::new());
        // Read: 05, the size, the data, in one record.
        c.send_record(&mut b, &mut s, &[7]);
        let (r, flags) = c.record(&mut b, &mut s).unwrap();
        assert_eq!(flags, 1);
        assert_eq!(&r[..5], &[5, 0x14, 0x05, 0, 0]);
        assert_eq!(&r[5..], &vec![0x55u8; 1300][..]);
        assert_eq!(c.record(&mut b, &mut s).unwrap(), (vec![0], 1));
        // A second open while one is open.
        assert_eq!(error_code(&call(&mut b, &mut s, c, &file_cmd(6, f))[0]), 17);
        assert_eq!(call(&mut b, &mut s, c, &[12]), Vec::<Vec<u8>>::new());
        assert_eq!(error_code(&call(&mut b, &mut s, c, &[12])[0]), 18);
        // Mesa's idea of the file must match.
        let stale = Listed { size: 1299, ..Listed { time: f.time, size: 0, attr: f.attr, name: f.name.clone() } };
        assert_eq!(error_code(&call(&mut b, &mut s, c, &file_cmd(6, &stale))[0]), 23);
        let stale = Listed { time: f.time + 2, size: f.size, attr: f.attr, name: f.name.clone() };
        assert_eq!(error_code(&call(&mut b, &mut s, c, &file_cmd(5, &stale))[0]), 24);
        assert_eq!(error_code(&call(&mut b, &mut s, c, &[0x42])[0]), 36);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn bft_writes_renames_and_deletes() {
        let d = folder("write");
        let (mut b, mut s, c) = session(&d);
        call(&mut b, &mut s, c, &string_cmd(1, "C:\\"));
        let data: Vec<u8> = (0..2000u32).map(|i| (i % 251) as u8).collect();
        let when = 2_177_452_800u32 + 1_000_000_000; // 2001-09-09
        let new = Listed { time: when, size: data.len() as u32, attr: 0x20, name: "new.txt".into() };
        assert_eq!(call(&mut b, &mut s, c, &file_cmd(9, &new)), Vec::<Vec<u8>>::new());
        let mut w = vec![10];
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(&data);
        assert_eq!(call(&mut b, &mut s, c, &w), Vec::<Vec<u8>>::new());
        assert_eq!(call(&mut b, &mut s, c, &[12]), Vec::<Vec<u8>>::new());
        let p = d.join("NEW.TXT");
        assert_eq!(std::fs::read(&p).unwrap(), data);
        let t = std::fs::metadata(&p).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(t, 1_000_000_000);
        // Again: it exists now.
        assert_eq!(call(&mut b, &mut s, c, &file_cmd(9, &new)), vec![vec![2]]);
        call(&mut b, &mut s, c, &[12]);
        // A name FAT refuses is made into one as BftRenameFile does: letters,
        // digits and the last period; the base's last eight characters.
        let odd = Listed { time: when, size: 3, attr: 0x20, name: "my report.final.text".into() };
        assert_eq!(call(&mut b, &mut s, c, &file_cmd(9, &odd)), vec![b"\x03\x0c\x00ortfinal.tex".to_vec()]);
        let mut w = vec![10, 3, 0, 0, 0];
        w.extend_from_slice(b"abc");
        call(&mut b, &mut s, c, &w);
        call(&mut b, &mut s, c, &[12]);
        assert_eq!(std::fs::read(d.join("ORTFINAL.TEX")).unwrap(), b"abc");
        // Delete what the listing shows.
        let l = list(&mut b, &mut s, c);
        let f = l.iter().find(|f| f.name == "NEW.TXT").unwrap();
        assert_eq!(call(&mut b, &mut s, c, &file_cmd(5, f)), Vec::<Vec<u8>>::new());
        assert!(!p.exists());
        assert_eq!(error_code(&call(&mut b, &mut s, c, &file_cmd(5, f))[0]), 22);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn bft_session_ends_and_a_new_one_can_start() {
        let d = folder("end");
        let (mut b, mut s, c) = session(&d);
        // EndStream: 00, then the end of the stream, and the record is closed.
        c.send_record(&mut b, &mut s, &[0xff]);
        assert_eq!(c.record(&mut b, &mut s).unwrap(), (vec![0], 1));
        assert_eq!(c.record(&mut b, &mut s).unwrap(), (vec![], 2));
        assert_eq!(c.w(&b, 1), 2);
        assert_eq!(c.w(&b, 13), 2);
        assert_eq!(command(&mut b, &mut s, 3, c.rec).0, 1);
        // The next BFTMAIN listens.
        let c2 = Conn::new(&mut b, 0x10800, 1);
        assert_eq!(command(&mut b, &mut s, 1, c2.rec).0, 1);
        assert_eq!(call(&mut b, &mut s, c2, &string_cmd(1, "C:\\")), vec![vec![1]]);
        // Two sessions at once.
        let c3 = Conn::new(&mut b, 0x11000, 1);
        assert_eq!(command(&mut b, &mut s, 1, c3.rec).0, 1);
        assert_eq!(call(&mut b, &mut s, c3, &string_cmd(1, "C:\\")), vec![vec![1]]);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The machine: TCALLEE's start leaves BFT listening on the configured
    /// folder, reached through the real IORegion and page map.
    #[test]
    fn viewboard_serves_the_configured_folder() {
        let d = folder("machine");
        let mut cfg = crate::config::Config { model: crate::machine::Model::ViewBoard(crate::machine::viewboard::Variant::Two), ..Default::default() };
        cfg.options.insert("viewboard.pc_folder".into(), d.to_string_lossy().into_owned());
        let mut m = super::super::ViewBoard::new(super::super::Variant::Two, &cfg).unwrap();
        let va = 0x20000;
        let real = super::super::host::translate(&m.board, va).unwrap();
        // The record at `va`, written through its real address.
        let words = [1u16, 0, (va + 0x100) as u16, ((va + 0x100) >> 16) as u16, 0, 0, 0, 1, (va + 0x200) as u16, ((va + 0x200) >> 16) as u16, 0, 0, 0, 1, 0, 0, 0, 0];
        for (i, w) in words.iter().enumerate() {
            m.board.set_word(real + i as u32, *w);
        }
        m.board.set_word(STA + 2, 1);
        write_lp(&mut m.board, STA + 3, va);
        m.board.set_word(STA + 5, 0);
        let (host, board) = (&mut m.host, &mut m.board);
        host.streams().kick(board);
        assert_eq!(m.board.word(STA + 5), 1);
        assert_eq!(m.board.word(real + 1), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn no_folder_no_server() {
        let (mut b, mut s) = agent(Drives::default());
        let c = Conn::new(&mut b, 0x10000, 1);
        assert_eq!(command(&mut b, &mut s, 1, c.rec).0, 2);
    }
}

/// SECURE.EXE's re-binding: a disk bound to one board can be moved to
/// another, which then accepts it.
#[test]
fn disks_rebind_to_another_board() {
    let dir = std::env::temp_dir().join(format!("dunnock-vb-rebind-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let disk = dir.join("btydsk01.dsk");
    let _ = std::fs::remove_file(&disk);
    super::new_disk(super::Variant::Two, "20mb", &disk).unwrap();
    assert_eq!(super::disk_owner(&disk).unwrap(), None);
    let a = [0, 0, 0xaa, 1, 0x23, 0x45];
    let b = [0, 0, 0xaa, 1, 0x23, 0x47];
    super::host::DiskFile::open(&disk).unwrap().bind(a).unwrap();
    assert_eq!(super::disk_owner(&disk).unwrap(), Some(a));
    assert!(super::host::DiskFile::open(&disk).unwrap().bind(b).is_err());
    super::rebind_disk(&disk, b).unwrap();
    assert_eq!(super::disk_owner(&disk).unwrap(), Some(b));
    super::host::DiskFile::open(&disk).unwrap().bind(b).unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
