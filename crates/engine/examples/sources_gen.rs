//! Dev aid: three tables unlike each other, each as a CSV file, a Parquet file, the SQL that loads it
//! into PostgreSQL, and the queries that read them (G736), for `refresh_bench`.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example sources_gen -- MODEL ROWS DIR [SERVER DATABASE]
//! cargo run --release -p bicraft-engine --example refresh_bench -- DIR [RUNS] [QUERY…]
//! ```
//!
//! `MODEL` is `texts` (seven columns, four of them texts, of which two nearly all distinct), `decimals` (eight
//! amounts, rates and measures of two to seventeen digits beside a key and a date) or `wide` (thirty
//! columns of few values, some mostly blank). Written into `DIR`: `MODEL.csv`, `MODEL.parquet`, one
//! `MODEL-SOURCE.m` per source, and `MODEL.sql`, whose types and `\copy` load the CSV file with `psql`;
//! `MODEL-sqlite.m` reads `MODEL.db`, a table `data` of the same columns, which any SQLite program can
//! make from the CSV file. The values are random with fixed seeds: the same at each run.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use bicraft_parquet::write::{Codec, Column, Encoding, File, Logical};

/// What a column holds.
#[derive(Clone, Copy)]
enum Kind {
    /// A whole number under the bound.
    Whole(u64),
    /// The number of the row.
    Key,
    /// An amount in hundredths under the bound.
    Cents(u64),
    /// A double of about seventeen digits.
    Measure,
    /// A double with four decimals, under the bound in ten-thousandths.
    Rate(u64),
    /// A day of ten years.
    Day,
    /// `PREFIX n`, of that many.
    Label(&'static str, u64),
    /// Three to nine words.
    Words,
    /// Sixteen hexadecimal digits.
    Reference,
}

struct Col {
    name: String,
    kind: Kind,
    /// Rows out of a hundred that are blank.
    blank: u64,
}

const WORDS: [&str; 24] = [
    "delivery", "late", "parcel", "customer", "asked", "for", "a", "refund", "invoice", "sent", "again",
    "colour", "wrong", "size", "returned", "by", "post", "called", "twice", "no", "answer", "paid", "in",
    "cash",
];

fn columns(model: &str, rows: u64) -> Option<Vec<Col>> {
    let col = |name: &str, kind| Col {
        name: name.into(),
        kind,
        blank: 0,
    };
    Some(match model {
        "texts" => vec![
            col("Id", Kind::Key),
            col("Customer", Kind::Label("Customer", (rows / 5).max(1))),
            col("City", Kind::Label("City", 500)),
            col("Comment", Kind::Words),
            col("Reference", Kind::Reference),
            col("Day", Kind::Day),
            col("Quantity", Kind::Whole(100)),
        ],
        "decimals" => vec![
            col("Id", Kind::Key),
            col("Day", Kind::Day),
            col("Price", Kind::Cents(100_000)),
            col("Amount", Kind::Cents(50_000_000)),
            col("Cost", Kind::Cents(5_000_000)),
            col("Rate", Kind::Rate(10_000)),
            col("Weight", Kind::Rate(5_000_000)),
            col("Measure", Kind::Measure),
            col("Level", Kind::Measure),
            Col {
                blank: 60,
                ..col("Discount", Kind::Cents(20_000))
            },
        ],
        "wide" => (0..30u32)
            .map(|i| Col {
                name: format!("C{i:02}"),
                kind: match i % 6 {
                    0 => Kind::Whole(10u64.saturating_pow(1 + i / 6)),
                    1 => Kind::Label("Kind", 20 * u64::from(i)),
                    2 => Kind::Cents(1_000 * u64::from(i)),
                    3 => Kind::Day,
                    4 => Kind::Rate(500 * u64::from(i)),
                    _ => Kind::Whole(5),
                },
                blank: if i % 3 == 0 { u64::from(i) * 3 } else { 0 },
            })
            .collect(),
        _ => return None,
    })
}

/// The random number of a row and a column.
fn mix(row: u64, column: u64) -> u64 {
    let mut z = row
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(column.wrapping_mul(0xD1B5_4A32_D192_ED03))
        .wrapping_add(0x1234_5678);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Col {
    /// The number a row holds, `None` when it is blank.
    fn number(&self, row: u64, column: u64) -> Option<u64> {
        let r = mix(row, column);
        if (r >> 40) % 100 < self.blank {
            return None;
        }
        Some(match self.kind {
            Kind::Key => row + 1,
            Kind::Whole(n) | Kind::Cents(n) | Kind::Rate(n) | Kind::Label(_, n) => r % n.max(1),
            Kind::Day => r % 3650,
            Kind::Measure | Kind::Words | Kind::Reference => r,
        })
    }

    fn write(&self, n: u64, out: &mut String) {
        let _ = match self.kind {
            Kind::Key | Kind::Whole(_) => write!(out, "{n}"),
            Kind::Cents(_) => write!(out, "{}.{:02}", n / 100, n % 100),
            Kind::Rate(_) => write!(out, "{}", rate(n)),
            Kind::Measure => write!(out, "{}", measure(n)),
            Kind::Day => {
                let (y, m, d) = bicraft_locale::calendar::civil_from_serial(day(n));
                write!(out, "{y}-{m:02}-{d:02}")
            }
            Kind::Label(prefix, _) => write!(out, "{prefix} {n}"),
            Kind::Reference => write!(out, "{n:016x}"),
            Kind::Words => {
                let count = 3 + n % 7;
                for i in 0..count {
                    let word = WORDS[(mix(n, i) % WORDS.len() as u64) as usize];
                    out.push_str(if i == 0 { "" } else { " " });
                    out.push_str(word);
                }
                Ok(())
            }
        };
    }

    fn sql(&self) -> &'static str {
        match self.kind {
            Kind::Key | Kind::Whole(_) => "bigint",
            Kind::Cents(_) => "numeric(18,2)",
            Kind::Rate(_) | Kind::Measure => "double precision",
            Kind::Day => "date",
            Kind::Label(..) | Kind::Words | Kind::Reference => "text",
        }
    }

    fn m(&self) -> &'static str {
        match self.kind {
            Kind::Key | Kind::Whole(_) => "Int64.Type",
            Kind::Cents(_) => "Currency.Type",
            Kind::Rate(_) | Kind::Measure => "type number",
            Kind::Day => "type date",
            Kind::Label(..) | Kind::Words | Kind::Reference => "type text",
        }
    }
}

