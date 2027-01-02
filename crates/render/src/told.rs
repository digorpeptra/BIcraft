//! What a visual shows, told to a reader that does not see it: the alternative text of a chart its
//! author wrote none for (its title, its type, and the highest and lowest of its values, or its
//! only values), its values as a table, and what is selected in a slicer. The PDF's structure tree
//! says them (`pdf.rs`, docs/dev/render.md "PDF and printing"). They are written in the document's language, or in
//! English where the catalogue (`visual_words.rs`) lacks it; for a server's reader, in theirs.
//! Role: describe visual text accessibility

use std::collections::HashMap;

use serde_json::Value;

use crate::charts::Analysed;
use crate::data::{Ctx, Dataset, Rc, arr, clip, dataset, get, sk};
use crate::visual_words::{fill, lang_of, reader_words, word};
use crate::words::cells;

/// Most rows and columns of a chart's values given as a table.
const MAX_ROWS: usize = 100;
const MAX_COLUMNS: usize = 12;
/// Most measures an alternative text says something of, and most values it lists.
const MAX_MEASURES: usize = 3;
const MAX_PAIRS: usize = 6;
/// Most characters of a name or value in an alternative text.
const MAX_NAME: usize = 100;

/// What a visual that is no plain table of rows says: its sentences, and its values as a table (its summary left empty).
pub(crate) type Said = (Vec<String>, Values);

/// A chart, told.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Told {
    pub alt: String,
    /// The language `alt` is written in, when it is not the document's.
    pub lang: Option<&'static str>,
    pub values: Option<Values>,
    /// `alt` and `values` hold every value the chart draws.
    pub whole: bool,
}

/// The values of a chart as a table that is read, not seen.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Values {
    /// What the table is ("Values of Sales by Region, the first 100 of 365 rows").
    pub summary: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// The first cell of a row names it.
    pub named_rows: bool,
}

/// The language the words are written in for a document in culture `tag`, and that language again
/// when it is not the document's own.
pub(crate) fn language(tag: &str) -> (&'static str, Option<&'static str>) {
    let l = lang_of(tag);
    let own = tag.trim().to_ascii_lowercase();
    let same = own.is_empty() || own.split(['-', '_']).next() == Some(l);
    (l, (!same).then_some(l))
}

/// The language of the words BIcraft writes on the page (an automatic title's "by"), when it is not the document's.
pub(crate) fn written_in(ctx: &Ctx<'_>) -> Option<&'static str> {
    const WRITTEN: [&str; 9] = ["en", "fr", "de", "es", "it", "nl", "pt", "ja", "zh"];
    let document = ctx.loc.tag.trim().to_ascii_lowercase();
    let document = document.split(['-', '_']).next().unwrap_or_default();
    let words = WRITTEN.into_iter().find(|l| *l == ctx.ui_lang)?;
    (words != document).then_some(words)
}

/// [`language`] of the document drawn from `ctx`: a server's reader is told in their own, whatever
/// culture writes the numbers.
fn spoken(ctx: &Ctx<'_>) -> (&'static str, Option<&'static str>) {
    let (document, other) = language(&ctx.loc.tag);
    match reader_words(&ctx.own_lang) {
        Some(l) if l != document || other.is_some() => (l, Some(l)),
        _ => (document, other),
    }
}

/// The name of a chart type (`crate::render_kind`).
fn type_word(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "col" => "Clustered column chart",
        "colS" => "Stacked column chart",
        "colP" => "100% stacked column chart",
        "bar" => "Clustered bar chart",
        "barS" => "Stacked bar chart",
        "barP" => "100% stacked bar chart",
        "line" => "Line chart",
        "area" => "Area chart",
        "areaS" => "Stacked area chart",
        "areaP" => "100% stacked area chart",
        "combo" | "comboS" => "Line and column chart",
        "ribbon" => "Ribbon chart",
        "funnel" => "Funnel chart",
        "treemap" => "Treemap",
        "scatter" => "Scatter chart",
        "waterfall" => "Waterfall chart",
        "pie" => "Pie chart",
        "donut" => "Donut chart",
        "gauge" => "Gauge",
        "kpi" => "KPI",
        "mapBubble" | "mapFilled" | "mapAzure" | "mapShape" => "Map",
        "image" => "Image",
        "decomp" => "Decomposition tree",
        "keyInf" => "Key influencers",
        "gantt" => "Gantt chart",
        _ => return None,
    })
}

