//! Help ▸ Keyboard: the host keyboard with each key labelled with what it
//! is on the emulated machine, and that machine's own keyboard with each key
//! labelled with the host key that presses it.

mod guest;

use crate::input::Key;
use crate::machine::{self, Model};
use eframe::egui;
use guest::GuestKey;

/// One key of the host layout: its legend, width in key units and the key
/// it produces (None for keys Dunnock does not see).
struct HostKey {
    legend: &'static str,
    width: f32,
    key: Option<Key>,
}

const fn k(legend: &'static str, width: f32, key: Key) -> HostKey {
    HostKey { legend, width, key: Some(key) }
}
const fn gap(width: f32) -> HostKey {
    HostKey { legend: "", width, key: None }
}

/// A US (ANSI) layout without the numeric keypad (whose keys reach the
/// emulator as the main digits).
fn rows(mac: bool) -> Vec<Vec<HostKey>> {
    use Key::*;
    let (ctrl, alt, meta) = if mac { ("control", "option", "command") } else { ("Ctrl", "Alt", "Win") };
    let (ralt, rmeta) = if mac { ("option", "command") } else { ("Alt", "Win") };
    vec![
        vec![
            k("Esc", 1.0, Escape), gap(1.0),
            k("F1", 1.0, F1), k("F2", 1.0, F2), k("F3", 1.0, F3), k("F4", 1.0, F4), gap(0.5),
            k("F5", 1.0, F5), k("F6", 1.0, F6), k("F7", 1.0, F7), k("F8", 1.0, F8), gap(0.5),
            k("F9", 1.0, F9), k("F10", 1.0, F10), k("F11", 1.0, F11), k("F12", 1.0, F12), gap(0.25),
            k("PrtSc", 1.0, PrintScreen), k("ScrLk", 1.0, ScrollLock), k("Pause", 1.0, Pause),
        ],
        vec![
            k("`", 1.0, Backquote), k("1", 1.0, Num1), k("2", 1.0, Num2), k("3", 1.0, Num3), k("4", 1.0, Num4),
            k("5", 1.0, Num5), k("6", 1.0, Num6), k("7", 1.0, Num7), k("8", 1.0, Num8), k("9", 1.0, Num9),
            k("0", 1.0, Num0), k("-", 1.0, Minus), k("=", 1.0, Equals), k("Backspace", 2.0, Backspace), gap(0.25),
            k("Insert", 1.0, Insert), k("Home", 1.0, Home), k("PgUp", 1.0, PageUp),
        ],
        vec![
            k("Tab", 1.5, Tab), k("Q", 1.0, Q), k("W", 1.0, W), k("E", 1.0, E), k("R", 1.0, R), k("T", 1.0, T),
            k("Y", 1.0, Y), k("U", 1.0, U), k("I", 1.0, I), k("O", 1.0, O), k("P", 1.0, P),
            k("[", 1.0, LBracket), k("]", 1.0, RBracket), k("\\", 1.5, Backslash), gap(0.25),
            k("Delete", 1.0, Delete), k("End", 1.0, End), k("PgDn", 1.0, PageDown),
        ],
        vec![
            k("Caps Lock", 1.75, CapsLock), k("A", 1.0, A), k("S", 1.0, S), k("D", 1.0, D), k("F", 1.0, F),
            k("G", 1.0, G), k("H", 1.0, H), k("J", 1.0, J), k("K", 1.0, K), k("L", 1.0, L),
            k(";", 1.0, Semicolon), k("'", 1.0, Quote), k("Enter", 2.25, Return),
        ],
        vec![
            k("Shift", 2.25, LShift), k("Z", 1.0, Z), k("X", 1.0, X), k("C", 1.0, C), k("V", 1.0, V),
            k("B", 1.0, B), k("N", 1.0, N), k("M", 1.0, M), k(",", 1.0, Comma), k(".", 1.0, Period),
            k("/", 1.0, Slash), k("Shift", 2.75, RShift), gap(1.25), k("Up", 1.0, Up),
        ],
        vec![
            k(ctrl, 1.25, LCtrl), k(meta, 1.25, LMeta), k(alt, 1.25, LAlt), k("Space", 6.25, Space),
            k(ralt, 1.25, RAlt), k(rmeta, 1.25, RMeta), gap(1.25), k(ctrl, 1.25, RCtrl), gap(0.25),
            k("Left", 1.0, Left), k("Down", 1.0, Down), k("Right", 1.0, Right),
        ],
    ]
}

