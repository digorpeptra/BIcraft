//! Test-only: random Power Query queries over tables of a real database give, folded into its SQL,
//! what they give over the same rows imported (`Table.Buffer`). The values, their types and the
//! order a sort gives are compared; the SQL sent is shown for a query that differs.
//!
//! Not a crate: the live test of each SQL connector includes this file with a `#[path]` attribute
//! (as [`tempdir.rs`](tempdir.rs)), gives a [`Server`] that runs its statements, and calls
//! [`check`]. The tables are made to be difficult: blanks, empty texts, trailing spaces, accents
//! and cases, dates before 1900, date-times with fractions, decimals of 38 digits, 64-bit whole
//! numbers, doubles that are no number.
//!
//! `BICRAFT_FOLD_TEST_CASES` (300 by default), `BICRAFT_FOLD_TEST_SEED` and `BICRAFT_FOLD_TEST_CASE`
//! (one case alone, its queries printed) run more, others, or one again.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::fmt::Write as _;

use bicraft_data::m::folding::{Folding, probe};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, DateKind, SourceOptions, TableData};

/// The dialect the tables are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Postgres,
    MySql,
    MariaDb,
    ClickHouse,
    Trino,
    SqlServer,
    Db2,
    /// Spark SQL.
    Spark,
    /// HiveQL.
    Hive,
    Impala,
    Oracle,
    Exasol,
    /// A database file BIcraft reads itself: nothing folds ([`dialogs`] alone).
    Sqlite,
    DuckDb,
}

/// A database whose test tables this module drops, creates, reads and drops again.
pub struct Server<'a> {
    pub dialect: Dialect,
    /// Its connector allowed, with its credentials.
    pub options: SourceOptions,
    /// The M expression of the connector call.
    pub source: String,
    /// The M text that reads the table of that name from `Source`.
    pub table: &'a dyn Fn(&str) -> String,
    /// The table as a statement names it.
    pub name: &'a dyn Fn(&str) -> String,
    /// Runs one statement.
    pub run: &'a dyn Fn(&str),
}

/// A small generator (splitmix64): the same queries on every run of one seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n.max(1)).unwrap()).unwrap()
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
}

/// What a column holds, for the steps that may use it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// Whole numbers, one per row.
    Id,
    Whole,
    /// Doubles whose sums are exact in any order.
    Real,
    /// Doubles that are not: large, small, no number.
    Odd,
    Decimal,
    Text,
    Date,
    Stamp,
    Zoned,
    Time,
    Logical,
}

impl Kind {
    fn number(self) -> bool {
        matches!(
            self,
            Kind::Id | Kind::Whole | Kind::Real | Kind::Odd | Kind::Decimal
        )
    }
}

/// A value of a test table, as text of its type (`None`: NULL).
type Cell = Option<String>;

/// A column of the test tables: its name, its kind, its type (none: the dialect has no such type)
/// and the values it draws from.
struct Column {
    name: &'static str,
    kind: Kind,
    ty: Option<&'static str>,
    pool: Vec<String>,
}

const TEXTS: &[&str] = &[
    "",
    " ",
    "a",
    "A",
    "a ",
    " a",
    "ab",
    "aB",
    "é",
    "É",
    "e\u{301}",
    "ß",
    "ss",
    "SS",
    "straße",
    "i",
    "I",
    "İ",
    "ı",
    "ﬁ",
    "fi",
    "😀",
    "\u{FFFD}",
    "\u{E000}",
    "a\tb",
    "a\nb",
    "O'Brien",
    "a\"b",
    "a\\b",
    "\\",
    "%",
    "_",
    "a%",
    "1",
    "01",
    "1.0",
    "1e3",
    "-1",
    "true",
    "2023-01-05",
    "null",
    "\u{a0}",
    "a\u{a0}",
    "a\u{200b}",
    "Æ",
    "ae",
    "ｗｉｄｅ",
    "wide",
    "ひ",
    "ヒ",
    "N'x'",
    "--x;",
    "a  ",
];

const DATES: &[&str] = &[
    "0001-01-01",
    "1582-10-04",
    "1582-10-15",
    "1752-09-14",
    "1899-12-29",
    "1899-12-30",
    "1899-12-31",
    "1900-01-01",
    "1900-02-28",
    "1900-03-01",
    "1969-12-31",
    "1970-01-01",
    "2000-02-29",
    "2023-01-05",
    "2023-12-31",
    "2024-01-01",
    "2024-02-29",
    "9999-12-31",
];

/// No two of one millisecond: a value is read to the millisecond, and a source sorts by all its
/// digits (docs/formats/data-sources.md, *Query folding*).
const TIMES: &[&str] = &[
    "00:00:00",
    "00:00:00.0015",
    "11:59:59.999999",
    "12:00:00",
    "12:30:15.25",
    "23:59:59.998",
    "23:59:59.999999",
];

/// 64-bit whole numbers. No two are one double: M compares numbers as doubles and a source exactly
/// (docs/formats/data-sources.md, *Query folding*), so a key on such a pair is not comparable.
const WHOLES: &[&str] = &[
    "-9223372036854775808",
    "-9007199254740994",
    "-9007199254740991",
    "-2147483649",
    "-5",
    "0",
    "3",
    "5",
    "9007199254740991",
    "9007199254740993",
    "9007199254740995",
    "9223372036854774784",
    "9223372036854775807",
];

const DECIMALS: &[&str] = &[
    "0",
    "5",
    "5.0000000001",
    "4.9999999999",
    "-5",
    "0.0000000001",
    "-0.0000000001",
    "0.1",
    "123.4567",
    "9999999999999999999999999999.9999999999",
    "-9999999999999999999999999999.9999999999",
    "9007199254740992.0000000001",
    "9007199254740995",
    "1234567890123456.7890123456",
];

/// 38 digits, the largest .NET decimal and one past it (each a double of its own).
const HUGE: &[&str] = &[
    "0",
    "5",
    "-1",
    "99999999999999999999999999999999999999",
    "-99999999999999999999999999999999999999",
    "79228162514264337593543950335",
    "79228162514274337593543950335",
    "9007199254740993",
    "12345678901234567890123456789012345678",
    "9223372036854775808",
];

fn strings(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_string()).collect()
}

