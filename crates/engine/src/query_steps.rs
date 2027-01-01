//! The Power Query editor's commands (ROADMAP M11 lot 12, docs/dev/mcp.md "Power Query editor"):
//!
//! - `query.list`: the model's queries (tables loaded by an M partition, shared M expressions)
//!   with their M;
//! - `query.steps`: a query's applied steps (the variables of its `let`);
//! - `query.apply_step`, `query.edit_step`, `query.remove_step`, `query.move_step`: one step
//!   added after another (a transform of the editor's ribbon written as Power Query writes it), a
//!   step's formula or name changed, a step removed (or it and the steps after it), a step
//!   moved. They take the query's M (`expression`, the editor's draft) or a query of the model
//!   (`name`) and return the new M; they change nothing in the model, as the editor's steps stay
//!   in the editor until Close & Apply;
//! - `query.extract_previous`, `query.convert_parameter`, `query.create_function`: a step's
//!   Extract previous (the steps before it become a new query the query reads), a query's
//!   Convert to parameter and back, and its Create function, also on the editor's drafts;
//! - `query.apply` (Close & Apply): the edited queries written back and their tables reloaded,
//!   as one edit (one undo step), all or nothing.
//!
//! The text edits are `bicraft_data::m::steps`'s: the user's text of the steps left alone is kept
//! byte for byte. The transforms' M is `bicraft_data::m::transform`'s.

use bicraft_data::m::step_names::{self, StepLanguage};
use bicraft_data::m::steps::{self, Steps};
use bicraft_data::m::transform::{Aggregate, ColumnType, FilterOp, JoinKind, Literal, Transform};
use bicraft_data::m::transform_more::More;
use bicraft_data::{DateKind, Limits};
use bicraft_model::NameCase;
use serde_json::{Value, json};

use crate::Session;
use crate::edit::check_name;
use crate::mquery::{check_edit, is_m, query_names};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::query_groups::Organize;
use crate::refresh_policy::table_query;

/// Longest M text, in bytes.
const MAX_EXPRESSION: usize = 1 << 20;
/// Most queries one `query.apply` writes.
const MAX_QUERIES: usize = 200;
/// Most steps listed in an answer.
const MAX_LISTED: usize = steps::MAX_STEPS;

pub(crate) fn limits() -> Limits {
    Limits::default()
}

/// The query's (kind, name, M): `expression` (a draft), else query or table `name`.
pub(crate) fn query_text(s: &Session, p: &Value) -> Result<(&'static str, String, String), String> {
    let (kind, name, text) = crate::query_preview::source(s, p)?;
    if text.len() > MAX_EXPRESSION {
        return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
    }
    Ok((kind, name, text))
}

/// The steps of an answer.
fn steps_json(st: &Steps, movable: &[(bool, bool)]) -> Value {
    json!(
        st.steps
            .iter()
            .take(MAX_LISTED)
            .enumerate()
            .map(|(i, x)| {
                // the step settings gear: the transform that wrote the step, when it reads back,
                // and the step it reads (`input`: where a form lists the columns or values offered)
                let (input, settings) =
                    match bicraft_data::m::transform_parse::settings(&x.expression, &limits()) {
                        Some((prev, v)) => (json!(prev), v),
                        None => (Value::Null, Value::Null),
                    };
                // Move up and Move down: whether `query.move_step` takes the step there
                let (up, down) = movable.get(i).copied().unwrap_or_default();
                json!({"name": x.name, "expression": x.expression, "function": x.function,
                    "settings": settings, "input": input, "move_up": up, "move_down": down,
                    "description": x.description})
            })
            .collect::<Vec<_>>()
    )
}

/// A function query's parameters as answers list them (null: not a function).
fn parameters_json(a: &bicraft_data::m::Analysis) -> Value {
    match &a.parameters {
        Some(ps) => json!(
            ps.iter()
                .map(|p| json!({"name": p.name, "type": p.ty}))
                .collect::<Vec<_>>()
        ),
        None => Value::Null,
    }
}

pub(crate) fn answer(s: &Session, name: &str, text: String, step: Option<&str>) -> Result<Value, String> {
    let st = steps::steps(&text, &limits())?;
    let movable = steps::movable(&text, &limits())?;
    let connectors = crate::query_folding::needed_connectors(s, &text);
    let parameters = parameters_json(&bicraft_data::m::analyze(&text, &limits()));
    Ok(json!({
        "name": name,
        "expression": text,
        "is_let": st.is_let,
        "steps": steps_json(&st, &movable),
        "result": st.result,
        "result_step": st.last().map(|x| x.name.clone()),
        "step": step,
        "connectors": connectors,
        "function_parameters": parameters,
    }))
}

/// The answer of a command that changed the query `kind` named in `p`, a draft until it is
/// stored: what stores it, for a query of the model.
fn draft(p: &Value, kind: &str, name: &str, mut answer: Value) -> Value {
    if p.get("name").is_some_and(Value::is_string)
        && let Some(o) = answer.as_object_mut()
    {
        let store = if kind == "table" {
            format!("partition.set {{table: {}, expression}}", json!(name))
        } else {
            format!("expression.set {{name: {}, expression}}", json!(name))
        };
        o.insert("applied".into(), json!(false));
        o.insert(
            "next".into(),
            json!(format!(
                "the model still has the query as it was: store this one with {store}; in one batch, \
                 \"expression\": {{\"$ref\": \"0.expression\"}} takes it from this step"
            )),
        );
    }
    answer
}

/// `query.list`: the model's queries and their M.
pub(crate) fn query_list(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let model = crate::commands::model(s)?;
    let mut out = Vec::new();
    for t in &model.tables {
        let Some(m) = table_query(t) else { continue };
        let part = t.partitions.iter().find(|x| is_m(&x.source_type));
        out.push(json!({
            "name": t.name,
            "source": "table",
            "expression": m,
            "partition": part.map(|x| &x.name),
            "partitions": t.partitions.len(),
            "description": t.description,
            "hidden": t.is_hidden,
            "group": crate::query_groups::table_group(t),
            "parameter": false,
            "load": true,
            "include_in_refresh": !crate::refresh_scope::excluded(t),
            "function_of": Value::Null,
        }));
    }
    for e in &model.expressions {
        if !(e.kind.is_empty() || e.kind.eq_ignore_ascii_case("m")) {
            continue;
        }
        out.push(json!({
            "name": e.name,
            "source": "query",
            "expression": e.expression,
            "partition": Value::Null,
            "partitions": 0,
            "description": e.description,
            "hidden": false,
            "group": e.extra.get("queryGroup").cloned().unwrap_or(Value::Null),
            "parameter": e.expression.contains("IsParameterQuery=true")
                || e.expression.contains("IsParameterQuery = true"),
            "load": false,
            "include_in_refresh": Value::Null,
            "function_of": crate::query_function::exemplar_of(e),
        }));
    }
    // a function query's parameters: what Invoke custom function asks
    let texts = out.iter().map(|q| {
        let m = q.get("expression").and_then(Value::as_str);
        m.unwrap_or_default().to_string()
    });
    let read = bicraft_data::m::analyze_all(texts.collect(), &limits());
    for (q, a) in out.iter_mut().zip(read) {
        q["function_parameters"] = parameters_json(&a);
    }
    // in the editor's order (`PBI_QueryOrder`, `query.move`); a query it does not list last
    let order = crate::mquery::query_order(model);
    out.sort_by_key(|q| {
        let n = q.get("name").and_then(Value::as_str).unwrap_or_default();
        order
            .iter()
            .position(|o| o.eq_ignore_ascii_case(n))
            .unwrap_or(usize::MAX)
    });
    Ok(json!({
        "queries": out,
        "groups": crate::query_groups::groups(model),
        "data_root": s.data_root.as_ref().map(|r| r.display().to_string()),
    }))
}

/// `query.steps`: a query's applied steps.
pub(crate) fn query_steps(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "partition", "expression"])?;
    let (kind, name, text) = query_text(s, p)?;
    let mut v = answer(s, &name, text, None)?;
    v["source"] = json!(kind);
    Ok(v)
}

pub(crate) fn list(v: &Value, key: &str) -> Result<Vec<String>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => {
            if a.len() > bicraft_data::m::transform::MAX_COLUMNS {
                return Err(format!("`{key}` holds too many names"));
            }
            a.iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("`{key}` must be a list of names"))
                })
                .collect()
        }
        Some(_) => Err(format!("`{key}` must be a list of names")),
    }
}

pub(crate) fn literal(v: Option<&Value>, key: &str) -> Result<Literal, String> {
    Ok(match v {
        None | Some(Value::Null) => Literal::Null,
        Some(Value::Bool(b)) => Literal::Logical(*b),
        Some(Value::Number(n)) => Literal::Number(
            n.as_f64()
                .filter(|f| f.is_finite())
                .ok_or_else(|| format!("`{key}` is not a number M can hold"))?,
        ),
        Some(Value::String(t)) => Literal::Text(t.clone()),
        Some(x @ Value::Object(_)) => crate::query_transforms::date_literal(x, key)?,
        Some(_) => return Err(format!("`{key}` must be text, a number, true/false or null")),
    })
}

