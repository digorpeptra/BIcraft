//! Checks against a real Trino, only when `BICRAFT_STARBURST_TEST_SERVER` (`host:port`) and
//! `BICRAFT_STARBURST_USER` are set, with `BICRAFT_STARBURST_PASSWORD` and `BICRAFT_STARBURST_CA_FILE` for a
//! coordinator over TLS, `BICRAFT_STARBURST_ENCRYPT=0` for one without (docs/formats/trino.md, *Tested*;
//! `oracles/real-servers/trino.sh` starts one). The tables they need are made in the catalog
//! `BICRAFT_STARBURST_TEST_CATALOG` (`memory` when unset), schema `default`, from values written here,
//! and dropped at the end.

use super::*;
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, TableData};

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    host: String,
    port: u16,
    catalog: String,
    user: String,
    password: String,
    settings: Settings,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user)) = (var("BICRAFT_STARBURST_TEST_SERVER"), var(bicraft_trino::USER_ENV))
    else {
        eprintln!("note: BICRAFT_STARBURST_TEST_SERVER or _USER is unset; skipped");
        return None;
    };
    let (host, port) = server.split_once(':').unwrap();
    Some(Real {
        host: host.into(),
        port: port.parse().unwrap(),
        catalog: var("BICRAFT_STARBURST_TEST_CATALOG").unwrap_or_else(|| "memory".into()),
        user,
        password: var(bicraft_trino::PASSWORD_ENV).unwrap_or_default(),
        settings: Settings::from_env().unwrap(),
    })
}

