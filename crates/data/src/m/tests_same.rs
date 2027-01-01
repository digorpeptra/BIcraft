//! A CSV, Parquet, JSON or Excel file read straight into packed columns gives the table made value by value
//! (G285): random files (every physical and logical type, encoding, codec and page size; numbers at
//! the limits of their types; blanks; dates before 1900 and out of range; texts equal but for case
//! or trailing spaces), random type steps, the columns converted to random types of a model and
//! coded as an import codes them; damaged files included.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_model::Column;
use bicraft_parquet::write::{Codec, Column as Pq, Encoding, File, Logical, Unit};
use bicraft_vertipaq::CodedColumn;

use super::*;
use crate::tempdir::TempDir;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize]
    }
}

fn var(name: &str, or: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

const TEXTS: &[&str] = &[
    "Ab",
    "ab",
    "AB ",
    "é",
    "É",
    "",
    " ",
    "x",
    "x ",
    "1",
    "01",
    "1.5",
    "2024-01-05",
    "true",
    "12:30",
    "\u{a0}y",
    "-7",
    "1e3",
    "3.14159",
    "\0",
    "ligne\nbreak",
];

/// A column of `rows` rows, its values few or many.
fn column(r: &mut Rng, name: &str, rows: usize) -> Pq {
    let blanks = r.pick(&[0, 0, 10, 60, 100]);
    let few = r.chance(50);
    let wild = r.chance(40);
    let mut values: Vec<u64> = (0..rows).map(|_| r.next()).collect();
    if few {
        let some: Vec<u64> = (0..5).map(|_| r.next()).collect();
        for v in &mut values {
            *v = some[(*v % 5) as usize];
        }
    }
    let shown: Vec<bool> = (0..rows).map(|_| !r.chance(blanks)).collect();
    let large = [
        i64::MAX,
        i64::MIN,
        (1 << 53) + 1,
        -(1 << 53) - 1,
        0,
        -1,
        922_337_203_685_477_580,
        i64::MAX - 1,
    ];
    let i64s = |span: i64| -> Vec<Option<i64>> {
        values
            .iter()
            .zip(&shown)
            .map(|(v, s)| {
                s.then(|| {
                    if wild && v % 4 == 0 {
                        large[(v / 4 % 8) as usize]
                    } else {
                        (v >> 8) as i64 % span - span / 3
                    }
                })
            })
            .collect()
    };
    let i32s = |span: i64| -> Vec<Option<i32>> {
        let small = [i32::MAX, i32::MIN, 0, -1];
        values
            .iter()
            .zip(&shown)
            .map(|(v, s)| {
                s.then(|| {
                    if wild && v % 4 == 0 {
                        small[(v / 4 % 4) as usize]
                    } else {
                        ((v >> 8) as i64 % span - span / 3) as i32
                    }
                })
            })
            .collect()
    };
    let doubles = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -0.0,
        0.0,
        1e308,
        5e-324,
        0.1,
        922_337_203_685_477.6,
        2.00005,
    ];
    let f64s = || -> Vec<Option<f64>> {
        values
            .iter()
            .zip(&shown)
            .map(|(v, s)| {
                s.then(|| {
                    if wild && v % 4 == 0 {
                        doubles[(v / 4 % 10) as usize]
                    } else {
                        ((v >> 8) % 100_000) as f64 / 32.0 - 700.0
                    }
                })
            })
            .collect()
    };
    let unit = r.pick(&[Unit::Millis, Unit::Micros, Unit::Nanos]);
    let utc = r.chance(30);
    let scale = r.pick(&[0, 2, 4, 6]);
    let c = match r.below(17) {
        0 => Pq::boolean(
            name,
            values
                .iter()
                .zip(&shown)
                .map(|(v, s)| s.then_some(v & 256 == 0))
                .collect(),
        ),
        1 => Pq::int32(name, i32s(5_000)),
        2 => Pq::int64(name, i64s(1 << 40)),
        3 => Pq::double(name, f64s()),
        4 => Pq::float(name, f64s().into_iter().map(|v| v.map(|x| x as f32)).collect()),
        5 | 6 => Pq::text(
            name,
            values
                .iter()
                .zip(&shown)
                .map(|(v, s)| s.then(|| TEXTS[(v >> 8) as usize % TEXTS.len()]))
                .collect(),
        ),
        7 => Pq::int64(name, i64s(1 << 30)).logical(Logical::Decimal { scale, precision: 18 }),
        8 => Pq::int32(name, i32s(1 << 20)).logical(Logical::Decimal { scale, precision: 9 }),
        9 => Pq::fixed(
            name,
            16,
            i64s(1 << 50)
                .into_iter()
                .map(|v| v.map(|n| i128::from(n).to_be_bytes().to_vec()))
                .collect(),
        )
        .converted_decimal(scale, 38),
        10 => Pq::int32(name, i32s(60_000)).logical(Logical::Date),
        11 => {
            let day = match unit {
                Unit::Millis => 86_400_000,
                Unit::Micros => 86_400_000_000,
                Unit::Nanos => 86_400_000_000_000,
            };
            Pq::int64(name, i64s(day * 20_000)).logical(Logical::Timestamp { utc, unit })
        }
        12 => {
            let day = match unit {
                Unit::Millis => {
                    return Pq::int32(name, i32s(86_400_000)).logical(Logical::Time { utc, unit });
                }
                Unit::Micros => 86_400_000_000,
                Unit::Nanos => 86_400_000_000_000,
            };
            Pq::int64(name, i64s(day)).logical(Logical::Time { utc, unit })
        }
        13 => Pq::int32(name, i32s(200)).logical(Logical::Integer {
            bits: r.pick(&[8, 16, 32]),
            signed: r.chance(50),
        }),
        14 => Pq::int64(name, i64s(1 << 40)).logical(Logical::Integer {
            bits: 64,
            signed: r.chance(50),
        }),
        15 => Pq::int96(
            name,
            values
                .iter()
                .zip(&shown)
                .map(|(v, s)| {
                    s.then(|| {
                        let mut b = [0u8; 12];
                        b[..8].copy_from_slice(&(v % 86_400_000_000_000).to_le_bytes());
                        let day = if wild && v % 4 == 0 {
                            1
                        } else {
                            2_415_000 + (v >> 50) as u32
                        };
                        b[8..].copy_from_slice(&day.to_le_bytes());
                        b
                    })
                })
                .collect(),
        ),
        _ => Pq::bytes(
            name,
            values
                .iter()
                .zip(&shown)
                .map(|(v, s)| s.then(|| vec![*v as u8; (v >> 8) as usize % 4]))
                .collect(),
        ),
    };
    let encoding = match r.below(5) {
        0 => Encoding::Plain,
        1 | 2 => Encoding::Dictionary,
        3 => Encoding::DictionaryFirst,
        // (of the kinds of values that have it)
        _ if ["Int32", "Int64"].contains(&format!("{:?}", c.phys).as_str()) => Encoding::Delta,
        _ => Encoding::Plain,
    };
    let c = c.encoding(encoding);
    if blanks == 0 && r.chance(50) {
        c.required()
    } else {
        c
    }
}

