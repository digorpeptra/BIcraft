//! What a histogram, a box plot, a Marimekko chart or a Line / Area+ of more rows than are drawn says of every row of its
//! result (G546): the engine reads them all ([`of_rows`]) and gives the rows that its marks stand for, with the bins, the
//! statistics or the sums of the whole as `data.whole`. Without it those of the first 30,000 rows were drawn, and a
//! histogram of 200,000 orders counted 30,000 of them.
//!
//! A result of fewer rows is given as it is, and has no such part.
//!
//! Role: evaluate value statistics

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::bvis::{box_plot, histogram};
use crate::chart_pack::{cell_num, cell_text, linearea, mekko, places_of};
use crate::cuts::MAX_ROWS;
use crate::data::{arr, get};
use crate::lines::Rows;

/// The key of a visual's data that holds it.
pub const KEY: &str = "whole";

/// Most categories of a box plot told so; of more, its first rows are drawn.
const MAX_GROUPS: usize = 2000;
/// Values listed for the shapes of a box plot, all categories together, and for one of them.
const LISTED: usize = 60_000;
const LISTED_EACH: [usize; 2] = [60, 3000];
/// Points the curve of a histogram is laid over.
const CURVE: usize = 2000;
/// Longest text that tells a category apart.
const MAX_KEY: usize = 200;

/// What a visual reads of its rows: the data columns of its roles, and the settings its figures depend on.
#[derive(Debug, Clone, PartialEq)]
pub enum Asked {
    Histogram {
        value: usize,
        weight: Option<usize>,
        count: usize,
        size: f64,
    },
    BoxPlot {
        category: Option<usize>,
        value: usize,
    },
    /// The cells of a grid, its sums: a Marimekko chart's (`stacked`: what is past the limits is Other), a
    /// Line / Area+'s.
    Grid {
        across: usize,
        series: Option<usize>,
        values: Vec<Option<usize>>,
        /// The column of its events, whose rows are all kept.
        events: Option<usize>,
        stacked: bool,
        /// Other holds the categories past the limit too.
        mekko: bool,
    },
}

/// The rows the data gives, and what is said of them all.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub rows: Vec<usize>,
    pub told: Value,
}

/// What `a` is given of `rows`; `None`: every row, or the first ones when there are too many kinds of marks.
pub fn of_rows(a: &Asked, rows: &dyn Rows) -> Option<Found> {
    (rows.count() > MAX_ROWS).then(|| made_of(a, rows)).flatten()
}

/// What `a` is given of `rows`, however few they are.
fn made_of(a: &Asked, rows: &dyn Rows) -> Option<Found> {
    let mut found = match a {
        Asked::Histogram {
            value,
            weight,
            count,
            size,
        } => histogram_of(rows, *value, *weight, (*count, *size)),
        Asked::BoxPlot { category, value } => boxes_of(rows, *category, *value),
        Asked::Grid { .. } => grid_of(a, rows),
    }?;
    found.told["rows"] = json!(rows.count());
    Some(found)
}

/// The rows of `rows` whose value is from the first of `ends` to the last: those of a bin ([`part_of`]).
pub fn between(a: &Asked, rows: &dyn Rows, ends: [f64; 2]) -> Vec<usize> {
    let Asked::Histogram { value, weight, .. } = a else {
        return Vec::new();
    };
    let held =
        |r: &usize| weighed(rows, *r, *value, *weight).is_some_and(|(v, _)| v >= ends[0] && v <= ends[1]);
    (0..rows.count()).filter(held).collect()
}

/// A row's number and its weight; `None` for a row that a histogram does not count.
fn weighed(rows: &dyn Rows, r: usize, value: usize, weight: Option<usize>) -> Option<(f64, f64)> {
    let v = cell_num(Some(&rows.value(r, value)))?;
    let w = match weight {
        Some(c) => cell_num(Some(&rows.value(r, c))).filter(|w| *w > 0.0)?,
        None => 1.0,
    };
    Some((v, w))
}

