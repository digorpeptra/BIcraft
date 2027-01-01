//! The visual header's reader tools, as Power BI Desktop offers them (docs/dev/desktop.md, "Focus
//! mode, Show as a table, Sort and Spotlight"): **focus mode** shows one visual alone, filling the canvas,
//! with a Back to report button; **Show as a table** shows it in focus with its data as a table
//! under it or beside it, as the reader chooses; **Spotlight** dims the page's other visuals (`view.interact` `spotlight`; Escape
//! or a click outside the visual ends it); the **Sort axis** menu sorts it by one of its fields
//! (`visual.set_sort` when the report can be edited, the reader's `view.interact` `sort`, which
//! leaves the report alone, for a reader), or by several, each added with Shift, and removes the
//! sort.
//!
//! Focus mode and Show as a table are the reader's view state: `view.interact` `focus` and
//! `show_table` set it in the engine (so MCP and the CLI reach it too), the snapshot's
//! `interaction.focus` / `show_table` say what to draw, and the report and the files never
//! change. The page drawn is a derived snapshot ([`snapshot`]): the
//! same report, the focused page holding only the visual, moved to fill the page, and for Show
//! as a table a table visual ([`TABLE_VISUAL`]) reading the same `data` (the visual's summarized
//! data, already evaluated under its filters, slicers and cross-filters; its rows past those the
//! snapshot gives are read in windows, `crate::visual_rows`). The renderer draws it as any page,
//! so the visual stays interactive: its clicks and tooltips are the page's (`view.interact`), its
//! header and menus the canvas's. The table's headers and rows are `crate::focus_table`'s: its
//! rows are the visual's data points, its headers sort the visual.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::Ui;
use serde_json::{Map, Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::ribbon::{self, VisualSel};
use crate::source::Loaded;
use crate::widgets::{self, Why};

/// The name of the data table drawn with a visual shown as a table (its headers and rows are
/// `crate::focus_table`'s; the canvas ignores its hits).
pub const TABLE_VISUAL: &str = "bicraft-focus-table";
/// Space around the focused visual, in report pixels.
const PAD: f64 = 8.0;
/// Space between the visual and its data table, in report pixels.
const GAP: f64 = 12.0;
/// Share of the page the visual takes above or before its data table.
const VISUAL_SHARE: f64 = 0.5;
/// Padding of the data table's rows, in report pixels.
const TABLE_ROW_PAD: f64 = 3.0;
/// Most columns of the data table.
pub(crate) const MAX_COLUMNS: usize = 200;
/// Most fields a visual is sorted by (the engine's cap).
const MAX_SORTS: usize = 10;
/// Text size of the data table under a visual shown as a table, in points.
const TABLE_PT: f64 = 14.0;
/// Most fields the Sort axis menu lists.
const MAX_SORT_FIELDS: usize = 40;

/// The visual shown in focus mode, whether its data table is shown with it, and whether that
/// table is beside the visual rather than under it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Focus {
    pub page: String,
    pub visual: String,
    pub table: bool,
    pub beside: bool,
}

impl Focus {
    /// The render cache's view key of this layout: never 0 (the page itself).
    pub fn view_key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        h.finish() | 1
    }
}

/// The derived snapshot last built: (snapshot seq, focus) and the snapshot to draw.
#[derive(Default)]
pub struct FocusCache {
    built: Option<((u64, Focus, Room), Loaded)>,
}

/// The room of the drawing (report pixels) where it is not the page's own: a phone's screen.
type Room = Option<(u64, u64)>;

fn room(app: &App) -> Room {
    crate::phone_visual::room(app).map(|(w, h)| (w as u64, h as u64))
}

/// The render cache's view key of the visual shown in focus mode, in the room it has.
pub(crate) fn view_key(app: &App) -> Option<u64> {
    let f = current(app)?;
    let Some(room) = room(app) else {
        return Some(f.view_key());
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&f, room).hash(&mut h);
    Some(h.finish() | 1)
}

/// Shows visual `visual` of page `page` in focus mode (with its data table when `table`):
/// `view.interact` `focus` or `show_table`; selects it (its header stays: More options, the
/// focus icon, the drill icons).
pub fn enter(app: &mut App, page: &str, visual: &str, table: bool) {
    let action = if table { "show_table" } else { "focus" };
    app.interact(json!({"action": action, "page": page, "visual": visual}));
    to_top(app);
    app.cmd.visual = Some(VisualSel {
        page: page.to_string(),
        visual: visual.to_string(),
    });
    app.cmd.more.clear();
    app.popup = None;
}

