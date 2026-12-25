//! Tests of a session, most of them on a stand-in machine (`Fake`) that
//! only keeps time and a record of what it was asked.

use super::*;

/// What a stand-in machine was asked to do, in order.
#[derive(Clone, Debug, PartialEq)]
enum Seen {
    Key(Key, bool),
    Button(MouseButton, bool),
    Saved,
    Reconnected,
    BootButton(u32),
    /// A floppy went in, write protected or not.
    Floppy(bool),
}

/// A machine that only keeps time and a record; `fail` makes its
/// emulation panic.
struct Fake {
    now: u64,
    fb: crate::video::Framebuffer,
    seen: Arc<parking_lot::Mutex<Vec<Seen>>>,
    fail: bool,
    /// While set, its disks cannot be saved.
    unsavable: Arc<std::sync::atomic::AtomicBool>,
}

impl Machine for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn run_for(&mut self, ns: u64) {
        assert!(!self.fail, "emulation failed");
        self.now += ns;
    }
    fn now_ns(&self) -> u64 {
        self.now
    }
    fn framebuffer(&self) -> &crate::video::Framebuffer {
        &self.fb
    }
    fn key(&mut self, key: Key, down: bool) {
        self.seen.lock().push(Seen::Key(key, down));
    }
    fn mouse_move(&mut self, _: i32, _: i32) {}
    fn mouse_button(&mut self, button: MouseButton, down: bool) {
        self.seen.lock().push(Seen::Button(button, down));
    }
    fn push_boot_button(&mut self, pushes: u32) {
        self.seen.lock().push(Seen::BootButton(pushes));
    }
    fn mp_code(&self) -> Option<u16> {
        None
    }
    fn insert_floppy(&mut self, _: FloppyDrive, floppy: Option<FloppyImage>) -> std::io::Result<()> {
        if self.unsavable.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("no space left"));
        }
        self.seen.lock().extend(floppy.map(|f| Seen::Floppy(f.write_protected)));
        Ok(())
    }
    fn floppy_file(&self, _: FloppyDrive) -> Option<PathBuf> {
        Some("games-2.imd".into())
    }
    fn save(&mut self) -> Result<(), String> {
        if self.unsavable.load(Ordering::Relaxed) {
            return Err("rigid disk: no space left".into());
        }
        self.seen.lock().push(Seen::Saved);
        Ok(())
    }
    fn status(&self) -> String {
        String::new()
    }
    fn reconnect(&mut self, _: &Config, _: &Config) -> Result<(), String> {
        self.seen.lock().push(Seen::Reconnected);
        Ok(())
    }
    fn reset(&mut self) {}
}

/// A paused session whose machine is a `Fake`, and the fake's record.
fn fake_session(name: &str, fail: bool) -> (Session, Arc<parking_lot::Mutex<Vec<Seen>>>) {
    let (session, seen, _) = fake_session_with_disk(name, fail);
    (session, seen)
}

/// The same, with the switch that makes the fake's disks unsavable.
fn fake_session_with_disk(name: &str, fail: bool) -> (Session, Arc<parking_lot::Mutex<Vec<Seen>>>, Arc<std::sync::atomic::AtomicBool>) {
    let mut session = Session::start(name.into(), Config { speed_limit: SpeedLimit::Unlimited, ..Config::default() });
    session.set_running(false);
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let unsavable = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let fake = Fake { now: 0, fb: crate::video::Framebuffer::new(8, 8), seen: seen.clone(), fail, unsavable: unsavable.clone() };
    {
        // In place of the real machine, which had run: the fake has not.
        let mut core = session.core.lock();
        core.machine = Some(Box::new(fake));
        core.ran = false;
    }
    (session, seen, unsavable)
}

/// Machines that write their packs only when asked would lose a whole
/// session if the host failed, so a running machine is saved from time to
/// time, and when it is paused.
#[test]
fn pausing_a_machine_saves_its_disks() {
    let (mut session, seen) = fake_session("checkpoint-test", false);
    session.set_running(true);
    wait_for(|| session.core.lock().ran);
    assert!(seen.lock().is_empty());
    session.set_running(false);
    wait_for(|| *seen.lock() == [Seen::Saved]);
    // Nothing ran since: resuming and pausing at once saves nothing more,
    // and a failure reaches the user.
    let (mut failing, _, unsavable) = fake_session_with_disk("checkpoint-fail", false);
    unsavable.store(true, Ordering::Relaxed);
    failing.set_running(true);
    wait_for(|| failing.core.lock().ran);
    failing.set_running(false);
    wait_for(|| failing.core.lock().unsaved.is_some());
    failing.begin_frame(&egui::Context::default(), false);
    assert!(failing.message.as_ref().is_some_and(|(m, _)| m.contains("rigid disk: no space left")));
    session.power_off().unwrap();
    failing.power_off_unsaved();
}

