//! A control console on standard input, so media can be swapped and the
//! machine driven without menus:
//!
//! ```text
//! floppy PATH      insert a floppy image        eject           remove it
//! floppy2 PATH     the same for a second drive   eject2
//! type TEXT        type text (\n = Return)      key NAME        press+release a key
//! screenshot PATH  save the screen as PNG       reset           power-cycle
//! mouse DX DY      move the mouse               click [BUTTON]  click left/middle/right
//! press [BUTTON]   hold a button down           release [BUTTON] let it go
//! keydown NAME     hold a key down              keyup NAME      let it go
//! status           print machine status         quit            save disks and exit
//! ```

use crate::input::{Key, MouseButton};
use crate::host::media::floppy::FloppyImage;
use crate::machine::{FloppyDrive, Input, Machine, Typist};
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver};
use std::thread;

#[derive(Debug, Clone)]
pub enum Command {
    Floppy(FloppyDrive, String),
    Eject(FloppyDrive),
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
        "floppy" | "insert" if !arg.is_empty() => Command::Floppy(FloppyDrive::First, arg.to_string()),
        "floppy2" if !arg.is_empty() => Command::Floppy(FloppyDrive::Second, arg.to_string()),
        "eject" => Command::Eject(FloppyDrive::First),
        "eject2" => Command::Eject(FloppyDrive::Second),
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

/// Carry out a console command: input joins `typist`'s queue, the rest
/// happens at once.  A floppy goes in write protected if asked.  Returns false to quit.
pub fn apply(m: &mut dyn Machine, typist: &mut Typist, c: Command, write_protect: bool) -> bool {
    match c {
        Command::Floppy(drive, p) => {
            if let Err(e) = FloppyImage::open(std::path::Path::new(&p), write_protect).and_then(|floppy| m.insert_floppy(drive, Some(floppy))) {
                eprintln!("floppy {p}: {e}");
            }
        }
        Command::Eject(drive) => {
            let _ = m.insert_floppy(drive, None);
        }
        Command::Tty(t) => m.tty_input(t.replace('\n', "\r").as_bytes()),
        Command::Type(t) => {
            let skipped = typist.text(m, &t);
            if !skipped.is_empty() {
                eprintln!("not on this keyboard: {}", skipped.iter().collect::<String>());
            }
        }
        Command::Key(name) | Command::KeyState(name, _) if Key::from_name(&name).is_none() => eprintln!("unknown key {name}"),
        Command::Key(name) => typist.extend(Key::from_name(&name).map(|k| [Input::Key(k, true), Input::Key(k, false)]).into_iter().flatten()),
        Command::KeyState(name, down) => typist.extend(Key::from_name(&name).map(|k| Input::Key(k, down))),
        Command::Scan(code) => typist.extend([Input::Raw(code, true), Input::Raw(code, false)]),
        Command::ScanState(code, down) => typist.push(Input::Raw(code, down)),
        Command::Screenshot(p) => {
            m.refresh_display();
            match std::fs::write(&p, m.framebuffer().to_png()) {
                Ok(()) => eprintln!("[{:.1}s] screenshot {p}  {}", m.now_ns() as f64 / 1e9, m.status()),
                Err(e) => eprintln!("screenshot: {e}"),
            }
        }
        Command::Mouse(dx, dy) => typist.mouse(dx, dy),
        Command::Click(b) => typist.extend([Input::Button(b, true), Input::Button(b, false)]),
        Command::Button(b, down) => typist.push(Input::Button(b, down)),
        Command::Reset => m.reset(),
        Command::DumpMemory(p) => m.dump_memory(&p),
        Command::Peek(addr, len) => {
            let bytes = m.peek(addr, len);
            for (i, row) in bytes.chunks(16).enumerate() {
                let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                eprintln!("{:05x}: {}", addr as usize + i * 16, hex.join(" "));
            }
        }
        Command::Status => {
            let typing = typist.progress().map(|p| format!("  typing {} of {}", p.typed, p.total)).unwrap_or_default();
            eprintln!("[{:8.1}s] {}{typing}", m.now_ns() as f64 / 1e9, m.status());
        }
        Command::Quit => return false,
        Command::EndOfInput => {}
    }
    true
}