fn objects<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match v.get(key) {
        Some(Value::Array(a)) if a.len() <= bicraft_data::m::transform::MAX_COLUMNS => Ok(a),
        Some(Value::Array(_)) => Err(format!("`{key}` holds too many items")),
        _ => Err(format!("`{key}` must be a list")),
    }
}

/// A filter's `{op, value}` (errors prefixed with `at`).
fn condition(v: &Value, at: &str) -> Result<(FilterOp, Literal), String> {
    let op = str_param(v, "op").map_err(|e| format!("{at}{e}"))?;
    let op = FilterOp::from_name(op).ok_or_else(|| {
        format!(
            "{at}unknown `op` `{op}` (expected {})",
            FilterOp::ALL.map(FilterOp::name).join(", ")
        )
    })?;
    let value = literal(v.get("value"), "value").map_err(|e| format!("{at}{e}"))?;
    if op.takes_value() && value == Literal::Null && !matches!(op, FilterOp::Equals | FilterOp::NotEquals) {
        return Err(format!("{at}`{}` needs a `value`", op.name()));
    }
    if matches!(
        op,
        FilterOp::Contains | FilterOp::NotContains | FilterOp::BeginsWith | FilterOp::EndsWith
    ) && !matches!(value, Literal::Text(_))
    {
        return Err(format!("{at}`{}` compares text: `value` must be text", op.name()));
    }
    Ok((op, value))
}

/// A transform from `{kind, …}`.
pub(crate) fn transform(v: &Value) -> Result<Transform, String> {
    let kind = str_param(v, "kind")?;
    if let Some(m) = crate::query_transforms::more(v, kind) {
        return m.map(Transform::More);
    }
    let keys: &[&str] = match kind {
        "filter_rows" => &["kind", "column", "op", "value", "and"],
        "filter_values" => &["kind", "column", "values", "exclude"],
        "remove_columns" | "keep_columns" | "remove_duplicates" => &["kind", "columns"],
        "rename_columns" => &["kind", "renames"],
        "change_type" => &["kind", "columns", "culture"],
        "promote_headers" | "custom" => &["kind"],
        "sort" => &["kind", "columns"],
        "replace_values" => &["kind", "columns", "find", "replace"],
        "group_by" => &["kind", "keys", "aggregations"],
        "merge" => &["kind", "other", "keys", "other_keys", "join", "column"],
        "expand" => &["kind", "column", "columns", "prefix", "record"],
        "append" => &["kind", "others"],
        "add_column" => &["kind", "name", "formula", "type"],
        "split_column" => &["kind", "column", "delimiter", "at", "parts", "rows"],
        "unpivot" => &["kind", "columns", "other"],
        "pivot" => &["kind", "column", "values", "aggregate"],
        other => {
            return Err(format!(
                "unknown step kind `{other}` (expected filter_rows, filter_values, remove_columns, keep_columns, \
                 rename_columns, change_type, promote_headers, sort, remove_duplicates, \
                 replace_values, group_by, merge, expand, append, add_column, split_column, \
                 unpivot, pivot, custom or {})",
                crate::query_transforms::KINDS.join(", ")
            ));
        }
    };
    allow(v, keys)?;
    Ok(match kind {
        "filter_rows" => {
            let (op, value) = condition(v, "")?;
            // a second condition on the column, joined by `and` (a histogram range)
            let and = match v.get("and") {
                None | Some(Value::Null) => None,
                Some(a @ Value::Object(_)) => {
                    allow(a, &["op", "value"]).map_err(|e| format!("`and`: {e}"))?;
                    Some(condition(a, "`and`: ")?)
                }
                Some(_) => return Err("`and` must be {op, value}".into()),
            };
            Transform::FilterRows {
                column: str_param(v, "column")?.to_string(),
                op,
                value,
                and,
            }
        }
        "filter_values" => {
            let values = objects(v, "values")?
                .iter()
                .enumerate()
                .map(|(i, x)| literal(Some(x), &format!("values[{i}]")))
                .collect::<Result<Vec<_>, _>>()?;
            if values.is_empty() {
                return Err("`values` must name at least one value".into());
            }
            Transform::FilterValues {
                column: str_param(v, "column")?.to_string(),
                values,
                exclude: opt_bool(v, "exclude")?.unwrap_or(false),
            }
        }
        "remove_columns" => Transform::RemoveColumns(list(v, "columns")?),
        "keep_columns" => Transform::KeepColumns(list(v, "columns")?),
        "remove_duplicates" => Transform::RemoveDuplicates(list(v, "columns")?),
        "rename_columns" => {
            let mut r = Vec::new();
            for (i, x) in objects(v, "renames")?.iter().enumerate() {
                allow(x, &["column", "new_name"]).map_err(|e| format!("renames[{i}]: {e}"))?;
                r.push((
                    str_param(x, "column")
                        .map_err(|e| format!("renames[{i}]: {e}"))?
                        .to_string(),
                    str_param(x, "new_name")
                        .map_err(|e| format!("renames[{i}]: {e}"))?
                        .to_string(),
                ));
            }
            Transform::RenameColumns(r)
        }
        "change_type" => {
            let mut r = Vec::new();
            for (i, x) in objects(v, "columns")?.iter().enumerate() {
                allow(x, &["column", "type"]).map_err(|e| format!("columns[{i}]: {e}"))?;
                let t = str_param(x, "type").map_err(|e| format!("columns[{i}]: {e}"))?;
                let ty = ColumnType::from_name(t).ok_or_else(|| {
                    format!(
                        "columns[{i}]: unknown type `{t}` (expected {})",
                        ColumnType::ALL.map(ColumnType::name).join(", ")
                    )
                })?;
                r.push((
                    str_param(x, "column")
                        .map_err(|e| format!("columns[{i}]: {e}"))?
                        .to_string(),
                    ty,
                ));
            }
            let culture = match opt_str(v, "culture")? {
                None => None,
                Some(c) => {
                    let known = bicraft_locale::Locale::all()
                        .iter()
                        .find(|l| l.name.eq_ignore_ascii_case(c));
                    let known =
                        known.ok_or_else(|| format!("unknown culture `{c}` (expected one such as fr-FR)"))?;
                    Some(known.name.to_string())
                }
            };
            Transform::ChangeType(r, culture)
        }
        "promote_headers" => Transform::PromoteHeaders,
        "custom" => Transform::Custom,
        "sort" => {
            let mut r = Vec::new();
            for (i, x) in objects(v, "columns")?.iter().enumerate() {
                allow(x, &["column", "descending"]).map_err(|e| format!("columns[{i}]: {e}"))?;
                r.push((
                    str_param(x, "column")
                        .map_err(|e| format!("columns[{i}]: {e}"))?
                        .to_string(),
                    opt_bool(x, "descending")
                        .map_err(|e| format!("columns[{i}]: {e}"))?
                        .unwrap_or(false),
                ));
            }
            Transform::Sort(r)
        }
        "replace_values" => Transform::ReplaceValues {
            columns: list(v, "columns")?,
            find: literal(v.get("find"), "find")?,
            replace: literal(v.get("replace"), "replace")?,
        },
        "group_by" => {
            let mut aggs = Vec::new();
            for (i, x) in objects(v, "aggregations")?.iter().enumerate() {
                allow(x, &["name", "op", "column"]).map_err(|e| format!("aggregations[{i}]: {e}"))?;
                let op = str_param(x, "op").map_err(|e| format!("aggregations[{i}]: {e}"))?;
                let a = Aggregate::from_name(op).ok_or_else(|| {
                    format!(
                        "aggregations[{i}]: unknown `op` `{op}` (expected {})",
                        Aggregate::ALL.map(Aggregate::name).join(", ")
                    )
                })?;
                let column = opt_str(x, "column").map_err(|e| format!("aggregations[{i}]: {e}"))?;
                if a.takes_column() && column.is_none() {
                    return Err(format!("aggregations[{i}]: `{op}` needs a `column`"));
                }
                aggs.push((
                    str_param(x, "name")
                        .map_err(|e| format!("aggregations[{i}]: {e}"))?
                        .to_string(),
                    a,
                    column.map(str::to_string),
                ));
            }
            Transform::GroupBy {
                keys: list(v, "keys")?,
                aggregations: aggs,
            }
        }
        "merge" => {
            let other = str_param(v, "other")?.to_string();
            let join = match opt_str(v, "join")? {
                None => JoinKind::LeftOuter,
                Some(j) => JoinKind::from_name(j).ok_or_else(|| {
                    format!(
                        "unknown `join` `{j}` (expected {})",
                        JoinKind::ALL.map(JoinKind::name).join(", ")
                    )
                })?,
            };
            Transform::Merge {
                column: opt_str(v, "column")?.map_or_else(|| other.clone(), str::to_string),
                other,
                keys: list(v, "keys")?,
                other_keys: list(v, "other_keys")?,
                kind: join,
            }
        }
        "expand" => Transform::Expand {
            column: str_param(v, "column")?.to_string(),
            columns: list(v, "columns")?,
            prefix: opt_bool(v, "prefix")?.unwrap_or(true),
            record: opt_bool(v, "record")?.unwrap_or(false),
        },
        "append" => Transform::Append(list(v, "others")?),
        "add_column" => Transform::AddColumn {
            name: str_param(v, "name")?.to_string(),
            formula: str_param(v, "formula")?.to_string(),
            ty: match opt_str(v, "type")? {
                None => None,
                Some(t) => Some(ColumnType::from_name(t).ok_or_else(|| {
                    format!(
                        "unknown `type` `{t}` (expected {})",
                        ColumnType::ALL.map(ColumnType::name).join(", ")
                    )
                })?),
            },
        },
        "split_column" => Transform::SplitColumn {
            column: str_param(v, "column")?.to_string(),
            delimiter: str_param(v, "delimiter")?.to_string(),
            at: crate::query_transforms::split_at(v)?,
            to: crate::query_transforms::split_to(v)?,
        },
        "unpivot" => Transform::Unpivot {
            columns: list(v, "columns")?,
            other: opt_bool(v, "other")?.unwrap_or(true),
        },
        "pivot" => Transform::Pivot {
            column: str_param(v, "column")?.to_string(),
            values: str_param(v, "values")?.to_string(),
            aggregate: match opt_str(v, "aggregate")? {
                None => None,
                Some(a) if a.eq_ignore_ascii_case("none") => None,
                Some(a) => Some(Aggregate::from_name(a).ok_or_else(|| {
                    format!(
                        "unknown `aggregate` `{a}` (expected none, {})",
                        Aggregate::ALL.map(Aggregate::name).join(", ")
                    )
                })?),
            },
        },
        _ => return Err(format!("unknown step kind `{kind}`")),
    })
}

