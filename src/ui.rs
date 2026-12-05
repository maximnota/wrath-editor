//! A small immediate-mode UI drawn with the engine's overlay: call the widgets every frame and
//! they draw themselves and say what happened. `UiState` remembers what needs to survive between
//! frames (which field is being typed in, what's being dragged, open menus, scroll positions).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use glam::{Vec2, Vec3, Vec4};
use wrath_game_engine::{Engine, FontId, Key, MouseButton, Rect};

pub mod theme {
    use glam::Vec4;
    pub const BG: Vec4 = Vec4::new(0.13, 0.135, 0.15, 1.0);
    pub const PANEL: Vec4 = Vec4::new(0.17, 0.175, 0.19, 1.0);
    pub const HEADER: Vec4 = Vec4::new(0.21, 0.215, 0.235, 1.0);
    pub const FIELD: Vec4 = Vec4::new(0.11, 0.115, 0.13, 1.0);
    pub const BUTTON: Vec4 = Vec4::new(0.26, 0.27, 0.3, 1.0);
    pub const BUTTON_HOVER: Vec4 = Vec4::new(0.32, 0.33, 0.37, 1.0);
    pub const ACCENT: Vec4 = Vec4::new(0.24, 0.48, 0.86, 1.0);
    pub const ACCENT_DIM: Vec4 = Vec4::new(0.2, 0.33, 0.55, 1.0);
    pub const BORDER: Vec4 = Vec4::new(0.07, 0.07, 0.08, 1.0);
    pub const TEXT: Vec4 = Vec4::new(0.88, 0.89, 0.91, 1.0);
    pub const TEXT_DIM: Vec4 = Vec4::new(0.58, 0.6, 0.64, 1.0);
    pub const RED: Vec4 = Vec4::new(0.92, 0.3, 0.3, 1.0);
    pub const GREEN: Vec4 = Vec4::new(0.4, 0.85, 0.35, 1.0);
    pub const BLUE: Vec4 = Vec4::new(0.3, 0.55, 1.0, 1.0);
    pub const YELLOW: Vec4 = Vec4::new(1.0, 0.85, 0.25, 1.0);
}

pub const TEXT_SIZE: f32 = 13.0;
pub const ROW: f32 = 22.0;

pub type Id = u64;

pub fn id(label: impl Hash) -> Id {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    label.hash(&mut h);
    h.finish()
}

struct Editing {
    id: Id,
    original: String,
    buffer: String,
    cursor: usize,
    select_all: bool,
}

pub struct Popup {
    pub id: Id,
    pub anchor: Rect,
    pub options: Vec<String>,
    /// Width of the list; at least the anchor's.
    pub width: f32,
}

#[derive(Default)]
pub struct UiState {
    editing: Option<Editing>,
    /// The widget the mouse went down on, and where.
    active: Option<(Id, Vec2)>,
    dragging: bool,
    pub popup: Option<Popup>,
    popup_result: Option<(Id, usize)>,
    popup_rect: Option<Rect>,
    scroll: HashMap<Id, f32>,
    repeat: HashMap<i32, f32>,
    pub tooltip: Option<String>,
}

impl UiState {
    /// True while the user is typing in a field (so shortcuts should leave keys alone).
    pub fn typing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn scroll_at(&self, id: Id) -> f32 {
        *self.scroll.get(&id).unwrap_or(&0.0)
    }

    /// True while a widget is being dragged or typed in.
    pub fn busy(&self) -> bool {
        self.editing.is_some() || self.active.is_some()
    }
}

pub struct Ui<'a> {
    pub e: &'a mut Engine,
    pub s: &'a mut UiState,
    pub font: FontId,
    pub mouse: Vec2,
    /// The mouse is over an open menu, so widgets underneath ignore it.
    blocked: bool,
}

pub enum Drag {
    None,
    /// The value moved by this many points of mouse travel this frame.
    Moved(f32),
}

impl<'a> Ui<'a> {
    pub fn new(e: &'a mut Engine, s: &'a mut UiState, font: FontId) -> Self {
        let mouse = e.mouse_position();
        let blocked = s.popup_rect.is_some_and(|r| r.contains(mouse));
        s.tooltip = None;
        Ui { e, s, font, mouse, blocked }
    }

    // ---- input ----

    pub fn hover(&self, r: Rect) -> bool {
        !self.blocked && r.contains(self.mouse)
    }

