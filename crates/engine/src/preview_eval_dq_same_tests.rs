//! The random models of the comparison of the fast paths written into real databases (PostgreSQL, MySQL
//! or MariaDB, SQL Server, ClickHouse, Trino, Db2): every query and every visual gives, over the tables
//! in DirectQuery (some of them Dual or imported), the answer of the same tables imported.
//!
//! Only the servers whose `BICRAFT_…_TEST_SERVER` (`host:port`) and user and password variables of the
//! connector are set ([`KINDS`]); a note and nothing else otherwise. The rows are written by the server's
//! own client, or by the command `BICRAFT_…_TEST_CLIENT` names (one of a container), which reads the
//! statements on its input; in a schema of the database `BICRAFT_…_TEST_DATABASE`, or a database of MySQL
//! and ClickHouse, that the test makes and drops.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others, `BICRAFT_FUZZ_FAILURES` shows
//! more of what differs.

use std::io::Write as _;
use std::process::{Command, Stdio};

use super::*;
use crate::direct_query::agg_tests::fold_tests::postgres::Source;

/// The databases: the connector, its M function, the prefix of its variables, the variable its client
/// reads the password from, and the database used when none is named.
const KINDS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "postgresql",
        "PostgreSQL.Database",
        "BICRAFT_POSTGRESQL",
        "PGPASSWORD",
        "postgres",
    ),
    ("mysql", "MySQL.Database", "BICRAFT_MYSQL", "MYSQL_PWD", ""),
    (
        "sqlserver",
        "Sql.Database",
        "BICRAFT_SQLSERVER",
        "SQLCMDPASSWORD",
        "tempdb",
    ),
    (
        "clickhouse",
        "ClickHouse.Database",
        "BICRAFT_CLICKHOUSE",
        "CLICKHOUSE_PASSWORD",
        "",
    ),
    (
        "starburst",
        "StarburstPresto.Contents",
        "BICRAFT_STARBURST",
        "TRINO_PASSWORD",
        "memory",
    ),
    ("db2", "DB2.Database", "BICRAFT_DB2", "DB2_PASSWORD", "TESTDB"),
];

/// Whether a query is refused before it runs because no relationship leads where it groups or joins: that check goes by the
/// cardinality, so one over a relationship that is limited by its tables' modes goes on to the evaluator, where the same
/// relationship written many to many does not.
fn unrelated(e: &str) -> bool {
    let e = e.to_lowercase();
    e.contains("[no-relationship]") || e.contains("[no-common-join-columns]")
}

/// A database the models are written into.
struct Server {
    connector: &'static str,
    function: &'static str,
    /// `host:port`.
    at: String,
    database: String,
    user: String,
    password: String,
    /// The variable its client reads the password from.
    password_in: &'static str,
    /// The command that reads the statements, when it is not the server's own client.
    client: Option<String>,
    /// MySQL itself, whose collations are not all MariaDB's.
    oracle_mysql: bool,
    /// The fake server that holds the tables, in place of a real one.
    fake: Option<Source>,
    /// Its sums past 64 bits are their bound, as MySQL casts them.
    saturates: bool,
}

fn servers() -> Vec<Server> {
    let mut out = Vec::new();
    for &(connector, function, prefix, password_in, database) in KINDS {
        let of = |n: &str| std::env::var(format!("{prefix}_{n}")).ok();
        let some = |n: &str| of(n).filter(|v| !v.is_empty());
        if let (Some(at), Some(user), Some(password)) = (some("TEST_SERVER"), some("USER"), of("PASSWORD")) {
            let mut v = Server {
                connector,
                function,
                at,
                database: some("TEST_DATABASE").unwrap_or_else(|| database.into()),
                user,
                password,
                password_in,
                client: some("TEST_CLIENT"),
                oracle_mysql: false,
                fake: None,
                saturates: false,
            };
            v.oracle_mysql = connector == "mysql" && !v.send("SELECT VERSION();").contains("MariaDB");
            out.push(v);
        }
    }
    if out.is_empty() {
        eprintln!("note: no BICRAFT_…_TEST_SERVER of a database: skipped");
    }
    out
}

impl Server {
    /// The fake PostgreSQL server of the tests of the grouped queries.
    fn fake() -> Server {
        let source = Source::start();
        Server {
            connector: "postgresql",
            function: "PostgreSQL.Database",
            at: source.server(),
            database: "shop".into(),
            user: String::new(),
            password: String::new(),
            password_in: "",
            client: None,
            oracle_mysql: false,
            fake: Some(source),
            saturates: false,
        }
    }

    /// Holds the tables of `d` from now on, typed as `typed` says.
    fn write(&self, typed: &Typed, d: &Data) {
        let Some(fake) = &self.fake else {
            self.send(&typed.sql(self, d));
            return;
        };
        let tables: Vec<_> = d
            .tables
            .iter()
            .map(|t| {
                let columns = t.columns.iter().map(|c| (c.name, c.ty, c.values.as_slice()));
                (t.name, columns.collect())
            })
            .collect();
        fake.hold(&tables, self.saturates);
    }

    /// Whether its doubles hold NaN and infinities.
    fn holds_nan(&self) -> bool {
        matches!(self.connector, "postgresql" | "clickhouse" | "starburst")
    }

    /// Whether a schema of [`Server::database`] holds the tables, and not a database of its own.
    fn has_schemas(&self) -> bool {
        !matches!(self.connector, "mysql" | "clickhouse")
    }

    /// Runs `sql` with the server's own client: what it answers.
    fn send(&self, sql: &str) -> String {
        let (host, port) = self.at.split_once(':').unwrap_or((self.at.as_str(), ""));
        let (user, database) = (self.user.as_str(), self.database.as_str());
        let line: Vec<&str> = match (&self.client, self.connector) {
            (Some(own), _) => own.split_whitespace().collect(),
            (None, "postgresql") => vec![
                "psql",
                "-X",
                "-q",
                "-v",
                "ON_ERROR_STOP=1",
                "-h",
                host,
                "-p",
                port,
                "-U",
                user,
                database,
            ],
            (None, "mysql") => vec![
                "mysql",
                "--default-character-set=utf8mb4",
                "-h",
                host,
                "-P",
                port,
                "-u",
                user,
            ],
            (None, "sqlserver") => vec![
                "sqlcmd", "-C", "-b", "-I", "-x", "-f", "65001", "-S", host, "-U", user, "-d", database,
            ],
            (None, "clickhouse") => vec!["clickhouse-client", "--host", host, "--user", user],
            (None, "starburst") => vec!["trino", "--user", user],
            (None, _) => vec!["db2", "-t", "-s", "+o"],
        };
        let mut child = Command::new(line[0])
            .args(&line[1..])
            .env(self.password_in, &self.password)
            .env("PGCLIENTENCODING", "UTF8")
            .env("PGOPTIONS", "-c client_min_messages=warning")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("the client of {}: {e}", self.connector));
        // (a statement refused closes the pipe: what the client says of it is shown below)
        let _ = child.stdin.take().unwrap().write_all(sql.as_bytes());
        let out = child.wait_with_output().unwrap();
        let told = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "{}: {told}{}",
            self.connector,
            String::from_utf8_lossy(&out.stderr)
        );
        told
    }

    fn quoted(&self, name: &str) -> String {
        match self.connector {
            "mysql" => format!("`{}`", name.replace('`', "``")),
            "clickhouse" => format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`")),
            "sqlserver" => format!("[{}]", name.replace(']', "]]")),
            _ => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }

    /// The query of table `name` of `schema`.
    fn query(&self, schema: &str, name: &str) -> String {
        let text = |t: &str| t.replace('"', "\"\"");
        let name = text(name);
        let by_name = |steps: &[(&str, &str)]| {
            let step = |(n, k): &(&str, &str)| format!("{{[Name=\"{n}\",Kind=\"{k}\"]}}[Data]");
            steps.iter().map(step).collect::<String>()
        };
        let (args, found) = if matches!(self.connector, "clickhouse" | "starburst") {
            let (host, port) = self.at.split_once(':').unwrap();
            let steps = if self.connector == "clickhouse" {
                by_name(&[(schema, "Database"), (&name, "Table")])
            } else {
                by_name(&[(&self.database, "Database"), (schema, "Schema"), (&name, "Table")])
            };
            (format!("\"{host}\", {port}"), steps)
        } else {
            let database = if self.has_schemas() {
                &self.database
            } else {
                schema
            };
            (
                format!("\"{}\", \"{database}\"", self.at),
                format!("{{[Schema=\"{schema}\", Item=\"{name}\"]}}[Data]"),
            )
        };
        format!(
            "let\n    Source = {}({args}),\n    T = Source{found}\nin\n    T",
            self.function
        )
    }
}

/// How a model's columns are typed at the source.
#[derive(Debug, Clone)]
struct Typed {
    schema: String,
    /// The days of `Cal` are dates, not times.
    days: bool,
    /// Whole numbers that fit in 32 bits are held in 32 bits.
    narrow: bool,
    /// The collation of the texts, among those of the server.
    collation: usize,
    /// Another type of the source for the same values: `money`, `datetimeoffset`, `LowCardinality`…
    other: bool,
    /// Reserved words, quotes and spaces in the names of the source.
    odd: bool,
    /// Without the one-to-one relationship, which keeps the visuals of two facts on the rows.
    apart: bool,
    /// The most rows a statement may bring back, now and then fewer than the tables have: an answer is
    /// then refused, never cut.
    most: usize,
    /// The mode of each table: DirectQuery but where named.
    modes: Vec<(&'static str, &'static str)>,
}

impl Typed {
    fn of(r: &mut Rng, schema: String) -> Typed {
        let mut modes = Vec::new();
        let kind = r.below(7);
        for t in ["Cat", "Prod", "Info", "Cal", "Team", "Plans"] {
            // all in DirectQuery, Dual ones, imported ones, both
            let mode = match kind {
                1 if r.chance(60) => "dual",
                2 if r.chance(50) => "import",
                3 => *r.pick(&["dual", "import", "directQuery"]),
                _ => continue,
            };
            if mode != "directQuery" {
                modes.push((t, mode));
            }
        }
        Typed {
            schema,
            days: r.chance(60),
            narrow: r.chance(50),
            collation: r.below(4) as usize,
            other: r.chance(40),
            odd: r.chance(40),
            apart: r.chance(50),
            most: if r.chance(12) { 60 } else { 1_000_000 },
            modes,
        }
    }

    fn mode(&self, table: &str) -> &'static str {
        let m = self.modes.iter().find(|(t, _)| *t == table);
        m.map_or("directQuery", |(_, m)| m)
    }

    /// The source's name of a table or a column of the model.
    fn name(&self, v: &Server, name: &str) -> String {
        let n = match name {
            _ if !self.odd || v.fake.is_some() => name.to_string(),
            "Sales" => "order".into(),
            "Cal" => "c\"d ]e".into(),
            "Id" => "key \"1\"".into(),
            "Qty" => "select".into(),
            "Tag" => "group".into(),
            "Name" => "from".into(),
            "Amount" => "a]b[c".into(),
            "Weight" => "w`x".into(),
            "Prod" => "l'été".into(),
            other => format!("{other} of"),
        };
        // (Trino's names have no case)
        if v.connector == "starburst" {
            n.to_lowercase()
        } else {
            n
        }
    }

    /// Whether the column holds moments of a time zone.
    fn zoned(&self, v: &Server, c: &Column) -> bool {
        self.other && c.name == "Ship" && matches!(v.connector, "sqlserver" | "starburst")
    }

    fn column(&self, v: &Server, t: &Table, c: &Column) -> String {
        let small = |v: &CellValue| match v {
            CellValue::Int(n) => i32::try_from(*n).is_ok(),
            _ => true,
        };
        let day = |v: &CellValue| match v {
            CellValue::DateTime(x) => x.fract() == 0.0,
            _ => true,
        };
        let narrow = self.narrow && c.values.iter().all(small);
        let days = self.days && c.values.iter().all(day);
        let ty = match (v.connector, c.ty) {
            ("clickhouse", "int64") => if narrow { "Int32" } else { "Int64" }.into(),
            ("clickhouse", "decimal") => "Decimal(19,4)".into(),
            ("clickhouse", "double") => "Float64".into(),
            ("clickhouse", "dateTime") if days => "Date32".into(),
            ("clickhouse", "dateTime") => "DateTime64(3, 'UTC')".into(),
            ("clickhouse", "boolean") => "Bool".into(),
            ("clickhouse", _) if self.other => return "LowCardinality(Nullable(String))".into(),
            ("clickhouse", _) => "String".into(),
            (_, "int64") if narrow => "integer".into(),
            (_, "int64") => "bigint".into(),
            ("sqlserver", "decimal") if self.other => "money".into(),
            (_, "decimal") => "decimal(19,4)".into(),
            ("sqlserver", "double") => "float".into(),
            ("starburst" | "db2", "double") => "double".into(),
            (_, "double") => "double precision".into(),
            ("sqlserver", "dateTime") if self.zoned(v, c) => "datetimeoffset".into(),
            ("starburst", "dateTime") if self.zoned(v, c) => "timestamp(3) with time zone".into(),
            (_, "dateTime") if days => "date".into(),
            ("postgresql" | "starburst" | "db2", "dateTime") => "timestamp".into(),
            ("sqlserver", "dateTime") if !self.other => "datetime2".into(),
            (_, "dateTime") => "datetime".into(),
            ("sqlserver", "boolean") => "bit".into(),
            (_, "boolean") => "boolean".into(),
            _ => {
                let size = if t.name == "Cat" { 40 } else { 60 };
                let of: [&str; 4] = match v.connector {
                    "postgresql" => ["", " COLLATE \"C\"", " COLLATE \"en-x-icu\"", " COLLATE ci"],
                    "mysql" if v.oracle_mysql => [
                        " COLLATE utf8mb4_bin",
                        " COLLATE utf8mb4_general_ci",
                        " COLLATE utf8mb4_0900_ai_ci",
                        " COLLATE utf8mb4_0900_bin",
                    ],
                    "mysql" => [
                        " COLLATE utf8mb4_bin",
                        " COLLATE utf8mb4_general_ci",
                        " COLLATE utf8mb4_unicode_ci",
                        " COLLATE utf8mb4_nopad_bin",
                    ],
                    "sqlserver" => [
                        "",
                        " COLLATE Latin1_General_BIN2",
                        " COLLATE Latin1_General_100_CI_AI",
                        " COLLATE Latin1_General_100_CS_AS_SC",
                    ],
                    _ => ["", "", "", ""],
                };
                // (Db2 counts bytes)
                let (ty, size) = match v.connector {
                    "sqlserver" => ("nvarchar", size),
                    "db2" => ("varchar", size * 4),
                    _ => ("varchar", size),
                };
                format!("{ty}({size}){}", of[self.collation])
            }
        };
        if v.connector == "clickhouse" {
            format!("Nullable({ty})")
        } else {
            ty
        }
    }

    /// The statements that write `d` in its schema.
    fn sql(&self, v: &Server, d: &Data) -> String {
        let name = &self.schema;
        let mut out = match v.connector {
            "postgresql" => format!(
                "BEGIN; DROP SCHEMA IF EXISTS {name} CASCADE; CREATE SCHEMA {name}; SET search_path = {name};\n\
                 CREATE COLLATION ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false);\n"
            ),
            "mysql" => format!(
                "DROP DATABASE IF EXISTS {name}; CREATE DATABASE {name} CHARACTER SET utf8mb4; USE {name};\n\
                 SET sql_mode = 'NO_BACKSLASH_ESCAPES';\n"
            ),
            "clickhouse" => format!("CREATE DATABASE IF NOT EXISTS {name};\n"),
            "sqlserver" => format!("IF SCHEMA_ID('{name}') IS NULL EXEC('CREATE SCHEMA {name}');\nGO\n"),
            "starburst" => format!("CREATE SCHEMA IF NOT EXISTS {}.{name};\n", v.database),
            _ => v.begin(),
        };
        for t in &d.tables {
            let table = self.table(v, t.name);
            let cols: Vec<String> = t
                .columns
                .iter()
                .map(|c| format!("{} {}", v.quoted(&self.name(v, c.name)), self.column(v, t, c)))
                .collect();
            if matches!(v.connector, "sqlserver" | "clickhouse" | "starburst" | "db2") {
                let _ = writeln!(out, "DROP TABLE IF EXISTS {table};");
            }
            let engine = if v.connector == "clickhouse" {
                " ENGINE = MergeTree ORDER BY tuple()"
            } else {
                ""
            };
            let _ = writeln!(out, "CREATE TABLE {table} ({}){engine};", cols.join(", "));
            if t.rows() == 0 {
                continue;
            }
            let zoned: Vec<bool> = t.columns.iter().map(|c| self.zoned(v, c)).collect();
            let rows: Vec<String> = (0..t.rows())
                .map(|k| {
                    let cells = t.columns.iter().zip(&zoned).map(|(c, z)| {
                        // (a zero date of MySQL is null for M)
                        let zero = v.connector == "mysql" && self.other && k % 2 == 0;
                        match &c.values[k] {
                            CellValue::Null if zero && c.ty == "dateTime" => "0".into(),
                            x => v.literal(x, *z),
                        }
                    });
                    format!("({})", cells.collect::<Vec<_>>().join(","))
                })
                .collect();
            let _ = writeln!(out, "INSERT INTO {table} VALUES {};", rows.join(",\n"));
        }
        match v.connector {
            "postgresql" => out.push_str("COMMIT;\n"),
            "sqlserver" => out.push_str("GO\n"),
            _ => {}
        }
        out
    }

    /// Table `name` of the model in a statement.
    fn table(&self, v: &Server, name: &str) -> String {
        let table = v.quoted(&self.name(v, name));
        match v.connector {
            "postgresql" | "mysql" => table,
            "starburst" => format!("{}.{}.{table}", v.database, self.schema),
            "db2" => format!("{}.{table}", v.quoted(&self.schema)),
            _ => format!("{}.{table}", self.schema),
        }
    }

    fn drop(&self, v: &Server, d: &Data) {
        if v.fake.is_some() {
            return;
        }
        let name = &self.schema;
        let tables = || {
            d.tables
                .iter()
                .map(|t| format!("DROP TABLE {};\n", self.table(v, t.name)))
        };
        v.send(&match v.connector {
            "postgresql" => format!("DROP SCHEMA {name} CASCADE;"),
            "mysql" | "clickhouse" => format!("DROP DATABASE {name};"),
            "sqlserver" => format!("{}DROP SCHEMA {name};\nGO\n", tables().collect::<String>()),
            "starburst" => format!(
                "{}DROP SCHEMA {}.{name};",
                tables().collect::<String>(),
                v.database
            ),
            _ => format!("{}{}", v.begin(), tables().collect::<String>()),
        });
    }
}

impl Server {
    /// What a client that names its database in a statement is sent first.
    fn begin(&self) -> String {
        format!(
            "CONNECT TO {} USER {} USING {};\n",
            self.database, self.user, self.password
        )
    }

    /// `x` as the server writes it; `zoned`, a moment of a time zone.
    fn literal(&self, x: &CellValue, zoned: bool) -> String {
        let kind = self.connector;
        match x {
            CellValue::Null => "NULL".into(),
            CellValue::Int(n) => n.to_string(),
            CellValue::Real(x) if !x.is_finite() => {
                let sign = if *x < 0.0 { "-" } else { "" };
                match (kind, x.is_nan()) {
                    ("postgresql", true) => "'NaN'".into(),
                    ("postgresql", _) => format!("'{sign}Infinity'"),
                    ("clickhouse", true) => "nan".into(),
                    ("clickhouse", _) => format!("{sign}inf"),
                    (_, true) => "nan()".into(),
                    _ => format!("{sign}infinity()"),
                }
            }
            CellValue::Real(x) => format!("{x:e}"),
            CellValue::Decimal(n) => {
                let u = n.unsigned_abs();
                let sign = if *n < 0 { "-" } else { "" };
                let digits = format!("{sign}{}.{:04}", u / 10_000, u % 10_000);
                // (a number with a point is a double there)
                if kind == "clickhouse" {
                    format!("'{digits}'")
                } else {
                    digits
                }
            }
            CellValue::DateTime(x) => {
                let (y, m, d) = super::super::ymd(x.floor() as i64);
                let hour = ((x - x.floor()) * 24.0).round();
                let moment = format!("{y:04}-{m:02}-{d:02} {hour:02}:00:00");
                match kind {
                    "sqlserver" if zoned => format!("'{moment} +00:00'"),
                    "sqlserver" => format!("'{y:04}-{m:02}-{d:02}T{hour:02}:00:00'"),
                    "starburst" if zoned => format!("TIMESTAMP '{moment} UTC'"),
                    "starburst" if hour == 0.0 => format!("DATE '{y:04}-{m:02}-{d:02}'"),
                    "starburst" => format!("TIMESTAMP '{moment}'"),
                    _ => format!("'{moment}'"),
                }
            }
            CellValue::Bool(b) if kind == "sqlserver" => i32::from(*b).to_string(),
            CellValue::Bool(b) => b.to_string(),
            CellValue::Text(s) => {
                let s = s.replace('\'', "''");
                match kind {
                    "sqlserver" => format!("N'{s}'"),
                    "clickhouse" => format!("'{}'", s.replace('\\', "\\\\")),
                    _ => format!("'{s}'"),
                }
            }
        }
    }
}

