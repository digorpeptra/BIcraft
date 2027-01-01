//! Data points from the keyboard (docs/dev/interface.md "Moving the focus"): with a visual selected on the
//! canvas, Ctrl+Right enters its data points; the arrows move between them (in the order the hit
//! map records them), Enter or Space selects the focused one, Ctrl+Space adds it to the
//! selection, Escape clears the visual's selection and leaves. The focused point has a ring in the
//! theme's `focus` token and shows its tooltip. A selection is the hit's own `view.interact`
//! action, the one a click sends; the focus is view state (egui memory). The status bar, a polite
//! live region, says the point reached (its tooltip's rows and its place) and, once the page
//! shows it, how many points are selected: once each, when a key changed them.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use bicraft_render::PageImage;
use egui::{Context, Id, Key, Modifiers, Rect, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::theme::Tokens;

/// Most data points the keyboard walks through in one visual: those of a scatter chart, and the words under it.
const MAX_TARGETS: usize = bicraft_render::crowd::MANY + 10;

fn id() -> Id {
    Id::unique("bicraft-point-focus")
}

/// Whether Ctrl+Right enters something of `visual`: a slicer's items or data points.
pub fn enters(app: &App, visual: &str) -> bool {
    crate::slicer_items::enters(app, visual) || !targets(app, visual).is_empty()
}

/// The focused data point: its visual and its index among the visual's points.
pub fn focus(ctx: &Context) -> Option<(String, usize)> {
    ctx.data(|d| d.get_temp::<(String, usize)>(id()))
}

fn set_focus(ctx: &Context, f: Option<(String, usize)>) {
    ctx.data_mut(|d| match f {
        Some(f) => {
            d.insert_temp(id(), f);
        }
        None => {
            d.remove::<(String, usize)>(id());
        }
    });
}

/// One data point of a visual: the click's action, the bounds of its first region (report
/// pixels) and its tooltip.
#[derive(Debug, Clone)]
pub struct Target {
    pub action: Arc<Value>,
    pub ctrl: bool,
    pub bounds: (f32, f32, f32, f32),
    pub tip: Vec<(String, String)>,
    /// The tooltip's head and each row's series colour (a line chart's, `Hit::tip_head`).
    pub tip_head: Option<String>,
    pub tip_marks: Vec<Option<[u8; 3]>>,
    /// A line chart's point: its category's stop (`Hit::stop`), whose tooltip it shows.
    pub stop: Option<(u32, u32)>,
}

/// The distinct `select` actions of `visual` on the page shown (a point, not the background), and the
/// marks of events over a line chart, which select nothing (`open_link`: Enter opens the event's link), and the
/// words under a scatter chart that draw its points the other way.
///
/// Listed once for a drawing of the page: the keys, the ring and the tooltip of a focused point ask at every
/// frame, for thousands of points in one chart.
pub fn targets(app: &App, visual: &str) -> Arc<[Target]> {
    if app.shell.view_only {
        return Arc::default();
    }
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Arc::default();
    };
    let is_of = |of: &Weak<PageImage>| std::ptr::eq(of.as_ptr(), Arc::as_ptr(img));
    if let Ok(kept) = app.points.try_borrow()
        && kept.of.as_ref().is_some_and(is_of)
        && let Some(list) = kept.lists.get(visual)
    {
        return Arc::clone(list);
    }
    let list: Arc<[Target]> = listed(img, visual).into();
    if let Ok(mut kept) = app.points.try_borrow_mut() {
        if !kept.of.as_ref().is_some_and(is_of) {
            *kept = KeptTargets {
                of: Some(Arc::downgrade(img)),
                lists: HashMap::new(),
            };
        }
        kept.lists.insert(visual.to_string(), Arc::clone(&list));
    }
    list
}

/// The lists already made ([`targets`]), by visual, and the drawing they are of, not kept for them.
#[derive(Default)]
pub(crate) struct KeptTargets {
    of: Option<Weak<PageImage>>,
    lists: HashMap<String, Arc<[Target]>>,
}

/// [`targets`], listed from the drawing.
fn listed(img: &PageImage, visual: &str) -> Vec<Target> {
    let mut out: Vec<Target> = Vec::new();
    let mut seen: HashSet<&Value> = HashSet::new();
    for h in img.hits.iter().filter(|h| h.visual == visual) {
        let (action, ctrl) = match &h.action {
            bicraft_render::hits::HitAction::Send { action, ctrl } => (action, ctrl),
            bicraft_render::hits::HitAction::Menu(m) => {
                if let Some(url) = event_link(m) {
                    out.push(Target {
                        action: Arc::new(json!({"action": OPEN_LINK, "url": url})),
                        ctrl: false,
                        bounds: h.shape.bounds(),
                        tip: h.tip.clone(),
                        tip_head: None,
                        tip_marks: Vec::new(),
                        stop: None,
                    });
                }
                continue;
            }
            _ => continue,
        };
        let selects = match action.get("action").and_then(Value::as_str) {
            Some("select") => !action.get("point").is_none_or(Value::is_null),
            Some("scatter_drawing") => true,
            _ => false,
        };
        if !selects || !seen.insert(action) {
            continue;
        }
        out.push(Target {
            action: action.clone(),
            ctrl: *ctrl,
            bounds: h.shape.bounds(),
            tip: h.tip.clone(),
            tip_head: h.tip_head.clone(),
            tip_marks: h.tip_marks.clone(),
            stop: h.stop,
        });
        if out.len() >= MAX_TARGETS {
            break;
        }
    }
    out
}

