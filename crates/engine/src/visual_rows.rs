//! `visual.rows`: a window of a visual's rows past those the snapshot gives (#35). The snapshot
//! carries a visual's first rows (`SnapshotLimits::data_rows_per_visual`); as the reader scrolls
//! a table, a matrix, a multi-row card or a slicer past them, the app reads the rows around its
//! scroll position from here, a window at a time, and keeps a bounded number of them
//! (`crates/ui/src/visual_rows.rs`). A matrix's window is a range of its body rows (members,
//! subtotal rows, leaves), cut from its whole result ([`Held::cut_matrix`]); a chart's a range of
//! its categories (over a continuous axis its whole range, its points reduced: [`Range`]) and a
//! hierarchy slicer's a range of its top-level items ([`Held::cut_chart`]). A
//! table's, a multi-row card's and a one-field slicer's window is a range of its rows
//! ([`Held::cut_rows`]), which a slicer's search may narrow to the values that hold it. Each
//! window is cut from the visual's whole result, evaluated once and kept between window reads
//! ([`Wholes`]) with its rows packed and its body rows or categories numbered ([`Held`]), so scrolling through a visual evaluates it once, not once per window, and its
//! visual calculations and "Show value as" read every row in every window.
//! Role: load row visual

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use bicraft_locale::collation::TextOrder;
use bicraft_render::RowKind;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::packed_rows::Packed;
use crate::params::allow;
use crate::preview::columns::ColumnRows;

/// Most rows one window holds (the snapshot's rows of a visual).
pub(crate) const MAX_WINDOW: usize = 1_000;
/// Largest offset taken: the storage engine's row limit (`preview::STORAGE_TABLE_ROWS`).
pub(crate) const MAX_OFFSET: usize = 2_000_000_000;
/// Most rows of a matrix's result its body rows are built from (`visual.rows` reads the whole
/// result to cut a window of them); past them its rows are read from the snapshot's only. The
/// visual calculations' own cap (the rows their visual matrix holds).
pub(crate) const MATRIX_SOURCE_ROWS: usize = 1_000_000;

/// Most rows of a table's, a multi-row card's or a one-field slicer's result read whole for its
/// windows (the visual calculations' cap too); a window past them, or of a result larger than
/// [`MAX_WHOLE_BYTES`], is evaluated on its own.
pub(crate) const TABLE_SOURCE_ROWS: usize = 1_000_000;
/// Most whole results kept between window reads, per evaluation state (the session's, and each
/// View as or served roles' state of its own).
pub(crate) const MAX_WHOLES: usize = 4;
/// Most bytes the whole results kept hold together, as estimated ([`Held::size`]); a result
/// larger than that alone is not kept. A result of 1,000,000 rows of three columns takes some
/// 40 MB, its rows packed.
pub(crate) const MAX_WHOLE_BYTES: usize = 256 << 20;
/// Most keys of results found larger than [`MAX_WHOLE_BYTES`] remembered, so that their next
/// windows are not evaluated whole again.
pub(crate) const MAX_TOO_LARGE: usize = 16;
/// What a visual's data holds besides its rows, which `as_table` leaves out: the levels, the
/// highlighted part and the marks that only the visual itself draws.
pub(crate) const NOT_OF_A_TABLE: &[&str] = &[
    "subtotals",
    "totals",
    "highlights",
    "error_bars",
    "anomalies",
    "row_colors",
];
/// Longest search taken, in characters.
const MAX_SEARCH: usize = 200;

/// The whole results of the visuals last read in windows (`visual.rows`), least recently used
/// first: at most [`MAX_WHOLES`] of them and [`MAX_WHOLE_BYTES`] bytes together. Each is keyed by
/// everything it depends on (`preview::visual_window`: the data's generation, the model, the
/// visual, the filters under the reader's state, the clock), and the evaluation state it lives in
/// is the reader's (View as, a server's model roles), so a window is never cut from a result
/// those changed.
#[derive(Debug, Default)]
pub(crate) struct Wholes {
    entries: Vec<Whole>,
    /// The keys of the last results found larger than [`MAX_WHOLE_BYTES`] alone.
    too_large: Vec<u64>,
    /// Evaluations made for windows: whole results, and windows evaluated on their own (tests:
    /// one per visual and state, not one per window).
    pub(crate) evaluated: u64,
}

/// A whole result kept: its key, its data and the bytes it holds.
#[derive(Debug)]
struct Whole {
    key: u64,
    data: Arc<Held>,
    bytes: usize,
}

impl Wholes {
    /// The result kept under `key`, now the most recently used.
    pub(crate) fn get(&mut self, key: u64) -> Option<Arc<Held>> {
        let i = self.entries.iter().position(|e| e.key == key)?;
        let e = self.entries.remove(i);
        let kept = Arc::clone(&e.data);
        self.entries.push(e);
        Some(kept)
    }

    /// Keeps `d` under `key`, the least recently used going while the cap is passed. A result
    /// larger than the cap alone is not kept: false, and `key` is remembered as too large
    /// ([`Wholes::too_large`]).
    pub(crate) fn insert(&mut self, key: u64, d: Arc<Held>) -> bool {
        self.entries.retain(|e| e.key != key);
        let size = d.size();
        if size > MAX_WHOLE_BYTES || keep_none() {
            self.too_large.retain(|k| *k != key);
            if self.too_large.len() >= MAX_TOO_LARGE {
                self.too_large.remove(0);
            }
            self.too_large.push(key);
            return false;
        }
        self.entries.push(Whole {
            key,
            data: d,
            bytes: size,
        });
        while self.entries.len() > MAX_WHOLES || self.bytes() > MAX_WHOLE_BYTES {
            if self.entries.is_empty() {
                break;
            }
            self.entries.remove(0);
        }
        true
    }

    /// Whether the result under `key` was found larger than the cap alone.
    pub(crate) fn too_large(&self, key: u64) -> bool {
        self.too_large.contains(&key)
    }

    /// Results kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// Bytes the results kept hold together, as estimated.
    pub(crate) fn bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|e| e.bytes)
            .fold(0, usize::saturating_add)
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.too_large.clear();
    }
}

