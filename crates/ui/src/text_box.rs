//! The app's text box: egui's own ([`egui::TextEdit`]), and nothing more, for a text written from
//! left to right. For one with Hebrew or Arabic in it, egui is given a layout in reading order
//! ([`crate::bidi::editable`]); what it would do to the caret by counting characters (arrows,
//! Home, End, clicks, drags, the selection's colour) is done here, on what is drawn
//! ([`crate::caret`]). Typing, deleting, copying, pasting and undoing stay egui's, on the text in
//! the order it is stored. Every text box of the app is one of these (docs/dev/interface.md, "Text boxes and right
//! to left").
//!
//! Role: edit text (egui)

use std::ops::Range;
use std::sync::Arc;

use bicraft_render::bidi;
use egui::accesskit::{
    Action, ActionData, ActionRequest, TextDirection, TextPosition, TextSelection, TreeId,
};
use egui::epaint::text::LayoutJob;
use egui::os::OperatingSystem;
use egui::text::{CCursor, CCursorRange};
use egui::text_edit::{TextEditOutput, TextEditState};
use egui::{
    Atoms, Color32, Context, Event, FontSelection, Frame, Galley, Id, IntoAtoms, Key, KeyboardShortcut,
    Margin, Modifiers, Pos2, Rect, Response, Shape, Stroke, TextBuffer, TextStyle, Ui, Vec2, Widget, pos2,
};

use crate::bidi::Editable;
use crate::bidi_code::Code;
use crate::caret::{self, By, Place};

/// Gives the focus to the next text box drawn, its text selected, so that typing replaces it: for
/// the first box of a dialog, set just before it is drawn ([`focus_done`] after the last one).
pub fn focus_next(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("bicraft-focus-next-box"), true));
}

/// Forgets [`focus_next`]; whether it was still waiting for a box.
pub fn focus_done(ctx: &Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(Id::unique("bicraft-focus-next-box")))
        .unwrap_or(false)
}

type Layouter<'t> = &'t mut dyn FnMut(&Ui, &dyn TextBuffer, f32) -> Arc<Galley>;

/// [`egui::TextEdit`] with the caret and the selection where a text written from right to left is
/// drawn. It has the settings of egui's that the app uses, under the same names.
#[must_use = "add it with `ui.add` or `show`"]
pub struct TextEdit<'t> {
    text: &'t mut dyn TextBuffer,
    multiline: bool,
    id: Option<Id>,
    salt: Option<egui::IdSalt>,
    hint: Option<Atoms<'static>>,
    font: FontSelection,
    lock_focus: bool,
    code: Option<Code>,
    color: Option<Color32>,
    layouter: Option<Layouter<'t>>,
    password: bool,
    frame: Option<Frame>,
    margin: Option<Margin>,
    background: Option<Color32>,
    width: Option<f32>,
    rows: Option<usize>,
    min_size: Option<Vec2>,
    char_limit: Option<usize>,
    return_key: Option<Option<KeyboardShortcut>>,
}

impl<'t> TextEdit<'t> {
    pub fn singleline(text: &'t mut dyn TextBuffer) -> Self {
        Self {
            multiline: false,
            ..Self::multiline(text)
        }
    }

    pub fn multiline(text: &'t mut dyn TextBuffer) -> Self {
        Self {
            text,
            multiline: true,
            id: None,
            salt: None,
            hint: None,
            font: FontSelection::default(),
            lock_focus: false,
            code: None,
            color: None,
            layouter: None,
            password: false,
            frame: None,
            margin: None,
            background: None,
            width: None,
            rows: None,
            min_size: None,
            char_limit: None,
            return_key: None,
        }
    }

    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    pub fn id_salt(mut self, salt: impl egui::AsIdSalt) -> Self {
        self.salt = Some(egui::IdSalt::new(salt));
        self
    }

    pub fn hint_text(mut self, hint: impl IntoAtoms<'static>) -> Self {
        self.hint = Some(hint.into_atoms());
        self
    }

    pub fn font(mut self, font: impl Into<FontSelection>) -> Self {
        self.font = font.into();
        self
    }

