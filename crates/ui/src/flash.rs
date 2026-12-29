//! What another caller just changed, lit up for a moment: an agent or another editor of the
//! session edits the report or the model, and the visuals and tables it changed get an outline
//! that fades, on the page and on the Model view's cards. This window's own edits are not lit:
//! the person sees what they do.
//! Role: compare report (ui)

use std::collections::{BTreeMap, HashMap};

use egui::{Color32, CornerRadius, Painter, Rect, Stroke, StrokeKind, Ui, vec2};
use serde_json::Value;

use crate::App;
use crate::registry::{self, Effect};
use crate::theme::Tokens;

/// How long a change stays lit.
const SECS: f64 = 2.4;
/// Between two frames of the fade.
const FRAME: std::time::Duration = std::time::Duration::from_millis(50);
/// Most visuals and tables compared (a snapshot is capped too; this bounds a hostile one).
const MAX_COMPARED: usize = 20_000;

/// What a change was made to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Thing {
    /// A visual: its page and its name.
    Visual(String, String),
    Table(String),
}

/// The changes lit in a document.
#[derive(Debug, Default)]
pub struct Flash {
    /// Each change and when its light started (`None`: at the next frame).
    lit: HashMap<Thing, Option<f64>>,
    /// This window sent a command that changes the session, whose snapshot has not come yet.
    own: bool,
}

impl Flash {
    /// This window sends command `id`: what it changes is not news here.
    pub fn sent(&mut self, id: &str) {
        self.own |= registry::find(id).is_some_and(|c| c.effect != Effect::ReadOnly);
    }

    /// A command of this window failed: it changed nothing, the next change is another's.
    pub fn refused(&mut self) {
        self.own = false;
    }

    /// How strongly `thing` is lit at `now` (1 at first, then down to 0).
    fn strength(&mut self, thing: &Thing, now: f64) -> Option<f32> {
        let since = *self.lit.get_mut(thing)?.get_or_insert(now);
        let left = 1.0 - (now - since) / SECS;
        (left > 0.0).then_some(left.min(1.0) as f32)
    }

    /// Whether visual `visual` of page `page` is lit, or waits for its frame.
    #[cfg(test)]
    pub(crate) fn visual_lit(&self, page: &str, visual: &str) -> bool {
        self.lit
            .contains_key(&Thing::Visual(page.to_string(), visual.to_string()))
    }

    /// The tables lit now, and how strongly.
    pub fn tables(&mut self, ctx: &egui::Context) -> HashMap<String, f32> {
        let now = ctx.input(|i| i.time);
        let names: Vec<String> = self
            .lit
            .keys()
            .filter_map(|k| match k {
                Thing::Table(n) => Some(n.clone()),
                Thing::Visual(..) => None,
            })
            .collect();
        let lit: HashMap<String, f32> = names
            .into_iter()
            .filter_map(|n| Some((n.clone(), self.strength(&Thing::Table(n), now)?)))
            .collect();
        self.frame(ctx, now, !lit.is_empty());
        lit
    }

    /// Drops the lights that are out, and asks for the next frame of the fade.
    fn frame(&mut self, ctx: &egui::Context, now: f64, lit: bool) {
        self.lit.retain(|_, at| at.is_none_or(|at| now - at < SECS));
        if lit {
            ctx.request_repaint_after(FRAME);
        }
    }
}

/// The visuals and the tables of `snap`, by name.
fn things(snap: &Value) -> BTreeMap<(&str, &str), &Value> {
    fn list(v: Option<&Value>) -> &[Value] {
        v.and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }
    let mut out = BTreeMap::new();
    for p in list(snap.pointer("/report/pages")) {
        let Some(page) = p.get("name").and_then(Value::as_str) else {
            continue;
        };
        for v in list(p.get("visuals")) {
            if let Some(n) = v.get("name").and_then(Value::as_str)
                && out.len() < MAX_COMPARED
            {
                out.insert((page, n), v);
            }
        }
    }
    for t in list(snap.pointer("/model/tables")) {
        if let Some(n) = t.get("name").and_then(Value::as_str)
            && out.len() < MAX_COMPARED
        {
            // no page has an empty name
            out.insert(("", n), t);
        }
    }
    out
}