    pub fn pressed(&self, r: Rect) -> bool {
        self.hover(r) && self.e.mouse_pressed(MouseButton::Left)
    }

    pub fn right_clicked(&self, r: Rect) -> bool {
        self.hover(r) && self.e.mouse_pressed(MouseButton::Right)
    }

    pub fn mouse_over_ui(&self) -> bool {
        self.blocked
    }

    pub fn modifier(&self) -> bool {
        self.e.key_held(Key::LEFT_GUI) || self.e.key_held(Key::RIGHT_GUI) || self.e.key_held(Key::LEFT_CTRL) || self.e.key_held(Key::RIGHT_CTRL)
    }

    pub fn shift(&self) -> bool {
        self.e.key_held(Key::LEFT_SHIFT) || self.e.key_held(Key::RIGHT_SHIFT)
    }

    /// A key press, repeating while it's held like a text editor's.
    pub fn key_repeat(&mut self, key: Key) -> bool {
        let now = self.e.time();
        if self.e.key_pressed(key) {
            self.s.repeat.insert(key.0, now + 0.45);
            return true;
        }
        if !self.e.key_held(key) {
            self.s.repeat.remove(&key.0);
            return false;
        }
        match self.s.repeat.get_mut(&key.0) {
            Some(next) if now >= *next => {
                *next = now + 0.035;
                true
            }
            _ => false,
        }
    }

    /// Mouse went down on `r`: it becomes the active widget until the button comes up.
    /// Returns (clicked: released without dragging, drag this frame).
    fn interact(&mut self, id: Id, r: Rect, draggable: bool) -> (bool, Drag) {
        if self.pressed(r) {
            self.s.active = Some((id, self.mouse));
            self.s.dragging = false;
        }
        let Some((active, start)) = self.s.active else { return (false, Drag::None) };
        if active != id {
            return (false, Drag::None);
        }
        let mut drag = Drag::None;
        if draggable && self.e.mouse_held(MouseButton::Left) {
            if !self.s.dragging && (self.mouse - start).length() > 3.0 {
                self.s.dragging = true;
            }
            if self.s.dragging {
                drag = Drag::Moved(self.e.mouse_delta().x);
            }
        }
        let mut clicked = false;
        if !self.e.mouse_held(MouseButton::Left) {
            clicked = !self.s.dragging && r.contains(self.mouse);
            self.s.active = None;
            self.s.dragging = false;
        }
        (clicked, drag)
    }

    // ---- drawing ----

    pub fn rect(&mut self, r: Rect, color: Vec4) {
        self.e.ui_rect(r, color);
    }

    pub fn outline(&mut self, r: Rect, color: Vec4) {
        self.e.ui_rect_outline(r, 1.0, color);
    }

    pub fn line(&mut self, a: Vec2, b: Vec2, thickness: f32, color: Vec4) {
        self.e.ui_line(a, b, thickness, color);
    }

    pub fn text_width(&self, s: &str) -> f32 {
        self.e.ui_text_width(self.font, TEXT_SIZE, s)
    }

    /// Text at a point (top left).
    pub fn text(&mut self, at: Vec2, color: Vec4, s: &str) -> f32 {
        self.e.ui_text(self.font, at, TEXT_SIZE, color, s)
    }

    /// Text centred vertically in `r`, cut short with "..." if it doesn't fit.
    pub fn label(&mut self, r: Rect, color: Vec4, s: &str) {
        let s = self.fit(s, r.w - 4.0);
        let y = r.y + (r.h - TEXT_SIZE * 1.15) / 2.0;
        self.text(Vec2::new(r.x + 2.0, y), color, &s);
    }

    pub fn label_centered(&mut self, r: Rect, color: Vec4, s: &str) {
        let s = self.fit(s, r.w - 4.0);
        let w = self.text_width(&s);
        let y = r.y + (r.h - TEXT_SIZE * 1.15) / 2.0;
        self.text(Vec2::new(r.x + (r.w - w) / 2.0, y), color, &s);
    }

    fn fit(&self, s: &str, width: f32) -> String {
        if self.text_width(s) <= width {
            return s.to_string();
        }
        let mut out: String = s.to_string();
        while !out.is_empty() && self.text_width(&format!("{out}...")) > width {
            out.pop();
        }
        format!("{out}...")
    }

    pub fn clip(&mut self, r: Option<Rect>) {
        self.e.ui_clip(r);
    }

    pub fn tooltip(&mut self, r: Rect, s: &str) {
        if self.hover(r) {
            self.s.tooltip = Some(s.to_string());
        }
    }

