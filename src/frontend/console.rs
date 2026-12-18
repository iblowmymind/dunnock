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

use crate::input::Key;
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
    Click(crate::input::MouseButton),
    /// Press (true) or release a mouse button and leave it.
    Button(crate::input::MouseButton, bool),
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
                "middle" => crate::input::MouseButton::Middle,
                "right" => crate::input::MouseButton::Right,
                _ => crate::input::MouseButton::Left,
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

/// Apply a console command; returns false to quit.
/// How long scripted keystrokes are held and released.  The guests sample
/// the keyboard rather than queueing transitions (the 6085's Pilot polls the
/// keyboard bitmap), so a stroke shorter than a sampling period can be missed
/// when the machine is busy; these match a brisk human typist.
pub const KEY_HOLD_NS: u64 = 90_000_000;
pub const KEY_GAP_NS: u64 = 70_000_000;

pub fn apply(m: &mut dyn Machine, c: Command) -> bool {
    match c {
        Command::Floppy(p) => {
            if let Err(e) = m.insert_floppy(Some(std::path::Path::new(&p))) {
                eprintln!("floppy: {e}");
            }
        }
        Command::Eject => {
            let _ = m.insert_floppy(None);
        }
        Command::Tty(t) => m.tty_input(t.replace('\n', "\r").as_bytes()),
        Command::Type(t) => {
            for ch in t.chars() {
                if let Some((k, shift)) = Key::from_char(ch) {
                    if shift {
                        m.key(Key::LShift, true);
                        m.run_for(KEY_GAP_NS);
                    }
                    m.key(k, true);
                    m.run_for(KEY_HOLD_NS);
                    m.key(k, false);
                    m.run_for(KEY_GAP_NS);
                    if shift {
                        m.key(Key::LShift, false);
                        m.run_for(KEY_GAP_NS);
                    }
                }
            }
        }
        Command::Key(name) => match Key::from_name(&name) {
            Some(k) => {
                m.key(k, true);
                m.run_for(KEY_HOLD_NS);
                m.key(k, false);
                m.run_for(KEY_GAP_NS);
            }
            None => eprintln!("unknown key {name}"),
        },
        Command::Scan(code) => {
            m.raw_key(code, true);
            m.run_for(KEY_HOLD_NS);
            m.raw_key(code, false);
            m.run_for(KEY_GAP_NS);
        }
        Command::ScanState(code, down) => {
            m.raw_key(code, down);
            m.run_for(KEY_GAP_NS);
        }
        Command::KeyState(name, down) => match Key::from_name(&name) {
            Some(k) => {
                m.key(k, down);
                m.run_for(KEY_GAP_NS);
            }
            None => eprintln!("unknown key {name}"),
        },
        Command::Screenshot(p) => {
            m.refresh_display();
            if let Err(e) = std::fs::write(&p, m.framebuffer().to_png()) {
                eprintln!("screenshot: {e}");
            }
        }
        Command::Mouse(dx, dy) => {
            // Move in small steps, as a real mouse reports.
            let n = (dx.abs().max(dy.abs()) / 8).max(1);
            for i in 0..n {
                let sx = dx * (i + 1) / n - dx * i / n;
                let sy = dy * (i + 1) / n - dy * i / n;
                m.mouse_move(sx, sy);
                m.run_for(10_000_000);
            }
        }
        Command::Click(b) => {
            m.mouse_button(b, true);
            m.run_for(100_000_000);
            m.mouse_button(b, false);
            m.run_for(50_000_000);
        }
        Command::Button(b, down) => {
            m.mouse_button(b, down);
            m.run_for(50_000_000);
        }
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
