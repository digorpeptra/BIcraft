//! BIcraft Matrix (docs/formats/table-pack.md "Matrix"): row and column members with their
//! values where they meet. The rows' names stand in one column, each level further in, a
//! member's subtotal on its own row; column members stand over their columns, the grand total at
//! the foot. Headers and the grand total stay in place while the rows scroll down and the
//! columns sideways, by whole rows and columns. The Rust twin of
//! `crates/engine/src/table_pack/matrix.ts`.
//!
//! Role: render matrix

use serde_json::{Value, json};

use super::table::{
    BAR, Scroll, anchored, heading, line_of, names_in, opts_of, scroll_bar, value_text_as, whole, zone,
};
use super::{
    GRID_STYLES, Out, PAD, est, fit, grid_line, line, look_of, opt_bool, opt_color, opt_enum, opt_num,
    options_of, rect, styled_line, text_in,
};
use crate::inks::Ink;
use crate::look::{mix, text_w};
use crate::spec::{Prim, TextOpts, dressed, r2};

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

/// A column: its members' names from the top level (a total's last is its name), each one's own
/// number, and its value's index.
struct Col {
    path: Vec<String>,
    ids: Vec<usize>,
    v: usize,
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
    }
}

fn row_of(r: &Value) -> Row<'_> {
    let list = |k: &str| r.get(k).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    Row {
        depth: whole(r.get("depth"), MAX_LEVELS, 0),
        label: line_of(r.get("label").and_then(Value::as_str).unwrap_or(""), 200),
        state: match r.get("state").and_then(Value::as_str) {
            Some("open") => "open",
            Some("closed") => "closed",
            _ => "",
        },
        total: r.get("total") == Some(&Value::Bool(true)),
        cells: list("cells"),
        formats: list("formats"),
    }
}

