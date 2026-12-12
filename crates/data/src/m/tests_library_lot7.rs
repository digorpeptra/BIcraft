//! The library functions of G108's seventh lot (2026-12-11): `Tables.GetRelationships` and
//! `Table.FilterWithDataTable`'s refusal (a connector's tables are tested with the connectors,
//! `tests_connect.rs`). The M reference describes neither result: the cases are BIcraft's
//! reading; none was compared with Desktop.

use super::*;

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

const NAV: &str = "#table({\"Name\", \"Data\", \"T\"}, {\
     {\"a\", #table({\"id\"}, {{1}}), #table({\"a_id\"}, {{1}})}, {\"b\", null, null}})";

#[test]
fn tables_built_in_m_have_no_relationships() {
    let rel = format!("Tables.GetRelationships({NAV})");
    eq(&format!("Table.RowCount({rel})"), "0");
    eq(
        &format!("Table.ColumnNames({rel})"),
        "{\"FromTable\", \"FromColumns\", \"ToTable\", \"ToColumns\"}",
    );
    eq(
        &format!("Table.RowCount(Tables.GetRelationships({NAV}, \"T\"))"),
        "0",
    );
    eq(
        &format!("Table.RowCount(Tables.GetRelationships({NAV}, null))"),
        "0",
    );
    // no such column, a cell that is not a table
    fails(&format!("Tables.GetRelationships({NAV}, \"Missing\")"));
    fails(&format!("Tables.GetRelationships({NAV}, \"Name\")"));
    fails("Tables.GetRelationships({1})");
}

#[test]
fn filter_with_data_table_is_refused() {
    let r = load_m(
        "Table.FilterWithDataTable(#table({\"A\"}, {{1}}), \"id\")",
        &Limits::default(),
    );
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("internal")),
        "{r:?}"
    );
}