/// The data table shows its first rows again.
fn to_top(app: &mut App) {
    app.scroll.remove(TABLE_VISUAL);
}

/// Puts the data table beside the visual, or under it (`view.interact` `show_table` `layout`).
fn lay_out(app: &mut App, f: &Focus, beside: bool) {
    let layout = if beside { "beside" } else { "under" };
    app.interact(json!({"action": "show_table", "page": f.page, "visual": f.visual, "layout": layout}));
    let l = app.lang;
    app.status = if beside {
        l.t(
            "The table is beside the visual",
            "Le tableau est à côté du visuel",
        )
    } else {
        l.t("The table is under the visual", "Le tableau est sous le visuel")
    }
    .to_string();
}

/// Back to the report (`view.interact {action: "focus", visual: null}`), the visual still
/// selected.
pub fn exit(app: &mut App) {
    let page = current(app).map(|f| f.page);
    app.interact(json!({"action": "focus", "page": page, "visual": null}));
    app.popup = None;
}

/// The visual the snapshot shows in focus mode (`interaction.focus`, `interaction.show_table`).
pub fn current(app: &App) -> Option<Focus> {
    let i = app.loaded.as_ref()?.snap.get("interaction")?;
    let f = i.get("focus")?;
    Some(Focus {
        page: f.get("page")?.as_str()?.to_string(),
        visual: f.get("visual")?.as_str()?.to_string(),
        table: i.get("show_table").and_then(Value::as_bool) == Some(true),
        beside: i.get("table_layout").and_then(Value::as_str) == Some("beside"),
    })
}

/// The visual in spotlight (`interaction.spotlight`): (page, visual).
pub fn spotlight(app: &App) -> Option<(String, String)> {
    let s = app.loaded.as_ref()?.snap.pointer("/interaction/spotlight")?;
    Some((
        s.get("page")?.as_str()?.to_string(),
        s.get("visual")?.as_str()?.to_string(),
    ))
}

/// Ends the spotlight (`view.interact {action: "spotlight", visual: null}`).
pub fn end_spotlight(app: &mut App) {
    let page = spotlight(app).map(|s| s.0);
    app.interact(json!({"action": "spotlight", "page": page, "visual": null}));
}

/// Whether a visual is shown in focus mode.
pub fn active(app: &App) -> bool {
    current(app).is_some()
}

/// The snapshot to draw for the focus the snapshot shows on the active page: `None` without a
/// focus, or when its page is not the one shown or its visual is gone.
pub fn loaded(app: &mut App) -> Option<Loaded> {
    let f = current(app)?;
    let l = app.loaded.as_ref()?;
    let room = room(app);
    let key = (l.seq, f.clone(), room);
    if let Some((k, built)) = &app.focus_view.built
        && *k == key
    {
        return Some(built.clone());
    }
    // another visual's table starts at its first row
    if (app.focus_view.built.as_ref()).is_some_and(|((_, was, _), _)| was.visual != f.visual) {
        app.scroll.remove(TABLE_VISUAL);
    }
    match snapshot_in(&l.snap, app.active_page(), &f, room) {
        Some(mut s) => {
            // (on the colour it stood on, which a picture may have drawn)
            if room.is_some()
                && let Some(p) = s.pointer_mut(&format!("/report/pages/{}", app.active_page()))
                && let Some(p) = p.as_object_mut()
            {
                p.insert(
                    "background".into(),
                    json!(crate::phone_visual::ground(app).0.to_hex()),
                );
                p.insert("background_transparency".into(), json!(0));
            }
            let built = Loaded {
                snap: Arc::new(s),
                assets: Arc::clone(&l.assets),
                seq: l.seq,
            };
            app.focus_view.built = Some((key, built.clone()));
            Some(built)
        }
        None => {
            app.focus_view.built = None;
            None
        }
    }
}

fn num(v: &Value, k: &str, d: f64) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite() && *x > 0.0)
        .unwrap_or(d)
}

/// `snap` with page `page` showing focus `f`: only the visual, filling the page (less a small
/// margin), and for Show as a table a table of its data under it or beside it. `None` when page `page` is
/// not `f.page` or has no such visual (a group or a hidden visual is not focused).
pub fn snapshot(snap: &Value, page: usize, f: &Focus) -> Option<Value> {
    snapshot_in(snap, page, f, None)
}