const TITLE: f32 = 24.0;
const GAP: f32 = 14.0;
/// The space between the function keys and the rest, in key units.
const FUNCTION_GAP: f32 = 0.25;

/// A key as drawn: its place in key units, the small text at its top and the
/// name in the middle, and whether it does anything.
struct Cap {
    place: egui::Rect,
    small: String,
    name: String,
    live: bool,
}

/// The host keyboard, each key named as it is on `model`.
fn host_caps(model: Model, mac: bool) -> Vec<Cap> {
    let mut caps = Vec::new();
    for (r, row) in rows(mac).into_iter().enumerate() {
        let y = r as f32 + if r > 0 { FUNCTION_GAP } else { 0.0 };
        let mut x = 0.0;
        for hk in row {
            if let Some(key) = hk.key {
                let label = machine::key_label(model, key);
                caps.push(Cap {
                    place: egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(hk.width, 1.0)),
                    small: hk.legend.to_string(),
                    // A key printed the same on both needs no second name.
                    name: label.map(|l| if l == hk.legend { "" } else { l }).unwrap_or("—").to_string(),
                    live: label.is_some(),
                });
            }
            x += hk.width;
        }
    }
    caps
}

/// The machine's own keyboard, each key with the host keys that press it.
fn guest_caps(model: Model, mac: bool) -> Option<Vec<Cap>> {
    let host: Vec<HostKey> = rows(mac).into_iter().flatten().collect();
    let cap = |g: GuestKey| {
        let pressed_by = host_keys(&host, model, g.id);
        let live = !pressed_by.is_empty();
        // A key printed the same on both needs no second name.
        let small = match pressed_by.join(", ") {
            _ if !live => "—".to_string(),
            same if same.eq_ignore_ascii_case(g.legend) => String::new(),
            other => other,
        };
        Cap { place: g.place, small, name: g.legend.to_string(), live }
    };
    Some(guest::keyboard(model)?.into_iter().map(cap).collect())
}

