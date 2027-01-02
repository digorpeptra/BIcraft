//! The reader against files DuckDB wrote from the synthetic SQL in `fixtures/make.sql`: every
//! type, every compression the reader decodes, row groups, deletes, the catalog, and the
//! refusals by name.

use std::path::PathBuf;

use bicraft_duckdb::{ColumnValues, Database, Error, Type, Value};

/// A fixture, gunzipped (`gzip -9 -n` writes a 10-byte header and an 8-byte trailer).
fn bytes(name: &str) -> Vec<u8> {
    gunzip(&format!("{name}.duckdb.gz"))
}

fn gunzip(file: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(file);
    let gz = std::fs::read(p).unwrap();
    assert_eq!(&gz[..4], &[0x1f, 0x8b, 8, 0], "a plain gzip header");
    miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap()
}

fn open(name: &str) -> Database {
    Database::open(bytes(name)).unwrap()
}

/// Every row of `schema.table`, with the named columns.
fn read(db: &Database, schema: &str, table: &str, columns: &[&str]) -> Result<Vec<Vec<Value>>, Error> {
    let t = db.table(schema, table)?;
    let idx: Vec<usize> = columns
        .iter()
        .map(|c| t.columns.iter().position(|col| col.name == *c).unwrap())
        .collect();
    db.rows(t, &idx)?.collect()
}

fn column(db: &Database, table: &str, col: &str) -> Vec<Value> {
    read(db, "main", table, &[col])
        .unwrap()
        .into_iter()
        .map(|mut r| r.remove(0))
        .collect()
}

fn int(v: i64) -> Value {
    Value::Int(v)
}

fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

fn null_if(cond: bool, v: Value) -> Value {
    if cond { Value::Null } else { v }
}

#[test]
fn every_type_reads_with_its_extremes_and_nulls() {
    let db = open("types");
    let t = db.table("main", "types").unwrap();
    assert!(t.columns.iter().all(|c| c.unsupported.is_none()));
    assert_eq!(t.columns[16].ty, Type::Decimal { width: 38, scale: 10 });
    let all: Vec<usize> = (0..t.columns.len()).collect();
    let rows: Vec<Vec<Value>> = db.rows(t, &all).unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 3);
    let epoch_1900_us = -2_208_988_800_000_000i64;
    let leap_s = 1_709_210_096i64;
    assert_eq!(
        rows[0],
        vec![
            Value::Bool(true),
            int(-128),
            int(-32768),
            int(i64::from(i32::MIN)),
            int(i64::MIN),
            Value::Int128(i128::MIN),
            Value::UInt(0),
            Value::UInt(0),
            Value::UInt(0),
            Value::UInt(0),
            Value::UInt128(0),
            Value::Float(-1.5),
            Value::Double(-2.25),
            Value::Decimal {
                value: -9999,
                scale: 1
            },
            Value::Decimal {
                value: -999_999_999,
                scale: 2
            },
            Value::Decimal {
                value: -999_999_999_999_999_999,
                scale: 3
            },
            Value::Decimal {
                value: -12_345_678_901_234_567_890_123_456_780_123_456_789,
                scale: 10
            },
            text(""),
            Value::Blob(vec![0, 0xff]),
            Value::Date(-25_567),
            Value::Time(0),
            Value::Timestamp(epoch_1900_us),
            Value::TimestampTz(0),
            Value::Timestamp(epoch_1900_us),
            Value::Timestamp(epoch_1900_us + 1_000),
        ]
    );
    assert_eq!(
        rows[1],
        vec![
            Value::Bool(false),
            int(127),
            int(32767),
            int(i64::from(i32::MAX)),
            int(i64::MAX),
            Value::Int128(i128::MAX),
            Value::UInt(255),
            Value::UInt(65535),
            Value::UInt(u64::from(u32::MAX)),
            Value::UInt(u64::MAX),
            Value::UInt128(u128::MAX),
            Value::Float(3.5),
            Value::Double(1e300),
            Value::Decimal { value: 123, scale: 1 },
            Value::Decimal {
                value: 123_456,
                scale: 2
            },
            Value::Decimal {
                value: 123_456_789_123,
                scale: 3
            },
            Value::Decimal {
                value: 15_000_000_000,
                scale: 10
            },
            text("héllo, wörld"),
            Value::Blob(b"abc".to_vec()),
            Value::Date(19_782),
            Value::Time(86_399_999_999),
            Value::Timestamp(leap_s * 1_000_000 + 789_012),
            Value::TimestampTz(leap_s * 1_000_000 + 789_012),
            Value::Timestamp(leap_s * 1_000_000),
            Value::Timestamp(leap_s * 1_000_000 + 789_000),
        ]
    );
    assert!(rows[2].iter().all(|v| *v == Value::Null));
}

#[test]
fn constant_segments_repeat_their_statistics_value() {
    let db = open("constant");
    let rows = read(&db, "main", "c", &["n", "k", "t", "s"]).unwrap();
    assert_eq!(rows.len(), 5000);
    assert!(
        rows.iter()
            .all(|r| *r == vec![int(7), int(42), int(-3), Value::Null])
    );
}

#[test]
fn rle_segments_expand_their_runs() {
    let db = open("rle");
    let rows = read(&db, "main", "c", &["n", "k", "t"]).unwrap();
    let want: Vec<Vec<Value>> = (0..5000i64)
        .map(|i| {
            vec![
                int(i / 100),
                null_if(i % 1000 < 500, int(i / 250)),
                int((i / 7) % 5 - 2),
            ]
        })
        .collect();
    assert_eq!(rows, want);
}

#[test]
fn bitpacked_segments_decode_every_mode() {
    let db = open("bitpacking");
    let rows = read(&db, "main", "c", &["n", "k", "t", "d", "c", "u"]).unwrap();
    let want: Vec<Vec<Value>> = (0..5000i64)
        .map(|i| {
            vec![
                null_if(i % 10 == 9, int(i)),
                int((i * 7919) % 1000 - 500),
                int((i * 31) % 200 - 100),
                int(i * 3 + i % 5 - 1000),
                int(if i < 2048 { 5 } else { -9 }),
                Value::UInt(i as u64 * 1_000_003),
            ]
        })
        .collect();
    assert_eq!(rows, want);
}

#[test]
fn dictionary_segments_look_up_their_strings() {
    let db = open("dictionary");
    let words = ["red", "green", "blue", "", "ünïcode"];
    let want: Vec<Value> = (0..5000usize)
        .map(|i| null_if(i % 11 == 0, text(words[i % 5])))
        .collect();
    assert_eq!(column(&db, "c", "s"), want);
}

#[test]
fn fsst_segments_decode_their_symbols() {
    let db = open("fsst");
    let dirs = ["north", "south", "east", "west"];
    let want: Vec<Value> = (0..5000usize)
        .map(|i| {
            if i % 13 == 0 {
                Value::Null
            } else if i % 17 == 0 {
                text("")
            } else {
                text(&format!("customer-{i}-{}", dirs[i % 4]))
            }
        })
        .collect();
    assert_eq!(column(&db, "c", "s"), want);
}

#[test]
fn long_strings_follow_their_overflow_blocks() {
    let db = open("strings");
    let want: Vec<Value> = (0..10usize)
        .map(|i| match i {
            3 => text(&"long-".repeat(8000)),
            4 => Value::Null,
            6 => text(&"x".repeat(5000)),
            _ => text(&format!("row {i}")),
        })
        .collect();
    assert_eq!(column(&db, "c", "s"), want);
}

#[test]
fn row_groups_follow_each_other_and_deleted_rows_are_skipped() {
    let db = open("rowgroups");
    let rows = read(&db, "main", "big", &["m", "id"]).unwrap();
    let want: Vec<Vec<Value>> = (0..5000i64).map(|i| vec![int(i % 1000), int(i)]).collect();
    assert_eq!(rows, want);
    let kept: Vec<Value> = (0..5000i64)
        .filter(|i| i % 7 != 0 && !(2048..4096).contains(i))
        .map(int)
        .collect();
    assert_eq!(column(&db, "del", "id"), kept);
}

