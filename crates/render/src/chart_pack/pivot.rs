//! BIcraft Matrix over a report's data (docs/formats/table-pack.md "Matrix"): the engine's rows and
//! subtotal levels as the layout's rows and columns (`super::matrix`), as `matrix_visual.ts`
//! reads Power BI's matrix data view, and what a click on each of its marks does.
//!
//! Role: convert matrix

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::matrix::{MAX_COLS, MAX_LEVELS, MAX_ROWS, MAX_VALUES, TOTAL};
use super::table::{role_cols, value_text};
use super::{Out, lang_of, opt_bool, options_of};
use crate::canvas::Canvas;
use crate::data::{Ctx, Dataset};
use crate::hits::{HitAction, Point};
use crate::own_hits::Target;
use crate::tables::{Cube, RowKind, member_levels, outline, path_key, prefix, row_open};
use crate::visual_words::word;

/// The rows and columns the layout draws, by their members.
pub(crate) struct Pivot {
    /// The data's row, column and value columns.
    r_i: Vec<usize>,
    c_i: Vec<usize>,
    v_i: Vec<usize>,
    /// Each row's member path (empty: the grand total, or the only row), and whether it is open
    /// (none: it has no members below).
    rows: Vec<(Vec<Value>, Option<bool>)>,
    /// With the values on rows, the value each row is of (none: a member's own row); empty otherwise.
    row_values: Vec<Option<usize>>,
    /// Each column's member path and its value's place in `v_i`.
    cols: Vec<(Vec<Value>, usize)>,
    /// What the totals are called.
    total: String,
}

/// Field `i` of role `role` of visual `v`, as a sort names it, and whether it is a value.
fn field_of(v: &Value, role: &str, i: usize) -> Option<(String, bool)> {
    let fields = v.get("fields")?.as_array()?.iter();
    let of = |f: &&Value| {
        f.get("role")
            .and_then(Value::as_str)
            .is_some_and(|r| r.eq_ignore_ascii_case(role))
    };
    let f = fields.filter(of).nth(i)?;
    let text = f.get("text")?.as_str().filter(|t| !t.is_empty())?;
    Some((
        text.to_string(),
        f.get("kind").and_then(Value::as_str) != Some("column"),
    ))
}

/// What its headers sort by: the value's place, or -1 for the rows' first field.
fn header_field(v: &Value, at: i64) -> Option<(String, bool)> {
    match usize::try_from(at) {
        Ok(i) => field_of(v, "Values", i),
        Err(_) => field_of(v, "Rows", 0),
    }
}

/// The first field visual `v` is sorted by, and whether from the highest.
fn sorted_by(v: &Value) -> Option<(&str, bool)> {
    let s = v.get("sort")?.as_array()?.first()?;
    Some((
        s.get("field")?.as_str()?,
        s.get("descending").and_then(Value::as_bool) == Some(true),
    ))
}

/// What a click on the header of `at` sorts by, and whether from the highest: a value first from its highest, a field from its
/// first, the other way round when it is sorted so.
fn sort_by(v: &Value, at: i64) -> Option<(String, bool)> {
    let (field, value) = header_field(v, at)?;
    let desc = match sorted_by(v) {
        Some((f, desc)) if f == field => !desc,
        _ => value,
    };
    Some((field, desc))
}

/// The layout's `sort` of visual `v`: the header that has the arrow, among its values and the rows' first field.
pub(crate) fn sort_input(v: &Value) -> Value {
    let Some((field, desc)) = sorted_by(v) else {
        return json!({});
    };
    let at = (-1..i64::try_from(MAX_VALUES).unwrap_or(0))
        .find(|at| header_field(v, *at).is_some_and(|f| f.0 == field));
    at.map_or(json!({}), |at| json!({"v": at, "desc": desc}))
}

