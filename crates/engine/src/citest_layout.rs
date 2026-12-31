//! The composition rules of `project.test`'s report rules: visuals on a grid, regular gutters,
//! cards of one height in a row, category charts with a sort of their own, few slicers a page.
//! Each runs only when a test file asks for it (docs/agents/ci-tests.md, "Composition rules").
//!
//! Role: validate page layout
//!
//! Positions are page positions (a group's members included). Hidden visuals, and those of a
//! hidden group, are left out.

use std::collections::HashSet;

use bicraft_report::{Page, Visual};
use serde_json::Value;

use crate::citest::{Finding, Level, Target};

/// Visuals of one page looked at.
const MAX_VISUALS: usize = 1_000;
/// Groups within groups followed to a visual's outermost one.
const MAX_GROUPS: usize = 32;

/// `kind: grid`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Grid {
    /// Edges lie on multiples of this many pixels; 0: anywhere.
    pub step: f64,
    /// Left and right edges lie on the edges of this many columns instead.
    pub columns: Option<u32>,
    /// Pixels between two columns.
    pub gutter: f64,
    /// Pixels kept free along the page's edges.
    pub margin: f64,
    pub tolerance: f64,
    pub exclude_types: Vec<String>,
}

/// `kind: gutters`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Gutters {
    /// The gutter wanted; without it, the median of the page's own, across and down apart.
    pub size: Option<f64>,
    /// Two visuals farther apart are no neighbours.
    pub within: f64,
    pub tolerance: f64,
    pub exclude_types: Vec<String>,
}

/// `kind: equal_heights`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EqualHeights {
    pub types: Vec<String>,
    pub tolerance: f64,
}

/// The visual types `equal_heights` judges unless told otherwise.
pub(crate) const CARDS: &[&str] = &["card", "cardVisual", "multiRowCard", "kpi"];

/// The visual types `explicit_sort` judges unless told otherwise: charts with one mark a category,
/// whose order is a choice (a line's or an area's usually is time).
pub(crate) const CATEGORY_CHARTS: &[&str] = &[
    "barChart",
    "clusteredBarChart",
    "stackedBarChart",
    "hundredPercentStackedBarChart",
    "columnChart",
    "clusteredColumnChart",
    "stackedColumnChart",
    "hundredPercentStackedColumnChart",
    "lineClusteredColumnComboChart",
    "lineStackedColumnComboChart",
    "pieChart",
    "donutChart",
    "funnel",
];

const SLICERS: &[&str] = &["slicer", "listSlicer", "advancedSlicerVisual", "textSlicer"];

/// Backdrops and pictures: they may run to the page's edge and across columns.
const BACKDROPS: &[&str] = &["shape", "basicShape", "image"];

fn is_one_of<S: AsRef<str>>(kind: &str, types: &[S]) -> bool {
    types.iter().any(|t| t.as_ref().eq_ignore_ascii_case(kind))
}

/// A visual shown on a page, with its type.
type Shown<'p> = (&'p Visual, &'p str);

/// The visuals of `p` its readers see, groups themselves left out.
fn shown(p: &Page) -> Vec<Shown<'_>> {
    let groups: std::collections::HashMap<&str, &Visual> = p
        .visuals
        .iter()
        .filter(|v| v.visual_type.is_none())
        .map(|v| (v.name.as_str(), v))
        .collect();
    let in_hidden_group = |v: &Visual| {
        let mut up = v.parent_group.as_deref();
        for _ in 0..MAX_GROUPS {
            let Some(g) = up.and_then(|n| groups.get(n)) else {
                return false;
            };
            if g.is_hidden {
                return true;
            }
            up = g.parent_group.as_deref();
        }
        false
    };
    p.visuals
        .iter()
        .filter(|v| !v.is_hidden && !in_hidden_group(v))
        .filter_map(|v| Some((v, v.visual_type.as_deref()?)))
        .take(MAX_VISUALS)
        .collect()
}

fn finding(level: Level, p: &Page, v: Option<&Visual>, what: &str) -> Finding {
    let place = match v {
        Some(v) => format!(
            "page '{}', {} {}",
            p.display_name,
            v.visual_type.as_deref().unwrap_or("group"),
            v.name
        ),
        None => format!("page '{}'", p.display_name),
    };
    Finding::new(
        level,
        format!("{place}: {what}"),
        Target::Report {
            page: Some(p.name.clone()),
            visual: v.map(|v| v.name.clone()),
            bookmark: None,
        },
    )
}