impl Dialect {
    /// The type of the column `name`.
    fn ty(self, name: &str) -> Option<&'static str> {
        use Dialect::*;
        let (pg, my, ch, tr, ms) = match name {
            "id" => ("integer", "int", "Int32", "integer", "int"),
            "n" => ("integer", "int", "Nullable(Int32)", "integer", "int"),
            "s" => ("smallint", "smallint", "Nullable(Int16)", "smallint", "smallint"),
            "big" => ("bigint", "bigint", "Nullable(Int64)", "bigint", "bigint"),
            "d" | "x" => (
                "double precision",
                "double",
                "Nullable(Float64)",
                "double",
                "float",
            ),
            "f" => ("real", "float", "Nullable(Float32)", "real", "real"),
            "m" => (
                "numeric(19,4)",
                "decimal(19,4)",
                "Nullable(Decimal(19,4))",
                "decimal(19,4)",
                "decimal(19,4)",
            ),
            "w" => (
                "numeric(38,10)",
                "decimal(38,10)",
                "Nullable(Decimal(38,10))",
                "decimal(38,10)",
                "decimal(38,10)",
            ),
            "h" => (
                "numeric(38,0)",
                "decimal(38,0)",
                "Nullable(Decimal(38,0))",
                "decimal(38,0)",
                "decimal(38,0)",
            ),
            // the text of the database's default collation
            "t" => (
                "text",
                "varchar(200)",
                "Nullable(String)",
                "varchar",
                "nvarchar(200)",
            ),
            // text compared by its code points
            "e" => (
                "varchar(200) COLLATE \"C\"",
                "varchar(200) COLLATE utf8mb4_bin",
                "LowCardinality(Nullable(String))",
                "varchar(200)",
                "nvarchar(200) COLLATE Latin1_General_100_BIN2",
            ),
            "c" => (
                "char(12)",
                "char(12)",
                "Nullable(FixedString(40))",
                "char(12)",
                "nchar(12)",
            ),
            "day" => ("date", "date", "Nullable(Date32)", "date", "date"),
            "at" => (
                "timestamp",
                "datetime(6)",
                "Nullable(DateTime64(6))",
                "timestamp(6)",
                "datetime2(7)",
            ),
            "az" => (
                "timestamptz",
                "",
                "",
                "timestamp(6) with time zone",
                "datetimeoffset(7)",
            ),
            "tm" => ("time", "time(6)", "", "time(6)", "time(7)"),
            "ok" => ("boolean", "tinyint(1)", "Nullable(Bool)", "boolean", "bit"),
            other => panic!("no type for {other}"),
        };
        let ty = match self {
            Postgres => pg,
            MySql | MariaDb => my,
            ClickHouse => ch,
            Trino => tr,
            SqlServer => ms,
            // of the same names
            Db2 | Sqlite | Spark | Hive | Impala | Oracle | Exasol => tr,
            DuckDb => pg,
        };
        // (at most 31 digits; a text's length is in bytes; `TIME` holds whole seconds)
        let db2 = match name {
            "s" | "n" | "id" | "big" | "f" | "m" | "day" => ty,
            "d" | "x" => "double",
            "w" => "decimal(31,10)",
            "h" => "decimal(31,0)",
            "t" | "e" => "varchar(800)",
            "c" => "char(12)",
            "at" => "timestamp(6)",
            "tm" => "time",
            "ok" => "boolean",
            _ => "",
        };
        let sqlite = match name {
            "id" | "n" | "s" | "big" | "ok" | "day" => ty,
            "d" | "x" | "f" => "real",
            "m" => "numeric(19,4)",
            "t" | "e" | "c" => "text",
            "at" => "datetime",
            _ => "",
        };
        let spark = match name {
            "id" | "n" | "s" | "big" | "m" | "w" | "h" | "d" | "x" | "day" | "ok" | "e" | "c" => ty,
            "f" => "float",
            "t" => "string",
            "at" => "timestamp",
            _ => "",
        };
        // (23ai; the names are quoted as the other servers', and an empty text is a NULL)
        let oracle = match name {
            "id" | "n" => "number(10)",
            "s" => "number(5)",
            "big" => "number(19)",
            "d" | "x" => "binary_double",
            "f" => "binary_float",
            "m" => "number(19,4)",
            "w" => "number(38,10)",
            "h" => "number(38)",
            "t" | "e" => "varchar2(800)",
            "c" => "char(12 char)",
            "day" => "date",
            "at" => "timestamp(6)",
            "az" => "timestamp(6) with time zone",
            _ => "",
        };
        // (36 digits at most; an empty text is a NULL)
        let exasol = match name {
            "id" | "n" => "decimal(10,0)",
            "s" => "decimal(5,0)",
            "big" => "decimal(19,0)",
            "d" | "x" => "double",
            "m" => "decimal(19,4)",
            "w" => "decimal(36,10)",
            "h" => "decimal(36,0)",
            "t" | "e" => "varchar(200) utf8",
            "c" => "char(12) utf8",
            "day" => "date",
            "at" => "timestamp(6)",
            "ok" => "boolean",
            _ => "",
        };
        // a type that keeps every code point as it is, compared as each server compares by default
        Some(match (self, name) {
            (MySql, "e") => "varchar(200) COLLATE utf8mb4_0900_bin",
            // `a` and `A` are equal there
            (Postgres, "e") => "varchar(200) COLLATE public.bicraft_fold_ci",
            (Db2, _) => db2,
            (Spark | Hive | Impala, _) => spark,
            (Oracle, _) => oracle,
            (Exasol, _) => exasol,
            (Sqlite, _) => sqlite,
            (DuckDb, "t" | "e" | "c") => "varchar",
            _ => ty,
        })
        .filter(|t| !t.is_empty())
    }

    /// Whether a sum of decimals of 38 digits has a type of its own: past it SQL Server and Trino
    /// give an error (docs/formats/data-sources.md, *Query
    /// folding*).
    fn sums_38_digits(self) -> bool {
        use Dialect::*;
        matches!(self, Postgres | MySql | MariaDb | ClickHouse)
    }

    /// Whether this source answers the whole of `d`, where it is known.
    fn folds(self, d: &Dialog) -> Option<bool> {
        use Dialect::*;
        match self {
            Postgres | MySql | MariaDb | SqlServer => d.folds.map(|f| f && !d.but.contains(&self)),
            // its rows are read here
            Sqlite | DuckDb => Some(false),
            ClickHouse | Trino | Db2 | Spark | Hive | Impala | Oracle | Exasol => None,
        }
    }

    /// Whether the rows of a table come in another order each time it is read.
    fn scatters(self) -> bool {
        use Dialect::*;
        matches!(self, ClickHouse | Trino | Spark | Hive | Impala)
    }

    /// Whether the column `name` of this dialect may hold `v`.
    fn holds(self, name: &str, v: &str) -> bool {
        use Dialect::*;
        let year = || v.get(..4).and_then(|y| y.parse::<i32>().ok()).unwrap_or(0);
        match (self, name) {
            (Db2, "w" | "h") => {
                let digits = v.trim_start_matches('-').split('.').next().map_or(0, str::len);
                digits <= if name == "w" { 21 } else { 31 }
            }
            (Exasol, "w" | "h") => {
                let digits = v.trim_start_matches('-').split('.').next().map_or(0, str::len);
                digits <= if name == "w" { 26 } else { 36 }
            }
            (Db2, "tm") => !v.contains('.'),
            (MySql | MariaDb | SqlServer | Db2 | Sqlite | Exasol, "d" | "x") => {
                !matches!(v, "NaN" | "Infinity" | "-Infinity" | "-0")
            }
            // `Date32` and `DateTime64` hold the years 1900 to 2299
            (ClickHouse, "day" | "at") => (1900..2300).contains(&year()),
            (MySql | MariaDb, "day" | "at") => year() >= 1000,
            // its moments start there, its dates in the year 1
            (Impala, "at") => year() >= 1400,
            _ => true,
        }
    }

    /// The constant `v` of the column `name`.
    fn constant(self, name: &str, kind: Kind, v: &Cell) -> String {
        use Dialect::*;
        let Some(v) = v else {
            return "NULL".into();
        };
        match kind {
            Kind::Text => match self {
                Postgres => format!("E'{}'", v.replace('\\', "\\\\").replace('\'', "''")),
                MySql | MariaDb => {
                    let hex: String = v.bytes().map(|b| format!("{b:02X}")).collect();
                    format!("_utf8mb4 X'{hex}'")
                }
                ClickHouse => format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'")),
                Trino => format!("'{}'", v.replace('\'', "''")),
                Spark | Hive | Impala => format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'")),
                SqlServer => format!("N'{}'", v.replace('\'', "''")),
                Sqlite | DuckDb | Oracle | Exasol => format!("'{}'", v.replace('\'', "''")),
                // (its client reads a line break as a space)
                Db2 if v.is_empty() => "''".into(),
                Db2 => format!(
                    "UX'{}'",
                    v.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>()
                ),
            },
            Kind::Date | Kind::Stamp | Kind::Time | Kind::Zoned => match (self, kind) {
                (Trino | Spark | Hive | Oracle | Exasol, Kind::Date) => format!("DATE '{v}'"),
                (Trino, Kind::Time) => format!("TIME '{v}'"),
                (Trino | Spark | Hive | Oracle | Exasol, _) => format!("TIMESTAMP '{v}'"),
                (SqlServer, _) => format!("'{}'", v.replacen(' ', "T", 1).replace(' ', "")),
                (DuckDb, Kind::Zoned) => format!("'{}'", v.replace(" +", "+").replace(" -", "-")),
                _ => format!("'{v}'"),
            },
            Kind::Logical => match self {
                SqlServer => if v == "true" { "1" } else { "0" }.to_string(),
                _ => v.clone(),
            },
            Kind::Real | Kind::Odd => match self {
                Postgres | DuckDb => format!("'{v}'::float8"),
                Spark | Hive => format!("CAST('{v}' AS double)"),
                Oracle => match v.as_str() {
                    "NaN" => "binary_double_nan".into(),
                    "Infinity" => "binary_double_infinity".into(),
                    "-Infinity" => "-binary_double_infinity".into(),
                    v => format!("{v}d"),
                },
                Trino => match v.as_str() {
                    "NaN" => "nan()".into(),
                    "Infinity" => "infinity()".into(),
                    "-Infinity" => "-infinity()".into(),
                    v if name == "f" => format!("REAL '{v}'"),
                    v => format!("DOUBLE '{v}'"),
                },
                ClickHouse => format!("toFloat64('{}')", v.replace("Infinity", "inf")),
                _ => v.clone(),
            },
            Kind::Decimal => match self {
                Trino => format!("DECIMAL '{v}'"),
                ClickHouse => format!("'{v}'"),
                Spark | Hive => format!("{v}BD"),
                _ => v.clone(),
            },
            Kind::Id | Kind::Whole => match (self, v.as_str()) {
                // a literal's minus sign is applied after its digits are read
                (Trino, "-9223372036854775808") => "BIGINT '-9223372036854775808'".into(),
                _ => v.clone(),
            },
        }
    }
}

/// The columns of the first table (the third has the same).
fn columns(d: Dialect) -> Vec<Column> {
    let stamps: Vec<String> = DATES
        .iter()
        .flat_map(|day| [0, 1, 2, 4, 6].map(|t| format!("{day} {}", TIMES[t])))
        .collect();
    let zoned = |zone: &str| -> Vec<String> {
        // a moment whose UTC day is still in the calendar
        let within = |s: &&String| !s.starts_with("0001") && !s.starts_with("9999");
        stamps
            .iter()
            .filter(within)
            .map(|s| format!("{s} {zone}"))
            .collect()
    };
    let list = |name: &'static str, kind: Kind, pool: Vec<String>| Column {
        name,
        kind,
        ty: d.ty(name),
        pool: pool.into_iter().filter(|v| d.holds(name, v)).collect(),
    };
    vec![
        list("id", Kind::Id, Vec::new()),
        list(
            "n",
            Kind::Whole,
            strings(&["-3", "-1", "0", "1", "2", "3", "7", "2147483647", "-2147483648"]),
        ),
        list("s", Kind::Whole, strings(&["-32768", "32767", "0", "5", "2"])),
        list("big", Kind::Whole, strings(WHOLES)),
        list(
            "d",
            Kind::Real,
            strings(&["0.5", "1.5", "-0.25", "0", "3", "5", "-5", "1024.125"]),
        ),
        list(
            "x",
            Kind::Odd,
            strings(&[
                "0.1",
                "0.2",
                "0.3",
                "-0",
                "0",
                "1e300",
                "-1e300",
                "1e-300",
                "5",
                "NaN",
                "Infinity",
                "-Infinity",
                "9007199254740992",
                "0.30000000000000004",
            ]),
        ),
        list("f", Kind::Odd, strings(&["0.1", "0.5", "5", "16777216", "-2.7"])),
        list(
            "m",
            Kind::Decimal,
            strings(&[
                "0",
                "5",
                "5.0001",
                "-12.3456",
                "0.0001",
                "99999999999999.9999",
                "2.5",
            ]),
        ),
        list("w", Kind::Decimal, strings(DECIMALS)),
        list("h", Kind::Decimal, strings(HUGE)),
        list("t", Kind::Text, strings(TEXTS)),
        list("e", Kind::Text, strings(TEXTS)),
        list("c", Kind::Text, strings(&["a", "A", "a b", "é", "", "xyz", "É"])),
        list("day", Kind::Date, strings(DATES)),
        list("at", Kind::Stamp, stamps.clone()),
        list(
            "az",
            Kind::Zoned,
            zoned("+02:00").into_iter().chain(zoned("-05:30")).collect(),
        ),
        list("tm", Kind::Time, strings(TIMES)),
        list("ok", Kind::Logical, strings(&["true", "false"])),
    ]
    .into_iter()
    .filter(|c| c.ty.is_some())
    .collect()
}

/// The columns of the joined table: its keys are of the first table's columns, some twice, some
/// blank, some of another type of number.
fn right_columns(d: Dialect) -> Vec<Column> {
    let of = |name: &'static str, like: &'static str, kind: Kind, pool: &[&str]| Column {
        name,
        kind,
        ty: d.ty(like),
        pool: strings(pool).into_iter().filter(|v| d.holds(like, v)).collect(),
    };
    vec![
        of("rid", "id", Kind::Id, &[]),
        of(
            "rn",
            "big",
            Kind::Whole,
            &["-3", "0", "1", "2", "2147483647", "9007199254740995"],
        ),
        of("rt", "t", Kind::Text, TEXTS),
        of("re", "e", Kind::Text, TEXTS),
        of("rday", "day", Kind::Date, DATES),
        of("rm", "m", Kind::Decimal, &["0", "5", "2.5", "3", "-1"]),
        of("rv", "n", Kind::Whole, &["10", "20", "30"]),
        of("rx", "x", Kind::Odd, &["NaN", "0", "-0", "5", "0.1", "Infinity"]),
    ]
}

/// The three tables: name, columns, rows.
const TABLES: [(&str, usize); 3] = [
    ("bicraft_fold_a", 160),
    ("bicraft_fold_b", 40),
    ("bicraft_fold_c", 50),
];

/// Drops the tables if they are there and makes them again, with the same rows on every run.
pub fn create(server: &Server<'_>) {
    let d = server.dialect;
    let mut r = Rng(20_261_223);
    if d == Dialect::Postgres {
        (server.run)(
            "CREATE COLLATION IF NOT EXISTS public.bicraft_fold_ci \
             (provider = icu, locale = 'und-u-ks-level2', deterministic = false)",
        );
    }
    for (i, (table, rows)) in TABLES.iter().enumerate() {
        let cols = if i == 1 { right_columns(d) } else { columns(d) };
        let quoted = (server.name)(table);
        (server.run)(&format!("DROP TABLE IF EXISTS {quoted}"));
        let defs: Vec<String> = cols
            .iter()
            .map(|c| match d {
                // (names without quotes are upper case on Db2, Oracle and Exasol, `at` is a word of DuckDB)
                Dialect::Db2 | Dialect::DuckDb | Dialect::Oracle | Dialect::Exasol => {
                    format!("\"{}\" {}", c.name, c.ty.unwrap())
                }
                // (a key the catalog tells: the order of `id` is whole, and it is never null)
                Dialect::Postgres | Dialect::MySql | Dialect::MariaDb | Dialect::SqlServer
                    if c.kind == Kind::Id =>
                {
                    format!("{} {} PRIMARY KEY", c.name, c.ty.unwrap())
                }
                Dialect::Spark | Dialect::Hive | Dialect::Impala => format!("`{}` {}", c.name, c.ty.unwrap()),
                _ => format!("{} {}", c.name, c.ty.unwrap()),
            })
            .collect();
        let tail = match d {
            Dialect::MySql => " CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
            Dialect::MariaDb => " CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
            Dialect::ClickHouse => " ENGINE = MergeTree ORDER BY tuple()",
            // (its own format of a table is text, where a line break ends a row)
            Dialect::Hive | Dialect::Impala => " STORED AS PARQUET",
            _ => "",
        };
        (server.run)(&format!("CREATE TABLE {quoted} ({}){tail}", defs.join(", ")));
        let lines: Vec<String> = (0..*rows)
            .map(|row| {
                let cells: Vec<String> = cols
                    .iter()
                    .map(|c| {
                        let v = match c.kind {
                            Kind::Id => Some((row + 1).to_string()),
                            _ if c.pool.is_empty() || r.chance(12) => None,
                            _ => Some(r.pick(&c.pool)),
                        };
                        // (Impala takes no value of another type, a text for a `char` least of all)
                        match (&v, d) {
                            (Some(_), Dialect::Impala) if c.kind != Kind::Logical => {
                                let text = d.constant(c.name, Kind::Text, &v);
                                format!("CAST({text} AS {})", c.ty.unwrap())
                            }
                            _ => d.constant(c.name, c.kind, &v),
                        }
                    })
                    .collect();
                format!("({})", cells.join(", "))
            })
            .collect();
        for part in lines.chunks(40) {
            (server.run)(&format!("INSERT INTO {quoted} VALUES {}", part.join(", ")));
        }
    }
}

