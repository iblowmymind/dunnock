//! A control console on standard input, so media can be swapped and the
//! machine driven without menus:
//!
//! ```text
//! floppy PATH      insert a floppy image        eject           remove it
//! type TEXT        type text (\n = Return)      key NAME        press+release a key
//! screenshot PATH  save the screen as PNG       reset           power-cycle
//! mouse DX DY      move the mouse               click [BUTTON]  click left/middle/right
//! press [BUTTON]   hold a button down           release [BUTTON] let it go
//! keydown NAME     hold a key down              keyup NAME      let it go
//! status           print machine status         quit            save disks and exit
//! ```

use crate::input::{Key, MouseButton};
use std::collections::VecDeque;
use crate::machine::Machine;
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver};
use std::thread;

#[derive(Debug, Clone)]
pub enum Command {
    Floppy(String),
    Eject,
    Type(String),
    /// Characters for the machine's TTY console (`tty TEXT`; \n sends Return).
    Tty(String),
    Key(String),
    /// Hold a key down (true) or let it go, for chords such as I+V.
    KeyState(String, bool),
    /// Press and release a raw keyboard code (`scan N`).
    Scan(u8),
    /// Hold a raw keyboard code down (true) or let it go (`scandown N`, `scanup N`).
    ScanState(u8, bool),
    /// Write the machine's memories to PATH.* (`dumpmem PATH`).
    DumpMemory(String),
    /// `peek SEG:OFF LEN` or `peek ADDR LEN` (hex): IOP memory, printed.
    Peek(u32, usize),
    Screenshot(String),
    Mouse(i32, i32),
    Click(MouseButton),
    /// Press (true) or release a mouse button and leave it.
    Button(MouseButton, bool),
    Reset,
    Status,
    Quit,
    /// Standard input closed: no more commands can arrive.
    EndOfInput,
}

pub fn parse(line: &str) -> Option<Command> {
    let line = line.trim();
    let (cmd, arg) = match line.find(char::is_whitespace) {
        Some(i) => (&line[..i], line[i..].trim()),
        None => (line, ""),
    };
    Some(match cmd {
        "floppy" | "insert" if !arg.is_empty() => Command::Floppy(arg.to_string()),
        "eject" => Command::Eject,
        "type" => Command::Type(arg.replace("\\n", "\n")),
        "tty" => Command::Tty(arg.replace("\\n", "\n").replace("\\r", "\r")),
        "key" if !arg.is_empty() => Command::Key(arg.to_string()),
        "keydown" if !arg.is_empty() => Command::KeyState(arg.to_string(), true),
        "keyup" if !arg.is_empty() => Command::KeyState(arg.to_string(), false),
        "scan" => Command::Scan(arg.parse().ok()?),
        "dumpmem" if !arg.is_empty() => Command::DumpMemory(arg.to_string()),
        "peek" => {
            let mut it = arg.split_whitespace();
            let a = it.next()?;
            let addr = match a.split_once(':') {
                Some((s, o)) => (u32::from_str_radix(s, 16).ok()? << 4) + u32::from_str_radix(o, 16).ok()?,
                None => u32::from_str_radix(a, 16).ok()?,
            };
            let len = it.next().and_then(|l| usize::from_str_radix(l, 16).ok()).unwrap_or(0x40);
            Command::Peek(addr, len)
        }
        "scandown" => Command::ScanState(arg.parse().ok()?, true),
        "scanup" => Command::ScanState(arg.parse().ok()?, false),
        "screenshot" | "shot" if !arg.is_empty() => Command::Screenshot(arg.to_string()),
        "mouse" => {
            let mut it = arg.split_whitespace().filter_map(|v| v.parse::<i32>().ok());
            Command::Mouse(it.next()?, it.next()?)
        }
        "click" | "press" | "release" => {
            let b = match arg {
                "middle" => MouseButton::Middle,
                "right" => MouseButton::Right,
                _ => MouseButton::Left,
            };
            match cmd {
                "click" => Command::Click(b),
                c => Command::Button(b, c == "press"),
            }
        }
        "reset" => Command::Reset,
        "status" => Command::Status,
        "quit" | "exit" => Command::Quit,
        _ => return None,
    })
}

/// Read commands from stdin on a background thread.
pub fn spawn_stdin() -> Receiver<Command> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            match parse(&line) {
                Some(c) => {
                    if tx.send(c).is_err() {
                        return;
                    }
                }
                None => eprintln!("commands: floppy PATH | eject | type TEXT | key NAME | keydown/keyup NAME | mouse DX DY | click/press/release [left|middle|right] | screenshot PATH | reset | status | quit"),
            }
        }
        let _ = tx.send(Command::EndOfInput);
    });
    rx
}

static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// True once SIGINT or SIGTERM has arrived (see [`catch_signals`]).
pub fn stop_requested() -> bool {
    STOP.load(std::sync::atomic::Ordering::Relaxed)
}

