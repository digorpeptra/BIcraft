//! BIcraft Matrix (docs/formats/table-pack.md "Matrix"): row and column members with their
//! values where they meet. The rows' names stand in one column, each level further in, a
//! member's subtotal on its own row; column members stand over their columns, the grand total at
//! the foot. Headers and the grand total stay in place while the rows scroll down and the
//! columns sideways, by whole rows and columns. The columns share the width there is; a value may
//! have a bar in its cells, and the dates of the last column field may be one small line for each
//! row. The Rust twin of
//! `crates/engine/src/table_pack/matrix.ts`.
//!
//! Role: render matrix

use std::collections::HashMap;

use serde_json::{Value, json};

use super::table::{
    BAR, Scroll, anchored, heading, line_of, names_in, opts_of, scroll_bar, value_text_as, whole, zone,
};
use super::waterfall::{DECREASE, INCREASE};
use super::{
    GRID_STYLES, Out, PAD, cell_num, circle, est, fit, grid_line, line, link_ink, look_of, opt_bool,
    opt_color, opt_enum, opt_num, opt_text, options_of, poly, rect, styled_line, text_in,
};
use crate::inks::Ink;
use crate::look::{mix, text_w};
use crate::spec::{Prim, TextOpts, dressed, parse_iso, r2};

/// Most rows, columns, levels and values read.
pub use crate::cuts::MAX_ROWS;
pub const MAX_COLS: usize = 1000;
pub const MAX_LEVELS: usize = 8;
pub const MAX_VALUES: usize = 32;
/// The number a total's column has in the place of a member's.
pub const TOTAL: usize = 1_000_000_000;
/// The rows whose texts give the automatic widths, and most cells read for them.
const MEASURED: usize = 200;
const MEASURED_CELLS: usize = 5000;
/// A level's step, and the room of a row's expand button.
const STEP: f64 = 14.0;
const BUTTON: f64 = 16.0;
/// The narrowest and widest automatic column.
const COL_MIN: f64 = 44.0;
const COL_MAX: f64 = 220.0;
/// Where a header or a value stands in its column.
const ALIGNS: &[&str] = &["auto", "start", "center", "end"];
/// The width a line for each row takes at least, and what a bar adds to its column.
const LINE_W: f64 = 110.0;
const BAR_W: f64 = 64.0;
/// How much higher a row grows in a visual with room for it.
const ROOMIER: f64 = 8.0;
/// The least time between two dates written by their months alone.
const TWO_MONTHS: f64 = 62.0 * super::MS_PER_DAY;
const NO_DATES: &str = "A line for each row needs a date field last in Columns.";
const NO_VALUE: &str = "The value to draw as bars is not one of the matrix's.";
/// What is said of a value to colour that is none of the matrix's.
const NO_RULED: &str = "The value to color by rule is not one of the matrix's.";
/// The room of an icon before the figure of its cell.
const ICON_W: f64 = 14.0;
/// What the rule of the cells colours.
const PAINTS: &[&str] = &["ground", "text", "icon"];
/// Its colours between the lowest and the highest.
const MIDDLE: &str = "#E3A93C";

/// The colours and icons of the cells of one value (options `rules…`): by the author's limits, else along the values of its
/// members' columns. Totals have none: they are no members.
struct Rules {
    /// The value's place.
    v: usize,
    /// `ground`, `text` or `icon`.
    paint: String,
    /// The colours from the lowest to the highest.
    inks: [String; 3],
    /// The limits set, in their order.
    limits: Vec<f64>,
    /// The least and the greatest value.
    span: (f64, f64),
}

impl Rules {
    /// The part of a value: 0 the lowest, 2 the highest. One limit makes two parts; none, three equal ones.
    fn part(&self, v: f64) -> usize {
        let (lo, hi) = self.span;
        let third = (hi - lo) / 3.0;
        match self.limits.as_slice() {
            [] if v < lo + third => 0,
            [] if v < hi - third => 1,
            [a, ..] if v < *a => 0,
            [_, b, ..] if v < *b => 1,
            _ => 2,
        }
    }

    /// The colour of a value: its part's, or along the three without a limit.
    fn ink(&self, v: f64) -> String {
        let [low, middle, high] = &self.inks;
        let (lo, hi) = self.span;
        if self.limits.is_empty() && hi > lo {
            let t = ((v - lo) / (hi - lo) * 2.0).clamp(0.0, 2.0);
            return if t <= 1.0 {
                mix(low, middle, t)
            } else {
                mix(middle, high, t - 1.0)
            };
        }
        match self.part(v) {
            0 => low,
            1 => middle,
            _ => high,
        }
        .clone()
    }

    /// The icon of a value at `x`, `cy`: a triangle down, a dot, a triangle up, each in its part's colour.
    fn icon(&self, v: f64, x: f64, cy: f64) -> Prim {
        let part = self.part(v);
        let ink = self.inks.get(part).map_or("", String::as_str);
        let (a, b) = if part == 0 {
            (cy - 3.5, cy + 3.5)
        } else {
            (cy + 3.5, cy - 3.5)
        };
        if part == 1 {
            circle(x + 4.0, cy, 3.5, ink, 1.0)
        } else {
            poly(&[(x, a), (x + 8.0, a), (x + 4.0, b)], ink, 1.0)
        }
    }
}