/// A column of a query so far.
#[derive(Debug, Clone)]
struct Col {
    name: String,
    kind: Kind,
    /// How far two answers may be apart: a sum the source makes exactly or in its own order, M in
    /// doubles, row by row. No later step reads such a column.
    apart: f64,
    /// The largest value a sum of the column may add (none: not summed), whether such a sum is
    /// exact in doubles in any order.
    most: Option<(f64, bool)>,
}

impl Col {
    fn new(name: &str, kind: Kind, most: Option<(f64, bool)>) -> Self {
        Self {
            name: name.into(),
            kind,
            apart: 0.0,
            most,
        }
    }
}

/// [`Col::most`] of a column of the tables.
fn most(name: &str, d: Dialect) -> Option<(f64, bool)> {
    match name {
        "id" | "rid" | "rv" | "s" | "d" => Some((4e4, true)),
        "n" => Some((3e9, true)),
        "big" | "rn" => Some((9.3e18, false)),
        "f" => Some((2e7, false)),
        "m" | "rm" => Some((1e14, false)),
        "w" if d.sums_38_digits() => Some((1e28, false)),
        "h" if d.sums_38_digits() => Some((1e38, false)),
        _ => None,
    }
}

/// A query under construction: `$A`, `$B` and `$C` are the tables, `@` the step before.
struct Query {
    steps: Vec<String>,
    cols: Vec<Col>,
    /// The columns whose values together no two rows share; none: rows may repeat.
    unique: Vec<String>,
    /// The keys of the last sort, whether the rows still follow it, and whether it leaves no tie.
    sorted: Option<(Vec<String>, bool)>,
    /// How many columns the steps named.
    made: usize,
    /// Only steps, conditions and aggregates of the shapes that fold; else any.
    plain: bool,
    /// Its last step writes every value as text, which no source does.
    written: bool,
    dialect: Dialect,
}

impl Query {
    fn usable(&self) -> Vec<Col> {
        self.cols.iter().filter(|c| c.apart == 0.0).cloned().collect()
    }

    fn new_name(&mut self) -> String {
        self.made += 1;
        format!("k{}", self.made)
    }

    /// Whether the rows are in an order the query says entirely.
    fn total(&self) -> bool {
        self.sorted.as_ref().is_some_and(|(_, total)| *total)
    }
}

/// An M text constant.
fn text(t: &str) -> String {
    let t = t
        .replace('"', "\"\"")
        .replace('\t', "#(tab)")
        .replace('\n', "#(lf)");
    format!("\"{t}\"")
}

/// The M constant of a pool's date, date-time, time or date-time with an offset.
fn moment(v: &str) -> String {
    let mut parts = v.split(' ');
    let (mut date, mut time, mut zone) = (None, None, None);
    for p in parts.by_ref() {
        if p.starts_with(['+', '-']) {
            zone = Some(p);
        } else if p.contains(':') {
            time = Some(p);
        } else {
            date = Some(p);
        }
    }
    let number = |s: &str| {
        let t = s.trim_start_matches('0');
        if t.is_empty() || t.starts_with('.') {
            format!("0{t}")
        } else {
            t.to_string()
        }
    };
    let list = |s: &str, by: char| s.split(by).map(number).collect::<Vec<_>>().join(", ");
    match (date, time, zone) {
        (Some(d), None, _) => format!("#date({})", list(d, '-')),
        (None, Some(t), _) => format!("#time({})", list(t, ':')),
        (Some(d), Some(t), None) => format!("#datetime({}, {})", list(d, '-'), list(t, ':')),
        (Some(d), Some(t), Some(z)) => {
            let (h, m) = z[1..].split_once(':').unwrap();
            let sign = if z.starts_with('-') { "-" } else { "" };
            let (h, m) = (number(h), number(m));
            format!(
                "#datetimezone({}, {}, {sign}{h}, {sign}{m})",
                list(d, '-'),
                list(t, ':')
            )
        }
        _ => panic!("no moment in {v}"),
    }
}

/// An M constant to compare a column of `kind` with: one it may hold, or one beside.
fn constant(r: &mut Rng, kind: Kind) -> String {
    match kind {
        Kind::Id => r
            .pick(&["0", "1", "17", "80.5", "159", "160", "1000"])
            .to_string(),
        Kind::Whole => match r.below(3) {
            0 => r.pick(WHOLES).to_string(),
            1 => r
                .pick(&["-1", "2.5", "2147483647", "2147483648", "-32768", "0.1", "1e30"])
                .to_string(),
            _ => r.pick(&["-3", "0", "1", "2", "3", "5", "7"]).to_string(),
        },
        Kind::Real | Kind::Odd => r
            .pick(&[
                "0",
                "5",
                "-5",
                "1",
                "3",
                "0.5",
                "0.1",
                "1e300",
                "-1e300",
                "9007199254740992",
                "#nan",
                "#infinity",
                "-0.25",
                "16777216",
            ])
            .to_string(),
        Kind::Decimal => match r.below(3) {
            0 => r.pick(DECIMALS).to_string(),
            _ => r
                .pick(&["0", "5", "-5", "2.5", "1", "9007199254740992", "1e29"])
                .to_string(),
        },
        Kind::Text => text(r.pick(TEXTS)),
        Kind::Date => moment(r.pick(DATES)),
        Kind::Stamp => {
            let (d, t) = (r.pick(DATES), r.pick(TIMES));
            if r.chance(15) {
                moment(d)
            } else {
                moment(&format!("{d} {t}"))
            }
        }
        Kind::Zoned => {
            let (d, t) = (r.pick(&DATES[1..DATES.len() - 1]), r.pick(TIMES));
            moment(&format!("{d} {t} {}", r.pick(&["+02:00", "-05:30", "+00:00"])))
        }
        Kind::Time => moment(r.pick(TIMES)),
        Kind::Logical => r.pick(&["true", "false"]).to_string(),
    }
}

const COMPARISONS: &[&str] = &["=", "<>", "<", "<=", ">", ">="];

/// A condition on one column or two, of the row `each` names.
fn atom(r: &mut Rng, cols: &[Col]) -> String {
    let c = r.pick(cols);
    let n = format!("[{}]", c.name);
    let op = r.pick(COMPARISONS);
    let k = constant(r, c.kind);
    match r.below(20) {
        0..=7 => match r.below(5) {
            0 => format!("{k} {op} {n}"),
            _ => format!("{n} {op} {k}"),
        },
        8 => format!("{n} = null"),
        9 => format!("{n} <> null"),
        10 | 11 => {
            let mut ks: Vec<String> = (0..=r.below(4)).map(|_| constant(r, c.kind)).collect();
            if r.chance(10) {
                ks.push("null".into());
            }
            format!("List.Contains({{{}}}, {n})", ks.join(", "))
        }
        12 => {
            let other = r.pick(cols);
            format!("{n} {op} [{}]", other.name)
        }
        // a constant of another kind
        13 => {
            let other = r.pick(&[
                Kind::Whole,
                Kind::Text,
                Kind::Date,
                Kind::Stamp,
                Kind::Logical,
                Kind::Decimal,
            ]);
            let k = constant(r, other);
            format!("{n} {} {k}", r.pick(&["=", "<>"]))
        }
        _ => match c.kind {
            Kind::Text => match r.below(9) {
                0 => format!("Text.StartsWith({n}, {k})"),
                1 => format!("Text.EndsWith({n}, {k})"),
                2 => format!("Text.Contains({n}, {k})"),
                3 => format!("Text.Length({n}) {op} {}", r.below(5)),
                4 => format!("Text.Upper({n}) = {k}"),
                5 => format!("Text.Lower({n}) = {k}"),
                6 => format!("Text.Trim({n}) = {k}"),
                7 => format!("Text.StartsWith({n}, {k}, Comparer.OrdinalIgnoreCase)"),
                _ => format!("{n} & \"b\" = {k}"),
            },
            Kind::Date | Kind::Stamp => match r.below(6) {
                0 => format!(
                    "Date.Year({n}) {op} {}",
                    r.pick(&["1899", "1900", "2023", "2024"])
                ),
                1 => format!("Date.Month({n}) {op} {}", 1 + r.below(12)),
                2 => format!("Date.Day({n}) = {}", r.pick(&["1", "29", "31"])),
                3 => format!("Date.AddDays({n}, 1) {op} {k}"),
                4 => format!("Date.From({n}) {op} {}", constant(r, Kind::Date)),
                _ => format!("Date.StartOfMonth({n}) = {k}"),
            },
            Kind::Time => format!("Time.Hour({n}) {op} {}", r.pick(&["0", "11", "12", "23"])),
            Kind::Zoned => format!("DateTimeZone.ZoneHours({n}) {op} 0"),
            Kind::Logical => r.pick(&[n.clone(), format!("not {n}")]),
            _ => match r.below(5) {
                0 => format!("Number.Abs({n}) {op} {k}"),
                1 => format!("{n} + 1 {op} {k}"),
                2 => format!("-{n} {op} {k}"),
                3 => format!("Number.Round({n}, 1) {op} {k}"),
                _ => format!("Number.Mod({n}, 2) = {}", r.below(2)),
            },
        },
    }
}

/// A condition of a shape that folds, where its source compares the column as M does.
fn plain_atom(r: &mut Rng, cols: &[Col]) -> String {
    let c = r.pick(cols);
    let n = format!("[{}]", c.name);
    let k = |r: &mut Rng| match c.kind {
        Kind::Date => constant(r, Kind::Date),
        Kind::Text => constant(r, Kind::Text),
        Kind::Logical => constant(r, Kind::Logical),
        _ => r
            .pick(&[
                "-3",
                "0",
                "1",
                "2",
                "3",
                "5",
                "7",
                "160",
                "2147483647",
                "2147483648",
                "-32769",
                "8999999999999999",
                "-5",
            ])
            .to_string(),
    };
    let op = match c.kind {
        Kind::Text | Kind::Logical => r.pick(&["=", "<>"]),
        _ => r.pick(COMPARISONS),
    };
    match r.below(10) {
        0 => format!("{n} = null"),
        1 => format!("{n} <> null"),
        2 | 3 => {
            let ks: Vec<String> = (0..=r.below(4)).map(|_| k(r)).collect();
            format!("List.Contains({{{}}}, {n})", ks.join(", "))
        }
        4 => format!("{} {op} {n}", k(r)),
        _ => format!("{n} {op} {}", k(r)),
    }
}

