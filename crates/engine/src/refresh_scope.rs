//! Refresh scope (gap G130): which tables a refresh covers and what it refreshes.
//!
//! - **Include in report refresh.** The Power Query editor's per-query flag is kept as the
//!   table's `excludeFromModelRefresh` (TMSL and TMDL `excludeFromModelRefresh`, the
//!   `ExcludeFromModelRefresh` column of a PBIX's `Table` rows): the documented model property
//!   that leaves a table out of a refresh of the whole model. Not compared with a file Desktop
//!   saved with the flag off (docs/formats/data-sources.md, *Refresh scope*). `query.set_refresh`
//!   sets it; `model.refresh` and `model.refresh_schema` without `tables` skip such a table (listed
//!   in `skipped`), and refresh it when `tables` names it.
//! - **Schema only.** `model.refresh_schema` reads each query's columns and types without its rows
//!   (`Table.Schema` of `Table.FirstN(query, 0)`, a row limit a source folds) and updates the
//!   table's data columns: a new column is added, a column the query no longer gives is removed
//!   (refused while a relationship uses it), a typed column whose type changed takes the new type.
//!   One edit, one undo step; no rows are loaded.
//! - **Schema and data.** `model.refresh {schema: true}` does the same before loading the rows
//!   (`refresh.rs`, `refresh_pbix.rs`); `model.refresh` alone loads the rows into the columns the
//!   model has (data only).

use bicraft_data::connect::Connectors;
use bicraft_data::{DataType, DateKind, Limits};
use bicraft_model::{SemanticModel, Table};
use serde_json::{Value, json};

use crate::Session;
use crate::edit::{Edit, apply};
use crate::params::{allow, opt_bool, str_param};

/// The table property that leaves a table out of a refresh of the whole model.
pub(crate) const EXCLUDE: &str = "excludeFromModelRefresh";

/// Why a full refresh skips a table left out of report refresh.
pub(crate) const EXCLUDED_REASON: &str =
    "Include in report refresh is off (excludeFromModelRefresh): name the table in `tables` to refresh it";

/// Whether `t` is left out of a refresh of the whole model.
pub(crate) fn excluded(t: &Table) -> bool {
    t.extra.get(EXCLUDE).and_then(Value::as_bool) == Some(true)
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// `query.set_refresh {name, include}`: Include in report refresh of a loaded query.
pub(crate) fn query_set_refresh(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "include"])?;
    let name = str_param(p, "name")?;
    let include = opt_bool(p, "include")?.ok_or("missing parameter `include` (true or false)")?;
    let m = crate::commands::model(s)?;
    let Some(t) = m.tables.iter().find(|t| same(&t.name, name)) else {
        if m.expressions.iter().any(|e| same(&e.name, name)) {
            return Err(format!(
                "query `{name}` is not loaded (Enable load is off): only a query loaded into a table \
                 takes part in a report refresh"
            ));
        }
        return Err(crate::not_found::query(m, name));
    };
    if crate::refresh_policy::table_query(t).is_none() {
        return Err(format!(
            "table `{}` is not loaded by a Power Query (M) query",
            t.name
        ));
    }
    let actual = t.name.clone();
    if excluded(t) != include {
        return Ok(json!({"query": actual, "include": include, "changed": false}));
    }
    apply(s, &Value::Null, |m| {
        let t = m
            .tables
            .iter_mut()
            .find(|t| t.name == actual)
            .ok_or("internal: table not found")?;
        if include {
            t.extra.remove(EXCLUDE);
        } else {
            t.extra.insert(EXCLUDE.into(), json!(true));
        }
        Ok(Edit::new(
            json!({"query": actual, "include": include, "changed": true}),
        ))
    })
}

/// One column of a query's schema.
#[derive(Debug, Clone)]
pub(crate) struct SchemaColumn {
    pub name: String,
    /// `None`: the query gives no type (`any`).
    pub data_type: Option<DataType>,
    pub date_kind: Option<DateKind>,
}

/// Where a schema refresh reads its queries' sources.
pub(crate) struct Reader<'a> {
    pub root: Option<&'a std::path::Path>,
    pub connectors: Connectors,
    pub privacy: crate::source_settings::UserPrivacy,
}

/// The model type of an M column (`Table.Schema`'s `Kind` and `TypeName`), as a load stores
/// it; `Ok(None)` for `any`.
fn model_type(kind: &str, type_name: &str) -> Result<(Option<DataType>, Option<DateKind>), String> {
    Ok(match kind {
        "any" | "anynonnull" | "null" => (None, None),
        "text" => (Some(DataType::String), None),
        "number" => (
            Some(match type_name {
                "Int64.Type" | "Int32.Type" | "Int16.Type" | "Int8.Type" | "Byte.Type" => DataType::Int64,
                "Currency.Type" => DataType::Decimal,
                _ => DataType::Double,
            }),
            (type_name == "Percentage.Type").then_some(DateKind::Percentage),
        ),
        "date" => (Some(DataType::DateTime), Some(DateKind::Date)),
        "datetime" => (Some(DataType::DateTime), Some(DateKind::DateTime)),
        "datetimezone" => (Some(DataType::DateTime), Some(DateKind::DateTimeZone)),
        "time" => (Some(DataType::DateTime), Some(DateKind::Time)),
        "logical" => (Some(DataType::Boolean), None),
        "duration" => (Some(DataType::Double), Some(DateKind::Duration)),
        other => return Err(format!("columns of type `{other}` cannot be loaded")),
    })
}

