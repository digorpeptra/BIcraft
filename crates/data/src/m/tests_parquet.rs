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

/// A timestamp past the years M has is an error in its cell, however far past: DuckDB writes
/// `infinity` as the largest one. An Arrow file's too.
#[test]
fn a_timestamp_far_out_of_range_is_an_error_in_its_cell() {
    let at = |v: i64, unit| {
        File::new()
            .column(C::int64("At", vec![Some(0), Some(v)]).logical(Logical::Timestamp { utc: false, unit }))
            .to_bytes()
    };
    for (v, unit) in [
        (i64::MAX, Unit::Micros),
        (i64::MIN, Unit::Micros),
        (i64::MAX, Unit::Millis),
        (253_402_300_800_000, Unit::Millis),
    ] {
        let (_dir, opts, p) = setup(&at(v, unit));
        let file = format!("Parquet.Document(File.Contents(\"{p}\"))");
        let (d, errors) = super::load_m_counting_errors(&file, &opts).unwrap();
        assert_eq!(
            d.column("At").unwrap().values,
            vec![CellValue::DateTime(25_569.0), CellValue::Null],
            "{v} {unit:?}"
        );
        assert_eq!(errors, [1]);
        assert_eq!(super::load_m_with(&file, &opts).unwrap().row_count(), 2);
    }
    use crate::arrow::{ArrowType, Batch, Cell, Field, Unit as ArrowUnit, write_stream};
    let bytes = write_stream(&Batch {
        fields: vec![Field {
            name: "At".into(),
            ty: ArrowType::Timestamp {
                unit: ArrowUnit::Milli,
                zoned: false,
            },
        }],
        columns: vec![vec![Cell::Timestamp(0), Cell::Timestamp(i64::MAX)]],
    })
    .unwrap();
    let (_dir, opts, p) = setup(&bytes);
    let file = format!("Arrow.Document(File.Contents(\"{p}\"))");
    let (d, errors) = super::load_m_counting_errors(&file, &opts).unwrap();
    assert_eq!(
        d.column("At").unwrap().values,
        vec![CellValue::DateTime(25_569.0), CellValue::Null]
    );
    assert_eq!(errors, [1]);
}

