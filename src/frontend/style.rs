//! The look every window shares: fonts, type sizes, spacing, corner radii
//! and the colours of the light and the dark theme. Set once on the
//! context, so each window and dialog inherits it.
//!
//! Spacing is on a 4-point grid: 4 within a control, 8 between controls,
//! 12 inside a panel or a group and between groups, 16 around a page.
//!
//! Type is egui's own face in one weight, so rank is carried by size and
//! tone: 11 small, 12.5 body, 15 section titles, 20 page titles; titles
//! and names in the strong colour, values in the text colour, labels and
//! notes in the secondary colour, disabled controls fainter still.
use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle,
    style::{WidgetVisuals, Widgets},
};

/// Space between a control and the next, and between a label and its control.
pub const GAP: f32 = 8.;
/// The margin inside panels, cards and dialogs.
pub const PAD: f32 = 12.;
/// The margin of a page, and the space between its sections.
pub const SECTION: f32 = 16.;
/// The margin of a page that scrolls: `SECTION`, less at the right what
/// the page itself leaves for its scroll bar (`widgets::page`).
pub const PAGE_MARGIN: Margin = Margin {
    left: SECTION as i8,
    right: SECTION as i8 - SCROLL_GUTTER as i8,
    top: SECTION as i8,
    bottom: SECTION as i8,
};
/// The space a scrolling page leaves at its right for the scroll bar.
pub const SCROLL_GUTTER: f32 = 12.;
/// Corner radius of buttons, fields and rows.
pub const RADIUS: u8 = 4;
/// Corner radius of a group's surface.
pub const GROUP_RADIUS: u8 = 6;
/// Corner radius of menus and dialogs.
pub const CARD_RADIUS: u8 = 8;
/// The size of a section's title, between body text and a page's title.
pub const TITLE: f32 = 15.;
/// The least height of anything that can be clicked.
pub const CONTROL: f32 = 24.;

/// The strong family: headings, names, the default button. The same
/// face as body text (`install`).
const STRONG: &str = "strong";
/// The face of the keyboard symbols (`fonts/LICENSE.txt`).
const SYMBOLS: &str = "symbols";

fn strong_family() -> FontFamily {
    FontFamily::Name(STRONG.into())
}
/// The text style of strong body text (`widgets::strong`).
pub fn strong_style() -> TextStyle {
    TextStyle::Name(STRONG.into())
}

/// Install the fonts and both themes. Call once, when the application starts.
pub fn install(ctx: &egui::Context) {
    // egui's own faces. The strong family is the same face; strong text
    // stands out by its colour.
    let mut fonts = egui::FontDefinitions::default();
    // The keyboard's symbols the faces lack (⇧ ⌥ ⌃ and the like, for
    // shortcuts), found in this face after them.
    fonts.font_data.insert(
        SYMBOLS.into(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "fonts/symbols.ttf"
        ))),
    );
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .push(SYMBOLS.into());
    }
    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    fonts.families.insert(strong_family(), proportional);
    ctx.set_fonts(fonts);
    ctx.set_style_of(egui::Theme::Light, style(false));
    ctx.set_style_of(egui::Theme::Dark, style(true));
}