    // ---- widgets ----

    pub fn button(&mut self, id: Id, r: Rect, label: &str) -> bool {
        self.button_colored(id, r, label, None)
    }

    /// A button that stays lit while `on`.
    pub fn toggle(&mut self, id: Id, r: Rect, label: &str, on: bool) -> bool {
        self.button_colored(id, r, label, on.then_some(theme::ACCENT))
    }

    pub fn button_colored(&mut self, id: Id, r: Rect, label: &str, color: Option<Vec4>) -> bool {
        let (clicked, _) = self.interact(id, r, false);
        let held = self.s.active.is_some_and(|(a, _)| a == id);
        let base = color.unwrap_or(theme::BUTTON);
        let bg = if held { base * 0.8 } else if self.hover(r) { base + Vec4::new(0.06, 0.06, 0.07, 0.0) } else { base };
        self.rect(r, bg.with_w(1.0));
        self.label_centered(r, theme::TEXT, label);
        clicked
    }

    /// A flat row that lights up when hovered or selected; returns true when clicked.
    pub fn selectable(&mut self, id: Id, r: Rect, label: &str, selected: bool, indent: f32) -> bool {
        let (clicked, _) = self.interact(id, r, false);
        if selected {
            self.rect(r, theme::ACCENT_DIM);
        } else if self.hover(r) {
            self.rect(r, theme::HEADER);
        }
        self.label(Rect::new(r.x + 6.0 + indent, r.y, r.w - 6.0 - indent, r.h), theme::TEXT, label);
        clicked
    }

    pub fn checkbox(&mut self, id: Id, r: Rect, value: &mut bool) -> bool {
        let boxr = Rect::new(r.x, r.y + (r.h - 14.0) / 2.0, 14.0, 14.0);
        let (clicked, _) = self.interact(id, Rect::new(r.x, r.y, 18.0, r.h), false);
        self.rect(boxr, if self.hover(boxr) { theme::BUTTON_HOVER } else { theme::FIELD });
        self.outline(boxr, theme::BORDER);
        if *value {
            self.rect(boxr.shrink(3.0), theme::ACCENT);
        }
        if clicked {
            *value = !*value;
        }
        clicked
    }

    /// A one-line text box; changes as you type. Returns true when the text changed.
    pub fn text_field(&mut self, id: Id, r: Rect, value: &mut String) -> bool {
        let editing = self.s.editing.as_ref().is_some_and(|e| e.id == id);
        if !editing {
            if self.pressed(r) {
                self.start_editing(id, value.clone());
            }
            self.rect(r, theme::FIELD);
            self.label(Rect::new(r.x + 4.0, r.y, r.w - 8.0, r.h), theme::TEXT, value);
            return false;
        }
        let text = self.edit_text(r);
        let changed = text != *value;
        *value = text;
        changed
    }

    fn start_editing(&mut self, id: Id, text: String) {
        let cursor = text.chars().count();
        self.s.editing = Some(Editing { id, original: text.clone(), buffer: text, cursor, select_all: true });
    }