#[test]
fn the_catalog_lists_schemas_tables_columns_and_views() {
    let db = open("catalog");
    assert!(db.schemas().iter().any(|s| s == "main"));
    assert!(db.schemas().iter().any(|s| s == "sales"));
    let people = db.table("main", "PEOPLE").unwrap();
    let reasons: Vec<(&str, Option<&str>)> = people
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.unsupported.as_deref()))
        .collect();
    assert_eq!(reasons[0], ("id", None));
    assert_eq!(reasons[2], ("age", None));
    let why = reasons.iter().find(|(n, _)| *n == "twice").unwrap().1.unwrap();
    assert!(why.contains("twice") && why.contains("generated"), "{why}");
    assert!(
        reasons.iter().filter(|(_, why)| why.is_some()).count() == 1,
        "only the generated column is refused: {reasons:?}"
    );
    let place = |city: Value, zip: i64| Value::Struct(vec![("city".into(), city), ("zip".into(), int(zip))]);
    assert_eq!(
        read(
            &db,
            "main",
            "people",
            &["id", "name", "age", "feeling", "tags", "place", "span", "uid"]
        )
        .unwrap(),
        vec![
            vec![
                int(1),
                text("Ada"),
                int(36),
                text("happy"),
                Value::List(vec![text("a"), text("b")]),
                place(text("Lyon"), 69001),
                Value::Interval {
                    months: 0,
                    days: 3,
                    micros: 0
                },
                Value::Uuid(1),
            ],
            vec![
                int(2),
                text("Bob"),
                Value::Null,
                text("sad"),
                Value::List(vec![]),
                Value::Null,
                Value::Null,
                Value::Null,
            ],
            vec![
                int(3),
                text("Cy"),
                int(7),
                Value::Null,
                Value::Null,
                place(Value::Null, 1),
                Value::Interval {
                    months: 0,
                    days: 0,
                    micros: 3_600_000_000
                },
                Value::Null,
            ],
        ]
    );
    let Err(Error::Unsupported(why)) = read(&db, "main", "people", &["id", "twice"]) else {
        panic!("a generated column is refused");
    };
    assert!(why.contains("generated"), "{why}");
    assert_eq!(
        read(&db, "sales", "orders", &["amount"]).unwrap(),
        vec![
            vec![Value::Decimal { value: 999, scale: 2 }],
            vec![Value::Decimal {
                value: 10000,
                scale: 2
            }],
            vec![Value::Decimal { value: 50, scale: 2 }],
        ]
    );
    assert_eq!(column(&db, "measures", "x").len(), 3000);
    let view = |schema: &str, name: &str| {
        db.views()
            .iter()
            .find(|v| v.schema == schema && v.name == name)
            .unwrap()
    };
    assert_eq!(
        db.view_table(view("main", "all_people")).map(|t| t.name.as_str()),
        Some("people")
    );
    assert_eq!(
        db.view_table(view("sales", "all_orders"))
            .map(|t| t.name.as_str()),
        Some("orders")
    );
    assert!(db.view_table(view("main", "adults")).is_none());
    assert!(db.view_table(view("main", "totals")).is_none());
    assert_eq!(view("main", "adults").columns, ["id", "name"]);
}

fn list(items: impl IntoIterator<Item = Value>) -> Value {
    Value::List(items.into_iter().collect())
}

fn record(fields: &[(&str, Value)]) -> Value {
    Value::Struct(fields.iter().map(|(n, v)| (n.to_string(), v.clone())).collect())
}

/// Table kinds of nested.duckdb, row `n`, as make.sql computes it.
fn kinds_row(n: i64) -> Vec<Value> {
    let some = |null: bool, v: Value| null_if(null, v);
    let uuid = (0x4000u128 << 64) | (0x8000u128 << 48) | (n as u128 * 4097);
    vec![
        int(n),
        some(n % 7 == 0, text(["sad", "ok", "happy"][(n % 3) as usize])),
        text(&format!("v{}", n * 7 % 300)),
        some(
            n % 11 == 0,
            Value::Interval {
                months: (n % 5) as i32,
                days: (n % 40) as i32,
                micros: n * 1000 - 2_500_000,
            },
        ),
        some(n % 13 == 0, Value::Uuid(uuid)),
        some(
            n % 17 == 0,
            Value::TimestampNs(n * 86_400_000_000_123 - 1_000_000_000_000_000_000),
        ),
        some(
            n % 5 == 0,
            list((0..n % 4).map(|x| null_if(x == 2, int(n * 10 + x)))),
        ),
        some(n % 6 == 0, list((0..n % 3).map(|x| text(&format!("s{n}-{x}"))))),
        list((0..n % 3).map(|y| list((0..y).map(|x| int(x + y))))),
        match n % 9 {
            0 => Value::Null,
            1 => record(&[("a", Value::Null), ("b", Value::Null)]),
            _ => record(&[("a", int(n)), ("b", text(&format!("b{n}")))]),
        },
        list((0..n % 3).map(|x| {
            record(&[
                ("k", text(&format!("k{x}"))),
                ("v", list((0..x).map(|y| int(n + y)))),
            ])
        })),
        some(
            n % 8 == 0,
            Value::Map(
                (0..n % 3)
                    .map(|x| (text(&format!("m{x}")), null_if(x == 1, int(n * x))))
                    .collect(),
            ),
        ),
        some(
            n % 10 == 0,
            list([int(n), null_if(n % 4 == 0, int(n + 1)), int(n + 2)]),
        ),
        match n % 12 {
            0 => Value::Null,
            _ if n % 2 == 0 => int(n),
            _ => text(&format!("t{n}")),
        },
    ]
}

#[test]
fn nested_and_other_types_read_with_nulls_at_every_level() {
    let db = open("nested");
    let t = db.table("main", "kinds").unwrap();
    assert!(
        t.columns.iter().all(|c| c.unsupported.is_none()),
        "{:?}",
        t.columns
    );
    let names: Vec<String> = t.columns.iter().map(|c| c.ty.name()).collect();
    assert_eq!(names[6], "INTEGER[]");
    assert_eq!(names[10], "STRUCT(k VARCHAR, v INTEGER[])[]");
    assert_eq!(names[11], "MAP(VARCHAR, INTEGER)");
    assert_eq!(names[12], "INTEGER[3]");
    assert_eq!(names[13], "UNION(i INTEGER, t VARCHAR)");
    let all: Vec<usize> = (0..t.columns.len()).collect();
    let rows: Vec<Vec<Value>> = db.rows(t, &all).unwrap().map(Result::unwrap).collect();
    assert_eq!(rows.len(), 2300);
    for (n, row) in rows.iter().enumerate() {
        assert_eq!(*row, kinds_row(n as i64), "row {n}");
    }

    let t = db.table("main", "edge").unwrap();
    assert!(
        t.columns.iter().all(|c| c.unsupported.is_none()),
        "{:?}",
        t.columns
    );
    let rows: Vec<Vec<Value>> = db
        .rows(t, &[0, 1, 2, 3, 4, 5, 6, 7])
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        rows,
        vec![
            vec![
                int(1),
                Value::Uuid(u128::MAX),
                Value::TimestampNs(i64::MAX),
                Value::Interval {
                    months: -12,
                    days: -2,
                    micros: 0
                },
                list([Value::Null, text(""), text("x")]),
                record(&[
                    ("x", list([int(1), Value::Null])),
                    ("y", record(&[("z", text("deep"))])),
                ]),
                list([text("p"), Value::Null]),
                list([Value::Bit("101".into())]),
            ],
            vec![
                int(2),
                Value::Uuid(0),
                Value::TimestampNs(-i64::MAX),
                Value::Interval {
                    months: 0,
                    days: 0,
                    micros: 1
                },
                list([]),
                record(&[("x", Value::Null), ("y", Value::Null)]),
                Value::Null,
                Value::Null,
            ],
            vec![
                int(3),
                Value::Null,
                Value::TimestampNs(-1),
                Value::Null,
                Value::Null,
                Value::Null,
                list([Value::Null, Value::Null]),
                list([]),
            ],
        ]
    );
}

/// A value's bit pattern (`None` for NULL), so that floats compare bit for bit.
fn bits(v: &Value) -> Option<u64> {
    match v {
        Value::Null => None,
        Value::Double(x) => Some(x.to_bits()),
        Value::Float(x) => Some(u64::from(x.to_bits())),
        other => panic!("not a float: {other:?}"),
    }
}

/// Checks a FLOAT or DOUBLE column of `table` against `expected(row)`, bit for bit (any NaN
/// matches a NaN); returns how many rows were NULL.
fn same_floats(db: &Database, table: &str, col: &str, expected: impl Fn(i64) -> Option<u64>) -> usize {
    let rows = read(db, "main", table, &["n", col]).unwrap();
    assert_eq!(
        rows.len(),
        5000,
        "{table}.{col}: several vectors, the last one partly filled"
    );
    let mut nulls = 0;
    for row in &rows {
        let Value::Int(n) = row[0] else { panic!("n") };
        let want = expected(n);
        nulls += usize::from(want.is_none());
        let nan = match row[1] {
            Value::Double(x) => x.is_nan() && want.is_some_and(|w| f64::from_bits(w).is_nan()),
            Value::Float(x) => x.is_nan() && want.is_some_and(|w| f32::from_bits(w as u32).is_nan()),
            _ => false,
        };
        assert!(
            nan || bits(&row[1]) == want,
            "{table}.{col} at row {n}: {:?}",
            row[1]
        );
    }
    nulls
}

#[test]
fn alp_doubles_and_floats_read_bit_for_bit_with_their_nulls_and_exceptions() {
    let db = open("alp");
    // make.sql, table a: two-decimal values, NULLs, and exceptions (thirds, ±inf, -0.0)
    let x = |r: i64| -> Option<u64> {
        let v = if r % 13 == 0 {
            return None;
        } else if r % 401 == 7 {
            r as f64 / 3.0
        } else if r == 100 {
            f64::INFINITY
        } else if r == 101 {
            -0.0
        } else if r == 102 {
            f64::NAN
        } else {
            ((r * 7919) % 100_000) as f64 / 100.0 - 250.0
        };
        Some(v.to_bits())
    };
    assert_eq!(same_floats(&db, "a", "x", x), 385);
    let f = |r: i64| -> Option<u64> {
        let v = if r % 17 == 0 {
            return None;
        } else if r % 509 == 3 {
            (r as f64 / 7.0) as f32
        } else {
            (((r * 104_729) % 10_000) as f64 / 100.0) as f32
        };
        Some(u64::from(v.to_bits()))
    };
    assert_eq!(same_floats(&db, "a", "f", f), 295);
}