/// Puts in `d` what only a source gives: dates at the ends of the calendar, NaN and infinities where the
/// type has them.
fn at_the_limits(r: &mut Rng, d: &mut Data, v: &Server) {
    let nan = v.holds_nan();
    let (far, nans) = (r.chance(25), nan && r.chance(20));
    let infinite = nan && v.fake.is_none() && r.chance(15);
    for c in d.tables.iter_mut().flat_map(|t| &mut t.columns) {
        let days = far && matches!(c.name, "Ship" | "Date") && c.values.len() != 1;
        for x in &mut c.values {
            if days && c.name == "Ship" && r.chance(4) {
                *x = CellValue::DateTime(*r.pick(&[2_958_465.0, -36_522.0, 1.0, 0.0, -1.0, 60.0, 61.0]));
            }
            if nans && c.ty == "double" && r.chance(4) {
                *x = CellValue::Real(f64::NAN);
            }
            if infinite && c.ty == "double" && r.chance(4) {
                *x = CellValue::Real(*r.pick(&[f64::INFINITY, f64::NEG_INFINITY]));
            }
            // (ClickHouse's dates are of the years 1900 to 2299)
            if v.connector == "clickhouse"
                && let CellValue::DateTime(t) = x
            {
                *t = t.clamp(2.0, 146_000.0);
            }
        }
    }
}

/// Texts equal to a constant by DAX's `=` and stored apart by the model, each with what takes its place.
const APART: &[(&str, &str)] = &[("É", "é"), ("straße", "strasse"), ("ﬁ", "fi")];

/// A constant of a DAX expression, or of a filter's comparison, is compared with an imported column by how the model stores texts, with a DirectQuery one
/// by DAX's `=` (docs/formats/model-objects.md, "Composite measures from the groups"): either the data has one
/// spelling of such texts, or (`constants`) the questions have none.
fn one_spelling(d: &mut Data) {
    for v in d
        .tables
        .iter_mut()
        .flat_map(|t| &mut t.columns)
        .flat_map(|c| &mut c.values)
    {
        if let CellValue::Text(t) = v {
            for (from, to) in APART {
                *t = t.replace(from, to);
            }
        }
    }
}

/// `t` with the constants of [`APART`] in the data's one spelling, or (`constants`) others.
fn respelt(t: &str, constants: bool) -> String {
    APART.iter().fold(t.to_string(), |t, (from, to)| {
        let quoted = |w: &str| format!("\"{w}\"");
        if constants {
            let t = t.replace(&quoted(from), "\"zz\"");
            t.replace(&quoted(to), "\"01\"")
        } else {
            t.replace(&quoted(from), &quoted(to))
        }
    })
}

/// A model over the source, once in DirectQuery and once imported.
struct Pair<'a> {
    v: &'a Server,
    typed: Typed,
    dq: Session,
    imported: Session,
    _dirs: (TempDir, TempDir),
}

impl<'a> Pair<'a> {
    fn new(v: &'a Server, mut typed: Typed, d: &Data) -> Pair<'a> {
        // (two tables of one to one, both filtered by roles: many to many, a model cannot take each filter to the other)
        let filtered = |t: &str| d.roles.iter().flatten().any(|(x, _)| *x == t);
        let (info, prod) = (typed.mode("Info"), typed.mode("Prod"));
        if filtered("Info") && filtered("Prod") && crate::storage_mode::limited(info, prod) {
            typed.modes.retain(|(t, _)| *t != "Info");
            typed.modes.push(("Info", prod));
        }
        v.write(&typed, d);
        let dirs = (TempDir::new("dq-same"), TempDir::new("dq-same"));
        let make = |dir: &TempDir, live: bool| {
            let mut s = Session::new();
            if let Some(fake) = &v.fake {
                fake.allow(&mut s);
            }
            for (id, mut p) in steps(d, false) {
                if typed.apart && p["from"] == "Info[Id]" {
                    continue;
                }
                let mut mode = None;
                if id == "table.add" {
                    let name = p["name"].as_str().unwrap().to_string();
                    let schema = if v.fake.is_some() { "public" } else { &typed.schema };
                    p["partition"]["expression"] = json!(v.query(schema, &typed.name(v, &name)));
                    mode = Some(json!({"table": name, "mode": typed.mode(&name)}));
                } else if id == "column.add" {
                    p["source_column"] = json!(typed.name(v, p["name"].as_str().unwrap()));
                } else if id == "relationship.add" && !live {
                    // a relationship between an imported table and one in DirectQuery has no side known to be one, as one
                    // that is many to many between tables all imported
                    let mode = |end: &str| typed.mode(p[end].as_str().unwrap().split('[').next().unwrap());
                    if crate::storage_mode::limited(mode("from"), mode("to")) {
                        if p["from_cardinality"] == "one" {
                            p["cross_filter"] = json!("both");
                            // (refused beside a role on its second table, whose filter goes that way by itself)
                            let to = p["to"].as_str().unwrap().split('[').next().unwrap();
                            if d.roles.iter().flatten().all(|(t, _)| *t != to) {
                                p["security_filtering"] = json!("both");
                            }
                        } else if p["cross_filter"].is_null() {
                            p["cross_filter"] = json!("single");
                        }
                        p["from_cardinality"] = json!("many");
                        p["to_cardinality"] = json!("many");
                    }
                }
                run(&mut s, id, p);
                if live && let Some(m) = mode.filter(|m| m["mode"] != "import") {
                    run(&mut s, "table.set_storage_mode", m);
                }
            }
            run(&mut s, "report.new", json!({}));
            let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
            run(
                &mut s,
                "page.rename",
                json!({"page": page, "display_name": "Main"}),
            );
            run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Same"}));
            s
        };
        let mut p = Pair {
            v,
            dq: make(&dirs.0, true),
            imported: make(&dirs.1, false),
            typed,
            _dirs: dirs,
        };
        p.read();
        p
    }

    /// Reads the source again.
    fn read(&mut self) {
        let allow = json!({"allow_connectors": [self.v.connector]});
        run(&mut self.imported, "model.refresh", allow.clone());
        if !self.typed.modes.is_empty() {
            run(&mut self.dq, "model.refresh", allow);
        }
        run(
            &mut self.dq,
            "view.set_direct_query",
            json!({"allow_connectors": [self.v.connector], "max_rows": self.typed.most}),
        );
    }

    fn view(&mut self, d: &Data, secured: bool) {
        view(&mut self.dq, d, secured);
        view(&mut self.imported, d, secured);
    }
}

/// What is asked of both sessions.
#[derive(Clone)]
enum Asked {
    Query(Part),
    Text(String),
    Visual(Shown),
    /// A visual of measures added for it.
    Measured(Shown, Vec<Part>),
}

/// The name of the `i`-th measure added for a visual.
const ADDED: &[&str] = &["Own A", "Own B"];

/// How a visual reads the source: `Settings::joined`, `sent`, `rows_only` and `counted`.
type Path = (bool, bool, bool, bool);

impl Asked {
    fn what(&self) -> String {
        match self {
            Asked::Query(q) => q.text(),
            Asked::Text(q) => q.clone(),
            Asked::Visual(v) => v.what.clone(),
            Asked::Measured(v, m) => {
                let m: Vec<String> = m.iter().map(Part::text).collect();
                format!("{} of {m:#?}", v.what)
            }
        }
    }

    /// The same with its constants [`respelt`].
    fn respelt(self, constants: bool) -> Asked {
        fn part(p: Part, constants: bool) -> Part {
            Part {
                kind: p.kind,
                around: p.around.iter().map(|t| respelt(t, constants)).collect(),
                parts: p.parts.into_iter().map(|p| part(p, constants)).collect(),
            }
        }
        match self {
            Asked::Query(q) => Asked::Query(part(q, constants)),
            Asked::Text(q) => Asked::Text(respelt(&q, constants)),
            Asked::Measured(v, m) => match Asked::Visual(v).respelt(constants) {
                Asked::Visual(v) => Asked::Measured(v, m.into_iter().map(|p| part(p, constants)).collect()),
                other => other,
            },
            Asked::Visual(mut v) => {
                // (a list's items are members of the column on either way: they stay as they are)
                for (_, p) in v.then.iter_mut().filter(|(_, p)| p["in"].is_null()) {
                    *p = serde_json::from_str(&respelt(&p.to_string(), constants)).unwrap();
                }
                v.what = respelt(&v.what, constants);
                Asked::Visual(v)
            }
        }
    }

    /// The same with one thing less.
    fn simpler(&self) -> Vec<Asked> {
        match self {
            Asked::Query(q) => {
                let long = q.text().len();
                let less = q.simpler().into_iter().filter(|p| p.text().len() < long);
                less.map(Asked::Query).collect()
            }
            Asked::Text(_) => Vec::new(),
            Asked::Measured(v, m) => {
                let mut out: Vec<Asked> = Asked::Visual(v.clone())
                    .simpler()
                    .into_iter()
                    .filter_map(|a| match a {
                        Asked::Visual(v) => Some(Asked::Measured(v, m.clone())),
                        _ => None,
                    })
                    .collect();
                for (i, p) in m.iter().enumerate() {
                    let long = p.text().len();
                    for less in p.simpler().into_iter().filter(|p| p.text().len() < long) {
                        let mut m = m.clone();
                        m[i] = less;
                        out.push(Asked::Measured(v.clone(), m));
                    }
                }
                out
            }
            Asked::Visual(v) => {
                let mut out = Vec::new();
                for i in 0..v.then.len() {
                    let mut v = v.clone();
                    v.then.remove(i);
                    out.push(v);
                }
                let fields = v.add["fields"].as_array().map_or(0, Vec::len);
                for i in (0..fields).filter(|_| fields > 1) {
                    let mut v = v.clone();
                    if let Some(f) = v.add["fields"].as_array_mut() {
                        f.remove(i);
                    }
                    out.push(v);
                }
                for v in &mut out {
                    v.what = format!("{} {} then {:?}", v.add["visual_type"], v.add["fields"], v.then);
                }
                out.into_iter().map(Asked::Visual).collect()
            }
        }
    }

    fn answer(&self, s: &mut Session) -> Answer {
        match self {
            Asked::Query(q) => evaluate(s, &q.text(), true),
            Asked::Text(q) => evaluate(s, q, true),
            Asked::Measured(v, m) => {
                for (name, p) in ADDED.iter().zip(m) {
                    run(
                        s,
                        "measure.add",
                        json!({"table": "Sales", "name": name, "expression": p.text(), "force": true}),
                    );
                }
                let a = Asked::Visual(v.clone()).answer(s);
                for (name, _) in ADDED.iter().zip(m) {
                    run(s, "measure.remove", json!({"name": name, "force": true}));
                }
                a
            }
            Asked::Visual(v) => {
                let name = s.execute("visual.add", &v.add)?["visual"].clone();
                let mut told = Ok(Value::Null);
                for (id, p) in &v.then {
                    let mut p = p.clone();
                    p["page"] = json!("Main");
                    p["visual"] = name.clone();
                    told = told.and_then(|_| s.execute(id, &p));
                }
                let p = json!({"page": "Main", "visual": name, "limit": 1_000});
                let rows = super::super::query::without_time_budget(|| s.execute("visual.rows", &p));
                run(s, "visual.remove", json!({"page": "Main", "visual": name}));
                // (an error names the visual, by a random name)
                let of = |e: String| e.replace(name.as_str().unwrap_or_default(), "it");
                told.map_err(of)?;
                Ok(rows.map_err(of)?["data"].clone())
            }
        }
    }

    /// What the two sessions answer differently; `None`: nothing.
    fn differs(&self, p: &mut Pair<'_>, path: Path, size: f64, tally: &mut Seen) -> Option<String> {
        (
            p.dq.direct_query.joined,
            p.dq.direct_query.sent,
            p.dq.direct_query.rows_only,
            p.dq.direct_query.counted,
        ) = path;
        fresh(&mut p.dq);
        fresh(&mut p.imported);
        let want = self.answer(&mut p.imported);
        let mut got = self.answer(&mut p.dq);
        let note = got
            .as_mut()
            .ok()
            .and_then(|v| v.as_object_mut()?.remove("direct_query"))
            .unwrap_or_default();
        tally.note(&note);
        let refused = |a: &Answer| {
            match a {
                Ok(v) if v["status"].is_string() && v["status"] != "ok" => {
                    Some(v["reason"].as_str().unwrap_or_default().to_string())
                }
                Ok(v) if stopped(v) => Some("stopped".to_string()),
                Ok(_) => None,
                Err(e) => Some(e.clone()),
            }
            // (RELATED says that the relationship is limited, which nothing but the tables' modes tells)
            .map(|e| {
                e.split(": the relationship is limited")
                    .next()
                    .unwrap_or(&e)
                    .to_string()
            })
        };
        // past a limit, either may say so in its own words
        let limit = |t: &str| {
            gave_up(&Err(t.to_string()))
                || t == "stopped"
                || t.contains("more than")
                || t.contains("take longer than")
                || t.contains("subtotals could not be evaluated")
        };
        // (a source cut short does not tell the keys a blank item is looked for with, and says so)
        if p.typed.most < 1_000 && got.as_ref().is_ok_and(|v| v["blank_item_reason"].is_string()) {
            tally.short += 1;
            return None;
        }
        // (nor does it always tell the order asked for, and says that too)
        let cut = |v: &Value, what: &str| {
            let told = v["cut_short"].as_array().into_iter().flatten();
            told.into_iter()
                .any(|c| c["what"] == what && c["why"].as_str().is_some_and(limit))
        };
        if p.typed.most < 1_000 && got.as_ref().is_ok_and(|v| cut(v, "order")) {
            tally.short += 1;
            return None;
        }
        if p.typed.modes.iter().any(|(_, m)| *m == "import")
            && refused(&want).as_ref().is_some_and(|e| unrelated(e))
        {
            tally.refused += 1;
            return None;
        }
        let (a, b) = match (refused(&want), refused(&got)) {
            (None, None) => {
                let (mut a, mut b) = (spelt(&want.ok()?), spelt(&got.ok()?));
                // (nor does a source cut short tell how a column it was not asked for sorts another)
                if p.typed.most < 1_000 {
                    for i in 0..b["columns"].as_array().map_or(0, Vec::len) {
                        if b["columns"][i]["sort_keys"].is_null() {
                            a["columns"][i]["sort_keys"] = Value::Null;
                            b["columns"][i]["sort_keys"] = Value::Null;
                        }
                    }
                }
                // (the total may need more rows than the visual's own)
                let (table, matrix) = (&b["totals_reason"], &b["subtotals_reason"]);
                if [table, matrix].iter().any(|r| r.as_str().is_some_and(limit)) {
                    total_past_a_currency(&mut a, &b);
                    for o in [&mut a, &mut b].into_iter().filter_map(Value::as_object_mut) {
                        without_totals_cut(o);
                        // (nor does a matrix count a row that only a total gives: a year without a sale, G1096)
                        o.retain(|k, _| {
                            !k.starts_with("totals") && !k.starts_with("subtotals") && k != "body"
                        });
                        for c in o
                            .get_mut("columns")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            c.as_object_mut().map(|c| c.remove("total_missing"));
                        }
                    }
                }
                (a, b)
            }
            (Some(a), Some(b)) => {
                tally.refused += 1;
                // (an error of the rows, a limit of the source's: which comes first is not the same)
                let same = a == b || b.contains("too many rows for DirectQuery") || limit(&b);
                *tally.errors.entry(a.chars().take(110).collect()).or_default() += 1;
                return (!same).then(|| format!("imported {a}\n  source   {b}"));
            }
            (Some(a), None) if limit(&a) => {
                tally.refused += 1;
                return None;
            }
            // (the source's rows are not packed: fewer fast paths take them)
            (None, Some(b)) if limit(&b) => {
                tally.short += 1;
                return None;
            }
            (a, b) => {
                return Some(format!("imported {a:?}\n  source   {b:?}\n  {note}"));
            }
        };
        tally.answered += 1;
        if let Asked::Visual(_) | Asked::Measured(..) = self {
            if close(&a, &b, size) {
                return None;
            }
            let (a, b) = parted(&a, &b, size);
            let cut = |v: &Value| v.to_string().chars().take(900).collect::<String>();
            return Some(format!("imported {}\n  source   {}\n  {note}", cut(&a), cut(&b)));
        }
        let text = self.what();
        let ordered = text.contains("ORDER BY") || text.contains("EVALUATE ROW");
        let (a, b) = (Ok(a), Ok(b));
        if agree(&a, &b, ordered, size) {
            return None;
        }
        let columns = [&a, &b].map(|v| v.as_ref().map(|v| v["results"][0]["columns"].to_string()));
        let (a, b) = apart(&a, &b, size);
        Some(format!("imported {a}\n  source   {b}\n  {columns:?}\n  {note}"))
    }
}

/// Leaves out of the answer `o` the words that its totals are missing (`cut_short`), and no others.
fn without_totals_cut(o: &mut serde_json::Map<String, Value>) {
    if let Some(cut) = o.get_mut("cut_short").and_then(Value::as_array_mut) {
        cut.retain(|c| c["what"] != "totals");
    }
    if o.get("cut_short")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        o.remove("cut_short");
    }
}

/// Leaves out of the answer `a` the amounts past what Currency holds that only its totals have, when `b`, whose totals a
/// limit left out and says so, tells of none.
fn total_past_a_currency(a: &mut Value, b: &Value) {
    let Some(past) = a["past_currency"].as_array().cloned() else {
        return;
    };
    let shown = |name: &Value| {
        let columns = a["columns"].as_array().into_iter().flatten();
        let at: Vec<usize> = columns
            .enumerate()
            .filter(|(_, c)| c["name"] == *name)
            .map(|(i, _)| i)
            .collect();
        let rows = a["rows"].as_array().into_iter().flatten();
        at.is_empty()
            || rows
                .flat_map(|r| at.iter().map(move |i| &r[*i]))
                .any(|v| v.as_f64().is_some_and(|v| v.abs() > 9.2e14))
    };
    if !b["past_currency"].is_null() || past.iter().any(shown) {
        return;
    }
    let Some(o) = a.as_object_mut() else {
        return;
    };
    o.remove("past_currency");
    if let Some(told) = o.get_mut("warnings").and_then(Value::as_array_mut) {
        told.retain(|w| w.as_str().is_none_or(|w| !w.contains("past the largest amount")));
        if told.is_empty() {
            o.remove("warnings");
        }
    }
}

/// `v` with its texts in one case: which spelling of a value is shown is the first one the source
/// sends, and a source sends its rows in any order.
fn spelt(v: &Value) -> Value {
    match v {
        Value::String(t) => json!(t.to_lowercase()),
        Value::Array(a) => a.iter().map(spelt).collect(),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), spelt(v))).collect()),
        _ => v.clone(),
    }
}

/// What the answers were made of.
#[derive(Debug, Default)]
struct Seen {
    answered: usize,
    refused: usize,
    /// Answered over the imported rows, past a limit over the source's.
    short: usize,
    grouped: usize,
    counted: usize,
    rows: usize,
    because: std::collections::BTreeMap<String, usize>,
    errors: std::collections::BTreeMap<String, usize>,
}

impl Seen {
    fn note(&mut self, note: &Value) {
        let tables = note["tables"].as_array();
        if tables.is_none_or(Vec::is_empty) {
            return;
        }
        if tables.into_iter().flatten().any(|t| t["path"] == "counted") {
            self.counted += 1;
        }
        if tables.into_iter().flatten().any(|t| t["path"] == "aggregate") {
            self.grouped += 1;
        } else {
            self.rows += 1;
            let why = note["rows_because"].as_str().unwrap_or_default();
            *self.because.entry(why.chars().take(110).collect()).or_default() += 1;
        }
    }
}

/// `q` made simpler, then the data smaller, while the two sessions differ.
fn less(v: &Server, typed: &Typed, d: &Data, q: Asked, path: Path, secured: bool) -> String {
    let mut seen = Seen::default();
    let (mut q, mut d) = (q, d.clone());
    let size = size(&d);
    let mut p = Pair::new(v, typed.clone(), &d);
    p.view(&d, secured);
    let mut why = q
        .differs(&mut p, path, size, &mut seen)
        .unwrap_or_else(|| "nothing on a session of its own".into());
    println!("{}\n  {why}", q.what());
    let mut tries = 0;
    'smaller: while tries < 400 {
        for s in q.simpler() {
            tries += 1;
            if let Some(w) = s.differs(&mut p, path, size, &mut seen) {
                (q, why) = (s, w);
                continue 'smaller;
            }
        }
        break;
    }
    let mut tries = 0;
    for t in 0..d.tables.len() {
        let mut cut = d.tables[t].rows();
        while cut > 0 && tries < 160 {
            let mut at = 0;
            while at < d.tables[t].rows() && tries < 160 {
                let mut few = d.clone();
                for c in &mut few.tables[t].columns {
                    let end = (at + cut).min(c.values.len());
                    c.values.drain(at..end);
                }
                tries += 1;
                v.write(typed, &few);
                p.read();
                match q.differs(&mut p, path, size, &mut seen) {
                    Some(w) => (d, why) = (few, w),
                    None => at += cut,
                }
            }
            cut /= 2;
        }
    }
    let mut out = format!(
        "{} {path:?} {typed:?}: {}\n  {why}\n  both {} many {:?} calc {}",
        v.connector,
        q.what(),
        d.both,
        d.many,
        d.calc
    );
    if secured {
        let _ = write!(out, "\n  roles {:?}, both ways {}", d.roles, d.secured_both);
    }
    for t in d.tables.iter().filter(|t| t.rows() > 0) {
        let _ = write!(out, "\n  {} ({} rows)", t.name, t.rows());
        for row in 0..t.rows().min(8) {
            let cells: Vec<String> = t
                .columns
                .iter()
                .map(|c| format!("{}={:?}", c.name, c.values[row]))
                .collect();
            let _ = write!(out, "\n    {}", cells.join(" "));
        }
    }
    out
}

