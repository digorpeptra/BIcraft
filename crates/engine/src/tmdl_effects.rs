//! What a TMDL script leaves behind besides the objects it declares: the objects that go when
//! `createOrReplace` replaces their parent without them, and the references that would then point
//! at nothing (a relationship, a sort-by column, a hierarchy level, a role's table), which the
//! engine refuses. `tmdl.check` previews both, `tmdl.apply` refuses the second.
//! Role: compare model tmdl

use bicraft_model::NameCase;
use std::collections::HashSet;

use bicraft_model::{SemanticModel, Table};
use serde_json::{Value, json};

/// Most objects or problems listed.
const MAX_LISTED: usize = 10_000;

fn items(v: Option<&Value>) -> impl Iterator<Item = &str> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.get("name").and_then(Value::as_str))
}

/// (kind, table, name) of every named object, as the applied entries name them.
fn objects(m: &SemanticModel) -> Vec<(&'static str, &str, &str)> {
    let mut out = Vec::new();
    for t in &m.tables {
        out.push(("table", "", t.name.as_str()));
        out.extend(
            t.columns
                .iter()
                .map(|x| ("column", t.name.as_str(), x.name.as_str())),
        );
        out.extend(
            t.measures
                .iter()
                .map(|x| ("measure", t.name.as_str(), x.name.as_str())),
        );
        out.extend(
            t.partitions
                .iter()
                .map(|x| ("partition", t.name.as_str(), x.name.as_str())),
        );
        out.extend(items(t.extra.get("hierarchies")).map(|x| ("hierarchy", t.name.as_str(), x)));
        out.extend(items(t.extra.get("calendars")).map(|x| ("calendar", t.name.as_str(), x)));
        let group = t
            .extra
            .get("calculationGroup")
            .and_then(|g| g.get("calculationItems"));
        out.extend(items(group).map(|x| ("calculationitem", t.name.as_str(), x)));
    }
    out.extend(
        m.relationships
            .iter()
            .map(|x| ("relationship", "", x.name.as_str())),
    );
    out.extend(m.expressions.iter().map(|x| ("expression", "", x.name.as_str())));
    out.extend(m.roles.iter().map(|x| ("role", "", x.name.as_str())));
    for (key, kind) in [
        ("functions", "function"),
        ("perspectives", "perspective"),
        ("cultures", "cultureinfo"),
        ("dataSources", "datasource"),
    ] {
        out.extend(items(m.extra.get(key)).map(|x| (kind, "", x)));
    }
    out
}

/// The objects of `before` that `next` no longer has: `[{kind, name, table?, action: "removed"}]`.
/// The members of a table that goes are not listed apart from it.
pub(crate) fn removed(before: &SemanticModel, next: &SemanticModel) -> Vec<Value> {
    let key = |(k, t, n): (&'static str, &str, &str)| (k, t.to_lowercase(), n.to_lowercase());
    let kept: HashSet<_> = objects(next).into_iter().map(key).collect();
    let mut out = Vec::new();
    for o in objects(before) {
        if kept.contains(&key(o)) || out.len() >= MAX_LISTED {
            continue;
        }
        let (kind, table, name) = o;
        if !table.is_empty() && !kept.contains(&key(("table", "", table))) {
            continue;
        }
        let mut entry = json!({"kind": kind, "name": name, "action": "removed"});
        if !table.is_empty() {
            entry["table"] = json!(table);
        }
        out.push(entry);
    }
    out
}

fn has_column(t: Option<&Table>, name: &str) -> bool {
    t.is_some_and(|t| t.columns.iter().any(|c| c.name.same_name(name)))
}

/// A reference to nothing, or a name used twice.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Broken {
    pub(crate) message: String,
    /// The objects it is about, the most telling first: where the script is to be looked at.
    pub(crate) names: Vec<String>,
}

fn problem(message: String, names: &[&str]) -> Broken {
    Broken {
        message,
        names: names.iter().map(|n| n.to_string()).collect(),
    }
}

/// The references of `m` to a table or a column it does not have, and the names it has twice.
pub(crate) fn dangling(m: &SemanticModel) -> Vec<Broken> {
    let tables: std::collections::HashMap<String, &Table> =
        m.tables.iter().map(|t| (t.name.to_lowercase(), t)).collect();
    let table = |n: &str| tables.get(&n.to_lowercase()).copied();
    let mut out = Vec::new();
    for r in &m.relationships {
        for (t, c) in [(&r.from_table, &r.from_column), (&r.to_table, &r.to_column)] {
            if !has_column(table(t), c) {
                out.push(problem(format!(
                    "relationship `{}` ({}[{}] → {}[{}]) needs the column {t}[{c}], which the model would not have",
                    r.name, r.from_table, r.from_column, r.to_table, r.to_column
                ), &[&r.name, t]));
            }
        }
    }
    for t in &m.tables {
        for c in &t.columns {
            if let Some(by) = &c.sort_by_column
                && !has_column(Some(t), by)
            {
                out.push(problem(
                    format!(
                        "column {}[{}] is sorted by [{by}], which the table would not have",
                        t.name, c.name
                    ),
                    &[&c.name, &t.name],
                ));
            }
        }
        for h in t
            .extra
            .get("hierarchies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let of = h.get("name").and_then(Value::as_str).unwrap_or_default();
            for l in h.get("levels").and_then(Value::as_array).into_iter().flatten() {
                let c = l.get("column").and_then(Value::as_str).unwrap_or_default();
                if !has_column(Some(t), c) {
                    out.push(problem(
                        format!(
                            "hierarchy `{of}` of `{}` has a level on [{c}], which the table would not have",
                            t.name
                        ),
                        &[of, &t.name],
                    ));
                }
            }
        }
    }
    for r in &m.roles {
        for p in &r.table_permissions {
            if table(&p.table).is_none() {
                out.push(problem(
                    format!(
                        "role `{}` filters the table `{}`, which the model would not have",
                        r.name, p.table
                    ),
                    &[&r.name, &p.table],
                ));
            }
        }
    }
    let mut seen = HashSet::new();
    let mut measures = HashSet::new();
    for (kind, t, n) in objects(m) {
        // columns and measures of a table share their names; a measure's is unique in the model
        let shared = if matches!(kind, "column" | "measure") {
            "field"
        } else {
            kind
        };
        let twice = !seen.insert((shared, t.to_lowercase(), n.to_lowercase()))
            || (kind == "measure" && !measures.insert(n.to_lowercase()));
        if twice {
            let of = if t.is_empty() {
                String::new()
            } else {
                format!(" in table `{t}`")
            };
            out.push(problem(
                format!("the model would have two objects named `{n}`{of} ({kind})"),
                &[n, t],
            ));
        }
    }
    out
}

/// The problems of [`dangling`] a script brings: those `before` did not have already.
pub(crate) fn broken(before: &SemanticModel, next: &SemanticModel) -> Vec<Broken> {
    let mut out = dangling(next);
    if !out.is_empty() {
        let old: HashSet<Broken> = dangling(before).into_iter().collect();
        out.retain(|p| !old.contains(p));
        out.truncate(MAX_LISTED);
    }
    out
}