/// What a snapshot says of a visual from its values: it comes with them.
const OF_DATA: [&str; 5] = ["data", "data_state", "bound_pending", "bound_kept", "issues"];

/// Whether `a` and `b` differ; a visual whose data one of them does not have yet (still computed, or
/// kept from an earlier session) is compared without it and what is told from it.
fn differ(a: &Value, b: &Value) -> bool {
    let (Some(x), Some(y)) = (a.as_object(), b.as_object()) else {
        return a != b;
    };
    let no_data = |o: &serde_json::Map<String, Value>| {
        o.get("data")
            .is_none_or(|d| d.is_null() || d.get("kept").is_some())
    };
    let skip = no_data(x) || no_data(y);
    let same = |k: &String| (skip && OF_DATA.contains(&k.as_str())) || x.get(k) == y.get(k);
    !(x.keys().all(same) && y.keys().all(same))
}

/// Before `next` replaces the active document's snapshot: what it changed is lit, unless this
/// window's own command made it, another file was opened, or the session is the same (a slicer
/// or a page changes the view, not the session's revision).
pub fn note(app: &mut App, next: &Value) {
    let Some(old) = app.loaded.as_ref().map(|l| l.snap.clone()) else {
        return;
    };
    if old.get("revision") == next.get("revision") {
        return;
    }
    let own = std::mem::take(&mut app.cmd.flash.own);
    if own || old.pointer("/source/path") != next.pointer("/source/path") {
        return;
    }
    let before = things(&old);
    for (key, v) in things(next) {
        if before.get(&key).is_some_and(|o| !differ(o, v)) {
            continue;
        }
        let thing = match key {
            ("", table) => Thing::Table(table.to_string()),
            (page, visual) => Thing::Visual(page.to_string(), visual.to_string()),
        };
        app.cmd.flash.lit.insert(thing, None);
    }
}

/// The fading outline of a changed object at `r`, `strength` from 1 to 0.
pub fn outline(painter: &Painter, r: Rect, colour: Color32, strength: f32) {
    let radius = CornerRadius::same(3);
    painter.rect_filled(r, radius, colour.gamma_multiply(0.18 * strength));
    painter.rect_stroke(
        r,
        radius,
        Stroke::new(3.0, colour.gamma_multiply(strength)),
        StrokeKind::Outside,
    );
}

/// Outlines the changed visuals of the page drawn in `page_rect` at `zoom`.
pub fn paint(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) {
    if app.cmd.flash.lit.is_empty() {
        return;
    }
    let index = app.active_page();
    let Some(snap) = app.loaded.as_ref().map(|l| l.snap.clone()) else {
        return;
    };
    let Some(page) = snap.pointer(&format!("/report/pages/{index}")) else {
        return;
    };
    let now = ui.input(|i| i.time);
    let colour = Tokens::of(app.prefs.theme).accent;
    let page_name = page.get("name").and_then(Value::as_str).unwrap_or("");
    let mut any = false;
    for v in page
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = v.get("name").and_then(Value::as_str) else {
            continue;
        };
        let thing = Thing::Visual(page_name.to_string(), name.to_string());
        let Some(strength) = app.cmd.flash.strength(&thing, now) else {
            continue;
        };
        any = true;
        let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
        let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("width"), n("height")) else {
            continue;
        };
        let r = Rect::from_min_size(
            page_rect.min + vec2(x as f32, y as f32) * zoom,
            vec2(w as f32, h as f32) * zoom,
        );
        if r.max.x > r.min.x && r.max.y > r.min.y {
            outline(&ui.painter().with_clip_rect(ui.clip_rect()), r, colour, strength);
        }
    }
    app.cmd.flash.frame(ui.ctx(), now, any);
}
