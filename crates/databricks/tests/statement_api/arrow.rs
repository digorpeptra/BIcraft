//! Results asked for as Arrow files through external links: the values of the JSON answers, the
//! way back to JSON, links that end, files read side by side, and what never leaves for the storage.

use std::collections::HashMap;

use bicraft_data::arrow::{ArrowType, Batch, Cell, Field, Unit, write_stream};
use bicraft_locale::calendar::days_from_civil;
use fake_databricks::{SqlAnswer, ToArrow};
use serde_json::Value;

use super::*;

/// Every row of the table `t`, no type changed.
const TABLE: &str = "let S = DatabricksMultiCloud.Catalogs(DatabricksHost, DatabricksHttpPath, null), \
     T = S{[Name = \"main\", Kind = \"Database\"]}[Data]{[Name = \"comptes\", Kind = \"Schema\"]}[Data]{[Name = \"t\", Kind = \"Table\"]}[Data] in T";

fn links() -> Settings {
    Settings {
        external_links: true,
        ..settings()
    }
}

/// The milliseconds of `YYYY-MM-DDTHH:MM:SS.mmm…`.
fn millis(t: &str) -> i64 {
    let n = |r: std::ops::Range<usize>| t[r].parse::<i64>().unwrap();
    let day = days_from_civil(n(0..4), n(5..7), n(8..10));
    ((day * 24 + n(11..13)) * 60 + n(14..16)) * 60_000 + n(17..19) * 1000 + n(20..23)
}

/// The storage's Arrow files of the fake's rows (texts, as the JSON answers have them).
fn to_arrow() -> ToArrow {
    ToArrow(Arc::new(|columns, rows| {
        let mut batch = Batch::default();
        for (i, (name, ty, text)) in columns.iter().enumerate() {
            let int = |bits| ArrowType::Int { bits, signed: true };
            let scale: u32 = text
                .split_once(',')
                .and_then(|(_, s)| s.trim_end_matches(')').parse().ok())
                .unwrap_or(0);
            let ty = match ty.as_str() {
                "BOOLEAN" => ArrowType::Bool,
                "BYTE" => int(8),
                "SHORT" => int(16),
                "INT" => int(32),
                "LONG" => int(64),
                "FLOAT" => ArrowType::Float { bits: 32 },
                "DOUBLE" => ArrowType::Float { bits: 64 },
                "DECIMAL" => ArrowType::Decimal {
                    precision: 38,
                    scale: scale as i32,
                    bits: 128,
                },
                "DATE" => ArrowType::Date { millis: false },
                "TIMESTAMP" | "TIMESTAMP_NTZ" => ArrowType::Timestamp {
                    unit: Unit::Micro,
                    zoned: ty == "TIMESTAMP",
                },
                "BINARY" => ArrowType::Binary { large: false },
                "VOID" => ArrowType::Null,
                _ => ArrowType::Utf8 { large: false },
            };
            let cell = |t: &str| match &ty {
                ArrowType::Bool => Cell::Bool(t == "true"),
                ArrowType::Int { .. } => Cell::Int(t.parse().unwrap()),
                ArrowType::Float { bits: 32 } => Cell::Float(f64::from(t.parse::<f32>().unwrap())),
                ArrowType::Float { .. } => Cell::Float(t.parse().unwrap()),
                ArrowType::Decimal { .. } => Cell::Decimal {
                    unscaled: t.replace('.', "").parse().unwrap(),
                    scale,
                },
                ArrowType::Date { .. } => Cell::Date(millis(&format!("{t}T00:00:00.000")) / 86_400_000),
                ArrowType::Timestamp { .. } => Cell::Timestamp(millis(t) * 10_000),
                // the binary values of these tests are zeros: "AAAA" is three
                ArrowType::Binary { .. } => Cell::Bytes(vec![0; t.len() / 4 * 3]),
                _ => Cell::Text(t.to_string()),
            };
            batch.columns.push(
                rows.iter()
                    .map(|r| r[i].as_str().map_or(Cell::Null, cell))
                    .collect(),
            );
            batch.fields.push(Field {
                name: name.clone(),
                ty,
            });
        }
        write_stream(&batch).unwrap()
    }))
}