impl Real {
    /// The rows of one statement, outside the connector, which only reads.
    fn run(&self, statement: &str) -> Vec<Value> {
        let scheme = if self.settings.encrypt { "https" } else { "http" };
        // (what is checked of TLS is the connector's)
        let tls = ureq::tls::TlsConfig::builder().disable_verification(true).build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .tls_config(tls)
            .build()
            .into();
        let basic = {
            use base64::Engine;
            let text = format!("{}:{}", self.user, self.password);
            format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(text))
        };
        let signed = !self.password.is_empty();
        let mut post = agent
            .post(format!("{scheme}://{}:{}/v1/statement", self.host, self.port))
            .header("X-Trino-User", &self.user);
        if signed {
            post = post.header("Authorization", &basic);
        }
        let mut answer = post.send(statement).unwrap();
        let mut rows = Vec::new();
        loop {
            let page: Value = serde_json::from_str(&answer.body_mut().read_to_string().unwrap()).unwrap();
            assert!(
                page["error"].is_null(),
                "{statement}: {}",
                page["error"]["message"]
            );
            rows.extend(page["data"].as_array().cloned().unwrap_or_default());
            let Some(next) = page["nextUri"].as_str() else {
                return rows;
            };
            let mut get = agent.get(next).header("X-Trino-User", &self.user);
            if signed {
                get = get.header("Authorization", &basic);
            }
            answer = get.call().unwrap();
        }
    }

    fn options(&self) -> SourceOptions {
        self.options_with(&self.password, self.settings.clone())
    }

    fn options_with(&self, password: &str, settings: Settings) -> SourceOptions {
        let (user, password) = (self.user.clone(), password.to_string());
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(StarburstConnector::new(
            Arc::new(move |_: &str| {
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
        format!("{FUNCTION}(\"{}\", {})", self.host, self.port)
    }

    /// The M steps down to `name` in the schema `default`.
    fn steps(&self, name: &str, kind: &str) -> String {
        format!(
            "Source{{[Name=\"{}\",Kind=\"Database\"]}}[Data]{{[Name=\"default\",Kind=\"Schema\"]}}[Data]{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data]",
            self.catalog
        )
    }

    /// `then`, over the table (or view) `name` as `T`.
    fn m(&self, name: &str, kind: &str, then: &str) -> String {
        format!(
            "let Source = {}, T = {} in {then}",
            self.source(),
            self.steps(name, kind)
        )
    }

    fn load(&self, m: &str) -> Result<TableData, bicraft_data::Error> {
        load_m_with(m, &self.options())
    }
}

/// G482: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    let Some(srv) = real() else { return };
    let catalog = srv.catalog.clone();
    folding::check(&folding::Server {
        dialect: folding::Dialect::Trino,
        options: srv.options(),
        source: srv.source(),
        table: &|t| srv.steps(t, "Table"),
        name: &|t| format!("{catalog}.default.{t}"),
        run: &|statement| {
            srv.run(statement);
        },
    });
}

/// G1307: every type, its texts as Trino's own casts write them; the listings, a view beside tables.
#[test]
fn every_type_is_read_as_the_server_shows_it() {
    let Some(srv) = real() else { return };
    let (table, view) = (
        format!("{}.default.bicraft_types", srv.catalog),
        format!("{}.default.bicraft_types_view", srv.catalog),
    );
    srv.run(&format!("DROP VIEW IF EXISTS {view}"));
    srv.run(&format!("DROP TABLE IF EXISTS {table}"));
    let long = "é😀".repeat(100_000);
    srv.run(&format!(
        "CREATE TABLE {table} AS SELECT * FROM (VALUES \
         (1, TINYINT '-128', SMALLINT '32767', BIGINT '-9223372036854775808', REAL '1.5', DOUBLE '-1.5e300', \
          DECIMAL '-99999999999999999999999999999999999999', DECIMAL '0.00000000000000000000000000000000000001', \
          true, VARCHAR 'é日本😀 ''\"\\', CAST('ab' AS char(5)), DATE '0001-01-01', \
          TIMESTAMP '1850-02-28 23:59:59.999999', TIMESTAMP '2020-10-25 02:30:00 Europe/Paris', \
          TIMESTAMP '2020-01-01 12:00:00.5 -05:30', TIME '23:59:59.999999999999', TIME '01:02:03 +02:00', X'00ff', \
          JSON '{{\"a\":\"é\"}}', UUID '12151fd2-7586-11e9-8f9e-2a86e4085a59', ARRAY['x', NULL], \
          MAP(ARRAY['k'], ARRAY[2]), IPADDRESS '10.0.0.1', INTERVAL '2' DAY, INTERVAL '3' MONTH), \
         (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
          NULL, NULL, NULL, NULL, NULL, NULL, NULL)) \
         AS t(id, ti, si, big, r, d, whole, small, ok, name, padded, day, at, paris, west, clock, clockz, bin, js, \
          u, list, pairs, ip, days, months)"
    ));
    srv.run(&format!("CREATE VIEW {view} AS SELECT id, name FROM {table}"));

    let t = srv
        .load(&srv.m(
            "bicraft_types",
            "Table",
            "Table.TransformColumns(T, {{\"bin\", each if _ = null then null else Binary.ToText(_, 1)}, \
             {\"paris\", each DateTimeZone.ToText(_, \"yyyy-MM-dd HH:mm:ss zzz\")}, \
             {\"west\", each DateTimeZone.ToText(_, \"yyyy-MM-dd HH:mm:ss.f zzz\")}})",
        ))
        .unwrap();
    assert_eq!(t.row_count(), 2);
    let first = |c: &str| t.column(c).unwrap().values[0].clone();
    let text = |s: &str| CellValue::Text(s.into());
    assert_eq!(first("ti"), CellValue::Int(-128));
    assert_eq!(first("si"), CellValue::Int(32767));
    assert_eq!(first("big"), CellValue::Int(i64::MIN));
    assert_eq!(first("r"), CellValue::Real(1.5));
    assert_eq!(first("d"), CellValue::Real(-1.5e300));
    assert_eq!(first("whole"), CellValue::Real(-1e38));
    assert_eq!(first("small"), CellValue::Real(1e-38));
    assert_eq!(first("ok"), CellValue::Bool(true));
    assert_eq!(first("name"), text("é日本😀 '\"\\"));
    assert_eq!(first("padded"), text("ab   "));
    assert_eq!(first("js"), text("{\"a\":\"é\"}"));
    assert_eq!(first("u"), text("12151fd2-7586-11e9-8f9e-2a86e4085a59"));
    assert_eq!(first("ip"), text("10.0.0.1"));
    assert_eq!(first("days"), text("2 00:00:00.000"));
    assert_eq!(first("months"), text("0-3"));
    assert_eq!(first("clockz"), text("01:02:03+02:00"));
    assert_eq!(first("west"), text("2020-01-01 12:00:00.5 -05:30"));
    // the hour the clocks were turned back, which the zone's name alone leaves in doubt
    let shown = srv.run(&format!("SELECT to_iso8601(paris) FROM {table} WHERE id = 1"));
    assert_eq!(
        json!([format!("{:?}", first("paris"))]),
        json!([format!(
            "{:?}",
            text(&shown[0][0].as_str().unwrap().replace('T', " ").replace('+', " +"))
        )])
    );
    assert_eq!(first("bin"), text("00ff"));
    let nulls = |c: &&bicraft_data::ColumnData| c.name != "id" && c.name != "name";
    for c in t.columns().iter().filter(nulls) {
        assert_eq!(c.values[1], CellValue::Null, "{}", c.name);
    }
    assert_eq!(t.column("name").unwrap().values[1], text(""));

    let kinds = srv
        .load(&srv.m(
            "bicraft_types",
            "Table",
            &format!(
                "Table.SelectRows(Table.RemoveColumns(Source{{[Name=\"{}\",Kind=\"Database\"]}}[Data]\
                 {{[Name=\"default\",Kind=\"Schema\"]}}[Data], {{\"Data\"}}), each Text.StartsWith([Name], \"bicraft_types\"))",
                srv.catalog
            ),
        ))
        .unwrap();
    assert_eq!(
        kinds.column("Kind").unwrap().values,
        [text("Table"), text("View")]
    );
    let v = srv.load(&srv.m("bicraft_types_view", "View", "T")).unwrap();
    assert_eq!(v.row_count(), 2);

    // a large text, whole
    srv.run(&format!("DROP VIEW {view}"));
    srv.run(&format!("DROP TABLE {table}"));
    srv.run(&format!("CREATE TABLE {table} AS SELECT '{long}' AS long"));
    let t = srv.load(&srv.m("bicraft_types", "Table", "T")).unwrap();
    assert_eq!(t.column("long").unwrap().values, [text(&long)]);
    srv.run(&format!("DROP TABLE {table}"));
}