fn histogram_of(
    rows: &dyn Rows,
    value: usize,
    weight: Option<usize>,
    (count, size): (usize, f64),
) -> Option<Found> {
    let mut vals: Vec<(f64, f64, usize)> = (0..rows.count())
        .filter_map(|r| weighed(rows, r, value, weight).map(|(v, w)| (v, w, r)))
        .collect();
    let pairs: Vec<(f64, f64)> = vals.iter().map(|(v, w, _)| (*v, *w)).collect();
    let b = histogram::bins(&pairs, count, size)?;
    // one row for each bin, and the least and the greatest value it holds
    let mut of: Vec<Option<(usize, f64, f64)>> = vec![None; b.counts.len()];
    for (v, _, r) in &vals {
        if let Some(x) = of.get_mut(b.place(*v)) {
            let x = x.get_or_insert((*r, *v, *v));
            x.1 = x.1.min(*v);
            x.2 = x.2.max(*v);
        }
    }
    let kept: Vec<usize> = of.iter().flatten().map(|x| x.0).collect();
    let mut at = 0usize;
    let marks: Vec<Value> = of
        .iter()
        .map(|x| match x {
            Some((_, lo, hi)) => {
                at = at.saturating_add(1);
                json!([at.saturating_sub(1), lo, hi])
            }
            None => Value::Null,
        })
        .collect();
    vals.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let each = vals.len().div_ceil(CURVE).max(1);
    let points: Vec<[f64; 2]> = vals
        .chunks(each)
        .filter_map(|l| {
            let w: f64 = l.iter().map(|x| x.1).sum();
            let v = l.iter().map(|x| x.0 * x.1).sum::<f64>() / w;
            (v.is_finite() && w.is_finite()).then_some([v, w])
        })
        .collect();
    Some(Found {
        rows: kept,
        told: json!({
            "start": b.start, "size": b.size, "counts": b.counts, "marks": marks, "points": points,
        }),
    })
}

/// The bins of a histogram, as its data tells them.
pub(crate) struct Bins {
    pub bins: histogram::Bins,
    /// For each bin with a value: its row among the data's, its least value and its greatest.
    pub marks: Vec<Option<(usize, f64, f64)>>,
    /// Its values, those near each other as one, and their weights.
    pub points: Vec<(f64, f64)>,
}

fn nums(v: &Value) -> Vec<f64> {
    arr(v).iter().filter_map(Value::as_f64).collect()
}

fn count(v: &Value) -> Option<usize> {
    usize::try_from(v.as_u64()?).ok()
}

pub(crate) fn bins_told(w: &Value) -> Option<Bins> {
    let n = |k: &str| get(w, k).as_f64().filter(|x| x.is_finite());
    let counts = nums(get(w, "counts"));
    let (start, size) = (n("start")?, n("size").filter(|s| *s > 0.0)?);
    if counts.is_empty() || counts.len() > histogram::MAX_BINS {
        return None;
    }
    let mark = |m: &Value| Some((count(m.get(0)?)?, m.get(1)?.as_f64()?, m.get(2)?.as_f64()?));
    let marks = arr(get(w, "marks")).iter().take(counts.len()).map(mark);
    let points = arr(get(w, "points")).iter().take(CURVE);
    let points = points.filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)));
    Some(Bins {
        marks: marks.collect(),
        points: points.collect(),
        bins: histogram::Bins { start, size, counts },
    })
}

/// What tells a category of a box plot apart.
fn key_of(v: &Value) -> String {
    cell_text(Some(v)).chars().take(MAX_KEY).collect()
}