/// The key of the first `d` members of row `r` in the columns `c_i` ([`prefix`]).
fn at_key(r: &[Value], c_i: &[usize], d: usize) -> String {
    path_key(c_i.iter().take(d).map(|i| r.get(*i).unwrap_or(&Value::Null)))
}

/// The column member paths in the data, `d` deep, in the order the rows give them once sorted by
/// the columns' own order.
fn members(ds: &Dataset, c_i: &[usize], d: usize, ctx: &Ctx<'_>) -> Vec<Vec<Value>> {
    let mut seen = HashSet::new();
    let mut out: Vec<Vec<Value>> = ds
        .rows
        .iter()
        .filter(|r| seen.insert(at_key(r, c_i, d)))
        .map(|r| prefix(r, c_i, d))
        .take(MAX_COLS)
        .collect();
    out.sort_by(|a, b| {
        a.iter()
            .zip(b)
            .enumerate()
            .map(|(l, (x, y))| {
                crate::data::cmp_col(ctx.order, c_i.get(l).and_then(|i| ds.cols.get(*i)), x, y)
            })
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// The totals' name: the reader's own word, else Total.
pub(crate) fn total_name(input: &Value) -> String {
    let own = options_of(input).get("totalLabel").and_then(Value::as_str);
    match super::table::line_of(own.unwrap_or(""), 200).trim() {
        "" => word(lang_of(input), "Total").to_string(),
        t => t.to_string(),
    }
}

/// The rows and columns of a matrix whose values stand on rows ([`on_rows`]).
struct Turned {
    body: Vec<Value>,
    heads: Vec<Value>,
    /// The row each comes from, and the value it is of (none: the member's own row).
    from: Vec<(usize, Option<usize>)>,
    /// The first of the columns each comes from.
    cols: Vec<usize>,
    /// Rows past the limit are left out.
    more: bool,
}

/// The values on rows: each member's row, then one for each value under it, and one column for each
/// column member (`matrix_visual.ts` `turnValues`).
fn on_rows(body: &[Value], heads: &[Value], names: &[String], formats: &[String]) -> Turned {
    let mut groups: Vec<Vec<Option<usize>>> = Vec::new();
    let mut ix: HashMap<String, usize> = HashMap::new();
    let mut t = Turned {
        body: Vec::new(),
        heads: Vec::new(),
        from: Vec::new(),
        cols: Vec::new(),
        more: false,
    };
    for (i, c) in heads.iter().enumerate() {
        let part = |k: &str| c.get(k).unwrap_or(&Value::Null);
        let v = part("v")
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let g = *ix
            .entry(json!([part("path"), part("ids")]).to_string())
            .or_insert(groups.len());
        if g == groups.len() {
            groups.push(vec![None; names.len()]);
            let mut head = c.clone();
            head["v"] = json!(0);
            t.heads.push(head);
            t.cols.push(i);
        }
        if let Some(at) = groups.get_mut(g).and_then(|g| g.get_mut(v)) {
            *at = Some(i);
        }
    }
    for (i, r) in body.iter().enumerate() {
        let text = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("");
        let lead = !text("label").is_empty() || !text("state").is_empty();
        if t.body.len() + names.len() + 1 > MAX_ROWS {
            t.more = true;
            break;
        }
        if lead {
            let mut own = r.clone();
            own["cells"] = json!([]);
            own["formats"] = json!([]);
            t.body.push(own);
            t.from.push((i, None));
        }
        let depth = r.get("depth").and_then(Value::as_u64).unwrap_or(0) + u64::from(lead);
        let at = |k: &str, c: Option<usize>| r.get(k)?.get(c?).filter(|x| !x.is_null()).cloned();
        for (v, name) in names.iter().enumerate() {
            let places = || groups.iter().map(|g| g.get(v).copied().flatten());
            let format = json!(formats.get(v).map_or("", String::as_str));
            let cells: Vec<Value> = places().map(|c| at("cells", c).unwrap_or(Value::Null)).collect();
            let own: Vec<Value> = places()
                .map(|c| at("formats", c).unwrap_or_else(|| format.clone()))
                .collect();
            t.body.push(json!({
                "depth": depth, "label": name, "state": "", "total": r.get("total").unwrap_or(&Value::Null),
                "cells": cells, "formats": own,
            }));
            t.from.push((i, Some(v)));
        }
    }
    t
}

impl Pivot {
    /// Adds the layout's `body`, `cols`, `names`, `formats` and `rowName` to `input`, from `ds`.
    pub(crate) fn read(input: &mut Value, ds: &Dataset, ctx: &Ctx<'_>) -> Pivot {
        let r_i = role_cols(ds, "rows", MAX_LEVELS);
        let c_i = role_cols(ds, "columns", MAX_LEVELS);
        let v_i = role_cols(ds, "values", MAX_VALUES);
        let (nr, nc) = (r_i.len(), c_i.len());
        let o = options_of(input).clone();
        let lang = lang_of(input);
        let total = total_name(input);
        let cube = Cube::new(ds, &r_i, &c_i, &v_i, (nr, nc));
        // a member's name, written with its column's format
        let written = |c: &[usize]| -> Vec<Value> {
            c.iter()
                .map(|i| ds.cols.get(*i).map_or("", |c| c.fmt.as_str()))
                .map(|f| json!({"formats": [f], "lang": lang}))
                .collect()
        };
        let (row_formats, col_formats) = (written(&r_i), written(&c_i));
        let name = |formats: &[Value], l: usize, x: &Value| {
            if x.is_null() {
                word(lang, "(Blank)").to_string()
            } else {
                value_text(formats.get(l).unwrap_or(&Value::Null), 0, Some(x), None)
            }
        };
        // the columns: every member with its own members, then its subtotal, the grand total last
        let subtotals = opt_bool(&o, "columnSubtotals", true);
        let levels: Vec<Vec<Vec<Value>>> = (1..=nc).map(|d| members(ds, &c_i, d, ctx)).collect();
        let mut slots: Vec<(Vec<Value>, bool)> = Vec::new();
        let mut stack: Vec<(Vec<Value>, bool)> = Vec::new();
        if nc == 0 {
            slots.push((Vec::new(), false));
        } else {
            if subtotals {
                stack.push((Vec::new(), true));
            }
            stack.extend(
                levels
                    .first()
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|p| (p.clone(), false)),
            );
        }
        while let Some((p, closing)) = stack.pop() {
            if slots.len().saturating_mul(v_i.len().max(1)) >= MAX_COLS {
                break;
            }
            if closing || p.len() >= nc {
                slots.push((p, closing));
                continue;
            }
            if subtotals {
                stack.push((p.clone(), true));
            }
            let below = levels.get(p.len()).into_iter().flatten();
            let below: Vec<_> = below.filter(|c| c.starts_with(&p)).cloned().collect();
            stack.extend(below.into_iter().rev().map(|p| (p, false)));
        }
        // the columns past the limit, a value each
        let deepest: HashSet<String> = ds.rows.iter().map(|r| at_key(r, &c_i, nc)).collect();
        let drawn = slots.iter().filter(|(_, closing)| !closing).count();
        let cols_left = deepest.len().saturating_sub(drawn).saturating_mul(v_i.len());
        let mut numbers: HashMap<String, usize> = HashMap::new();
        let mut cols = Vec::new();
        let mut heads: Vec<Value> = Vec::new();
        for (p, closing) in slots {
            let mut path: Vec<String> = p
                .iter()
                .enumerate()
                .map(|(l, x)| name(&col_formats, l, x))
                .collect();
            let mut ids: Vec<usize> = Vec::new();
            for d in 1..=p.len() {
                let next = numbers.len();
                let key = path_key(p.iter().take(d));
                ids.push(*numbers.entry(format!("{d}\u{2}{key}")).or_insert(next));
            }
            if closing {
                path.push(total.clone());
                ids.push(TOTAL);
            }
            // a date: a line for each row goes over them
            let date = p.last().filter(|_| !closing && p.len() == nc);
            let date = date.filter(|_| {
                c_i.last()
                    .and_then(|i| ds.cols.get(*i))
                    .is_some_and(|c| c.is_date())
            });
            for v in 0..v_i.len() {
                let mut head = json!({"path": path, "ids": ids, "v": v});
                if let Some(d) = date.filter(|d| d.is_string()) {
                    head["at"] = d.clone();
                }
                heads.push(head);
                cols.push((p.clone(), v));
            }
        }
        // the rows: a member before its own members, its subtotal on its row, the grand total last
        let data: Vec<&[Value]> = ds.rows.iter().map(Vec::as_slice).collect();
        let open = |p: &[Value]| row_open(ds.row_exp.as_ref(), ds.row_levels, nr, p);
        let below = member_levels(&data, &cube.order, &r_i, MAX_ROWS);
        let shown = outline(&below, &open, &|_| false, MAX_ROWS);
        // the grand total has a row of its own
        if shown.len() >= MAX_ROWS && input.get("unread").is_none() {
            input["unread"] = json!({"all": null});
        }
        let mut rows: Vec<(Vec<Value>, Option<bool>)> = shown
            .into_iter()
            .take(MAX_ROWS - 1)
            .map(|(p, kind)| {
                let state = (p.len() < nr).then_some(kind == RowKind::Open);
                (p, state)
            })
            .collect();
        let keys: Vec<String> = cols.iter().map(|(p, _)| path_key(p.iter())).collect();
        // a row's values, and the format strings of those that are not their column's (dynamic)
        let cells = |p: &[Value]| -> (Vec<Value>, Vec<Value>) {
            let row = path_key(p.iter());
            cols.iter()
                .zip(&keys)
                .map(|((c, v), col)| {
                    let key = match (p.is_empty(), c.is_empty()) {
                        (true, _) => col.clone(),
                        (_, true) => row.clone(),
                        _ => format!("{row}\u{1}{col}"),
                    };
                    let hit = cube.get(p.len(), c.len(), key);
                    let col = v_i.get(*v).and_then(|i| ds.cols.get(*i));
                    if Cube::untotalled(ds, col, (p.len(), c.len()), hit) {
                        return (json!(crate::tables::not_computed(ctx)), Value::Null);
                    }
                    let at = hit.zip(v_i.get(*v));
                    let value = at.and_then(|(r, i)| r.cells.get(*i)).cloned();
                    let own = at.and_then(|(r, i)| {
                        let f = r.cf(ds, *i)?.fmt;
                        (ds.cols.get(*i)?.fmt != f).then(|| json!(f))
                    });
                    (value.unwrap_or(Value::Null), own.unwrap_or(Value::Null))
                })
                .unzip()
        };
        let line = |depth: usize, label: &str, state: &str, total: bool, p: &[Value]| {
            let (values, own) = cells(p);
            let mut r =
                json!({"depth": depth, "label": label, "state": state, "total": total, "cells": values});
            if own.iter().any(|f| !f.is_null()) {
                r["formats"] = Value::Array(own);
            }
            r
        };
        let mut body: Vec<Value> = rows
            .iter()
            .map(|(p, state)| {
                let l = p.len().saturating_sub(1);
                let state = match state {
                    Some(true) => "open",
                    Some(false) => "closed",
                    None => "",
                };
                let label = p.last().map(|x| name(&row_formats, l, x)).unwrap_or_default();
                line(l, &label, state, false, p)
            })
            .collect();
        let all = nr > 0 && opt_bool(&o, "rowSubtotals", true);
        if !ds.rows.is_empty() && !v_i.is_empty() && (all || nr == 0) {
            let label = if all { total.as_str() } else { "" };
            body.push(line(0, label, "", all, &[]));
            rows.push((Vec::new(), None));
        }
        let of = |f: &dyn Fn(&crate::data::Col) -> String| -> Vec<String> {
            v_i.iter().filter_map(|i| ds.cols.get(*i)).map(f).collect()
        };
        let mut names = of(&|c| c.name.clone());
        let mut row_values = Vec::new();
        if v_i.len() > 1 && opt_bool(&o, "valuesOnRows", false) {
            let turned = on_rows(&body, &heads, &names, &of(&|c| c.fmt.clone()));
            if turned.more && input.get("unread").is_none() {
                input["unread"] = json!({"all": null});
            }
            rows = turned
                .from
                .iter()
                .filter_map(|(r, _)| rows.get(*r).cloned())
                .collect();
            row_values = turned.from.iter().map(|(_, v)| *v).collect();
            cols = turned.cols.iter().filter_map(|c| cols.get(*c).cloned()).collect();
            (body, heads) = (turned.body, turned.heads);
            // the values' names are the rows' now, and a bar would set side by side what is not of one scale
            names = vec![String::new()];
            input["options"]["barsShow"] = json!(false);
            input["options"]["rulesShow"] = json!(false);
        }
        input["body"] = Value::Array(body);
        input["colsLeft"] = json!(cols_left);
        input["cols"] = Value::Array(if v_i.is_empty() { Vec::new() } else { heads });
        input["names"] = json!(names);
        input["formats"] = json!(of(&|c| c.fmt.clone()));
        input["rowName"] = json!(
            r_i.first()
                .and_then(|i| ds.cols.get(*i))
                .map_or("", |c| c.name.as_str())
        );
        Pivot {
            r_i,
            c_i,
            v_i,
            rows,
            row_values,
            cols,
            total,
        }
    }

    /// Draws the layout `out` and records what a click on each of its marks does: a member or a
    /// cell selects its row and column members, a row's button expands or collapses it, a row's
    /// name opens its menu on the right click (the built-in matrix's actions).
    pub(crate) fn draw(
        &self,
        cv: &mut Canvas,
        input: &Value,
        out: &Out,
        v: &Value,
        ds: &Dataset,
        ctx: &Ctx<'_>,
    ) {
        let at = |h: &Value, k: &str| {
            h.get(k)
                .and_then(Value::as_u64)
                .and_then(|x| usize::try_from(x).ok())
        };
        let mut faded = Vec::new();
        let mut hits = Vec::new();
        for h in &out.hits {
            let part = h.get("part").and_then(Value::as_str).unwrap_or("");
            let level = at(h, "level").unwrap_or(0);
            let row = at(h, "r").and_then(|r| self.rows.get(r));
            let col = at(h, "c").and_then(|c| self.cols.get(c));
            let mut point: Point = Vec::new();
            let mut tip: Vec<(String, String)> = Vec::new();
            let mut add = |c: &[usize], p: &[Value], total: bool| {
                for (i, x) in c.iter().zip(p) {
                    point.push((*i, x.clone()));
                    if let Some(col) = ds.cols.get(*i) {
                        let t = if x.is_null() {
                            ctx.blank()
                        } else {
                            crate::hits::cell(x, col, ctx)
                        };
                        tip.push((crate::data::clip(&col.name, 120), t));
                    }
                }
                if total {
                    tip.push((String::new(), self.total.clone()));
                }
            };
            if let Some((p, _)) = row {
                let total = p.is_empty() && !self.r_i.is_empty();
                add(&self.r_i, p, total);
            }
            if let Some((p, _)) = col {
                let n = if part == "col" {
                    level.saturating_add(1)
                } else if part == "line" {
                    p.len().saturating_sub(1)
                } else {
                    MAX_LEVELS
                };
                let total = p.len() < self.c_i.len() && p.len() < n;
                add(&self.c_i, p.get(..n).unwrap_or(p), total);
            }
            let own = at(h, "r").and_then(|r| self.row_values.get(r)).copied().flatten();
            let measure = col.and_then(|(_, v)| self.v_i.get(own.unwrap_or(*v))).copied();
            let prims: Vec<usize> = h
                .get("with")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_u64().and_then(|x| usize::try_from(x).ok()))
                .collect();
            if part != "toggle" && ctx.ix.selected(&point) == Some(false) {
                faded.push(Target {
                    prims,
                    faded: true,
                    ..Target::default()
                });
            }
            // the header of a value, or of the rows: a click sorts by it, a second one turns the sort
            let by = h.get("sort").and_then(Value::as_i64).and_then(|s| sort_by(v, s));
            let action = match (part, row) {
                _ if by.is_some() => {
                    let (page, visual) = ctx.ix.page_visual();
                    let (field, desc) = by.unwrap_or_default();
                    if tip.is_empty() {
                        let label = h.get("label").and_then(Value::as_str).unwrap_or_default();
                        tip.push((String::new(), label.to_string()));
                    }
                    ctx.ix.plain(
                        json!({"action": "sort", "page": page, "visual": visual, "field": field,
                        "direction": if desc { "desc" } else { "asc" }}),
                    )
                }
                ("toggle", Some((path, Some(open)))) => {
                    let (page, visual) = ctx.ix.page_visual();
                    tip.clear();
                    ctx.ix.plain(json!({
                        "action": if *open { "matrix_collapse" } else { "matrix_expand" },
                        "page": page, "visual": visual, "path": path,
                    }))
                }
                ("row", Some((path, state))) if !path.is_empty() => {
                    let mut info = json!({"path": path, "open": state});
                    if let HitAction::Send { action, .. } = ctx.ix.select(&point) {
                        info["select"] = Value::clone(&action);
                    }
                    ctx.ix.menu("matrix_row", info)
                }
                ("cell" | "line", _) => {
                    // the value of column `c`, as its measure or its own format writes it
                    let of = |c: usize| {
                        let row = input.get("body").and_then(|b| b.get(at(h, "r")?))?;
                        let of = |k: &str| row.get(k).and_then(|l| l.get(c));
                        let mut f = measure.and_then(|m| ds.cols.get(m))?.cf();
                        if let Some(own) = of("formats").and_then(Value::as_str) {
                            f.fmt = own.to_string();
                        }
                        Some(crate::hits::cell_as(of("cells")?, &f, ctx))
                    };
                    let name = measure
                        .and_then(|m| ds.cols.get(m))
                        .map(|c| crate::data::clip(&c.name, 120))
                        .unwrap_or_default();
                    if part == "line" {
                        // a line's cell: its first and its last value, each under its date
                        tip.push((String::new(), name));
                        let ends = [at(h, "from"), at(h, "to")];
                        for c in ends.into_iter().skip(usize::from(ends[0] == ends[1])).flatten() {
                            let path = input.pointer(&format!("/cols/{c}/path"));
                            let date = path.and_then(|p| p.as_array()?.last()?.as_str());
                            if let Some(t) = of(c) {
                                tip.push((date.unwrap_or_default().to_string(), t));
                            }
                        }
                        ctx.ix.select(&point)
                    } else {
                        if let Some(t) = at(h, "c").and_then(of) {
                            tip.push((name, t));
                        }
                        ctx.ix.select_value(&point, measure)
                    }
                }
                _ => ctx.ix.select(&point),
            };
            hits.push((at(h, "prim"), action, tip));
        }
        crate::own_hits::draw(cv, &out.prims, &faded, v, ds, &[], ctx);
        for (prim, action, tip) in hits {
            for s in prim
                .and_then(|i| out.prims.get(i))
                .map(crate::own_hits::shapes_of)
                .unwrap_or_default()
            {
                cv.hit(ctx.ix.hit(s, action.clone(), tip.clone()));
            }
        }
    }
}