/// Whether every whole result counts as too large to keep (tests, [`set_keep_none`]).
fn keep_none() -> bool {
    #[cfg(test)]
    {
        KEEP_NONE.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(test)]
thread_local! {
    static KEEP_NONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Takes every whole result as too large to keep, on this thread: the windows after the first
/// are evaluated on their own (tests).
#[cfg(test)]
pub(crate) fn set_keep_none(on: bool) {
    KEEP_NONE.with(|k| k.set(on));
}

/// Bytes an object's entry takes besides its key's text and its value (its map's share).
const ENTRY_BYTES: usize = 48;

/// The bytes value `d` holds in memory, estimated: each value, the text of its strings and of
/// its objects' keys, each entry's share of its map (walked without recursion).
pub(crate) fn bytes(d: &Value) -> usize {
    let mut n = 0usize;
    let mut stack = vec![d];
    while let Some(x) = stack.pop() {
        n = n.saturating_add(std::mem::size_of::<Value>());
        match x {
            Value::String(t) => n = n.saturating_add(t.len()),
            Value::Array(a) => stack.extend(a.iter()),
            Value::Object(m) => {
                for (k, v) in m {
                    n = n.saturating_add(k.len()).saturating_add(ENTRY_BYTES);
                    stack.push(v);
                }
            }
            _ => {}
        }
    }
    n
}

/// A whole number `key` from `min` to `max`, `default` when absent.
fn count(p: &Value, key: &str, default: usize, min: usize, max: usize) -> Result<usize, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (min..=max).contains(n))
            .ok_or_else(|| format!("`{key}` must be a whole number from {min} to {max}")),
    }
}

/// `visual.rows {page, visual, offset?, limit?, search?}`: the visual's `data` as the snapshot
/// gives it, its rows from `offset` (`data.offset`), under the reader's state (slicer selections,
/// cross-filters) as the visual shows it; `search`: a slicer's, a table's or a multi-row card's
/// rows whose first value's label (as the reader sees it) holds it, case ignored (`data.search`,
/// `data.total_rows` their count); `as_table`: the rows of any visual as a table lists them (Show
/// as a table), one per row of its result in the visual's order, without its subtotals, totals
/// and highlights.
pub(crate) fn visual_rows(s: &Session, p: &Value) -> Result<Value, String> {
    rows_in(s, &s.interactions, p)
}

/// `visual.rows` under a reader state of its own (`view.interact {action: "rows"}`: a viewer's
/// slicers, selections, filters and View as over a shared session, as `bicraft-cli serve` keeps
/// one per reader). The whole results kept for its windows are keyed by the filters under that
/// state ([`Wholes`]), so two readers' windows never come from one another's results.
pub(crate) fn rows_in(s: &Session, view: &crate::Interactions, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "offset", "limit", "search", "as_table"])?;
    let as_table = match p.get("as_table") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`as_table` must be true or false".into()),
    };
    let offset = count(p, "offset", 0, 0, MAX_OFFSET)?;
    let limit = count(p, "limit", MAX_WINDOW, 1, MAX_WINDOW)?;
    let search = match p.get("search") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.chars().count() <= MAX_SEARCH => Some(t.trim()).filter(|t| !t.is_empty()),
        Some(_) => {
            return Err(format!(
                "`search` must be a text of at most {MAX_SEARCH} characters"
            ));
        }
    };
    let base = s
        .report
        .as_ref()
        .ok_or("no report is open (file.open a PBIX, PBIT or PBIP with a report)")?;
    if s.model.is_none() {
        return Err("the session has no model: the visual has no rows to read".into());
    }
    // the reader's View as, and its state, as the snapshot evaluates the visual
    let _view_as = crate::call_scope::view_as(view.view_as().cloned());
    let effective = crate::interact::effective_shown(s, view, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let (page, v) = crate::interact::find_visual(report, p)?;
    if search.is_some() && (as_table || !by_rows(v)) {
        return Err("`search` reads the rows of a slicer of one field, a table or a multi-row card".into());
    }
    let mut data = crate::preview::visual_window(s, report, page, v, (offset, limit), search, as_table);
    if let Some(o) = data.as_object_mut() {
        o.insert("offset".into(), json!(offset));
    }
    let mut out = json!({
        "page": page.name,
        "visual": v.name,
        "offset": offset,
        "limit": limit,
        "data": data,
    });
    // (small multiples and matrix columns are placed by the page)
    if !as_table && !by_rows(v) {
        let culture = s.model.as_ref().and_then(|m| m.culture.as_deref());
        bicraft_render::mark_texts(&mut out, culture);
    }
    Ok(out)
}

/// Whether visual `v`'s windows are ranges of its rows: a table, a multi-row card, a slicer of one
/// field.
pub(crate) fn by_rows(v: &bicraft_report::Visual) -> bool {
    match v.visual_type.as_deref() {
        Some("tableEx" | "multiRowCard") => true,
        Some("slicer" | "listSlicer" | "advancedSlicerVisual") => v.fields.len() <= 1,
        _ => false,
    }
}

/// How the first value of a slicer's, a table's or a multi-row card's rows reads, as the renderer
/// draws its items (`bicraft_render::value_text`): its data column's own format string, else its
/// model column's or measure's, as the snapshot's model gives them to the renderer; its data type
/// and kind; the model's culture (the renderer's, as Desktop's); the UI language's word for a
/// blank. A search matches these labels, the texts the reader sees (#35).
pub(crate) struct Labels {
    format: String,
    kind: String,
    data_type: String,
    culture: String,
    blank: String,
}

