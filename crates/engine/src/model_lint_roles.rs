//! The rule of `model.analyze` about roles: a calculated table or column that shows a role the rows it filters in
//! the table they were computed from. Their values are computed at the refresh, over every row: a role filters them
//! only where one of its filters reaches their own table.
//!
//! Role: validate role column

use std::collections::{BTreeMap, HashSet};

use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::Renamer;
use bicraft_model::{Role, SemanticModel};
use serde_json::json;

use crate::edit::{dax_column, dax_table};
use crate::model_lint::{At, Lint, SHOWN_TO_ROLES, loc};

/// Most roles named in one finding.
const MAX_ROLES: usize = 5;

/// The tables (lower case) a filter of `role` reaches: those it filters, and those the relationships take it to.
fn reached(m: &SemanticModel, role: &Role) -> HashSet<String> {
    let mut out: HashSet<String> = role
        .table_permissions
        .iter()
        .filter(|p| {
            p.filter_expression
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty())
        })
        .map(|p| p.table.to_lowercase())
        .collect();
    let one = |c: &Option<String>, default: bool| c.as_deref().map_or(default, |c| c == "one");
    // each pass reaches one more table, or stops
    for _ in 0..=m.tables.len() {
        let before = out.len();
        for r in m.relationships.iter().filter(|r| r.is_active) {
            let (from, to) = (r.from_table.to_lowercase(), r.to_table.to_lowercase());
            let secured = r
                .extra
                .get("securityFilteringBehavior")
                .and_then(serde_json::Value::as_str)
                == Some("bothDirections");
            let both = secured || (one(&r.from_cardinality, false) && one(&r.to_cardinality, true));
            if out.contains(&to) {
                out.insert(from);
            } else if both && out.contains(&from) {
                out.insert(to);
            }
        }
        if out.len() == before {
            break;
        }
    }
    out
}

/// An object that has a formula: its kind, its table and its name, in lower case.
type Formula = (&'static str, String, String);

/// The tables (lower case) each calculated table and column, measure and function reads, directly or by another.
type Reads = BTreeMap<Formula, HashSet<String>>;

fn reads(m: &SemanticModel) -> Reads {
    let renamer = Renamer::new(m);
    let sites = crate::dax_rename::model_sites(m);
    let mut own: Reads = BTreeMap::new();
    let mut through: Vec<(Formula, Vec<Formula>)> = Vec::new();
    for s in &sites {
        let kind = match s.kind() {
            k @ ("measure" | "calculated column" | "calculated table" | "function") => k,
            _ => continue,
        };
        // (a measure and a function are known by their name alone)
        let home = if matches!(kind, "measure" | "function") {
            String::new()
        } else {
            s.table().to_lowercase()
        };
        let key = (kind, home, s.name().to_lowercase());
        let mut tables = HashSet::new();
        let mut others: Vec<_> = bicraft_dax::udf::called_functions(m, s.text())
            .iter()
            .map(|f| ("function", String::new(), f.to_lowercase()))
            .collect();
        for o in renamer.references_as_used(s.text(), s.site()).unwrap_or_default() {
            match o {
                ObjectRef::Measure { name, .. } => {
                    others.push(("measure", String::new(), name.to_lowercase()));
                }
                ObjectRef::Column { table, name } => {
                    others.push(("calculated column", table.to_lowercase(), name.to_lowercase()));
                    tables.insert(table.to_lowercase());
                }
                ObjectRef::Table { name } => {
                    tables.insert(name.to_lowercase());
                }
                _ => {}
            }
        }
        own.entry(key.clone()).or_default().extend(tables);
        through.push((key, others));
    }
    for _ in 0..=through.len() {
        let mut changed = false;
        for (key, others) in &through {
            let more: HashSet<String> = others
                .iter()
                .filter(|o| *o != key)
                .filter_map(|o| own.get(o))
                .flatten()
                .cloned()
                .collect();
            let mine = own.entry(key.clone()).or_default();
            let before = mine.len();
            mine.extend(more);
            changed |= mine.len() > before;
        }
        if !changed {
            break;
        }
    }
    own
}

/// Each calculated table and column whose table no filter of a role reaches, computed from one that role filters.
pub(crate) fn shown_to_roles(m: &SemanticModel, out: &mut Lint) {
    let roles: Vec<(&Role, HashSet<String>)> = m
        .roles
        .iter()
        .map(|r| (r, reached(m, r)))
        .filter(|(_, t)| !t.is_empty())
        .collect();
    if roles.is_empty() {
        return;
    }
    for ((kind, home, name), read) in reads(m) {
        // (a calculated table is its own site's name)
        let (table, column) = match kind {
            "calculated table" => (name.as_str(), None),
            "calculated column" => (home.as_str(), Some(name.as_str())),
            _ => continue,
        };
        let Some(t) = m.table(table) else { continue };
        let mut named: Vec<&str> = Vec::new();
        let mut from: Vec<&str> = Vec::new();
        for (r, reached) in roles.iter().filter(|(_, reached)| !reached.contains(table)) {
            let mut any = false;
            for x in m.tables.iter() {
                let lower = x.name.to_lowercase();
                if lower != table && read.contains(&lower) && reached.contains(&lower) {
                    any = true;
                    if !from.contains(&x.name.as_str()) {
                        from.push(&x.name);
                    }
                }
            }
            if any {
                named.push(&r.name);
            }
        }
        if named.is_empty() {
            continue;
        }
        let c = column.and_then(|c| t.columns.iter().find(|x| x.name.eq_ignore_ascii_case(c)));
        let object = c.map_or_else(|| dax_table(&t.name), |c| dax_column(&t.name, &c.name));
        let more = named.len().saturating_sub(MAX_ROLES);
        let mut who = named
            .iter()
            .take(MAX_ROLES)
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ");
        if more > 0 {
            who.push_str(&format!(" and {more} more"));
        }
        let tables: Vec<String> = from.iter().map(|t| dax_table(t)).collect();
        let mut location = vec![("table", json!(t.name)), ("roles", json!(named))];
        if let Some(c) = c {
            location.push(("column", json!(c.name)));
        }
        out.push(
            SHOWN_TO_ROLES,
            At {
                object_type: if c.is_some() { "CalculatedColumn" } else { "CalculatedTable" },
                object: object.clone(),
                table: Some(t.name.clone()),
                location: loc(&location),
                message: format!(
                    "{object} is computed from every row of {}, which {} {who} filters, and no filter of theirs reaches {}: \
                     its members see there what is hidden from them elsewhere",
                    tables.join(", "),
                    if named.len() == 1 { "role" } else { "each of the roles" },
                    dax_table(&t.name),
                ),
                suggestion: Some(format!(
                    "filter {} in the role too (role.set_filter), relate it to a table the role filters, or compute it in a measure",
                    dax_table(&t.name)
                )),
                fix: None,
            },
        );
    }
}