/// A visual of what a source groups: aggregates of the sales or of the stock, or measures made of them,
/// by columns of theirs and of the tables they reach, under filters on those and on values.
fn grouped(r: &mut Draw) -> Asked {
    const BY: &[&str] = &[
        "Sales[Tag]",
        "Sales[Tag]",
        "Sales[Paid]",
        "Sales[Qty]",
        "Sales[Prod]",
        "Sales[Ship]",
        "Prod[Name]",
        "Prod[Name]",
        "Prod[Cat]",
        "Prod[Id]",
        "Prod[Price]",
        "Cat[Name]",
        "Cat[Rank]",
        "Cal[Year]",
        "Cal[Month]",
        "Cal[Date]",
    ];
    let mut fields: Vec<String> = Vec::new();
    for _ in 0..r.below(4) {
        let f = if r.many && r.chance(15) {
            "Team[Squad]"
        } else {
            *r.pick(BY)
        };
        if !fields.iter().any(|x| x == f) {
            fields.push(f.to_string());
        }
    }
    let by = fields.len();
    let mut own = Vec::new();
    for _ in 0..1 + r.below(3) {
        let f = match r.below(10) {
            0..=3 => shown_value(r),
            4 => format!("{}(Stock[Level])", r.pick(&["Sum", "Avg", "Max"])),
            5 => format!(
                "{}(Sales[{}])",
                r.pick(&["Min", "Max"]),
                r.pick(&["Ship", "Date"])
            ),
            _ if own.len() < ADDED.len() => {
                let depth = r.below(3) as u32;
                own.push(if r.chance(35) {
                    let body = row_number(r, 2);
                    let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
                    if r.chance(50) {
                        let test = row_test(r, 1);
                        Part::new(
                            Kind::Number,
                            &format!("{f}(FILTER(Sales, $), $)"),
                            vec![test, body],
                        )
                    } else {
                        Part::new(Kind::Number, &format!("{f}(Sales, $)"), vec![body])
                    }
                } else {
                    covered(r, depth)
                });
                format!("[{}]", ADDED[own.len() - 1])
            }
            _ => "[Lines]".to_string(),
        };
        if !fields.contains(&f) {
            fields.push(f);
        }
    }
    let list: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let mut then = Vec::new();
    if r.chance(40) {
        let field = r.pick(&fields).clone();
        then.push((
            "visual.set_sort",
            json!({"field": field, "direction": r.pick(&["asc", "desc"])}),
        ));
    }
    for _ in 0..r.below(3) {
        let op = *r.pick(&[">", ">=", "<", "<=", "=", "<>"]);
        let day = *r.pick(&["2020-12-20", "2021-01-31", "1900-01-20", "2020-03-01"]);
        then.push((
            "visual.filter",
            match r.below(13) {
                0 => json!({"field": "Sales[Tag]", "in": ["ab", "x", null]}),
                1 => json!({"field": "Sales[Tag]", "op": op, "value": *r.pick(&["ab", "x", "1"])}),
                2 => json!({"field": "Sales[Qty]", "op": op, "value": r.below(6)}),
                3 => json!({"field": "Prod[Name]", "in": ["AB", "é", ""]}),
                4 => json!({"field": "Prod[Name]", "op": op, "value": *r.pick(&["ab", "x", "1"])}),
                5 => json!({"field": "Cal[Year]", "op": op, "value": *r.pick(&[2021, 2020, 1900])}),
                6 => json!({"field": "Cal[Date]", "op": op, "value": day}),
                7 => json!({"field": "Sales[Ship]", "op": op, "value": day}),
                8 => json!({"field": "Sales[Paid]", "op": "=", "value": r.chance(50)}),
                9 => json!({"field": "Prod[Id]", "in": [0, 3, 9, BIG_ID, BIG_ID + 1]}),
                10 => json!({"field": "[Units]", "op": op, "value": r.below(9)}),
                11 => json!({"field": "[Amt]", "op": op, "value": 100}),
                _ if by > 0 => json!({"field": fields[0], "top": 1 + r.below(4),
                        "by": *r.pick(&["[Units]", "[Lines]", "[Amt]", "[Held]"]),
                        "direction": *r.pick(&["top", "bottom"])}),
                _ => json!({"field": "[Lines]", "op": ">", "value": 2}),
            },
        ));
    }
    let what = format!("tableEx {fields:?} then {then:?}");
    let shown = Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then,
        what,
    };
    if own.is_empty() {
        Asked::Visual(shown)
    } else {
        Asked::Measured(shown, own)
    }
}

/// Models of `next`'s questions, over each server.
fn compared(servers: &[Server], start: u64, cases: u64, plain: bool, next: &dyn Fn(&mut Draw, u64) -> Asked) {
    compared_by(servers, (start, cases), (plain, false), next);
}

/// [`compared`], the rows grouped and counted however few they are (`counted`).
fn compared_by(
    servers: &[Server],
    range: (u64, u64),
    (plain, counted): (bool, bool),
    next: &dyn Fn(&mut Draw, u64) -> Asked,
) {
    compared_with(servers, range, (plain, counted, false), next);
}

/// [`compared_by`], every model with calculation groups (`items`).
fn compared_with(
    servers: &[Server],
    (start, cases): (u64, u64),
    (plain, counted, items): (bool, bool, bool),
    next: &dyn Fn(&mut Draw, u64) -> Asked,
) {
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", start);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    for v in servers {
        let mut failures: Vec<String> = Vec::new();
        let mut seen = Seen::default();
        for m in 0..cases.div_ceil(PER_MODEL) {
            let seed = start.wrapping_add(m);
            let mut r = Rng(seed);
            let mut d = data(&mut r, true);
            at_the_limits(&mut r, &mut d, v);
            if v.fake.is_some() {
                // (it holds days and no times)
                for c in d.tables.iter_mut().flat_map(|t| &mut t.columns) {
                    for v in &mut c.values {
                        if let CellValue::DateTime(x) = v {
                            *x = x.floor();
                        }
                    }
                }
            }
            if plain {
                // (what keeps every visual on the rows)
                d.calc = false;
                d.roles.clear();
                d.secured_both = false;
                d.both &= r.chance(30);
            }
            d.calc |= items;
            let constants = r.chance(50);
            if !constants {
                one_spelling(&mut d);
            }
            let typed = Typed::of(&mut r, format!("same_{}_{seed}", std::process::id()));
            let size = size(&d);
            let mut p = Pair::new(v, typed.clone(), &d);
            let mut r = Draw::of(r, &d);
            for k in 0..PER_MODEL {
                let q = next(&mut r, k).respelt(constants);
                let secured = !d.roles.is_empty() && k % 3 != 0;
                let path = (k % 2 == 1, k % 4 > 1, k % 6 == 5, counted);
                p.view(&d, secured);
                if q.differs(&mut p, path, size, &mut seen).is_some() {
                    failures.push(format!(
                        "seed {seed} number {k}: {}",
                        less(v, &typed, &d, q, path, secured)
                    ));
                    break;
                }
            }
            typed.drop(v, &d);
            if failures.len() >= most {
                break;
            }
        }
        println!("{}: {seen:#?}", v.connector);
        assert!(
            failures.is_empty(),
            "{} differ:\n{}",
            failures.len(),
            failures.join("\n\n")
        );
        assert!(seen.answered > seen.refused * 2, "{seen:?}");
    }
}

#[test]
fn queries_of_a_source_answer_as_over_its_rows_imported() {
    compared(&servers(), 0x0285_0001, 60, false, &|r, k| {
        if k % 6 == 5 {
            Asked::Text(own_tables(r))
        } else {
            Asked::Query(query(r))
        }
    });
}

#[test]
fn visuals_of_a_source_answer_as_over_its_rows_imported() {
    compared(&servers(), 0x0285_7001, 60, false, &|r, _| {
        Asked::Visual(visual(r))
    });
}

#[test]
fn lists_of_a_source_answer_as_over_its_rows_imported() {
    compared(&servers(), 0x0593_0001, 96, false, &|r, _| Asked::Visual(list(r)));
}

#[test]
fn groups_of_a_source_answer_as_its_rows_imported() {
    compared(&servers(), 0x0285_9001, 96, true, &|r, _| grouped(r));
}

/// A visual of [`grouped`] with measures that see how many rows there are, their combinations, filters of another table or
/// another fact.
fn of_rows(r: &mut Draw) -> Asked {
    const OWN: &[&str] = &[
        "MEDIAN({n})",
        "MEDIAN({n}) + [Units]",
        "PERCENTILE.INC({n}, 0.9)",
        "PERCENTILE.EXC({n}, 0.4)",
        "STDEV.P({n})",
        "VAR.S({n})",
        // (a product past the doubles is 0 or no number by the order of the rows)
        "PRODUCTX(Sales, SIGN(Sales[Qty]) * 2)",
        "MEDIANX(Sales, Sales[Qty] * 2)",
        "MEDIANX(FILTER(Sales, Sales[Qty] > 1), Sales[Amount])",
        "PERCENTILEX.INC(Sales, Sales[Weight] - Sales[Qty], 0.25)",
        "STDEVX.P(Sales, Sales[Qty] * RELATED(Prod[Price]))",
        "SUMX(Sales, LEN(Sales[Tag]) * Sales[Qty])",
        "SUMX(FILTER(Sales, Sales[Tag] = \"ab\"), Sales[Qty] * LEN(Sales[Tag]))",
        "AVERAGEX(SUMMARIZE(Sales, {g}), [Units])",
        "MAXX(SUMMARIZE(Sales, {g}, {h}), [Amt])",
        "COUNTROWS(SUMMARIZE(Sales, {g}, {h}))",
        "COUNTROWS(SUMMARIZE(FILTER(Sales, Sales[Qty] > 1), {g}))",
        "SUMX(ADDCOLUMNS(SUMMARIZE(Sales, {g}), \"u\", [Units]), [u] * [u])",
        "CALCULATE([Units], TREATAS(VALUES(Prod[Name]), Sales[Tag]))",
        "CALCULATE([Units], TREATAS({2021}, Cal[Year]))",
        "CALCULATE([Held], TREATAS(VALUES(Sales[Prod]), Prod[Id]))",
        "CALCULATE([Amt], FILTER(Sales, Sales[Qty] > 1))",
        "CALCULATE([Held], FILTER(Sales, Sales[Qty] > 1))",
        "CALCULATE(COUNTROWS(VALUES({g})), Sales)",
        "COUNTROWS(FILTER(ALL(Sales), Sales[Qty] > 1))",
        "CALCULATE(DISTINCTCOUNT(Sales[Tag]), USERELATIONSHIP(Sales[Ship], Cal[Date])) - [Buyers]",
        "CALCULATE(MEDIAN({n}), USERELATIONSHIP(Sales[Ship], Cal[Date]))",
        "[Units] - [Held]",
        "DIVIDE([Held], [Lines])",
        "LASTNONBLANKVALUE(Cal[Date], [Units])",
        "DISTINCTCOUNTNOBLANK(Sales[Prod])",
        "SUMX(VALUES(Sales), Sales[Qty])",
        "SUMX(Sales, [Units])",
        "VAR t = FILTER(Sales, Sales[Qty] > 1) RETURN COUNTROWS(t) + SUMX(t, Sales[Qty] * Sales[Qty])",
        "SUMX(VALUES(Prod[Name]), MEDIAN({n}))",
        "COUNTROWS(TOPN(3, Sales, Sales[Qty]))",
        // (what the source may count for each cell, the total of several years a year before among them)
        "CALCULATE(DISTINCTCOUNT(Sales[Tag]), SAMEPERIODLASTYEAR(Cal[Date]))",
        "[Buyers] - CALCULATE([Buyers], SAMEPERIODLASTYEAR(Cal[Date]))",
        "CALCULATE(DISTINCTCOUNT(Sales[Prod]), DATEADD(Cal[Date], -1, MONTH))",
        "COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Prod]))",
        "AVERAGEX(SUMMARIZE(Sales, Sales[Prod]), [Units])",
        "AVERAGEX(SUMMARIZE(Sales, Sales[Tag]), [Amt])",
    ];
    let (v, own) = match grouped(r) {
        Asked::Measured(v, own) => (v, own),
        Asked::Visual(mut v) => {
            let field = json!({"role": "Values", "field": format!("[{}]", ADDED[0])});
            v.add["fields"].as_array_mut().unwrap().push(field);
            v.what = format!("{} with [{}]", v.what, ADDED[0]);
            (v, vec![Part::leaf(Kind::Number, "0")])
        }
        other => return other,
    };
    let own = own
        .into_iter()
        .map(|p| {
            if r.chance(15) {
                return p;
            }
            let (g, h): (&str, &str) = (*r.pick::<&str>(GROUPS), *r.pick::<&str>(GROUPS));
            // (`SUMMARIZE` takes no column of a table related one to one)
            let [g, h] = [g, h].map(|x| if x.starts_with("Info") { "Cal[Year]" } else { x });
            let h = if g == h { "Sales[Paid]" } else { h };
            let g = if g == h { "Sales[Qty]" } else { g };
            let text = r.pick::<&str>(OWN).replace("{n}", r.pick::<&str>(NUMBER_COLUMNS));
            Part::leaf(Kind::Number, text.replace("{g}", g).replace("{h}", h))
        })
        .collect();
    Asked::Measured(v, own)
}

/// A visual of [`grouped`] or of [`of_rows`] in a model with calculation groups: by their items, under a filter on them, with a
/// measure that chooses one, or beside them.
fn itemed(r: &mut Draw) -> Asked {
    let (mut v, mut own) = match if r.chance(70) { grouped(r) } else { of_rows(r) } {
        Asked::Measured(v, own) => (v, own),
        Asked::Visual(v) => (v, Vec::new()),
        other => return other,
    };
    let all: Vec<(&str, &str)> = ITEMS.iter().map(|(g, n, _)| (*g, *n)).collect();
    for _ in 0..1 + r.below(2) {
        let (g, n) = *r.pick::<(&str, &str)>(&all);
        let name = format!("{g}[Name]");
        match r.below(5) {
            0 | 1 => {
                let fields = v.add["fields"].as_array_mut().unwrap();
                if !fields.iter().any(|f| f["field"] == name.as_str()) {
                    fields.insert(0, json!({"role": "Values", "field": name}));
                }
            }
            2 => v
                .then
                .push(("visual.filter", json!({"field": name, "op": "=", "value": n}))),
            3 => {
                let more = all.iter().find(|(x, m)| *x == g && *m != n).map(|(_, m)| *m);
                v.then
                    .push(("visual.filter", json!({"field": name, "in": [n, more]})));
            }
            _ => {
                let chosen = Part::leaf(Kind::Number, format!("CALCULATE([Units], {name} = \"{n}\")"));
                if let Some(first) = own.first_mut() {
                    *first = chosen;
                }
            }
        }
    }
    v.what = format!("tableEx {} then {:?}", v.add["fields"], v.then);
    match own.is_empty() {
        true => Asked::Visual(v),
        false => Asked::Measured(v, own),
    }
}

#[test]
fn calculation_items_of_a_source_answer_as_over_its_rows_imported() {
    let next = &|r: &mut Draw, _: u64| itemed(r);
    compared_with(&servers(), (0x1096_6001, 96), (true, false, true), next);
    compared_with(&servers(), (0x1096_7001, 48), (false, true, true), next);
    compared_with(&[Server::fake()], (0x1096_8001, 96), (true, true, true), next);
}

/// In a model with a calculation group, a visual that names none is asked as in a model without, and one by its items, or
/// under one of them, asks for its groups too.
#[test]
fn calculation_items_are_answered_from_groups() {
    let mut d = a_sale_a_day();
    // (`Few` gives what applies to nothing selected to a model of an odd number of sales)
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(1)), ("Qty", CellValue::Int(1))],
    );
    assert_eq!(d.0.sales() % 2, 0);
    d.0.calc = true;
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let under = |q: Asked, item: &str| match q {
        Asked::Measured(mut v, own) => {
            let filter = json!({"field": "Calc[Name]", "op": "=", "value": item});
            v.then.push(("visual.filter", filter));
            Asked::Measured(v, own)
        }
        q => q,
    };
    let by_year = |own: &str| drawn("lineChart", &[("Category", "Cal[Year]"), ("Y", "[Own A]")], own);
    let by_item = |own: &str| {
        let fields = [
            ("Rows", "Cal[Year]"),
            ("Columns", "Calc[Name]"),
            ("Values", "[Own A]"),
        ];
        drawn("pivotTable", &fields, own)
    };
    for q in [
        by_year("[Units]"),
        by_year("DISTINCTCOUNT(Sales[Tag])"),
        by_item("[Units]"),
        under(by_year("[Units]"), "To date"),
        under(by_year("[Mean]"), "Part"),
        under(by_year("DISTINCTCOUNT(Sales[Tag])"), "Now"),
        under(by_year("[Units]"), "Tagged"),
        by_year("CALCULATE([Units], Calc[Name] = \"Twice\")"),
    ] {
        // (an item of the group reads the length of a text, for which the different rows are asked for)
        let counted = q.what().contains("Columns") || q.what().contains("Calc[");
        let why = q.differs(&mut p, (false, false, false, counted), 1.0, &mut Seen::default());
        assert_eq!(why, None, "{}", q.what());
        let again = json!({"allow_connectors": ["postgresql"]});
        run(&mut p.dq, "view.set_direct_query", again);
        let note = q.answer(&mut p.dq).unwrap()["direct_query"].clone();
        let tables = note["tables"].as_array().unwrap();
        let sales = tables.iter().find(|t| t["table"] == "Sales").unwrap();
        assert_eq!(sales["path"], "aggregate", "{}: {note:#}", q.what());
    }
}

/// A query that a visual could ask.
fn shaped(r: &mut Draw) -> Asked {
    const LISTS: &[&str] = &[
        "TREATAS({2020, 2021}, Cal[Year])",
        "TREATAS({\"ab\", \"x\", BLANK()}, Sales[Tag])",
        "TREATAS({\"AB\", \"é\"}, Prod[Name])",
        "KEEPFILTERS(TREATAS({1, 3}, Sales[Qty]))",
        "FILTER(ALL(Cal[Month]), Cal[Month] > 3 || Cal[Month] = 1)",
        "FILTER(KEEPFILTERS(VALUES(Prod[Name])), NOT Prod[Name] = \"ab\")",
    ];
    const VALUES: &[&str] = &[
        "[Units]",
        "[Amt]",
        "[Held]",
        "[Buyers]",
        "[Before]",
        "[Units] + 1",
        "SUM(Sales[Qty])",
        "COUNTROWS(Sales)",
        "MAX(Sales[Date])",
        "DIVIDE([Amt], [Units])",
        "CALCULATE([Units], ALL(Prod))",
        "SUMX(FILTER(Sales, Sales[Qty] > 1), Sales[Qty] * 2)",
        "CALCULATE(DISTINCTCOUNT(Sales[Tag]), SAMEPERIODLASTYEAR(Cal[Date]))",
    ];
    let mut parts: Vec<String> = Vec::new();
    for _ in 0..r.below(4) {
        let g = r.pick::<&str>(GROUPS).to_string();
        if !parts.contains(&g) {
            parts.push(g);
        }
    }
    let grouped = parts.join(", ");
    for _ in 0..r.below(3) {
        parts.push(r.pick::<&str>(LISTS).to_string());
    }
    let n = 1 + r.below(3);
    let values = (0..n).map(|i| format!("\"v{i}\", {}", r.pick::<&str>(VALUES)));
    parts.extend(values.collect::<Vec<_>>());
    let mut q = format!("SUMMARIZECOLUMNS({})", parts.join(", "));
    if r.chance(25) {
        q = format!("TOPN(3, {q}, [v0], DESC)");
    }
    if r.chance(40) {
        return Asked::Text(format!("EVALUATE {}", listed(r)));
    }
    if r.chance(40) {
        return Asked::Text(format!("EVALUATE {}", several(r)));
    }
    let by = if r.chance(50) && !grouped.is_empty() {
        format!(" ORDER BY {grouped}")
    } else {
        String::new()
    };
    Asked::Text(format!("EVALUATE {q}{by}"))
}

/// Tables of columns and values one after the other, or one for each row of another.
fn several(r: &mut Draw) -> String {
    const VALUES: &[&str] = &[
        "[Units]",
        "[Amt]",
        "[Buyers]",
        "[Before]",
        "([Units] + 1) * 2",
        "CALCULATE(DISTINCTCOUNT(Sales[Tag]))",
        "CALCULATE(SUM(Sales[Qty]), ALL(Prod))",
        "SUM(Sales[Qty])",
    ];
    const LISTS: &[&str] = &[
        "TREATAS({2020, 2021}, Cal[Year])",
        "TREATAS({\"AB\", \"é\"}, Prod[Name])",
    ];
    let group = |r: &mut Draw, not: &[String]| loop {
        // (`SUMMARIZE` takes no column of a table related one to one)
        let g = r.pick::<&str>(GROUPS).to_string();
        if !g.starts_with("Info") && !not.contains(&g) {
            return g;
        }
    };
    let n = 1 + r.below(2);
    let values = |r: &mut Draw, name: &str| {
        let all = (0..n).map(|i| format!("\"{name}{i}\", {}", r.pick::<&str>(VALUES)));
        all.collect::<Vec<_>>().join(", ")
    };
    let table = |r: &mut Draw, g: &str, name: &str| {
        let v = values(r, name);
        let list = match r.chance(40) {
            true => format!("{}, ", r.pick::<&str>(LISTS)),
            false => String::new(),
        };
        let t = match r.below(4) {
            0 => format!("SUMMARIZE(Sales, {g}, {v})"),
            1 => format!("ADDCOLUMNS(VALUES({g}), {v})"),
            2 => format!("ADDCOLUMNS(SUMMARIZE(Sales, {g}), {v})"),
            _ => format!("SUMMARIZECOLUMNS({g}, {list}{v})"),
        };
        match r.below(5) {
            0 => format!("TOPN(2, {t}, [{name}0], DESC)"),
            1 => format!("CALCULATETABLE({t}, Cal[Month] > 3)"),
            _ => t,
        }
    };
    if r.chance(50) {
        let n = 2 + r.below(2);
        let all: Vec<String> = (0..n)
            .map(|i| {
                let g = group(r, &[]);
                table(r, &g, if i == 0 { "v" } else { "w" })
            })
            .collect();
        return format!("UNION({})", all.join(", "));
    }
    let g = group(r, &[]);
    let first = match r.below(3) {
        0 => format!("VALUES({g})"),
        1 => format!("SUMMARIZE(Sales, {g})"),
        _ => table(r, &g, "v"),
    };
    let second = match r.chance(25) {
        true => format!("ROW({})", values(r, "w")),
        false => {
            let other = group(r, &[g]);
            table(r, &other, "w")
        }
    };
    let f = r.pick::<&str>(&["GENERATE", "GENERATE", "GENERATEALL"]);
    format!("{f}({first}, {second})")
}

