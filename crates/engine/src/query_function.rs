//! Create function tied to its sample query, as Power BI Desktop 2.161.851.0 (Store) writes it
//! (gap G190; docs/formats/model-objects.md, *Power Query: Create function*; corpus
//! `crates/engine/tests/desktop/pq_g67.json`).
//! Role: create m-expression query parameter
//!
//! - The function query's text is `let Source = (P as t, …) => <the sample's M> in Source`, each
//!   parameter the sample reads becoming the function's, in the order it first reads them.
//! - The function keeps its sample in its `mAttributes`:
//!   `[ FunctionQueryBinding = "{""exemplarFormulaName"":""Sample""}" ]`.
//! - When the sample changes (Close & Apply), the function is written anew from it; a rename of
//!   the sample follows into the binding; a function whose own text is changed loses it.

use bicraft_model::NameCase;
use bicraft_model::{NamedExpression, SemanticModel};
use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// The `mAttributes` field that names a function's sample query.
pub(crate) const BINDING: &str = "FunctionQueryBinding";

/// The expression property that holds the M attributes record.
const M_ATTRIBUTES: &str = "mAttributes";

/// Desktop's text of a function made from `body`, with parameters `args` (`Name as type`).
pub(crate) fn function_text(args: &[String], body: &str) -> String {
    format!(
        "let\n    Source = ({}) => {}\nin\n    Source",
        args.join(", "),
        body.trim()
    )
}

/// The `mAttributes` record that ties a function to sample query `of`.
pub(crate) fn binding(of: &str) -> Result<String, String> {
    let inner =
        serde_json::to_string(&json!({"exemplarFormulaName": of})).map_err(|e| format!("internal: {e}"))?;
    Ok(format!("[ {BINDING} = \"{}\" ]", inner.replace('"', "\"\"")))
}

/// The sample query an `mAttributes` record binds its function to.
pub(crate) fn exemplar(attributes: &str) -> Option<String> {
    let at = attributes.find(BINDING)?;
    let rest = attributes.get(at.checked_add(BINDING.len())?..)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start().strip_prefix('"')?;
    // an M text literal: `""` is one quote, a lone quote ends it
    let mut text = String::new();
    let mut chars = rest.chars().peekable();
    loop {
        match chars.next()? {
            '"' if chars.peek() == Some(&'"') => {
                chars.next();
                text.push('"');
            }
            '"' => break,
            c => text.push(c),
        }
    }
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("exemplarFormulaName")?.as_str().map(str::to_string)
}

/// The sample query function `e` is tied to, when it is.
pub(crate) fn exemplar_of(e: &NamedExpression) -> Option<String> {
    e.extra
        .get(M_ATTRIBUTES)
        .and_then(Value::as_str)
        .and_then(exemplar)
}

/// Ties function `e` to sample `of` (`None`: unties it, its other attributes kept).
pub(crate) fn set_exemplar(e: &mut NamedExpression, of: Option<&str>) -> Result<(), String> {
    match of {
        Some(of) => {
            e.extra.insert(M_ATTRIBUTES.into(), json!(binding(of)?));
        }
        None => {
            if exemplar_of(e).is_some() {
                e.extra.remove(M_ATTRIBUTES);
            }
        }
    }
    Ok(())
}

/// The M text of query `name` in the model: a shared expression, else a table's M partition.
pub(crate) fn query_m<'m>(m: &'m SemanticModel, name: &str) -> Option<&'m str> {
    if let Some(e) = m.expressions.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
        return Some(&e.expression);
    }
    m.tables
        .iter()
        .find(|t| t.name.same_name(name))?
        .partitions
        .iter()
        .find(|p| crate::mquery::is_m(&p.source_type))?
        .expression
        .as_deref()
}

/// Renames the sample `from` to `to` in the functions tied to it.
pub(crate) fn follow_rename(m: &mut SemanticModel, from: &str, to: &str) -> Result<(), String> {
    for e in &mut m.expressions {
        if exemplar_of(e).is_some_and(|x| x.eq_ignore_ascii_case(from)) {
            set_exemplar(e, Some(to))?;
        }
    }
    Ok(())
}

/// Writes anew, from its sample, each function tied to one of the samples `changed` (the queries
/// whose text Close & Apply changed), except those in `kept` (written by the same apply).
/// Returns the functions written.
pub(crate) fn follow_samples(
    m: &mut SemanticModel,
    changed: &[String],
    kept: &[String],
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let tied: Vec<(usize, String)> = m
        .expressions
        .iter()
        .enumerate()
        .filter(|(_, e)| !kept.iter().any(|k| k.eq_ignore_ascii_case(&e.name)))
        .filter_map(|(i, e)| Some((i, exemplar_of(e)?)))
        .filter(|(_, x)| changed.iter().any(|c| c.eq_ignore_ascii_case(x)))
        .collect();
    for (i, of) in tied {
        let Some(body) = query_m(m, &of) else { continue };
        let known: Vec<(String, String)> = m
            .expressions
            .iter()
            .map(|e| (e.name.clone(), e.expression.clone()))
            .collect();
        let args = crate::query_steps::function_args(body, &known)?;
        let decls: Vec<String> = args.into_iter().map(|(_, d)| d).collect();
        let text = function_text(&decls, body);
        if let Some(e) = m.expressions.get_mut(i)
            && e.expression != text
        {
            e.expression = text;
            out.push(e.name.clone());
        }
    }
    Ok(out)
}

/// `query.functions {queries?}` (Add column › Invoke custom function): the queries that are
/// functions, with the parameters each takes: the editor's drafts (`queries`) first, then the
/// model's queries they do not name. Nothing is evaluated.
pub(crate) fn query_functions(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["queries"])?;
    let mut known = crate::query_preview::drafts(p)?;
    if let Some(m) = &s.model {
        for e in &m.expressions {
            if (e.kind.is_empty() || e.kind.eq_ignore_ascii_case("m"))
                && !known.iter().any(|(n, _)| n.eq_ignore_ascii_case(&e.name))
            {
                known.push((e.name.clone(), e.expression.clone()));
            }
        }
    }
    let limits = bicraft_data::Limits::default();
    let functions: Vec<Value> = known
        .iter()
        .filter_map(|(name, m)| {
            let parameters = bicraft_data::m::signature::function_parameters(m, &limits)?;
            let parameters: Vec<Value> = parameters
                .iter()
                .map(
                    |x| json!({"name": x.name, "type": x.ty, "nullable": x.nullable, "optional": x.optional}),
                )
                .collect();
            Some(json!({"name": name, "parameters": parameters}))
        })
        .collect();
    Ok(json!({"functions": functions}))
}
