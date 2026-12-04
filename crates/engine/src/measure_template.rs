//! `measure.from_template`: one new measure per chosen base measure, from a DAX template with
//! placeholders (docs/gaps.md G144).
//!
//! Role: create measure dax-expression
//!
//! The template is the caller's (`expression`) or one of BIcraft's own ready ones (`template`):
//! year to date, month to date, previous year and year-over-year change in percent. Placeholders:
//! `{measure}` (the base measure's name, with `]` doubled: it goes inside brackets), `{table}`
//! (its table's name, with `'` doubled: it goes inside quotes) and `{date}` (the date column,
//! `'Date'[Date]`: `date_column`, else the key column of the model's one table marked as a date
//! table). Any other brace is DAX (a table constructor) and stays. The name pattern takes
//! `{measure}` and `{table}` as they are.
//!
//! Every new expression is validated with the DAX binder against the model with all the new
//! measures; a name already taken is refused (`on_conflict: "refuse"`, the default) or skipped
//! (`"skip"`). All the measures are added as one edit, so one undo step.

use bicraft_model::{DataType, Measure, SemanticModel};
use bicraft_report::FieldRef;
use serde_json::{Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{Edit, apply, check_measure_name_free, check_name, new_guid, summarize, table_index};
use crate::params::{allow, force, opt_bool, opt_str};

/// BIcraft's ready templates: (id, expression, name pattern, format string; `None` inherits the
/// base measure's).
pub(crate) const TEMPLATES: &[(&str, &str, &str, Option<&str>)] = &[
    (
        "ytd",
        "CALCULATE([{measure}], DATESYTD({date}))",
        "{measure} YTD",
        None,
    ),
    (
        "mtd",
        "CALCULATE([{measure}], DATESMTD({date}))",
        "{measure} MTD",
        None,
    ),
    (
        "previous_year",
        "CALCULATE([{measure}], SAMEPERIODLASTYEAR({date}))",
        "{measure} PY",
        None,
    ),
    (
        "year_over_year_percent",
        "VAR __Current = [{measure}]\nVAR __Previous = CALCULATE([{measure}], SAMEPERIODLASTYEAR({date}))\nRETURN\n    DIVIDE(__Current - __Previous, __Previous)",
        "{measure} YoY %",
        Some("0.0%"),
    ),
];
/// The template ids, for the form.
pub(crate) const TEMPLATE_IDS: &[&str] = &["ytd", "mtd", "previous_year", "year_over_year_percent"];
/// `on_conflict`'s choices.
pub(crate) const ON_CONFLICT: &[&str] = &["refuse", "skip"];
/// Most base measures one call takes.
const MAX_MEASURES: usize = 1_000;
/// Longest template and name pattern, in characters.
const MAX_TEMPLATE_CHARS: usize = 100_000;
/// Objects named in a refusal message.
const MAX_IN_MESSAGE: usize = 20;

fn quoted_inside(name: &str) -> String {
    name.replace('\'', "''")
}

fn bracketed_inside(name: &str) -> String {
    name.replace(']', "]]")
}

/// The date column `{date}` stands for: `date_column`, else the key column of the one table
/// marked as a date table.
fn date_column(m: &SemanticModel, p: &Value) -> Result<String, String> {
    if let Some(text) = opt_str(p, "date_column")? {
        let r = crate::refs::resolve_field(Some(m), text).map_err(|e| format!("`date_column`: {e}"))?;
        let FieldRef::Column { table, column } = r.field else {
            return Err(format!("`date_column`: `{text}` is not a column"));
        };
        let ty = m
            .table(&table)
            .and_then(|t| t.column(&column))
            .map_or(DataType::Unknown, |c| c.data_type);
        if ty != DataType::DateTime {
            return Err(format!("`date_column`: `{text}` is not a date column"));
        }
        return Ok(format!(
            "'{}'[{}]",
            quoted_inside(&table),
            bracketed_inside(&column)
        ));
    }
    let marked: Vec<String> = m
        .tables
        .iter()
        .filter(|t| crate::date_table::data_category(t) == Some(crate::date_table::TIME))
        .filter_map(|t| {
            t.columns
                .iter()
                .find(|c| crate::date_table::is_key(c) && c.data_type == DataType::DateTime)
                .map(|c| format!("'{}'[{}]", quoted_inside(&t.name), bracketed_inside(&c.name)))
        })
        .collect();
    match marked.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(
            "the template needs a date column: pass `date_column` (e.g. 'Date'[Date]) or mark a \
                   date table (table.set {data_category: \"Time\", key_column})"
                .into(),
        ),
        _ => Err(format!(
            "the model has {} tables marked as date tables ({}): pass `date_column`",
            marked.len(),
            marked.join(", ")
        )),
    }
}