/// A small generator (xorshift), the same on every machine.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn cell(&mut self, ty: &str, scale: usize) -> Value {
        if ty == "VOID" || self.below(6) == 0 {
            return Value::Null;
        }
        let sign = if self.below(2) == 0 { "-" } else { "" };
        let small = self.below(5) < 3;
        let whole = |d: &mut Self, max: u64| {
            let n = if small { d.below(5) } else { d.below(max) };
            format!("{sign}{n}")
        };
        let date = |d: &mut Self| {
            let year = if small {
                2020 + d.below(5)
            } else {
                1 + d.below(9999)
            };
            format!("{year:04}-{:02}-{:02}", 1 + d.below(12), 1 + d.below(28))
        };
        json!(match ty {
            "BOOLEAN" => (self.below(2) == 0).to_string(),
            "BYTE" => whole(self, 128),
            "SHORT" => whole(self, 1 << 15),
            "INT" => whole(self, 1 << 31),
            "LONG" => whole(self, 1 << 63),
            "FLOAT" => match self.below(12) {
                0 => "NaN".into(),
                1 => format!("{}Infinity", sign),
                _ => (f64::from(self.below(1 << 24) as u32) as f32 / 1000.0).to_string(),
            },
            "DOUBLE" => match self.below(12) {
                0 => "NaN".into(),
                1 => format!("{}Infinity", sign),
                _ => format!("{sign}{:?}", self.below(1 << 60) as f64 / 1.0e7),
            },
            "DECIMAL" => {
                let digits = format!(
                    "{:0w$}",
                    self.below(if small { 100_000 } else { 1 << 62 }),
                    w = scale + 1
                );
                let (a, b) = digits.split_at(digits.len() - scale);
                if scale == 0 {
                    format!("{sign}{a}")
                } else {
                    format!("{sign}{a}.{b}")
                }
            }
            "DATE" => date(self),
            "TIMESTAMP" | "TIMESTAMP_NTZ" => {
                let day = date(self);
                let (h, m, s) = (self.below(24), self.below(60), self.below(60));
                let zone = if ty == "TIMESTAMP" { "Z" } else { "" };
                format!("{day}T{h:02}:{m:02}:{s:02}.{:03}{zone}", self.below(1000))
            }
            "BINARY" => "AAAA".repeat(self.below(4) as usize),
            _ => ["", "a", "é漢", "a \"b\"\n", " x ", "2020", "null"][self.below(7) as usize]
                .repeat(1 + self.below(2) as usize),
        })
    }
}

fn with_table(table: FakeTable, wh: Warehouse) -> Warehouse {
    Warehouse {
        tables: HashMap::from([("main.comptes.t".to_string(), table)]),
        ..wh
    }
}

/// The formats and dispositions the statements asked for, in order.
fn asked(server: &FakeServer) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap().to_string();
    server
        .requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path == "/api/2.0/sql/statements/")
        .map(|r| r.json())
        .map(|b| (text(&b["format"]), text(&b["disposition"])))
        .collect()
}

fn way(format: &str, disposition: &str) -> (String, String) {
    (format.into(), disposition.into())
}

