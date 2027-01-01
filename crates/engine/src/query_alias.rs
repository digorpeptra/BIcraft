//! References that name their table through a query's alias (`From: [{Name: "s", Entity: "Sales"}]`, then
//! `SourceRef: {Source: "s"}`) pointed at a field of another table. The alias may serve other fields of the
//! query, so the reference gets an alias of its own, and the old one goes when nothing uses it any more.
//!
//! Role: edit report column

use serde_json::{Map, Value, json};

/// Deepest JSON read.
const MAX_DEPTH: usize = 128;

/// A node of a query and the alias it may name its table by: whether it is a reference to change, which
/// [`split`] then does with the alias given second.
pub(crate) type Rewrite<'a> = dyn FnMut(&mut Map<String, Value>, &str, &str) -> bool + 'a;

/// Under every query of `v` that has an alias of `table`, `rewrite` on each node with that alias and one of
/// `to` made for it. Returns how many nodes it changed.
pub(crate) fn split(v: &mut Value, table: &str, to: &str, rewrite: &mut Rewrite<'_>) -> usize {
    let mut taken = Vec::new();
    names(v, 0, &mut taken);
    walk(v, table, to, 0, &mut taken, rewrite)
}

fn from_of(o: &Map<String, Value>) -> impl Iterator<Item = (&str, &str)> {
    let list = o.get("From").and_then(Value::as_array).into_iter().flatten();
    list.filter_map(|f| Some((f.get("Name")?.as_str()?, f.get("Entity")?.as_str()?)))
}

/// Every alias of `v`'s queries.
fn names(v: &Value, depth: usize, out: &mut Vec<String>) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|x| names(x, depth.saturating_add(1), out)),
        Value::Object(o) => {
            out.extend(from_of(o).map(|(n, _)| n.to_string()));
            o.values().for_each(|x| names(x, depth.saturating_add(1), out));
        }
        _ => {}
    }
}

/// A free alias for `table`: its first letter, then a number, as the queries of a report are written.
fn fresh(table: &str, taken: &mut Vec<String>) -> String {
    let letter = table
        .chars()
        .find(char::is_ascii_alphabetic)
        .map_or('t', |c| c.to_ascii_lowercase());
    let mut i = 0usize;
    loop {
        let name = if i == 0 {
            letter.to_string()
        } else {
            format!("{letter}{i}")
        };
        if !taken.contains(&name) {
            taken.push(name.clone());
            return name;
        }
        i = i.saturating_add(1);
    }
}

fn walk(
    v: &mut Value,
    table: &str,
    to: &str,
    depth: usize,
    taken: &mut Vec<String>,
    rewrite: &mut Rewrite<'_>,
) -> usize {
    if depth > MAX_DEPTH {
        return 0;
    }
    let next = depth.saturating_add(1);
    let mut n = 0usize;
    match v {
        Value::Array(a) => {
            for x in a {
                n = n.saturating_add(walk(x, table, to, next, taken, rewrite));
            }
        }
        Value::Object(o) => {
            let olds: Vec<String> = from_of(o)
                .filter(|(_, e)| e.eq_ignore_ascii_case(table))
                .map(|(name, _)| name.to_string())
                .collect();
            for old in olds {
                let new = fresh(to, taken);
                let changed = under(o, &old, &new, next, true, rewrite);
                if changed == 0 {
                    taken.retain(|t| *t != new);
                    continue;
                }
                n = n.saturating_add(changed);
                let used = o.iter().any(|(k, x)| k != "From" && uses(x, &old, next));
                if let Some(Value::Array(from)) = o.get_mut("From") {
                    // (`Type` 0: a table of the model)
                    let entry = json!({"Name": new, "Entity": to, "Type": 0});
                    match from
                        .iter()
                        .position(|f| f.get("Name").and_then(Value::as_str) == Some(&old))
                    {
                        Some(at) if !used => {
                            if let Some(f) = from.get_mut(at) {
                                *f = entry;
                            }
                        }
                        _ => from.push(entry),
                    }
                }
            }
            for x in o.values_mut() {
                n = n.saturating_add(walk(x, table, to, next, taken, rewrite));
            }
        }
        _ => {}
    }
    n
}

/// `rewrite` on `o` and the nodes inside it that read the alias `old` of the query `top`; a query inside
/// that gives the name to another table hides it.
fn under(
    o: &mut Map<String, Value>,
    old: &str,
    new: &str,
    depth: usize,
    top: bool,
    rewrite: &mut Rewrite<'_>,
) -> usize {
    if depth > MAX_DEPTH || (!top && from_of(o).any(|(n, _)| n == old)) {
        return 0;
    }
    let mut n = usize::from(rewrite(o, old, new));
    let next = depth.saturating_add(1);
    for (k, x) in o.iter_mut() {
        if top && k == "From" {
            continue;
        }
        each(x, next, &mut |o, d| {
            n = n.saturating_add(under(o, old, new, d, false, rewrite));
        });
    }
    n
}

/// `f` on the objects of `v` that no other object of it holds.
fn each(v: &mut Value, depth: usize, f: &mut dyn FnMut(&mut Map<String, Value>, usize)) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::Object(o) => f(o, depth),
        Value::Array(a) => a.iter_mut().for_each(|x| each(x, depth.saturating_add(1), f)),
        _ => {}
    }
}

/// Whether something of `v` reads the alias `name`. Past the deepest level read, it may.
fn uses(v: &Value, name: &str, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    let next = depth.saturating_add(1);
    match v {
        Value::Array(a) => a.iter().any(|x| uses(x, name, next)),
        Value::Object(o) => {
            o.get("SourceRef")
                .and_then(|s| s.get("Source"))
                .and_then(Value::as_str)
                == Some(name)
                || o.values().any(|x| uses(x, name, next))
        }
        _ => false,
    }
}

/// Points the reference at `expression` (`{"SourceRef": {"Source": old}}`) at the alias `new`; `false` when it
/// is not one through `old`.
pub(crate) fn repoint(expression: Option<&mut Value>, old: &str, new: &str) -> bool {
    let Some(Value::String(source)) = expression.and_then(|e| e.pointer_mut("/SourceRef/Source")) else {
        return false;
    };
    let ours = source == old;
    if ours {
        *source = new.to_string();
    }
    ours
}
