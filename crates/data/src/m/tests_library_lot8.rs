//! The library functions of G108's eighth lot (2026-12-12): `Parquet.Metadata` on files written
//! by `bicraft-parquet`'s test writer, and the refusal of `SqlExpression.SchemaFrom` and
//! `SqlExpression.ToExpression`. The M reference gives `Parquet.Metadata` no shape: the record is
//! the Parquet specification's `FileMetaData`, BIcraft's reading; none was compared with Desktop.

use bicraft_parquet::write::{Codec, Column as PqColumn, File, Logical, Unit};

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

/// A binary literal of `bytes`.
fn binary(bytes: &[u8]) -> String {
    let items: Vec<String> = bytes.iter().map(u8::to_string).collect();
    format!("#binary({{{}}})", items.join(", "))
}

fn sample() -> String {
    let file = File::new()
        .column(PqColumn::int64("Id", vec![Some(1), None, Some(3)]))
        .column(PqColumn::text("Name", vec![Some("a"), Some("b"), None]).required())
        .column(
            PqColumn::int64("At", vec![Some(0), Some(1), Some(2)]).logical(Logical::Timestamp {
                utc: true,
                unit: Unit::Millis,
            }),
        )
        .codec(Codec::Snappy)
        .group_rows(2)
        .created_by("bicraft test writer")
        .key_value("origin", Some("lot 8"))
        .key_value("bare", None)
        .to_bytes();
    format!("Parquet.Metadata({})", binary(&file))
}

#[test]
fn parquet_metadata_reads_the_footer() {
    let m = sample();
    eq(&format!("{m}[num_rows]"), "3");
    eq(&format!("{m}[created_by]"), "\"bicraft test writer\"");
    eq(&format!("{m}[version] > 0"), "true");
    eq(
        &format!("Record.FieldNames({m})"),
        "{\"version\", \"schema\", \"num_rows\", \"row_groups\", \"key_value_metadata\", \"created_by\"}",
    );
    // the schema, root first
    eq(
        &format!("{m}[schema][name]"),
        "{\"schema\", \"Id\", \"Name\", \"At\"}",
    );
    eq(&format!("{m}[schema]{{0}}[num_children]"), "3");
    eq(&format!("{m}[schema]{{0}}[type]"), "null");
    eq(&format!("{m}[schema]{{1}}[type]"), "\"INT64\"");
    eq(&format!("{m}[schema]{{1}}[repetition_type]"), "\"OPTIONAL\"");
    eq(&format!("{m}[schema]{{2}}[repetition_type]"), "\"REQUIRED\"");
    eq(&format!("{m}[schema]{{2}}[logical_type]"), "[STRING = []]");
    eq(
        &format!("{m}[schema]{{3}}[logical_type]"),
        "[TIMESTAMP = [isAdjustedToUTC = true, unit = \"MILLIS\"]]",
    );
    // two row groups whose rows add up to the file's, each with a chunk per column
    let groups = format!("{m}[row_groups]");
    eq(&format!("Table.RowCount({groups})"), "2");
    eq(&format!("List.Sum({groups}[num_rows])"), "3");
    let chunks = format!("{groups}{{1}}[columns]");
    eq(&format!("Table.RowCount({chunks})"), "3");
    eq(&format!("{chunks}{{1}}[path_in_schema]"), "{\"Name\"}");
    eq(&format!("{chunks}{{1}}[type]"), "\"BYTE_ARRAY\"");
    eq(&format!("{chunks}{{1}}[codec]"), "\"SNAPPY\"");
    eq(&format!("{chunks}{{0}}[num_values]"), "1");
    eq(&format!("{chunks}{{0}}[file_path]"), "null");
    eq(&format!("List.Count({chunks}{{0}}[encodings]) > 0"), "true");
    eq(&format!("{chunks}{{0}}[data_page_offset] > 0"), "true");
    // key-value pairs, a key without a value kept
    eq(&format!("{m}[key_value_metadata][key]"), "{\"origin\", \"bare\"}");
    eq(&format!("{m}[key_value_metadata][value]"), "{\"lot 8\", null}");
}

#[test]
fn parquet_metadata_reads_files_parquet_document_refuses() {
    let nested = File::new()
        .column(PqColumn::int32("A", vec![Some(1)]))
        .nested_group("G")
        .to_bytes();
    let bin = binary(&nested);
    eq(
        &format!("Parquet.Metadata({bin})[schema][name]"),
        "{\"schema\", \"A\", \"G\", \"x\"}",
    );
    eq(
        &format!("Parquet.Metadata({bin})[schema]{{2}}[num_children]"),
        "1",
    );
    assert!(load_m(&format!("Parquet.Document({bin})"), &Limits::default()).is_err());
}

#[test]
fn parquet_metadata_of_a_broken_file_is_an_error() {
    fails("Parquet.Metadata(#binary({1, 2, 3}))");
    let file = File::new().column(PqColumn::int32("A", vec![Some(1)])).to_bytes();
    let cut = file.get(..file.len() - 9).unwrap_or_default();
    fails(&format!("Parquet.Metadata({})", binary(cut)));
}

#[test]
fn sql_expression_functions_are_refused() {
    for q in [
        "SqlExpression.SchemaFrom([])",
        "SqlExpression.ToExpression(\"select 1\", [])",
    ] {
        let r = load_m(q, &Limits::default());
        assert!(
            matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("internal")),
            "{q}: {r:?}"
        );
    }
}