/// [`snapshot`] in a room other than the page's: a phone's screen, whose texts are large enough to be read
/// there and whose table is under the visual upright, beside it on its side.
fn snapshot_in(snap: &Value, page: usize, f: &Focus, room: Room) -> Option<Value> {
    let p = snap.pointer(&format!("/report/pages/{page}"))?;
    if p.get("name")?.as_str()? != f.page {
        return None;
    }
    let (pw, ph) = match room {
        Some((w, h)) => (w as f64, h as f64),
        None => (
            num(p, "width", 1280.0).min(20_000.0),
            num(p, "height", 720.0).min(20_000.0),
        ),
    };
    let beside = room.map_or(f.beside, |_| pw > ph);
    let v = p
        .get("visuals")?
        .as_array()?
        .iter()
        .take(2000)
        .find(|v| v.get("name").and_then(Value::as_str) == Some(f.visual.as_str()))?;
    if !v.get("type").is_some_and(Value::is_string) || v.get("hidden").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let (w, h) = ((pw - 2.0 * PAD).max(1.0), (ph - 2.0 * PAD).max(1.0));
    let share = |all: f64| ((all - GAP) * VISUAL_SHARE).floor().max(1.0);
    let (vw, vh) = match (f.table, beside) {
        (false, _) => (w, h),
        (true, true) => (share(w), h),
        (true, false) => (w, share(h)),
    };
    let mut focused = v.clone();
    place(&mut focused, PAD, PAD, vw, vh, 0.0);
    if let Some(o) = focused.as_object_mut() {
        o.insert("parent_group".into(), Value::Null);
    }
    let mut list = vec![focused];
    if f.table {
        let mut t = data_table(v);
        if beside {
            place(&mut t, PAD + vw + GAP, PAD, (w - vw - GAP).max(1.0), h, 1.0);
        } else {
            place(&mut t, PAD, PAD + vh + GAP, w, (h - vh - GAP).max(1.0), 1.0);
        }
        list.push(t);
    }
    let mut out = snap.clone();
    let slot = out
        .pointer_mut(&format!("/report/pages/{page}"))?
        .as_object_mut()?;
    if room.is_some() {
        list.iter_mut().for_each(crate::recompose::legible);
        let culture = crate::recompose::culture(snap);
        list.iter_mut()
            .for_each(|v| crate::recompose::flat_names(v, &culture));
        // (the bar over it has its title)
        list.iter_mut().for_each(crate::recompose::untitled);
        for v in &mut list {
            crate::recompose::whole(v, vw);
        }
        // the page's own ground is all around the drawing, without its picture
        slot.insert("width".into(), json!(pw));
        slot.insert("height".into(), json!(ph));
        for k in ["background_image", "wallpaper", "vertical_alignment"] {
            slot.remove(k);
        }
    }
    slot.insert("visuals".into(), Value::Array(list));
    Some(out)
}

fn place(v: &mut Value, x: f64, y: f64, w: f64, h: f64, z: f64) {
    if let Some(o) = v.as_object_mut() {
        for (k, n) in [("x", x), ("y", y), ("width", w), ("height", h), ("z", z)] {
            o.insert(k.into(), json!(n));
        }
    }
}

/// `list` (a visual's fields or data columns) as a table's: all in its one role.
fn as_values(list: Option<&Value>) -> Value {
    Value::Array(
        list.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_COLUMNS)
            .map(|c| {
                let mut c = c.clone();
                if let Some(o) = c.as_object_mut() {
                    o.insert("role".into(), json!("Values"));
                }
                c
            })
            .collect(),
    )
}

/// A visual's `data` (the snapshot's, or a window of its rows) as its data table's.
pub(crate) fn table_data(mut data: Value) -> Value {
    if let Some(d) = data.as_object_mut() {
        let cols = as_values(d.get("columns"));
        d.insert("columns".into(), cols);
        // the visual's own levels, marks and decorations do not apply to the table
        for k in [
            "cell_styles",
            "totals",
            "subtotals",
            "highlights",
            "line_highlights",
            "categories",
            "multiples",
            "body",
            "error_bars",
            "anomalies",
            "row_colors",
        ] {
            d.remove(k);
        }
    }
    data
}