/// A column: its members' names from the top level (a total's last is its name), each one's own
/// number, and its value's index.
struct Col {
    path: Vec<String>,
    ids: Vec<usize>,
    v: usize,
    /// The date of its last member (ms since 1970).
    time: Option<f64>,
}

/// A column drawn: the input's `at`, or a line over the dates (each its column and its time) from
/// that one on.
struct Shown {
    at: usize,
    line: Vec<(usize, f64)>,
}

/// The columns drawn: with `lined`, those of the dates under one member are one line for each value.
fn shown_of(cols: &[Col], levels: usize, lined: bool) -> Vec<Shown> {
    let mut out: Vec<Shown> = Vec::new();
    let mut lines: HashMap<(&[usize], usize), usize> = HashMap::new();
    for (at, c) in cols.iter().enumerate() {
        let time = c.time.filter(|_| lined && c.path.len() == levels);
        if let (Some(t), Some((_, above))) = (time, c.ids.split_last()) {
            let i = *lines.entry((above, c.v)).or_insert(out.len());
            if i == out.len() {
                out.push(Shown { at, line: Vec::new() });
            }
            if let Some(s) = out.get_mut(i) {
                s.line.push((at, t));
            }
        } else {
            out.push(Shown { at, line: Vec::new() });
        }
    }
    for s in &mut out {
        s.line.sort_by(|a, b| a.1.total_cmp(&b.1));
    }
    out
}

struct Row<'a> {
    depth: usize,
    label: String,
    /// Whether its members show: "open", "closed", or "" when it has none.
    state: &'static str,
    total: bool,
    cells: &'a [Value],
    /// The cells' own format strings, where they are not their column's.
    formats: &'a [Value],
}

/// The widths of `text`, by the value they are of: `Sales = 120; Margin = 80`.
fn widths_of(text: &str) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    for part in text.split(';') {
        let Some((name, digits)) = part.rsplit_once('=') else {
            continue;
        };
        let (key, digits) = (name.trim().to_lowercase(), digits.trim());
        let whole = (1..=4).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
        if let (false, true, Ok(w)) = (key.is_empty(), whole, digits.parse::<f64>()) {
            out.entry(key).or_insert(w.min(2000.0));
        }
    }
    out
}

fn col_of(c: &Value) -> Col {
    let list = |k: &str| c.get(k).and_then(Value::as_array);
    let path: Vec<String> = list("path")
        .into_iter()
        .flatten()
        .take(MAX_LEVELS)
        .map(|s| line_of(s.as_str().unwrap_or(""), 200))
        .collect();
    let ids = (0..path.len())
        .map(|i| whole(list("ids").and_then(|l| l.get(i)), TOTAL, 0))
        .collect();
    Col {
        path,
        ids,
        v: whole(c.get("v"), MAX_VALUES, 0),
        time: c.get("at").and_then(Value::as_str).and_then(parse_iso),
    }
}

fn row_of<'a>(input: &Value, r: &'a Value) -> Row<'a> {
    let list = |k: &str| r.get(k).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let label = r.get("label").and_then(Value::as_str).unwrap_or("");
    let total = r.get("total") == Some(&Value::Bool(true));
    let line = line_of(label, 200);
    Row {
        depth: whole(r.get("depth"), MAX_LEVELS, 0),
        label: if total {
            line
        } else {
            crate::value_icons::tagged(input, label, line)
        },
        state: match r.get("state").and_then(Value::as_str) {
            Some("open") => "open",
            Some("closed") => "closed",
            _ => "",
        },
        total,
        cells: list("cells"),
        formats: list("formats"),
    }
}

/// The room of the arrow beside the header the rows are sorted by.
const ARROW: f64 = 11.0;

