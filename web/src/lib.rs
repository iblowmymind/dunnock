//! Dunnock's machines as a WebAssembly module: one machine, run and
//! driven through the plain functions below by `web/worker.js`.
//!
//! The module is built for WASI, so the emulator is the same code as
//! everywhere else: it reads its configuration, ROMs and disks as files,
//! which the worker has put into a file system of its own in memory
//! (`web/files.js`).
//!
//! Text and pictures pass through one buffer, [`exchange`]. A function that
//! takes text is given its length there; one that gives text returns its
//! length there, none being 0.

use dunnock::config::{Config, NetInterface, SpeedLimit};
use dunnock::host::media::floppy::FloppyImage;
use dunnock::input::{Key, MouseButton};
use dunnock::machine::pace::{self, Turn};
use dunnock::machine::{self, FloppyDrive, Machine, Model, Typist};
use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long [`run`] keeps the worker from its messages.
const BUSY: Duration = Duration::from_millis(8);

/// The machine, powered on.
struct Powered {
    machine: Box<dyn Machine>,
    typist: Typist,
    limit: SpeedLimit,
    /// The host time it has run up to.
    paid: Instant,
    /// The picture the page has, as the machine drew it.
    shown: Vec<u32>,
    write_protect: bool,
    model: Model,
}

#[derive(Default)]
struct Page {
    exchange: Vec<u8>,
    powered: Option<Powered>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
}

/// Do `f` with the machine; nothing while there is none.
fn with<T: Default>(f: impl FnOnce(&mut Powered) -> T) -> T {
    PAGE.with_borrow_mut(|page| page.powered.as_mut().map(f).unwrap_or_default())
}

/// The text of length `len` the worker has put in the buffer.
fn text(len: usize) -> String {
    PAGE.with_borrow(|page| String::from_utf8_lossy(page.exchange.get(..len).unwrap_or_default()).into_owned())
}

fn give(bytes: impl Into<Vec<u8>>) -> usize {
    PAGE.with_borrow_mut(|page| {
        page.exchange = bytes.into();
        page.exchange.len()
    })
}

/// Nothing, or why not.
fn outcome(done: Result<(), String>) -> usize {
    done.err().map_or(0, give)
}

fn drive(number: u32) -> FloppyDrive {
    if number == 0 { FloppyDrive::First } else { FloppyDrive::Second }
}

/// The buffer, holding at least `len` bytes. It moves: ask each time.
#[no_mangle]
pub extern "C" fn exchange(len: usize) -> *mut u8 {
    PAGE.with_borrow_mut(|page| {
        if page.exchange.len() < len {
            page.exchange.resize(len, 0);
        }
        page.exchange.as_mut_ptr()
    })
}

