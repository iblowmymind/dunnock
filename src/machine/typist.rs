//! Scripted keyboard and mouse input: the control console's `type`,
//! `key`, `click`; the command line's `--type-text`; the debugging control
//! session.  All of them queue here, and whoever runs the machine feeds
//! the queue between slices.

use super::Machine;
use crate::input::{Key, MouseButton};
use std::collections::VecDeque;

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
pub enum Input {
    Key(Key, bool),
    /// A raw code of the emulated keyboard, for keys with no host equivalent.
    Raw(u8, bool),
    Button(MouseButton, bool),
    Move(i32, i32),
}

impl Input {
    /// How long the machine runs after this before the next input.
    fn wait_ns(self) -> u64 {
        match self {
            Input::Key(_, true) | Input::Raw(_, true) => KEY_HOLD_NS,
            Input::Key(_, false) | Input::Raw(_, false) => KEY_GAP_NS,
            Input::Button(_, true) => CLICK_NS,
            Input::Button(_, false) => BUTTON_GAP_NS,
            Input::Move(..) => MOUSE_STEP_NS,
        }
    }
}

/// Scripted input waiting its turn.  `feed` does one step when the
/// machine's own time has reached it, so input advances only as the machine
/// runs (a paused machine gets none) and nothing here ever runs it.
#[derive(Default)]
pub struct Typist {
    steps: VecDeque<Input>,
    next_at: u64,
}

impl Typist {
    pub fn push(&mut self, input: Input) {
        self.steps.push_back(input);
    }

    pub fn extend(&mut self, inputs: impl IntoIterator<Item = Input>) {
        self.steps.extend(inputs);
    }

    /// Press and release `key`, holding `modifier` (Shift, Ctrl) if given.
    pub fn stroke(&mut self, key: Key, modifier: Option<Key>) {
        let held = |down| modifier.map(|m| Input::Key(m, down));
        self.steps.extend(held(true).into_iter().chain([Input::Key(key, true), Input::Key(key, false)]).chain(held(false)));
    }

    /// Type `text` on a US keyboard (a line end is Return); characters
    /// the keyboard does not have are left out.
    pub fn text(&mut self, text: &str) {
        for (key, shift) in text.chars().filter_map(Key::from_char) {
            self.stroke(key, shift.then_some(Key::LShift));
        }
    }

    /// Move the mouse in small steps, as a real one reports.
    pub fn mouse(&mut self, dx: i32, dy: i32) {
        let n = (dx.abs().max(dy.abs()) / 8).max(1);
        self.steps.extend((0..n).map(|i| Input::Move(dx * (i + 1) / n - dx * i / n, dy * (i + 1) / n - dy * i / n)));
    }

    pub fn len(&self) -> usize {
        self.steps.len()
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
        let Some(input) = self.steps.pop_front() else { return };
        match input {
            Input::Key(k, down) => m.key(k, down),
            Input::Raw(code, down) => m.raw_key(code, down),
            Input::Button(b, down) => m.mouse_button(b, down),
            Input::Move(dx, dy) => m.mouse_move(dx, dy),
        }
        self.next_at = now + input.wait_ns();
    }
}