/// The app's own action of a mark of events: it opens the event's link, if it has one.
pub(crate) const OPEN_LINK: &str = "open_link";

/// The link of a mark of events (empty: none), `None` for another region.
pub(crate) fn event_link(menu: &Value) -> Option<&str> {
    let event = menu.get("kind").and_then(Value::as_str) == Some("event");
    event.then(|| menu.get("link").and_then(Value::as_str).unwrap_or(""))
}

/// Whether `t` selects data (a mark of events does not).
fn selects(t: &Target) -> bool {
    t.action.get("action").and_then(Value::as_str) == Some("select")
}

/// The action that selects `t`, with Ctrl or not.
fn action_of(t: &Target, ctrl: bool) -> Value {
    let mut a = Value::clone(&t.action);
    if t.ctrl
        && let Some(o) = a.as_object_mut()
    {
        o.insert("ctrl".into(), Value::Bool(ctrl));
    }
    a
}

/// `t` as the report in words offers it (`crate::outline`): what it is (empty: its tooltip says
/// nothing) and the action that adds it to the visual's selection, or takes it off.
pub fn worded(t: &Target) -> (String, Value) {
    (what(t).join(", "), action_of(t, true))
}

/// The rows of the tooltip of `t`.
fn what(t: &Target) -> Vec<String> {
    let rows = t.tip.iter().map(|(k, v)| {
        if k.trim().is_empty() {
            v.clone()
        } else {
            format!("{k}: {v}")
        }
    });
    t.tip_head.iter().cloned().chain(rows).collect()
}

/// `t`, point `i` of table or matrix `visual`, with its own cell before the rest of its row: a row
/// has a point per category, which would all read alike.
fn cell_first(app: &App, visual: &str, i: usize, t: &Target) -> Target {
    let mut t = t.clone();
    if let Some(own) = crate::cell_select::focused_text(app, visual, i)
        && let Some(at) = t.tip.iter().position(|row| *row == own)
    {
        let own = t.tip.remove(at);
        t.tip.insert(0, own);
    }
    t
}

/// What a screen reader is told of `t`, point `i` of `n`: the rows of its tooltip and its place.
fn spoken(l: Lang, t: &Target, i: usize, n: usize) -> String {
    let what = what(t);
    let place = crate::tr!(l, "{at} of {n}", "{at} sur {n}", at = i + 1, n);
    if what.is_empty() {
        crate::tr!(l, "Data point, {place}", "Point de données, {place}", place)
    } else {
        format!("{}, {place}", what.join(", "))
    }
}

/// A selection made from the keyboard, said once the page shows it: the visual, and the snapshot
/// of the page shown when the key was pressed.
#[derive(Debug, Clone)]
struct Said(String, u64);

fn said_id() -> Id {
    Id::unique("bicraft-point-said")
}

fn shown_seq(app: &App) -> u64 {
    app.shown.as_ref().map_or(0, |(k, _)| k.seq)
}

/// Has the points selected in `visual` said once a newer snapshot shows them ([`announce`]).
pub(crate) fn say_selected(app: &App, ctx: &Context, visual: &str) {
    let said = Said(visual.to_string(), shown_seq(app));
    ctx.data_mut(|d| d.insert_temp(said_id(), said));
}

/// Says how many points of the visual are selected, once a newer snapshot shows it.
pub(crate) fn announce(app: &mut App, ctx: &Context) {
    let Some(Said(visual, seq)) = ctx.data(|d| d.get_temp::<Said>(said_id())) else {
        return;
    };
    if shown_seq(app) == seq {
        return;
    }
    ctx.data_mut(|d| d.remove::<Said>(said_id()));
    let n = app
        .loaded
        .as_ref()
        .and_then(|d| {
            d.snap
                .pointer(&format!("/report/pages/{}/visuals", app.active_page()))?
                .as_array()?
                .iter()
                .find(|v| v.get("name").and_then(Value::as_str) == Some(visual.as_str()))?
                .pointer("/interaction/selected")
                .and_then(|x| {
                    // (past a thousand the snapshot lists the first ones and says how many)
                    let count = x.get("count").and_then(Value::as_u64);
                    let count = count.and_then(|n| usize::try_from(n).ok());
                    count.or_else(|| x.get("points")?.as_array().map(Vec::len))
                })
        })
        .unwrap_or(0);
    app.status = crate::tr!(app.lang, "Selected points: {n}", "Points sélectionnés : {n}", n);
}