fn boxes_of(rows: &dyn Rows, category: Option<usize>, value: usize) -> Option<Found> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(usize, Vec<f64>)> = Vec::new();
    for r in 0..rows.count() {
        let Some(v) = cell_num(Some(&rows.value(r, value))) else {
            continue;
        };
        let key = category.map(|c| key_of(&rows.value(r, c))).unwrap_or_default();
        let g = *at.entry(key).or_insert(groups.len());
        if g >= MAX_GROUPS {
            return None;
        }
        match groups.get_mut(g) {
            Some(x) => x.1.push(v),
            None => groups.push((r, vec![v])),
        }
    }
    let [least, most] = LISTED_EACH;
    let listed = (LISTED / groups.len().max(1)).clamp(least, most);
    let some = |l: &[f64], n: usize| -> Vec<f64> {
        let at = crate::bvis::spread::sampled(l.len(), n);
        at.into_iter().filter_map(|i| l.get(i).copied()).collect()
    };
    let mut told = Vec::with_capacity(groups.len());
    for (_, vals) in &mut groups {
        vals.sort_unstable_by(f64::total_cmp);
        let s = box_plot::stats(vals)?;
        let outliers = some(&s.outliers, box_plot::MAX_OUTLIERS);
        told.push(json!({
            "n": s.n,
            "stats": [s.min, s.q1, s.median, s.q3, s.max, s.low, s.high, s.mean],
            "beyond": s.outliers.len(),
            "outliers": outliers,
            "values": some(vals, listed),
        }));
    }
    Some(Found {
        rows: groups.iter().map(|g| g.0).collect(),
        told: json!({"groups": told}),
    })
}

/// The statistics of the category that row `i` of the data stands for, and some of its values.
pub(crate) fn box_told(w: &Value, i: usize) -> Option<(box_plot::Stats, Vec<f64>)> {
    let g = get(w, "groups").get(i)?;
    let l = nums(get(g, "stats"));
    let &[min, q1, median, q3, max, low, high, mean] = l.as_slice() else {
        return None;
    };
    let outliers = nums(get(g, "outliers"));
    let stats = box_plot::Stats {
        n: count(get(g, "n"))?,
        beyond: count(get(g, "beyond"))?.max(outliers.len()),
        min,
        q1,
        median,
        q3,
        max,
        low,
        high,
        mean,
        outliers,
    };
    Some((stats, nums(get(g, "values"))))
}

/// A cell of a grid: the row that stands for it, its sums, how many rows they are of and how many of them are below zero.
struct Cell {
    row: usize,
    /// Its place across and among the series.
    at: (Option<usize>, Option<usize>),
    /// A row of events, which stands for itself.
    marked: bool,
    sums: Vec<Option<f64>>,
    rows: usize,
    below: usize,
}

