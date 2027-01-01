//! Checks against a real ClickHouse, only when `BICRAFT_CLICKHOUSE_TEST_SERVER` (`host:port` of its
//! HTTP interface), `BICRAFT_CLICKHOUSE_USER` and `BICRAFT_CLICKHOUSE_PASSWORD` are set, with
//! `BICRAFT_CLICKHOUSE_ENCRYPT=0` for a server without TLS (docs/formats/clickhouse.md, *Tested*). The
//! tables they need are made in the database `BICRAFT_CLICKHOUSE_TEST_DATABASE` (`default` when
//! unset), from values written here, and dropped at the end.

use super::*;

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    host: String,
    port: u16,
    database: String,
    user: String,
    password: String,
    settings: Settings,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_CLICKHOUSE_TEST_SERVER"),
        var(bicraft_clickhouse::USER_ENV),
        var(bicraft_clickhouse::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_CLICKHOUSE_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    let (host, port) = bicraft_clickhouse::host_port(&server, 8443).unwrap();
    Some(Real {
        host,
        port,
        database: var("BICRAFT_CLICKHOUSE_TEST_DATABASE").unwrap_or_else(|| "default".into()),
        user,
        password,
        settings: Settings::from_env().unwrap(),
    })
}

impl Real {
    /// Runs one statement, outside the connector, which only reads.
    fn run(&self, statement: &str) {
        let (ok, text) = self.answer(statement);
        assert!(ok, "{statement}: {text}");
    }

    fn succeeds(&self, statement: &str) -> bool {
        self.answer(statement).0
    }

    fn answer(&self, statement: &str) -> (bool, String) {
        let scheme = if self.settings.encrypt { "https" } else { "http" };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .build()
            .into();
        let mut answer = agent
            .post(format!("{scheme}://{}:{}/", self.host, self.port))
            .header("X-ClickHouse-User", &self.user)
            .header("X-ClickHouse-Key", &self.password)
            .send(statement)
            .unwrap();
        let text = answer.body_mut().read_to_string().unwrap();
        (answer.status().is_success(), text)
    }

    fn options(&self) -> SourceOptions {
        let (user, password) = (self.user.clone(), self.password.clone());
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(ClickHouseConnector::new(
            Arc::new(move |_: &str| {
                Ok(Credential {
                    user: user.clone(),
                    password: Password::new(&password),
                })
            }),
            self.settings.clone(),
        )));
        SourceOptions {
            connectors,
            ..SourceOptions::default()
        }
    }
}

/// G482: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    let Some(srv) = real() else { return };
    let db = srv.database.clone();
    folding::check(&folding::Server {
        dialect: folding::Dialect::ClickHouse,
        options: srv.options(),
        source: format!("{FUNCTION}(\"{}\", {})", srv.host, srv.port),
        table: &|t| {
            format!(
                "Source{{[Name=\"{db}\",Kind=\"Database\"]}}[Data]{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]"
            )
        },
        name: &|t| format!("`{db}`.`{t}`"),
        run: &|statement| srv.run(statement),
    });
}

/// Statements stopped at moments all along them: each ends at once and the server runs none of them any more.
#[test]
fn a_statement_of_a_real_server_stops_at_any_moment() {
    let Some(srv) = real() else { return };
    let db = srv.database.clone();
    srv.run(&format!("DROP VIEW IF EXISTS `{db}`.`bicraft_slow`"));
    srv.run(&format!(
        "CREATE VIEW `{db}`.`bicraft_slow` AS SELECT sum(sipHash64(number)) AS n FROM numbers_mt(1000000000000)"
    ));
    let m = format!(
        "{FUNCTION}(\"{}\", {}){{[Name=\"{db}\",Kind=\"Database\"]}}[Data]{{[Name=\"bicraft_slow\",Kind=\"View\"]}}[Data]",
        srv.host, srv.port
    );
    for after in (0..16).map(|i| Duration::from_millis(i * i * 4)) {
        let o = srv.options();
        let (r, on) =
            bicraft_data::wire::fake::cancelled_after(after, || bicraft_data::m::load_m_with(&m, &o));
        assert!(r.is_err() && on < Duration::from_secs(2), "{after:?}: {on:?}");
    }
    let begun = std::time::Instant::now();
    let running = "SELECT throwIf(count() > 0) FROM system.processes WHERE query LIKE '%bicraft_slow%' \
                   AND query_id LIKE 'bicraft-%'";
    while !srv.succeeds(running) {
        assert!(begun.elapsed() < Duration::from_secs(5), "left running");
        std::thread::sleep(Duration::from_millis(50));
    }
    srv.run(&format!("DROP VIEW `{db}`.`bicraft_slow`"));
}