impl Labels {
    /// The labels of the first value of visual `v`'s rows, whose result is `held`.
    pub(crate) fn of(s: &Session, v: &bicraft_report::Visual, held: &Held) -> Labels {
        use bicraft_report::FieldRef;
        let c = held.rest.pointer("/columns/0").unwrap_or(&Value::Null);
        let text = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let model = s.model.as_ref();
        let table = |name: &str| model.and_then(|m| m.tables.iter().find(|t| t.name == name));
        let column = |t: &str, name: &str| table(t).and_then(|t| t.columns.iter().find(|c| c.name == name));
        let column_format = |t: &str, name: &str| {
            column(t, name)
                .and_then(|c| c.format_string.clone())
                .unwrap_or_default()
        };
        // the field as the renderer's model lookup gives it (`data::field_col`)
        let (format, kind, data_type) = match v.fields.first().map(|b| &b.field) {
            Some(FieldRef::Column { table, column: name }) => (
                column_format(table, name),
                "column",
                column(table, name)
                    .and_then(|c| c.data_type.as_tmsl())
                    .unwrap_or("string")
                    .to_string(),
            ),
            Some(FieldRef::Measure { table: t, measure }) => (
                table(t)
                    .and_then(|t| t.measures.iter().find(|m| m.name == *measure))
                    .and_then(|m| m.format_string.clone())
                    .unwrap_or_default(),
                "measure",
                "double".to_string(),
            ),
            Some(FieldRef::Aggregation {
                table,
                column: name,
                function,
            }) => {
                let count = function.to_lowercase().contains("count");
                (
                    if count {
                        String::new()
                    } else {
                        column_format(table, name)
                    },
                    "aggregation",
                    if count { "int64" } else { "double" }.to_string(),
                )
            }
            _ => (String::new(), "", String::new()),
        };
        // the data column's own format wins (a visual's own format, a percentage)
        let own = text("format_string");
        let format = if own.is_empty() {
            format
        } else if c.get("visual_format") == Some(&Value::Bool(true)) {
            bicraft_render::visual_date_format(&own).into_owned()
        } else {
            own
        };
        let or = |own: String, base: String| if own.is_empty() { base } else { own };
        Labels {
            format,
            kind: or(text("kind"), kind.to_string()),
            data_type: or(text("data_type"), data_type),
            culture: model
                .and_then(|m| m.culture.clone())
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "en-US".to_string()),
            blank: s.ui_language_now().snapshot_json()["blank"]
                .as_str()
                .unwrap_or("(Blank)")
                .to_string(),
        }
    }

    /// The label of value `x`.
    fn text(&self, x: &Value) -> String {
        let t = bicraft_render::value_text(x, &self.format, &self.kind, &self.data_type, &self.culture);
        if t.is_empty() { self.blank.clone() } else { t }
    }
}

