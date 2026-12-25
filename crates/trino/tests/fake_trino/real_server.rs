//! Checks against a real Trino, only when `BICRAFT_STARBURST_TEST_SERVER` (`host:port`) and
//! `BICRAFT_STARBURST_USER` are set, with `BICRAFT_STARBURST_ENCRYPT=0` for a coordinator without
//! TLS (docs/formats/trino.md, *Tested*). The tables they need are made in the catalog
//! `BICRAFT_STARBURST_TEST_CATALOG` (`memory` when unset), schema `default`, from values written here,
//! and dropped at the end.

use super::*;

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    host: String,
    port: u16,
    catalog: String,
    user: String,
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
        settings: Settings::from_env().unwrap(),
    })
}

impl Real {
    /// Runs one statement to its end, outside the connector, which only reads.
    fn run(&self, statement: &str) {
        let scheme = if self.settings.encrypt { "https" } else { "http" };
        let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
        let mut answer = agent
            .post(format!("{scheme}://{}:{}/v1/statement", self.host, self.port))
            .header("X-Trino-User", &self.user)
            .send(statement)
            .unwrap();
        loop {
            let page: Value = serde_json::from_str(&answer.body_mut().read_to_string().unwrap()).unwrap();
            assert!(
                page["error"].is_null(),
                "{statement}: {}",
                page["error"]["message"]
            );
            let Some(next) = page["nextUri"].as_str() else {
                return;
            };
            answer = agent.get(next).header("X-Trino-User", &self.user).call().unwrap();
        }
    }

    fn options(&self) -> SourceOptions {
        let user = self.user.clone();
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(StarburstConnector::new(
            Arc::new(move |_: &str| {
                Ok(Credential {
                    user: user.clone(),
                    password: Password::new(""),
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
    let catalog = srv.catalog.clone();
    folding::check(&folding::Server {
        dialect: folding::Dialect::Trino,
        options: srv.options(),
        source: format!("{FUNCTION}(\"{}\", {})", srv.host, srv.port),
        table: &|t| {
            format!(
                "Source{{[Name=\"{catalog}\",Kind=\"Database\"]}}[Data]{{[Name=\"default\",Kind=\"Schema\"]}}[Data]{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]"
            )
        },
        name: &|t| format!("{catalog}.default.{t}"),
        run: &|statement| srv.run(statement),
    });
}