    /// The monospace font, Tab typed, and a syntax that stays from left to right, as DAX is read.
    pub fn code_editor(mut self) -> Self {
        self.lock_focus = true;
        self.code = Some(Code::Dax);
        self.font(TextStyle::Monospace)
    }

    /// Whether Tab is typed in the box rather than moving the focus on.
    pub fn lock_focus(mut self, lock: bool) -> Self {
        self.lock_focus = lock;
        self
    }

    /// The syntax stays from left to right; only the strings, the names and the comments of the
    /// text have a direction of their own.
    pub(crate) fn code(mut self, code: Code) -> Self {
        self.code = Some(code);
        self
    }

    pub fn text_color(mut self, color: Color32) -> Self {
        self.color = Some(color);
        self
    }

    pub fn layouter(mut self, layouter: Layouter<'t>) -> Self {
        self.layouter = Some(layouter);
        self
    }

    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    pub fn frame(mut self, frame: Frame) -> Self {
        self.frame = Some(frame);
        self
    }

    pub fn margin(mut self, margin: impl Into<Margin>) -> Self {
        self.margin = Some(margin.into());
        self
    }

    pub fn background_color(mut self, color: Color32) -> Self {
        self.background = Some(color);
        self
    }

    pub fn desired_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn desired_rows(mut self, rows: usize) -> Self {
        self.rows = Some(rows);
        self
    }

    pub fn min_size(mut self, size: Vec2) -> Self {
        self.min_size = Some(size);
        self
    }

    pub fn char_limit(mut self, limit: usize) -> Self {
        self.char_limit = Some(limit);
        self
    }

    pub fn return_key(mut self, key: impl Into<Option<KeyboardShortcut>>) -> Self {
        self.return_key = Some(key.into());
        self
    }

    pub fn show(self, ui: &mut Ui) -> TextEditOutput {
        let types_tab = self.lock_focus;
        let mut out = self.show_box(ui);
        if focus_done(ui.ctx()) {
            let end = CCursor::new(out.galley.text().chars().count());
            let all = CCursorRange::two(CCursor::default(), end);
            out.state.cursor.set_char_range(Some(all));
            out.state.clone().store(ui.ctx(), out.response.response.id);
            out.response.response.request_focus();
        }
        if types_tab && out.response.response.has_focus() {
            crate::keyboard::types_tab(ui.ctx(), out.response.response.id);
        }
        out
    }

    fn show_box(mut self, ui: &mut Ui) -> TextEditOutput {
        if let Some(salt) = self.salt.take() {
            self.id.get_or_insert_with(|| ui.make_persistent_id(salt));
        }
        if !self.password && bidi::reorders(self.text.as_str()) {
            return self.show_ordered(ui);
        }
        let layouter = self.layouter.take();
        let one_line = !self.multiline;
        let mut edit = self.egui(layouter);
        if one_line && crate::widgets::thumb(ui) {
            edit = edit.align(egui::Align2::LEFT_CENTER);
        }
        let out = edit.show(ui);
        if bidi::reorders(out.galley.text()) {
            // the first letter written from right to left: in order from the next frame
            ui.ctx().request_repaint();
        }
        out
    }

