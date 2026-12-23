//! Large files (G135): the first rows of a CSV or Parquet file, the Navigator's listing and the
//! streamed loads read what they keep, so a file over the evaluator's byte cap
//! (`Limits::max_bytes`) still previews; the caps stay on what is materialized. The caps are
//! lowered here so small generated files are "large".

use bicraft_parquet::write::{Column as PqColumn, Encoding as PqEncoding, File as PqFile, Logical};

use super::navigate::{NavKind, NavOptions, navigate};
use super::*;
use crate::tempdir::TempDir;

const ROWS: usize = 20_000;

/// A CSV file of [`ROWS`] rows (about 480 KB) with a bad number every 1000 rows.
fn csv_file(dir: &TempDir) -> String {
    let mut text = String::from("Id,Name,Amount\r\n");
    for i in 1..=ROWS {
        let amount = if i % 1000 == 0 {
            "oops".to_string()
        } else {
            format!("{}.{}", i % 97, i % 10)
        };
        text.push_str(&format!("{i},\"Name, {}\",{amount}\r\n", i % 50));
    }
    let path = dir.join("big.csv");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// A Parquet file of [`ROWS`] rows in row groups of 1000: the types a fast load converts
/// straight into the columns (a dictionary-encoded text with repeats, a double, a date and a
/// decimal), with blanks in the text, the date and the decimal.
fn parquet_file(dir: &TempDir) -> String {
    let ids: Vec<Option<i64>> = (1..=ROWS as i64).map(Some).collect();
    let names: Vec<String> = (1..=ROWS).map(|i| format!("N{}", i % 50)).collect();
    let names: Vec<Option<&str>> = names
        .iter()
        .enumerate()
        .map(|(i, s)| (i % 13 != 0).then_some(s.as_str()))
        .collect();
    let prices: Vec<Option<i64>> = (0..ROWS)
        .map(|i| (i % 7 != 0).then_some(i as i64 * 125 - 1_000))
        .collect();
    let days: Vec<Option<i32>> = (0..ROWS)
        .map(|i| (i % 11 != 0).then_some((i % 2_000) as i32))
        .collect();
    let bytes = PqFile::new()
        .group_rows(1000)
        .column(PqColumn::int64("Id", ids).required())
        .column(PqColumn::text("Name", names).encoding(PqEncoding::Dictionary))
        .column(PqColumn::double(
            "Amount",
            (0..ROWS).map(|i| Some(i as f64 / 4.0)).collect(),
        ))
        .column(PqColumn::int64("Price", prices).logical(Logical::Decimal {
            scale: 2,
            precision: 12,
        }))
        .column(PqColumn::int32("Day", days).logical(Logical::Date))
        .to_bytes();
    let path = dir.join("big.parquet");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// Numbers and dates that repeat, written as dictionaries: a whole number, a double, a decimal and two
/// dates, one of them in the year 50, before the first the engine holds.
fn repeated_parquet_file(dir: &TempDir) -> String {
    let dictionary = |c: PqColumn| c.encoding(PqEncoding::Dictionary);
    let day = |c: PqColumn| dictionary(c).logical(Logical::Date);
    let some = |i: usize, every: usize| !i.is_multiple_of(every);
    let shops = (0..ROWS as i64).map(|i| Some(i * 7 % 20)).collect();
    let rates = (0..ROWS).map(|i| some(i, 9).then_some((i % 13) as f64 / 8.0));
    let prices = (0..ROWS).map(|i| some(i, 7).then_some((i % 17) as i64 * 125));
    let days = (0..ROWS).map(|i| some(i, 11).then_some((i % 30) as i32));
    let old = (0..ROWS).map(|i| Some(if i % 2 == 0 { 0 } else { -701_280 }));
    let bytes = PqFile::new()
        .group_rows(1000)
        .column(dictionary(PqColumn::int64("Shop", shops)).required())
        .column(dictionary(PqColumn::double("Rate", rates.collect())))
        .column(
            dictionary(PqColumn::int64("Price", prices.collect())).logical(Logical::Decimal {
                scale: 2,
                precision: 12,
            }),
        )
        .column(day(PqColumn::int32("Day", days.collect())))
        .column(day(PqColumn::int32("Old", old.collect())))
        .to_bytes();
    let path = dir.join("repeated.parquet");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// File access under `dir`, with a byte cap far under the files' sizes.
fn small_caps(dir: &TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some("en-US".into()),
        limits: Limits {
            max_bytes: 256 << 10,
            ..Limits::default()
        },
        ..SourceOptions::default()
    }
}

fn csv_query(path: &str) -> String {
    format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 3, \
         Encoding = 65001, QuoteStyle = QuoteStyle.Csv]), Promoted = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", \
         Int64.Type}}, {{\"Name\", type text}}, {{\"Amount\", type number}}}}, \"en-US\") in Typed"
    )
}