/// The comparisons of filter steps on a duration column write `#duration` literals: the model
/// holds a duration as a number of days, and M refuses a duration compared with a number.
fn duration_literals(t: &mut Transform, kinds: &[(String, DateKind)]) {
    let is_duration = |column: &str| {
        kinds
            .iter()
            .any(|(n, k)| *k == DateKind::Duration && n.eq_ignore_ascii_case(column))
    };
    let to_duration = |v: &mut Literal| {
        if let Literal::Number(days) = v
            && let Some(d) = Literal::duration(*days)
        {
            *v = d;
        }
    };
    match t {
        Transform::FilterRows {
            column, value, and, ..
        } if is_duration(column) => {
            to_duration(value);
            if let Some((_, v)) = and {
                to_duration(v);
            }
        }
        Transform::FilterValues { column, values, .. } if is_duration(column) => {
            for v in values {
                to_duration(v);
            }
        }
        _ => {}
    }
}

/// Reads the column types at `at` from its M: filter literals on a duration column are written as
/// `#duration`, and the start and end of a day or an hour have the type of the column they are read from
/// (the step the editor inserts reads the step before it).
fn typed_at(t: &mut Transform, at: &str) -> Result<(), String> {
    let kinds = || bicraft_data::m::analyze(at, &limits()).date_kinds;
    match t {
        Transform::FilterRows { .. } | Transform::FilterValues { .. } => duration_literals(t, &kinds()),
        Transform::More(More::ColumnOp { op, columns, .. }) if op.follows_column() => {
            let kinds = kinds();
            let of = |c: &String| {
                kinds
                    .iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(c))
                    .map(|(_, k)| *k)
            };
            let mut known = columns.iter().filter_map(of);
            let first = known.next();
            if known.any(|k| Some(k) != first) {
                return Err("the columns are of several types: take those of one type at a time".into());
            }
            op.reads(first);
        }
        _ => {}
    }
    Ok(())
}

/// `text` with the step `{kind, …}` added after its step `after`, and that step's name.
pub(crate) fn with_step(
    text: &str,
    after: &str,
    step: &Value,
    ui_language: Option<&str>,
) -> Result<(String, String), String> {
    let lang = ui_language.map_or_else(Default::default, StepLanguage::from_tag);
    let mut t = transform(step)?;
    typed_at(&mut t, &steps::at_step(text, after, &limits())?)?;
    let name = steps::steps(text, &limits())?.free_name(&step_names::step_name(&t, lang));
    let out = steps::insert_step(text, Some(after), &name, &t.m(after)?, &limits())?;
    Ok((out, name))
}

/// The name of the last step of the query `text`.
pub(crate) fn last_step(text: &str) -> Result<String, String> {
    let st = steps::steps(text, &limits())?;
    Ok(st.last().ok_or("the query has no steps")?.name.clone())
}

/// `query.apply_step`: one transform added after a step.
pub(crate) fn query_apply_step(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "after",
            "step",
            "step_name",
            "ui_language",
        ],
    )?;
    let lang = opt_str(p, "ui_language")?.map_or_else(Default::default, StepLanguage::from_tag);
    let (kind, name, text) = query_text(s, p)?;
    let mut t = transform(p.get("step").ok_or("`step` ({kind, …}) is required")?)?;
    let st = steps::steps(&text, &limits())?;
    let after = match opt_str(p, "after")? {
        Some(a) => st
            .steps
            .get(st.find(a).ok_or_else(|| format!("the query has no step `{a}`"))?)
            .ok_or("internal: step index out of range")?,
        None => st.last().ok_or("the query has no steps")?,
    };
    let at = steps::at_step(&text, &after.name, &limits())?;
    typed_at(&mut t, &at)?;
    let step_name = match opt_str(p, "step_name")? {
        Some(n) => {
            steps::check_name(n)?;
            n.to_string()
        }
        None => st.free_name(&step_names::step_name(&t, lang)),
    };
    let m = t.m(&after.name)?;
    let out = steps::insert_step(&text, Some(&after.name), &step_name, &m, &limits())?;
    let mut v = answer(s, &name, out, Some(&step_name))?;
    v["kind"] = json!(t.kind());
    Ok(draft(p, kind, &name, v))
}

/// `query.edit_step`: a step's formula, or its name.
pub(crate) fn query_edit_step(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "formula",
            "new_name",
            "settings",
            "description",
        ],
    )?;
    let (kind, name, text) = query_text(s, p)?;
    let step = str_param(p, "step")?;
    let settings = p.get("settings").filter(|v| !v.is_null());
    let formula = match settings {
        Some(_) if p.get("formula").is_some_and(|v| !v.is_null()) => {
            return Err("give `formula` or `settings`, not both".into());
        }
        // the step settings gear: the step written anew from its settings, reading what it read
        Some(v) => Some(from_settings(&text, step, v)?),
        None => opt_str(p, "formula")?.map(str::to_string),
    };
    let new_name = opt_str(p, "new_name")?;
    // the step's Properties: a text, or null (none)
    let description = match p.get("description") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(d)) => Some(Some(d.as_str())),
        Some(_) => return Err("parameter `description` must be a string or null".into()),
    };
    if formula.is_none() && new_name.is_none() && description.is_none() {
        return Err("query.edit_step needs `formula`, `settings`, `new_name` or `description`".into());
    }
    let formula = formula.as_deref();
    let mut out = text;
    let mut current = step.to_string();
    if let Some(f) = formula {
        if f.len() > MAX_EXPRESSION {
            return Err(format!("the formula is longer than {MAX_EXPRESSION} bytes"));
        }
        out = steps::set_step(&out, &current, f, &limits())?;
    }
    if let Some(n) = new_name {
        out = steps::rename_step(&out, &current, n, &limits())?;
        current = n.to_string();
    }
    if let Some(d) = description {
        out = steps::set_description(&out, &current, d, &limits())?;
    }
    Ok(draft(p, kind, &name, answer(s, &name, out, Some(&current))?))
}

/// The M of step `step` written from `settings` (`{kind, …}` as `query.apply_step`'s `step`),
/// reading the step it read: the one its settings name, else the step before it.
fn from_settings(text: &str, step: &str, settings: &Value) -> Result<String, String> {
    let mut t = transform(settings)?;
    let st = steps::steps(text, &limits())?;
    let i = st
        .find(step)
        .ok_or_else(|| format!("the query has no step `{step}`"))?;
    let current = st.steps.get(i).ok_or("internal: step index out of range")?;
    let input = match bicraft_data::m::transform_parse::settings(&current.expression, &limits()) {
        Some((prev, _)) => prev,
        None => st
            .steps
            .get(
                i.checked_sub(1)
                    .ok_or_else(|| format!("step `{step}` reads no step before it"))?,
            )
            .ok_or("internal: step index out of range")?
            .name
            .clone(),
    };
    let at = steps::at_step(text, &input, &limits())?;
    typed_at(&mut t, &at)?;
    t.m(&input)
}

