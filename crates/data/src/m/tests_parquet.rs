//! `Parquet.Document` over files written by `bicraft_parquet::write` (BIcraft's own test writer).

use bicraft_parquet::write::{Codec, Column as C, Encoding, File, Logical, Unit};

use crate::{CellValue, Error, Limits, SourceOptions};

fn sample() -> Vec<u8> {
    File::new()
        .codec(Codec::Snappy)
        .group_rows(2)
        .column(C::int64("Id", vec![Some(1), Some(2), Some(3)]).required())
        .column(C::text("Name", vec![Some("ab"), None, Some("cd")]).encoding(Encoding::Dictionary))
        .column(C::double("Amount", vec![Some(1.5), Some(-2.0), None]))
        .column(C::int32("Day", vec![Some(0), Some(1), Some(19_000)]).logical(Logical::Date))
        .column(
            C::int64("At", vec![Some(1_000), None, Some(86_400_000_000)]).logical(Logical::Timestamp {
                utc: false,
                unit: Unit::Micros,
            }),
        )
        .column(
            C::int64("Price", vec![Some(12_345), Some(-1), Some(0)]).logical(Logical::Decimal {
                scale: 2,
                precision: 10,
            }),
        )
        .column(C::boolean("Ok", vec![Some(true), Some(false), None]))
        .column(
            C::int32("Small", vec![Some(1), Some(2), Some(3)]).logical(Logical::Integer {
                bits: 16,
                signed: true,
            }),
        )
        .to_bytes()
}

fn setup(bytes: &[u8]) -> (crate::tempdir::TempDir, SourceOptions, String) {
    let dir = crate::tempdir::TempDir::new("mq-parquet");
    let path = dir.join("data.parquet");
    std::fs::write(&path, bytes).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let p = path.to_str().unwrap().replace('"', "\"\"");
    (dir, opts, p)
}

fn texts(d: &crate::TableData, col: &str) -> Vec<String> {
    d.column(col)
        .unwrap()
        .values
        .iter()
        .map(|v| match v {
            CellValue::Text(t) => t.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn a_parquet_file_loads_typed() {
    let (_dir, opts, p) = setup(&sample());
    let doc = format!("Parquet.Document(File.Contents(\"{p}\"))");
    let schema = super::load_m_with(&format!("Table.Schema({doc})"), &opts).unwrap();
    assert_eq!(
        texts(&schema, "TypeName"),
        [
            "Int64.Type",
            "Text.Type",
            "Double.Type",
            "Date.Type",
            "Datetime.Type",
            "Decimal.Type",
            "Logical.Type",
            "Int16.Type"
        ]
    );
    let d = super::load_m_with(&doc, &opts).unwrap();
    assert_eq!(d.row_count(), 3);
    assert_eq!(d.column("Id").unwrap().values[2], CellValue::Int(3));
    assert_eq!(texts(&d, "Name")[0], "ab");
    assert_eq!(d.column("Name").unwrap().values[1], CellValue::Null);
    assert_eq!(d.column("Amount").unwrap().values[0], CellValue::Real(1.5));
    assert_eq!(d.column("Ok").unwrap().values[1], CellValue::Bool(false));
    // dates and timestamps: 1970-01-01 is M's day 25,569
    let as_text = super::load_m_with(
        &format!(
            "Table.TransformColumns({doc}, {{{{\"Day\", each Date.ToText(_, \"yyyy-MM-dd\")}}, \
             {{\"At\", each if _ = null then null else DateTime.ToText(_, \"yyyy-MM-dd HH:mm:ss.fff\")}}, \
             {{\"Price\", Number.ToText}}}})"
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(texts(&as_text, "Day"), ["1970-01-01", "1970-01-02", "2022-01-08"]);
    assert_eq!(texts(&as_text, "At")[0], "1970-01-01 00:00:00.001");
    assert_eq!(texts(&as_text, "At")[2], "1970-01-02 00:00:00.000");
    assert_eq!(texts(&as_text, "Price"), ["123.45", "-0.01", "0.00"]);
}

#[test]
fn bad_files_options_and_caps() {
    // a damaged file is a catchable DataFormat.Error
    let (_dir, opts, p) = setup(b"PAR1 not really parquet PAR1");
    let m = format!(
        "#table({{\"R\"}}, {{{{try Parquet.Document(File.Contents(\"{p}\")) otherwise \"caught\"}}}})"
    );
    let d = super::load_m_with(&m, &opts).unwrap();
    assert_eq!(texts(&d, "R"), ["caught"]);
    let d = super::load_m_with(
        &format!("#table({{\"R\"}}, {{{{(try Parquet.Document(File.Contents(\"{p}\")))[Error][Reason]}}}})"),
        &opts,
    )
    .unwrap();
    assert_eq!(texts(&d, "R"), ["DataFormat.Error"]);
    // a nested column is refused by name; an option BIcraft does not know is refused
    let nested = File::new()
        .column(C::int32("a", vec![Some(1)]))
        .nested_group("address")
        .to_bytes();
    let (_dir, opts, p) = setup(&nested);
    let e = super::load_m_with(&format!("Parquet.Document(File.Contents(\"{p}\"))"), &opts).unwrap_err();
    assert!(
        matches!(&e, Error::UnsupportedSource(m) if m.contains("'address'")),
        "{e}"
    );
    let (_dir, mut opts, p) = setup(&sample());
    let e = super::load_m_with(
        &format!("Parquet.Document(File.Contents(\"{p}\"), [Compression = 1])"),
        &opts,
    )
    .unwrap_err();
    assert!(
        matches!(&e, Error::UnsupportedSource(m) if m.contains("Compression")),
        "{e}"
    );
    // the evaluator's row cap holds
    opts.limits = Limits {
        max_rows: 2,
        ..Limits::default()
    };
    let e = super::load_m_with(&format!("Parquet.Document(File.Contents(\"{p}\"))"), &opts).unwrap_err();
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
}

#[test]
fn the_navigator_lists_a_parquet_file_without_a_type_step() {
    use crate::m::navigate::{NavKind, NavOptions, navigate};
    let (_dir, opts, p) = setup(&sample());
    let path = p.replace("\"\"", "\"");
    assert_eq!(NavKind::from_extension(&path), Some(NavKind::Parquet));
    let items = navigate(NavKind::Parquet, &path, &opts, &NavOptions::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].error.is_none(), "{:?}", items[0].error);
    assert!(
        items[0].m.contains("Parquet.Document(File.Contents("),
        "{}",
        items[0].m
    );
    assert!(!items[0].m.contains("TransformColumnTypes"), "{}", items[0].m);
    let d = super::load_m_with(&items[0].m, &opts).unwrap();
    assert_eq!(d.row_count(), 3);
}
