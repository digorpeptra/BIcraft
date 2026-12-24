//! The quick queries of a DAX user-defined function (`daxq.quick_query`'s function kinds, G97):
//! evaluate it, define and evaluate it, the same with the functions it calls, define every
//! function of the model, define a new one. The menu is the one the "DAX user-defined functions"
//! page of the DAX reference lists for a function in the DAX query view.
//!
//! A function needs arguments to run: an optional parameter is left out, the others get a value
//! of their type, or an object of the model for a reference ([`argument`]), to be replaced by the
//! reader's own. The query is only written; nothing is changed.
//! Role: create dax-expression query

use bicraft_dax::udf::{self, UdfParam, UdfSignature};
use bicraft_model::{DataType, SemanticModel, Table};
use serde_json::Value;

/// Most functions one query defines.
const MAX_FUNCTIONS: usize = 10_000;
/// A query's indentation, and that of a definition's text.
const INDENT: &str = "    ";

/// The kinds of `daxq.quick_query` that take a `function`, or none.
pub(crate) const KINDS: &[&str] = &[
    "evaluate_function",
    "define_function",
    "define_function_with_references",
    "define_functions",
    "define_new_function",
];

struct Function {
    name: String,
    expression: String,
    description: String,
}

fn functions(m: &SemanticModel) -> Vec<Function> {
    m.extra
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(Function {
                name: f.get("name").and_then(Value::as_str)?.to_string(),
                expression: f.get("expression").and_then(udf::expression_text)?,
                description: f
                    .get("description")
                    .and_then(udf::expression_text)
                    .unwrap_or_default(),
            })
        })
        .take(MAX_FUNCTIONS)
        .collect()
}

fn find<'f>(all: &'f [Function], name: &str) -> Result<&'f Function, String> {
    all.iter()
        .find(|f| f.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("the model has no user-defined function `{name}`"))
}

/// The functions `f` calls, transitively, each after the ones it calls, `f` last (a cycle is
/// walked once; iterative, so a long chain cannot exhaust the stack).
fn with_references<'f>(m: &SemanticModel, all: &'f [Function], f: &'f Function) -> Vec<&'f Function> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let mut stack = vec![(f, false)];
    while let Some((f, expanded)) = stack.pop() {
        if expanded {
            out.push(f);
            continue;
        }
        if !seen.insert(f.name.to_lowercase()) {
            continue;
        }
        stack.push((f, true));
        for name in udf::called_functions(m, &f.expression).into_iter().rev() {
            if let Ok(g) = find(all, &name) {
                stack.push((g, false));
            }
        }
    }
    out
}

/// `FUNCTION Name = …` with its doc comment above, indented.
fn definition(f: &Function) -> String {
    let mut out = String::new();
    for l in f.description.lines() {
        out.push_str(format!("{INDENT}/// {l}").trim_end());
        out.push('\n');
    }
    out.push_str(&format!(
        "{INDENT}FUNCTION {} = {}\n",
        f.name,
        f.expression.trim()
    ));
    out
}

fn quote_table(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

/// A visible table with a visible column, else any table (row numbers do not count).
fn sample_table(m: &SemanticModel) -> Option<&Table> {
    m.tables
        .iter()
        .find(|t| !t.is_hidden && t.columns.iter().any(|c| !c.is_hidden && !c.is_row_number()))
        .or_else(|| m.tables.first())
}

/// A number column first: what most functions over a column add up.
fn sample_column(m: &SemanticModel) -> Option<String> {
    let all = || {
        m.tables.iter().flat_map(|t| {
            t.columns
                .iter()
                .filter(|c| !c.is_row_number())
                .map(move |c| (t, c))
        })
    };
    let number = |t: DataType| matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal);
    all()
        .find(|(t, c)| !t.is_hidden && !c.is_hidden && number(c.data_type))
        .or_else(|| all().find(|(t, c)| !t.is_hidden && !c.is_hidden))
        .or_else(|| all().next())
        .map(|(t, c)| crate::edit::dax_column(&t.name, &c.name))
}