/// The base measures, by their model spelling: (table, name), each once.
fn bases(m: &SemanticModel, p: &Value) -> Result<Vec<(String, String)>, String> {
    let list = p
        .get("measures")
        .and_then(Value::as_array)
        .ok_or("missing list parameter `measures` (the base measures' names)")?;
    if list.is_empty() {
        return Err("`measures` is empty".into());
    }
    if list.len() > MAX_MEASURES {
        return Err(format!("at most {MAX_MEASURES} measures per call"));
    }
    let mut out: Vec<(String, String)> = Vec::with_capacity(list.len());
    for v in list {
        let text = v.as_str().ok_or("`measures` must be a list of measure names")?;
        let name = text
            .strip_prefix('[')
            .and_then(|x| x.strip_suffix(']'))
            .map_or_else(|| text.to_string(), |x| x.replace("]]", "]"));
        let (t, x) = m
            .measure(&name)
            .ok_or_else(|| format!("no measure named `{name}`"))?;
        if out.iter().any(|(_, n)| n.eq_ignore_ascii_case(&x.name)) {
            return Err(format!("measure `{}` is listed twice in `measures`", x.name));
        }
        out.push((t.name.clone(), x.name.clone()));
    }
    Ok(out)
}

/// A string parameter that is absent (inherit), empty or null (none) or set.
fn inherit_or(p: &Value, key: &str) -> Result<Option<Option<String>>, String> {
    crate::params::change_str(p, key)
}

/// One measure to add.
struct New {
    base: String,
    table: String,
    measure: Measure,
    valid: bool,
    diagnostics: Vec<bicraft_dax::Diagnostic>,
}