    /// Draws and updates the field being typed in and returns its text (the original again if
    /// Escape was pressed). The field stops editing on Return, Tab, Escape or a click elsewhere.
    fn edit_text(&mut self, r: Rect) -> String {
        let clicked_away = self.e.mouse_pressed(MouseButton::Left) && !r.contains(self.mouse);
        let commit = self.e.key_pressed(Key::RETURN) || self.e.key_pressed(Key::KP_ENTER) || self.e.key_pressed(Key::TAB) || clicked_away;
        let cancel = self.e.key_pressed(Key::ESCAPE);
        let typed = self.e.typed_text().to_string();
        let (left, right, home, end) = (self.key_repeat(Key::LEFT), self.key_repeat(Key::RIGHT), self.e.key_pressed(Key::HOME), self.e.key_pressed(Key::END));
        let (back, delete) = (self.key_repeat(Key::BACKSPACE), self.key_repeat(Key::DELETE));
        let select_all_key = self.modifier() && self.e.key_pressed(Key::A);

        let editing = self.s.editing.as_mut().unwrap();
        let mut chars: Vec<char> = editing.buffer.chars().collect();
        if select_all_key {
            editing.select_all = true;
        }
        if editing.select_all && (!typed.is_empty() || back || delete) {
            chars.clear();
            editing.cursor = 0;
            editing.select_all = false;
        }
        if left || right || home || end {
            editing.select_all = false;
        }
        for c in typed.chars().filter(|c| !c.is_control()) {
            chars.insert(editing.cursor, c);
            editing.cursor += 1;
        }
        if back && editing.cursor > 0 {
            editing.cursor -= 1;
            chars.remove(editing.cursor);
        }
        if delete && editing.cursor < chars.len() {
            chars.remove(editing.cursor);
        }
        if left {
            editing.cursor = editing.cursor.saturating_sub(1);
        }
        if right {
            editing.cursor = (editing.cursor + 1).min(chars.len());
        }
        if home {
            editing.cursor = 0;
        }
        if end {
            editing.cursor = chars.len();
        }
        editing.buffer = chars.iter().collect();
        let (buffer, cursor, select_all) = (editing.buffer.clone(), editing.cursor, editing.select_all);

        self.rect(r, theme::FIELD);
        self.outline(r, theme::ACCENT);
        let inner = Rect::new(r.x + 4.0, r.y, r.w - 8.0, r.h);
        let before: String = chars[..cursor].iter().collect();
        let cursor_x = self.text_width(&before);
        let shift = (cursor_x - inner.w + 4.0).max(0.0);
        self.clip(Some(r));
        let ty = r.y + (r.h - TEXT_SIZE * 1.15) / 2.0;
        if select_all && !buffer.is_empty() {
            let w = self.text_width(&buffer);
            self.rect(Rect::new(inner.x - shift, r.y + 3.0, w + 2.0, r.h - 6.0), theme::ACCENT_DIM);
        }
        self.text(Vec2::new(inner.x - shift, ty), theme::TEXT, &buffer);
        if (self.e.time() * 2.0).fract() < 0.6 {
            self.rect(Rect::new(inner.x + cursor_x - shift, r.y + 4.0, 1.0, r.h - 8.0), theme::TEXT);
        }
        self.clip(None);

        if cancel {
            let original = self.s.editing.take().map(|e| e.original).unwrap_or_default();
            return original;
        }
        if commit {
            self.s.editing = None;
        }
        buffer
    }

    /// A number: drag sideways to change it, click to type one. Returns true when it changed.
    pub fn number(&mut self, id: Id, r: Rect, value: &mut f32, speed: f32, label: Option<(&str, Vec4)>) -> bool {
        let editing = self.s.editing.as_ref().is_some_and(|e| e.id == id);
        if editing {
            let text = self.edit_text(r);
            if let Some(v) = eval(&text) {
                if v != *value {
                    *value = v;
                    return true;
                }
            }
            return false;
        }
        let (clicked, drag) = self.interact(id, r, true);
        let mut changed = false;
        if let Drag::Moved(dx) = drag {
            let fine = if self.shift() { 0.1 } else { 1.0 };
            *value += dx * speed * fine;
            changed = dx != 0.0;
        }
        if clicked {
            self.start_editing(id, format_number(*value));
        }
        let hot = self.hover(r) || self.s.active.is_some_and(|(a, _)| a == id);
        self.rect(r, if hot { theme::BUTTON } else { theme::FIELD });
        let mut x = r.x + 4.0;
        if let Some((l, color)) = label {
            self.rect(Rect::new(r.x, r.y, 2.0, r.h), color);
            x += self.text(Vec2::new(x, r.y + (r.h - TEXT_SIZE * 1.15) / 2.0), theme::TEXT_DIM, l) + 4.0;
        }
        self.label(Rect::new(x, r.y, r.x + r.w - x, r.h), theme::TEXT, &format_number(*value));
        changed
    }

    pub fn vec3(&mut self, id: Id, r: Rect, value: &mut Vec3, speed: f32) -> bool {
        let w = (r.w - 8.0) / 3.0;
        let mut changed = false;
        let labels = [("X", theme::RED), ("Y", theme::GREEN), ("Z", theme::BLUE)];
        for (i, (l, c)) in labels.into_iter().enumerate() {
            let field = Rect::new(r.x + i as f32 * (w + 4.0), r.y, w, r.h);
            changed |= self.number(id ^ (i as u64 + 1), field, &mut value[i], speed, Some((l, c)));
        }
        changed
    }

