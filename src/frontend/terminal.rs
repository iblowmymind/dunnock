//! A serial console window's terminal: a VT100-style screen with history,
//! selection, find and copy and paste, fed by a `console` serial link
//! (`crate::host::serial::ConsolePipe`). Ported from VSEmu's consoles.

use eframe::egui::{self, Color32, FontId, Key, Pos2, Rect, Sense, Vec2};
use std::num::NonZeroU16;


pub struct Terminal {
    pub parser: vt100::Parser,
    /// Counts changes to what the terminal holds (`feed`, `resize`), for
    /// views that keep something worked out from it, such as a search.
    pub generation: u64,
}
impl Default for Terminal {
    fn default() -> Self {
        Self::new(24, 80)
    }
}
impl Terminal {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: vt100::Parser::new(nonzero(rows), nonzero(cols), 10000),
            generation: 0,
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        self.generation += 1;
    }
    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser.set_size(nonzero(rows), nonzero(cols));
        self.generation += 1;
    }
    pub fn scroll(&mut self, delta: i32) {
        let offset = self
            .parser
            .screen()
            .scrollback()
            .saturating_add_signed(delta as isize);
        self.parser.screen_mut().set_scrollback(offset);
    }
    /// Rows of scrollback currently available above the screen.
    pub fn history(&mut self) -> usize {
        let screen = self.parser.screen_mut();
        let current = screen.scrollback();
        screen.set_scrollback(usize::MAX);
        let history = screen.scrollback();
        screen.set_scrollback(current);
        history
    }
    pub fn live(&mut self) {
        self.parser.screen_mut().set_scrollback(0);
    }
}
fn nonzero(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value.max(1)).unwrap()
}
#[derive(Clone, Debug)]
pub enum Input {
    Text(String),
    /// Text from the clipboard. Its line ends are sent as Return, as a
    /// terminal sends them, so pasted lines are entered one by one.
    Paste(String),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Up,
    Down,
    Tab,
    Escape,
    Interrupt,
}
impl Input {
    pub fn serial_bytes(&self, application_cursor: bool, bracketed_paste: bool) -> Vec<u8> {
        match self {
            Self::Text(s) => {
                if bracketed_paste && s.contains(['\n', '\r']) {
                    format!("\x1b[200~{s}\x1b[201~").into_bytes()
                } else {
                    s.as_bytes().to_vec()
                }
            }
            Self::Paste(s) => {
                let s = s.replace("\r\n", "\r").replace('\n', "\r");
                if bracketed_paste {
                    format!("\x1b[200~{s}\x1b[201~").into_bytes()
                } else {
                    s.into_bytes()
                }
            }
            Self::Enter => vec![b'\r'],
            // The serial line editor treats BS (Ctrl+H) as cursor-left.
            // The host erase key sends DEL, as a VT terminal does.
            Self::Backspace => vec![0x7f],
            Self::Delete => b"\x1b[3~".to_vec(),
            Self::Left => arrow(b'D', application_cursor),
            Self::Right => arrow(b'C', application_cursor),
            Self::Up => arrow(b'A', application_cursor),
            Self::Down => arrow(b'B', application_cursor),
            Self::Home => b"\x1b[H".to_vec(),
            Self::End => b"\x1b[F".to_vec(),
            Self::Tab => vec![9],
            Self::Escape => vec![27],
            Self::Interrupt => vec![3],
        }
    }
}
fn arrow(code: u8, application: bool) -> Vec<u8> {
    vec![27, if application { b'O' } else { b'[' }, code]
}
/// Continuous scroll position into history, in rows. The terminal keeps the
/// whole rows; the remaining fraction is drawn as a pixel offset, so smooth
/// scrolling devices move the view smoothly instead of a row at a time.
#[derive(Default)]
pub struct SmoothScroll {
    fraction: f32,
    /// Scrollback this view last set; any other change (new input, Scroll to
    /// bottom) discards the fraction.
    scrollback: usize,
}
impl SmoothScroll {
    /// Fraction of the next older row currently revealed, in 0..1.
    pub fn fraction(&mut self, terminal: &Terminal) -> f32 {
        if terminal.parser.screen().scrollback() != self.scrollback {
            self.fraction = 0.0;
            self.scrollback = terminal.parser.screen().scrollback();
        }
        self.fraction
    }
    /// Move by `rows` (positive scrolls into history), clamped to the history.
    pub fn advance(&mut self, terminal: &mut Terminal, rows: f32) {
        if !rows.is_finite() || rows == 0.0 {
            return;
        }
        let history = terminal.history() as f32;
        let position =
            (terminal.parser.screen().scrollback() as f32 + self.fraction(terminal) + rows)
                .clamp(0.0, history);
        let whole = position.floor();
        self.fraction = position - whole;
        self.scrollback = whole as usize;
        terminal.parser.screen_mut().set_scrollback(self.scrollback);
    }
}