fn grid_of(a: &Asked, rows: &dyn Rows) -> Option<Found> {
    let Asked::Grid {
        across,
        series,
        values,
        events,
        stacked,
        mekko,
    } = a
    else {
        return None;
    };
    let text = |r: usize, c: usize| cell_text(Some(&rows.value(r, c)));
    let named = |r: usize| series.map(|c| text(r, c)).unwrap_or_default();
    let all = || 0..rows.count();
    let (most_across, most_series) = match mekko {
        true => (mekko::MAX_CATEGORIES, mekko::MAX_SERIES),
        false => (linearea::MAX_POINTS, linearea::MAX_SERIES),
    };
    // where each name goes: with the others past the limit, or nowhere
    let first = |names: &mut dyn Iterator<Item = String>, most: usize, others: bool| {
        if others {
            return places_of(names, most);
        }
        let mut at: HashMap<String, usize> = HashMap::new();
        for n in names {
            let next = at.len();
            at.entry(n).or_insert(next);
        }
        let left = at.len().saturating_sub(most);
        at.retain(|_, i| *i < most);
        (at, left)
    };
    let marked = |r: usize| events.is_some_and(|c| !text(r, c).trim().is_empty());
    // (lines beside each other have their own places, as many each)
    let lines = !*stacked && !*mekko;
    let most_across = if lines { usize::MAX } else { most_across };
    let (series_at, series_more) = first(&mut all().map(named), most_series, *stacked);
    let (across_at, across_more) = first(&mut all().map(|r| text(r, *across)), most_across, *mekko);
    let mut at: HashMap<(usize, usize), usize> = HashMap::new();
    let mut cells: Vec<Cell> = Vec::new();
    let mut of_line: HashMap<usize, usize> = HashMap::new();
    let mut points_left = 0usize;
    for r in all() {
        let place = series_at.get(&named(r)).copied();
        let x = across_at.get(&text(r, *across)).copied();
        if marked(r) {
            cells.push(Cell {
                row: r,
                at: (x, place),
                marked: true,
                sums: Vec::new(),
                rows: 1,
                below: 0,
            });
            continue;
        }
        let Some(s) = place else {
            continue;
        };
        let full = lines && of_line.get(&s).is_some_and(|n| *n >= linearea::MAX_POINTS);
        let Some(x) = x.filter(|x| !full || at.contains_key(&(*x, s))) else {
            points_left = points_left.saturating_add(1);
            continue;
        };
        let k = *at.entry((x, s)).or_insert(cells.len());
        if k == cells.len() {
            let n = of_line.entry(s).or_default();
            *n = n.saturating_add(1);
            cells.push(Cell {
                row: r,
                at: (Some(x), Some(s)),
                marked: false,
                sums: vec![None; values.len()],
                rows: 0,
                below: 0,
            });
        }
        let Some(cell) = cells.get_mut(k) else { continue };
        cell.rows = cell.rows.saturating_add(1);
        for (i, c) in values.iter().enumerate() {
            let Some(v) = c.and_then(|c| cell_num(Some(&rows.value(r, c)))) else {
                continue;
            };
            if *mekko && v < 0.0 {
                cell.below = cell.below.saturating_add(1);
                continue;
            }
            if let Some(sum) = cell.sums.get_mut(i) {
                *sum = Some(sum.unwrap_or(0.0) + v);
            }
        }
    }
    if cells.len() > MAX_ROWS {
        return None;
    }
    // (a cell of one row is that row's: what reads it counts it)
    let below: usize = cells.iter().filter(|c| c.rows > 1).map(|c| c.below).sum();
    let mut told = Map::new();
    told.insert("across".into(), json!(across_more));
    told.insert("series".into(), json!(series_more));
    told.insert("left".into(), json!(points_left));
    told.insert("below".into(), json!(below));
    let sums = cells.iter().map(|c| match c.rows {
        1 => Value::Null,
        _ => json!(c.sums),
    });
    told.insert("sums".into(), sums.collect());
    let places = cells.iter().map(|c| json!([c.at.0, c.at.1, c.marked]));
    told.insert("cells".into(), places.collect());
    Some(Found {
        rows: cells.iter().map(|c| c.row).collect(),
        told: Value::Object(told),
    })
}

/// The value `k` of row `i` of the data: the sum of the rows it stands for, or its own (`own`).
pub(crate) fn sum_told(w: &Value, i: usize, k: usize, own: Option<f64>) -> Option<f64> {
    match get(w, "sums").get(i) {
        Some(Value::Array(l)) => l.get(k).and_then(Value::as_f64),
        _ => own,
    }
}

/// The place among the series of row `i` of the data.
pub(crate) fn series_told(w: &Value, i: usize) -> Option<usize> {
    count(get(w, "cells").get(i)?.get(1)?)
}

/// What is told of how many there are: `across`, `series`, `left` or `below`.
pub(crate) fn told(w: &Value, what: &str) -> Option<usize> {
    count(get(w, what))
}

/// The rows a click on a bin stands for, as the click names them.
pub(crate) fn part_of(ends: [f64; 2]) -> Value {
    json!({"values": ends})
}

/// The bin that a click names.
pub fn part(v: &Value) -> Option<[f64; 2]> {
    let l = v.get("values")?.as_array()?;
    match l.as_slice() {
        [a, b] => Some([a.as_f64()?, b.as_f64()?]),
        _ => None,
    }
}

