//! `table.set_aggregations`: Manage aggregations, the user-defined aggregations of an aggregation
//! table (docs/formats/model-objects.md, "User-defined aggregations"). Each column of the
//! aggregation table may summarize a column of a detail table, written as the column's
//! `alternateOf` (`summarization`, `baseColumn` `{table, column}` or `baseTable`, as TMSL and TMDL
//! hold it). The rules are the dialog's validations from Microsoft Learn ("User-defined
//! aggregations"): a detail column of the aggregation column's data type except for Count and
//! Count table rows, which need a whole-number aggregation column; no chained aggregations (a
//! detail table that has aggregations itself, or an aggregation table another table's
//! aggregations already use as detail); no two entries with the same summarization, detail table
//! and detail column; a detail table that is not Import (Learn: DirectQuery). Applying hides the
//! aggregation table, as Desktop's Apply all does, and sets its precedence (TMSL
//! `alternateSourcePrecedence`) when given.
//! Role: edit aggregation column

use std::collections::HashMap;

use bicraft_model::{DataType, Relationship, SemanticModel, Table};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply, dax_column, dax_table, table_index};
use crate::params::{allow, str_param};

/// The summarizations, as the command names them (TMSL's, plus Count table rows).
pub(crate) const SUMMARIZATIONS: &[&str] = &["groupBy", "sum", "min", "max", "count", "countTableRows"];
/// The compatibility level `alternateOf` needs (TOM: 1460).
const LEVEL: u32 = 1460;
/// Most column entries one call sets.
const MAX_ENTRIES: usize = 10_000;

/// A column's mapping: summarization (TMSL spelling, `count` for Count table rows too), detail
/// table, detail column (`None`: Count table rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mapping {
    pub summarization: &'static str,
    pub base_table: String,
    pub base_column: Option<String>,
}

/// The command's name for a summarization typed in any case, with spaces or underscores
/// (`Group by`, `count_table_rows`); `Ok(None)`: none (the mapping is removed).
fn parse_summarization(s: &str) -> Result<Option<&'static str>, String> {
    let key: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    if key.is_empty() || key == "none" {
        return Ok(None);
    }
    SUMMARIZATIONS
        .iter()
        .copied()
        .find(|x| x.eq_ignore_ascii_case(&key))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "unknown summarization `{s}` (expected groupBy, sum, min, max, count, \
                 countTableRows, or none to remove the column's aggregation)"
            )
        })
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// The mapping a column's `alternateOf` holds (`None`: none, or one BIcraft cannot read).
pub(crate) fn mapping_of(alt: &Value) -> Option<Mapping> {
    let summ = str_of(alt, "summarization").unwrap_or("groupBy");
    let summ = parse_summarization(summ).ok().flatten()?;
    if let Some(bt) = str_of(alt, "baseTable") {
        return Some(Mapping {
            summarization: "countTableRows",
            base_table: bt.to_string(),
            base_column: None,
        });
    }
    let (table, column) = match alt.get("baseColumn")? {
        Value::String(s) => crate::edit::parse_column_ref(s).ok()?,
        o @ Value::Object(_) => (
            str_of(o, "table")?.to_string(),
            str_of(o, "column").or_else(|| str_of(o, "name"))?.to_string(),
        ),
        _ => return None,
    };
    Some(Mapping {
        summarization: summ,
        base_table: table,
        base_column: Some(column),
    })
}

/// The `alternateOf` object of a mapping, as TMSL holds it.
fn alternate_of(m: &Mapping) -> Value {
    match &m.base_column {
        None => json!({"baseTable": m.base_table, "summarization": "count"}),
        Some(c) => json!({
            "baseColumn": {"table": m.base_table, "column": c},
            "summarization": m.summarization,
        }),
    }
}

/// The mapping as the command's results and the snapshot give it.
pub(crate) fn mapping_json(m: &Mapping) -> Value {
    json!({
        "summarization": m.summarization,
        "base_table": m.base_table,
        "base_column": m.base_column,
    })
}

/// Whether a table has a column with an aggregation.
fn has_aggregations(t: &Table) -> bool {
    t.columns.iter().any(|c| c.extra.contains_key("alternateOf"))
}