/// `query.remove_step` (`until_end`: Delete until end, the step and every step after it).
pub(crate) fn query_remove_step(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "partition", "expression", "step", "until_end"])?;
    let (kind, name, text) = query_text(s, p)?;
    let step = str_param(p, "step")?;
    let out = if opt_bool(p, "until_end")?.unwrap_or(false) {
        steps::remove_until_end(&text, step, &limits())?
    } else {
        steps::remove_step(&text, step, &limits())?
    };
    Ok(draft(p, kind, &name, answer(s, &name, out, None)?))
}

/// `query.move_step`: a step moved `to` a place (`up`, `down` or its index, 0 the first).
pub(crate) fn query_move_step(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "partition", "expression", "step", "to"])?;
    let (kind, name, text) = query_text(s, p)?;
    let step = str_param(p, "step")?;
    let st = steps::steps(&text, &limits())?;
    let at = st
        .find(step)
        .ok_or_else(|| format!("the query has no step `{step}`"))?;
    let to = match p.get("to") {
        Some(Value::String(d)) if d == "up" => at
            .checked_sub(1)
            .ok_or_else(|| format!("step `{step}` is the first step"))?,
        Some(Value::String(d)) if d == "down" => at
            .checked_add(1)
            .filter(|t| *t < st.steps.len())
            .ok_or_else(|| format!("step `{step}` is the last step"))?,
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("`to` must be up, down or a step's index (0 is the first)")?,
        _ => return Err("`to` must be up, down or a step's index (0 is the first)".into()),
    };
    let out = steps::move_step(&text, step, to, &limits())?;
    let moved = st.steps.get(at).map(|x| x.name.as_str());
    Ok(draft(p, kind, &name, answer(s, &name, out, moved)?))
}

/// The M of query `name` at step `step` (`query.preview {step}`).
pub(crate) fn at_step(text: &str, step: &str) -> Result<String, String> {
    steps::at_step(text, step, &limits())
}

/// The M of a blank query (Home › New source › Blank query).
pub const BLANK: &str = "let\n    Source = \"\"\nin\n    Source";

/// The names a new or renamed query may not take: `names` (the editor's queries, its drafts
/// included) when given, else the model's queries; and the model's tables that no M query loads
/// (calculated tables), whose names queries share.
pub(crate) fn taken_names(s: &Session, p: &Value) -> Result<Vec<String>, String> {
    let model = crate::commands::model(s)?;
    let mut out: Vec<String> = match p.get("names") {
        None | Some(Value::Null) => model
            .tables
            .iter()
            .map(|t| t.name.clone())
            .chain(model.expressions.iter().map(|e| e.name.clone()))
            .collect(),
        Some(_) => list(p, "names")?,
    };
    out.extend(
        model
            .tables
            .iter()
            .filter(|t| table_query(t).is_none())
            .map(|t| t.name.clone()),
    );
    Ok(out)
}

pub(crate) fn is_taken(taken: &[String], name: &str) -> bool {
    taken.iter().any(|t| t.eq_ignore_ascii_case(name))
}

/// The editor's name for a new query: `Query1`, `Query2`… (blank), `Sales (2)`, `Sales (3)`…
/// (a duplicate or a reference of `Sales`).
fn free_query_name(taken: &[String], of: Option<&str>) -> Result<String, String> {
    for n in 1..=10_000u32 {
        let name = match of {
            None => format!("Query{n}"),
            Some(o) => format!("{o} ({})", n.saturating_add(1)),
        };
        if !is_taken(taken, &name) {
            return Ok(name);
        }
    }
    Err("no free query name".into())
}

/// `query.new`: a new query's name and M for the editor's draft (Blank query, Duplicate,
/// Reference, Add as new query). Nothing in the model changes; `query.apply` loads it.
pub(crate) fn query_new(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "of", "expression", "names", "step", "column", "new_name"],
    )?;
    let kind = opt_str(p, "kind")?.unwrap_or("blank");
    let wanted = opt_str(p, "new_name")?;
    if kind != "blank" && wanted.is_some() {
        return Err("`new_name` goes with kind blank".into());
    }
    if kind != "column"
        && ["step", "column"]
            .iter()
            .any(|k| p.get(k).is_some_and(|v| !v.is_null()))
    {
        return Err("`step` and `column` go with kind column".into());
    }
    let taken = taken_names(s, p)?;
    let (name, m) = match kind {
        "blank" => {
            if p.get("of").is_some_and(|v| !v.is_null()) {
                return Err("a blank query is not made `of` another".into());
            }
            // a query pasted: its text, which must be M
            let m = match opt_str(p, "expression")? {
                Some(x) => {
                    if x.len() > MAX_EXPRESSION {
                        return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
                    }
                    steps::steps(x, &limits())?;
                    x.to_string()
                }
                None => BLANK.to_string(),
            };
            let name = match wanted {
                None => free_query_name(&taken, None)?,
                Some(n) => {
                    check_name("query", n)?;
                    match is_taken(&taken, n) {
                        true => free_query_name(&taken, Some(n))?,
                        false => n.to_string(),
                    }
                }
            };
            (name, m)
        }
        "duplicate" | "reference" => {
            let of = str_param(p, "of")?;
            check_name("query", of)?;
            let m = if kind == "duplicate" {
                match opt_str(p, "expression")? {
                    Some(x) => x.to_string(),
                    None => crate::query_preview::source(s, &json!({"name": of}))?.2,
                }
            } else {
                if p.get("expression").is_some_and(|v| !v.is_null()) {
                    return Err("a reference reads the query by name: no `expression`".into());
                }
                format!(
                    "let\n    Source = {}\nin\n    Source",
                    bicraft_data::m::transform::ident(of)
                )
            };
            if m.len() > MAX_EXPRESSION {
                return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
            }
            // the text must be M
            steps::steps(&m, &limits())?;
            (free_query_name(&taken, Some(of))?, m)
        }
        "column" => {
            let column = str_param(p, "column")?;
            let text = match opt_str(p, "expression")? {
                Some(x) => x.to_string(),
                None => crate::query_preview::source(s, &json!({"name": str_param(p, "of")?}))?.2,
            };
            if text.len() > MAX_EXPRESSION {
                return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
            }
            // the steps up to `step`, then the column's values
            let text = match opt_str(p, "step")? {
                Some(st) => steps::at_step(&text, st, &limits())?,
                None => text,
            };
            let st = steps::steps(&text, &limits())?;
            let last = st.last().ok_or("the query has no steps")?;
            let t = Transform::More(bicraft_data::m::transform_more::More::ToList(column.to_string()));
            let name = st.free_name(&t.step_name());
            let m = steps::insert_step(&text, Some(&last.name), &name, &t.m(&last.name)?, &limits())?;
            // named after the column when a query can be
            let name = match check_name("query", column) {
                Ok(()) if !is_taken(&taken, column) => column.to_string(),
                Ok(()) => free_query_name(&taken, Some(column))?,
                Err(_) => free_query_name(&taken, None)?,
            };
            (name, m)
        }
        other => {
            return Err(format!(
                "unknown `kind` `{other}` (expected blank, duplicate, reference or column)"
            ));
        }
    };
    Ok(json!({"name": name, "expression": m, "kind": kind}))
}

/// A new query's name: `new_name` when given (refused when taken), else Query1, Query2…
fn new_query_name(taken: &[String], p: &Value) -> Result<String, String> {
    match opt_str(p, "new_name")? {
        Some(n) => {
            check_name("query", n)?;
            if is_taken(taken, n) {
                return Err(format!("a query or table named `{n}` already exists"));
            }
            Ok(n.to_string())
        }
        None => free_query_name(taken, None),
    }
}

/// `query.extract_previous` (a step's Extract previous): the steps before `step` become a new
/// query, and the query starts from a reference to it. Nothing in the model changes.
pub(crate) fn query_extract_previous(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["name", "partition", "expression", "step", "new_name", "names"],
    )?;
    let (_, name, text) = query_text(s, p)?;
    let step = str_param(p, "step")?;
    let mut taken = taken_names(s, p)?;
    taken.push(name.clone());
    let new_name = new_query_name(&taken, p)?;
    let (head, rest) = steps::extract_previous(&text, step, &new_name, &limits())?;
    let mut v = answer(s, &name, rest, None)?;
    v["extracted"] = json!({"name": new_name, "expression": head});
    Ok(v)
}

/// `query.convert_parameter {…, to: parameter | query}` (Convert to parameter, Convert to
/// query): a query whose value is one literal written as a parameter, or a parameter's value
/// alone. Nothing in the model changes.
pub(crate) fn query_convert_parameter(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "partition", "expression", "to"])?;
    let (_, name, text) = query_text(s, p)?;
    let to = str_param(p, "to")?;
    let out = match to {
        "parameter" => bicraft_data::m::sources::to_parameter(&text).ok_or(
            "the query's value is not one literal (a text, a number, true or false, a date, time \
             or duration written as #date(…) and the like): it cannot become a parameter",
        )?,
        "query" => bicraft_data::m::sources::to_query(&text)
            .ok_or_else(|| format!("query `{name}` is not a parameter"))?,
        other => return Err(format!("unknown `to` `{other}` (expected parameter or query)")),
    };
    let mut v = answer(s, &name, out, None)?;
    v["parameter"] = json!(to == "parameter");
    Ok(v)
}

