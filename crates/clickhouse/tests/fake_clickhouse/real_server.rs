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