fn condition(r: &mut Rng, cols: &[Col], depth: usize, plain: bool) -> String {
    if plain {
        let parts: Vec<String> = (0..=depth).map(|_| plain_atom(r, cols)).collect();
        return parts.join(" and ");
    }
    if depth == 0 || r.chance(45) {
        return atom(r, cols);
    }
    let (a, b) = (
        condition(r, cols, depth - 1, false),
        condition(r, cols, depth - 1, false),
    );
    match r.below(8) {
        0..=4 => format!("{a} and {b}"),
        5 | 6 => format!("({a} or {b})"),
        _ => format!("not ({a})"),
    }
}

fn names(of: &[String]) -> String {
    let quoted: Vec<String> = of.iter().map(|n| format!("\"{n}\"")).collect();
    format!("{{{}}}", quoted.join(", "))
}

/// The aggregate of a group: the column it gives, named by its M function; `None`: the kind has no
/// such aggregate.
fn aggregate(r: &mut Rng, cols: &[Col], plain: bool) -> Option<Col> {
    let c = r.pick(cols);
    let n = &c.name;
    let sums = c.most.is_some();
    // over the thousand rows at most a query has
    let apart = c
        .most
        .map_or(0.0, |(m, exact)| if exact { 0.0 } else { 1e-12 * 1e3 * m });
    let shapes: &[usize] = if plain {
        &[0, 2, 3, 4, 5, 8]
    } else {
        &[0, 1, 2, 3, 4, 5, 6, 7, 8]
    };
    let made = |f: String, kind, apart, most| {
        Some(Col {
            name: f,
            kind,
            apart,
            most,
        })
    };
    let counted = Some((1e3, true));
    match r.pick(shapes) {
        0 | 1 if sums => {
            let most = c.most.map(|(m, exact)| (m * 1e3, exact));
            made(format!("each List.Sum([{n}])"), c.kind, apart, most)
        }
        2 => made(format!("each List.Min([{n}])"), c.kind, 0.0, c.most),
        3 => made(format!("each List.Max([{n}])"), c.kind, 0.0, c.most),
        4 => made(
            format!("each List.NonNullCount([{n}])"),
            Kind::Whole,
            0.0,
            counted,
        ),
        5 => made("each Table.RowCount(_)".into(), Kind::Whole, 0.0, counted),
        6 if sums => made(
            format!("each List.Average([{n}])"),
            Kind::Odd,
            apart.max(1e-6),
            None,
        ),
        7 => made(
            format!("each List.Count(List.Distinct([{n}]))"),
            Kind::Whole,
            0.0,
            counted,
        ),
        8 => {
            let by = |n: &str| cols.iter().any(|c| c.name == n);
            let e = match r.below(5) {
                0 if by("n") && by("s") => "[n] * [s]",
                1 if by("n") && by("d") => "[n] * [d]",
                2 if by("s") && by("n") => "List.Sum({[s], [n]})",
                3 if by("s") => "if [s] ?? 0 > 1 then [s] else null",
                4 if by("n") && by("s") => "([n] ?? 0) - [s]",
                _ => return None,
            };
            let f = r.pick(&["List.Sum", "List.Min", "List.Max", "List.NonNullCount"]);
            made(
                format!("each {f}(Table.TransformRows(_, each {e}))"),
                Kind::Odd,
                0.0,
                None,
            )
        }
        _ => None,
    }
}

/// A column computed from another, and the kind of its values.
fn computed(r: &mut Rng, cols: &[Col]) -> (String, Kind) {
    let c = r.pick(cols);
    let n = format!("[{}]", c.name);
    let (e, kind) = match c.kind {
        Kind::Text => r.pick(&[
            ("Text.Length($)", Kind::Whole),
            ("Text.Upper($)", Kind::Text),
            ("Text.Lower($)", Kind::Text),
            ("Text.Trim($)", Kind::Text),
            ("Text.Start($, 1)", Kind::Text),
            ("Text.End($, 2)", Kind::Text),
            ("Text.Middle($, 1, 2)", Kind::Text),
            ("Text.Replace($, \"a\", \"b\")", Kind::Text),
            ("Text.PadStart($, 4, \"0\")", Kind::Text),
            ("$ & \"x\"", Kind::Text),
            ("if $ = \"a\" then \"one\" else $", Kind::Text),
            ("Text.PositionOf($, \"a\")", Kind::Whole),
        ]),
        Kind::Date | Kind::Stamp => r.pick(&[
            ("Date.Year($)", Kind::Whole),
            ("Date.Month($)", Kind::Whole),
            ("Date.DayOfWeek($, Day.Monday)", Kind::Whole),
            ("Date.WeekOfYear($)", Kind::Whole),
            ("Date.AddMonths($, 1)", c.kind),
            ("Date.EndOfMonth($)", c.kind),
            ("Date.StartOfYear($)", c.kind),
            ("Date.From($)", Kind::Date),
            ("Text.From($)", Kind::Text),
            ("Date.QuarterOfYear($)", Kind::Whole),
        ]),
        Kind::Time => ("Time.Hour($)", Kind::Whole),
        Kind::Zoned => ("DateTimeZone.RemoveZone($)", Kind::Stamp),
        Kind::Logical => ("if $ = true then 1 else 0", Kind::Whole),
        _ => r.pick(&[
            ("$ * 2", Kind::Odd),
            ("$ / 4", Kind::Odd),
            ("Number.Abs($)", Kind::Odd),
            ("Number.Round($, 1)", Kind::Odd),
            ("Number.IntegerDivide($, 3)", Kind::Odd),
            ("$ ?? 0", c.kind),
            ("if $ = null then -1 else $", c.kind),
            ("Text.From($)", Kind::Text),
        ]),
    };
    (e.replace('$', &n), kind)
}

/// Adds a random step; whether it could.
fn step(r: &mut Rng, q: &mut Query, first: bool) -> bool {
    let mut usable = q.usable();
    if q.plain {
        usable.retain(|c| {
            !matches!(c.kind, Kind::Stamp | Kind::Zoned | Kind::Time) && !matches!(&*c.name, "f" | "c")
        });
    }
    if usable.is_empty() {
        return false;
    }
    if r.chance(30) {
        return window_step(r, q, &usable);
    }
    // the shapes that fold come first
    match r.below(if q.plain { 20 } else { 26 }) {
        // a selection, in any order
        0..=2 => {
            let mut kept: Vec<Col> = q.cols.iter().filter(|_| r.chance(60)).cloned().collect();
            for u in &q.unique {
                if r.chance(85) && !kept.iter().any(|c| c.name == *u) {
                    kept.extend(q.cols.iter().find(|c| c.name == *u).cloned());
                }
            }
            if kept.is_empty() {
                return false;
            }
            if r.chance(30) {
                kept.reverse();
            }
            let kept_names: Vec<String> = kept.iter().map(|c| c.name.clone()).collect();
            if r.chance(30) {
                // as a removal: the columns stay in their order
                let gone: Vec<String> = q
                    .cols
                    .iter()
                    .map(|c| c.name.clone())
                    .filter(|n| !kept_names.contains(n))
                    .collect();
                q.steps.push(format!("Table.RemoveColumns(@, {})", names(&gone)));
                q.cols.retain(|c| kept_names.contains(&c.name));
            } else {
                q.steps
                    .push(format!("Table.SelectColumns(@, {})", names(&kept_names)));
                q.cols = kept;
            }
            lose(q);
        }
        3..=8 => {
            let depth = r.below(3);
            let e = condition(r, &usable, depth, q.plain);
            q.steps.push(format!("Table.SelectRows(@, each {e})"));
        }
        9..=11 => {
            if q.plain {
                usable.retain(|c| c.kind != Kind::Text);
                if usable.is_empty() {
                    return false;
                }
            }
            let mut keys: Vec<(String, bool)> = Vec::new();
            for _ in 0..=r.below(2) {
                let c = r.pick(&usable);
                if !keys.iter().any(|(n, _)| *n == c.name) {
                    keys.push((c.name, r.chance(50)));
                }
            }
            let total = !q.unique.is_empty() && r.chance(85);
            if total {
                for u in &q.unique {
                    if !keys.iter().any(|(n, _)| n == u) {
                        keys.push((u.clone(), r.chance(50)));
                    }
                }
            }
            let list: Vec<String> = keys
                .iter()
                .map(|(n, down)| {
                    let order = if *down {
                        "Order.Descending"
                    } else {
                        "Order.Ascending"
                    };
                    format!("{{\"{n}\", {order}}}")
                })
                .collect();
            q.steps.push(format!("Table.Sort(@, {{{}}})", list.join(", ")));
            q.sorted = Some((keys.into_iter().map(|(n, _)| n).collect(), total));
        }
        // the first rows, where the order says which
        12 | 13 if q.total() => {
            let n = r.pick(&[0, 1, 5, 20, 90, 1000]);
            q.steps.push(match r.below(7) {
                0 => format!("Table.Skip(@, {n})"),
                1 => format!("Table.LastN(@, {n})"),
                2 => format!("Table.Range(@, 3, {n})"),
                3 => format!("Table.RemoveLastN(@, {n})"),
                _ => format!("Table.FirstN(@, {n})"),
            });
        }
        14..=16 => {
            let mut keys: Vec<Col> = Vec::new();
            for _ in 0..r.below(3) {
                let c = r.pick(&usable);
                if !keys.iter().any(|k| k.name == c.name) {
                    keys.push(c);
                }
            }
            let mut specs = Vec::new();
            let mut cols = keys.clone();
            for _ in 0..=r.below(3) {
                if let Some(made) = aggregate(r, &usable, q.plain) {
                    let name = q.new_name();
                    let f = &made.name;
                    // (as Power Query's Group By window writes it, and others; a load refuses
                    // a fraction in a whole-number column either way)
                    let ty = match made.kind {
                        _ if r.chance(40) => "",
                        Kind::Id | Kind::Whole => {
                            r.pick(&[", Int64.Type", ", type number", ", Currency.Type"])
                        }
                        Kind::Date => ", type nullable date",
                        k if k.number() => r.pick(&[
                            ", type nullable number",
                            ", type nullable number",
                            ", Currency.Type",
                            ", Percentage.Type",
                        ]),
                        _ => "",
                    };
                    specs.push(format!("{{\"{name}\", {f}{ty}}}"));
                    cols.push(Col { name, ..made });
                }
            }
            if specs.is_empty() {
                return false;
            }
            let by: Vec<String> = keys.iter().map(|c| c.name.clone()).collect();
            q.steps.push(format!(
                "Table.Group(@, {}, {{{}}})",
                names(&by),
                specs.join(", ")
            ));
            q.cols = cols;
            // the groups' keys together; a group of all the rows is one row
            q.unique = by;
            q.sorted = None;
        }
        17 | 18 => return join(r, q, &usable),
        19 if first => {
            let common: Vec<String> = q.cols.iter().map(|c| c.name.clone()).collect();
            let plain = q.plain;
            let of = |r: &mut Rng, t: &str| {
                let mut e = format!("Table.SelectColumns({t}, {})", names(&common));
                if r.chance(40) {
                    e = format!("Table.SelectRows({e}, each {})", condition(r, &usable, 1, plain));
                }
                e
            };
            let (a, b) = (of(r, "@"), of(r, "$C"));
            q.steps.push(format!("Table.Combine({{{a}, {b}}})"));
            q.unique.clear();
        }
        20 | 21 => {
            let (e, kind) = computed(r, &usable);
            let name = q.new_name();
            q.steps.push(format!("Table.AddColumn(@, \"{name}\", each {e})"));
            q.cols.push(Col::new(&name, kind, None));
        }
        22 => {
            let c = r.pick(&usable);
            let (ty, kind) = match c.kind {
                Kind::Text => r.pick(&[("Int64.Type", Kind::Whole), ("type date", Kind::Date)]),
                Kind::Date => r.pick(&[("type datetime", Kind::Stamp), ("type text", Kind::Text)]),
                Kind::Stamp => r.pick(&[("type date", Kind::Date), ("type time", Kind::Time)]),
                Kind::Zoned => ("type text", Kind::Text),
                Kind::Time => ("type text", Kind::Text),
                Kind::Logical => ("Int64.Type", Kind::Whole),
                _ => r.pick(&[
                    ("type text", Kind::Text),
                    ("Int64.Type", Kind::Whole),
                    ("Currency.Type", Kind::Decimal),
                    ("type number", Kind::Odd),
                ]),
            };
            q.steps.push(format!(
                "Table.TransformColumnTypes(@, {{{{\"{}\", {ty}}}}})",
                c.name
            ));
            retype(q, &c.name, kind);
        }
        23 => {
            let c = r.pick(&usable);
            let name = q.new_name();
            q.steps.push(format!(
                "Table.RenameColumns(@, {{{{\"{}\", \"{name}\"}}}})",
                c.name
            ));
            for n in q
                .unique
                .iter_mut()
                .chain(q.sorted.iter_mut().flat_map(|(k, _)| k))
            {
                if *n == c.name {
                    n.clone_from(&name);
                }
            }
            if let Some(x) = q.cols.iter_mut().find(|x| x.name == c.name) {
                x.name = name;
            }
        }
        24 => {
            q.steps.push("Table.Distinct(@)".into());
            // which of two equal rows stays (`a` and `a`, 0 and -0) does not show
        }
        _ => {
            let c = r.pick(&usable);
            if c.kind != Kind::Text {
                return false;
            }
            q.steps.push(format!(
                "Table.ReplaceValue(@, \"a\", \"A\", Replacer.ReplaceText, {{\"{}\"}})",
                c.name
            ));
        }
    }
    true
}