    pub fn slider(&mut self, id: Id, r: Rect, value: &mut f32, min: f32, max: f32) -> bool {
        let (_, _) = self.interact(id, r, false);
        let mut changed = false;
        if self.s.active.is_some_and(|(a, _)| a == id) && self.e.mouse_held(MouseButton::Left) {
            let t = ((self.mouse.x - r.x) / r.w).clamp(0.0, 1.0);
            let v = min + t * (max - min);
            changed = v != *value;
            *value = v;
        }
        self.rect(r, theme::FIELD);
        let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
        self.rect(Rect::new(r.x, r.y, r.w * t, r.h), theme::ACCENT_DIM);
        self.label_centered(r, theme::TEXT, &format_number(*value));
        changed
    }

    /// A colour: a swatch plus R G B (A) number fields from 0 to 1 (more is allowed, for glow).
    pub fn color(&mut self, id: Id, r: Rect, value: &mut Vec4, alpha: bool) -> bool {
        let (swatch, rest) = r.cut_left(r.h + 4.0);
        self.rect(Rect::new(swatch.x, swatch.y, swatch.h, swatch.h), value.truncate().min(Vec3::ONE).extend(1.0));
        self.outline(Rect::new(swatch.x, swatch.y, swatch.h, swatch.h), theme::BORDER);
        let count = if alpha { 4 } else { 3 };
        let w = (rest.w - 4.0 * (count - 1) as f32) / count as f32;
        let labels = [("R", theme::RED), ("G", theme::GREEN), ("B", theme::BLUE), ("A", theme::TEXT_DIM)];
        let mut changed = false;
        for i in 0..count {
            let field = Rect::new(rest.x + i as f32 * (w + 4.0), rest.y, w, rest.h);
            changed |= self.number(id ^ (i as u64 + 11), field, &mut value[i], 0.005, Some(labels[i]));
            value[i] = value[i].max(0.0);
        }
        changed
    }

    /// A button that opens a list; Some(index) on the frame an option is picked.
    pub fn dropdown(&mut self, id: Id, r: Rect, current: &str, options: &[String]) -> Option<usize> {
        if let Some((pid, index)) = self.s.popup_result {
            if pid == id {
                self.s.popup_result = None;
                return Some(index);
            }
        }
        let open = self.s.popup.as_ref().is_some_and(|p| p.id == id);
        if self.button_colored(id, r, "", Some(if open { theme::BUTTON_HOVER } else { theme::FIELD })) {
            self.open_menu(id, r, options.to_vec(), r.w);
        }
        self.label(Rect::new(r.x + 4.0, r.y, r.w - 20.0, r.h), theme::TEXT, current);
        self.label(Rect::new(r.x + r.w - 14.0, r.y, 12.0, r.h), theme::TEXT_DIM, "v");
        None
    }

    /// Opens a list of choices under `anchor`; the pick comes back from `menu_result(id)`.
    pub fn open_menu(&mut self, id: Id, anchor: Rect, options: Vec<String>, width: f32) {
        let widest = options.iter().map(|o| self.text_width(o)).fold(0.0, f32::max) + 24.0;
        self.s.popup = Some(Popup { id, anchor, options, width: width.max(widest) });
    }

    pub fn menu_result(&mut self, id: Id) -> Option<usize> {
        match self.s.popup_result {
            Some((pid, index)) if pid == id => {
                self.s.popup_result = None;
                Some(index)
            }
            _ => None,
        }
    }

    /// A vertical scroll area: returns how far it's scrolled. Draw the content shifted up by
    /// that much, then call `end_scroll` with the content's height.
    pub fn begin_scroll(&mut self, id: Id, r: Rect) -> f32 {
        let offset = *self.s.scroll.get(&id).unwrap_or(&0.0);
        self.clip(Some(r));
        offset
    }

    pub fn end_scroll(&mut self, id: Id, r: Rect, content_height: f32) {
        self.clip(None);
        let max = (content_height - r.h).max(0.0);
        let mut offset = *self.s.scroll.get(&id).unwrap_or(&0.0);
        if self.hover(r) {
            offset -= self.e.mouse_wheel().y * 24.0;
        }
        offset = offset.clamp(0.0, max);
        self.s.scroll.insert(id, offset);
        if max > 0.0 {
            let bar_h = (r.h * r.h / content_height).max(20.0);
            let y = r.y + (r.h - bar_h) * offset / max;
            self.rect(Rect::new(r.x + r.w - 4.0, y, 3.0, bar_h), theme::BUTTON_HOVER);
        }
    }

    pub fn set_scroll(&mut self, id: Id, offset: f32) {
        self.s.scroll.insert(id, offset);
    }