/// Tables drawn at random, a column of every type or more, load as the JSON answers do: the
/// names, types, values and errors, written into columns as they arrive (the table alone) and as
/// values (after `Table.Buffer`).
#[test]
fn arrow_files_load_as_the_json_answers() {
    const TYPES: [&str; 14] = [
        "STRING",
        "BOOLEAN",
        "BYTE",
        "SHORT",
        "INT",
        "LONG",
        "FLOAT",
        "DOUBLE",
        "DECIMAL",
        "DATE",
        "TIMESTAMP",
        "TIMESTAMP_NTZ",
        "BINARY",
        "VOID",
    ];
    for seed in 1..=30u64 {
        let mut draw = Draw(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let columns: Vec<(String, &str, usize)> = (0..14 + draw.below(6) as usize)
            .map(|i| {
                let ty = TYPES
                    .get(i)
                    .copied()
                    .unwrap_or_else(|| TYPES[draw.below(14) as usize]);
                (format!("c{i}"), ty, [0, 2, 9, 18][draw.below(4) as usize])
            })
            .collect();
        let rows = (0..draw.below(60))
            .map(|_| columns.iter().map(|(_, t, s)| draw.cell(t, *s)).collect())
            .collect();
        let table = FakeTable {
            columns: columns
                .iter()
                .map(|(n, t, s)| {
                    let text = if *t == "DECIMAL" {
                        format!("decimal(38,{s})")
                    } else {
                        t.to_lowercase()
                    };
                    (n.clone(), t.to_string(), text)
                })
                .collect(),
            rows,
            kind: "MANAGED".into(),
        };
        let load = |arrow: Option<ToArrow>, chunk_rows: usize, m: &str| {
            let with_files = arrow.is_some();
            let server = FakeServer::start(with_table(
                table.clone(),
                Warehouse {
                    arrow,
                    chunk_rows,
                    ..warehouse()
                },
            ));
            let set = if with_files { links() } else { settings() };
            let c = connector(&server, Some(TOKEN), set);
            let loaded = load_m_with(m, &options(&c));
            let first = if with_files { "ARROW_STREAM" } else { "JSON_ARRAY" };
            assert_eq!(asked(&server).len(), 1, "seed {seed}");
            assert_eq!(asked(&server)[0].0, first, "seed {seed}");
            format!("{loaded:?}")
        };
        let chunk_rows = [0, 1, 7, 20][draw.below(4) as usize];
        let buffered = TABLE.replace(" in T", " in Table.Buffer(T)");
        for m in [TABLE, buffered.as_str()] {
            let json = load(None, 0, m);
            assert!(json.starts_with("Ok("), "seed {seed}: {json}");
            assert_eq!(load(Some(to_arrow()), chunk_rows, m), json, "seed {seed}");
        }
    }
}

/// Files another Arrow implementation wrote (`testdata/SOURCE.txt`) give the values of the same
/// rows in JSON, moments cut to the millisecond as there; compressed ones are not read as rows.
#[test]
fn files_of_another_arrow_library_give_the_json_values() {
    let json = include_bytes!("../../testdata/types.json");
    let arrow = include_bytes!("../../testdata/types.arrow");
    let want = bicraft_databricks::read_answer(&[json], 100).unwrap();
    assert_eq!(want.rows.len(), 5);
    let mut answer: Value = serde_json::from_slice(json).unwrap();
    answer["manifest"]["format"] = json!("ARROW_STREAM");
    answer["result"] = json!({"external_links": [{"chunk_index": 0}]});
    let head = answer.to_string();
    let got = bicraft_databricks::read_answer(&[head.as_bytes(), arrow], 100).unwrap();
    assert_eq!(got.columns, want.columns);
    for (g, w) in got.rows.iter().zip(&want.rows) {
        for ((g, w), c) in g.iter().zip(w).zip(&want.columns) {
            assert_eq!(g, w, "{}", c.name);
        }
    }
    assert_eq!(got.rows.len(), want.rows.len());
    // a file cut between two batches is a whole stream: the count of its rows tells
    let two = json!({"chunk_index": 0, "row_count": 6});
    answer["manifest"]["chunks"] = json!([two]);
    let e = bicraft_databricks::read_answer(&[answer.to_string().as_bytes(), arrow], 100).unwrap_err();
    assert!(e.to_string().contains("has 5 rows, not 6"), "{e}");
    // the cap on rows is over all the files, whether the manifest gives the total or not
    answer["manifest"]
        .as_object_mut()
        .unwrap()
        .remove("total_row_count");
    answer["manifest"]["chunks"] = json!([]);
    answer["manifest"]["total_chunk_count"] = json!(2);
    let next = br#"{"external_links":[{"chunk_index":1}]}"#;
    let bodies = [
        answer.to_string().into_bytes(),
        arrow.to_vec(),
        next.to_vec(),
        arrow.to_vec(),
    ];
    let bodies: Vec<&[u8]> = bodies.iter().map(Vec::as_slice).collect();
    assert_eq!(
        bicraft_databricks::read_answer(&bodies, 10).unwrap().rows.len(),
        10
    );
    let e = bicraft_databricks::read_answer(&bodies, 9).unwrap_err();
    assert!(e.to_string().contains("more than 9 rows"), "{e}");
    let one = json!({"status": {"state": "SUCCEEDED"}, "manifest": {"format": "ARROW_STREAM",
        "schema": {"columns": [{"name": "n", "type_name": "LONG"}]}, "total_chunk_count": 1},
        "result": {"external_links": [{"chunk_index": 0}]}});
    let lz4 = include_bytes!("../../testdata/lz4.arrow");
    let e = bicraft_databricks::read_answer(&[one.to_string().as_bytes(), lz4], 100).unwrap_err();
    assert!(e.to_string().contains("compressed"), "{e}");
}

/// The files go without the token, and what is asked again when a way is refused: the JSON
/// files for a workspace without Arrow (remembered: the next statement starts there), the
/// answers themselves for one without links or whose storage refuses them.
#[test]
fn a_refused_way_goes_back_to_json() {
    let arrow = || way("ARROW_STREAM", "EXTERNAL_LINKS");
    let files = || way("JSON_ARRAY", "EXTERNAL_LINKS");
    let inline = || way("JSON_ARRAY", "INLINE");
    let refused = |wh: Warehouse, want: Vec<(String, String)>| {
        let server = FakeServer::start(with_table(transactions(), Warehouse { chunk_rows: 2, ..wh }));
        let c = connector(&server, Some(TOKEN), links());
        for _ in 0..2 {
            assert_eq!(load_m_with(TABLE, &options(&c)).unwrap().row_count(), 3);
        }
        assert_eq!(asked(&server), want);
        for r in server.requests().iter().filter(|r| r.path.starts_with("/ext/")) {
            assert!(!format!("{r:?}").contains(TOKEN), "{r:?}");
        }
    };
    let with = |arrow| Warehouse { arrow, ..warehouse() };
    refused(with(Some(to_arrow())), vec![arrow(), arrow()]);
    refused(with(None), vec![arrow(), files(), files()]);
    refused(
        Warehouse {
            no_links: true,
            ..with(Some(to_arrow()))
        },
        vec![arrow(), files(), inline(), inline()],
    );
    // the storage refuses every link; it may be for now only, so it is asked again
    refused(
        Warehouse {
            ended: HashMap::from([(0, usize::MAX), (1, usize::MAX)]),
            ..with(Some(to_arrow()))
        },
        vec![arrow(), inline(), arrow(), inline()],
    );
    // files this reader does not take: JSON files
    let lz4 = ToArrow(Arc::new(|_, _| {
        include_bytes!("../../testdata/lz4.arrow").to_vec()
    }));
    let one = FakeTable::new(&[("n", "LONG", "bigint")], vec![vec![json!("7")]]);
    let server = FakeServer::start(with_table(one, with(Some(lz4))));
    let c = connector(&server, Some(TOKEN), links());
    let t = load_m_with(TABLE, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(7)]);
    assert_eq!(asked(&server), [arrow(), files()]);
}