/// Times keep the seven digits of a second M has, whichever way the file holds them and however its rows are read; a
/// model's column holds the first three.
#[test]
fn times_keep_their_digits_below_the_millisecond() {
    // (enough rows for pages of codes and of values, before 1970 too)
    let some = |f: &dyn Fn(i64) -> i64| (0..500).map(|i| (i % 7 != 3).then(|| f(i))).collect::<Vec<_>>();
    let stamp = |utc, unit| Logical::Timestamp { utc, unit };
    let micros = |i: i64| (i % 40 - 20) * 86_400_000_000 + 1_234_567;
    let clock = |i: i64| i % 40 * 60_000_000 + 1_234_567;
    let mut columns = Vec::new();
    for (tag, how) in [("P", Encoding::Plain), ("D", Encoding::Dictionary)] {
        let mut column = |name: &str, values, logical| {
            let made = C::int64(&format!("{name}{tag}"), values).logical(logical);
            columns.push(made.encoding(how));
        };
        column("Micro", some(&micros), stamp(false, Unit::Micros));
        column(
            "Nano",
            some(&|i| micros(i) * 1000 + 899),
            stamp(false, Unit::Nanos),
        );
        column("Zoned", some(&micros), stamp(true, Unit::Micros));
        let time = |unit| Logical::Time { utc: false, unit };
        column("Clock", some(&clock), time(Unit::Micros));
        column("Fine", some(&|i| clock(i) * 1000 + 899), time(Unit::Nanos));
    }
    let file = columns.into_iter().fold(File::new(), File::column);
    let (_dir, opts, p) = setup(&file.to_bytes());
    let doc = format!("Parquet.Document(File.Contents(\"{p}\"))");
    for (name, digits) in [
        ("Micro", "2345670"),
        ("Nano", "2345678"),
        ("Zoned", "2345670"),
        ("Clock", "2345670"),
        ("Fine", "2345678"),
    ] {
        for tag in ["P", "D"] {
            let seconds = "each if _ = null then null else let s = (try Time.Second(_) otherwise \
                           Time.Second(DateTime.Time(DateTimeZone.RemoveZone(_)))) in \
                           Text.From(Number.Round((s - 1) * 10000000))";
            for rows in [doc.clone(), format!("Table.Buffer({doc})")] {
                let m = format!(
                    "Table.TransformColumns(Table.SelectColumns({rows}, {{\"{name}{tag}\"}}), \
                     {{{{\"{name}{tag}\", {seconds}, type text}}}})"
                );
                let d = super::load_m_with(&m, &opts).unwrap();
                let got = texts(&d, &format!("{name}{tag}"));
                assert_eq!(got[0], digits, "{name}{tag}");
                assert!(got.iter().all(|t| t == digits || t == "Null"), "{name}{tag}");
            }
        }
    }
    let d = super::load_m_with(&doc, &opts).unwrap();
    for tag in ["P", "D"] {
        let of = |name: &str| d.column(&format!("{name}{tag}")).unwrap().values.clone();
        assert_eq!(of("Micro"), of("Nano"));
        assert_eq!(of("Clock"), of("Fine"));
        assert_eq!(of("Clock")[0], CellValue::DateTime(1_234.0 / 86_400_000.0));
    }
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
            "DateTime.Type",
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
    // a nested column whose values are not in the file is damage too; an option BIcraft does not know is
    // refused
    let nested = File::new()
        .column(C::int32("a", vec![Some(1)]))
        .nested_group("address")
        .to_bytes();
    let (_dir, opts, p) = setup(&nested);
    let e = super::load_m_with(&format!("Parquet.Document(File.Contents(\"{p}\"))"), &opts).unwrap_err();
    assert!(e.to_string().contains("DataFormat.Error"), "{e}");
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

/// A text column whose pages are plain (no dictionary page) loads text row by row from the
/// column's bytes, and a decimal wider than 128 bits falls back to the evaluator's double: the
/// fast path's table is `Table.Buffer`'s.
#[test]
fn plain_text_and_a_wide_decimal_load_as_the_evaluator_makes_them() {
    let rows = 300;
    let text: Vec<Option<String>> = (0..rows)
        .map(|i| (i % 5 != 0).then(|| format!("value {i}")))
        .collect();
    let text: Vec<Option<&str>> = text.iter().map(Option::as_deref).collect();
    // 20 big-endian bytes: more than 128 bits, so the value is a double at scale 2
    let wide: Vec<Option<Vec<u8>>> = (0..rows)
        .map(|i| {
            let mut b = vec![0xFFu8; 20];
            b[19] = i as u8;
            Some(b)
        })
        .collect();
    let bytes = File::new()
        .group_rows(64)
        .page_rows(32)
        .column(C::text("T", text))
        .column(C::fixed("D", 20, wide).converted_decimal(2, 38))
        .to_bytes();
    let (_dir, opts, p) = setup(&bytes);
    let doc = format!("Parquet.Document(File.Contents(\"{p}\"))");
    let fast = super::load_m_with(&doc, &opts).unwrap();
    let general = super::load_m_with(&format!("Table.Buffer({doc})"), &opts).unwrap();
    assert_eq!(fast, general);
    assert_eq!(fast.row_count(), rows);
    assert_eq!(texts(&fast, "T")[4], "value 4");
    assert_eq!(fast.column("T").unwrap().values[0], CellValue::Null);
    // the wide decimal is a double, as the evaluator loads it
    assert!(matches!(fast.column("D").unwrap().values[0], CellValue::Real(_)));
}

/// Every kind of column a refresh packs (dates with a time in each unit, times, true and false, decimals,
/// 64-bit unsigned numbers, texts and binaries), plain and as a dictionary, with blanks and without, and
/// moments no date holds: the evaluator's table (`Table.Buffer` does not take the fast path).
#[test]
fn packed_columns_are_the_evaluators_values() {
    const N: i64 = 6_000;
    let some = |i: i64, every: i64| every == 0 || i % every != 0;
    let ints = |f: fn(i64) -> i64, every: i64| -> Vec<Option<i64>> {
        (0..N).map(|i| some(i, every).then(|| f(i))).collect()
    };
    let stamp = |utc: bool, unit: Unit| Logical::Timestamp { utc, unit };
    let decimal = |scale: i32| Logical::Decimal { scale, precision: 18 };
    let time = Logical::Time {
        utc: false,
        unit: Unit::Micros,
    };
    let unsigned = Logical::Integer {
        bits: 64,
        signed: false,
    };
    for (every, dictionary) in [(0, false), (7, false), (0, true), (7, true)] {
        let how = |c: C| {
            if dictionary {
                c.encoding(Encoding::Dictionary)
            } else {
                c
            }
        };
        let names: Vec<String> = (0..N)
            .map(|i| format!("n° {}", i * 31 % if i < 3_000 { 40 } else { N }))
            .collect();
        let names = names
            .iter()
            .zip(0..)
            .map(|(s, i)| some(i, every).then_some(s.as_str()));
        let file = File::new()
            .group_rows(2_000)
            .column(how(C::int64("Millis", ints(|i| i * 86_399_977 - 1_000, every))
                .logical(stamp(false, Unit::Millis))))
            .column(how(C::int64("Micros", ints(|i| i % 50 * 86_400_000_000, every))
                .logical(stamp(false, Unit::Micros))))
            .column(how(C::int64(
                "Nanos",
                ints(|i| 1_700_000_000_123_456_789 - i, every),
            )
            .logical(stamp(true, Unit::Nanos))))
            // years 50 and 12000 beside ours
            .column(how(C::int64(
                "Far",
                ints(
                    |i| [0, -60_590_000_000, 316_500_000_000][(i % 3) as usize] * 1_000,
                    every,
                ),
            )
            .logical(stamp(false, Unit::Millis))))
            .column(how(
                C::int64("Time", ints(|i| i * 14_399_999, every)).logical(time)
            ))
            .column(how(
                C::int64("Cents", ints(|i| i * 7_919 - 9_999_999, every)).logical(decimal(2))
            ))
            .column(how(
                C::int64("Fine", ints(|i| i * 104_729 - 1, every)).logical(decimal(11))
            ))
            .column(how(C::int64(
                "Unsigned",
                ints(|i| if i % 2 == 0 { -1 - i } else { i }, every),
            )
            .logical(unsigned)))
            .column(C::boolean(
                "Flag",
                (0..N).map(|i| some(i, every).then_some(i % 5 > 1)).collect(),
            ))
            .column(how(C::text("Name", names.collect())))
            .to_bytes();
        let (_dir, opts, p) = setup(&file);
        let doc = format!("Parquet.Document(File.Contents(\"{p}\"))");
        let steps = [
            doc.clone(),
            // steps to the types the columns have
            format!(
                "Table.TransformColumnTypes({doc}, {{{{\"Millis\", type datetime}}, {{\"Flag\", type logical}}, \
                 {{\"Name\", type text}}, {{\"Fine\", type number}}, {{\"Micros\", type date}}}})"
            ),
        ];
        for query in steps {
            let want = super::load_m_with(&format!("Table.Buffer({query})"), &opts).unwrap();
            let mut chunks = Vec::new();
            let mut sink = |c: crate::Chunk| {
                chunks.push(c);
                Ok(())
            };
            let whole = super::fast_chunks(&query, &opts, &mut sink).unwrap();
            assert!(matches!(whole, super::Chunked::Streamed { .. }), "{query}");
            if query == doc {
                let cells = |c: &crate::Chunk| {
                    let mut cells = c
                        .columns()
                        .iter()
                        .filter(|c| matches!(c.values, crate::Values::Cells(_)));
                    cells.next().map(|c| c.name.clone())
                };
                // the column with dates out of range and names that do not repeat too
                assert!(
                    chunks.iter().all(|c| cells(c).is_none()),
                    "{:?}",
                    cells(&chunks[0])
                );
            }
            let mut at = 0;
            for c in chunks {
                let c = c.into_table().unwrap();
                for (got, want) in c.columns().iter().zip(want.columns()) {
                    assert_eq!((&got.name, got.data_type), (&want.name, want.data_type));
                    assert_eq!(
                        got.values,
                        want.values[at..at + c.row_count()],
                        "{} from row {at}",
                        got.name
                    );
                }
                for i in 0..want.columns().len() {
                    assert_eq!(c.date_kind(i), want.date_kind(i));
                }
                at += c.row_count();
            }
            assert_eq!(at, want.row_count());
        }
    }
}

/// G830: the rows of a file given on by blocks are not counted cell by cell, a type step on them or not, so that
/// a file is not refused for having many; the limit still stops a file past it, rows held one by one, and a
/// query without end.
#[test]
fn rows_given_on_by_blocks_take_few_steps() {
    let rows = 4_000i64;
    let bytes = File::new()
        .group_rows(1_000)
        .column(C::int64("Id", (0..rows).map(Some).collect()).required())
        .column(
            C::int64("Price", (0..rows).map(|i| Some(i * 7)).collect()).logical(Logical::Decimal {
                scale: 2,
                precision: 10,
            }),
        )
        .to_bytes();
    let (_dir, mut opts, p) = setup(&bytes);
    let file = format!(
        "let Source = Parquet.Document(File.Contents(\"{p}\")), Typed = Table.TransformColumnTypes(Source, \
         {{{{\"Price\", Currency.Type}}}}, \"en-US\") in Typed"
    );
    let by_blocks = |expr: &str, opts: &SourceOptions| {
        let mut read = 0usize;
        let mut sink = |chunk: crate::Chunk| {
            read += chunk.row_count();
            Ok(())
        };
        super::fast_chunks(expr, opts, &mut sink).map(|c| match c {
            super::Chunked::Streamed { rows, .. } => assert_eq!(rows, 4_000),
            super::Chunked::Whole(_) => panic!("not read by blocks"),
        })?;
        Ok::<usize, Error>(read)
    };
    let refused = |e: Error| matches!(&e, Error::LimitExceeded(why) if why.contains("steps"));
    // (the bytes of the file are counted too, one in 64)
    opts.limits.max_steps = 3_000;
    assert_eq!(by_blocks(&file, &opts).unwrap(), 4_000);
    // each cell is held
    assert!(refused(super::load_m_with(&file, &opts).unwrap_err()));
    let endless = "Table.FromList(List.Generate(() => 0, each true, each _ + 1), Splitter.SplitByNothing())";
    assert!(refused(by_blocks(endless, &opts).unwrap_err()));
    opts.limits.max_steps = 50;
    assert!(refused(by_blocks(&file, &opts).unwrap_err()));
}

/// G464: a receiver of rows that panics ends the load with an error; the threads that read ahead waited for ever.
#[test]
fn a_receiver_that_panics_ends_the_load() {
    let rows = 40_000i64;
    let bytes = File::new()
        .group_rows(200)
        .column(C::int64("Id", (0..rows).map(Some).collect()).required())
        .to_bytes();
    let (_dir, opts, p) = setup(&bytes);
    let file = format!(
        "let Source = Parquet.Document(File.Contents(\"{p}\")), Typed = Table.TransformColumnTypes(Source, \
         {{{{\"Id\", Int64.Type}}}}, \"en-US\") in Typed"
    );
    let (tx, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut sink = |_: crate::Chunk| -> Result<(), Error> { panic!("the receiver") };
        let load = std::panic::AssertUnwindSafe(|| super::fast_chunks(&file, &opts, &mut sink).is_ok());
        let _ = tx.send(std::panic::catch_unwind(load).unwrap_or(false));
    });
    let loaded = ended.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(loaded, Ok(false), "the load goes on without its receiver");
}