/// The unique columns and the sort's keys after columns went.
fn lose(q: &mut Query) {
    let has = |n: &String| q.cols.iter().any(|c| c.name == *n);
    if !q.unique.iter().all(has) {
        q.unique.clear();
    }
    // the rows keep their order, which only the keys still there can show
    if let Some((keys, _)) = &mut q.sorted {
        keys.retain(|k| q.cols.iter().any(|c| c.name == *k));
    }
}

/// `name` holds other values from here on: it orders and tells apart nothing any more.
fn retype(q: &mut Query, name: &str, kind: Kind) {
    if let Some(c) = q.cols.iter_mut().find(|c| c.name == name) {
        c.kind = kind;
        c.most = None;
    }
    if q.unique.iter().any(|u| u == name) {
        q.unique.clear();
    }
    if let Some((keys, _)) = &mut q.sorted {
        keys.retain(|k| k != name);
    }
}

/// A step of the editor's windows that a source runs over the rows of a query: duplicates, values
/// replaced, columns unpivoted, distinct rows and medians of groups.
fn window_step(r: &mut Rng, q: &mut Query, usable: &[Col]) -> bool {
    // (the shapes that fold: columns every server compares as M does, whole constants)
    let folding: Vec<Col> = usable
        .iter()
        .filter(|c| !q.plain || matches!(c.kind, Kind::Whole | Kind::Id | Kind::Date))
        .cloned()
        .collect();
    let usable = folding.as_slice();
    if usable.is_empty() {
        return false;
    }
    let whole: Vec<&Col> = usable
        .iter()
        .filter(|c| matches!(c.kind, Kind::Whole | Kind::Id))
        .collect();
    match r.below(9) {
        8 => {
            if !q.total() {
                return false;
            }
            let name = q.new_name();
            let (start, step) = (r.below(40) as i64 - 20, r.pick(&[1, 1, 3, -2]));
            q.steps.push(format!(
                "Table.AddIndexColumn(@, \"{name}\", {start}, {step}, Int64.Type)"
            ));
            q.cols.push(Col::new(&name, Kind::Whole, None));
        }
        7 => {
            let keys = q.sorted.iter().flat_map(|(k, _)| k).cloned().collect::<Vec<_>>();
            let rest = usable.iter().filter(|c| !keys.contains(&c.name));
            let of: Vec<Col> = rest.filter(|_| r.chance(60)).cloned().collect();
            if of.is_empty() || !q.total() {
                return false;
            }
            let named: Vec<String> = of.iter().map(|c| c.name.clone()).collect();
            let way = if r.chance(50) { "Down" } else { "Up" };
            q.steps.push(format!("Table.Fill{way}(@, {})", names(&named)));
            for c in &of {
                retype(q, &c.name, c.kind);
            }
        }
        0 | 1 => {
            // (few columns: rows that repeat)
            let mut kept: Vec<Col> = Vec::new();
            for _ in 0..=r.below(3) {
                let c = r.pick(usable);
                let shown = q.sorted.is_none() || q.unique.contains(&c.name);
                if (shown || r.chance(50)) && !kept.iter().any(|k| k.name == c.name) {
                    kept.push(c);
                }
            }
            if kept.is_empty() {
                return false;
            }
            let kept_names: Vec<String> = kept.iter().map(|c| c.name.clone()).collect();
            q.steps
                .push(format!("Table.SelectColumns(@, {})", names(&kept_names)));
            q.cols = kept;
            lose(q);
            q.steps.push("Table.Distinct(@)".into());
            q.unique = kept_names;
            // the first of the equal rows, whose place the lost keys may have said
            if !q.total() || q.sorted.as_ref().is_some_and(|(k, _)| k.is_empty()) {
                q.sorted = None;
            }
        }
        2 | 3 => {
            let c = r.pick(usable);
            let old = if r.chance(50) {
                "null".to_string()
            } else {
                constant(r, c.kind)
            };
            let new = if r.chance(15) {
                "null".to_string()
            } else {
                constant(r, c.kind)
            };
            let replacer = if c.kind == Kind::Text && old != "null" && new != "null" && r.chance(60) {
                "Replacer.ReplaceText"
            } else {
                "Replacer.ReplaceValue"
            };
            if replacer == "Replacer.ReplaceText" && old == "\"\"" {
                return false;
            }
            q.steps.push(format!(
                "Table.ReplaceValue(@, {old}, {new}, {replacer}, {{\"{}\"}})",
                c.name
            ));
            retype(q, &c.name, c.kind);
        }
        4 => {
            let same: Vec<Col> = if r.chance(70) {
                whole.iter().map(|c| (*c).clone()).collect()
            } else {
                let kind = r.pick(usable).kind;
                usable.iter().filter(|c| c.kind == kind).cloned().collect()
            };
            let of: Vec<String> = same
                .iter()
                .filter(|_| r.chance(60))
                .map(|c| c.name.clone())
                .collect();
            let (Some(first), false) = (same.first(), of.is_empty() || of.len() == q.cols.len()) else {
                return false;
            };
            let kind = if first.kind == Kind::Id {
                Kind::Whole
            } else {
                first.kind
            };
            let (attribute, value) = (q.new_name(), q.new_name());
            let kept: Vec<String> = q
                .cols
                .iter()
                .map(|c| c.name.clone())
                .filter(|c| !of.contains(c))
                .collect();
            q.steps.push(if r.chance(50) {
                format!("Table.Unpivot(@, {}, \"{attribute}\", \"{value}\")", names(&of))
            } else {
                format!(
                    "Table.UnpivotOtherColumns(@, {}, \"{attribute}\", \"{value}\")",
                    names(&kept)
                )
            });
            q.cols.retain(|c| kept.contains(&c.name));
            q.cols.push(Col::new(&attribute, Kind::Text, None));
            q.cols.push(Col::new(&value, kind, None));
            q.unique.clear();
            q.sorted = None;
        }
        _ => {
            let (Some(c), false) = (whole.first(), whole.is_empty()) else {
                return false;
            };
            let key = r.pick(usable);
            let name = q.new_name();
            let distinct = r.chance(50);
            if distinct {
                let other = r.pick(usable);
                let mut of = vec![key.name.clone()];
                if other.name != key.name {
                    of.push(other.name);
                }
                q.steps.push(format!("Table.SelectColumns(@, {})", names(&of)));
                q.steps.push(format!(
                    "Table.Group(@, {{\"{}\"}}, {{{{\"{name}\", each Table.RowCount(Table.Distinct(_)), Int64.Type}}}})",
                    key.name
                ));
            } else {
                let folds = !q.plain || q.dialect == Dialect::Postgres;
                let c = if folds && matches!(&*c.name, "id" | "n" | "s") {
                    &c.name
                } else {
                    return false;
                };
                if *c == key.name {
                    return false;
                }
                q.steps.push(format!(
                    "Table.Group(@, {{\"{}\"}}, {{{{\"{name}\", each List.Median([{c}]), type nullable number}}}})",
                    key.name
                ));
            }
            q.unique = vec![key.name.clone()];
            q.cols = vec![
                key,
                Col::new(&name, if distinct { Kind::Whole } else { Kind::Real }, None),
            ];
            q.sorted = None;
        }
    }
    true
}

