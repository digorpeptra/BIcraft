//! What a scatter chart draws of its points (G1403): its Drawing setting (one by one, a heat map, or the one
//! that suits their number), how many Power BI shows of them, and the heat map or the sample made from every
//! row of the result (`bicraft_render::crowd`), as `data.scatter`. The setting of Power BI's own scatter chart
//! is kept in an annotation of BIcraft's, which Power BI leaves alone; the reader's choice in this view comes
//! before it.
//!
//! Role: evaluate visual row

use bicraft_render::crowd::{self, Asked, Drawing, Found, Part};
use bicraft_render::lines::Rows;

use super::*;

/// The annotation of Power BI's scatter chart that holds the Drawing setting.
const ANNOTATION: &str = "BIcraft_ScatterDrawing";
/// The key under which the data report's visual carries the reader's choice. Never saved: only the derived
/// reports have it.
pub(crate) const READER: &str = "bicraft.scatter";
/// Most points labelled by their rank.
const LABELS: usize = bicraft_render::chart_pack::scatter::MAX_LABELS;
/// What a title, the axes and the margins take of a visual, before it is drawn.
const AROUND: [f64; 2] = [60.0, 70.0];

pub(crate) fn is_classic(v: &Visual) -> bool {
    let t = v.visual_type.as_deref();
    t.is_some_and(|t| t.eq_ignore_ascii_case("scatterChart"))
}

/// Whether `v` is Power BI's scatter chart or BIcraft's Scatter+.
pub(crate) fn is_scatter(v: &Visual) -> bool {
    is_classic(v) || pack(v).is_some()
}

fn pack(v: &Visual) -> Option<&'static crate::chart_pack::Def> {
    crate::chart_pack::find(v.visual_type.as_deref()?).filter(|d| d.kind == "scatter")
}

/// The Drawing setting `v` is saved with.
pub(crate) fn saved(v: &Visual) -> Drawing {
    let of = match pack(v) {
        Some(d) => crate::chart_pack::options(d, v)
            .get("density")
            .and_then(Value::as_str)
            .and_then(Drawing::of),
        None => crate::turn::annotation(&v.extra, ANNOTATION).and_then(Drawing::of),
    };
    of.unwrap_or_default()
}

/// Keeps the Drawing setting of Power BI's scatter chart `v`.
pub(crate) fn save(v: &mut Visual, to: Drawing) {
    crate::turn::drop_annotation(&mut v.extra, ANNOTATION, true);
    if to != Drawing::Auto {
        crate::turn::add_annotation(&mut v.extra, ANNOTATION, to.as_str());
    }
}

/// The Drawing setting given to `visual.format` (`drawing`: `auto`, `points`, `heat`, null for `auto`), saved in
/// the visual its params `p` name.
pub(crate) fn set_drawing(s: &mut Session, p: &Value, to: &Value) -> Result<(), String> {
    let to = match to {
        Value::Null => Drawing::Auto,
        t => t
            .as_str()
            .and_then(Drawing::of)
            .ok_or("`drawing` must be \"auto\", \"points\" or \"heat\"")?,
    };
    let legacy = crate::convert::source_is_legacy(s);
    let key = crate::params::str_param(p, "visual")?;
    let (_, r) = crate::report::parts(s)?;
    let i = crate::report::page_index(r, crate::params::str_param(p, "page")?)?;
    let page = crate::report::page_at_mut(r, i)?;
    let j = crate::report::visual_index(page, key)?;
    let v = page
        .visuals
        .get_mut(j)
        .ok_or("internal: visual index out of range")?;
    if !is_scatter(v) {
        return Err(format!(
            "`drawing` is a scatter chart's: visual `{}` is not one",
            v.name
        ));
    }
    if saved(v) == to {
        return Ok(());
    }
    if pack(v).is_some() {
        let mode = match to {
            Drawing::Auto => "auto",
            Drawing::Points => "off",
            Drawing::Heat => "on",
        };
        let one = json!({"object": "density", "property": "mode", "value": mode});
        let (page, visual) = (page.name.clone(), v.name.clone());
        let p = json!({"page": page, "visual": visual, "objects": [one]});
        return crate::visual_props::visual_format(s, &p).map(|_| ());
    }
    if legacy {
        return Err(
            "the report is a legacy layout (Report/Layout), which has no place for this setting: \
                    convert it first (file.save_as with report_format: pbir)"
                .into(),
        );
    }
    save(v, to);
    s.report_dirty = true;
    Ok(())
}

/// How the points of `v` are drawn: the reader's choice, else its setting.
pub(crate) fn drawing(v: &Visual) -> Drawing {
    let reader = v.visual_extra.get(READER).and_then(Value::as_str);
    reader.and_then(Drawing::of).unwrap_or_else(|| saved(v))
}