/// The scroll bar's width, beside the text.
const SCROLLBAR: f32 = 10.0;

#[derive(Default)]
pub struct View {
    // Rows are relative to the oldest retained history row, not the viewport.
    selection: Option<((usize, u16), (usize, u16))>,
    focus_once: bool,
    scroll: SmoothScroll,
    /// The find bar, while it is open.
    find: Option<Find>,
    /// Where on the scroll bar's thumb it was taken, while it is dragged.
    grab: Option<f32>,
}
/// A search of the console's history and screen (Find, ⌘F or Ctrl+F).
#[derive(Default)]
struct Find {
    query: String,
    matches: Vec<Match>,
    /// The match shown, as an index into `matches`.
    current: Option<usize>,
    /// The query and terminal generation `matches` were found for.
    searched: Option<(String, u64)>,
    /// When the terminal last changed under a search, so new output is
    /// searched again a few times a second rather than every frame.
    stale_since: Option<std::time::Instant>,
    /// Put the keyboard in the find field on the next frame.
    focus: bool,
}
/// One place the query was found: a row, as `View::selection` counts them,
/// and its columns `start..end`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Match {
    row: usize,
    start: u16,
    end: u16,
}
impl View {
    pub fn new() -> Self {
        Self {
            focus_once: true,
            ..Default::default()
        }
    }
    pub fn request_focus(&mut self) {
        self.focus_once = true;
    }
    /// Open the find bar, or return the keyboard to it.
    pub fn open_find(&mut self) {
        self.find.get_or_insert_with(Find::default).focus = true;
    }
    pub fn show(&mut self, ui: &mut egui::Ui, terminal: &mut Terminal) -> Vec<Input> {
        let font = FontId::monospace(14.0);
        let cell = ui.fonts_mut(|f| Vec2::new(f.glyph_width(&font, 'M'), f.row_height(&font)));
        let size = ui.available_size().max(cell + Vec2::new(SCROLLBAR, 0.0));
        let cols = (((size.x - SCROLLBAR) / cell.x).floor() as u16).clamp(1, 512);
        let rows = ((size.y / cell.y).floor() as u16).clamp(1, 256);
        if terminal.parser.screen().size() != (rows.try_into().unwrap(), cols.try_into().unwrap()) {
            terminal.resize(rows, cols);
            self.selection = None;
        }
        let (whole, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        // The text, and the scroll bar at its right.
        let rect = whole.with_max_x(whole.max.x - SCROLLBAR);
        let bar = whole.with_min_x(rect.max.x);
        if response.clicked() || self.focus_once {
            response.request_focus();
            self.focus_once = false;
        }
        // These keys belong to the terminal. Otherwise egui navigates focus
        // to the in-window menu on Windows/Linux after delivering the key.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        if response.hovered() {
            let motion = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|event| {
                        if let egui::Event::MouseWheel { unit, delta, .. } = event {
                            Some(
                                delta.y
                                    * match unit {
                                        egui::MouseWheelUnit::Point => 1.0 / cell.y,
                                        egui::MouseWheelUnit::Line => 1.0,
                                        egui::MouseWheelUnit::Page => f32::from(rows),
                                    },
                            )
                        } else {
                            None
                        }
                    })
                    .sum::<f32>()
            });
            if motion != 0.0 {
                self.scroll.advance(terminal, motion);
                self.selection = None;
            }
        }
        if let Some(pos) = ui.input(|i| i.pointer.press_origin()).filter(|_| response.drag_started_by(egui::PointerButton::Primary)) {
            response.request_focus();
            let start = selection_position(
                pos,
                rect,
                cell,
                rows,
                cols,
                terminal,
                self.scroll.fraction(terminal),
            );
            self.selection = Some((start, start));
        }
        if let Some(pos) = response.interact_pointer_pos().filter(|_| response.dragged_by(egui::PointerButton::Primary)) {
            // Keep moving while the pointer is held at either edge, even if
            // it is stationary or outside the window. Speed grows with distance.
            let edge = cell.y.min(rect.height() / 2.0);
            let speed = if pos.y < rect.top() + edge {
                (3.0 + (rect.top() + edge - pos.y) / cell.y * 12.0).min(40.0)
            } else if pos.y > rect.bottom() - edge {
                -(3.0 + (pos.y - rect.bottom() + edge) / cell.y * 12.0).min(40.0)
            } else {
                0.0
            };
            if speed != 0.0 {
                let dt = ui.input(|i| i.stable_dt).min(0.05);
                self.scroll.advance(terminal, speed * dt);
                ui.ctx().request_repaint();
            }
            let end = selection_position(
                pos,
                rect,
                cell,
                rows,
                cols,
                terminal,
                self.scroll.fraction(terminal),
            );
            if let Some((_, selection_end)) = &mut self.selection {
                *selection_end = end;
            }
        }
        // A partially revealed older row shifts the view down by that fraction.
        let fraction = self.scroll.fraction(terminal);
        let shift = fraction * cell.y;
        if response.clicked() {
            self.selection = None;
        }
        let selected = self
            .selection
            .map(|(a, b)| if a <= b { (a, b) } else { (b, a) });
        let default_bg = Color32::from_rgb(15, 17, 20);
        ui.painter().rect_filled(whole, 0.0, default_bg);
        let painter = ui.painter().with_clip_rect(rect);
        self.search(terminal, rows);
        let matches = self.find.as_ref().map_or(&[][..], |f| &f.matches[..]);
        let current = self
            .find
            .as_ref()
            .and_then(|f| f.current.and_then(|i| f.matches.get(i)).copied());
        // With a fraction showing, draw from one row further back so the
        // partial row has content, then restore the whole-row position.
        let scrollback = terminal.parser.screen().scrollback();
        let extra = u16::from(fraction > 0.0);
        if extra == 1 {
            terminal.parser.screen_mut().set_scrollback(scrollback + 1);
        }
        let screen = terminal.parser.screen();
        let top = rect.min.y + shift - f32::from(extra) * cell.y;
        let first_row = screen.scrollback_len() - screen.scrollback();
        for drawn in 0..rows + extra {
            let row = first_row + usize::from(drawn);
            let found = {
                let from = matches.partition_point(|m| m.row < row);
                let to = matches.partition_point(|m| m.row <= row);
                &matches[from..to]
            };
            for col in 0..cols {
                let Some(c) = screen.cell(drawn, col) else {
                    continue;
                };
                let pos = Pos2::new(
                    rect.min.x + col as f32 * cell.x,
                    top + drawn as f32 * cell.y,
                );
                let bounds = Rect::from_min_size(pos, cell);
                let is_selected = selected.is_some_and(|(a, b)| (row, col) >= a && (row, col) <= b);
                let mut fg = color(c.fgcolor(), Color32::from_rgb(220, 224, 230));
                let mut bg = color(c.bgcolor(), default_bg);
                if c.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if let Some(m) = found.iter().find(|m| (m.start..m.end).contains(&col)) {
                    if current == Some(*m) {
                        (fg, bg) = (Color32::BLACK, Color32::from_rgb(232, 170, 60));
                    } else {
                        bg = Color32::from_rgb(105, 88, 40);
                    }
                }
                if is_selected {
                    bg = Color32::from_rgb(55, 80, 110);
                }
                if bg != default_bg {
                    painter.rect_filled(bounds, 0.0, bg);
                }
                if !c.is_wide_continuation() {
                    let contents = c.contents();
                    if !contents.is_empty() {
                        painter.text(pos, egui::Align2::LEFT_TOP, contents, font.clone(), fg);
                    }
                }
                if c.underline() {
                    painter.line_segment(
                        [bounds.left_bottom(), bounds.right_bottom()],
                        egui::Stroke::new(1.0_f32, fg),
                    );
                }
            }
        }
        if extra == 1 {
            terminal.parser.screen_mut().set_scrollback(scrollback);
        }
        let screen = terminal.parser.screen();
        if screen.scrollback() == 0 && fraction == 0.0 && !screen.hide_cursor() {
            let (row, col) = screen.cursor_position();
            let pos = rect.min + Vec2::new(col as f32 * cell.x, row as f32 * cell.y);
            let cursor = Rect::from_min_size(pos, cell);
            let focused =
                response.has_focus() && ui.ctx().input(|i| i.viewport().focused.unwrap_or(false));
            if focused {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(500));
                if ui.ctx().input(|i| ((i.time * 2.0) as u64).is_multiple_of(2)) {
                    painter.rect_filled(cursor, 0.0, Color32::WHITE);
                }
            } else {
                painter.rect_stroke(
                    cursor,
                    0.0,
                    egui::Stroke::new(1.0_f32, Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.scroll_bar(ui, bar, rows, terminal);
        let mut find = false;
        let mut scroll_to_bottom = false;
        response.context_menu(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            if ui.button("Copy selection").clicked() {
                if let Some((a, b)) = selected {
                    ui.ctx()
                        .copy_text(selection_text(terminal.parser.screen_mut(), a, b));
                }
                ui.close();
            }
            if ui.button("Paste").clicked() {
                response.request_focus();
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                ui.close();
            }
            if ui.button("Copy visible screen").clicked() {
                ui.ctx().copy_text(terminal.parser.screen().contents());
                ui.close();
            }
            if ui.button("Scroll to bottom").clicked() {
                scroll_to_bottom = true;
                ui.close();
            }
            ui.separator();
            if ui.button("Find…").clicked() {
                find = true;
                ui.close();
            }
        });
        if scroll_to_bottom {
            terminal.live();
        }
        if find {
            self.open_find();
        }
        let mut result = Vec::new();
        if response.has_focus() {
            let events = ui.input(|i| i.events.clone());
            for event in events {
                match event {
                    egui::Event::Copy | egui::Event::Cut => {
                        if let Some((a, b)) = selected {
                            ui.ctx()
                                .copy_text(selection_text(terminal.parser.screen_mut(), a, b));
                        }
                    }
                    egui::Event::Paste(s) => result.push(Input::Paste(s)),
                    egui::Event::Text(s) => result.push(Input::Text(s)),
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        if modifiers.command && key == Key::F {
                            self.open_find();
                        } else if modifiers.command && key == Key::G && self.find.is_some() {
                            self.step(terminal, rows, !modifiers.shift);
                        } else if modifiers.command && key == Key::A {
                            self.selection = Some(whole_buffer(terminal.parser.screen_mut()));
                        } else if modifiers.command && key == Key::C && selected.is_some() {
                            let (a, b) = selected.unwrap();
                            ui.ctx()
                                .copy_text(selection_text(terminal.parser.screen_mut(), a, b));
                        } else if modifiers.ctrl && control_code(key).is_some() {
                            let code = control_code(key).unwrap();
                            result.push(if code == 3 {
                                Input::Interrupt
                            } else {
                                Input::Text(char::from(code).into())
                            });
                        } else if let Some(input) = (!modifiers.command && !modifiers.alt).then_some(()).and(match key {
                                Key::Enter => Some(Input::Enter),
                                Key::Backspace => Some(Input::Backspace),
                                Key::Delete => Some(Input::Delete),
                                Key::ArrowLeft => Some(Input::Left),
                                Key::ArrowRight => Some(Input::Right),
                                Key::ArrowUp => Some(Input::Up),
                                Key::ArrowDown => Some(Input::Down),
                                Key::Home => Some(Input::Home),
                                Key::End => Some(Input::End),
                                Key::Tab => Some(Input::Tab),
                                Key::Escape => Some(Input::Escape),
                                _ => None,
                            })
                        {
                            result.push(input);
                        }
                    }
                    _ => {}
                }
            }
        }
        if self.find_bar(ui, rect, rows, terminal) {
            response.request_focus();
        }
        if !result.is_empty() {
            terminal.live();
            self.selection = None;
        }
        result
    }

    /// The scroll bar: the thumb is the screen's share of history and
    /// screen. Drag it, or click above or below it to move a page.
    fn scroll_bar(&mut self, ui: &mut egui::Ui, bar: Rect, rows: u16, terminal: &mut Terminal) {
        let history = terminal.history();
        let response = ui.interact(bar, ui.scope_id().with("scroll-bar"), Sense::click_and_drag());
        if history == 0 {
            self.grab = None;
            return;
        }
        let total = (history + usize::from(rows)) as f32;
        let track = bar.shrink2(Vec2::new(2.0, 2.0));
        let length = (track.height() * f32::from(rows) / total)
            .max(18.0)
            .min(track.height());
        let travel = (track.height() - length).max(1.0);
        // Rows of history above the view, 0 at the oldest.
        let above = history as f32
            - (terminal.parser.screen().scrollback() as f32 + self.scroll.fraction(terminal));
        let thumb = Rect::from_min_size(
            Pos2::new(track.min.x, track.min.y + travel * above / history as f32),
            Vec2::new(track.width(), length),
        );
        let pointer = response.interact_pointer_pos();
        if let Some(pos) = pointer.filter(|_| response.drag_started()) {
            self.grab = Some(if thumb.contains(pos) {
                pos.y - thumb.min.y
            } else {
                length / 2.0
            });
        }
        if let (true, Some(grab), Some(pos)) = (response.dragged(), self.grab, pointer) {
            let above = ((pos.y - grab - track.min.y) / travel).clamp(0.0, 1.0) * history as f32;
            let now = terminal.parser.screen().scrollback() as f32 + self.scroll.fraction(terminal);
            self.scroll.advance(terminal, history as f32 - above - now);
        } else if let Some(pos) = pointer.filter(|_| response.clicked()) {
            let page = f32::from(rows.saturating_sub(1).max(1));
            if pos.y < thumb.min.y {
                self.scroll.advance(terminal, page);
            } else if pos.y > thumb.max.y {
                self.scroll.advance(terminal, -page);
            }
        }
        if !response.dragged() {
            self.grab = None;
        }
        let colour = if response.dragged() {
            Color32::from_gray(170)
        } else if response.hovered() {
            Color32::from_gray(130)
        } else {
            Color32::from_gray(85)
        };
        ui.painter().rect_filled(thumb, track.width() / 2.0, colour);
    }

    /// Find again when the query or the console changed.
    fn search(&mut self, terminal: &mut Terminal, rows: u16) {
        let Some(find) = &mut self.find else {
            return;
        };
        let key = (find.query.clone(), terminal.generation);
        if find.searched.as_ref() == Some(&key) {
            find.stale_since = None;
            return;
        }
        let query_changed = find.searched.as_ref().is_none_or(|(q, _)| *q != find.query);
        if !query_changed {
            // New output: search it again a few times a second.
            let since = *find.stale_since.get_or_insert_with(std::time::Instant::now);
            if since.elapsed() < std::time::Duration::from_millis(300) {
                return;
            }
        }
        find.stale_since = None;
        let previous = find.current.and_then(|i| find.matches.get(i)).copied();
        find.matches = find_matches(terminal.parser.screen_mut(), &find.query);
        find.searched = Some(key);
        if query_changed {
            // The match nearest the view's bottom, at or above it, as a
            // search upward from what is being read.
            let screen = terminal.parser.screen();
            let bottom = screen.scrollback_len() - screen.scrollback() + usize::from(rows);
            let below = find.matches.partition_point(|m| m.row < bottom);
            find.current = below
                .checked_sub(1)
                .or((!find.matches.is_empty()).then_some(0));
            if let Some(m) = find.current.map(|i| find.matches[i]) {
                reveal(terminal, m.row, rows);
            }
        } else {
            find.current = previous
                .and_then(|p| find.matches.iter().position(|m| *m == p))
                .or_else(|| find.current.filter(|&i| i < find.matches.len()))
                .or((!find.matches.is_empty()).then_some(find.matches.len() - 1));
        }
    }

    /// Show the next match, older (up) or newer (down), wrapping round.
    fn step(&mut self, terminal: &mut Terminal, rows: u16, older: bool) {
        let Some(find) = &mut self.find else {
            return;
        };
        let count = find.matches.len();
        if count == 0 {
            return;
        }
        let index = match find.current {
            None => count - 1,
            Some(i) if older => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
        };
        find.current = Some(index);
        reveal(terminal, find.matches[index].row, rows);
    }

    /// The find bar over the console's top right corner. Returns true when
    /// it closed, to give the console back the keyboard.
    fn find_bar(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        rows: u16,
        terminal: &mut Terminal,
    ) -> bool {
        let Some(find) = &mut self.find else {
            return false;
        };
        let mut close = false;
        let mut step = None;
        egui::Area::new(ui.scope_id().with("find-bar"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::RIGHT_TOP)
            .fixed_pos(rect.right_top() + Vec2::new(-6.0, 6.0))
            .constrain_to(rect)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let field = ui.add(
                            egui::TextEdit::singleline(&mut find.query)
                                .hint_text("Find")
                                .desired_width(180.0),
                        );
                        if std::mem::take(&mut find.focus) {
                            field.request_focus();
                            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field.id)
                            {
                                let all = egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(find.query.chars().count()),
                                );
                                state.cursor.set_char_range(Some(all));
                                state.store(ui.ctx(), field.id);
                            }
                        }
                        let (enter, shift, escape) = ui.input(|i| {
                            (
                                i.key_pressed(Key::Enter),
                                i.modifiers.shift,
                                i.key_pressed(Key::Escape),
                            )
                        });
                        if field.lost_focus() && enter {
                            step = Some(!shift);
                            field.request_focus();
                        }
                        if (field.has_focus() || field.lost_focus()) && escape {
                            close = true;
                        }
                        let status = match (find.current, find.matches.len()) {
                            _ if find.query.is_empty() => String::new(),
                            (_, 0) => "No matches".into(),
                            (Some(i), n) => format!("{} of {n}", i + 1),
                            (None, n) => format!("{n}"),
                        };
                        ui.add_sized(
                            Vec2::new(72.0, ui.spacing().interact_size.y),
                            egui::Label::new(
                                egui::RichText::new(status)
                                    .small()
                                    .color(super::style::secondary(ui.visuals())),
                            ),
                        );
                        let any = !find.matches.is_empty();
                        if ui
                            .add_enabled(any, egui::Button::new("⏶").frame(false))
                            .on_hover_text("Previous (older)")
                            .clicked()
                        {
                            step = Some(true);
                        }
                        if ui
                            .add_enabled(any, egui::Button::new("⏷").frame(false))
                            .on_hover_text("Next (newer)")
                            .clicked()
                        {
                            step = Some(false);
                        }
                        if super::widgets::icon_button(
                            ui,
                            super::icons::Icon::Cross,
                            false,
                            "Close",
                        )
                        .clicked()
                        {
                            close = true;
                        }
                    });
                });
            });
        if let Some(older) = step {
            self.step(terminal, rows, older);
        }
        if close {
            self.find = None;
        }
        close
    }
}

