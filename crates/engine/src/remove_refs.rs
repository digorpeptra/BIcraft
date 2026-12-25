//! Dropping what still names a removed column, measure, hierarchy or table, besides translations and
//! perspectives (`translations.rs`, `perspectives.rs`): column groups of calendars, the columns a
//! role hides, group-by columns, aggregation mappings, variations, the default measure and the
//! column a parameter takes its values from. A file that keeps such a name does not load, and a PBIX
//! cannot be written with one. Only what the edit removed goes: a name that meant nothing before it
//! stays as it is.
//!
//! Role: remove model

use std::collections::{HashMap, HashSet};

use bicraft_model::{Properties, SemanticModel};
use serde_json::{Value, json};

/// The names of a table's members, lower-cased.
struct Members {
    columns: HashSet<String>,
    measures: HashSet<String>,
    hierarchies: HashSet<String>,
}

/// One kind of members of a table.
type Kind = fn(&Members) -> &HashSet<String>;

struct Names(HashMap<String, Members>);

fn lower(s: &str) -> String {
    s.to_lowercase()
}

fn str_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

impl Names {
    fn of(m: &SemanticModel) -> Self {
        let hierarchies = |t: &bicraft_model::Table| {
            let list = t.extra.get("hierarchies").and_then(Value::as_array);
            list.into_iter()
                .flatten()
                .filter_map(|h| str_of(h, "name").map(lower))
                .collect()
        };
        Names(
            m.tables
                .iter()
                .map(|t| {
                    let members = Members {
                        columns: t.columns.iter().map(|c| lower(&c.name)).collect(),
                        measures: t.measures.iter().map(|x| lower(&x.name)).collect(),
                        hierarchies: hierarchies(t),
                    };
                    (lower(&t.name), members)
                })
                .collect(),
        )
    }

    fn has(&self, table: &str, member: &str, of: Kind) -> bool {
        self.0
            .get(&lower(table))
            .is_some_and(|t| of(t).contains(&lower(member)))
    }

    /// Whether `v`, `{table, column | measure | hierarchy}`, names an object of the model.
    fn finds(&self, v: &Value) -> bool {
        let of: [(&str, Kind); 3] = [
            ("column", |m| &m.columns),
            ("measure", |m| &m.measures),
            ("hierarchy", |m| &m.hierarchies),
        ];
        str_of(v, "table").is_some_and(|table| {
            let mut members = of.iter().filter_map(|(key, of)| Some((str_of(v, key)?, *of)));
            self.0.contains_key(&lower(table)) && members.all(|(n, of)| self.has(table, n, of))
        })
    }
}

/// The names before an edit and after it.
struct Edit {
    before: Names,
    after: Names,
}

impl Edit {
    /// Whether the edit removed what `v` names.
    fn gone(&self, v: Option<&Value>) -> bool {
        v.is_some_and(|v| self.before.finds(v) && !self.after.finds(v))
    }

    fn table_gone(&self, name: &str) -> bool {
        let name = lower(name);
        self.before.0.contains_key(&name) && !self.after.0.contains_key(&name)
    }

    /// Whether `column` of `table` is still there, or never was.
    fn keeps(&self, table: &str, column: &str) -> bool {
        !self.before.has(table, column, |t| &t.columns) || self.after.has(table, column, |t| &t.columns)
    }
}

/// Keeps the names of the list `key` of `o` that `keep`; whether one was dropped. An emptied list
/// goes with its key.
fn retain_names(o: &mut Properties, key: &str, keep: &dyn Fn(&str) -> bool) -> bool {
    let Some(list) = o.get_mut(key).and_then(Value::as_array_mut) else {
        return false;
    };
    let before = list.len();
    list.retain(|v| {
        let name = v
            .as_str()
            .or_else(|| str_of(v, "groupingColumn"))
            .or_else(|| str_of(v, "name"));
        name.is_none_or(keep)
    });
    let dropped = list.len() != before;
    if dropped && list.is_empty() {
        o.shift_remove(key);
    }
    dropped
}

/// The column groups of one calendar without the columns that are gone.
fn calendar(o: &mut Properties, has: &dyn Fn(&str) -> bool) -> bool {
    let Some(groups) = o.get_mut("calendarColumnGroups").and_then(Value::as_array_mut) else {
        return false;
    };
    let mut changed = false;
    groups.retain_mut(|g| {
        let Some(g) = g.as_object_mut() else { return true };
        let primary = g.get("primaryColumn").and_then(Value::as_str);
        // a time unit is its primary column: the others only go with it
        if primary.is_some_and(|c| !has(c)) {
            changed = true;
            return false;
        }
        changed |= retain_names(g, "associatedColumns", has);
        let emptied = retain_names(g, "columns", has);
        changed |= emptied;
        !emptied || g.contains_key("columns")
    });
    changed
}