const STEPS: &[&str] = &[
    "Int64.Type",
    "type number",
    "Currency.Type",
    "type date",
    "type datetime",
    "type text",
    "type logical",
    "Percentage.Type",
    "Int32.Type",
    "type time",
    "type any",
];

const STORED: &[DataType] = &[
    DataType::Int64,
    DataType::Double,
    DataType::Decimal,
    DataType::DateTime,
    DataType::String,
    DataType::Boolean,
];

/// The columns of a model that reads the columns `names`: types of its own for some.
fn declared(r: &mut Rng, names: &[(String, DataType)], other: u64) -> Vec<Column> {
    names
        .iter()
        .map(|(n, t)| Column {
            name: n.clone(),
            source_column: Some(n.clone()),
            data_type: if r.chance(other) { r.pick(STORED) } else { *t },
            ..Default::default()
        })
        .collect()
}

/// A table's columns as a refresh stores them, or why they cannot be.
type Loaded = Result<Vec<(String, DataType, Vec<CellValue>)>, String>;

/// Every value made apart, by the evaluator.
fn by_value(expr: &str, opts: &SourceOptions, columns: Option<&[Column]>) -> Loaded {
    let t = evaluate_with(expr, opts, false).map_err(|e| e.to_string())?;
    let t = match columns {
        Some(c) => crate::conform(t, c).map_err(|e| e.to_string())?,
        None => t,
    };
    Ok(t.into_columns()
        .into_iter()
        .map(|c| (c.name, c.data_type, c.values))
        .collect())
}

/// The packed chunks, converted and coded one after the other as an import does.
fn packed(expr: &str, opts: &SourceOptions, columns: Option<&[Column]>, taken: &mut usize) -> Loaded {
    let mut all: Vec<(String, DataType, CodedColumn)> = Vec::new();
    let mut rows = 0;
    let mut failed: Option<String> = None;
    let mut add = |c: crate::Chunk, rows: &mut usize| -> Result<(), String> {
        let c = match columns {
            Some(cols) => crate::conform_chunk(c, cols).map_err(|e| match e {
                Error::Value { row, column, message } => Error::Value {
                    row: row + *rows,
                    column,
                    message,
                }
                .to_string(),
                e => e.to_string(),
            })?,
            None => c,
        };
        *rows += c.row_count();
        for (i, c) in c.into_columns().into_iter().enumerate() {
            if all.len() <= i {
                all.push((c.name.clone(), c.data_type, CodedColumn::default()));
            }
            c.values.append_to(&mut all[i].2).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    let outcome = {
        let mut sink = |c: crate::Chunk| -> Result<(), Error> {
            add(c, &mut rows).map_err(|e| {
                failed = Some(e);
                Error::LimitExceeded("stopped".into())
            })
        };
        fast_chunks(expr, opts, &mut sink)
    };
    if let (Err(Error::LimitExceeded(stop)), Some(e)) = (&outcome, failed)
        && stop == "stopped"
    {
        return Err(e);
    }
    match outcome.map_err(|e| e.to_string())? {
        Chunked::Streamed { columns: c, .. } => {
            *taken += 1;
            if rows == 0 {
                add(c.into(), &mut rows)?;
            }
        }
        // (what the evaluator made: nothing was packed on the way)
        Chunked::Whole(c) => {
            let mut none = 0;
            all = Vec::new();
            let c = match columns {
                Some(cols) => crate::conform_chunk(c, cols).map_err(|e| e.to_string())?,
                None => c,
            };
            none += c.row_count();
            let _ = none;
            for c in c.into_columns() {
                let mut coded = CodedColumn::default();
                c.values.append_to(&mut coded).map_err(|e| e.to_string())?;
                all.push((c.name, c.data_type, coded));
            }
        }
    }
    Ok(all.into_iter().map(|(n, t, c)| (n, t, c.to_vec())).collect())
}

/// Whether two cells are the same value, doubles bit for bit.
fn same(x: &CellValue, y: &CellValue) -> bool {
    match (x, y) {
        (CellValue::Real(p), CellValue::Real(q)) | (CellValue::DateTime(p), CellValue::DateTime(q)) => {
            p.to_bits() == q.to_bits() || p.is_nan() && q.is_nan()
        }
        _ => x == y,
    }
}

/// The column of a Parquet file an error says cannot be read.
fn damaged(e: &str) -> Option<&str> {
    let (_, at) = e.split_once("Parquet file")?.1.split_once(": column '")?;
    at.split_once('\'').map(|(c, _)| c)
}

/// The first difference of two loads.
fn difference(slow: &Loaded, fast: &Loaded) -> Option<String> {
    let (a, b) = match (slow, fast) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) if a == b => return None,
        // two damaged columns, one of them not read: each way names the first it met
        (Err(a), Err(b)) if damaged(a).is_some() && damaged(b).is_some_and(|c| damaged(a) != Some(c)) => {
            return None;
        }
        (Err(a), Err(b)) => return Some(format!("by value {a}\n  packed   {b}")),
        // damage in a binary column, which a load leaves out and does not read
        (Err(a), Ok(b)) if damaged(a).is_some_and(|c| b.iter().all(|(n, _, _)| n != c)) => return None,
        (Err(a), Ok(_)) => return Some(format!("by value {a}\n  packed   loads")),
        (Ok(_), Err(b)) => return Some(format!("by value loads\n  packed   {b}")),
    };
    let names = |t: &[(String, DataType, Vec<CellValue>)]| -> Vec<(String, DataType, usize)> {
        t.iter().map(|(n, t, v)| (n.clone(), *t, v.len())).collect()
    };
    if names(a) != names(b) {
        return Some(format!("by value {:?}\n  packed   {:?}", names(a), names(b)));
    }
    for ((n, _, x), (_, _, y)) in a.iter().zip(b) {
        for (row, (x, y)) in x.iter().zip(y).enumerate() {
            if !same(x, y) {
                return Some(format!("{n} row {}: by value {x:?}, packed {y:?}", row + 1));
            }
        }
    }
    None
}