/// A length to at most two decimals.
fn px(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    // no "-0"
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// The nearest of `marks` to `at`.
fn nearest(marks: impl Iterator<Item = f64>, at: f64) -> Option<f64> {
    marks.min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
}

pub(crate) fn grid(p: &Page, g: &Grid, level: Level, out: &mut Vec<Finding>) {
    // the width of a column, when the columns fit the page
    let mut columns: Option<(u32, f64)> = None;
    if let Some(n) = g.columns.filter(|n| *n > 0) {
        let width = (p.width - 2.0 * g.margin - g.gutter * f64::from(n.saturating_sub(1))) / f64::from(n);
        if width <= 0.0 {
            out.push(finding(
                level,
                p,
                None,
                &format!(
                    "its {} px do not hold {n} columns with these margins and gutters",
                    px(p.width)
                ),
            ));
            return;
        }
        columns = Some((n, width));
    }
    for (v, kind) in shown(p) {
        if is_one_of(kind, &g.exclude_types) {
            continue;
        }
        let backdrop = is_one_of(kind, BACKDROPS);
        let pos = &v.position;
        let (right, bottom) = (pos.x + pos.width, pos.y + pos.height);
        let mut wrong: Vec<String> = Vec::new();
        for (edge, at, starts) in [("left", pos.x, true), ("right", right, false)] {
            match columns {
                Some((n, width)) if !backdrop => {
                    let marks = (0..n).map(|i| {
                        g.margin + f64::from(i) * (width + g.gutter) + if starts { 0.0 } else { width }
                    });
                    if let Some(want) = nearest(marks, at)
                        && (at - want).abs() > g.tolerance
                    {
                        wrong.push(format!(
                            "{edge} edge at {}, the nearest column {} at {}",
                            px(at),
                            if starts { "starts" } else { "ends" },
                            px(want)
                        ));
                    }
                }
                _ => off_step(edge, at, g, &mut wrong),
            }
        }
        off_step("top", pos.y, g, &mut wrong);
        off_step("bottom", bottom, g, &mut wrong);
        if !backdrop {
            for (edge, free) in [
                ("left", pos.x),
                ("top", pos.y),
                ("right", p.width - right),
                ("bottom", p.height - bottom),
            ] {
                if free < g.margin - g.tolerance {
                    wrong.push(format!(
                        "{} px from the page's {edge} edge (margin {})",
                        px(free),
                        px(g.margin)
                    ));
                }
            }
        }
        if !wrong.is_empty() {
            out.push(finding(
                level,
                p,
                Some(v),
                &format!("off the grid: {}", wrong.join("; ")),
            ));
        }
    }
}

fn off_step(edge: &str, at: f64, g: &Grid, wrong: &mut Vec<String>) {
    if g.step <= 0.0 {
        return;
    }
    let want = (at / g.step).round() * g.step;
    if (at - want).abs() > g.tolerance {
        wrong.push(format!(
            "{edge} edge at {}, the nearest multiple of {} is {}",
            px(at),
            px(g.step),
            px(want)
        ));
    }
}

/// How much of the ranges `a` and `b` (start, length) is common.
fn common(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 + a.1).min(b.0 + b.1) - a.0.max(b.0)).max(0.0)
}