/// The combinations of columns, or the values of some, with values beside them, as queries written by hand have them.
fn listed(r: &mut Draw) -> String {
    const VALUES: &[&str] = &[
        "[Units]",
        "[Amt]",
        "[Buyers]",
        "[Before]",
        "[Units] + 1",
        "DIVIDE([Amt], [Lines])",
        "CALCULATE(SUM(Sales[Qty]), ALL(Prod))",
        "CALCULATE(COUNTROWS(Sales), TREATAS({2020, 2021}, Cal[Year]))",
        "CALCULATE(DISTINCTCOUNT(Sales[Tag]))",
    ];
    let mut by: Vec<String> = Vec::new();
    for _ in 0..1 + r.below(3) {
        // (`SUMMARIZE` takes no column of a table related one to one)
        let g = r.pick::<&str>(GROUPS).to_string();
        if !by.contains(&g) && !g.starts_with("Info") {
            by.push(g);
        }
    }
    if by.is_empty() {
        by.push("Prod[Name]".into());
    }
    let n = 1 + r.below(3);
    let values: Vec<String> = (0..n)
        .map(|i| format!("\"v{i}\", {}", r.pick::<&str>(VALUES)))
        .collect();
    let values = values.join(", ");
    let of = by.join(", ");
    let q = match r.below(4) {
        0 => format!("SUMMARIZE(Sales, {of}, {values})"),
        1 => format!("ADDCOLUMNS(SUMMARIZE(Sales, {of}), {values})"),
        2 => format!("ADDCOLUMNS(VALUES({}), {values})", by[0]),
        _ => {
            let of: Vec<String> = by.iter().map(|c| format!("VALUES({c})")).collect();
            match of.len() {
                1 => format!("ADDCOLUMNS(DISTINCT({}), {values})", by[0]),
                _ => format!("ADDCOLUMNS(CROSSJOIN({}), {values})", of.join(", ")),
            }
        }
    };
    match r.below(4) {
        0 => format!("FILTER({q}, [v0] > 1)"),
        1 => format!("CALCULATETABLE({q}, Prod[Name] <> \"ab\")"),
        _ => q,
    }
}

#[test]
fn queries_from_groups_of_a_source_answer_as_over_its_rows_imported() {
    let next = &|r: &mut Draw, _: u64| shaped(r);
    compared_by(&servers(), (0x1005_0001, 96), (true, true), next);
    compared_by(&[Server::fake()], (0x1005_1001, 96), (true, true), next);
}

#[test]
fn counted_rows_of_a_source_answer_as_its_rows_imported() {
    compared_by(&servers(), (0x1096_0001, 96), (true, true), &|r, _| of_rows(r));
    compared_by(
        &servers(),
        (0x1096_1001, 48),
        (false, true),
        &|r, k| match k % 2 {
            0 => Asked::Visual(visual(r)),
            _ => of_rows(r),
        },
    );
}

#[test]
fn counted_rows_of_a_fake_source_answer_as_its_rows_imported() {
    compared_by(&[Server::fake()], (0x1096_2001, 96), (true, true), &|r, _| {
        of_rows(r)
    });
}

/// Sales that are mostly alike are asked for once each, with their number: a median, a distinct count beside another, an
/// average of each product's sales, and a fact beside one it filters through a table; the values are those of the rows imported.
#[test]
fn a_source_sends_what_differs_and_not_every_row() {
    let mut d = few_sales();
    for i in 0..60i64 {
        let (prod, qty) = (1 + i % 2, i % 3);
        let tag = if i % 5 == 0 { "x" } else { "y" };
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(44_562.0)),
                ("Prod", CellValue::Int(prod)),
                ("Qty", CellValue::Int(qty)),
                ("Tag", text(tag)),
            ],
        );
    }
    for (prod, level) in [(1, 5), (2, 9), (3, 70)] {
        d.row(
            "Stock",
            &[("Prod", CellValue::Int(prod)), ("Level", CellValue::Int(level))],
        );
    }
    let of = |fields: &[&str], own: &str| {
        let list: Vec<_> = fields
            .iter()
            .chain(&["[Own A]"])
            .map(|f| ("Values", *f))
            .collect();
        drawn("tableEx", &list, own)
    };
    // both: the products are filtered by the sales, and filter the stock
    for (both, q, sent) in [
        (false, of(&["Prod[Name]"], "MEDIAN(Sales[Qty])"), "COUNT(*)"),
        (
            false,
            of(&["Prod[Name]"], "MEDIANX(Sales, Sales[Qty] * 2)"),
            "COUNT(*)",
        ),
        (
            false,
            of(&["Prod[Name]", "[Units]"], "DISTINCTCOUNT(Sales[Qty])"),
            "FROM (SELECT",
        ),
        (
            false,
            of(&["Cal[Year]"], "AVERAGEX(SUMMARIZE(Sales, Sales[Prod]), [Units])"),
            "GROUP BY",
        ),
        (
            true,
            of(&["Sales[Tag]", "[Units]"], "SUM(Stock[Level])"),
            "GROUP BY",
        ),
    ] {
        d.0.both = both;
        let fake = Server::fake();
        let mut p = over(&fake, &d.0);
        let why = q.differs(&mut p, (true, false, false, true), 1.0, &mut Seen::default());
        assert_eq!(why, None);
        run(
            &mut p.dq,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let source = fake.fake.as_ref().unwrap();
        source.asked();
        q.answer(&mut p.dq).unwrap();
        let asked = source.asked();
        let rows: usize = asked.iter().map(|(_, n)| n).sum();
        assert!(
            asked.iter().any(|(q, _)| q.contains(sent)),
            "{}: {asked:#?}",
            q.what()
        );
        // (what each column holds is asked too)
        assert!(rows < d.0.sales(), "{}: {rows} rows: {asked:#?}", q.what());
    }
}

/// The visual `kind` of `fields`, by role, and of the measure `own`.
fn drawn(kind: &str, fields: &[(&str, &str)], own: &str) -> Asked {
    let list: Vec<Value> = fields
        .iter()
        .map(|(role, f)| json!({"role": role, "field": f}))
        .collect();
    let shown = Shown {
        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then: Vec::new(),
        what: format!("{kind} {fields:?}"),
    };
    Asked::Measured(shown, vec![Part::leaf(Kind::Number, own)])
}

/// The source counts the tags of each year; a year moved back by a month has other rows, and its count is not a year's.
#[test]
fn a_count_of_the_source_is_given_for_its_own_rows_only() {
    let mut d = few_sales();
    for t in &mut d.0.tables {
        if matches!(t.name, "Cal" | "Sales") {
            t.columns.iter_mut().for_each(|c| c.values.clear());
        }
    }
    // 2021 and 2022, day by day
    for day in 44_197..44_927 {
        let (year, month, _) = bicraft_locale::calendar::civil_from_serial(day);
        d.row(
            "Cal",
            &[
                ("Date", CellValue::DateTime(day as f64)),
                ("Year", CellValue::Int(year)),
                ("Month", CellValue::Int(month)),
            ],
        );
    }
    // a day of November, then one of December: the groups of a year moved back hold the first of one year
    for (day, tags) in [(44_515, "a"), (44_550, "bcd"), (44_880, "ij"), (44_915, "efgh")] {
        for tag in tags.chars() {
            let day = CellValue::DateTime(f64::from(day));
            let tag = text(tag.to_string());
            d.row(
                "Sales",
                &[("Date", day), ("Qty", CellValue::Int(1)), ("Tag", tag)],
            );
        }
    }
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let fields = [("Category", "Cal[Year]"), ("Y", "[Own A]")];
    for (own, counted) in [
        ("DISTINCTCOUNT(Sales[Tag])", true),
        (
            "CALCULATE(DISTINCTCOUNT(Sales[Tag]), SAMEPERIODLASTYEAR(Cal[Date]))",
            true,
        ),
        (
            "CALCULATE(DISTINCTCOUNT(Sales[Tag]), DATEADD(Cal[Date], -1, MONTH))",
            false,
        ),
    ] {
        let q = drawn("lineChart", &fields, own);
        let why = q.differs(&mut p, (true, false, false, true), 1.0, &mut Seen::default());
        assert_eq!(why, None, "{own}");
        run(
            &mut p.dq,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let note = q.answer(&mut p.dq).unwrap()["direct_query"].to_string();
        assert_eq!(note.contains("bicraft_dq_count"), counted, "{own}: {note}");
    }
}

/// A sale each day of 2020 to 2022 and one of no day, by one of two products; a tag of its own on 2021-12-31, and a sale
/// without a quantity.
fn a_sale_a_day() -> Few {
    let mut d = few_sales();
    for t in &mut d.0.tables {
        if matches!(t.name, "Cal" | "Sales") {
            t.columns.iter_mut().for_each(|c| c.values.clear());
        }
    }
    for day in 43_831..44_927 {
        let (year, month, _) = bicraft_locale::calendar::civil_from_serial(day);
        let date = CellValue::DateTime(day as f64);
        let of = [("Year", CellValue::Int(year)), ("Month", CellValue::Int(month))];
        d.row("Cal", &[&[("Date", date.clone())], &of[..]].concat());
        let tag = match day {
            44_561 => "last".to_string(),
            _ => format!("t{}", day % if year == 2021 { 7 } else { 5 }),
        };
        let mut sold = vec![
            ("Ship", date.clone()),
            ("Date", date),
            ("Prod", CellValue::Int(1 + day % 2)),
            ("Tag", text(tag)),
        ];
        if day % 50 != 0 {
            sold.push(("Qty", CellValue::Int(day % 9)));
        }
        d.row("Sales", &sold);
    }
    d.row(
        "Sales",
        &[
            ("Ship", CellValue::DateTime(44_600.0)),
            ("Prod", CellValue::Int(1)),
            ("Tag", text("never")),
        ],
    );
    d
}

/// The visual `q` over the tables of a source, its values those of the rows imported, and whether the source counted.
fn is_counted(p: &mut Pair<'_>, q: &Asked) -> bool {
    let why = q.differs(p, (true, false, false, true), 1.0, &mut Seen::default());
    assert_eq!(why, None, "{}", q.what());
    let again = json!({"allow_connectors": ["postgresql"]});
    run(&mut p.dq, "view.set_direct_query", again);
    if let Some(source) = &p.v.fake {
        source.asked();
    }
    let note = q.answer(&mut p.dq).unwrap()["direct_query"].to_string();
    let counted = note.contains("bicraft_dq_count");
    // (what a test that expects a count shows)
    if let Some(source) = p.v.fake.as_ref().filter(|_| !counted) {
        println!("{}: {:#?}", q.what(), source.asked());
    }
    counted
}

/// A year and the same days moved by one have as many sales where each day has one, and other tags: the source's count of
/// the year is not theirs.
#[test]
fn as_many_rows_are_not_the_same_rows() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let fields = [("Category", "Cal[Year]"), ("Y", "[Own A]")];
    let own = "CALCULATE(DISTINCTCOUNT(Sales[Tag]), DATEADD(Cal[Date], -1, DAY))";
    let mut q = drawn("lineChart", &fields, own);
    if let Asked::Measured(v, _) = &mut q {
        // (a year of 365 days after one, where every cell would find a count)
        let year = json!({"field": "Cal[Year]", "op": "=", "value": 2022});
        v.then = vec![("visual.filter", year)];
    }
    is_counted(&mut p, &q);
}

/// The total of several years a year before is counted by the source, and by product; so are the years a filter keeps, whose
/// condition stays here.
#[test]
fn a_total_of_several_years_is_counted_a_year_before() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let before = "CALCULATE(DISTINCTCOUNT(Sales[Tag]), SAMEPERIODLASTYEAR(Cal[Date]))";
    let both = format!("DISTINCTCOUNT(Sales[Tag]) - {before}");
    let years = json!({"field": "Cal[Year]", "in": [2021, 2022]});
    let filtered = [("visual.filter", years)];
    for own in [before, both.as_str()] {
        for by in [
            ["Cal[Year]"].as_slice(),
            &["Prod[Name]"],
            &["Prod[Name]", "Cal[Year]"],
            &["Cal[Month]"],
        ] {
            for then in [&[][..], &filtered] {
                let fields: Vec<_> = by.iter().chain(&["[Own A]"]).map(|f| ("Values", *f)).collect();
                let mut q = drawn("tableEx", &fields, own);
                if let Asked::Measured(v, _) = &mut q {
                    v.then = then.to_vec();
                }
                assert!(is_counted(&mut p, &q), "{own} by {by:?}, {then:?}");
            }
        }
    }
}

/// The groups of a measure that moves the dates by years, or by months, are by year or by month and not by day, whether or not
/// the visual shows them; a measure that reads the days, or moves them by one, has the days themselves.
#[test]
fn dates_moved_by_whole_periods_are_grouped_by_them() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let of = |filter: &str| format!("CALCULATE(SUM(Sales[Qty]), {filter})");
    let year = of("SAMEPERIODLASTYEAR(Cal[Date])");
    // (a tag has sales in the three years at most)
    for (own, by, most) in &[
        (year.clone(), ["Sales[Tag]", "Cal[Year]"].as_slice(), true),
        (year.clone(), &["Sales[Tag]"], true),
        (
            format!("SUM(Sales[Qty]) - {}", of("PREVIOUSYEAR(Cal[Date])")),
            &["Prod[Name]", "Cal[Year]"],
            true,
        ),
        (of("DATESYTD(Cal[Date])"), &["Cal[Year]", "Cal[Month]"], true),
        (
            of("DATEADD(Cal[Date], -3, MONTH)"),
            &["Cal[Year]", "Cal[Month]"],
            true,
        ),
        (of("DATEADD(Cal[Date], -1, DAY)"), &["Cal[Year]"], false),
        (
            of("DATESYTD(Cal[Date], \"06-15\")"),
            &["Cal[Year]", "Cal[Month]"],
            false,
        ),
        (
            format!("{year} + COUNTROWS(VALUES(Cal[Date]))"),
            &["Cal[Year]"],
            false,
        ),
        (year, &["Cal[Date]"], false),
    ] {
        let fields: Vec<_> = by.iter().chain(&["[Own A]"]).map(|f| ("Values", *f)).collect();
        let q = drawn("tableEx", &fields, own);
        is_counted(&mut p, &q);
        let again = json!({"allow_connectors": ["postgresql"]});
        run(&mut p.dq, "view.set_direct_query", again);
        let source = fake.fake.as_ref().unwrap();
        source.asked();
        q.answer(&mut p.dq).unwrap();
        let asked = source.asked();
        let groups = asked
            .iter()
            .filter(|(q, _)| q.contains("SUM("))
            .map(|(_, n)| *n)
            .max();
        let groups = groups.unwrap_or_else(|| panic!("{own} by {by:?}: {asked:#?}"));
        assert_eq!(groups <= 60, *most, "{own} by {by:?}: {groups} groups");
    }
}

/// Measures that move the dates in every way, by every column of the calendar and under its filters, over a calendar whose days
/// are all there: each day, or from the 15th of its first month, where the first period is no whole one.
#[test]
fn dates_moved_in_every_way_answer_as_the_rows_imported() {
    const MOVES: &[&str] = &[
        "SAMEPERIODLASTYEAR(Cal[Date])",
        "DATEADD(Cal[Date], -1, YEAR)",
        "DATEADD(Cal[Date], 1, YEAR)",
        "DATEADD(Cal[Date], -5, MONTH)",
        "DATEADD(Cal[Date], -1, QUARTER)",
        "DATEADD(Cal[Date], -7, DAY)",
        "PARALLELPERIOD(Cal[Date], -1, YEAR)",
        "PARALLELPERIOD(Cal[Date], 2, MONTH)",
        "PREVIOUSYEAR(Cal[Date])",
        "PREVIOUSMONTH(Cal[Date])",
        "NEXTQUARTER(Cal[Date])",
        "DATESYTD(Cal[Date])",
        "DATESQTD(Cal[Date])",
        "DATESMTD(Cal[Date])",
        "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -2, MONTH)",
        "DATEADD(DATESYTD(Cal[Date]), -1, YEAR)",
    ];
    const VALUES: &[&str] = &[
        "[Units]",
        "COUNTROWS(Sales)",
        "DISTINCTCOUNT(Sales[Tag])",
        "MAX(Sales[Qty])",
    ];
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x0238_0001));
    for whole in [true, false] {
        let mut d = a_sale_a_day();
        if !whole {
            for t in d.0.tables.iter_mut().filter(|t| t.name == "Cal") {
                for c in &mut t.columns {
                    c.values = c.values.iter().skip(14).cloned().collect();
                }
            }
        }
        let fake = Server::fake();
        let mut p = over(&fake, &d.0);
        for _ in 0..cases / 2 {
            let mut fields = Vec::new();
            for f in ["Prod[Name]", "Sales[Tag]", "Cal[Year]", "Cal[Month]"] {
                if r.chance(45) {
                    fields.push(("Values", f));
                }
            }
            fields.push(("Values", "[Own A]"));
            let of = format!("CALCULATE({}, {})", r.pick::<&str>(VALUES), r.pick::<&str>(MOVES));
            let own = match r.below(4) {
                0 => format!("TOTALYTD({}, Cal[Date])", r.pick::<&str>(VALUES)),
                1 => format!("{} - {of}", r.pick::<&str>(VALUES)),
                2 => format!("CALCULATE({of}, Cal[Month] = 3)"),
                _ => of,
            };
            let mut q = drawn("tableEx", &fields, &own);
            if let Asked::Measured(v, _) = &mut q {
                let of = match r.below(5) {
                    0 => json!({"field": "Cal[Year]", "op": "=", "value": 2021}),
                    1 => json!({"field": "Cal[Year]", "in": [2021, 2022]}),
                    2 => json!({"field": "Cal[Date]", "op": ">=", "value": "2021-05-20"}),
                    3 => json!({"field": "Cal[Month]", "op": "<", "value": 5}),
                    _ => json!({"field": "Prod[Name]", "op": "=", "value": "a"}),
                };
                if r.chance(60) {
                    v.then = vec![("visual.filter", of)];
                }
            }
            is_counted(&mut p, &q);
        }
    }
}

/// The first of a column the visual does not show, by a value the source does not order by, are told by a table of that column: the
/// visual's own groups have no key for each.
#[test]
fn the_first_by_a_difference_are_told_before_the_visual() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let mut q = drawn(
        "tableEx",
        &[("Values", "Cal[Year]"), ("Values", "[Own A]")],
        "SUM(Sales[Qty])",
    );
    if let Asked::Measured(v, _) = &mut q {
        let first = json!({"field": "Sales[Tag]", "top": 3, "by": "[Net]", "direction": "top"});
        v.then = vec![("visual.filter", first)];
    }
    let why = q.differs(&mut p, (false, true, false, false), 1.0, &mut Seen::default());
    assert_eq!(why, None);
    let again = json!({"allow_connectors": ["postgresql"]});
    run(&mut p.dq, "view.set_direct_query", again);
    let note = q.answer(&mut p.dq).unwrap()["direct_query"].clone();
    assert!(note["top_n"].is_array(), "{note}");
}

/// Under a filter on a measure, the first of a total are those of what the filter keeps: a list of the first of every row,
/// which the source tells, gives another total.
#[test]
fn the_first_under_a_filter_on_a_measure_are_told_for_the_total_too() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let mut apart = 0;
    for direction in ["top", "bottom"] {
        for bound in [500, 700, 800, 850, 900] {
            for by in ["[Units]", "[Net]"] {
                let mut q = drawn(
                    "tableEx",
                    &[("Values", "Cal[Year]"), ("Values", "[Own A]")],
                    "SUM(Sales[Qty])",
                );
                if let Asked::Measured(v, _) = &mut q {
                    let first = json!({"field": "Sales[Tag]", "top": 3, "by": by, "direction": direction});
                    let kept = json!({"field": "[Units]", "op": ">", "value": bound});
                    v.then = vec![("visual.filter", first), ("visual.filter", kept)];
                }
                let why = q.differs(&mut p, (false, true, false, false), 1.0, &mut Seen::default());
                assert_eq!(why, None, "{direction} {bound} {by}");
                let whole = q.answer(&mut p.imported).unwrap();
                let rows = whole["rows"].as_array().unwrap().iter();
                let sum: i64 = rows.filter_map(|r| r[1].as_i64()).sum();
                apart += usize::from(whole["totals"][1].as_i64().is_some_and(|t| t != sum));
            }
        }
    }
    assert!(apart > 0, "no total here tells the two apart");
}

