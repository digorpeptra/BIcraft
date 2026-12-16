//! The reader against files DuckDB wrote from the synthetic SQL in `fixtures/make.sql`: every
//! type, every compression the reader decodes, row groups, deletes, the catalog, and the
//! refusals by name.

use std::path::PathBuf;

use bicraft_duckdb::{Database, Error, Type, Value};

/// A fixture, gunzipped (`gzip -9 -n` writes a 10-byte header and an 8-byte trailer).
fn bytes(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(format!("{name}.duckdb.gz"));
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
    for (name, word) in [
        ("twice", "generated"),
        ("feeling", "ENUM"),
        ("tags", "LIST"),
        ("place", "STRUCT"),
        ("span", "INTERVAL"),
        ("uid", "UUID"),
    ] {
        let why = reasons.iter().find(|(n, _)| *n == name).unwrap().1.unwrap();
        assert!(why.contains(name) && why.contains(word), "{name}: {why}");
    }
    assert_eq!(
        read(&db, "main", "people", &["id", "name", "age"]).unwrap(),
        vec![
            vec![int(1), text("Ada"), int(36)],
            vec![int(2), text("Bob"), Value::Null],
            vec![int(3), text("Cy"), int(7)],
        ]
    );
    let Err(Error::Unsupported(why)) = read(&db, "main", "people", &["id", "feeling"]) else {
        panic!("an ENUM column is refused");
    };
    assert!(why.contains("ENUM"), "{why}");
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
    // DuckDB 1.5 no longer writes Chimp (id 8), which older releases used for doubles: turn the
    // ALP data pointers (field 103, compression 10) of the fixture into Chimp ones
    let mut b = bytes("alp");
    let block = 256 << 10;
    let mut patched = 0;
    for at in 3 * 4096..b.len() - 2 {
        if b[at..at + 3] == [103, 0, 10] {
            b[at + 2] = 8;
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
        panic!("Chimp is refused");
    };
    assert!(why.contains("Chimp") && why.contains('x'), "{why}");
    assert_eq!(column(&db, "a", "n").len(), 5000);
}

#[test]
fn a_newer_storage_version_is_refused_by_name() {
    let Err(Error::Unsupported(why)) = Database::open(bytes("newer")) else {
        panic!("storage version 65 is refused");
    };
    assert!(why.contains("storage version 65"), "{why}");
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
