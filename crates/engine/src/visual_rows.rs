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
//! ([`Wholes`]) as columns, its body rows or categories numbered ([`Held`]), so scrolling through
//! a visual evaluates it once, not once per window, and its visual calculations and "Show value
//! as" read every row in every window. Only a window's own rows are written, with what dresses
//! them (docs/dev/render.md "Results past a million rows").
//! Role: load row visual

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use bicraft_locale::collation::TextOrder;
use bicraft_render::RowKind;
use bicraft_report::Visual;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::packed_rows::Packed;
use crate::params::allow;
use crate::preview::columns::{ColumnRows, Numbered};
use crate::preview::every::{EVERY, Every};
use crate::preview::wider;
use crate::row_slots::Slots;

/// Most rows one window holds (the snapshot's rows of a visual).
pub(crate) const MAX_WINDOW: usize = 1_000;
/// Largest offset taken: the storage engine's row limit (`preview::STORAGE_TABLE_ROWS`).
pub(crate) const MAX_OFFSET: usize = 2_000_000_000;
/// Most rows of a result that needs them written one by one (sparklines, estimates, the groups a
/// DirectQuery source answers), and the last row read of a table with values past [`whole_rows`].
const WRITTEN_ROWS: usize = 1_000_000;
/// Most whole results kept between window reads, for all the callers of a session.
pub(crate) const MAX_WHOLES: usize = 16;
/// Most bytes the whole results kept hold together, as estimated ([`Held::size`]); a larger one
/// is kept alone. A result of 1,000,000 rows of three columns takes some 20 MB.
pub(crate) const MAX_WHOLE_BYTES: usize = 256 << 20;
/// Most bytes of a result kept alone: a larger one is evaluated again at each window. (Its
/// evaluation held it whole: keeping the last one adds nothing to the peak.)
const MAX_ALONE_BYTES: usize = 1 << 30;
/// Most keys of results that could not be kept remembered, so that a plain table's next windows are
/// not evaluated whole again.
pub(crate) const MAX_TOO_LARGE: usize = 16;
/// What a visual's data holds besides its rows, which `as_table` leaves out: the levels, the
/// highlighted part and the marks that only the visual itself draws.
pub(crate) const NOT_OF_A_TABLE: &[&str] = &[
    "subtotals",
    "totals",
    "highlights",
    wider::LIT,
    "error_bars",
    "anomalies",
    "row_colors",
];

/// Most rows of a result kept whole for its windows: the combinations the evaluators compute at once
/// (fewer in some tests). A plain table's window past them is evaluated on its own.
pub(crate) fn whole_rows() -> usize {
    #[cfg(test)]
    if let Some(n) = CAPS.with(std::cell::Cell::get).0 {
        return n;
    }
    crate::preview::most_rows()
}

/// [`WRITTEN_ROWS`], fewer in some tests.
pub(crate) fn written_rows() -> usize {
    #[cfg(test)]
    if let Some(n) = CAPS.with(std::cell::Cell::get).1 {
        return n;
    }
    WRITTEN_ROWS
}

#[cfg(test)]
thread_local! {
    static CAPS: std::cell::Cell<(Option<usize>, Option<usize>)> = const { std::cell::Cell::new((None, None)) };
}

/// Lowers [`whole_rows`] and [`written_rows`] on this thread (tests of what comes past them);
/// `None` restores each.
#[cfg(test)]
pub(crate) fn set_caps(whole: Option<usize>, written: Option<usize>) {
    CAPS.with(|c| c.set((whole, written)));
}

/// Which caps [`set_caps`] lowered: 1 the first, 2 the second.
#[cfg(test)]
pub(crate) fn caps_set() -> u8 {
    let (whole, written) = CAPS.with(std::cell::Cell::get);
    u8::from(whole.is_some()) | (u8::from(written.is_some()) << 1)
}

/// Longest search taken, in characters.
const MAX_SEARCH: usize = 200;

/// The whole results of the visuals last read in windows (`visual.rows`), least recently used
/// first: at most [`MAX_WHOLES`] of them and [`MAX_WHOLE_BYTES`] bytes together, or a larger one
/// alone. Each is keyed by
/// everything it depends on (`preview::visual_window`: the data's generation, the model, the
/// visual, the filters under the reader's state, the clock) and by whose rows it was computed from
/// (`K`: View as, a server's model roles), so a window is never cut from a result those changed.
#[derive(Debug)]
pub(crate) struct Wholes<K = u64> {
    entries: Vec<Whole<K>>,
    /// The keys of the last results that could not be kept.
    too_large: Vec<K>,
    /// Evaluations made for windows: whole results, and windows evaluated on their own (tests:
    /// one per visual and state, not one per window).
    pub(crate) evaluated: u64,
}

/// A whole result kept: its key, its data and the bytes it holds.
#[derive(Debug)]
struct Whole<K> {
    key: K,
    data: Arc<Held>,
    bytes: usize,
    /// Its share of the process' memory limit.
    reserved: bicraft_mem::Reservation,
}

impl<K> Default for Wholes<K> {
    fn default() -> Self {
        Wholes {
            entries: Vec::new(),
            too_large: Vec::new(),
            evaluated: 0,
        }
    }
}

impl<K: PartialEq> Wholes<K> {
    /// The result kept under `key`, now the most recently used.
    pub(crate) fn get(&mut self, key: K) -> Option<Arc<Held>> {
        let i = self.entries.iter().position(|e| e.key == key)?;
        let e = self.entries.remove(i);
        let kept = Arc::clone(&e.data);
        self.entries.push(e);
        Some(kept)
    }