/// The lit part of each of the rows `given`, those the data gives of `a` with what it tells of them (`w`): of the rows `some` of
/// the visual under the selection, those it stands for. A cell per visual field (`width` of them).
pub fn lit(a: &Asked, w: &Value, given: &[Value], some: &dyn Rows, width: usize) -> Vec<Value> {
    let n = given.len();
    let mut out: Vec<Vec<Value>> = vec![vec![Value::Null; width]; n];
    let mut put = |i: usize, c: usize, v: f64, add: bool| {
        if let Some(x) = out.get_mut(i).and_then(|r| r.get_mut(c)) {
            let was = x.as_f64().filter(|_| add).unwrap_or(0.0);
            *x = json!(was + v);
        }
    };
    let cell = |i: usize, c: usize| {
        given
            .get(i)
            .and_then(|r| r.get(c))
            .cloned()
            .unwrap_or(Value::Null)
    };
    match a {
        Asked::Histogram { value, weight, .. } => {
            let Some(b) = bins_told(w) else {
                return Vec::new();
            };
            for r in 0..some.count() {
                let Some((v, f)) = weighed(some, r, *value, *weight) else {
                    continue;
                };
                if let Some(Some((i, ..))) = b.marks.get(b.bins.place(v)) {
                    put(*i, weight.unwrap_or(*value), f, true);
                }
            }
        }
        Asked::BoxPlot { category, value } => {
            let key = |v: Value| key_of(&v);
            let at: HashMap<String, usize> = (0..n)
                .map(|i| (category.map(|c| key(cell(i, c))).unwrap_or_default(), i))
                .collect();
            for r in 0..some.count() {
                let Some(v) = cell_num(Some(&some.value(r, *value))) else {
                    continue;
                };
                let k = category.map(|c| key(some.value(r, c))).unwrap_or_default();
                if let Some(i) = at.get(&k) {
                    put(*i, *value, v, false);
                }
            }
        }
        Asked::Grid {
            across,
            series,
            values,
            events,
            stacked,
            mekko,
        } => {
            let mut at: HashMap<(u64, u64), usize> = HashMap::new();
            let mut marked: HashMap<[String; 2], usize> = HashMap::new();
            let mut names: [HashMap<String, u64>; 2] = Default::default();
            for (i, c) in arr(get(w, "cells")).iter().enumerate() {
                let (Some(x), Some(s)) = (c.get(0).and_then(Value::as_u64), c.get(1).and_then(Value::as_u64))
                else {
                    continue;
                };
                let [xs, ss] = &mut names;
                let here = cell_text(Some(&cell(i, *across)));
                let name = series.map(|c| cell_text(Some(&cell(i, c)))).unwrap_or_default();
                xs.entry(here.clone()).or_insert(x);
                ss.entry(name.clone()).or_insert(s);
                if c.get(2) == Some(&Value::Bool(true)) {
                    marked.insert([here, name], i);
                } else {
                    at.insert((x, s), i);
                }
            }
            let (most_across, most_series) = match mekko {
                true => (mekko::MAX_CATEGORIES, mekko::MAX_SERIES),
                false => (linearea::MAX_POINTS, linearea::MAX_SERIES),
            };
            let others = |on: bool, what: &str, most: usize| {
                let some = on && told(w, what).is_some_and(|n| n > 0);
                some.then(|| most.saturating_sub(1) as u64)
            };
            let other = [
                others(*mekko, "across", most_across),
                others(*stacked, "series", most_series),
            ];
            let [xs, ss] = &names;
            for r in 0..some.count() {
                let text = |c: usize| cell_text(Some(&some.value(r, c)));
                let name = [text(*across), series.map(text).unwrap_or_default()];
                let x = xs.get(&name[0]).copied().or(other[0]);
                let s = ss.get(&name[1]).copied().or(other[1]);
                let (Some(x), Some(s)) = (x, s) else { continue };
                // (a row of events stands for itself)
                let own = events.filter(|c| !text(*c).trim().is_empty());
                let own = own.and_then(|_| marked.get(&name));
                let Some(i) = own.or_else(|| at.get(&(x, s))) else {
                    continue;
                };
                for c in values.iter().flatten() {
                    if let Some(v) = cell_num(Some(&some.value(r, *c))).filter(|v| !*mekko || *v > 0.0) {
                        put(*i, *c, v, true);
                    }
                }
            }
        }
    }
    out.into_iter().map(Value::Array).collect()
}

#[cfg(test)]
#[path = "whole_tests.rs"]
mod tests;
