//! The host's keyboard, as the machines' windows take it.
//!
//! Keys are read here, before egui sees them: egui turns Ctrl+C, X and V
//! into clipboard commands, and the machine would never see them. While a machine has the mouse
//! captured its keys go to nothing else in Dunnock, and `grab` keeps the
//! desktop from acting on them.

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(all(unix, not(target_os = "macos")), path = "unix.rs")]
mod grab;

use crate::input::Key;
use eframe::EframeWinitApplication;
use eframe::egui;
use grab::Grab;
use parking_lot::Mutex;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::WindowId;

/// The desktop's own shortcuts while a machine has the mouse captured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shortcuts {
    /// They work as always: nothing is captured.
    #[default]
    Desktop,
    /// They go to the machine.
    Machine,
    /// The desktop would not give them up.
    Refused,
}

/// Keys on their way from the event loop to the machine's window. One for
/// the program, shared by its windows through their egui context.
#[derive(Clone, Default)]
pub struct HostKeys(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// Keys pressed (true) and released since a window last took them.
    keys: Vec<(Key, bool)>,
    captured: bool,
    shortcuts: Shortcuts,
    /// Woken for keys egui is not shown.
    ctx: Option<egui::Context>,
}

impl HostKeys {
    /// Make these the keys the windows of `ctx` take.
    pub fn install(&self, ctx: &egui::Context) {
        self.0.lock().ctx = Some(ctx.clone());
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, self.clone()));
    }

    /// Whether a key just pressed is for the machine alone, which then
    /// gets a frame to take it in.
    fn only_the_machine(&self) -> bool {
        let state = self.0.lock();
        if let Some(ctx) = state.ctx.as_ref().filter(|_| state.captured) {
            ctx.request_repaint();
        }
        state.captured
    }

    /// The program's keys: the same ones for every window of `ctx`.
    pub fn of(ctx: &egui::Context) -> HostKeys {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<HostKeys>(egui::Id::NULL).clone())
    }

    pub fn push(&self, key: Key, down: bool) {
        self.0.lock().keys.push((key, down));
    }

    /// The keys since the last call, in order.
    pub fn take(&self) -> Vec<(Key, bool)> {
        std::mem::take(&mut self.0.lock().keys)
    }

    /// The end of a frame: whether a machine has the keyboard to itself.
    /// Keys no machine's window took were for another window.
    pub fn end_frame(&self, captured: bool) {
        let mut state = self.0.lock();
        state.keys.clear();
        state.captured = captured;
    }

    pub fn shortcuts(&self) -> Shortcuts {
        self.0.lock().shortcuts
    }
}

/// eframe's application, with the keyboard read on its way in.
pub struct Keyboard<'a> {
    app: EframeWinitApplication<'a>,
    keys: HostKeys,
    focused: Option<WindowId>,
    grab: Option<Grab>,
}