/// G482: whole numbers that a decimal column cannot hold, beside it in a filter, a condition of a row and a list.
#[test]
fn decimals_beside_any_whole_number_are_those_of_the_rows() {
    let Some(srv) = real() else { return };
    let db = srv.database.clone();
    srv.run(&format!("DROP TABLE IF EXISTS `{db}`.`bicraft_narrow`"));
    srv.run(&format!(
        "CREATE TABLE `{db}`.`bicraft_narrow` (id Int32, g Int32, d Nullable(Decimal(9, 2)), e Decimal(9, 9), \
         n Nullable(Int64)) ENGINE = MergeTree ORDER BY id"
    ));
    srv.run(&format!(
        "INSERT INTO `{db}`.`bicraft_narrow` VALUES (1, 1, 5, 0.5, 5), (2, 1, 7.25, 0, 90000000), (3, 2, NULL, 0.25, NULL), \
         (4, 2, -5, 0.125, 3000000000), (5, 2, 9999999.99, 0.75, 8999999999999999)"
    ));
    let steps = [
        "Table.SelectRows(T, each [d] < 90000000)",
        "Table.SelectRows(T, each [d] <> 90000000)",
        "Table.SelectRows(T, each [e] < 5)",
        "Table.SelectRows(T, each List.Contains({5, 90000000}, [d]))",
        "Table.SelectRows(T, each List.Contains({5, 7, 90000000, 3000000000, -5}, [d]))",
        "Table.Group(T, {\"g\"}, {{\"s\", each List.Sum(Table.TransformRows(_, each if List.Contains({5, 90000000, -5, 1, 3000000000}, [d]) then [n] else null))}})",
        "Table.Group(T, {\"g\"}, {{\"s\", each List.Sum(Table.TransformRows(_, each if not List.Contains({5, 90000000}, [d]) then [id] else null))}})",
        "Table.Group(T, {\"g\"}, {{\"s\", each List.Sum(Table.TransformRows(_, each if ([d] ?? 0) < 90000000 then [id] else null))}})",
        "Table.Group(T, {\"g\"}, {{\"s\", each List.Sum(Table.TransformRows(_, each if ([d] ?? 0) < ([n] ?? 0) then [id] else null))}})",
    ];
    let (mut wrong, mut folded) = (Vec::new(), 0);
    for step in steps {
        let of = |buffer: &str| {
            let query = format!(
                "let S = {FUNCTION}(\"{}\", {}), T = {buffer}(S{{[Name=\"{db}\",Kind=\"Database\"]}}[Data]\
                 {{[Name=\"bicraft_narrow\",Kind=\"Table\"]}}[Data]), R = {step} in R",
                srv.host, srv.port
            );
            let sent = bicraft_data::m::folding::probe(&query, &srv.options());
            let sent = sent.unwrap().native;
            let m = format!("let R = {query} in Table.Sort(R, {{Table.ColumnNames(R){{0}}}})");
            let answer = match bicraft_data::m::load_m_with(&m, &srv.options()) {
                Ok(t) => t
                    .columns()
                    .iter()
                    .map(|c| format!("{:?}", c.values))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(e) => e.to_string(),
            };
            (answer, sent)
        };
        let ((source, sent), (rows, _)) = (of(""), of("Table.Buffer"));
        folded += usize::from(sent.as_deref().is_some_and(|s| s.contains("CASE WHEN")));
        if source != rows {
            wrong.push(format!("{step}\n sent {sent:?}\n{source}\n rows\n{rows}"));
        }
    }
    srv.run(&format!("DROP TABLE `{db}`.`bicraft_narrow`"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(folded >= 3, "{folded} row conditions sent");
}