fn text_of(v: Option<&bicraft_vertipaq::CellValue>) -> String {
    match v {
        Some(bicraft_vertipaq::CellValue::Text(t)) => t.clone(),
        _ => String::new(),
    }
}

/// The columns query `expr` of table `table` gives, read without its rows.
pub(crate) fn query_schema(
    model: &SemanticModel,
    table: &str,
    expr: &str,
    r: &Reader<'_>,
) -> Result<Vec<SchemaColumn>, String> {
    let text =
        format!("let\n    __bicraft_query =\n{expr}\nin\n    Table.Schema(Table.FirstN(__bicraft_query, 0))");
    let mut opts =
        crate::datasrc::source_options(Some(model), &r.privacy, table, expr, r.root, Limits::default());
    opts.connectors = r.connectors.clone();
    let data =
        bicraft_data::m::load_m_with(&text, &opts).map_err(|e| crate::datasrc::describe(&e, r.root))?;
    let col = |n: &str| data.column(n).map(|c| c.values.as_slice()).unwrap_or_default();
    let (names, kinds, types) = (col("Name"), col("Kind"), col("TypeName"));
    let mut out = Vec::with_capacity(names.len());
    for (i, n) in names.iter().enumerate() {
        let name = text_of(Some(n));
        // a model holds no binary column: a load leaves it out
        if text_of(kinds.get(i)) == "binary" {
            continue;
        }
        let (data_type, date_kind) = model_type(&text_of(kinds.get(i)), &text_of(types.get(i)))
            .map_err(|e| format!("column `{name}`: {e}"))?;
        out.push(SchemaColumn {
            name,
            data_type,
            date_kind,
        });
    }
    Ok(out)
}

/// The query whose columns table `t` takes, or why it has none a schema refresh reads.
fn table_query(t: &Table) -> Result<String, String> {
    if t.partitions.is_empty() {
        return Err("no partition".into());
    }
    if let Some(p) = t
        .partitions
        .iter()
        .find(|p| !crate::mquery::is_m(&p.source_type) && !p.source_type.eq_ignore_ascii_case("policyRange"))
    {
        return Err(if p.source_type.eq_ignore_ascii_case("calculated") {
            "a calculated table's columns follow its DAX expression".to_string()
        } else {
            format!("partition source `{}` has no Power Query query", p.source_type)
        });
    }
    // (a table read by the ranges of its refresh policy has its query there)
    crate::refresh_policy::table_query(t).ok_or_else(|| "no Power Query (M) partition".to_string())
}

/// What a schema refresh reads: each table's query columns, the tables skipped and why.
pub(crate) struct Plan {
    pub schemas: Vec<(String, Vec<SchemaColumn>)>,
    pub skipped: Vec<Value>,
}

/// Reads the columns of the tables `wanted` names (every table not left out of report refresh
/// when `None`). A query that fails fails the whole read, nothing changed.
pub(crate) fn read(model: &SemanticModel, wanted: Option<&[String]>, r: &Reader<'_>) -> Result<Plan, String> {
    if let Some(w) = wanted {
        for n in w {
            if !model.tables.iter().any(|t| same(&t.name, n)) {
                return Err(crate::not_found::table(model, n));
            }
        }
    }
    let mut out = Plan {
        schemas: Vec::new(),
        skipped: Vec::new(),
    };
    let mut failures = Vec::new();
    for t in &model.tables {
        match wanted {
            Some(w) if !w.iter().any(|n| same(n, &t.name)) => continue,
            None if excluded(t) => {
                out.skipped
                    .push(json!({"table": t.name, "reason": EXCLUDED_REASON}));
                continue;
            }
            _ => {}
        }
        let expr = match table_query(t) {
            Ok(e) => e,
            Err(reason) => {
                // a refresh of the whole model says nothing of calculated tables and groups
                if wanted.is_some() {
                    out.skipped.push(json!({"table": t.name, "reason": reason}));
                }
                continue;
            }
        };
        match query_schema(model, &t.name, &expr, r) {
            Ok(cols) => out.schemas.push((t.name.clone(), cols)),
            Err(e) => failures.push(format!("table '{}': {e}", t.name)),
        }
    }
    if !failures.is_empty() {
        return Err(format!(
            "no column was changed (every query must give its columns): {}",
            failures.join("; ")
        ));
    }
    Ok(out)
}