/// Nested values, intervals and types not known have the text of the JSON answer: asked for as
/// JSON, before any Arrow file is fetched.
#[test]
fn nested_values_are_the_text_of_the_json_answer() {
    let nested = FakeTable::new(
        &[
            ("id", "INT", "int"),
            ("a", "ARRAY", "array<int>"),
            ("s", "STRUCT", "struct<x:int>"),
            ("i", "INTERVAL", "interval day to second"),
            ("v", "VARIANT", "variant"),
        ],
        vec![vec![
            json!("1"),
            json!("[\"1\",\"2\"]"),
            json!("{\"x\":\"1\"}"),
            json!("1 02:03:04.000000000"),
            json!(null),
        ]],
    );
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        ..warehouse()
    };
    let server = FakeServer::start(with_table(nested, wh));
    let c = connector(&server, Some(TOKEN), links());
    let t = load_m_with(TABLE, &options(&c)).unwrap();
    assert_eq!(col(&t, "a"), [CellValue::Text("[\"1\",\"2\"]".into())]);
    assert_eq!(col(&t, "s"), [CellValue::Text("{\"x\":\"1\"}".into())]);
    assert_eq!(col(&t, "i"), [CellValue::Text("1 02:03:04.000000000".into())]);
    assert_eq!(asked(&server)[1], way("JSON_ARRAY", "EXTERNAL_LINKS"));
    let files = server
        .requests()
        .iter()
        .filter(|r| r.path.starts_with("/ext/"))
        .count();
    assert_eq!(files, 1);
}