fn rate(n: u64) -> f64 {
    n as f64 / 10_000.0
}

fn measure(n: u64) -> f64 {
    (n >> 11) as f64 / (1u64 << 53) as f64 * 1000.0
}

/// The serial of a day of the ten years from 2015.
fn day(n: u64) -> i64 {
    42_005 + n as i64
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sources_gen: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let usage = "usage: sources_gen texts|decimals|wide ROWS DIR [SERVER DATABASE]";
    let [model, rows, dir, server @ ..] = args else {
        return Err(usage.into());
    };
    let rows: u64 = rows.parse().map_err(|_| format!("not a row count: {rows}"))?;
    let cols = columns(model, rows).ok_or(usage)?;
    let dir = Path::new(dir);
    let put = |name: String, text: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    csv(&dir.join(format!("{model}.csv")), &cols, rows)?;
    put(format!("{model}.parquet"), &parquet(&cols, rows))?;

    let quoted = |ext: &str| {
        let path = dir.join(format!("{model}.{ext}"));
        path.display().to_string().replace('"', "\"\"")
    };
    let types: Vec<String> = cols
        .iter()
        .map(|c| format!("{{\"{}\", {}}}", c.name, c.m()))
        .collect();
    let types = types.join(", ");
    let typed = |source: String| {
        format!("let {source}, Typed = Table.TransformColumnTypes(Source, {{{types}}}, \"en-US\") in Typed")
    };
    let text = format!(
        "File = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001, QuoteStyle = \
         QuoteStyle.None]), Source = Table.PromoteHeaders(File, [PromoteAllScalars = true])",
        quoted("csv")
    );
    put(format!("{model}-csv.m"), typed(text).as_bytes())?;
    let file = format!(
        "Source = Parquet.Document(File.Contents(\"{}\"))",
        quoted("parquet")
    );
    put(format!("{model}-parquet.m"), typed(file).as_bytes())?;
    let file = format!(
        "Database = Odbc.DataSource(\"driver={{SQLite3 ODBC Driver}};database={}\", \
         [HierarchicalNavigation = true]), Source = Database{{[Name = \"data\", Kind = \"Table\"]}}[Data]",
        quoted("db")
    );
    put(format!("{model}-sqlite.m"), typed(file).as_bytes())?;
    if let [server, database] = server {
        // (as the Navigator writes it: the server's types are the columns')
        let table = format!(
            "let Database = PostgreSQL.Database(\"{server}\", \"{database}\"), Source = Database{{[Schema = \
             \"public\", Item = \"{model}\"]}}[Data] in Source"
        );
        put(format!("{model}-postgres.m"), table.as_bytes())?;
    }
    let types: Vec<String> = cols
        .iter()
        .map(|c| format!("\"{}\" {}", c.name, c.sql()))
        .collect();
    let sql = format!(
        "DROP TABLE IF EXISTS {model};\nCREATE UNLOGGED TABLE {model} ({});\n\\copy {model} FROM '{}' WITH \
         (FORMAT csv, HEADER true)\n",
        types.join(", "),
        dir.join(format!("{model}.csv")).display()
    );
    put(format!("{model}.sql"), sql.as_bytes())
}