/// The M type a function parameter takes for a parameter of `Type` `ty`.
fn m_type(ty: Option<&str>) -> &'static str {
    match ty.map(str::to_ascii_lowercase).as_deref() {
        Some("text") => "text",
        Some("number") => "number",
        Some("logical") => "logical",
        Some("date") => "date",
        Some("datetime") => "datetime",
        Some("datetimezone") => "datetimezone",
        Some("time") => "time",
        Some("duration") => "duration",
        Some("binary") => "binary",
        _ => "any",
    }
}

/// The parameters a function made from `text` takes: each parameter query of `known` (name and
/// M; the editor's drafts first) that `text` reads, in the order it first reads them: its name
/// and its declaration `Name as type` (its `Type`, any when it has none).
pub(crate) fn function_args(text: &str, known: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let a = bicraft_data::m::analyze(text, &limits());
    if let Some(e) = &a.syntax {
        return Err(format!("the query does not parse: {}", e.message));
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut args = Vec::new();
    for r in &a.references {
        if seen.contains(&r.name.as_str()) {
            continue;
        }
        let info = known
            .iter()
            .find(|(n, _)| n == &r.name)
            .and_then(|(_, m)| bicraft_data::m::sources::parameter_info(m));
        if let Some(info) = info {
            seen.push(&r.name);
            args.push((
                r.name.clone(),
                format!(
                    "{} as {}",
                    bicraft_data::m::transform::ident(&r.name),
                    m_type(info.declared_type.as_deref())
                ),
            ));
        }
    }
    Ok(args)
}

/// `query.create_function` (a query's Create function): a function query whose parameters are
/// the parameters the query reads, in the order it first reads them, and whose body is the
/// query, tied to it as Power BI Desktop ties it (`query_function.rs`). Nothing in the model
/// changes.
pub(crate) fn query_create_function(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "of",
            "new_name",
            "names",
            "queries",
        ],
    )?;
    let (kind, name, text) = query_text(s, p)?;
    // a draft names its query in `of`; a query of the model is its own sample
    let name = match (kind, opt_str(p, "of")?) {
        ("expression", Some(of)) => {
            check_name("query", of)?;
            of.to_string()
        }
        (_, Some(_)) => return Err("`of` names the query of an `expression` (a draft)".into()),
        (_, None) => name,
    };
    if bicraft_data::m::sources::parameter_info(&text).is_some() {
        return Err(format!(
            "query `{name}` is a parameter: a function is made from a query"
        ));
    }
    let a = bicraft_data::m::analyze(&text, &limits());
    if let Some(e) = &a.syntax {
        return Err(format!("the query does not parse: {}", e.message));
    }
    if a.result_type == Some("Function") {
        return Err(format!("query `{name}` is a function already"));
    }
    // the parameters: the editor's drafts, then the model's queries they do not name
    let drafts = match p.get("queries") {
        None | Some(Value::Null) => &[][..],
        Some(_) => objects(p, "queries")?,
    };
    if drafts.len() > MAX_QUERIES * 10 {
        return Err("`queries` holds too many queries".into());
    }
    let mut known: Vec<(String, String)> = Vec::new();
    for (i, q) in drafts.iter().enumerate() {
        allow(q, &["name", "expression"]).map_err(|e| format!("queries[{i}]: {e}"))?;
        let n = str_param(q, "name").map_err(|e| format!("queries[{i}]: {e}"))?;
        let m = str_param(q, "expression").map_err(|e| format!("queries[{i}]: {e}"))?;
        known.push((n.to_string(), m.to_string()));
    }
    let model = crate::commands::model(s)?;
    for e in &model.expressions {
        if !known.iter().any(|(n, _)| n == &e.name) {
            known.push((e.name.clone(), e.expression.clone()));
        }
    }
    let args = function_args(&text, &known)?;
    let decls: Vec<String> = args.iter().map(|(_, d)| d.clone()).collect();
    let m = crate::query_function::function_text(&decls, &text);
    if m.len() > MAX_EXPRESSION {
        return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
    }
    steps::steps(&m, &limits())?;
    let mut taken = taken_names(s, p)?;
    taken.push(name.clone());
    let new_name = new_query_name(&taken, p)?;
    let names: Vec<String> = args.into_iter().map(|(n, _)| n).collect();
    // Desktop's new group, named after the function: the sample, its parameters and the function
    let mut grouped: Vec<Value> = vec![json!(name)];
    for n in &names {
        if !grouped.iter().any(|g| g.as_str() == Some(n.as_str())) {
            grouped.push(json!(n));
        }
    }
    grouped.push(json!(new_name));
    Ok(
        json!({"name": new_name, "expression": m, "of": name, "parameters": names,
        "m_attributes": crate::query_function::binding(&name)?,
        "group": new_name, "grouped": grouped}),
    )
}

/// `query.rename`: a query renamed in the editor's drafts, the references of the other drafts
/// following. Nothing in the model changes; `query.apply {renamed}` renames it there.
pub(crate) fn query_rename(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "new_name", "queries"])?;
    let name = str_param(p, "name")?;
    let new_name = str_param(p, "new_name")?;
    check_name("query", new_name)?;
    let drafts = objects(p, "queries")?;
    if drafts.len() > MAX_QUERIES * 10 {
        return Err("`queries` holds too many queries".into());
    }
    let mut parsed: Vec<(String, String)> = Vec::with_capacity(drafts.len());
    for (i, q) in drafts.iter().enumerate() {
        allow(q, &["name", "expression"]).map_err(|e| format!("queries[{i}]: {e}"))?;
        let n = str_param(q, "name").map_err(|e| format!("queries[{i}]: {e}"))?;
        let m = str_param(q, "expression").map_err(|e| format!("queries[{i}]: {e}"))?;
        if m.len() > MAX_EXPRESSION {
            return Err(format!(
                "queries[{i}]: the query is longer than {MAX_EXPRESSION} bytes"
            ));
        }
        parsed.push((n.to_string(), m.to_string()));
    }
    if !parsed.iter().any(|(n, _)| n == name) {
        return Err(format!("`queries` holds no query `{name}`"));
    }
    let mut taken: Vec<String> = parsed
        .iter()
        .filter(|(n, _)| n != name)
        .map(|(n, _)| n.clone())
        .collect();
    taken.extend(taken_names(s, &json!({"names": []}))?);
    if !name.eq_ignore_ascii_case(new_name) && is_taken(&taken, new_name) {
        return Err(format!("a query or table named `{new_name}` already exists"));
    }
    let mut changed = Vec::new();
    let mut not_rewritten = Vec::new();
    if name != new_name {
        for (n, m) in &parsed {
            match crate::partition::rewrite(m, name, new_name) {
                Some((_, 0)) => {}
                Some((out, k)) => {
                    let n = if n == name { new_name } else { n.as_str() };
                    changed.push(json!({"name": n, "expression": out, "references": k}));
                }
                None => not_rewritten.push(json!(n)),
            }
        }
    }
    Ok(json!({"renamed": name, "name": new_name, "queries": changed,
        "not_rewritten": not_rewritten}))
}

/// One query of `query.apply`.
struct Edited {
    name: String,
    m: String,
    /// `function_of`: the sample query this function is made from (Create function).
    function_of: Option<String>,
}

/// The `renamed` of `query.apply`: (model name, new name), in order.
fn renames(p: &Value) -> Result<Vec<(String, String)>, String> {
    let Some(v) = p.get("renamed").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let a = v
        .as_array()
        .filter(|a| a.len() <= MAX_QUERIES)
        .ok_or_else(|| format!("`renamed` must be a list of at most {MAX_QUERIES} {{name, new_name}}"))?;
    let mut out = Vec::with_capacity(a.len());
    for (i, x) in a.iter().enumerate() {
        allow(x, &["name", "new_name"]).map_err(|e| format!("renamed[{i}]: {e}"))?;
        let from = str_param(x, "name").map_err(|e| format!("renamed[{i}]: {e}"))?;
        let to = str_param(x, "new_name").map_err(|e| format!("renamed[{i}]: {e}"))?;
        check_name("query", to).map_err(|e| format!("renamed[{i}]: {e}"))?;
        out.push((from.to_string(), to.to_string()));
    }
    Ok(out)
}

/// Renames model query or table `from` to `to`; the M of the other queries follows.
fn rename_query(s: &mut Session, from: &str, to: &str) -> Result<Value, String> {
    let (kind, actual) = target(s, from)?;
    match kind {
        Target::New => Err(format!("the model has no query `{from}` to rename")),
        Target::Query => {
            crate::partition::expression_rename(s, &json!({"name": actual, "new_name": to, "update_m": true}))
        }
        Target::Table { .. } => {
            if let Some(m) = s.model.as_ref()
                && m.expressions.iter().any(|e| e.name.eq_ignore_ascii_case(to))
            {
                return Err(format!("a shared expression named `{to}` already exists"));
            }
            let v = crate::edit::table_rename(s, &json!({"name": actual, "new_name": to}))?;
            if let Some(m) = s.model.as_mut() {
                crate::partition::follow_rename(m, &actual, to);
            }
            s.dirty = true;
            Ok(v)
        }
    }
}