    /// egui's text box, with these settings.
    fn egui<'a>(self, layouter: Option<Layouter<'a>>) -> egui::TextEdit<'a>
    where
        't: 'a,
    {
        let mut e = if self.multiline {
            egui::TextEdit::multiline(self.text)
        } else {
            egui::TextEdit::singleline(self.text)
        };
        e = e.font(self.font).password(self.password);
        if self.lock_focus {
            e = e.lock_focus(true);
        }
        if let Some(id) = self.id {
            e = e.id(id);
        }
        if let Some(hint) = self.hint {
            e = e.hint_text(hint);
        }
        if let Some(color) = self.color {
            e = e.text_color(color);
        }
        if let Some(layouter) = layouter {
            e = e.layouter(layouter);
        }
        if let Some(frame) = self.frame {
            e = e.frame(frame);
        }
        if let Some(margin) = self.margin {
            e = e.margin(margin);
        }
        if let Some(color) = self.background {
            e = e.background_color(color);
        }
        if let Some(width) = self.width {
            e = e.desired_width(width);
        }
        if let Some(rows) = self.rows {
            e = e.desired_rows(rows);
        }
        if let Some(size) = self.min_size {
            e = e.min_size(size);
        }
        if let Some(limit) = self.char_limit {
            e = e.char_limit(limit);
        }
        if let Some(key) = self.return_key {
            e = e.return_key(key);
        }
        e
    }

    /// The text box of a text with Hebrew or Arabic in it.
    fn show_ordered(mut self, ui: &mut Ui) -> TextEditOutput {
        let ctx = ui.ctx().clone();
        // the one egui gives a box without a name of its own
        let id = self.id.unwrap_or_else(|| ui.next_auto_id());
        let mut memory: Memory = ctx.data_mut(|d| d.get_temp(id)).unwrap_or_default();
        let mutable = self.text.is_mutable();
        let (code, multiline) = (self.code, self.multiline);
        let mut given = self.layouter.take();
        let format = PlainFormat::of(ui, &self.font, self.color, multiline);
        let mut last = memory.layout.take();
        let mut width = memory.wrap_width;
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, wrap: f32| -> Arc<Galley> {
            width = wrap;
            let galley = match &mut given {
                Some(given) => given(ui, text, wrap),
                None => format.layout(ui, text.as_str(), wrap),
            };
            if !bidi::reorders(text.as_str()) {
                return galley;
            }
            let e = ui.fonts_mut(|f| crate::bidi::editable(f, &galley, code, last.as_ref()));
            let galley = Arc::clone(&e.galley);
            last = Some(e);
            galley
        };

        // the keys that move the caret become selections egui is asked to make
        let before = TextEditState::load(&ctx, id).unwrap_or_default().cursor;
        let events = ctx.input(|i| i.events.clone());
        let pasted = mutable && paste_at_pointer(&ctx, ui, id, &events, &mut memory);
        if pasted || ctx.memory(|m| m.has_focus(id)) {
            let galley = layouter(ui, &*self.text, memory.wrap_width);
            let mut moves = Moves {
                os: ctx.os(),
                id,
                galley: &galley,
                range: before
                    .range(&galley)
                    .unwrap_or_else(|| CCursorRange::one(galley.end())),
                spot: memory.spot,
                x: memory.x,
                pasted_at: memory.pasted_at.take(),
            };
            let mut now = std::mem::take(&mut memory.later);
            now.extend(events.iter().cloned());
            let (now, later) = moves.translate(now);
            memory.spot = moves.spot;
            memory.x = moves.x;
            memory.composing = composing(&now, memory.composing);
            if !later.is_empty() {
                ctx.request_repaint();
            }
            memory.later = later;
            ctx.input_mut(|i| i.events = now);
        } else {
            memory.later.clear();
            memory.composing = false;
        }

        // egui draws the text; the caret and the selection are drawn here
        let style = Arc::clone(ui.style());
        ui.visuals_mut().text_cursor.stroke = Stroke::NONE;
        let mut out = self.egui(Some(&mut layouter)).show(ui);
        ui.set_style(style);
        ctx.input_mut(|i| i.events = events);
        memory.layout = last;
        memory.wrap_width = width;

        let origin = out.galley_pos - egui::vec2(out.galley.rect.left(), 0.0);
        memory.origin = Some(origin);
        // egui has changed its own copy when a part of the text is selected
        let galley = match &memory.layout {
            Some(e) if e.galley.text() == out.galley.text() => Arc::clone(&e.galley),
            _ => Arc::clone(&out.galley),
        };
        memory.pointer(ui, &mut out, before, origin, &galley);
        memory.paint(ui, &mut out, mutable, origin, &galley);
        describe(&ctx, id, origin, &galley);
        ctx.data_mut(|d| d.insert_temp(id, memory));
        out
    }
}

impl Widget for TextEdit<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        self.show(ui).response.response
    }
}

/// The format egui gives the text of a box that has no layouter.
struct PlainFormat {
    font: egui::FontId,
    color: Color32,
    line_height: f32,
    multiline: bool,
}

impl PlainFormat {
    fn of(ui: &Ui, font: &FontSelection, color: Option<Color32>, multiline: bool) -> Self {
        let font = font.clone().resolve(ui.style());
        let visuals = ui.visuals();
        let color = color
            .or(visuals.override_text_color)
            .unwrap_or_else(|| visuals.widgets.inactive.text_color());
        let line_height = ui.fonts_mut(|f| f.row_height(&font)) + ui.spacing().extra_text_line_spacing;
        Self {
            font,
            color,
            line_height,
            multiline,
        }
    }

