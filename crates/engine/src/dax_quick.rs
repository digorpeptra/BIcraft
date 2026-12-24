//! The DAX query view's quick queries as commands (G190, docs/desktop.md "Right-click menus"):
//! `daxq.quick_query` writes the query a table's, a column's or a measure's menu in the view's
//! Data pane runs (a table's first 100 rows, a column's distinct values, a measure's value, a
//! table's measures defined, a measure defined with the measures it references), and
//! `daxq.column_statistics` a column's statistics (rows, distinct values, blanks, and for a number
//! or date column its smallest and largest value, for a number its average and standard
//! deviation; BIcraft's own choice of figures). A user-defined function's kinds are in
//! [`crate::udf_quick`]. Both only write the query from the model, so the
//! CLI and MCP get the text the menu puts in a new tab; `dax.evaluate` runs it. Nothing is
//! changed.
//! Role: create dax-expression query

use bicraft_model::DataType;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};

/// The kinds of `daxq.quick_query`.
pub(crate) const KINDS: &[&str] = &[
    "top_rows",
    "distinct_values",
    "evaluate_measure",
    "define_measures",
    "define_with_references",
    "evaluate_function",
    "define_function",
    "define_function_with_references",
    "define_functions",
    "define_new_function",
];

/// `'Sales'`: a table name as the queries write it (always quoted, as the view inserts it).
fn quote_table(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

/// `[Amount]`.
fn bracket(n: &str) -> String {
    format!("[{}]", n.replace(']', "]]"))
}

/// `'Sales'[Amount]`.
fn column_ref(t: &str, c: &str) -> String {
    format!("{}{}", quote_table(t), bracket(c))
}

/// The model's table `name` (its name as the model has it) and its column `column`'s name and
/// type, when given.
fn find(
    s: &Session,
    table: &str,
    column: Option<&str>,
) -> Result<(String, Option<(String, DataType)>), String> {
    let m = crate::commands::model(s)?;
    let t = m
        .tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(table))
        .ok_or_else(|| format!("no table named `{table}`"))?;
    let col = match column {
        None => None,
        Some(c) => {
            let x = t
                .columns
                .iter()
                .find(|x| !x.is_row_number() && x.name.eq_ignore_ascii_case(c))
                .ok_or_else(|| format!("table `{}` has no column `{c}`", t.name))?;
            Some((x.name.clone(), x.data_type))
        }
    };
    Ok((t.name.clone(), col))
}

/// `daxq.quick_query {kind, table?, column?, measure?, function?}`.
pub(crate) fn quick_query(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "table", "column", "measure", "function"])?;
    let kind = str_param(p, "kind")?;
    let table = opt_str(p, "table")?;
    let column = opt_str(p, "column")?;
    let measure = opt_str(p, "measure")?;
    fn need<'a>(kind: &str, what: Option<&'a str>, name: &str) -> Result<&'a str, String> {
        what.ok_or_else(|| format!("kind `{kind}` needs `{name}`"))
    }
    let query = match kind {
        "top_rows" => {
            let (t, _) = find(s, need(kind, table, "table")?, None)?;
            format!("EVALUATE\n    TOPN(100, {})\n", quote_table(&t))
        }
        "distinct_values" => {
            let (t, c) = find(
                s,
                need(kind, table, "table")?,
                Some(need(kind, column, "column")?),
            )?;
            let c = column_ref(&t, &c.map(|(n, _)| n).unwrap_or_default());
            format!("EVALUATE\n    DISTINCT({c})\nORDER BY {c}\n")
        }
        "evaluate_measure" => {
            let m = crate::commands::model(s)?;
            let (ti, mi) = crate::edit::measure_position(m, need(kind, measure, "measure")?)?;
            let name = m
                .tables
                .get(ti)
                .and_then(|t| t.measures.get(mi))
                .map(|x| x.name.clone())
                .unwrap_or_default();
            format!(
                "EVALUATE\n    ROW(\"{}\", {})\n",
                name.replace('"', "\"\""),
                bracket(&name)
            )
        }
        "define_measures" => {
            let r = crate::dax_define::dax_define_query(s, &json!({"table": need(kind, table, "table")?}))?;
            r.get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        }
        "define_with_references" => {
            let r = crate::dax_define::dax_define_query(
                s,
                &json!({"measure": need(kind, measure, "measure")?, "references": true}),
            )?;
            r.get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        }
        k if crate::udf_quick::KINDS.contains(&k) => {
            crate::udf_quick::query(crate::commands::model(s)?, k, opt_str(p, "function")?)?
        }
        other => {
            return Err(format!("unknown kind `{other}`: one of {}", KINDS.join(", ")));
        }
    };
    Ok(json!({"kind": kind, "query": query}))
}

/// `daxq.column_statistics {table, column}`.
pub(crate) fn column_statistics(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "column"])?;
    let (t, c) = find(s, str_param(p, "table")?, Some(str_param(p, "column")?))?;
    let Some((c, ty)) = c else {
        return Err("internal: no column".into());
    };
    let r = column_ref(&t, &c);
    let mut figures = vec![
        ("Rows", format!("COUNTROWS({})", quote_table(&t))),
        ("Distinct values", format!("DISTINCTCOUNT({r})")),
        ("Blank rows", format!("COUNTBLANK({r})")),
    ];
    let number = matches!(ty, DataType::Int64 | DataType::Double | DataType::Decimal);
    if number || ty == DataType::DateTime {
        figures.push(("Min", format!("MIN({r})")));
        figures.push(("Max", format!("MAX({r})")));
    }
    if number {
        figures.push(("Average", format!("AVERAGE({r})")));
        figures.push(("Standard deviation", format!("STDEV.P({r})")));
    }
    let row = figures
        .iter()
        .map(|(name, e)| format!("        \"{name}\", {e}"))
        .collect::<Vec<_>>()
        .join(",\n");
    let query = format!("EVALUATE\n    ROW(\n{row}\n    )\n");
    Ok(json!({
        "table": t,
        "column": c,
        "statistics": figures.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "query": query,
    }))
}