/// A few rows are asked for inline first (no request to the storage), and as files when the
/// answer is over what the API gives inline.
#[test]
fn few_rows_come_in_the_answer() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        ..warehouse()
    };
    let server = FakeServer::start(with_table(transactions(), wh));
    let c = connector(&server, Some(TOKEN), links());
    let first = TABLE.replace(" in T", " in Table.FirstN(T, 2)");
    assert_eq!(load_m_with(&first, &options(&c)).unwrap().row_count(), 2);
    assert_eq!(asked(&server), [way("JSON_ARRAY", "INLINE")]);
    server.set(|w| w.inline_fails = true);
    assert_eq!(load_m_with(&first, &options(&c)).unwrap().row_count(), 2);
    assert_eq!(
        asked(&server)[1..],
        [way("JSON_ARRAY", "INLINE"), way("ARROW_STREAM", "EXTERNAL_LINKS")]
    );
}

/// Past what the workspace answers itself, and its files not allowed: the message says what to turn on. The
/// choice of a workspace comes before the connector's.
#[test]
fn a_result_too_large_for_the_answer_says_what_to_allow() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        inline_fails: true,
        ..warehouse()
    };
    let server = FakeServer::start(with_table(transactions(), wh));
    let c = connector(&server, Some(TOKEN), Settings::default());
    let e = load_m_with(TABLE, &options(&c)).unwrap_err().to_string();
    assert!(e.contains("external_links") && e.contains("cloud storage"), "{e}");
    assert!(!e.contains("disposition"), "{e}");
    let endpoint = |links: bool, settings: Settings| {
        let c = bicraft_databricks::DatabricksConnector::new(
            Arc::new(|| Ok(bicraft_databricks::Token::new(TOKEN).unwrap())),
            settings,
        );
        let c = c.with_host_links(Arc::new(move |h: &str| (h == HOST).then_some(links)));
        Arc::new(c.with_test_endpoint(HOST, &server.base).unwrap())
    };
    let allowed = endpoint(true, Settings::default());
    assert_eq!(load_m_with(TABLE, &options(&allowed)).unwrap().row_count(), 3);
    let refused = endpoint(false, links());
    assert!(load_m_with(TABLE, &options(&refused)).is_err());
}

fn numbers(n: usize) -> FakeTable {
    FakeTable::new(
        &[("n", "LONG", "bigint")],
        (0..n).map(|i| vec![json!(i.to_string())]).collect(),
    )
}

