//! The enumeration codes of a `metadata.sqlitedb` that no published object model names: a newer engine
//! wrote them. The model leaves them out ([`crate::build`]) and a save keeps them in the file, so the reader
//! says which.
//!
//! Role: validate sqlite model

use crate::codes;
use crate::input::{MetaValue, MetadataTables, Row};
use crate::spec::{self, Child, CodeFn, Kind, Ty};

/// Most codes said one by one.
const MAX_SAID: usize = 20;
/// Deepest collection of a collection of the specification (it has no cycle).
const MAX_DEPTH: usize = 8;

/// The codes the typed objects read, by table and column.
const TYPED: &[(&str, &str, CodeFn)] = &[
    ("Model", "DefaultMode", codes::mode),
    ("Model", "DefaultDataView", codes::data_view),
    (
        "Model",
        "DefaultPowerBIDataSourceVersion",
        codes::power_bi_data_source_version,
    ),
    (
        "Model",
        "DataSourceVariablesOverrideBehavior",
        codes::data_source_variables_override,
    ),
    ("Model", "DirectLakeBehavior", codes::direct_lake_behavior),
    ("Model", "ValueFilterBehavior", codes::value_filter_behavior),
    (
        "Model",
        "SelectionExpressionBehavior",
        codes::selection_expression_behavior,
    ),
    ("Model", "MetadataAccessPolicy", codes::metadata_category),
    (
        "Model",
        "DefaultDirectLakeIndexingBehavior",
        codes::direct_lake_indexing_behavior,
    ),
    (
        "Table",
        "DirectLakeIndexingBehavior",
        codes::direct_lake_indexing_behavior,
    ),
    ("Column", "Type", codes::column_type),
    ("Column", "ExplicitDataType", typed),
    ("Column", "InferredDataType", typed),
    ("Column", "Alignment", codes::alignment),
    ("Column", "EncodingHint", codes::encoding_hint),
    ("Column", "SummarizeBy", codes::summarize_by),
    ("Partition", "Type", codes::partition_source_type),
    ("Partition", "Mode", codes::mode),
    ("Partition", "DataView", codes::data_view),
    ("Relationship", "JoinOnDateBehavior", codes::join_on_date),
    (
        "Relationship",
        "SecurityFilteringBehavior",
        codes::security_filtering,
    ),
    ("Relationship", "CrossFilteringBehavior", codes::cross_filtering),
    ("Relationship", "FromCardinality", codes::cardinality),
    ("Relationship", "ToCardinality", codes::cardinality),
    ("Expression", "Kind", codes::expression_kind),
    (
        "TablePermission",
        "MetadataPermission",
        codes::metadata_permission,
    ),
    ("Role", "ModelPermission", codes::model_permission),
];

/// A data type's code: those the model has a type for, and the two that say there is none yet.
fn typed(code: i64) -> Option<&'static str> {
    let known = codes::data_type(code) != bicraft_model::DataType::Unknown || matches!(code, 0 | 1 | 19 | 20);
    known.then_some("")
}

/// A sentence for each table, column and code not known, with the objects that have it.
pub(crate) fn codes(t: &MetadataTables) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (table, column, known) in TYPED {
        check(t, table, column, *known, &mut out);
    }
    let mut seen: Vec<&'static str> = Vec::new();
    for children in [
        spec::MODEL_CHILDREN,
        spec::TABLE_CHILDREN,
        spec::COLUMN_CHILDREN,
        spec::MEASURE_CHILDREN,
        spec::PARTITION_CHILDREN,
        spec::ROLE_CHILDREN,
        spec::TABLE_PERMISSION_CHILDREN,
        spec::EXPRESSION_CHILDREN,
    ] {
        nested(t, children, MAX_DEPTH, &mut seen, &mut out);
    }
    let more = out.len().saturating_sub(MAX_SAID);
    out.truncate(MAX_SAID);
    if more > 0 {
        out.push(format!("and {more} other settings this version does not know"));
    }
    out
}

fn nested(
    t: &MetadataTables,
    children: &'static [Child],
    depth: usize,
    seen: &mut Vec<&'static str>,
    out: &mut Vec<String>,
) {
    let Some(left) = depth.checked_sub(1) else { return };
    for c in children {
        let kind: &'static Kind = c.kind;
        if seen.contains(&kind.table) {
            continue;
        }
        seen.push(kind.table);
        for p in kind.props {
            if let Ty::Code(known, _) = p.ty {
                check(t, kind.table, p.col, known, out);
            }
        }
        nested(t, kind.children, left, seen, out);
    }
}

fn check(t: &MetadataTables, table: &str, column: &str, known: CodeFn, out: &mut Vec<String>) {
    let mut found: Vec<(i64, Vec<String>)> = Vec::new();
    for row in t.rows(table).iter().map(Row) {
        // (none of them names its zero but as unset)
        let Some(code) = row.int(column).filter(|c| *c != 0) else {
            continue;
        };
        if known(code).is_some() {
            continue;
        }
        let name = ["Name", "ExplicitName"]
            .iter()
            .find_map(|c| match row.get(c) {
                Some(MetaValue::Text(n)) if !n.is_empty() => Some(format!("`{n}`")),
                _ => None,
            })
            .unwrap_or_else(|| "without a name".into());
        match found.iter_mut().find(|(c, _)| *c == code) {
            Some((_, names)) => names.push(name),
            None => found.push((code, vec![name])),
        }
    }
    for (code, names) in found {
        let more = names.len().saturating_sub(3);
        let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
        let tail = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        out.push(format!(
            "{table} {}{tail}: {column} {code} is not known to this version, which leaves it out; saving this file \
             keeps it, another format loses it",
            shown.join(", ")
        ));
    }
}
