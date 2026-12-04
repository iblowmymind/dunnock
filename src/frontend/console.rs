//! A control console on standard input, so media can be swapped and the
//! machine driven without menus:
//!
//! ```text
//! floppy PATH      insert a floppy image        eject           remove it
//! type TEXT        type text (\n = Return)      key NAME        press+release a key
//! screenshot PATH  save the screen as PNG       reset           power-cycle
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
    Key(String),
    Screenshot(String),
    Reset,
    Status,
    Quit,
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
        "key" if !arg.is_empty() => Command::Key(arg.to_string()),
        "screenshot" | "shot" if !arg.is_empty() => Command::Screenshot(arg.to_string()),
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
            let Ok(line) = line else { return };
            if line.trim().is_empty() {
                continue;
            }
            match parse(&line) {
                Some(c) => {
                    if tx.send(c).is_err() {
                        return;
                    }
                }
                None => eprintln!("commands: floppy PATH | eject | type TEXT | key NAME | screenshot PATH | reset | status | quit"),
            }
        }
    });
    rx
}

/// Apply a console command; returns false to quit.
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
        Command::Type(t) => {
            for ch in t.chars() {
                if let Some((k, shift)) = Key::from_char(ch) {
                    if shift {
                        m.key(Key::LShift, true);
                        m.run_for(20_000_000);
                    }
                    m.key(k, true);
                    m.run_for(30_000_000);
                    m.key(k, false);
                    m.run_for(20_000_000);
                    if shift {
                        m.key(Key::LShift, false);
                        m.run_for(20_000_000);
                    }
                }
            }
        }
        Command::Key(name) => match Key::from_name(&name) {
            Some(k) => {
                m.key(k, true);
                m.run_for(50_000_000);
                m.key(k, false);
            }
            None => eprintln!("unknown key {name}"),
        },
        Command::Screenshot(p) => {
            m.refresh_display();
            if let Err(e) = std::fs::write(&p, m.framebuffer().to_png()) {
                eprintln!("screenshot: {e}");
            }
        }
        Command::Reset => m.reset(),
        Command::Status => eprintln!("{}", m.status()),
        Command::Quit => return false,
    }
    true
}