/// Lays out `{body: [{depth, label, state, total, cells, formats?}…], cols: [{path, ids, v, at?}…], names,
/// formats, rowName, options, text, first, firstAcross}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let mut out = Out::default();
    let none = Vec::new();
    let body = input.get("body").and_then(Value::as_array).unwrap_or(&none);
    let cols: Vec<Col> = input
        .get("cols")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_COLS)
        .map(col_of)
        .collect();
    let n = body.len().min(MAX_ROWS);
    out.cuts.add(
        "Columns not drawn: {0}",
        whole(input.get("colsLeft"), 1_000_000_000, 0),
    );
    if !(w >= 24.0 && h >= 24.0 && w.is_finite() && h.is_finite()) {
        return out;
    }
    if n == 0 {
        out.cuts.nothing(false);
        return out;
    }
    let k = look_of(input);
    let o = options_of(input);
    let names = names_in(input, MAX_VALUES);
    k.push_card(&mut out.prims, w, h);
    let top = heading(&mut out, &k, o, "start", w).max(PAD);
    let vt = text_in(
        input,
        "labels",
        k.name + if k.staged() { 2.0 } else { 0.0 },
        &k.label,
    );
    let values = vt.shown(true);
    let ct = opts_of(o, "colHead", k.name, &k.label);
    let rt = opts_of(o, "rowHead", k.name, &k.label);
    let (vs, cs, rs) = (vt.set.size, ct.set.size, rt.set.size);
    let (x0, x1, y1) = (PAD, w - PAD, h - PAD);
    let mut row_h = vs.max(rs) + opt_num(o, "rowPadding", 0.0, 40.0, if k.staged() { 14.0 } else { 10.0 });
    let head_h = cs + if k.staged() { 14.0 } else { 10.0 };
    let levels = cols.iter().map(|c| c.path.len()).max().unwrap_or(0);
    // the values' names have a row of their own when there are several, or no column members
    let lined = opt_bool(o, "lineShow", false);
    let shown = shown_of(&cols, levels, lined);
    if lined && shown.iter().all(|s| s.line.is_empty()) {
        out.cuts.add(NO_DATES, 1);
    }
    let named = names.len() > 1 || levels == 0;
    let heads = levels + usize::from(named);
    let y0 = top + heads as f64 * head_h;
    // the grand total: the last row, or the last ones with the values on rows
    let total = |r: &&Value| r.get("total") == Some(&Value::Bool(true));
    let mut feet = body.iter().take(n).rev().take_while(total).count();
    let mut m = n - feet;
    let cell = |r: &Row<'_>, c: usize| match (r.cells.get(c), cols.get(c)) {
        (Some(v), Some(col)) if values && !v.is_null() => {
            let own = r.formats.get(c).and_then(Value::as_str);
            value_text_as(input, col.v, own, Some(v), Some(&vt))
        }
        _ => String::new(),
    };
    // the value drawn as bars: the one named, else the first
    let bar_name = o.get("barsValue").and_then(Value::as_str).unwrap_or("").trim();
    let bar_v = if !opt_bool(o, "barsShow", false) {
        None
    } else if bar_name.is_empty() {
        Some(0)
    } else {
        let at = names
            .iter()
            .position(|n| n.trim().to_lowercase() == bar_name.to_lowercase());
        out.cuts.add(NO_VALUE, usize::from(at.is_none()));
        at
    };
    let barred = |s: &Shown| s.line.is_empty() && cols.get(s.at).is_some_and(|c| Some(c.v) == bar_v);
    // the bars' scale, of the members' columns and of the totals': the least and the greatest value
    // and their texts' width; the grand total has no bar
    let totals = |c: usize| cols.get(c).is_some_and(|c| c.ids.contains(&TOTAL));
    let mut scales = [(0.0_f64, 0.0_f64, 0.0_f64); 2];
    for s in shown.iter().filter(|s| barred(s)) {
        let Some(scale) = scales.get_mut(usize::from(totals(s.at))) else {
            continue;
        };
        let (mut lo, mut hi) = ((0.0, None), (0.0, None));
        for r in body.iter().take(m) {
            let v = r.get("cells").and_then(|c| c.get(s.at));
            if let Some(v) = cell_num(v) {
                if v < lo.0 {
                    lo = (v, Some(r));
                } else if v > hi.0 {
                    hi = (v, Some(r));
                }
            }
        }
        for (v, r) in [lo, hi] {
            let w = r.map_or(0.0, |r| est(&cell(&row_of(input, r), s.at), vs));
            *scale = (scale.0.min(v), scale.1.max(v), scale.2.max(w));
        }
    }
    let rule_name = o.get("rulesValue").and_then(Value::as_str).unwrap_or("").trim();
    let rule_v = if !opt_bool(o, "rulesShow", false) {
        None
    } else if rule_name.is_empty() {
        Some(0)
    } else {
        let at = names
            .iter()
            .position(|n| n.trim().to_lowercase() == rule_name.to_lowercase());
        out.cuts.add(NO_RULED, usize::from(at.is_none()));
        at
    };
    let ruled_by =
        |v: usize, s: &Shown| s.line.is_empty() && !totals(s.at) && cols.get(s.at).is_some_and(|c| c.v == v);
    let rules = rule_v.map(|v| {
        let seen = |key: &str, c: &str| opt_color(o, key, &crate::identity::seen(&k, c));
        let mut limits: Vec<f64> = ["rulesLimit1", "rulesLimit2"]
            .iter()
            .filter_map(|key| cell_num(o.get(*key)))
            .collect();
        limits.sort_by(f64::total_cmp);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in shown.iter().filter(|s| ruled_by(v, s)) {
            for r in body.iter().take(m) {
                if let Some(v) = cell_num(r.get("cells").and_then(|c| c.get(s.at))) {
                    (lo, hi) = (lo.min(v), hi.max(v));
                }
            }
        }
        Rules {
            v,
            paint: opt_enum(o, "rulesPaint", PAINTS, "ground").to_string(),
            inks: [
                seen("rulesLow", DECREASE),
                seen("rulesMiddle", MIDDLE),
                seen("rulesHigh", INCREASE),
            ],
            limits,
            span: if lo <= hi { (lo, hi) } else { (0.0, 0.0) },
        }
    });
    let ruled = |s: &Shown| rules.as_ref().filter(|u| ruled_by(u.v, s));
    let iconed = |s: &Shown| {
        if ruled(s).is_some_and(|u| u.paint == "icon") {
            ICON_W
        } else {
            0.0
        }
    };
    let few = m.min(MEASURED).min((MEASURED_CELLS / cols.len().max(1)).max(8));
    let measured: Vec<Row<'_>> = body
        .iter()
        .take(few)
        .map(|r| row_of(input, r))
        .chain(
            body.iter()
                .take(n)
                .skip(m)
                .take(MAX_VALUES + 1)
                .map(|r| row_of(input, r)),
        )
        .collect();
    let buttons = measured.iter().any(|r| !r.state.is_empty());
    // where a row's name starts
    let step = opt_num(o, "rowIndent", 0.0, 60.0, STEP);
    let inset = |r: &Row<'_>| 4.0 + r.depth as f64 * step + if buttons { BUTTON } else { 0.0 };
    let row_name = line_of(input.get("rowName").and_then(Value::as_str).unwrap_or(""), 200);
    let inner = x1 - x0;
    let mut hw = opt_num(o, "rowHeadWidth", 0.0, 2000.0, 0.0);
    if hw <= 0.0 {
        hw = measured.iter().fold(est(&row_name, cs) + 12.0, |a, r| {
            a.max(inset(r) + est(&r.label, rs) + 8.0)
        });
        hw = hw.max(48.0).min((inner * 0.45).max(48.0));
    }
    hw = if n > 0 {
        hw.min(inner - COL_MIN.min(inner * 0.5))
    } else {
        0.0
    };
    let own = opt_num(o, "columnWidth", 0.0, 2000.0, 0.0);
    let fills = opt_bool(o, "fillWidth", !k.earlier);
    let name_of = |v: usize| names.get(v).map_or("", String::as_str);
    let head = |c: &Col| -> String {
        if named {
            name_of(c.v).to_string()
        } else {
            c.path.last().cloned().unwrap_or_default()
        }
    };
    // the width set for the columns of a value, else for them all (0: automatic)
    let each = widths_of(&opt_text(o, "columnWidths", 2000));
    let fixed: Vec<f64> = shown
        .iter()
        .map(|s| {
            let name = cols.get(s.at).map_or("", |c| name_of(c.v));
            each.get(&name.trim().to_lowercase())
                .copied()
                .filter(|w| *w > 0.0)
                .unwrap_or(own)
        })
        .collect();
    let mut wide: Vec<f64> = shown
        .iter()
        .zip(&fixed)
        .map(|(s, own)| {
            if *own > 0.0 {
                return own.max(8.0);
            }
            if !s.line.is_empty() {
                return LINE_W;
            }
            let (i, Some(c)) = (s.at, cols.get(s.at)) else {
                return COL_MIN;
            };
            let widest = measured
                .iter()
                .fold(est(&head(c), cs), |a, r| a.max(est(&cell(r, i), vs)));
            let bar = if barred(s) { BAR_W } else { 0.0 };
            (widest + 16.0).clamp(COL_MIN, COL_MAX) + bar + iconed(s)
        })
        .collect();
    let mut sum: f64 = wide.iter().sum();
    // the bars each take room the other then lacks
    let (mut down, mut across, mut vis, mut room) = (false, false, 0usize, 0.0);
    for _ in 0..3 {
        let foot = feet as f64 * row_h;
        let bar = if across { BAR } else { 0.0 };
        vis = ((y1 - y0 - foot - bar) / row_h).floor().max(0.0) as usize;
        down = m > vis;
        room = inner - hw - if down { BAR } else { 0.0 };
        across = sum > room + 0.01;
        // where the total alone has room, it gives way to the rows and comes last among them
        let one = y1 - y0 - if across { BAR } else { 0.0 } >= row_h;
        if vis == 0 && m > 0 && feet > 0 && one && !k.earlier {
            (feet, m, vis) = (0, n, 1);
            down = m > vis;
            room = inner - hw - if down { BAR } else { 0.0 };
            across = sum > room + 0.01;
        }
    }
    // (only when nothing scrolls: higher rows never hide one)
    if fills && !down && !across && !o.get("rowPadding").is_some_and(Value::is_number) {
        let each = ((y1 - y0) / n as f64).floor();
        row_h = row_h.max(each.min(row_h + ROOMIER));
    }
    // the width left is shared: the row names' column grows to two fifths at most, unless it is set
    let kept = wide.iter().zip(&fixed).filter(|(_, f)| **f > 0.0);
    let kept: f64 = kept.map(|(w, _)| w).sum();
    if fills && sum > kept && sum < room {
        let set = opt_num(o, "rowHeadWidth", 0.0, 2000.0, 0.0) > 0.0;
        if !set && hw > 0.0 {
            let grown = (hw * (hw + room) / (hw + sum)).min(inner * 0.4).max(hw).floor();
            room -= grown - hw;
            hw = grown;
        }
        let free = sum - kept;
        for (cw, _) in wide.iter_mut().zip(&fixed).filter(|(_, f)| **f <= 0.0) {
            // (rounded down: together they never pass the room)
            *cw = (*cw * (room - kept) / free * 100.0).floor() / 100.0;
        }
        sum = wide.iter().sum();
    }
    if room < 8.0 || y0 + if vis == 0 && m > 0 { 0.0 } else { 1.0 } > y1 {
        return out;
    }
    // the last columns that fit whole end the view
    let mut last = shown.len();
    let mut used = 0.0;
    for cw in wide.iter().rev() {
        if used + cw > room + 0.01 {
            break;
        }
        used += cw;
        last -= 1;
    }
    last = last.min(shown.len().saturating_sub(1));
    let c0 = whole(input.get("firstAcross"), TOTAL, 0).min(last);
    // the columns in view: their place in the matrix, their start and their width
    let mut view: Vec<(&Shown, &Col, f64, f64)> = Vec::new();
    let mut x = x0 + hw;
    for (c, (s, own)) in shown.iter().zip(&wide).enumerate().skip(c0) {
        let Some(col) = cols.get(s.at) else { continue };
        let cw = if c == c0 { own.min(room) } else { *own };
        if x + cw > x0 + hw + room + 0.01 {
            break;
        }
        view.push((s, col, x, cw));
        x += cw;
    }
    let right = x.max(x0 + hw);
    let from = whole(input.get("first"), TOTAL, 0).min(m.saturating_sub(vis));
    let back = |out: &mut Out, (xa, xb): (f64, f64), y: f64, bh: f64, fill: &str| {
        let mut p = rect(xa, y, xb - xa, bh, fill, 1.0);
        if let Prim::Rect { deco, .. } = &mut p {
            deco.role = "band";
        }
        out.prims.push(p);
    };
    let soft = mix(&k.surface, &k.label, 0.06);
    let axis = opt_color(o, "axisColor", &k.axis);
    // the column headers: a member over all its columns in view
    let head_align = opt_enum(o, "colHeadAlign", ALIGNS, "auto");
    let value_align = opt_enum(o, "valueAlign", ALIGNS, "auto");
    let all = (x0, right);
    // for a presentation the headers stand on the colour
    let head_fill = opt_color(
        o,
        "colHeadFill",
        &if k.staged() { k.color(0) } else { soft.clone() },
    );
    let head_ink = if k.staged() {
        k.on(&head_fill, &head_fill)
    } else {
        k.label.to_string()
    };
    back(&mut out, all, top, y0 - top, &head_fill);
    // what the headers sort by, where a click on one can (`sort`: the value, or -1 for the rows, and its direction)
    let sort = input.get("sort").filter(|s| s.is_object());
    let by = sort.and_then(|s| Some((s.get("v")?.as_i64()?, s.get("desc")?.as_bool()?)));
    let sorted = |v: i64| by.filter(|(of, _)| *of == v).map(|(_, desc)| desc);
    let arrow = |out: &mut Out, x: f64, cy: f64, desc: bool| {
        let d = if desc { 2.5 } else { -2.5 };
        out.prims.push(poly(
            &[(x - 7.0, cy - d), (x, cy - d), (x - 3.5, cy + d)],
            &head_ink,
            1.0,
        ));
    };
    let beside = hw - 8.0 - if sorted(-1).is_some() { ARROW } else { 0.0 };
    let corner = fit(&row_name, cs, beside);
    if sort.is_some() && !row_name.is_empty() && hw > 8.0 {
        let z = out.prims.len();
        out.prims.push(zone(x0, top, hw, y0 - top));
        let with: Vec<usize> = if corner.is_empty() {
            Vec::new()
        } else {
            vec![z + 1]
        };
        out.hit_at(
            -1,
            z,
            json!({"with": with, "part": "corner", "r": -1, "c": -1, "sort": -1, "label": row_name}),
        );
    }
    let by_rows = sorted(-1).filter(|_| !corner.is_empty());
    if !corner.is_empty() {
        out.prims.push(dressed(
            text_w(
                x0 + 4.0,
                y0 - head_h / 2.0,
                corner,
                cs,
                &head_ink,
                "start",
                0.0,
                600,
            ),
            &ct,
        ));
    }
    if let Some(desc) = by_rows {
        arrow(&mut out, x0 + hw - 6.0, y0 - head_h / 2.0, desc);
    }
    for l in 0..heads {
        let y = top + l as f64 * head_h;
        let of_values = named && l + 1 == heads;
        let mut i = 0;
        while let Some((s, c, xa, wa)) = view.get(i) {
            // a line stands under the first and the last of its dates
            let dates = !s.line.is_empty() && l + 1 >= levels;
            let member = c.ids.get(..=l);
            let mut j = i + 1;
            let mut xb = xa + wa;
            while let Some((_, d, x, wd)) = view.get(j) {
                if of_values || dates || member.is_none() || d.ids.get(..=l) != member {
                    break;
                }
                xb = x + wd;
                j += 1;
            }
            let of = |c: usize| cols.get(c).and_then(|c| c.path.get(l)).map_or("", String::as_str);
            let label = match (s.line.first(), s.line.last()) {
                _ if of_values => name_of(c.v).to_string(),
                (Some(a), Some(b)) if dates && a.0 != b.0 => format!("{} – {}", of(a.0), of(b.0)),
                _ => of(s.at).to_string(),
            };
            // two dates too long for their place are written short
            let room = xb - xa - 12.0;
            let label = match (s.line.first(), s.line.last()) {
                (Some(a), Some(b)) if dates && !of_values && a.0 != b.0 && est(&label, cs) > room => {
                    let f = if b.1 - a.1 >= TWO_MONTHS {
                        "mmm yyyy"
                    } else {
                        "d mmm"
                    };
                    let short = |ms: f64| crate::fmt::date_label(ms, f, super::lang_of(input));
                    match (short(a.1), short(b.1)) {
                        (Some(a), Some(b)) => format!("{a} – {b}"),
                        _ => label,
                    }
                }
                _ => label,
            };
            if !label.is_empty() {
                let z = out.prims.len();
                out.prims.push(zone(*xa, y, xb - xa, head_h));
                let marked = sorted(c.v as i64).filter(|_| of_values && sort.is_some());
                let side = if marked.is_some() { ARROW } else { 0.0 };
                let text = fit(&label, cs, room - side);
                let mut more = Vec::new();
                if !text.is_empty() {
                    let align = match head_align {
                        "auto" if j - i > 1 || dates => "center",
                        "auto" => "end",
                        a => a,
                    };
                    let (x, a) = anchored(align, xa + 8.0, xb - 8.0 - side);
                    more.push(out.prims.len());
                    out.prims.push(dressed(
                        text_w(x, y + head_h / 2.0, text, cs, &head_ink, a, 0.0, 600),
                        &ct,
                    ));
                }
                if let Some(desc) = marked {
                    arrow(&mut out, xb - 8.0, y + head_h / 2.0, desc);
                }
                // (the header of a line is no member's)
                if !dates {
                    let mut hit =
                        json!({"with": more, "part": "col", "r": -1, "c": s.at, "level": l, "label": label});
                    if of_values && sort.is_some() {
                        hit["sort"] = json!(c.v);
                    }
                    out.hit_at(-1, z, hit);
                }
                if l + 1 < heads {
                    out.prims
                        .push(line(xa + 4.0, y + head_h, xb - 4.0, y + head_h, &k.grid, 1.0));
                }
            }
            i = j;
        }
    }
    out.prims
        .push(line(x0, y0, right, y0, &axis, if k.staged() { 2.0 } else { 1.0 }));
    let bands = opt_bool(o, "bands", false);
    let total_fill = opt_color(o, "totalFill", if k.earlier { &soft } else { "" });
    let bar_fill = opt_color(o, "barsColor", &k.color(0));
    let low_fill = opt_color(o, "barsNegative", &crate::identity::seen(&k, DECREASE));
    let line_fill = opt_color(o, "lineColor", &k.color(0));
    let band_fill = opt_color(o, "bandColor", &soft);
    let row_fill = opt_color(o, "rowHeadFill", "");
    let value_fill = opt_color(o, "valueFill", "");
    let total_ink = opt_color(o, "totalColor", "");
    // a total's text in the totals' colour, when one is set
    let totalled = |p: Prim, t: &TextOpts, total: bool| {
        let mut p = dressed(p, t);
        if total
            && !total_ink.is_empty()
            && let Prim::Text { fill, .. } = &mut p
        {
            fill.clone_from(&total_ink);
        }
        p
    };
    let draw = |out: &mut Out, r: &Row<'_>, at: usize, y: f64| {
        let strong = r.total || r.state == "open";
        if r.total {
            if !total_fill.is_empty() {
                back(out, all, y, row_h, &total_fill);
            }
        } else {
            if !row_fill.is_empty() && hw > 0.0 {
                back(out, (x0, x0 + hw), y, row_h, &row_fill);
            }
            // a shaded row is one across, a colour of the values or of the row names its own part's
            let banded = bands && at % 2 == 1;
            let shade = if banded { &band_fill } else { &value_fill };
            if !shade.is_empty() {
                let whole = banded && row_fill.is_empty();
                let from = if whole { x0 } else { x0 + hw };
                back(out, (from, right), y, row_h, shade);
            }
        }
        let cy = y + row_h / 2.0;
        if hw > 0.0 {
            let z = out.prims.len();
            out.prims.push(zone(x0, y, hw, row_h));
            let mut more = Vec::new();
            let s = fit(&r.label, rs, hw - inset(r) - 4.0);
            if !s.is_empty() {
                let weight = match (strong, k.staged()) {
                    (false, _) => 400,
                    (true, false) => 600,
                    (true, true) => 700,
                };
                more.push(out.prims.len());
                let name = text_w(x0 + inset(r), cy, s, rs, &k.label, "start", 0.0, weight);
                out.prims.push(totalled(name, &rt, r.total));
            }
            let what = |part: &str, more: Vec<usize>| {
                json!({"with": more, "part": part, "r": at, "c": -1, "level": r.depth, "state": r.state,
                       "label": r.label})
            };
            out.hit_at(at as i64, z, what("row", more));
            let bx = x0 + 4.0 + r.depth as f64 * step;
            if !r.state.is_empty() && bx + BUTTON <= x0 + hw {
                let b = out.prims.len();
                out.prims.push(zone(bx - 2.0, cy - BUTTON / 2.0, BUTTON, BUTTON));
                let pts = if r.state == "open" {
                    [(2.0, -2.0), (6.0, 2.0), (10.0, -2.0)]
                } else {
                    [(4.0, -4.0), (8.0, 0.0), (4.0, 4.0)]
                };
                out.prims.push(Prim::Path {
                    points: pts.iter().map(|(x, y)| (r2(bx + x), r2(cy + y))).collect(),
                    stroke: k.text.to_string(),
                    width: 1.6,
                    ink: Ink::Plain,
                });
                out.hit_at(at as i64, b, what("toggle", vec![b + 1]));
            }
        }
        for (shown, col, x, cw) in &view {
            let c = shown.at;
            if !shown.line.is_empty() {
                small_line(out, r, at, shown, (*x, y, *cw, row_h), &line_fill);
                continue;
            }
            let bar = barred(shown) && !r.total;
            let rule = ruled(shown).filter(|_| !r.total).zip(cell_num(r.cells.get(c)));
            let lead = iconed(shown);
            let s = fit(&cell(r, c), vs, cw - 12.0 - lead);
            if s.is_empty() {
                continue;
            }
            let mut ink = k.label.to_string();
            if let Some((u, v)) = rule.filter(|(u, _)| u.paint == "ground") {
                let fill = u.ink(v);
                let mut p = rect(*x, y, *cw, row_h, &fill, 1.0);
                if let Prim::Rect { deco, .. } = &mut p {
                    deco.role = "band";
                }
                out.prims.push(p);
                ink = k.on(&fill, &fill);
            }
            let z = out.prims.len();
            out.prims.push(zone(*x, y, *cw, row_h));
            let summed = col.ids.contains(&TOTAL);
            let weight = match (strong || summed, k.staged()) {
                (false, _) => 400,
                (true, false) => 600,
                (true, true) => 700,
            };
            let align = if value_align == "auto" || barred(shown) {
                "end"
            } else {
                value_align
            };
            let mut with = Vec::new();
            if let Some((u, v)) = rule.filter(|(u, _)| u.paint != "ground") {
                if lead > 0.0 && *cw >= lead + 16.0 {
                    with.push(out.prims.len());
                    out.prims.push(u.icon(v, x + 8.0, cy));
                } else if lead <= 0.0 {
                    let on = if value_fill.is_empty() {
                        &k.surface
                    } else {
                        &value_fill
                    };
                    ink = crate::identity::reads(&k, &u.ink(v), on, on);
                }
            }
            if bar && let Some(v) = cell_num(r.cells.get(c)) {
                let (lo, hi, texts) = scales.get(usize::from(summed)).copied().unwrap_or_default();
                let wide = cw - 8.0 - lead - texts - 16.0;
                if hi > lo && wide >= 8.0 {
                    let x_of = |v: f64| x + 8.0 + lead + (v - lo) / (hi - lo) * wide;
                    let (a, b) = (x_of(0.0).min(x_of(v)), x_of(0.0).max(x_of(v)));
                    let high = (row_h - 8.0).clamp(4.0, 16.0);
                    let fill = if v < 0.0 { &low_fill } else { &bar_fill };
                    let side = if v < 0.0 { "r" } else { "l" };
                    let mut p = rect(a, cy - high / 2.0, b - a, high, fill, 1.0)
                        .marked(crate::identity::Mark::Bar(side));
                    if let Prim::Rect { deco, .. } = &mut p {
                        deco.rx = if k.rounded { 2.0 } else { 0.0 };
                    }
                    if v != 0.0 {
                        with.push(out.prims.len());
                        out.prims.push(if v < 0.0 { p.inked(Ink::Hatch(1)) } else { p });
                    }
                }
            }
            with.push(out.prims.len());
            let (vx, va) = anchored(align, x + 8.0 + lead, x + cw - 8.0);
            let value = text_w(vx, cy, s, vs, &k.label, va, 0.0, weight);
            let mut value = totalled(value, &vt, r.total || summed);
            if rule.is_some_and(|(u, _)| u.paint != "icon")
                && let Prim::Text { fill, .. } = &mut value
            {
                *fill = ink;
            }
            out.prims.push(value);
            out.hit_at(
                at as i64,
                z,
                json!({"with": with, "part": "cell", "r": at, "c": c}),
            );
        }
    };
    for (at, r) in body.iter().enumerate().take(m).skip(from).take(vis) {
        let y = y0 + (at - from) as f64 * row_h;
        draw(&mut out, &row_of(input, r), at, y);
        grid_line(&mut out.prims, o, &k, x0, y + row_h, right, y + row_h);
    }
    let foot = y0 + vis.min(m) as f64 * row_h;
    let under = (((y1 + 0.01 - foot) / row_h).floor().max(0.0) as usize).min(feet);
    for (i, r) in body.iter().skip(m).take(under).enumerate() {
        draw(&mut out, &row_of(input, r), m + i, foot + i as f64 * row_h);
    }
    if under > 0 {
        // the total stands under a stroke
        let (ink, width) = if k.staged() {
            (opt_color(o, "axisColor", &k.label), 3.0)
        } else if total_fill.is_empty() {
            (opt_color(o, "axisColor", &link_ink(&k)), 2.0)
        } else {
            (axis.clone(), 1.0)
        };
        out.prims.push(line(x0, foot, right, foot, &ink, width));
    }
    if opt_bool(o, "verticalShow", false) {
        // between the row names and the values, and between two columns
        let end = foot + under as f64 * row_h;
        let c = opt_color(o, "gridColor", &k.grid);
        let width = opt_num(o, "gridWidth", 0.5, 10.0, 1.0);
        let style = opt_enum(o, "gridStyle", GRID_STYLES, "solid");
        for (_, _, x, _) in &view {
            styled_line(&mut out.prims, (*x, y0), (*x, end), &c, width, style);
        }
    }
    let area = [0.0, top, w, y1 - top];
    if down && vis > 0 {
        let s = Scroll {
            unit: "rows",
            across: false,
            first: from,
            shown: vis,
            count: m,
            per: 1,
            step: row_h,
            area,
            bar: [w - BAR, y0, BAR, vis as f64 * row_h],
            thumb: [0.0; 2],
            start: 0,
            reversed: false,
        };
        scroll_bar(&mut out, &k, s);
    }
    if across && last > 0 {
        let s = Scroll {
            unit: "columns",
            across: true,
            first: c0,
            shown: shown.len() - last,
            count: shown.len(),
            per: 1,
            step: sum / shown.len().max(1) as f64,
            area,
            bar: [x0 + hw, y1 - BAR + 4.0, room, BAR],
            thumb: [0.0; 2],
            start: 0,
            reversed: false,
        };
        scroll_bar(&mut out, &k, s);
    }
    out
}