/// Compares the two loads of `expr`, as they are and into columns of a model.
fn compare(r: &mut Rng, expr: &str, opts: &SourceOptions, taken: &mut usize) -> Option<String> {
    let slow = by_value(expr, opts, None);
    if let Some(d) = difference(&slow, &packed(expr, opts, None, taken)) {
        return Some(d);
    }
    let Ok(t) = slow else { return None };
    let names: Vec<(String, DataType)> = t.into_iter().map(|(n, t, _)| (n, t)).collect();
    for other in [0, 30] {
        let cols = declared(r, &names, other);
        let slow = by_value(expr, opts, Some(&cols));
        let fast = packed(expr, opts, Some(&cols), taken);
        // when columns of several types fail, each way names the first value it met: the one the
        // packed load names must be what its column alone gives
        if let (Err(_), Err(e)) = (&slow, &fast)
            && let Some(c) = cols.iter().find(|c| e.contains(&format!("column `{}`", c.name)))
            && by_value(expr, opts, Some(std::slice::from_ref(c))).is_err_and(|a| a == *e)
        {
            continue;
        }
        if let Some(d) = difference(&slow, &fast) {
            let types: Vec<_> = cols.iter().map(|c| (&c.name, c.data_type)).collect();
            return Some(format!("into {types:?}\n  {d}"));
        }
    }
    None
}

fn options(r: &mut Rng, dir: &TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some(r.pick(&["en-US", "fr-FR", "de-DE"]).into()),
        strict_errors: r.chance(25),
        ..SourceOptions::default()
    }
}

/// `source` with some of its columns chosen or removed, by names that are not all there now and then;
/// the names left.
fn choice(r: &mut Rng, names: &[String], source: String) -> (Vec<String>, String) {
    let list = |names: &[String]| {
        let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
        quoted.join(", ")
    };
    if names.is_empty() || !r.chance(25) {
        return (names.to_vec(), source);
    }
    let mut some: Vec<String> = names.iter().filter(|_| r.chance(60)).cloned().collect();
    if r.chance(50) {
        some.reverse();
    }
    if r.chance(3) {
        some.push(r.pick(&["C0", "C9"]).into());
    }
    if r.chance(50) {
        let made = format!("Table.SelectColumns({source}, {{{}}})", list(&some));
        (some, made)
    } else {
        let left = names.iter().filter(|n| !some.contains(n)).cloned().collect();
        (
            left,
            format!("Table.RemoveColumns({source}, {{{}}})", list(&some)),
        )
    }
}

/// Up to six steps over `source` that choose, type, rename or reorder its columns.
fn types_step(r: &mut Rng, names: &[String], source: &str) -> String {
    let (mut names, mut source) = choice(r, names, source.to_string());
    source = typed(r, &names, &source);
    for _ in 0..r.pick(&[0, 0, 1, 2, 4]) {
        match r.below(4) {
            0 => (names, source) = renamed(r, &names, &source),
            1 => (names, source) = reordered(r, &names, &source),
            2 => source = typed(r, &names, &source),
            _ => (names, source) = choice(r, &names, source),
        }
    }
    choice(r, &names, source).1
}

/// `source` with some columns renamed, two of them exchanging their names now and then, or one taking the
/// name of another.
fn renamed(r: &mut Rng, names: &[String], source: &str) -> (Vec<String>, String) {
    let mut now = names.to_vec();
    if now.len() > 1 && r.chance(30) {
        now.swap(0, 1);
    } else {
        for n in &mut now {
            if r.chance(40) {
                *n = format!("{n} é");
            }
        }
    }
    if now.len() > 1 && r.chance(5) {
        now[0] = now[1].clone();
    }
    let pairs = names.iter().zip(&now).filter(|(a, b)| a != b);
    let mut pairs: Vec<String> = pairs.map(|(a, b)| format!("{{\"{a}\", \"{b}\"}}")).collect();
    if r.chance(3) {
        pairs.push("{\"C9\", \"C8\"}".into());
    }
    let made = format!("Table.RenameColumns({source}, {{{}}})", pairs.join(", "));
    (now, made)
}

