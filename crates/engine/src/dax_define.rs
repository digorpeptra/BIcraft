//! `dax.apply_define`: the DAX query view's "Update model" (Power BI Desktop's CodeLens above a
//! query's `DEFINE MEASURE`, and its "Update model with changes" button; Microsoft Learn, "DAX
//! query view"). The query is parsed with `bicraft-dax`; each `MEASURE Table[Name] = …` of its
//! DEFINE block (or the ones named) becomes a model measure: added when the model has none of that
//! name, its expression replaced when it has one in that table. Each `FUNCTION Name = ( … ) => …`
//! becomes a user-defined function the same way (`crate::udf::put_function`). Every change is one
//! edit (one undo step) through [`crate::edit::apply`], so the expressions are validated against
//! the model with the other changes made, and nothing changes on an error.

use bicraft_dax::Severity;
use bicraft_dax::ast::Define;
use bicraft_model::Measure;
use serde_json::{Value, json};

use crate::Session;
use crate::edit::{self, Edit};
use crate::params::{allow, str_param};

/// Most measures one call applies.
const MAX_MEASURES: usize = 10_000;

/// One `DEFINE MEASURE` of the query: its table, name and expression text.
struct Defined {
    table: String,
    name: String,
    expression: String,
}

/// One `DEFINE FUNCTION` of the query: its name, its definition (`( params ) => body`) and the
/// `///` comment above it (empty without one).
struct DefinedFunction {
    name: String,
    expression: String,
    doc: String,
}

/// The query's `DEFINE MEASURE` and `DEFINE FUNCTION` entries, in order; an error for a query
/// that does not parse.
fn defined(query: &str) -> Result<(Vec<Defined>, Vec<DefinedFunction>), String> {
    let (parsed, diags) = bicraft_dax::parse_query(query);
    let errors: Vec<String> = diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .take(5)
        .map(|d| format!("line {}, column {}: {}", d.line, d.column, d.message))
        .collect();
    let parsed = match parsed {
        Some(q) if errors.is_empty() => q,
        _ => {
            return Err(format!(
                "the query does not parse, nothing was changed: {}",
                if errors.is_empty() {
                    "no DEFINE or EVALUATE".to_string()
                } else {
                    errors.join("; ")
                }
            ));
        }
    };
    let mut out = Vec::new();
    let mut functions = Vec::new();
    for d in &parsed.defines {
        if let Define::Function {
            name,
            name_span,
            body_span,
            span,
            ..
        } = d
        {
            // the definition runs from the `=` after the name to the end of the body
            let text = query
                .get(name_span.end..body_span.end)
                .ok_or_else(|| format!("internal: the definition of function `{name}` is out of the query"))?
                .trim_start();
            let text = text.strip_prefix('=').unwrap_or(text).trim();
            functions.push(DefinedFunction {
                name: name.clone(),
                expression: text.to_string(),
                doc: bicraft_daxlang::doc_above(query, span.start),
            });
            continue;
        }
        if let Define::Measure {
            table,
            name,
            expr_span,
            ..
        } = d
        {
            let text = query
                .get(expr_span.start..expr_span.end)
                .ok_or_else(|| format!("internal: the expression of measure `{name}` is out of the query"))?;
            out.push(Defined {
                table: table.clone(),
                name: name.clone(),
                expression: text.trim().to_string(),
            });
        }
    }
    Ok((out, functions))
}

/// The names of `key` (`measures` or `functions`), when given: a list of strings.
fn wanted(p: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("`{key}` must be a list of {} names", key.trim_end_matches('s')))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(format!(
            "`{key}` must be a list of {} names",
            key.trim_end_matches('s')
        )),
    }
}