/// The field each data column of `v` shows, as `visual.set_sort` takes it, and whether it is a
/// measure or an aggregation (`None`: a column of no field that sorts the visual).
pub(crate) fn column_fields(v: &Value) -> Vec<Option<(String, bool)>> {
    let text = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let fields: Vec<&Value> = v
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_COLUMNS)
        .collect();
    v.pointer("/data/columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_COLUMNS)
        .map(|c| {
            let (name, role) = (text(c, "name"), text(c, "role"));
            // the field of the same name in the same role, else the first of that name
            let named = |f: &&&Value| {
                ["name", "label", "display_name", "text"]
                    .iter()
                    .any(|k| text(f, k) == name)
            };
            let f = fields
                .iter()
                .filter(named)
                .find(|f| text(f, "role") == role)
                .or_else(|| fields.iter().find(named))?;
            let kind = text(f, "kind");
            let field = text(f, "text");
            (matches!(kind.as_str(), "column" | "measure" | "aggregation") && !field.is_empty())
                .then_some((field, kind != "column"))
        })
        .collect()
}

/// A table visual showing the data of `v` (its columns in the visual's order, its rows as the
/// visual sorts them, its selected points), with no title.
fn data_table(v: &Value) -> Value {
    let data = table_data(v.get("data").cloned().unwrap_or(Value::Null));
    // the headers' arrows: the visual's sort, by data column
    let columns = column_fields(v);
    let sort: Vec<Value> = current_sorts(v)
        .iter()
        .filter_map(|(field, desc)| {
            let c = columns
                .iter()
                .position(|c| c.as_ref().is_some_and(|(f, _)| f == field))?;
            Some(json!({"column": c, "descending": desc}))
        })
        .collect();
    let mut t = Map::new();
    t.insert("name".into(), json!(TABLE_VISUAL));
    t.insert("type".into(), json!("tableEx"));
    t.insert("title".into(), Value::Null);
    t.insert("parent_group".into(), Value::Null);
    t.insert("hidden".into(), json!(false));
    t.insert("fields".into(), as_values(v.get("fields")));
    t.insert("data".into(), data);
    // its rows are the visual's points: they select in it, and fade as its marks do
    t.insert("points_of".into(), v.get("name").cloned().unwrap_or(Value::Null));
    if let Some(i) = v.get("interaction") {
        t.insert("interaction".into(), i.clone());
    }
    // text a little larger than a table's default: the grid is read, not glanced at
    t.insert(
        "format".into(),
        json!({"title": {"show": false},
               "table": {"font_size": TABLE_PT, "header_font_size": TABLE_PT,
                         "row_padding": TABLE_ROW_PAD, "head_hits": true, "totals": false,
                         "sort": sort}}),
    );
    Value::Object(t)
}

/// The bar above a focused visual: Back to report (Escape too), and for Show as a table where
/// the table goes and Remove sort.
pub fn bar(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        let r = widgets::small_button(
            ui,
            Icon::Back,
            l.t("Back to report", "Retour au rapport"),
            true,
            false,
        );
        if r.clicked() {
            exit(app);
        }
        let Some(f) = current(app).filter(|f| f.table) else {
            return;
        };
        ui.separator();
        for (beside, icon, label) in [
            (
                false,
                Icon::Table,
                l.t("Table under the visual", "Tableau sous le visuel"),
            ),
            (
                true,
                Icon::Column,
                l.t("Table beside the visual", "Tableau à côté du visuel"),
            ),
        ] {
            let r = widgets::small_button(ui, icon, label, true, f.beside == beside);
            widgets::switches(&r, f.beside == beside);
            if r.clicked() && f.beside != beside {
                lay_out(app, &f, beside);
            }
        }
        let sorted = visual_of(app, &f.visual).is_some_and(|v| !current_sorts(v).is_empty());
        if sorted && may_sort(app).is_ok() {
            ui.separator();
            if widgets::small_button(ui, Icon::Sort, unsort_label(app), true, false).clicked() {
                let ctx = ui.ctx().clone();
                send_sort(app, &ctx, &f.page, &f.visual, &[]);
            }
        }
    });
}

/// What removing the sort is called: a reader's own sort goes, the report's stays.
fn unsort_label(app: &App) -> &'static str {
    let l = app.lang;
    if app.reads_only() {
        l.t("Back to the report's sort", "Revenir au tri du rapport")
    } else {
        l.t("Remove sort", "Supprimer le tri")
    }
}

