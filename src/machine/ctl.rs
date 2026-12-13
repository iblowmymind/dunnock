//! A persistent, scriptable session for any machine (debugging aid): the
//! machine runs continuously; commands appended to `<dir>/cmd` are executed
//! between slices, results go to `<dir>/log`, a status line to `<dir>/status`.
//!
//! Commands: `type TEXT` (`|` = Return, `^X` = Ctrl-X), `key NAME down|up`,
//! `mouse DX DY`, `click l|m|r`, `press`/`release l|m|r`, `shot PNG`,
//! `save`, `status`, `quit`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;

use super::Machine;
use crate::input::{Key, MouseButton};

/// Queue key events typing `text`, starting at `t` ns; returns the end time.
pub fn queue_text(q: &mut VecDeque<(u64, Key, bool)>, mut t: u64, text: &str, ms: u64) -> u64 {
    let d = ms * 1_000_000;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '^' {
            let Some((k, _)) = chars.next().and_then(Key::from_char) else { continue };
            q.push_back((t, Key::LCtrl, true));
            q.push_back((t + d, k, true));
            q.push_back((t + 2 * d, k, false));
            q.push_back((t + 3 * d, Key::LCtrl, false));
            t += 4 * d;
            continue;
        }
        let Some((k, shift)) = (match c {
            '|' => Some((Key::Return, false)),
            '←' => Some((Key::Backquote, false)),
            _ => Key::from_char(c),
        }) else {
            continue;
        };
        if shift {
            q.push_back((t, Key::LShift, true));
        }
        q.push_back((t + d, k, true));
        q.push_back((t + 2 * d, k, false));
        if shift {
            q.push_back((t + 3 * d, Key::LShift, false));
        }
        t += 4 * d;
    }
    t
}

fn button(a: &str) -> Option<MouseButton> {
    match a {
        "l" => Some(MouseButton::Left),
        "m" => Some(MouseButton::Middle),
        "r" => Some(MouseButton::Right),
        _ => None,
    }
}

/// Run `m` until `quit` (or `max_ns` of emulated time), serving `dir`.
/// `extra` handles machine-specific commands (returns None if unknown).
pub fn run<M: Machine>(m: &mut M, dir: &Path, max_ns: u64, extra: impl FnMut(&mut M, &str, &str) -> Option<String>) {
    run_with(m, dir, max_ns, extra, |m: &mut M, ns| m.run_for(ns))
}

/// As `run`, with `runner` advancing the machine by each slice (so a
/// machine-specific debugging hook can watch every step).
pub fn run_with<M: Machine>(
    m: &mut M,
    dir: &Path,
    max_ns: u64,
    mut extra: impl FnMut(&mut M, &str, &str) -> Option<String>,
    mut runner: impl FnMut(&mut M, u64),
) {
    let _ = std::fs::create_dir_all(dir);
    let mut typing: VecDeque<(u64, Key, bool)> = VecDeque::new();
    let mut clicks: VecDeque<(u64, MouseButton)> = VecDeque::new();
    let slice = 1_000_000; // 1 ms
    let mut k = 0u64;
    let started = std::time::Instant::now();
    while m.now_ns() < max_ns {
        runner(m, slice);
        k += 1;
        let now = m.now_ns();
        while typing.front().is_some_and(|e| e.0 <= now) {
            let (_, key, down) = typing.pop_front().unwrap();
            m.key(key, down);
        }
        while clicks.front().is_some_and(|e| e.0 <= now) {
            let (_, b) = clicks.pop_front().unwrap();
            m.mouse_button(b, false);
        }
        if k % 20 != 0 {
            continue;
        }
        let cmdf = dir.join("cmd");
        if let Ok(text) = std::fs::read_to_string(&cmdf) {
            let _ = std::fs::remove_file(&cmdf);
            let mut quit = false;
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let (cmd, arg) = line.split_once(' ').unwrap_or((line, ""));
                let r = match cmd {
                    "type" => {
                        let from = typing.back().map_or(now, |e| e.0.max(now) + 30_000_000);
                        queue_text(&mut typing, from, arg, 30);
                        "queued".to_string()
                    }
                    "key" => match arg.split_once(' ').and_then(|(k, s)| Key::from_name(k).map(|k| (k, s == "down"))) {
                        Some((key, down)) => {
                            m.key(key, down);
                            "ok".into()
                        }
                        None => "bad key".into(),
                    },
                    "mouse" => match arg.split_once(' ').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))) {
                        Some((dx, dy)) => {
                            m.mouse_move(dx, dy);
                            "ok".into()
                        }
                        None => "bad move".into(),
                    },
                    "click" | "press" | "release" => match button(arg) {
                        Some(b) => {
                            if cmd != "release" {
                                m.mouse_button(b, true);
                            } else {
                                m.mouse_button(b, false);
                            }
                            if cmd == "click" {
                                clicks.push_back((now + 150_000_000, b));
                            }
                            "ok".into()
                        }
                        None => "bad button".into(),
                    },
                    "shot" => {
                        m.refresh_display();
                        std::fs::write(arg, m.framebuffer().to_png()).map_or_else(|e| e.to_string(), |_| "ok".into())
                    }
                    "save" => {
                        m.shutdown();
                        "ok".into()
                    }
                    "status" => m.status(),
                    "quit" => {
                        quit = true;
                        "ok".into()
                    }
                    _ => extra(m, cmd, arg).unwrap_or_else(|| "unknown command".into()),
                };
                if let Ok(mut log) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("log")) {
                    let _ = writeln!(log, "{} ms: {line} -> {r}", now / 1_000_000);
                }
            }
            if quit {
                break;
            }
        }
        if k % 200 == 0 {
            let rate = now as f64 / 1e6 / started.elapsed().as_secs_f64().max(1e-9) / 1000.0;
            let _ = std::fs::write(dir.join("status"), format!("{} ms ({rate:.2}x) {} typing {}\n", now / 1_000_000, m.status(), typing.len()));
        }
    }
}