/// Lays out `{body: [{depth, label, state, total, cells, formats?}…], cols: [{path, ids, v}…], names,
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
    let vt = text_in(input, "labels", k.name, k.label);
    let values = vt.shown(true);
    let ct = opts_of(o, "colHead", k.name, k.label);
    let rt = opts_of(o, "rowHead", k.name, k.label);
    let (vs, cs, rs) = (vt.set.size, ct.set.size, rt.set.size);
    let (x0, x1, y1) = (PAD, w - PAD, h - PAD);
    let row_h = vs.max(rs) + opt_num(o, "rowPadding", 0.0, 40.0, 10.0);
    let head_h = cs + 10.0;
    let levels = cols.iter().map(|c| c.path.len()).max().unwrap_or(0);
    // the values' names have a row of their own when there are several, or no column members
    let named = names.len() > 1 || levels == 0;
    let heads = levels + usize::from(named);
    let y0 = top + heads as f64 * head_h;
    let foot_row = n
        .checked_sub(1)
        .and_then(|i| body.get(i))
        .map(row_of)
        .filter(|r| r.total);
    let pinned = foot_row.is_some();
    let m = n - usize::from(pinned);
    let cell = |r: &Row<'_>, c: usize| match (r.cells.get(c), cols.get(c)) {
        (Some(v), Some(col)) if values && !v.is_null() => {
            let own = r.formats.get(c).and_then(Value::as_str);
            value_text_as(input, col.v, own, Some(v), Some(&vt))
        }
        _ => String::new(),
    };
    let few = m.min(MEASURED).min((MEASURED_CELLS / cols.len().max(1)).max(8));
    let measured: Vec<Row<'_>> = body
        .iter()
        .take(few)
        .map(row_of)
        .chain(pinned.then(|| body.get(m).map(row_of)).flatten())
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
    let name_of = |v: usize| names.get(v).map_or("", String::as_str);
    let head = |c: &Col| -> String {
        if named {
            name_of(c.v).to_string()
        } else {
            c.path.last().cloned().unwrap_or_default()
        }
    };
    let wide: Vec<f64> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if own > 0.0 {
                return own.max(8.0);
            }
            let widest = measured
                .iter()
                .fold(est(&head(c), cs), |a, r| a.max(est(&cell(r, i), vs)));
            (widest + 16.0).clamp(COL_MIN, COL_MAX)
        })
        .collect();
    let sum: f64 = wide.iter().sum();
    // the bars each take room the other then lacks
    let (mut down, mut across, mut vis, mut room) = (false, false, 0usize, 0.0);
    for _ in 0..3 {
        let foot = if pinned { row_h } else { 0.0 };
        let bar = if across { BAR } else { 0.0 };
        vis = ((y1 - y0 - foot - bar) / row_h).floor().max(0.0) as usize;
        down = m > vis;
        room = inner - hw - if down { BAR } else { 0.0 };
        across = sum > room + 0.01;
    }
    if room < 8.0 || y0 + if vis == 0 && m > 0 { 0.0 } else { 1.0 } > y1 {
        return out;
    }
    // the last columns that fit whole end the view
    let mut last = cols.len();
    let mut used = 0.0;
    for cw in wide.iter().rev() {
        if used + cw > room + 0.01 {
            break;
        }
        used += cw;
        last -= 1;
    }
    last = last.min(cols.len().saturating_sub(1));
    let c0 = whole(input.get("firstAcross"), TOTAL, 0).min(last);
    // the columns in view: their place in the matrix, their start and their width
    let mut view: Vec<(usize, &Col, f64, f64)> = Vec::new();
    let mut x = x0 + hw;
    for (c, (col, own)) in cols.iter().zip(&wide).enumerate().skip(c0) {
        let cw = if c == c0 { own.min(room) } else { *own };
        if x + cw > x0 + hw + room + 0.01 {
            break;
        }
        view.push((c, col, x, cw));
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
    let soft = mix(&k.surface, k.label, 0.06);
    let axis = opt_color(o, "axisColor", k.axis);
    // the column headers: a member over all its columns in view
    let head_align = opt_enum(o, "colHeadAlign", ALIGNS, "auto");
    let value_align = opt_enum(o, "valueAlign", ALIGNS, "auto");
    let all = (x0, right);
    back(&mut out, all, top, y0 - top, &opt_color(o, "colHeadFill", &soft));
    let corner = fit(&row_name, cs, hw - 8.0);
    if !corner.is_empty() {
        out.prims.push(dressed(
            text_w(
                x0 + 4.0,
                y0 - head_h / 2.0,
                corner,
                cs,
                k.label,
                "start",
                0.0,
                600,
            ),
            &ct,
        ));
    }
    for l in 0..heads {
        let y = top + l as f64 * head_h;
        let of_values = named && l + 1 == heads;
        let mut i = 0;
        while let Some((at, c, xa, wa)) = view.get(i) {
            let member = c.ids.get(..=l);
            let mut j = i + 1;
            let mut xb = xa + wa;
            while let Some((_, d, x, wd)) = view.get(j) {
                if of_values || member.is_none() || d.ids.get(..=l) != member {
                    break;
                }
                xb = x + wd;
                j += 1;
            }
            let label = if of_values {
                name_of(c.v)
            } else {
                c.path.get(l).map_or("", String::as_str)
            };
            if !label.is_empty() {
                let z = out.prims.len();
                out.prims.push(zone(*xa, y, xb - xa, head_h));
                let s = fit(label, cs, xb - xa - 12.0);
                let mut more = Vec::new();
                if !s.is_empty() {
                    let align = match head_align {
                        "auto" if j - i > 1 => "center",
                        "auto" => "end",
                        a => a,
                    };
                    let (x, a) = anchored(align, xa + 8.0, xb - 8.0);
                    more.push(out.prims.len());
                    out.prims.push(dressed(
                        text_w(x, y + head_h / 2.0, s, cs, k.label, a, 0.0, 600),
                        &ct,
                    ));
                }
                out.hit_at(
                    -1,
                    z,
                    json!({"with": more, "part": "col", "r": -1, "c": at, "level": l, "label": label}),
                );
                if l + 1 < heads {
                    out.prims
                        .push(line(xa + 4.0, y + head_h, xb - 4.0, y + head_h, k.grid, 1.0));
                }
            }
            i = j;
        }
    }
    out.prims.push(line(x0, y0, right, y0, &axis, 1.0));
    let bands = opt_bool(o, "bands", false);
    let total_fill = opt_color(o, "totalFill", &soft);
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
            back(out, all, y, row_h, &total_fill);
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
                let weight = if strong { 600 } else { 400 };
                more.push(out.prims.len());
                let name = text_w(x0 + inset(r), cy, s, rs, k.label, "start", 0.0, weight);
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
        for (c, col, x, cw) in &view {
            let s = fit(&cell(r, *c), vs, cw - 12.0);
            if s.is_empty() {
                continue;
            }
            let z = out.prims.len();
            out.prims.push(zone(*x, y, *cw, row_h));
            let summed = col.ids.contains(&TOTAL);
            let weight = if strong || summed { 600 } else { 400 };
            let align = if value_align == "auto" { "end" } else { value_align };
            let (vx, va) = anchored(align, x + 8.0, x + cw - 8.0);
            let value = text_w(vx, cy, s, vs, k.label, va, 0.0, weight);
            out.prims.push(totalled(value, &vt, r.total || summed));
            out.hit_at(
                at as i64,
                z,
                json!({"with": [z + 1], "part": "cell", "r": at, "c": c}),
            );
        }
    };
    for (at, r) in body.iter().enumerate().take(m).skip(from).take(vis) {
        let y = y0 + (at - from) as f64 * row_h;
        draw(&mut out, &row_of(r), at, y);
        grid_line(&mut out.prims, o, &k, x0, y + row_h, right, y + row_h);
    }
    let foot = y0 + vis.min(m) as f64 * row_h;
    if let Some(r) = &foot_row
        && foot + row_h <= y1 + 0.01
    {
        draw(&mut out, r, m, foot);
        out.prims.push(line(x0, foot, right, foot, &axis, 1.0));
    }
    if opt_bool(o, "verticalShow", false) {
        // between the row names and the values, and between two columns
        let end = foot
            + if pinned && foot + row_h <= y1 + 0.01 {
                row_h
            } else {
                0.0
            };
        let c = opt_color(o, "gridColor", k.grid);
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
            shown: cols.len() - last,
            count: cols.len(),
            per: 1,
            step: sum / cols.len().max(1) as f64,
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
