//! The visual header's reader tools, as Power BI Desktop offers them (docs/dev/interface.md, "The visual header,
//! focus mode and drill"): **focus mode** shows one visual alone, filling the canvas,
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

/// The visual shown in focus mode, whether its data table is shown with it, whether that table is beside
/// the visual rather than under it, and how it lays a legend out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Focus {
    pub page: String,
    pub visual: String,
    pub table: bool,
    pub beside: bool,
    /// The table has a column for each value of the legend ([`by_series`]).
    pub series: bool,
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
    /// The reader asked for a column a series in the data tables.
    series: bool,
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

/// Whether visual `visual` has a legend its data table could lay out in columns.
fn has_legend(app: &App, visual: &str) -> bool {
    visual_of(app, visual)
        .and_then(|v| v.pointer("/data/columns")?.as_array())
        .is_some_and(|c| {
            c.iter()
                .any(|c| c.get("role").and_then(Value::as_str) == Some("Series"))
        })
}

/// Gives the data table a column for each value of the legend, or a row for each point again; refused, and
/// said so, where the rows are not all there or the legend has too many values.
fn lay_series(app: &mut App, f: &Focus) {
    let l = app.lang;
    let on = !f.series;
    let can = || {
        let v = visual_of(app, &f.visual)?;
        by_series(v, &table_data(v.get("data")?.clone()))
    };
    if on && can().is_none() {
        app.status = l
            .t(
                "The table keeps a row for each point: the legend has too many values, or rows are left to read",
                "Le tableau garde une ligne par point : la légende a trop de valeurs, ou des lignes restent à lire",
            )
            .to_string();
        return;
    }
    app.focus_view.series = on;
    to_top(app);
    app.status = match on {
        true => l.t(
            "The table has a column for each series",
            "Le tableau a une colonne par série",
        ),
        false => l.t(
            "The table has a row for each point",
            "Le tableau a une ligne par point",
        ),
    }
    .to_string();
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
        series: app.focus_view.series,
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
        // (a phone's screen is too narrow for a column a series)
        let mut t = data_table(v, f.series && room.is_none());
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

/// A column of the data table beside a visual whose legend is laid out in columns ([`by_series`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Origin {
    /// The column of the visual's data it shows.
    pub(crate) column: usize,
    /// The data column of the legend and the value of it this column is for.
    pub(crate) series: Option<(usize, Value)>,
}

/// Most columns a legend is laid out in: with more the table keeps a row for each point.
const MAX_SERIES_COLUMNS: usize = 40;

/// What a legend's value is written as over its column (`None`: not written the same way everywhere, a
/// date or a decimal number).
fn series_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if s.is_empty() => Some("(Blank)".into()),
        Value::String(s) => Some(s.clone()),
        Value::Null => Some("(Blank)".into()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.into()),
        Value::Number(n) if n.is_i64() => Some(n.to_string()),
        _ => None,
    }
}