/// `source` with some columns in another order.
fn reordered(r: &mut Rng, names: &[String], source: &str) -> (Vec<String>, String) {
    let places: Vec<usize> = (0..names.len()).filter(|_| r.chance(70)).collect();
    let mut some: Vec<String> = places.iter().map(|at| names[*at].clone()).collect();
    if r.chance(70) {
        some.reverse();
    }
    let mut now = names.to_vec();
    for (at, n) in places.iter().zip(&some) {
        now[*at].clone_from(n);
    }
    let list: Vec<String> = some.iter().map(|n| format!("\"{n}\"")).collect();
    let made = format!("Table.ReorderColumns({source}, {{{}}})", list.join(", "));
    (now, made)
}

fn typed(r: &mut Rng, names: &[String], source: &str) -> String {
    let mut types: Vec<String> = Vec::new();
    for n in names {
        if r.chance(60) {
            types.push(format!("{{\"{n}\", {}}}", r.pick(STEPS)));
        }
    }
    if types.is_empty() || r.chance(20) {
        return source.to_string();
    }
    let culture = r.pick(&["", "", ", \"en-US\"", ", \"fr-FR\""]);
    format!(
        "Table.TransformColumnTypes({source}, {{{}}}{culture})",
        types.join(", ")
    )
}

#[test]
fn a_parquet_file_packed_is_the_one_read_value_by_value() {
    let cases = var("BICRAFT_FUZZ_CASES", 150);
    let start = var("BICRAFT_FUZZ_SEED", 0x9A47_0001);
    let dir = TempDir::new("same-parquet");
    let mut failures = Vec::new();
    let mut taken = 0;
    for case in 0..cases {
        let seed = start.wrapping_add(case);
        let mut r = Rng(seed);
        let rows = r.pick(&[0usize, 1, 7, 64, 65, 300, 900]);
        let codecs = [
            Codec::Uncompressed,
            Codec::Snappy,
            Codec::Gzip,
            Codec::Zstd,
            Codec::Lz4Raw,
            Codec::Lz4Hadoop,
        ];
        let mut f = File::new()
            .codec(r.pick(&codecs))
            .group_rows(r.pick(&[33, 128, 1000]))
            .page_rows(r.pick(&[1, 9, 50, 500]));
        if r.chance(40) {
            f = f.v2();
        }
        let names: Vec<String> = (0..1 + r.below(4)).map(|i| format!("C{i}")).collect();
        for n in &names {
            f = f.column(column(&mut r, n, rows));
        }
        let mut bytes = f.to_bytes();
        if r.chance(25) && !bytes.is_empty() {
            for _ in 0..1 + r.below(3) {
                let at = r.below(bytes.len() as u64) as usize;
                bytes[at] ^= 1 << r.below(8);
            }
            if r.chance(20) {
                bytes.truncate(r.below(bytes.len() as u64) as usize);
            }
        }
        let path = dir.join(format!("f{case}.parquet"));
        std::fs::write(&path, bytes).unwrap();
        let p = path.to_string_lossy().replace('\\', "/");
        let opts = options(&mut r, &dir);
        let expr = types_step(
            &mut r,
            &names,
            &format!("Parquet.Document(File.Contents(\"{p}\"))"),
        );
        if let Some(d) = compare(&mut r, &expr, &opts, &mut taken)
            && !damage_unread(&path, &d)
            // (the damage is of a column by its name in the file, which another one may have since)
            && !(expr.contains("Table.RenameColumns(")
                && d.contains("not a valid Parquet file")
                && d.ends_with("packed   loads"))
        {
            failures.push(format!("seed {seed}: {expr}\n  {d}"));
        }
        std::fs::remove_file(&path).unwrap();
    }
    settle(&failures, taken, cases);
}

/// Whether what the evaluator refuses in difference `d` is the damage of a binary column: a model has no
/// such column, so the packed load does not read it (`Reader::open_some`) and goes on to the next ones.
fn damage_unread(path: &std::path::Path, d: &str) -> bool {
    let caps = super::lib::parquet::caps(&crate::Limits::default());
    let file = bicraft_parquet::FileSource::open(path).unwrap();
    let left = bicraft_parquet::Reader::open_some(file, &caps, &super::lib::parquet::loaded)
        .map_or_else(|_| Vec::new(), |r| r.left());
    let slow = d.split("\n  packed ").next().unwrap_or_default();
    left.iter().any(|n| slow.contains(&format!("column '{n}': ")))
}

/// A field of a CSV file.
fn field(r: &mut Rng, kind: u64) -> String {
    let n = (r.next() >> 8) as i64;
    let sign = if r.chance(30) { "-" } else { "" };
    let s = match (kind, r.below(12)) {
        (_, 0) => String::new(),
        (_, 1) => r.pick(TEXTS).replace(['\0', '\n'], "_"),
        (0, 2) => r
            .pick(&[
                "9223372036854775807",
                "-9223372036854775808",
                "9223372036854775808",
                "9007199254740993",
                "+5",
                "00012",
                " 12",
                "12 ",
            ])
            .into(),
        (0, _) => format!("{sign}{}", n % 2_000),
        (1, 2) => r
            .pick(&[
                "922337203685477.5807",
                "922337203685477.5808",
                "0.00005",
                "0.00015",
                "2.00005",
                "-0.00005",
                "-0",
                "-0.0",
                "1.",
                ".5",
                "1e-7",
                "1E5",
                "1,234.5",
                "1 234,5",
            ])
            .into(),
        (1, _) => format!("{sign}{}.{}", n % 5_000, (r.next() >> 9) % 1_000_000),
        (2, 2) => r
            .pick(&[
                "1899-12-30",
                "1899-12-31",
                "1900-02-28",
                "1900-03-01",
                "0001-01-01",
                "9999-12-31",
                "2024-02-30",
                "2023-02-29",
                "2024-2-3",
                "2024-01-05T10:20:30",
                "2024-01-05 23:59:59.999",
                "0099-12-31",
                "0100-01-01",
            ])
            .into(),
        (2, _) => format!(
            "{:04}-{:02}-{:02}",
            1880 + n % 200,
            1 + r.below(12),
            1 + r.below(28)
        ),
        (3, _) => r.pick(&["true", "false", "TRUE", "False", "1", "0"]).into(),
        _ => r.pick(TEXTS).replace(['\0', '\n'], "_"),
    };
    if r.chance(6) { format!("\"{s}\"") } else { s }
}

