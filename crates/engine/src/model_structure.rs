//! `model.validate`'s `references`: what a model's objects say of one another beside their DAX and M.
//!
//! - References to nothing and names used twice ([`crate::tmdl_effects::dangling`]): the columns of
//!   a relationship, the column a column is sorted by, a hierarchy's levels, a role's tables. Errors:
//!   the editing commands refuse to make them, a file may hold them.
//! - A relationship of a table with itself, a hierarchy without levels or with two on one column:
//!   errors, refused by the same commands.
//! - A perspective naming what the model lacks, a table marked as a date table without a date key, a
//!   refresh policy without its parameters: warnings, the model is read without them.
//!
//! Metadata only, in one pass: it runs after each edit of a model open in the app.
//!
//! Role: validate model relationship hierarchy

use std::collections::HashSet;

use bicraft_dax::ModelIndex;
use bicraft_model::{DataType, SemanticModel, Table};
use serde_json::{Value, json};

use crate::edit::{dax_column, dax_table};

/// Most problems listed.
const MAX_LISTED: usize = 500;

fn list(v: Option<&Value>) -> impl Iterator<Item = &Value> {
    v.and_then(Value::as_array).into_iter().flatten()
}

fn name(v: &Value) -> &str {
    v.get("name").and_then(Value::as_str).unwrap_or_default()
}

/// The problems of `m`: `{severity, kind, table?, name, message}`.
pub(crate) fn problems(m: &SemanticModel) -> Vec<Value> {
    let mut out = Vec::new();
    for b in crate::tmdl_effects::dangling(m) {
        // said of a script not applied yet, there
        let message = b
            .message
            .replace("would not have", "does not have")
            .replace("the model would have two", "the model has two");
        let of = b.names.first().cloned().unwrap_or_default();
        out.push(json!({"severity": "error", "kind": "reference", "name": of, "message": message}));
    }
    for r in &m.relationships {
        if r.from_table.eq_ignore_ascii_case(&r.to_table) {
            out.push(
                json!({"severity": "error", "kind": "relationship", "name": r.name, "message": format!(
                    "relationship `{}` joins {} to {}: a relationship joins two tables",
                    r.name, dax_column(&r.from_table, &r.from_column), dax_column(&r.to_table, &r.to_column)
                )}),
            );
        }
    }
    for t in &m.tables {
        hierarchies(t, &mut out);
        dates(t, &mut out);
    }
    perspectives(m, &mut out);
    refresh_policies(m, &mut out);
    out.truncate(MAX_LISTED);
    out
}

fn hierarchies(t: &Table, out: &mut Vec<Value>) {
    for h in list(t.extra.get("hierarchies")) {
        let mut seen = HashSet::new();
        let mut count = 0usize;
        let mut push = |what: String| {
            out.push(
                json!({"severity": "error", "kind": "hierarchy", "table": t.name, "name": name(h),
                "message": format!("hierarchy `{}` of {} {what}", name(h), dax_table(&t.name))}),
            );
        };
        for l in list(h.get("levels")) {
            count = count.saturating_add(1);
            let c = l.get("column").and_then(Value::as_str).unwrap_or_default();
            if !c.is_empty() && !seen.insert(c.to_lowercase()) {
                push(format!(
                    "has two levels on [{c}]: each level needs a column of its own"
                ));
            }
        }
        if count == 0 {
            push("has no level".into());
        }
    }
}

/// A table marked as a date table needs a date column marked as its key.
fn dates(t: &Table, out: &mut Vec<Value>) {
    let marked = t
        .extra
        .get("dataCategory")
        .and_then(Value::as_str)
        .is_some_and(|c| c.eq_ignore_ascii_case("time"));
    let keyed = || {
        t.columns
            .iter()
            .any(|c| c.data_type == DataType::DateTime && c.extra.get("isKey") == Some(&json!(true)))
    };
    if marked && !keyed() {
        out.push(
            json!({"severity": "warning", "kind": "table", "table": t.name, "name": t.name,
            "message": format!(
                "{} is marked as a date table, but none of its date columns is marked as its key: time \
                 intelligence does not take it for one (table.set {{data_category: \"Time\", key_column}} marks it)",
                dax_table(&t.name)
            )}),
        );
    }
}

fn perspectives(m: &SemanticModel, out: &mut Vec<Value>) {
    let names = ModelIndex::new(m);
    for p in list(m.extra.get("perspectives")) {
        let mut push = |what: String| {
            out.push(
                json!({"severity": "warning", "kind": "perspective", "name": name(p),
                "message": format!("perspective `{}` shows {what}, which the model does not have", name(p))}),
            );
        };
        for entry in list(p.get("tables")) {
            let Some(t) = names.table(name(entry)) else {
                push(format!("the table `{}`", name(entry)));
                continue;
            };
            for (key, what) in [
                ("columns", "column"),
                ("measures", "measure"),
                ("hierarchies", "hierarchy"),
            ] {
                for x in list(entry.get(key)) {
                    let n = name(x);
                    let found = match key {
                        "columns" => names.column(&t.name, n).is_some(),
                        "measures" => names.table_measure(&t.name, n).is_some(),
                        _ => list(t.extra.get("hierarchies")).any(|h| name(h).eq_ignore_ascii_case(n)),
                    };
                    if !found {
                        push(format!("the {what} `{n}` of {}", dax_table(&t.name)));
                    }
                }
            }
        }
    }
}

fn refresh_policies(m: &SemanticModel, out: &mut Vec<Value>) {
    let mut with_policy = m.tables.iter().filter(|t| t.extra.contains_key("refreshPolicy"));
    let Some(t) = with_policy.next() else { return };
    let found = crate::refresh_policy::parameters(m);
    let why: Vec<&str> = list(found.get("problems")).filter_map(Value::as_str).collect();
    if !why.is_empty() {
        out.push(
            json!({"severity": "warning", "kind": "refresh_policy", "table": t.name, "name": t.name,
            "message": format!(
                "{} has an incremental refresh policy that cannot run: {}",
                dax_table(&t.name),
                why.join("; ")
            )}),
        );
    }
}
