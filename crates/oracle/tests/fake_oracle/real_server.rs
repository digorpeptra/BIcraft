//! Checks against a real Oracle Database, only when `BICRAFT_ORACLE_TEST_SERVER` (`host:port/service`),
//! `BICRAFT_ORACLE_USER`, `BICRAFT_ORACLE_PASSWORD` and `BICRAFT_ORACLE_TEST_CLIENT` (a shell command that runs
//! the SQL*Plus statements of its standard input as that user, since the connector only reads) are set;
//! `oracles/real-servers/oracle.sh` starts an Oracle Database Free (docs/formats/oracle.md, *Tested*). The
//! tables they need are made in the user's schema from values written here, and dropped at the end.

use super::*;
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    server: String,
    user: String,
    password: String,
    client: String,
    settings: Settings,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password), Some(client)) = (
        var("BICRAFT_ORACLE_TEST_SERVER"),
        var(bicraft_oracle::USER_ENV),
        var(bicraft_oracle::PASSWORD_ENV),
        var("BICRAFT_ORACLE_TEST_CLIENT"),
    ) else {
        eprintln!("note: BICRAFT_ORACLE_TEST_SERVER, _USER, _PASSWORD or _TEST_CLIENT is unset; skipped");
        return None;
    };
    Some(Real {
        server,
        user,
        password,
        client,
        settings: Settings::from_env().unwrap(),
    })
}

impl Real {
    /// Runs statements through the server's own client: what it printed.
    fn run(&self, statement: &str) -> String {
        let mut child = Command::new("sh")
            .args(["-c", &self.client])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        // (a line of SQL*Plus holds 2,499 characters at most; a blank line may be in a text)
        let text = statement.replace("), (", "),\n(");
        let script = format!(
            "SET DEFINE OFF SQLBLANKLINES ON HEADING OFF FEEDBACK OFF PAGESIZE 0 LINESIZE 32767\n\
             WHENEVER SQLERROR EXIT FAILURE\n{text};\nCOMMIT;\nEXIT\n"
        );
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success() && !said.contains("SP2-"),
            "{}: {said}",
            text.chars().take(400).collect::<String>()
        );
        said
    }

    fn options(&self) -> SourceOptions {
        self.options_with(&self.password, self.settings.clone())
    }

    fn options_with(&self, password: &str, settings: Settings) -> SourceOptions {
        let (user, password) = (self.user.clone(), password.to_string());
        let mut connectors = bicraft_data::connect::Connectors::new();
        connectors.push(Arc::new(OracleConnector::new(
            Arc::new(move |_| {
                Ok(Credential {
                    user: user.clone(),
                    password: Password::new(&password),
                })
            }),
            settings,
        )));
        SourceOptions {
            connectors,
            ..SourceOptions::default()
        }
    }

    fn source(&self) -> String {
        format!("Oracle.Database(\"{}\")", self.server)
    }

    fn steps(&self, name: &str) -> String {
        format!(
            "Source{{[Schema=\"{}\",Item=\"{name}\"]}}[Data]",
            self.user.to_uppercase()
        )
    }

    fn m(&self, name: &str, then: &str) -> String {
        format!(
            "let Source = {}, T = {} in {then}",
            self.source(),
            self.steps(name)
        )
    }

    fn load(&self, m: &str) -> Result<TableData, Error> {
        load_m_with(m, &self.options())
    }

    fn sql(&self, query: &str) -> Result<TableData, Error> {
        self.load(&format!(
            "Oracle.Database(\"{}\", [Query=\"{}\"])",
            self.server,
            query.replace('"', "\"\"")
        ))
    }
}

/// G1307: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    let Some(srv) = real() else { return };
    println!("{:?}", srv.sql("SELECT banner_full FROM v$version").unwrap());
    folding::check(&folding::Server {
        dialect: folding::Dialect::Oracle,
        options: srv.options(),
        source: srv.source(),
        table: &|t| srv.steps(t),
        name: &|t| format!("\"{t}\""),
        run: &|statement| {
            srv.run(statement);
        },
    });
}

