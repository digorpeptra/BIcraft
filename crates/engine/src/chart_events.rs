//! `visual.set_events`, `visual.add_event`, `visual.edit_event` and `visual.remove_event`: what happened that day, over the curve of a BIcraft
//! Line / Area+ (docs/formats/chart-pack.md "Events", G1241).
//!
//! Role: write visual measure
//!
//! The visual reads its events from one text measure (its role `events`), as Power BI gives a visual one
//! query: joined to the values, a table of events would repeat them. The measure is written here from the
//! columns of the table, so the filters of the report and the roles of the model apply to the events as
//! to any table. On an axis of dates it gives them all at the first date shown, each with its own date;
//! on another axis (months, years) each value gives those of its days.
//!
//! An event added from the chart is a row of a table entered as data: the one the visual's events come
//! from, else one made on the first use, its columns named in the model's language. One is corrected or
//! taken away there too, from its mark.

use bicraft_dax::TokenKind;
use bicraft_model::NameCase;
use bicraft_model::{Annotation, DataType, Measure, SemanticModel, Table};
use bicraft_report::FieldRef;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply, check_measure_name_free, dax_measure, new_guid, table_at, table_index};
use crate::params::{allow, opt_str, str_param};

/// The visual's role the measure goes in.
const ROLE: &str = "events";
/// The annotation of the measures written here.
const MARK: &str = "BIcraft_Events";
/// The columns of an event: (parameter, column of the table made here).
const PARTS: [(&str, &str); 6] = [
    ("title", "Title"),
    ("date", "Date"),
    ("end", "End"),
    ("kind", "Kind"),
    ("detail", "Detail"),
    ("link", "Link"),
];
/// The name of a part's column, of the table or of the measure (`en`) in the language of the model.
fn named(s: &Session, en: &'static str) -> String {
    let culture = s.model.as_ref().and_then(|m| m.culture.as_deref());
    bicraft_render::visual_words::word(culture.unwrap_or("en-US"), en).to_string()
}

/// Longest text of an event.
const MAX_TEXT: usize = 1000;

fn table_dax(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

fn column_dax(table: &str, column: &str) -> String {
    format!("{}{}", table_dax(table), dax_measure(column))
}

/// The visual, as the commands name it, with the fields its axis and its events have.
struct Target {
    page: String,
    visual: String,
    axis: Option<FieldRef>,
    events: Option<FieldRef>,
}

fn target(s: &Session, p: &Value) -> Result<Target, String> {
    let r = crate::report::report_ref(s)?;
    let page = r
        .pages
        .get(crate::report::page_index(r, str_param(p, "page")?)?)
        .ok_or("internal: page index out of range")?;
    let v = page
        .visuals
        .get(crate::report::visual_index(page, str_param(p, "visual")?)?)
        .ok_or("internal: visual index out of range")?;
    let guid = crate::chart_pack::linearea::DEF.guid;
    if !v
        .visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case(guid))
    {
        return Err(format!(
            "`{}` is not a BIcraft Line / Area+: only this visual shows events (its lines can replace a line, area or column chart: visual.set_type)",
            v.name
        ));
    }
    let field = |role: &str| {
        let b = v.fields.iter().find(|b| b.role.eq_ignore_ascii_case(role));
        b.map(|b| b.field.clone())
    };
    Ok(Target {
        page: page.name.clone(),
        visual: v.name.clone(),
        axis: field("axis"),
        events: field(ROLE),
    })
}

/// The column of `t` a parameter names, else the one with the usual name.
fn column<'a>(t: &'a Table, p: &Value, key: &str, usual: &'static str) -> Result<Option<&'a str>, String> {
    let named = |n: &str| {
        t.columns
            .iter()
            .find(|c| !c.is_row_number() && c.name.same_name(n))
    };
    match opt_str(p, key)? {
        Some(n) => {
            // `Column`, or `Table[Column]`
            let n = match n.trim().strip_suffix(']').and_then(|x| x.split_once('[')) {
                Some((_, c)) => c.replace("]]", "]"),
                None => n.trim().to_string(),
            };
            let c = named(&n).ok_or_else(|| format!("`{key}`: table `{}` has no column `{n}`", t.name))?;
            Ok(Some(c.name.as_str()))
        }
        None => {
            // the usual name in English, else in one of the languages the table could be made in
            let languages = bicraft_render::visual_words::languages();
            let words = languages.map(|(l, _)| bicraft_render::visual_words::word(l, usual));
            let found = std::iter::once(usual).chain(words).find_map(named);
            Ok(found.map(|c| c.name.as_str()))
        }
    }
}

