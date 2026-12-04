//! Help ▸ Keyboard: a picture of the host keyboard with each key labelled
//! with what it is on the emulated keyboard.

use crate::machine::Model;
use crate::input::Key;
use eframe::egui;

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
            k(ctrl, 1.25, LCtrl), k(meta, 1.25, LMeta), k(alt, 1.25, LAlt), k("", 6.25, Space),
            k(ralt, 1.25, RAlt), k(rmeta, 1.25, RMeta), gap(1.25), k(ctrl, 1.25, RCtrl), gap(0.25),
            k("Left", 1.0, Left), k("Down", 1.0, Down), k("Right", 1.0, Right),
        ],
    ]
}

/// Draw the keyboard window for `model`.
pub fn window(ctx: &egui::Context, open: &mut bool, model: Model) {
    let title = match model {
        Model::Dandelion => "Keyboard (8010)",
        _ => "Keyboard (6085 / 1186)",
    };
    egui::Window::new(title).open(open).collapsible(false).resizable(false).show(ctx, |ui| {
        ui.label(match model {
            Model::Dandelion => "Each host key is labelled with the 8010 key it presses.",
            _ => "Each host key is labelled with the 6085 key it presses; the 1186's own label follows in brackets where it differs.",
        });
        ui.label(if cfg!(target_os = "macos") {
            "Control+command presses AGAIN.  Command+option lets go of a captured mouse."
        } else {
            "Ctrl+Win presses AGAIN.  Ctrl+Alt lets go of a captured mouse."
        });
        ui.add_space(6.0);
        draw(ui, model);
    });
}

fn draw(ui: &mut egui::Ui, model: Model) {
    let unit = 54.0;
    let height = 46.0;
    let pad = 3.0;
    let layout = rows(cfg!(target_os = "macos"));
    let width = layout.iter().map(|r| r.iter().map(|k| k.width).sum::<f32>()).fold(0.0, f32::max) * unit;
    let total = egui::vec2(width, layout.len() as f32 * height + 10.0);
    let (rect, _) = ui.allocate_exact_size(total, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let v = ui.visuals();
    let mapped_fill = v.widgets.inactive.bg_fill;
    let unmapped_fill = v.extreme_bg_color;
    let stroke = v.widgets.noninteractive.bg_stroke;
    let legend_color = v.weak_text_color();
    let name_color = v.strong_text_color();
    let small = egui::FontId::proportional(9.5);
    let name_font = egui::FontId::proportional(10.5);
    for (r, row) in layout.iter().enumerate() {
        // Space between the function-key row and the rest.
        let y = rect.top() + r as f32 * height + if r > 0 { 10.0 } else { 0.0 };
        let mut x = rect.left();
        for hk in row {
            let w = hk.width * unit;
            if let Some(key) = hk.key {
                let kr = egui::Rect::from_min_size(egui::pos2(x + pad / 2.0, y + pad / 2.0), egui::vec2(w - pad, height - pad));
                let label = crate::machine::key_label(model, key);
                painter.rect(kr, 4.0, if label.is_some() { mapped_fill } else { unmapped_fill }, stroke, egui::StrokeKind::Inside);
                painter.text(kr.left_top() + egui::vec2(4.0, 3.0), egui::Align2::LEFT_TOP, hk.legend, small.clone(), legend_color);
                let name = match label {
                    Some("") => "",
                    Some(n) => n,
                    None => "—",
                };
                if !name.is_empty() {
                    painter.text(kr.center() + egui::vec2(0.0, 5.0), egui::Align2::CENTER_CENTER, name, name_font.clone(), name_color);
                }
            }
            x += w;
        }
    }
}