/// G1307: every type at its edges, its numbers as the server's own client writes them; a view.
#[test]
fn every_type_is_read_as_the_server_shows_it() {
    let Some(srv) = real() else { return };
    srv.run(
        "DROP TABLE IF EXISTS bicraft_types;\n\
         CREATE TABLE bicraft_types (id number(10), whole number(38), tiny number, wide number(38,10), f binary_float, \
         d binary_double, nan binary_double, v varchar2(200), nv nvarchar2(100), padded char(5), day date, \
         at timestamp(9), zoned timestamp with time zone, loc timestamp with local time zone, bin raw(4), ok boolean);\n\
         INSERT INTO bicraft_types VALUES (1, -99999999999999999999999999999999999999, 1e-130, \
         1234567890123456789012345678.0123456789, 1.5f, -1.5e300d, binary_double_nan, 'é日本😀 ''\"\\', \
         N'日本😀', 'ab', DATE '0001-01-01', TIMESTAMP '1850-02-28 23:59:59.999999999', \
         TIMESTAMP '2020-01-01 12:00:00 -05:30', TIMESTAMP '2020-06-01 12:00:00 +02:00', HEXTORAW('00FF'), true);\n\
         INSERT INTO bicraft_types (id) VALUES (2);\n\
         CREATE OR REPLACE VIEW bicraft_types_view AS SELECT id, v FROM bicraft_types",
    );
    let t = srv
        .load(&srv.m("BICRAFT_TYPES", "Table.Sort(T, {{\"ID\", Order.Ascending}})"))
        .unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.left_out(), ["BIN"]);
    let first = |c: &str| t.column(c).unwrap().values[0].clone();
    let text = |s: &str| CellValue::Text(s.into());
    for (c, v) in [
        ("WHOLE", CellValue::Real(-1e38)),
        ("TINY", CellValue::Real(1e-130)),
        ("WIDE", CellValue::Real(1_234_567_890_123_456_789_012_345_678.0)),
        ("F", CellValue::Real(1.5)),
        ("D", CellValue::Real(-1.5e300)),
        ("V", text("é日本😀 '\"\\")),
        ("NV", text("日本😀")),
        ("PADDED", text("ab   ")),
        ("OK", CellValue::Bool(true)),
    ] {
        assert_eq!(first(c), v, "{c}");
    }
    assert!(matches!(first("NAN"), CellValue::Real(x) if x.is_nan()));
    for c in t.columns().iter().filter(|c| c.name != "ID") {
        assert_eq!(c.values[1], CellValue::Null, "{}", c.name);
    }
    let said = srv
        .load(&srv.m(
            "BICRAFT_TYPES",
            "Table.FromRecords({[DAY = DateTime.ToText(T{[ID=1]}[DAY], \"yyyy-MM-dd HH:mm:ss\"), \
             AT = DateTime.ToText(T{[ID=1]}[AT], \"yyyy-MM-dd HH:mm:ss.fff\"), \
             ZONED = DateTimeZone.ToText(T{[ID=1]}[ZONED], \"yyyy-MM-dd HH:mm:ss zzz\"), \
             LOC = DateTime.ToText(T{[ID=1]}[LOC], \"yyyy-MM-dd HH:mm:ss\")]})",
        ))
        .unwrap();
    for (c, v) in [
        ("DAY", "0001-01-01 00:00:00"),
        ("AT", "1850-02-28 23:59:59.999"),
        ("ZONED", "2020-01-01 12:00:00 -05:30"),
        ("LOC", "2020-06-01 10:00:00"),
    ] {
        assert_eq!(said.column(c).unwrap().values, [text(v)], "{c}");
    }
    let v = srv.load(&srv.m("BICRAFT_TYPES_VIEW", "T")).unwrap();
    assert_eq!(v.row_count(), 2);
    // large objects, whole
    let t = srv
        .sql("SELECT TO_CLOB(RPAD('x', 4000, 'é')) || RPAD('y', 4000, 'z') AS doc, TO_NCLOB('né') AS note FROM dual")
        .unwrap();
    let doc = format!("x{}y{}", "é".repeat(1999), "z".repeat(3999));
    assert_eq!(t.column("NOTE").unwrap().values, [text("né")]);
    let CellValue::Text(got) = &t.column("DOC").unwrap().values[0] else {
        panic!("no text")
    };
    assert!(
        got.starts_with('x') && got.ends_with(&doc[doc.len() - 4000..]),
        "{}",
        got.len()
    );
    srv.run("DROP VIEW bicraft_types_view;\nDROP TABLE bicraft_types");
}

/// G1307: a million rows; a statement past its time stopped; a wrong password, a mistake and a table that is
/// not there told.
#[test]
fn a_million_rows_stops_and_refusals() {
    let Some(srv) = real() else { return };
    let begun = Instant::now();
    let t = srv
        .sql(
            "SELECT a.n * 1000 + b.n AS id, 'name ' || b.n AS name, b.n / 8 AS amount, DATE '2020-01-01' + b.n AS day \
             FROM (SELECT LEVEL - 1 AS n FROM dual CONNECT BY LEVEL <= 1000) a \
             CROSS JOIN (SELECT LEVEL AS n FROM dual CONNECT BY LEVEL <= 1000) b",
        )
        .unwrap();
    println!("a million rows in {:?}", begun.elapsed());
    assert_eq!(t.row_count(), 1_000_000);
    let sum: f64 = t
        .column("ID")
        .unwrap()
        .values
        .iter()
        .map(|v| match v {
            CellValue::Real(x) => *x,
            CellValue::Int(n) => f64::from(i32::try_from(*n).unwrap()),
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(sum, 500_000_500_000.0);

    let short = Settings {
        command_timeout: Duration::from_secs(3),
        ..srv.settings.clone()
    };
    let slow = format!(
        "Oracle.Database(\"{}\", [Query=\"SELECT /* bicraft_slow */ COUNT(*) AS n FROM all_objects a CROSS JOIN \
         all_objects b CROSS JOIN all_objects c WHERE a.object_name < b.object_name || c.object_name\"])",
        srv.server
    );
    let e = load_m_with(&slow, &srv.options_with(&srv.password, short))
        .unwrap_err()
        .to_string();
    println!("past its time: {e}");
    let begun = Instant::now();
    let running = "SELECT 'running:' || COUNT(*) FROM v$session s JOIN v$sql q ON s.sql_id = q.sql_id \
                   WHERE s.status = 'ACTIVE' AND q.sql_text LIKE 'SELECT /* bicraft_slow */%'";
    while !srv.run(running).contains("running:0") {
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "the statement still runs on the server"
        );
        std::thread::sleep(Duration::from_millis(500));
    }

    let wrong = "not-the-Passw0rd";
    let e = load_m_with(
        &srv.m("NOT_THERE", "T"),
        &srv.options_with(wrong, srv.settings.clone()),
    )
    .unwrap_err()
    .to_string();
    println!("a wrong password: {e}");
    assert!(e.contains("ORA-01017") && !e.contains(wrong), "{e}");
    let e = srv
        .sql("SELECT * FROM bicraft_not_there")
        .unwrap_err()
        .to_string();
    assert!(e.contains("ORA-00942"), "{e}");
    let e = srv.load(&srv.m("NOT_THERE", "T")).unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}