fn rows(d: &TableData) -> usize {
    d.columns().first().map_or(0, |c| c.values.len())
}

#[test]
fn the_first_rows_of_a_csv_file_over_the_byte_cap_load() {
    let dir = TempDir::new("large-csv");
    let path = csv_file(&dir);
    let opts = small_caps(&dir);
    assert!(std::fs::metadata(&path).unwrap().len() > opts.limits.max_bytes as u64);
    // the whole file is still refused: it would be held
    let whole = load_m_with(&format!("Table.Buffer({})", csv_query(&path)), &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    // its first rows read only the start of the file, at each step the editor previews
    let source = format!("Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Encoding = 65001])");
    let first = load_m_with(&format!("Table.FirstN({source}, 1001)"), &opts).unwrap();
    assert_eq!(rows(&first), 1001);
    let typed = load_m_with(&format!("Table.FirstN({}, 1001)", csv_query(&path)), &opts).unwrap();
    assert_eq!(rows(&typed), 1001);
    let filtered = format!(
        "Table.FirstN(Table.SelectRows({}, each [Id] > 500), 10)",
        csv_query(&path)
    );
    let filtered = load_m_with(&filtered, &opts).unwrap();
    assert_eq!(filtered.column("Id").unwrap().values[0], CellValue::Int(501));
    // the same rows as the whole file read without the cap
    let open = SourceOptions {
        limits: Limits::default(),
        ..opts.clone()
    };
    let expected = load_m_with(
        &format!("Table.FirstN(Table.Buffer({}), 1001)", csv_query(&path)),
        &open,
    )
    .unwrap();
    assert_eq!(typed, expected);
}

#[test]
fn the_navigator_lists_files_over_the_byte_cap() {
    let dir = TempDir::new("large-nav");
    let opts = small_caps(&dir);
    let csv = csv_file(&dir);
    let items = navigate(NavKind::Csv, &csv, &opts, &NavOptions::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].error.is_none(), "{:?}", items[0].error);
    assert!(items[0].m.contains("Changed Type"), "{}", items[0].m);
    let pq = parquet_file(&dir);
    let items = navigate(NavKind::Parquet, &pq, &opts, &NavOptions::default()).unwrap();
    assert!(items[0].error.is_none(), "{:?}", items[0].error);
}