/// A link that has ended is asked again; the rows keep their order whichever file comes first;
/// files are fetched side by side.
#[test]
fn ended_links_are_asked_again_and_files_come_in_order() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        chunk_rows: 10,
        ended: HashMap::from([(0, 1), (3, 2)]),
        file_delay: Duration::from_millis(50),
        ..warehouse()
    };
    let server = FakeServer::start(with_table(numbers(200), wh));
    let c = connector(&server, Some(TOKEN), links());
    let t = load_m_with(TABLE, &options(&c)).unwrap();
    let want: Vec<CellValue> = (0..200).map(CellValue::Int).collect();
    assert_eq!(col(&t, "n"), want);
    assert_eq!(asked(&server).len(), 1);
    let links_of = |n: usize| {
        let end = format!("/result/chunks/{n}");
        server
            .requests()
            .iter()
            .filter(|r| r.path.ends_with(&end))
            .count()
    };
    assert_eq!((links_of(0), links_of(1), links_of(3)), (1, 1, 3));
    let most = server.most_files();
    assert!(
        (2..=links().parallel_files).contains(&most),
        "{most} files at once"
    );
    // JSON files: the same links asked again, the same rows, side by side too, and handed over file by file
    let server = FakeServer::start(with_table(
        numbers(200),
        Warehouse {
            arrow: None,
            chunk_rows: 10,
            ended: HashMap::from([(0, 1), (3, 2)]),
            file_delay: Duration::from_millis(50),
            ..warehouse()
        },
    ));
    let c = connector(&server, Some(TOKEN), links());
    let t = load_m_with(TABLE, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), want);
    let most = server.most_files();
    assert!(
        (2..=links().parallel_files).contains(&most),
        "{most} JSON files at once"
    );
}

/// Files that lose rows, and a link that ends for good once rows were handed over, are errors: no
/// row is missing, none comes twice. No message holds more of a link than its host.
#[test]
fn a_result_never_misses_rows_and_no_link_is_told() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        chunk_rows: 10,
        ..warehouse()
    };
    let server = FakeServer::start(with_table(numbers(60), wh));
    let c = connector(&server, Some(TOKEN), links());
    server.set(|w| w.short_files = true);
    let Err(Error::Connector(m)) = load_m_with(TABLE, &options(&c)) else {
        panic!("rows were lost");
    };
    assert!(m.contains("has 9 rows, not 10"), "{m}");
    server.set(|w| {
        w.short_files = false;
        w.ended = HashMap::from([(4, usize::MAX)]);
    });
    let Err(Error::Connector(m)) = load_m_with(TABLE, &options(&c)) else {
        panic!("a file is missing");
    };
    assert!(m.contains("127.0.0.1 answered HTTP 403"), "{m}");
    assert!(!m.contains("/ext/") && !m.contains("ignature"), "{m}");
    assert_eq!(asked(&server).len(), 2);
    // a storage that is not there: the rows come inline; when they cannot, both reasons are told
    server.set(|w| {
        w.ended.clear();
        w.storage = Some("http://127.0.0.1:1".into());
    });
    assert_eq!(load_m_with(TABLE, &options(&c)).unwrap().row_count(), 60);
    server.set(|w| w.inline_fails = true);
    let e = load_m_with(TABLE, &options(&c)).unwrap_err().to_string();
    assert!(
        e.contains("over the 25 MB") && e.contains("the storage 127.0.0.1"),
        "{e}"
    );
    assert!(!e.contains("/ext/") && !e.contains("ignature"), "{e}");
    for log in c.take_log() {
        assert!(!format!("{log:?}").contains("ignature"));
    }
}

/// The rows a query may have are counted over all the files.
#[test]
fn the_cap_on_rows_holds_over_the_files() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        chunk_rows: 10,
        ..warehouse()
    };
    let server = FakeServer::start(with_table(numbers(60), wh));
    let c = connector(&server, Some(TOKEN), links());
    let mut o = options(&c);
    o.limits.max_rows = 59;
    let r = load_m_with(TABLE, &o);
    assert!(
        matches!(&r, Err(Error::LimitExceeded(m)) if m.contains("59")),
        "{r:?}"
    );
}