/// Turn SIGINT and SIGTERM into a stop request, so that the run loop can
/// save the disks and exit instead of dying with unsaved changes.
pub fn catch_signals() {
    #[cfg(unix)]
    {
        extern "C" fn on_signal(_: i32) {
            STOP.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        extern "C" {
            fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
        }
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        // SAFETY: the handler only stores to an atomic.
        unsafe {
            signal(SIGINT, on_signal);
            signal(SIGTERM, on_signal);
        }
    }
}

/// How long scripted keystrokes are held and released.  The guests sample
/// the keyboard rather than queueing transitions (the 6085's Pilot polls the
/// keyboard bitmap), so a stroke shorter than a sampling period can be missed
/// when the machine is busy; these match a brisk human typist.
pub const KEY_HOLD_NS: u64 = 90_000_000;
pub const KEY_GAP_NS: u64 = 70_000_000;
const CLICK_NS: u64 = 100_000_000;
const BUTTON_GAP_NS: u64 = 50_000_000;
const MOUSE_STEP_NS: u64 = 10_000_000;

/// One thing a scripted hand does at the keyboard or mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Input {
    Key(Key, bool),
    Raw(u8, bool),
    Button(MouseButton, bool),
    Move(i32, i32),
}

/// Scripted input waiting its turn: each step, and the emulated time the
/// machine then runs before the next one.  Whoever runs the machine calls
/// `feed` between slices, so input advances only as the machine does and
/// nothing here ever runs it.
#[derive(Default)]
pub struct Typist {
    steps: VecDeque<(Input, u64)>,
    next_at: u64,
}

impl Typist {
    fn stroke(&mut self, down: Input, up: Input) {
        self.steps.extend([(down, KEY_HOLD_NS), (up, KEY_GAP_NS)]);
    }

    fn text(&mut self, text: &str) {
        for (k, shift) in text.chars().filter_map(Key::from_char) {
            if shift {
                self.steps.push_back((Input::Key(Key::LShift, true), KEY_GAP_NS));
            }
            self.stroke(Input::Key(k, true), Input::Key(k, false));
            if shift {
                self.steps.push_back((Input::Key(Key::LShift, false), KEY_GAP_NS));
            }
        }
    }

    fn key(&mut self, name: &str, state: Option<bool>) {
        match (Key::from_name(name), state) {
            (Some(k), None) => self.stroke(Input::Key(k, true), Input::Key(k, false)),
            (Some(k), Some(down)) => self.steps.push_back((Input::Key(k, down), KEY_GAP_NS)),
            (None, _) => eprintln!("unknown key {name}"),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Do the next step if its time has come.
    pub fn feed(&mut self, m: &mut dyn Machine) {
        let now = m.now_ns();
        // A wait longer than any step asks for means the machine was
        // replaced and its clock started again.
        if now < self.next_at && self.next_at - now <= CLICK_NS {
            return;
        }
        let Some((input, wait)) = self.steps.pop_front() else { return };
        match input {
            Input::Key(k, down) => m.key(k, down),
            Input::Raw(code, down) => m.raw_key(code, down),
            Input::Button(b, down) => m.mouse_button(b, down),
            Input::Move(dx, dy) => m.mouse_move(dx, dy),
        }
        self.next_at = now + wait;
    }
}

/// Carry out a console command: input joins `typist`'s queue, the rest
/// happens at once.  Returns false to quit.
pub fn apply(m: &mut dyn Machine, typist: &mut Typist, c: Command) -> bool {
    match c {
        Command::Floppy(p) => {
            if let Err(e) = m.insert_floppy(Some(std::path::Path::new(&p))) {
                eprintln!("floppy {p}: {e}");
            }
        }
        Command::Eject => {
            let _ = m.insert_floppy(None);
        }
        Command::Tty(t) => m.tty_input(t.replace('\n', "\r").as_bytes()),
        Command::Type(t) => typist.text(&t),
        Command::Key(name) => typist.key(&name, None),
        Command::KeyState(name, down) => typist.key(&name, Some(down)),
        Command::Scan(code) => typist.stroke(Input::Raw(code, true), Input::Raw(code, false)),
        Command::ScanState(code, down) => typist.steps.push_back((Input::Raw(code, down), KEY_GAP_NS)),
        Command::Screenshot(p) => {
            m.refresh_display();
            match std::fs::write(&p, m.framebuffer().to_png()) {
                Ok(()) => eprintln!("[{:.1}s] screenshot {p}  {}", m.now_ns() as f64 / 1e9, m.status()),
                Err(e) => eprintln!("screenshot: {e}"),
            }
        }
        Command::Mouse(dx, dy) => {
            // Move in small steps, as a real mouse reports.
            let n = (dx.abs().max(dy.abs()) / 8).max(1);
            typist.steps.extend((0..n).map(|i| (Input::Move(dx * (i + 1) / n - dx * i / n, dy * (i + 1) / n - dy * i / n), MOUSE_STEP_NS)));
        }
        Command::Click(b) => typist.steps.extend([(Input::Button(b, true), CLICK_NS), (Input::Button(b, false), BUTTON_GAP_NS)]),
        Command::Button(b, down) => typist.steps.push_back((Input::Button(b, down), BUTTON_GAP_NS)),
        Command::Reset => m.reset(),
        Command::DumpMemory(p) => m.dump_memory(&p),
        Command::Peek(addr, len) => {
            let bytes = m.peek(addr, len);
            for (i, row) in bytes.chunks(16).enumerate() {
                let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                eprintln!("{:05x}: {}", addr as usize + i * 16, hex.join(" "));
            }
        }
        Command::Status => eprintln!("[{:8.1}s] {}", m.now_ns() as f64 / 1e9, m.status()),
        Command::Quit => return false,
        Command::EndOfInput => {}
    }
    true
}
