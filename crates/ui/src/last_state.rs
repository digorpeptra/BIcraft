//! A report opened shows what it last showed while its data loads (docs/dev/interface.md, "The last state of a
//! report"): the status bar says that the page is being updated, then that it is up to date, and a visual that has
//! nothing to show yet says that it loads. The engine marks what an earlier session kept
//! (`data.kept`, `bound_kept`, `crates/engine/src/preview_last.rs`).
//!
//! Role: render visual (ui)

use std::hash::{Hash as _, Hasher as _};

use egui::{Rect, RichText, Sense, Ui, vec2};
use serde_json::Value;

use crate::App;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets;

/// How long a page waits for its data before its visuals say so, in seconds: less is not read.
const PATIENCE: f64 = 0.4;
/// How long the status bar says that the page is up to date, in seconds.
const SAID: f64 = 3.0;
/// Most visuals looked at.
const MAX_VISUALS: usize = 2000;

/// What the page shown waits for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastState {
    /// The page shows values of an earlier session.
    updating: bool,
    /// When the last of them was replaced.
    done: Option<f64>,
    /// The page and since when some of its visuals have nothing to show.
    waits: Option<(usize, f64)>,
}

/// Whether visual `v` of a snapshot shows what an earlier session kept.
pub(crate) fn kept(v: &Value) -> bool {
    v.pointer("/data/kept").is_some() || v.get("bound_kept").is_some()
}

/// What identifies the data `d` of a visual: the same values are the same data, whether an earlier session kept them
/// or this one computed them, so what the person scrolled to or selected stays when they are replaced.
pub(crate) fn stamp(d: &Value) -> u64 {
    let kept = d.as_object().filter(|o| o.contains_key("kept"));
    let text = match kept {
        Some(o) => {
            let mut o = o.clone();
            o.shift_remove("kept");
            Value::Object(o).to_string()
        }
        None => d.to_string(),
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Whether visual `v` has fields, and nothing to show of them yet.
fn empty(v: &Value) -> bool {
    let bound = v
        .get("fields")
        .and_then(Value::as_array)
        .is_some_and(|f| !f.is_empty());
    bound && v.get("data").is_none_or(Value::is_null)
}

fn visuals(app: &App) -> Option<&Vec<Value>> {
    let page = app.active_page();
    let snap = &app.loaded.as_ref()?.snap;
    snap.pointer(&format!("/report/pages/{page}/visuals"))?.as_array()
}

/// The width the status bar leaves to [`status`] beside its message, in points.
pub fn room(app: &App) -> f32 {
    let s = &app.cmd.last_state;
    if s.updating || s.done.is_some() {
        190.0
    } else {
        0.0
    }
}

/// Whether [`status`] has something to say.
pub fn says(app: &App) -> bool {
    let s = &app.cmd.last_state;
    s.updating || s.done.is_some() || visuals(app).is_some_and(|v| v.iter().take(MAX_VISUALS).any(kept))
}

/// The status bar: the page is being updated, or has just been.
pub fn status(app: &mut App, ui: &mut Ui) {
    let updating = visuals(app).is_some_and(|v| v.iter().take(MAX_VISUALS).any(kept));
    let now = ui.input(|i| i.time);
    let s = &mut app.cmd.last_state;
    if s.updating && !updating {
        s.done = Some(now);
    }
    s.updating = updating;
    if updating {
        s.done = None;
    }
    let left = s.done.map(|at| SAID - (now - at)).filter(|left| *left > 0.0);
    if left.is_none() {
        s.done = None;
    }
    let l = app.lang;
    let (icon, text) = match (updating, left) {
        (true, _) => (Icon::Reload, l.t("Updating data…", "Mise à jour des données…")),
        (false, Some(left)) => {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
            (Icon::Check, l.t("Data up to date", "Données à jour"))
        }
        // (the region stays: a screen reader knows it before it speaks)
        (false, None) => (Icon::Check, ""),
    };
    let t = Tokens::of(app.prefs.theme);
    crate::keyboard::live_place(ui, "bicraft-status-data", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if !text.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                icons::paint(ui.painter(), r, icon, t.text_dim, false);
            }
            let r = ui.label(RichText::new(text).font(theme::font(12.0)).color(t.text_dim));
            crate::keyboard::live_region(ui.ctx(), r.id, text);
        });
    });
}

/// Says on each visual of the page drawn in `page` at `zoom` that has nothing to show yet that it loads.
pub fn paint(app: &mut App, ui: &mut Ui, page: Rect, zoom: f32) {
    let l = app.lang;
    let index = app.active_page();
    let shown = |v: &&Value| empty(v) && v.get("hidden").and_then(Value::as_bool) != Some(true);
    let places: Vec<(String, Rect)> = visuals(app)
        .into_iter()
        .flatten()
        .take(MAX_VISUALS)
        .filter(shown)
        .filter_map(|v| {
            let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
            let at = vec2(n("x")? as f32, n("y")? as f32) * zoom;
            let size = vec2(n("width")? as f32, n("height")? as f32) * zoom;
            let name = v.get("name").and_then(Value::as_str)?.to_string();
            Some((name, Rect::from_min_size(page.min + at, size)))
        })
        .collect();
    let now = ui.input(|i| i.time);
    let waits = &mut app.cmd.last_state.waits;
    if places.is_empty() {
        *waits = None;
        return;
    }
    let since = match *waits {
        Some((p, at)) if p == index => at,
        _ => now,
    };
    *waits = Some((index, since));
    let left = PATIENCE - (now - since);
    if left > 0.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    // a focused visual or the phone's page are drawn elsewhere than where the page places them
    if crate::focus::current(app).is_some() || crate::mobile::drawn(app) {
        return;
    }
    let text = l.t("Loading…", "Chargement…");
    for (name, r) in places {
        let r = r.intersect(ui.clip_rect());
        if r.width() < 80.0 || r.height() < 24.0 {
            continue;
        }
        // (under what the visual says of its data, which is in its middle)
        let y = (r.bottom() - 16.0).max(r.center().y);
        let at = Rect::from_center_size(egui::pos2(r.center().x, y), vec2(r.width().min(120.0), 20.0));
        let place = egui::UiBuilder::new()
            .scope_id(egui::Id::unique(("bicraft-visual-loads", name)))
            .max_rect(at)
            .layout(egui::Layout::top_down(egui::Align::Center));
        ui.scope_builder(place, |ui| widgets::pill(ui, text, None, true));
    }
}