/// Whether a visual of kind `kind` draws the rows of its data as marks: they can be told.
fn charted(kind: &str) -> bool {
    type_word(kind).is_some() && !matches!(kind, "image" | "decomp" | "keyInf")
}

/// Sentences joined as language `l` writes them.
fn sentences(l: &str, parts: &[String]) -> String {
    let stop = if matches!(l, "ja" | "zh") { "。" } else { ". " };
    let mut out = String::new();
    for p in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        out.push_str(p);
        let ended = p.ends_with(['.', '!', '?', '。', '…']);
        out.push_str(if ended { " " } else { stop });
    }
    out.trim_end().to_string()
}

/// `n` as the culture of language `l` groups it.
fn count(n: usize, ctx: &Ctx<'_>) -> String {
    crate::fmt::fmt_cell(&Value::from(n), None, &ctx.loc, false)
}

/// Which rows a table gives, `shown` of them from place `from`, when its result holds more
/// (`total`, or `over`: that many at least).
pub(crate) fn cut(ctx: &Ctx<'_>, from: usize, shown: usize, total: usize, over: bool) -> Option<String> {
    if shown == 0 || (from == 0 && shown >= total) {
        return None;
    }
    let (l, _) = spoken(ctx);
    let (first, last) = (
        count(from.saturating_add(1), ctx),
        count(from.saturating_add(shown), ctx),
    );
    Some(if over {
        let known = count(total.saturating_sub(1), ctx);
        fill(l, "Rows {0} to {1} of more than {2}", &[&first, &last, &known])
    } else {
        fill(l, "Rows {0} to {1} of {2}", &[&first, &last, &count(total, ctx)])
    })
}

/// The items selected in slicer `v`, in a sentence (`None`: none, or no slicer of items).
pub(crate) fn selected(v: &Value, ctx: &Ctx<'_>) -> Option<(String, Option<&'static str>)> {
    if sk(get(v, "data"), "status") != "ok" {
        return None;
    }
    let ds = dataset(v, ctx);
    if let Some((_, items)) = crate::slicers::level_choices(v, &ds, ctx, true) {
        // the highest items ticked, each after those it is under
        let mut above: Vec<String> = Vec::new();
        let mut whole: Option<usize> = None;
        let mut on: Vec<String> = Vec::new();
        for (n, label) in items {
            let level = n.path.len();
            above.truncate(level.saturating_sub(1));
            above.push(clip(&label, MAX_NAME));
            if whole.is_some_and(|w| level > w) {
                continue;
            }
            whole = (n.state == 1).then_some(level);
            if whole.is_some() && on.len() < MAX_ROWS {
                on.push(above.join(" / "));
            }
        }
        let (l, other) = spoken(ctx);
        return (!on.is_empty()).then(|| (fill(l, "Selected: {0}", &[&on.join(", ")]), other));
    }
    let (_, items) = crate::slicers::choices(v, &ds, ctx)?;
    let on: Vec<String> = items
        .into_iter()
        .filter(|(_, _, on)| *on)
        .take(MAX_ROWS)
        .map(|(_, label, _)| clip(&label, MAX_NAME))
        .collect();
    let (l, other) = spoken(ctx);
    (!on.is_empty()).then(|| (fill(l, "Selected: {0}", &[&on.join(", ")]), other))
}