#[test]
fn alprd_doubles_and_floats_read_bit_for_bit_with_their_nulls_and_exceptions() {
    let db = open("alp");
    // make.sql, table rd: values ALP cannot make integers, and rare ones of other magnitudes
    // whose left parts are exceptions
    let x = |r: i64| -> Option<u64> {
        let v = if r % 11 == 0 {
            return None;
        } else if r % 97 == 5 {
            (r + 1) as f64 / 7.0 * (1i64 << (r % 60)) as f64
        } else {
            1000.0 + r as f64 / 7.0
        };
        Some(v.to_bits())
    };
    assert_eq!(same_floats(&db, "rd", "x", x), 455);
    let f = |r: i64| -> Option<u64> {
        let v = if r % 19 == 0 {
            return None;
        } else if r % 89 == 1 {
            ((r + 1) as f64 / 3.0 * (1i64 << (r % 50)) as f64) as f32
        } else {
            (10.0 + r as f64 / 7.0) as f32
        };
        Some(u64::from(v.to_bits()))
    };
    assert_eq!(same_floats(&db, "rd", "f", f), 264);
}

/// make.sql, chimp.duckdb: the DOUBLE columns x and z and the FLOAT column y of tables c and p.
fn xor_floats(db: &Database, table: &str) {
    let x = |r: i64| -> Option<u64> {
        let v = if r % 13 == 0 {
            return None;
        } else if r % 5 == 0 {
            42.5
        } else if r % 7 == 0 {
            (r % 50) as f64
        } else if r == 101 {
            f64::INFINITY
        } else if r == 102 {
            -0.0
        } else if r == 103 {
            f64::NAN
        } else {
            r as f64 / 7.0
        };
        Some(v.to_bits())
    };
    assert_eq!(same_floats(db, table, "x", x), 385);
    let y = |r: i64| -> Option<u64> {
        let v = if r % 17 == 0 {
            return None;
        } else if r % 3 == 0 {
            1.25
        } else {
            (r as f64 / 3.0) as f32
        };
        Some(u64::from(v.to_bits()))
    };
    assert_eq!(same_floats(db, table, "y", y), 295);
    // full mantissas whose exponents vary: groups with an even count of leading-zero blocks
    let z = |r: i64| Some((((r * 2_654_435_761) % 1_000_003) as f64 / 1_000_003.0).to_bits());
    assert_eq!(same_floats(db, table, "z", z), 0);
}

#[test]
fn chimp_doubles_and_floats_read_bit_for_bit_across_groups() {
    xor_floats(&open("chimp"), "c");
}

#[test]
fn patas_doubles_and_floats_read_bit_for_bit_across_groups() {
    xor_floats(&open("chimp"), "p");
}

#[test]
fn bitpacked_128_bit_values_decode_every_mode() {
    let db = open("bitpacking128");
    let rows = read(&db, "main", "h", &["n", "h", "u"]).unwrap();
    assert_eq!(rows.len(), 8192);
    for row in rows {
        let Value::Int(n) = row[0] else { panic!("n") };
        let h: i128 = match n / 2048 {
            0 => 1 << 100,
            1 => (1i128 << 100) + i128::from(n) * 12_345_678_901_234_567_890,
            2 => -(1i128 << 90) + i128::from((n * 2_654_435_761) % 1_000_003) * (1i128 << 60),
            _ => i128::from(n) * (1i128 << 70) + i128::from(n % 3),
        };
        let u = if n % 11 == 0 {
            Value::Null
        } else {
            Value::UInt128((1u128 << 127) + (n as u128) * (n as u128))
        };
        assert_eq!(row[1..], [Value::Int128(h), u], "row {n}");
    }
}

#[test]
fn alp_rows_deleted_after_a_checkpoint_are_skipped() {
    let db = open("alp");
    let rows = read(&db, "main", "del", &["n", "x"]).unwrap();
    let kept: Vec<i64> = (0..5000)
        .filter(|n| n % 5 != 0 && !(1024..2048).contains(n))
        .collect();
    assert_eq!(rows.len(), kept.len());
    for (row, n) in rows.iter().zip(kept) {
        assert_eq!(row[0], int(n));
        assert_eq!(bits(&row[1]), Some((n as f64 * 0.25).to_bits()));
    }
}

/// DuckDB's checksum (docs/formats/duckdb.md, *File layout*).
fn checksum(data: &[u8]) -> u64 {
    data.as_chunks::<8>().0.iter().fold(5381u64, |h, w| {
        h ^ u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9)
    })
}

#[test]
fn a_compression_still_refused_is_named_and_other_columns_still_read() {
    // No DuckDB release writes PFOR_DELTA (id 5): turn the ALP data pointers (field 103,
    // compression 10) of the fixture into PFOR_DELTA ones
    let mut b = bytes("alp");
    let block = 256 << 10;
    let mut patched = 0;
    for at in 3 * 4096..b.len() - 2 {
        if b[at..at + 3] == [103, 0, 10] {
            b[at + 2] = 5;
            patched += 1;
        }
    }
    assert!(patched >= 3, "the fixture's ALP pointers");
    for start in (3 * 4096..b.len()).step_by(block) {
        let sum = checksum(&b[start + 8..start + block]);
        b[start..start + 8].copy_from_slice(&sum.to_le_bytes());
    }
    let db = Database::open(b).unwrap();
    let Err(Error::Unsupported(why)) = read(&db, "main", "a", &["x"]) else {
        panic!("PFOR_DELTA is refused");
    };
    assert!(why.contains("PFOR_DELTA") && why.contains('x'), "{why}");
    assert_eq!(column(&db, "a", "n").len(), 5000);
}

#[test]
fn newer_storage_versions_read_with_dict_fsst_strings_schemas_and_views() {
    // make.sql, make-v2.0.1.sql: the same tables written in storage versions 65 to 69; from 66 on, every string
    // column is DictFSST in one of its three modes, NULLs recorded by the strings themselves
    let want: Vec<Vec<Value>> = (0..3000i64)
        .map(|r| {
            vec![
                int(r),
                null_if(r % 9 == 0, text(["red", "green", "blue"][(r % 3) as usize])),
                null_if(
                    r % 4 == 0,
                    text(&format!("customer {} of the northern sales region", r % 700)),
                ),
                text(&format!("order {r} placed on day {}", r % 365)),
                match r % 5 {
                    0 => Value::Null,
                    1 => text(""),
                    _ => text(&format!("e{}", r % 7)),
                },
                Value::Double(r as f64 * 0.5),
            ]
        })
        .collect();
    for (version, serialization) in [(65, 4), (66, 5), (67, 6), (68, 7), (69, 69)] {
        let name = format!("storage{version}");
        let db = open(&name);
        assert_eq!(
            (db.header().version, db.header().serialization),
            (version, serialization),
            "{name}"
        );
        let rows = read(&db, "main", "t", &["n", "colour", "customer", "label", "e", "x"]).unwrap();
        assert_eq!(rows, want, "{name}");
        let orders: Vec<Vec<Value>> = (0..10)
            .map(|i| vec![int(i), text(&format!("item {i}"))])
            .collect();
        assert_eq!(
            read(&db, "sales", "orders", &["id", "item"]).unwrap(),
            orders,
            "{name}"
        );
        let v = db.views().iter().find(|v| v.name == "v").unwrap();
        assert_eq!(db.view_table(v).map(|t| t.name.as_str()), Some("t"), "{name}");
        let big = db.views().iter().find(|v| v.name == "big").unwrap();
        assert_eq!(
            (big.schema.as_str(), big.reads.is_none()),
            ("sales", true),
            "{name}"
        );
    }
    // the smallest file of version 65
    assert_eq!(column(&open("newer"), "t", "a"), vec![int(1)]);
}

#[test]
fn roaring_null_masks_and_booleans_read_in_every_container_kind() {
    let db = open("roaring");
    let cols = [
        "n",
        "few_nulls",
        "some_nulls",
        "few_values",
        "some_values",
        "many_runs",
        "few_runs",
        "scattered",
        "rare",
        "mixed",
        "striped",
    ];
    let rows = read(&db, "main", "r", &cols).unwrap();
    let hashed = |r: i64| (r * 2_654_435_761) % 1_000_003;
    let want: Vec<Vec<Value>> = (0..5000i64)
        .map(|r| {
            vec![
                int(r),
                null_if(r % 300 == 0, int(r)),
                null_if(r % 97 == 0, int(r)),
                null_if(r % 300 != 1, int(r)),
                null_if(r % 97 != 1, int(r)),
                null_if((r / 100) % 2 == 0, int(r)),
                null_if((r / 700) % 2 == 1, int(r)),
                null_if(hashed(r) % 2 == 0, int(r)),
                Value::Bool(r % 300 == 0),
                Value::Bool(hashed(r) % 3 == 0),
                Value::Bool((r / 100) % 2 == 0),
            ]
        })
        .collect();
    for (r, (got, want)) in rows.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "row {r}");
    }
    assert_eq!(rows.len(), want.len());
}

/// The letters `make.sql`'s `letters(b, n)` macro writes.
fn letters(b: i64, n: i64) -> String {
    (0..n)
        .map(|k| {
            let y = (b + k) % 1_000_003;
            let v = ((y * y % 1_000_003 * 7919 + y * 104_729) % 1_000_003) % 26;
            char::from(b'a' + v as u8)
        })
        .collect()
}