/// Two facts by a column of a dimension of a dimension, facts whose relationships filter both ways, and a relationship on
/// moments are asked as groups.
#[test]
fn facts_beside_each_other_have_their_groups() {
    for (both, moments) in [(false, false), (true, false), (false, true)] {
        let mut d = a_sale_a_day();
        for (key, name) in [("k", "kept"), ("l", "left")] {
            d.row("Cat", &[("Key", text(key)), ("Name", text(name))]);
        }
        for t in &mut d.0.tables {
            for c in &mut t.columns {
                if (t.name, c.name) == ("Prod", "Cat") {
                    c.values = vec![text("k"), text("l"), CellValue::Null];
                }
                if moments && matches!(c.name, "Date" | "Ship") {
                    for v in &mut c.values {
                        if let CellValue::DateTime(x) = v {
                            *x += 0.25;
                        }
                    }
                }
            }
        }
        for i in 0..1_200i64 {
            let day = CellValue::DateTime(43_831.0 + (i % 1_096) as f64 + if moments { 0.25 } else { 0.0 });
            let level = CellValue::Int(i % 11);
            d.row(
                "Stock",
                &[
                    ("Prod", CellValue::Int(1 + i % 3)),
                    ("Date", day),
                    ("Level", level),
                ],
            );
        }
        d.0.both = both;
        let fake = Server::fake();
        let mut p = over(&fake, &d.0);
        for by in ["Cat[Name]", "Prod[Name]", "Cal[Year]"] {
            for own in ["SUM(Stock[Level])", "DIVIDE([Units], SUM(Stock[Level]))"] {
                let q = drawn(
                    "tableEx",
                    &[("Values", by), ("Values", "[Units]"), ("Values", "[Own A]")],
                    own,
                );
                is_counted(&mut p, &q);
                let note = q.answer(&mut p.dq).unwrap()["direct_query"].clone();
                assert!(
                    note.to_string().contains("aggregate"),
                    "both {both}, moments {moments}, {own} by {by}: {note}"
                );
            }
        }
    }
}

/// A query that a visual could ask has the groups of its source, its lists sent with them, and the values of the rows imported;
/// any other reads the rows.
#[test]
fn queries_a_visual_could_ask_have_their_groups() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let year = "TREATAS({2021}, Cal[Year])";
    for (q, grouped) in [
        (
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], Cal[Year], $, \"u\", [Units], \"n\", COUNTROWS(Sales)) ORDER BY [u], Prod[Name]",
            true,
        ),
        (
            "EVALUATE TOPN(3, SUMMARIZECOLUMNS(Sales[Tag], \"u\", SUM(Sales[Qty]) + 1), [u], DESC) ORDER BY [u], Sales[Tag]",
            true,
        ),
        (
            "DEFINE MEASURE Sales[Mine] = [Units] * 2 EVALUATE ROW(\"a\", [Mine], \"b\", DISTINCTCOUNT(Sales[Tag]))",
            true,
        ),
        (
            "EVALUATE SUMMARIZECOLUMNS(Cal[Year], FILTER(ALL(Prod[Name]), Prod[Name] = \"a\"), \"b\", [Before]) ORDER BY Cal[Year]",
            true,
        ),
        (
            "EVALUATE SUMMARIZECOLUMNS(Cal[Year], FILTER(Sales, Sales[Qty] > 3), \"u\", [Units]) ORDER BY Cal[Year]",
            false,
        ),
        ("EVALUATE TOPN(2, Sales, Sales[Date], ASC, Sales[Tag])", false),
        // what a visual does not ask so: the combinations of the sales' columns, the values of columns
        (
            "EVALUATE SUMMARIZE(Sales, Prod[Name], Cal[Year], \"u\", SUM(Sales[Qty])) ORDER BY Prod[Name], Cal[Year]",
            true,
        ),
        (
            "EVALUATE ADDCOLUMNS(SUMMARIZE(Sales, Sales[Tag]), \"u\", [Units], \"m\", DIVIDE([Units], [Lines])) ORDER BY Sales[Tag]",
            true,
        ),
        (
            "EVALUATE FILTER(ADDCOLUMNS(VALUES(Prod[Name]), \"n\", CALCULATE(COUNTROWS(Sales), $)), [n] <> 1) ORDER BY Prod[Name]",
            true,
        ),
        (
            "EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"all\", SUM(Sales[Qty])) ORDER BY Prod[Name]",
            false,
        ),
        // several tables, each a grouping of the groups of all
        (
            "EVALUATE UNION(SUMMARIZECOLUMNS(Prod[Name], $, \"u\", [Units]), SUMMARIZECOLUMNS(Sales[Tag], $, \"v\", ([Units] + 1) * 2)) ORDER BY [u], [Name]",
            true,
        ),
        (
            "EVALUATE GENERATE(VALUES(Prod[Name]), TOPN(1, ADDCOLUMNS(VALUES(Sales[Tag]), \"u\", [Units]), [u], DESC, Sales[Tag])) ORDER BY Prod[Name], [u]",
            true,
        ),
        (
            "EVALUATE GENERATE(SUMMARIZE(Sales, Cal[Year]), ROW(\"u\", [Units], \"n\", CALCULATE(DISTINCTCOUNT(Sales[Tag])))) ORDER BY Cal[Year]",
            true,
        ),
        (
            "EVALUATE GENERATE(VALUES(Cal[Year]), ROW(\"u\", SUM(Sales[Qty]))) ORDER BY Cal[Year]",
            false,
        ),
        (
            "EVALUATE SUMMARIZE(Sales, Cal[Year], \"u\", [Units]) ORDER BY Cal[Year] EVALUATE ROW(\"n\", COUNTROWS(Sales))",
            false,
        ),
    ] {
        let q = q.replace('$', year);
        fresh(&mut p.dq);
        // (a table read whole for the question before would answer this one)
        let again = json!({"allow_connectors": ["postgresql"]});
        run(&mut p.dq, "view.set_direct_query", again);
        p.dq.direct_query.counted = true;
        let got = p.dq.execute("dax.evaluate", &json!({"query": q})).unwrap();
        let want = p.imported.execute("dax.evaluate", &json!({"query": q})).unwrap();
        assert_eq!(got["results"], want["results"], "{q}");
        let sent = got["direct_query"].to_string();
        assert_eq!(sent.contains("aggregate"), grouped, "{q}: {sent}");
        let moved = q.contains("CALCULATE(");
        assert!(
            moved || sent.contains("(2021)") == q.contains("2021"),
            "{q}: {sent}"
        );
        // (the sales' other columns are not read where no row is asked for)
        let whole = q.contains("TOPN(2, Sales");
        assert_eq!(sent.contains("Weight"), whole, "{q}: {sent}");
    }
}

/// A median is asked by the values of each group where the rows are more than the source may send, though these groups are not
/// known to be few.
#[test]
fn a_median_of_more_rows_than_may_come_is_asked_by_its_values() {
    let d = a_sale_a_day();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let few = json!({"allow_connectors": ["postgresql"], "max_rows": 400});
    run(&mut p.dq, "view.set_direct_query", few);
    let fields = [("Values", "Prod[Name]"), ("Values", "[Own A]")];
    let q = drawn("tableEx", &fields, "MEDIAN(Sales[Qty])");
    let got = q.answer(&mut p.dq).unwrap();
    assert_eq!(got["rows"], q.answer(&mut p.imported).unwrap()["rows"]);
    assert!(got["rows"].as_array().is_some_and(|r| r.len() > 1), "{got}");
}

/// The combinations of columns of the sales, and the average of what each adds up to, are counted for each cell by the
/// source: a tag whose sales have no quantity has no part in the average.
#[test]
fn combinations_are_counted_by_the_source() {
    let mut d = a_sale_a_day();
    d.row(
        "Sales",
        &[
            ("Date", CellValue::DateTime(44_600.0)),
            ("Ship", CellValue::DateTime(44_600.0)),
            ("Prod", CellValue::Int(3)),
            ("Tag", text("nothing")),
        ],
    );
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    for own in [
        "COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Prod]))",
        "AVERAGEX(SUMMARIZE(Sales, Sales[Tag]), [Units])",
        "AVERAGEX(SUMMARIZE(Sales, Sales[Tag], Sales[Ship]), CALCULATE(COUNTROWS(Sales)))",
        // (named by the tables of their keys)
        "COUNTROWS(SUMMARIZE(Sales, Prod[Id], Cal[Date]))",
        "AVERAGEX(SUMMARIZE(Sales, Prod[Id], Sales[Tag]), [Units])",
    ] {
        for by in [["Cal[Year]"].as_slice(), &["Prod[Name]"], &[]] {
            let fields: Vec<_> = by.iter().chain(&["[Own A]"]).map(|f| ("Values", *f)).collect();
            assert!(
                is_counted(&mut p, &drawn("tableEx", &fields, own)),
                "{own} by {by:?}"
            );
        }
    }
    // (every row's, for each combination)
    let own = "AVERAGEX(SUMMARIZE(Sales, Sales[Tag]), COUNTROWS(Sales))";
    let fields = [("Values", "Cal[Year]"), ("Values", "[Own A]")];
    is_counted(&mut p, &drawn("tableEx", &fields, own));
}

/// What a chart draws without its legend or its breakdown is counted by the source too: a distinct count there is not told by
/// those of the parts, and the rows were read for it.
#[test]
fn a_chart_with_a_legend_has_its_line_counted_by_the_source() {
    let mut d = few_sales();
    for (day, prod, tag) in [(44_562.0, 1, "y"), (44_562.0, 1, "z"), (44_180.0, 2, "x")] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Prod", CellValue::Int(prod)),
                ("Tag", text(tag)),
                ("Qty", CellValue::Int(2)),
            ],
        );
    }
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let own = "DISTINCTCOUNT(Sales[Tag])";
    for (kind, fields, of, counted) in [
        (
            "lineClusteredColumnComboChart",
            [
                ("Category", "Cal[Year]"),
                ("Series", "Prod[Name]"),
                ("Y", "[Units]"),
                ("Y2", "[Own A]"),
            ]
            .as_slice(),
            json!(2022),
            2,
        ),
        (
            "waterfallChart",
            &[
                ("Category", "Prod[Name]"),
                ("Breakdown", "Cal[Year]"),
                ("Y", "[Own A]"),
            ],
            json!("b"),
            3,
        ),
    ] {
        let q = drawn(kind, fields, own);
        let why = q.differs(&mut p, (true, false, false, true), 1.0, &mut Seen::default());
        assert_eq!(why, None, "{kind}");
        run(
            &mut p.dq,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let d = q.answer(&mut p.dq).unwrap();
        // (two products of 2022 have the same tags; the tags of a product are those of its two years)
        let last = |a: &Value| a.as_array().unwrap().last().unwrap().clone();
        let level = d["subtotals"][0]["data"]
            .as_array()
            .unwrap_or_else(|| panic!("{kind}: {d}"));
        let found = level.iter().find(|r| r[0] == of).unwrap();
        assert_eq!(last(found), counted, "{kind}: {d}");
        let note = d["direct_query"].to_string();
        assert!(note.contains("bicraft_dq_count"), "{kind}: {note}");
    }
}

/// Rows alike in every column are one row of `DISTINCT`, however many the source counts.
#[test]
fn rows_counted_together_are_one_where_rows_are_compared() {
    let mut d = few_sales();
    for (prod, level) in [(1, 5), (1, 5), (1, 5), (2, 9)] {
        d.row(
            "Stock",
            &[
                ("Prod", CellValue::Int(prod)),
                ("Date", CellValue::DateTime(44_562.0)),
                ("Level", CellValue::Int(level)),
            ],
        );
    }
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let columns = ["Stock[Prod]", "Stock[Date]", "Stock[Level]", "[Own A]"];
    let fields = columns.map(|f| ("Values", f));
    for own in [
        "COUNTROWS(DISTINCT(Stock)) + SUM(Stock[Level])",
        "SUMX(Stock, [Held])",
    ] {
        let q = drawn("tableEx", &fields, own);
        let why = q.differs(&mut p, (true, false, false, true), 1.0, &mut Seen::default());
        assert_eq!(why, None, "{own}");
    }
}

/// The plan by blocks over a source, its tables read whole where a question reads them, against the general evaluator over
/// the same rows imported.
#[test]
fn a_source_is_answered_by_blocks_as_its_rows_imported() {
    planned(&Server::fake(), (0x0925_0001, 96), false, &|r, k| match k % 6 {
        5 => own_tables(r),
        _ => query(r).text(),
    });
}

/// The same for questions with a key they make themselves (`DEFINE COLUMN`, `ADDCOLUMNS`), without roles and under them.
#[test]
fn keys_made_over_a_source_are_those_of_its_rows_imported() {
    use super::super::batch::defined_tests::{defined, numbered};
    let fake = Server::fake();
    let before = numbered();
    planned(&fake, (0x1255_0001, 96), false, &|r, _| defined(r));
    planned(&fake, (0x1255_1001, 96), true, &|r, _| defined(r));
    assert!(numbered() > before, "no key was numbered by the values it reads");
}

/// Models of `next`'s questions over `fake`, by the plan alone, beside the general evaluator over the rows imported;
/// `roles`: two in three as a reader of the model's roles.
fn planned(fake: &Server, (start, cases): (u64, u64), roles: bool, next: &dyn Fn(&mut Draw, u64) -> String) {
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", start);
    let (mut taken, mut asked, mut wrong) = (0u64, 0u64, Vec::new());
    let mut left = std::collections::BTreeMap::<String, usize>::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let mut d = data(&mut r, true);
        at_the_limits(&mut r, &mut d, fake);
        for v in d
            .tables
            .iter_mut()
            .flat_map(|t| &mut t.columns)
            .flat_map(|c| &mut c.values)
        {
            if let CellValue::DateTime(x) = v {
                *x = x.floor();
            }
        }
        if !roles {
            d.roles.clear();
            d.secured_both = false;
        }
        one_spelling(&mut d);
        let mut typed = Typed::of(&mut r, format!("same_{}_{seed}", std::process::id()));
        // (a cap on the rows of the source refuses, on either way)
        typed.most = 1_000_000;
        let mut p = Pair::new(fake, typed.clone(), &d);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let q = respelt(&next(&mut r, k), false);
            if !d.roles.is_empty() {
                p.view(&d, k % 3 != 0);
            }
            fresh(&mut p.dq);
            asked += 1;
            let (got, why) = super::super::batch::by_plan(|| evaluate(&mut p.dq, &q, true));
            if let Some(why) = why {
                *left.entry(why).or_default() += 1;
                continue;
            }
            taken += 1;
            // (a table of more rows than this source may send is refused, as it should be)
            let refused = |e: &String| e.contains("too many rows for DirectQuery evaluation");
            if typed.most < 1_000 && got.as_ref().is_err_and(refused) {
                continue;
            }
            let want = reference(&mut p.imported, &q);
            let note = |a: &Answer| match a {
                Ok(v) => {
                    let mut v = v.clone();
                    for k in ["direct_query", "data_source", "warnings"] {
                        v.as_object_mut().map(|o| o.remove(k));
                    }
                    // (the first spelling the source sends is that of a row the roles keep)
                    Ok(if roles { spelt(&v) } else { v })
                }
                // (RELATED says that the relationship is limited, which nothing but the tables' modes tells)
                Err(e) => {
                    let e = e.split(": the relationship is limited").next().unwrap_or(e);
                    Err(if roles { e.to_lowercase() } else { e.to_string() })
                }
            };
            let (want, got) = (note(&want), note(&got));
            if p.typed.modes.iter().any(|(_, m)| *m == "import") && want.as_ref().is_err_and(|e| unrelated(e))
            {
                continue;
            }
            let ordered = q.contains("ORDER BY");
            let mut names = [
                "IF(",
                "SWITCH(",
                "COALESCE(",
                "IFERROR(",
                "DIVIDE(",
                "SELECTEDVALUE(",
            ]
            .iter();
            let chooses = names.any(|f| q.contains(f));
            // (the evaluator leaves the results of an `IF` of two types their own, G656: the rows imported are then asked of
            // the plan)
            let mut typed = || note(&super::super::batch::by_plan(|| evaluate(&mut p.imported, &q, true)).0);
            if !gave_up(&want)
                && !agree(&want, &got, ordered, EXACT)
                && !(chooses && agree(&typed(), &got, ordered, EXACT))
            {
                wrong.push(format!(
                    "seed {seed} number {k}: {q}\n  {:?}",
                    apart(&want, &got, EXACT)
                ));
            }
        }
        typed.drop(fake, &d);
    }
    println!("{taken} of {asked} taken; left: {left:#?}");
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
    assert!(!left.keys().any(|w| w.contains("does not read")), "{left:#?}");
    assert!(taken * 2 > asked, "{taken} of {asked} taken; left: {left:#?}");
}

/// The same against the fake server, a few seconds of it on every run of the tests.
#[test]
fn a_fake_source_answers_as_its_rows_imported() {
    let fake = [Server::fake()];
    compared(&fake, 0x0285_A001, 48, true, &|r, k| match k % 4 {
        0 => Asked::Query(query(r)),
        _ => grouped(r),
    });
    compared(&fake, 0x0285_B001, 24, false, &|r, k| match k % 4 {
        0 => Asked::Text(own_tables(r)),
        _ => Asked::Visual(visual(r)),
    });
    for (start, plain) in [(0x0593_A001, true), (0x0593_B001, false)] {
        compared(&fake, start, 48, plain, &|r, _| Asked::Visual(list(r)));
    }
}

/// Tables loaded from a database by a refresh, as they wait to be numbered and once they are, beside the same rows put in
/// memory: every query and visual has the same answer (G285).
fn loaded(servers: &[Server], (start, cases): (u64, u64)) {
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", start);
    for v in servers {
        let (mut answered, mut refused, mut wrong) = (0u64, 0u64, Vec::new());
        for seed in (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m)) {
            let mut r = Rng(seed);
            let mut d = data(&mut r, true);
            at_the_limits(&mut r, &mut d, v);
            if v.fake.is_some() {
                // (it holds days and no times)
                let columns = d.tables.iter_mut().flat_map(|t| &mut t.columns);
                for x in columns.flat_map(|c| &mut c.values) {
                    if let CellValue::DateTime(x) = x {
                        *x = x.floor();
                    }
                }
            }
            let mut typed = Typed::of(&mut r, format!("loaded_{}_{seed}", std::process::id()));
            typed.apart = false;
            typed.modes.clear();
            let mut p = Pair::new(v, typed.clone(), &d);
            let mut held = Session::new();
            for (id, p) in steps(&d, false) {
                run(&mut held, id, p);
            }
            run(&mut held, "report.new", json!({}));
            let page = held.report.as_ref().map(|r| r.pages[0].name.clone());
            run(
                &mut held,
                "page.rename",
                json!({"page": page, "display_name": "Main"}),
            );
            inject(&held, &d);
            let mut r = Draw::of(r, &d);
            for k in 0..PER_MODEL {
                let q = match k % 4 {
                    0 => Asked::Visual(visual(&mut r)),
                    1 => Asked::Visual(list(&mut r)),
                    _ => Asked::Query(query(&mut r)),
                };
                let secured = k % 3 != 0;
                view(&mut held, &d, secured);
                view(&mut p.imported, &d, secured);
                fresh(&mut held);
                let want = q.answer(&mut held);
                match &want {
                    Ok(_) => answered += 1,
                    Err(_) => refused += 1,
                }
                let text = q.what();
                let ordered = text.contains("ORDER BY") || text.contains("EVALUATE ROW");
                // (the first time as the load left the columns, the second as the first left them)
                for time in ["at first", "again"] {
                    fresh(&mut p.imported);
                    let got = q.answer(&mut p.imported);
                    let note = |a: &Answer| {
                        a.clone().map(|mut v| {
                            for k in ["data_source", "warnings"] {
                                v.as_object_mut().map(|o| o.remove(k));
                            }
                            spelt(&v)
                        })
                    };
                    let (want, got) = (note(&want), note(&got));
                    let right = match (&q, &want, &got) {
                        (Asked::Visual(_), Ok(a), Ok(b)) => close(a, b, EXACT),
                        _ => agree(&want, &got, ordered, EXACT),
                    };
                    if !right {
                        let (a, b) = match (&q, &want, &got) {
                            (Asked::Visual(_), Ok(a), Ok(b)) => {
                                let (a, b) = parted(a, b, EXACT);
                                (a.to_string(), b.to_string())
                            }
                            _ => apart(&want, &got, EXACT),
                        };
                        let cut = |t: String| t.chars().take(900).collect::<String>();
                        wrong.push(format!(
                            "seed {seed} number {k} {time}: {text}\n  held   {}\n  loaded {}",
                            cut(a),
                            cut(b)
                        ));
                        break;
                    }
                }
            }
            typed.drop(v, &d);
            if wrong.len() >= 6 {
                break;
            }
        }
        println!("{}: {answered} answered, {refused} refused", v.connector);
        assert!(
            wrong.is_empty(),
            "{} differ:\n{}",
            wrong.len(),
            wrong.join("\n\n")
        );
        assert!(answered > refused * 2, "{answered} answered, {refused} refused");
    }
}

#[test]
fn rows_loaded_from_a_fake_source_answer_as_the_same_rows_held() {
    loaded(&[Server::fake()], (0x0285_E001, 96));
}

#[test]
fn rows_loaded_from_a_source_answer_as_the_same_rows_held() {
    loaded(&servers(), (0x0285_F001, 96));
}