    /// Draws the open menu and tooltip on top of everything. Call last each frame.
    pub fn finish(&mut self) {
        self.s.popup_rect = None;
        if let Some(popup) = self.s.popup.take() {
            let size = self.e.window_size();
            let h = popup.options.len() as f32 * ROW + 4.0;
            let mut y = popup.anchor.y + popup.anchor.h;
            if y + h > size.y {
                y = (popup.anchor.y - h).max(0.0);
            }
            let x = popup.anchor.x.min(size.x - popup.width);
            let r = Rect::new(x, y, popup.width, h);
            self.rect(Rect::new(r.x + 2.0, r.y + 3.0, r.w, r.h), Vec4::new(0.0, 0.0, 0.0, 0.35));
            self.rect(r, theme::HEADER);
            self.outline(r, theme::BORDER);
            let mut keep = true;
            for (i, option) in popup.options.iter().enumerate() {
                let row = Rect::new(r.x + 2.0, r.y + 2.0 + i as f32 * ROW, r.w - 4.0, ROW);
                let hovered = row.contains(self.mouse);
                if hovered {
                    self.rect(row, theme::ACCENT);
                }
                self.label(Rect::new(row.x + 8.0, row.y, row.w - 8.0, row.h), theme::TEXT, option);
                if hovered && self.e.mouse_released(MouseButton::Left) && self.s.active.is_none() {
                    self.s.popup_result = Some((popup.id, i));
                    keep = false;
                }
            }
            let clicked_outside = (self.e.mouse_pressed(MouseButton::Left) || self.e.mouse_pressed(MouseButton::Right))
                && !r.contains(self.mouse)
                && !popup.anchor.contains(self.mouse);
            if clicked_outside || self.e.key_pressed(Key::ESCAPE) {
                keep = false;
            }
            if keep {
                self.s.popup_rect = Some(r);
                self.s.popup = Some(popup);
            }
        }
        if let Some(tip) = self.s.tooltip.take() {
            let w = self.text_width(&tip) + 12.0;
            let size = self.e.window_size();
            let x = (self.mouse.x + 14.0).min(size.x - w);
            let r = Rect::new(x, self.mouse.y + 18.0, w, 20.0);
            self.rect(r, theme::BG);
            self.outline(r, theme::BORDER);
            self.label(Rect::new(r.x + 4.0, r.y, r.w, r.h), theme::TEXT, &tip);
        }
    }
}

pub fn format_number(v: f32) -> String {
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// Reads a number, or simple sums like "2*3" or "10/4+1".
pub fn eval(text: &str) -> Option<f32> {
    fn expr(s: &[char], i: &mut usize) -> Option<f32> {
        let mut v = term(s, i)?;
        while *i < s.len() && (s[*i] == '+' || s[*i] == '-') {
            let op = s[*i];
            *i += 1;
            let r = term(s, i)?;
            v = if op == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn term(s: &[char], i: &mut usize) -> Option<f32> {
        let mut v = atom(s, i)?;
        while *i < s.len() && (s[*i] == '*' || s[*i] == '/') {
            let op = s[*i];
            *i += 1;
            let r = atom(s, i)?;
            v = if op == '*' { v * r } else { v / r };
        }
        Some(v)
    }
    fn atom(s: &[char], i: &mut usize) -> Option<f32> {
        if *i < s.len() && s[*i] == '-' {
            *i += 1;
            return atom(s, i).map(|v| -v);
        }
        if *i < s.len() && s[*i] == '(' {
            *i += 1;
            let v = expr(s, i)?;
            if *i < s.len() && s[*i] == ')' {
                *i += 1;
            }
            return Some(v);
        }
        let start = *i;
        while *i < s.len() && (s[*i].is_ascii_digit() || s[*i] == '.') {
            *i += 1;
        }
        s[start..*i].iter().collect::<String>().parse().ok()
    }
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut i = 0;
    let v = expr(&chars, &mut i)?;
    (i == chars.len() && v.is_finite()).then_some(v)
}

/// Loads the first UI font that exists on this machine.
pub fn load_font(engine: &mut Engine) -> Result<FontId, String> {
    const FONTS: &[&str] = &[
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/Library/Fonts/Arial.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
        "C:/Windows/Fonts/arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    FONTS.iter()
        .find_map(|path| std::path::Path::new(path).exists().then(|| engine.load_font(path, 36.0).ok()).flatten())
        .ok_or_else(|| "Couldn't find a font to draw the editor with".to_string())
}