/// The names of the host keys that press key `id` of `model`'s keyboard.
fn host_keys(host: &[HostKey], model: Model, id: u16) -> Vec<String> {
    let mut names = Vec::new();
    for hk in host {
        let Some(key) = hk.key.filter(|&k| machine::key_id(model, k) == Some(id)) else { continue };
        let name = match key {
            Key::LAlt => format!("left {}", hk.legend),
            Key::RAlt => format!("right {}", hk.legend),
            _ => hk.legend.to_string(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The keys' extent in key units.
fn extent(caps: &[Cap]) -> egui::Vec2 {
    caps.iter().fold(egui::Vec2::ZERO, |v, c| v.max(c.place.max.to_vec2()))
}

/// Show the keyboard window of machine `id`, called `name`; false once it is
/// closed.
pub fn window(ctx: &egui::Context, id: &str, name: &str, model: Model) -> bool {
    let mac = cfg!(target_os = "macos");
    let mut pictures = vec![("This computer", host_caps(model, mac))];
    if let Some(caps) = guest_caps(model, mac) {
        pictures.push((model.label(), caps));
    }
    let units = pictures.iter().fold(egui::Vec2::ZERO, |v, (_, c)| {
        let e = extent(c);
        egui::vec2(v.x.max(e.x), v.y + e.y)
    });
    let text = pictures.len() as f32 * (TITLE + GAP) + GAP;
    let size = |unit: f32| egui::vec2(units.x * unit + 2.0 * GAP, units.y * unit + text);
    let builder = egui::ViewportBuilder::default()
        .with_title(format!("{name} – Keyboard"))
        .with_inner_size(size(50.0))
        .with_min_inner_size(size(34.0));
    ctx.show_viewport_immediate(viewport(id), builder, |root, _| {
        let open = !root.ctx().input(|i| i.viewport().close_requested());
        egui::CentralPanel::default().frame(egui::Frame::central_panel(root.style()).inner_margin(0.0)).show(root, |ui| {
            let room = ui.max_rect();
            let unit = ((room.width() - 2.0 * GAP) / units.x).min((room.height() - text) / units.y);
            let mut at = room.min + egui::vec2(GAP, GAP);
            for (title, caps) in &pictures {
                let color = ui.visuals().strong_text_color();
                ui.painter().text(at, egui::Align2::LEFT_TOP, title, egui::FontId::proportional(13.0), color);
                at.y += TITLE;
                draw(ui, caps, at, unit);
                at.y += extent(caps).y * unit + GAP;
            }
        });
        open
    })
}

/// The viewport of machine `id`'s keyboard window.
pub fn viewport(id: &str) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("keyboard", id))
}

fn draw(ui: &egui::Ui, caps: &[Cap], origin: egui::Pos2, unit: f32) {
    let v = ui.visuals();
    let stroke = v.widgets.noninteractive.bg_stroke;
    let small = egui::FontId::proportional(unit * 0.18);
    let name = egui::FontId::proportional(unit * 0.21);
    let painter = ui.painter();
    for cap in caps {
        let place = egui::Rect::from_min_max(origin + cap.place.min.to_vec2() * unit, origin + cap.place.max.to_vec2() * unit).shrink(1.5);
        let (fill, color) = if cap.live {
            (v.widgets.inactive.bg_fill, v.strong_text_color())
        } else {
            (v.extreme_bg_color, v.weak_text_color())
        };
        painter.rect(place, 4.0, fill, stroke, egui::StrokeKind::Inside);
        let painter = painter.with_clip_rect(place);
        painter.text(place.left_top() + egui::vec2(4.0, 3.0), egui::Align2::LEFT_TOP, &cap.small, small.clone(), v.weak_text_color());
        painter.text(place.center() + egui::vec2(0.0, unit * 0.1), egui::Align2::CENTER_CENTER, &cap.name, name.clone(), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of `model` that no host key presses, and the host keys that
    /// press one its picture does not show.
    fn unmatched(model: Model) -> (Vec<&'static str>, Vec<Key>) {
        let host: Vec<HostKey> = rows(false).into_iter().flatten().collect();
        let keys = guest::keyboard(model).unwrap();
        let unpressed = keys.iter().filter(|g| host_keys(&host, model, g.id).is_empty()).map(|g| g.legend).collect();
        let undrawn = host.iter().filter_map(|h| h.key).filter(|&k| machine::key_id(model, k).is_some_and(|id| keys.iter().all(|g| g.id != id))).collect();
        (unpressed, undrawn)
    }

    #[test]
    fn a_machines_picture_has_every_key_the_host_presses() {
        for model in Model::ALL {
            let Some(keys) = guest::keyboard(model) else {
                assert!(model.is_viewboard());
                continue;
            };
            for (i, k) in keys.iter().enumerate() {
                for other in &keys[..i] {
                    assert_ne!(k.id, other.id, "{model:?} {:?} and {:?}", k.legend, other.legend);
                    assert!(!k.place.shrink(0.01).intersects(other.place), "{model:?} {:?} covers {:?}", k.legend, other.legend);
                }
            }
            // T1 and T10 are codes the 8010 reads but its keyboard has no key for.
            let undrawn: &[Key] = if model == Model::Dandelion { &[Key::F4, Key::F5] } else { &[] };
            assert_eq!(unmatched(model).1, undrawn, "{model:?}");
        }
    }

    #[test]
    fn a_key_printed_as_on_the_host_is_pressed_by_that_key() {
        for model in Model::ALL {
            let Some(keys) = guest::keyboard(model) else { continue };
            for hk in rows(false).into_iter().flatten() {
                let Some(key) = hk.key.filter(|_| hk.legend.len() == 1) else { continue };
                let Some(g) = keys.iter().find(|g| g.legend == hk.legend) else { continue };
                // The 6085's own ` is not on the host's yet: that one is its ESC.
                if matches!(model, Model::Daybreak | Model::Duke) && key == Key::Backquote {
                    continue;
                }
                assert_eq!(machine::key_id(model, key), Some(g.id), "{model:?} {}", hk.legend);
            }
        }
    }

    #[test]
    fn a_key_no_host_key_presses_is_drawn_dimmed() {
        assert_eq!(unmatched(Model::Alto).0, Vec::<&str>::new());
        for model in [Model::Dandelion, Model::Daybreak, Model::Alto] {
            for cap in guest_caps(model, true).unwrap() {
                assert_eq!(cap.live, cap.small != "—", "{model:?} {:?}", cap.name);
            }
        }
        let caps = guest_caps(Model::Daybreak, false).unwrap();
        assert!(caps.iter().any(|c| c.name == "`" && !c.live));
        assert!(caps.iter().any(|c| c.name == "META" && c.small == "left Alt"));
    }
}