#[test]
fn zstd_strings_read_across_vectors_and_blocks() {
    let db = open("zstd");
    let rows = read(&db, "main", "z", &["n", "h", "s", "big"]).unwrap();
    let want: Vec<Vec<Value>> = (0..5000i64)
        .map(|r| {
            let h = if r % 97 == 5 {
                Value::Null
            } else if r % 89 == 7 {
                text("")
            } else {
                Value::Text(letters(r * 1000, 24 + r % 17))
            };
            vec![
                int(r),
                h,
                null_if(r % 13 == 0, Value::Text(format!("row {}", r % 50))),
                null_if(
                    ![1, 2, 4100].contains(&r),
                    Value::Text(letters(r * 100_000, 60_000)),
                ),
            ]
        })
        .collect();
    for (r, (got, want)) in rows.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "row {r}");
    }
    assert_eq!(rows.len(), want.len());
    // two small segments in one block, the second at an offset past its start
    let small: Vec<Vec<Value>> = (0..10)
        .map(|r| {
            vec![
                Value::Text(format!("first {r}")),
                Value::Text(format!("second {r}")),
            ]
        })
        .collect();
    assert_eq!(read(&db, "main", "small", &["a", "b"]).unwrap(), small);
}

/// The `wal` fixture with its `.wal` replayed.
fn replayed() -> Database {
    let mut db = open("wal");
    db.replay_wal(&gunzip("wal.duckdb.wal.gz")).unwrap();
    db
}

#[test]
fn a_wal_replays_inserts_deletes_updates_and_catalog_changes() {
    let db = replayed();
    // inserted rows, rows deleted in the file and among the inserted ones, rows updated in both
    let rows = read(&db, "main", "t", &["id", "name", "x"]).unwrap();
    let want: Vec<Vec<Value>> = (0..3010i64)
        .filter(|id| id % 100 != 7 && *id != 3009)
        .map(|id| {
            let name = if id == 3001 {
                Value::Null
            } else if id % 250 == 3 {
                text(&format!("updated {id}"))
            } else if id >= 3000 {
                text(&format!("new {}", id - 3000))
            } else {
                text(&format!("name {id}"))
            };
            let x = match id {
                3005 => Value::Decimal { value: -10, scale: 1 },
                5 => Value::Null,
                _ if id >= 3000 => Value::Null,
                _ => Value::Decimal {
                    value: i128::from(id) * 5,
                    scale: 1,
                },
            };
            vec![int(id), name, x]
        })
        .collect();
    for (r, (got, want)) in rows.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "row {r}");
    }
    assert_eq!(rows.len(), want.len());
    // a large insert DuckDB wrote to the file as row groups the log names
    let bulk = read(&db, "main", "bulk", &["b", "label"]).unwrap();
    let want: Vec<Vec<Value>> = (0..5000i64)
        .map(|b| vec![int(b), Value::Text(format!("bulk {}", b % 7))])
        .collect();
    assert_eq!(bulk, want);
    // a schema and a table created, with every kind of value the log writes
    let t = db.table("s", "n").unwrap();
    let all: Vec<usize> = (0..t.columns.len()).collect();
    let n: Vec<Vec<Value>> = db.rows(t, &all).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(n.len(), 3);
    assert_eq!(
        n[0],
        vec![
            int(1),
            Value::List(vec![text("a"), text("b")]),
            Value::Struct(vec![("a".into(), int(1)), ("b".into(), text("x"))]),
            Value::Date(19782),
            Value::Uuid(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff),
            Value::Map(vec![(text("k"), int(1))]),
            text("hi"),
            Value::Int128(i128::MAX),
            Value::Interval {
                months: 1,
                days: 2,
                micros: 3_000_000
            },
            Value::List(vec![int(1), int(2)]),
        ]
    );
    assert_eq!(
        n[1],
        vec![
            int(2),
            Value::List(vec![]),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Map(vec![]),
            text("lo"),
            Value::Int128(-1),
            Value::Null,
            Value::Null,
        ]
    );
    assert_eq!(
        n[2],
        vec![
            int(3),
            Value::Null,
            Value::Struct(vec![("a".into(), Value::Null), ("b".into(), Value::Null)]),
            Value::Date(0),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Interval {
                months: 0,
                days: 0,
                micros: 0
            },
            Value::List(vec![Value::Null, int(4)]),
        ]
    );
    // a table and a view dropped, a view created
    assert!(db.table("main", "gone").is_err());
    let views: Vec<&str> = db.views().iter().map(|v| v.name.as_str()).collect();
    assert_eq!(views, ["v"]);
    assert!(db.schemas().iter().any(|s| s == "s"));
    // without the log, the file alone
    let file = open("wal");
    assert_eq!(read(&file, "main", "t", &["id"]).unwrap().len(), 3000);
    assert!(file.table("main", "gone").is_ok());
}