/// A floppy saved under another name (its format can't be written) is the
/// one to load at the next start: the original lacks what the guest wrote.
#[test]
fn the_configuration_follows_a_floppy_saved_under_another_name() {
    let path = std::env::temp_dir().join(format!("dunnock-follow-{}.cfg", std::process::id()));
    let (mut session, _) = fake_session("follow-test", false);
    session.cfg.path = Some(path.clone());
    let ctx = egui::Context::default();
    // No floppy configured: nothing to follow.
    session.begin_frame(&ctx, false);
    session.follow_floppy();
    assert_eq!(session.cfg.floppy, None);
    session.cfg.floppy = Some("games.dmk".into());
    session.begin_frame(&ctx, false);
    session.follow_floppy();
    assert_eq!(session.cfg.floppy, Some("games-2.imd".into()));
    // A floppy changed between the look at the drive and the following
    // is not mistaken for the old one saved under another name.
    session.begin_frame(&ctx, false);
    let other = std::env::temp_dir().join(format!("dunnock-follow-{}.imd", std::process::id()));
    machine::floppy_types(&session.cfg)[0].create(&other).unwrap();
    session.set_floppy(FloppyDrive::First, Some(other.clone())).unwrap();
    session.follow_floppy();
    assert_eq!(session.cfg.floppy.as_ref(), Some(&other));
    std::fs::remove_file(other).unwrap();
    session.cfg.floppy = Some("games-2.imd".into());
    session.save_config();
    let (saved, _) = Config::load(&path);
    assert!(saved.floppy.is_some_and(|f| f.ends_with("games-2.imd")));
    std::fs::remove_file(path).unwrap();
    session.power_off().unwrap();
}