/// Scroll so that `row` (counted as `View::selection` counts) is in view,
/// in the middle when it was out of it.
fn reveal(terminal: &mut Terminal, row: usize, rows: u16) {
    let history = terminal.history();
    let top = history - terminal.parser.screen().scrollback();
    if row < top || row >= top + usize::from(rows) {
        let top = row.saturating_sub(usize::from(rows) / 2).min(history);
        terminal.parser.screen_mut().set_scrollback(history - top);
    }
}

/// Every place `query` is in the console's history and screen, ignoring
/// case, in order.
fn find_matches(screen: &mut vt100::Screen, query: &str) -> Vec<Match> {
    use unicode_width::UnicodeWidthChar;
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if query.is_empty() {
        return Vec::new();
    }
    let scrollback = screen.scrollback();
    screen.set_scrollback(0);
    let history = screen.scrollback_len();
    let (rows, cols) = (usize::from(screen.size().0.get()), screen.size().1.get());
    let mut found = Vec::new();
    let mut row = 0;
    // A screenful at a time, from the oldest history row.
    while row < history + rows {
        let before = row;
        let offset = history.saturating_sub(row);
        screen.set_scrollback(offset);
        let top = history - offset;
        for (visible, text) in screen.rows(0, cols).enumerate().skip(row - top) {
            // Each character with the column it starts at.
            let mut chars = Vec::new();
            let mut col = 0_u16;
            for c in text.chars() {
                for lower in c.to_lowercase() {
                    chars.push((lower, col));
                }
                col = col.saturating_add(c.width().unwrap_or(0).max(1) as u16);
            }
            let at = top + visible;
            let mut start = 0;
            while start + query.len() <= chars.len() {
                if chars[start..start + query.len()]
                    .iter()
                    .map(|(c, _)| *c)
                    .eq(query.iter().copied())
                {
                    let last = chars[start + query.len() - 1].1;
                    found.push(Match {
                        row: at,
                        start: chars[start].1,
                        end: last + 1,
                    });
                    start += query.len();
                } else {
                    start += 1;
                }
            }
            row = at + 1;
        }
        if row == before {
            break;
        }
    }
    screen.set_scrollback(scrollback);
    found
}
fn control_code(key: Key) -> Option<u8> {
    let letters = [
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
        Key::U,
        Key::V,
        Key::W,
        Key::X,
        Key::Y,
        Key::Z,
    ];
    letters.iter().position(|k| *k == key).map(|i| i as u8 + 1)
}
fn selection_position(
    pos: Pos2,
    rect: Rect,
    cell: Vec2,
    rows: u16,
    cols: u16,
    terminal: &Terminal,
    fraction: f32,
) -> (usize, u16) {
    let screen = terminal.parser.screen();
    let top = screen.scrollback_len() - screen.scrollback();
    let row = ((pos.y - rect.top()) / cell.y - fraction).floor().clamp(
        if fraction > 0.0 { -1.0 } else { 0.0 },
        f32::from(rows) - 1.0,
    );
    (
        top.saturating_add_signed(row as isize),
        ((pos.x - rect.left()) / cell.x)
            .floor()
            .clamp(0.0, f32::from(cols) - 1.0) as u16,
    )
}