/// `Table.NestedJoin` of the second table, expanded or not.
fn join(r: &mut Rng, q: &mut Query, usable: &[Col]) -> bool {
    if usable.iter().any(|c| c.name == "rid") || q.cols.iter().any(|c| c.name == "j") {
        return false;
    }
    let rights = |k: Kind| -> &[&str] {
        match k {
            Kind::Text => &["rt", "re"],
            Kind::Date => &["rday"],
            k if k.number() => &["rn", "rm", "rid", "rv", "rx"],
            _ => &[],
        }
    };
    let mut keys: Vec<(String, String)> = Vec::new();
    for _ in 0..=usize::from(r.chance(25)) {
        let c = r.pick(usable);
        let of = rights(c.kind);
        // ClickHouse takes both keys to one `Decimal(38, 4)`, which 38 whole digits do not fit
        let unfit = q.dialect == Dialect::ClickHouse && c.name == "h";
        if of.is_empty() || unfit {
            continue;
        }
        let k = r.pick(of).to_string();
        if !keys.iter().any(|(a, b)| *a == c.name || *b == k) {
            keys.push((c.name, k));
        }
    }
    if keys.is_empty() {
        return false;
    }
    let mut right = "$B".to_string();
    if r.chance(50) {
        let not_null: Vec<String> = keys.iter().map(|(_, k)| format!("[{k}] <> null")).collect();
        right = format!("Table.SelectRows({right}, each {})", not_null.join(" and "));
    }
    if r.chance(25) {
        let k = constant(r, Kind::Whole);
        right = format!("Table.SelectRows({right}, each [rv] {} {k})", r.pick(COMPARISONS));
    }
    // rows that are another query's
    if r.chance(30) {
        right = match r.below(4) {
            0 => format!("Table.FirstN(Table.Sort({right}, {{{{\"rid\", Order.Descending}}}}), 90)"),
            1 => format!("Table.ReplaceValue({right}, null, 7, Replacer.ReplaceValue, {{\"rv\"}})"),
            2 => format!(
                "Table.FillDown(Table.Sort({right}, {{{{\"rid\", Order.Ascending}}}}), {{\"rv\", \"rday\"}})"
            ),
            _ => format!("Table.Sort({right}, {{{{\"rv\", Order.Descending}}}})"),
        };
    }
    // the rows a join keeps or drops, and adds nothing to
    let keeps = r.chance(25);
    let kind = match r.below(if keeps { 4 } else { 9 }) {
        0 => "JoinKind.Inner",
        1 if keeps => "JoinKind.LeftAnti",
        2 if keeps => "JoinKind.LeftSemi",
        // (MySQL and MariaDB have none)
        1 if !q.plain || q.dialect == Dialect::Postgres => "JoinKind.FullOuter",
        1 => "JoinKind.Inner",
        2 if r.chance(40) => "JoinKind.RightAnti",
        2 => "JoinKind.RightOuter",
        _ => "JoinKind.LeftOuter",
    };
    let (l, k): (Vec<String>, Vec<String>) = keys.into_iter().unzip();
    let of_groups = r.chance(25);
    let kind = match kind {
        "JoinKind.LeftOuter" if of_groups && r.chance(15) => "JoinKind.LeftAnti",
        kind => kind,
    };
    q.steps.push(format!(
        "Table.NestedJoin(@, {}, {right}, {}, \"j\", {kind})",
        names(&l),
        names(&k)
    ));
    if keeps {
        q.steps.push("Table.RemoveColumns(@, {\"j\"})".into());
        q.sorted = None;
        return true;
    }
    if of_groups {
        q.steps.push(
                "Table.AggregateTableColumn(@, \"j\", {{\"rv\", List.Sum, \"Sum of rv\"}, {\"rv\", List.NonNullCount, \"values\"}, \
                 {\"rid\", List.Count, \"rows\"}, {\"rday\", List.Max, \"last\"}, {\"rm\", List.Min, \"least\"}})"
                    .into(),
            );
        for (n, kind) in [
            ("Sum of rv", Kind::Whole),
            ("values", Kind::Whole),
            ("rows", Kind::Whole),
            ("last", Kind::Date),
            ("least", Kind::Decimal),
        ] {
            q.cols.push(Col::new(n, kind, None));
        }
        q.sorted = None;
        return true;
    }
    let mut taken = vec![("rid".to_string(), Kind::Id)];
    for (n, kind) in [
        ("rn", Kind::Whole),
        ("rt", Kind::Text),
        ("rday", Kind::Date),
        ("rm", Kind::Decimal),
        ("rv", Kind::Whole),
    ] {
        if r.chance(40) {
            taken.push((n.to_string(), kind));
        }
    }
    let of: Vec<String> = taken.iter().map(|(n, _)| n.clone()).collect();
    let reused = !q.cols.iter().any(|c| c.name == "s");
    let new: Vec<String> = of
        .iter()
        .map(|n| {
            if *n == "rt" {
                "right name".to_string()
            } else if *n == "rv" && reused {
                // the name of a column removed before
                "s".to_string()
            } else {
                n.clone()
            }
        })
        .collect();
    q.steps.push(format!(
        "Table.ExpandTableColumn(@, \"j\", {}, {})",
        names(&of),
        names(&new)
    ));
    for ((_, kind), name) in taken.into_iter().zip(new) {
        let mut c = Col::new(&name, kind, most(&name, q.dialect));
        if name == "right name" {
            // read by no later step: its name needs quotes
            c.apart = f64::MIN_POSITIVE;
        }
        q.cols.push(c);
    }
    if !q.unique.is_empty() {
        q.unique.push("rid".into());
    }
    q.sorted = None;
    true
}

fn random_query(r: &mut Rng, d: Dialect) -> Query {
    let mut q = Query {
        steps: Vec::new(),
        cols: columns(d)
            .iter()
            .map(|c| Col::new(c.name, c.kind, most(c.name, d)))
            .collect(),
        unique: vec!["id".into()],
        sorted: None,
        made: 0,
        plain: r.chance(60),
        written: false,
        dialect: d,
    };
    let count = 1 + r.below(5);
    let mut tries = 0;
    while q.steps.len() < count && tries < 40 {
        let first = q.steps.is_empty();
        step(r, &mut q, first);
        tries += 1;
    }
    // each value as the text M gives it, with the digits a loaded double loses
    if r.chance(25) && q.cols.iter().all(|c| c.apart == 0.0) {
        q.written = true;
        q.steps.push(
            "Table.TransformColumns(@, {}, each if _ = null or _ is text then _ else Text.From(_, \"en-US\"))"
                .into(),
        );
    }
    q
}

/// The M text of `q` over the server's tables, each read by `wrap`.
fn expression(server: &Server<'_>, q: &Query, wrap: &str) -> String {
    let mut out = format!("let\n    Source = {},\n", server.source);
    for (i, (table, _)) in TABLES.iter().enumerate() {
        let nav = (server.table)(table);
        let nav = if wrap.is_empty() {
            nav
        } else {
            format!("{wrap}({nav})")
        };
        writeln!(out, "    T{i} = {nav},").unwrap();
    }
    out.push_str("    S0 = T0,\n");
    for (i, s) in q.steps.iter().enumerate() {
        let s = s
            .replace("$B", "T1")
            .replace("$C", "T2")
            .replace('@', &format!("S{i}"));
        writeln!(out, "    S{} = {s},", i + 1).unwrap();
    }
    write!(out, "    Result = S{}\nin\n    Result", q.steps.len()).unwrap();
    out
}

/// What a query gives, as a model loads it.
type Answer = Result<TableData, String>;

fn number(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Int(i) => Some(*i as f64),
        CellValue::Real(x) => Some(*x),
        CellValue::Decimal(d) => Some(*d as f64 / 10_000.0),
        _ => None,
    }
}

fn same_cell(a: &CellValue, b: &CellValue, apart: f64) -> bool {
    match (a, b) {
        (CellValue::Real(x), CellValue::Real(y)) if x.is_nan() && y.is_nan() => true,
        (CellValue::DateTime(x), CellValue::DateTime(y)) => x == y,
        // the comparison comes first where one side holds a whole number, the other a double
        _ if apart > 0.0 => match (number(a), number(b)) {
            // (the last digits of two large ones are as far apart as they are large)
            (Some(x), Some(y)) => (x - y).abs() <= apart.max(x.abs().max(y.abs()) * 1e-15),
            (None, None) => a == b,
            _ => false,
        },
        _ => a == b,
    }
}

/// The first way in which `a` (folded) and `b` (over the rows imported) differ.
fn difference(q: &Query, a: &Answer, b: &Answer) -> Option<String> {
    let (a, b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(_), Err(_)) => return None,
        (Err(e), Ok(b)) => return Some(format!("folded fails: {e}\n  imported: {} rows", b.row_count())),
        (Ok(a), Err(e)) => return Some(format!("imported fails: {e}\n  folded: {} rows", a.row_count())),
    };
    let shape = |t: &TableData| -> Vec<(String, String, Option<DateKind>)> {
        let of = t.columns().iter().enumerate();
        of.map(|(i, c)| (c.name.clone(), format!("{:?}", c.data_type), t.date_kind(i)))
            .collect()
    };
    let (sa, mut sb) = (shape(a), shape(b));
    // a sum whose last digits differ may be whole for one side only
    for ((name, x, _), (_, y, _)) in sa.iter().zip(&mut sb) {
        let sum = q.cols.iter().any(|c| c.name == *name && c.apart > 0.0);
        if sum
            && [x.as_str(), y.as_str()]
                .iter()
                .all(|t| matches!(*t, "Int64" | "Double"))
        {
            y.clone_from(x);
        }
    }
    if sa != sb {
        let odd: Vec<String> = sa
            .iter()
            .zip(&sb)
            .filter(|(x, y)| x != y)
            .map(|(x, y)| format!("{x:?} / {y:?}"))
            .collect();
        return Some(format!(
            "columns: {} ({} / {})",
            odd.join("; "),
            sa.len(),
            sb.len()
        ));
    }
    let apart: Vec<f64> = sa
        .iter()
        .map(|(n, ..)| q.cols.iter().find(|c| c.name == *n).map_or(0.0, |c| c.apart))
        .collect();
    let rows = |t: &TableData| -> Vec<Vec<CellValue>> {
        (0..t.row_count())
            .map(|i| t.row(i).unwrap().into_iter().cloned().collect())
            .collect()
    };
    let (mut ra, mut rb) = (rows(a), rows(b));
    let shown = |r: &[CellValue]| format!("{r:?}");
    if ra.len() != rb.len() {
        // the rows one has and the other has not
        let of = |x: &[Vec<CellValue>], y: &[Vec<CellValue>]| -> Vec<String> {
            let y: BTreeSet<String> = y.iter().map(|r| shown(r)).collect();
            x.iter()
                .map(|r| shown(r))
                .filter(|r| !y.contains(r))
                .take(4)
                .collect()
        };
        return Some(format!(
            "{} rows, imported {}\n  folded alone: {:#?}\n  imported alone: {:#?}",
            ra.len(),
            rb.len(),
            of(&ra, &rb),
            of(&rb, &ra)
        ));
    }
    let same =
        |x: &[CellValue], y: &[CellValue]| x.iter().zip(y).zip(&apart).all(|((x, y), d)| same_cell(x, y, *d));
    // the keys of a sort come in one order whatever the order of its ties
    if let Some((keys, false)) = &q.sorted {
        let at: Vec<usize> = keys
            .iter()
            .filter_map(|k| sa.iter().position(|(n, ..)| n == k))
            .collect();
        for (i, (x, y)) in ra.iter().zip(&rb).enumerate() {
            if at.len() == keys.len() && !at.iter().all(|&c| same_cell(&x[c], &y[c], 0.0)) {
                return Some(format!(
                    "sorted otherwise at row {i}: {} / {}",
                    shown(x),
                    shown(y)
                ));
            }
        }
    }
    if !q.total() {
        // one order for both: the cells that are exact, then the others
        let key = |r: &Vec<CellValue>| {
            let of = |exact: bool| -> Vec<String> {
                r.iter()
                    .zip(&apart)
                    .filter(|(_, d)| (**d == 0.0) == exact)
                    .map(|(v, _)| match v {
                        CellValue::Real(x) if *x == 0.0 => "Real(0.0)".into(),
                        v => format!("{v:?}"),
                    })
                    .collect()
            };
            (of(true), of(false))
        };
        ra.sort_by_key(key);
        rb.sort_by_key(key);
    }
    let at = ra.iter().zip(&rb).position(|(x, y)| !same(x, y))?;
    Some(format!(
        "row {at} of {}{}\n  folded:   {}\n  imported: {}",
        ra.len(),
        if q.total() { ", in order" } else { "" },
        shown(&ra[at]),
        shown(&rb[at])
    ))
}

fn var(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// Steps as a window of Power Query's editor writes them, over the tables of [`create`].
struct Dialog {
    name: &'static str,
    steps: &'static [&'static str],
    /// The sums whose last digits may differ, by how much ([`Col::apart`]).
    apart: &'static [(&'static str, f64)],
    /// Whether the rows come in the order of `id`.
    ordered: bool,
    /// Whether a database server answers the whole query; `None`: it depends on its text columns.
    folds: Option<bool>,
    /// The servers that do not, where the others do.
    but: &'static [Dialect],
}