/// How many points Power BI shows of its scatter chart `v`: its General card's number of data points (the
/// public theme schema's `general.dataVolume`, "Adjust the data point limit for this chart"), else its usual
/// one. The one a theme sets is written in the chart evaluated ([`with_theme`]).
pub(crate) fn volume(v: &Visual) -> usize {
    match set_volume(v) {
        Some(n) if n >= 1.0 => (n as usize).min(crowd::MANY),
        _ => crowd::USUAL,
    }
}

/// The number of data points the scatter chart `v` has of its own.
fn set_volume(v: &Visual) -> Option<f64> {
    v.visual_extra
        .get("objects")
        .and_then(|o| o.get("general"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find_map(|e| e.pointer("/properties/dataVolume/expr/Literal/Value")?.as_str())
        .and_then(|t| t.trim_end_matches(['L', 'D']).parse::<f64>().ok())
}

/// The number of data points that `theme` sets for Power BI's scatter chart `v`, which has none of its own.
pub(crate) fn theme_volume(v: &Visual, theme: Option<&crate::theme::Theme>) -> Option<u32> {
    if !is_classic(v) || set_volume(v).is_some() {
        return None;
    }
    let said = crate::theme::visual_sources(v, theme, "general");
    let n = said.into_iter().rev().find_map(|(entry, from_theme)| {
        crate::theme::entry_value(entry, "dataVolume", from_theme, theme)?.as_f64()
    })?;
    (n >= 1.0).then_some((n as usize).min(crowd::MANY) as u32)
}

/// The scatter chart `v` with the number of data points its theme sets, as if it were its own: what evaluates a
/// chart has no theme at hand. `None`: the chart as it is.
pub(super) fn with_theme(v: &Visual, theme: Option<&crate::theme::Theme>) -> Option<Visual> {
    let n = theme_volume(v, theme)?;
    let mut v = v.clone();
    let objects = v.visual_extra.entry("objects").or_insert_with(|| json!({}));
    let general = objects
        .as_object_mut()?
        .entry("general")
        .or_insert_with(|| json!([]));
    let set = json!({"properties": {"dataVolume": {"expr": {"Literal": {"Value": format!("{n}L")}}}}});
    general.as_array_mut()?.push(set);
    Some(v)
}

/// Chooses what scatter chart `v` draws among the rows `part` of its result, all of them, once the values that are
/// worked out after the evaluation ("Show value as", visual calculations) are there, and writes it in `d`. The rows a click asks for are left as
/// [`finish_data`] leaves them.
pub(super) fn chosen_later(
    st: &mut State,
    v: &Visual,
    part: &mut every::Part,
    d: &mut Value,
) -> Result<(), String> {
    let (Some(a), Some(o)) = (asked(v), d.as_object_mut()) else {
        return Ok(());
    };
    let whole = o.get("total_rows").and_then(Value::as_u64) == u64::try_from(part.rows.count()).ok();
    let want = st.scatter_want.take();
    if !whole {
        return Ok(());
    }
    let all = || (0..part.rows.count()).collect::<Vec<_>>();
    let (rows, told) = match &want {
        Some(Want::Part(p)) => (p.rows(&a, &part.rows)?, Value::Null),
        Some(_) => (all(), Value::Null),
        None => drawn(v, &a, &part.rows).map_or_else(|| (all(), Value::Null), |f| (f.rows, f.told)),
    };
    for key in every::DRESSED {
        o.remove(key);
    }
    let (first, dressed) = part.window(&rows);
    o.insert("rows".into(), first);
    dressed.put(o);
    o.insert("truncated".into(), json!(false));
    if told.is_object() {
        o.insert(crowd::KEY.into(), told);
    }
    if matches!(want, Some(Want::Every)) {
        let none = columns::ColumnRows::of_rows(Vec::new(), 0, 0);
        st.scatter_rows = none.map(|none| std::mem::replace(&mut part.rows, none));
    }
    Ok(())
}

/// What `v` asks for its points; `None` for a visual that is no scatter chart nor a map of places.
pub(crate) fn asked(v: &Visual) -> Option<Asked> {
    let own = pack(v);
    // (a map's bubbles at the places two measures give: Power BI samples them as a scatter chart's)
    let map = v
        .visual_type
        .as_deref()
        .is_some_and(|t| ["map", "azureMap"].iter().any(|m| m.eq_ignore_ascii_case(t)));
    if own.is_none() && !is_classic(v) && !map {
        return None;
    }
    let at = |role: &str| v.fields.iter().position(|b| b.role.eq_ignore_ascii_case(role));
    // (the points of a path are joined: none is left out)
    if own.is_none() && at("PathID").is_some() {
        return None;
    }
    let options = own.map(|d| crate::chart_pack::options(d, v));
    let number = |k: &str, lo: f64, hi: f64, or: f64| {
        let n = options.as_ref().and_then(|o| o.get(k)).and_then(Value::as_f64);
        n.filter(|n| n.is_finite()).map_or(or, |n| n.clamp(lo, hi))
    };
    let many = crowd::MANY as f64;
    let threshold = number("densityThreshold", 100.0, many, many) as usize;
    let side = |all: f64, around: f64| ((all - around) / 10.0).round() * 10.0;
    Some(Asked {
        drawing: drawing(v),
        many: match (&own, map) {
            (Some(_), _) => threshold,
            // (a map has no heat map of its own)
            (None, true) => usize::MAX,
            (None, false) => crowd::MANY,
        },
        shown: if own.is_some() { threshold } else { volume(v) },
        x: at("x")?,
        y: at("y")?,
        size: at("size"),
        legend: at(if own.is_some() { "legend" } else { "series" }),
        color: at("cellColors").filter(|_| own.is_some()),
        room: [
            side(v.position.width, AROUND[0]),
            side(v.position.height, AROUND[1]),
        ],
        radius: number("hexSize", 4.0, 40.0, crowd::RADIUS),
        log: ["xLog", "yLog"].map(|k| options.as_ref().and_then(|o| o.get(k)) == Some(&Value::Bool(true))),
        top: if own.is_some() { LABELS } else { 0 },
        part: at("Rows").filter(|_| own.is_none()),
        cuts_itself: own.is_some(),
    })
}

/// What the data of `v` depends on beside its fields and filters: what it asks for its points.
pub(super) fn key(v: &Visual) -> String {
    asked(v).map(|a| format!("{a:?}")).unwrap_or_default()
}

/// The rows `v` draws of all of its own (`rows`), and what its data says of them.
pub(super) fn drawn(v: &Visual, a: &Asked, rows: &dyn Rows) -> Option<Found> {
    let mut found = crowd::of_rows(a, rows)?;
    if let Some(d) = pack(v).filter(|_| found.told.is_object()) {
        let options = Value::Object(crate::chart_pack::options(d, v));
        let at = |role: &str| {
            let of = |(_, b): &(usize, &bicraft_report::FieldBinding)| b.role.eq_ignore_ascii_case(role);
            let l: Vec<usize> = v.fields.iter().enumerate().filter(of).map(|(i, _)| i).collect();
            l
        };
        let limits = [at("xThresholds"), at("yThresholds")];
        found.told["figures"] =
            bicraft_render::chart_pack::scatter::figures_of(&options, a, rows, [&limits[0], &limits[1]]);
    }
    Some(found)
}

/// Asks [`finish_data`] for some of the rows of a scatter chart instead of what it draws.
#[derive(Debug)]
pub(super) enum Want {
    /// Those a click on a part of the drawing stands for.
    Part(Part),
    /// Every point: the highlighted ones are counted among them.
    Every,
    /// Those from one value to another: a bin of a histogram (`preview_of_all.rs`).
    Between([f64; 2]),
}

/// The data of visual `v` of page `page` of `report` with the rows that a part of its drawing stands for, which a
/// click names `part` (a cell or a zone of a scatter chart, a bin of a histogram), after that name; `None`: it names none.
pub(crate) fn part_rows(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    part: &Value,
) -> Option<(Value, Value)> {
    let (want, named) = match bicraft_render::whole::part(part) {
        Some(ends) => (Want::Between(ends), json!({"values": ends})),
        None => {
            let part = Part::of(part)?;
            let named = part.to_json();
            (Want::Part(part), named)
        }
    };
    Some((named, rows_of(s, report, page, v, want).0))
}

/// Visual `v` of page `page` of `report`, and every row of its result.
pub(super) fn every_row(
    s: &Session,
    report: &Report,
    (page, v): (&str, &str),
) -> Result<(Visual, columns::ColumnRows), String> {
    let p = report.pages.iter().find(|p| p.name == page);
    let p = p.ok_or("the page is gone")?;
    let v = p.visuals.iter().find(|x| x.name == v);
    let v = v.ok_or("the visual is gone")?;
    let (d, rows) = rows_of(s, report, p, v, Want::Every);
    let why = d.get("reason").and_then(Value::as_str);
    let rows = rows.ok_or_else(|| why.unwrap_or("its rows are not kept").to_string())?;
    // (as its fields are at the level it is drilled to, which its rows follow)
    Ok((as_evaluated(s, v).unwrap_or_else(|| v.clone()), rows))
}

fn rows_of(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    want: Want,
) -> (Value, Option<columns::ColumnRows>) {
    let now = filters::clock(s);
    let defaults = crate::SnapshotLimits::default();
    let limits = PreviewLimits {
        rows_per_visual: crate::visual_rows::whole_rows(),
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: defaults.data_table_rows,
        budget: Duration::from_millis(defaults.data_budget_ms),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, page, v, now);
    let drilled = as_evaluated(s, v);
    let v = drilled.as_ref().unwrap_or(v);
    let mut rows = None;
    let made = catch_unwind(AssertUnwindSafe(|| {
        let mut st = s.preview.acquire(s);
        st.scatter_want = Some(want);
        let d = compute_values(s, &mut st, v, &applied, &limits);
        st.scatter_want = None;
        rows = st.scatter_rows.take();
        d
    }));
    (
        made.unwrap_or_else(|_| status("error", crate::refusal::FAULT_IN_VIEW)),
        rows,
    )
}

/// The visuals among `targets` whose data `data` gives some of their rows only: scatter charts of many points, and
/// those told of every row (`preview_of_all.rs`).
pub(crate) fn of_many(
    data: &HashMap<(String, String), Value>,
    targets: &[(String, String)],
) -> Vec<(String, String)> {
    let some = |k: &&(String, String)| {
        let d = data.get(*k);
        let mode = d.and_then(|d| d.pointer("/scatter/mode")?.as_str());
        matches!(mode, Some("heat" | "sample")) || d.is_some_and(of_all::is_told)
    };
    targets.iter().filter(some).cloned().collect()
}

/// Lights in `data`, the data of scatter chart `v` of page `page`, the points that a selection in another visual
/// keeps: those that `lit`, the report of the highlighted part, gives a value. The cells say how many of theirs
/// they are; what could not be computed is said, as of any highlight.
pub(crate) fn light(
    s: &Session,
    (report, lit): (&Report, &Report),
    (page, v): (&str, &str),
    data: &mut Value,
) {
    let made = lighted(s, (report, lit), (page, v), data);
    let Some(o) = data.as_object_mut() else { return };
    match made {
        Ok((rows, cells)) => {
            o.insert("highlights".into(), Value::Array(rows));
            if let Some(c) = o.get_mut(crowd::KEY).filter(|c| c.get("cells").is_some()) {
                c["lit"] = json!(cells);
            }
        }
        Err(why) => {
            said::put(o, Lacks::Highlight, &why);
            o.insert("highlights_reason".into(), json!(why));
        }
    }
}

/// Visual `v` of page `page` of `report`.
fn find<'a>(report: &'a Report, page: &str, v: &str) -> Option<&'a Visual> {
    let p = report.pages.iter().find(|p| p.name == page)?;
    p.visuals.iter().find(|x| x.name == v)
}

