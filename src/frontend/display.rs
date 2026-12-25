//! How a machine's picture fits its window: the View menu's zoom steps,
//! the window's size for a scale, the picture's rectangle and filter, and
//! `WindowSizing`, which keeps a fixed-scale window at its size.

use super::slider::{self, Notch};
use crate::config::DisplaySettings;
use eframe::egui::{self, Rect, TextureOptions, Vec2, ViewportCommand};

const MIN_SIZE: Vec2 = egui::vec2(160.0, 120.0);
const ZOOM_STEPS: [f32; 7] = [0.5, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
pub const STATUS_HEIGHT: f32 = 24.0;

/// The window's scale on its slider: 0.5× to 5×, in steps of 0.05, with a
/// notch at every half.
pub(super) fn scale_slider(ui: &mut egui::Ui, scale: &mut f32) {
    const LOW: f32 = 0.5;
    const HIGH: f32 = 5.;
    let notches: Vec<_> = (1..=10u8)
        .map(|n| Notch {
            at: f32::from(n - 1) / 9.,
            label: (n == 1 || n % 2 == 0).then(|| format!("{}×", f32::from(n) / 2.)),
        })
        .collect();
    let mut at = (*scale - LOW) / (HIGH - LOW);
    if slider::notched(ui, &mut at, &notches).changed() {
        *scale = ((LOW + at * (HIGH - LOW)) * 20.).round() / 20.;
    }
    let parse = |text: &str| {
        let number: f32 = text.trim().trim_end_matches(['×', 'x', 'X']).trim_end().parse().ok()?;
        number.is_finite().then(|| number.clamp(LOW, HIGH))
    };
    if let Some(typed) = slider::value_field(ui, "scale", format!("{scale:.2}×"), parse) {
        *scale = typed;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    Actual,
    In,
    Out,
}

impl DisplaySettings {
    pub(super) fn zoom(&mut self, direction: Zoom) {
        if self.free_stretch {
            return;
        }
        self.scale = match direction {
            Zoom::Actual => 1.0,
            Zoom::In => ZOOM_STEPS
                .into_iter()
                .find(|&s| s > self.scale + 0.01)
                .unwrap_or(self.scale),
            Zoom::Out => ZOOM_STEPS
                .into_iter()
                .rev()
                .find(|&s| s < self.scale - 0.01)
                .unwrap_or(self.scale),
        };
    }

    pub(super) fn window_size(self, raster: Vec2, dpi: f32, menu: f32) -> Vec2 {
        let scale = if self.free_stretch { 1.0 } else { self.scale };
        let status = if self.status_bar { STATUS_HEIGHT } else { 0.0 };
        (raster * scale).round() / dpi + egui::vec2(0.0, menu + status)
    }

    /// Fit in device pixels. A half-pixel origin blurs even an integer zoom.
    pub(super) fn picture(
        self,
        available: Rect,
        raster: Vec2,
        dpi: f32,
        expanded: bool,
    ) -> (Rect, TextureOptions) {
        let area = available.size() * dpi;
        let size = if self.free_stretch || expanded {
            if self.preserve_aspect_ratio {
                raster * (area.x / raster.x).min(area.y / raster.y)
            } else {
                area
            }
        } else {
            raster * self.scale
        };
        let size = size.round();
        let origin = (available.center() * dpi - size * 0.5).round();
        let integer = size.x % raster.x == 0.0 && size.y % raster.y == 0.0;
        let options = if self.linear && !integer {
            TextureOptions::LINEAR
        } else {
            TextureOptions::NEAREST
        };
        (Rect::from_min_size(origin / dpi, size / dpi), options)
    }
}

#[derive(Default)]
pub(super) struct WindowSizing {
    opening: Option<Vec2>,
    fixed: Option<Vec2>,
}

impl WindowSizing {
    pub(super) fn expanded(&self, view: &egui::ViewportInfo) -> bool {
        if view.fullscreen == Some(true) {
            return true;
        }
        if let Some(inner) = view.inner_rect {
            // X11 can miss fullscreen changes initiated by the window manager.
            if cfg!(target_os = "linux")
                && view
                    .monitor_size
                    .is_some_and(|size| (size - inner.size()).abs().max_elem() <= 1.)
            {
                return true;
            }
            // AppKit may consider a window at its maximum allowed size zoomed.
            if cfg!(target_os = "macos")
                && self
                    .fixed
                    .is_some_and(|size| (size - inner.size()).abs().max_elem() <= 1.)
            {
                return false;
            }
        }
        view.maximized == Some(true)
    }

    pub fn builder(&mut self, size: Vec2, free: bool) -> egui::ViewportBuilder {
        // Changing the builder after creation implicitly resizes the window,
        // including while it is in a native fullscreen transition.
        let mut builder = egui::ViewportBuilder::default();
        if free && self.opening.is_none() {
            builder = builder.with_min_inner_size(MIN_SIZE);
        }
        builder.with_inner_size(*self.opening.get_or_insert(size))
    }

    pub fn resize(&mut self, ctx: &egui::Context, size: Vec2, free: bool, expanded: bool) {
        use ViewportCommand::{InnerSize, MaxInnerSize, MinInnerSize, Resizable};
        if expanded || ctx.input(|i| i.viewport().minimized == Some(true)) {
            return;
        }
        if free {
            if self.fixed.take().is_some() {
                ctx.send_viewport_cmd(Resizable(true));
                ctx.send_viewport_cmd(MaxInnerSize(Vec2::INFINITY));
                ctx.send_viewport_cmd(MinInnerSize(MIN_SIZE));
            }
        } else if self.fixed != Some(size) {
            // Keep the macOS green button available for native fullscreen.
            if self.fixed.is_none() && !cfg!(target_os = "macos") {
                ctx.send_viewport_cmd(Resizable(false));
            }
            ctx.send_viewport_cmd(MaxInnerSize(Vec2::INFINITY));
            ctx.send_viewport_cmd(MinInnerSize(size));
            ctx.send_viewport_cmd(MaxInnerSize(size));
            ctx.send_viewport_cmd(InnerSize(size));
            self.fixed = Some(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_the_scale_settles_on_a_half_and_moves_freely_between() {
        for (from_two, wanted) in [(0., 2.), (3., 2.), (-3., 2.), (12., 2.15)] {
            let mut scale = 1.;
            // 2× is a third of the way along.
            slider::tests::drag(&egui::Context::default(), 1. / 3., from_two, |ui| scale_slider(ui, &mut scale));
            assert_eq!(scale, wanted, "{from_two} points from 2×");
        }
    }

    #[test]
    fn view_zoom_steps_reset_and_yield_to_free_stretch() {
        let mut display = DisplaySettings::default();
        for expected in [1.25, 1.5, 2., 3., 4., 4.] {
            display.zoom(Zoom::In);
            assert_eq!(display.scale, expected);
        }
        display.free_stretch = true;
        display.zoom(Zoom::Actual);
        assert_eq!(display.scale, 4.);
        display.free_stretch = false;
        display.zoom(Zoom::Actual);
        assert_eq!(display.scale, 1.);
        display.zoom(Zoom::Out);
        assert_eq!(display.scale, 0.5);
    }
}