/// What each member asks of the others, and one time in three a filter on pairs.
fn among_the_others(r: &mut Draw, k: u64) -> Asked {
    Asked::Text(match k % 3 {
        2 => super::super::batch::pairs(r),
        _ => super::super::batch::members(r),
    })
}

#[test]
fn members_among_the_others_of_a_source_answer_as_over_its_rows_imported() {
    compared(&servers(), 0x1094_0001, 96, false, &among_the_others);
}

#[test]
fn members_among_the_others_of_a_fake_source_answer_as_its_rows_imported() {
    compared(&[Server::fake()], 0x1094_A001, 96, false, &among_the_others);
}

/// A model of the rows `d` over the fake server.
fn over<'a>(fake: &'a Server, d: &Data) -> Pair<'a> {
    over_with(fake, d, Vec::new())
}

/// The same, the tables of `modes` in another mode than DirectQuery.
fn over_with<'a>(fake: &'a Server, d: &Data, modes: Vec<(&'static str, &'static str)>) -> Pair<'a> {
    let typed = Typed {
        schema: "public".into(),
        days: true,
        narrow: false,
        collation: 0,
        other: false,
        odd: false,
        // (its one relationship of one to one, for the visuals to be grouped; a role on that table needs it)
        apart: d.roles.iter().flatten().all(|(t, _)| *t != "Info"),
        most: 10_000,
        modes,
    };
    Pair::new(fake, typed, d)
}

/// The rows of a table visual of `fields` with `then` done to it, the same from the source as over the
/// rows imported, and whether the source grouped them.
fn table_rows(p: &mut Pair<'_>, fields: &[&str], then: &[(&'static str, Value)]) -> (Value, bool) {
    shown_rows(p, "tableEx", fields, then)
}

/// [`table_rows`] of a visual of type `kind`.
fn shown_rows(
    p: &mut Pair<'_>,
    kind: &str,
    fields: &[&str],
    then: &[(&'static str, Value)],
) -> (Value, bool) {
    let list: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let asked = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then: then.to_vec(),
        what: format!("{fields:?} {then:?}"),
    });
    let mut seen = Seen::default();
    // its one dimension read whole, then joined at the source
    for joined in [false, true] {
        if let Some(why) = asked.differs(p, (joined, false, false, false), 1.0, &mut seen) {
            panic!("{}, joined {joined}: {why}", asked.what());
        }
    }
    (
        asked.answer(&mut p.dq).unwrap()["rows"].clone(),
        seen.grouped == 2,
    )
}

/// [`few_sales`], and a stock of `b` in the year it did not sell.
pub(super) fn stocked() -> Few {
    let mut d = few_sales();
    d.row(
        "Stock",
        &[
            ("Prod", CellValue::Int(2)),
            ("Date", CellValue::DateTime(44_180.0)),
            ("Level", CellValue::Int(9)),
        ],
    );
    d
}

/// Sales of two days by three tags.
fn few_sales() -> Few {
    let mut d = Few::new();
    for (day, year) in [(44_180.0, 2020), (44_562.0, 2022)] {
        d.row(
            "Cal",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Year", CellValue::Int(year)),
                ("Month", CellValue::Int(12)),
            ],
        );
    }
    for (id, name) in [(1, "a"), (2, "b"), (3, "never sold")] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", text(name))]);
    }
    for (day, prod, tag, qty, weight) in [
        (44_180.0, 1, "x", 4, 1.0),
        (44_562.0, 2, "y", 7, 5.0),
        (44_562.0, 2, "z", 1, 3.0),
    ] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Ship", CellValue::DateTime(day)),
                ("Prod", CellValue::Int(prod)),
                ("Tag", text(tag)),
                ("Qty", CellValue::Int(qty)),
                ("Weight", CellValue::Real(weight)),
            ],
        );
    }
    d
}

/// A visual that reads some columns of the tables only was evaluated on a state without the roles, and
/// showed every row.
#[test]
fn a_visual_of_a_source_shows_the_rows_the_roles_keep() {
    let mut d = few_sales();
    d.0.roles = vec![vec![("Cal", "Cal[Year] = 2020")]];
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let rows = table_rows(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"], &[]).0;
    assert_eq!(rows, json!([["x", 4]]));
    let rows = table_rows(&mut p, &["Prod[Name]", "[Units]"], &[]).0;
    assert_eq!(rows, json!([["a", 4]]));
    p.view(&d.0, false);
    let rows = table_rows(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"], &[]).0;
    assert_eq!(rows, json!([["x", 4], ["y", 7], ["z", 1]]));
}

/// The blank member of an imported table behind a Dual one stands for the sales without a product: the copy that the groups
/// are answered on reads the Dual table live, which makes neither relationship limited.
#[test]
fn a_dual_table_between_live_facts_and_an_imported_one_keeps_both_relationships() {
    let mut d = few_sales();
    d.row("Cat", &[("Key", text("k")), ("Name", text("kept"))]);
    let made = [("Id", CellValue::Int(4)), ("Name", text("d")), ("Cat", text("k"))];
    d.row("Prod", &made);
    let day = ("Date", CellValue::DateTime(44_562.0));
    for (prod, qty) in [(4, 9), (77, 5)] {
        let sold = [
            day.clone(),
            ("Prod", CellValue::Int(prod)),
            ("Qty", CellValue::Int(qty)),
        ];
        d.row("Sales", &sold);
    }
    // (the products without a category sold too)
    let modes = vec![("Prod", "dual"), ("Cat", "import"), ("Cal", "import")];
    let fake = Server::fake();
    let mut p = over_with(&fake, &d.0, modes);
    let fields =
        json!([{"role": "Values", "field": "Cat[Name]"}, {"role": "Values", "field": "Max(Sales[Qty])"}]);
    let asked = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        then: Vec::new(),
        what: "by category".into(),
    });
    let mut seen = Seen::default();
    for counted in [false, true] {
        let why = asked.differs(&mut p, (false, false, false, counted), 1.0, &mut seen);
        assert_eq!(why, None, "{counted}");
        let rows = asked.answer(&mut p.dq).unwrap()["rows"].clone();
        assert_eq!(rows, json!([[null, 7], ["kept", 9]]));
    }
    assert!(seen.grouped > 0, "{seen:?}");
}

/// The same table says the same of its totals over a source as over its rows imported, where a filter on a measure keeps
/// more groups than a total is filtered by: the values whose rows add up have theirs, and NaN, written as a blank, adds up
/// to nothing.
#[test]
fn a_total_the_rows_add_up_to_is_told_alike_over_a_source() {
    let mut d = few_sales();
    let priced = [("Id", CellValue::Int(5)), ("Price", CellValue::Decimal(30_000))];
    d.row("Prod", &priced);
    for i in 0..200 {
        let weight = if i == 0 { f64::NAN } else { 1.0 };
        let cells = [
            ("Tag", text(format!("t{i}"))),
            ("Prod", CellValue::Int(5)),
            ("Qty", CellValue::Int(2)),
            ("Weight", CellValue::Real(weight)),
        ];
        d.row("Sales", &cells);
    }
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let fields = json!([{"role": "Values", "field": "Sales[Tag]"}, {"role": "Values", "field": "Sales[Prod]"},
        {"role": "Values", "field": "Sum(Sales[Qty])"}, {"role": "Values", "field": "Sum(Sales[Weight])"},
        {"role": "Values", "field": "[Worth]"}]);
    let asked = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        then: vec![(
            "visual.filter",
            json!({"field": "[Units]", "op": ">", "value": 0}),
        )],
        what: "totals".into(),
    });
    for s in [&mut p.dq, &mut p.imported] {
        let v = asked.answer(s).unwrap();
        let missing = |i: usize| v["columns"][i]["total_missing"].is_array();
        // (a sum over an iterator is a sum of a column of the groups, which is not told of the model's measure)
        assert_eq!((missing(2), missing(3), missing(4)), (false, true, true), "{v}");
    }
    let mut seen = Seen::default();
    let why = asked.differs(&mut p, (true, false, false, false), 1.0, &mut seen);
    assert_eq!(why, None);
}

/// A role on a table queried live hides the rows of its one-to-one partner that is imported: the rows whose partner the role
/// leaves out at the source are not rows without a partner, and across a limited relationship those go too.
#[test]
fn a_role_crosses_a_one_to_one_relationship_between_an_imported_table_and_a_live_one() {
    let mut d = few_sales();
    d.0.roles = vec![vec![("Info", "Info[Grade] = 0")]];
    for (id, grade) in [(1, 0), (2, 1)] {
        d.row(
            "Info",
            &[("Id", CellValue::Int(id)), ("Grade", CellValue::Int(grade))],
        );
    }
    let fake = Server::fake();
    let mut p = over_with(&fake, &d.0, vec![("Prod", "import")]);
    p.view(&d.0, true);
    let rows = table_rows(&mut p, &["Prod[Name]", "[Units]"], &[]).0;
    assert_eq!(rows, json!([["a", 4]]));
    for s in [&mut p.dq, &mut p.imported] {
        let kept = run(s, "dax.evaluate", json!({"query": "EVALUATE VALUES(Prod[Name])"}));
        assert_eq!(kept["results"][0]["rows"], json!([{"Prod[Name]": "a"}]));
    }
}

/// A NaN of the source is passed over by `MIN` and given by `MAX`, as over rows (Power BI Desktop 2.161.851.0,
/// 2026-12-29): the rows are read then, and then only.
#[test]
fn the_ends_over_a_nan_of_the_source_are_those_of_the_rows() {
    let mut d = few_sales();
    let fake = Server::fake();
    let ask = |d: &Few, f: &str| table_rows(&mut over(&fake, &d.0), &["Sales[Paid]", f], &[]);
    let (least, most) = ("Min(Sales[Weight])", "Max(Sales[Weight])");
    assert_eq!(ask(&d, least), (json!([[null, 1]]), true));
    let (rows, grouped) = ask(&d, most);
    assert!(grouped && rows != json!([[null, null]]), "{rows}");
    d.row("Sales", &[("Weight", CellValue::Real(f64::NAN))]);
    assert_eq!(ask(&d, least), (json!([[null, 1]]), false));
    // (NaN is shown as blank)
    assert_eq!(ask(&d, most), (json!([[null, null]]), false));
}

/// The sort by an implicit average, answered by a measure of the groups, was lost.
#[test]
fn a_visual_from_groups_is_sorted_by_its_average() {
    let fake = Server::fake();
    let d = few_sales();
    let sort = json!({"field": "Avg(Sales[Weight])", "direction": "desc"});
    let fields = ["Sales[Tag]", "Avg(Sales[Weight])"];
    let (rows, grouped) = table_rows(&mut over(&fake, &d.0), &fields, &[("visual.set_sort", sort)]);
    assert_eq!((rows, grouped), (json!([["y", 5], ["z", 3], ["x", 1]]), true));
}

/// A filter on a value that a blank passes keeps the products without a sale, which no group holds: beside a
/// measure that has a value there, when the items with no data are asked for, and for names alone (G355).
#[test]
fn a_filter_a_blank_passes_keeps_what_the_source_groups_nothing_of() {
    let fake = Server::fake();
    let d = few_sales();
    let filter = || {
        (
            "visual.filter",
            json!({"field": "[Units]", "op": "<=", "value": 4}),
        )
    };
    let mut p = over(&fake, &d.0);
    for s in [&mut p.dq, &mut p.imported] {
        let m = json!({"table": "Sales", "name": "Counted", "expression": "[Units] + 0"});
        run(s, "measure.add", m);
    }
    let (rows, _) = table_rows(&mut p, &["Prod[Name]", "[Counted]"], &[filter()]);
    assert_eq!(rows, json!([["a", 4], ["never sold", 0]]));
    let every = (
        "visual.show_items_no_data",
        json!({"role": "Values", "show": true}),
    );
    let (rows, _) = table_rows(&mut p, &["Prod[Name]"], &[filter(), every]);
    assert_eq!(rows, json!([["a"], ["never sold"]]));
    let (rows, grouped) = table_rows(&mut p, &["Prod[Name]"], &[filter()]);
    assert_eq!((rows, grouped), (json!([["a"], ["never sold"]]), true));
}

/// A list under a filter on a measure leaves out the blank member of the rows without a match, whatever its value, as over the
/// rows imported (G778): the source groups by the name alone, and gave a product without a name, that the sales kept have none
/// of, the sales without a product.
#[test]
fn a_list_filtered_by_a_measure_leaves_out_the_rows_without_a_match_over_a_source() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.0.both = true;
    d.row("Prod", &[("Id", CellValue::Int(4))]);
    d.row("Sales", &[("Qty", CellValue::Int(20))]);
    let filter = |field: &str, value: u64| {
        (
            "visual.filter",
            json!({"field": field, "op": ">", "value": value}),
        )
    };
    let asked = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                    "fields": [{"role": "Values", "field": "Prod[Name]"}]}),
        then: vec![filter("Sales[Qty]", 2), filter("[Units]", 5)],
        what: "names by a measure".into(),
    });
    let listed = |d: &Few| {
        let mut p = over(&fake, &d.0);
        let mut seen = Seen::default();
        for path in [
            (false, false, false, false),
            (true, false, false, false),
            (true, true, false, false),
            (true, false, false, true),
        ] {
            if let Some(why) = asked.differs(&mut p, path, 1.0, &mut seen) {
                panic!("{path:?}: {why}");
            }
        }
        assert_eq!(seen.grouped, 4);
        asked.answer(&mut p.dq).unwrap()["rows"].clone()
    };
    assert_eq!(listed(&d), json!([["b"]]));
    // (a sale of its own: the product is listed)
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(4)), ("Qty", CellValue::Int(3))],
    );
    assert_eq!(listed(&d), json!([[null], ["b"]]));
}

/// In a matrix with columns a filter on a measure is on the groups of its rows, over a source too: it dropped the cells that
/// do not pass on their own. A measure that is not shown is worked out over the cells that have a value (G1181).
#[test]
fn a_matrix_over_a_source_is_filtered_by_a_measure_as_over_its_rows() {
    let fake = Server::fake();
    let mut p = over(&fake, &few_sales().0);
    for s in [&mut p.dq, &mut p.imported] {
        let m = json!({"table": "Sales", "name": "Large", "expression": "IF([Units] > 3, [Units])"});
        run(s, "measure.add", m);
    }
    for (value, field, over, want) in [
        (
            "[Units]",
            "[Units]",
            5,
            json!([["b", "y", 7], ["b", "z", 1], ["b", null, 8]]),
        ),
        (
            "[Large]",
            "Min(Sales[Qty])",
            5,
            json!([["b", "y", 7], ["b", null, 8]]),
        ),
    ] {
        let fields = [
            ("Rows", "Prod[Name]"),
            ("Columns", "Sales[Tag]"),
            ("Values", value),
        ];
        let fields: Vec<Value> = fields
            .iter()
            .map(|(r, f)| json!({"role": r, "field": f}))
            .collect();
        let asked = Asked::Visual(Shown {
            add: json!({"page": "Main", "visual_type": "pivotTable", "x": 0, "y": 0, "width": 300, "height": 200,
                        "fields": fields}),
            then: vec![("visual.filter", json!({"field": field, "op": ">", "value": over}))],
            what: format!("{value} by {field}"),
        });
        let mut seen = Seen::default();
        for path in [
            (false, false, false, false),
            (true, false, false, false),
            (true, true, false, false),
            (true, false, false, true),
        ] {
            if let Some(why) = asked.differs(&mut p, path, 1.0, &mut seen) {
                panic!("{value} by {field}, {path:?}: {why}");
            }
        }
        let d = asked.answer(&mut p.dq).unwrap();
        let level = |l: &&Value| l["rows"] == 1 && l["columns"] == 0;
        let level = d["subtotals"].as_array().unwrap().iter().find(level).unwrap();
        let rows = d["rows"].as_array().unwrap().iter();
        let rows = rows.chain(level["data"].as_array().unwrap());
        let got: Vec<&Value> = rows.filter(|r| !r[2].is_null()).collect();
        assert_eq!(json!(got), want, "{value} by {field}: {d}");
    }
}

/// The totals of a table and a card's share that a measure filters are those of the groups kept, over a source as over its rows
/// (G1130).
#[test]
fn the_totals_of_a_table_filtered_by_a_measure_are_of_what_it_shows_over_a_source() {
    let fake = Server::fake();
    let mut p = over(&fake, &few_sales().0);
    for s in [&mut p.dq, &mut p.imported] {
        let part = "DIVIDE([Units], CALCULATE([Units], ALLSELECTED()))";
        for (name, of) in [("Part", part), ("Each", "AVERAGE(Sales[Qty])")] {
            let m = json!({"table": "Sales", "name": name, "expression": of});
            run(s, "measure.add", m);
        }
    }
    let above = |n: i64| {
        vec![(
            "visual.filter",
            json!({"field": "[Units]", "op": ">", "value": n}),
        )]
    };
    for (kind, fields, then) in [
        ("tableEx", &["Sales[Tag]", "[Units]", "[Each]"][..], above(3)),
        ("tableEx", &["Sales[Tag]", "[Units]", "[Part]"], above(3)),
        (
            "tableEx",
            &["Prod[Name]", "Sales[Tag]", "[Units]", "[Part]"],
            above(3),
        ),
    ] {
        let list: Vec<Value> = (fields.iter())
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let asked = Asked::Visual(Shown {
            add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
            then,
            what: format!("{fields:?}"),
        });
        let mut seen = Seen::default();
        for joined in [false, true] {
            if let Some(why) = asked.differs(&mut p, (joined, false, false, false), 1.0, &mut seen) {
                panic!("{fields:?}, joined {joined}: {why}");
            }
        }
        let d = asked.answer(&mut p.dq).unwrap();
        assert_eq!(d["rows"].as_array().unwrap().len(), 2, "{fields:?}: {d}");
        let of = |i: usize| d["totals"][i].as_f64();
        let units = fields.iter().position(|f| *f == "[Units]").unwrap();
        // (4 and 7 are kept: 11, an average of 5.5, all of what is shown)
        let last = if fields.contains(&"[Each]") { 5.5 } else { 1.0 };
        assert_eq!(
            (of(units), of(units + 1)),
            (Some(11.0), Some(last)),
            "{fields:?}: {d}"
        );
    }
}

/// A measure that only formats a list of columns neither adds a row nor takes one out, over a source either (G986, question 9).
#[test]
fn a_measure_that_formats_a_list_changes_none_of_its_rows_over_a_source() {
    let fake = Server::fake();
    let mut p = over(&fake, &few_sales().0);
    for s in [&mut p.dq, &mut p.imported] {
        let m = json!({"table": "Sales", "name": "Shade", "expression": "IF([Units] > 5, \"#00AA00\")"});
        run(s, "measure.add", m);
    }
    for fields in [
        &["Prod[Name]"][..],
        &["Prod[Name]", "Sales[Tag]"],
        &["Sales[Tag]", "Cal[Year]"],
    ] {
        let shade = json!({"target": "background", "series": fields[0],
                           "rule": {"field_value": {"field": "[Shade]"}}});
        let formatted = table_rows(&mut p, fields, &[("visual.conditional", shade)]).0;
        let plain = table_rows(&mut p, fields, &[]).0;
        // (each sale is of one product, tag and year: three rows; a product alone is listed, sold or not)
        assert_eq!(plain.as_array().unwrap().len(), 3, "{fields:?}: {plain}");
        assert_eq!(formatted, plain, "{fields:?}");
    }
}

/// What a click lights up in the largest product stays its part, over a source too (G1183): the largest of what is lit was
/// another.
#[test]
fn a_click_leaves_the_largest_item_of_a_source_as_it_was() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row(
        "Sales",
        &[
            ("Prod", CellValue::Int(1)),
            ("Tag", text("z")),
            ("Qty", CellValue::Int(2)),
        ],
    );
    let mut p = over(&fake, &d.0);
    for (which, s) in [("source", &mut p.dq), ("imported", &mut p.imported)] {
        let mut chart = |by: &str| {
            let fields = json!([{"role": "Category", "field": by}, {"role": "Y", "field": "[Units]"}]);
            let v = json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300,
                           "height": 200, "fields": fields});
            run(s, "visual.add", v)["visual"].as_str().unwrap().to_string()
        };
        let (from, to) = (chart("Sales[Tag]"), chart("Prod[Name]"));
        let top = json!({"page": "Main", "visual": to, "field": "Prod[Name]", "top": 1, "by": "[Units]"});
        run(s, "visual.filter", top);
        let click =
            json!({"action": "select", "page": "Main", "visual": from, "point": [{"c": 0, "v": "z"}]});
        run(s, "view.interact", click);
        let snap = s.snapshot();
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let d = &visuals.iter().find(|v| v["name"] == json!(to)).unwrap()["data"];
        assert_eq!(d["rows"], json!([["b", 8]]), "{which}: {d}");
        assert_eq!(d["highlights"], json!([[null, 1]]), "{which}: {d}");
    }
}

/// A filter by a measure of another table than the one that relates the columns lists the combinations of the
/// latter: the source grouped the stock, which had none of them (G1077).
#[test]
fn a_filter_on_another_table_lists_the_combinations_of_the_table_that_relates_them() {
    let fake = Server::fake();
    let mut d = few_sales();
    let level = [
        ("Prod", CellValue::Int(2)),
        ("Date", CellValue::DateTime(44_562.0)),
        ("Level", CellValue::Int(5)),
    ];
    d.row("Stock", &level);
    // (a stock beside no sale: the combination is not one of the sales)
    let level = [
        ("Prod", CellValue::Int(1)),
        ("Date", CellValue::DateTime(44_562.0)),
        ("Level", CellValue::Int(9)),
    ];
    d.row("Stock", &level);
    // a filter that a blank passes, and one that it does not
    for (op, value, rows) in [("<", 1, json!([["a", 2020]])), (">=", 5, json!([["b", 2022]]))] {
        let filter = json!({"field": "[Held]", "op": op, "value": value});
        let mut p = over(&fake, &d.0);
        let got = table_rows(&mut p, &["Prod[Name]", "Cal[Year]"], &[("visual.filter", filter)]).0;
        assert_eq!(got, rows, "{op} {value}");
    }
}