/// A framed `.wal` CHECKPOINT entry naming the catalog at `meta` (24 bytes, so that the block
/// checksum covers it: the pointer as a 10-byte varint, an explicit offset 0).
fn checkpoint_entry(meta: u64) -> Vec<u8> {
    let mut body = vec![100, 0, 99, 101, 0, 100, 0];
    for i in 0..10 {
        let group = ((meta >> (7 * i)) & 0x7f) as u8;
        body.push(if i < 9 { group | 0x80 } else { group });
    }
    body.extend_from_slice(&[101, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    assert_eq!(body.len(), 24);
    let mut entry = (body.len() as u64).to_le_bytes().to_vec();
    entry.extend_from_slice(&checksum(&body).to_le_bytes());
    entry.extend_from_slice(&body);
    entry
}

#[test]
fn a_wal_applies_only_what_it_committed_and_refuses_what_it_does_not_replay() {
    let wal = gunzip("wal.duckdb.wal.gz");
    let count = |db: &Database| read(db, "main", "t", &["id"]).unwrap().len();
    let full = count(&replayed());
    assert_ne!(full, 3000, "the log adds and deletes rows");
    // the last transaction (the bulk table) without its WAL_FLUSH, or cut inside an entry, never
    // committed: the rest is replayed
    for cut in [wal.len() - 21, wal.len() - 30] {
        let mut db = open("wal");
        db.replay_wal(&wal[..cut]).unwrap();
        assert!(db.table("main", "bulk").is_err(), "cut at {cut}");
        assert_eq!(count(&db), full);
    }
    // a damaged entry is refused
    let mut bad = wal.clone();
    let at = bad.len() - 40;
    bad[at] ^= 1;
    assert!(matches!(open("wal").replay_wal(&bad), Err(Error::Corrupt(_))));
    // a log for another file, or for another checkpoint of this one, is refused
    // the version entry ends with checkpoint 1 (field 103), before the first entry's size
    let iteration = wal.windows(5).position(|w| w == [103, 0, 1, 0xff, 0xff]).unwrap() + 2;
    assert!(iteration < 48);
    let mut other = wal.clone();
    other[9] ^= 1;
    let Err(Error::Corrupt(why)) = open("wal").replay_wal(&other) else {
        panic!("another file's log is refused");
    };
    assert!(why.contains("another database"), "{why}");
    let mut later = wal.clone();
    later[iteration] = 5;
    let Err(Error::Corrupt(why)) = open("wal").replay_wal(&later) else {
        panic!("another checkpoint's log is refused");
    };
    assert!(why.contains("checkpoint 5"), "{why}");
    // the largest checkpoint count: no overflow when it is compared with the file's
    let mut last = wal.clone();
    last.splice(iteration..=iteration, [0xff; 9].into_iter().chain([1]));
    let Err(Error::Corrupt(why)) = open("wal").replay_wal(&last) else {
        panic!("another checkpoint's log is refused");
    };
    assert!(why.contains(&u64::MAX.to_string()), "{why}");
    // a checkpoint marker naming the file's catalog: the checkpoint finished, its changes are in
    // the file; naming another catalog, it did not, and the log is replayed
    let meta = open("wal").header().meta_block;
    let mut db = open("wal");
    db.replay_wal(&[wal.clone(), checkpoint_entry(meta)].concat())
        .unwrap();
    assert_eq!(count(&db), 3000);
    let mut db = open("wal");
    db.replay_wal(&[wal.clone(), checkpoint_entry(meta + 1)].concat())
        .unwrap();
    assert_eq!(count(&db), full);
    // DuckDB writes a flush after the marker (the fixtures cpheader and cptruncate end so);
    // anything else after it is an error
    let flush = wal[wal.len() - 21..].to_vec();
    let mut db = open("wal");
    db.replay_wal(&[wal.clone(), checkpoint_entry(meta + 1), flush.clone()].concat())
        .unwrap();
    assert_eq!(count(&db), full);
    let early = [wal.clone(), checkpoint_entry(meta + 1), flush.clone(), flush].concat();
    assert!(matches!(open("wal").replay_wal(&early), Err(Error::Corrupt(_))));
    // an encrypted log, and an entry kind BIcraft does not replay, are refused by name
    let mut encrypted = wal.clone();
    assert_eq!(&wal[3..6], &[101, 0, 2]);
    encrypted[5] = 3;
    let Err(Error::Unsupported(why)) = open("wal").replay_wal(&encrypted) else {
        panic!("an encrypted log is refused");
    };
    assert!(why.contains("encrypted"), "{why}");
    // ALTER statements BIcraft does not replay: a type change through a USING expression, one
    // BIcraft does not convert, a field added to a STRUCT column
    for (name, what) in [
        ("walusing", "USING"),
        ("walcast", "from VARCHAR to INTEGER"),
        ("walfield", "ADD FIELD"),
    ] {
        let Err(Error::Unsupported(why)) = open(name).replay_wal(&gunzip(&format!("{name}.duckdb.wal.gz")))
        else {
            panic!("{what} is refused");
        };
        assert!(why.contains("ALTER_INFO") && why.contains(what), "{why}");
    }
}

/// The bodies of a log's entries, after its version entry.
fn wal_bodies(wal: &[u8]) -> Vec<Vec<u8>> {
    let mut at = wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut out = Vec::new();
    while at + 16 <= wal.len() {
        let size = u64::from_le_bytes(wal[at..at + 8].try_into().unwrap()) as usize;
        out.push(wal[at + 16..at + 16 + size].to_vec());
        at += 16 + size;
    }
    out
}

#[test]
fn a_wal_replays_alter_table_on_the_catalog_and_the_rows() {
    // walschema: table p of 3,000 rows in the file, then in the log rows added and updated,
    // three columns added (a default, none, a default changed in type later), types changed
    // (INTEGER to BIGINT, BOOLEAN to VARCHAR, DECIMAL(9,2) to DECIMAL(18,4), BIGINT to
    // VARCHAR), a column dropped, one renamed and updated, the table renamed, defaults, NOT
    // NULL and a comment set and dropped, a view renamed, a row deleted; the values are those
    // DuckDB's shell printed (make.sql)
    let mut db = open("walschema");
    db.replay_wal(&gunzip("walschema.duckdb.wal.gz")).unwrap();
    assert!(db.table("main", "p").is_err());
    let q = db.table("main", "q").unwrap();
    let names: Vec<&str> = q.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["i", "d", "b", "kind", "n", "big"]);
    let types: Vec<&Type> = q.columns.iter().map(|c| &c.ty).collect();
    assert_eq!(
        types,
        [
            &Type::BigInt,
            &Type::Decimal { width: 18, scale: 4 },
            &Type::Varchar,
            &Type::Varchar,
            &Type::BigInt,
            &Type::Varchar
        ]
    );
    assert_eq!(
        db.views().iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
        ["vw"]
    );
    let rows = read(&db, "main", "q", &names).unwrap();
    let want: Vec<Vec<Value>> = (0..3007i64)
        .filter(|&i| i != 3001)
        .map(|i| {
            let dec = |v: i128| Value::Decimal { value: v, scale: 4 };
            let d = match i {
                7 => dec(-10_000),
                3005 => dec(15_000),
                3006 => dec(22_500),
                _ if i >= 3000 => dec(i128::from(i - 3000) * 10_000),
                _ => dec(i128::from(i) * 2_500),
            };
            let b = match i {
                3005 => true,
                3006 => false,
                _ if i >= 3000 => (i - 3000) % 2 == 0,
                _ => i % 3 == 0,
            };
            let kind = match i {
                2 => "k2",
                3005 => "kx",
                3006 => "k3",
                _ => "kk",
            };
            let n = if i == 3005 { int(9) } else { Value::Null };
            let big = match i {
                3005 => "8",
                3006 => "b",
                _ => "7",
            };
            vec![int(i), d, text(&b.to_string()), text(kind), n, text(big)]
        })
        .collect();
    assert_eq!(rows.len(), want.len());
    for (got, want) in rows.iter().zip(&want) {
        assert_eq!(got, want);
    }
    // walalter: a column added without a default holds NULL in the file's rows
    let mut db = open("walalter");
    db.replay_wal(&gunzip("walalter.duckdb.wal.gz")).unwrap();
    assert_eq!(
        read(&db, "main", "a", &["i", "j"]).unwrap(),
        (0..3).map(|i| vec![int(i), Value::Null]).collect::<Vec<_>>()
    );
}

#[test]
fn a_wal_refused_after_some_of_its_transactions_changes_nothing() {
    // the fixture's log, then a transaction with an ALTER entry BIcraft does not replay (the
    // STRUCT field walfield's log adds): the log is refused when that entry is reached, and the
    // transactions before it are not kept
    let mut wal = gunzip("wal.duckdb.wal.gz");
    for body in wal_bodies(&gunzip("walfield.duckdb.wal.gz")) {
        wal.extend(wal_entry(&body));
    }
    let mut db = open("wal");
    let Err(Error::Unsupported(why)) = db.replay_wal(&wal) else {
        panic!("ALTER is refused");
    };
    assert!(why.contains("ALTER_INFO"), "{why}");
    assert_eq!(column(&db, "t", "id").len(), 3000);
    assert!(db.table("main", "gone").is_ok());
    assert!(db.table("main", "bulk").is_err());
    assert_eq!(db.views().len(), 1);
}

/// DuckDB's checksum of a `.wal` entry: the block checksum, then a hash of the 1 to 7 bytes
/// past the last 64-bit word (docs/formats/duckdb.md, *Write-ahead log*).
fn wal_checksum(data: &[u8]) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let rest = data.as_chunks::<8>().1;
    let mut sum = checksum(data);
    if !rest.is_empty() {
        let mut h = 0xe17a_1465u64 ^ (rest.len() as u64).wrapping_mul(M);
        for (i, &b) in rest.iter().enumerate() {
            h ^= u64::from(b) << (8 * i);
        }
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        sum ^= h;
    }
    sum
}

/// An entry framed as DuckDB writes it: its size, its checksum, its bytes.
fn wal_entry(body: &[u8]) -> Vec<u8> {
    let mut entry = (body.len() as u64).to_le_bytes().to_vec();
    entry.extend_from_slice(&wal_checksum(body).to_le_bytes());
    entry.extend_from_slice(body);
    entry
}

#[test]
fn a_wal_reads_constant_sequence_and_dictionary_vectors() {
    // DuckDB's log may hold these compressed vectors (`Vector::Serialize`), though the v1.5.6
    // shell wrote only flat ones for the fixtures: inserts into walalter's table a (one INTEGER
    // column, rows 0 to 2), after the version entry DuckDB wrote for that file
    let alter = gunzip("walalter.duckdb.wal.gz");
    let head = alter.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut wal = alter[..head].to_vec();
    // USE_TABLE main.a
    wal.extend(wal_entry(b"\x64\x00\x19\x65\x00\x04main\x66\x00\x01a\xff\xff"));
    // an insert of one chunk {100 rows, 101 types [INTEGER], 102 [the vector]}
    let insert = |rows: u8, vector: &[u8]| {
        let mut body = vec![0x64, 0, 0x1a, 0x65, 0, 0x64, 0, rows];
        body.extend_from_slice(b"\x65\x00\x01\x64\x00\x0d\xff\xff\x66\x00\x01");
        body.extend_from_slice(vector);
        body.extend_from_slice(b"\xff\xff\xff\xff\xff\xff");
        wal_entry(&body)
    };
    // a constant: 7 three times (kind 2, then a flat vector of one value without a NULL mask)
    wal.extend(insert(3, b"\x5a\x00\x02\x64\x00\x00\x66\x00\x04\x07\x00\x00\x00"));
    // a sequence: 10, 13, 16 (kind 4, 91 start, 92 increment)
    wal.extend(insert(3, b"\x5a\x00\x04\x5b\x00\x0a\x5c\x00\x03"));
    // a dictionary: selection 1, 0, 1, 1 into [5, NULL] (kind 3, 91 selection, 92 size, then
    // the flat dictionary with its NULL mask)
    wal.extend(insert(
        4,
        b"\x5a\x00\x03\x5b\x00\x10\x01\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x01\x00\x00\x00\
          \x5c\x00\x02\x64\x00\x01\x65\x00\x08\xfd\xff\xff\xff\xff\xff\xff\xff\
          \x66\x00\x08\x05\x00\x00\x00\x00\x00\x00\x80",
    ));
    wal.extend(wal_entry(b"\x64\x00\x64\xff\xff"));
    let mut db = open("walalter");
    db.replay_wal(&wal).unwrap();
    let null = Value::Null;
    assert_eq!(
        column(&db, "a", "i"),
        vec![
            int(0),
            int(1),
            int(2),
            int(7),
            int(7),
            int(7),
            int(10),
            int(13),
            int(16),
            null.clone(),
            int(5),
            null.clone(),
            null
        ]
    );
}

/// The file with `version` at the main header's byte `12` or, for DuckDB 2.0's files, in both
/// database headers, their checksums made right.
fn with_version(mut b: Vec<u8>, at: &[usize], version: u64) -> Vec<u8> {
    for &at in at {
        b[at..at + 8].copy_from_slice(&version.to_le_bytes());
        let header = at / 4096 * 4096;
        let sum = checksum(&b[header + 8..header + 4096]);
        b[header..header + 8].copy_from_slice(&sum.to_le_bytes());
    }
    b
}

#[test]
fn a_storage_version_past_69_is_refused_by_name() {
    // the main header's own version, then the one DuckDB 2.0 moved to the database headers
    let in_database_headers = [4096 + 56, 8192 + 56];
    for b in [
        with_version(bytes("newer"), &[12], 70),
        with_version(bytes("storage69"), &in_database_headers, 70),
    ] {
        let Err(Error::Unsupported(why)) = Database::open(b) else {
            panic!("storage version 70 is refused");
        };
        assert!(why.contains("storage version 70"), "{why}");
    }
    let old = with_version(bytes("storage69"), &in_database_headers, 7);
    assert!(matches!(Database::open(old), Err(Error::Corrupt(_))));
}

fn interval(months: i32, days: i32, micros: i64) -> Value {
    Value::Interval { months, days, micros }
}