/// How a visual's whole result is cut into windows.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cut<'a> {
    /// A range of its rows: a table, a multi-row card, a slicer of one field.
    Rows,
    /// A range of a matrix's body rows, under its `format.table`.
    Matrix(&'a Value),
    /// A range of a chart's categories or multiples, of a hierarchy slicer's items.
    Chart(&'a ChartCut),
}

/// A whole result as it is kept for its windows (G246): its rows packed, and what every window
/// would otherwise work out from all of them, worked out once. A window then reads its own rows
/// only.
#[derive(Debug)]
pub(crate) struct Held {
    /// The result but its packed rows (`rows`, `highlights`, a matrix's subtotal rows).
    rest: Value,
    rows: Rows,
    highlights: Option<Packed>,
    /// A matrix's subtotal rows, by entry of `subtotals`.
    levels: Vec<Option<Packed>>,
    layout: Layout,
}

/// A whole result's rows: packed, or as columns (G247).
#[derive(Debug)]
enum Rows {
    Packed(Packed),
    Columns(ColumnRows),
}

impl Rows {
    fn len(&self) -> usize {
        match self {
            Rows::Packed(p) => p.len(),
            Rows::Columns(c) => c.len(),
        }
    }

    fn size(&self) -> usize {
        match self {
            Rows::Packed(p) => p.size(),
            Rows::Columns(c) => c.size(),
        }
    }

    /// The first cell of row `i`.
    fn first(&self, i: usize) -> Option<Value> {
        match self {
            Rows::Packed(p) => p.first(i),
            Rows::Columns(c) => c.first(i),
        }
    }

    /// The rows `at`, in that order (null for a row not held).
    fn pick(&self, at: &[usize]) -> Value {
        match self {
            Rows::Packed(p) => p.pick(at),
            Rows::Columns(c) => c.pick(at),
        }
    }
}

/// Where a whole result's windows lie in its rows.
#[derive(Debug)]
enum Layout {
    Rows,
    Body(Body),
    Categories(Categories),
    /// Small multiples: each row's multiple, and how many rows each has.
    Multiples {
        of: Vec<u32>,
        per: Vec<usize>,
    },
    Range(Range),
    /// Not cut: the `unsupported` answer its windows get.
    Refused(Value),
}

/// The bytes numbers `v` hold in memory.
fn held_by<T>(v: &[T]) -> usize {
    std::mem::size_of_val(v)
}

/// The rows of `d` under `key`, taken out of it (null at their place).
fn taken(d: &mut Value, key: &str) -> Option<Vec<Value>> {
    match d.get_mut(key).filter(|a| a.is_array()).map(Value::take) {
        Some(Value::Array(a)) => Some(a),
        _ => None,
    }
}

impl Held {
    /// Whole result `d` (one whose `status` is `ok`), laid out for windows of kind `cut`; its rows
    /// are `columns` when it was evaluated so.
    pub(crate) fn of(mut d: Value, cut: Cut<'_>, columns: Option<ColumnRows>) -> Held {
        let layout = match cut {
            Cut::Rows => Layout::Rows,
            Cut::Matrix(table) => match Body::of(&d, table) {
                Ok(b) => Layout::Body(b),
                Err(why) => Layout::Refused(unsupported(&why)),
            },
            Cut::Chart(c) => chart_layout(&mut d, c).unwrap_or_else(|why| Layout::Refused(unsupported(&why))),
        };
        if matches!(layout, Layout::Refused(_)) {
            d = Value::Null;
        }
        let rows = taken(&mut d, "rows").unwrap_or_default();
        let rows = columns.map_or_else(|| Rows::Packed(Packed::of(rows)), Rows::Columns);
        let highlights = taken(&mut d, "highlights").map(Packed::of);
        let levels = match (&layout, d.get_mut("subtotals").and_then(Value::as_array_mut)) {
            (Layout::Body(_), Some(levels)) => levels
                .iter_mut()
                .map(|l| taken(l, "data").map(Packed::of))
                .collect(),
            _ => Vec::new(),
        };
        Held {
            rest: d,
            rows,
            highlights,
            levels,
            layout,
        }
    }

    /// The bytes it holds in memory, estimated.
    pub(crate) fn size(&self) -> usize {
        let layout = match &self.layout {
            Layout::Rows => 0,
            Layout::Body(b) => [held_by(&b.rows), held_by(&b.above), held_by(&b.of)]
                .into_iter()
                .chain(b.levels.iter().flatten().map(|l| held_by(l)))
                .fold(0, usize::saturating_add),
            Layout::Categories(c) => [
                held_by(&c.of),
                held_by(&c.per),
                c.steps.as_deref().map_or(0, held_by),
                c.series.iter().flatten().map(bytes).sum(),
            ]
            .into_iter()
            .fold(0, usize::saturating_add),
            Layout::Multiples { of, per } => held_by(of).saturating_add(held_by(per)),
            Layout::Range(r) => r.series.iter().flatten().map(bytes).sum(),
            Layout::Refused(why) => bytes(why),
        };
        self.highlights
            .iter()
            .chain(self.levels.iter().flatten())
            .map(Packed::size)
            .chain([self.rows.size(), layout])
            .fold(bytes(&self.rest), usize::saturating_add)
    }

    /// The window `offset` to `offset + limit` of the result, in the unit it is cut by; `exact`
    /// and `search` as [`Held::cut_rows`] reads them. `None`: the window is evaluated on its own.
    pub(crate) fn window(
        &self,
        offset: usize,
        limit: usize,
        exact: bool,
        search: Option<(&str, &Labels)>,
    ) -> Option<Value> {
        Some(Value::Object(match &self.layout {
            Layout::Rows => return self.cut_rows(offset, limit, exact, search),
            Layout::Body(b) => self.cut_matrix(b, offset, limit),
            Layout::Categories(c) => self.cut_chart(c, offset, limit),
            Layout::Multiples { of, per } => self.cut_multiples(of, per, offset, limit),
            Layout::Range(r) => self.whole_range(r),
            Layout::Refused(why) => return Some(why.clone()),
        }))
    }

    /// The result with its rows `at` only, and what it gives row by row (`highlights`,
    /// `error_bars` bounds, `row_colors`, `cell_styles` renumbered) for them.
    fn take(&self, at: &[usize]) -> Map<String, Value> {
        let pick = |a: &Value| -> Value {
            Value::Array(
                at.iter()
                    .map(|i| a.get(*i).cloned().unwrap_or(Value::Null))
                    .collect(),
            )
        };
        let mut out = Map::new();
        for (k, v) in self.rest.as_object().into_iter().flatten() {
            let x = match k.as_str() {
                "rows" => self.rows.pick(at),
                "highlights" => self.highlights.as_ref().map_or_else(|| v.clone(), |h| h.pick(at)),
                "error_bars" => Value::Array(
                    v.as_array()
                        .into_iter()
                        .flatten()
                        .map(|e| match e.as_object() {
                            Some(e) => Value::Object(
                                e.iter()
                                    .map(|(k, a)| {
                                        let bound = matches!(k.as_str(), "upper" | "lower");
                                        (k.clone(), if bound { pick(a) } else { a.clone() })
                                    })
                                    .collect(),
                            ),
                            None => e.clone(),
                        })
                        .collect(),
                ),
                "anomalies" => match v.as_object() {
                    Some(m) => Value::Object(
                        m.iter()
                            .map(|(k, a)| (k.clone(), if a.is_array() { pick(a) } else { a.clone() }))
                            .collect(),
                    ),
                    None => v.clone(),
                },
                "row_colors" => match v.as_object() {
                    Some(m) => Value::Object(m.iter().map(|(k, a)| (k.clone(), pick(a))).collect()),
                    None => v.clone(),
                },
                "cell_styles" => {
                    let to: HashMap<u64, u64> = at
                        .iter()
                        .enumerate()
                        .map(|(n, i)| (*i as u64, n as u64))
                        .collect();
                    Value::Array(
                        v.as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|st| {
                                let r = to.get(&st.get("r").and_then(Value::as_u64)?)?;
                                let mut st = st.clone();
                                st["r"] = json!(r);
                                Some(st)
                            })
                            .collect(),
                    )
                }
                _ => v.clone(),
            };
            out.insert(k.clone(), x);
        }
        out
    }

    /// Rows `offset` to `offset + limit` of a table, a multi-row card or a slicer of one field, as
    /// an evaluation of that window gives them: its rows and what it gives row by row, the rest
    /// (`total_rows`, a table's `totals`, its columns) the whole result's. `search`: the rows whose
    /// first value's label ([`Labels`]) holds it, case ignored, their count the `total_rows`
    /// (`data.search`); refused (`unsupported`) when the result is not whole. `None` (the window
    /// is evaluated on its own) when the window is not all in it, a result past
    /// [`TABLE_SOURCE_ROWS`], or when `exact` (visual calculations or "Show value as", which read
    /// every row) and it is not whole.
    fn cut_rows(
        &self,
        offset: usize,
        limit: usize,
        exact: bool,
        search: Option<(&str, &Labels)>,
    ) -> Option<Value> {
        let o = &self.rest;
        let given = self.rows.len();
        let total = o.get("total_rows").and_then(whole);
        let stopped = o.get("stopped_after_s").is_some();
        let complete = o.get("truncated").and_then(Value::as_bool) != Some(true)
            && !stopped
            && total.is_some_and(|t| t <= given);
        let end = offset.saturating_add(limit);
        let (count, window): (Option<usize>, Vec<usize>) = match search {
            Some(_) if !complete => {
                return Some(unsupported(&format!(
                    "the visual has more than {TABLE_SOURCE_ROWS} rows: a search reads the values shown first only"
                )));
            }
            Some((q, labels)) => {
                let q = q.to_lowercase();
                let found: Vec<usize> = (0..given)
                    .filter(|i| {
                        self.rows
                            .first(*i)
                            .is_some_and(|x| labels.text(&x).to_lowercase().contains(&q))
                    })
                    .collect();
                let n = found.len();
                (Some(n), found.into_iter().skip(offset).take(limit).collect())
            }
            None if !complete && (exact || end > given || stopped) => return None,
            None => (total, (offset.min(given)..end.min(given)).collect()),
        };
        let mut out = self.take(&window);
        out.insert("truncated".into(), json!(count.is_none_or(|t| t > end)));
        if let Some((q, _)) = search {
            out.insert("total_rows".into(), json!(count));
            out.insert("search".into(), json!(q));
        }
        Some(Value::Object(out))
    }

    /// Body rows `offset` to `offset + limit` of a matrix, as `data.body` says
    /// (`bicraft_render::matrix_outline`): the rows whose members are in the window or above one
    /// there (its leaves, its members' subtotal levels), the grand total's levels whole, so the
    /// window's subtotals and grand total are the whole matrix's; `body` = {`rows`: every body
    /// row, `lead`: the rows above the window its data also gives, `count`: the window's rows,
    /// `depth`: the deepest level shown}.
    fn cut_matrix(&self, b: &Body, offset: usize, limit: usize) -> Map<String, Value> {
        let all = b.rows.len();
        let start = offset.min(all);
        let end = start.saturating_add(limit).min(all);
        let window = b.rows.get(start..end).unwrap_or_default();
        // the rows the renderer lays out above the window's first: the members it is under, and
        // the member itself when it is that member's subtotal row
        let lead = match window.first() {
            Some(r) if r.kind == RowKind::Closing => usize::from(r.depth),
            Some(r) => usize::from(r.depth).saturating_sub(1),
            None => 0,
        };
        // the members of the window and those above them
        let mut keep = vec![false; b.above.len()];
        for r in window {
            let mut path = r.path;
            while let Some(k) = keep.get_mut(path as usize).filter(|k| !**k) {
                *k = true;
                path = b.above.get(path as usize).copied().unwrap_or(NO_PATH);
            }
        }
        let kept = |of: &[u32]| -> Vec<usize> {
            of.iter()
                .enumerate()
                .filter(|(_, p)| keep.get(**p as usize) == Some(&true))
                .map(|(i, _)| i)
                .collect()
        };
        let mut out = self.take(&kept(&b.of));
        if let Some(levels) = out.get_mut("subtotals").and_then(Value::as_array_mut) {
            for (i, l) in levels.iter_mut().enumerate() {
                let (Some(Some(held)), Some(l)) = (self.levels.get(i), l.as_object_mut()) else {
                    continue;
                };
                let at = match b.levels.get(i) {
                    Some(Some(of)) => kept(of),
                    _ => (0..held.len()).collect(),
                };
                l.insert("data".into(), held.pick(&at));
            }
        }
        out.insert(
            "body".into(),
            json!({"rows": all, "lead": lead, "count": end.saturating_sub(start), "depth": b.depth}),
        );
        out.insert("truncated".into(), json!(end < all));
        out
    }

    /// Categories `offset` to `offset + limit` of a chart, as `data.categories` says: the rows of
    /// those categories (every series of each), in the result's order, the categories in order of
    /// first appearance, as the renderer lays them; `categories` = {`all`: every category,
    /// `offset`, `lead`: categories given above the window, `count`: the window's, `series`: the
    /// legend's values over the whole result}. A waterfall's `offset` and `limit` count its steps
    /// (`bicraft_render::waterfall_steps`): the window starts on the category that holds step
    /// `offset`, gives the category before it (its first steps change from it) and says where its
    /// steps lie (`categories.steps`: `all`, `offset`). A window holds at most
    /// [`CHART_WINDOW_ROWS`] rows.
    fn cut_chart(&self, c: &Categories, offset: usize, limit: usize) -> Map<String, Value> {
        let all = c.per.len();
        // the window's first category (a waterfall's: the one that holds step `offset`) and the
        // steps before it
        let (start, before) = match &c.steps {
            Some(s) => {
                let (mut start, mut before) = (all, 0usize);
                for (c, n) in s.iter().enumerate() {
                    if before.saturating_add(*n) > offset {
                        start = c;
                        break;
                    }
                    before = before.saturating_add(*n);
                }
                (start, before)
            }
            None => (offset.min(all), 0),
        };
        let lead = usize::from(c.steps.is_some() && start > 0 && start < all);
        let rows_of = |k: usize| c.per.get(k).copied().unwrap_or(0);
        let steps_of = |k: usize| c.steps.as_ref().and_then(|s| s.get(k)).copied().unwrap_or(0);
        let first = start.saturating_sub(lead);
        let mut rows = (first..start).map(rows_of).sum::<usize>();
        let (mut end, mut held) = (start, 0usize);
        while end < all {
            let (r, st) = (rows_of(end), steps_of(end));
            let full = if c.steps.is_some() {
                held.saturating_add(st) > limit
            } else {
                end.saturating_sub(start) >= limit
            };
            if end > start && (full || rows.saturating_add(r) > CHART_WINDOW_ROWS) {
                break;
            }
            rows = rows.saturating_add(r);
            held = held.saturating_add(st);
            end = end.saturating_add(1);
        }
        let mut out = self.take(&rows_in_range(&c.of, first..end));
        let mut window = Map::new();
        window.insert("all".into(), json!(all));
        window.insert("offset".into(), json!(start));
        window.insert("lead".into(), json!(lead));
        window.insert("count".into(), json!(end.saturating_sub(start)));
        if let Some(series) = &c.series {
            window.insert("series".into(), Value::Array(series.clone()));
        }
        if let Some(s) = &c.steps {
            window.insert(
                "steps".into(),
                json!({"all": s.iter().sum::<usize>(), "offset": before, "count": held}),
            );
        }
        out.insert("categories".into(), Value::Object(window));
        out.insert("truncated".into(), json!(end < all));
        out
    }

    /// Small multiples `offset` to `offset + limit` of a chart: the rows of those multiples
    /// (every category and series of each panel), in the result's order; `multiples` = {`all`:
    /// every multiple, `offset`, `count`: the window's}. A window holds at most
    /// [`CHART_WINDOW_ROWS`] rows (one multiple at least).
    fn cut_multiples(&self, of: &[u32], per: &[usize], offset: usize, limit: usize) -> Map<String, Value> {
        let all = per.len();
        let start = offset.min(all);
        let (mut end, mut rows) = (start, 0usize);
        while end < all {
            let r = per.get(end).copied().unwrap_or(0);
            if end > start
                && (end.saturating_sub(start) >= limit || rows.saturating_add(r) > CHART_WINDOW_ROWS)
            {
                break;
            }
            rows = rows.saturating_add(r);
            end = end.saturating_add(1);
        }
        let mut out = self.take(&rows_in_range(of, start..end));
        out.insert(
            "multiples".into(),
            json!({"all": all, "offset": start, "count": end.saturating_sub(start)}),
        );
        out.insert("truncated".into(), json!(end < all));
        out
    }

    /// A chart over a continuous axis, whatever the window asked ([`Range`]): `categories` =
    /// {`all` = `count`: the categories kept, `offset` 0, `lead` 0, `sampled`: every category of
    /// the whole result, `series`: the legend's values over the whole result}.
    fn whole_range(&self, r: &Range) -> Map<String, Value> {
        let mut out = self.take(&(0..self.rows.len()).collect::<Vec<_>>());
        let mut window = Map::new();
        window.insert("all".into(), json!(r.kept));
        window.insert("offset".into(), json!(0));
        window.insert("lead".into(), json!(0));
        window.insert("count".into(), json!(r.kept));
        window.insert("sampled".into(), json!(r.all));
        if let Some(s) = &r.series {
            window.insert("series".into(), Value::Array(s.clone()));
        }
        out.insert("categories".into(), Value::Object(window));
        out.insert("truncated".into(), json!(false));
        out
    }
}