/// The title of a visual takes its colour from an aggregation that nothing else of it reads: over a source that
/// grouped the rest the colour was not there (G1077).
#[test]
fn a_title_coloured_by_an_aggregation_has_its_colour_over_a_source() {
    let fake = Server::fake();
    let gradient = json!({"field": "Max(Sales[Weight])", "min": "#FF0000", "max": "#00FF00"});
    let asked = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                    "fields": [{"role": "Values", "field": "Sales[Tag]"}, {"role": "Values", "field": "[Units]"}]}),
        then: vec![(
            "visual.conditional",
            json!({"target": "title_color", "rule": {"gradient": gradient}}),
        )],
        what: "a coloured title".into(),
    });
    let mut p = over(&fake, &few_sales().0);
    for s in [&mut p.dq, &mut p.imported] {
        let answer = asked.answer(s).unwrap();
        assert_eq!(answer["visual_styles"], json!({"title_color": "#FF0000"}));
    }
}

/// The latest day of the sales by year: the column of the joined relationship held the calendar's key,
/// or its number in the copy.
#[test]
fn an_implicit_maximum_of_a_joined_key_is_that_of_the_rows() {
    let fake = Server::fake();
    let d = few_sales();
    let (rows, grouped) = table_rows(&mut over(&fake, &d.0), &["Cal[Year]", "Max(Sales[Date])"], &[]);
    assert_eq!(
        (rows, grouped),
        (json!([[2020, "2020-12-15"], [2022, "2022-01-01"]]), true)
    );
}

/// A whole number past 2^53 in an iterator was sent as a double, without its last digit.
#[test]
fn a_long_constant_of_an_iterator_keeps_its_digits() {
    let fake = Server::fake();
    let d = few_sales();
    let mut p = over(&fake, &d.0);
    for s in [&mut p.dq, &mut p.imported] {
        let m = json!({"table": "Sales", "name": "Long", "expression": "MAXX(Sales, 9007199254740993)"});
        run(s, "measure.add", m);
    }
    let (rows, _) = table_rows(&mut p, &["[Long]"], &[]);
    assert_eq!(rows, json!([[9_007_199_254_740_993_i64]]));
}

/// A Currency past its range is an error of the rows, which the source's decimals went past, in a condition and
/// in a value only counted: the rows are read.
#[test]
fn a_currency_out_of_range_is_left_to_the_rows() {
    let fake = Server::fake();
    for measure in [
        "COUNTX(FILTER(Sales, Sales[Qty] * Sales[Amount] >= -1), 1)",
        "COUNTX(Sales, Sales[Qty] * Sales[Amount])",
    ] {
        let mut d = few_sales();
        for (amount, grouped) in [(20_000, 1), (900_000_000_000_000_000, 0)] {
            d.row(
                "Sales",
                &[
                    ("Qty", CellValue::Int(2_000)),
                    ("Amount", CellValue::Decimal(amount)),
                ],
            );
            let shown = Shown {
                add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                            "fields": [{"role": "Values", "field": "[Own A]"}]}),
                then: Vec::new(),
                what: measure.into(),
            };
            let asked = Asked::Measured(shown, vec![Part::leaf(Kind::Number, measure)]);
            let mut seen = Seen::default();
            let why = asked.differs(
                &mut over(&fake, &d.0),
                (false, false, false, false),
                1.0,
                &mut seen,
            );
            assert_eq!(why, None, "{measure}");
            assert_eq!(seen.grouped, grouped, "{measure}: {seen:?}");
        }
    }
}

/// A filter sent to the sales dropped the one of an unknown day, and with it the blank year that a count of the
/// years counts.
#[test]
fn a_filter_of_the_sales_keeps_the_blank_row_of_the_calendar() {
    let fake = Server::fake();
    let mut d = few_sales();
    let filter = json!({"field": "Sales[Qty]", "op": ">", "value": 2});
    let sent = |p: &mut Pair<'_>, measure: &str| {
        for s in [&mut p.dq, &mut p.imported] {
            let m = json!({"table": "Sales", "name": "Asked", "expression": measure});
            run(s, "measure.add", m);
        }
        let rows = table_rows(p, &["[Asked]"], &[("visual.filter", filter.clone())]).0;
        for s in [&mut p.dq, &mut p.imported] {
            run(s, "measure.remove", json!({"name": "Asked", "force": true}));
        }
        rows
    };
    let years = "COUNTROWS(VALUES(Cal[Year]))";
    assert_eq!(sent(&mut over(&fake, &d.0), years), json!([[2]]));
    d.row(
        "Sales",
        &[
            ("Date", CellValue::DateTime(50_000.0)),
            ("Qty", CellValue::Int(1)),
        ],
    );
    let mut p = over(&fake, &d.0);
    assert_eq!(sent(&mut p, years), json!([[3]]));
    assert_eq!(sent(&mut p, "SUM(Sales[Qty])"), json!([[11]]));
}

/// The names and years listed under a top 1 of the stock are those of the sales, the first table that reaches
/// both, over a source too: the groups of the stock alone gave the stock's.
#[test]
fn a_list_of_two_tables_is_that_of_one_fact_whatever_a_top_n_reads() {
    let fake = Server::fake();
    let mut p = over(&fake, &stocked().0);
    let top = json!({"field": "Prod[Name]", "top": 1, "by": "[Held]"});
    let (rows, _) = table_rows(&mut p, &["Prod[Name]", "Cal[Year]"], &[("visual.filter", top)]);
    assert_eq!(rows, json!([["b", 2022]]));
}

/// The first by a measure that the source tells are kept, and no other: a text equal to one of them and of another value (a ligature), or a
/// sum that has the same double past 2^53.
#[test]
fn a_top_n_of_a_source_keeps_no_value_beside_those_it_tells() {
    let fake = Server::fake();
    let mut d = few_sales();
    let far = 1 << 60;
    for (day, tag, qty) in [(44_180.0, "fi", far), (44_562.0, "\u{fb01}", far + 1)] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Ship", CellValue::DateTime(day + 400.0)),
                ("Prod", CellValue::Int(1)),
                ("Tag", text(tag)),
                ("Qty", CellValue::Int(qty)),
            ],
        );
    }
    let mut p = over(&fake, &d.0);
    for (field, want) in [("Sales[Tag]", "\u{fb01}"), ("Sales[Ship]", "2023-02-05")] {
        let top = json!({"field": field, "top": 1, "by": "[Units]"});
        let (rows, _) = table_rows(&mut p, &[field, "[Units]"], &[("visual.filter", top)]);
        let rows = rows.as_array().unwrap();
        assert_eq!(rows.len(), 1, "{field}: {rows:?}");
        assert!(
            rows[0][0].as_str().unwrap().starts_with(want),
            "{field}: {rows:?}"
        );
    }
}

/// Whole numbers and amounts past 2^53 that share a double are not tied: a top N keeps the days that the rows imported do, in
/// every visual and query that sends it to a source (seed 93565062, number 10, as it was drawn on 2026-12-29, G1040).
#[test]
fn a_top_n_of_a_source_ranks_what_one_double_holds() {
    let mut d = few_sales();
    d.0.tables.iter_mut().filter(|t| t.name == "Sales").for_each(|t| {
        t.columns.iter_mut().for_each(|c| c.values.clear());
    });
    let (most, more, less) = (
        4_611_686_018_427_387_905,
        1_234_567_890_123_456_782,
        1_234_567_890_123_456_781,
    );
    for (ship, qty) in [
        (-43.0, more),
        (-9.0, more),
        (-12.0, most),
        (-37.0, most),
        (-6.0, less),
    ] {
        let amount = (1 << 54)
            + if qty == most {
                1 << 54
            } else {
                i64::from(qty == more)
            };
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(44_180.0)),
                ("Ship", CellValue::DateTime(ship)),
                ("Prod", CellValue::Int(1)),
                ("Tag", text(format!("t{ship}"))),
                ("Qty", CellValue::Int(qty)),
                // (the same order, of ten-thousandths)
                ("Amount", CellValue::Decimal(amount)),
                ("Paid", CellValue::Bool(ship < -10.0)),
            ],
        );
    }
    let fake = Server::fake();
    for v in std::iter::once(&fake).chain(&servers()) {
        let typed = Typed {
            schema: format!("first_{}", std::process::id()),
            days: true,
            narrow: false,
            collation: 0,
            other: false,
            odd: false,
            apart: true,
            most: 10_000,
            modes: Vec::new(),
        };
        let mut p = Pair::new(v, typed.clone(), &d.0);
        for (by, n, direction, rows) in [
            ("[Units]", 4, "top", 4),
            ("[Units]", 3, "top", 4),
            ("[Units]", 1, "bottom", 1),
            ("[Amt]", 4, "top", 4),
            ("[Amt]", 1, "bottom", 1),
            ("Sum(Sales[Qty])", 4, "top", 4),
            ("Max(Sales[Qty])", 4, "top", 4),
        ] {
            for column in ["Sales[Ship]", "Sales[Tag]"] {
                let top = json!({"field": column, "top": n, "by": by, "direction": direction});
                for (kind, fields) in [
                    ("listSlicer", &[column][..]),
                    ("tableEx", &[column, "[Units]"]),
                    ("tableEx", &["Sales[Paid]", "[Lines]"]),
                ] {
                    let list: Vec<Value> = fields
                        .iter()
                        .map(|f| json!({"role": "Values", "field": f}))
                        .collect();
                    let q = Asked::Visual(Shown {
                        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
                        then: vec![("visual.filter", top.clone())],
                        what: format!("{kind} {fields:?} {top}"),
                    });
                    for path in [
                        (false, true, false, false),
                        (true, true, false, true),
                        (true, false, false, false),
                    ] {
                        let why = q.differs(&mut p, path, 1.0, &mut Seen::default());
                        assert_eq!(why, None, "{} {} {path:?}", v.connector, q.what());
                    }
                    let got = q.answer(&mut p.dq).unwrap();
                    let lines = got["rows"].as_array().unwrap();
                    let count = match fields[0] {
                        "Sales[Paid]" => lines.iter().map(|r| r[1].as_u64().unwrap()).sum(),
                        _ => lines.len() as u64,
                    };
                    assert_eq!(count, rows, "{} {}: {got}", v.connector, q.what());
                }
            }
        }
        for q in [
            "EVALUATE TOPN(4, SUMMARIZECOLUMNS(Sales[Ship], \"u\", [Units]), [u]) ORDER BY Sales[Ship]",
            "EVALUATE TOPN(4, ADDCOLUMNS(VALUES(Sales[Ship]), \"u\", [Units]), [u]) ORDER BY Sales[Ship]",
            "EVALUATE TOPN(4, SUMMARIZECOLUMNS(Sales[Ship], \"a\", [Amt]), [a]) ORDER BY Sales[Ship]",
            "EVALUATE TOPN(4, VALUES(Sales[Ship]), [Units]) ORDER BY Sales[Ship]",
            "EVALUATE ROW(\"n\", CALCULATE([Lines], TOPN(4, VALUES(Sales[Ship]), [Units])))",
            "EVALUATE TOPN(4, Sales, Sales[Qty]) ORDER BY Sales[Ship]",
        ] {
            let q = Asked::Text(q.into());
            for path in [(true, true, false, true), (true, false, false, false)] {
                let why = q.differs(&mut p, path, 1.0, &mut Seen::default());
                assert_eq!(why, None, "{} {} {path:?}", v.connector, q.what());
            }
        }
        typed.drop(v, &d.0);
    }
}

/// The combinations of two tables' columns are those of the rows of the first table that reaches both, the sales, whichever
/// table the measure that filters them reads: the stock's groups, asked alone, listed none.
#[test]
fn columns_filtered_by_a_measure_of_another_fact_are_listed_as_over_rows() {
    let fake = Server::fake();
    let mut d = few_sales();
    let stock = [("Prod", 1, 44_180.0, 5), ("Prod", 3, 44_180.0, 9)];
    for (_, prod, day, level) in stock {
        let cells = [
            ("Prod", CellValue::Int(prod)),
            ("Date", CellValue::DateTime(day)),
            ("Level", CellValue::Int(level)),
        ];
        d.row("Stock", &cells);
    }
    let mut p = over(&fake, &d.0);
    let held = ("visual.filter", json!({"field": "[Held]", "op": ">", "value": 0}));
    let (rows, _) = table_rows(&mut p, &["Prod[Id]", "Cal[Month]"], &[held]);
    assert_eq!(rows, json!([[1, 12]]));
}

/// The dates of shipping of the sales of a year, beside a measure that goes by them: the filter on the year keeps rows by
/// their date of sale, which groups that hold the date of shipping alone gave as a blank, and no row was left.
#[test]
fn a_column_of_the_fact_beside_a_measure_by_another_date_is_listed_as_over_rows() {
    let fake = Server::fake();
    let mut p = over(&fake, &few_sales().0);
    let of_2022 = (
        "visual.filter",
        json!({"field": "Cal[Year]", "op": "=", "value": 2022}),
    );
    for s in [&mut p.dq, &mut p.imported] {
        let shipped = "CALCULATE(SUM(Sales[Qty]), USERELATIONSHIP(Sales[Ship], Cal[Date]))";
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": "By shipping", "expression": shipped}),
        );
    }
    let (rows, _) = table_rows(&mut p, &["Sales[Tag]", "[By shipping]"], &[of_2022]);
    assert_eq!(rows, json!([["y", 7], ["z", 1]]));
}

/// An amount past what Currency holds is told over a source as over its rows imported, whether or not their number passes
/// the most a statement may bring back; amounts past 900 billion keep their last digits.
#[test]
fn amounts_past_a_currency_or_a_double_are_those_of_the_rows() {
    let fake = Server::fake();
    let amounts = |of: &[(&str, i64)]| {
        let mut d = few_sales();
        for (tag, units) in of {
            for part in [units / 2, units - units / 2] {
                d.row(
                    "Sales",
                    &[("Tag", text(*tag)), ("Amount", CellValue::Decimal(part))],
                );
            }
        }
        d
    };
    let huge = i64::MAX - 10;
    for (of, past) in [
        (vec![("g", huge), ("h", huge), ("s", 25_000)], true),
        (
            vec![
                ("p", 45_000_000_000_000_007),
                ("p", -45_000_000_000_000_002),
                ("q", 90_000_000_000_000_001),
            ],
            false,
        ),
    ] {
        let d = amounts(&of);
        for most in [1_000, 8] {
            let mut p = over(&fake, &d.0);
            p.typed.most = most;
            p.read();
            let ask = |s: &mut Session| {
                let fields = json!([{"role": "Values", "field": "Sales[Tag]"}, {"role": "Values", "field": "Sum(Sales[Amount])"}]);
                let v = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
                let v = run(s, "visual.add", v)["visual"].clone();
                let d = run(
                    s,
                    "visual.rows",
                    json!({"page": "Main", "visual": v, "limit": 100}),
                )["data"]
                    .clone();
                json!([
                    d["status"],
                    d["rows"],
                    d["totals"],
                    d["past_currency"],
                    d["warnings"]
                ])
            };
            let want = ask(&mut p.imported);
            assert_eq!(want[3].is_array(), past, "{want}");
            assert_eq!(ask(&mut p.dq), want, "at most {most}");
        }
    }
}

/// Between an imported table and one queried live no blank member stands for the rows without a match: they are in the
/// total and under no product, and `RELATED`, which such a relationship does not lead, says why.
#[test]
fn a_limited_relationship_has_no_blank_member() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(77)), ("Qty", CellValue::Int(1_000))],
    );
    let fields = ["Prod[Name]", "Sum(Sales[Qty])"];
    let blank = |p: &mut Pair<'_>| {
        let (rows, _) = table_rows(p, &fields, &[]);
        rows.as_array().unwrap().iter().any(|r| r[0].is_null())
    };
    let q = |e: &str| json!({"query": format!("EVALUATE ROW(\"v\", {e})")});
    for (mode, limited) in [("directQuery", false), ("dual", false), ("import", true)] {
        let mut p = over_with(&fake, &d.0, vec![("Prod", mode)]);
        for (joined, rows_only) in [(false, false), (true, false), (false, true)] {
            (p.dq.direct_query.joined, p.dq.direct_query.rows_only) = (joined, rows_only);
            fresh(&mut p.dq);
            assert_eq!(blank(&mut p), !limited, "{mode}");
        }
        let total = run(&mut p.dq, "dax.evaluate", q("SUM(Sales[Qty])"));
        let same = run(&mut p.imported, "dax.evaluate", q("SUM(Sales[Qty])"));
        assert_eq!(total["results"], same["results"], "{mode}");
        let related =
            p.dq.execute("dax.evaluate", &q("SUMX(Sales, RELATED(Prod[Price]))"));
        match limited {
            true => assert!(related.unwrap_err().contains("the relationship is limited")),
            false => assert!(related.is_ok(), "{related:?}"),
        }
    }
}

/// A slicer lists the blank item of the sales, or the stock, of no product: the source tells their distinct
/// keys, and their rows are not read. A filter on the products leaves it out, and it is one item with a
/// product of no name.
#[test]
fn a_slicer_over_a_source_lists_the_blank_item() {
    let fake = Server::fake();
    let slicer = |p: &mut Pair<'_>, fields: &[&str], then: &[(&'static str, Value)]| {
        let kind = if fields.len() == 1 { "listSlicer" } else { "slicer" };
        shown_rows(p, kind, fields, then).0
    };
    let mut d = few_sales();
    assert_eq!(
        slicer(&mut over(&fake, &d.0), &["Prod[Name]"], &[]),
        json!([["a"], ["b"], ["never sold"]])
    );
    // (of two identifiers that share their double, one is a product)
    let far = 1 << 53;
    d.row("Prod", &[("Id", CellValue::Int(far)), ("Name", text("far"))]);
    d.row("Stock", &[("Prod", CellValue::Int(far + 1))]);
    let want = json!([[null], ["a"], ["b"], ["far"], ["never sold"]]);
    for modes in [vec![], vec![("Prod", "import")], vec![("Prod", "dual")]] {
        let mut p = over(&fake, &d.0);
        if !modes.is_empty() {
            let typed = Typed {
                modes,
                ..p.typed.clone()
            };
            p = Pair::new(&fake, typed, &d.0);
        }
        // (none over a limited relationship, whose rows without a match are under no product)
        let of = match p.typed.mode("Prod") {
            "import" => json!([["a"], ["b"], ["far"], ["never sold"]]),
            _ => want.clone(),
        };
        assert_eq!(slicer(&mut p, &["Prod[Name]"], &[]), of, "{:?}", p.typed.modes);
        let some = (
            "visual.filter",
            json!({"field": "Prod[Id]", "op": ">", "value": 1}),
        );
        assert_eq!(
            slicer(&mut p, &["Prod[Name]"], &[some]),
            json!([["b"], ["far"], ["never sold"]])
        );
    }
    d.row("Prod", &[("Id", CellValue::Int(5))]);
    assert_eq!(slicer(&mut over(&fake, &d.0), &["Prod[Name]"], &[]), want);
}

/// "Show items with no data" lists the products without a sale, which no group of the source holds.
#[test]
fn items_with_no_data_are_shown_beside_the_groups_of_the_source() {
    let fake = Server::fake();
    let d = few_sales();
    let then = [
        (
            "visual.filter",
            json!({"field": "Sales[Qty]", "op": ">", "value": 2}),
        ),
        (
            "visual.show_items_no_data",
            json!({"role": "Values", "show": true}),
        ),
    ];
    let (rows, grouped) = table_rows(&mut over(&fake, &d.0), &["Prod[Name]", "[Units]"], &then);
    assert_eq!(
        (rows, grouped),
        (json!([["a", 4], ["b", 7], ["never sold", null]]), true)
    );
}

/// A column alone under a top N filter lists the products, not the blank one of the sales of none.
#[test]
fn a_column_alone_lists_the_rows_of_its_table_from_groups_too() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(99)), ("Qty", CellValue::Int(50))],
    );
    let mut p = over(&fake, &d.0);
    for n in 1..4 {
        let top = json!({"field": "Prod[Name]", "top": n, "by": "[Units]"});
        table_rows(&mut p, &["Prod[Name]"], &[("visual.filter", top)]);
    }
}

/// MySQL casts a sum past 64 bits to their bound without an error: the rows are read.
#[test]
fn a_sum_the_source_cuts_at_64_bits_is_that_of_the_rows() {
    let mut fake = Server::fake();
    fake.saturates = true;
    let mut d = few_sales();
    d.row("Sales", &[("Qty", CellValue::Int(i64::MAX - 3))]);
    let (rows, grouped) = table_rows(&mut over(&fake, &d.0), &["Sum(Sales[Qty])"], &[]);
    assert_eq!((rows, grouped), (json!([[i64::MAX as f64]]), false));
}

