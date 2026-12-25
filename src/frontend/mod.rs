//! Front ends: a window (egui) and a line-oriented control console that
//! works with or without a window.

pub mod console;
#[cfg(feature = "gui")]
mod display;
#[cfg(feature = "gui")]
mod file_dialog;
#[cfg(feature = "gui")]
mod host_keys;
#[cfg(feature = "gui")]
pub mod keyboard;
#[cfg(feature = "gui")]
mod manager_window;
#[cfg(feature = "gui")]
mod menu;
#[cfg(feature = "gui")]
mod overview;
#[cfg(feature = "gui")]
pub mod printdlg;
#[cfg(feature = "gui")]
pub mod icons;
#[cfg(feature = "gui")]
pub mod session;
#[cfg(feature = "gui")]
pub mod settings;
#[cfg(feature = "gui")]
mod slider;
#[cfg(feature = "gui")]
pub mod style;
#[cfg(feature = "gui")]
pub mod terminal;
#[cfg(feature = "gui")]
pub mod widgets;
#[cfg(feature = "gui")]
pub mod window;
