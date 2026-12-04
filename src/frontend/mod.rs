//! Front ends: a window (minifb) and a line-oriented control console that
//! works with or without a window.

pub mod console;
#[cfg(feature = "gui")]
pub mod window;