/// Draws row `r` (the body's `at`) as a line over the dates of column `s` in the cell at `(x, y, w,
/// h)`, on a scale of its own: broken where a date has no value, a dot at its last one.
fn small_line(
    out: &mut Out,
    r: &Row<'_>,
    at: usize,
    s: &Shown,
    (x, y, w, h): (f64, f64, f64, f64),
    ink: &str,
) {
    let values: Vec<Option<f64>> = s.line.iter().map(|(c, _)| cell_num(r.cells.get(*c))).collect();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in values.iter().flatten() {
        (lo, hi) = (lo.min(*v), hi.max(*v));
    }
    let (Some(first), Some(last)) = (s.line.first(), s.line.last()) else {
        return;
    };
    let of = |v: &Option<f64>| v.is_some();
    let (Some(a), Some(b)) = (values.iter().position(of), values.iter().rposition(of)) else {
        return;
    };
    let (left, wide) = (x + 10.0, (w - 20.0).max(0.0));
    let span = last.1 - first.1;
    let point = |i: usize| {
        let (_, t) = s.line.get(i).copied()?;
        let v = values.get(i).copied().flatten()?;
        let across = if span > 0.0 { (t - first.1) / span } else { 0.5 };
        let up = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
        Some((r2(left + across * wide), r2(y + h - 5.0 - up * (h - 10.0))))
    };
    let z = out.prims.len();
    out.prims.push(zone(x, y, w, h));
    let mut run: Vec<(f64, f64)> = Vec::new();
    for i in a..=b + 1 {
        if let Some(p) = point(i).filter(|_| i <= b) {
            run.push(p);
            continue;
        }
        let points = std::mem::take(&mut run);
        match points.as_slice() {
            [] => {}
            // (a value between two blanks; the last one has its dot)
            [(px, py)] if i <= b => out.prims.push(circle(*px, *py, 1.2, ink, 1.0)),
            [_] => {}
            _ => out.prims.push(Prim::Path {
                points,
                stroke: ink.to_string(),
                width: 1.6,
                ink: Ink::Plain,
            }),
        }
    }
    if let Some((px, py)) = point(b) {
        out.prims.push(circle(px, py, 2.6, ink, 1.0));
    }
    let with: Vec<usize> = (z + 1..out.prims.len()).collect();
    let place = |i: usize| s.line.get(i).map_or(s.at, |l| l.0);
    out.hit_at(
        at as i64,
        z,
        json!({"with": with, "part": "line", "r": at, "c": s.at, "from": place(a), "to": place(b)}),
    );
}