/// The focus icon of a visual's header: focus mode on, or back to the report when it is on.
pub fn header_button(app: &mut App, ui: &mut Ui, sel: &VisualSel) {
    let l = app.lang;
    let on = current(app).is_some_and(|f| f.page == sel.page && f.visual == sel.visual);
    let tip = if on {
        l.t("Exit focus mode", "Quitter le mode focus")
    } else {
        l.t("Focus mode", "Mode focus")
    };
    if widgets::icon_toggle(ui, Icon::Focus, tip, true, on).clicked() {
        if on {
            exit(app);
        } else {
            enter(app, &sel.page, &sel.visual, false);
        }
    }
}

/// The snapshot entry of visual `visual` on the page shown.
pub(crate) fn visual_of<'a>(app: &'a App, visual: &str) -> Option<&'a Value> {
    let l = app.loaded.as_ref()?;
    l.snap
        .pointer(&format!("/report/pages/{}/visuals", app.active_page()))?
        .as_array()?
        .iter()
        .take(2000)
        .find(|v| v.get("name").and_then(Value::as_str) == Some(visual))
}

/// Whether visual type `ty` is sorted along an axis (charts, tables, matrices): not cards,
/// gauges, slicers or the decorative types.
fn sortable_type(ty: &str) -> bool {
    let t = ty.to_ascii_lowercase();
    !(t.contains("slicer")
        || t.contains("card")
        || matches!(
            t.as_str(),
            "gauge"
                | "kpi"
                | "textbox"
                | "image"
                | "shape"
                | "basicshape"
                | "actionbutton"
                | "pagenavigator"
                | "bookmarknavigator"
                | "scriptvisual"
                | "pythonvisual"
                | "qnavisual"
        ))
}

/// The fields of `v` the Sort axis menu lists: (field text as `visual.set_sort` takes it,
/// label, whether it is a measure or aggregation).
fn sort_fields(v: &Value) -> Vec<(String, String, bool)> {
    let mut out: Vec<(String, String, bool)> = Vec::new();
    for f in v
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(200)
    {
        let kind = f.get("kind").and_then(Value::as_str).unwrap_or("");
        if !matches!(kind, "column" | "measure" | "aggregation") {
            continue;
        }
        let Some(text) = f.get("text").and_then(Value::as_str).filter(|t| !t.is_empty()) else {
            continue;
        };
        if out.iter().any(|(t, _, _)| t == text) {
            continue;
        }
        let label = f
            .get("display_name")
            .or_else(|| f.get("label"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| f.get("name").and_then(Value::as_str))
            .unwrap_or(text);
        out.push((text.to_string(), label.to_string(), kind != "column"));
        if out.len() >= MAX_SORT_FIELDS {
            break;
        }
    }
    out
}

/// The current sort of `v`, its first field first: (field text, descending), from the snapshot's
/// `sort`.
pub(crate) fn current_sorts(v: &Value) -> Vec<(String, bool)> {
    v.get("sort")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_SORTS)
        .filter_map(|s| {
            Some((
                s.get("field")?.as_str()?.to_string(),
                s.get("descending").and_then(Value::as_bool).unwrap_or(false),
            ))
        })
        .collect()
}

/// The current sort of `v` in words: each field's label and whether it is descending.
pub(crate) fn sort_words(v: &Value) -> Vec<(String, bool)> {
    let labels = sort_fields(v);
    current_sorts(v)
        .into_iter()
        .map(|(f, desc)| {
            let label = labels.iter().find(|(t, _, _)| *t == f).map(|(_, l, _)| l.clone());
            (label.unwrap_or(f), desc)
        })
        .collect()
}

/// The sort after `field` (a measure or an aggregation: `measure`) is added to `cur` with Shift:
/// last in its default direction (a measure descending, a column ascending), or its direction
/// turned when it is in the sort already.
fn added(cur: &[(String, bool)], field: &str, measure: bool) -> Vec<(String, bool)> {
    let mut out = cur.to_vec();
    if let Some(s) = out.iter_mut().find(|(f, _)| f == field) {
        s.1 = !s.1;
    } else if out.len() < MAX_SORTS {
        out.push((field.to_string(), measure));
    }
    out
}