/// A file with nested columns: records, lists and maps in the editor, left out of a load as a binary
/// column is, whichever path reads the others.
#[test]
fn nested_columns_are_records_and_lists_and_a_load_leaves_them_out() {
    use bicraft_parquet::nested::Nested as N;
    use bicraft_parquet::write_nested::{Field, Kind, Pages, to_bytes};
    let value = N::Value;
    let text = |s: &str| N::Value(bicraft_parquet::Value::Text(s.into()));
    let group = |fields: Vec<(&str, N)>| N::Group(fields.into_iter().map(|(n, v)| (n.into(), v)).collect());
    let list = |items: &[&str]| {
        let items = items.iter().map(|s| group(vec![("element", text(s))]));
        group(vec![("list", N::List(items.collect()))])
    };
    let fields = [
        Field::value("Id", Kind::Int64),
        Field::group(
            "Place",
            vec![Field::value("City", Kind::Text), Field::value("Zip", Kind::Int64)],
        ),
        Field::list("Tags"),
        Field::map("Props"),
        Field::value("Name", Kind::Text),
    ];
    let rows: Vec<N> = (0..3)
        .map(|i| {
            let int = |i: i64| value(bicraft_parquet::Value::Int(i));
            let pair = group(vec![("key", text("k")), ("value", text(&format!("v{i}")))]);
            let place = group(vec![("City", text("Lyon")), ("Zip", int(69_000 + i))]);
            group(vec![
                ("Id", int(i)),
                ("Place", if i == 1 { N::Null } else { place }),
                ("Tags", list(&["a", "b"][..i as usize])),
                ("Props", group(vec![("key_value", N::List(vec![pair]))])),
                ("Name", text(&format!("row {i}"))),
            ])
        })
        .collect();
    let (_dir, opts, p) = setup(&to_bytes(&fields, &rows, Pages::default()));
    let doc = format!("Parquet.Document(File.Contents(\"{p}\"))");
    let loaded = super::load_m_with(&doc, &opts).unwrap();
    let evaluated = super::load_m_with(&format!("Table.Buffer({doc})"), &opts).unwrap();
    assert_eq!(loaded, evaluated);
    assert_eq!(loaded.left_out(), ["Place", "Tags", "Props"]);
    assert_eq!(texts(&loaded, "Name"), ["row 0", "row 1", "row 2"]);
    // the values the editor's steps work on
    let steps = format!(
        "let S = {doc}, P = Table.ExpandRecordColumn(S, \"Place\", {{\"City\", \"Zip\"}}), \
         T = Table.TransformColumns(P, {{{{\"Tags\", each Text.Combine(_, \"+\"), type text}}, \
         {{\"Props\", each _{{0}}[key] & \"=\" & _{{0}}[value], type text}}}}) \
         in Table.TransformColumnTypes(T, {{{{\"City\", type text}}, {{\"Zip\", Int64.Type}}}})"
    );
    let t = super::load_m_with(&steps, &opts).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Id", "City", "Zip", "Tags", "Props", "Name"]);
    assert_eq!(texts(&t, "Tags"), ["", "a", "a+b"]);
    assert_eq!(texts(&t, "Props"), ["k=v0", "k=v1", "k=v2"]);
    let zip = &t.column("Zip").unwrap().values;
    assert_eq!(
        zip[..],
        [CellValue::Int(69_000), CellValue::Null, CellValue::Int(69_002)]
    );
    // its first rows
    let first = super::load_m_with(&format!("Table.FirstN({doc}, 2)"), &opts).unwrap();
    assert_eq!((first.row_count(), first.left_out().len()), (2, 3));
}