impl<'a> Keyboard<'a> {
    pub fn new(app: EframeWinitApplication<'a>, keys: HostKeys) -> Keyboard<'a> {
        Keyboard { app, keys, focused: None, grab: None }
    }

    /// Grab or let go of the desktop's shortcuts, as the machines want.
    fn update_grab(&mut self, event_loop: &ActiveEventLoop) {
        let mut state = self.keys.0.lock();
        let window = self.focused.filter(|_| state.captured);
        match (window, state.shortcuts) {
            (Some(window), Shortcuts::Desktop) => {
                self.grab = Grab::new(event_loop, window);
                state.shortcuts = if self.grab.is_some() { Shortcuts::Machine } else { Shortcuts::Refused };
            }
            (None, Shortcuts::Machine | Shortcuts::Refused) => {
                self.grab = None;
                state.shortcuts = Shortcuts::Desktop;
            }
            (Some(_), Shortcuts::Machine | Shortcuts::Refused) | (None, Shortcuts::Desktop) => {}
        }
    }
}

impl ApplicationHandler<eframe::UserEvent> for Keyboard<'_> {
    fn window_event(&mut self, event_loop: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::Focused(true) => self.focused = Some(window),
            WindowEvent::Focused(false) | WindowEvent::Destroyed if self.focused == Some(window) => {
                self.focused = None;
                // Now, not when the loop is next idle: the desktop may be
                // showing something of its own that wants the keyboard.
                self.update_grab(event_loop);
            }
            // The presses made up on gaining the focus are for keys held
            // down for another window.
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let down = event.state == ElementState::Pressed;
                if down && *is_synthetic {
                    return;
                }
                if let Some(key) = key(event.physical_key).filter(|_| !event.repeat) {
                    self.keys.push(key, down);
                }
                if down && self.keys.only_the_machine() {
                    return;
                }
            }
            _ => {}
        }
        self.app.window_event(event_loop, window, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.update_grab(event_loop);
        self.app.about_to_wait(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.grab = None;
        self.app.exiting(event_loop);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.app.resumed(event_loop);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.app.new_events(event_loop, cause);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: eframe::UserEvent) {
        self.app.user_event(event_loop, event);
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        self.app.device_event(event_loop, device, event);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.app.suspended(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.app.memory_warning(event_loop);
    }
}

/// The key at a place on the host keyboard, whatever its layout prints on
/// it. The numeric keypad's are the main digits.
fn key(physical: PhysicalKey) -> Option<Key> {
    use KeyCode as C;
    let PhysicalKey::Code(code) = physical else { return None };
    Some(match code {
        C::KeyA => Key::A, C::KeyB => Key::B, C::KeyC => Key::C, C::KeyD => Key::D, C::KeyE => Key::E, C::KeyF => Key::F,
        C::KeyG => Key::G, C::KeyH => Key::H, C::KeyI => Key::I, C::KeyJ => Key::J, C::KeyK => Key::K, C::KeyL => Key::L,
        C::KeyM => Key::M, C::KeyN => Key::N, C::KeyO => Key::O, C::KeyP => Key::P, C::KeyQ => Key::Q, C::KeyR => Key::R,
        C::KeyS => Key::S, C::KeyT => Key::T, C::KeyU => Key::U, C::KeyV => Key::V, C::KeyW => Key::W, C::KeyX => Key::X,
        C::KeyY => Key::Y, C::KeyZ => Key::Z,
        C::Digit0 | C::Numpad0 => Key::Num0, C::Digit1 | C::Numpad1 => Key::Num1, C::Digit2 | C::Numpad2 => Key::Num2, C::Digit3 | C::Numpad3 => Key::Num3, C::Digit4 | C::Numpad4 => Key::Num4,
        C::Digit5 | C::Numpad5 => Key::Num5, C::Digit6 | C::Numpad6 => Key::Num6, C::Digit7 | C::Numpad7 => Key::Num7, C::Digit8 | C::Numpad8 => Key::Num8, C::Digit9 | C::Numpad9 => Key::Num9,
        C::Minus | C::NumpadSubtract => Key::Minus, C::Equal | C::NumpadAdd => Key::Equals, C::BracketLeft => Key::LBracket, C::BracketRight => Key::RBracket,
        C::Semicolon => Key::Semicolon, C::Quote => Key::Quote, C::Backquote => Key::Backquote, C::Backslash => Key::Backslash,
        C::Comma => Key::Comma, C::Period | C::NumpadDecimal => Key::Period, C::Slash | C::NumpadDivide => Key::Slash, C::Space => Key::Space,
        C::Enter | C::NumpadEnter => Key::Return, C::Backspace => Key::Backspace, C::Tab => Key::Tab, C::Escape => Key::Escape,
        C::CapsLock => Key::CapsLock,
        C::ShiftLeft => Key::LShift, C::ShiftRight => Key::RShift, C::ControlLeft => Key::LCtrl, C::ControlRight => Key::RCtrl,
        C::AltLeft => Key::LAlt, C::AltRight => Key::RAlt, C::SuperLeft => Key::LMeta, C::SuperRight => Key::RMeta,
        C::F1 => Key::F1, C::F2 => Key::F2, C::F3 => Key::F3, C::F4 => Key::F4, C::F5 => Key::F5, C::F6 => Key::F6,
        C::F7 => Key::F7, C::F8 => Key::F8, C::F9 => Key::F9, C::F10 => Key::F10, C::F11 => Key::F11, C::F12 => Key::F12,
        C::ArrowUp => Key::Up, C::ArrowDown => Key::Down, C::ArrowLeft => Key::Left, C::ArrowRight => Key::Right,
        C::Home => Key::Home, C::End => Key::End, C::PageUp => Key::PageUp, C::PageDown => Key::PageDown,
        C::Insert => Key::Insert, C::Delete => Key::Delete,
        C::PrintScreen => Key::PrintScreen, C::ScrollLock => Key::ScrollLock, C::Pause => Key::Pause,
        C::NumLock => Key::NumLock,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_for_another_window_do_not_reach_a_machine_later() {
        let ctx = egui::Context::default();
        HostKeys::of(&ctx).push(Key::A, true);
        HostKeys::of(&ctx).end_frame(false);
        assert!(HostKeys::of(&ctx).take().is_empty());
    }
}