/// What visual `v` of kind `kind` titled `title` shows; `None` when nothing can be said. `tables`:
/// its values may be given as a table.
pub(crate) fn tell(v: &Value, kind: &str, title: &str, ctx: &Ctx<'_>, tables: bool) -> Option<Told> {
    let (l, other) = spoken(ctx);
    let own = kind == "other"
        && ["spec", "chart_pack", "bicraft_visual"]
            .iter()
            .any(|k| get(v, k).is_object());
    let mut said = vec![title.to_string()];
    let name = type_word(kind).map(|t| word(l, t));
    // (an automatic title can be the type's name)
    said.extend(name.filter(|n| *n != title).map(str::to_string));
    let mut told = Told {
        lang: other.filter(|_| name.is_some()),
        ..Told::default()
    };
    let drawn = match kind {
        "decomp" => crate::decomp::told(v, l, ctx),
        "keyInf" => crate::keyinf::told(v, l, ctx),
        _ => None,
    };
    if let Some((says, mut values)) = drawn {
        told.lang = other;
        said.extend(says);
        if tables && !values.rows.is_empty() {
            let given = values.rows.len().min(MAX_ROWS);
            values.summary = table_of(title, name, l);
            if let Some(c) = cut(ctx, 0, given, values.rows.len(), false) {
                values.summary = sentences(l, &[values.summary, c]);
            }
            values.rows.truncate(MAX_ROWS);
            told.whole = true;
            told.values = Some(values);
        }
    } else if (charted(kind) || own)
        && sk(get(v, "data"), "status") == "ok"
        && !(arr(get(get(v, "data"), "rows")).is_empty() && get(get(v, "data"), crate::crowd::KEY).is_null())
    {
        let ds = dataset(v, ctx);
        if !ds.cols.is_empty() {
            // (the rows of a scatter chart of many points are not all of them, nor their ends)
            let points = crate::heat::told(&ds, l, ctx);
            let tables = tables && points.is_none();
            let (values, listed) = match (points, kind) {
                (Some(said), _) => (said, false),
                (None, "gantt") => (tasks(&ds, l, ctx), false),
                (None, _) => figures(&ds, kind, l, ctx),
            };
            // (beside a single value too: a line drawn at a target is not one of the values)
            let values = [values, analysis(v, &ds, kind, l, ctx)].concat();
            told.lang = other;
            said.extend(values);
            // a single row all of whose values are said needs no table
            told.whole = listed;
            if tables && !listed {
                let t = table(&ds, title, name, l, ctx);
                told.whole = !t.rows.is_empty();
                told.values = told.whole.then_some(t);
            }
        }
    }
    told.alt = sentences(l, &said);
    (!told.alt.is_empty()).then_some(told)
}

fn groups(c: &crate::data::Col) -> bool {
    matches!(c.rc, Rc::Cat | Rc::Col | Rc::Leg) || (c.kind == "column" && c.func.is_empty())
}