    fn layout(&self, ui: &Ui, text: &str, wrap: f32) -> Arc<Galley> {
        let (text, font) = (text.to_owned(), self.font.clone());
        let mut job = if self.multiline {
            LayoutJob::simple(text, font, self.color, wrap)
        } else {
            LayoutJob::simple_singleline(text, font, self.color)
        };
        job.keep_trailing_whitespace = true;
        for s in &mut job.sections {
            s.format.line_height = Some(self.line_height);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    }
}

/// What a text box with Hebrew or Arabic in it keeps between frames.
#[derive(Clone, Default)]
struct Memory {
    layout: Option<Editable>,
    wrap_width: f32,
    /// Where the text was drawn.
    origin: Option<Pos2>,
    /// The cursor drawn beside the character after it ([`Place::before_next`]), if it still is there.
    spot: Option<CCursor>,
    /// Where the up and down arrows go, across the text.
    x: Option<f32>,
    /// What came after a change of the text and moves the caret over it: for the next frame, once
    /// the changed text is laid out.
    later: Vec<Event>,
    /// Whether an input method is composing: the selection is then what it composes.
    composing: bool,
    pasted_at: Option<Place>,
    drag: Option<Drag>,
    /// The last click: when, where, and how many in a row.
    click: Option<(f64, Pos2, u32)>,
    /// What was last drawn, and since when: the caret blinks from there.
    drawn: Option<(CCursorRange, bool)>,
    since: f64,
}

/// A selection being made with the pointer: by characters, words or lines, from the one pressed.
#[derive(Clone)]
struct Drag {
    clicks: u32,
    from: Range<usize>,
}

impl Memory {
    /// `c` as it is drawn.
    fn place(&self, galley: &Galley, c: CCursor) -> Place {
        Place {
            before_next: self.spot.is_some_and(|s| s.index == c.index),
            ..caret::place(galley, c)
        }
    }

    /// Clicks and drags. egui has read them on its own layout: its cursor is replaced.
    fn pointer(
        &mut self,
        ui: &Ui,
        out: &mut TextEditOutput,
        before: egui::text_selection::TextCursorState,
        origin: Pos2,
        galley: &Galley,
    ) {
        let r = &out.response.response;
        let Some(at) = r.interact_pointer_pos() else {
            return;
        };
        let mut cursor = before;
        if out.cursor_range.is_some() {
            cursor.set_char_range(out.cursor_range);
        }
        let (place, on) = caret::hit(galley, caret::in_galley(at, origin, galley));
        let to = caret::cursor(galley, place);
        let options = ui.ctx().options(|o| o.input_options);
        let (wait, slack) = (options.max_double_click_delay, options.max_click_dist);
        let (now, shift, pressed) = ui.input(|i| (i.time, i.modifiers.shift, i.pointer.any_pressed()));
        let clicks = match self.click {
            Some((then, there, n)) if now - then < wait && there.distance(at) < slack => n % 3 + 1,
            _ => 1,
        };
        let mut moved = None;
        if r.sense.senses_drag() && r.hovered() && pressed {
            let from = match cursor.range(galley) {
                Some(c) if shift => c.secondary.index.0..c.secondary.index.0,
                _ => unit(galley.text(), clicks, to, on),
            };
            moved = Some(Drag { clicks, from });
        } else if ui.is_being_dragged(r.id) {
            moved = self.drag.take();
        }
        if r.clicked() {
            self.click = Some((now, at, clicks));
        }
        if let Some(drag) = moved {
            let range = drag.to(galley.text(), to, on);
            self.spot = (place.before_next && range.primary.index == to.index).then_some(to);
            self.x = None;
            self.composing = false;
            cursor.set_char_range(Some(range));
            self.drag = Some(drag);
        }
        out.state.cursor = cursor;
        out.state.clone().store(ui.ctx(), r.id);
    }