/// The highlighted part of each row of `data`, and how many points of each cell are lit.
fn lighted(
    s: &Session,
    (report, lit): (&Report, &Report),
    (page, v): (&str, &str),
    data: &Value,
) -> Result<(Vec<Value>, Vec<usize>), String> {
    if let Some(v) = find(lit, page, v).filter(|v| asked(v).is_none() && places::kind(v).is_some()) {
        let (v, some) = every_row(s, lit, (page, &v.name))?;
        let given = data.get("rows").and_then(Value::as_array);
        return Ok((
            places::lit(&v, given.map_or(&[], Vec::as_slice), &some),
            Vec::new(),
        ));
    }
    let (v, every) = every_row(s, report, (page, v))?;
    let (_, some) = every_row(s, lit, (page, &v.name))?;
    let a = asked(&v).ok_or("the visual has no points")?;
    // (a point is its groups; one that the selection leaves without a value is not lit)
    let groups: Vec<usize> = (0..v.fields.len())
        .filter(|i| matches!(v.fields.get(*i).map(|b| &b.field), Some(FieldRef::Column { .. })))
        .filter(|i| ![a.x, a.y].contains(i))
        .collect();
    let name =
        |value: &dyn Fn(usize) -> Value| groups.iter().map(|c| value(*c).to_string()).collect::<Vec<_>>();
    let on: HashMap<Vec<String>, usize> = (0..some.count())
        .filter(|r| !some.value(*r, a.y).is_null())
        .map(|r| (name(&|c| some.value(r, c)), r))
        .collect();
    let told = data.get(crowd::KEY).unwrap_or(&Value::Null);
    let lit = Part::lit(
        &a,
        &every,
        &|r| on.contains_key(&name(&|c| every.value(r, c))),
        told,
    );
    let rows = data.get("rows").and_then(Value::as_array).into_iter().flatten();
    let rows = rows.map(|r| {
        let hit = on.get(&name(&|c| r.get(c).cloned().unwrap_or(Value::Null)));
        let cell = |c: usize| match hit {
            Some(r) if !groups.contains(&c) => some.value(*r, c),
            _ => Value::Null,
        };
        (0..v.fields.len()).map(cell).collect()
    });
    Ok((rows.collect(), lit))
}