/// `measure.from_template {measures, template? | expression?, name?, table?, display_folder?,
/// format_string?, date_column?, on_conflict?, preview?, force?}`.
pub(crate) fn from_template(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "measures",
            "template",
            "expression",
            "name",
            "table",
            "display_folder",
            "format_string",
            "date_column",
            "on_conflict",
            "preview",
            "force",
        ],
    )?;
    let preview = opt_bool(p, "preview")?.unwrap_or(false);
    let force = force(p)?;
    let skip = match opt_str(p, "on_conflict")? {
        None => false,
        Some(c) if c.eq_ignore_ascii_case("refuse") => false,
        Some(c) if c.eq_ignore_ascii_case("skip") => true,
        Some(c) => return Err(format!("unknown `on_conflict` `{c}` (expected: refuse, skip)")),
    };
    let (expression, pattern, own_format) = match (opt_str(p, "template")?, opt_str(p, "expression")?) {
        (Some(_), Some(_)) => return Err("pass `template` or `expression`, not both".into()),
        (None, None) => {
            return Err(format!(
                "pass `template` ({}) or `expression` (a DAX template with {{measure}})",
                TEMPLATE_IDS.join(", ")
            ));
        }
        (Some(id), None) => {
            let (_, e, n, f) = TEMPLATES
                .iter()
                .find(|(t, ..)| t.eq_ignore_ascii_case(id))
                .ok_or_else(|| format!("unknown template `{id}` (expected: {})", TEMPLATE_IDS.join(", ")))?;
            let name = opt_str(p, "name")?.unwrap_or(n);
            ((*e).to_string(), name.to_string(), *f)
        }
        (None, Some(e)) => {
            if e.trim().is_empty() {
                return Err("`expression` must not be empty".into());
            }
            let name = opt_str(p, "name")?
                .ok_or("`name` is needed with `expression`: a name pattern such as \"{measure} YTD\"")?;
            (e.to_string(), name.to_string(), None)
        }
    };
    for (k, v) in [("expression", &expression), ("name", &pattern)] {
        if v.chars().count() > MAX_TEMPLATE_CHARS {
            return Err(format!("`{k}` is longer than {MAX_TEMPLATE_CHARS} characters"));
        }
    }
    if !pattern.contains("{measure}")
        && p.get("measures")
            .and_then(Value::as_array)
            .is_some_and(|a| a.len() > 1)
    {
        return Err("the name pattern needs `{measure}` when there are several base measures".into());
    }
    let folder = inherit_or(p, "display_folder")?;
    let format = inherit_or(p, "format_string")?;
    let m = model(s)?;
    let bases = bases(m, p)?;
    let target = match opt_str(p, "table")? {
        Some(t) => Some(
            m.table(t)
                .map(|x| x.name.clone())
                .ok_or_else(|| format!("no table named `{t}`"))?,
        ),
        None => None,
    };
    let date = if expression.contains("{date}") {
        Some(date_column(m, p)?)
    } else {
        None
    };
    let mut next = m.clone();
    let mut news: Vec<New> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    for (table, base) in &bases {
        let name = pattern.replace("{measure}", base).replace("{table}", table);
        check_name("measure", &name)?;
        let mut text = expression
            .replace("{measure}", &bracketed_inside(base))
            .replace("{table}", &quoted_inside(table));
        if let Some(d) = &date {
            text = text.replace("{date}", d);
        }
        let home = target.clone().unwrap_or_else(|| table.clone());
        let ti = table_index(&next, &home)?;
        if let Err(why) = check_measure_name_free(&next, ti, &name, None) {
            if skip {
                skipped.push(json!({"measure": name, "base": base, "reason": why}));
            } else {
                taken.push(format!("`{name}`: {why}"));
            }
            continue;
        }
        let source = m.table(table).and_then(|t| t.measure(base));
        let format_string = match &format {
            Some(f) => f.clone(),
            None => own_format
                .map(str::to_string)
                .or_else(|| source.and_then(|x| x.format_string.clone())),
        };
        let display_folder = match &folder {
            Some(f) => f.clone(),
            None => source.and_then(|x| x.display_folder.clone()),
        };
        let measure = Measure {
            name: name.clone(),
            expression: text,
            format_string,
            display_folder,
            lineage_tag: Some(new_guid()),
            ..Default::default()
        };
        if let Some(t) = next.tables.get_mut(ti) {
            t.measures.push(measure.clone());
        }
        news.push(New {
            base: base.clone(),
            table: home,
            measure,
            valid: true,
            diagnostics: Vec::new(),
        });
    }
    if !taken.is_empty() {
        let more = taken.len().saturating_sub(MAX_IN_MESSAGE);
        let tail = if more > 0 {
            format!("; and {more} more")
        } else {
            String::new()
        };
        return Err(format!(
            "{} measure name(s) are taken, nothing was created: {}{tail} (pass \"on_conflict\": \
             \"skip\" to create the others)",
            taken.len(),
            taken
                .iter()
                .take(MAX_IN_MESSAGE)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    {
        let mut checker = bicraft_dax::Validator::new(&next);
        for n in &mut news {
            let mut v = checker.validate(&n.measure.expression, Some(&n.table));
            let info = bicraft_dax::query_only_info_calls(&n.measure.expression);
            if !info.is_empty() {
                v.valid = false;
                v.diagnostics.extend(info);
            }
            n.valid = v.valid;
            n.diagnostics = v.diagnostics;
        }
    }
    let invalid: Vec<&New> = news.iter().filter(|n| !n.valid).collect();
    let created: Vec<Value> = news
        .iter()
        .map(|n| {
            let mut v = json!({
                "table": n.table,
                "measure": n.measure.name,
                "base": n.base,
                "expression": n.measure.expression,
                "format_string": n.measure.format_string,
                "display_folder": n.measure.display_folder,
                "valid": n.valid,
            });
            if !n.diagnostics.is_empty()
                && let Some(o) = v.as_object_mut()
            {
                o.insert("diagnostics".into(), json!(n.diagnostics));
            }
            v
        })
        .collect();
    let mut result = json!({
        "preview": preview,
        "created": created,
        "skipped": skipped,
        "invalid": invalid.len(),
    });
    if preview || news.is_empty() {
        return Ok(result);
    }
    if !invalid.is_empty() && !force {
        let listed: Vec<String> = invalid
            .iter()
            .take(MAX_IN_MESSAGE)
            .map(|n| format!("measure [{}]: {}", n.measure.name, summarize(&n.diagnostics)))
            .collect();
        let more = invalid.len().saturating_sub(MAX_IN_MESSAGE);
        let tail = if more > 0 {
            format!("; and {more} more")
        } else {
            String::new()
        };
        return Err(format!(
            "invalid DAX, nothing was created: {}{tail} (pass \"force\": true to create them anyway)",
            listed.join("; ")
        ));
    }
    let mut warnings: Vec<Value> = invalid
        .iter()
        .map(|n| {
            json!(format!(
                "created with invalid DAX (force): measure [{}]",
                n.measure.name
            ))
        })
        .collect();
    let out = apply(s, &json!({}), |m| {
        *m = next;
        Ok(Edit::new(json!({})))
    })?;
    if let Some(w) = out.get("warnings").and_then(Value::as_array) {
        warnings.extend(w.iter().cloned());
    }
    if let Some(o) = result.as_object_mut() {
        o.insert("warnings".into(), json!(warnings));
    }
    Ok(result)
}