/// A new floppy is there to be written: it goes in without the write
/// protection the last one had, and one that cannot go in leaves no file.
#[test]
fn a_new_floppy_goes_in_ready_to_be_written() {
    let dir = std::env::temp_dir().join(format!("dunnock-new-floppy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut session = Session::start("new-floppy-test".into(), Config { model: Model::X860, speed_limit: SpeedLimit::Unlimited, floppy_write_protect: true, ..Config::default() });
    session.set_running(false);
    let kind = &machine::floppy_types(&session.cfg)[0];
    let path = dir.join("letters.imd");
    session.picked(Pick::FloppyNew(FloppyDrive::Second, kind), dir.join("letters"));
    assert_eq!(session.cfg.floppy_in(FloppyDrive::Second), Some(path.as_path()));
    assert!(!session.cfg.floppy_write_protect);
    assert!(session.message.as_ref().is_some_and(|(m, _)| m.contains("letters.imd")), "the user is told its name");
    // The name of a disc that is there is refused, and the disc kept.
    session.cfg.floppy_write_protect = true;
    assert!(session.new_floppy(FloppyDrive::First, kind, path.clone()).is_err());
    assert!(path.exists() && session.cfg.floppy.is_none() && session.cfg.floppy_write_protect);
    session.power_off().unwrap();
    // A drive whose disc cannot be saved keeps it.
    let (mut full, _, unsavable) = fake_session_with_disk("new-floppy-refused", false);
    unsavable.store(true, Ordering::Relaxed);
    let refused = dir.join("refused.imd");
    assert!(full.new_floppy(FloppyDrive::First, kind, refused.clone()).is_err());
    assert!(!refused.exists() && full.cfg.floppy.is_none());
    full.power_off_unsaved();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Write Protect says that it applies to the next floppy loaded, also
/// while the machine runs.
#[test]
fn write_protection_follows_the_menu_while_the_machine_runs() {
    let dir = std::env::temp_dir().join(format!("dunnock-protect-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut session, seen) = fake_session("protect-test", false);
    let kind = &machine::floppy_types(&session.cfg)[0];
    for (name, protect) in [("a.imd", true), ("b.imd", false)] {
        kind.create(&dir.join(name)).unwrap();
        session.cfg.floppy_write_protect = protect;
        session.set_floppy(FloppyDrive::First, Some(dir.join(name))).unwrap();
        assert_eq!(seen.lock().last(), Some(&Seen::Floppy(protect)), "{name}");
    }
    session.power_off().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// The 860's two drives are changed, followed and locked one by one.
#[test]
fn a_disc_goes_in_either_drive_of_an_860_but_not_in_both() {
    let dir = std::env::temp_dir().join(format!("dunnock-860-drives-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let [left, right] = ["left.img", "right.img"].map(|name| dir.join(name));
    for disc in [&left, &right] {
        std::fs::write(disc, vec![0u8; 368_640]).unwrap();
    }
    let mut session = Session::start("drives-test".into(), Config { model: Model::X860, speed_limit: SpeedLimit::Unlimited, ..Config::default() });
    session.set_running(false);
    session.set_floppy(FloppyDrive::First, Some(left.clone())).unwrap();
    assert!(session.set_floppy(FloppyDrive::Second, Some(left.clone())).is_err());
    session.set_floppy(FloppyDrive::Second, Some(right.clone())).unwrap();
    let in_drives = |s: &mut Session| FloppyDrive::ALL.map(|drive| s.with_machine(|m| m.floppy_file(drive)).flatten());
    assert_eq!(in_drives(&mut session), [Some(left), Some(right.clone())]);
    let rows: Vec<_> = session.menu_state().floppies.into_iter().map(|row| row.disk).collect();
    assert_eq!(rows, [Some("left.img".to_string()), Some("right.img".to_string())]);
    // Settings can change one and leave the other.
    session.apply_settings(Config { floppy: None, ..session.cfg.clone() });
    assert_eq!(in_drives(&mut session), [None, Some(right.clone())]);
    // The disc still in is still this machine's.
    assert!(ImageLocks::acquire([right]).is_err());
    session.power_off().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A reset or power-off whose save fails must not go ahead and lose what
/// was not saved, and the user is told in the window.
#[test]
fn a_machine_whose_disks_cannot_be_saved_runs_on_until_the_user_decides() {
    let (mut session, seen, unsavable) = fake_session_with_disk("unsaved-test", false);
    session.set_running(true);
    unsavable.store(true, Ordering::Relaxed);
    session.reset();
    assert_eq!(session.power, Power::Running);
    assert!(session.core.lock().machine.as_ref().is_some_and(|m| m.name() == "fake"), "the machine is still the one with the unsaved disk");
    let (question, _) = session.confirm.take().expect("the user is asked");
    assert!(question.contains("rigid disk: no space left") && question.contains("Reset anyway"), "{question}");
    assert_eq!(session.power_off(), Err("rigid disk: no space left".into()));
    assert!(session.core.lock().machine.is_some());
    // Space is made: the next try saves and powers off.
    unsavable.store(false, Ordering::Relaxed);
    session.power_off().unwrap();
    assert_eq!(*seen.lock(), [Seen::Saved]);
}

fn wait_for(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::yield_now();
    }
}

#[test]
fn a_crashed_machine_saves_its_disks_and_reset_brings_it_back_running() {
    let (mut session, seen) = fake_session("crash-test", true);
    session.set_running(true);
    wait_for(|| session.core.lock().crashed.is_some());
    wait_for(|| *seen.lock() == [Seen::Saved]);
    session.begin_frame(&egui::Context::default(), false);
    assert!(session.error().is_some_and(|e| e.contains("emulation failed")));
    session.reset();
    assert!(session.power == Power::Running && session.core.lock().running);
    session.power_off().unwrap();
}

/// Two library entries naming one disk could both be started, each
/// saving over the other.
#[test]
fn a_second_machine_cannot_start_on_a_disk_in_use() {
    let dir = std::env::temp_dir().join(format!("dunnock-shared-disk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let disk = dir.join("shared.dsk");
    machine::new_disk(Model::Daybreak, "st4026", &disk, 0xaa01_2345).unwrap();
    let cfg = || Config { model: Model::Daybreak, hard_disk: Some(disk.clone()), speed_limit: SpeedLimit::Unlimited, ..Config::default() };
    let mut first = Session::start("lock-first".into(), cfg());
    assert_eq!(first.power, Power::Running);
    let mut second = Session::start("lock-second".into(), cfg());
    assert_eq!(second.error(), Some("shared.dsk is in use by another running machine"));
    // A floppy in the other machine's drive is refused the same way.
    let floppy = dir.join("f.img");
    std::fs::write(&floppy, vec![0u8; 368_640]).unwrap();
    let mut third = Session::start("lock-third".into(), Config { model: Model::Daybreak, speed_limit: SpeedLimit::Unlimited, ..Config::default() });
    first.set_floppy(FloppyDrive::First, Some(floppy.clone())).unwrap();
    assert!(third.set_floppy(FloppyDrive::First, Some(floppy.clone())).is_err() && third.cfg.floppy.is_none());
    third.console(console::Command::Floppy(FloppyDrive::First, floppy.display().to_string()));
    assert!(third.cfg.floppy.is_none(), "the console's floppy command is refused too");
    first.set_floppy(FloppyDrive::First, None).unwrap();
    third.set_floppy(FloppyDrive::First, Some(floppy)).unwrap();
    // Another disk chosen in Settings waits for a reset: until then the
    // machine still runs on, and holds, the one it started with.
    first.apply_settings(Config { hard_disk: Some(dir.join("later.dsk")), ..cfg() });
    first.set_floppy(FloppyDrive::First, None).unwrap();
    second.reset();
    assert!(second.error().is_some(), "the disk in use is still held");
    // Power off frees the disk: the second machine starts on a reset.
    first.power_off().unwrap();
    second.reset();
    assert_eq!(second.power, Power::Running);
    second.power_off().unwrap();
    third.power_off().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

/// A page placed from one machine's window lies on that machine's scanner
/// alone.
#[test]
fn each_machine_has_its_own_scanner_glass() {
    use crate::machine::daybreak::sysconfig::LaserOption;
    let scanner = |name: &str| {
        let mut cfg = Config { model: Model::Daybreak, speed_limit: SpeedLimit::Unlimited, ..Config::default() };
        cfg.daybreak.set_laser_option(LaserOption::Spo);
        let mut session = Session::start(name.into(), cfg);
        session.set_running(false);
        session
    };
    let (mut a, mut b) = (scanner("glass-a"), scanner("glass-b"));
    let page = crate::host::scan::ScanPage { name: "memo.pbm".into(), width: 8, height: 1, bits: vec![0xff] };
    a.scanner.as_ref().unwrap().place(Some(page));
    assert_eq!(a.menu_state().scanner, Some(Some("memo.pbm".into())));
    assert_eq!(b.menu_state().scanner, Some(None));
    a.reset();
    assert_eq!(a.menu_state().scanner, Some(Some("memo.pbm".into())), "the page stays through a power cycle");
    let mut plain = Session::start("glass-none".into(), Config { model: Model::Daybreak, ..Config::default() });
    assert_eq!(plain.menu_state().scanner, None);
    for s in [&mut a, &mut b, &mut plain] {
        s.power_off().unwrap();
    }
}

#[test]
fn console_input_waits_while_the_machine_is_paused() {
    let (mut session, seen) = fake_session("typist-test", false);
    session.console(console::Command::Type("aB".into()));
    session.console(console::Command::Click(MouseButton::Left));
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(session.with_machine(|m| m.now_ns()), Some(0), "a paused machine does not run");
    assert!(seen.lock().is_empty());
    session.set_running(true);
    wait_for(|| seen.lock().len() == 8);
    let (k, b) = (Seen::Key, Seen::Button);
    let typed = [k(Key::A, true), k(Key::A, false), k(Key::LShift, true), k(Key::B, true), k(Key::B, false), k(Key::LShift, false)];
    assert_eq!(seen.lock()[..6], typed);
    assert_eq!(seen.lock()[6..], [b(MouseButton::Left, true), b(MouseButton::Left, false)]);
    session.power_off().unwrap();
}

#[test]
fn keys_held_are_released_when_the_window_stops_listening() {
    let ctx = egui::Context::default();
    style::install(&ctx);
    let (mut session, seen) = fake_session("held-test", false);
    let frame = |session: &mut Session, focused, pressed: &[Key]| {
        pressed.iter().for_each(|&key| HostKeys::of(&ctx).push(key, true));
        let input = egui::RawInput { focused, ..Default::default() };
        ctx.run_ui(input, |ui| session.window(ui)).textures_delta.clear();
    };
    // The focus goes elsewhere with keys down: no release will come.
    frame(&mut session, true, &[Key::LAlt, Key::A]);
    assert_eq!(*seen.lock(), [Seen::Key(Key::LAlt, true), Seen::Key(Key::A, true)]);
    frame(&mut session, false, &[]);
    assert_eq!(seen.lock()[2..], [Seen::Key(Key::LAlt, false), Seen::Key(Key::A, false)]);
    // A question in front of the machine takes the keyboard the same way.
    frame(&mut session, true, &[Key::B]);
    session.confirm = Some(("Sure?".into(), Box::new(|_| {})));
    frame(&mut session, true, &[]);
    assert_eq!(seen.lock()[4..], [Seen::Key(Key::B, true), Seen::Key(Key::B, false)]);
    frame(&mut session, true, &[]);
    assert_eq!(seen.lock().len(), 6, "released once");
    session.power_off().unwrap();
}

#[test]
fn pack_drive_rows_follow_their_configuration() {
    let row = |drive, image: Option<&str>, kind| PackRow { drive, image: image.map(String::from), kind };
    let mut cfg = Config { model: Model::Alto, ..Default::default() };
    assert_eq!(PackDrive::configured(&cfg), vec![PackDrive::Diablo1]);
    cfg.options.insert("alto.trident2".into(), "packs/ifs.dk".into());
    cfg.options.insert("alto.trident0".into(), String::new());
    assert_eq!(PackDrive::configured(&cfg), vec![PackDrive::Diablo1, PackDrive::Trident(0), PackDrive::Trident(2)]);
    assert_eq!(
        PackDrive::menu_rows(&cfg),
        vec![row(PackDrive::Diablo1, None, "Diablo"), row(PackDrive::Trident(0), None, "Trident"), row(PackDrive::Trident(2), Some("ifs.dk"), "Trident")]
    );
    assert_eq!(row(PackDrive::Trident(2), Some("ifs.dk"), "Trident").text(), "    2: ifs.dk (Trident)");
    cfg.model = Model::Dandelion;
    assert!(PackDrive::configured(&cfg).is_empty());
}

#[test]
fn dandelion_trident_units_are_menu_rows_in_trident_mode() {
    let dir = std::env::temp_dir().join(format!("dunnock-packrows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let t300 = dir.join("big.dsk");
    // Only the header is looked at.
    std::fs::write(&t300, b"DUNTRID1\x02").unwrap();
    let mut cfg = Config { model: Model::Dandelion, ..Default::default() };
    cfg.trident_disks[1] = Some(t300.clone());
    assert!(PackDrive::configured(&cfg).is_empty(), "rigid mode lists no Trident units");
    cfg.trident_controller = true;
    let rows = PackDrive::menu_rows(&cfg);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].text(), "    0: No pack (Trident)");
    assert_eq!(rows[1].text(), "    1: big.dsk (T-300)");
    assert_eq!(PackDrive::DlionTrident(1).image(&cfg), Some(t300.clone()));
    assert!(PackDrive::DlionTrident(0).refuse(&t300).is_none());
    let rigid = dir.join("rigid.rd");
    std::fs::write(&rigid, [0u8; 64]).unwrap();
    assert!(PackDrive::DlionTrident(0).refuse(&rigid).unwrap().contains("not a Trident pack"));
    PackDrive::DlionTrident(1).set(&mut cfg, None);
    assert_eq!(cfg.trident_disks[1], None);
    let st = MenuState::idle(Some(&cfg));
    assert!(!st.rigid_disk);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn view_menu_and_display_settings_share_a_saved_profile() {
    let ctx = egui::Context::default();
    let path = std::env::temp_dir().join(format!("dunnock-display-{}.cfg", std::process::id()));
    let cfg = Config { path: Some(path.clone()), ..Default::default() };
    let mut session = Session::start("menu-test".into(), cfg);
    session.set_running(false);
    session.act(&ctx, MenuAction::Scale(3));
    session.act(&ctx, MenuAction::Linear(true));
    session.act(&ctx, MenuAction::FreeStretch);
    session.act(&ctx, MenuAction::StatusBar);
    let (mut saved, warnings) = Config::load(&path);
    std::fs::remove_file(path).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(saved.display.scale, 3.);
    assert!(saved.display.linear && saved.display.free_stretch && !saved.display.status_bar);
    assert_eq!(session.menu_state().display, saved.display);
    saved.display.linear = false;
    saved.display.free_stretch = false;
    saved.display.scale = 1.25;
    let options = saved.display;
    assert!(!session.apply_settings(saved));
    assert_eq!(session.menu_state().display, options);
}

#[test]
fn window_paints_the_guest_at_physical_scale_and_tracks_native_fullscreen() {
    use egui::{pos2, vec2, Rect, TextureOptions, ViewportCommand};
    let ctx = egui::Context::default();
    style::install(&ctx);
    let mut session = Session::start("display-test".into(), Config::default());
    session.set_running(false);
    session.begin_frame(&ctx, false);
    let texture = session.texture.as_ref().unwrap();
    let id = texture.id();
    let raster = texture.size_vec2();
    session.cfg.display.linear = true;
    let draw = |session: &mut Session, dpi, size, fullscreen| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), size)),
            ..Default::default()
        };
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        viewport.native_pixels_per_point = Some(dpi);
        viewport.fullscreen = Some(fullscreen);
        let mut output = ctx.run_ui(input, |ui| session.window(ui));
        let image = output.shapes.iter().find(|s| s.shape.texture_id() == id).unwrap();
        let rect = image.shape.visual_bounding_rect();
        let clip = image.clip_rect;
        let commands = output.viewport_output[&egui::ViewportId::ROOT].commands.clone();
        output.textures_delta.clear();
        assert_eq!(session.fullscreen, fullscreen);
        (rect, clip, commands)
    };
    let menu = menu_bar_height(&ctx);
    for dpi in [1., 1.25, 2.] {
        for scale in [0.5, 1., 1.25, 1.5, 2., 3., 4., 5.] {
            session.cfg.display.scale = scale;
            let size = session.cfg.display.window_size(raster, dpi, menu);
            let (picture, clip, _) = draw(&mut session, dpi, size, false);
            assert!((picture.size() * dpi - (raster * scale).round()).abs().max_elem() < 0.1);
            assert!(clip.expand(1.0 / dpi).contains_rect(picture), "{clip:?} clips {picture:?}");
            assert_eq!(session.sampling == TextureOptions::NEAREST, scale.fract() == 0.);
        }
    }
    session.cfg.display.scale = 2.;
    session.cfg.display.status_bar = false;
    session.cfg.display.preserve_aspect_ratio = false;
    let size = vec2(983., 721.);
    let (picture, _, commands) = draw(&mut session, 1., size, true);
    assert_eq!(picture.size(), size - vec2(0., menu));
    assert!(commands.iter().all(|c| !matches!(c, ViewportCommand::InnerSize(_))));
    let fixed = session.cfg.display.window_size(raster, 1., menu);
    let (_, _, commands) = draw(&mut session, 1., fixed, false);
    assert!(commands.contains(&ViewportCommand::InnerSize(fixed)));
    session.cfg.display.free_stretch = true;
    let (picture, _, commands) = draw(&mut session, 1., size, false);
    assert_eq!(picture.size(), size - vec2(0., menu));
    assert!(commands.contains(&ViewportCommand::Resizable(true)));
    session.cfg.display.preserve_aspect_ratio = true;
    let (picture, _, _) = draw(&mut session, 1., size, false);
    assert!((picture.aspect_ratio() - raster.x / raster.y).abs() < 0.003);
    assert!((picture.center().x - size.x / 2.).abs() <= 0.5);
}

#[test]
fn runner_progresses_during_a_frame_and_parks_on_pause() {
    let cfg = Config { speed_limit: SpeedLimit::Unlimited, ..Config::default() };
    let mut session = Session::start("runner-test".into(), cfg);
    let ctx = egui::Context::default();
    session.begin_frame(&ctx, false);
    let time = |s: &mut Session| s.with_machine(|m| m.now_ns()).unwrap();
    let start = time(&mut session);
    let deadline = Instant::now() + Duration::from_secs(5);
    while time(&mut session) == start {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    session.set_running(false);
    let paused = time(&mut session);
    session.begin_frame(&ctx, false);
    assert_eq!(time(&mut session), paused);
    session.set_running(true);
    while time(&mut session) == paused {
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    session.power_off().unwrap();
}

/// The host ends of the lines (serial, Ethernet, printers) go to the
/// running machine at once, as speed and display do; what it is built with
/// waits for a reset.
#[test]
fn serial_changes_reach_the_running_machine_and_hardware_waits_for_a_reset() {
    let (mut session, seen) = fake_session("live-settings", false);
    session.made_with = session.cfg.clone();
    let serial = Config { rs232: "console".into(), ..session.cfg.clone() };
    assert!(!session.apply_settings(serial.clone()), "no reset needed");
    assert_eq!(*seen.lock(), [Seen::Reconnected]);
    assert_eq!(session.made_with.rs232, "console");
    let memory = Config { memory_kw: serial.memory_kw + 128, ..serial };
    assert!(session.apply_settings(memory), "memory needs a reset");
    assert_eq!(*seen.lock(), [Seen::Reconnected], "nothing to plug in");
    assert!(session.message.as_ref().is_some_and(|(m, _)| m.contains("reset")));
    session.power_off_unsaved();
}

#[test]
fn a_new_speed_limit_reaches_the_running_machine_without_a_reset() {
    let (mut session, _) = fake_session("speed-limit", false);
    session.made_with = session.cfg.clone();
    session.set_running(true);
    for percent in [25, 400] {
        let cfg = Config { speed_limit: SpeedLimit::Percent(percent), ..session.cfg.clone() };
        assert!(!session.apply_settings(cfg), "no reset needed");
        let time = |s: &mut Session| (Instant::now(), s.with_machine(|m| m.now_ns()).unwrap());
        let (began, from) = time(&mut session);
        std::thread::sleep(Duration::from_millis(400));
        let (ended, to) = time(&mut session);
        let speed = (to - from) as f64 / ended.duration_since(began).as_nanos() as f64;
        // A busy host falls behind, and never runs ahead.
        let wanted = f64::from(percent) / 100.0;
        assert!((0.5..1.3).contains(&(speed / wanted)), "{percent}%: {speed}");
    }
    session.power_off().unwrap();
}

#[test]
fn releasing_the_mouse_does_not_press_the_last_key_of_the_chord() {
    let ctx = egui::Context::default();
    style::install(&ctx);
    let (mut session, seen) = fake_session("release-chord-test", false);
    let frame = |session: &mut Session, key, modifiers| {
        HostKeys::of(&ctx).push(key, true);
        let input = egui::RawInput { focused: true, events: vec![egui::Event::ModifiersChanged(modifiers)], ..Default::default() };
        ctx.run_ui(input, |ui| session.window(ui)).textures_delta.clear();
    };
    session.set_capture(&ctx, true);
    frame(&mut session, Key::LAlt, egui::Modifiers::ALT);
    assert!(session.has_keyboard());
    frame(&mut session, Key::LCtrl, egui::Modifiers::ALT | egui::Modifiers::CTRL);
    assert!(!session.has_keyboard(), "the mouse is free again");
    assert_eq!(*seen.lock(), [Seen::Key(Key::LAlt, true), Seen::Key(Key::LAlt, false)]);
    session.power_off().unwrap();
}

/// Cmd let go first must not leave the keypad's key down.
#[test]
fn cmd_stands_for_a_laptops_missing_keys_only_while_the_mouse_is_captured() {
    let ctx = egui::Context::default();
    style::install(&ctx);
    let (mut session, seen) = fake_session("command-keys-test", false);
    let frame = |session: &mut Session, key, down| {
        HostKeys::of(&ctx).push(key, down);
        let input = egui::RawInput { focused: true, ..Default::default() };
        ctx.run_ui(input, |ui| session.window(ui)).textures_delta.clear();
    };
    frame(&mut session, Key::LMeta, true);
    frame(&mut session, Key::Num7, true);
    frame(&mut session, Key::Num7, false);
    session.set_capture(&ctx, true);
    seen.lock().clear();
    frame(&mut session, Key::Num7, true);
    frame(&mut session, Key::LMeta, false);
    frame(&mut session, Key::Num7, false);
    assert_eq!(*seen.lock(), [Seen::Key(Key::Kp7, true), Seen::Key(Key::LMeta, false), Seen::Key(Key::Kp7, false)]);
    session.power_off().unwrap();
}

/// The manager's machine card shows the maintenance panel code with the
/// same label as the machine window's status bar.
#[test]
fn the_machine_card_and_status_bar_share_the_mp_label() {
    let (mut session, _) = fake_session("mp-label", false);
    assert_eq!(session.cfg.model, Model::Dandelion);
    assert_eq!(session.mp_label().as_deref(), Some("MP ----"), "before the guest sets it");
    session.mp = Some(150);
    assert_eq!(session.mp_label().as_deref(), Some("MP 0150"));
    session.cfg.model = Model::X860;
    session.mp = Some(0xe599);
    assert_eq!(session.mp_label().as_deref(), Some("MP E599"), "the 860's codes have letters");
    session.power = Power::Stopped("no PROMs".into());
    assert_eq!(session.mp_label(), None, "a machine that could not start has no panel to show");
    session.power = Power::Paused;
    session.cfg.model = Model::Alto;
    session.mp = None;
    assert_eq!(session.mp_label(), None, "the Alto has no maintenance panel");
    // The 6085 and the ViewBoards show their codes on the screen instead.
    session.mp = Some(8000);
    for model in Model::ALL.into_iter().filter(|m| !matches!(m, Model::Dandelion | Model::Dolphin | Model::X860)) {
        session.cfg.model = model;
        assert_eq!(session.mp_label(), None, "{model:?}");
    }
    session.power_off_unsaved();
}

#[test]
fn the_boot_button_menu_pushes_the_button_and_keeps_the_machine() {
    let (mut session, seen) = fake_session("boot-button-test", false);
    let before = session.cfg.alternate_boot();
    for n in 1..=4 {
        session.act(&egui::Context::default(), MenuAction::BootButton(n));
    }
    assert_eq!(*seen.lock(), [1, 2, 3, 4].map(Seen::BootButton), "not reset or made anew");
    assert_eq!(session.cfg.alternate_boot(), before);
    session.power_off().unwrap();
}

/// Edit > Type Clipboard Text, with this on the clipboard.
fn type_clipboard(session: &mut Session, text: Option<&str>) {
    super::super::menu::set_clipboard(text);
    session.act(&egui::Context::default(), MenuAction::TypeClipboard);
}

fn message(session: &Session) -> &str {
    session.message.as_ref().map_or("", |(m, _)| m)
}

#[test]
fn the_clipboard_is_typed_on_the_machines_keyboard() {
    let ctx = egui::Context::default();
    let (mut session, seen) = fake_session("clipboard-test", false);
    type_clipboard(&mut session, Some("a漢"));
    session.begin_frame(&ctx, false);
    assert!(session.menu_state().typing);
    session.set_running(true);
    wait_for(|| session.core.lock().typist.is_empty());
    session.begin_frame(&ctx, false);
    assert!(!session.menu_state().typing);
    assert_eq!(seen.lock()[..2], [Seen::Key(Key::A, true), Seen::Key(Key::A, false)]);
    assert_eq!(message(&session), "Clipboard text typed, without U+6F22 (not on this keyboard)");
    session.power_off().unwrap();
}

#[test]
fn many_characters_left_out_are_counted_not_listed() {
    assert_eq!(typed_note(&[]), "Clipboard text typed");
    assert_eq!(typed_note(&['\\', '|']), "Clipboard text typed, without \\ | (not on this keyboard)");
    let many: Vec<char> = ('漢'..).take(1_000).collect();
    let note = typed_note(&many);
    assert!(note.contains("and 992 more characters") && note.len() < 150, "{note}");
}

#[test]
fn a_clipboard_that_cannot_be_typed_is_explained() {
    let (mut session, seen) = fake_session("clipboard-empty-test", false);
    type_clipboard(&mut session, None);
    assert_eq!(message(&session), "There is no text on the clipboard");
    type_clipboard(&mut session, Some(&"x".repeat(TYPING_MAX + 1)));
    assert!(message(&session).contains("too long to type"), "{}", message(&session));
    type_clipboard(&mut session, Some("漢字"));
    assert!(message(&session).contains("has none of"), "{}", message(&session));
    assert!(!session.menu_state().typing && seen.lock().is_empty());
    session.power_off().unwrap();
}

#[test]
fn the_users_keys_wait_for_the_typing_and_escape_stops_it() {
    let ctx = egui::Context::default();
    style::install(&ctx);
    let (mut session, seen) = fake_session("clipboard-stop-test", false);
    let frame = |session: &mut Session, key| {
        HostKeys::of(&ctx).push(key, true);
        let input = egui::RawInput { focused: true, ..Default::default() };
        ctx.run_ui(input, |ui| session.window(ui)).textures_delta.clear();
    };
    type_clipboard(&mut session, Some("abc"));
    frame(&mut session, Key::X);
    assert!(session.typing.is_some() && seen.lock().is_empty(), "{:?}", seen.lock());
    frame(&mut session, Key::Escape);
    assert!(session.typing.is_none() && session.core.lock().typist.is_empty());
    assert_eq!(message(&session), "Typing stopped after 0 of 3 characters");
    frame(&mut session, Key::Y);
    assert_eq!(*seen.lock(), [Seen::Key(Key::Y, true)]);
    // The menu item stops it too.
    type_clipboard(&mut session, Some("abc"));
    session.act(&egui::Context::default(), MenuAction::TypeClipboard);
    assert!(session.typing.is_none() && session.core.lock().typist.is_empty());
    session.power_off().unwrap();
}