/// `dax.apply_define {query, measures?, functions?, force?}`.
pub(crate) fn dax_apply_define(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["query", "measures", "functions", "force"])?;
    let query = str_param(p, "query")?;
    let (all, all_functions) = defined(query)?;
    if all.is_empty() && all_functions.is_empty() {
        return Err(
            "the query defines no measure or function (DEFINE MEASURE Table[Name] = …, DEFINE FUNCTION \
             Name = ( … ) => …)"
                .into(),
        );
    }
    let (want_measures, want_functions) = (wanted(p, "measures")?, wanted(p, "functions")?);
    let named = want_measures.is_some() || want_functions.is_some();
    // neither list: everything the query defines; else each list picks of its kind
    let pick = |names: Option<Vec<String>>, key: &str, what: &str| -> Result<Option<Vec<String>>, String> {
        match names {
            Some(n) if n.is_empty() => Err(format!(
                "`{key}` is empty: name the {what}s to apply, or leave it out"
            )),
            Some(n) => Ok(Some(n)),
            None if named => Ok(Some(Vec::new())),
            None => Ok(None),
        }
    };
    let want_measures = pick(want_measures, "measures", "measure")?;
    let want_functions = pick(want_functions, "functions", "function")?;
    let picked: Vec<Defined> = match want_measures {
        None => all,
        Some(names) => {
            for n in &names {
                if !all.iter().any(|d| d.name.eq_ignore_ascii_case(n)) {
                    return Err(format!("the query defines no measure named `{n}`"));
                }
            }
            all.into_iter()
                .filter(|d| names.iter().any(|n| d.name.eq_ignore_ascii_case(n)))
                .collect()
        }
    };
    let functions: Vec<DefinedFunction> = match want_functions {
        None => all_functions,
        Some(names) => {
            for n in &names {
                if !all_functions.iter().any(|d| d.name.eq_ignore_ascii_case(n)) {
                    return Err(format!("the query defines no function named `{n}`"));
                }
            }
            all_functions
                .into_iter()
                .filter(|d| names.iter().any(|n| d.name.eq_ignore_ascii_case(n)))
                .collect()
        }
    };
    if picked.len().saturating_add(functions.len()) > MAX_MEASURES {
        return Err(format!("at most {MAX_MEASURES} measures and functions at once"));
    }
    for (i, f) in functions.iter().enumerate() {
        crate::udf::check_function_name(&f.name)?;
        if functions
            .iter()
            .take(i)
            .any(|e| e.name.eq_ignore_ascii_case(&f.name))
        {
            return Err(format!("the query defines function `{}` twice", f.name));
        }
    }
    for (i, d) in picked.iter().enumerate() {
        if d.table.trim().is_empty() {
            return Err(format!(
                "DEFINE MEASURE [{}] names no table: write Table[{}]",
                d.name, d.name
            ));
        }
        edit::check_name("measure", &d.name)?;
        if picked
            .iter()
            .take(i)
            .any(|e| e.name.eq_ignore_ascii_case(&d.name))
        {
            return Err(format!("the query defines measure `{}` twice", d.name));
        }
    }
    // what each would do, read before the edit (an unchanged one is no edit)
    let current = crate::commands::model(s)?;
    let mut changes = Vec::new();
    for d in &picked {
        let ti = edit::table_index(current, &d.table)
            .map_err(|e| format!("DEFINE MEASURE {}[{}]: {e}", d.table, d.name))?;
        let table = current.tables.get(ti).map(|t| t.name.clone()).unwrap_or_default();
        let action = match edit::measure_position(current, &d.name) {
            Ok((mti, mi)) => {
                let home = current.tables.get(mti);
                if mti != ti {
                    return Err(format!(
                        "measure `{}` is in table `{}`, not `{table}`: define it as {}",
                        d.name,
                        home.map_or("", |t| t.name.as_str()),
                        edit::dax_column(home.map_or("", |t| t.name.as_str()), &d.name)
                    ));
                }
                let same = home
                    .and_then(|t| t.measures.get(mi))
                    .is_some_and(|m| m.expression.trim() == d.expression);
                if same { "unchanged" } else { "updated" }
            }
            Err(_) => "added",
        };
        changes.push(json!({"table": table, "measure": d.name, "action": action}));
    }
    for f in &functions {
        let action = crate::udf::put_action(current, &f.name, &f.expression, &f.doc);
        changes.push(json!({"function": f.name, "action": action}));
    }
    let count = |a: &str| changes.iter().filter(|c| c["action"] == a).count();
    let (added, updated, unchanged) = (count("added"), count("updated"), count("unchanged"));
    if added + updated == 0 {
        return Ok(json!({
            "changes": changes, "added": 0, "updated": 0, "unchanged": unchanged, "changed": false,
        }));
    }
    let mut out = edit::apply(s, p, |m| {
        let mut e = Edit::new(json!({}));
        // functions first: the measures may call them (all are validated after every change)
        for f in &functions {
            if crate::udf::put_action(m, &f.name, &f.expression, &f.doc) != "unchanged" {
                crate::udf::put_function(m, &mut e, &f.name, &f.expression, &f.doc)?;
            }
        }
        for d in &picked {
            let ti = edit::table_index(m, &d.table)?;
            match edit::measure_position(m, &d.name) {
                Ok((mti, mi)) => {
                    let t = edit::table_at(m, mti)?;
                    let table = t.name.clone();
                    let x = t
                        .measures
                        .get_mut(mi)
                        .ok_or_else(|| "internal: measure index out of range".to_string())?;
                    if x.expression.trim() == d.expression {
                        continue;
                    }
                    x.expression = d.expression.clone();
                    e.check(
                        format!("measure {}", edit::dax_measure(&d.name)),
                        &d.expression,
                        Some(&table),
                    );
                }
                Err(_) => {
                    edit::check_measure_name_free(m, ti, &d.name, None)?;
                    let t = edit::table_at(m, ti)?;
                    let table = t.name.clone();
                    t.measures.push(Measure {
                        name: d.name.clone(),
                        expression: d.expression.clone(),
                        lineage_tag: Some(edit::new_guid()),
                        ..Default::default()
                    });
                    e.check(
                        format!("measure {}", edit::dax_measure(&d.name)),
                        &d.expression,
                        Some(&table),
                    );
                }
            }
        }
        Ok(e)
    })?;
    if let Some(o) = out.as_object_mut() {
        o.insert("changes".into(), Value::Array(changes));
        o.insert("added".into(), json!(added));
        o.insert("updated".into(), json!(updated));
        o.insert("unchanged".into(), json!(unchanged));
        o.insert("changed".into(), json!(true));
    }
    Ok(out)
}