#[test]
fn a_csv_file_packed_is_the_one_read_value_by_value() {
    let cases = var("BICRAFT_FUZZ_CASES", 200);
    let start = var("BICRAFT_FUZZ_SEED", 0xC5F0_0001);
    let dir = TempDir::new("same-csv");
    let mut failures = Vec::new();
    let mut taken = 0;
    for case in 0..cases {
        let seed = start.wrapping_add(case);
        let mut r = Rng(seed);
        let rows = r.pick(&[0u64, 1, 7, 64, 65, 300]);
        let kinds: Vec<u64> = (0..1 + r.below(4)).map(|_| r.below(5)).collect();
        let delim = r.pick(&[",", ";", "\t"]);
        let end = r.pick(&["\n", "\r\n"]);
        let names: Vec<String> = (0..kinds.len()).map(|i| format!("C{i}")).collect();
        let mut text = names.join(delim);
        text.push_str(end);
        for _ in 0..rows {
            let mut fields: Vec<String> = kinds.iter().map(|k| field(&mut r, *k)).collect();
            match r.below(60) {
                0 => fields.push("more".into()),
                1 => fields.truncate(1),
                2 => fields[0].insert(0, '"'),
                _ => {}
            }
            text.push_str(&fields.join(delim));
            text.push_str(end);
        }
        let mut bytes = text.into_bytes();
        if r.chance(10) {
            let at = r.below(bytes.len() as u64) as usize;
            bytes[at] = r.next() as u8;
        }
        let path = dir.join(format!("f{case}.csv"));
        std::fs::write(&path, bytes).unwrap();
        let p = path.to_string_lossy().replace('\\', "/");
        let opts = options(&mut r, &dir);
        let quote = r.pick(&["QuoteStyle.None", "QuoteStyle.Csv"]);
        let source = format!(
            "Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\"), [Delimiter = \"{}\", Columns = {}, \
             Encoding = {}, QuoteStyle = {quote}]), [PromoteAllScalars = true])",
            delim.replace('\t', "#(tab)"),
            names.len(),
            r.pick(&[65001, 1252]),
        );
        let expr = types_step(&mut r, &names, &source);
        if let Some(d) = compare(&mut r, &expr, &opts, &mut taken) {
            failures.push(format!("seed {seed}: {expr}\n  {d}"));
        }
        std::fs::remove_file(&path).unwrap();
    }
    settle(&failures, taken, cases);
}

/// Steps that only choose, order, rename or type columns leave the file read by columns, whatever their
/// number and their order.
#[test]
fn steps_on_whole_columns_leave_a_file_read_by_columns() {
    let dir = TempDir::new("whole-columns");
    let mut text = String::from("C0,C1,C2\n");
    let whole = |n: &str, by: i64| Pq::int64(n, (0..100).map(|i| (i % 9 != 4).then_some(i * by)).collect());
    let f = File::new().group_rows(40);
    let f = f
        .column(whole("C0", 1))
        .column(whole("C1", -7))
        .column(whole("C2", 3));
    for i in 0..100 {
        text.push_str(&format!("{i},x{},{}.5\n", i % 7, i * 3));
    }
    std::fs::write(dir.join("f.parquet"), f.to_bytes()).unwrap();
    std::fs::write(dir.join("f.csv"), text).unwrap();
    let path = |name: &str| dir.join(name).to_string_lossy().replace('\\', "/");
    let sources = [
        format!("Parquet.Document(File.Contents(\"{}\"))", path("f.parquet")),
        format!(
            "Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]))",
            path("f.csv")
        ),
    ];
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let of = |steps: &[&str], source: &str| {
        let over = |made: String, step: &&str| step.replace('@', &made);
        steps.iter().fold(source.to_string(), over)
    };
    let rename = "Table.RenameColumns(@, {{\"C0\", \"C1\"}, {\"C1\", \"C0\"}, {\"C2\", \"Amount\"}})";
    let order = "Table.ReorderColumns(@, {\"C1\", \"C0\"})";
    let types = "Table.TransformColumnTypes(@, {{\"C1\", type text}})";
    let again = "Table.TransformColumnTypes(@, {{\"Amount\", type text}, {\"C1\", type text}})";
    let keep = "Table.SelectColumns(@, {\"Amount\", \"C1\"})";
    let drop = "Table.RemoveColumns(@, {\"C1\"})";
    for steps in [
        &[rename][..],
        &[order],
        &[types, order, rename],
        &[rename, types, order, again],
        &[order, rename, again, keep],
        &[drop, "Table.RenameColumns(@, {\"C2\", \"C1\"})", types],
    ] {
        for source in &sources {
            let expr = of(steps, source);
            let mut taken = 0;
            let fast = packed(&expr, &opts, None, &mut taken);
            assert!(fast.is_ok() && taken == 1, "{expr}: {:?}", fast.err());
            assert_eq!(difference(&by_value(&expr, &opts, None), &fast), None, "{expr}");
        }
    }
    // what a step says of a column that is not there, or typed twice, is the evaluator's to say
    for steps in [
        &["Table.RenameColumns(@, {\"C9\", \"C8\"})"][..],
        &["Table.RenameColumns(@, {\"C0\", \"C1\"})"],
        &[types, "Table.TransformColumnTypes(@, {{\"C1\", type any}})"],
    ] {
        for source in &sources {
            let expr = of(steps, source);
            let mut taken = 0;
            let fast = packed(&expr, &opts, None, &mut taken);
            assert_eq!(taken, 0, "{expr}");
            assert_eq!(difference(&by_value(&expr, &opts, None), &fast), None, "{expr}");
        }
    }
}