/// One theme's colours. The surfaces are steps of one grey, each with
/// one job, so that a thing's tone says what it is:
/// keys (what is pressed), chrome (toolbars, sidebars, status bars), the
/// page (what a window is about) and wells (what is typed in or listed).
/// In the light theme they run from darkest to lightest in that order; in
/// the dark theme the order is the same and the direction is reversed.
/// A group (the things on a page that belong together) is the page's tone
/// moved one step towards the chrome, so fields stand out on it as they
/// do on the page.
struct Palette {
    /// Toolbars, sidebars, status bars, the menu bar.
    chrome: Color32,
    /// The content of a window, dialogs and menus.
    page: Color32,
    /// Dialogs and menus, which float over either.
    raised: Color32,
    /// Text fields and lists.
    well: Color32,
    /// What belongs together on a page (`widgets::card`), and the
    /// hairline between the rows of one.
    group: Color32,
    hairline: Color32,
    /// Alternate rows of a list in a well.
    stripe: Color32,
    /// Separators between panels.
    line: Color32,
    /// Titles and names; values; labels and notes.
    strong: Color32,
    text: Color32,
    secondary: Color32,
    /// Buttons, checkbox and radio wells, slider rails: resting, under the
    /// pointer, pressed; then the outline of those and of fields.
    key: [Color32; 3],
    edge: [Color32; 3],
    /// Selected rows and selected text, and the text on them.
    selection: Color32,
    on_selection: Color32,
    /// Links and the focus ring; the fill of the default button.
    accent: Color32,
    accent_fill: Color32,
    /// Online, done.
    ok: Color32,
    warn: Color32,
    error: Color32,
    /// A machine's lamp: running, paused.
    tally: [Color32; 2],
    shadow: u8,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The fill of a button that deletes something, under white text.
pub const DESTRUCTIVE: Color32 = rgb(0xD1323A);
/// The case of the monitor in the manager, the same in both themes, and
/// the text on it.
pub const BEZEL: Color32 = rgb(0x1C1D20);
pub const ON_BEZEL: Color32 = rgb(0xD4D4D9);

const LIGHT: Palette = Palette {
    chrome: rgb(0xEAEAEE),
    page: rgb(0xF6F6F8),
    raised: rgb(0xF6F6F8),
    well: rgb(0xFFFFFF),
    group: rgb(0xECECF0),
    hairline: rgb(0xDCDCE2),
    stripe: rgb(0xF4F4F7),
    line: rgb(0xD4D4DA),
    strong: rgb(0x111114),
    text: rgb(0x2B2B30),
    secondary: rgb(0x60616A),
    key: [rgb(0xE0E0E6), rgb(0xD6D6DD), rgb(0xC9C9D1)],
    edge: [rgb(0xBDBEC6), rgb(0xA9AAB3), rgb(0x9697A1)],
    selection: rgb(0xCADCFB),
    on_selection: rgb(0x0B3F9C),
    accent: rgb(0x1F63D6),
    accent_fill: rgb(0x1F63D6),
    ok: rgb(0x2DA44E),
    warn: rgb(0x8F4E00),
    error: rgb(0xB3261E),
    tally: [rgb(0x2DA44E), rgb(0xC98600)],
    shadow: 36,
};
const DARK: Palette = Palette {
    chrome: rgb(0x2B2C31),
    page: rgb(0x222327),
    raised: rgb(0x2B2C31),
    well: rgb(0x16171A),
    group: rgb(0x2A2B30),
    hairline: rgb(0x383940),
    stripe: rgb(0x1D1E22),
    line: rgb(0x3D3E45),
    strong: rgb(0xFFFFFF),
    text: rgb(0xDCDCE1),
    secondary: rgb(0xA2A3AC),
    key: [rgb(0x3B3C43), rgb(0x474850), rgb(0x53545D)],
    edge: [rgb(0x55565F), rgb(0x686973), rgb(0x7B7C87)],
    selection: rgb(0x2A4F8F),
    on_selection: rgb(0xE6EEFF),
    accent: rgb(0x6FA2FF),
    accent_fill: rgb(0x3067D6),
    ok: rgb(0x3FB950),
    warn: rgb(0xF0B45A),
    error: rgb(0xFF7B72),
    tally: [rgb(0x3FB950), rgb(0xFFB627)],
    shadow: 110,
};

fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// The fill of the default button.
pub fn accent_fill(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).accent_fill
}
/// The colour of the focus ring and of a drop target's outline.
pub fn accent(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).accent
}
/// The background of what a window is about, a step off the toolbars and
/// sidebars around it.
pub fn page_fill(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).page
}
/// A central panel's frame, filled as a page.
pub fn page_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::central_panel(style).fill(page_fill(&style.visuals))
}
/// The surface of a group: what belongs together on a page, a tone step
/// off it, padded as a panel is.
pub fn group_frame(visuals: &egui::Visuals) -> egui::Frame {
    egui::Frame::new()
        .fill(palette(visuals.dark_mode).group)
        .corner_radius(GROUP_RADIUS)
        .inner_margin(Margin::same(PAD as i8))
}
/// The line between the rows of a group.
pub fn hairline(visuals: &egui::Visuals) -> Stroke {
    Stroke::new(1.0_f32, palette(visuals.dark_mode).hairline)
}
/// The fill of every other row of a list in a well.
pub fn stripe(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).stripe
}
/// A separator between areas.
pub fn line(visuals: &egui::Visuals) -> Stroke {
    Stroke::new(1.0_f32, palette(visuals.dark_mode).line)
}
/// The outline of a field or a list.
pub fn field_stroke(visuals: &egui::Visuals) -> Stroke {
    Stroke::new(1.0_f32, palette(visuals.dark_mode).edge[0])
}
/// The fill of a field or a list of rows.
pub fn field_fill(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).well
}
/// The colour of labels and notes: quieter than values, and still plainly
/// darker than a disabled control (egui's weak colour).
pub fn secondary(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).secondary
}
/// Online, done.
pub fn ok(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).ok
}
/// The lamp of a machine that is on: green while it runs, amber while it
/// is paused.
pub fn tally(visuals: &egui::Visuals, running: bool) -> Color32 {
    palette(visuals.dark_mode).tally[usize::from(!running)]
}
/// The lamp of a recording in progress.
pub fn recording(visuals: &egui::Visuals) -> Color32 {
    palette(visuals.dark_mode).error
}
/// The same lamp on the monitor's dark case.
pub fn tally_on_bezel(running: bool) -> Color32 {
    DARK.tally[usize::from(!running)]
}

