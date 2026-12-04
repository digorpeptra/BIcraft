//! Column lineage through a query's steps (`lineage.rs`): renames, added columns, expanded
//! merges and navigation are followed back to the source; what the text does not show is said.

use super::Limits;
use super::lineage::{Origin, trace};

fn lim() -> Limits {
    Limits::default()
}

#[test]
fn a_renamed_csv_column_goes_back_to_its_header_in_the_file() {
    let q = "let\n    Source = Csv.Document(File.Contents(\"sales.csv\"), [Delimiter=\",\"]),\n    \
             Promoted = Table.PromoteHeaders(Source),\n    \
             Typed = Table.TransformColumnTypes(Promoted, {{\"amt\", type number}}),\n    \
             Renamed = Table.RenameColumns(Typed, {{\"amt\", \"Amount\"}, {\"qty\", \"Quantity\"}})\nin\n    Renamed";
    let t = trace(q, "Amount", None, &lim());
    let Origin::Source { step, column, .. } = &t.origin else {
        panic!("{t:?}");
    };
    assert_eq!((step.as_str(), column.as_str()), ("Source", "amt"));
    let actions: Vec<&str> = t.hops.iter().map(|h| h.action).collect();
    assert_eq!(actions, ["promoted_headers", "type", "renamed"]);
    let last = t.hops.last().unwrap();
    assert_eq!((last.from.as_str(), last.to.as_str()), ("amt", "Amount"));
}

#[test]
fn an_added_column_lists_the_columns_its_formula_reads_and_the_step_before() {
    let q = "let\n    Source = #table({\"P\", \"Q\"}, {{1, 2}}),\n    \
             Added = Table.AddColumn(Source, \"Total\", each [P] * [Q] + [P])\nin\n    Added";
    let t = trace(q, "Total", None, &lim());
    let Origin::Computed { reads, before, .. } = &t.origin else {
        panic!("{t:?}");
    };
    assert_eq!(reads, &["P", "Q"]);
    assert_eq!(before.as_deref(), Some("Source"));
    // a column read from the step before goes on to the source
    let back = trace(q, "P", Some("Source"), &lim());
    assert!(matches!(back.origin, Origin::Source { .. }), "{back:?}");
}

#[test]
fn an_expanded_merge_goes_to_the_merged_querys_column_and_a_reference_to_its_query() {
    let q = "let\n    Source = Orders,\n    \
             Merged = Table.NestedJoin(Source, {\"PK\"}, Products, {\"PK\"}, \"P\", JoinKind.LeftOuter),\n    \
             Expanded = Table.ExpandTableColumn(Merged, \"P\", {\"Name\"}, {\"Product\"})\nin\n    Expanded";
    let t = trace(q, "Product", None, &lim());
    assert_eq!(
        t.origin,
        Origin::Query {
            step: "Merged".into(),
            query: "Products".into(),
            column: "Name".into()
        }
    );
    // a column that was not expanded comes from the referenced query
    let t = trace(q, "PK", None, &lim());
    assert!(
        matches!(&t.origin, Origin::Query { query, .. } if query == "Orders"),
        "{t:?}"
    );
}

#[test]
fn navigation_into_a_database_is_a_hop_with_its_keys() {
    let q = "let\n    Source = Sql.Database(\"srv\", \"db\"),\n    \
             Sales = Source{[Schema=\"dbo\", Item=\"Sales\"]}[Data]\nin\n    Sales";
    let t = trace(q, "Amount", None, &lim());
    assert!(
        matches!(&t.origin, Origin::Source { step, .. } if step == "Source"),
        "{t:?}"
    );
    let detail = t.hops.first().and_then(|h| h.detail.clone()).unwrap_or_default();
    assert!(detail.contains("Item=Sales"), "{detail}");
}

#[test]
fn what_the_text_does_not_show_is_unknown_with_a_reason() {
    for q in [
        "let\n    A = #table({\"X\"}, {{1}}),\n    B = Table.Combine({A, A})\nin\n    B",
        "let\n    A = #table({\"X\"}, {{1}}),\n    B = fxClean(A)\nin\n    B",
        "let\n    A = B,\n    B = A\nin\n    B",
        "let\n    A = \nin A",
    ] {
        let t = trace(q, "X", None, &lim());
        assert!(matches!(t.origin, Origin::Unknown { .. }), "{q}: {t:?}");
    }
}