/// A slicer had no "(Blank)" item for the rows of a DirectQuery table that no row of its own table is
/// the one of, whatever the mode of its table; keys that share their double are two keys (G612).
#[test]
fn a_slicer_offers_the_blank_item_of_a_sources_rows() {
    let fake = Server::fake();
    let slicer = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "listSlicer", "x": 0, "y": 0, "width": 300, "height": 200,
                    "fields": [{"role": "Values", "field": "Prod[Name]"}]}),
        then: Vec::new(),
        what: "slicer of Prod[Name]".into(),
    });
    let items = |d: &Data, mode: &'static str| {
        let mut p = over_with(&fake, d, vec![("Prod", mode)]);
        let mut seen = Seen::default();
        if let Some(why) = slicer.differs(&mut p, (true, false, false, false), 1.0, &mut seen) {
            panic!("{mode}: {why}");
        }
        slicer.answer(&mut p.dq).unwrap()["rows"].clone()
    };
    let mut d = few_sales();
    d.row("Prod", &[("Id", CellValue::Int(BIG_ID)), ("Name", text("last"))]);
    let named = json!([["a"], ["b"], ["last"], ["never sold"]]);
    let with_blank = json!([[null], ["a"], ["b"], ["last"], ["never sold"]]);
    for mode in ["directQuery", "dual", "import"] {
        assert_eq!(items(&d.0, mode), named, "{mode}");
    }
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(BIG_ID - 1)), ("Qty", CellValue::Int(5))],
    );
    for mode in ["directQuery", "dual"] {
        assert_eq!(items(&d.0, mode), with_blank, "{mode}");
    }
    // (none over a limited relationship)
    assert_eq!(items(&d.0, "import"), named);
}

/// A NaN of a dimension read by `RELATED` passed a condition at a source that orders it after every
/// number (G612), on the servers named and on the fake one.
#[test]
fn a_nan_of_a_joined_dimension_passes_no_condition() {
    let mut d = few_sales();
    let columns = d.0.tables.iter_mut().flat_map(|t| &mut t.columns);
    for c in columns.filter(|c| c.name == "Size") {
        c.values = [2.0, f64::NAN, 1.0].map(CellValue::Real).to_vec();
    }
    let mut all = vec![Server::fake()];
    all.extend(servers().into_iter().filter(Server::holds_nan));
    for v in &all {
        let typed = Typed {
            schema: format!("same_nan_{}", std::process::id()),
            days: true,
            narrow: false,
            collation: 0,
            other: false,
            odd: false,
            apart: true,
            most: 1_000,
            modes: Vec::new(),
        };
        let mut p = Pair::new(v, typed.clone(), &d.0);
        for measure in [
            "SUMX(FILTER(Sales, RELATED(Prod[Size]) > 1), Sales[Qty])",
            "MAXX(Sales, RELATED(Prod[Size]) * Sales[Weight])",
            "MINX(Sales, RELATED(Prod[Size]))",
        ] {
            let shown = Shown {
                add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                            "fields": [{"role": "Values", "field": "Sales[Paid]"},
                                       {"role": "Values", "field": "[Own A]"}]}),
                then: Vec::new(),
                what: measure.into(),
            };
            let asked = Asked::Measured(shown, vec![Part::new(Kind::Number, measure, Vec::new())]);
            if let Some(why) = asked.differs(&mut p, (true, false, false, false), 1.0, &mut Seen::default()) {
                panic!("{}: {measure}: {why}", v.connector);
            }
        }
        typed.drop(v, &d.0);
    }
}

/// Neither does a NaN of the rows' own column, on the source that orders it after every number (G482).
#[test]
fn a_nan_of_the_rows_passes_no_condition() {
    let mut d = few_sales();
    let sales = d.0.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    let weights = sales.columns.iter_mut().find(|c| c.name == "Weight").unwrap();
    let odd = [f64::NAN, 9.0].into_iter().cycle();
    weights.values = weights
        .values
        .iter()
        .zip(odd)
        .map(|(_, x)| CellValue::Real(x))
        .collect();
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    let measure = "SUMX(FILTER(Sales, Sales[Weight] > 5), Sales[Qty])";
    let shown = Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                    "fields": [{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "[Own A]"}]}),
        then: Vec::new(),
        what: measure.into(),
    };
    let asked = Asked::Measured(shown, vec![Part::new(Kind::Number, measure, Vec::new())]);
    let why = asked.differs(&mut p, (true, false, false, false), 1.0, &mut Seen::default());
    assert!(why.is_none(), "{why:?}");
}

/// A slicer over a table without a row, that the rows of another point to, lists "(Blank)" from a source as from
/// imported rows.
#[test]
fn a_slicer_over_an_empty_table_of_a_source_lists_the_blank_item() {
    let fake = Server::fake();
    let mut d = few_sales();
    let prod = d.0.tables.iter_mut().find(|t| t.name == "Prod").unwrap();
    prod.columns.iter_mut().for_each(|c| c.values.clear());
    for fields in [&["Prod[Name]"][..], &["Cat[Key]", "Prod[Name]"]] {
        let kind = if fields.len() == 1 { "listSlicer" } else { "slicer" };
        let (rows, _) = shown_rows(&mut over(&fake, &d.0), kind, fields, &[]);
        assert_eq!(rows, json!([vec![Value::Null; fields.len()]]), "{fields:?}");
    }
}

/// "Show items with no data" lists the products never sold when the source joins the products to the sales too,
/// whose groups do not hold them.
#[test]
fn items_with_no_data_are_listed_over_a_joined_dimension() {
    let fake = Server::fake();
    let every = (
        "visual.show_items_no_data",
        json!({"role": "Values", "show": true}),
    );
    let mut d = few_sales();
    let fields = ["Prod[Name]", "Sum(Sales[Qty])"];
    let rows = table_rows(&mut over(&fake, &d.0), &fields, std::slice::from_ref(&every)).0;
    assert_eq!(rows.as_array().map(Vec::len), Some(3), "{rows}");
    let sales = d.0.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    sales.columns.iter_mut().for_each(|c| c.values.clear());
    let rows = table_rows(&mut over(&fake, &d.0), &fields, &[every]).0;
    assert_eq!(rows, json!([["a", null], ["b", null], ["never sold", null]]));
}

/// A call that a server stops for its time, or whose caller left, learns nothing of the source: what it could
/// not read was kept as what the source refuses, and every later call read all the rows, or had no blank item.
#[test]
fn a_stopped_call_says_nothing_of_the_source() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(99)), ("Qty", CellValue::Int(5))],
    );
    for (kind, fields) in [
        ("tableEx", vec!["Prod[Name]", "[Units]"]),
        ("listSlicer", vec!["Prod[Name]"]),
    ] {
        let list: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let add = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200,
                         "fields": list});
        let rows = |s: &mut Session, stopped: bool| {
            let name = run(s, "visual.add", add.clone())["visual"].clone();
            let ask = json!({"page": "Main", "visual": name, "limit": 1_000});
            let now = std::time::Instant::now();
            let until = stopped.then(|| bicraft_env::deadline::set(Some(now)));
            let d = s.execute("visual.rows", &ask).unwrap_or_default()["data"].clone();
            drop(until);
            run(s, "visual.remove", json!({"page": "Main", "visual": name}));
            d
        };
        let never_stopped = rows(&mut over(&fake, &d.0).dq, false);
        assert_eq!(never_stopped["status"], "ok", "{never_stopped}");
        let mut p = over(&fake, &d.0);
        assert_ne!(rows(&mut p.dq, true)["status"], "ok", "{kind}");
        let after = rows(&mut p.dq, false);
        let path = |d: &Value| d["direct_query"].to_string().contains("aggregate");
        assert_eq!(
            (&after["rows"], path(&after)),
            (&never_stopped["rows"], path(&never_stopped)),
            "{kind}: {after}"
        );
    }
}

/// `dt"…"` is the date `DATE` and `TIME` give, wherever a formula takes one: over imported rows and over a
/// source's, with the storage engine and without it, and in a measure the source groups for.
#[test]
fn a_date_literal_is_the_date_it_writes() {
    let fake = Server::fake();
    let d = few_sales();
    let mut p = over(&fake, &d.0);
    let forms = [
        ("dt\"2020-12-15\"", "DATE(2020, 12, 15)"),
        ("dt\"2022-1-1T00:00:00\"", "DATE(2022, 1, 1)"),
        (
            "dt\"2021-12-31 18:30:05\"",
            "(DATE(2021, 12, 31) + TIME(18, 30, 5))",
        ),
    ];
    let mut told = std::collections::BTreeSet::new();
    for asked in [
        "ROW(\"v\", $)",
        "ROW(\"v\", FORMAT($, \"yyyy-mm-dd hh:nn:ss\"))",
        "ROW(\"v\", CALCULATE([Units], Sales[Date] >= $))",
        "ROW(\"v\", CALCULATE([Units], FILTER(ALL(Cal[Date]), Cal[Date] < $)))",
        "ROW(\"v\", SUMX(FILTER(Sales, Sales[Date] <= $), Sales[Qty]))",
        "ROW(\"v\", SUMX(Sales, IF(Sales[Date] = $, Sales[Qty], 1)))",
        "ROW(\"v\", COUNTROWS(FILTER(Cal, Cal[Date] IN {$, BLANK()})))",
        "ROW(\"v\", VAR a = $ RETURN SWITCH(MAX(Sales[Date]), a, 1, 2))",
        "ROW(\"v\", DATEDIFF($, DATE(2023, 1, 1), HOUR))",
        "ROW(\"v\", COUNTROWS(DATESBETWEEN(Cal[Date], $, BLANK())))",
        "SUMMARIZECOLUMNS(Cal[Year], TREATAS({$}, Cal[Date]), \"v\", [Units])",
        "ADDCOLUMNS(VALUES(Prod[Name]), \"v\", CALCULATE(MAX(Sales[Date]) - $))",
        "CALCULATETABLE(VALUES(Sales[Tag]), Sales[Date] <> $)",
    ] {
        for (literal, written) in forms {
            for (live, storage) in [(false, false), (false, true), (true, true)] {
                let s = if live { &mut p.dq } else { &mut p.imported };
                let mut of = |date: &str| {
                    let q = format!("EVALUATE {}", asked.replace('$', date));
                    let v = evaluate(s, &q, storage).unwrap_or_else(|e| panic!("{q}: {e}"));
                    v["results"].clone()
                };
                let want = of(written);
                assert_eq!(of(literal), want, "{asked} of {literal}, live {live}");
                told.insert(want.to_string());
            }
        }
    }
    assert!(told.len() > 20, "{told:#?}");
    // (a constant, where `DATE` is a call)
    let q = "EVALUATE DATATABLE(\"d\", DATETIME, {{dt\"2020-12-15\"}, {\"2020-12-15\"}})";
    let rows = evaluate(&mut p.imported, q, true).unwrap()["results"][0]["rows"].clone();
    assert_eq!(rows[0], rows[1], "{rows}");
    for body in [
        "CALCULATE([Units], Sales[Date] >= $)",
        "SUMX(FILTER(Sales, Sales[Date] >= $), Sales[Qty])",
        "IF(MAX(Sales[Date]) > $, [Units], 0)",
    ] {
        let mut of = |date: &str| {
            for s in [&mut p.dq, &mut p.imported] {
                let m = json!({"table": "Sales", "name": "Asked", "expression": body.replace('$', date)});
                run(s, "measure.add", m);
            }
            let rows = table_rows(&mut p, &["Prod[Name]", "[Asked]"], &[]);
            for s in [&mut p.dq, &mut p.imported] {
                run(s, "measure.remove", json!({"name": "Asked", "force": true}));
            }
            rows
        };
        let (rows, grouped) = of("dt\"2021-12-31T12:00:00\"");
        assert_eq!(rows, of("(DATE(2021, 12, 31) + TIME(12, 0, 0))").0, "{body}");
        // (a constant of the measure, where `TIME` keeps the rows; an iterator's date condition is not sent)
        assert_eq!(grouped, !body.starts_with("SUMX"), "{body}");
    }
}

/// The steps of the editor's windows a source runs over the rows of a query (G660): `@` the step
/// before, `$F` and `$O` the tables of [`a_table_of_editor_steps_answers_as_its_rows_imported`], whose
/// columns `K`, `V` (or `Value`) and `Day` each gives.
const EDITED: &[(&str, &str)] = &[
    (
        "a merge on keys with nulls",
        "Table.SelectColumns(Table.ExpandTableColumn(Table.NestedJoin(Table.SelectColumns($F, {\"K\", \"Day\"}), {\"K\"}, $O, {\"R\"}, \"j\", JoinKind.LeftOuter), \
         \"j\", {\"X\"}, {\"V\"}), {\"K\", \"V\", \"Day\"})",
    ),
    (
        "a full or right merge",
        "Table.SelectColumns(Table.ExpandTableColumn(Table.NestedJoin(Table.SelectColumns(Table.SelectRows($F, each [Id] > 9), {\"K\", \"Day\"}), {\"K\"}, $O, {\"R\"}, \
         \"j\", JoinKind.RightOuter), \"j\", {\"X\"}, {\"V\"}), {\"K\", \"V\", \"Day\"})",
    ),
    (
        "the rows no other matches",
        "Table.SelectColumns(Table.RemoveColumns(Table.NestedJoin($F, {\"K\"}, $O, {\"R\"}, \"j\", \
         JoinKind.LeftAnti), {\"j\"}), {\"K\", \"V\", \"Day\"})",
    ),
    (
        "duplicates removed",
        "Table.Distinct(Table.SelectColumns($F, {\"K\", \"V\", \"Day\"}))",
    ),
    (
        "the first rows removed",
        "Table.SelectColumns(Table.Skip(Table.Sort($F, {{\"Id\", Order.Descending}}), 11), {\"K\", \"V\", \"Day\"})",
    ),
    (
        "columns unpivoted",
        "Table.SelectColumns(Table.Unpivot($F, {\"V\", \"Id\"}, \"A\", \"Value\"), {\"K\", \"Value\", \"Day\"})",
    ),
    (
        "blanks replaced",
        "Table.SelectColumns(Table.ReplaceValue($F, null, 0, Replacer.ReplaceValue, {\"K\", \"V\"}), {\"K\", \"V\", \"Day\"})",
    ),
];

/// A table whose query holds the steps of the editor's windows answers in DirectQuery, and after an
/// incremental refresh of its days, as over the rows of its tables read first (`Table.Buffer`).
#[test]
fn a_table_of_editor_steps_answers_as_its_rows_imported() {
    let queries = [
        "EVALUATE ROW(\"n\", COUNTROWS(T), \"v\", SUM(T[V]), \"k\", DISTINCTCOUNT(T[K]), \"d\", MAX(T[Day]))",
        "EVALUATE SUMMARIZECOLUMNS(T[K], \"n\", COUNTROWS(T), \"v\", SUM(T[V])) ORDER BY T[K]",
        "EVALUATE SUMMARIZECOLUMNS(T[Day], TREATAS({1, 2, BLANK()}, T[K]), \"v\", SUM(T[V]), \"m\", MIN(T[V])) ORDER BY T[Day]",
        "EVALUATE ROW(\"v\", CALCULATE(COUNTROWS(T), T[V] > 3, T[K] <> 2), \"b\", COUNTBLANK(T[V]))",
    ];
    for v in servers()
        .iter()
        .filter(|v| matches!(v.connector, "postgresql" | "mysql"))
    {
        let schema = format!("bicraft_edited_{}", std::process::id());
        let own = |name: &str| v.quoted(name);
        let rows: Vec<String> = (1..=80)
            .map(|i: i64| {
                let or = |n: i64, every: i64| {
                    if i % every == 0 {
                        "NULL".into()
                    } else {
                        n.to_string()
                    }
                };
                format!(
                    "({i}, {}, {}, '2027-01-{:02}')",
                    or(i % 7, 9),
                    or(i % 5, 6),
                    1 + i % 12
                )
            })
            .collect();
        let made = if v.has_schemas() { "SCHEMA" } else { "DATABASE" };
        v.send(&format!(
            "CREATE {made} {schema}; CREATE TABLE {schema}.f ({} integer PRIMARY KEY, {} integer, {} integer, {} date); \
             CREATE TABLE {schema}.o ({} integer PRIMARY KEY, {} integer, {} integer); INSERT INTO {schema}.f VALUES {}; \
             INSERT INTO {schema}.o VALUES (1, 1, 10), (2, NULL, 20), (3, 2, NULL), (4, 2, 40), (5, NULL, 50), (6, 99, 60);",
            own("Id"), own("K"), own("V"), own("Day"), own("Oid"), own("R"), own("X"),
            rows.join(", ")
        ));
        let mut wrong = Vec::new();
        for (what, steps) in EDITED {
            let table = |name: &str, wrap: &str, ranged: bool| {
                let read = format!("{wrap}(({}))", v.query(&schema, name));
                if ranged && name == "f" {
                    format!(
                        "Table.SelectRows({read}, each [Day] >= Date.From(RangeStart) and [Day] < Date.From(RangeEnd))"
                    )
                } else {
                    read
                }
            };
            let m = |wrap: &str, ranged: bool| {
                steps
                    .replace("$F", &table("f", wrap, ranged))
                    .replace("$O", &table("o", wrap, false))
            };
            let ask = |mode: &str, wrap: &str, ranged: bool| -> Vec<Value> {
                let dir = TempDir::new("dq-edited");
                let mut s = Session::new();
                run(&mut s, "model.new", json!({"name": "Edited"}));
                for (n, day) in [("RangeStart", 1), ("RangeEnd", 13)] {
                    run(
                        &mut s,
                        "expression.add",
                        json!({"name": n, "expression": format!(
                        "#datetime(2027, 1, {day}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
                    );
                }
                run(
                    &mut s,
                    "table.add",
                    json!({"name": "T", "partition": {"source_type": "m", "expression": m(wrap, ranged)}}),
                );
                for (c, ty) in [("K", "int64"), ("V", "int64"), ("Day", "dateTime")] {
                    run(
                        &mut s,
                        "column.add",
                        json!({"table": "T", "name": c, "data_type": ty,
                        "source_column": if c == "V" && steps.contains("\"Value\"") { "Value" } else { c }}),
                    );
                }
                let allow = json!({"allow_connectors": [v.connector]});
                if mode == "directQuery" {
                    run(
                        &mut s,
                        "table.set_storage_mode",
                        json!({"table": "T", "mode": mode}),
                    );
                    run(
                        &mut s,
                        "project.new",
                        json!({"dir": dir.path(), "name": "Edited"}),
                    );
                    run(&mut s, "view.set_direct_query", allow);
                } else if ranged {
                    run(
                        &mut s,
                        "table.set_refresh_policy",
                        json!({"table": "T", "store": {"n": 1, "unit": "month"},
                        "refresh": {"n": 12, "unit": "day"}}),
                    );
                    run(
                        &mut s,
                        "file.save_as",
                        json!({"path": dir.path().join("e.pbix"), "empty_tables": true}),
                    );
                    run(
                        &mut s,
                        "model.refresh",
                        json!({"allow_connectors": [v.connector], "effective_date": "2027-01-13",
                        "apply_refresh_policy": true}),
                    );
                } else {
                    run(
                        &mut s,
                        "project.new",
                        json!({"dir": dir.path(), "name": "Edited"}),
                    );
                    run(&mut s, "model.refresh", allow);
                }
                queries
                    .iter()
                    .map(|q| match evaluate(&mut s, q, true) {
                        // (where the answer comes from is not the same)
                        Ok(a) => a["results"].clone(),
                        Err(e) => json!({"error": e}),
                    })
                    .collect()
            };
            let imported = ask("import", "Table.Buffer", false);
            assert!(imported.iter().all(Value::is_array), "{what}: {imported:?}");
            for (how, got, right) in [
                ("DirectQuery", ask("directQuery", "", false), imported),
                (
                    "incremental refresh",
                    ask("import", "", true),
                    ask("import", "Table.Buffer", true),
                ),
            ] {
                if got != right {
                    wrong.push(format!("{} {how}, {what}:\n  {got:?}\n  {right:?}", v.connector));
                }
            }
        }
        let cascade = if v.has_schemas() { " CASCADE" } else { "" };
        v.send(&format!("DROP {made} {schema}{cascade};"));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
}

#[path = "preview_eval_dq_asked_tests.rs"]
mod asked_tests;

#[path = "preview_eval_dq_apart_tests.rs"]
mod apart_tests;

#[path = "preview_eval_dq_roles_tests.rs"]
mod roles_tests;

/// Measures nested past what is folded into the groups of the source ([`super::super::super::dq`]) are read another way, with
/// the figures of the rows imported.
#[test]
fn deep_measures_over_a_source_are_those_of_its_rows() {
    let mut d = few_sales();
    for (day, prod, n) in [(44_562.0, 1, 3), (44_562.0, 2, 5), (44_180.0, 2, 7)] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Prod", CellValue::Int(prod)),
                ("Qty", CellValue::Int(n)),
            ],
        );
    }
    let fake = Server::fake();
    let mut p = over(&fake, &d.0);
    for s in [&mut p.dq, &mut p.imported] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": "D0", "expression": "[Units]"}),
        );
        for i in 1..=300 {
            let of = format!("[D{}] + DIVIDE([Lines], {i})", i - 1);
            run(
                s,
                "measure.add",
                json!({"table": "Sales", "name": format!("D{i}"), "expression": of}),
            );
        }
    }
    let fields = [("Category", "Prod[Name]"), ("Y", "[Own A]")];
    for deep in [10, 62, 66, 300] {
        let q = drawn("clusteredColumnChart", &fields, &format!("[D{deep}]"));
        let why = q.differs(&mut p, (true, false, false, true), 1e3, &mut Seen::default());
        assert_eq!(why, None, "{deep} deep");
        let shown = q.answer(&mut p.imported).unwrap();
        assert_eq!(
            shown["rows"].as_array().map(Vec::len),
            Some(2),
            "{deep} deep: {shown}"
        );
    }
}