/// Removes model query or table `name`, refused while another M query reads it.
fn remove_query(s: &mut Session, name: &str) -> Result<(), String> {
    let (kind, actual) = target(s, name)?;
    match kind {
        Target::New => Err(format!("the model has no query `{name}` to delete")),
        Target::Query => crate::partition::expression_remove(s, &json!({"name": actual})).map(|_| ()),
        Target::Table { .. } => {
            let users = s
                .model
                .as_ref()
                .map(|m| crate::partition::m_users(m, &actual))
                .unwrap_or_default();
            let users: Vec<String> = users
                .iter()
                .filter(|u| u["table"] != json!(actual))
                .map(|u| {
                    u["table"]
                        .as_str()
                        .or(u["name"].as_str())
                        .unwrap_or_default()
                        .to_string()
                })
                .collect();
            if !users.is_empty() {
                return Err(format!(
                    "query `{actual}` is read by {}: change those queries first",
                    users.join(", ")
                ));
            }
            crate::model_props::table_remove(s, &json!({"name": actual})).map(|_| ())
        }
    }
}

/// `query.apply` (Close & Apply): the queries written back, their tables reloaded.
pub(crate) fn query_apply(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "queries",
            "renamed",
            "removed",
            "data_root",
            "allow_connectors",
            "refresh",
            "groups",
            "moves",
            "loads",
            "includes",
            "order",
            "descriptions",
        ],
    )?;
    let renamed = renames(p)?;
    let removed = list(p, "removed")?;
    if removed.len() > MAX_QUERIES {
        return Err(format!("`removed` holds at most {MAX_QUERIES} queries"));
    }
    let organize = Organize::of(p)?;
    let others = !(renamed.is_empty() && removed.is_empty() && organize.is_empty());
    let empty = Vec::new();
    let list = match p.get("queries") {
        None | Some(Value::Null) if others => &empty,
        other => other
            .and_then(Value::as_array)
            .ok_or("`queries` must be a list of {name, expression}")?,
    };
    if (list.is_empty() && !others) || list.len() > MAX_QUERIES {
        return Err(format!(
            "`queries` holds 1 to {MAX_QUERIES} queries (or name `renamed`, `removed`, `groups`, \
             `moves`, `loads`, `includes`, `order` or `descriptions`)"
        ));
    }
    let refresh = opt_bool(p, "refresh")?.unwrap_or(true);
    let mut edited: Vec<Edited> = Vec::with_capacity(list.len());
    for (i, q) in list.iter().enumerate() {
        let name = str_param(q, "name").map_err(|e| format!("queries[{i}]: {e}"))?;
        // named by its new name, the query still has the old one
        let old = renamed
            .iter()
            .find(|(_, to)| to == name)
            .map_or(name, |(from, _)| from);
        let q = &*crate::params::unless_changed(q, &format!("query `{old}`"), || current_m(s, old))?;
        allow(q, &["name", "expression", "function_of"]).map_err(|e| format!("queries[{i}]: {e}"))?;
        let m = str_param(q, "expression").map_err(|e| format!("queries[{i}]: {e}"))?;
        let function_of = opt_str(q, "function_of").map_err(|e| format!("queries[{i}]: {e}"))?;
        if m.len() > MAX_EXPRESSION {
            return Err(format!(
                "queries[{i}]: the query is longer than {MAX_EXPRESSION} bytes"
            ));
        }
        if m.trim().is_empty() {
            return Err(format!("queries[{i}]: the query is empty"));
        }
        if edited.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
            return Err(format!("query `{name}` is named twice"));
        }
        edited.push(Edited {
            name: name.to_string(),
            m: m.to_string(),
            function_of: function_of.map(str::to_string),
        });
    }
    follow_edited(s, &mut edited)?;
    if let Some(r) = removed
        .iter()
        .find(|r| edited.iter().any(|e| e.name.eq_ignore_ascii_case(r)))
    {
        return Err(format!("query `{r}` is both written and deleted"));
    }
    if s.model.is_none() {
        return Err("no model is open (run file.open or model.new first)".into());
    }
    let saved = (
        s.model.clone(),
        s.model_error.clone(),
        s.dirty,
        s.data_root.clone(),
    );
    let run = |s: &mut Session| -> Result<Value, String> {
        // renamed first: the queries and deletions name the new names
        let mut done = Vec::new();
        for (from, to) in &renamed {
            rename_query(s, from, to).map_err(|e| format!("renaming `{from}`: {e}"))?;
            if let Some(m) = s.model.as_mut() {
                crate::query_function::follow_rename(m, from, to)?;
            }
            done.push(json!({"name": from, "new_name": to}));
        }
        // the groups next: the moves below may name a new or renamed group
        organize.apply_groups(s)?;
        // a new query not loaded is written as a shared query, not loaded into a table
        let not_loaded: Vec<&str> = organize
            .loads
            .iter()
            .filter(|(_, load)| !*load)
            .map(|(n, _)| n.as_str())
            .collect();
        // the queries whose text this apply changes, read before it writes them
        let changed: Vec<String> = edited
            .iter()
            .filter(|e| current_m(s, &e.name).is_none_or(|m| m != e.m))
            .map(|e| e.name.clone())
            .collect();
        let mut v = if edited.is_empty() {
            json!({"queries": [], "refreshed": refresh, "warnings": []})
        } else {
            apply_all(s, p, &edited, refresh, &not_loaded)?
        };
        organize.loads_and_moves(s, p)?;
        let functions = tie_functions(s, &edited, &changed)?;
        // deleted last: the queries that read them may have been changed above
        for r in &removed {
            remove_query(s, r).map_err(|e| format!("deleting `{r}`: {e}"))?;
        }
        // the descriptions and the order last: they name the queries as they are now
        organize.descriptions_and_order(s)?;
        v["renamed"] = json!(done);
        v["removed"] = json!(removed);
        v["groups"] = json!(organize.groups.len());
        v["moves"] = json!(organize.moves.len());
        v["loads"] = json!(organize.loads.len());
        v["includes"] = json!(organize.includes.len());
        v["order"] = json!(organize.order.is_some());
        v["descriptions"] = json!(organize.descriptions.len());
        v["functions"] = json!(functions);
        Ok(v)
    };
    match run(s) {
        Ok(v) => Ok(v),
        Err(e) => {
            (s.model, s.model_error, s.dirty, s.data_root) = saved;
            Err(e)
        }
    }
}

/// A function of `edited` sent with the sample it is made from is written from it, before the tables
/// that call it are loaded: what was sent may be older than the sample.
fn follow_edited(s: &Session, edited: &mut [Edited]) -> Result<(), String> {
    let known = |edited: &[Edited]| -> Vec<(String, String)> {
        let model = s.model.iter().flat_map(|m| &m.expressions);
        edited
            .iter()
            .map(|e| (e.name.clone(), e.m.clone()))
            .chain(model.map(|e| (e.name.clone(), e.expression.clone())))
            .collect()
    };
    for i in 0..edited.len() {
        let of = edited.get(i).and_then(|e| e.function_of.as_deref());
        let sample = of.and_then(|of| edited.iter().find(|e| e.name.eq_ignore_ascii_case(of)));
        let Some(body) = sample.map(|e| e.m.clone()) else {
            continue;
        };
        let args = function_args(&body, &known(edited))?;
        let decls: Vec<String> = args.into_iter().map(|(_, d)| d).collect();
        if let Some(e) = edited.get_mut(i) {
            e.m = crate::query_function::function_text(&decls, &body);
        }
    }
    Ok(())
}

/// The model's M text of query `name`, when it has the query.
fn current_m(s: &Session, name: &str) -> Option<String> {
    let m = s.model.as_ref()?;
    crate::query_function::query_m(m, name).map(str::to_string)
}

