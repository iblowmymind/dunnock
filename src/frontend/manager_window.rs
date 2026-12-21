//! The Drongo Manager, bundled: a window of Dunnock's own, connected to
//! the in-process Drongo server of a prefix (or to its setup API, where
//! the Manager runs genesis).  Connecting opens databases and listens,
//! so it happens on a thread of its own; the window says so meanwhile.

use crate::localnet::run::{self, Management, Pending};
use eframe::egui;
use std::path::PathBuf;

/// What the window holds: the connection being made, then the Manager.
enum State {
    Connecting(Pending<Management>),
    Ready(Box<drongo_manager::ui::App>),
}

pub struct ManagerWindow {
    pub prefix: PathBuf,
    state: State,
    pub open: bool,
}

impl ManagerWindow {
    pub fn new(prefix: PathBuf) -> ManagerWindow {
        let p = prefix.clone();
        let state = State::Connecting(Pending::spawn(move |_| run::management(&p)));
        ManagerWindow { prefix, state, open: true }
    }

    fn viewport(&self) -> egui::ViewportId {
        egui::ViewportId::from_hash_of(("drongo manager", &self.prefix))
    }

    pub fn bring_forward(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd_to(self.viewport(), egui::ViewportCommand::Focus);
    }

    pub fn window(&mut self, ctx: &egui::Context) {
        let builder = egui::ViewportBuilder::default()
            .with_title(format!("Drongo Manager – {}", self.prefix.display()))
            .with_inner_size([1180., 760.])
            .with_min_inner_size([900., 560.]);
        ctx.show_viewport_immediate(self.viewport(), builder, |root, _| {
            let ctx = root.ctx().clone();
            if ctx.input(|i| i.viewport().close_requested()) {
                self.open = false;
                return;
            }
            if let State::Connecting(pending) = &mut self.state {
                if let Some(m) = pending.get() {
                    let launch = drongo_manager::ui::Launch {
                        connect: Some(drongo_manager::saved::SavedServer { label: "This computer".into(), address: m.address.clone(), token: m.token.clone(), name: String::new() }),
                        settings: Some(crate::library::data_dir().join("drongo-manager.json")),
                    };
                    self.state = State::Ready(Box::new(drongo_manager::ui::App::embedded(&ctx, launch)));
                }
            }
            match &mut self.state {
                State::Ready(app) => app.show(root),
                State::Connecting(pending) => {
                    egui::CentralPanel::default().show(root, |ui| match pending.failure() {
                        Some(e) => super::widgets::warning(ui, &format!("Drongo could not start: {e}")),
                        None => {
                            ui.label("Starting Drongo…");
                            ctx.request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    });
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_manager_opens_on_the_prefixs_own_server() {
        let prefix = crate::localnet::run::test_prefix("manager-window");
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(true);
        let mut w = ManagerWindow::new(prefix.clone());
        let ready = (0..500).any(|_| {
            let mut output = ctx.run_ui(Default::default(), |ui| w.window(ui.ctx()));
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(10));
            matches!(w.state, State::Ready(_))
        });
        assert!(ready, "{:?}", match &w.state {
            State::Connecting(p) => p.failure().map(str::to_string),
            State::Ready(_) => None,
        });
        assert!(matches!(crate::localnet::run::status(&prefix), Some(crate::localnet::run::Started::Running(_))));
    }
}