/// A type step, columns of one name and a group without fields: whatever the file holds, the load gives what
/// the evaluator does.
#[test]
fn a_step_to_a_columns_own_type_and_columns_left_out_are_the_evaluators() {
    let same = |file: &[u8], step: &str| {
        let (_dir, opts, p) = setup(file);
        let query = step.replace("DOC", &format!("Parquet.Document(File.Contents(\"{p}\"))"));
        for strict_errors in [false, true] {
            let opts = SourceOptions {
                strict_errors,
                ..opts.clone()
            };
            let got = super::load_m_with(&query, &opts);
            let want = super::load_m_with(&format!("Table.Buffer({query})"), &opts);
            assert_eq!(got, want, "{query}");
        }
        super::load_m_with(&query, &opts)
    };
    let typed = |ty: &str| format!("Table.TransformColumnTypes(DOC, {{{{\"A\", {ty}}}}})");
    let decimal = |scale: i32, unscaled: i128| {
        let bytes = Some(unscaled.to_be_bytes().to_vec());
        let column = C::fixed("A", 16, vec![bytes, None]).logical(Logical::Decimal { scale, precision: 38 });
        File::new().column(column).to_bytes()
    };
    // more digits than a decimal holds: rounded as a double is, or refused
    for (scale, unscaled) in [
        (10, 123_456_789_012_345_678_901_234_567_891),
        (0, 10i128.pow(30)),
        (2, 12_345),
    ] {
        for ty in ["Decimal.Type", "type number", "Currency.Type"] {
            // an amount over the currency's range fails both loads
            let read = same(&decimal(scale, unscaled), &typed(ty));
            assert!(read.is_ok() || ty == "Currency.Type", "{read:?}");
        }
    }
    // more than the type the file gives the column
    for (bits, ty) in [(8, "Int8.Type"), (16, "Int16.Type"), (32, "Int32.Type")] {
        let column = C::int32("A", vec![Some(300), Some(70_000), Some(-5), None]);
        let file = File::new().column(column.logical(Logical::Integer { bits, signed: true }));
        same(&file.to_bytes(), &typed(ty)).unwrap();
    }
    let binary = || C::bytes("B", vec![Some(vec![1]), None]);
    let file = File::new()
        .column(C::int64("A", vec![Some(1), None]))
        .column(binary())
        .column(binary());
    assert!(same(&file.to_bytes(), "DOC").is_err());
    // a group without fields beside a list
    use bicraft_parquet::nested::Nested as N;
    use bicraft_parquet::write_nested::{Field, Kind, Pages, to_bytes};
    let fields = [
        Field::group("Empty", Vec::new()),
        Field::list("Tags"),
        Field::value("A", Kind::Int64),
    ];
    let row = N::Group(vec![("A".into(), N::Value(bicraft_parquet::Value::Int(7)))]);
    let file = to_bytes(&fields, &[row.clone(), row], Pages::default());
    let (_dir, opts, p) = setup(&file);
    let first = format!("Table.SelectRows(Parquet.Document(File.Contents(\"{p}\")), each [A] = 7)");
    let read = super::load_m_with(&first, &opts);
    let message = read.unwrap_err().to_string();
    assert!(message.contains("a group without fields"), "{message}");
}