/// Files put one after the other by `Table.Combine`, of columns that are the same more often than not, typed
/// in each table or after them all.
#[test]
fn files_combined_and_packed_are_those_read_value_by_value() {
    let cases = var("BICRAFT_FUZZ_CASES", 150);
    let start = var("BICRAFT_FUZZ_SEED", 0xC03B_0001);
    let dir = TempDir::new("same-combined");
    let mut failures = Vec::new();
    let mut taken = 0;
    for case in 0..cases {
        let seed = start.wrapping_add(case);
        let mut r = Rng(seed);
        let names: Vec<String> = (0..1 + r.below(3)).map(|i| format!("C{i}")).collect();
        let csv = r.chance(50);
        let of = |r: &mut Rng| -> Vec<String> { names.iter().map(|_| r.pick(STEPS).to_string()).collect() };
        let types = of(&mut r);
        let inside = r.chance(50);
        let typed = |source: &str, types: &[String]| {
            let ops = names.iter().zip(types).map(|(n, t)| format!("{{\"{n}\", {t}}}"));
            let ops: Vec<String> = ops.collect();
            format!("Table.TransformColumnTypes({source}, {{{}}})", ops.join(", "))
        };
        let mut steps = Vec::new();
        let mut paths = Vec::new();
        // (short ones are read side by side)
        let files = r.pick(&[4, 12]);
        for k in 0..1 + r.below(files) {
            let rows = r.pick(&[0usize, 1, 9, 70, 300]);
            let mut own = names.clone();
            if r.chance(4) {
                own.reverse();
            }
            let path = dir.join(format!("f{case}-{k}"));
            let p = path.to_string_lossy().replace('\\', "/");
            let source = if csv {
                let mut text = own.join(",") + "\n";
                for _ in 0..rows {
                    let fields: Vec<String> = (0..own.len()).map(|i| field(&mut r, i as u64 % 5)).collect();
                    text.push_str(&(fields.join(",") + "\n"));
                }
                std::fs::write(&path, text).unwrap();
                format!(
                    "Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\"), [Delimiter = \",\", Encoding = 65001]))"
                )
            } else {
                let mut f = File::new().group_rows(r.pick(&[33, 1000]));
                for n in &own {
                    f = f.column(column(&mut r, n, rows));
                }
                std::fs::write(&path, f.to_bytes()).unwrap();
                format!("Parquet.Document(File.Contents(\"{p}\"))")
            };
            paths.push(path);
            // now and then one table has types of its own
            let own_types = if r.chance(4) { of(&mut r) } else { types.clone() };
            let source = if inside {
                typed(&source, &own_types)
            } else {
                source
            };
            steps.push(format!("    T{k} = {source}"));
        }
        let all: Vec<String> = (0..steps.len()).map(|k| format!("T{k}")).collect();
        let mut last = format!("Table.Combine({{{}}})", all.join(", "));
        if !inside && r.chance(95) {
            last = typed(&last, &types);
        }
        let mut names = names.clone();
        if r.chance(20) {
            (names, last) = renamed(&mut r, &names, &last);
        }
        if r.chance(20) {
            (names, last) = reordered(&mut r, &names, &last);
        }
        let last = choice(&mut r, &names, last).1;
        let expr = format!("let\n{},\n    Source = {last}\nin\n    Source", steps.join(",\n"));
        let opts = options(&mut r, &dir);
        if let Some(d) = compare(&mut r, &expr, &opts, &mut taken) {
            failures.push(format!("seed {seed}: {expr}\n  {d}"));
        }
        for path in paths {
            std::fs::remove_file(&path).unwrap();
        }
    }
    settle(&failures, taken, cases);
}

/// Whether the failures and the loads packed are what `cases` cases must give.
fn settle(failures: &[String], taken: usize, cases: u64) {
    println!("{taken} loads packed in {cases} cases");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures[..failures.len().min(12)].join("\n")
    );
    assert!(taken as u64 * 2 > cases, "{taken} loads packed");
}