/// The table and the column of a level of a hierarchy; of a date's own hierarchy, the date itself.
fn level_of(m: &SemanticModel, f: &FieldRef) -> Option<(String, String)> {
    let FieldRef::Other { raw } = f else { return None };
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let entity = |v: &Value| text(v.pointer("/Expression/SourceRef")?, "Entity");
    let level = raw.get("HierarchyLevel")?;
    let of = level.pointer("/Expression/Hierarchy")?;
    if let Some(date) = of.pointer("/Expression/PropertyVariationSource") {
        return Some((entity(date)?, text(date, "Property")?));
    }
    let table = entity(of)?;
    let column = crate::hierarchy::level_column(m, &table, &text(of, "Hierarchy")?, &text(level, "Level")?)?;
    Some((table, column))
}

/// The days of the axis: its own column when it holds dates; else `calendar`, else the one date column
/// of its table (the key first). `true`: the axis itself is of dates.
fn calendar(m: &SemanticModel, axis: Option<&FieldRef>, p: &Value) -> Result<(String, String, bool), String> {
    let given = match opt_str(p, "calendar")? {
        Some(text) => {
            let r = crate::refs::resolve_field(Some(m), text).map_err(|e| format!("`calendar`: {e}"))?;
            let FieldRef::Column { table, column } = r.field else {
                return Err(format!("`calendar`: `{text}` is not a column"));
            };
            Some((table, column))
        }
        None => None,
    };
    let level = axis.and_then(|f| level_of(m, f));
    let axis = match axis {
        Some(FieldRef::Column { table, column }) => Some((table, column)),
        _ => level.as_ref().map(|(t, c)| (t, c)),
    };
    let of = |table: &str| m.tables.iter().find(|t| t.name.same_name(table));
    let dated = |table: &str, column: &str| {
        of(table)
            .and_then(|t| t.column(column))
            .is_some_and(|c| c.data_type == DataType::DateTime)
    };
    if let Some((t, c)) = axis.filter(|(t, c)| dated(t, c)) {
        return Ok((t.clone(), c.clone(), true));
    }
    if let Some((t, c)) = given {
        return if dated(&t, &c) {
            Ok((t, c, false))
        } else {
            Err(format!("`calendar`: `{t}[{c}]` does not hold dates"))
        };
    }
    let Some((table, _)) = axis else {
        return Err("the visual has no column on its axis: put dates there, or give `calendar`, the column of the days (Date[Date])".into());
    };
    let mut dates = of(table).into_iter().flat_map(|t| &t.columns);
    let dates: Vec<_> = dates
        .by_ref()
        .filter(|c| !c.is_row_number() && c.data_type == DataType::DateTime)
        .collect();
    let key = dates.iter().find(|c| c.extra.get("isKey") == Some(&json!(true)));
    match (key, dates.as_slice()) {
        (Some(c), _) => Ok((table.clone(), c.name.clone(), false)),
        (None, [c]) => Ok((table.clone(), c.name.clone(), false)),
        _ => Err(format!(
            "the axis holds no dates and table `{table}` has {} date columns: give `calendar`, the column of the days (Date[Date])",
            dates.len()
        )),
    }
}