/// The gaps between neighbours along one axis: (first visual, second visual, gap). `along` gives a
/// visual's (start, length) on the axis and `across` on the other one. Neighbours face each other
/// over half the smaller one at least, with none nearer on that side for one of the two.
fn gaps(
    visuals: &[Shown<'_>],
    within: f64,
    along: impl Fn(&Visual) -> (f64, f64),
    across: impl Fn(&Visual) -> (f64, f64),
) -> Vec<(usize, usize, f64)> {
    let gap = |i: usize, j: usize| -> Option<f64> {
        let (a, b) = (visuals.get(i)?.0, visuals.get(j)?.0);
        let (ca, cb) = (across(a), across(b));
        let least = ca.1.min(cb.1) / 2.0;
        let start = along(a);
        let g = along(b).0 - (start.0 + start.1);
        (i != j && g >= 0.0 && g <= within && least > 0.0 && common(ca, cb) >= least).then_some(g)
    };
    let n = visuals.len();
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for i in 0..n {
        let next = (0..n)
            .filter_map(|j| gap(i, j).map(|g| (i, j, g)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let before = (0..n)
            .filter_map(|j| gap(j, i).map(|g| (j, i, g)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        for (a, b, g) in next.into_iter().chain(before) {
            if seen.insert((a, b)) {
                out.push((a, b, g));
            }
        }
    }
    out
}

fn median(values: impl Iterator<Item = f64>) -> Option<f64> {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    let high = v.get(mid).copied()?;
    if v.len() % 2 == 1 {
        return Some(high);
    }
    v.get(mid.checked_sub(1)?).map(|low| (low + high) / 2.0)
}

pub(crate) fn gutters(p: &Page, g: &Gutters, level: Level, out: &mut Vec<Finding>) {
    let visuals: Vec<Shown<'_>> = shown(p)
        .into_iter()
        .filter(|(_, kind)| !is_one_of(kind, &g.exclude_types))
        .collect();
    let across = |v: &Visual| (v.position.x, v.position.width);
    let down = |v: &Visual| (v.position.y, v.position.height);
    for (gaps, side) in [
        (gaps(&visuals, g.within, across, down), "right of"),
        (gaps(&visuals, g.within, down, across), "below"),
    ] {
        let Some(want) = g.size.or_else(|| median(gaps.iter().map(|x| x.2))) else {
            continue;
        };
        for (a, b, gap) in gaps {
            if (gap - want).abs() <= g.tolerance {
                continue;
            }
            let (Some((a, kind)), Some((b, _))) = (visuals.get(a), visuals.get(b)) else {
                continue;
            };
            out.push(finding(
                level,
                p,
                Some(b),
                &format!(
                    "{} px {side} {kind} {}, where the gutter is {}",
                    px(gap),
                    a.name,
                    px(want)
                ),
            ));
        }
    }
}

pub(crate) fn equal_heights(p: &Page, e: &EqualHeights, level: Level, out: &mut Vec<Finding>) {
    let mut cards: Vec<Shown<'_>> = shown(p)
        .into_iter()
        .filter(|(_, kind)| is_one_of(kind, &e.types))
        .collect();
    cards.sort_by(|a, b| {
        (a.0.position.y.total_cmp(&b.0.position.y)).then(a.0.position.x.total_cmp(&b.0.position.x))
    });
    // a card is in a row when it shares half the taller one's height with the row's first card
    let mut rows: Vec<Vec<Shown<'_>>> = Vec::new();
    for c in cards {
        let range = |v: &Visual| (v.position.y, v.position.height);
        let row = rows.iter_mut().find(|r| {
            r.first().is_some_and(|(f, _)| {
                let (a, b) = (range(f), range(c.0));
                a.1.max(b.1) > 0.0 && common(a, b) >= a.1.max(b.1) / 2.0
            })
        });
        match row {
            Some(r) => r.push(c),
            None => rows.push(vec![c]),
        }
    }
    for row in rows {
        // the height most cards of the row have; of equals, the taller
        let near = |h: f64| {
            row.iter()
                .filter(|(v, _)| (v.position.height - h).abs() <= e.tolerance)
                .count()
        };
        let Some(want) = row
            .iter()
            .map(|(v, _)| v.position.height)
            .max_by(|a, b| near(*a).cmp(&near(*b)).then(a.total_cmp(b)))
        else {
            continue;
        };
        for (v, _) in &row {
            let h = v.position.height;
            if (h - want).abs() > e.tolerance {
                out.push(finding(
                    level,
                    p,
                    Some(v),
                    &format!("{} px high in a row of cards {} px high", px(h), px(want)),
                ));
            }
        }
    }
}

pub(crate) fn explicit_sort(p: &Page, types: &[String], level: Level, out: &mut Vec<Finding>) {
    for (v, kind) in shown(p) {
        if !is_one_of(kind, types) || !v.fields.iter().any(|f| f.role.eq_ignore_ascii_case("Category")) {
            continue;
        }
        let sort = v.visual_extra.get("query").and_then(|q| q.get("sortDefinition"));
        let chosen = sort.is_some_and(|d| {
            d.get("sort")
                .and_then(Value::as_array)
                .is_some_and(|s| !s.is_empty())
                && d.get("isDefaultSort").and_then(Value::as_bool) != Some(true)
        });
        if !chosen {
            out.push(finding(
                level,
                p,
                Some(v),
                "no sort of its own: its categories come in the default order",
            ));
        }
    }
}

pub(crate) fn max_slicers(p: &Page, max: usize, count_hidden: bool, level: Level, out: &mut Vec<Finding>) {
    let n = if count_hidden {
        p.visuals
            .iter()
            .filter(|v| v.visual_type.as_deref().is_some_and(|k| is_one_of(k, SLICERS)))
            .count()
    } else {
        shown(p).iter().filter(|(_, k)| is_one_of(k, SLICERS)).count()
    };
    if n > max {
        out.push(finding(level, p, None, &format!("{n} slicers (at most {max})")));
    }
}
