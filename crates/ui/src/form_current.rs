//! The forms that change an object (measure, column, table, hierarchy) open with what it holds now, read from the
//! snapshot: a box left as it is changes nothing, a box emptied clears its property. Another object picked in the
//! form shows its own values; a value typed stays when the report changes meanwhile.
//!
//! Role: read measure column (ui)

use serde_json::{Map, Value, json};

use crate::form::{Form, Input};
use crate::registry::Kind;

/// What the form shows of its object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    /// The object: the values of the boxes that name it.
    of: Vec<String>,
    /// Its properties, under the names of the form's parameters.
    values: Map<String, Value>,
}

/// The parameters that name the object of a form.
fn names(id: &str) -> &'static [&'static str] {
    match id {
        "measure.set" | "table.set" => &["name"],
        "column.set" | "hierarchy.set" => &["table", "name"],
        _ => &[],
    }
}

fn found<'a>(list: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    list?
        .as_array()?
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(name))
}

/// The object of form `id` named `of`, in the snapshot.
fn object<'a>(snap: &'a Value, id: &str, of: &[String]) -> Option<&'a Value> {
    let tables = snap.pointer("/model/tables");
    match (id, of) {
        ("measure.set", [name]) => tables?
            .as_array()?
            .iter()
            .find_map(|t| found(t.get("measures"), name)),
        ("table.set", [name]) => found(tables, name),
        ("column.set", [table, name]) => found(found(tables, table)?.get("columns"), name),
        ("hierarchy.set", [table, name]) => found(found(tables, table)?.get("hierarchies"), name),
        _ => None,
    }
}

/// The text a box shows for `v`; none for a value its list does not offer.
fn text(i: &Input, v: &Value) -> Option<String> {
    let s = v.as_str()?;
    match i.field.kind {
        Kind::Enum(values) if !values.contains(&s) => None,
        Kind::Text | Kind::Dax | Kind::Enum(_) => Some(s.to_string()),
        _ => None,
    }
}

/// Whether box `i` shows `v`.
fn shows(i: &Input, v: Option<&Value>) -> bool {
    match i.field.kind {
        Kind::Bool => i.flag == v.and_then(Value::as_bool),
        _ => i.text == v.and_then(|v| text(i, v)).unwrap_or_default(),
    }
}

fn put(i: &mut Input, v: Option<&Value>) {
    match i.field.kind {
        Kind::Bool => i.flag = v.and_then(Value::as_bool),
        _ => i.text = v.and_then(|v| text(i, v)).unwrap_or_default(),
    }
}

/// Shows the values of the object the form names, as the snapshot has them now.
pub fn follow(form: &mut Form, snap: Option<&Value>) {
    let names = names(form.id);
    let of: Vec<String> = names
        .iter()
        .filter_map(|n| Some(form.input(n)?.text.clone()))
        .collect();
    let Some(o) = snap.and_then(|s| object(s, form.id, &of)) else {
        return;
    };
    let mut values = Map::new();
    for i in form.inputs.iter().filter(|i| !names.contains(&i.field.name)) {
        let key = i.field.name;
        // a long formula is cut in the snapshot: its box stays empty rather than hold a part of it
        let cut = key == "expression" && o.get("expression_truncated").is_some();
        if let Some(v) = o.get(key).filter(|v| !v.is_null() && !cut)
            && (v.is_boolean() || text(i, v).is_some_and(|t| !t.is_empty()))
        {
            values.insert(key.to_string(), v.clone());
        }
    }
    let now = Now { of, values };
    if form.now.as_ref() == Some(&now) {
        return;
    }
    let before = form.now.take();
    let same = before.as_ref().is_none_or(|b| b.of == now.of);
    let old = before.map(|b| b.values).unwrap_or_default();
    for i in &mut form.inputs {
        let key = i.field.name;
        let (was, is) = (old.get(key), now.values.get(key));
        if (was.is_some() || is.is_some()) && (!same || shows(i, was)) {
            put(i, is);
        }
    }
    form.now = Some(now);
}

/// `params` without what the object holds already; a box emptied clears its property.
pub fn changes(form: &Form, params: &mut Map<String, Value>) {
    let Some(now) = &form.now else { return };
    for i in &form.inputs {
        let key = i.field.name;
        let Some(v) = now.values.get(key) else { continue };
        if shows(i, Some(v)) {
            params.remove(key);
        } else if i.text.trim().is_empty() && matches!(i.field.kind, Kind::Text) {
            params.insert(key.to_string(), Value::Null);
        }
    }
    // the formula the new one was written from: refused when somebody changed it meanwhile
    if params.contains_key("expression")
        && let Some(e) = now.values.get("expression")
    {
        params.insert("expected_expression".into(), json!(e));
    }
}