const fn dialog(name: &'static str, folds: Option<bool>, steps: &'static [&'static str]) -> Dialog {
    Dialog {
        name,
        steps,
        apart: &[],
        ordered: false,
        folds,
        but: &[],
    }
}

const fn but(but: &'static [Dialect], d: Dialog) -> Dialog {
    Dialog { but, ..d }
}

const fn ordered(d: Dialog) -> Dialog {
    Dialog { ordered: true, ..d }
}

const fn apart(by: &'static [(&'static str, f64)], d: Dialog) -> Dialog {
    Dialog { apart: by, ..d }
}

/// What the editor's windows and buttons write (docs/formats/data-sources.md, *What each window of
/// the editor folds*).
const DIALOGS: &[Dialog] = &[
    dialog(
        "group by: count rows",
        Some(true),
        &["Table.Group(@, {\"n\"}, {{\"Count\", each Table.RowCount(_), Int64.Type}})"],
    ),
    apart(
        &[("Total", 1.0)],
        dialog(
            "group by: sum, min, max",
            Some(true),
            &[
                "Table.Group(@, {\"day\", \"n\"}, {{\"Total\", each List.Sum([m]), type nullable number}, \
               {\"Exact\", each List.Sum([d]), type nullable number}, {\"Lowest\", each List.Min([m]), type nullable number}})",
            ],
        ),
    ),
    dialog(
        "group by: dates",
        Some(true),
        &[
            "Table.Group(@, {\"n\"}, {{\"First\", each List.Min([day]), type nullable date}, \
           {\"Last\", each List.Max([day]), type nullable date}})",
        ],
    ),
    dialog(
        "group by: whole columns",
        Some(true),
        &[
            "Table.Group(@, {\"n\"}, {{\"Sum s\", each List.Sum([s]), Int64.Type}, {\"Sum n\", each List.Sum([n]), Currency.Type}, \
           {\"Lo\", each List.Min([m]), Currency.Type}, {\"Hi\", each List.Max([s]), Int64.Type}, \
           {\"Lo d\", each List.Min([d]), Currency.Type}, {\"P\", each List.Sum([d]), Percentage.Type}})",
        ],
    ),
    dialog(
        "group by: no column",
        Some(true),
        &[
            "Table.Group(@, {}, {{\"Count\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type number}})",
        ],
    ),
    dialog(
        "group by: between filters",
        None,
        &[
            "Table.SelectRows(@, each [s] <> null and [n] <> 7)",
            "Table.Group(@, {\"n\"}, {{\"Count\", each Table.RowCount(_), Int64.Type}})",
            "Table.SelectRows(@, each [Count] > 2)",
        ],
    ),
    dialog(
        "group by: a text",
        None,
        &[
            "Table.Group(@, {\"e\"}, {{\"Count\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type nullable number}})",
        ],
    ),
    but(
        &[Dialect::SqlServer, Dialect::MySql, Dialect::MariaDb],
        dialog(
            "group by: median",
            Some(true),
            &["Table.Group(@, {\"day\"}, {{\"Middle\", each List.Median([s]), type nullable number}})"],
        ),
    ),
    dialog(
        "group by: a sum a type would round",
        Some(false),
        &["Table.Group(@, {\"n\"}, {{\"R\", each List.Sum([d]), Currency.Type}})"],
    ),
    apart(
        &[("Mean", 1e-9), ("Mean m", 1e-2), ("Mean d", 1e-6)],
        dialog(
            "group by: average",
            Some(true),
            &[
                "Table.Group(@, {\"day\"}, {{\"Mean\", each List.Average([s]), type nullable number}, \
               {\"Mean m\", each List.Average([m]), type nullable number}, \
               {\"Mean d\", each List.Average([d]), type nullable number}})",
            ],
        ),
    ),
    // its last digits are the source's, which a load to currency would round
    apart(
        &[("Mean", 1e-9)],
        dialog(
            "group by: an average a type would round",
            Some(false),
            &["Table.Group(@, {\"n\"}, {{\"Mean\", each List.Average([s]), Currency.Type}})"],
        ),
    ),
    apart(
        &[("Mean", 1e-6)],
        dialog(
            "group by: average, median of decimals",
            Some(false),
            &[
                "Table.Group(@, {\"n\"}, {{\"Mean\", each List.Average([s]), type nullable number}, \
               {\"Middle\", each List.Median([d]), type nullable number}})",
            ],
        ),
    ),
    dialog(
        "group by: count distinct rows",
        Some(true),
        &[
            "Table.SelectColumns(@, {\"n\", \"s\"})",
            "Table.Group(@, {\"n\"}, {{\"Count\", each Table.RowCount(Table.Distinct(_)), Int64.Type}})",
        ],
    ),
    dialog(
        "group by: all rows, expanded",
        Some(false),
        &[
            "Table.SelectColumns(@, {\"id\", \"n\", \"s\"})",
            "Table.Group(@, {\"n\"}, {{\"All\", each _, type table [id=nullable number, n=nullable number, s=nullable number]}})",
            "Table.ExpandTableColumn(@, \"All\", {\"id\", \"s\"}, {\"All.id\", \"All.s\"})",
        ],
    ),
    // (the window writes no condition on the keys: two nulls match in M)
    dialog(
        "merge, left outer",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"rv\"}, {\"j.rid\", \"j.rv\"})",
        ],
    ),
    dialog(
        "merge, a column named as one removed",
        Some(true),
        &[
            "Table.SelectColumns(@, {\"id\", \"n\"})",
            "Table.NestedJoin(@, {\"n\"}, Table.SelectRows($B, each [rn] <> null), {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rv\"}, {\"s\"})",
        ],
    ),
    dialog(
        "merge, the other table without its null keys",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, Table.SelectRows($B, each [rn] <> null), {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"rv\"}, {\"j.rid\", \"j.rv\"})",
        ],
    ),
    dialog(
        "merge, then group by",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, Table.SelectRows($B, each [rn] <> null), {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rv\"}, {\"j.rv\"})",
            "Table.Group(@, {\"j.rv\"}, {{\"Count\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type nullable number}})",
        ],
    ),
    dialog(
        "merge, inner",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"day\"}, $B, {\"rday\"}, \"j\", JoinKind.Inner)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\"}, {\"j.rid\"})",
        ],
    ),
    but(
        &[Dialect::MySql, Dialect::MariaDb],
        dialog(
            "merge, full outer",
            Some(true),
            &[
                "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.FullOuter)",
                "Table.ExpandTableColumn(@, \"j\", {\"rid\"}, {\"j.rid\"})",
            ],
        ),
    ),
    dialog(
        "merge, left anti",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.LeftAnti)",
            "Table.RemoveColumns(@, {\"j\"})",
        ],
    ),
    dialog(
        "merge, right anti",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.RightAnti)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"rn\"}, {\"j.rid\", \"j.rn\"})",
        ],
    ),
    dialog(
        "group by, then a total removed",
        Some(true),
        &[
            "Table.Group(@, {\"n\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type number}})",
            "Table.RemoveColumns(@, {\"Rows\"})",
        ],
    ),
    dialog(
        "merge, right outer, after a filter",
        Some(true),
        &[
            "Table.SelectRows(@, each [s] > 0)",
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.RightOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"rn\"}, {\"j.rid\", \"j.rn\"})",
        ],
    ),
    dialog(
        "a filter and a grouping of the first rows",
        Some(true),
        &[
            "Table.FirstN(@, 1000)",
            "Table.SelectRows(@, each [s] > 0)",
            "Table.Group(@, {\"n\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type number}})",
        ],
    ),
    dialog(
        "merge, aggregated",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.AggregateTableColumn(@, \"j\", {{\"rv\", List.Sum, \"Sum of rv\"}, {\"rid\", List.NonNullCount, \"Count of rid\"}})",
        ],
    ),
    dialog(
        "merge, right outer, aggregated",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.RightOuter)",
            "Table.AggregateTableColumn(@, \"j\", {{\"rv\", List.Sum, \"Sum of rv\"}, {\"rid\", List.NonNullCount, \"Count of rid\"}})",
        ],
    ),
    dialog(
        "merge with groups",
        Some(true),
        &[
            "Table.NestedJoin(@, {\"n\"}, Table.Group($B, {\"rn\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([rv]), type nullable number}}), {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"Rows\", \"Sum\"}, {\"j.Rows\", \"j.Sum\"})",
        ],
    ),
    dialog(
        "group by, then a merge",
        Some(true),
        &[
            "Table.Group(@, {\"n\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([s]), type number}})",
            "Table.NestedJoin(@, {\"n\"}, $B, {\"rn\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"rday\"}, {\"j.rid\", \"j.rday\"})",
        ],
    ),
    dialog("append", Some(true), &["Table.Combine({@, $C})"]),
    dialog(
        "pivot",
        Some(false),
        &[
            "Table.SelectColumns(@, {\"n\", \"day\", \"s\"})",
            "Table.SelectRows(@, each [n] <> null)",
            "Table.Pivot(Table.TransformColumnTypes(@, {{\"n\", type text}}, \"en-US\"), \
             List.Distinct(Table.TransformColumnTypes(@, {{\"n\", type text}}, \"en-US\")[n]), \"n\", \"s\", List.Sum)",
        ],
    ),
    dialog(
        "pivot, not aggregated",
        Some(false),
        &[
            "Table.SelectColumns(@, {\"id\", \"n\", \"s\"})",
            "Table.SelectRows(@, each [n] <> null)",
            "Table.Pivot(Table.TransformColumnTypes(@, {{\"n\", type text}}, \"en-US\"), \
             List.Distinct(Table.TransformColumnTypes(@, {{\"n\", type text}}, \"en-US\")[n]), \"n\", \"s\")",
        ],
    ),
    dialog(
        "unpivot columns",
        Some(true),
        &[
            "Table.SelectColumns(@, {\"id\", \"n\", \"s\"})",
            "Table.Unpivot(@, {\"n\", \"s\"}, \"Attribute\", \"Value\")",
        ],
    ),
    // (SQL Server gives decimals of several scales one, which rounds them)
    but(
        &[Dialect::SqlServer],
        dialog(
            "unpivot decimals",
            Some(true),
            &[
                "Table.SelectColumns(@, {\"id\", \"m\", \"w\"})",
                "Table.Unpivot(@, {\"m\", \"w\"}, \"Attribute\", \"Value\")",
            ],
        ),
    ),
    dialog(
        "unpivot other columns",
        Some(false),
        &[
            "Table.SelectColumns(@, {\"id\", \"m\", \"s\"})",
            "Table.UnpivotOtherColumns(@, {\"id\"}, \"Attribute\", \"Value\")",
        ],
    ),
    ordered(dialog(
        "keep top rows",
        Some(true),
        &[
            "Table.Sort(@, {{\"id\", Order.Descending}})",
            "Table.FirstN(@, 7)",
        ],
    )),
    ordered(dialog(
        "keep bottom rows",
        Some(true),
        &["Table.Sort(@, {{\"id\", Order.Ascending}})", "Table.LastN(@, 7)"],
    )),
    ordered(dialog(
        "keep a range of rows",
        Some(true),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.Range(@, 4, 9)",
        ],
    )),
    ordered(dialog(
        "remove top rows",
        Some(true),
        &["Table.Sort(@, {{\"id\", Order.Ascending}})", "Table.Skip(@, 150)"],
    )),
    ordered(dialog(
        "remove alternate rows",
        Some(false),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.AlternateRows(@, 1, 1, 2)",
        ],
    )),
    // (MySQL's logical columns hold numbers, which two of them may differ by)
    but(
        &[Dialect::MySql, Dialect::MariaDb],
        dialog(
            "remove duplicates",
            Some(true),
            &["Table.SelectColumns(@, {\"n\", \"ok\"})", "Table.Distinct(@)"],
        ),
    ),
    dialog(
        "remove duplicates, then a filter and a sort",
        Some(true),
        &[
            "Table.SelectColumns(@, {\"n\", \"day\"})",
            "Table.Distinct(@)",
            "Table.SelectRows(@, each [n] <> 7)",
            "Table.Sort(@, {{\"n\", Order.Descending}})",
        ],
    ),
    ordered(dialog(
        "remove duplicates of a column",
        Some(false),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.Distinct(@, {\"n\"})",
        ],
    )),
    dialog(
        "keep duplicates",
        Some(true),
        &[
            "let columnNames = {\"n\", \"s\"}, addCount = Table.Group(@, columnNames, {{\"Count\", Table.RowCount, type number}}), \
             selectDuplicates = Table.SelectRows(addCount, each [Count] > 1), \
             removeCount = Table.RemoveColumns(selectDuplicates, \"Count\") \
             in Table.Join(@, columnNames, removeCount, columnNames, JoinKind.Inner)",
        ],
    ),
    dialog(
        "remove blank rows",
        Some(false),
        &[
            "Table.SelectColumns(@, {\"n\", \"s\", \"t\"})",
            "Table.SelectRows(@, each not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {\"\", null})))",
        ],
    ),
    dialog(
        "split by delimiter",
        Some(false),
        &[
            "Table.SplitColumn(@, \"t\", Splitter.SplitTextByDelimiter(\" \", QuoteStyle.Csv), {\"t.1\", \"t.2\"})",
        ],
    ),
    dialog(
        "split by number of characters",
        Some(false),
        &["Table.SplitColumn(@, \"t\", Splitter.SplitTextByPositions({0, 1}, false), {\"t.1\", \"t.2\"})"],
    ),
    dialog(
        "replace a text",
        Some(false),
        &["Table.ReplaceValue(@, \"a\", \"o\", Replacer.ReplaceText, {\"t\", \"e\"})"],
    ),
    dialog(
        "replace a value",
        Some(true),
        &["Table.ReplaceValue(@, null, 0, Replacer.ReplaceValue, {\"n\", \"m\"})"],
    ),
    ordered(dialog(
        "fill down",
        Some(true),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.FillDown(@, {\"n\", \"day\", \"m\"})",
        ],
    )),
    ordered(dialog(
        "fill down a text",
        None,
        &[
            "Table.Sort(@, {{\"id\", Order.Descending}})",
            "Table.FillDown(@, {\"t\", \"e\", \"ok\", \"f\"})",
        ],
    )),
    ordered(dialog(
        "fill up",
        Some(true),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.FillUp(@, {\"s\", \"m\"})",
        ],
    )),
    ordered(dialog(
        "add an index",
        Some(true),
        &[
            "Table.Sort(@, {{\"id\", Order.Ascending}})",
            "Table.AddIndexColumn(@, \"Index\", 1, 1, Int64.Type)",
        ],
    )),
];

/// Every window's steps give what they give over the rows imported, and a server answers whole
/// those the documentation says it does; what differs.
pub fn dialogs(server: &Server<'_>) -> Vec<String> {
    let mut failed = Vec::new();
    // (a date of a SQLite file is a text, and it has no decimal)
    let beyond = |s: &&str| s.contains("type nullable date") || s.contains("\"w\"");
    let beyond_sqlite = |d: &Dialog| d.steps.iter().any(beyond);
    for d in DIALOGS
        .iter()
        .filter(|d| server.dialect != Dialect::Sqlite || !beyond_sqlite(d))
    {
        let cols = d.apart.iter().map(|(name, by)| Col {
            apart: *by,
            ..Col::new(name, Kind::Odd, None)
        });
        let mut steps = strings(d.steps);
        if server.dialect.scatters() && d.name.starts_with("pivot") {
            // (the columns come in the order of the rows read)
            steps.push("Table.ReorderColumns(@, List.Sort(Table.ColumnNames(@)))".into());
        }
        let q = Query {
            steps,
            cols: cols.collect(),
            unique: Vec::new(),
            sorted: d.ordered.then(|| (vec!["id".to_string()], true)),
            made: 0,
            plain: true,
            written: false,
            dialect: server.dialect,
        };
        let (folded, imported) = (expression(server, &q, ""), expression(server, &q, "Table.Buffer"));
        let load = |m: &str| load_m_with(m, &server.options).map_err(|e| e.to_string());
        let (a, b) = (load(&folded), load(&imported));
        let sent = probe(&folded, &server.options).map_err(|e| e.to_string());
        let whole = sent.as_ref().is_ok_and(|p| p.folding == Folding::Folded);
        println!(
            "{:?}: {}: {}",
            server.dialect,
            d.name,
            if whole { "folded" } else { "read" }
        );
        let why = match (&b, difference(&q, &a, &b)) {
            (Err(e), _) => Some(format!("fails: {e}")),
            (Ok(t), None) if t.row_count() == 0 => Some("compares no row".into()),
            (_, None) if server.dialect.folds(d).is_some_and(|f| f != whole) => {
                Some(format!("folded whole: {whole}"))
            }
            (_, why) => why,
        };
        if let Some(why) = why {
            failed.push(format!(
                "{}: {}\n  sent: {sent:?}\n  {why}",
                d.name,
                d.steps.join("\n  ")
            ));
        }
    }
    failed
}

/// Steps on doubles that are no number, infinite or minus zero, which each server orders and compares its own
/// way: what differs. The random queries seldom meet them.
fn odd_doubles(server: &Server<'_>) -> Vec<String> {
    let mut steps: Vec<(String, bool)> = Vec::new();
    for op in COMPARISONS {
        for k in ["0", "5", "-5", "8999999999999999"] {
            steps.push((format!("Table.SelectRows(@, each [x] {op} {k})"), false));
        }
    }
    steps.push((
        "Table.SelectRows(@, each List.Contains({0, 5}, [x]))".into(),
        false,
    ));
    for order in ["Ascending", "Descending"] {
        steps.push((
            format!("Table.Sort(@, {{{{\"x\", Order.{order}}}, {{\"id\", Order.Ascending}}}})"),
            true,
        ));
    }
    for keys in ["", "\"n\"", "\"x\""] {
        steps.push((
            format!(
                "Table.Group(@, {{{keys}}}, {{{{\"Lo\", each List.Min([x])}}, {{\"Hi\", each List.Max([x])}}, \
                 {{\"Rows\", each Table.RowCount(_), Int64.Type}}}})"
            ),
            false,
        ));
    }
    // (each row with the rows of an equal double: two zeros are one key)
    steps.push((
        "Table.Group(Table.ExpandTableColumn(Table.NestedJoin(@, {\"x\"}, Table.SelectRows(@, each [x] <> null), {\"x\"}, \
         \"j\", JoinKind.LeftOuter), \"j\", {\"id\"}, {\"other\"}), {\"id\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}})"
            .into(),
        false,
    ));
    let mut failed = Vec::new();
    for (step, ordered) in steps {
        let q = Query {
            steps: vec![
                "Table.SelectColumns(@, {\"id\", \"n\", \"x\"})".into(),
                step.clone(),
            ],
            cols: Vec::new(),
            unique: Vec::new(),
            sorted: ordered.then(|| (vec!["x".to_string(), "id".to_string()], true)),
            made: 0,
            plain: true,
            written: false,
            dialect: server.dialect,
        };
        let (folded, imported) = (expression(server, &q, ""), expression(server, &q, "Table.Buffer"));
        let load = |m: &str| load_m_with(m, &server.options).map_err(|e| e.to_string());
        let (a, b) = (load(&folded), load(&imported));
        let why = match &b {
            Err(e) => Some(format!("fails: {e}")),
            Ok(_) => difference(&q, &a, &b),
        };
        if let Some(why) = why {
            let sent = probe(&folded, &server.options).map(|p| p.native.or(p.reason));
            failed.push(format!("{step}\n  sent: {sent:?}\n  {why}"));
        }
    }
    failed
}

/// Every random query gives, folded, what it gives over the rows imported; the source answers whole
/// at least a quarter of those it can (a twentieth on a server that folds fewer steps). So do the steps of the editor's windows ([`dialogs`]).
pub fn check(server: &Server<'_>) {
    create(server);
    let count = var("BICRAFT_FOLD_TEST_CASES").unwrap_or(300);
    let seed = var("BICRAFT_FOLD_TEST_SEED").unwrap_or(20_261_223);
    let one = var("BICRAFT_FOLD_TEST_CASE");
    let windows = if one.is_none() {
        let mut found = dialogs(server);
        found.extend(odd_doubles(server));
        found
    } else {
        Vec::new()
    };
    let (mut whole, mut part, mut written) = (0u64, 0u64, 0u64);
    let (mut failed, mut errors) = (Vec::new(), 0u64);
    let mut said = std::collections::BTreeMap::new();
    for case in (0..count).filter(|c| one.is_none_or(|o| o == *c)) {
        let mut r = Rng(seed.wrapping_mul(1_000_003).wrapping_add(case));
        let q = random_query(&mut r, server.dialect);
        let (folded, imported) = (expression(server, &q, ""), expression(server, &q, "Table.Buffer"));
        let sent = match probe(&folded, &server.options) {
            Ok(p) => {
                match p.folding {
                    Folding::Folded => whole += 1,
                    _ if q.written => written += 1,
                    _ => part += 1,
                }
                p.native.unwrap_or_else(|| p.reason.unwrap_or_default())
            }
            Err(e) => e.to_string(),
        };
        let load = |m: &str| load_m_with(m, &server.options).map_err(|e| e.to_string());
        let (a, b) = (load(&folded), load(&imported));
        if let Err(e) = &b {
            errors += 1;
            *said
                .entry(e.chars().take(140).collect::<String>())
                .or_insert(0u64) += 1;
        }
        if one.is_some() {
            println!("{folded}\n-- {sent}\n{a:?}\n{b:?}");
        }
        if let Some(why) = difference(&q, &a, &b) {
            failed.push(format!(
                "case {case}: {}\n  sent: {sent}\n  {why}",
                q.steps.join("\n  ")
            ));
        }
    }
    println!(
        "{:?}: {whole} of {count} folded whole, {part} in part, {written} up to their texts, {errors} fail either way, {} differ",
        server.dialect,
        failed.len()
    );
    // (a query that fails either way compares nothing: what they say)
    for (e, n) in &said {
        println!("  {n} times: {e}");
    }
    for (table, _) in &TABLES {
        (server.run)(&format!("DROP TABLE IF EXISTS {}", (server.name)(table)));
    }
    if server.dialect == Dialect::Postgres {
        (server.run)("DROP COLLATION IF EXISTS public.bicraft_fold_ci");
    }
    assert!(windows.is_empty(), "{}", windows.join("\n\n"));
    assert!(
        failed.is_empty(),
        "{} of {count} differ\n{}",
        failed.len(),
        failed.join("\n\n")
    );
    // (the steps that read the rows of a query as a table fold on the first four only)
    let share = match server.dialect {
        Dialect::Postgres | Dialect::MySql | Dialect::MariaDb | Dialect::SqlServer => 4,
        _ => 20,
    };
    assert!(
        one.is_some() || whole * share > whole + part,
        "{whole} of {count} folded whole"
    );
}
