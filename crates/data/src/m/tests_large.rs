//! Large files (G135): the first rows of a CSV or Parquet file, the Navigator's listing and the
//! streamed loads read what they keep, so a file over the evaluator's byte cap
//! (`Limits::max_bytes`) still previews; the caps stay on what is materialized. The caps are
//! lowered here so small generated files are "large".

use bicraft_parquet::write::{Column as PqColumn, Encoding as PqEncoding, File as PqFile, Logical, Unit};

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

/// Times, timestamps, truth values and texts, with blanks: texts that repeat or not, given by a
/// dictionary, by one that is full halfway, or by none, some not UTF-8; a moment before the first the
/// engine holds, in a column of its own.
fn moments_parquet_file(dir: &TempDir) -> String {
    let some = |i: usize, every: usize| !i.is_multiple_of(every);
    let stamp = |utc, unit| Logical::Timestamp { utc, unit };
    let at = (0..ROWS).map(|i| some(i, 5).then_some(1_600_000_000_123_456 + i as i64 * 7_654_321_987));
    let before = (0..ROWS).map(|i| some(i, 6).then_some(-(i as i64) * 86_399_999 * 40));
    let old = (0..ROWS).map(|i| Some(if i == 7 { i64::MIN / 90_000 } else { i as i64 }));
    let time = (0..ROWS).map(|i| some(i, 4).then_some((i as i32 * 7_919) % 86_400_000));
    let yes = (0..ROWS).map(|i| some(i, 3).then_some(i % 7 > 2));
    let no = (0..ROWS).map(|i| Some(i % 1000 > 400));
    let text = |i: usize, of: usize| match i % 9 {
        0 => None,
        1 => Some(Vec::new()),
        2 if of > 500 => Some(vec![b'a', 0xff, b'0' + (i % 10) as u8]),
        _ => Some(format!("é{}", i * 7919 % of).into_bytes()),
    };
    let texts = |name: &str, of: usize, e: PqEncoding| {
        let values = (0..ROWS).map(|i| text(i, of)).collect();
        PqColumn::bytes(name, values).logical(Logical::String).encoding(e)
    };
    let bytes = PqFile::new()
        .group_rows(1000)
        .page_rows(170)
        .column(PqColumn::int64("At", at.collect()).logical(stamp(false, Unit::Micros)))
        .column(PqColumn::int64("Before", before.collect()).logical(stamp(true, Unit::Millis)))
        .column(PqColumn::int64("Old", old.collect()).logical(stamp(false, Unit::Millis)))
        .column(PqColumn::int32("Time", time.collect()).logical(Logical::Time {
            utc: false,
            unit: Unit::Millis,
        }))
        .column(PqColumn::boolean("Yes", yes.collect()))
        .column(PqColumn::boolean("No", no.collect()).required())
        .column(texts("Few", 9, PqEncoding::Plain))
        .column(texts("Many", 100_000, PqEncoding::Plain))
        .column(texts("Full", 100_000, PqEncoding::DictionaryFirst))
        .column(texts("Again", 60, PqEncoding::DictionaryFirst))
        .column(texts("Coded", 100_000, PqEncoding::Dictionary))
        .to_bytes();
    let path = dir.join("moments.parquet");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// Texts of all lengths, each its own, in plain pages, with blanks and without. One that stops in the
/// middle of a character comes before one whose length starts, in the page, with the byte that would end
/// that character: the page's bytes are UTF-8 there where the text is not. No other length starts with a
/// byte that is not ASCII, which would make the page's bytes no UTF-8 whatever the texts.
fn long_texts_parquet_file(dir: &TempDir) -> String {
    let text = |i: usize| match i % 50 {
        3 => [format!("{i}").as_bytes(), &[0xc3]].concat(),
        4 => format!("{i:0>169}").into_bytes(),
        5 => Vec::new(),
        6 => format!("{i:é>150}").into_bytes(),
        _ => format!("é{i}{}", "à".repeat(i * 37 % 60)).into_bytes(),
    };
    let texts = |name: &str, every: usize| {
        let values = (0..600).map(|i| (i % every != 1).then(|| text(i))).collect();
        PqColumn::bytes(name, values)
            .logical(Logical::String)
            .encoding(PqEncoding::Plain)
    };
    let bytes = PqFile::new()
        .group_rows(400)
        .page_rows(70)
        .column(texts("Long", 1000))
        .column(texts("Blank", 8))
        .to_bytes();
    let path = dir.join("long.parquet");
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// The default limits but the time one: these tests read large files, which a busy machine does slowly.
fn untimed() -> Limits {
    Limits {
        max_millis: 3_600_000,
        ..Limits::default()
    }
}

/// File access under `dir`, with a byte cap far under the files' sizes.
fn small_caps(dir: &TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some("en-US".into()),
        limits: Limits {
            max_bytes: 256 << 10,
            ..untimed()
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
        limits: untimed(),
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
    match fast_chunked(&doc, &opts, &mut sink).unwrap() {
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
        limits: untimed(),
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
        limits: untimed(),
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
    let streamed = fast_chunked(&q, &opts, &mut sink).unwrap();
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
    match fast_chunked(&q, &opts, &mut sink).unwrap() {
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
            ..untimed()
        },
        ..SourceOptions::default()
    };
    let q = format!("Parquet.Document(File.Contents(\"{path}\"))");
    let mut sink = |_: TableData| -> Result<(), Error> { Ok(()) };
    let err = fast_chunked(&q, &opts, &mut sink).map(|_| ()).unwrap_err();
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
    let moments = moments_parquet_file(&dir);
    let long = long_texts_parquet_file(&dir);
    let cases = [
        format!("let Source = Parquet.Document(File.Contents(\"{long}\")) in Source"),
        format!("let Source = Parquet.Document(File.Contents(\"{moments}\")) in Source"),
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
            fast_chunked(q, &opts, &mut sink).unwrap(),
            Chunked::Streamed { .. }
        ));
        let mut packed: Vec<crate::Chunk> = Vec::new();
        let mut sink = |t: crate::Chunk| -> Result<(), Error> {
            packed.push(t);
            Ok(())
        };
        assert!(matches!(
            fast_chunks(q, &opts, &mut sink).unwrap(),
            Chunked::Streamed { .. }
        ));
        assert_eq!(packed.len(), cells.len(), "{q}");
        let whole = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
        let mut from = 0usize;
        for (p, c) in packed.into_iter().zip(&cells) {
            for (i, col) in p.columns().iter().enumerate() {
                assert_eq!(p.date_kind(i), c.date_kind(i), "{}", col.name);
                if let crate::Values::Texts(rows) = &col.values {
                    // a column that holds the texts finds them all again
                    let mut held = bicraft_vertipaq::CodedColumn::from_values(rows.to_vec()).unwrap();
                    let distinct = held.distinct().len();
                    held.append_texts(rows).unwrap();
                    assert_eq!(held.distinct().len(), distinct, "{}", col.name);
                }
                if matches!(col.values, crate::Values::Coded(_) | crate::Values::Indexed(_)) {
                    coded.insert(col.name.clone());
                }
                kinds.insert(match &col.values {
                    crate::Values::Cells(_) => "cells",
                    crate::Values::Coded(_) | crate::Values::Indexed(_) => "coded",
                    crate::Values::Texts(_) => "texts",
                    crate::Values::Kept(_) => "kept",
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
    // every packed form, for the columns a type step converts too
    assert_eq!(
        kinds.into_iter().collect::<Vec<_>>(),
        ["coded", "datetime", "decimal", "int", "real", "texts"]
    );
    assert_eq!(
        coded.into_iter().collect::<Vec<_>>(),
        ["Day", "No", "Price", "Rate", "Shop", "Yes"]
    );
}

/// Columns that may never be read come in few bytes from the threads that read them, and hold the rows they hold without
/// that; numbers that no whole number of parts of one gives stay as they came.
#[test]
fn a_parquet_load_for_later_gives_the_same_rows_in_few_bytes() {
    // (two ranges for each thread, each worth a piece of memory of its own unless they are very many)
    let threads = crate::csvscan::threads();
    let long = threads <= 8;
    let count = threads.min(8) * 2 * 34_000;
    let dir = TempDir::new("large-parquet-later");
    let some = |i: usize, every: usize| !i.is_multiple_of(every);
    let of = |i: usize, n: usize| (i.wrapping_mul(7_919)) % n;
    let words =
        std::array::from_fn::<String, 40, _>(|i| format!("w\u{f6}rd {}", i / 2 * 2)).map(|w| &*w.leak());
    let note = |i: usize| match i % 1_000 {
        7 => None,
        8 => Some(String::new()),
        _ => Some(format!("{i} not\u{e9} {}", "x".repeat(i % 150))),
    };
    let notes: Vec<Option<String>> = (0..count).map(note).collect();
    // (as long, and met again on other pages)
    let paths = std::array::from_fn::<String, 2_000, _>(|i| format!("/pag\u{e9}/{i}{}", "y".repeat(110)));
    let doubles = |f: &dyn Fn(usize) -> f64| (0..count).map(|i| some(i, 13).then(|| f(i))).collect();
    let bytes = PqFile::new()
        .group_rows(count)
        .page_rows(3_000)
        .column(PqColumn::int64("Id", (0..count as i64).map(|i| Some(i * 31 - 9)).collect()).required())
        .column(PqColumn::double(
            "Cents",
            doubles(&|i| of(i, 90_001) as f64 / 100.0 - 3.0),
        ))
        .column(PqColumn::double("Third", doubles(&|i| i as f64 / 3.0)))
        .column(
            PqColumn::int64(
                "Price",
                (0..count)
                    .map(|i| some(i, 7).then_some(of(i, 70_000) as i64))
                    .collect(),
            )
            .logical(Logical::Decimal {
                scale: 2,
                precision: 12,
            }),
        )
        .column(
            PqColumn::int32(
                "Day",
                (0..count)
                    .map(|i| some(i, 11).then_some(of(i, 2_000) as i32))
                    .collect(),
            )
            .logical(Logical::Date),
        )
        .column(
            PqColumn::int64(
                "Shop",
                (0..count)
                    .map(|i| some(i, 9).then_some(of(i, 20) as i64))
                    .collect(),
            )
            .encoding(PqEncoding::Dictionary),
        )
        .column(PqColumn::int64("None", vec![None; count]))
        .column(
            PqColumn::text(
                "Word",
                (0..count)
                    .map(|i| some(i, 5).then_some(words[of(i, 40)]))
                    .collect(),
            )
            .encoding(PqEncoding::Dictionary),
        )
        // (a dictionary given up after a few rows, then pages longer than a buffer of its own needs)
        .column(
            PqColumn::text("Note", notes.iter().map(Option::as_deref).collect())
                .encoding(PqEncoding::DictionaryFirst),
        )
        .column(
            PqColumn::text(
                "Path",
                (0..count)
                    .map(|i| some(i, 17).then_some(&*paths[of(i, 2_000)]))
                    .collect(),
            )
            .encoding(PqEncoding::DictionaryFirst),
        )
        .column(PqColumn::boolean(
            "Yes",
            (0..count).map(|i| some(i, 3).then_some(of(i, 5) > 1)).collect(),
        ))
        .column(
            PqColumn::int64(
                "At",
                (0..count)
                    .map(|i| Some(1_600_000_000_000 + of(i, 9_999_991) as i64 * 1_000))
                    .collect(),
            )
            .logical(Logical::Timestamp {
                utc: false,
                unit: Unit::Millis,
            }),
        )
        .to_bytes();
    let path = dir.join("later.parquet");
    std::fs::write(&path, bytes).unwrap();
    let path = path.to_string_lossy().replace('\\', "/");
    let q = format!("let Source = Parquet.Document(File.Contents(\"{path}\")) in Source");
    let load = |later: bool| {
        let opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            limits: untimed(),
            later,
            ..SourceOptions::default()
        };
        let (mut all, mut kept) = (Vec::new(), std::collections::BTreeSet::new());
        let mut sink = |chunk: crate::Chunk| -> Result<(), Error> {
            for c in chunk.columns() {
                if matches!(c.values, crate::Values::Kept(_)) {
                    kept.insert(c.name.clone());
                    // (a cell alone is the one of the rows)
                    let all = c.values.clone().into_cells();
                    let each: Vec<_> = (0..all.len()).map(|i| c.values.get(i).unwrap()).collect();
                    assert_eq!(each, all, "{}", c.name);
                }
            }
            all.push(chunk.into_table()?);
            Ok(())
        };
        let read = fast_chunks(&q, &opts, &mut sink).unwrap();
        assert!(matches!(read, Chunked::Streamed { rows, .. } if rows == count));
        (all, kept.into_iter().collect::<Vec<_>>())
    };
    let ((rows, none), (later, kept)) = (load(false), load(true));
    assert_eq!(later.len(), rows.len());
    for (later, rows) in later.iter().zip(&rows) {
        for (got, want) in later.columns().iter().zip(rows.columns()) {
            let unlike = (0..want.values.len()).find(|i| got.values.get(*i) != want.values.get(*i));
            let at = unlike.map(|i| (i, &got.values[i], &want.values[i]));
            assert_eq!(at, None, "{}, {} rows", want.name, want.values.len());
        }
    }
    assert_eq!(later, rows);
    assert!(none.is_empty());
    // ("Third" as it came, by the thread that read it too)
    if !long {
        return;
    }
    assert_eq!(
        kept,
        [
            "At", "Cents", "Day", "Id", "Note", "Path", "Price", "Shop", "Third", "Word", "Yes"
        ]
    );
}

/// Texts of plain pages kept as the pages have them, some of which are not UTF-8: what is not is replaced, and nothing joins
/// a text cut short to the one after it, wherever in a page the bad bytes are.
#[test]
fn texts_that_are_not_utf8_are_replaced_when_the_rows_are_kept() {
    let dir = TempDir::new("large-parquet-broken");
    let broken: [&[u8]; 6] = [
        b"a\xff",
        b"\xc3",
        b"\xa9 after",
        b"\xed\xa0\x80",
        "–".as_bytes().split_last().unwrap().1,
        b"\xf4\x90\x80\x80",
    ];
    let text = |i: usize| match i % 37 {
        k @ 11..17 => broken[k - 11].to_vec(),
        _ => format!("{i} – règlement n° {}", i * 7919).into_bytes(),
    };
    for bad in [0..ROWS, ROWS - 40..ROWS, 0..0] {
        let texts: Vec<Vec<u8>> = (0..ROWS)
            .map(|i| if bad.contains(&i) { text(i) } else { text(37 * i) })
            .collect();
        let values = texts.iter().map(|t| Some(t.clone())).collect();
        let bytes = PqFile::new()
            .group_rows(1000)
            .page_rows(170)
            .column(PqColumn::bytes("T", values).logical(Logical::String))
            .to_bytes();
        let path = dir.join("broken.parquet");
        std::fs::write(&path, bytes).unwrap();
        let path = path.to_string_lossy().replace('\\', "/");
        let q = format!("let Source = Parquet.Document(File.Contents(\"{path}\")) in Source");
        for later in [false, true] {
            let opts = SourceOptions {
                file_roots: vec![dir.to_path_buf()],
                limits: untimed(),
                later,
                ..SourceOptions::default()
            };
            let mut got = Vec::new();
            let mut sink = |chunk: crate::Chunk| -> Result<(), Error> {
                got.extend(chunk.into_columns().remove(0).values.into_cells());
                Ok(())
            };
            load_m_chunks(&q, &opts, &mut sink).unwrap();
            let want: Vec<CellValue> = texts
                .iter()
                .map(|t| CellValue::Text(String::from_utf8_lossy(t).into_owned()))
                .collect();
            assert!(got == want, "{bad:?}, later {later}");
        }
    }
}

/// Type steps over a Parquet file whose conversions are made without the evaluator, or once for each
/// entry of a dictionary: its values, whatever the caller's time zone, amounts of more digits than a
/// currency's rounding keeps, whole numbers past its range; an error counted for each row it is in.
#[test]
fn type_steps_over_a_parquet_file_give_the_evaluators_values() {
    let dir = TempDir::new("large-parquet-steps");
    let every = |n: usize| (0..ROWS).map(move |i| i % n);
    let some = |i: usize| !i.is_multiple_of(11);
    let utc = Logical::Timestamp {
        utc: true,
        unit: Unit::Millis,
    };
    let at = |i: usize| Some(1_600_000_000_000 + i as i64 * 3_600_000);
    let amounts = [
        0.1,
        -0.0,
        12_345_678_901_234.567,
        2.000_05,
        1e-7,
        -99.995,
        1e10,
        0.3,
    ];
    let words = ["12", "x", "1.5", "", "1e3"];
    let coded = |c: PqColumn| c.encoding(PqEncoding::Dictionary);
    let ints = |big: i64| {
        every(9)
            .map(|i| Some(i as i64 * 1_000 - 4))
            .chain([Some(big)])
            .skip(1)
    };
    let file = |big: i64| {
        let bytes = PqFile::new()
            .group_rows(1000)
            .column(PqColumn::int64("At", (0..ROWS).map(at).collect()).logical(utc))
            .column(PqColumn::double(
                "Amount",
                every(8).map(|i| Some(amounts[i])).collect(),
            ))
            .column(coded(PqColumn::double(
                "Coded",
                every(8).map(|i| Some(amounts[i])).collect(),
            )))
            .column(PqColumn::int64("Whole", ints(big).collect()))
            .column(coded(PqColumn::text(
                "Word",
                (0..ROWS).map(|i| some(i).then_some(words[i % 5])).collect(),
            )))
            .to_bytes();
        let path = dir.join("steps.parquet");
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().replace('\\', "/")
    };
    let path = file(7);
    let mut opts = small_caps(&dir);
    for (offset, moment) in [(None, "datetime"), (Some(150), "datetime"), (Some(-600), "date")] {
        opts.clock_local_offset_minutes = offset;
        let q = format!(
            "let Source = Parquet.Document(File.Contents(\"{path}\")), Typed = \
             Table.TransformColumnTypes(Source, {{{{\"At\", type {moment}}}, {{\"Amount\", Currency.Type}}, \
             {{\"Coded\", Currency.Type}}, {{\"Whole\", Currency.Type}}, {{\"Word\", type number}}}}, \"en-US\") \
             in Typed"
        );
        let whole = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
        let (mut chunks, mut errors) = (Vec::new(), [0; 5]);
        let mut sink = |c: crate::Chunk, erred: &[usize]| -> Result<(), Error> {
            for (all, n) in errors.iter_mut().zip(erred) {
                *all += n;
            }
            chunks.push(c.into_table()?);
            Ok(())
        };
        let main = parser::parse(&q, &opts.limits).unwrap();
        let mut interp = eval::Interp::new(&opts, Vec::new());
        let done = fastparquet::try_load_into(&main, &mut interp, &opts, Some(&mut sink), true);
        assert_eq!(done.unwrap().unwrap().1, ROWS);
        let mut from = 0;
        for c in chunks {
            for (got, want) in c.columns().iter().zip(whole.columns()) {
                let want = &want.values[from..from + c.row_count()];
                assert_eq!(got.values, want, "{}, {offset:?}", got.name);
            }
            from += c.row_count();
        }
        assert_eq!(from, ROWS);
        // "x" is no number, "" is a blank
        let wrong = (0..ROWS).filter(|i| some(*i) && i % 5 == 1).count();
        assert_eq!(errors, [0, 0, 0, 0, wrong]);
    }
    // a whole number no currency holds is an error of its cell, on either path
    let path = file(i64::MAX / 9_999);
    let q = format!(
        "let Source = Parquet.Document(File.Contents(\"{path}\")) in \
         Table.TransformColumnTypes(Source, {{{{\"Whole\", Currency.Type}}}})"
    );
    let mut fast = Vec::new();
    let mut keep = |c: crate::Chunk| -> Result<(), Error> {
        fast.extend(c.into_table()?.column("Whole").unwrap().values.clone());
        Ok(())
    };
    fast_chunks(&q, &opts, &mut keep).unwrap();
    let slow = load_m_with(&format!("Table.Buffer({q})"), &opts).unwrap();
    let slow = &slow.column("Whole").unwrap().values;
    assert!(&fast == slow);
    assert_eq!(slow.last(), Some(&CellValue::Null));
}

/// Files read side by side give their rows, and tell what was read, in the order of the list; an error in one of them is
/// the evaluator's.
#[test]
fn many_small_files_are_combined_in_their_order() {
    let dir = TempDir::new("many-small");
    let mut names = Vec::new();
    for i in 0..40 {
        let name = dir.join(format!("{:02}.csv", (i * 7) % 40));
        // (one of them is not small)
        let rows = if i == 11 { 900 } else { i % 5 };
        let text: String = (0..rows).map(|row| format!("{}\n", i * 1000 + row)).collect();
        std::fs::write(&name, format!("N\n{text}")).unwrap();
        names.push(name);
    }
    let table = |p: &std::path::PathBuf| {
        let p = p.to_string_lossy().replace('\\', "/");
        format!("Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\")))")
    };
    let tables: Vec<String> = names.iter().map(table).collect();
    let q = format!(
        "Table.TransformColumnTypes(Table.Combine({{{}}}), {{{{\"N\", Int64.Type}}}})",
        tables.join(", ")
    );
    let trace = crate::stamp::Trace::new();
    let mut opts = small_caps(&dir);
    opts.trace = Some(trace.clone());
    let mut got = Vec::new();
    let mut sink = |chunk: crate::Chunk| -> Result<(), Error> {
        got.extend(chunk.into_columns().remove(0).values.into_cells());
        Ok(())
    };
    let read = fast_chunks(&q, &opts, &mut sink).unwrap();
    assert!(matches!(read, Chunked::Streamed { rows: 979, .. }), "{read:?}");
    let rows = |i: i64| if i == 11 { 900 } else { i % 5 };
    let expected = (0..40).flat_map(|i| (0..rows(i)).map(move |row| CellValue::Int(i * 1000 + row)));
    assert_eq!(got, expected.collect::<Vec<_>>());
    let told: Vec<_> = trace.sources().into_iter().map(|(_, path, _)| path).collect();
    assert_eq!(told, names);
}