/// What the values of `ds` say, a sentence each, and whether they say all of them (one row).
fn figures(ds: &Dataset, kind: &str, l: &str, ctx: &Ctx<'_>) -> (Vec<String>, bool) {
    let text = |r: usize, c: usize| -> String {
        let x = ds.rows.get(r).and_then(|row| row.get(c)).unwrap_or(&Value::Null);
        let t = crate::fmt::fmt_cell(x, ds.cf(r, c).as_ref(), &ctx.loc, false);
        clip(if t.is_empty() { ctx.blank() } else { t }.trim(), MAX_NAME)
    };
    let name = |c: usize| ds.cols.get(c).map_or(String::new(), |c| clip(&c.name, MAX_NAME));
    if ds.rows.len() == 1 && ds.cols.len() <= MAX_PAIRS {
        let pairs = (0..ds.cols.len())
            .filter(|c| ds.cols.get(*c).is_some_and(|c| !c.image && c.spark.is_none()))
            .map(|c| fill(l, "{0}: {1}", &[&name(c), &text(0, c)]))
            .collect();
        return (pairs, true);
    }
    let mut out = Vec::new();
    let total = ds.total_rows.unwrap_or(0);
    // the highest and the lowest are those of the rows held
    if let Some(c) = cut(ctx, ds.offset, ds.rows.len(), total, ds.over) {
        out.push(c);
    }
    let heads: Vec<usize> = (0..ds.cols.len())
        .filter(|c| ds.cols.get(*c).is_some_and(groups))
        .collect();
    if heads.is_empty() {
        return (out, false);
    }
    let label = |r: usize| heads.iter().map(|c| text(r, *c)).collect::<Vec<_>>().join(", ");
    let measures = (0..ds.cols.len()).filter(|c| {
        ds.cols
            .get(*c)
            .is_some_and(|x| !groups(x) && x.rc != Rc::Tip && !x.image && x.spark.is_none())
    });
    for m in measures.take(MAX_MEASURES) {
        let value = |r: &Vec<Value>| r.get(m).and_then(Value::as_f64).filter(|x| x.is_finite());
        let mut ends: Option<((usize, f64), (usize, f64))> = None;
        let mut span: Option<(usize, usize)> = None;
        for (r, x) in ds
            .rows
            .iter()
            .enumerate()
            .filter_map(|(r, row)| Some((r, value(row)?)))
        {
            // the first of equal values
            ends = Some(ends.map_or(((r, x), (r, x)), |(hi, lo)| {
                (
                    if x > hi.1 { (r, x) } else { hi },
                    if x < lo.1 { (r, x) } else { lo },
                )
            }));
            span = Some((span.map_or(r, |s| s.0), r));
        }
        let (Some((hi, lo)), Some((first, last))) = (ends, span) else {
            continue;
        };
        // a line goes from its first value to its last
        if matches!(kind, "line" | "area") && heads.len() == 1 && first != last {
            let ends = [name(m), label(first), text(first, m), label(last), text(last, m)];
            let ends: Vec<&str> = ends.iter().map(String::as_str).collect();
            out.push(fill(l, "{0}: from {1} ({2}) to {3} ({4})", &ends));
        }
        if hi.0 != lo.0 {
            let ends = [name(m), label(hi.0), text(hi.0, m), label(lo.0), text(lo.0, m)];
            let ends: Vec<&str> = ends.iter().map(String::as_str).collect();
            out.push(fill(l, "{0}: highest {1} ({2}), lowest {3} ({4})", &ends));
        }
    }
    (out, false)
}

/// What the analysis lines, the forecast and the anomalies of a chart say, a sentence each.
fn analysis(v: &Value, ds: &Dataset, kind: &str, l: &str, ctx: &Ctx<'_>) -> Vec<String> {
    let number = |x: f64, fmt: Option<&crate::fmt::ColFmt>| crate::fmt::fmt_val(x, fmt, &ctx.loc, false);
    let of_kind = |kind: &str| {
        Some(match kind {
            "average" => "Average line of {0}: {1}",
            "min" => "Minimum line of {0}: {1}",
            "max" => "Maximum line of {0}: {1}",
            "median" => "Median line of {0}: {1}",
            _ => return None,
        })
    };
    let f = crate::data::vis_format(v, kind, ctx);
    let said = crate::charts::analysed(ds, &f, kind, ctx)
        .into_iter()
        .filter_map(|a| {
            Some(match a {
                Analysed::Constant { across: true, value } => {
                    fill(l, "Constant line on the X axis: {0}", &[&number(value, None)])
                }
                Analysed::Constant { value, .. } => fill(l, "Constant line: {0}", &[&number(value, None)]),
                Analysed::Line {
                    kind,
                    percentile,
                    of,
                    value,
                    fmt,
                } if kind == "percentile" => {
                    let args = [
                        &number(percentile, None),
                        &clip(&of, MAX_NAME),
                        &number(value, Some(&fmt)),
                    ];
                    fill(l, "Percentile {0} of {1}: {2}", &args.map(String::as_str))
                }
                Analysed::Line {
                    kind, of, value, fmt, ..
                } => fill(
                    l,
                    of_kind(&kind)?,
                    &[&clip(&of, MAX_NAME), &number(value, Some(&fmt))],
                ),
                Analysed::Trend { of, from, to, fmt } => {
                    let (from, to) = (number(from, Some(&fmt)), number(to, Some(&fmt)));
                    fill(
                        l,
                        "Trend line of {0}: from {1} to {2}",
                        &[&clip(&of, MAX_NAME), &from, &to],
                    )
                }
                Analysed::Forecast { of, date, step, fmt } => {
                    let at = match date {
                        true => {
                            let day = bicraft_locale::calendar::iso_of_serial(step.x)?;
                            crate::fmt::fmt_date(&day, &ctx.loc)?
                        }
                        false => number(step.x, None),
                    };
                    let value = |x: f64| number(x, Some(&fmt));
                    let args = [
                        clip(&of, MAX_NAME),
                        value(step.value),
                        at,
                        value(step.low),
                        value(step.high),
                    ];
                    let args: Vec<&str> = args.iter().map(String::as_str).collect();
                    fill(l, "Forecast of {0}: {1} at {2}, between {3} and {4}", &args)
                }
                Analysed::Anomalies { of, count: n } => fill(
                    l,
                    "Anomalies found in {0}: {1}",
                    &[&clip(&of, MAX_NAME), &count(n, ctx)],
                ),
            })
        });
    said.collect()
}

