//! The second monitor of a machine with a colour display controller
//! (`Machine::colour_framebuffer`): its own window beside the machine's,
//! open from the start; closing it only hides it (View > Colour Monitor).

use crate::video::Framebuffer;
use eframe::egui;

pub(super) struct ColourMonitor {
    texture: Option<egui::TextureHandle>,
    /// The frame count last copied.
    frames: u64,
    pub open: bool,
}

impl Default for ColourMonitor {
    fn default() -> ColourMonitor {
        ColourMonitor { texture: None, frames: 0, open: true }
    }
}

impl ColourMonitor {
    /// The machine has a colour monitor.
    pub fn fitted(&self) -> bool {
        self.texture.is_some()
    }

    /// Copy a new picture, if there is one.
    pub fn capture(&mut self, ctx: &egui::Context, fb: Option<&Framebuffer>, id: &str) {
        let Some(fb) = fb else {
            self.texture = None;
            return;
        };
        if self.texture.is_some() && fb.frames == self.frames {
            return;
        }
        self.frames = fb.frames;
        let pixels = fb.pixels.iter().map(|&px| egui::Color32::from_rgb((px >> 16) as u8, (px >> 8) as u8, px as u8)).collect();
        let img = egui::ColorImage::new([fb.width, fb.height], pixels);
        match &mut self.texture {
            Some(t) => t.set(img, egui::TextureOptions::LINEAR),
            None => self.texture = Some(ctx.load_texture(format!("colour-{id}"), img, egui::TextureOptions::LINEAR)),
        }
    }

    /// Draw the window, if it is open.
    pub fn ui(&mut self, ctx: &egui::Context, name: &str, id: &str) {
        let Some(tex) = self.texture.clone() else { return };
        if !self.open {
            return;
        }
        let vid = egui::ViewportId::from_hash_of(("colour", id));
        let builder = egui::ViewportBuilder::default().with_title(format!("{name} colour monitor – Dunnock")).with_inner_size(tex.size_vec2());
        ctx.show_viewport_immediate(vid, builder, |root, _| {
            if root.ctx().input(|i| i.viewport().close_requested()) {
                root.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.open = false;
                return;
            }
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(root, |ui| {
                let area = ui.max_rect();
                let size = tex.size_vec2();
                let scale = (area.width() / size.x).min(area.height() / size.y);
                let rect = egui::Rect::from_center_size(area.center(), size * scale);
                ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
            });
        });
    }
}