/// A value of a JSON record.
fn json_value(r: &mut Rng, kind: u64) -> String {
    let t = field(r, kind);
    let t = t.trim_matches('"');
    // (what is not a number of JSON makes the document one that is refused: now and then)
    let number = t.parse::<f64>().is_ok() && !t.contains(['+', ' ', 'n', 'i', 'N']);
    let odd = t.starts_with('.') || t.ends_with('.') || t.trim_start_matches('-').starts_with("00");
    match r.below(40) {
        0 => "null".into(),
        1 => r.pick(&["true", "false"]).into(),
        2 => r
            .pick(&[
                "1e400",
                "-1e400",
                "1e-400",
                "0e0",
                "-0",
                "1E+2",
                "123456789012345678901234567890",
            ])
            .into(),
        3 => r
            .pick(&[
                "\"\\u0000\"",
                "\"\\ud83d\\ude00\"",
                "\"}, {\"",
                "\"a\\nb\"",
                "\"\\u00A0y\"",
            ])
            .into(),
        4..=30 if number && (!odd || r.chance(2)) => t.into(),
        _ => format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

#[test]
fn a_json_file_packed_is_the_one_read_value_by_value() {
    let cases = var("BICRAFT_FUZZ_CASES", 150);
    let start = var("BICRAFT_FUZZ_SEED", 0x1505_0001);
    let dir = TempDir::new("same-json");
    let mut failures = Vec::new();
    let mut taken = 0;
    for case in 0..cases {
        let seed = start.wrapping_add(case);
        let mut r = Rng(seed);
        let rows = r.pick(&[1u64, 7, 64, 65, 300]);
        let kinds: Vec<u64> = (0..1 + r.below(4)).map(|_| r.below(5)).collect();
        let names: Vec<String> = (0..kinds.len()).map(|i| format!("C{i}")).collect();
        let (comma, colon) = r.pick(&[(",", ":"), (", ", ": "), (" ,\n  ", " : ")]);
        let odd = r.chance(15);
        let mut records = Vec::new();
        for row in 0..rows {
            let mut fields: Vec<String> = (names.iter().zip(&kinds))
                .map(|(n, k)| format!("\"{n}\"{colon}{}", json_value(&mut r, *k)))
                .collect();
            if r.chance(10) {
                fields.reverse();
            }
            match r.below(if odd && row > 0 { 60 } else { 300 }) {
                0 => fields.push(format!("\"more\"{colon}1")),
                1 => fields.push(format!("\"C0\"{colon}2")),
                2 if odd => fields.truncate(1),
                3 if odd => fields.push(format!("\"C0\"{colon}[1]")),
                _ => {}
            }
            records.push(format!("{{{}}}", fields.join(comma)));
        }
        let mut bytes = format!("[{}]", records.join(comma)).into_bytes();
        if r.chance(10) {
            let at = r.below(bytes.len() as u64) as usize;
            bytes[at] = r.next() as u8;
        }
        let path = dir.join(format!("f{case}.json"));
        std::fs::write(&path, bytes).unwrap();
        let p = path.to_string_lossy().replace('\\', "/");
        let opts = options(&mut r, &dir);
        let source = format!("Table.FromRecords(Json.Document(File.Contents(\"{p}\")))");
        let expr = typed(&mut r, &names, &source);
        if let Some(d) = compare(&mut r, &expr, &opts, &mut taken) {
            failures.push(format!("seed {seed}: {expr}\n  {d}"));
        }
        std::fs::remove_file(&path).unwrap();
    }
    settle(&failures, taken, cases);
}

/// A cell of a worksheet at `at` whose column holds values of `kind`.
fn sheet_cell(r: &mut Rng, kind: u64, at: &str) -> String {
    let n = (r.next() >> 8) as i64;
    let sign = if r.chance(30) { "-" } else { "" };
    let number = |v: String, style: &str| format!("<c r=\"{at}\"{style}><v>{v}</v></c>");
    match (kind, r.below(14)) {
        (_, 0) => String::new(),
        (_, 1) => tests_fastexcel::cell(&mut tests_fastexcel::Rng(r.next() | 1), 0, 0, false).replacen(
            "<c",
            &format!("<c r=\"{at}\""),
            1,
        ),
        (0, _) => number(format!("{sign}{}", n % 2_000), ""),
        (1, 2) => {
            let v = r.pick(&[
                "922337203685477.5807",
                "922337203685477.5808",
                "0.00005",
                "0.00015",
                "2.00005",
                "0.30000000000000004",
                "1.7976931348623157E+308",
                "4.9E-324",
                "-0",
                "9007199254740993",
                "1E+400",
            ]);
            number(v.into(), "")
        }
        (1, _) => number(format!("{sign}{}.{}", n % 5_000, (r.next() >> 9) % 1_000_000), ""),
        (2, 2) => {
            let v = r.pick(&[
                "0",
                "1",
                "59",
                "60",
                "61",
                "60.5",
                "2958465",
                "2958466",
                "2958465.99999",
                "-1",
            ]);
            number(v.into(), " s=\"1\"")
        }
        (2, 3) => number(
            format!("{}.{}", 40_000 + n % 9_000, (r.next() >> 9) % 100_000),
            " s=\"2\"",
        ),
        (2, _) => number(format!("{}", 100 + n % 60_000), " s=\"1\""),
        (3, _) => format!("<c r=\"{at}\" t=\"b\"><v>{}</v></c>", n % 2),
        (_, 2..=6) => {
            let i = r.below(tests_fastexcel::SHARED.len() as u64);
            format!("<c r=\"{at}\" t=\"s\"><v>{i}</v></c>")
        }
        _ => {
            let t = r.pick(TEXTS).replace('\0', "_");
            let tag = r.pick(&["str", "inlineStr"]);
            match tag {
                "str" => format!("<c r=\"{at}\" t=\"str\"><v>{t}</v></c>"),
                _ => format!("<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{t}</t></is></c>"),
            }
        }
    }
}

#[test]
fn a_workbook_packed_is_the_one_read_value_by_value() {
    let cases = var("BICRAFT_FUZZ_CASES", 150);
    let start = var("BICRAFT_FUZZ_SEED", 0xE8CE_0001);
    let dir = TempDir::new("same-xlsx");
    let mut failures = Vec::new();
    let mut taken = 0;
    for case in 0..cases {
        let seed = start.wrapping_add(case);
        let mut r = Rng(seed);
        let rows = r.pick(&[0usize, 1, 7, 39, 41, 90, 200]);
        let kinds: Vec<u64> = (0..1 + r.below(4)).map(|_| r.below(5)).collect();
        let (top, left) = r.pick(&[(1usize, 0usize), (1, 0), (3, 2)]);
        let at = |row: usize, c: usize| format!("{}{}", tests_fastexcel::col_name(left + c), top + row);
        let names: Vec<String> = (0..kinds.len()).map(|i| format!("C{i}")).collect();
        let mut xml = format!("<row r=\"{top}\">");
        for (c, n) in names.iter().enumerate() {
            xml.push_str(&format!(
                "<c r=\"{}\" t=\"inlineStr\"><is><t>{n}</t></is></c>",
                at(0, c)
            ));
        }
        xml.push_str("</row>");
        for row in 1..=rows {
            if r.chance(4) {
                continue;
            }
            xml.push_str(&format!("<row r=\"{}\">", top + row));
            for (c, k) in kinds.iter().enumerate() {
                xml.push_str(&sheet_cell(&mut r, *k, &at(row, c)));
            }
            if r.below(400) == 0 {
                xml.push_str(&format!("<c r=\"{}\"><v>1</v></c>", at(row, kinds.len())));
            }
            xml.push_str("</row>");
        }
        if r.chance(6) {
            // (between two tokens or inside one)
            let cut = r.below(xml.len() as u64) as usize;
            xml = xml
                .chars()
                .enumerate()
                .filter(|(i, _)| *i != cut)
                .map(|(_, c)| c)
                .collect();
        }
        let last = at(r.below(rows as u64 + 3) as usize, kinds.len() - 1);
        let table = r.chance(30);
        let sheet = tests_fastexcel::SheetSpec {
            name: "S".into(),
            rows: xml,
            tables: if table {
                vec![("T".into(), format!("{}:{last}", at(0, 0)))]
            } else {
                Vec::new()
            },
        };
        let path = dir.join(format!("f{case}.xlsx"));
        std::fs::write(
            &path,
            tests_fastexcel::xlsx(&[sheet], tests_fastexcel::SHARED, r.chance(20)),
        )
        .unwrap();
        let p = path.to_string_lossy().replace('\\', "/");
        let opts = options(&mut r, &dir);
        let headers = if !table && r.chance(20) { "true" } else { "null" };
        let promote = (!table && headers == "null").then_some("[PromoteAllScalars=true]");
        let key = if table {
            "[Item=\"T\",Kind=\"Table\"]"
        } else {
            "[Item=\"S\",Kind=\"Sheet\"]"
        };
        let item = tests_fastexcel::query(&p, headers, key, promote, &[], None);
        // (the type step is of the query itself: the fast path reads the steps of one `let`)
        let expr = match typed(&mut r, &names, "Last") {
            t if t == "Last" => item.clone(),
            t => {
                let (steps, last) = item.rsplit_once("\nin\n    ").unwrap();
                format!(
                    "{steps},\n    Typed = {}\nin\n    Typed",
                    t.replacen("(Last", &format!("({last}"), 1)
                )
            }
        };
        if let Some(d) = compare(&mut r, &expr, &opts, &mut taken) {
            failures.push(format!("seed {seed}: {expr}\n  {d}"));
        }
        std::fs::remove_file(&path).unwrap();
    }
    settle(&failures, taken, cases);
}

/// Loads `file` with the query `steps` gives, both ways.
fn both(file: &File, steps: impl Fn(&str) -> String) -> (Loaded, Loaded) {
    let dir = TempDir::new("same-named");
    let path = dir.join("f.parquet");
    std::fs::write(&path, file.to_bytes()).unwrap();
    let p = path.to_string_lossy().replace('\\', "/");
    let expr = steps(&format!("Parquet.Document(File.Contents(\"{p}\"))"));
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    (by_value(&expr, &opts, None), packed(&expr, &opts, None, &mut 0))
}

/// The type of an untyped column comes from all its values: read row group by row group, whole
/// numbers were kept as such where a later group holds fractions, and a first group of blanks
/// made the column text.
#[test]
fn an_untyped_column_is_typed_by_all_its_row_groups() {
    let day = |c: Pq| c.logical(Logical::Date);
    let file = File::new()
        .group_rows(2)
        .column(Pq::double("Size", [1.0, 2.0, 2.5, 3.0].map(Some).to_vec()))
        .column(day(Pq::int32("Day", vec![None, None, Some(1), Some(2)])));
    let (slow, fast) = both(&file, |s| {
        format!("Table.TransformColumnTypes({s}, {{{{\"Size\", type any}}, {{\"Day\", type any}}}})")
    });
    assert_eq!(difference(&slow, &fast), None);
    let types: Vec<DataType> = fast.unwrap().iter().map(|(_, t, _)| *t).collect();
    assert_eq!(types, [DataType::Double, DataType::DateTime]);
}

#[test]
fn a_file_with_two_columns_of_one_name_is_refused_in_the_evaluators_words() {
    let column = || Pq::int32("Id", vec![Some(1)]);
    let file = File::new().column(column()).column(column());
    let (slow, fast) = both(&file, str::to_string);
    assert!(slow.is_err(), "{slow:?}");
    assert_eq!(difference(&slow, &fast), None);
}

/// A cell right of a sheet's header adds a column. When rows had already gone to the load without
/// it, a model that has that column refused them, and the refresh failed, where the evaluator
/// gives the column to every row.
#[test]
fn a_sheet_widened_after_its_first_rows_were_taken_loads() {
    let mut xml = String::from("<row r=\"1\"><c r=\"A1\" t=\"str\"><v>Id</v></c></row>");
    for row in 2..=100 {
        xml.push_str(&format!("<row r=\"{row}\"><c r=\"A{row}\"><v>{row}</v></c>"));
        if row == 90 {
            xml.push_str("<c r=\"B90\"><v>7</v></c>");
        }
        xml.push_str("</row>");
    }
    let sheet = tests_fastexcel::SheetSpec {
        name: "S".into(),
        rows: xml,
        tables: Vec::new(),
    };
    let dir = TempDir::new("same-wider");
    let path = dir.join("f.xlsx");
    std::fs::write(&path, tests_fastexcel::xlsx(&[sheet], &[], false)).unwrap();
    let p = path.to_string_lossy().replace('\\', "/");
    let expr = format!(
        "Table.TransformColumnTypes(Table.PromoteHeaders(Excel.Workbook(File.Contents(\"{p}\"), null, true)\
         {{[Item=\"S\",Kind=\"Sheet\"]}}[Data]), {{{{\"Id\", Int64.Type}}}})"
    );
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let names = [
        ("Id".to_string(), DataType::Int64),
        ("Column2".to_string(), DataType::Int64),
    ];
    let cols = declared(&mut Rng(1), &names, 0);
    let slow = by_value(&expr, &opts, Some(&cols));
    assert_eq!(slow.as_ref().map(|t| t[1].2[88].clone()), Ok(CellValue::Int(7)));
    assert_eq!(
        difference(&slow, &packed(&expr, &opts, Some(&cols), &mut 0)),
        None
    );
}