/// How many tasks a Gantt chart has, from the first start to the last end.
fn tasks(ds: &Dataset, l: &str, ctx: &Ctx<'_>) -> Vec<String> {
    let roles = crate::gantt::Roles::of(&ds.cols);
    let mut out = Vec::new();
    let mut ends: [Option<(f64, String)>; 2] = [None, None];
    for (r, row) in ds.rows.iter().enumerate() {
        for c in [roles.start, roles.end].into_iter().flatten() {
            let x = row.get(c).unwrap_or(&Value::Null);
            let Some(t) = crate::gantt::serial(x) else {
                continue;
            };
            for (k, end) in ends.iter_mut().enumerate() {
                if end
                    .as_ref()
                    .is_none_or(|(at, _)| if k == 0 { t < *at } else { t > *at })
                {
                    *end = Some((t, crate::fmt::fmt_cell(x, ds.cf(r, c).as_ref(), &ctx.loc, false)));
                }
            }
        }
    }
    let total = ds.total_rows.unwrap_or(0).max(ds.rows.len());
    let whole = ds.offset == 0 && total == ds.rows.len() && !ds.over;
    if let ([Some((_, from)), Some((_, to))], true) = (&ends, whole) {
        out.push(fill(
            l,
            "{0} tasks, from {1} to {2}",
            &[&count(total, ctx), from, to],
        ));
    }
    out.extend(cut(ctx, ds.offset, ds.rows.len(), total, ds.over));
    out
}

/// What a table of values is of: the title, else the type.
fn table_of(title: &str, kind: Option<&'static str>, l: &str) -> String {
    let of = [title, kind.unwrap_or("")].into_iter().find(|t| !t.is_empty());
    of.map_or(String::new(), |t| fill(l, "Values of {0}", &[&clip(t, 300)]))
}