/// The rows whose number in `of` is in `range`.
fn rows_in_range(of: &[u32], range: std::ops::Range<usize>) -> Vec<usize> {
    of.iter()
        .enumerate()
        .filter(|(_, c)| range.contains(&(**c as usize)))
        .map(|(i, _)| i)
        .collect()
}

/// The answer of a window that is not read, and why.
fn unsupported(why: &str) -> Value {
    json!({"status": "unsupported", "reason": why})
}

/// The columns of matrix data `d` that are its row fields (at most 8).
fn row_fields(d: &Value) -> Vec<usize> {
    d.get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, c)| {
            c.get("role")
                .and_then(Value::as_str)
                .is_some_and(|r| r.eq_ignore_ascii_case("Rows"))
        })
        .map(|(i, _)| i)
        .take(8)
        .collect()
}

/// The path of no member: above the top-level ones.
const NO_PATH: u32 = u32::MAX;

/// A matrix's body rows (`bicraft_render::matrix_outline`), in the order the matrix draws them,
/// and the member path of each row of its data, each path numbered.
#[derive(Debug)]
struct Body {
    rows: Vec<BodyRow>,
    /// The path above each path ([`NO_PATH`] for a top-level member's).
    above: Vec<u32>,
    /// The path of each data row, over every row field.
    of: Vec<u32>,
    /// By entry of `subtotals`, the path of each of its rows; `None` for the grand total's.
    levels: Vec<Option<Vec<u32>>>,
    /// The deepest level shown.
    depth: usize,
}

