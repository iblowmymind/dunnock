//! A slider with labelled notches under its rail and a field beside it for
//! typing the value: the speed limit's and the window scale's.

use super::{style, widgets};
use eframe::egui;

/// How wide a slider is where there is room for it and its field.
const WIDTH: f32 = 340.;
const LEAST_WIDTH: f32 = 160.;
const FIELD_WIDTH: f32 = 72.;
/// How near the handle must come to a notch, in points, to settle on it:
/// close enough to land on it on purpose, not so wide that a value beside
/// it cannot be had.
const NOTCH_SNAP: f32 = 4.;
/// The handle's radius, and how far an arrow key moves it.
const HANDLE: f32 = 7.;
const KEY_STEP: f32 = 0.01;

/// A mark along a slider: where it is (0 at the left end, 1 at the right)
/// and its label under it, or none.
pub(super) struct Notch {
    pub at: f32,
    pub label: Option<String>,
}

/// A slider over positions 0..=1 with notches the handle settles on when
/// dragged within `NOTCH_SNAP` of one. The response says whether `position`
/// changed.
pub(super) fn notched(ui: &mut egui::Ui, position: &mut f32, notches: &[Notch]) -> egui::Response {
    const RAIL: f32 = 4.;
    const TICK: f32 = 4.;
    let font = egui::TextStyle::Small.resolve(ui.style());
    let label_height = ui.fonts_mut(|f| f.row_height(&font));
    let height = 2. * HANDLE + 2. + TICK + 2. + label_height;
    let room = ui.available_width() - FIELD_WIDTH - 2. * style::PAD - ui.spacing().item_spacing.x;
    let width = room.clamp(LEAST_WIDTH, WIDTH);
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click_and_drag());
    // The rail runs between the handle's centre at either end.
    let rail_y = rect.top() + HANDLE + 1.;
    let (left, right) = (rect.left() + HANDLE, rect.right() - HANDLE);
    let length = right - left;
    let mut at = *position;
    if let Some(pointer) = response.interact_pointer_pos().filter(|_| response.dragged() || response.clicked()) {
        response.request_focus();
        at = ((pointer.x - left) / length).clamp(0., 1.);
        let near = notches.iter().map(|n| n.at).filter(|n| (n - at).abs() * length <= NOTCH_SNAP);
        at = near.min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs())).unwrap_or(at);
    }
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
        let steps = ui.input(|i| i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        at = (at + steps * KEY_STEP).clamp(0., 1.);
    }
    if at != *position {
        *position = at;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(*position), ""));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let visuals = ui.visuals();
    let painter = ui.painter();
    let x = |at: f32| left + at.clamp(0., 1.) * length;
    let rail = egui::Rect::from_min_max(egui::pos2(left, rail_y - RAIL / 2.), egui::pos2(right, rail_y + RAIL / 2.));
    painter.rect_filled(rail, RAIL / 2., visuals.widgets.inactive.bg_fill);
    let fill = if ui.is_enabled() { visuals.selection.bg_fill } else { visuals.widgets.noninteractive.bg_stroke.color };
    painter.rect_filled(rail.with_max_x(x(*position)), RAIL / 2., fill);
    let quiet = style::secondary(visuals);
    let tick_top = rail_y + HANDLE + 2.;
    for notch in notches {
        painter.vline(x(notch.at), tick_top..=tick_top + TICK, (1., quiet));
        // The end labels stay inside the slider's width.
        let (label_x, align) = if notch.at <= 0. {
            (rect.left(), egui::Align2::LEFT_TOP)
        } else if notch.at >= 1. {
            (rect.right(), egui::Align2::RIGHT_TOP)
        } else {
            (x(notch.at), egui::Align2::CENTER_TOP)
        };
        if let Some(label) = &notch.label {
            painter.text(egui::pos2(label_x, tick_top + TICK + 2.), align, label, font.clone(), quiet);
        }
    }
    let state = ui.style().interact(&response);
    painter.circle(egui::pos2(x(*position), rail_y), HANDLE, state.bg_fill, state.fg_stroke);
    response
}