/// The measure's DAX: `columns` in the order of [`PARTS`], `days` the calendar column, `dated` whether
/// the axis is that column.
fn expression(table: &str, columns: &[Option<&str>], days: (&str, &str), dated: bool) -> String {
    let mut selected = String::new();
    for ((part, _), c) in PARTS.iter().zip(columns) {
        if let Some(c) = c {
            selected.push_str(&format!(",\n        \"@{part}\", {}", column_dax(table, c)));
        }
    }
    let text = |part: &str| {
        let mut e = format!("[@{part}] & \"\"");
        for c in [9, 10, 13] {
            e = format!("SUBSTITUTE({e}, UNICHAR({c}), \" \")");
        }
        e
    };
    let when = |part: &str| {
        format!(
            "IF(NOT ISBLANK([@{part}]), FORMAT([@{part}], \"yyyy-mm-dd\", \"en-US\") & \"T\" & FORMAT(HOUR([@{part}]), \"00\") & \":\" & FORMAT(MINUTE([@{part}]), \"00\"))"
        )
    };
    let fields: Vec<String> = PARTS
        .iter()
        .zip(columns)
        .map(|((part, _), c)| match (*part, c) {
            (_, None) => "\"\"".to_string(),
            ("date" | "end", Some(_)) => when(part),
            _ => text(part),
        })
        .collect();
    let record = fields.join("\n            & UNICHAR(9) & ");
    let day = column_dax(days.0, days.1);
    let of = table_dax(days.0);
    let head = format!(
        "VAR __Events =\n    SELECTCOLUMNS(\n        CALCULATETABLE({}, ALLSELECTED({of})){selected}\n    )",
        table_dax(table)
    );
    let list = |filter: &str| {
        format!(
            "CONCATENATEX(\n        FILTER(__Events, NOT ISBLANK([@date]){filter}),\n        {record},\n        UNICHAR(10),\n        [@date], ASC\n    )"
        )
    };
    if dated {
        return format!(
            "{head}\nRETURN\n    IF(MIN({day}) = CALCULATE(MIN({day}), ALLSELECTED({of})), {})",
            list("")
        );
    }
    let last = match columns.get(2) {
        Some(Some(_)) => "MAX([@date], [@end])",
        _ => "[@date]",
    };
    let filter = format!(" && NOT ISEMPTY(FILTER(__Days, {day} >= INT([@date]) && {day} <= {last}))");
    format!(
        "{head}\nVAR __Days = DISTINCT({day})\nRETURN\n    {}",
        list(&filter)
    )
}

/// `visual.set_events {page, visual, table, date?, title?, end?, kind?, detail?, link?, calendar?}`.
pub(crate) fn visual_set_events(s: &mut Session, p: &Value) -> Result<Value, String> {
    let mut keys = vec!["page", "visual", "table", "calendar"];
    keys.extend(PARTS.map(|(k, _)| k));
    allow(p, &keys)?;
    crate::parameters::atomic(s, |s| set_events(s, p))
}

