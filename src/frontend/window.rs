//! SDL2 window front end.
//!
//! * Click in the window to capture the mouse (relative motion goes to the
//!   guest); press Ctrl+Alt together to release it.
//! * Ctrl+Alt+R resets, Ctrl+Alt+S saves a screenshot, Ctrl+Alt+Q quits.
//! * The stdin console (see `console.rs`) is active too: `floppy PATH`, etc.

use super::console::{self, Command};
use crate::config::Config;
use crate::input::{Key, MouseButton};
use crate::machine::Machine;
use sdl2::audio::{AudioCallback, AudioSpecDesired};
use sdl2::event::Event;
use sdl2::keyboard::{Mod, Scancode};
use sdl2::mouse::MouseButton as SdlButton;
use sdl2::pixels::PixelFormatEnum;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Beep {
    freq: Arc<AtomicU32>,
    phase: f32,
    rate: f32,
}

impl AudioCallback for Beep {
    type Channel = f32;
    fn callback(&mut self, out: &mut [f32]) {
        let f = f32::from_bits(self.freq.load(Ordering::Relaxed));
        for s in out.iter_mut() {
            if f <= 0.0 {
                *s = 0.0;
                continue;
            }
            self.phase = (self.phase + f / self.rate) % 1.0;
            *s = if self.phase < 0.5 { 0.12 } else { -0.12 };
        }
    }
}

fn map_key(sc: Scancode) -> Option<Key> {
    use Key::*;
    use Scancode as S;
    Some(match sc {
        S::A => A, S::B => B, S::C => C, S::D => D, S::E => E, S::F => F, S::G => G, S::H => H,
        S::I => I, S::J => J, S::K => K, S::L => L, S::M => M, S::N => N, S::O => O, S::P => P,
        S::Q => Q, S::R => R, S::S => Key::S, S::T => T, S::U => U, S::V => V, S::W => W, S::X => X,
        S::Y => Y, S::Z => Z,
        S::Num0 => Num0, S::Num1 => Num1, S::Num2 => Num2, S::Num3 => Num3, S::Num4 => Num4,
        S::Num5 => Num5, S::Num6 => Num6, S::Num7 => Num7, S::Num8 => Num8, S::Num9 => Num9,
        S::Minus => Minus, S::Equals => Equals, S::LeftBracket => LBracket, S::RightBracket => RBracket,
        S::Semicolon => Semicolon, S::Apostrophe => Quote, S::Grave => Backquote, S::Backslash => Backslash,
        S::Comma => Comma, S::Period => Period, S::Slash => Slash, S::Space => Space,
        S::Return => Return, S::Backspace => Backspace, S::Tab => Tab, S::Escape => Escape,
        S::CapsLock => CapsLock, S::LShift => LShift, S::RShift => RShift, S::LCtrl => LCtrl,
        S::RCtrl => RCtrl, S::LAlt => LAlt, S::RAlt => RAlt, S::LGui => LMeta, S::RGui => RMeta,
        S::F1 => F1, S::F2 => F2, S::F3 => F3, S::F4 => F4, S::F5 => F5, S::F6 => F6,
        S::F7 => F7, S::F8 => F8, S::F9 => F9, S::F10 => F10, S::F11 => F11, S::F12 => F12,
        S::Up => Up, S::Down => Down, S::Left => Left, S::Right => Right, S::Home => Home,
        S::End => End, S::PageUp => PageUp, S::PageDown => PageDown, S::Insert => Insert,
        S::Delete => Delete, S::PrintScreen => PrintScreen, S::ScrollLock => ScrollLock,
        S::Pause => Pause, S::NumLockClear => NumLock,
        S::KpDivide => KpDivide, S::KpMultiply => KpMultiply, S::KpMinus => KpMinus, S::KpPlus => KpPlus,
        S::KpEnter => KpEnter, S::KpPeriod => KpPeriod, S::Kp0 => Kp0, S::Kp1 => Kp1, S::Kp2 => Kp2,
        S::Kp3 => Kp3, S::Kp4 => Kp4, S::Kp5 => Kp5, S::Kp6 => Kp6, S::Kp7 => Kp7, S::Kp8 => Kp8,
        S::Kp9 => Kp9,
        _ => return None,
    })
}