/// Gives table `name` of `m` the columns `cols`: data columns matched by source column (then
/// name) keep their properties, a typed one takes a new type, new ones are added, those the query
/// no longer gives are removed. Returns `{table, added, removed, retyped}`, or `None` when
/// nothing changed.
pub(crate) fn apply_schema(
    m: &mut SemanticModel,
    name: &str,
    cols: &[SchemaColumn],
) -> Result<Option<Value>, String> {
    let source = |c: &bicraft_model::Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let is_data = |c: &bicraft_model::Column| c.expression.is_none() && !c.is_row_number();
    let t = m
        .tables
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("no table named `{name}`"))?;
    let removed: Vec<String> = t
        .columns
        .iter()
        .filter(|c| is_data(c) && !cols.iter().any(|s| same(&s.name, &source(c))))
        .map(|c| c.name.clone())
        .collect();
    // (an automatic date table goes with its column, `auto_date.rs`)
    let auto = |t: &str| m.table(t).is_some_and(crate::model_props::is_auto_date_table);
    if let Some(r) = m.relationships.iter().filter(|r| !auto(&r.to_table)).find(|r| {
        (same(&r.from_table, name) && removed.iter().any(|d| same(d, &r.from_column)))
            || (same(&r.to_table, name) && removed.iter().any(|d| same(d, &r.to_column)))
    }) {
        return Err(format!(
            "table '{name}': the query no longer gives a column relationship `{}` uses; remove the \
             relationship first",
            r.name
        ));
    }
    let t = m
        .tables
        .iter_mut()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("no table named `{name}`"))?;
    t.columns.retain(|c| !removed.contains(&c.name));
    let mut added = Vec::new();
    let mut retyped = Vec::new();
    for s in cols {
        match t
            .columns
            .iter_mut()
            .find(|c| is_data(c) && same(&source(c), &s.name))
        {
            Some(c) => {
                if let Some(dt) = s.data_type
                    && dt != c.data_type
                {
                    retyped.push(json!({
                        "column": c.name,
                        "from": c.data_type.as_tmsl(),
                        "to": dt.as_tmsl(),
                    }));
                    c.data_type = dt;
                    c.summarize_by = Some(crate::desktop_defaults::default_summarize(dt).to_string());
                }
            }
            None => {
                if t.columns.iter().any(|c| same(&c.name, &s.name)) {
                    return Err(format!(
                        "table '{name}': the query's new column `{}` has the name of a calculated column",
                        s.name
                    ));
                }
                let at = t
                    .columns
                    .iter()
                    .rposition(&is_data)
                    .map_or(0, |i| i.saturating_add(1));
                let c = crate::pbix_struct::new_column(
                    &s.name,
                    s.data_type.unwrap_or(DataType::String),
                    false,
                    s.date_kind,
                );
                t.columns.insert(at.min(t.columns.len()), c);
                added.push(s.name.clone());
            }
        }
    }
    if added.is_empty() && removed.is_empty() && retyped.is_empty() {
        return Ok(None);
    }
    Ok(Some(json!({
        "table": name,
        "added": added,
        "removed": removed,
        "retyped": retyped,
    })))
}

/// Applies `plan` to `m`: `{tables: [changes], unchanged: [names]}`.
pub(crate) fn apply_plan(m: &mut SemanticModel, plan: &Plan) -> Result<(Vec<Value>, Vec<String>), String> {
    let mut changed = Vec::new();
    let mut unchanged = Vec::new();
    for (name, cols) in &plan.schemas {
        match apply_schema(m, name, cols)? {
            Some(v) => changed.push(v),
            None => unchanged.push(name.clone()),
        }
    }
    Ok((changed, unchanged))
}

/// The session's reader for `p` (`data_root`, `allow_connectors`).
pub(crate) fn reader_params(
    s: &Session,
    p: &Value,
) -> Result<(Option<std::path::PathBuf>, Connectors), String> {
    let given_root = crate::datasrc::data_root_param(p)?;
    let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
    let allow_list = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let (conns, _) = crate::refresh::connectors(s, &allow_list, None)?;
    Ok((root, conns))
}

/// `model.refresh_schema {tables?, data_root?, allow_connectors?}`: schema only.
pub(crate) fn model_refresh_schema(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["tables", "data_root", "allow_connectors"])?;
    let wanted = crate::refresh::string_list(p, "tables")?;
    let (root, connectors) = reader_params(s, p)?;
    let r = Reader {
        root: root.as_deref(),
        connectors,
        privacy: s.privacy.clone(),
    };
    let model = crate::commands::model(s)?;
    let plan = read(model, wanted.as_deref(), &r)?;
    let mut probe = model.clone();
    let (changed, unchanged) = apply_plan(&mut probe, &plan)?;
    let mut warnings: Vec<String> = Vec::new();
    if !changed.is_empty() {
        warnings.push(
            "no rows were loaded: a table whose columns changed gets its rows at the next data refresh \
             (model.refresh; on a PBIX, saving reads the new columns' values from the queries)"
                .into(),
        );
    }
    let mut out = json!({
        "tables": changed,
        "unchanged": unchanged,
        "skipped": plan.skipped,
        "rows_loaded": false,
        "warnings": warnings,
    });
    if !changed.is_empty() {
        let v = apply(s, &Value::Null, |m| {
            apply_plan(m, &plan)?;
            Ok(Edit::new(json!({})))
        })?;
        if let Some(d) = v.get("diagnostics") {
            out["diagnostics"] = d.clone();
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "refresh_scope_tests.rs"]
mod tests;