/// v2.duckdb's table k, row `n` computed from `r`.
fn k_row(n: i64, r: i64) -> Vec<Value> {
    vec![
        int(n),
        interval(14, 3, 4_000_000),
        null_if(r % 7 == 0, interval((r % 5) as i32, (r % 3) as i32, 0)),
        Value::TimestampTzNs(r * 1_000_000_007),
        null_if(
            r % 3 == 0,
            record(&[
                ("a", int(r % 4)),
                ("b", list([text(&format!("x{r}")), Value::Null])),
            ]),
        ),
    ]
}

#[test]
fn storage_version_69_reads_its_intervals_schemas_and_kept_row_ids() {
    let db = open("v2");
    assert_eq!(db.schemas(), ["main", "outside", "outside.inside"]);
    let k = read(&db, "main", "k", &["n", "same", "span", "at", "nested"]).unwrap();
    assert_eq!(k, (0..2500).map(|r| k_row(r, r)).collect::<Vec<_>>());
    assert_eq!(
        read(&db, "outside.inside", "t", &["a"]).unwrap(),
        vec![vec![int(7)]]
    );
    let gap = column(&db, "gap", "i");
    assert_eq!(
        gap,
        (4096..8192).filter(|i| *i != 5000).map(int).collect::<Vec<_>>()
    );
}

#[test]
fn a_wal_of_storage_version_69_replays_on_the_ids_rows_kept() {
    let mut db = open("v2");
    db.replay_wal(&gunzip("v2.duckdb.wal.gz")).unwrap();
    assert_eq!(
        db.schemas(),
        ["main", "outside", "outside.inside", "outside.later"]
    );
    // the file's first row group starts at row id 4096: a change applied by position would hit
    // another row
    let mut want: Vec<Vec<Value>> = (4096..8192i64)
        .filter(|i| ![4097, 5000, 7000].contains(i))
        .map(|i| {
            let name = match i {
                4096 | 8191 => text("changed"),
                6000 => Value::Null,
                _ => text(&format!("row {i}")),
            };
            vec![int(i), name]
        })
        .collect();
    want.push(vec![int(9000), text("added, changed")]);
    want.push(vec![int(9001), Value::Null]);
    assert_eq!(read(&db, "main", "kept", &["i", "name"]).unwrap(), want);
    // the defaults of the columns added, written as literals
    let added = vec![
        int(-5),
        Value::Decimal { value: 150, scale: 2 },
        Value::Double(0.1),
        int(3),
        text("it's"),
    ];
    let rows = read(&db, "main", "kept", &["c", "d", "x", "b", "t"]).unwrap();
    assert!(rows.iter().all(|r| *r == added));
    let k = read(&db, "main", "k", &["n", "same", "span", "at", "nested"]).unwrap();
    assert_eq!(k[2500..], (0..3).map(|r| k_row(2500 + r, r)).collect::<Vec<_>>());
    assert_eq!(
        read(&db, "outside.later", "u", &["a", "l", "n"]).unwrap(),
        vec![
            vec![
                text("é"),
                list([text("a"), Value::Null, text("")]),
                record(&[("p", Value::Blob(b"z".to_vec()))]),
            ],
            vec![Value::Null, Value::Null, Value::Null],
            vec![text(""), list([]), record(&[("p", Value::Null)])],
        ]
    );
    assert_eq!(
        read(&db, "outside.inside", "t", &["a"]).unwrap(),
        vec![vec![int(7)], vec![int(8)]]
    );
    // the view's own names come before its query's
    let [w] = db.views() else {
        panic!("one view is left: {:?}", db.views());
    };
    assert_eq!(
        (w.schema.as_str(), w.columns.join(",")),
        ("outside.later", "first,one".into())
    );
}

/// The value of row `row` of a typed column, as `Rows` gives a cell of type `ty`.
fn typed_cell(c: &bicraft_duckdb::Column, ty: &Type, row: usize) -> Value {
    if c.valid.get(row) == Some(&false) {
        return Value::Null;
    }
    match &c.data {
        ColumnValues::Int(v) if ty.name().starts_with('U') => Value::UInt(v[row] as u64),
        ColumnValues::Int(v) => Value::Int(v[row]),
        ColumnValues::Double(v) if *ty == Type::Float => Value::Float(v[row] as f32),
        ColumnValues::Double(v) => Value::Double(v[row]),
        ColumnValues::Date(v) => Value::Date(v[row]),
        ColumnValues::Decimal { values, scale } => Value::Decimal {
            value: i128::from(values[row]),
            scale: *scale,
        },
        ColumnValues::Text { entries, codes } => {
            codes[row].map_or(Value::Null, |c| Value::Text(entries[c as usize].clone()))
        }
        ColumnValues::Values(v) => v[row].clone(),
    }
}

#[test]
fn row_groups_read_as_typed_columns_hold_the_rows_cells() {
    // every fixture, its .wal replayed when it has one: deleted, updated and added rows, columns
    // the log retyped, every compression
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut typed = std::collections::BTreeSet::new();
    let (mut tables, mut replayed) = (0, 0);
    for f in std::fs::read_dir(&dir).unwrap() {
        let file = f.unwrap().file_name().into_string().unwrap();
        let Some(name) = file.strip_suffix(".duckdb.gz") else {
            continue;
        };
        let mut db = open(name);
        if dir.join(format!("{name}.duckdb.wal.gz")).exists()
            && db.replay_wal(&gunzip(&format!("{name}.duckdb.wal.gz"))).is_ok()
        {
            replayed += 1;
        }
        for t in db.tables() {
            let columns: Vec<usize> = (0..t.columns.len())
                .filter(|&i| t.columns[i].unsupported.is_none())
                .collect();
            let Ok(rows) = db
                .rows(t, &columns)
                .and_then(|r| r.collect::<Result<Vec<_>, _>>())
            else {
                continue;
            };
            let groups = db.groups(t, &columns).unwrap();
            let mut got = Vec::new();
            for g in 0..groups.len() {
                let read = groups.read(g).unwrap();
                let n = read.first().map_or(0, bicraft_duckdb::Column::len);
                for c in &read {
                    assert_eq!(c.len(), n, "{name}.{}", t.name);
                    typed.insert(match c.data {
                        ColumnValues::Int(_) => "int",
                        ColumnValues::Double(_) => "double",
                        ColumnValues::Date(_) => "date",
                        ColumnValues::Decimal { .. } => "decimal",
                        ColumnValues::Text { .. } => "text",
                        ColumnValues::Values(_) => "values",
                    });
                }
                got.extend((0..n).map(|row| -> Vec<Value> {
                    let cells = read.iter().zip(&columns);
                    cells
                        .map(|(c, &i)| typed_cell(c, &t.columns[i].ty, row))
                        .collect()
                }));
            }
            // Debug, since a NaN is not equal to itself
            assert_eq!(got.len(), rows.len(), "{name}.{}", t.name);
            for (row, (g, r)) in got.iter().zip(&rows).enumerate() {
                assert_eq!(format!("{g:?}"), format!("{r:?}"), "{name}.{} row {row}", t.name);
            }
            tables += 1;
        }
    }
    assert_eq!(typed.len(), 6, "{typed:?}");
    assert!(tables > 40 && replayed > 5, "{tables} tables, {replayed} logs");
}

#[test]
fn other_files_are_not_duckdb_databases() {
    assert!(matches!(
        Database::open(b"SQLite format 3\0".to_vec()),
        Err(Error::NotDuckDb(_))
    ));
    let mut cut = bytes("types");
    cut.truncate(5000);
    assert!(matches!(Database::open(cut), Err(Error::Corrupt(_))));
}

#[test]
fn a_wal_replays_updates_of_struct_fields_at_every_depth() {
    // walstruct: st STRUCT(a INTEGER, b VARCHAR, c STRUCT(x BIGINT, y VARCHAR)), NULL in every
    // 100th row from 5, and st2 STRUCT(p BIGINT, q BOOLEAN); DuckDB logs each field of an updated
    // STRUCT apart (path [column, field + 1, …], a last 0 for a NULL mask, [column, 0] for the
    // STRUCT's own), in rows of the file and rows the log added; then a column before st2 is
    // dropped. Expected: what DuckDB 1.5.6 printed (make.sql)
    let mut db = open("walstruct");
    db.replay_wal(&gunzip("walstruct.duckdb.wal.gz")).unwrap();
    let rows = read(&db, "main", "s", &["i", "st", "st2"]).unwrap();
    assert_eq!(rows.len(), 3003);
    let st = |a: Value, b: Value, c: Value| record(&[("a", a), ("b", b), ("c", c)]);
    let c = |x: Value, y: Value| record(&[("x", x), ("y", y)]);
    let st2 = |p: Value, q: Value| record(&[("p", p), ("q", q)]);
    let want = |i: i64| {
        let file_st = null_if(
            i % 100 == 5,
            st(
                int(i),
                text(&format!("v{i}")),
                c(int(i * 2), text(&format!("deep{i}"))),
            ),
        );
        let file_st2 = st2(int(i % 7), Value::Bool(i % 2 == 0));
        match i {
            1 | 501 | 1001 | 1501 | 2001 | 2501 => (st(int(-1), text("upd"), c(int(0), text("z"))), file_st2),
            2 => (Value::Null, file_st2),
            5 => (st(int(7), Value::Null, Value::Null), file_st2),
            7 => (st(int(100), text("v7"), c(int(14), text("deep7"))), file_st2),
            9 => (file_st, st2(int(-1), Value::Null)),
            105 => (st(Value::Null, Value::Null, c(int(5), Value::Null)), file_st2),
            3000 => (Value::Null, st2(int(0), Value::Bool(true))),
            3001 => (st(int(8), text("x"), c(Value::Null, text("n"))), Value::Null),
            3002 => (st(int(2), Value::Null, Value::Null), st2(int(-1), Value::Null)),
            _ => (file_st, file_st2),
        }
    };
    for row in &rows {
        let Value::Int(i) = row[0] else {
            panic!("an id");
        };
        assert_eq!((&row[1], &row[2]), (&want(i).0, &want(i).1), "row {i}");
    }
}