    /// The selection, under the letters, and the caret.
    fn paint(
        &mut self,
        ui: &Ui,
        out: &mut TextEditOutput,
        mutable: bool,
        origin: Pos2,
        galley: &Arc<Galley>,
    ) {
        let ctx = ui.ctx();
        let r = &out.response.response;
        let id = r.id;
        let focused = ctx.memory(|m| m.has_focus(id));
        let range = out.state.cursor.range(galley).filter(|_| focused);
        let mut shown = Arc::clone(galley);
        if let Some(range) = range.filter(|r| !r.is_empty() && !self.composing) {
            let chars = range.as_sorted_char_range();
            select(&mut shown, chars.start.0..chars.end.0, ui.visuals());
        }
        let layer = ui.layer_id();
        ctx.graphics_mut(|g| {
            let list = g.entry(layer);
            let egui_drew = |s: &Shape| matches!(s, Shape::Text(t) if Arc::ptr_eq(&t.galley, &out.galley));
            let at = list
                .all_entries()
                .enumerate()
                .filter(|(_, s)| egui_drew(&s.shape))
                .last();
            if let Some(i) = at.map(|(i, _)| i) {
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                    if let Shape::Text(t) = &mut s.shape {
                        t.galley = Arc::clone(&shown);
                    }
                });
            }
        });
        crate::bidi::keep(ctx, id, Some(Arc::clone(&shown)));
        out.galley = shown;
        let Some(range) = range else { return };
        let place = self.place(galley, range.primary);
        let (now, window) = ui.input(|i| (i.time, i.focused));
        if r.changed() || self.drawn != Some((range, place.before_next)) {
            self.drawn = Some((range, place.before_next));
            self.since = now;
        }
        if mutable && window && r.enabled() {
            let mut at = caret::rect(galley, place).translate(origin.to_vec2());
            // egui's caret goes a little over its row
            at = at.expand(1.5);
            let painter = ui.painter_at(out.text_clip_rect.expand(1.0));
            egui::text_selection::visuals::paint_text_cursor(ui, &painter, at, now - self.since);
        }
    }
}

impl Drag {
    /// The selection once the pointer is at `to`, on character `on`.
    fn to(&self, text: &str, to: CCursor, on: usize) -> CCursorRange {
        let here = unit(text, self.clicks, to, on);
        let from = &self.from;
        if to.index.0 < from.start || here.end <= from.start && !from.is_empty() {
            CCursorRange::two(CCursor::new(from.end), cursor_of(to, here.start))
        } else if from.is_empty() || here.start >= from.end {
            CCursorRange::two(CCursor::new(from.start), cursor_of(to, here.end))
        } else {
            CCursorRange::two(CCursor::new(from.start), CCursor::new(from.end))
        }
    }
}

/// `to`, which knows its row, when it is at character `index`.
fn cursor_of(to: CCursor, index: usize) -> CCursor {
    if to.index.0 == index {
        to
    } else {
        CCursor::new(index)
    }
}

/// What so many clicks select, at cursor `to`, on character `on`.
fn unit(text: &str, clicks: u32, to: CCursor, on: usize) -> Range<usize> {
    match clicks {
        2 => caret::word_at(text, on),
        3 => caret::line_at(text, on),
        _ => to.index.0..to.index.0,
    }
}

/// Paints characters `chars` as selected, as egui does it.
fn select(galley: &mut Arc<Galley>, chars: Range<usize>, visuals: &egui::Visuals) {
    let places = caret::spans(galley, chars, true);
    let galley = Arc::make_mut(galley);
    for (i, x) in places {
        let Some(placed) = galley.rows.get_mut(i) else {
            continue;
        };
        let row = Arc::make_mut(&mut placed.row);
        let letters = row.visuals.glyph_vertex_range.clone();
        let mesh = &mut row.visuals.mesh;
        for letter in mesh.vertices.get_mut(letters).unwrap_or_default().chunks_mut(4) {
            let middle = letter.iter().map(|v| v.pos.x).sum::<f32>() / letter.len() as f32;
            if x.contains(&middle) {
                letter
                    .iter_mut()
                    .for_each(|v| v.color = visuals.selection.stroke.color);
            }
        }
        let rect = Rect::from_min_max(pos2(x.start, 0.0), pos2(x.end, row.size.y));
        let before = mesh.indices.len();
        mesh.add_colored_rect(rect, visuals.selection.bg_fill);
        // over the text's background and under its letters
        if let Some(over) = mesh.indices.get_mut(row.visuals.glyph_index_start..) {
            over.rotate_right((over.len() + row.visuals.glyph_index_start).saturating_sub(before));
        }
        row.visuals.mesh_bounds = mesh.calc_bounds();
    }
}