fn set_events(s: &mut Session, p: &Value) -> Result<Value, String> {
    let at = target(s, p)?;
    let words = named(s, "Events by {0}");
    let m = crate::commands::model(s)?;
    let t = m
        .tables
        .get(table_index(m, str_param(p, "table")?)?)
        .ok_or("internal: table index out of range")?;
    let mut columns = Vec::with_capacity(PARTS.len());
    for (key, usual) in PARTS {
        columns.push(column(t, p, key, usual)?);
    }
    for (i, (key, _)) in PARTS.iter().enumerate() {
        let c = columns.get(i).copied().flatten();
        let dated = c
            .and_then(|c| t.column(c))
            .is_some_and(|c| c.data_type == DataType::DateTime);
        match (*key, c) {
            ("title" | "date", None) => {
                return Err(format!(
                    "give `{key}`, the column of table `{}` that holds {}",
                    t.name,
                    if *key == "date" {
                        "the events' dates"
                    } else {
                        "their titles"
                    }
                ));
            }
            ("date" | "end", Some(c)) if !dated => {
                return Err(format!("`{key}`: `{}[{c}]` does not hold dates", t.name));
            }
            _ => {}
        }
    }
    let (day_table, day, dated) = calendar(m, at.axis.as_ref(), p)?;
    if day_table.eq_ignore_ascii_case(&t.name) {
        return Err(format!(
            "the axis is a column of `{}` itself: put a date of the values there",
            t.name
        ));
    }
    let table = t.name.clone();
    let dax = expression(&table, &columns, (&day_table, &day), dated);
    // the measure another visual of the same axis has serves this one
    let held = t
        .measures
        .iter()
        .find(|x| x.expression == dax && x.annotations.iter().any(|a| a.name == MARK))
        .map(|x| x.name.clone());
    let created = held.is_none();
    let mut out = json!({});
    let name = match held {
        Some(n) => n,
        None => {
            let base = words.replace("{0}", &day);
            let taken = |n: &str| {
                m.tables.iter().any(|t| {
                    t.measures.iter().any(|x| x.name.eq_ignore_ascii_case(n)) || t.column(n).is_some()
                })
            };
            let name = std::iter::once(base.clone())
                .chain((2..1000).map(|i| format!("{base} {i}")))
                .find(|n| !taken(n))
                .ok_or("every name for the events' measure is taken")?;
            out = apply(s, &json!({}), |m| {
                let ti = table_index(m, &table)?;
                check_measure_name_free(m, ti, &name, None)?;
                let mut edit = Edit::new(json!({}));
                edit.check(format!("measure {}", dax_measure(&name)), &dax, Some(&table));
                table_at(m, ti)?.measures.push(Measure {
                    name: name.clone(),
                    expression: dax.clone(),
                    description: Some(
                        "The events a BIcraft Line / Area+ shows over its curve, one to a line.".into(),
                    ),
                    lineage_tag: Some(new_guid()),
                    is_hidden: true,
                    annotations: vec![Annotation {
                        name: MARK.into(),
                        value: "1".into(),
                    }],
                    ..Default::default()
                });
                Ok(edit)
            })?;
            name
        }
    };
    // a report that holds a version of the visual without events takes this build's
    let builtin = crate::builtin_visuals::find(crate::chart_pack::linearea::DEF.guid)
        .ok_or("internal: the visual is not in the registry")?;
    let updated = crate::builtin_visuals::ensure(s, builtin)?;
    let place = json!({"page": at.page, "visual": at.visual, "role": ROLE});
    if at.events.is_some() {
        crate::slicer_sync::visual_unbind(s, &place)?;
    }
    let mut bind = place;
    bind["field"] = json!(format!("{}{}", table_dax(&table), dax_measure(&name)));
    crate::slicer_sync::visual_bind(s, &bind)?;
    let mut o = match out {
        Value::Object(o) => o,
        _ => Map::new(),
    };
    o.insert("page".into(), json!(at.page));
    o.insert("visual".into(), json!(at.visual));
    o.insert("table".into(), json!(table));
    o.insert("measure".into(), json!(name));
    o.insert("created_measure".into(), json!(created));
    o.insert("updated_visual".into(), json!(updated));
    Ok(Value::Object(o))
}