fn style(dark: bool) -> egui::Style {
    let p = palette(dark);
    let mut style = egui::Style::default();
    style.text_styles = [
        (TextStyle::Small, FontId::new(11., FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(12.5, FontFamily::Proportional),
        ),
        (TextStyle::Heading, FontId::new(20., strong_family())),
        (strong_style(), FontId::new(12.5, strong_family())),
        (
            TextStyle::Monospace,
            FontId::new(12., FontFamily::Monospace),
        ),
    ]
    .into();
    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(GAP, 6.);
    spacing.button_padding = egui::vec2(10., 4.);
    spacing.interact_size = egui::vec2(40., CONTROL);
    spacing.window_margin = Margin::same(14);
    spacing.menu_margin = Margin::same(6);
    spacing.indent = 20.;
    spacing.icon_width = 16.;
    spacing.icon_width_inner = 9.;
    spacing.icon_spacing = 6.;
    spacing.combo_width = 120.;
    spacing.slider_width = 160.;
    spacing.slider_rail_height = 4.;
    spacing.text_edit_width = 260.;
    spacing.tooltip_width = 320.;
    spacing.menu_width = 220.;
    // Scroll bars lie over the content and show while it is scrolled or
    // the pointer is near, so a page keeps its width when it grows.
    spacing.scroll = egui::style::ScrollStyle::floating();
    spacing.scroll.bar_width = 8.;

    let radius = CornerRadius::same(RADIUS);
    let widget = |fill: Color32, well: Color32, edge: Color32, text: Color32| WidgetVisuals {
        bg_fill: well,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0_f32, edge),
        corner_radius: radius,
        fg_stroke: Stroke::new(1.0_f32, text),
        expansion: 0.,
    };
    let mut visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.widgets = Widgets {
        noninteractive: WidgetVisuals {
            // Disabled controls and weak text fade towards this.
            bg_fill: p.page,
            weak_bg_fill: p.page,
            bg_stroke: Stroke::new(1.0_f32, p.line),
            corner_radius: radius,
            fg_stroke: Stroke::new(1.0_f32, p.text),
            expansion: 0.,
        },
        inactive: widget(p.key[0], p.key[0], p.edge[0], p.text),
        hovered: widget(p.key[1], p.key[1], p.edge[1], p.strong),
        active: widget(p.key[2], p.key[2], p.edge[2], p.strong),
        open: widget(p.key[1], p.key[1], p.edge[1], p.strong),
    };
    visuals.selection.bg_fill = p.selection;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.on_selection);
    visuals.hyperlink_color = p.accent;
    visuals.faint_bg_color = p.stripe;
    visuals.extreme_bg_color = p.well;
    visuals.code_bg_color = p.key[0];
    visuals.warn_fg_color = p.warn;
    visuals.error_fg_color = p.error;
    visuals.panel_fill = p.chrome;
    visuals.window_fill = p.raised;
    visuals.window_stroke = Stroke::new(1.0_f32, p.line);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(CARD_RADIUS);
    visuals.window_highlight_topmost = false;
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(p.shadow),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(p.shadow),
    };
    visuals.indent_has_left_vline = false;
    visuals.collapsing_header_frame = false;
    visuals.slider_trailing_fill = true;
    visuals.striped = false;
    style.visuals = visuals;
    style
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    /// The shortcuts' modifier symbols (macOS's: ⇧ ⌥ ⌃ ⌘) have glyphs in
    /// every face, egui's own kept: none draws as an empty box.
    #[test]
    fn every_face_draws_the_keyboard_symbols() {
        let ctx = egui::Context::default();
        super::install(&ctx);
        // The first frame uploads the font atlas; drop that unapplied.
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Monospace,
            super::strong_family(),
        ] {
            let font = egui::FontId::new(12.5, family);
            assert!(ctx.fonts_mut(|f| f.has_glyphs(&font, "⇧⌥⌃⌘⏎⌫")), "{font:?}");
        }
    }
}