/// A body row: its member path's number and depth, its kind.
#[derive(Debug)]
struct BodyRow {
    path: u32,
    depth: u8,
    kind: RowKind,
}

/// Member paths numbered as they are met.
#[derive(Default)]
struct Paths {
    /// A path's number, by the number of the path above it and its last member (as JSON).
    at: HashMap<String, u32>,
    above: Vec<u32>,
    key: String,
}

impl Paths {
    /// The number of the path of `members`.
    fn of<'a>(&mut self, members: impl Iterator<Item = &'a Value>) -> u32 {
        let mut path = NO_PATH;
        for m in members {
            self.key.clear();
            // writing to a text does not fail
            let _ = write!(self.key, "{path} {m}");
            path = match self.at.get(&self.key) {
                Some(p) => *p,
                None => {
                    let n = u32::try_from(self.above.len()).unwrap_or(NO_PATH);
                    self.above.push(path);
                    self.at.insert(self.key.clone(), n);
                    n
                }
            };
        }
        path
    }
}

impl Body {
    /// The body rows of matrix data `d` (its whole result) under its `format.table`, laid out
    /// once per result kept; why not for a result past [`MATRIX_SOURCE_ROWS`], a matrix without
    /// row fields or without its subtotals.
    fn of(d: &Value, table: &Value) -> Result<Body, String> {
        let r_i = row_fields(d);
        if r_i.is_empty() {
            return Err("a matrix without row fields has one row".into());
        }
        let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
        let total = d.get("total_rows").and_then(whole);
        if d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given) {
            return Err(format!(
                "the matrix's result has more than {MATRIX_SOURCE_ROWS} rows: its rows past the first are not read"
            ));
        }
        // without the engine's subtotals the renderer would add up the window's leaves only
        let Some(subtotals) = d.get("subtotals").and_then(Value::as_array) else {
            return Err(
                "the matrix's subtotals could not be evaluated: its rows past the first are not read".into(),
            );
        };
        let mut paths = Paths::default();
        let mut depth = 0;
        let rows = bicraft_render::matrix_outline(d, &r_i, table)
            .into_iter()
            .map(|(p, kind)| {
                depth = depth.max(p.len());
                BodyRow {
                    path: paths.of(p.iter()),
                    depth: u8::try_from(p.len()).unwrap_or(u8::MAX),
                    kind,
                }
            })
            .collect();
        let mut paths_of = |rows: Option<&Value>, depth: usize| -> Vec<u32> {
            rows.and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|row| {
                    paths.of(r_i
                        .iter()
                        .take(depth)
                        .map(|i| row.get(*i).unwrap_or(&Value::Null)))
                })
                .collect()
        };
        let of = paths_of(d.get("rows"), r_i.len());
        let levels = subtotals
            .iter()
            .map(|l| {
                let depth = l.get("rows").and_then(whole).filter(|r| *r > 0)?;
                Some(paths_of(l.get("data"), depth))
            })
            .collect();
        Ok(Body {
            rows,
            above: paths.above,
            of,
            levels,
            depth,
        })
    }
}