/// Whether an input method is composing after `events`.
fn composing(events: &[Event], was: bool) -> bool {
    events.iter().fold(was, |on, e| match e {
        Event::Ime(egui::ImeEvent::Preedit { text, .. }) => !text.is_empty(),
        Event::Ime(egui::ImeEvent::Commit(_))
        | Event::Text(_)
        | Event::PointerButton { pressed: true, .. } => false,
        _ => on,
    })
}

/// Whether the pointer's middle button pastes in box `id` (on Linux): it then takes the keyboard,
/// and the place is kept in `memory`.
fn paste_at_pointer(ctx: &Context, ui: &Ui, id: Id, events: &[Event], memory: &mut Memory) -> bool {
    let at = events.iter().find_map(|e| match e {
        Event::MiddleClickPaste { pos, .. } => Some(*pos),
        _ => None,
    });
    let (Some(at), Some(origin), Some(layout)) = (at, memory.origin, &memory.layout) else {
        return false;
    };
    if !ui.is_enabled() || !ctx.read_response(id).is_some_and(|r| r.contains_pointer()) {
        return false;
    }
    let from_window = ctx.layer_transform_from_global(ui.layer_id());
    let at = from_window.map_or(at, |t| t * at);
    let galley = &layout.galley;
    memory.pasted_at = Some(caret::hit(galley, caret::in_galley(at, origin, galley)).0);
    ctx.memory_mut(|m| m.request_focus(id));
    true
}

/// The caret of a box while the events of a frame are read.
struct Moves<'a> {
    os: OperatingSystem,
    id: Id,
    galley: &'a Galley,
    range: CCursorRange,
    spot: Option<CCursor>,
    x: Option<f32>,
    pasted_at: Option<Place>,
}

impl Moves<'_> {
    /// `events` with those that move the caret over the text as selections, and what has to wait:
    /// a move after the text changed needs its new layout.
    fn translate(&mut self, events: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
        let mut out = Vec::with_capacity(events.len());
        let mut changed = false;
        let mut events = events.into_iter();
        while let Some(e) = events.next() {
            match &e {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if self.moves(*key, *modifiers) => {
                    if changed {
                        return (out, std::iter::once(e).chain(events).collect());
                    }
                    let to = self.step(*key, *modifiers);
                    let from = if modifiers.shift { self.range.secondary } else { to };
                    out.push(self.select(from, to));
                }
                Event::MiddleClickPaste { text, .. } if self.pasted_at.is_some() => {
                    if let Some(place) = self.pasted_at.take() {
                        let at = caret::cursor(self.galley, place);
                        out.push(self.select(at, at));
                    }
                    out.push(Event::Paste(text.clone()));
                    changed = true;
                }
                _ => {
                    changed |= matches!(
                        e,
                        Event::Key { pressed: true, .. }
                            | Event::Text(_)
                            | Event::Paste(_)
                            | Event::Cut
                            | Event::Ime(_)
                            | Event::AccessKitActionRequest(_)
                    );
                    out.push(e);
                }
            }
        }
        (out, Vec::new())
    }

    /// Whether `key` moves the caret over what is drawn.
    fn moves(&self, key: Key, m: Modifiers) -> bool {
        match key {
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End => true,
            Key::P | Key::N | Key::A | Key::E => {
                self.os == OperatingSystem::Mac && m.ctrl && !m.shift && !m.command
            }
            _ => false,
        }
    }

    /// Where `key` takes the caret.
    fn step(&mut self, key: Key, m: Modifiers) -> CCursor {
        let g = self.galley;
        let from = self.place(self.range.primary);
        let x = self.x.take();
        let to = match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let right = key == Key::ArrowRight;
                if m.is_none() && !self.range.is_empty() {
                    let other = self.place(self.range.secondary);
                    if caret::is_left_of(g, from, other) == right {
                        other
                    } else {
                        from
                    }
                } else if m.alt || m.ctrl {
                    caret::beside(g, from, right, By::Word)
                } else if m.mac_cmd {
                    caret::row_side(g, from.row, right)
                } else {
                    caret::beside(g, from, right, By::Character)
                }
            }
            Key::Home | Key::End if m.ctrl => caret::edge(g, key == Key::End),
            Key::Home | Key::End | Key::A | Key::E => {
                caret::row_edge(g, from.row, matches!(key, Key::End | Key::E))
            }
            _ => {
                let down = matches!(key, Key::ArrowDown | Key::N);
                if m.command {
                    caret::edge(g, down)
                } else {
                    let x = x.unwrap_or_else(|| caret::rect(g, from).min.x);
                    self.x = Some(x);
                    caret::vertical(g, from, x, down)
                }
            }
        };
        let at = caret::cursor(g, to);
        self.spot = to.before_next.then_some(at);
        at
    }

    fn place(&self, c: CCursor) -> Place {
        Place {
            before_next: self.spot.is_some_and(|s| s.index == c.index),
            ..caret::place(self.galley, c)
        }
    }

    /// The selection from `from` to `to`, as a screen reader asks egui for one: the only event that
    /// sets it.
    fn select(&mut self, from: CCursor, to: CCursor) -> Event {
        self.range = CCursorRange::two(from, to);
        let position = |c: CCursor| {
            let at = self.galley.layout_from_cursor(c);
            text_position(self.id, at.row, at.column.0)
        };
        Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetTextSelection,
            target_tree: TreeId::ROOT,
            target_node: self.id.accesskit_id(),
            data: Some(ActionData::SetTextSelection(TextSelection {
                anchor: position(from),
                focus: position(to),
            })),
        })
    }
}

