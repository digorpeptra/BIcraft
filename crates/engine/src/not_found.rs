//! What a command says about a name the model or the report does not have: the closest one that
//! exists, or the first of those that do, so that the next try is the right one.
//!
//! Under a server's model roles no name is told: the closest one may be one they hide
//! (`role_metadata.rs`).
//!
//! Role: describe error

use bicraft_model::{SemanticModel, Table};
use bicraft_report::{Page, Report};
use serde_json::Value;

/// Most names listed when none is close.
const MAX_LISTED: usize = 5;
/// Longest name repeated whole, in characters.
const MAX_SHOWN: usize = 100;

/// `name` between backquotes, a long one cut.
pub(crate) fn quoted(name: &str) -> String {
    match name.char_indices().nth(MAX_SHOWN) {
        Some((at, _)) => format!("`{}…`", name.get(..at).unwrap_or_default()),
        None => format!("`{name}`"),
    }
}

/// `error` with the name of `names` closest to `word`, or the first of them (`kind`: what they are, in the
/// plural).
pub(crate) fn with_names<'a>(
    error: String,
    word: &str,
    kind: &str,
    names: impl Iterator<Item = &'a str> + Clone,
) -> String {
    if crate::call_scope::served_now().is_some() {
        return error;
    }
    if let Some(near) = bicraft_visuals::suggest(word, names.clone()) {
        return format!("{error}; did you mean {}?", quoted(near));
    }
    let mut listed: Vec<String> = names.clone().take(MAX_LISTED).map(quoted).collect();
    if listed.is_empty() {
        return format!("{error} (there are no {kind})");
    }
    if names.count() > MAX_LISTED {
        listed.push("…".into());
    }
    format!("{error} ({kind}: {})", listed.join(", "))
}

pub(crate) fn table(m: &SemanticModel, name: &str) -> String {
    with_names(
        format!("no table named {}", quoted(name)),
        name,
        "tables",
        m.tables.iter().map(|t| t.name.as_str()),
    )
}

pub(crate) fn column(t: &Table, name: &str) -> String {
    with_names(
        format!("table {} has no column {}", quoted(&t.name), quoted(name)),
        name,
        "columns",
        columns(t),
    )
}

fn columns(t: &Table) -> impl Iterator<Item = &str> + Clone {
    t.columns
        .iter()
        .filter(|c| !c.is_row_number())
        .map(|c| c.name.as_str())
}

/// A name after a table's in a field: a column or a measure.
pub(crate) fn column_or_measure(t: &Table, name: &str) -> String {
    with_names(
        format!(
            "table {} has no column or measure {}",
            quoted(&t.name),
            quoted(name)
        ),
        name,
        "columns and measures",
        columns(t).chain(t.measures.iter().map(|x| x.name.as_str())),
    )
}

pub(crate) fn measure(m: &SemanticModel, name: &str) -> String {
    with_names(
        format!("no measure named {}", quoted(name)),
        name,
        "measures",
        m.tables
            .iter()
            .flat_map(|t| t.measures.iter().map(|x| x.name.as_str())),
    )
}

/// A bookmark is shown by the name its pane has.
pub(crate) fn bookmark(r: &Report, name: &str) -> String {
    let names: Vec<String> = r.bookmarks.iter().map(crate::bookmarks::bookmark_name).collect();
    with_names(
        format!("the report has no bookmark named {}", quoted(name)),
        name,
        "bookmarks",
        names.iter().map(String::as_str),
    )
}

pub(crate) fn hierarchy(t: &Table, name: &str) -> String {
    let list = t.extra.get("hierarchies").and_then(Value::as_array);
    with_names(
        format!(
            "table {} has no hierarchy named {}",
            quoted(&t.name),
            quoted(name)
        ),
        name,
        "hierarchies",
        list.into_iter()
            .flatten()
            .filter_map(|h| h.get("name").and_then(Value::as_str)),
    )
}

pub(crate) fn partition(t: &Table, name: &str) -> String {
    with_names(
        format!(
            "table {} has no partition named {}",
            quoted(&t.name),
            quoted(name)
        ),
        name,
        "partitions",
        t.partitions.iter().map(|p| p.name.as_str()),
    )
}

/// A user-defined function; `all`: the model's.
pub(crate) fn function<'a>(all: impl Iterator<Item = &'a str> + Clone, name: &str) -> String {
    with_names(
        format!("the model has no user-defined function {}", quoted(name)),
        name,
        "functions",
        all,
    )
}

/// Relationships' names are mostly GUIDs: what they join says which is meant.
pub(crate) fn relationship(name: &str) -> String {
    format!(
        "no relationship named {} (relationship.list gives the names; `from` and `to` also say which one)",
        quoted(name)
    )
}

pub(crate) fn role(m: &SemanticModel, name: &str) -> String {
    with_names(
        format!("no role named {}", quoted(name)),
        name,
        "roles",
        m.roles.iter().map(|r| r.name.as_str()),
    )
}

/// A Power Query query: a table one loads, or a shared expression.
pub(crate) fn query(m: &SemanticModel, name: &str) -> String {
    let loaded = m.tables.iter().filter(|t| {
        t.partitions
            .iter()
            .any(|p| p.source_type.eq_ignore_ascii_case("m"))
    });
    with_names(
        format!("the model has no query {}", quoted(name)),
        name,
        "queries",
        loaded
            .map(|t| t.name.as_str())
            .chain(m.expressions.iter().map(|e| e.name.as_str())),
    )
}

/// A page is shown by the name its tab has.
pub(crate) fn page(r: &Report, name: &str) -> String {
    with_names(
        format!("no page named {}", quoted(name)),
        name,
        "pages",
        r.pages.iter().map(|p| p.display_name.as_str()),
    )
}

/// Visuals' names are drawn at random: the command that lists them says more than one of them.
pub(crate) fn visual(p: &Page, name: &str) -> String {
    format!(
        "page {} has no visual named {} (report.summary lists them)",
        quoted(&p.display_name),
        quoted(name)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> SemanticModel {
        let table = |name: &str| Table {
            name: name.into(),
            ..Table::default()
        };
        SemanticModel {
            tables: ["Sales", "Product", "Date", "Store", "Region", "Budget"]
                .map(table)
                .into(),
            ..SemanticModel::default()
        }
    }

    #[test]
    fn the_closest_name_is_told_or_the_first_ones() {
        let m = model();
        let near = super::table(&m, "Slaes");
        assert!(near.ends_with("did you mean `Sales`?"), "{near}");
        let far = super::table(&m, "Customers of the north");
        assert!(far.contains("`Product`") && far.ends_with("…)"), "{far}");
        assert!(!far.contains("Budget"), "{far}");
        let none = super::role(&m, "Reader");
        assert!(none.contains("no roles"), "{none}");
        assert!(super::table(&m, &"x".repeat(70_000)).len() < 1000);
    }

    #[test]
    fn under_a_servers_roles_no_name_is_told() {
        let _roles = crate::call_scope::served_roles(Some(crate::ServedRoles {
            roles: vec!["North".into()],
            user: "reader".into(),
            custom_data: None,
        }));
        let e = super::table(&model(), "Slaes");
        assert!(e.contains("Slaes") && !e.contains("Sales"), "{e}");
    }
}