/// G1307: a million rows, every one of them.
#[test]
fn a_million_rows_are_read() {
    let Some(srv) = real() else { return };
    let table = format!("{}.default.bicraft_million", srv.catalog);
    srv.run(&format!("DROP TABLE IF EXISTS {table}"));
    srv.run(&format!(
        "CREATE TABLE {table} AS SELECT a.n * 1000 + b.n AS id, 'name ' || CAST(b.n AS varchar) AS name, \
         CAST(b.n AS decimal(18,4)) / 8 AS amount, TIMESTAMP '2020-01-01 00:00:00 Europe/Paris' + b.n * INTERVAL '1' HOUR AS at \
         FROM UNNEST(sequence(0, 999)) a(n) CROSS JOIN UNNEST(sequence(1, 1000)) b(n)"
    ));
    let started = Instant::now();
    let t = srv.load(&srv.m("bicraft_million", "Table", "T")).unwrap();
    println!("a million rows in {:?}", started.elapsed());
    assert_eq!(t.row_count(), 1_000_000);
    let sum: i64 = t
        .column("id")
        .unwrap()
        .values
        .iter()
        .map(|v| match v {
            CellValue::Int(n) => *n,
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(sum, 500_000_500_000);
    srv.run(&format!("DROP TABLE {table}"));
}

/// G1307: a statement past its time is stopped on the server too; a wrong password, a certificate nobody
/// signed and a table that is not there are said.
#[test]
fn stops_and_refusals_are_told() {
    let Some(srv) = real() else { return };
    let view = format!("{}.default.bicraft_slow", srv.catalog);
    srv.run(&format!(
        "CREATE OR REPLACE VIEW {view} AS SELECT count(*) AS n FROM tpch.sf100.lineitem a \
         CROSS JOIN tpch.sf100.lineitem b WHERE a.comment < b.comment"
    ));
    let short = Settings {
        command_timeout: Duration::from_secs(3),
        ..srv.settings.clone()
    };
    let e = load_m_with(
        &srv.m("bicraft_slow", "View", "T"),
        &srv.options_with(&srv.password, short),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("command timeout (3 s)"), "{e}");
    let running = "SELECT query_id FROM system.runtime.queries WHERE state = 'RUNNING' \
                   AND source = 'bicraft' AND query LIKE '%bicraft_slow%'";
    let started = Instant::now();
    while !srv.run(running).is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the statement still runs on the server"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    srv.run(&format!("DROP VIEW {view}"));

    let e = srv
        .load(&srv.m("bicraft_not_there", "Table", "T"))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("bicraft_not_there") && e.contains("does not exist"),
        "{e}"
    );
    if !srv.password.is_empty() {
        let m = srv.m("bicraft_not_there", "Table", "T");
        let wrong = "not-the-Passw0rd";
        let e = load_m_with(&m, &srv.options_with(wrong, srv.settings.clone()))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("refused the user name or password") && !e.contains(wrong),
            "{e}"
        );
        let unknown = Settings {
            extra_roots: Vec::new(),
            trust_server_certificate: false,
            ..srv.settings.clone()
        };
        let e = load_m_with(&m, &srv.options_with(&srv.password, unknown))
            .unwrap_err()
            .to_string();
        assert!(e.to_lowercase().contains("certificate"), "{e}");
    }
}

/// Statements stopped at moments all along them: each ends at once and the coordinator runs none of them any more.
#[test]
fn a_statement_of_a_real_server_stops_at_any_moment() {
    let Some(srv) = real() else { return };
    let schema = format!("{}.default", srv.catalog);
    srv.run(&format!("DROP VIEW IF EXISTS {schema}.bicraft_slow"));
    let many = "UNNEST(sequence(1, 10000)) AS a(i) CROSS JOIN UNNEST(sequence(1, 10000)) AS b(j) \
                CROSS JOIN UNNEST(sequence(1, 10000)) AS c(k)";
    srv.run(&format!(
        "CREATE VIEW {schema}.bicraft_slow AS SELECT sum(i * j % (k + 1)) AS n FROM {many}"
    ));
    let m = srv.m("bicraft_slow", "View", "T");
    for after in (0..12).map(|i| Duration::from_millis(i * i * 10)) {
        let o = srv.options();
        let (r, on) = bicraft_data::wire::fake::cancelled_after(after, || load_m_with(&m, &o));
        assert!(r.is_err() && on < Duration::from_secs(2), "{after:?}: {on:?}");
    }
    let running = "SELECT query_id FROM system.runtime.queries WHERE state NOT IN ('FINISHED', 'FAILED') \
                   AND source = 'bicraft'";
    let begun = std::time::Instant::now();
    loop {
        let left = srv.run(running);
        if left.is_empty() {
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(5), "left running: {left:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    srv.run(&format!("DROP VIEW {schema}.bicraft_slow"));
}