/// One entry of `columns`: the column and its new mapping (`None`: removed).
fn parse_entry(e: &Value) -> Result<(String, Option<Mapping>), String> {
    let column = e
        .get("column")
        .and_then(Value::as_str)
        .ok_or("each entry of `columns` needs a string `column`")?;
    allow(e, &["column", "summarization", "base_table", "base_column"])
        .map_err(|x| format!("column `{column}`: {x}"))?;
    let text = |k: &str| match e.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("column `{column}`: `{k}` must be a string")),
    };
    let summ = match text("summarization")? {
        None => None,
        Some(s) => parse_summarization(&s).map_err(|x| format!("column `{column}`: {x}"))?,
    };
    let Some(summ) = summ else {
        return Ok((column.to_string(), None));
    };
    let base_table = text("base_table")?;
    let base_column = text("base_column")?;
    let Some(bt) = base_table else {
        return Err(format!(
            "column `{column}`: {} needs a detail table (`base_table`)",
            label(summ)
        ));
    };
    match (summ, base_column) {
        ("countTableRows", Some(_)) => Err(format!(
            "column `{column}`: Count table rows counts the detail table's rows: give no detail \
             column (`base_column`)"
        )),
        ("countTableRows", None) => Ok((
            column.to_string(),
            Some(Mapping {
                summarization: summ,
                base_table: bt,
                base_column: None,
            }),
        )),
        (_, None) => Err(format!(
            "column `{column}`: {} needs a detail column (`base_column`)",
            label(summ)
        )),
        (_, Some(bc)) => Ok((
            column.to_string(),
            Some(Mapping {
                summarization: summ,
                base_table: bt,
                base_column: Some(bc),
            }),
        )),
    }
}

/// A summarization's name as Desktop's dialog shows it.
pub(crate) fn label(summ: &str) -> &'static str {
    match summ {
        "groupBy" => "Group by",
        "sum" => "Sum",
        "min" => "Min",
        "max" => "Max",
        "count" => "Count",
        _ => "Count table rows",
    }
}

fn type_name(t: DataType) -> &'static str {
    t.as_tmsl().unwrap_or("unknown")
}

/// Why a table's mappings break the dialog's rules (`None`: they follow them). `agg` is the
/// aggregation table's index; `rows` its columns' mappings in column order.
fn refusal(m: &SemanticModel, agg: usize, rows: &[(String, DataType, Mapping)]) -> Option<String> {
    let at = m.tables.get(agg)?;
    let an = dax_table(&at.name);
    if !rows.is_empty() {
        // chained: another table's aggregations use this one as detail
        for t in &m.tables {
            if t.name.eq_ignore_ascii_case(&at.name) {
                continue;
            }
            for c in &t.columns {
                if let Some(x) = c.extra.get("alternateOf").and_then(mapping_of)
                    && x.base_table.eq_ignore_ascii_case(&at.name)
                {
                    return Some(format!(
                        "{an} is the detail table of {}'s aggregations: chained aggregations are \
                         not allowed",
                        dax_column(&t.name, &c.name)
                    ));
                }
            }
        }
    }
    let mut seen: HashMap<(&str, String, Option<String>), &str> = HashMap::new();
    for (col, ty, x) in rows {
        let here = dax_column(&at.name, col);
        let what = label(x.summarization);
        let Ok(bi) = table_index(m, &x.base_table) else {
            return Some(format!("{here}: no table named `{}`", x.base_table));
        };
        let Some(bt) = m.tables.get(bi) else {
            return Some(format!("{here}: no table named `{}`", x.base_table));
        };
        let bn = dax_table(&bt.name);
        if bi == agg {
            return Some(format!(
                "{here}: the detail table must be another table than the aggregation table {an}"
            ));
        }
        if has_aggregations(bt) {
            return Some(format!(
                "{here}: {bn} has aggregations itself: chained aggregations are not allowed"
            ));
        }
        let mode = crate::storage_mode::table_mode(m, bt);
        if mode == "import" {
            return Some(format!(
                "{here}: the detail table {bn} is Import; a detail table must be DirectQuery \
                 (table.set_storage_mode)"
            ));
        }
        match &x.base_column {
            None => {
                if *ty != DataType::Int64 {
                    return Some(format!(
                        "{here}: {what} needs a whole number column, not {}",
                        type_name(*ty)
                    ));
                }
            }
            Some(bc) => {
                let Some(base) = bt
                    .columns
                    .iter()
                    .find(|c| !c.is_row_number() && c.name.eq_ignore_ascii_case(bc))
                else {
                    return Some(format!("{here}: {bn} has no column named `{bc}`"));
                };
                if x.summarization == "count" {
                    if *ty != DataType::Int64 {
                        return Some(format!(
                            "{here}: {what} needs a whole number column, not {}",
                            type_name(*ty)
                        ));
                    }
                } else if base.data_type != *ty {
                    return Some(format!(
                        "{here}: {what} needs a detail column of the same data type: {} is {}, {} \
                         is {}",
                        dax_column(&at.name, col),
                        type_name(*ty),
                        dax_column(&bt.name, &base.name),
                        type_name(base.data_type)
                    ));
                }
            }
        }
        let key = (
            x.summarization,
            bt.name.to_lowercase(),
            x.base_column.as_ref().map(|c| c.to_lowercase()),
        );
        if let Some(other) = seen.insert(key, col) {
            return Some(format!(
                "{here} and {} have the same summarization, detail table and detail column: \
                 duplicate aggregations are not allowed",
                dax_column(&at.name, other)
            ));
        }
    }
    None
}