/// One run against a real workspace: `BICRAFT_DATABRICKS_LIVE_DIR` names a folder with the files
/// `host`, `http_path`, `catalog` and `token` (one value each). It reads rows it makes
/// (`range(…)`) and writes nothing. Skipped (with a note) when unset.
#[test]
fn live_workspace_gives_the_same_rows_as_arrow_and_as_json() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_DATABRICKS_LIVE_DIR") else {
        eprintln!("note: BICRAFT_DATABRICKS_LIVE_DIR is unset; the live Databricks test is skipped");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|e| panic!("live folder: `{name}` cannot be read ({})", e.kind()))
    };
    let (host, path, catalog) = (read("host"), read("http_path"), read("catalog"));
    let load = |rows: u64, set: Settings| {
        let token = Token::new(&read("token")).expect("live folder: `token` is empty");
        let c = Arc::new(DatabricksConnector::new(Arc::new(move || Ok(token.clone())), set));
        let mut connectors = Connectors::new();
        connectors.push(c);
        let o = SourceOptions {
            connectors,
            ..SourceOptions::default()
        };
        let sql = format!(
            "SELECT id, CAST(id AS INT) AS i, CAST(id AS SMALLINT) AS s, CAST(id % 100 AS TINYINT) AS b, \
             id % 2 = 0 AS even, CAST(id / 7 AS DECIMAL(18,4)) AS m, CAST(id AS DECIMAL(38,10)) / 3 AS w, \
             CAST(id / 10 AS FLOAT) AS f, id / 3 AS d, date_add(DATE'1999-12-31', CAST(id % 20000 AS INT)) AS dt, \
             TIMESTAMP'2024-03-31 00:30:00' + make_interval(0, 0, 0, 0, 0, 0, id / 8) AS ts, \
             TIMESTAMP_NTZ'2024-03-31 00:30:00.123456' AS nt, CAST(concat('text ', id % 1000) AS BINARY) AS bin, \
             CASE WHEN id % 5 = 0 THEN NULL ELSE concat('é ', id % 1000) END AS t, NULL AS v, \
             array(id, NULL) AS a, named_struct('x', id, 'y', 'z') AS st, map('k', id) AS mp \
             FROM range({rows}) ORDER BY id"
        );
        let flat = sql.replace(
            ", array(id, NULL) AS a, named_struct('x', id, 'y', 'z') AS st, map('k', id) AS mp",
            "",
        );
        [sql, flat].map(|sql| {
            let m = format!(
                "Value.NativeQuery(DatabricksMultiCloud.Catalogs(\"{host}\", \"{path}\", null){{[Name = \"{catalog}\", Kind = \"Database\"]}}[Data], \"{sql}\")"
            );
            load_m_with(&m, &o).unwrap_or_else(|e| panic!("live Databricks query failed: {e}"))
        })
    };
    let files = Settings {
        external_links: true,
        ..Settings::default()
    };
    let (json, arrow) = (load(2_000, Settings::default()), load(2_000, files.clone()));
    assert_eq!(format!("{arrow:?}"), format!("{json:?}"));
    // several files, more than an answer holds
    let many = load(1_000_000, files);
    assert_eq!(many[1].row_count(), 1_000_000);
}

/// A statement that fails is told as it is, once: no other way is tried.
#[test]
fn sql_errors_are_not_asked_another_way() {
    let wh = Warehouse {
        arrow: Some(to_arrow()),
        answer: Some(SqlAnswer(Arc::new(|_, _| {
            Err("[DIVIDE_BY_ZERO] Division by zero.".into())
        }))),
        ..warehouse()
    };
    let server = FakeServer::start(wh);
    let c = connector(&server, Some(TOKEN), links());
    let r = load_m_with(TABLE, &options(&c));
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("DIVIDE_BY_ZERO")),
        "{r:?}"
    );
    assert_eq!(asked(&server).len(), 1);
}