/// The files the configuration file named in the buffer needs, one a line.
#[no_mangle]
pub extern "C" fn files(len: usize) -> usize {
    let (cfg, _) = Config::load(Path::new(&text(len)));
    give(cfg.files().iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"))
}

/// What the configuration file named in the buffer asks for and will not
/// get, one a line.
#[no_mangle]
pub extern "C" fn warnings(len: usize) -> usize {
    let (cfg, mut warnings) = Config::load(Path::new(&text(len)));
    if cfg.net_interface != NetInterface::None {
        warnings.push("A web page has no network: the machine finds only a time server on its Ethernet".into());
    }
    give(warnings.join("\n"))
}

/// Power on the machine of the configuration file named in the buffer.
#[no_mangle]
pub extern "C" fn start(len: usize) -> usize {
    let (cfg, _) = Config::load(Path::new(&text(len)));
    outcome(machine::create(&cfg).map_err(|e| e.to_string()).map(|machine| {
        let powered = Powered {
            machine,
            typist: Typist::default(),
            limit: cfg.speed_limit,
            paid: Instant::now(),
            shown: Vec::new(),
            write_protect: cfg.floppy_write_protect,
            model: cfg.model,
        };
        PAGE.with_borrow_mut(|page| page.powered = Some(powered));
    }))
}

/// Run the machine for what is due, or for as long as the worker can be
/// kept. Returns the milliseconds to leave it alone.
#[no_mangle]
pub extern "C" fn run() -> f64 {
    with(|p| {
        let end = Instant::now() + BUSY;
        loop {
            let now = Instant::now();
            if now >= end {
                return 0.0;
            }
            match pace::turn(p.limit, &mut p.paid, now) {
                Turn::Wait(wait) => return wait.as_secs_f64() * 1e3,
                Turn::Run(emulated) => {
                    p.typist.feed(p.machine.as_mut());
                    p.machine.run_for_deferred(emulated.as_nanos() as u64);
                }
            }
        }
    })
}

/// How long the machine has run, in milliseconds of its own time.
#[no_mangle]
pub extern "C" fn now() -> f64 {
    with(|p| p.machine.now_ns() as f64 / 1e6)
}

/// Put the picture in the buffer, as a canvas takes it, if it is not the one
/// given last. Returns its width and height (`width << 16 | height`), or 0.
#[no_mangle]
pub extern "C" fn picture() -> u32 {
    PAGE.with_borrow_mut(|page| {
        let Some(p) = &mut page.powered else { return 0 };
        p.machine.refresh_display();
        let picture = p.machine.framebuffer();
        if p.shown == picture.pixels {
            return 0;
        }
        p.shown.clone_from(&picture.pixels);
        page.exchange.clear();
        page.exchange.extend(picture.pixels.iter().flat_map(|rgb| (rgb << 8 | 0xff).to_be_bytes()));
        (picture.width as u32) << 16 | picture.height as u32
    })
}

/// The speed limit in the buffer: "150%", "unlimited".
#[no_mangle]
pub extern "C" fn limit(len: usize) -> usize {
    let limit = text(len);
    outcome(SpeedLimit::parse(&limit).ok_or_else(|| format!("{limit} is not a speed")).map(|limit| with(|p| p.limit = limit)))
}

/// The key named in the buffer (`Key::from_code`) goes down or up. Returns
/// whether the machine's keyboard has it.
#[no_mangle]
pub extern "C" fn key(len: usize, down: bool) -> bool {
    let Some(key) = Key::from_code(&text(len)) else { return false };
    with(|p| {
        p.machine.key(key, down);
        machine::key_label(p.model, key).is_some()
    })
}

/// Press the key named in the buffer and let it go, after what is being
/// typed. With `command` it is the key that one stands for under Cmd.
#[no_mangle]
pub extern "C" fn press(len: usize, command: bool) {
    let Some(key) = Key::from_code(&text(len)) else { return };
    let key = if command { key.with_command() } else { Some(key) };
    with(|p| key.into_iter().for_each(|key| p.typist.stroke(key, None)));
}

/// Type the text in the buffer. Returns the characters the keyboard lacks.
#[no_mangle]
pub extern "C" fn type_text(len: usize) -> usize {
    let text = text(len);
    give(with(|p| p.typist.text(p.machine.as_ref(), &text)).into_iter().collect::<String>())
}

#[no_mangle]
pub extern "C" fn mouse_move(dx: i32, dy: i32) {
    with(|p| p.machine.mouse_move(dx, dy));
}

/// Move the mouse as far as a page's own controls say: in small steps, so
/// that the guest does not take it for a fast one and go further.
#[no_mangle]
pub extern "C" fn mouse_path(dx: i32, dy: i32) {
    with(|p| p.typist.mouse(dx, dy));
}

/// Mouse button `button`, numbered as the browser does: left, middle, right.
#[no_mangle]
pub extern "C" fn mouse_button(button: u32, down: bool) {
    let button = match button {
        0 => MouseButton::Left,
        1 => MouseButton::Middle,
        _ => MouseButton::Right,
    };
    with(|p| p.machine.mouse_button(button, down));
}

/// Put the floppy in the file named in the buffer into drive 0 or 1.
#[no_mangle]
pub extern "C" fn insert_floppy(number: u32, len: usize) -> usize {
    let path = text(len);
    outcome(with(|p| {
        let floppy = FloppyImage::open(Path::new(&path), p.write_protect).and_then(|floppy| p.machine.insert_floppy(drive(number), Some(floppy)));
        Some(floppy.map_err(|e| e.to_string()))
    }).unwrap_or_else(|| Err("The machine is not on".into())))
}

#[no_mangle]
pub extern "C" fn eject_floppy(number: u32) -> usize {
    outcome(with(|p| Some(p.machine.insert_floppy(drive(number), None).map_err(|e| e.to_string()))).unwrap_or(Ok(())))
}

/// The file the floppy in the drive is saved to.
#[no_mangle]
pub extern "C" fn floppy_file(number: u32) -> usize {
    with(|p| p.machine.floppy_file(drive(number))).map_or(0, |path| give(path.display().to_string()))
}

/// Write what the guest has changed on its disks to their files.
#[no_mangle]
pub extern "C" fn save() -> usize {
    outcome(with(|p| Some(p.machine.save())).unwrap_or(Ok(())))
}

#[no_mangle]
pub extern "C" fn reset() {
    with(|p| p.machine.reset());
}

/// The tone the machine is sounding, in Hz; 0 for none.
#[no_mangle]
pub extern "C" fn beeper() -> f64 {
    with(|p| p.machine.beeper()).unwrap_or(0.0)
}

/// What the guest said when it stopped itself.
#[no_mangle]
pub extern "C" fn halted() -> usize {
    with(|p| p.machine.halted()).map_or(0, give)
}

/// What the guest has written to its terminal since the last call.
#[no_mangle]
pub extern "C" fn terminal_output() -> usize {
    give(with(|p| {
        let mut output = p.machine.take_tty_output();
        for (_, pipe) in p.machine.consoles() {
            output.extend(pipe.take_output());
        }
        output
    }))
}

/// Type the characters in the buffer at the guest's terminal.
#[no_mangle]
pub extern "C" fn terminal_input(len: usize) {
    let text = text(len);
    with(|p| p.machine.tty_input(text.as_bytes()));
}