#[test]
fn a_wal_update_inside_a_column_that_is_not_a_struct_is_refused() {
    // walstruct's log with its two-step update paths ([st, field]) pointed into the INTEGER
    // column i, then past st's three fields
    let wal = gunzip("walstruct.duckdb.wal.gz");
    let header = &wal[..wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2];
    for (column, field) in [(0, 1), (1, 9)] {
        let mut log = header.to_vec();
        for mut body in wal_bodies(&wal) {
            // {100 kind 28, 101 the path: its length, then column, field}
            if body[2] == 28 && body[5] == 2 {
                body[6] = column;
                body[7] = field;
            }
            log.extend(wal_entry(&body));
        }
        match open("walstruct").replay_wal(&log) {
            Err(Error::Unsupported(why)) if column == 0 => assert!(why.contains("INTEGER"), "{why}"),
            Err(Error::Corrupt(why)) if column == 1 => assert!(why.contains("field 8"), "{why}"),
            other => panic!("refused: {other:?}"),
        }
    }
}

/// A `.wal.checkpoint` for `name`'s database, as a checkpoint DuckDB stopped in leaves it when
/// commits came in while it ran: the database's own `.wal` version entry with the checkpoint
/// count raised to the next one (2), then the entries DuckDB's shell wrote to cpsrc's log for the
/// same table (an UPDATE of row id 100 and an INSERT of row 101, each with its flush), from the
/// `skip`th on, framed as DuckDB frames them. The shell runs one statement at a time, so it never
/// writes such a log itself.
fn checkpoint_log(name: &str, skip: usize) -> Vec<u8> {
    let wal = gunzip(&format!("{name}.duckdb.wal.gz"));
    let head = wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut out = wal[..head].to_vec();
    assert_eq!(&out[head - 5..head - 2], &[103, 0, 1]);
    out[head - 3] = 2;
    for body in wal_bodies(&gunzip("cpsrc.duckdb.wal.gz")).iter().skip(skip) {
        out.extend(wal_entry(body));
    }
    out
}

#[test]
fn an_interrupted_checkpoint_is_recovered_as_duckdb_recovers_it() {
    // cpheader: DuckDB stopped before writing the file's header (the checkpoint did not finish);
    // cptruncate: after writing it, before emptying the log (it finished). Both logs add row 100
    // and delete row 3, then end with the marker and the flush DuckDB writes after it; DuckDB
    // reads 100 rows from either
    let rows = |db: &Database| read(db, "main", "t", &["i", "s"]).unwrap();
    let row = |i: i64, s: &str| vec![int(i), text(s)];
    let mut expected: Vec<Vec<Value>> = (0..100)
        .filter(|&i| i != 3)
        .map(|i| row(i, &format!("row {i}")))
        .collect();
    expected.push(row(100, "logged"));
    for name in ["cpheader", "cptruncate"] {
        let mut db = open(name);
        db.replay_wal(&gunzip(&format!("{name}.duckdb.wal.gz"))).unwrap();
        assert_eq!(rows(&db), expected, "{name}");
    }
    // with the checkpoint's own log: replayed after the log of the checkpoint that did not
    // finish, whose row 100 its UPDATE names; alone after the one that did (whose file holds
    // that row under another id, the checkpoint having dropped row 3: only the INSERT is kept)
    let mut db = open("cpheader");
    let wal = gunzip("cpheader.duckdb.wal.gz");
    db.replay_wal_with_checkpoint(&wal, &checkpoint_log("cpheader", 0))
        .unwrap();
    let mut both = expected.clone();
    both.last_mut().unwrap()[1] = text("concurrent");
    both.push(row(101, "concurrent"));
    assert_eq!(rows(&db), both);
    let mut db = open("cptruncate");
    let log = checkpoint_log("cptruncate", 3);
    db.replay_wal_with_checkpoint(&gunzip("cptruncate.duckdb.wal.gz"), &log)
        .unwrap();
    // a marker whose flush was cut short: DuckDB replays the .wal but not the checkpoint's log;
    // bytes after the flush are an error
    let mut cut = open("cpheader");
    cut.replay_wal_with_checkpoint(&wal[..wal.len() - 3], &checkpoint_log("cpheader", 0))
        .unwrap();
    assert_eq!(rows(&cut), expected);
    let after = [wal.as_slice(), &[1, 2]].concat();
    let Err(Error::Corrupt(e)) = open("cpheader").replay_wal(&after) else {
        panic!("bytes after the flush");
    };
    assert!(e.contains("marker"), "{e}");
    expected.push(row(101, "concurrent"));
    assert_eq!(rows(&db), expected);
    // without a marker, the main log is all there is: a checkpoint log beside it is ignored
    let mut db = open("wal");
    db.replay_wal_with_checkpoint(&gunzip("wal.duckdb.wal.gz"), b"not a log")
        .unwrap();
    assert_eq!(column(&db, "t", "id").len(), 2978);
    // a checkpoint log for another database, or holding a marker, or written for a checkpoint
    // past the next, is refused, and the database stays as it was
    let wal = gunzip("cpheader.duckdb.wal.gz");
    let mut marked = checkpoint_log("cpheader", 0);
    marked.extend(checkpoint_entry(open("cpheader").header().meta_block));
    marked.extend_from_slice(&wal[wal.len() - 21..]);
    let mut later = checkpoint_log("cpheader", 0);
    let head = later.windows(2).position(|w| w == [0xff, 0xff]).unwrap();
    later[head - 1] = 3;
    for (log, why) in [
        (checkpoint_log("cptruncate", 0), "another database"),
        (marked, "marker"),
        (later, "checkpoint 3"),
    ] {
        let mut db = open("cpheader");
        let Err(Error::Corrupt(e)) = db.replay_wal_with_checkpoint(&wal, &log) else {
            panic!("refused: {why}");
        };
        assert!(e.contains(".wal.checkpoint") && e.contains(why), "{e}");
        assert_eq!(rows(&db)[3], row(3, "row 3"));
    }
}

/// A cell as the answers DuckDB wrote to `moretypes.csv` spell it: TIME_NS as nanoseconds,
/// TIME WITH TIME ZONE as microseconds and an offset in seconds, BIT and BIGNUM as DuckDB prints
/// them; NULL as `None`.
fn answer_parts(v: &Value) -> Vec<Option<String>> {
    match v {
        Value::Null => vec![None],
        Value::TimeNs(ns) => vec![Some(ns.to_string())],
        Value::TimeTz { micros, offset } => vec![Some(micros.to_string()), Some(offset.to_string())],
        Value::Bit(b) => vec![Some(b.clone())],
        Value::BigNum { negative, magnitude } => {
            vec![Some(
                bicraft_duckdb::bignum_decimal(*negative, magnitude).unwrap(),
            )]
        }
        other => panic!("not an answer: {other:?}"),
    }
}

#[test]
fn time_ns_time_tz_bit_and_bignum_read_as_duckdb_prints_them() {
    let mut db = open("moretypes");
    db.replay_wal(&gunzip("moretypes.duckdb.wal.gz")).unwrap();
    let t = db.table("main", "m").unwrap();
    let names: Vec<String> = t.columns.iter().map(|c| c.ty.name()).collect();
    assert_eq!(
        names[1..7],
        [
            "TIME_NS",
            "TIME WITH TIME ZONE",
            "BIT",
            "BIGNUM",
            "BIT[]",
            "STRUCT(t TIME_NS, z TIME WITH TIME ZONE, n BIGNUM)"
        ]
    );
    let rows = read(&db, "main", "m", &["k", "tn", "tz", "b", "n", "lb", "s"]).unwrap();

    let csv = String::from_utf8(gunzip("moretypes.csv.gz")).unwrap();
    let answers: Vec<Vec<Option<String>>> = csv
        .lines()
        .map(|l| {
            l.split(',')
                .map(|f| match f {
                    "" => None,
                    "\"\"" => Some(String::new()),
                    f => Some(f.to_string()),
                })
                .collect()
        })
        .collect();
    assert_eq!(rows.len(), answers.len());
    assert_eq!(rows.len(), 2104);
    for (row, want) in rows.iter().zip(&answers) {
        let Value::Int(k) = row[0] else { panic!("{row:?}") };
        let mut got = vec![Some(k.to_string())];
        for v in &row[1..5] {
            got.extend(answer_parts(v));
        }
        // a NULL TIME WITH TIME ZONE leaves both its answers empty
        if row[2] == Value::Null {
            got.insert(3, None);
        }
        // the list, its elements joined by `|`, then whether it is NULL
        match &row[5] {
            Value::List(items) => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|v| answer_parts(v)[0].clone().unwrap_or_else(|| "NULL".into()))
                    .collect();
                got.extend([Some(parts.join("|")), Some("false".into())]);
            }
            Value::Null => got.extend([None, Some("true".into())]),
            other => panic!("{other:?}"),
        }
        // whether the struct is NULL, then its fields
        match &row[6] {
            Value::Struct(fields) => {
                got.push(Some("false".into()));
                let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                assert_eq!(names, ["t", "z", "n"]);
                for (_, v) in fields {
                    got.extend(answer_parts(v));
                    if *v == Value::Null && got.len() == 11 {
                        got.push(None);
                    }
                }
            }
            Value::Null => got.extend([Some("true".into()), None, None, None, None]),
            other => panic!("{other:?}"),
        }
        assert_eq!(&got, want, "row {k}");
    }

    let geo = read(&db, "main", "geo", &["k", "g"]).unwrap();
    assert_eq!(geo.len(), 10);
    assert_eq!(geo[3][1], Value::Text("POINT (3 1)".into()));
    assert_eq!(read(&db, "main", "var", &["k", "v"]).unwrap().len(), 10);
}