/// Create function's tie after Close & Apply wrote `edited` (`changed`: those whose text it
/// changed): a query given `function_of` is tied to that sample, a tied function whose own text
/// changed is untied, and each function tied to a changed sample is written anew from it.
/// Returns the functions written anew.
fn tie_functions(s: &mut Session, edited: &[Edited], changed: &[String]) -> Result<Vec<String>, String> {
    let m = s
        .model
        .as_mut()
        .ok_or("no model is open (run file.open or model.new first)")?;
    for e in edited {
        let has_sample = e
            .function_of
            .as_deref()
            .is_some_and(|of| crate::query_function::query_m(m, of).is_some());
        if let Some(of) = &e.function_of
            && !has_sample
        {
            return Err(format!(
                "query `{}`: its sample query `{of}` is not a Power Query (M) query of the model",
                e.name
            ));
        }
        let Some(x) = m
            .expressions
            .iter_mut()
            .find(|x| x.name.eq_ignore_ascii_case(&e.name))
        else {
            if e.function_of.is_some() {
                return Err(format!(
                    "query `{}`: a function made by Create function is a query that is not loaded \
                     (loads: [{{name, load: false}}])",
                    e.name
                ));
            }
            continue;
        };
        if let Some(of) = &e.function_of {
            crate::query_function::set_exemplar(x, Some(of))?;
        } else if changed.iter().any(|c| c.eq_ignore_ascii_case(&e.name)) {
            crate::query_function::set_exemplar(x, None)?;
        }
    }
    let kept: Vec<String> = edited.iter().map(|e| e.name.clone()).collect();
    crate::query_function::follow_samples(m, changed, &kept)
}

#[derive(PartialEq, Eq)]
enum Target {
    Query,
    /// `loaded`: every partition is M, so the table is reloaded.
    Table {
        partitions: usize,
        loaded: bool,
    },
    New,
}

fn target(s: &Session, name: &str) -> Result<(Target, String), String> {
    let m = crate::commands::model(s)?;
    if let Some(e) = m.expressions.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
        if !(e.kind.is_empty() || e.kind.eq_ignore_ascii_case("m")) {
            return Err(format!("query `{}` is not Power Query (M)", e.name));
        }
        return Ok((Target::Query, e.name.clone()));
    }
    if let Some(t) = m.tables.iter().find(|t| t.name.same_name(name)) {
        let ms = t.partitions.iter().filter(|x| is_m(&x.source_type)).count();
        let ranges = t.partitions.iter().filter(|x| is_range(x)).count();
        if table_query(t).is_none() {
            return Err(format!(
                "table `{}` is not loaded by a Power Query (M) query",
                t.name
            ));
        }
        return Ok((
            Target::Table {
                partitions: t.partitions.len(),
                loaded: ms + ranges == t.partitions.len(),
            },
            t.name.clone(),
        ));
    }
    Ok((Target::New, name.to_string()))
}

/// The queries of `edited` with the names of those among them each reads, a query after those it
/// reads (one that reads itself through others: where it was found).
fn in_order(edited: &[Edited]) -> Vec<(&Edited, Vec<&str>)> {
    let reads: Vec<Vec<usize>> = edited
        .iter()
        .map(|e| {
            let named = bicraft_data::m::analyze(&e.m, &limits()).references;
            (0..edited.len())
                .filter(|i| {
                    edited
                        .get(*i)
                        .is_some_and(|x| x.name != e.name && named.iter().any(|r| r.name == x.name))
                })
                .collect()
        })
        .collect();
    let mut order: Vec<usize> = Vec::with_capacity(edited.len());
    let mut seen = vec![false; edited.len()];
    for start in 0..edited.len() {
        // (a query, whether those it reads are placed): no recursion, a chain may be long
        let mut stack = vec![(start, false)];
        while let Some((i, placed)) = stack.pop() {
            if placed {
                order.push(i);
                continue;
            }
            match seen.get_mut(i) {
                Some(s) if !*s => *s = true,
                _ => continue,
            }
            stack.push((i, true));
            stack.extend(reads.get(i).into_iter().flatten().rev().map(|x| (*x, false)));
        }
    }
    let name = |i: &usize| edited.get(*i).map(|e| e.name.as_str());
    order
        .into_iter()
        .filter_map(|i| Some((edited.get(i)?, reads.get(i)?.iter().filter_map(name).collect())))
        .collect()
}

fn apply_all(
    s: &mut Session,
    p: &Value,
    edited: &[Edited],
    refresh: bool,
    not_loaded: &[&str],
) -> Result<Value, String> {
    let mut results = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut reload: Vec<String> = Vec::new();
    let mut changed_queries: Vec<String> = Vec::new();
    let edited = in_order(edited);
    // the new queries that load a table, and those that read one of them
    let mut late: Vec<&str> = Vec::new();
    // the shared queries first: the tables' reload reads them
    for &(e, ref reads) in &edited {
        let (kind, actual) = target(s, &e.name)?;
        if kind == Target::New {
            let unloaded = not_loaded.iter().any(|n| n.eq_ignore_ascii_case(&actual));
            if !unloaded || reads.iter().any(|n| late.contains(n)) {
                late.push(&e.name);
                continue;
            }
            crate::partition::expression_add(s, &json!({"name": actual, "expression": e.m}))
                .map_err(|err| format!("query `{actual}`: {err}"))?;
            results.push(json!({"name": actual, "source": "query", "new": true}));
            continue;
        }
        if kind != Target::Query {
            continue;
        }
        let same = s
            .model
            .as_ref()
            .and_then(|m| m.expressions.iter().find(|x| x.name == actual))
            .is_some_and(|x| x.expression == e.m);
        if same {
            continue;
        }
        if refresh {
            // the tables that read it are reloaded below, so their rows follow the new text
            if let Some(m) = s.model.as_ref() {
                check_edit(
                    &format!("shared expression `{actual}`"),
                    &e.m,
                    &query_names(m),
                    false,
                )?;
            }
            if let Some(x) = s
                .model
                .as_mut()
                .and_then(|m| m.expressions.iter_mut().find(|x| x.name == actual))
            {
                x.expression.clone_from(&e.m);
            }
            s.dirty = true;
        } else {
            crate::partition::expression_set(s, &json!({"name": actual, "expression": e.m}))?;
        }
        changed_queries.push(actual.clone());
        results.push(json!({"name": actual, "source": "query", "changed": true}));
    }
    for &(e, _) in &edited {
        let (kind, actual) = target(s, &e.name)?;
        match kind {
            Target::Query => {}
            Target::Table { partitions, loaded } => {
                let current = s
                    .model
                    .as_ref()
                    .and_then(|m| m.tables.iter().find(|t| t.name == actual))
                    .and_then(table_query);
                if current.as_deref() == Some(e.m.as_str()) {
                    continue;
                }
                if refresh && loaded {
                    reload.push(actual.clone());
                    results.push(json!({"name": actual, "source": "table", "changed": true}));
                    // the text is written by the reload
                    set_partition_text(s, &actual, &e.m)?;
                    set_policy_source(s, &actual, &e.m);
                } else {
                    let mut call = json!({"table": actual, "expression": e.m});
                    if let Some(part) = s
                        .model
                        .as_ref()
                        .and_then(|m| m.tables.iter().find(|t| t.name == actual))
                        .and_then(|t| t.partitions.iter().find(|x| is_m(&x.source_type)))
                    {
                        call["partition"] = json!(part.name);
                    }
                    if refresh {
                        let why = s
                            .model
                            .as_ref()
                            .and_then(|m| m.tables.iter().find(|t| t.name == actual))
                            .map(|t| not_reloadable(&t.partitions))
                            .unwrap_or_default();
                        return Err(format!(
                            "table `{actual}` has {partitions} partitions and BIcraft cannot reload it \
                             from the query: {why}; apply with refresh off to write the text only, its \
                             rows not reloaded"
                        ));
                    }
                    // (of a table of ranges alone, the policy has the query)
                    if call.get("partition").is_some() {
                        crate::partition::partition_set(s, &call)?;
                    }
                    s.dirty = true;
                    set_policy_source(s, &actual, &e.m);
                    results
                        .push(json!({"name": actual, "source": "table", "changed": true, "reloaded": false}));
                }
            }
            Target::New if not_loaded.iter().any(|n| n.eq_ignore_ascii_case(&actual)) => {
                crate::partition::expression_add(s, &json!({"name": actual, "expression": e.m}))
                    .map_err(|err| format!("query `{actual}`: {err}"))?;
                results.push(json!({"name": actual, "source": "query", "new": true}));
            }
            Target::New => {
                let mut call = json!({"name": actual, "m": e.m});
                for k in ["data_root", "allow_connectors"] {
                    if let Some(v) = p.get(k) {
                        call[k] = v.clone();
                    }
                }
                let v = crate::pbix_struct::import(s, &call, false, false)
                    .map_err(|err| format!("query `{actual}`: {err}"))?;
                results.push(json!({"name": actual, "source": "table", "new": true, "rows": v["rows"], "columns": v["columns"]}));
            }
        }
    }
    if refresh {
        // tables that read an edited shared query
        if !changed_queries.is_empty()
            && let Some(m) = s.model.as_ref()
        {
            for t in &m.tables {
                if reload.iter().any(|r| r == &t.name)
                    || !t.partitions.iter().all(|x| is_m(&x.source_type) || is_range(x))
                {
                    continue;
                }
                let reads = |text: &str| {
                    let mut changed = changed_queries.iter();
                    changed.any(|q| crate::partition::reaches(m, text, q))
                };
                let uses = t
                    .partitions
                    .iter()
                    .filter(|x| is_m(&x.source_type))
                    .any(|x| x.expression.as_deref().is_some_and(reads))
                    || table_query(t).is_some_and(|text| reads(&text));
                if uses {
                    reload.push(t.name.clone());
                }
            }
        }
        for name in &reload {
            let v = reload_table(s, p, name).map_err(|err| format!("table `{name}`: {err}"))?;
            if let Some(r) = results.iter_mut().find(|r| r["name"] == json!(name)) {
                r["reloaded"] = json!(true);
                r["rows"] = v["rows"].clone();
                r["columns"] = v["columns"].clone();
            } else {
                results.push(
                    json!({"name": name, "source": "table", "changed": false, "reloaded": true,
                    "rows": v["rows"], "columns": v["columns"]}),
                );
            }
            if let Some(w) = v.get("warnings").and_then(Value::as_array) {
                warnings.extend(
                    w.iter()
                        .filter_map(Value::as_str)
                        .map(|x| format!("table `{name}`: {x}")),
                );
            }
        }
        // the calculated tables that read a reloaded table: recalculated over the new rows when
        // the file's data is written (`pbix_struct::write_model_with`)
        if !reload.is_empty()
            && let Some(m) = s.model.as_ref()
        {
            for name in crate::recalc::readers(m, &reload).tables {
                results.push(
                    json!({"name": name, "source": "calculated", "changed": false, "recalculated": true}),
                );
            }
        }
    }
    // Desktop's Close & Apply autodetects the relationships of the tables it adds (File › Options ›
    // Data load), in the same step
    let added: Vec<String> = results
        .iter()
        .filter(|r| r["new"] == json!(true) && r["source"] == json!("table"))
        .filter_map(|r| r["name"].as_str().map(str::to_string))
        .collect();
    let autodetected = match crate::editor_settings::autodetect_after_load(s, &added) {
        Ok(a) => a,
        Err(e) => {
            warnings.push(format!("autodetect after load added nothing: {e}"));
            None
        }
    };
    let mut out = json!({"queries": results, "refreshed": refresh, "warnings": warnings});
    if let Some(a) = autodetected {
        out["autodetected"] = a;
    }
    Ok(out)
}

