//! The terminal window on a serial port set to `console`, or on a
//! Drongo Services Executive.

use crate::frontend::{menu, terminal};
use crate::host::serial::ConsolePipe;
use eframe::egui;
use std::sync::Arc;

/// A terminal window on a serial port set to `console`.
pub(crate) struct ConsoleWindow {
    pub port: &'static str,
    pipe: Arc<ConsolePipe>,
    terminal: terminal::Terminal,
    view: terminal::View,
    pub open: bool,
}

impl ConsoleWindow {
    pub fn new(port: &'static str, pipe: Arc<ConsolePipe>) -> Self {
        ConsoleWindow { port, pipe, terminal: terminal::Terminal::default(), view: terminal::View::new(), open: true }
    }

    /// Show what the guest sent since the last frame.
    pub fn pump(&mut self) -> bool {
        let out = self.pipe.take_output();
        if out.is_empty() {
            return false;
        }
        // The guests' terminals are 7-bit; drop parity and NULs.
        let text: Vec<u8> = out.iter().map(|b| b & 0x7f).filter(|&b| b != 0).collect();
        self.terminal.feed(&text);
        true
    }

    /// What a key sends, in the modes the guest last set (cursor keys,
    /// bracketed paste).
    fn bytes_for(&self, input: &terminal::Input) -> Vec<u8> {
        let screen = self.terminal.parser.screen();
        input.serial_bytes(screen.application_cursor(), screen.bracketed_paste())
    }

    /// Whether this window is on `pipe` (the port was not plugged in again).
    pub fn same_pipe(&self, pipe: &Arc<ConsolePipe>) -> bool {
        Arc::ptr_eq(&self.pipe, pipe)
    }

    /// The window's viewport, for machine `id`.
    fn viewport(&self, id: &str) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("console", id, self.port))
    }

    /// Open the window, or bring it forward if it is open, with the
    /// keyboard on the terminal (the View menu's item for this port).
    pub fn bring_forward(&mut self, ctx: &egui::Context, id: &str) {
        if self.open {
            ctx.send_viewport_cmd_to(self.viewport(id), egui::ViewportCommand::Focus);
        }
        self.open = true;
        self.view.request_focus();
    }

    pub fn window(&mut self, ctx: &egui::Context, machine: &str, id: &str) {
        let vid = self.viewport(id);
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("{machine} – {} console", self.port))
            .with_inner_size([660., 420.])
            .with_min_inner_size([240., 120.]);
        ctx.show_viewport_immediate(vid, builder, |root, _| {
            let ctx = root.ctx().clone();
            if ctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
                return;
            }
            menu::edit_events(&ctx);
            menu::edit_window_bar(root);
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::from_rgb(15, 17, 20))).show(root, |ui| {
                for input in self.view.show(ui, &mut self.terminal) {
                    self.pipe.type_bytes(&self.bytes_for(&input));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window sent every key as if the guest had asked for nothing:
    /// arrow keys in cursor mode whatever mode the guest had set.
    #[test]
    fn keys_follow_the_modes_the_guest_set() {
        let mut window = ConsoleWindow::new("port", Arc::new(ConsolePipe::default()));
        let up = |window: &ConsoleWindow| window.bytes_for(&terminal::Input::Up);
        assert_eq!(up(&window), b"\x1b[A");
        // DECCKM on: application cursor keys.
        window.terminal.feed(b"\x1b[?1h");
        assert_eq!(up(&window), b"\x1bOA");
    }
}
