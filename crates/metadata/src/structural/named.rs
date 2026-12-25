//! What of a model names a column or a hierarchy, for the objects a structural edit removes: the
//! metadata rows that do are named after it.
//!
//! Role: find model column

use bicraft_model::SemanticModel;
use serde_json::Value;

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn str_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

fn list(v: Option<&Value>) -> impl Iterator<Item = &Value> {
    v.and_then(Value::as_array).into_iter().flatten()
}

/// The kinds of rows by which `m` names `member` of `table`: a column, or with `hierarchy` a
/// hierarchy. Levels, `sortByColumn` and relationships are the caller's.
pub(super) fn still_named(
    m: &SemanticModel,
    table: &str,
    member: &str,
    hierarchy: bool,
) -> Vec<&'static str> {
    let key = if hierarchy { "hierarchy" } else { "column" };
    let pair = |v: Option<&Value>| {
        v.is_some_and(|v| {
            str_of(v, "table").is_some_and(|t| eq(t, table)) && str_of(v, key).is_some_and(|n| eq(n, member))
        })
    };
    let mut out = Vec::new();
    let mut add = |found: bool, kind: &'static str| {
        if found && !out.contains(&kind) {
            out.push(kind);
        }
    };
    for t in &m.tables {
        for c in &t.columns {
            let variation = |v: &Value| pair(v.get("defaultColumn")) || pair(v.get("defaultHierarchy"));
            add(list(c.extra.get("variations")).any(variation), "Variation");
            if hierarchy {
                continue;
            }
            let base = c.extra.get("alternateOf").and_then(|a| a.get("baseColumn"));
            add(pair(base), "AlternateOf");
            let groups = c
                .extra
                .get("relatedColumnDetails")
                .and_then(|d| d.get("groupByColumns"));
            let own = eq(&t.name, table)
                && list(groups).any(|g| str_of(g, "groupingColumn").is_some_and(|n| eq(n, member)));
            add(own, "GroupByColumn");
        }
        if hierarchy || !eq(&t.name, table) {
            continue;
        }
        let groups = list(t.extra.get("calendars")).flat_map(|c| list(c.get("calendarColumnGroups")));
        for g in groups {
            let primary = str_of(g, "primaryColumn").is_some_and(|n| eq(n, member));
            let others = ["associatedColumns", "columns"];
            let named = others
                .iter()
                .any(|k| list(g.get(*k)).any(|n| n.as_str().is_some_and(|n| eq(n, member))));
            add(primary || named, "CalendarColumnReference");
        }
    }
    if !hierarchy {
        let values = m.expressions.iter();
        let values = values.filter(|e| pair(e.extra.get("parameterValuesColumn")));
        add(values.count() > 0, "Expression");
        let hidden = m.roles.iter().flat_map(|r| &r.table_permissions);
        let mut hidden = hidden.filter(|p| eq(&p.table, table));
        add(
            hidden.any(|p| {
                list(p.extra.get("columnPermissions"))
                    .any(|c| str_of(c, "name").is_some_and(|n| eq(n, member)))
            }),
            "ColumnPermission",
        );
        let shown = list(m.extra.get("perspectives")).flat_map(|p| list(p.get("tables")));
        let mut shown = shown.filter(|t| str_of(t, "name").is_some_and(|n| eq(n, table)));
        add(
            shown.any(|t| list(t.get("columns")).any(|c| str_of(c, "name").is_some_and(|n| eq(n, member)))),
            "PerspectiveColumn",
        );
    }
    out
}
