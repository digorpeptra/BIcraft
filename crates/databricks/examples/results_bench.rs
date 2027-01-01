//! How long the connector takes to load a result, as Arrow files and as JSON, from a local server
//! that only sends what it made beforehand (no warehouse, no real network): BIcraft's own part.
//!
//! ```text
//! results_bench serve PORT SET ROWS     SET: ledger, texts, seed:N or a CSV file whose header is
//!                                       name:TYPE_NAME:type_text
//! results_bench load PORT WAY [MS]      WAY: arrow, json-files, inline
//! ```
//! `load` prints the seconds, the rows, the most memory the process held and a sum of the values. `MS` on `serve` as a
//! last argument: how long each file waits before it is sent (a distant storage).

use std::hash::{Hash as _, Hasher as _};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::arrow::{ArrowType, Batch, Cell, Field, Unit, write_stream};
use bicraft_data::connect::Connectors;
use bicraft_data::{SourceOptions, m::load_m_with};
use bicraft_databricks::{DatabricksConnector, Settings, Token};
use bicraft_locale::calendar::{civil_from_days, days_from_civil};
use serde_json::{Value, json};

const HOST: &str = "bench.cloud.databricks.com";
/// Rows of a file: the documentation's example has 220,000 to 400,000 of three columns.
const FILE_ROWS: usize = 100_000;

type Column = (String, String, String);
type Row = Vec<Option<String>>;

struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn day(n: u64) -> String {
    let (y, m, d) = civil_from_days(18_000 + n as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

fn made(set: &str, n: usize) -> (Vec<Column>, Vec<Row>) {
    let col = |n: &str, t: &str, x: &str| (n.to_string(), t.to_string(), x.to_string());
    if let Some(seed) = set.strip_prefix("seed:") {
        let mut d = Draw(seed.parse::<u64>().unwrap().wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // (type, different values, blanks in a hundred)
        let shape: Vec<(&str, u64, u64)> = (0..4 + d.below(8))
            .map(|_| {
                let ty = [
                    "LONG",
                    "INT",
                    "DOUBLE",
                    "DECIMAL",
                    "STRING",
                    "DATE",
                    "TIMESTAMP",
                    "BOOLEAN",
                ][d.below(8) as usize];
                (
                    ty,
                    10u64.pow(1 + d.below(7) as u32),
                    [0, 0, 5, 60][d.below(4) as usize],
                )
            })
            .collect();
        eprintln!("{shape:?}");
        let columns = shape
            .iter()
            .enumerate()
            .map(|(i, (t, ..))| {
                col(
                    &format!("c{i}"),
                    t,
                    if *t == "DECIMAL" { "decimal(18,2)" } else { "x" },
                )
            })
            .collect();
        let rows = (0..n)
            .map(|_| {
                shape
                    .iter()
                    .map(|&(t, many, blanks)| {
                        if d.below(100) < blanks {
                            return None;
                        }
                        let v = d.below(many);
                        Some(match t {
                            "DOUBLE" => format!("{:?}", v as f64 / 7.0),
                            "DECIMAL" => format!("{}.{:02}", v / 100, v % 100),
                            "STRING" => format!("value {v}"),
                            "DATE" => day(v % 9000),
                            "TIMESTAMP" => format!("{}T{:02}:{:02}:00.000Z", day(v % 9000), v % 24, v % 60),
                            "BOOLEAN" => v.is_multiple_of(2).to_string(),
                            _ => v.to_string(),
                        })
                    })
                    .collect()
            })
            .collect();
        return (columns, rows);
    }
    let mut d = Draw(7);
    match set {
        "ledger" => (
            vec![
                col("id", "LONG", "bigint"),
                col("date", "DATE", "date"),
                col("account", "INT", "int"),
                col("amount", "DECIMAL", "decimal(18,2)"),
                col("quantity", "INT", "int"),
                col("rate", "DOUBLE", "double"),
                col("open", "BOOLEAN", "boolean"),
                col("moment", "TIMESTAMP", "timestamp"),
            ],
            (0..n)
                .map(|i| {
                    let m = d.below(10_000_000);
                    vec![
                        Some(i.to_string()),
                        Some(day(i as u64 * 1000 / n as u64)),
                        Some(d.below(5000).to_string()),
                        Some(format!("{}.{:02}", m / 100, m % 100)),
                        (d.below(10) > 0).then(|| d.below(50).to_string()),
                        Some(format!("{:?}", d.below(1 << 50) as f64 / 1e9)),
                        Some((d.below(2) == 0).to_string()),
                        Some(format!(
                            "{}T{:02}:{:02}:{:02}.{:03}Z",
                            day(d.below(1000)),
                            d.below(24),
                            d.below(60),
                            d.below(60),
                            d.below(1000)
                        )),
                    ]
                })
                .collect(),
        ),
        "texts" => (
            vec![
                col("key", "STRING", "string"),
                col("city", "STRING", "string"),
                col("comment", "STRING", "string"),
                col("state", "STRING", "string"),
            ],
            (0..n)
                .map(|i| {
                    vec![
                        Some(format!("{:016x}-{i:08}", d.below(u64::MAX))),
                        Some(format!("Ville n° {}", d.below(3000))),
                        (d.below(10) < 6).then(|| {
                            format!(
                                "order {} of \"{}\" left at the door, item {}",
                                i,
                                d.below(90_000),
                                d.below(1 << 40)
                            )
                        }),
                        Some(["open", "closed", "late"][d.below(3) as usize].into()),
                    ]
                })
                .collect(),
        ),
        file => {
            let text = std::fs::read_to_string(file).unwrap();
            let mut lines = text.lines();
            let columns: Vec<Column> = lines
                .next()
                .unwrap()
                .split(',')
                .map(|h| {
                    let mut p = h.split(':');
                    col(p.next().unwrap(), p.next().unwrap(), p.next().unwrap())
                })
                .collect();
            let rows = lines
                .take(n)
                .map(|l| {
                    l.split(',')
                        .map(|c| (!c.is_empty()).then(|| c.to_string()))
                        .collect()
                })
                .collect();
            (columns, rows)
        }
    }
}

fn millis(t: &str) -> i64 {
    let n = |r: std::ops::Range<usize>| t.get(r).map_or(0, |x| x.parse::<i64>().unwrap());
    let day = days_from_civil(n(0..4), n(5..7), n(8..10));
    ((day * 24 + n(11..13)) * 60 + n(14..16)) * 60_000 + n(17..19) * 1000 + n(20..23)
}

fn arrow_file(columns: &[Column], rows: &[Row]) -> Vec<u8> {
    let mut batch = Batch::default();
    for (i, (name, ty, _)) in columns.iter().enumerate() {
        let (ty, cell): (ArrowType, fn(&str) -> Cell) = match ty.as_str() {
            "BOOLEAN" => (ArrowType::Bool, |t| Cell::Bool(t == "true")),
            "INT" => (
                ArrowType::Int {
                    bits: 32,
                    signed: true,
                },
                |t| Cell::Int(t.parse().unwrap()),
            ),
            "LONG" => (
                ArrowType::Int {
                    bits: 64,
                    signed: true,
                },
                |t| Cell::Int(t.parse().unwrap()),
            ),
            "DOUBLE" => (ArrowType::Float { bits: 64 }, |t| Cell::Float(t.parse().unwrap())),
            "DECIMAL" => (
                ArrowType::Decimal {
                    precision: 18,
                    scale: 2,
                    bits: 128,
                },
                |t| Cell::Decimal {
                    unscaled: t.replace('.', "").parse().unwrap(),
                    scale: 2,
                },
            ),
            "DATE" => (ArrowType::Date { millis: false }, |t| {
                Cell::Date(millis(t) / 86_400_000)
            }),
            "TIMESTAMP" => (
                ArrowType::Timestamp {
                    unit: Unit::Micro,
                    zoned: true,
                },
                |t| Cell::Timestamp(millis(t) * 10_000),
            ),
            _ => (ArrowType::Utf8 { large: false }, |t| Cell::Text(t.into())),
        };
        batch.columns.push(
            rows.iter()
                .map(|r| r[i].as_deref().map_or(Cell::Null, cell))
                .collect(),
        );
        batch.fields.push(Field {
            name: name.clone(),
            ty,
        });
    }
    write_stream(&batch).unwrap()
}

struct Files {
    columns: Vec<Value>,
    rows: usize,
    arrow: Vec<Vec<u8>>,
    json: Vec<Vec<u8>>,
    wait: Duration,
}

fn serve(port: u16, set: &str, n: usize, wait: u64) {
    let (columns, rows) = made(set, n);
    let files = Arc::new(Files {
        columns: columns
            .iter()
            .enumerate()
            .map(|(i, (n, t, x))| json!({"name": n, "type_name": t, "type_text": x, "position": i}))
            .collect(),
        rows: rows.len(),
        arrow: rows.chunks(FILE_ROWS).map(|r| arrow_file(&columns, r)).collect(),
        json: rows
            .chunks(FILE_ROWS)
            .map(|r| serde_json::to_vec(r).unwrap())
            .collect(),
        wait: Duration::from_millis(wait),
    });
    let bytes = |f: &[Vec<u8>]| f.iter().map(Vec::len).sum::<usize>() as f64 / 1e6;
    drop(rows);
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    println!(
        "{} rows, {} files, {:.0} MB of Arrow, {:.0} MB of JSON",
        files.rows,
        files.arrow.len(),
        bytes(&files.arrow),
        bytes(&files.json)
    );
    for conn in listener.incoming().flatten() {
        let files = Arc::clone(&files);
        std::thread::spawn(move || answer(conn, &files, port));
    }
}

fn answer(mut conn: TcpStream, files: &Files, port: u16) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let (mut line, mut length) = (String::new(), 0usize);
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some(l) = h.to_ascii_lowercase().strip_prefix("content-length:") {
            length = l.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let path = line.split(' ').nth(1).unwrap().to_string();
    let mut send = |status: u16, parts: &[&[u8]]| {
        let length: usize = parts.iter().map(|p| p.len()).sum();
        let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        let _ = conn.write_all(head.as_bytes());
        for p in parts {
            let _ = conn.write_all(p);
        }
    };
    if let Some(rest) = path.strip_prefix("/ext/") {
        let (way, n) = rest.split_once('/').unwrap();
        let of = if way == "arrow" { &files.arrow } else { &files.json };
        std::thread::sleep(files.wait);
        return send(200, &[&of[n.parse::<usize>().unwrap()]]);
    }
    // the statement's id is the way its rows are asked for
    let (way, n) = match path.strip_suffix('/') {
        Some(_) => {
            let b: Value = serde_json::from_slice(&body).unwrap();
            // the workspace of `json-files` has no Arrow
            if b["warehouse_id"] == "json" && b["format"] == "ARROW_STREAM" {
                return send(400, &[b"{}"]);
            }
            let way = match (b["format"].as_str(), b["disposition"].as_str()) {
                (Some("ARROW_STREAM"), _) => "arrow",
                (_, Some("INLINE")) => "inline",
                _ => "files",
            };
            (way.to_string(), 0)
        }
        None => {
            let mut p = path.trim_start_matches("/api/2.0/sql/statements/").split('/');
            (
                p.next().unwrap().to_string(),
                p.next_back().unwrap().parse::<usize>().unwrap(),
            )
        }
    };
    let next = (n + 1 < files.json.len()).then_some(n + 1);
    if way == "inline" {
        let next = next.map_or(String::new(), |n| format!(",\"next_chunk_index\":{n}"));
        let result = [
            format!("{{\"chunk_index\":{n}{next},\"data_array\":"),
            "}".to_string(),
        ];
        if path.ends_with('/') {
            let head = format!(
                "{{\"statement_id\":\"inline\",\"status\":{{\"state\":\"SUCCEEDED\"}},\"manifest\":{},\"result\":",
                manifest(files, &way)
            );
            return send(
                200,
                &[head.as_bytes(), result[0].as_bytes(), &files.json[n], b"}}"],
            );
        }
        return send(200, &[result[0].as_bytes(), &files.json[n], b"}"]);
    }
    let mut link =
        json!({"chunk_index": n, "external_link": format!("http://127.0.0.1:{port}/ext/{way}/{n}")});
    if let Some(n) = next {
        link["next_chunk_index"] = json!(n);
    }
    let result = json!({"external_links": [link]});
    let text = if path.ends_with('/') {
        json!({"statement_id": way, "status": {"state": "SUCCEEDED"}, "manifest": manifest(files, &way), "result": result})
    } else {
        result
    };
    send(200, &[text.to_string().as_bytes()]);
}

fn manifest(files: &Files, way: &str) -> Value {
    let of = if way == "arrow" { &files.arrow } else { &files.json };
    let chunks: Vec<Value> = of
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let rows = FILE_ROWS.min(files.rows - i * FILE_ROWS);
            json!({"chunk_index": i, "row_offset": i * FILE_ROWS, "row_count": rows, "byte_count": f.len()})
        })
        .collect();
    json!({"format": if way == "arrow" { "ARROW_STREAM" } else { "JSON_ARRAY" }, "schema": {"columns": files.columns},
        "total_chunk_count": of.len(), "total_row_count": files.rows, "chunks": chunks, "truncated": false})
}

fn load(port: u16, way: &str) {
    let settings = Settings {
        external_links: way != "inline",
        ..Settings::default()
    };
    let provider = Arc::new(|| Token::new("bench-token").ok_or_else(String::new));
    let c = DatabricksConnector::new(provider, settings)
        .with_test_endpoint(HOST, &format!("http://127.0.0.1:{port}"))
        .unwrap();
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(c));
    let o = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = format!(
        "DatabricksMultiCloud.Catalogs(\"{HOST}\", \"/sql/1.0/warehouses/a\", null){{[Name = \"a\", Kind = \"Database\"]}}[Data]{{[Name = \"b\", Kind = \"Schema\"]}}[Data]{{[Name = \"t\", Kind = \"Table\"]}}[Data]"
    );
    let warehouse = if way == "json-files" { "json" } else { "any" };
    let m = m.replace("warehouses/a", &format!("warehouses/{warehouse}"));
    let started = Instant::now();
    let t = load_m_with(&m, &o).unwrap();
    let took = started.elapsed().as_secs_f64();
    let peak = std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:").map(|v| v.trim().to_string()))
        .unwrap_or_default();
    // the same for every way when the values are
    let mut sum = std::hash::DefaultHasher::new();
    for c in t.columns() {
        (&c.name, format!("{:?}", c.values)).hash(&mut sum);
    }
    println!(
        "{way}: {took:.3} s, {} rows, {} columns, peak {peak}, values {:016x}",
        t.row_count(),
        t.columns().len(),
        sum.finish()
    );
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["serve", port, set, rows, wait @ ..] => serve(
            port.parse().unwrap(),
            set,
            rows.parse().unwrap(),
            wait.first().map_or(0, |w| w.parse().unwrap()),
        ),
        ["load", port, way] => load(port.parse().unwrap(), way),
        _ => eprintln!("results_bench serve PORT SET ROWS [MS] | load PORT WAY"),
    }
}