/// Most rows of a chart's result (its categories × series) its category windows are cut from;
/// past them its categories are the snapshot's.
pub(crate) const CHART_SOURCE_ROWS: usize = 1_000_000;
/// Most rows one window of a chart's categories holds (the rows the renderer reads of a visual's
/// data): a window of many series holds fewer categories.
const CHART_WINDOW_ROWS: usize = 5_000;

/// Whether visual type `t` scrolls its categories along a scroll bar: column, bar and combo
/// charts, a waterfall (with a breakdown), and line and area charts over a categorical axis.
pub(crate) fn category_chart(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "linechart"
            | "areachart"
            | "stackedareachart"
            | "hundredpercentstackedareachart"
            | "clusteredcolumnchart"
            | "columnchart"
            | "stackedcolumnchart"
            | "hundredpercentstackedcolumnchart"
            | "clusteredbarchart"
            | "barchart"
            | "stackedbarchart"
            | "hundredpercentstackedbarchart"
            | "lineclusteredcolumncombochart"
            | "linestackedcolumncombochart"
            | "waterfallchart"
    )
}

/// What a chart's window depends on besides its data: whether it is a waterfall (and its
/// `format.waterfall`) and whether its category axis is set categorical. `multiples`: the data
/// column that splits a chart into small multiples, whose windows are ranges of its multiples
/// ([`Held::cut_multiples`]). `items`: a hierarchy slicer, whose items are its first column's values
/// (its top level, as the renderer lists them), each with the rows of the levels under it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChartCut {
    pub waterfall: Option<Value>,
    pub categorical: bool,
    pub multiples: Option<usize>,
    pub items: bool,
    /// The order of texts in the model's language: the multiples'.
    pub lang: TextOrder,
}

/// The entry of a chart's whole result over a continuous axis whose points were chosen while it
/// was evaluated (`PreviewLimits::reduce`, `preview::finish_data`): `{kept, sampled, series?}`,
/// the categories kept, every category, the legend's values over the whole result.
/// [`chart_layout`] takes it out.
pub(crate) const REDUCED: &str = "bicraft_reduced";

/// Whether chart data whose `columns` are these (its result's shown columns) has one category
/// column, on a continuous axis unless the axis is set categorical: the charts given whole, their
/// points reduced ([`Range`]).
pub(crate) fn continuous_axis(columns: &[Value]) -> bool {
    let mut cats = columns.iter().filter(|c| {
        c.get("role")
            .and_then(Value::as_str)
            .is_some_and(|x| x.eq_ignore_ascii_case("Category"))
    });
    match (cats.next(), cats.next()) {
        (Some(c), None) => continuous_type(c.get("data_type").and_then(Value::as_str).unwrap_or("")),
        _ => false,
    }
}