fn csv(path: &Path, cols: &[Col], rows: u64) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::create(path).map_err(fail)?;
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    let mut out = names.join(",");
    out.push('\n');
    for row in 0..rows {
        for (c, col) in (0u64..).zip(cols) {
            if c > 0 {
                out.push(',');
            }
            if let Some(n) = col.number(row, c) {
                col.write(n, &mut out);
            }
        }
        out.push('\n');
        if out.len() > 1 << 20 {
            file.write_all(out.as_bytes()).map_err(fail)?;
            out.clear();
        }
    }
    file.write_all(out.as_bytes()).map_err(fail)
}

fn parquet(cols: &[Col], rows: u64) -> Vec<u8> {
    let mut file = File::new()
        .group_rows(1_048_576)
        .page_rows(65_536)
        .codec(Codec::Snappy);
    for (c, col) in (0u64..).zip(cols) {
        let numbers = (0..rows).map(|row| col.number(row, c));
        let name = col.name.as_str();
        let few = |n: u64| {
            if n <= 50_000 {
                Encoding::Dictionary
            } else {
                Encoding::Plain
            }
        };
        file = file.column(match col.kind {
            Kind::Key | Kind::Whole(_) => Column::int64(name, numbers.map(|n| n.map(|n| n as i64)).collect()),
            Kind::Cents(n) => Column::int64(name, numbers.map(|n| n.map(|n| n as i64)).collect())
                .logical(Logical::Decimal {
                    scale: 2,
                    precision: 18,
                })
                .encoding(few(n)),
            Kind::Rate(_) => Column::double(name, numbers.map(|n| n.map(rate)).collect()),
            Kind::Measure => Column::double(name, numbers.map(|n| n.map(measure)).collect()),
            Kind::Day => Column::int32(
                name,
                numbers.map(|n| n.map(|n| (day(n) - 25_569) as i32)).collect(),
            )
            .logical(Logical::Date),
            Kind::Label(..) | Kind::Words | Kind::Reference => {
                let texts: Vec<Option<String>> = numbers
                    .map(|n| {
                        n.map(|n| {
                            let mut s = String::new();
                            col.write(n, &mut s);
                            s
                        })
                    })
                    .collect();
                let most = if let Kind::Label(_, n) = col.kind {
                    n
                } else {
                    u64::MAX
                };
                Column::text(name, texts.iter().map(Option::as_deref).collect()).encoding(few(most))
            }
        });
    }
    file.to_bytes()
}