pub fn run(mut m: Box<dyn Machine>, cfg: &Config) {
    let sdl = sdl2::init().expect("SDL init");
    let video = sdl.video().expect("SDL video");
    let (mut w, mut h) = (m.framebuffer().width as u32, m.framebuffer().height as u32);
    let window = video
        .window(&format!("Dunnock — {}", m.name()), w, h)
        .position_centered()
        .resizable()
        .build()
        .expect("window");
    let mut canvas = window.into_canvas().present_vsync().build().expect("canvas");
    canvas.set_logical_size(w, h).ok();
    let tc = canvas.texture_creator();
    let mut tex = tc.create_texture_streaming(PixelFormatEnum::RGB888, w, h).expect("texture");
    let mut pump = sdl.event_pump().expect("events");
    let mouse = sdl.mouse();

    let freq = Arc::new(AtomicU32::new(0));
    let _audio = sdl.audio().ok().and_then(|a| {
        let spec = AudioSpecDesired { freq: Some(44100), channels: Some(1), samples: Some(1024) };
        let f = freq.clone();
        let dev = a.open_playback(None, &spec, |s| Beep { freq: f, phase: 0.0, rate: s.freq as f32 }).ok()?;
        dev.resume();
        Some(dev)
    });

    let cmds = console::spawn_stdin();
    let mut captured = false;
    let mut last = Instant::now();
    let mut last_title = Instant::now();
    let mut last_frame = u64::MAX;
    let mut held: Vec<(Key, bool)> = Vec::new();
    let mut shot_n = 0;
    'main: loop {
        for ev in pump.poll_iter() {
            match ev {
                Event::Quit { .. } => break 'main,
                Event::KeyDown { scancode: Some(sc), keymod, repeat, .. } => {
                    let ctrl_alt = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD) && keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
                    if ctrl_alt {
                        match sc {
                            Scancode::Q => break 'main,
                            Scancode::R => {
                                m.reset();
                                continue;
                            }
                            Scancode::S => {
                                m.refresh_display();
                                let p = format!("dunnock-{shot_n}.png");
                                shot_n += 1;
                                let _ = std::fs::write(&p, m.framebuffer().to_png());
                                eprintln!("screenshot: {p}");
                                continue;
                            }
                            Scancode::LCtrl | Scancode::RCtrl | Scancode::LAlt | Scancode::RAlt => {
                                if captured {
                                    captured = false;
                                    mouse.set_relative_mouse_mode(false);
                                }
                            }
                            _ => {}
                        }
                    }
                    if !repeat {
                        if let Some(k) = map_key(sc) {
                            m.key(k, true);
                            held.push((k, true));
                        }
                    }
                }
                Event::KeyUp { scancode: Some(sc), .. } => {
                    if let Some(k) = map_key(sc) {
                        m.key(k, false);
                        held.retain(|(h, _)| *h != k);
                    }
                }
                Event::MouseButtonDown { mouse_btn, .. } => {
                    if !captured {
                        captured = true;
                        mouse.set_relative_mouse_mode(true);
                    } else if let Some(b) = map_button(mouse_btn) {
                        m.mouse_button(b, true);
                    }
                }
                Event::MouseButtonUp { mouse_btn, .. } => {
                    if captured {
                        if let Some(b) = map_button(mouse_btn) {
                            m.mouse_button(b, false);
                        }
                    }
                }
                Event::MouseMotion { xrel, yrel, .. } => {
                    if captured && (xrel != 0 || yrel != 0) {
                        m.mouse_move(xrel, yrel);
                    }
                }
                Event::Window { win_event: sdl2::event::WindowEvent::FocusLost, .. } => {
                    for (k, _) in held.drain(..) {
                        m.key(k, false);
                    }
                    if captured {
                        captured = false;
                        mouse.set_relative_mouse_mode(false);
                    }
                }
                _ => {}
            }
        }
        while let Ok(c) = cmds.try_recv() {
            if !apply_command(m.as_mut(), c) {
                break 'main;
            }
        }

        // Run the machine for the real time that elapsed (bounded).
        let now = Instant::now();
        let dt = now.duration_since(last).min(Duration::from_millis(50));
        last = now;
        if cfg.unthrottled {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_millis(14) {
                m.run_for(5_000_000);
            }
        } else {
            m.run_for(dt.as_nanos() as u64);
        }
        freq.store((m.beeper().unwrap_or(0.0) as f32).to_bits(), Ordering::Relaxed);

        let tty = m.take_tty_output();
        if !tty.is_empty() {
            print!("{}", String::from_utf8_lossy(&tty));
        }

        let fb = m.framebuffer();
        if fb.frames != last_frame {
            last_frame = fb.frames;
            if fb.width as u32 != w || fb.height as u32 != h {
                w = fb.width as u32;
                h = fb.height as u32;
                tex = tc.create_texture_streaming(PixelFormatEnum::RGB888, w, h).expect("texture");
                canvas.set_logical_size(w, h).ok();
            }
            let _ = tex.with_lock(None, |buf, pitch| {
                for y in 0..h as usize {
                    let row = &fb.pixels[y * w as usize..(y + 1) * w as usize];
                    let dst = &mut buf[y * pitch..y * pitch + w as usize * 4];
                    for (i, p) in row.iter().enumerate() {
                        dst[i * 4..i * 4 + 4].copy_from_slice(&p.to_le_bytes());
                    }
                }
            });
        }
        canvas.clear();
        let _ = canvas.copy(&tex, None, None);
        canvas.present();

        if last_title.elapsed() > Duration::from_millis(250) {
            last_title = Instant::now();
            let hint = if captured { "  [Ctrl+Alt releases mouse]" } else { "  [click to capture mouse]" };
            let _ = canvas.window_mut().set_title(&format!("Dunnock — {}{}", m.status(), hint));
        }
    }
    m.shutdown();
}

fn map_button(b: SdlButton) -> Option<MouseButton> {
    match b {
        SdlButton::Left => Some(MouseButton::Left),
        SdlButton::Middle => Some(MouseButton::Middle),
        SdlButton::Right => Some(MouseButton::Right),
        _ => None,
    }
}

/// Apply a console command; returns false to quit.
pub fn apply_command(m: &mut dyn Machine, c: Command) -> bool {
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
