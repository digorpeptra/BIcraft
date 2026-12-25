//! `function.references` and `function.rename_parameter` (G97): where a DAX user-defined function
//! is called (the model's DAX and the report-level measures) or where one of its parameters is
//! used in its definition, and a parameter renamed there, in its doc comment's `@param` tag too.
//! Calls pass arguments by position, so no caller changes when a parameter is renamed.
//! Role: find dax-expression

use bicraft_dax::{Span, udf, udf_names};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{Edit, apply};
use crate::params::{allow, opt_str, str_param};

/// Most references listed.
const MAX_LISTED: usize = 10_000;
/// Most characters of a line shown.
const MAX_LINE_CHARS: usize = 200;

/// Adds one reference per span of `text` to `out`: where it is (`line` and `column` from 1, in
/// characters), its line's text and what `of` says of the object.
fn push(out: &mut Vec<Value>, of: &Value, text: &str, spans: &[Span]) {
    for s in spans {
        if out.len() >= MAX_LISTED {
            return;
        }
        let before = text.get(..s.start).unwrap_or_default();
        let start = before.rfind('\n').map_or(0, |i| i.saturating_add(1));
        let line = text
            .get(start..)
            .and_then(|l| l.lines().next())
            .unwrap_or_default();
        let column = before.get(start..).map_or(0, |b| b.chars().count());
        let mut o = of.as_object().cloned().unwrap_or_else(Map::new);
        o.insert(
            "line".into(),
            json!(before.matches('\n').count().saturating_add(1)),
        );
        o.insert("column".into(), json!(column.saturating_add(1)));
        o.insert(
            "text".into(),
            json!(line.trim().chars().take(MAX_LINE_CHARS).collect::<String>()),
        );
        out.push(Value::Object(o));
    }
}

/// The function `name`: its name and definition as stored.
fn stored(m: &bicraft_model::SemanticModel, name: &str) -> Result<(String, String), String> {
    udf::model_function(m, name).ok_or_else(|| {
        let names = udf::model_function_names(m);
        crate::not_found::function(names.iter().map(String::as_str), name)
    })
}

/// `function.references {name, parameter?}`.
pub(crate) fn function_references(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "parameter"])?;
    let m = model(s)?;
    let (name, expression) = stored(m, str_param(p, "name")?)?;
    let mut out = Vec::new();
    if let Some(parameter) = opt_str(p, "parameter")? {
        let spans = udf_names::parameter_spans(&expression, parameter, Some(m))
            .map_err(|e| format!("function `{name}`: {e}"))?;
        let of = json!({"kind": "function", "table": "", "name": name});
        push(&mut out, &of, &expression, &spans);
        // the first is the declaration
        let declared = if out.is_empty() {
            Value::Null
        } else {
            out.remove(0)
        };
        return Ok(json!({
            "function": name, "parameter": parameter, "declared": declared,
            "references": out, "count": out.len(),
        }));
    }
    for site in crate::dax_rename::model_sites(m) {
        let spans = udf_names::call_spans(site.text(), &name);
        if !spans.is_empty() {
            push(&mut out, &site.to_json(), site.text(), &spans);
        }
    }
    if let Some(r) = s.report.as_ref() {
        for x in crate::report_measures::report_measures(r) {
            let spans = udf_names::call_spans(&x.expression, &name);
            let of = json!({"kind": "report measure", "table": x.entity, "name": x.name});
            push(&mut out, &of, &x.expression, &spans);
        }
    }
    Ok(json!({"function": name, "references": out, "count": out.len()}))
}

/// `function.rename_parameter {name, parameter, new_name}`.
pub(crate) fn rename_parameter(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "parameter", "new_name"])?;
    let parameter = str_param(p, "parameter")?;
    let new_name = str_param(p, "new_name")?;
    let (name, expression) = stored(model(s)?, str_param(p, "name")?)?;
    apply(s, p, |m| {
        let (text, uses) = udf_names::rename_parameter(&expression, parameter, new_name, Some(m))
            .map_err(|e| format!("function `{name}`: {e}"))?;
        let f = m
            .extra
            .get_mut("functions")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .find(|f| {
                f.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.eq_ignore_ascii_case(&name))
            })
            .and_then(Value::as_object_mut)
            .ok_or("internal: the function is gone")?;
        f.insert("expression".into(), json!(text));
        let doc = f
            .get("description")
            .and_then(udf::expression_text)
            .and_then(|d| bicraft_daxlang::rename_doc_param(&d, parameter, new_name));
        if let Some(d) = &doc {
            f.insert("description".into(), json!(d));
        }
        let mut e = Edit::new(json!({
            "function": crate::udf::describe(&name, &text), "parameter": new_name,
            "renamed": parameter, "uses_rewritten": uses, "doc_updated": doc.is_some(),
        }));
        e.check_function(&name, &text);
        Ok(e)
    })
}
