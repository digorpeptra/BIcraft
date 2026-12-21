//! The points of a chart over a continuous axis, reduced for drawing (#35). Power BI does not
//! scroll a continuous (date or number) axis: it draws the whole range with fewer points.
//! Microsoft Learn's "High-density line sampling in Power BI" gives the bound, 3,500 points a
//! visual, and the rule, the high and the low of each bin, binned series by series; it does not
//! say how many bins or how they are laid. BIcraft's own choices (docs/render.md, "Continuous
//! axes past their points"): bins of equal numbers of categories in the axis' order, as many as
//! the bound allows for every line (a series of a value field) at once, the categories that hold
//! a line's low or high in a bin kept with every row of theirs (so the lines and stacks stay
//! whole), and the first and last categories kept too, so the axis spans every category.
//! Role: cap row visual

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::Value;

/// Most points (categories × lines) a chart over a continuous axis draws (Learn's bound).
pub const MAX_POINTS: usize = 3_500;

/// A category's place on a continuous axis: a number, or a date (an ISO text) as an OLE serial.
fn axis_value(x: &Value) -> Option<f64> {
    let t = match x {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::fmt::iso_serial(s).or_else(|| s.trim().parse::<f64>().ok()),
        _ => None,
    };
    t.filter(|t| t.is_finite())
}

/// The rows of chart data `d` (its `columns`, its `rows` of category × series) to keep for
/// drawing over a continuous axis: `None` when every point fits ([`MAX_POINTS`]) or `d` has no
/// category column. A category kept keeps every row of its; a category whose value is no number
/// or date is kept. Lines past 41 have one bin each (two points a line, then the ends).
pub fn continuous_keep(d: &Value) -> Option<Vec<bool>> {
    let cols = d.get("columns")?.as_array()?;
    let rows = d.get("rows")?.as_array()?;
    let role = |i: usize, r: &str| {
        cols.get(i)
            .and_then(|c| c.get("role"))
            .and_then(Value::as_str)
            .is_some_and(|x| x.eq_ignore_ascii_case(r))
    };
    let ci = (0..cols.len()).find(|i| role(*i, "Category"))?;
    let li = (0..cols.len()).find(|i| role(*i, "Series"));
    let vals: Vec<usize> = (0..cols.len())
        .filter(|i| *i != ci && Some(*i) != li && !role(*i, "Tooltips"))
        .collect();
    // categories and series, numbered in order of first appearance
    let mut cat_at: HashMap<String, usize> = HashMap::new();
    let mut cat_t: Vec<Option<f64>> = Vec::new();
    let mut ser_at: HashMap<String, usize> = HashMap::new();
    let mut of: Vec<(usize, usize)> = Vec::with_capacity(rows.len());
    for r in rows {
        let x = r.get(ci).unwrap_or(&Value::Null);
        let c = match cat_at.get(&x.to_string()) {
            Some(c) => *c,
            None => {
                let c = cat_t.len();
                cat_at.insert(x.to_string(), c);
                cat_t.push(axis_value(x));
                c
            }
        };
        let sk = li
            .and_then(|li| r.get(li))
            .map_or(String::new(), Value::to_string);
        let n = ser_at.len();
        let s = *ser_at.entry(sk).or_insert(n);
        of.push((c, s));
    }
    let cats = cat_t.len();
    let lines = ser_at.len().max(1).saturating_mul(vals.len().max(1));
    if cats.saturating_mul(lines) <= MAX_POINTS {
        return None;
    }
    // the categories in the axis' order (those without a place last)
    let t_of = |c: usize| cat_t.get(c).copied().flatten();
    let mut order: Vec<usize> = (0..cats).collect();
    order.sort_by(|a, b| match (t_of(*a), t_of(*b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    });
    let mut pos = vec![0usize; cats];
    for (p, c) in order.iter().enumerate() {
        if let Some(x) = pos.get_mut(*c) {
            *x = p;
        }
    }
    // as many bins as two points a line and bin, and the ends, allow
    let bins = ((MAX_POINTS / lines).saturating_sub(2) / lines.saturating_mul(2)).max(1);
    let bin_of = |c: usize| pos.get(c).copied().unwrap_or(0).saturating_mul(bins) / cats;
    let mut keep_cat = vec![false; cats];
    let mut keep = |c: usize| {
        if let Some(k) = keep_cat.get_mut(c) {
            *k = true;
        }
    };
    for c in (0..cats).filter(|c| t_of(*c).is_none()) {
        keep(c);
    }
    let placed: Vec<usize> = order.iter().copied().filter(|c| t_of(*c).is_some()).collect();
    if let (Some(a), Some(b)) = (placed.first(), placed.last()) {
        keep(*a);
        keep(*b);
    }
    // each line's low and high in each bin: (bin, series, value column) → (low, its category,
    // high, its category)
    let mut ext: HashMap<(usize, usize, usize), (f64, usize, f64, usize)> = HashMap::new();
    for (r, (c, s)) in rows.iter().zip(&of) {
        let b = bin_of(*c);
        for (j, vi) in vals.iter().enumerate() {
            let Some(y) = r.get(*vi).and_then(Value::as_f64).filter(|y| y.is_finite()) else {
                continue;
            };
            let e = ext.entry((b, *s, j)).or_insert((y, *c, y, *c));
            if y < e.0 {
                (e.0, e.1) = (y, *c);
            }
            if y > e.2 {
                (e.2, e.3) = (y, *c);
            }
        }
    }
    for (_, lo, _, hi) in ext.values() {
        keep(*lo);
        keep(*hi);
    }
    Some(
        of.iter()
            .map(|(c, _)| keep_cat.get(*c).copied().unwrap_or(true))
            .collect(),
    )
}