    /// Keeps `d` under `key`, the least recently used going while the caps are passed, its bytes
    /// counted in `pool`. One that cannot be kept (past [`MAX_ALONE_BYTES`], or what a memory
    /// limit leaves): false, and `key` is remembered ([`Wholes::too_large`]).
    pub(crate) fn insert(&mut self, key: K, d: Arc<Held>, pool: &'static bicraft_mem::Pool) -> bool {
        self.entries.retain(|e| e.key != key);
        let bytes = d.size();
        // (one that is never kept takes no place from the other readers')
        while bytes <= alone_bytes()
            && !self.entries.is_empty()
            && (self.entries.len() >= MAX_WHOLES || self.bytes().saturating_add(bytes) > MAX_WHOLE_BYTES)
        {
            self.entries.remove(0);
        }
        let mut reserved = pool.empty(bicraft_mem::Class::Kept);
        if bytes > alone_bytes() || reserved.try_grow(bytes).is_err() {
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
            bytes,
            reserved,
        });
        true
    }

    /// Drops the result kept under `key`, which another holds the rows of.
    pub(crate) fn forget(&mut self, key: &K) {
        self.entries.retain(|e| e.key != *key);
    }

    /// Drops every result kept, for a reservation that does not fit under the memory limit: the
    /// bytes given back.
    pub(crate) fn release(&mut self) -> usize {
        let bytes = self.entries.iter().map(|e| e.reserved.bytes());
        let bytes = bytes.fold(0, usize::saturating_add);
        self.entries.clear();
        bytes
    }

    /// Whether the result under `key` could not be kept.
    pub(crate) fn too_large(&self, key: K) -> bool {
        self.too_large.contains(&key)
    }

    /// One more evaluation made for windows.
    pub(crate) fn count(&mut self) {
        self.evaluated = self.evaluated.saturating_add(1);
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

/// [`MAX_ALONE_BYTES`], less in some tests.
fn alone_bytes() -> usize {
    #[cfg(test)]
    if let Some(n) = ALONE.with(std::cell::Cell::get) {
        return n;
    }
    MAX_ALONE_BYTES
}

#[cfg(test)]
thread_local! {
    static ALONE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Lowers the bytes of a result kept alone on this thread (tests); `None` restores them.
#[cfg(test)]
pub(crate) fn set_alone_bytes(most: Option<usize>) {
    ALONE.with(|k| k.set(most));
}

/// Takes every whole result as too large to keep, on this thread: the windows after the first
/// are evaluated on their own (tests).
#[cfg(test)]
pub(crate) fn set_keep_none(on: bool) {
    set_alone_bytes(on.then_some(0));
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
pub(crate) fn count(p: &Value, key: &str, default: usize, min: usize, max: usize) -> Result<usize, String> {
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
/// rows whose first value's label (as the reader sees it) holds it, without regard to case, accents and vowel marks (`data.search`,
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
    allow(
        p,
        &[
            "page", "visual", "offset", "limit", "search", "as_table", "after", "bound",
        ],
    )?;
    let flag = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("`{k}` must be true or false")),
    };
    let (as_table, bound) = (flag("as_table")?, flag("bound")?);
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
    // the choices the reader has not made yet
    let ahead = match p.get("after") {
        None | Some(Value::Null) => None,
        Some(list) => Some(crate::interact::ahead(s, view, list)?),
    };
    let view = ahead.as_ref().unwrap_or(view);
    // the reader's View as, and its state, as the snapshot evaluates the visual
    let _view_as = crate::call_scope::view_as(view.view_as().cloned());
    let effective = crate::interact::effective_shown(s, view, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let (page, v) = crate::interact::find_visual(report, p)?;
    if search.is_some() && (as_table || !by_rows(v)) {
        return Err("`search` reads the rows of a slicer of one field, a table or a multi-row card".into());
    }
    // (one that needs what the server's model roles hide says no more than its snapshot, even where the rows asked for
    // do not read it: a level not opened yet)
    let mut data = match s.conceals(v) {
        true => json!({"status": "error", "reason": crate::snapshot::CONCEALED}),
        false => crate::preview::visual_window(s, report, page, v, (offset, limit), search, as_table),
    };
    // a visual that another's selection highlights: the lit part of the rows read, as the snapshot gives it
    if !as_table
        && let Some(e) = &effective
        && let Some(h) = &e.highlight
        && !s.conceals(v)
    {
        let key = (page.name.clone(), v.name.clone());
        if e.highlight_targets.contains(&key) {
            data = lit(s, h, key, data);
        }
    }
    if let Some(mut told) = crate::role_values::Told::of(s) {
        told.data(v, &mut data);
    }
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
    if bound && let Some(o) = out.as_object_mut() {
        o.insert("bound".into(), bound_in(s, report, page, v));
    }
    Ok(out)
}

/// Most windows of a visual's result under a selection read for the lit part of one of its windows.
const LIT_WINDOWS: usize = 20;

/// `data`, a window of the visual `key` = (page, visual), with the part of its rows that another visual's
/// selection highlights ([`crate::interact::merge_highlights`]); `h`: the report under that selection. Its
/// categories there are fewer, and in another order when a value sorts them: its windows are read from the
/// first until every row of `data` is met, [`LIT_WINDOWS`] at most.
fn lit(s: &Session, h: &bicraft_report::Report, key: (String, String), data: Value) -> Value {
    let found = h.pages.iter().find(|p| p.name == key.0);
    let found = found.and_then(|p| Some((p, p.visuals.iter().find(|v| v.name == key.1)?)));
    let Some((page, v)) = found else {
        return data;
    };
    // (the points kept of a continuous axis are not those kept under the selection)
    let sampled = |d: &Value| {
        let n = |k: &str| d.pointer(k).and_then(Value::as_u64);
        n("/categories/sampled").is_some_and(|all| n("/categories/all").is_some_and(|kept| kept < all))
    };
    let columns = data.get("columns").and_then(Value::as_array);
    let groups: Vec<usize> = columns
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, c)| c.get("kind").and_then(Value::as_str) == Some("column"))
        .map(|(i, _)| i)
        .collect();
    let member = |r: &Value| -> String {
        let cells = groups
            .iter()
            .map(|i| r.get(*i).unwrap_or(&Value::Null).to_string());
        cells.collect::<Vec<_>>().join("\u{1}")
    };
    let rows_of = |d: &Value| {
        d.get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut wanted: std::collections::HashSet<String> = rows_of(&data).iter().map(&member).collect();
    let mut all: Option<Value> = None;
    let (mut offset, mut ended) = (0usize, false);
    for _ in 0..LIT_WINDOWS {
        let mut d = crate::preview::visual_window(s, h, page, v, (offset, MAX_WINDOW), None, false);
        if d.get("status").and_then(Value::as_str) != Some("ok") {
            // (nothing is lit, or the reason why it cannot be said)
            all.get_or_insert(d);
            ended = true;
            break;
        }
        let (from, held) = bicraft_render::further::window_span(&d, offset);
        let rows = rows_of(&d);
        for r in &rows {
            wanted.remove(&member(r));
        }
        offset = from.saturating_add(held);
        ended = held == 0 || d.get("truncated").and_then(Value::as_bool) != Some(true);
        ended |= wanted.is_empty();
        if sampled(&d) || sampled(&data) {
            d = json!({"status": "error", "reason": "the points read under the selection are not those drawn"});
            ended = true;
        }
        match &mut all {
            None => all = Some(d),
            Some(all) => {
                for at in ["/rows", "/subtotals/0/data"] {
                    let more = d
                        .pointer_mut(at)
                        .and_then(Value::as_array_mut)
                        .map(std::mem::take);
                    if let Some(to) = all.pointer_mut(at).and_then(Value::as_array_mut) {
                        to.extend(more.into_iter().flatten());
                    }
                }
            }
        }
        if ended {
            break;
        }
    }
    let Some(mut part) = all else {
        return data;
    };
    if let Some(o) = part.as_object_mut() {
        o.insert("truncated".into(), json!(!ended));
    }
    let mut held = HashMap::from([(key.clone(), data)]);
    let parts = HashMap::from([(key.clone(), part)]);
    let keys = crate::datasrc::member_keys(s.model.as_ref());
    crate::interact::merge_highlights(&mut held, &parts, &keys);
    held.remove(&key).unwrap_or_default()
}

/// What the measures written in the texts of `v` give (`bound_values.rs`), under the keys the snapshot has
/// them in: `text`, `title`, `button`...
fn bound_in(s: &Session, report: &bicraft_report::Report, page: &bicraft_report::Page, v: &Visual) -> Value {
    let mut out = Map::new();
    if let Some(t) = crate::snapshot::text_of(v) {
        out.insert("text".into(), t);
    }
    let fields = crate::bound_values::fields(v);
    let alone = crate::bound_values::synthetic(v, &fields);
    let data = match fields.is_empty() {
        true => None,
        false if s.conceals(v) || s.conceals(&alone) => {
            Some(json!({"status": "error", "reason": crate::snapshot::CONCEALED}))
        }
        false => Some(crate::preview::visual_window(
            s,
            report,
            page,
            &alone,
            (0, 1),
            None,
            false,
        )),
    };
    crate::bound_values::apply(&mut out, v, &fields, data.as_ref(), s.model.as_ref());
    Value::Object(out)
}

/// Table result `d` without its rows, nor what it gives row by row.
pub(crate) fn without_rows(mut d: Value) -> Value {
    if let Some(o) = d.as_object_mut() {
        o.remove("formats");
    }
    Value::Object(Held::of(d, Cut::Rows, None).take(&[]))
}

/// Whether visual `v`'s windows are ranges of its rows: a table, a multi-row card, a slicer of one
/// field, BIcraft's List slicer, or its Card with a card for each value.
pub(crate) fn by_rows(v: &bicraft_report::Visual) -> bool {
    match v.visual_type.as_deref() {
        Some("tableEx" | "multiRowCard") => true,
        Some("slicer" | "listSlicer" | "advancedSlicerVisual") => v.fields.len() <= 1,
        // BIcraft's own two whose layout takes a window of them (`bicraft_render::further`)
        Some(own) => match crate::identity::kind_of(own) {
            Some("slicer") => v.fields.len() <= 1,
            Some("card") => v.fields.iter().any(|b| b.role.eq_ignore_ascii_case("category")),
            _ => false,
        },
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
            blank: s.ui_language_now().blank().to_string(),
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

/// A whole result as it is kept for its windows (G246): its rows as columns, and what every window
/// would otherwise work out from all of them, worked out once. A window then writes its own rows
/// only.
#[derive(Debug)]
pub(crate) struct Held {
    /// The result but its rows (`rows`, a matrix's subtotal rows, what dresses them).
    rest: Value,
    rows: Rows,
    /// What a chart draws without its legend or its breakdown (`data.subtotals`).
    wider: Option<wider::Held>,
    layout: Layout,
}

/// A whole result's rows: as columns, or written one by one and packed.
#[derive(Debug)]
enum Rows {
    Every(Every),
    Packed {
        rows: Packed,
        highlights: Option<Packed>,
        /// A matrix's subtotal rows, by entry of `subtotals`.
        levels: Vec<Option<Packed>>,
    },
}

/// Rows whatever holds them, by column of the data.
trait Table {
    fn count(&self) -> usize;
    /// The value of a column on a row, as it is written.
    fn at(&self, row: usize, column: usize) -> Value;
    /// [`Table::at`] as a number, when it is one.
    fn number(&self, row: usize, column: usize) -> Option<f64> {
        self.at(row, column).as_f64()
    }
    /// The rows numbered by the values of some columns.
    fn numbered(&self, columns: &[usize]) -> Numbered;
    /// The rows numbered by the values of a column, a continuous axis, and the place there of each number's
    /// value (none for no number or date).
    fn axis(&self, column: usize) -> (Numbered, Vec<Option<f64>>) {
        let of = self.numbered(&[column]);
        let place = |r: &u32| bicraft_render::place_of(&self.at(*r as usize, column));
        let places = of.first.iter().map(place).collect();
        (of, places)
    }
    /// The rows `at`, in that order.
    fn pick(&self, at: &[usize]) -> Value;
}

impl Table for ColumnRows {
    fn count(&self) -> usize {
        self.len()
    }

    fn at(&self, row: usize, column: usize) -> Value {
        self.value(row, column)
    }

    fn number(&self, row: usize, column: usize) -> Option<f64> {
        ColumnRows::number(self, row, column)
    }

    fn axis(&self, column: usize) -> (Numbered, Vec<Option<f64>>) {
        ColumnRows::axis(self, column)
    }

    fn numbered(&self, columns: &[usize]) -> Numbered {
        ColumnRows::numbered(self, columns)
    }

    fn pick(&self, at: &[usize]) -> Value {
        ColumnRows::pick(self, at)
    }
}

impl Table for Packed {
    fn count(&self) -> usize {
        self.len()
    }

    fn at(&self, row: usize, column: usize) -> Value {
        self.get(row)
            .and_then(|mut r| r.get_mut(column).map(Value::take))
            .unwrap_or(Value::Null)
    }

    fn numbered(&self, columns: &[usize]) -> Numbered {
        let mut at: HashMap<String, u32> = HashMap::new();
        let mut out = Numbered::default();
        let mut key = String::new();
        for i in 0..self.len() {
            cells_text(&mut key, &self.get(i).unwrap_or(Value::Null), columns);
            let n = match at.get(&key) {
                Some(n) => *n,
                None => {
                    let n = number(at.len());
                    at.insert(key.clone(), n);
                    out.first.push(number(i));
                    n
                }
            };
            out.of.push(n);
        }
        out
    }

    fn pick(&self, at: &[usize]) -> Value {
        Packed::pick(self, at)
    }
}

impl Rows {
    fn table(&self) -> &dyn Table {
        match self {
            Rows::Every(e) => &e.main.rows,
            Rows::Packed { rows, .. } => rows,
        }
    }

    /// The rows of entry `i` of `subtotals`, when they are kept here.
    fn level(&self, i: usize) -> Option<&dyn Table> {
        match self {
            Rows::Every(e) => Some(&e.levels.get(i)?.as_ref()?.rows),
            Rows::Packed { levels, .. } => Some(levels.get(i)?.as_ref()?),
        }
    }

    fn len(&self) -> usize {
        self.table().count()
    }

    /// Keeps the rows where `keep` is true.
    fn keep(&mut self, keep: &[bool]) {
        let kept = |p: &Packed| {
            let on = keep.iter().enumerate().filter(|(_, on)| **on);
            Packed::of(on.filter_map(|(i, _)| p.get(i)).collect())
        };
        match self {
            Rows::Every(e) => e.main.rows.keep(keep),
            Rows::Packed { rows, highlights, .. } => {
                *rows = kept(rows);
                *highlights = highlights.as_ref().map(kept);
            }
        }
    }

    fn size(&self) -> usize {
        match self {
            Rows::Every(e) => e.size(),
            Rows::Packed {
                rows,
                highlights,
                levels,
            } => highlights
                .iter()
                .chain(levels.iter().flatten())
                .map(Packed::size)
                .fold(rows.size(), usize::saturating_add),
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
    /// `series`: the legend's values over the whole result, which keep their colours in every window.
    Multiples {
        of: Vec<u32>,
        per: Vec<usize>,
        series: Option<Vec<Value>>,
    },
    Range(Range),
    /// Not cut: the `unsupported` answer its windows get.
    Refused(Value),
}

/// The bytes numbers `v` hold in memory.
fn held_by<T>(v: &[T]) -> usize {
    std::mem::size_of_val(v)
}

/// The rows of `d` under `key`, taken out of it (none at their place).
fn taken(d: &mut Value, key: &str) -> Option<Vec<Value>> {
    d.get_mut(key).and_then(Value::as_array_mut).map(std::mem::take)
}

impl Held {
    /// Whole result `d` (one whose `status` is `ok`), laid out for windows of kind `cut`; `every`
    /// its rows, unless it writes them.
    pub(crate) fn of(mut d: Value, cut: Cut<'_>, every: Option<Every>) -> Held {
        if let Some(o) = d.as_object_mut() {
            o.remove(EVERY);
        }
        // a whole range whose points were chosen while it was evaluated
        let chosen = d.as_object_mut().and_then(|o| o.remove(REDUCED));
        let wider = match cut {
            Cut::Chart(_) => wider::Held::taken(&mut d),
            _ => None,
        };
        let mut rows = match every {
            Some(e) => Rows::Every(e),
            None => Rows::Packed {
                rows: Packed::of(taken(&mut d, "rows").unwrap_or_default()),
                highlights: taken(&mut d, "highlights").map(Packed::of),
                levels: match (cut, d.get_mut("subtotals").and_then(Value::as_array_mut)) {
                    (Cut::Matrix(_), Some(levels)) => levels
                        .iter_mut()
                        .map(|l| taken(l, "data").map(Packed::of))
                        .collect(),
                    _ => Vec::new(),
                },
            },
        };
        let layout = match cut {
            Cut::Rows => Ok(Layout::Rows),
            Cut::Matrix(table) => Body::of(&d, &rows, table).map(Layout::Body),
            Cut::Chart(c) => chart_layout(&mut d, &mut rows, chosen, c, wider.as_ref()),
        };
        let layout = layout.unwrap_or_else(|why| Layout::Refused(unsupported(&why)));
        if matches!(layout, Layout::Refused(_)) {
            d = Value::Null;
            rows = Rows::Packed {
                rows: Packed::default(),
                highlights: None,
                levels: Vec::new(),
            };
        }
        Held {
            rest: d,
            rows,
            wider,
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
            Layout::Multiples { of, per, series } => series
                .iter()
                .flatten()
                .map(bytes)
                .fold(held_by(of).saturating_add(held_by(per)), usize::saturating_add),
            Layout::Range(r) => r.series.iter().flatten().map(bytes).sum(),
            Layout::Refused(why) => bytes(why),
        };
        bytes(&self.rest)
            .saturating_add(self.rows.size())
            .saturating_add(self.wider.as_ref().map_or(0, wider::Held::size))
            .saturating_add(layout)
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
        let mut out = match &self.layout {
            Layout::Rows => return self.cut_rows(offset, limit, exact, search),
            Layout::Body(b) => self.cut_matrix(b, offset, limit),
            Layout::Categories(c) => self.cut_chart(c, offset, limit),
            Layout::Multiples { of, per, series } => {
                let mut out = self.cut_multiples(of, per, offset, limit);
                if let (Some(s), Some(m)) = (series, out.get_mut("multiples").and_then(Value::as_object_mut))
                {
                    m.insert("series".into(), Value::Array(s.clone()));
                }
                out
            }
            Layout::Range(r) => self.whole_range(r),
            Layout::Refused(why) => return Some(why.clone()),
        };
        if let Some(w) = &self.wider {
            let level = w.of(out
                .get("rows")
                .and_then(Value::as_array)
                .map_or(&[], Vec::as_slice));
            out.insert("subtotals".into(), json!([level]));
        }
        Some(Value::Object(out))
    }

    /// The result with its rows `at` only, and what it gives row by row (`highlights`,
    /// `error_bars` bounds, `row_colors`, `cell_styles` renumbered) for them.
    fn take(&self, at: &[usize]) -> Map<String, Value> {
        let (packed, highlights) = match &self.rows {
            Rows::Every(e) => {
                let mut out = self.rest.as_object().cloned().unwrap_or_default();
                let (rows, dressed) = e.main.window(at);
                out.insert("rows".into(), rows);
                dressed.put(&mut out);
                return out;
            }
            Rows::Packed { rows, highlights, .. } => (rows, highlights),
        };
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
                "rows" => packed.pick(at),
                "highlights" => highlights.as_ref().map_or_else(|| v.clone(), |h| h.pick(at)),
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
                    let styles: Vec<Value> = v
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|st| {
                            let r = to.get(&st.get("r").and_then(Value::as_u64)?)?;
                            let mut st = st.clone();
                            st["r"] = json!(r);
                            Some(st)
                        })
                        .collect();
                    // (none of these rows has one: no key, as `Dressed::put` leaves it)
                    if styles.is_empty() {
                        continue;
                    }
                    Value::Array(styles)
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
    /// is evaluated on its own) when the window is not all in it, a result past [`whole_rows`], or
    /// when `exact` (visual calculations or "Show value as", which read every row) and it is not
    /// whole.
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
                    "the visual has more than {given} rows: a search reads the values shown first only"
                )));
            }
            Some((q, labels)) => {
                let q = bicraft_env::letters::searched(q);
                let found: Vec<usize> = (0..given)
                    .filter(|i| {
                        let text = labels.text(&self.rows.table().at(*i, 0));
                        bicraft_env::letters::searched(&text).contains(&q)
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
                let (Some(held), Some(l)) = (self.rows.level(i), l.as_object_mut()) else {
                    continue;
                };
                let at = match b.levels.get(i) {
                    Some(Some(of)) => kept(of),
                    _ => (0..held.count()).collect(),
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
        // (an item of a slicer is told by its first rows)
        let most = c.above.as_ref().map_or(usize::MAX, |_| ITEM_ROWS);
        let rows_of = |k: usize| c.per.get(k).copied().unwrap_or(0).min(most);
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
        // the items above the first row's, listed before the window; and an open item at its end whose own are
        // not in it: no row tells it, so the next window has it
        let mut within = 0usize;
        if let Some(above) = &c.above {
            while end > start.saturating_add(1) && end < all && rows_of(end.saturating_sub(1)) == 0 {
                end = end.saturating_sub(1);
            }
            let mut at = (start..end).find(|k| rows_of(*k) > 0);
            while let Some(up) = at.and_then(|k| above.get(k)).filter(|u| **u != NO_PATH) {
                let up = *up as usize;
                within = within.saturating_add(usize::from(up < start));
                at = Some(up);
            }
        }
        let mut rows = rows_in_range(&c.of, first..end);
        let mut window = Map::new();
        if let Some(above) = &c.above {
            let mut given: HashMap<u32, usize> = HashMap::new();
            rows.retain(|r| {
                let n = given.entry(c.of.get(*r).copied().unwrap_or(NO_PATH)).or_default();
                *n = n.saturating_add(1);
                *n <= most
            });
            if within > 0 {
                window.insert("within".into(), json!(within));
            }
            // an item whose rows are not all here cannot be told ticked whole by them
            let more = |k: usize| c.per.get(k).is_some_and(|n| *n > most);
            let inside = |k: usize| above.get(k).is_some_and(|u| *u != NO_PATH);
            if within > 0 || inside(end) || (start..end).any(more) {
                window.insert("in_part".into(), json!(true));
            }
        }
        let mut out = self.take(&rows);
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

/// The member paths of a matrix's rows and of its subtotal levels', numbered as they are met. A
/// path is the one above it and its last member, told apart by its value as it is written.
struct Paths<'a> {
    /// The data's rows, then each level's.
    tables: Vec<&'a dyn Table>,
    /// The row fields.
    fields: &'a [usize],
    /// By depth, where each member was first met (a table, a row), and those found again.
    members: Vec<(Vec<(u32, u32)>, Slots)>,
    above: Vec<u32>,
    /// The last member of each path.
    last: Vec<u32>,
    found: Slots,
}

impl<'a> Paths<'a> {
    fn new(tables: Vec<&'a dyn Table>, fields: &'a [usize]) -> Self {
        Paths {
            tables,
            fields,
            members: fields.iter().map(|_| Default::default()).collect(),
            above: Vec::new(),
            last: Vec::new(),
            found: Slots::default(),
        }
    }

    /// The member met `n`-th at depth `depth` (from 0).
    fn member(&self, depth: usize, n: u32) -> Value {
        let met = self.members.get(depth).and_then(|(m, _)| m.get(n as usize));
        match (met, self.fields.get(depth)) {
            (Some((t, row)), Some(c)) => self
                .tables
                .get(*t as usize)
                .map_or(Value::Null, |t| t.at(*row as usize, *c)),
            _ => Value::Null,
        }
    }

    /// The path of each row of table `t`, at each of the `depth` first depths.
    fn along(&mut self, t: usize, depth: usize) -> Vec<Vec<u32>> {
        let Some(table) = self.tables.get(t).copied() else {
            return Vec::new();
        };
        let mut out: Vec<Vec<u32>> = Vec::new();
        for (d, c) in self.fields.iter().enumerate().take(depth) {
            // this table's members, by their numbers over every table
            let numbered = table.numbered(&[*c]);
            let to: Vec<u32> = match self.members.get_mut(d) {
                Some((met, slots)) => numbered
                    .first
                    .iter()
                    .map(|row| {
                        let next = number(met.len());
                        let text = |t: u32, row: u32| {
                            let t = self.tables.get(t as usize);
                            t.map_or(Value::Null, |t| t.at(row as usize, *c)).to_string()
                        };
                        let n = slots.find_or_add(&text(number(t), *row), next, |n| {
                            met.get(n as usize)
                                .map_or(String::new(), |(t, row)| text(*t, *row))
                        });
                        if n == next {
                            met.push((number(t), *row));
                        }
                        n
                    })
                    .collect(),
                None => Vec::new(),
            };
            let mut paths = Vec::with_capacity(numbered.of.len());
            for (i, n) in numbered.of.iter().enumerate() {
                let up = d
                    .checked_sub(1)
                    .and_then(|u| out.get(u)?.get(i))
                    .copied()
                    .unwrap_or(NO_PATH);
                let member = to.get(*n as usize).copied().unwrap_or(NO_PATH);
                let next = number(self.above.len());
                let (above, last) = (&self.above, &self.last);
                let path = self.found.find_or_add(&(up, member), next, |p| {
                    let at = |v: &[u32]| v.get(p as usize).copied().unwrap_or(NO_PATH);
                    (at(above), at(last))
                });
                if path == next {
                    self.above.push(up);
                    self.last.push(member);
                }
                paths.push(path);
            }
            out.push(paths);
        }
        out
    }

    /// The members of path `path`, top level first.
    fn members_of(&self, path: u32) -> Vec<Value> {
        let mut up = Vec::new();
        let mut p = path as usize;
        while let (Some(above), Some(last)) = (self.above.get(p), self.last.get(p)) {
            up.push(*last);
            p = *above as usize;
        }
        up.iter()
            .rev()
            .enumerate()
            .map(|(d, n)| self.member(d, *n))
            .collect()
    }
}

/// Each of `paths` once, in order of first appearance.
fn each_once(paths: &[u32], all: usize) -> Vec<u32> {
    let mut seen = vec![false; all];
    let new = |p: &&u32| match seen.get_mut(**p as usize) {
        Some(s) => !std::mem::replace(s, true),
        None => false,
    };
    paths.iter().filter(new).copied().collect()
}

impl Body {
    /// The body rows of matrix data `d` (its whole result, `rows` its rows) under its
    /// `format.table`, laid out once per result kept; why not for a result that is not whole, a
    /// matrix without row fields or without its subtotals.
    fn of(d: &Value, rows: &Rows, table: &Value) -> Result<Body, String> {
        let r_i = row_fields(d);
        if r_i.is_empty() {
            return Err("a matrix without row fields has one row".into());
        }
        let given = rows.len();
        if partial(d, given) {
            return Err(format!(
                "the matrix's result has more than {given} rows: its rows past the first are not read"
            ));
        }
        // without the engine's subtotals the renderer would add up the window's leaves only
        let Some(subtotals) = d.get("subtotals").and_then(Value::as_array) else {
            let why = d.get("subtotals_reason").and_then(Value::as_str);
            let why = why.map(|w| format!(" ({w})")).unwrap_or_default();
            return Err(format!(
                "the matrix's subtotals could not be evaluated{why}: its rows past the first are not read"
            ));
        };
        // the tables: the data's rows, then each level's that is of some row fields
        let dims = |l: &Value| {
            let n = |k: &str| l.get(k).and_then(whole).unwrap_or(0);
            (n("rows"), n("columns"))
        };
        let mut tables = vec![rows.table()];
        let at: Vec<Option<usize>> = subtotals
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let level = rows.level(i).filter(|_| dims(l).0 > 0)?;
                tables.push(level);
                Some(tables.len().saturating_sub(1))
            })
            .collect();
        let nr = r_i.len();
        let mut paths = Paths::new(tables, &r_i);
        let mut leaves = paths.along(0, nr);
        let mut levels = Vec::with_capacity(at.len());
        // the members of each depth: in their subtotal level's order, else in the rows'
        let mut members: Vec<Option<Vec<u32>>> = vec![None; nr];
        for (t, l) in at.iter().zip(subtotals) {
            let (depth, columns) = dims(l);
            let of = t.and_then(|t| paths.along(t, depth).pop());
            if let (Some(of), 0, true) = (&of, columns, depth < nr)
                && let Some(m) = depth.checked_sub(1).and_then(|d| members.get_mut(d))
            {
                *m = Some(each_once(of, paths.above.len()));
            }
            levels.push(of);
        }
        let members: Vec<Vec<u32>> = members
            .into_iter()
            .zip(&leaves)
            .map(|(m, of)| m.unwrap_or_else(|| each_once(of, paths.above.len())))
            .collect();
        let mut depth = 0;
        let rows = bicraft_render::matrix_outline(
            d,
            &members,
            &|p| paths.above.get(p as usize).copied().unwrap_or(NO_PATH),
            &|p| paths.members_of(p),
            table,
        )
        .into_iter()
        .map(|(path, d, kind)| {
            depth = depth.max(d);
            BodyRow {
                path,
                depth: u8::try_from(d).unwrap_or(u8::MAX),
                kind,
            }
        })
        .collect();
        Ok(Body {
            rows,
            of: leaves.pop().unwrap_or_default(),
            above: paths.above,
            levels,
            depth,
        })
    }
}

/// Whether data `d` says it has more rows than the `given` ones, or does not say how many.
fn partial(d: &Value, given: usize) -> bool {
    let total = d.get("total_rows").and_then(whole);
    d.get("truncated").and_then(Value::as_bool) == Some(true) || total.is_none_or(|t| t > given)
}

/// Most rows one window of a chart's categories holds (the rows the renderer reads of a visual's
/// data): a window of many series holds fewer categories.
const CHART_WINDOW_ROWS: usize = 5_000;

/// Most rows of one item of a hierarchy slicer a window gives: those under a closed item are not listed, and a
/// country of 50,000 customers would leave no room for the next one.
const ITEM_ROWS: usize = 200;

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
    /// The items open of a hierarchy slicer (`slicer.open` of the snapshot): those under them are items too.
    pub open: Option<Value>,
    /// Which texts are one item, in the model's language.
    pub identity: bicraft_locale::collation::TextIdentity,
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
    /// Of each item of a hierarchy slicer, the item above it ([`NO_PATH`]: none).
    above: Option<Vec<u32>>,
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
/// (`cut.items`) categories are its first column's values. A result that is not whole, a chart
/// without a category column, a waterfall over a continuous axis, without a breakdown or
/// expanded several levels are refused, with why: their categories are not one to one with the
/// scroll bar's. `rows` are its rows, `chosen` what was said of them when their points were chosen while they
/// were evaluated ([`REDUCED`]), `wider` what it draws for its whole categories.
fn chart_layout(
    d: &mut Value,
    rows: &mut Rows,
    chosen: Option<Value>,
    cut: &ChartCut,
    wider: Option<&wider::Held>,
) -> Result<Layout, String> {
    let refuse = |why: &str| Err(why.to_string());
    let given = rows.len();
    let partial = partial(d, given);
    if let Some(mi) = cut.multiples {
        if partial {
            return refuse(&format!(
                "the visual's result has more than {given} rows: its small multiples past those shown first are not read"
            ));
        }
        let table = rows.table();
        let numbered = table.numbered(&[mi]);
        let values: Vec<Value> = firsts(table, &numbered, mi, usize::MAX);
        let keys = d
            .get("columns")
            .and_then(|c| c.get(mi))
            .and_then(bicraft_render::sort_keys_of);
        let (ranks, all) = bicraft_render::multiple_ranks(cut.lang, keys.as_ref(), &values);
        let of: Vec<u32> = numbered
            .of
            .iter()
            .map(|n| ranks.get(*n as usize).copied().map_or(u32::MAX, number))
            .collect();
        let legend = d.get("columns").and_then(Value::as_array).and_then(|columns| {
            columns.iter().position(|c| {
                let role = c.get("role").and_then(Value::as_str).unwrap_or_default();
                role.eq_ignore_ascii_case("Series") || role.eq_ignore_ascii_case("Legend")
            })
        });
        return Ok(Layout::Multiples {
            per: counts(&of, all),
            of,
            series: legend.map(|l| firsts(table, &table.numbered(&[l]), l, MAX_WINDOW)),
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
    // renderer's labels, joined), on a categorical axis
    let levels: Vec<usize> = if cut.items { vec![0] } else { cats.clone() };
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
    let range = |m: &Value| {
        let n = |k: &str| m.get(k).and_then(whole).unwrap_or(0);
        Layout::Range(Range {
            kept: n("kept"),
            all: n("sampled"),
            series: m.get("series").and_then(Value::as_array).cloned(),
        })
    };
    if continuous && let Some(m) = &chosen {
        return Ok(range(m));
    }
    if partial {
        return refuse(&format!(
            "the visual's result has more than {given} rows: its categories or items past those shown first are not read"
        ));
    }
    if continuous && let Some((keep, m)) = kept_points(&columns, rows.table()) {
        rows.keep(&keep);
        if let Some(o) = d.as_object_mut() {
            keep_rows(o, &keep);
        }
        return Ok(range(&m));
    }
    // each row's category, the categories in order of first appearance
    let table = rows.table();
    if cut.items {
        let open = cut.open.as_ref().unwrap_or(&Value::Null);
        let (of, above) = shown_items(table, columns.len(), open, cut.identity);
        return Ok(Layout::Categories(Categories {
            per: counts(&of, above.len()),
            of,
            steps: None,
            series: None,
            above: Some(above),
        }));
    }
    let of = table.numbered(&levels);
    let all = of.first.len();
    let series = columns
        .iter()
        .position(|c| role(c, "Series"))
        .map(|li| firsts(table, &table.numbered(&[li]), li, MAX_WINDOW));
    if continuous {
        return Ok(Layout::Range(Range {
            kept: all,
            all,
            series,
        }));
    }
    let steps = match waterfall {
        Some(w) => {
            let value = |row: usize, column: usize| table.at(row, column);
            let whole = wider.map(|l| l.values(&columns, ci));
            let whole = whole.as_ref().map(|w| w as &dyn Fn(&Value) -> Option<f64>);
            let steps = bicraft_render::waterfall_steps(&columns, given, &value, whole, w);
            match steps.filter(|s| s.len() == all) {
                Some(s) => Some(s),
                None => return refuse("the waterfall's steps could not be counted"),
            }
        }
        None => None,
    };
    Ok(Layout::Categories(Categories {
        per: counts(&of.of, all),
        of: of.of,
        steps,
        series,
        above: None,
    }))
}

/// The items a hierarchy slicer of `levels` fields shows with `open` open (`slicer.open` of the snapshot), as
/// the renderer lists them (`bicraft_render::slicer_levels`): of each row, the place of the deepest item
/// shown for it; of each item, that of the item above it ([`NO_PATH`]: none).
fn shown_items(
    table: &dyn Table,
    levels: usize,
    open: &Value,
    identity: bicraft_locale::collation::TextIdentity,
) -> (Vec<u32>, Vec<u32>) {
    use bicraft_render::slicer_levels::{MAX_LEVELS, Open};
    let open = Open::of(open, identity);
    let rows = table.count();
    /// An item while they are counted: the item above it, and those under it.
    #[derive(Default)]
    struct Item {
        above: Option<usize>,
        under: Vec<usize>,
    }
    let mut items: Vec<Item> = Vec::new();
    // each row's deepest item shown so far, and whether it goes on to the next level
    let mut of: Vec<Option<usize>> = vec![None; rows];
    let mut goes_on: Vec<bool> = vec![true; rows];
    let columns: Vec<usize> = (0..levels.min(MAX_LEVELS)).collect();
    for level in 0..columns.len() {
        if !goes_on.contains(&true) {
            break;
        }
        let upto = columns.get(..=level).unwrap_or_default();
        let numbered = table.numbered(upto);
        let mut known: Vec<Option<(usize, bool)>> = vec![None; numbered.first.len()];
        for (r, n) in numbered.of.iter().enumerate() {
            if goes_on.get(r) != Some(&true) {
                continue;
            }
            let Some(slot) = known.get_mut(*n as usize) else {
                continue;
            };
            let above = of.get(r).copied().flatten();
            let (i, is_open) = *slot.get_or_insert_with(|| {
                let path: Vec<Value> = upto.iter().map(|c| table.at(r, *c)).collect();
                let i = items.len();
                items.push(Item {
                    above,
                    under: Vec::new(),
                });
                if let Some(a) = above.and_then(|a| items.get_mut(a)) {
                    a.under.push(i);
                }
                (i, level.saturating_add(1) < columns.len() && open.is_open(&path))
            });
            if let (Some(o), Some(g)) = (of.get_mut(r), goes_on.get_mut(r)) {
                *o = Some(i);
                *g = is_open;
            }
        }
    }
    // their places as they are listed: each open item's own under it
    let mut place: Vec<u32> = vec![NO_PATH; items.len()];
    let mut above: Vec<u32> = Vec::with_capacity(items.len());
    let tops = items.iter().enumerate().filter(|(_, x)| x.above.is_none());
    let mut next: Vec<usize> = tops.map(|(i, _)| i).collect();
    next.reverse();
    while let Some(i) = next.pop() {
        let Some(x) = items.get(i) else { continue };
        if let Some(p) = place.get_mut(i) {
            *p = number(above.len());
        }
        let over = x.above.and_then(|a| place.get(a)).copied();
        above.push(over.unwrap_or(NO_PATH));
        next.extend(x.under.iter().rev());
    }
    let of = of
        .into_iter()
        .map(|i| i.and_then(|i| place.get(i)).copied().unwrap_or(NO_PATH));
    (of.collect(), above)
}

/// The values of column `column` the rows of `table` are numbered by, the `most` first.
fn firsts(table: &dyn Table, numbered: &Numbered, column: usize, most: usize) -> Vec<Value> {
    let first = numbered.first.iter().take(most);
    first.map(|r| table.at(*r as usize, column)).collect()
}

/// The rows of a chart's sorted result (`columns` its shown columns) that its drawing keeps over a
/// continuous axis (`bicraft_render::keep_points`), and the entry that tells [`chart_layout`] so
/// ([`REDUCED`]); `None` when the axis is not continuous or every point is drawn.
pub(crate) fn continuous_kept(columns: &[Value], rows: &ColumnRows) -> Option<(Vec<bool>, Value)> {
    kept_points(columns, rows)
}

fn kept_points(columns: &[Value], table: &dyn Table) -> Option<(Vec<bool>, Value)> {
    if !continuous_axis(columns) {
        return None;
    }
    let (ci, li, vals) = bicraft_render::point_columns(columns)?;
    let rows = table.count();
    // each row's category and series, told apart by how they are written
    let (axis, places) = table.axis(ci);
    let legend = li.map(|li| (li, table.numbered(&[li])));
    let nth = |of: &[u32], r: usize| of.get(r).map_or(usize::MAX, |n| *n as usize);
    let of = |r: usize| {
        let series = legend.as_ref().map_or(0, |(_, l)| nth(&l.of, r));
        (nth(&axis.of, r), series)
    };
    let series = legend.as_ref().map_or(1, |(_, l)| l.first.len());
    let y = |r: usize, j: usize| table.number(r, *vals.get(j)?);
    let (on, kept) = bicraft_render::keep_numbered(&places, (rows, series), of, vals.len(), y)?;
    let mut m = Map::new();
    m.insert("kept".into(), json!(kept));
    m.insert("sampled".into(), json!(places.len()));
    if let Some((li, l)) = &legend {
        m.insert("series".into(), Value::Array(firsts(table, l, *li, MAX_WINDOW)));
    }
    Some((on, Value::Object(m)))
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
fn counts(of: &[u32], all: usize) -> Vec<usize> {
    let mut per = vec![0usize; all];
    for c in of {
        if let Some(n) = per.get_mut(*c as usize) {
            *n = n.saturating_add(1);
        }
    }
    per
}

/// A row's number kept in four bytes (a result has at most [`whole_rows`] rows).
fn number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Keeps, of what data `o` gives row by row besides its rows (`error_bars` bounds, `row_colors`,
/// `cell_styles` renumbered), that of the rows where `keep` is true.
fn keep_rows(o: &mut Map<String, Value>, keep: &[bool]) {
    let kept = |a: &mut Value| {
        if let Some(a) = a.as_array_mut() {
            let old = std::mem::take(a);
            a.extend(old.into_iter().zip(keep).filter(|(_, k)| **k).map(|(x, _)| x));
        }
    };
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