/// Select All: every retained history row and the live screen down to its
/// last row with text, so copying takes the whole console, not a screenful.
fn whole_buffer(screen: &mut vt100::Screen) -> ((usize, u16), (usize, u16)) {
    let scrollback = screen.scrollback();
    screen.set_scrollback(0);
    let history = screen.scrollback_len();
    let (rows, cols) = (screen.size().0.get(), screen.size().1.get());
    let last = (0..rows)
        .rev()
        .find(|&row| !screen.contents_between(row, 0, row, cols).is_empty())
        .unwrap_or(screen.cursor_position().0);
    screen.set_scrollback(scrollback);
    ((0, 0), (history + usize::from(last), cols - 1))
}

fn selection_text(screen: &mut vt100::Screen, start: (usize, u16), end: (usize, u16)) -> String {
    let scrollback = screen.scrollback();
    let history = screen.scrollback_len();
    let cols = screen.size().1.get();
    let mut text = String::new();
    // Bring each selected row into view, including rows beyond either edge.
    // Restore the viewport afterwards so copying never moves the console.
    for row in start.0..=end.0 {
        screen.set_scrollback(history.saturating_sub(row));
        let visible_row = row.saturating_sub(history) as u16;
        let first = if row == start.0 { start.1 } else { 0 };
        let last = if row == end.0 { end.1 + 1 } else { cols };
        text.push_str(&screen.contents_between(visible_row, first, visible_row, last));
        if row != end.0 && !screen.row_wrapped(visible_row) {
            text.push('\n');
        }
    }
    screen.set_scrollback(scrollback);
    text
}
fn color(color: vt100::Color, default: Color32) -> Color32 {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(i) => {
            const ANSI: [[u8; 3]; 16] = [
                [0, 0, 0],
                [170, 0, 0],
                [0, 170, 0],
                [170, 85, 0],
                [0, 0, 170],
                [170, 0, 170],
                [0, 170, 170],
                [170, 170, 170],
                [85, 85, 85],
                [255, 85, 85],
                [85, 255, 85],
                [255, 255, 85],
                [85, 85, 255],
                [255, 85, 255],
                [85, 255, 255],
                [255, 255, 255],
            ];
            let [r, g, b] = if i < 16 {
                ANSI[i as usize]
            } else if i >= 232 {
                let v = 8 + (i - 232) * 10;
                [v, v, v]
            } else {
                let n = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                [level(n / 36), level((n / 6) % 6), level(n % 6)]
            };
            Color32::from_rgb(r, g, b)
        }
    }
}