/// A value of the objects of `variant.duckdb` as DuckDB prints it, their days from 2024-01-01 to 2024-01-28.
fn printed(v: &Value) -> String {
    let all = |items: Vec<String>| items.join(", ");
    match v {
        Value::Null => "NULL".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::UInt(u) => u.to_string(),
        Value::Decimal { value, scale } => {
            let one = 10i128.pow(u32::from(*scale));
            let width = usize::from(*scale);
            format!("{}.{:0>width$}", value / one, value % one)
        }
        Value::Text(t) => t.clone(),
        Value::Date(d) => format!("2024-01-{:02}", d - 19722),
        Value::List(items) => format!("[{}]", all(items.iter().map(printed).collect())),
        Value::Struct(fields) => {
            let mut fields: Vec<String> = fields
                .iter()
                .map(|(n, v)| format!("'{n}': {}", printed(v)))
                .collect();
            fields.sort();
            format!("{{{}}}", all(fields))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn variants_read_as_duckdb_reads_them() {
    let answers = String::from_utf8(gunzip("variant.tsv.gz")).unwrap();
    for name in ["variant", "variant2"] {
        let mut db = open(name);
        db.replay_wal(&gunzip(&format!("{name}.duckdb.wal.gz"))).unwrap();
        let mut rows = read(&db, "main", "v", &["k", "x", "after"]).unwrap();
        // (DuckDB writes an update of a VARIANT as a row deleted and one added)
        rows.sort_by_key(|r| match r[0] {
            Value::Int(k) => k,
            _ => i64::MAX,
        });
        let mut answers = answers.lines().map(|l| l.split('\t').collect::<Vec<_>>());
        for row in &read(&db, "main", "n", &["k", "l", "s"]).unwrap() {
            let want = answers.next().unwrap();
            let got = format!("{} {}", printed(&row[1]), printed(&row[2]));
            assert_eq!(
                (printed(&row[0]).as_str(), got.as_str()),
                (want[1], want[3]),
                "{name}"
            );
        }
        let kind = |k: i64| (6144..6190).contains(&k) && k != 6145;
        for row in rows.iter().filter(|r| !matches!(r[0], Value::Int(k) if kind(k))) {
            let want = answers.next().unwrap();
            assert_eq!(
                (printed(&row[0]), printed(&row[1])),
                (want[1].into(), want[3].into()),
                "{name}"
            );
            assert_ne!(row[2], Value::Null);
        }
        assert_eq!(answers.next(), None);
        // a value of each kind
        let dec = |value, scale| Value::Decimal { value, scale };
        let field = |n: &str, v| Value::Struct(vec![(n.into(), v)]);
        let day = 19782i64 * 86_400;
        let want = [
            Value::Bool(true),
            int(-7),
            int(-300),
            int(-70_000),
            int(-5_000_000_000),
            Value::Int128(-i128::MAX),
            Value::UInt(200),
            Value::UInt(60_000),
            Value::UInt(4_000_000_000),
            Value::UInt(u64::MAX),
            Value::UInt128(u128::MAX),
            Value::Float(1.5),
            Value::Double(-2.25e100),
            dec(123, 2),
            dec(-1_234_567, 3),
            dec(1_234_567_890_123_456, 4),
            dec(-1_234_567_890_123_456_789_012_345_678_901, 2),
            text("é, \"texte\""),
            text(""),
            text(&"long ".repeat(60)),
            Value::Blob(vec![0, 0xff]),
            Value::Uuid(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff),
            Value::Date(-165),
            Value::Time(45_296_789_012),
            Value::TimeNs(3_723_123_456_789),
            Value::Timestamp((day + 3723) * 1_000_000),
            Value::Timestamp((day + 3723) * 1_000_000 + 4000),
            Value::Timestamp(-626_137_076_995_995),
            Value::TimestampNs((day + 3723) * 1_000_000_000 + 123_456_789),
            Value::TimeTz {
                micros: 45_296_000_000,
                offset: 7200,
            },
            Value::TimestampTz((day + 3723) * 1_000_000),
            Value::Interval {
                months: 2,
                days: 3,
                micros: 4_000_000,
            },
            Value::Bit("0101100".into()),
            text("123456789012345678901234567890123456789012"),
            text("POINT (1 2)"),
            list([]),
            list([list([int(1), Value::Null]), Value::Null, list([])]),
            list([
                record(&[("key", text("a")), ("value", int(1))]),
                record(&[("key", text("b")), ("value", int(2))]),
            ]),
            record(&[
                ("a", field("b", field("c", list([field("d", text("deep"))])))),
                ("z", int(2)),
                ("é", Value::Null),
            ]),
            field(
                "from",
                list([
                    text("json"),
                    Value::UInt(1),
                    Value::Double(2.5),
                    Value::Null,
                    Value::Bool(true),
                    record(&[]),
                ]),
            ),
        ];
        let got: Vec<Value> = rows
            .iter()
            .filter(|r| matches!(r[0], Value::Int(k) if kind(k)))
            .map(|r| match &r[1] {
                Value::BigNum { negative, magnitude } => {
                    text(&bicraft_duckdb::bignum_decimal(*negative, magnitude).unwrap())
                }
                v => v.clone(),
            })
            .collect();
        for (i, (got, want)) in got.iter().zip(&want).enumerate() {
            assert_eq!(got, want, "{name}, value {i}");
        }
        assert_eq!(got.len(), want.len());
    }
}

#[test]
fn geometries_read_as_the_text_duckdb_gives() {
    let answers = String::from_utf8(gunzip("geometry.csv.gz")).unwrap();
    // `table,k,text`, the text with commas of its own
    let mut want: std::collections::BTreeMap<&str, Vec<(i64, Value)>> = std::collections::BTreeMap::new();
    for line in answers.lines() {
        let parts: Vec<&str> = line.splitn(3, ',').collect();
        let text = match parts[2] {
            "NULL" => Value::Null,
            t => Value::Text(t.into()),
        };
        want.entry(parts[0])
            .or_default()
            .push((parts[1].parse().unwrap(), text));
    }
    assert_eq!(want.len(), 7);
    // blobs of the spatial extension, then well-known binary and columns of coordinates
    for file in ["geometry64", "geometry", "geometry69"] {
        let mut db = open(file);
        db.replay_wal(&gunzip(&format!("{file}.duckdb.wal.gz"))).unwrap();
        for (table, want) in &want {
            let mut got: Vec<(i64, Value)> = read(&db, "main", table, &["k", "g"])
                .unwrap()
                .into_iter()
                .map(|r| match &r[..] {
                    [Value::Int(k), g] => (*k, g.clone()),
                    other => panic!("{other:?}"),
                })
                .collect();
            got.sort_by_key(|(k, _)| *k);
            assert_eq!(got.len(), want.len(), "{file} {table}");
            for (g, w) in got.iter().zip(want) {
                assert_eq!(g, w, "{file} {table}");
            }
        }
        let mixed = &want["mixed"];
        for row in read(&db, "main", "nested", &["k", "s", "l"]).unwrap() {
            let [Value::Int(k), Value::Struct(s), Value::List(l)] = &row[..] else {
                panic!("{row:?}");
            };
            let (_, g) = mixed.iter().find(|(n, _)| n == k).unwrap();
            assert_eq!((&s[0].1, &l[0], &l[1]), (g, g, &Value::Null), "{file} {k}");
        }
    }
}

/// A file read from the disk block by block gives the tables it gives held in memory, its errors too.
#[test]
fn a_file_on_the_disk_gives_what_it_gives_in_memory() {
    let dir = bicraft_env::scratch::Scratch::new("duckdb-disk").unwrap();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut rows = 0;
    for entry in std::fs::read_dir(fixtures).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        if !file.ends_with(".duckdb.gz") {
            continue;
        }
        let held = gunzip(&file);
        let path = dir.path().join("file");
        std::fs::write(&path, &held).unwrap();
        let disk = Database::open_paged(bicraft_env::paged::Paged::open(&path).unwrap());
        let (disk, held) = match (disk, Database::open(held)) {
            (Ok(d), Ok(h)) => (d, h),
            (d, h) => {
                assert_eq!(
                    d.err().unwrap().to_string(),
                    h.err().unwrap().to_string(),
                    "{file}"
                );
                continue;
            }
        };
        for t in held.tables() {
            let all: Vec<usize> = (0..t.columns.len()).collect();
            let of = |db: &Database| match db.rows(t, &all) {
                Ok(rows) => rows.map(|r| format!("{r:?}")).collect(),
                Err(e) => vec![e.to_string()],
            };
            let got = of(&disk);
            rows += got.len();
            assert!(got == of(&held), "{file}: {}", t.name);
        }
    }
    assert!(rows > 10_000, "{rows}");
}
