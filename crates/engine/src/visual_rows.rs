//! `visual.rows`: a window of a visual's rows past those the snapshot gives (#35). The snapshot
//! carries a visual's first rows (`SnapshotLimits::data_rows_per_visual`); as the reader scrolls
//! a table, a matrix, a multi-row card or a slicer past them, the app reads the rows around its
//! scroll position from here, a window at a time, and keeps a bounded number of them
//! (`crates/ui/src/visual_rows.rs`). A matrix's window is a range of its body rows (members,
//! subtotal rows, leaves), cut from its whole result ([`cut_matrix`]); a chart's a range of its
//! categories (over a continuous axis its whole range, its points reduced: [`reduced`]) and a
//! hierarchy slicer's a range of its top-level items ([`cut_chart`]). A
//! table's, a multi-row card's and a one-field slicer's window is a range of its rows
//! ([`cut_rows`]), which a slicer's search may narrow to the values that hold it. Each window is
//! cut from the visual's whole result, evaluated once and kept between window reads
//! ([`Wholes`]), so scrolling through a visual evaluates it once, not once per window, and its
//! visual calculations and "Show value as" read every row in every window.
//! Role: load row visual

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_render::RowKind;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::allow;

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
/// Most bytes the whole results kept hold together, as estimated ([`bytes`]: their values and
/// their matrix outlines); a result larger than that alone is not kept.
pub(crate) const MAX_WHOLE_BYTES: usize = 256 << 20;
/// Most keys of results found larger than [`MAX_WHOLE_BYTES`] remembered, so that their next
/// windows are not evaluated whole again.
pub(crate) const MAX_TOO_LARGE: usize = 16;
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

/// A matrix's body rows (`bicraft_render::matrix_outline`): each one's member path and kind, in
/// the order the matrix draws them.
pub(crate) type Outline = Vec<(Vec<Value>, RowKind)>;

/// A whole result kept: its key, its data, the bytes it holds (its data's and its outline's)
/// and, for a matrix, its body rows once laid out.
#[derive(Debug)]
struct Whole {
    key: u64,
    data: Arc<Value>,
    bytes: usize,
    outline: Option<Arc<Outline>>,
}

impl Wholes {
    /// The result kept under `key` and its outline if laid out, now the most recently used.
    pub(crate) fn get(&mut self, key: u64) -> Option<(Arc<Value>, Option<Arc<Outline>>)> {
        let i = self.entries.iter().position(|e| e.key == key)?;
        let e = self.entries.remove(i);
        let kept = (Arc::clone(&e.data), e.outline.clone());
        self.entries.push(e);
        Some(kept)
    }