/// `'Sales'[Total]`: the table always quoted, so any name parses.
fn defined_name(table: &str, name: &str) -> String {
    format!("'{}'{}", table.replace('\'', "''"), edit::dax_measure(name))
}

/// The measures `seeds` reference, transitively, after the binder's dependency graph, each after
/// the measures it uses and before the seed that uses it (a depth-first walk, iterative so a long
/// chain cannot exhaust the stack; a cycle is walked once). Positions are (table, measure).
fn with_references(m: &bicraft_model::SemanticModel, seeds: &[(usize, usize)]) -> Vec<(usize, usize)> {
    use bicraft_dax::deps::{self, ObjectRef};
    let graph = deps::dependencies(m);
    let position = |name: &str| edit::measure_position(m, name).ok();
    let at = |&(ti, mi): &(usize, usize)| {
        m.tables
            .get(ti)
            .and_then(|t| t.measures.get(mi))
            .map(|x| ObjectRef::Measure {
                table: m.tables.get(ti).map(|t| t.name.clone()).unwrap_or_default(),
                name: x.name.clone(),
            })
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for seed in seeds {
        // (position, its dependencies pushed already)
        let mut stack = vec![(*seed, false)];
        while let Some((pos, expanded)) = stack.pop() {
            if out.len() >= MAX_MEASURES {
                return out;
            }
            if expanded {
                out.push(pos);
                continue;
            }
            if !seen.insert(pos) {
                continue;
            }
            stack.push((pos, true));
            let Some(node) = at(&pos) else { continue };
            let used: Vec<(usize, usize)> = graph
                .dependencies_of(&node)
                .into_iter()
                .filter_map(|d| match d {
                    ObjectRef::Measure { name, .. } => position(name),
                    _ => None,
                })
                .collect();
            // pushed in reverse, so they come out in the graph's order
            for u in used.into_iter().rev() {
                if !seen.contains(&u) {
                    stack.push((u, false));
                }
            }
        }
    }
    out
}

/// `dax.define_query {table?, measure?, references?}`: the DAX query view's "Define all measures"
/// and "Define with references" quick queries, written from the model (nothing is changed).
pub(crate) fn dax_define_query(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "measure", "references"])?;
    let m = crate::commands::model(s)?;
    let table = crate::params::opt_str(p, "table")?;
    let measure = crate::params::opt_str(p, "measure")?;
    let references = crate::params::opt_bool(p, "references")?.unwrap_or(false);
    let seeds: Vec<(usize, usize)> = match (table, measure) {
        (Some(_), Some(_)) => return Err("give `table` or `measure`, not both".into()),
        (None, None) => {
            return Err("give `table` (every measure of it) or `measure` (that measure)".into());
        }
        (Some(t), None) => {
            let ti = edit::table_index(m, t)?;
            let n = m.tables.get(ti).map_or(0, |t| t.measures.len());
            if n == 0 {
                return Err(format!("table `{t}` has no measure"));
            }
            (0..n.min(MAX_MEASURES)).map(|mi| (ti, mi)).collect()
        }
        (None, Some(name)) => vec![edit::measure_position(m, name)?],
    };
    let defined = if references {
        with_references(m, &seeds)
    } else {
        seeds.clone()
    };
    let get = |&(ti, mi): &(usize, usize)| {
        let t = m.tables.get(ti)?;
        Some((t.name.as_str(), t.measures.get(mi)?))
    };
    let mut query = String::from("DEFINE\n");
    let mut names = Vec::new();
    for pos in &defined {
        let Some((table, x)) = get(pos) else { continue };
        query.push_str(&format!(
            "    MEASURE {} = {}\n",
            defined_name(table, &x.name),
            x.expression.trim()
        ));
        names.push(x.name.clone());
    }
    let shown: Vec<String> = seeds
        .iter()
        .filter_map(get)
        .map(|(_, x)| {
            format!(
                "\"{}\", {}",
                x.name.replace('"', "\"\""),
                edit::dax_measure(&x.name)
            )
        })
        .collect();
    query.push_str(&format!("\nEVALUATE\n    ROW({})\n", shown.join(", ")));
    let evaluated: Vec<&str> = seeds
        .iter()
        .filter_map(get)
        .map(|(_, x)| x.name.as_str())
        .collect();
    Ok(json!({"query": query, "measures": names, "evaluated": evaluated}))
}