/// Drops from `m`, edited from `before`, the references described above to what the edit removed.
/// Returns `{kind, table?, name?}` for each object that lost one.
pub(crate) fn drop_dangling(before: &SemanticModel, m: &mut SemanticModel) -> Vec<Value> {
    let names = Edit {
        before: Names::of(before),
        after: Names::of(m),
    };
    let mut out = Vec::new();
    if names.gone(m.extra.get("defaultMeasure")) {
        m.extra.shift_remove("defaultMeasure");
        out.push(json!({"kind": "default measure"}));
    }
    for e in &mut m.expressions {
        if names.gone(e.extra.get("parameterValuesColumn")) {
            e.extra.shift_remove("parameterValuesColumn");
            out.push(json!({"kind": "parameter values", "name": e.name}));
        }
    }
    for r in &mut m.roles {
        for p in &mut r.table_permissions {
            let table = p.table.clone();
            let has = |c: &str| names.keeps(&table, c);
            if retain_names(&mut p.extra, "columnPermissions", &has) {
                out.push(json!({"kind": "role", "name": r.name, "table": table}));
            }
        }
    }
    for t in &mut m.tables {
        let table = t.name.clone();
        let has = |c: &str| names.keeps(&table, c);
        for c in &mut t.columns {
            let mut changed = false;
            let base = c.extra.get("alternateOf");
            if names.gone(base.and_then(|a| a.get("baseColumn")))
                || base
                    .and_then(|a| str_of(a, "baseTable"))
                    .is_some_and(|b| names.table_gone(b))
            {
                c.extra.shift_remove("alternateOf");
                changed = true;
            }
            if let Some(list) = c.extra.get_mut("variations").and_then(Value::as_array_mut) {
                let before = list.len();
                list.retain(|v| {
                    !names.gone(v.get("defaultHierarchy")) && !names.gone(v.get("defaultColumn"))
                });
                changed |= list.len() != before;
                if list.is_empty() && changed {
                    c.extra.shift_remove("variations");
                }
            }
            if let Some(d) = c
                .extra
                .get_mut("relatedColumnDetails")
                .and_then(Value::as_object_mut)
                && retain_names(d, "groupByColumns", &has)
            {
                changed = true;
                if d.is_empty() {
                    c.extra.shift_remove("relatedColumnDetails");
                }
            }
            if changed {
                out.push(json!({"kind": "column properties", "table": table, "name": c.name}));
            }
        }
        let calendars = t.extra.get_mut("calendars").and_then(Value::as_array_mut);
        for c in calendars.into_iter().flatten().filter_map(Value::as_object_mut) {
            if calendar(c, &has) {
                out.push(json!({"kind": "calendar", "table": table, "name": c.get("name")}));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_model::{Column, Measure, Role, Table, TablePermission};

    fn model() -> SemanticModel {
        let column = |n: &str| Column {
            name: n.into(),
            ..Column::default()
        };
        let mut date = Table {
            name: "Date".into(),
            columns: vec![column("Day"), column("Month"), column("Month name")],
            ..Table::default()
        };
        date.extra.insert(
            "calendars".into(),
            json!([{"name": "Fiscal", "calendarColumnGroups": [
                {"timeUnit": "date", "primaryColumn": "Day"},
                {"timeUnit": "month", "primaryColumn": "Month", "associatedColumns": ["Month name"]},
                {"columns": ["Month name", "Day"]},
            ]}]),
        );
        let mut total = Table {
            name: "Totals".into(),
            columns: vec![column("Month")],
            measures: vec![Measure {
                name: "Sum".into(),
                ..Measure::default()
            }],
            ..Table::default()
        };
        let month = json!({"table": "date", "column": "month"});
        total.columns[0].extra.insert(
            "alternateOf".into(),
            json!({"summarization": "groupBy", "baseColumn": month}),
        );
        let mut hidden = TablePermission {
            table: "Date".into(),
            ..TablePermission::default()
        };
        hidden.extra.insert(
            "columnPermissions".into(),
            json!([{"name": "Month", "metadataPermission": "none"}]),
        );
        let mut m = SemanticModel {
            tables: vec![date, total],
            roles: vec![Role {
                name: "R".into(),
                table_permissions: vec![hidden],
                ..Role::default()
            }],
            ..SemanticModel::default()
        };
        m.extra.insert(
            "defaultMeasure".into(),
            json!({"table": "Totals", "measure": "Sum"}),
        );
        m
    }

    #[test]
    fn what_names_a_removed_object_goes_with_it() {
        let whole = model();
        let mut m = whole.clone();
        assert_eq!(drop_dangling(&whole, &mut m), Vec::<Value>::new());
        assert_eq!(m, whole);
        // what never named anything stays
        let mut unknown = whole.clone();
        unknown.tables[1].columns[0].extra["alternateOf"]["baseColumn"]["column"] = json!("Week");
        let mut m = unknown.clone();
        assert_eq!(drop_dangling(&unknown, &mut m), Vec::<Value>::new());
        assert_eq!(m, unknown);
        let mut m = whole.clone();

        m.tables[0].columns.retain(|c| c.name != "Month");
        assert_eq!(drop_dangling(&whole, &mut m).len(), 3);
        assert_eq!(
            m.tables[0].extra["calendars"][0]["calendarColumnGroups"],
            json!([{"timeUnit": "date", "primaryColumn": "Day"}, {"columns": ["Month name", "Day"]}])
        );
        assert!(m.tables[1].columns[0].extra.is_empty());
        assert!(m.roles[0].table_permissions[0].extra.is_empty());

        let before = m.clone();
        m.tables.truncate(1);
        drop_dangling(&before, &mut m);
        assert!(m.extra.is_empty(), "{:?}", m.extra);
    }
}
