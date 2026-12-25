//! The queries people write to clean files and pages (docs/formats/data-sources.md, *Everyday
//! queries*): each one's table was worked out in plain Python from the rows its files were written from
//! (`oracles/everyday-queries/`, kept by the maintainers), never from BIcraft, and is compared here
//! with the plain evaluator, row by row, and with the packed load a refresh makes.
//!
//! `BICRAFT_EVERYDAY=part of a name` runs the queries so named only.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_data::connect::Connectors;
use bicraft_data::m::{Chunked, load_m_chunks, load_m_counting_errors, load_m_with};
use bicraft_data::{CellValue, DateKind, Error, SourceOptions, TableData};
use bicraft_webdata::fake::{self, FakeHttp, Reply};
use bicraft_webdata::{Settings, WebConnector};
use serde_json::Value;

/// The site of the queries over the web: the files of `files/web/`, a list in pages, an address that
/// answers from what it is sent, and one that fails twice in three.
fn site(folder: &Path) -> FakeHttp {
    let folder = folder.join("files/web");
    let asked = AtomicUsize::new(0);
    fake::start(Arc::new(move |r, _| {
        let number = |name| r.query(name).and_then(|v| v.parse::<usize>().ok());
        match r.path() {
            "/items" => {
                let all = std::fs::read_to_string(folder.join("items.json")).unwrap();
                let all: Vec<Value> = serde_json::from_str(&all).unwrap();
                let size = number("size").unwrap_or(3);
                let from = number("page").map_or(0, |p| (p - 1) * size);
                let page: Vec<_> = all.iter().skip(from).take(size).collect();
                let next = (from + size < all.len()).then(|| from / size + 2);
                Reply::json(serde_json::json!({"items": page, "total": all.len(), "next": next}).to_string())
            }
            "/echo" => {
                let key = r.header("X-Key").unwrap_or("none");
                let body = String::from_utf8_lossy(&r.body);
                Reply::json(
                    serde_json::json!({"method": r.method, "key": key, "q": r.query("q"), "body": body})
                        .to_string(),
                )
            }
            "/busy" if asked.fetch_add(1, Ordering::Relaxed) % 3 != 2 => Reply::status(503),
            "/busy" => Reply::json("[1, 2]"),
            path => match std::fs::read(folder.join(path.trim_start_matches('/'))) {
                Ok(body) if path.ends_with(".json") => Reply::new(200, "application/json", body),
                Ok(body) if path.ends_with(".htm") => Reply::new(200, "text/html; charset=utf-8", body),
                Ok(body) => Reply::new(200, "text/csv; charset=utf-8", body),
                Err(_) => Reply::status(404),
            },
        }
    }))
    .unwrap()
}

/// A loaded table and the M type of its date columns.
type Loaded = Result<(TableData, Vec<Option<DateKind>>), Error>;

fn kinds(t: &TableData) -> Vec<Option<DateKind>> {
    (0..t.columns().len()).map(|i| t.date_kind(i)).collect()
}

/// The packed load, its chunks put together.
fn packed(m: &str, opts: &SourceOptions) -> Loaded {
    let mut chunks: Vec<TableData> = Vec::new();
    let mut sink = |c: bicraft_data::Chunk| -> Result<(), Error> {
        chunks.push(c.into_table()?);
        Ok(())
    };
    match load_m_chunks(m, opts, &mut sink)? {
        Chunked::Whole(c) => c.into_table().map(|t| {
            let kinds = kinds(&t);
            (t, kinds)
        }),
        Chunked::Streamed { columns, .. } => {
            let kinds = kinds(&columns);
            let mut all = columns.into_columns();
            for c in chunks {
                for (to, from) in all.iter_mut().zip(c.into_columns()) {
                    to.values.extend(from.values);
                }
            }
            Ok((TableData::new(all)?, kinds))
        }
    }
}

/// Whether a loaded cell is the expected one: numbers to the last few digits, as two ways of
/// adding up differ there.
fn same(want: &Value, got: &CellValue) -> bool {
    let number = |x: f64| {
        want.as_f64()
            .is_some_and(|w| (w - x).abs() <= 1e-11 * w.abs().max(1e-3))
    };
    match got {
        CellValue::Null => want.is_null(),
        CellValue::Bool(b) => want.as_bool() == Some(*b),
        CellValue::Text(t) => want.as_str() == Some(t),
        CellValue::Int(i) => want.as_i64().map_or_else(|| number(*i as f64), |w| w == *i),
        CellValue::Decimal(d) => number(*d as f64 / 1e4),
        CellValue::Real(x) | CellValue::DateTime(x) => number(*x),
    }
}

