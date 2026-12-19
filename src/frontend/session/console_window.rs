//! The terminal window on a serial port set to `console`.

use crate::frontend::{menu, terminal};
use crate::host::serial::ConsolePipe;
use eframe::egui;
use std::sync::Arc;

/// A terminal window on a serial port set to `console`.
pub(super) struct ConsoleWindow {
    pub port: &'static str,
    pipe: Arc<ConsolePipe>,
    terminal: terminal::Terminal,
    pub view: terminal::View,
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

    pub fn window(&mut self, ctx: &egui::Context, machine: &str, id: &str) {
        let vid = egui::ViewportId::from_hash_of(("console", id, self.port));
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
                    self.pipe.type_bytes(&input.serial_bytes(false, false));
                }
            });
        });
    }
}