/// What a call passes for a parameter without a default.
fn argument(m: &SemanticModel, f: &str, p: &UdfParam) -> Result<String, String> {
    let need = |what: &str, found: Option<String>| {
        found.ok_or_else(|| {
            format!(
                "`{f}` cannot be evaluated: its parameter `{}` takes {what} and the model has none",
                p.name
            )
        })
    };
    let table = || sample_table(m).map(|t| quote_table(&t.name));
    match p.kind.as_str() {
        "TABLE" | "TABLEREF" => need("a table", table()),
        "COLUMNREF" => need("a column", sample_column(m)),
        "MEASUREREF" => need(
            "a measure",
            m.tables
                .iter()
                .flat_map(|t| &t.measures)
                .next()
                .map(|x| crate::edit::dax_measure(&x.name)),
        ),
        "CALENDARREF" => need(
            "a calendar",
            m.tables
                .iter()
                .filter_map(|t| t.extra.get("calendars").and_then(Value::as_array))
                .flatten()
                .find_map(|c| c.get("name").and_then(Value::as_str))
                .map(quote_table),
        ),
        "ANYREF" => need("a reference", sample_column(m).or_else(table)),
        _ => Ok(match p.subtype.as_deref() {
            Some("STRING") => "\"text\"",
            Some("BOOLEAN") => "TRUE()",
            Some("DATETIME") => "DATE(2025, 1, 1)",
            _ => "1",
        }
        .to_string()),
    }
}

/// `Name(arguments)`: the parameters after the last one that needs an argument left out, an
/// optional one before it left empty.
fn call(m: &SemanticModel, f: &Function, sig: &UdfSignature) -> Result<String, String> {
    let args: Vec<String> = sig
        .params
        .iter()
        .take(sig.min_args())
        .map(|p| match p.default {
            Some(_) => Ok(String::new()),
            None => argument(m, &f.name, p),
        })
        .collect::<Result<_, _>>()?;
    Ok(format!("{}({})", f.name, args.join(", ")))
}

/// `EVALUATE` of a call: the table itself, or a row of the scalar.
fn evaluate(m: &SemanticModel, f: &Function) -> Result<String, String> {
    let sig = udf::parse_function(&f.expression).map_err(|d| {
        format!(
            "function `{}` does not parse: {}",
            f.name,
            d.first().map(|d| d.message.as_str()).unwrap_or_default()
        )
    })?;
    let call = call(m, f, &sig)?;
    let expanded = udf::inline_calls(&call, m).ok().flatten();
    let table = expanded.is_some_and(|x| {
        let cx = bicraft_dax::Context {
            model: Some(m),
            table: None,
        };
        bicraft_dax::validate(&x, &cx).result_type == Some(bicraft_dax::types::ValueType::Table)
    });
    Ok(if table {
        format!("EVALUATE\n{INDENT}{call}\n")
    } else {
        format!("EVALUATE\n{INDENT}ROW(\"{}\", {call})\n", f.name)
    })
}

/// The query of `kind` (one of [`KINDS`]) on `function`.
pub(crate) fn query(m: &SemanticModel, kind: &str, function: Option<&str>) -> Result<String, String> {
    let all = functions(m);
    if kind == "define_new_function" {
        let mut n = 1usize;
        let mut name = "NewFunction".to_string();
        while find(&all, &name).is_ok() {
            n = n.saturating_add(1);
            name = format!("NewFunction{n}");
        }
        return Ok(format!(
            "DEFINE\n{INDENT}/// What the function returns\n{INDENT}/// @param {{NUMERIC}} x - what it is given\n\
             {INDENT}FUNCTION {name} = (x : NUMERIC) => x\n\nEVALUATE\n{INDENT}ROW(\"{name}\", {name}(1))\n"
        ));
    }
    if kind == "define_functions" {
        if all.is_empty() {
            return Err("the model has no user-defined function".into());
        }
        let defined: String = all.iter().map(definition).collect();
        // the first one that can run on this model; the definitions are what is asked for
        let run = all
            .iter()
            .find_map(|f| evaluate(m, f).ok())
            .unwrap_or_else(|| format!("EVALUATE\n{INDENT}ROW(\"Functions\", {})\n", all.len()));
        return Ok(format!("DEFINE\n{defined}\n{run}"));
    }
    let name = function.ok_or_else(|| format!("kind `{kind}` needs `function`"))?;
    let f = find(&all, name)?;
    let run = evaluate(m, f)?;
    Ok(match kind {
        "define_function" => format!("DEFINE\n{}\n{run}", definition(f)),
        "define_function_with_references" => {
            let defined: String = with_references(m, &all, f).into_iter().map(definition).collect();
            format!("DEFINE\n{defined}\n{run}")
        }
        _ => run,
    })
}
