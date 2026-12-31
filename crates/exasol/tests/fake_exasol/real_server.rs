//! Checks against a real Exasol, only when `BICRAFT_EXASOL_TEST_SERVER` (`host:port`), `BICRAFT_EXASOL_USER` and
//! `BICRAFT_EXASOL_PASSWORD` are set, with `BICRAFT_EXASOL_TRUST_SERVER_CERTIFICATE=1` for the certificate the
//! server signed itself; `oracles/real-servers/exasol.sh` starts one (docs/formats/exasol.md, *Tested*). The
//! tables they need are made in the schema `BICRAFT_TEST` from values written here, and dropped at the end.

use super::*;

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    server: String,
    user: String,
    password: String,
    settings: Settings,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_EXASOL_TEST_SERVER"),
        var(bicraft_exasol::USER_ENV),
        var(bicraft_exasol::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_EXASOL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    Some(Real {
        server,
        user,
        password,
        settings: Settings::from_env().unwrap(),
    })
}

impl Real {
    fn options(&self) -> SourceOptions {
        self.options_with(&self.password, self.settings.clone())
    }

    fn options_with(&self, password: &str, settings: Settings) -> SourceOptions {
        let (user, password) = (self.user.clone(), password.to_string());
        let mut connectors = bicraft_data::connect::Connectors::new();
        connectors.push(Arc::new(ExasolConnector::new(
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
        format!("Exasol.Database(\"{}\", \"Yes\")", self.server)
    }

    fn steps(&self, name: &str, kind: &str) -> String {
        format!(
            "Source{{[Name=\"BICRAFT_TEST\",Kind=\"Schema\"]}}[Data]{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data]"
        )
    }

    fn m(&self, name: &str, kind: &str, then: &str) -> String {
        format!(
            "let Source = {}, T = {} in {then}",
            self.source(),
            self.steps(name, kind)
        )
    }

    fn load(&self, m: &str) -> Result<TableData, Error> {
        load_m_with(m, &self.options())
    }

    fn sql(&self, statement: &str) -> Result<TableData, Error> {
        let text = statement
            .replace('"', "\"\"")
            .replace("#(", "#(#)(")
            .replace('\n', "#(lf)")
            .replace('\t', "#(tab)");
        self.load(&format!("Value.NativeQuery({}, \"{text}\")", self.source()))
    }

    /// Runs a statement that answers no rows.
    fn run(&self, statement: &str) {
        if let Err(e) = self.sql(statement)
            && !e.to_string().contains("returned no rows")
        {
            panic!("{}: {e}", statement.chars().take(400).collect::<String>());
        }
    }
}

/// G1307: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    let Some(srv) = real() else { return };
    srv.run("CREATE SCHEMA IF NOT EXISTS bicraft_test");
    folding::check(&folding::Server {
        dialect: folding::Dialect::Exasol,
        options: srv.options(),
        source: srv.source(),
        table: &|t| srv.steps(t, "Table"),
        name: &|t| format!("BICRAFT_TEST.\"{t}\""),
        run: &|statement| srv.run(statement),
    });
}

/// G1307: every type at its edges; a view; a large text; a million rows.
#[test]
fn every_type_and_a_million_rows_are_read() {
    let Some(srv) = real() else { return };
    for statement in [
        "CREATE SCHEMA IF NOT EXISTS bicraft_test",
        "CREATE OR REPLACE TABLE bicraft_test.types (id decimal(10,0), big decimal(18,0), whole decimal(36,0), \
         small decimal(36,36), d double, ok boolean, v varchar(2000000) utf8, padded char(5) utf8, day date, \
         at timestamp, span interval day to second, months interval year to month, hashed hashtype(16 byte), \
         shape geometry)",
        "INSERT INTO bicraft_test.types VALUES (1, -999999999999999999, 999999999999999999999999999999999999, \
         0.000000000000000000000000000000000001, -1.5e300, true, 'é日本😀 ''\"\\', 'ab', DATE '0001-01-01', \
         TIMESTAMP '1850-02-28 23:59:59.999', INTERVAL '4 03:02:01' DAY TO SECOND, INTERVAL '1-2' YEAR TO MONTH, \
         '0123456789abcdef0123456789abcdef', 'POINT (1 2)')",
        "INSERT INTO bicraft_test.types (id) VALUES (2)",
        "INSERT INTO bicraft_test.types (id, v) VALUES (3, REPEAT('é😀', 100000))",
        "CREATE OR REPLACE VIEW bicraft_test.types_view AS SELECT id, v FROM bicraft_test.types",
    ] {
        srv.run(statement);
    }
    let t = srv
        .load(&srv.m("TYPES", "Table", "Table.Sort(T, {{\"ID\", Order.Ascending}})"))
        .unwrap();
    println!("{t:?}");
    assert_eq!(t.row_count(), 3);
    let first = |c: &str| t.column(c).unwrap().values[0].clone();
    let text = |s: &str| CellValue::Text(s.into());
    for (c, v) in [
        ("BIG", CellValue::Int(-999_999_999_999_999_999)),
        ("WHOLE", CellValue::Real(1e36)),
        ("SMALL", CellValue::Real(1e-36)),
        ("D", CellValue::Real(-1.5e300)),
        ("OK", CellValue::Bool(true)),
        ("V", text("é日本😀 '\"\\")),
        ("PADDED", text("ab   ")),
        ("HASHED", text("0123456789abcdef0123456789abcdef")),
    ] {
        assert_eq!(first(c), v, "{c}");
    }
    for c in t.columns().iter().filter(|c| c.name != "ID") {
        assert_eq!(c.values[1], CellValue::Null, "{}", c.name);
    }
    assert_eq!(t.column("V").unwrap().values[2], text(&"é😀".repeat(100_000)));
    let said = srv
        .load(&srv.m(
            "TYPES",
            "Table",
            "Table.FromRecords({[DAY = Date.ToText(T{[ID=1]}[DAY], \"yyyy-MM-dd\"), \
             AT = DateTime.ToText(T{[ID=1]}[AT], \"yyyy-MM-dd HH:mm:ss.fff\")]})",
        ))
        .unwrap();
    assert_eq!(said.column("DAY").unwrap().values, [text("0001-01-01")]);
    assert_eq!(
        said.column("AT").unwrap().values,
        [text("1850-02-28 23:59:59.999")]
    );
    assert_eq!(
        srv.load(&srv.m("TYPES_VIEW", "View", "T")).unwrap().row_count(),
        3
    );
    srv.run("DROP VIEW bicraft_test.types_view");
    srv.run("DROP TABLE bicraft_test.types");

    let begun = Instant::now();
    let t = srv
        .sql(
            "SELECT LEVEL AS id, 'name ' || MOD(LEVEL, 1000) AS name, CAST(MOD(LEVEL, 1000) / 8 AS decimal(18,4)) AS amount \
             FROM dual CONNECT BY LEVEL <= 1000000",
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
}

/// G1307: a statement past its time is stopped on the server; a wrong password, a certificate nobody signed, a
/// mistake and a table that is not there are told.
#[test]
fn stops_and_refusals_are_told() {
    let Some(srv) = real() else { return };
    srv.run("CREATE SCHEMA IF NOT EXISTS bicraft_test");
    let short = Settings {
        command_timeout: Duration::from_secs(3),
        ..srv.settings.clone()
    };
    let slow = "SELECT /* bicraft_slow */ COUNT(*) AS n FROM (SELECT LEVEL AS i FROM dual CONNECT BY LEVEL <= 1000000) a \
                CROSS JOIN (SELECT LEVEL AS i FROM dual CONNECT BY LEVEL <= 1000000) b WHERE MOD(a.i, 7) < MOD(b.i, 5)";
    let e = load_m_with(
        &format!("Value.NativeQuery({}, \"{slow}\")", srv.source()),
        &srv.options_with(&srv.password, short),
    )
    .unwrap_err()
    .to_string();
    println!("past its time: {e}");
    let begun = Instant::now();
    loop {
        let t = srv
            .sql(
                "SELECT COUNT(*) AS n FROM exa_all_sessions WHERE session_id <> CURRENT_SESSION \
                 AND status LIKE 'EXECUTE%'",
            )
            .unwrap();
        if t.columns()[0].values == [CellValue::Int(0)] {
            break;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "the statement still runs on the server"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    let m = srv.m("NOT_THERE", "Table", "T");
    let e = srv.load(&m).unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
    let e = srv.sql("SELEC 1").unwrap_err().to_string();
    assert!(e.contains("syntax error"), "{e}");
    let wrong = "not-the-Passw0rd";
    let e = load_m_with(&m, &srv.options_with(wrong, srv.settings.clone()))
        .unwrap_err()
        .to_string();
    println!("a wrong password: {e}");
    assert!(e.contains("authentication failed") && !e.contains(wrong), "{e}");
    let unknown = Settings {
        trust_server_certificate: false,
        ..srv.settings.clone()
    };
    let e = load_m_with(&m, &srv.options_with(&srv.password, unknown))
        .unwrap_err()
        .to_string();
    println!("an unknown certificate: {e}");
    assert!(e.to_lowercase().contains("certificate"), "{e}");
}