/// Rule 3 of `LIST`'s backward compatibility (LogicalTypes.md of apache/parquet-format): the repeated group
/// is the item when its one field repeats itself.
#[test]
fn a_lists_repeated_group_whose_field_repeats_is_the_item() {
    use bicraft_parquet::nested::Nested as N;
    use bicraft_parquet::write_nested::{Field, Kind, Occurs, Pages, to_bytes};
    let repeated = |name: &str, kind: Kind| Field {
        name: name.into(),
        occurs: Occurs::Repeated,
        kind,
        id: None,
    };
    let inner = repeated("list", Kind::Group(vec![repeated("x", Kind::Int64)]));
    let fields = [Field::group("L", vec![inner])];
    let group = |name: &str, items: Vec<N>| N::Group(vec![(name.into(), N::List(items))]);
    let int = |i: i64| N::Value(bicraft_parquet::Value::Int(i));
    let items = vec![group("x", vec![int(1), int(2)]), group("x", vec![int(3)])];
    let row = N::Group(vec![("L".into(), group("list", items))]);
    let (_dir, opts, p) = setup(&to_bytes(&fields, &[row], Pages::default()));
    let query = format!(
        "let L = Parquet.Document(File.Contents(\"{p}\")){{0}}[L] \
         in #table({{\"A\"}}, List.Transform(L, each {{Text.Combine(List.Transform([x], Number.ToText), \"+\")}}))"
    );
    let t = super::load_m_with(&query, &opts).unwrap();
    assert_eq!(texts(&t, "A"), ["1+2", "3"]);
}

/// A date with a time zone, which a Parquet file holds at UTC, is a cell of its column, not a value beside it.
#[test]
fn a_moment_of_a_parquet_file_is_a_cell() {
    let at = (0..500)
        .map(|i| (i % 7 != 3).then_some(i * 3_600_000_000))
        .collect();
    let utc = Logical::Timestamp {
        utc: true,
        unit: Unit::Micros,
    };
    let bytes = File::new().column(C::int64("At", at).logical(utc)).to_bytes();
    let (_dir, opts, p) = setup(&bytes);
    let odd = super::on_eval_thread(move || {
        let (main, shared) = super::parsed(&format!("Parquet.Document(File.Contents(\"{p}\"))"), &opts)?;
        let mut interp = super::eval::Interp::new(&opts, shared);
        let Ok(super::value::Value::Table(t)) = interp.eval(&main, &None) else {
            panic!("not a table");
        };
        let cells = t.rows.cols(1).and_then(|c| c.first()?.kept_cells());
        Ok(cells.map(|c| (c.len(), c.odd().len())))
    });
    assert_eq!(odd.unwrap(), Some((500, 0)));
}