/// The table data `data` (of a visual that has a legend) with a column for each value of the legend, a row
/// for each category; and where its columns come from. `None`: no legend after the categories and before
/// the values, rows left to read, more columns than are read at a glance, or two values for one cell.
fn by_series(v: &Value, data: &Value) -> Option<(Value, Vec<Origin>)> {
    // (the roles are the visual's: the table's columns are all in one)
    let columns = v.pointer("/data/columns")?.as_array()?;
    let is = |c: &Value, k: &str, x: &str| c.get(k).and_then(Value::as_str) == Some(x);
    let legends: Vec<usize> = (0..columns.len())
        .filter(|i| columns.get(*i).is_some_and(|c| is(c, "role", "Series")))
        .collect();
    let &[at] = legends.as_slice() else { return None };
    let after = at.checked_add(1)?;
    let grouped = |c: &Value| is(c, "kind", "column");
    if at == 0
        || columns.len() == after
        || !columns.iter().take(after).all(grouped)
        || columns
            .iter()
            .skip(after)
            .any(|c| grouped(c) || is(c, "kind", "sparkline"))
        || is(columns.get(at)?, "data_type", "dateTime")
        || data.get("truncated").and_then(Value::as_bool) != Some(false)
        || data.get("formats").is_some()
    {
        return None;
    }
    let rows = data.get("rows")?.as_array()?;
    let total = data.get("total_rows").and_then(Value::as_u64);
    if total.is_some_and(|n| u64::try_from(rows.len()) != Ok(n)) {
        return None;
    }
    // the legend's values, by the model's order when it has one, else by their text
    let mut series: Vec<(Value, String)> = Vec::new();
    for r in rows {
        let x = r.get(at)?;
        if !series.iter().any(|(s, _)| s == x) {
            series.push((x.clone(), series_text(x)?));
            if series.len() > MAX_SERIES_COLUMNS {
                return None;
            }
        }
    }
    let values = columns.len().checked_sub(after)?;
    if series.is_empty() || series.len().checked_mul(values)? > MAX_SERIES_COLUMNS {
        return None;
    }
    let keys = columns.get(at)?.get("sort_keys").and_then(Value::as_array);
    let key = |x: &Value| {
        let pair = keys?.iter().find(|p| p.get(0) == Some(x))?;
        pair.get(1)?.as_f64()
    };
    series.sort_by(|a, b| {
        let by_key = match (key(&a.0), key(&b.0)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => std::cmp::Ordering::Equal,
        };
        let by_value = match (a.0.as_i64(), b.0.as_i64()) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => a.1.to_lowercase().cmp(&b.1.to_lowercase()),
        };
        by_key.then(by_value)
    });
    let given = data.get("columns")?.as_array()?;
    let mut heads: Vec<Value> = given.get(..at)?.to_vec();
    let mut from: Vec<Origin> = (0..at).map(|column| Origin { column, series: None }).collect();
    for (x, text) in &series {
        for column in after..columns.len() {
            let mut c = given.get(column)?.clone();
            let own = ["caption", "name"].iter().find_map(|k| c.get(*k)?.as_str());
            let caption = match values {
                1 => text.clone(),
                _ => format!("{text} \u{2013} {}", own.unwrap_or("")),
            };
            // (its name still finds its field, whose format it has)
            c.as_object_mut()?.insert("caption".into(), json!(caption));
            heads.push(c);
            from.push(Origin {
                column,
                series: Some((at, x.clone())),
            });
        }
    }
    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut place: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut filled: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    for r in rows {
        let r = r.as_array()?;
        let category = r.get(..at)?;
        let line = *place
            .entry(Value::Array(category.to_vec()).to_string())
            .or_insert_with(|| {
                let mut line = category.to_vec();
                line.resize(heads.len(), Value::Null);
                out.push(line);
                out.len().saturating_sub(1)
            });
        let nth = series.iter().position(|(s, _)| Some(s) == r.get(at))?;
        let first = at.checked_add(nth.checked_mul(values)?)?;
        if !filled.insert((line, nth)) {
            return None;
        }
        for (k, x) in r.iter().skip(after).take(values).enumerate() {
            *out.get_mut(line)?.get_mut(first.checked_add(k)?)? = x.clone();
        }
    }
    let mut data = data.clone();
    let o = data.as_object_mut()?;
    o.insert("total_rows".into(), json!(out.len()));
    o.insert("columns".into(), Value::Array(heads));
    o.insert("rows".into(), json!(out));
    Some((data, from))
}

/// Where the columns of the data table drawn come from: empty when they are the visual's own.
pub(crate) fn table_from(app: &App) -> Vec<Origin> {
    let built = app.focus_view.built.as_ref().map(|(_, l)| &l.snap);
    let read = |c: &Value| -> Option<Origin> {
        Some(Origin {
            column: usize::try_from(c.get("column")?.as_u64()?).ok()?,
            series: match c.get("series").and_then(Value::as_u64) {
                Some(at) => Some((usize::try_from(at).ok()?, c.get("value")?.clone())),
                None => None,
            },
        })
    };
    built
        .and_then(|s| {
            s.pointer(&format!("/report/pages/{}/visuals", app.active_page()))?
                .as_array()
        })
        .into_iter()
        .flatten()
        .filter(|v| v.get("name").and_then(Value::as_str) == Some(TABLE_VISUAL))
        .filter_map(|v| v.get("from")?.as_array())
        .flatten()
        .filter_map(read)
        .collect()
}