/// What to say of the relationships of the aggregation table `name` (its mappings `rows`) whose column no Group by entry
/// maps, where a detail table is related to the same table: nothing in the model says that both hold the same key, and a ship
/// date beside an order date gives other values by month than the detail table.
fn unmapped_keys(m: &SemanticModel, name: &str, rows: &[(String, DataType, Mapping)]) -> Vec<String> {
    let is = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mapped = |column: &str| {
        rows.iter()
            .any(|(c, _, x)| is(c, column) && x.summarization == "groupBy")
    };
    let of = |r: &&Relationship| r.is_active && is(&r.from_table, name) && !mapped(&r.from_column);
    let mut out = Vec::new();
    for r in m.relationships.iter().filter(of) {
        let detail = m.relationships.iter().find(|d| {
            d.is_active
                && is(&d.to_table, &r.to_table)
                && rows.iter().any(|(_, _, x)| is(&x.base_table, &d.from_table))
        });
        let Some(d) = detail else { continue };
        out.push(format!(
            "{} is related to {} and has no groupBy entry: nothing says that it holds the same key as {}, by which \
             the detail table is related. If it holds another one (a ship date beside an order date), a visual by {} \
             shows other values than the detail table; map it with groupBy, and BIcraft reads the detail table where \
             the two differ",
            dax_column(&r.from_table, &r.from_column),
            dax_table(&r.to_table),
            dax_column(&d.from_table, &d.from_column),
            dax_table(&r.to_table),
        ));
    }
    out
}

/// `table.set_aggregations`.
pub(crate) fn table_set_aggregations(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "columns", "precedence"])?;
    let table = str_param(p, "table")?;
    let entries = p
        .get("columns")
        .and_then(Value::as_array)
        .ok_or("missing array parameter `columns`")?;
    if entries.len() > MAX_ENTRIES {
        return Err(format!("at most {MAX_ENTRIES} entries in `columns`"));
    }
    let precedence = match p.get("precedence") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| *n >= 0)
                .ok_or("`precedence` must be a whole number from 0")?,
        ),
    };
    let parsed = entries.iter().map(parse_entry).collect::<Result<Vec<_>, _>>()?;
    apply(s, p, |m| {
        let ti = table_index(m, table)?;
        let t = m.tables.get(ti).ok_or("internal: table index out of range")?;
        let name = t.name.clone();
        // the table's mappings after the change, in column order
        let mut next: Vec<Option<Mapping>> = t
            .columns
            .iter()
            .map(|c| c.extra.get("alternateOf").and_then(mapping_of))
            .collect();
        let mut touched = vec![false; next.len()];
        for (col, new) in &parsed {
            let ci = t
                .columns
                .iter()
                .position(|c| !c.is_row_number() && c.name.eq_ignore_ascii_case(col))
                .ok_or_else(|| crate::not_found::column(t, col))?;
            let (Some(slot), Some(flag)) = (next.get_mut(ci), touched.get_mut(ci)) else {
                return Err("internal: column index out of range".into());
            };
            if *flag {
                return Err(format!("column `{col}` is given twice in `columns`"));
            }
            *flag = true;
            slot.clone_from(new);
        }
        let rows: Vec<(String, DataType, Mapping)> = t
            .columns
            .iter()
            .zip(&next)
            .filter_map(|(c, x)| x.clone().map(|x| (c.name.clone(), c.data_type, x)))
            .collect();
        if let Some(why) = refusal(m, ti, &rows) {
            return Err(why);
        }
        let mut notes = Vec::new();
        if !rows.is_empty()
            && let Some(l) = m.compatibility_level
            && l < LEVEL
        {
            m.compatibility_level = Some(LEVEL);
            notes.push(format!("the compatibility level was raised from {l} to {LEVEL}"));
        }
        notes.extend(unmapped_keys(m, &name, &rows));
        let t = m.tables.get_mut(ti).ok_or("internal: table index out of range")?;
        for ((c, x), was) in t.columns.iter_mut().zip(&next).zip(&touched) {
            if !*was {
                continue;
            }
            match x {
                Some(x) => {
                    c.extra.insert("alternateOf".into(), alternate_of(x));
                }
                None => {
                    c.extra.remove("alternateOf");
                }
            }
        }
        if let Some(n) = precedence {
            if n == 0 {
                t.extra.remove("alternateSourcePrecedence");
            } else {
                t.extra.insert("alternateSourcePrecedence".into(), json!(n));
            }
        }
        // Desktop's Apply all hides the aggregation table (Learn: aggregation tables are hidden)
        let hide = !rows.is_empty() && !t.is_hidden;
        if hide {
            t.is_hidden = true;
            notes.push(format!(
                "{} is hidden, as Power BI Desktop hides an aggregation table",
                dax_table(&name)
            ));
        }
        let mut columns = Map::new();
        for (c, _, x) in &rows {
            columns.insert(c.clone(), mapping_json(x));
        }
        let mut edit = Edit::new(json!({
            "table": name,
            "aggregations": columns,
            "precedence": t.extra.get("alternateSourcePrecedence").cloned().unwrap_or(json!(0)),
            "hidden": t.is_hidden,
        }));
        edit.notes = notes;
        Ok(edit)
    })
}