    /// Keeps `d` under `key`, the least recently used going while the cap is passed. A result
    /// larger than the cap alone is not kept: false, and `key` is remembered as too large
    /// ([`Wholes::too_large`]).
    pub(crate) fn insert(&mut self, key: u64, d: Arc<Value>) -> bool {
        self.entries.retain(|e| e.key != key);
        let size = bytes(&d);
        if size > MAX_WHOLE_BYTES {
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
            outline: None,
        });
        self.evict();
        true
    }

    /// Whether the result under `key` was found larger than the cap alone.
    pub(crate) fn too_large(&self, key: u64) -> bool {
        self.too_large.contains(&key)
    }

    /// Keeps matrix outline `o` with the result kept under `key` (its bytes counted with it).
    pub(crate) fn set_outline(&mut self, key: u64, o: Arc<Outline>) {
        if let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.key == key && e.outline.is_none())
        {
            let size = o
                .iter()
                .map(|(p, _)| p.iter().map(bytes).fold(OUTLINE_ROW_BYTES, usize::saturating_add))
                .fold(0, usize::saturating_add);
            e.bytes = e.bytes.saturating_add(size);
            e.outline = Some(o);
        }
        self.evict();
    }

    /// The least recently used go while the cap is passed.
    fn evict(&mut self) {
        while self.entries.len() > MAX_WHOLES || self.bytes() > MAX_WHOLE_BYTES {
            if self.entries.is_empty() {
                break;
            }
            self.entries.remove(0);
        }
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

/// Bytes a matrix outline's row takes besides its member values (its path and kind).
const OUTLINE_ROW_BYTES: usize = 32;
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
/// `data.total_rows` their count).
pub(crate) fn visual_rows(s: &Session, p: &Value) -> Result<Value, String> {
    rows_in(s, &s.interactions, p)
}

/// `visual.rows` under a reader state of its own (`view.interact {action: "rows"}`: a viewer's
/// slicers, selections, filters and View as over a shared session, as `bicraft-cli serve` keeps
/// one per reader). The whole results kept for its windows are keyed by the filters under that
/// state ([`Wholes`]), so two readers' windows never come from one another's results.
pub(crate) fn rows_in(s: &Session, view: &crate::Interactions, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "offset", "limit", "search"])?;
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
    if search.is_some() && !by_rows(v) {
        return Err("`search` reads the rows of a slicer of one field, a table or a multi-row card".into());
    }
    let mut data = crate::preview::visual_window(s, report, page, v, offset, limit, search);
    if let Some(o) = data.as_object_mut() {
        o.insert("offset".into(), json!(offset));
    }
    Ok(json!({
        "page": page.name,
        "visual": v.name,
        "offset": offset,
        "limit": limit,
        "data": data,
    }))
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
    /// The labels of the first value of visual `v`'s rows, whose result is `d`.
    pub(crate) fn of(s: &Session, v: &bicraft_report::Visual, d: &Value) -> Labels {
        use bicraft_report::FieldRef;
        let c = d.pointer("/columns/0").unwrap_or(&Value::Null);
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

/// Rows `offset` to `offset + limit` of whole result `d` of a table, a multi-row card or a slicer
/// of one field, as an evaluation of that window gives them: its rows and what it gives row by
/// row (`highlights`, `error_bars` bounds, `row_colors`, `cell_styles` renumbered), the rest
/// (`total_rows`, a table's `totals`, its columns) the whole result's. `search`: the rows whose
/// first value's label ([`Labels`]) holds it, case ignored, their count the `total_rows`
/// (`data.search`); refused
/// (`unsupported`) when `d` is not the whole result. `None` (the window is evaluated on its own)
/// when the window is not all in `d`, a result past [`TABLE_SOURCE_ROWS`], or when `exact`
/// (visual calculations or "Show value as", which read every row) and `d` is not the whole result.
pub(crate) fn cut_rows(
    d: &Value,
    offset: usize,
    limit: usize,
    exact: bool,
    search: Option<(&str, &Labels)>,
) -> Option<Value> {
    let Some(o) = d
        .as_object()
        .filter(|o| o.get("status").and_then(Value::as_str) == Some("ok"))
    else {
        return Some(d.clone());
    };
    let rows: &[Value] = o.get("rows").and_then(Value::as_array).map_or(&[], Vec::as_slice);
    let given = rows.len();
    let total = o.get("total_rows").and_then(whole);
    let complete = o.get("truncated").and_then(Value::as_bool) != Some(true)
        && o.get("stopped_after_s").is_none()
        && total.is_some_and(|t| t <= given);
    let end = offset.saturating_add(limit);
    let (count, window): (Option<usize>, Vec<usize>) = match search {
        Some(_) if !complete => {
            return Some(json!({"status": "unsupported", "reason": format!(
                "the visual has more than {TABLE_SOURCE_ROWS} rows: a search reads the values shown first only"
            )}));
        }
        Some((q, labels)) => {
            let q = q.to_lowercase();
            let found: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.get(0)
                        .is_some_and(|x| labels.text(x).to_lowercase().contains(&q))
                })
                .map(|(i, _)| i)
                .collect();
            let n = found.len();
            (Some(n), found.into_iter().skip(offset).take(limit).collect())
        }
        None if !complete && (exact || end > given || o.get("stopped_after_s").is_some()) => return None,
        None => (total, (offset.min(given)..end.min(given)).collect()),
    };
    let pick = |a: &Value| -> Value {
        Value::Array(
            window
                .iter()
                .map(|i| a.get(*i).cloned().unwrap_or(Value::Null))
                .collect(),
        )
    };
    let mut out = Map::new();
    for (k, v) in o {
        let x = match k.as_str() {
            "rows" | "highlights" => pick(v),
            "error_bars" => {
                let mut bars = v.clone();
                for e in bars.as_array_mut().into_iter().flatten() {
                    for b in ["upper", "lower"] {
                        if let Some(a) = e.get(b).map(pick) {
                            e[b] = a;
                        }
                    }
                }
                bars
            }
            "row_colors" => match v.as_object() {
                Some(m) => Value::Object(m.iter().map(|(k, a)| (k.clone(), pick(a))).collect()),
                None => v.clone(),
            },
            "cell_styles" => {
                let at: HashMap<u64, u64> = window
                    .iter()
                    .enumerate()
                    .map(|(n, i)| (*i as u64, n as u64))
                    .collect();
                Value::Array(
                    v.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|st| {
                            let r = at.get(&st.get("r").and_then(Value::as_u64)?)?;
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
    out.insert("truncated".into(), json!(count.is_none_or(|t| t > end)));
    if let Some((q, _)) = search {
        out.insert("total_rows".into(), json!(count));
        out.insert("search".into(), json!(q));
    }
    Some(Value::Object(out))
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

/// The body rows of matrix data `d` (its whole result) under its `format.table`, as the
/// renderer draws them (`bicraft_render::matrix_outline`): laid out once per result kept, each
/// window cut from them ([`cut_matrix`]). None when `d` is not a result or has no row fields.
pub(crate) fn matrix_outline(d: &Value, table: &Value) -> Outline {
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return Vec::new();
    }
    bicraft_render::matrix_outline(d, &row_fields(d), table)
}

/// The key of member path `p` (its values, as JSON).
fn path_key(p: &[Value]) -> String {
    Value::Array(p.to_vec()).to_string()
}

/// The first `d` row members of data row `row`, whose row fields are its columns `r_i`.
fn members(row: &Value, r_i: &[usize], d: usize) -> Vec<Value> {
    r_i.iter()
        .take(d)
        .map(|i| row.get(*i).cloned().unwrap_or(Value::Null))
        .collect()
}

/// Body rows `offset` to `offset + limit` of matrix data `d` (its whole result, under its
/// `format.table`), as `data.body` says (`bicraft_render::matrix_outline`): the rows whose
/// members are in the window or above one there (its leaves, its members' subtotal levels), the
/// grand total's levels whole, so the window's subtotals and grand total are the whole matrix's
/// (`outline`: its body rows, [`matrix_outline`]);
/// `body` = {`rows`: every body row, `lead`: the rows above the window its data also gives,
/// `count`: the window's rows, `depth`: the deepest level shown}. A result past
/// [`MATRIX_SOURCE_ROWS`], a matrix without row fields or without its subtotals is refused
/// (`unsupported`).
pub(crate) fn cut_matrix(
    mut d: Value,
    offset: usize,
    limit: usize,
    outline: &[(Vec<Value>, RowKind)],
) -> Value {
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return d;
    }
    let refuse = |why: String| json!({"status": "unsupported", "reason": why});
    let r_i = row_fields(&d);
    if r_i.is_empty() {
        return refuse("a matrix without row fields has one row".into());
    }
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let total = d
        .get("total_rows")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    if d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given) {
        return refuse(format!(
            "the matrix's result has more than {MATRIX_SOURCE_ROWS} rows: its rows past the first are not read"
        ));
    }
    // without the engine's subtotals the renderer would add up the window's leaves only
    if !d.get("subtotals").is_some_and(Value::is_array) {
        return refuse(
            "the matrix's subtotals could not be evaluated: its rows past the first are not read".into(),
        );
    }
    let items = outline;
    let all = items.len();
    let start = offset.min(all);
    let end = start.saturating_add(limit).min(all);
    let window = items.get(start..end).unwrap_or_default();
    // the rows the renderer lays out above the window's first: the members it is under, and the
    // member itself when it is that member's subtotal row
    let lead = match window.first() {
        Some((p, RowKind::Closing)) => p.len(),
        Some((p, _)) => p.len().saturating_sub(1),
        None => 0,
    };
    let depth = items.iter().map(|(p, _)| p.len()).max().unwrap_or(0);
    let keep: HashSet<String> = window
        .iter()
        .flat_map(|(p, _)| (1..=p.len()).filter_map(|k| p.get(..k).map(path_key)))
        .collect();
    let nr = r_i.len();
    let Some(o) = d.as_object_mut() else {
        return d;
    };
    // the leaves of the window's members, and their conditional formats renumbered
    let mut moved: HashMap<u64, u64> = HashMap::new();
    if let Some(rows) = o.get_mut("rows").and_then(Value::as_array_mut) {
        let old = std::mem::take(rows);
        for (k, row) in old.into_iter().enumerate() {
            if keep.contains(&path_key(&members(&row, &r_i, nr))) {
                moved.insert(k as u64, rows.len() as u64);
                rows.push(row);
            }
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
    // each subtotal level: the window's members (the grand total's levels whole)
    if let Some(levels) = o.get_mut("subtotals").and_then(Value::as_array_mut) {
        for l in levels.iter_mut() {
            let depth = l
                .get("rows")
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok());
            let Some(r) = depth.filter(|r| *r > 0) else {
                continue;
            };
            if let Some(data) = l.get_mut("data").and_then(Value::as_array_mut) {
                data.retain(|row| keep.contains(&path_key(&members(row, &r_i, r))));
            }
        }
    }
    let mut body = Map::new();
    body.insert("rows".into(), json!(all));
    body.insert("lead".into(), json!(lead));
    body.insert("count".into(), json!(end.saturating_sub(start)));
    body.insert("depth".into(), json!(depth));
    o.insert("body".into(), Value::Object(body));
    o.insert("truncated".into(), json!(end < all));
    d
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
/// ([`cut_multiples`]). `items`: a hierarchy slicer, whose items are its first column's values
/// (its top level, as the renderer lists them), each with the rows of the levels under it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChartCut {
    pub waterfall: Option<Value>,
    pub categorical: bool,
    pub multiples: Option<usize>,
    pub items: bool,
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

/// Categories `offset` to `offset + limit` of chart data `d` (its whole result), as `data.categories`
/// says: the rows of those categories (every series of each), in the result's order, the
/// categories in order of first appearance, as the renderer lays them; `categories` = {`all`:
/// every category, `offset`, `lead`: categories given above the window, `count`: the window's,
/// `series`: the legend's values over the whole result}. A waterfall's `offset` and `limit` count
/// its steps (`bicraft_render::waterfall_steps`): the window starts on the category that holds
/// step `offset`, gives the category before it (its first steps change from it) and says where
/// its steps lie (`categories.steps`: `all`, `offset`). A window holds at most
/// [`CHART_WINDOW_ROWS`] rows. A chart split into small multiples (`cut.multiples`) is cut by its
/// multiples instead ([`cut_multiples`]). A chart over a continuous axis gives its whole range at once, its
/// points reduced ([`reduced`]). An axis expanded down several levels numbers its categories by
/// their values at every level (the renderer's concatenated labels), so a window's categories
/// keep the labels of every level. A result past [`CHART_SOURCE_ROWS`], a chart without a
/// category column, a waterfall over a continuous axis, without a breakdown or expanded several
/// levels are refused (`unsupported`): their categories are not one to one with the scroll
/// bar's. A hierarchy slicer's (`cut.items`) categories are its first column's values.
pub(crate) fn cut_chart(mut d: Value, cut: &ChartCut, offset: usize, limit: usize) -> Value {
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return d;
    }
    let refuse = |why: &str| json!({"status": "unsupported", "reason": why});
    if let Some(mi) = cut.multiples {
        return cut_multiples(d, mi, offset, limit);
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
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let total = d.get("total_rows").and_then(whole);
    if d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given) {
        return refuse(&format!(
            "the visual's result has more than {CHART_SOURCE_ROWS} rows: its categories or items past those shown first are not read"
        ));
    }
    // each row's category, the categories in order of first appearance
    let li = columns.iter().position(|c| role(c, "Series"));
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut series: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let of: Vec<usize> = d
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|r| {
            if let Some(lv) = li.and_then(|li| r.get(li))
                && series.len() < MAX_WINDOW
                && seen.insert(lv.to_string())
            {
                series.push(lv.clone());
            }
            let k = levels
                .iter()
                .map(|c| r.get(*c).unwrap_or(&Value::Null).to_string())
                .collect::<Vec<_>>()
                .join("\u{1}");
            let n = at.len();
            *at.entry(k).or_insert(n)
        })
        .collect();
    let all = at.len();
    if continuous {
        return reduced(d, &of, all, li.map(|_| series));
    }
    // rows per category, and a waterfall's steps per category
    let mut per = vec![0usize; all];
    for c in &of {
        if let Some(n) = per.get_mut(*c) {
            *n = n.saturating_add(1);
        }
    }
    let steps: Option<Vec<usize>> = match waterfall {
        Some(w) => match bicraft_render::waterfall_steps(&d, w).filter(|s| s.len() == all) {
            Some(s) => Some(s),
            None => return refuse("the waterfall's steps could not be counted"),
        },
        None => None,
    };
    // the window's first category (a waterfall's: the one that holds step `offset`) and the
    // steps before it
    let (start, before) = match &steps {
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
    let lead = usize::from(steps.is_some() && start > 0 && start < all);
    let rows_of = |c: usize| per.get(c).copied().unwrap_or(0);
    let steps_of = |c: usize| steps.as_ref().and_then(|s| s.get(c)).copied().unwrap_or(0);
    let first = start.saturating_sub(lead);
    let mut rows = (first..start).map(rows_of).sum::<usize>();
    let (mut end, mut held) = (start, 0usize);
    while end < all {
        let (r, st) = (rows_of(end), steps_of(end));
        let full = if steps.is_some() {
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
    let keep: Vec<bool> = of.iter().map(|c| (first..end).contains(c)).collect();
    let Some(o) = d.as_object_mut() else {
        return d;
    };
    keep_rows(o, &keep);
    let mut window = Map::new();
    window.insert("all".into(), json!(all));
    window.insert("offset".into(), json!(start));
    window.insert("lead".into(), json!(lead));
    window.insert("count".into(), json!(end.saturating_sub(start)));
    if li.is_some() {
        window.insert("series".into(), Value::Array(series));
    }
    if let Some(s) = &steps {
        window.insert(
            "steps".into(),
            json!({"all": s.iter().sum::<usize>(), "offset": before, "count": held}),
        );
    }
    o.insert("categories".into(), Value::Object(window));
    o.insert("truncated".into(), json!(end < all));
    d
}

/// Small multiples `offset` to `offset + limit` of chart data `d` (its whole result), split by
/// its column `mi`: the rows of those multiples (every category and series of each panel), in
/// the result's order, the multiples numbered in the grid's order
/// (`bicraft_render::multiple_ranks`); `multiples` = {`all`: every multiple, `offset`, `count`:
/// the window's}. A window holds at most [`CHART_WINDOW_ROWS`] rows (one multiple at least). A
/// result past [`CHART_SOURCE_ROWS`] is refused (`unsupported`).
fn cut_multiples(mut d: Value, mi: usize, offset: usize, limit: usize) -> Value {
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let total = d.get("total_rows").and_then(whole);
    if d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given) {
        return json!({"status": "unsupported", "reason": format!(
            "the visual's result has more than {CHART_SOURCE_ROWS} rows: its small multiples past those shown first are not read"
        )});
    }
    let (of, all) = bicraft_render::multiple_ranks(
        d.get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|r| r.get(mi).unwrap_or(&Value::Null)),
    );
    let mut per = vec![0usize; all];
    for m in &of {
        if let Some(n) = per.get_mut(*m) {
            *n = n.saturating_add(1);
        }
    }
    let start = offset.min(all);
    let (mut end, mut rows) = (start, 0usize);
    while end < all {
        let r = per.get(end).copied().unwrap_or(0);
        if end > start && (end.saturating_sub(start) >= limit || rows.saturating_add(r) > CHART_WINDOW_ROWS) {
            break;
        }
        rows = rows.saturating_add(r);
        end = end.saturating_add(1);
    }
    let keep: Vec<bool> = of.iter().map(|m| (start..end).contains(m)).collect();
    let Some(o) = d.as_object_mut() else {
        return d;
    };
    keep_rows(o, &keep);
    o.insert(
        "multiples".into(),
        json!({"all": all, "offset": start, "count": end.saturating_sub(start)}),
    );
    o.insert("truncated".into(), json!(end < all));
    d
}

/// Chart data `d` (its whole result, each row's category in `of`, `all` categories) over a
/// continuous axis, whatever the window asked: Power BI draws such an axis whole, its points
/// reduced, instead of scrolling it. Its rows are those of the categories
/// `bicraft_render::continuous_keep` keeps (at most [`bicraft_render::MAX_POINTS`] points, the
/// first and last categories among them, every row of each), in the result's order;
/// `categories` = {`all` = `count`: the categories kept, `offset` 0, `lead` 0, `sampled`: every
/// category of the whole result, `series`: the legend's values over the whole result}.
fn reduced(mut d: Value, of: &[usize], all: usize, series: Option<Vec<Value>>) -> Value {
    let keep = bicraft_render::continuous_keep(&d).unwrap_or_else(|| vec![true; of.len()]);
    let kept: HashSet<usize> = of
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(c, _)| *c)
        .collect();
    let Some(o) = d.as_object_mut() else {
        return d;
    };
    keep_rows(o, &keep);
    let mut window = Map::new();
    window.insert("all".into(), json!(kept.len()));
    window.insert("offset".into(), json!(0));
    window.insert("lead".into(), json!(0));
    window.insert("count".into(), json!(kept.len()));
    window.insert("sampled".into(), json!(all));
    if let Some(s) = series {
        window.insert("series".into(), Value::Array(s));
    }
    o.insert("categories".into(), Value::Object(window));
    o.insert("truncated".into(), json!(false));
    d
}

/// Keeps the rows of data `o` where `keep` is true: its `rows` and what it gives row by row
/// (`highlights`, `error_bars` bounds, `row_colors`, `cell_styles` renumbered).
fn keep_rows(o: &mut Map<String, Value>, keep: &[bool]) {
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