/// Whether a column of data type `t` lies on a continuous axis unless the axis is set
/// categorical (dates and numbers, as the renderer reads them).
fn continuous_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    [
        "date", "time", "int", "double", "decimal", "currency", "number", "float",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// A whole-number field of `o`.
fn whole(o: &Value) -> Option<usize> {
    o.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// A chart's categories, or a hierarchy slicer's top-level items, in order of first appearance.
#[derive(Debug)]
struct Categories {
    /// The category of each row.
    of: Vec<u32>,
    /// The rows of each category.
    per: Vec<usize>,
    /// A waterfall's steps of each category.
    steps: Option<Vec<usize>>,
    /// The legend's values, when the chart has one.
    series: Option<Vec<Value>>,
}

/// A chart over a continuous axis: Power BI draws such an axis whole, its points reduced, instead
/// of scrolling it. The rows kept are those of the categories `bicraft_render::continuous_keep`
/// keeps (at most [`bicraft_render::MAX_POINTS`] points, the first and last categories among them,
/// every row of each), in the result's order.
#[derive(Debug)]
struct Range {
    /// The categories kept.
    kept: usize,
    /// Every category of the whole result.
    all: usize,
    series: Option<Vec<Value>>,
}

/// Where the windows of chart data `d` (its whole result) lie. A chart split into small multiples
/// (`cut.multiples`) is cut by its multiples, numbered in the grid's order
/// (`bicraft_render::multiple_ranks`). A chart over a continuous axis gives its whole range at
/// once, its points reduced ([`Range`]; the other rows leave `d`). An axis expanded down several
/// levels numbers its categories by their values at every level (the renderer's concatenated
/// labels), so a window's categories keep the labels of every level. A hierarchy slicer's
/// (`cut.items`) categories are its first column's values. A result past [`CHART_SOURCE_ROWS`], a
/// chart without a category column, a waterfall over a continuous axis, without a breakdown or
/// expanded several levels are refused, with why: their categories are not one to one with the
/// scroll bar's.
fn chart_layout(d: &mut Value, cut: &ChartCut) -> Result<Layout, String> {
    // a whole range whose points were chosen while it was evaluated
    let chosen = d.as_object_mut().and_then(|o| o.remove(REDUCED));
    let refuse = |why: &str| Err(why.to_string());
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let total = d.get("total_rows").and_then(whole);
    let partial =
        d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given);
    if let Some(mi) = cut.multiples {
        if partial {
            return refuse(&format!(
                "the visual's result has more than {CHART_SOURCE_ROWS} rows: its small multiples past those shown first are not read"
            ));
        }
        let (of, all) = bicraft_render::multiple_ranks(
            cut.lang,
            d.get("rows")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|r| r.get(mi).unwrap_or(&Value::Null)),
        );
        return Ok(Layout::Multiples {
            per: counts(of.iter().copied(), all),
            of: of.into_iter().map(number).collect(),
        });
    }
    let columns: Vec<Value> = d
        .get("columns")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let role = |c: &Value, r: &str| {
        c.get("role")
            .and_then(Value::as_str)
            .is_some_and(|x| x.eq_ignore_ascii_case(r))
    };
    let cats: Vec<usize> = (0..columns.len())
        .filter(|i| columns.get(*i).is_some_and(|c| role(c, "Category")))
        .collect();
    let ci = match cats.as_slice() {
        _ if cut.items => 0,
        [ci, ..] => *ci,
        [] => return refuse("a chart without a category field has no categories to scroll"),
    };
    // an axis expanded down several levels: a category is its values at every level shown (the
    // renderer's first four, its labels joined), on a categorical axis
    let levels: Vec<usize> = if cut.items {
        vec![0]
    } else {
        cats.iter().copied().take(4).collect()
    };
    let expanded = levels.len() > 1;
    let typ = columns
        .get(ci)
        .and_then(|c| c.get("data_type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    // a continuous axis is not scrolled: its window is the whole range, its points reduced
    let continuous = !cut.categorical && !cut.items && !expanded && continuous_type(typ);
    let waterfall = cut.waterfall.as_ref();
    if expanded && waterfall.is_some() {
        return refuse("a waterfall's axis expanded several levels keeps the categories shown first");
    }
    if continuous && waterfall.is_some() {
        return refuse(
            "a waterfall over a continuous axis lays out every category it reads: its categories past those shown first are not read",
        );
    }
    if waterfall.is_some() && !columns.iter().any(|c| role(c, "Breakdown")) {
        return refuse("a waterfall without a breakdown lays out every category it reads");
    }
    if continuous && let Some(m) = chosen {
        let n = |k: &str| m.get(k).and_then(whole).unwrap_or(0);
        let series = m.get("series").and_then(Value::as_array).cloned();
        return Ok(Layout::Range(Range {
            kept: n("kept"),
            all: n("sampled"),
            series,
        }));
    }
    if partial {
        return refuse(&format!(
            "the visual's result has more than {CHART_SOURCE_ROWS} rows: its categories or items past those shown first are not read"
        ));
    }
    // each row's category, the categories in order of first appearance
    let li = columns.iter().position(|c| role(c, "Series"));
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut series: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut key = String::new();
    let of: Vec<usize> = d
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| {
            if let Some(li) = li
                && let Some(lv) = r.get(li)
                && series.len() < MAX_WINDOW
            {
                cells_text(&mut key, r, &[li]);
                if !seen.contains(&key) {
                    seen.insert(key.clone());
                    series.push(lv.clone());
                }
            }
            cells_text(&mut key, r, &levels);
            match at.get(&key) {
                Some(n) => *n,
                None => {
                    let n = at.len();
                    at.insert(key.clone(), n);
                    n
                }
            }
        })
        .collect();
    let all = at.len();
    let series = li.map(|_| series);
    if continuous {
        let keep = bicraft_render::continuous_keep(d).unwrap_or_else(|| vec![true; of.len()]);
        let kept: HashSet<usize> = of
            .iter()
            .zip(&keep)
            .filter(|(_, k)| **k)
            .map(|(c, _)| *c)
            .collect();
        if let Some(o) = d.as_object_mut() {
            keep_rows(o, &keep);
        }
        return Ok(Layout::Range(Range {
            kept: kept.len(),
            all,
            series,
        }));
    }
    let steps = match waterfall {
        Some(w) => match bicraft_render::waterfall_steps(d, w).filter(|s| s.len() == all) {
            Some(s) => Some(s),
            None => return refuse("the waterfall's steps could not be counted"),
        },
        None => None,
    };
    Ok(Layout::Categories(Categories {
        per: counts(of.iter().copied(), all),
        of: of.into_iter().map(number).collect(),
        steps,
        series,
    }))
}

/// Writes cells `cells` of row `r` in `key`, as JSON.
fn cells_text(key: &mut String, r: &Value, cells: &[usize]) {
    key.clear();
    for c in cells {
        // writing to a text does not fail
        let _ = write!(key, "{}\u{1}", r.get(*c).unwrap_or(&Value::Null));
    }
}

/// How many of `of` each number from 0 to `all` has.
fn counts(of: impl Iterator<Item = usize>, all: usize) -> Vec<usize> {
    let mut per = vec![0usize; all];
    for c in of {
        if let Some(n) = per.get_mut(c) {
            *n = n.saturating_add(1);
        }
    }
    per
}

/// A row's number kept in four bytes (a result has at most [`CHART_SOURCE_ROWS`] rows).
fn number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Keeps the rows of data `o` where `keep` is true: its `rows` and what it gives row by row
/// (`highlights`, `error_bars` bounds, `row_colors`, `cell_styles` renumbered).
pub(crate) fn keep_rows(o: &mut Map<String, Value>, keep: &[bool]) {
    let kept = |a: &mut Value| {
        if let Some(a) = a.as_array_mut() {
            let old = std::mem::take(a);
            a.extend(old.into_iter().zip(keep).filter(|(_, k)| **k).map(|(x, _)| x));
        }
    };
    for k in ["rows", "highlights"] {
        if let Some(a) = o.get_mut(k) {
            kept(a);
        }
    }
    if let Some(bars) = o.get_mut("error_bars").and_then(Value::as_array_mut) {
        for e in bars {
            for k in ["upper", "lower"] {
                if let Some(a) = e.get_mut(k) {
                    kept(a);
                }
            }
        }
    }
    if let Some(m) = o.get_mut("anomalies").and_then(Value::as_object_mut) {
        m.values_mut().for_each(kept);
    }
    if let Some(m) = o.get_mut("row_colors").and_then(Value::as_object_mut) {
        m.values_mut().for_each(kept);
    }
    let mut moved: HashMap<u64, u64> = HashMap::new();
    let mut n = 0u64;
    for (k, on) in keep.iter().enumerate() {
        if *on {
            moved.insert(k as u64, n);
            n = n.saturating_add(1);
        }
    }
    if let Some(styles) = o.get_mut("cell_styles").and_then(Value::as_array_mut) {
        styles.retain_mut(
            |st| match st.get("r").and_then(Value::as_u64).and_then(|r| moved.get(&r)) {
                Some(r) => {
                    st["r"] = json!(r);
                    true
                }
                None => false,
            },
        );
    }
}
