//! Front ends: a window (egui) and a line-oriented control console that
//! works with or without a window.

pub mod console;
#[cfg(feature = "gui")]
pub mod keyboard;
#[cfg(all(feature = "gui", target_os = "macos"))]
mod macmenu;
#[cfg(feature = "gui")]
pub mod printdlg;
#[cfg(feature = "gui")]
pub mod window;