/// The columns a measure written here reads, by part: each after its `"@part"`.
fn columns_of(dax: &str) -> Vec<(&'static str, String)> {
    let tokens = bicraft_dax::tokenize(dax);
    let mut out: Vec<(&'static str, String)> = Vec::new();
    for w in tokens.windows(4) {
        if let [a, comma, _, c] = w
            && let (TokenKind::Str(name), TokenKind::Comma, TokenKind::Bracket(column)) =
                (&a.kind, &comma.kind, &c.kind)
            && let Some((part, _)) = PARTS.iter().find(|(p, _)| name.strip_prefix('@') == Some(p))
            && !out.iter().any(|(p, _)| p == part)
        {
            out.push((part, column.clone()));
        }
    }
    out
}

/// The table and the columns the events of a visual come from.
type Source = (String, Vec<(&'static str, String)>);

/// Where a new row goes: the table of the visual's events, else one that another visual's come from;
/// `None`: none is made yet.
fn source(m: &SemanticModel, events: Option<&FieldRef>) -> Result<Option<Source>, String> {
    let marked = |t: &Table, x: &Measure| {
        x.annotations
            .iter()
            .any(|a| a.name == MARK)
            .then(|| (t.name.clone(), columns_of(&x.expression)))
            .filter(|(_, c)| ["title", "date"].iter().all(|k| c.iter().any(|(p, _)| p == k)))
    };
    let own = match events {
        Some(FieldRef::Measure { measure, .. }) => {
            let all = m
                .tables
                .iter()
                .flat_map(|t| t.measures.iter().map(move |x| (t, x)));
            let found = all
                .into_iter()
                .find(|(_, x)| x.name.eq_ignore_ascii_case(measure))
                .and_then(|(t, x)| marked(t, x));
            Some(found.ok_or_else(|| {
                format!("the events of the visual come from the measure [{measure}], not from a table named by visual.set_events: add the event where that measure reads it")
            })?)
        }
        Some(_) => {
            return Err("the events of the visual come from a column: add the event to its table".into());
        }
        None => None,
    };
    if let Some((name, _)) = &own {
        let t = m.tables.iter().find(|t| &t.name == name);
        if !t.is_some_and(crate::get_data::is_entered_table) {
            return Err(format!(
                "the events of the visual come from table `{name}`, loaded from its source: add the event there, then refresh"
            ));
        }
        return Ok(own);
    }
    Ok(m.tables
        .iter()
        .filter(|t| crate::get_data::is_entered_table(t))
        .find_map(|t| t.measures.iter().find_map(|x| marked(t, x))))
}

/// A date given as `2025-03-10` or `2025-03-10T14:30`; whether it has a time.
fn date(p: &Value, key: &str) -> Result<Option<(String, bool)>, String> {
    let Some(text) = opt_str(p, key)?.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    let bad = || {
        format!(
            "`{key}`: `{}` is not a date like 2025-03-10",
            text.chars().take(40).collect::<String>()
        )
    };
    let ms = bicraft_render::spec::parse_iso(text).ok_or_else(bad)?;
    // (a day the calendar does not have comes back as another)
    let iso = bicraft_render::spec::date_text(ms, true);
    let (day, time) = iso.split_once(' ').ok_or_else(bad)?;
    if text.get(..10) != Some(day) {
        return Err(bad());
    }
    let timed = time != "00:00";
    Ok(Some((
        if timed {
            format!("{day} {time}:00")
        } else {
            day.to_string()
        },
        timed,
    )))
}

/// `visual.add_event {page, visual, date, title, end?, kind?, detail?, link?, calendar?, table?}`.
pub(crate) fn visual_add_event(s: &mut Session, p: &Value) -> Result<Value, String> {
    let mut keys = vec!["page", "visual", "table", "calendar"];
    keys.extend(PARTS.map(|(k, _)| k));
    allow(p, &keys)?;
    crate::parameters::atomic(s, |s| add_event(s, p))
}

fn add_event(s: &mut Session, p: &Value) -> Result<Value, String> {
    let at = target(s, p)?;
    let (from, timed) = date(p, "date")?.ok_or("missing parameter `date`")?;
    let end = date(p, "end")?;
    if end.as_ref().is_some_and(|(e, _)| *e < from) {
        return Err("`end` is before `date`".into());
    }
    if str_param(p, "title")?.trim().is_empty() {
        return Err("`title` is empty".into());
    }
    let mut cells: Vec<(&str, String)> = vec![("date", from)];
    let timed = timed || end.as_ref().is_some_and(|e| e.1);
    cells.extend(end.map(|(e, _)| ("end", e)));
    for key in ["title", "kind", "detail", "link"] {
        if let Some(t) = opt_str(p, key)?.map(str::trim).filter(|t| !t.is_empty()) {
            if t.chars().count() > MAX_TEXT {
                return Err(format!("`{key}` has more than {MAX_TEXT} characters"));
            }
            cells.push((key, t.to_string()));
        }
    }
    let m = crate::commands::model(s)?;
    let held = source(m, at.events.as_ref())?;
    let created = held.is_none();
    let (table, columns) = match held {
        Some(x) => x,
        None => {
            let base = opt_str(p, "table")?.map_or_else(|| named(s, "Events"), |t| t.trim().to_string());
            let name = std::iter::once(base.clone())
                .chain((2..1000).map(|i| format!("{base} {i}")))
                .find(|n| !m.tables.iter().any(|t| t.name.same_name(n)))
                .ok_or("every name for the table of events is taken")?;
            (name, PARTS.map(|(k, c)| (k, named(s, c))).to_vec())
        }
    };
    let mut grid = if created {
        let of = |(k, c): &(&str, String)| json!({"name": c, "type": if matches!(*k, "date" | "end") { "date" } else { "text" }});
        json!({"columns": columns.iter().map(of).collect::<Vec<_>>(), "rows": []})
    } else {
        let g = crate::get_data::table_entered_data(s, &json!({"name": table}))?;
        json!({"columns": g["columns"], "rows": g["rows"]})
    };
    // the row, under the columns of the table
    let mut row: Vec<Value> = Vec::new();
    let mut lost: Vec<&str> = Vec::new();
    if let Some(l) = grid["columns"].as_array_mut() {
        for c in l {
            let name = c["name"].as_str().unwrap_or_default().to_string();
            let part = columns
                .iter()
                .find(|(_, n)| n.eq_ignore_ascii_case(&name))
                .map(|x| x.0);
            let cell = cells.iter().find(|(k, _)| Some(*k) == part).map(|x| x.1.clone());
            if timed && matches!(part, Some("date" | "end")) {
                c["type"] = json!("datetime");
            }
            row.push(json!(cell));
        }
    }
    for (k, _) in &cells {
        if !columns.iter().any(|(p, _)| p == k) {
            lost.push(k);
        }
    }
    if !lost.is_empty() {
        return Err(format!(
            "table `{table}` gives the visual no column for `{}`: name it with visual.set_events first",
            lost.join("`, `")
        ));
    }
    let rows = grid["rows"]
        .as_array_mut()
        .ok_or("internal: the table has no rows")?;
    rows.push(Value::Array(row));
    let count = rows.len();
    let mut call = json!({"name": table, "columns": grid["columns"], "rows": grid["rows"]});
    if !created {
        call["replace"] = json!(true);
    }
    crate::get_data::table_enter_data(s, &call)?;
    let mut out = json!({"page": at.page, "visual": at.visual, "table": table, "created_table": created, "events": count});
    if at.events.is_none() {
        let mut set = json!({"page": at.page, "visual": at.visual, "table": table});
        for (k, c) in &columns {
            set[*k] = json!(c);
        }
        if let Some(c) = p.get("calendar") {
            set["calendar"] = c.clone();
        }
        out["measure"] = set_events(s, &set)?["measure"].clone();
    }
    Ok(out)
}

/// The event a command names: the grid of its table (`table_entered_data`), the place of each part among its
/// columns, and its row.
struct Found {
    table: String,
    grid: Value,
    parts: Vec<(&'static str, usize)>,
    row: usize,
}

/// The day a cell of a date column holds, as `2025-03-10`, with its time as `2025-03-10T14:30`.
fn moment(cell: &str) -> Option<String> {
    let ms = bicraft_render::spec::parse_iso(cell.trim())?;
    let text = bicraft_render::spec::date_text(ms, true);
    let (day, time) = text.split_once(' ')?;
    Some(match time {
        "00:00" => day.to_string(),
        _ => format!("{day}T{time}"),
    })
}

/// The event titled `event` of the visual (of the day `on`, when several have that title).
fn found(s: &Session, at: &Target, p: &Value) -> Result<Found, String> {
    let title = str_param(p, "event")?.trim().to_string();
    let on = date(p, "on")?.map(|(d, _)| d);
    if at.events.is_none() {
        return Err("the visual shows no events (visual.set_events, visual.add_event)".into());
    }
    let (table, columns) = source(crate::commands::model(s)?, at.events.as_ref())?
        .ok_or("internal: the events have no table")?;
    let grid = crate::get_data::table_entered_data(s, &json!({"name": table}))?;
    let names = grid["columns"].as_array().map(Vec::as_slice).unwrap_or_default();
    let place = |(part, name): &(&'static str, String)| {
        let i = names
            .iter()
            .position(|c| c["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
        i.map(|i| (*part, i))
    };
    let parts: Vec<(&'static str, usize)> = columns.iter().filter_map(place).collect();
    let cell = |row: &Value, part: &str| -> String {
        let i = parts.iter().find(|(k, _)| *k == part).map(|x| x.1);
        let text = i.and_then(|i| row.get(i)).and_then(Value::as_str);
        text.unwrap_or_default().trim().to_string()
    };
    let rows = grid["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
    let same: Vec<(usize, Option<String>)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| cell(r, "title") == title)
        .map(|(i, r)| (i, moment(&cell(r, "date"))))
        .collect();
    let day = |d: &Option<String>| d.as_ref().and_then(|d| d.get(..10)).unwrap_or("?").to_string();
    let chosen: Vec<&(usize, Option<String>)> = same
        .iter()
        .filter(|(_, d)| on.as_ref().is_none_or(|on| on.get(..10) == Some(day(d).as_str())))
        .collect();
    let row = match chosen.as_slice() {
        [] => {
            let days: Vec<String> = same.iter().take(5).map(|(_, d)| day(d)).collect();
            return Err(match days.is_empty() {
                true => format!("table `{table}` has no event titled `{title}`"),
                false => format!(
                    "no event titled `{title}` on that day: table `{table}` has one on {}",
                    days.join(", ")
                ),
            });
        }
        // (two rows that say the same are one event to the reader: the first)
        [(i, d), rest @ ..] if on.is_some() || rest.iter().all(|x| x.1 == *d) => *i,
        all => {
            let days: Vec<String> = all.iter().take(5).map(|(_, d)| day(d)).collect();
            return Err(format!(
                "several events are titled `{title}`: give `on`, the day of the one you mean ({})",
                days.join(", ")
            ));
        }
    };
    Ok(Found {
        table,
        grid,
        parts,
        row,
    })
}

/// Writes the table of `f` again with its `rows`.
fn rewrite(s: &mut Session, at: &Target, f: &Found, rows: Vec<Value>) -> Result<Value, String> {
    let count = rows.len();
    crate::get_data::table_enter_data(
        s,
        &json!({"name": f.table, "columns": f.grid["columns"], "rows": rows, "replace": true}),
    )?;
    Ok(json!({"page": at.page, "visual": at.visual, "table": f.table, "events": count}))
}

/// `visual.edit_event {page, visual, event, on?, date?, title?, end?, kind?, detail?, link?}`: a part given
/// replaces the event's, an empty one takes it away.
pub(crate) fn visual_edit_event(s: &mut Session, p: &Value) -> Result<Value, String> {
    let mut keys = vec!["page", "visual", "event", "on"];
    keys.extend(PARTS.map(|(k, _)| k));
    allow(p, &keys)?;
    crate::parameters::atomic(s, |s| edit_event(s, p))
}

fn edit_event(s: &mut Session, p: &Value) -> Result<Value, String> {
    let at = target(s, p)?;
    let mut f = found(s, &at, p)?;
    let mut rows = match f.grid["rows"].take() {
        Value::Array(l) => l,
        _ => Vec::new(),
    };
    let mut changed = false;
    for (key, _) in PARTS {
        let Some(given) = opt_str(p, key)?.map(str::trim) else {
            continue;
        };
        let cell = match key {
            "date" | "end" => date(p, key)?,
            _ => (!given.is_empty()).then(|| (given.to_string(), false)),
        };
        if cell.is_none() && matches!(key, "title" | "date") {
            return Err(format!("`{key}` is empty"));
        }
        if given.chars().count() > MAX_TEXT {
            return Err(format!("`{key}` has more than {MAX_TEXT} characters"));
        }
        let Some((_, i)) = f.parts.iter().find(|(k, _)| *k == key).copied() else {
            if cell.is_none() {
                continue;
            }
            return Err(format!(
                "table `{}` gives the visual no column for `{key}`: name it with visual.set_events first",
                f.table
            ));
        };
        if cell.as_ref().is_some_and(|c| c.1)
            && let Some(c) = f.grid["columns"].get_mut(i)
        {
            c["type"] = json!("datetime");
        }
        if let Some(to) = rows.get_mut(f.row).and_then(|r| r.get_mut(i)) {
            let text = json!(cell.map(|c| c.0));
            changed |= *to != text;
            *to = text;
        }
    }
    if !changed {
        return Err("nothing changes: give the event another date, title, end, kind, detail or link".into());
    }
    let day = |key: &str| {
        let i = f.parts.iter().find(|(k, _)| *k == key)?.1;
        moment(rows.get(f.row)?.get(i)?.as_str()?)
    };
    if let (Some(from), Some(to)) = (day("date"), day("end"))
        && to < from
    {
        return Err("`end` is before `date`".into());
    }
    rewrite(s, &at, &f, rows)
}

/// `visual.remove_event {page, visual, event, on?}`.
pub(crate) fn visual_remove_event(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "event", "on"])?;
    crate::parameters::atomic(s, |s| {
        let at = target(s, p)?;
        let mut f = found(s, &at, p)?;
        let mut rows = match f.grid["rows"].take() {
            Value::Array(l) => l,
            _ => Vec::new(),
        };
        if f.row < rows.len() {
            rows.remove(f.row);
        }
        rewrite(s, &at, &f, rows)
    })
}