/// How `got` differs from the case's table, if it does.
fn difference(case: &Value, got: Loaded) -> Option<String> {
    let (got, kinds) = match (got, case["fails"].as_str()) {
        (Err(Error::Evaluation { reason, .. }), Some(want)) if reason == want => return None,
        (Err(e), _) => return Some(format!("failed: {e}")),
        (Ok(_), Some(want)) => return Some(format!("loaded, should fail with {want}")),
        (Ok(t), None) => t,
    };
    let columns = case["columns"].as_array().unwrap();
    let names: Vec<&str> = got.columns().iter().map(|c| c.name.as_str()).collect();
    let wanted: Vec<&str> = columns.iter().map(|c| c[0].as_str().unwrap()).collect();
    if names != wanted {
        return Some(format!("columns {names:?}, should be {wanted:?}"));
    }
    for (i, (want, c)) in columns.iter().zip(got.columns()).enumerate() {
        let kind = kinds.get(i).copied().flatten().map(|k| format!("{k:?}"));
        let ty = format!("{:?}", c.data_type);
        if want[1].as_str().is_some_and(|w| w != ty)
            || (want[1].is_string() && want[2].as_str() != kind.as_deref())
        {
            return Some(format!("column {} is {ty} {kind:?}, should be {want}", c.name));
        }
    }
    let rows = case["rows"].as_array().unwrap();
    let row =
        |r: usize| -> Vec<&CellValue> { got.columns().iter().filter_map(|c| c.values.get(r)).collect() };
    for (r, want) in rows.iter().enumerate().take(got.row_count()) {
        let cells = row(r);
        if !want
            .as_array()
            .unwrap()
            .iter()
            .zip(&cells)
            .all(|(w, g)| same(w, g))
        {
            return Some(format!("row {} is {cells:?}, should be {want}", r + 1));
        }
    }
    (rows.len() != got.row_count()).then(|| format!("{} rows, should be {}", got.row_count(), rows.len()))
}

#[test]
fn everyday_queries_load_the_tables_worked_out_apart() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/everyday");
    let cases = std::fs::read_to_string(folder.join("cases.json")).unwrap();
    let cases: Vec<Value> = serde_json::from_str(&cases).unwrap();
    let only = bicraft_env::var("BICRAFT_EVERYDAY").unwrap_or_default();
    let site = site(&folder);
    let mut wrong = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        if !name.contains(&only) {
            continue;
        }
        let files = folder.join("files");
        let placed = |m: &Value| {
            let m = m
                .as_str()
                .unwrap()
                .replace("%URL%", site.url("").trim_end_matches('/'));
            m.replace("%DIR%", &files.to_string_lossy())
        };
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(WebConnector::new(Settings::default())));
        let opts = SourceOptions {
            file_roots: vec![files.clone()],
            culture: case["culture"].as_str().map(str::to_string),
            shared: case["shared"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(n, m)| (n.clone(), placed(m)))
                .collect(),
            connectors,
            ..SourceOptions::default()
        };
        let by_rows = SourceOptions {
            by_rows: true,
            ..opts.clone()
        };
        let m = placed(&case["m"]);
        let plain = load_m_counting_errors(&m, &by_rows);
        if let Ok((_, errors)) = &plain
            && let Some(want) = case["errors"].as_array()
            && !errors
                .iter()
                .map(|e| Some(*e as u64))
                .eq(want.iter().map(Value::as_u64))
        {
            wrong.push(format!("{name}: errors by column {errors:?}, should be {want:?}"));
        }
        let of = |t: TableData| {
            let kinds = kinds(&t);
            (t, kinds)
        };
        let plain = plain.map(|(t, _)| of(t));
        let loads = [
            ("row by row", plain),
            ("loaded", load_m_with(&m, &opts).map(of)),
            ("packed", packed(&m, &opts)),
        ];
        for (way, got) in loads {
            if let Some(d) = difference(case, got) {
                wrong.push(format!("{name}, {way}: {d}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong of {}:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
}