#[test]
fn a_parquet_file_is_capped_by_what_it_keeps_not_its_size() {
    let dir = TempDir::new("large-parquet");
    let path = parquet_file(&dir);
    let mut opts = small_caps(&dir);
    assert!(std::fs::metadata(&path).unwrap().len() > opts.limits.max_bytes as u64);
    let doc = format!("Parquet.Document(File.Contents(\"{path}\"))");
    // over the byte cap, under the row cap: loads whole
    let d = load_m_with(&doc, &opts).unwrap();
    assert_eq!(d.row_count(), ROWS);
    assert_eq!(
        d.column("Id").unwrap().values[ROWS - 1],
        CellValue::Int(ROWS as i64)
    );
    // over the row cap: refused whole, its first rows still load (the first row groups only)
    opts.limits.max_rows = 5_000;
    let whole = load_m_with(&doc, &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    let first = load_m_with(&format!("Table.FirstN({doc}, 1500)"), &opts).unwrap();
    assert_eq!(first.row_count(), 1500);
    assert_eq!(first.column("Id").unwrap().values[1499], CellValue::Int(1500));
    let renamed = format!("Table.FirstN(Table.RenameColumns({doc}, {{\"Id\", \"Key\"}}), 3)");
    assert_eq!(load_m_with(&renamed, &opts).unwrap().row_count(), 3);
}

#[test]
fn a_parquet_file_streams_by_row_group() {
    let dir = TempDir::new("large-parquet-chunks");
    let path = parquet_file(&dir);
    let opts = small_caps(&dir);
    let doc = format!("let Source = Parquet.Document(File.Contents(\"{path}\")) in Source");
    let whole = load_m_with(&doc, &opts).unwrap();
    let mut chunks: Vec<TableData> = Vec::new();
    let mut sink = |t: TableData| -> Result<(), Error> {
        chunks.push(t);
        Ok(())
    };
    match load_m_chunked(&doc, &opts, &mut sink).unwrap() {
        Chunked::Streamed { columns, rows } => {
            assert_eq!(rows, ROWS);
            assert_eq!(columns.columns().len(), 5);
        }
        Chunked::Whole(_) => panic!("loaded whole"),
    }
    assert!(chunks.len() > 1, "{} chunks", chunks.len());
    let mut ids = Vec::new();
    for c in &chunks {
        ids.extend(c.column("Id").unwrap().values.iter().cloned());
    }
    assert_eq!(ids, whole.column("Id").unwrap().values);
}

#[test]
fn a_streamed_count_reads_past_the_row_cap_and_counts_errors() {
    let dir = TempDir::new("large-count");
    let path = csv_file(&dir);
    let mut opts = small_caps(&dir);
    opts.limits.max_rows = 5_000;
    let mut seen = 0usize;
    let mut errors = vec![0usize; 3];
    let mut sink = |t: TableData, e: &[usize], restart: bool| -> Result<(), Error> {
        if restart {
            seen = 0;
            errors = vec![0; 3];
        }
        seen += rows(&t);
        for (a, b) in errors.iter_mut().zip(e) {
            *a += b;
        }
        Ok(())
    };
    let (columns, r) = load_m_streamed_counting(&csv_query(&path), &opts, &mut sink).unwrap();
    assert_eq!(r, ROWS);
    assert_eq!(columns.columns().len(), 3);
    assert_eq!(seen, ROWS);
    // "oops" every 1000 rows does not convert to a number
    assert_eq!(errors, [0, 0, ROWS / 1000]);
    // the evaluator, whole, counts the same errors (under a cap it fits)
    let open = SourceOptions {
        limits: Limits::default(),
        ..opts.clone()
    };
    let (_, whole) = load_m_counting_errors(&csv_query(&path), &open).unwrap();
    assert_eq!(whole, errors);
}

/// The steps of the editor over [`csv_file`], sorted by `sort`: the sort's first rows are
/// needed after a step no fast path takes, so the file used to be read whole.
fn sorted_query(path: &str, sort: &str) -> String {
    format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 3, \
         Encoding = 65001, QuoteStyle = QuoteStyle.Csv]), Promoted = \
         Table.PromoteHeaders(Source, [PromoteAllScalars = true]), Typed = \
         Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}, \
         {{\"Amount\", type number}}}}, \"en-US\"), Filtered = Table.SelectRows(Typed, each \
         [Name] <> \"Name, 7\"), Added = Table.AddColumn(Filtered, \"Key\", each [Id] * 2, type \
         number), Sorted = Table.Sort(Added, {sort}) in Sorted"
    )
}