/// A table visual showing the data of `v` (its columns in the visual's order, its rows as the
/// visual sorts them, its selected points), with no title; `wide`: a legend is laid out in columns
/// ([`by_series`]).
fn data_table(v: &Value, wide: bool) -> Value {
    let data = table_data(v.get("data").cloned().unwrap_or(Value::Null));
    let (data, from) = match wide.then(|| by_series(v, &data)).flatten() {
        Some((data, from)) => (data, from),
        None => (data, Vec::new()),
    };
    // the headers' arrows: the visual's sort, by data column (a legend's columns have none: the visual is
    // sorted by the whole of a measure, not by one of them)
    let mut columns = column_fields(v);
    if let Some(at) = from.iter().position(|f| f.series.is_some()) {
        columns.truncate(at);
    }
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
    if !from.is_empty() {
        let from: Vec<Value> = from
            .into_iter()
            .map(|f| match f.series {
                Some((at, x)) => json!({"column": f.column, "series": at, "value": x}),
                None => json!({"column": f.column}),
            })
            .collect();
        t.insert("from".into(), Value::Array(from));
    }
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
        if has_legend(app, &f.visual) {
            let label = l.t("One column per series", "Une colonne par série");
            let r = widgets::small_button(ui, Icon::Grid, label, true, f.series);
            widgets::switches(&r, f.series);
            if r.clicked() {
                lay_series(app, &f);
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

/// The entries of Sort axis: the visual's `fields`, the two directions, and `unsort`, which takes its sort off;
/// the sort the one clicked asks for.
fn sort_items(
    ui: &mut Ui,
    fields: &[(String, String, bool)],
    cur: &[(String, bool)],
    unsort: &str,
    l: Lang,
) -> Option<Vec<(String, bool)>> {
    let mut send: Option<Vec<(String, bool)>> = None;
    let shift = ui.input(|i| i.modifiers.shift);
    for (text, label, measure) in fields {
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
                added(cur, text, *measure)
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
    let r = ui.add_enabled(!cur.is_empty(), egui::Button::new(unsort));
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
    send
}

/// The sort menu opened at `at` by the *Sort* button a table shows over its rows. False: it is closed.
pub(crate) fn sort_popup(
    app: &mut App,
    ctx: &egui::Context,
    visual: &str,
    at: egui::Pos2,
    fresh: bool,
) -> bool {
    let l = app.lang;
    let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    let (Some(v), Some(page)) = (visual_of(app, visual).cloned(), page) else {
        return false;
    };
    let (fields, cur, unsort) = (sort_fields(&v), current_sorts(&v), unsort_label(app));
    let st = may_sort(app);
    let area = egui::Area::new(egui::Id::unique("bicraft-sort-popup"))
        .fixed_pos(at + egui::vec2(0.0, 8.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .show(ui, |ui| {
                    ui.set_width(200.0);
                    if let Err(why) = &st {
                        ui.label(format!("{} {why}", unavailable(l)));
                        return None;
                    }
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                        sort_items(ui, &fields, &cur, unsort, l)
                    })
                    .inner
                })
                .inner
        });
    if let Some(sorts) = area.inner {
        send_sort(app, ctx, &page, visual, &sorts);
        return false;
    }
    let away = !fresh && area.response.clicked_elsewhere() && ctx.input(|i| i.pointer.any_pressed());
    !away && !ctx.input(|i| i.key_pressed(egui::Key::Escape))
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
        let r = ui.add_enabled_ui(st.is_ok(), |ui| {
            ui.menu_button(l.t("Sort axis", "Trier l'axe"), |ui| {
                ui.set_min_width(180.0);
                send = sort_items(ui, &fields, &cur, unsort_label(app), l);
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