/// The characters of a row that egui gives one node of the accessibility tree.
const RUN: usize = 255;

/// Column `column` of row `row` of box `id` in the accessibility tree, as egui names its nodes.
fn text_position(id: Id, row: usize, column: usize) -> TextPosition {
    let run = column.saturating_sub(1) / RUN;
    TextPosition {
        node: id.with(row).with(run).accesskit_id(),
        character_index: column - run * RUN,
    }
}

/// egui gives the accessibility tree the text and the selection in the order they are stored; this
/// adds the direction of each row, and where its characters are.
fn describe(ctx: &Context, id: Id, origin: Pos2, galley: &Galley) {
    for (i, row) in galley.rows.iter().enumerate() {
        let from_right = caret::row_side(galley, i, false).column > 0;
        for (n, glyphs) in row.glyphs.chunks(RUN).enumerate() {
            let sides = |g: &egui::epaint::text::Glyph| {
                let end = g.pos.x + g.advance_width;
                (g.pos.x.min(end), g.pos.x.max(end))
            };
            let left = glyphs.iter().map(|g| sides(g).0).fold(f32::INFINITY, f32::min);
            let right = glyphs
                .iter()
                .map(|g| sides(g).1)
                .fold(f32::NEG_INFINITY, f32::max);
            let place = |g: &egui::epaint::text::Glyph| {
                let (a, b) = sides(g);
                if from_right { right - b } else { a - left }
            };
            let mut positions: Vec<f32> = glyphs.iter().map(place).collect();
            let mut widths: Vec<f32> = glyphs.iter().map(|g| g.advance_width.abs()).collect();
            // the line break is a character of the last node, when it has room for it
            if row.ends_with_newline && glyphs.len() < RUN {
                positions.push(right - left);
                widths.push(0.0);
            }
            let corner = (origin + row.pos.to_vec2()).to_vec2();
            let at = Rect::from_min_max(pos2(left, 0.0), pos2(right, row.height())).translate(corner);
            ctx.accesskit_node_builder(id.with(i).with(n), |node| {
                node.set_text_direction(if from_right {
                    TextDirection::RightToLeft
                } else {
                    TextDirection::LeftToRight
                });
                node.set_character_positions(positions);
                node.set_character_widths(widths);
                node.set_bounds(egui::accesskit::Rect {
                    x0: at.min.x.into(),
                    y0: at.min.y.into(),
                    x1: at.max.x.into(),
                    y1: at.max.y.into(),
                });
            });
        }
    }
}
