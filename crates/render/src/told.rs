//! What a visual shows, told to a reader that does not see it: the alternative text of a chart its
//! author wrote none for (its title, its type, and the highest and lowest of its values, or its
//! only values), its values as a table, and what is selected in a slicer. The PDF's structure tree
//! says them (`pdf.rs`, docs/dev/render.md "PDF and printing"). They are written in the document's language, or in
//! English where the catalogue (`visual_words.rs`) lacks it; for a server's reader, in theirs.
//! Role: describe visual text accessibility

use serde_json::Value;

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
    type_word(kind).is_some() && !matches!(kind, "image" | "decomp" | "keyInf" | "gantt")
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
    if (charted(kind) || own)
        && sk(get(v, "data"), "status") == "ok"
        && !arr(get(get(v, "data"), "rows")).is_empty()
    {
        let ds = dataset(v, ctx);
        if !ds.cols.is_empty() {
            let (values, listed) = figures(&ds, kind, l, ctx);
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

fn table(ds: &Dataset, title: &str, kind: Option<&'static str>, l: &str, ctx: &Ctx<'_>) -> Values {
    let mut rows = cells(ds, ctx, 0, MAX_ROWS);
    for r in &mut rows {
        r.truncate(MAX_COLUMNS);
    }
    let of = [title, kind.unwrap_or("")].into_iter().find(|t| !t.is_empty());
    let mut summary = of.map_or(String::new(), |t| fill(l, "Values of {0}", &[&clip(t, 300)]));
    let total = ds
        .total_rows
        .unwrap_or(0)
        .max(ds.offset.saturating_add(ds.rows.len()));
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