/// The field beside a slider: shows `shown`, and gives what `parse` makes
/// of the text, if anything, when it is left or Return is pressed.
pub(super) fn value_field<T>(ui: &mut egui::Ui, id_salt: &str, shown: String, parse: impl Fn(&str) -> Option<T>) -> Option<T> {
    let id = ui.make_persistent_id(id_salt);
    let mut text = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or(shown);
    let response = ui.add(widgets::text_edit(&mut text).id(id.with("edit")).desired_width(FIELD_WIDTH));
    if response.has_focus() {
        // A press may be on OK, which is drawn, and so answered, before
        // the field knows it was left: the value is taken now.
        let taken = ui.input(|i| i.pointer.any_pressed()).then(|| parse(&text)).flatten();
        ui.data_mut(|d| d.insert_temp(id, text));
        return taken;
    }
    ui.data_mut(|d| d.remove::<String>(id));
    if response.lost_focus() { parse(&text) } else { None }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Run `ui` for one frame with `events`.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, ui: impl FnMut(&mut egui::Ui)) {
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, ui).textures_delta.clear();
    }

    fn button(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        let button = egui::PointerButton::Primary;
        vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }]
    }

    /// Drag the handle of the slider at the top left of `ui` to `beside`
    /// points from the position `at`.
    pub(in crate::frontend) fn drag(ctx: &egui::Context, at: f32, beside: f32, mut ui: impl FnMut(&mut egui::Ui)) {
        let mut origin = egui::Pos2::ZERO;
        frame(ctx, vec![], |root| {
            origin = root.cursor().min;
            ui(root);
        });
        let to = origin + egui::vec2(HANDLE + at * (WIDTH - 2. * HANDLE) + beside, HANDLE);
        for pressed in [true, true, false] {
            frame(ctx, button(to, pressed), &mut ui);
        }
    }

    #[test]
    fn a_slider_settles_on_a_notch_only_close_to_it() {
        let notches = [Notch { at: 0.5, label: Some("1×".into()) }];
        for (beside, wanted) in [(3., 0.5), (-3., 0.5), (6., 0.5 + 6. / (WIDTH - 2. * HANDLE))] {
            let mut position = 0.2;
            drag(&egui::Context::default(), 0.5, beside, |ui| drop(notched(ui, &mut position, &notches)));
            assert!((position - wanted).abs() < 1e-3, "{beside}: {position}");
        }
    }

    #[test]
    fn arrow_keys_move_a_slider_that_was_clicked() {
        let ctx = egui::Context::default();
        let mut position = 0.2;
        drag(&ctx, 0.5, 0., |ui| drop(notched(ui, &mut position, &[])));
        let key = egui::Event::Key { key: egui::Key::ArrowLeft, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, vec![key], |ui| drop(notched(ui, &mut position, &[])));
        assert!((position - (0.5 - KEY_STEP)).abs() < 1e-3, "{position}");
    }

    /// OK is drawn before the page: a value typed just before it is
    /// pressed must be in the form by the time it is released.
    #[test]
    fn a_typed_value_is_taken_when_the_pointer_is_pressed_elsewhere() {
        let ctx = egui::Context::default();
        let mut taken = None;
        let mut field = |events, focus: bool| {
            frame(&ctx, events, |ui| {
                if focus {
                    let id = ui.make_persistent_id("value").with("edit");
                    ui.memory_mut(|m| m.request_focus(id));
                }
                taken = value_field(ui, "value", String::new(), |t| t.parse::<u32>().ok());
            });
            taken
        };
        field(vec![], true);
        assert_eq!(field(vec![egui::Event::Text("150".into())], false), None, "still typing");
        assert_eq!(field(button(egui::pos2(500., 500.), true), false), Some(150));
    }
}