/// The rows of `ds`, a line for each category and series, as a line for each category: a column for each series, or for each
/// measure of each series. The columns, the rows (at most [`MAX_ROWS`]) and how many there are. `None`: no series, more
/// columns than a table gives, or two rows of one place.
fn by_series(ds: &Dataset, ctx: &Ctx<'_>) -> Option<(Vec<String>, Vec<Vec<String>>, usize)> {
    let all = 0..ds.cols.len();
    let col = |c: &usize| ds.cols.get(*c);
    let mut legends = all.clone().filter(|c| col(c).is_some_and(|c| c.rc == Rc::Leg));
    let legend = legends.next().filter(|_| legends.next().is_none())?;
    let heads: Vec<usize> = all
        .clone()
        .filter(|c| *c != legend && col(c).is_some_and(groups))
        .collect();
    let values: Vec<usize> = all.filter(|c| col(c).is_some_and(|x| !groups(x))).collect();
    if heads.is_empty() || values.is_empty() {
        return None;
    }
    // (each value told apart as itself, not as it is written)
    let id = |row: &[Value], c: &usize| row.get(*c).unwrap_or(&Value::Null).to_string();
    let (mut series, mut names) = (HashMap::new(), Vec::new());
    let (mut lines, mut first) = (HashMap::new(), Vec::new());
    let mut places = HashMap::new();
    let texts = |r: usize| cells(ds, ctx, r, 1).pop().unwrap_or_default();
    let blank = |t: String| if t.trim().is_empty() { ctx.blank() } else { t };
    for (r, row) in ds.rows.iter().enumerate() {
        let s = *series.entry(id(row, &legend)).or_insert_with(|| {
            names.push(r);
            names.len() - 1
        });
        if heads.len() + names.len() * values.len() > MAX_COLUMNS {
            return None;
        }
        let key: Vec<String> = heads.iter().map(|c| id(row, c)).collect();
        let line = *lines.entry(key).or_insert_with(|| {
            first.push(r);
            first.len() - 1
        });
        if places.insert((line, s), r).is_some() {
            return None;
        }
    }
    let name = |c: &usize| col(c).map(|c| c.name.clone()).unwrap_or_default();
    let mut columns: Vec<String> = heads.iter().map(name).collect();
    for r in &names {
        let s = blank(texts(*r).get(legend).cloned().unwrap_or_default());
        match values.as_slice() {
            [_] => columns.push(s),
            many => columns.extend(many.iter().map(|c| format!("{s}, {}", name(c)))),
        }
    }
    let rows = first.iter().take(MAX_ROWS).enumerate().map(|(line, r)| {
        let head = texts(*r);
        let of = |t: &[String], c: &usize| t.get(*c).cloned().unwrap_or_default();
        let mut out: Vec<String> = heads.iter().map(|c| of(&head, c)).collect();
        for s in 0..names.len() {
            let t = places.get(&(line, s)).map(|r| texts(*r)).unwrap_or_default();
            out.extend(values.iter().map(|c| of(&t, c)));
        }
        out
    });
    Some((columns, rows.collect(), first.len()))
}

fn table(ds: &Dataset, title: &str, kind: Option<&'static str>, l: &str, ctx: &Ctx<'_>) -> Values {
    let wide = by_series(ds, ctx);
    let total = ds
        .total_rows
        .unwrap_or(0)
        .max(ds.offset.saturating_add(ds.rows.len()));
    if let Some((columns, rows, lines)) = wide {
        // which rows of the result are read, then which of their lines are given
        let held = cut(ctx, ds.offset, ds.rows.len(), total, ds.over);
        let given = cut(ctx, 0, rows.len(), lines, false);
        let summary = [Some(table_of(title, kind, l)), held.or(given)];
        return Values {
            summary: sentences(l, &summary.into_iter().flatten().collect::<Vec<_>>()),
            named_rows: ds.cols.iter().filter(|c| groups(c)).count() == 2,
            columns,
            rows,
        };
    }
    let mut rows = cells(ds, ctx, 0, MAX_ROWS);
    for r in &mut rows {
        r.truncate(MAX_COLUMNS);
    }
    let mut summary = table_of(title, kind, l);
    if let Some(c) = cut(ctx, ds.offset, rows.len(), total, ds.over) {
        summary = sentences(l, &[summary, c]);
    }
    Values {
        summary,
        columns: ds.cols.iter().take(MAX_COLUMNS).map(|c| c.name.clone()).collect(),
        named_rows: ds.cols.first().is_some_and(groups) && ds.cols.get(1).is_some_and(|c| !groups(c)),
        rows,
    }
}