/// The sort after a click on the header of `field`: by it alone, its direction turned when the
/// visual is sorted by it alone already; with Shift (`add`) see [`added`].
pub(crate) fn header_sort(
    cur: &[(String, bool)],
    field: &str,
    measure: bool,
    add: bool,
) -> Vec<(String, bool)> {
    match cur {
        [(f, _)] if f == field => added(cur, field, measure),
        _ if add => added(cur, field, measure),
        _ => vec![(field.to_string(), measure)],
    }
}

/// Whether a visual can be sorted here: by a reader in the view, else by the command.
pub(crate) fn may_sort(app: &App) -> Result<(), String> {
    // (reader actions go through App::interact, as focus mode and Spotlight do)
    if app.reads_only() {
        Ok(())
    } else {
        ribbon::state(app, "visual.set_sort")
    }
}

/// Sorts visual `visual` of page `page` by `sorts`, in turn; none removes its sort (a reader's
/// view goes back to the report's). The report is sorted (`visual.set_sort`), or a reader's view
/// only (`view.interact` `sort`).
pub(crate) fn send_sort(
    app: &mut App,
    ctx: &egui::Context,
    page: &str,
    visual: &str,
    sorts: &[(String, bool)],
) {
    let dir = |desc: bool| if desc { "desc" } else { "asc" };
    let mut p = json!({"page": page, "visual": visual, "field": null});
    if let Some(((field, desc), rest)) = sorts.split_first() {
        p["field"] = json!(field);
        p["direction"] = json!(dir(*desc));
        if !rest.is_empty() {
            p["then"] = rest
                .iter()
                .map(|(f, d)| json!({"field": f, "direction": dir(*d)}))
                .collect();
        }
    }
    to_top(app);
    crate::focus_table::say_sort(app, ctx);
    if app.reads_only() {
        p["action"] = json!("sort");
        app.interact(p);
    } else if let Some(c) = crate::registry::find("visual.set_sort") {
        // (as given: `invoke` opens the parameters form while one is left out)
        ribbon::send(app, c, p);
    }
}

/// The Visual tab's Show as a table: the selected visual with its data under it, or back to the
/// report.
pub fn table_button(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(sel) = app.cmd.visual.clone() else { return };
    let on = current(app).is_some_and(|f| f.table && f.page == sel.page && f.visual == sel.visual);
    let data = visual_of(app, &sel.visual).is_some_and(has_data);
    let label = l.t("Show as a table", "Afficher sous forme de tableau");
    let r = crate::widgets::toggle_button(ui, crate::icons::Icon::Table, label, data || on, on, true)
        .on_hover_text(l.t(
            "The visual with its data as a table",
            "Le visuel avec ses données en tableau",
        ));
    if r.clicked() {
        if on {
            exit(app);
        } else {
            enter(app, &sel.page, &sel.visual, true);
        }
    }
}

/// Whether Show as a table has something to show: a visual with fields that is not a slicer.
fn has_data(v: &Value) -> bool {
    let slicer = v
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.to_ascii_lowercase().contains("slicer"));
    let fields = v.get("fields").and_then(Value::as_array);
    !slicer && fields.is_some_and(|f| !f.is_empty())
}