/// G140: a step after a sort over a CSV file larger than the byte cap previews, the file read
/// region by region, with the whole evaluation's rows.
#[test]
fn a_sorted_step_of_a_csv_file_over_the_byte_cap_previews() {
    let dir = TempDir::new("large-sort");
    let path = csv_file(&dir);
    let opts = small_caps(&dir);
    assert!(std::fs::metadata(&path).unwrap().len() > opts.limits.max_bytes as u64);
    let q = sorted_query(&path, "{{\"Id\", Order.Descending}}");
    // the whole file is still refused: it would be held
    let whole = load_m_with(&format!("Table.Buffer({q})"), &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    // its first rows after the sort read the file region by region
    let first = load_m_with(&format!("Table.FirstN({q}, 1500)"), &opts).unwrap();
    assert_eq!(rows(&first), 1500);
    assert_eq!(
        first.column("Id").unwrap().values.first(),
        Some(&CellValue::Int(ROWS as i64))
    );
    // the same rows as the whole file read without the cap
    let open = SourceOptions {
        limits: Limits::default(),
        ..opts.clone()
    };
    let expected = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 1500)"), &open).unwrap();
    assert_eq!(first, expected);
    // a key function and ties: the same first rows too
    let q = sorted_query(&path, "each [Name]");
    let first = load_m_with(&format!("Table.FirstN({q}, 40)"), &opts).unwrap();
    let expected = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 40)"), &open).unwrap();
    assert_eq!(first, expected);
    // a quoted field under QuoteStyle.None, the columns named by the file's first record
    let q = format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Encoding = \
         65001, QuoteStyle = QuoteStyle.None]), Promoted = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Promoted, \
         {{{{\"Id\", Int64.Type}}, {{\"Amount\", type number}}}}), Sorted = \
         Table.Sort(Typed, {{\"Name\", Order.Descending}}) in Sorted"
    );
    let first = load_m_with(&format!("Table.FirstN({q}, 300)"), &opts).unwrap();
    let expected = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 300)"), &open).unwrap();
    assert_eq!(first, expected);
}

#[test]
fn a_parquet_file_with_a_type_step_streams_with_the_evaluator_values() {
    let dir = TempDir::new("large-parquet-typed");
    let path = parquet_file(&dir);
    let opts = small_caps(&dir);
    let q = format!(
        "let Source = Parquet.Document(File.Contents(\"{path}\")), Typed = \
         Table.TransformColumnTypes(Source, {{{{\"Amount\", Currency.Type}}, {{\"Price\", \
         Currency.Type}}, {{\"Id\", type text}}, {{\"Name\", type number}}, {{\"Day\", type \
         date}}}}, \"en-US\") in Typed"
    );
    let mut chunks: Vec<TableData> = Vec::new();
    let mut sink = |t: TableData| -> Result<(), Error> {
        chunks.push(t);
        Ok(())
    };
    let streamed = load_m_chunked(&q, &opts, &mut sink).unwrap();
    assert!(
        matches!(streamed, Chunked::Streamed { rows: ROWS, .. }),
        "loaded whole"
    );
    // the evaluator's table (Table.Buffer: not the fast path's shape), names not numbers loaded
    // as blanks
    let whole = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
    let fast = load_m_with(&q, &opts).unwrap();
    assert_eq!(fast, whole);
    let mut amounts = Vec::new();
    for c in &chunks {
        amounts.extend(c.column("Amount").unwrap().values.iter().cloned());
    }
    assert_eq!(amounts, whole.column("Amount").unwrap().values);
    // a type step on a column the file does not have: the evaluator's error
    let bad = q.replace("\"Name\", type number", "\"Nope\", type number");
    assert!(load_m_with(&bad, &opts).is_err());
}

const BIG_ROWS: usize = 45_000;

/// A Parquet file of [`BIG_ROWS`] rows in three row groups, each over the reader's threshold for
/// decoding its columns on their own threads.
fn big_parquet_file(dir: &TempDir) -> String {
    let ids: Vec<Option<i64>> = (1..=BIG_ROWS as i64).map(Some).collect();
    let names: Vec<String> = (0..BIG_ROWS).map(|i| format!("Name, {}", i % 50)).collect();
    let names: Vec<Option<&str>> = names
        .iter()
        .enumerate()
        .map(|(i, s)| (i % 13 != 0).then_some(s.as_str()))
        .collect();
    let amounts: Vec<Option<f64>> = (0..BIG_ROWS).map(|i| Some(i as f64 / 4.0)).collect();
    let days: Vec<Option<i32>> = (0..BIG_ROWS)
        .map(|i| (i % 11 != 0).then_some((i % 2_000) as i32))
        .collect();
    let bytes = PqFile::new()
        .group_rows(15_000)
        .column(PqColumn::int64("Id", ids).required())
        .column(PqColumn::text("Name", names).encoding(PqEncoding::Dictionary))
        .column(PqColumn::double("Amount", amounts))
        .column(PqColumn::int32("Day", days).logical(Logical::Date))
        .to_bytes();
    assert!(bytes.len() > 700 << 10, "{} bytes", bytes.len());
    let path = dir.join("order.parquet");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// The rows of the columns decoded in parallel, and of the columns converted in parallel, come
/// back in the file's order across several row groups: each row group's chunk holds the rows of
/// the whole load at its place, nulls and the values of every converted type included, and the
/// whole load is the evaluator's table (`Table.Buffer` does not take the fast path).
#[test]
fn a_parallel_parquet_load_keeps_the_rows_in_order() {
    let dir = TempDir::new("large-parquet-order");
    let path = big_parquet_file(&dir);
    let opts = small_caps(&dir);
    let q = format!(
        "let Source = Parquet.Document(File.Contents(\"{path}\")), Typed = \
         Table.TransformColumnTypes(Source, {{{{\"Amount\", Currency.Type}}}}) in Typed"
    );
    let whole = load_m_with(&q, &opts).unwrap();
    assert_eq!(whole.row_count(), BIG_ROWS);
    let mut chunks: Vec<TableData> = Vec::new();
    let mut sink = |t: TableData| -> Result<(), Error> {
        chunks.push(t);
        Ok(())
    };
    match load_m_chunked(&q, &opts, &mut sink).unwrap() {
        Chunked::Streamed { rows, .. } => assert_eq!(rows, BIG_ROWS),
        Chunked::Whole(_) => panic!("loaded whole"),
    }
    assert_eq!(chunks.len(), 3, "one chunk per row group");
    let mut from = 0usize;
    for chunk in &chunks {
        let to = from + chunk.row_count();
        // each chunk's columns keep their M date types (the `Day` date)
        for i in 0..whole.columns().len() {
            assert_eq!(
                chunk.date_kind(i),
                whole.date_kind(i),
                "column {i} at rows {from}.."
            );
        }
        assert!(whole.date_kind(3).is_some());
        for column in whole.columns() {
            let got = chunk.column(&column.name).unwrap();
            assert_eq!(
                got.values,
                whole.column(&column.name).unwrap().values[from..to],
                "column {} at rows {from}..{to}",
                column.name
            );
        }
        from = to;
    }
    assert_eq!(from, BIG_ROWS);
    let ids = whole.column("Id").unwrap();
    assert_eq!(ids.values.first(), Some(&CellValue::Int(1)));
    assert_eq!(ids.values.last(), Some(&CellValue::Int(BIG_ROWS as i64)));
    let whole_general = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
    assert_eq!(whole, whole_general);
}

/// A row group that fails while the other worker has already decoded the groups after it (and
/// waits for room to decode one more) stops the load with the failure: the waiting worker is
/// released, so the load returns instead of hanging. The first group's long texts make it slow
/// to decode and its last text is over the cell cap; the later groups are a few bytes each.
#[test]
fn a_failing_row_group_stops_a_parallel_parquet_load() {
    const GROUP: usize = 2_000;
    let dir = TempDir::new("large-parquet-fail");
    let long = "x".repeat(8 << 10);
    let over = "y".repeat(20 << 10);
    let notes: Vec<Option<&str>> = (0..4 * GROUP)
        .map(|i| {
            Some(if i == GROUP - 1 {
                over.as_str()
            } else if i < GROUP {
                long.as_str()
            } else {
                "z"
            })
        })
        .collect();
    let bytes = PqFile::new()
        .group_rows(GROUP)
        .page_rows(500)
        .column(PqColumn::int64("Id", (0..4 * GROUP as i64).map(Some).collect()).required())
        .column(PqColumn::text("Note", notes))
        .to_bytes();
    let path = dir.join("fail.parquet");
    std::fs::write(&path, bytes).unwrap();
    let path = path.to_string_lossy().replace('\\', "/");
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        limits: Limits {
            max_cell_bytes: 16 << 10,
            ..Limits::default()
        },
        ..SourceOptions::default()
    };
    let q = format!("Parquet.Document(File.Contents(\"{path}\"))");
    let mut sink = |_: TableData| -> Result<(), Error> { Ok(()) };
    let err = load_m_chunked(&q, &opts, &mut sink).map(|_| ()).unwrap_err();
    assert!(matches!(err, Error::LimitExceeded(_)), "{err:?}");
}

/// The packed chunks (`load_m_chunks`, G136) hold the rows the cell chunks hold, chunk by
/// chunk: a dictionary text as its distinct values and codes, whole numbers, doubles, currency
/// and dates as numbers, or as distinct values and codes too where the file has a small dictionary of
/// them, blanks at their rows, the M date types kept; a column a type step converts stays cells. End to
/// end they are the evaluator's table (`Table.Buffer`).
#[test]
fn packed_parquet_chunks_hold_the_rows_of_the_cell_chunks() {
    let dir = TempDir::new("large-parquet-packed");
    let opts = small_caps(&dir);
    let plain = parquet_file(&dir);
    let big = big_parquet_file(&dir);
    let repeated = repeated_parquet_file(&dir);
    let cases = [
        format!("let Source = Parquet.Document(File.Contents(\"{repeated}\")) in Source"),
        format!(
            "let Source = Parquet.Document(File.Contents(\"{repeated}\")), Typed = \
             Table.TransformColumnTypes(Source, {{{{\"Shop\", type text}}, {{\"Rate\", Currency.Type}}, \
             {{\"Price\", Currency.Type}}}}) in Typed"
        ),
        format!("let Source = Parquet.Document(File.Contents(\"{plain}\")) in Source"),
        format!(
            "let Source = Parquet.Document(File.Contents(\"{plain}\")), Typed = \
             Table.TransformColumnTypes(Source, {{{{\"Price\", Currency.Type}}}}) in Typed"
        ),
        format!(
            "let Source = Parquet.Document(File.Contents(\"{big}\")), Typed = \
             Table.TransformColumnTypes(Source, {{{{\"Amount\", Currency.Type}}}}) in Typed"
        ),
    ];
    let mut kinds = std::collections::BTreeSet::new();
    let mut coded = std::collections::BTreeSet::new();
    for q in &cases {
        let mut cells: Vec<TableData> = Vec::new();
        let mut sink = |t: TableData| -> Result<(), Error> {
            cells.push(t);
            Ok(())
        };
        assert!(matches!(
            load_m_chunked(q, &opts, &mut sink).unwrap(),
            Chunked::Streamed { .. }
        ));
        let mut packed: Vec<crate::Chunk> = Vec::new();
        let mut sink = |t: crate::Chunk| -> Result<(), Error> {
            packed.push(t);
            Ok(())
        };
        assert!(matches!(
            load_m_chunks(q, &opts, &mut sink).unwrap(),
            Chunked::Streamed { .. }
        ));
        assert_eq!(packed.len(), cells.len(), "{q}");
        let whole = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
        let mut from = 0usize;
        for (p, c) in packed.into_iter().zip(&cells) {
            for (i, col) in p.columns().iter().enumerate() {
                assert_eq!(p.date_kind(i), c.date_kind(i), "{}", col.name);
                if matches!(col.values, crate::Values::Coded(_)) {
                    coded.insert(col.name.clone());
                }
                kinds.insert(match &col.values {
                    crate::Values::Cells(_) => "cells",
                    crate::Values::Coded(_) => "coded",
                    crate::Values::Int { .. } => "int",
                    crate::Values::Decimal { .. } => "decimal",
                    crate::Values::Real { .. } => "real",
                    crate::Values::DateTime { .. } => "datetime",
                });
            }
            let to = from + p.row_count();
            let p = p.into_table().unwrap();
            assert_eq!(&p, c, "rows {from}..{to} of {q}");
            for column in whole.columns() {
                assert_eq!(
                    p.column(&column.name).unwrap().values,
                    column.values[from..to],
                    "column {} at rows {from}..{to}",
                    column.name
                );
            }
            from = to;
        }
        assert_eq!(from, whole.row_count());
    }
    // every packed form, and the cells of the converted column
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        ["cells", "coded", "datetime", "decimal", "int", "real"]
    );
    assert_eq!(
        coded.into_iter().collect::<Vec<_>>(),
        ["Day", "Name", "Price", "Rate", "Shop"]
    );
}