/// The canvas keys of the data points; true when a key was taken (the arrows then do not move
/// the visual).
pub fn keys(app: &mut App, ui: &Ui) -> bool {
    let ctx = ui.ctx().clone();
    announce(app, &ctx);
    let selected = app.cmd.visual.as_ref().map(|v| v.visual.clone());
    let Some(visual) = selected else {
        set_focus(&ctx, None);
        return false;
    };
    let now = focus(&ctx).filter(|(v, _)| *v == visual);
    let Some((_, at)) = now else {
        set_focus(&ctx, None);
        if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::ArrowRight)) {
            // a slicer's items (crate::slicer_items)
            if crate::slicer_items::enter(app, &ctx, &visual) {
                return true;
            }
            let list = targets(app, &visual);
            if let Some(t) = list.first() {
                app.status = spoken(app.lang, &cell_first(app, &visual, 0, t), 0, list.len());
                set_focus(&ctx, Some((visual, 0)));
                ctx.request_repaint();
            } else {
                app.status = app
                    .lang
                    .t(
                        "This visual has no data point to select",
                        "Ce visuel n'a aucun point de données à sélectionner",
                    )
                    .to_string();
            }
            return true;
        }
        return false;
    };
    let list = targets(app, &visual);
    let n = list.len();
    if n == 0 {
        set_focus(&ctx, None);
        return false;
    }
    let at = at.min(n - 1);
    let mut taken = false;
    let mut to = at;
    let right = if app.reads_rtl(&visual) { -1i64 } else { 1 };
    for (key, step) in [
        (Key::ArrowLeft, -right),
        (Key::ArrowUp, -1),
        (Key::ArrowRight, right),
        (Key::ArrowDown, 1),
    ] {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            let next = (to as i64 + step).rem_euclid(n as i64);
            to = usize::try_from(next).unwrap_or(0);
            taken = true;
        }
    }
    let add = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Space));
    let pick = !add
        && ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Space)
        });
    let leave = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    if let Some(t) = list.get(to)
        && (add || pick)
    {
        if selects(t) {
            let said = Said(visual.clone(), shown_seq(app));
            ctx.data_mut(|d| d.insert_temp(said_id(), said));
        }
        app.interact(action_of(t, add));
        taken = true;
    }
    if leave {
        if let Some(t) = list.iter().find(|t| selects(t)) {
            let mut a = Value::clone(&t.action);
            if let Some(o) = a.as_object_mut() {
                o.insert("point".into(), Value::Null);
                o.remove("points");
                o.remove("ctrl");
            }
            let said = Said(visual, shown_seq(app));
            ctx.data_mut(|d| d.insert_temp(said_id(), said));
            app.interact(a);
        }
        set_focus(&ctx, None);
        ctx.request_repaint();
        return true;
    }
    if to != at
        && let Some(t) = list.get(to)
    {
        app.status = spoken(app.lang, &cell_first(app, &visual, to, t), to, n);
    }
    if to != at || taken {
        set_focus(&ctx, Some((visual, to)));
        ctx.request_repaint();
    }
    taken
}

/// The ring around the focused data point and its tooltip, over the page at `rect` (`zoom`
/// screen points per report pixel).
pub fn paint(app: &App, ui: &Ui, rect: Rect, zoom: f32) {
    let Some((visual, at)) = focus(ui.ctx()) else {
        return;
    };
    let list = targets(app, &visual);
    let Some(t) = list.get(at.min(list.len().saturating_sub(1))) else {
        return;
    };
    let (x, y, w, h) = t.bounds;
    let r = Rect::from_min_size(
        pos2(rect.min.x + x * zoom, rect.min.y + y * zoom),
        vec2((w * zoom).max(2.0), (h * zoom).max(2.0)),
    )
    .expand(2.0);
    let stop = app
        .shown
        .as_ref()
        .and_then(|(_, img)| img.as_ref().ok())
        .zip(t.stop)
        .and_then(|(img, (p, s))| {
            let plot = img.plots.get(usize::try_from(p).ok()?)?;
            Some((plot, plot.stops.get(usize::try_from(s).ok()?)?))
        });
    crate::data_tip::guide(ui, rect, zoom, stop);
    let tok = Tokens::get(ui.ctx());
    ui.painter()
        .rect_stroke(r, 2.0, Stroke::new(2.0, tok.focus), StrokeKind::Outside);
    if t.tip.is_empty() {
        return;
    }
    let look = app
        .loaded
        .as_ref()
        .map(|l| crate::data_tip::look(&l.snap))
        .unwrap_or_default();
    let rtl = app.reads_rtl(&visual);
    let tip = match stop {
        Some((_, s)) => crate::data_tip::Tip {
            head: s.head.as_deref(),
            rows: &s.rows,
            marks: &s.marks,
            rtl,
        },
        None => crate::data_tip::Tip {
            head: t.tip_head.as_deref(),
            rows: &t.tip,
            marks: &t.tip_marks,
            rtl,
        },
    };
    crate::data_tip::show_at(
        ui.ctx(),
        Id::unique("bicraft-point-tip"),
        r.right_bottom() + vec2(4.0, 4.0),
        &look,
        tip,
    );
}
