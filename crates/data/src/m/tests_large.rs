//! Large files (G135): the first rows of a CSV or Parquet file, the Navigator's listing and the
//! streamed loads read what they keep, so a file over the evaluator's byte cap
//! (`Limits::max_bytes`) still previews; the caps stay on what is materialized. The caps are
//! lowered here so small generated files are "large".

use bicraft_parquet::write::{Column as PqColumn, File as PqFile};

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

/// A Parquet file of [`ROWS`] rows in row groups of 1000.
fn parquet_file(dir: &TempDir) -> String {
    let ids: Vec<Option<i64>> = (1..=ROWS as i64).map(Some).collect();
    let names: Vec<String> = (1..=ROWS).map(|i| format!("N{}", i % 50)).collect();
    let bytes = PqFile::new()
        .group_rows(1000)
        .column(PqColumn::int64("Id", ids).required())
        .column(PqColumn::text(
            "Name",
            names.iter().map(|s| Some(s.as_str())).collect(),
        ))
        .column(PqColumn::double(
            "Amount",
            (0..ROWS).map(|i| Some(i as f64 / 4.0)).collect(),
        ))
        .to_bytes();
    let path = dir.join("big.parquet");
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
            assert_eq!(columns.columns().len(), 3);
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

#[test]
fn a_parquet_file_with_a_type_step_streams_with_the_evaluator_values() {
    let dir = TempDir::new("large-parquet-typed");
    let path = parquet_file(&dir);
    let opts = small_caps(&dir);
    let q = format!(
        "let Source = Parquet.Document(File.Contents(\"{path}\")), Typed = \
         Table.TransformColumnTypes(Source, {{{{\"Amount\", Currency.Type}}, {{\"Id\", type text}}, \
         {{\"Name\", type number}}}}, \"en-US\") in Typed"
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
