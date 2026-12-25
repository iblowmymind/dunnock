//! Help ▸ Keyboard: the host keyboard with each key labelled with what it
//! is on the emulated machine, and that machine's own keyboard with each key
//! labelled with the host key that presses it.

mod guest;

use crate::input::Key;
use crate::machine::{self, Model};
use eframe::egui;
use guest::GuestKey;

/// One key of the host layout: its legend, size in key units and the key
/// it produces (None for keys Dunnock does not see).
struct HostKey {
    legend: &'static str,
    width: f32,
    height: f32,
    key: Option<Key>,
}

const fn k(legend: &'static str, width: f32, key: Key) -> HostKey {
    HostKey { legend, width, height: 1.0, key: Some(key) }
}
const fn tall(legend: &'static str, key: Key) -> HostKey {
    HostKey { legend, width: 1.0, height: 2.0, key: Some(key) }
}
const fn gap(width: f32) -> HostKey {
    HostKey { legend: "", width, height: 1.0, key: None }
}

/// A US (ANSI) layout with the numeric keypad. On a Mac the keys a MacBook
/// has only with fn are named so.
fn rows(mac: bool) -> Vec<Vec<HostKey>> {
    use Key::*;
    let (ctrl, alt, meta) = if mac { ("control", "option", "command") } else { ("Ctrl", "Alt", "Win") };
    let (ralt, rmeta) = if mac { ("option", "command") } else { ("Alt", "Win") };
    let (print, scroll, pause, insert, num) = if mac { ("F13", "F14", "F15", "help", "clear") } else { ("PrtSc", "ScrLk", "Pause", "Insert", "NumLk") };
    let (home, end, page_up, page_down) = if mac { ("fn ←", "fn →", "fn ↑", "fn ↓") } else { ("Home", "End", "PgUp", "PgDn") };
    let (backspace, delete) = if mac { ("delete", "fn delete") } else { ("Backspace", "Delete") };
    vec![
        vec![
            k("Esc", 1.0, Escape), gap(1.0),
            k("F1", 1.0, F1), k("F2", 1.0, F2), k("F3", 1.0, F3), k("F4", 1.0, F4), gap(0.5),
            k("F5", 1.0, F5), k("F6", 1.0, F6), k("F7", 1.0, F7), k("F8", 1.0, F8), gap(0.5),
            k("F9", 1.0, F9), k("F10", 1.0, F10), k("F11", 1.0, F11), k("F12", 1.0, F12), gap(0.25),
            k(print, 1.0, PrintScreen), k(scroll, 1.0, ScrollLock), k(pause, 1.0, Pause),
        ],
        vec![
            k("`", 1.0, Backquote), k("1", 1.0, Num1), k("2", 1.0, Num2), k("3", 1.0, Num3), k("4", 1.0, Num4),
            k("5", 1.0, Num5), k("6", 1.0, Num6), k("7", 1.0, Num7), k("8", 1.0, Num8), k("9", 1.0, Num9),
            k("0", 1.0, Num0), k("-", 1.0, Minus), k("=", 1.0, Equals), k(backspace, 2.0, Backspace), gap(0.25),
            k(insert, 1.0, Insert), k(home, 1.0, Home), k(page_up, 1.0, PageUp), gap(0.25),
            k(num, 1.0, NumLock), k("/", 1.0, KpDivide), k("*", 1.0, KpMultiply), k("-", 1.0, KpMinus),
        ],
        vec![
            k("Tab", 1.5, Tab), k("Q", 1.0, Q), k("W", 1.0, W), k("E", 1.0, E), k("R", 1.0, R), k("T", 1.0, T),
            k("Y", 1.0, Y), k("U", 1.0, U), k("I", 1.0, I), k("O", 1.0, O), k("P", 1.0, P),
            k("[", 1.0, LBracket), k("]", 1.0, RBracket), k("\\", 1.5, Backslash), gap(0.25),
            k(delete, 1.0, Delete), k(end, 1.0, End), k(page_down, 1.0, PageDown), gap(0.25),
            k("7", 1.0, Kp7), k("8", 1.0, Kp8), k("9", 1.0, Kp9), tall("+", KpPlus),
        ],
        vec![
            k("Caps Lock", 1.75, CapsLock), k("A", 1.0, A), k("S", 1.0, S), k("D", 1.0, D), k("F", 1.0, F),
            k("G", 1.0, G), k("H", 1.0, H), k("J", 1.0, J), k("K", 1.0, K), k("L", 1.0, L),
            k(";", 1.0, Semicolon), k("'", 1.0, Quote), k("Enter", 2.25, Return), gap(3.5),
            k("4", 1.0, Kp4), k("5", 1.0, Kp5), k("6", 1.0, Kp6),
        ],
        vec![
            k("Shift", 2.25, LShift), k("Z", 1.0, Z), k("X", 1.0, X), k("C", 1.0, C), k("V", 1.0, V),
            k("B", 1.0, B), k("N", 1.0, N), k("M", 1.0, M), k(",", 1.0, Comma), k(".", 1.0, Period),
            k("/", 1.0, Slash), k("Shift", 2.75, RShift), gap(1.25), k("Up", 1.0, Up), gap(1.25),
            k("1", 1.0, Kp1), k("2", 1.0, Kp2), k("3", 1.0, Kp3), tall("Enter", KpEnter),
        ],
        vec![
            k(ctrl, 1.25, LCtrl), k(meta, 1.25, LMeta), k(alt, 1.25, LAlt), k("Space", 6.25, Space),
            k(ralt, 1.25, RAlt), k(rmeta, 1.25, RMeta), gap(1.25), k(ctrl, 1.25, RCtrl), gap(0.25),
            k("Left", 1.0, Left), k("Down", 1.0, Down), k("Right", 1.0, Right), gap(0.25),
            k("0", 2.0, Kp0), k(".", 1.0, KpPeriod),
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

/// The name of `legend` pressed with Cmd.
fn with_command(legend: &str, mac: bool) -> String {
    if mac { format!("⌘{legend}") } else { format!("Win+{legend}") }
}

/// Whether `key` does on `model` only what the main keyboard's own does.
fn repeats_main(model: Model, key: Key) -> bool {
    let main = key.without_keypad();
    main != key && machine::key_id(model, main) == machine::key_id(model, key)
}

/// The host keyboard, each key named as it is on `model`, with the Cmd key
/// that stands for it where a laptop lacks it.
fn host_caps(model: Model, mac: bool) -> Vec<Cap> {
    let mut caps = Vec::new();
    let keys: Vec<HostKey> = rows(mac).into_iter().flatten().collect();
    let command = |key: Key| {
        keys.iter().find(|h| h.key.and_then(Key::with_command) == Some(key)).filter(|_| !repeats_main(model, key)).map(|h| with_command(h.legend, mac))
    };
    for (r, row) in rows(mac).into_iter().enumerate() {
        let y = r as f32 + if r > 0 { FUNCTION_GAP } else { 0.0 };
        let mut x = 0.0;
        for hk in row {
            if let Some(key) = hk.key {
                let label = machine::key_label(model, key);
                caps.push(Cap {
                    place: egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(hk.width, hk.height)),
                    small: match command(key).filter(|_| label.is_some()) {
                        Some(c) => format!("{}, {c}", hk.legend),
                        None => hk.legend.to_string(),
                    },
                    // A key printed the same on both needs no second name.
                    name: label.map(|l| if l == hk.legend { "" } else { l }).unwrap_or("—").replace("Keypad ", "Keypad\n"),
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
        let pressed_by = host_keys(&host, model, &g, mac);
        let small = pressed_by.as_ref().map_or("—".to_string(), |names| names.join(", "));
        Cap { place: g.place, small, name: g.legend.to_string(), live: pressed_by.is_some() }
    };
    Some(guest::keyboard(model)?.into_iter().map(cap).collect())
}

/// The names of the host keys that press `g` on `model`'s keyboard, those
/// with Cmd last, without the one printed the same; None if no key does.
fn host_keys(host: &[HostKey], model: Model, g: &GuestKey, mac: bool) -> Option<Vec<String>> {
    let presses = |key: Key| machine::key_id(model, key) == Some(g.id);
    let mut names = Vec::new();
    let mut pressed = false;
    let keys = || host.iter().filter_map(|hk| Some((hk.legend, hk.key?)));
    for (legend, key) in keys().filter(|&(_, key)| presses(key) && !repeats_main(model, key)) {
        pressed = true;
        let name = match key {
            Key::LAlt => format!("left {legend}"),
            Key::RAlt => format!("right {legend}"),
            Key::KpEnter => "Kp Enter".to_string(),
            _ => legend.to_string(),
        };
        if !legend.eq_ignore_ascii_case(g.legend) && !names.contains(&name) {
            names.push(name);
        }
    }
    for (legend, key) in keys() {
        if key.with_command().is_some_and(|k| presses(k) && !repeats_main(model, k)) {
            pressed = true;
            names.push(with_command(legend, mac));
        }
    }
    pressed.then_some(names)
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
    let painter = ui.painter();
    for cap in caps {
        let place = egui::Rect::from_min_max(origin + cap.place.min.to_vec2() * unit, origin + cap.place.max.to_vec2() * unit).shrink(1.5);
        let (fill, color) = if cap.live {
            (v.widgets.inactive.bg_fill, v.strong_text_color())
        } else {
            (v.extreme_bg_color, v.weak_text_color())
        };
        painter.rect(place, 4.0, fill, stroke, egui::StrokeKind::Inside);
        // Smaller where it would not fit the key.
        let text = |at: egui::Pos2, align: egui::Align2, text: &str, size: f32, color| {
            let layout = |size| painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
            let mut galley = layout(size);
            let room = place.width() - 6.0;
            if galley.size().x > room {
                galley = layout(size * room / galley.size().x);
            }
            painter.galley(align.anchor_size(at, galley.size()).min, galley, color);
        };
        text(place.left_top() + egui::vec2(3.0, 3.0), egui::Align2::LEFT_TOP, &cap.small, unit * 0.18, v.weak_text_color());
        text(place.center() + egui::vec2(0.0, unit * 0.1), egui::Align2::CENTER_CENTER, &cap.name, unit * 0.21, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys of a MacBook Pro's keyboard, with fn or not.
    fn macbook() -> Vec<Key> {
        use Key::*;
        let lacks = [PrintScreen, ScrollLock, Pause, Insert, NumLock];
        let keypad = |k: Key| k == KpMultiply || (k != KpEnter && k.without_keypad() != k);
        rows(true).into_iter().flatten().filter_map(|h| h.key).filter(|&k| !lacks.contains(&k) && !keypad(k)).collect()
    }

    /// Those, and what they stand for with Cmd held.
    fn on_a_macbook() -> Vec<Key> {
        let keys = macbook();
        keys.iter().filter_map(|k| k.with_command()).chain(keys.iter().copied()).collect()
    }

    #[test]
    fn every_key_of_every_machine_can_be_pressed_on_a_macbook() {
        let keys = on_a_macbook();
        for model in Model::ALL {
            for g in guest::keyboard(model).unwrap_or_default() {
                assert!(keys.iter().any(|&k| machine::key_id(model, k) == Some(g.id)), "{model:?} {:?}", g.legend);
            }
            // What a full keyboard presses, on the ViewBoards above all.
            for hk in rows(false).into_iter().flatten() {
                let Some(id) = hk.key.and_then(|k| machine::key_id(model, k)) else { continue };
                assert!(keys.iter().any(|&k| machine::key_id(model, k) == Some(id)), "{model:?} {}", hk.legend);
            }
        }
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
            for key in rows(false).into_iter().flatten().filter_map(|h| h.key) {
                let Some(id) = machine::key_id(model, key) else { continue };
                assert!(keys.iter().any(|g| g.id == id), "{model:?} {key:?}");
            }
        }
    }

    /// GVWin's layout (gvwin-port's key table), which XGV-PC's own table is.
    #[test]
    fn the_6085_the_8010_and_the_viewboards_have_the_same_layout() {
        use Key::*;
        // Host key, Level V name, 6085 station, 8010 code.
        let same = [
            (F1, "Center", 99, 0x1d), (F2, "Bold", 100, 0x1c), (F3, "Italic", 101, 0x1b), (F6, "Underline", 104, 0x1a),
            (F9, "Margins", 107, 0x24), (F10, "Font", 108, 0x33), (F11, "Special", 58, 0x32), (F12, "Props", 94, 0x17),
            (Up, "Open", 93, 0x37), (Down, "Undo", 86, 0x15), (Left, "Expand", 63, 0x30), (Right, "Next", 72, 0x22),
            (PageUp, "Copy", 89, 0x19), (PageDown, "Move", 92, 0x18), (Home, "Same", 91, 0x38), (End, "Find", 88, 0x39),
            (Insert, "Again", 87, 0x3a), (Escape, "Stop", 84, 0x35),
        ];
        let viewboard = Model::ALL.into_iter().find(|m| m.is_viewboard()).unwrap();
        for (key, name, station, code) in same {
            assert_eq!(machine::key_label(viewboard, key), Some(name));
            assert_eq!(machine::key_id(Model::Daybreak, key), Some(station), "{name}");
            assert_eq!(machine::key_id(Model::Dandelion, key), Some(code), "{name}");
        }
    }

    #[test]
    fn a_key_names_the_host_keys_that_press_it() {
        let small = |model, name: &str, mac| guest_caps(model, mac).unwrap().into_iter().filter(|c| c.name == name).map(|c| c.small).collect::<Vec<_>>();
        assert_eq!(small(Model::Daybreak, "META", false), ["left Alt"]);
        assert_eq!(small(Model::Daybreak, "7", false), ["", "Win+7"], "the main one and the keypad's");
        assert_eq!(small(Model::Daybreak, "AGAIN", true), ["help, ⌘A"]);
        assert_eq!(small(Model::Dandelion, "7", false), [""], "this keyboard has no keypad");
        assert_eq!(small(Model::Dandelion, "COPY", true), ["fn ↑"]);
    }
}