/// Why each partition of `parts` that is neither M nor a range cannot be reloaded from the table's
/// query.
fn not_reloadable(parts: &[bicraft_model::Partition]) -> String {
    parts
        .iter()
        .filter(|x| !is_m(&x.source_type) && !is_range(x))
        .map(|x| {
            let st = x.source_type.as_str();
            if st.eq_ignore_ascii_case("calculated") {
                format!(
                    "partition `{}` is a DAX (calculated) partition, its rows computed by its DAX \
                     expression, not by the query (Power BI keeps a calculated table to its one DAX \
                     partition)",
                    x.name
                )
            } else if st.eq_ignore_ascii_case("entity") {
                format!(
                    "partition `{}` is an entity partition, its rows read from another semantic \
                     model or a lakehouse that BIcraft does not read",
                    x.name
                )
            } else {
                format!(
                    "partition `{}` is a `{st}` partition, which BIcraft does not load",
                    x.name
                )
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Writes `m` as table `name`'s M partition text (the reload checks and loads it).
/// Whether `part` is an incremental refresh range (`policyRange`): the table's query over its
/// `start`..`end` (docs/formats/model-objects.md, "Incremental refresh policy").
fn is_range(part: &bicraft_model::Partition) -> bool {
    part.source_type.eq_ignore_ascii_case("policyRange")
}

/// `#datetime(y, m, d, h, mi, s)` of an ISO date or date-time (`2024-01-01`,
/// `2024-01-01T00:00:00`), as a range partition's `start` and `end` hold them.
fn datetime_literal(text: &str) -> Option<String> {
    let (date, time) = text.trim().split_once('T').unwrap_or((text.trim(), "00:00:00"));
    let d: Vec<u32> = date.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let t: Vec<u32> = time
        .trim_end_matches('Z')
        .split(':')
        .map(|x| x.split('.').next().and_then(|n| n.parse().ok()))
        .collect::<Option<_>>()?;
    let (&[y, mo, da], &[h, mi, se, ..]) = (d.as_slice(), t.as_slice()) else {
        return None;
    };
    ((1..=9999).contains(&y)
        && (1..=12).contains(&mo)
        && (1..=31).contains(&da)
        && h < 24
        && mi < 60
        && se < 60)
        .then(|| format!("#datetime({y}, {mo}, {da}, {h}, {mi}, {se})"))
}

/// Query `m` over range partition `part`: `RangeStart` and `RangeEnd` bound to its start and
/// end in a `let` around the query, so the query's filter reads them instead of the model's
/// parameters (M resolves a name in the enclosing `let` first).
fn range_query(m: &str, part: &bicraft_model::Partition) -> Result<String, String> {
    let bound = |key: &str| {
        part.source_extra
            .get(key)
            .and_then(Value::as_str)
            .and_then(datetime_literal)
            .ok_or_else(|| {
                format!(
                    "range partition `{}` has no readable `{key}` date: BIcraft cannot reload it",
                    part.name
                )
            })
    };
    let (start, end) = (bound("start")?, bound("end")?);
    Ok(format!(
        "let\n    RangeStart = {start},\n    RangeEnd = {end},\n    #\"Range rows\" =\n{m}\nin\n    #\"Range rows\""
    ))
}

/// The table's incremental refresh policy keeps its query as `sourceExpression`: it follows the
/// query written (as a text, or as lines when it held lines).
fn set_policy_source(s: &mut Session, name: &str, m: &str) {
    let Some(src) = s
        .model
        .as_mut()
        .and_then(|x| x.tables.iter_mut().find(|t| t.name == name))
        .and_then(|t| t.extra.get_mut("refreshPolicy"))
        .and_then(Value::as_object_mut)
        .and_then(|p| p.get_mut("sourceExpression"))
    else {
        return;
    };
    *src = if src.is_array() {
        json!(m.lines().collect::<Vec<_>>())
    } else {
        json!(m)
    };
}

/// Writes `m` as table `name`'s M partition text (the reload checks and loads it).
fn set_partition_text(s: &mut Session, name: &str, m: &str) -> Result<(), String> {
    let t = s
        .model
        .as_mut()
        .and_then(|x| x.tables.iter_mut().find(|t| t.name == name))
        .ok_or_else(|| format!("no table named `{name}`"))?;
    let ranged = crate::refresh_ranges::ranged(t);
    match t.partitions.iter_mut().find(|x| is_m(&x.source_type)) {
        Some(part) => part.expression = Some(m.to_string()),
        // (the policy has the query of a table of ranges alone)
        None if ranged => {}
        None => return Err(format!("table `{name}` has no M partition")),
    }
    s.dirty = true;
    Ok(())
}

/// Reloads table `name` from its M partitions: its columns follow the query's, its partitions
/// keep their names, modes and properties. A table of several partitions runs each one's query
/// (the first last, so its columns' order and types win); they must give the same columns, and
/// `rows` is their sum.
fn reload_table(s: &mut Session, p: &Value, name: &str) -> Result<Value, String> {
    let table = s
        .model
        .as_ref()
        .and_then(|x| x.tables.iter().find(|t| t.name == name))
        .filter(|t| !t.partitions.is_empty())
        .ok_or_else(|| format!("no table named `{name}`"))?;
    let old = table.partitions.clone();
    let mut rows: u64 = 0;
    let mut first_columns: Option<(String, Vec<String>)> = None;
    let mut last = Value::Null;
    // the table's query, which its incremental refresh ranges run
    let query = table_query(table);
    for part in old.iter().rev() {
        let m = if is_range(part) {
            let q = query
                .as_deref()
                .ok_or_else(|| format!("table `{name}` has no M partition whose query its ranges run"))?;
            range_query(q, part)?
        } else {
            part.expression
                .clone()
                .ok_or_else(|| format!("partition `{}` of table `{name}` has no query", part.name))?
        };
        let mut call = json!({"name": name, "m": m});
        for k in ["data_root", "allow_connectors"] {
            if let Some(v) = p.get(k) {
                call[k] = v.clone();
            }
        }
        let v = crate::pbix_struct::import(s, &call, true, true).map_err(|e| {
            if old.len() > 1 {
                format!("partition `{}`: {e}", part.name)
            } else {
                e
            }
        })?;
        rows = rows.saturating_add(v["rows"].as_u64().unwrap_or(0));
        let mut cols: Vec<String> = v["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["name"].as_str())
            .map(str::to_lowercase)
            .collect();
        cols.sort();
        if let Some((other, seen)) = &first_columns {
            if *seen != cols {
                return Err(format!(
                    "partitions `{}` and `{other}` give different columns: every partition of a \
                     table gives the same columns",
                    part.name
                ));
            }
        } else {
            first_columns = Some((part.name.clone(), cols));
        }
        last = v;
    }
    if let Some(t) = s
        .model
        .as_mut()
        .and_then(|x| x.tables.iter_mut().find(|t| t.name == name))
    {
        t.partitions = old;
    }
    last["rows"] = json!(rows);
    Ok(last)
}