/// The header menu's reader entries of visual `visual` (its More options and its right-click
/// menu): Show as a table, then Sort axis with the visual's fields and the two directions.
pub fn menu(app: &mut App, ui: &mut Ui, visual: &str) {
    let l = app.lang;
    let Some(v) = visual_of(app, visual).cloned() else {
        return;
    };
    let Some(ty) = v.get("type").and_then(Value::as_str).map(str::to_string) else {
        return;
    };
    let Some(page) = app.page_names().get(app.active_page()).map(|p| p.0.clone()) else {
        return;
    };
    // Focus mode (also the header's icon, which a visual at the page's top does not show)
    let focused = current(app).is_some_and(|f| f.page == page && f.visual == visual);
    let label = if focused {
        l.t("Exit focus mode", "Quitter le mode focus")
    } else {
        l.t("Focus mode", "Mode focus")
    };
    if ui.button(label).clicked() {
        if focused {
            exit(app);
        } else {
            enter(app, &page, visual, false);
        }
        ui.close();
    }
    // Spotlight: the page's other visuals fade (checked while it is on)
    let lit = spotlight(app).is_some_and(|(p, v)| p == page && v == visual);
    if ui.selectable_label(lit, l.t("Spotlight", "Projecteur")).clicked() {
        let target = if lit { Value::Null } else { json!(visual) };
        app.interact(json!({"action": "spotlight", "page": page, "visual": target}));
        ui.close();
    }
    // key influencers: BIcraft's own estimate instead of the placeholder (checked while on;
    // every key influencers visual of the view follows it)
    if ty == "keyDriversVisual" {
        let on = app
            .loaded
            .as_ref()
            .and_then(|l| l.snap.pointer("/interaction/key_influencers"))
            .and_then(Value::as_str)
            == Some("estimate");
        let label = l.t("Show BIcraft's estimate", "Afficher l'estimation de BIcraft");
        if ui.selectable_label(on, label).clicked() {
            let mode = if on { "placeholder" } else { "estimate" };
            app.interact(json!({"action": "key_influencers", "mode": mode}));
            ui.close();
        }
    }
    // Show as a table: a visual with data (not a slicer)
    if has_data(&v) {
        let on = current(app).is_some_and(|f| f.visual == visual && f.table);
        if ui
            .selectable_label(on, l.t("Show as a table", "Afficher sous forme de tableau"))
            .clicked()
        {
            if on {
                // off: the visual stays in focus, without its table
                app.interact(json!({"action": "show_table", "page": page, "visual": visual, "on": false}));
            } else {
                enter(app, &page, visual, true);
            }
            ui.close();
        }
    }
    let fields = sort_fields(&v);
    if sortable_type(&ty) && !fields.is_empty() {
        // a reader sorts the view only (view.interact sort); an editor sorts the report
        let st = may_sort(app);
        let cur = current_sorts(&v);
        let mut send: Option<Vec<(String, bool)>> = None;
        let shift = ui.input(|i| i.modifiers.shift);
        let r = ui.add_enabled_ui(st.is_ok(), |ui| {
            ui.menu_button(l.t("Sort axis", "Trier l'axe"), |ui| {
                ui.set_min_width(180.0);
                for (text, label, measure) in &fields {
                    let on = cur.iter().any(|(f, _)| f == text);
                    let r = ui
                        .selectable_label(on, crate::app::clip(label, 60))
                        .on_hover_text(l.t(
                            "Shift+click adds the field to the sort, or turns its direction",
                            "Maj+clic ajoute le champ au tri, ou inverse son sens",
                        ));
                    if r.clicked() {
                        // a measure sorts descending, a column ascending (the command's default)
                        send = Some(if shift {
                            added(&cur, text, *measure)
                        } else {
                            vec![(text.clone(), *measure)]
                        });
                        ui.close();
                    }
                }
                ui.separator();
                // the direction applies to the first sort field, else to the first measure
                // (the field a chart is sorted by when it has no sort of its own)
                let base = cur.first().map(|(f, _)| f.clone()).or_else(|| {
                    fields
                        .iter()
                        .find(|(_, _, m)| *m)
                        .or_else(|| fields.first())
                        .map(|(t, _, _)| t.clone())
                });
                for (desc, label) in [
                    (true, l.t("Sort descending", "Tri décroissant")),
                    (false, l.t("Sort ascending", "Tri croissant")),
                ] {
                    let on = cur.first().is_some_and(|(_, d)| *d == desc);
                    if ui.selectable_label(on, label).clicked()
                        && let Some(f) = &base
                    {
                        let rest = cur.iter().skip(1).cloned();
                        send = Some(std::iter::once((f.clone(), desc)).chain(rest).collect());
                        ui.close();
                    }
                }
                ui.separator();
                let unsort = egui::Button::new(unsort_label(app));
                let r = ui.add_enabled(!cur.is_empty(), unsort);
                if r.clicked() {
                    send = Some(Vec::new());
                    ui.close();
                } else if cur.is_empty() {
                    let why = l.t(
                        "the visual has no sort of its own",
                        "le visuel n'a pas de tri propre",
                    );
                    r.why_disabled(format!("{} {why}", unavailable(l)));
                }
            });
        });
        if let Err(why) = &st {
            r.response.why_disabled(format!("{} {why}", unavailable(l)));
        }
        if let Some(sorts) = send {
            ui.close();
            let ctx = ui.ctx().clone();
            send_sort(app, &ctx, &page, visual, &sorts);
        }
    }
    ui.separator();
}

fn unavailable(l: Lang) -> &'static str {
    l.t("Unavailable:", "Indisponible :")
}
