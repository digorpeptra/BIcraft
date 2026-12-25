//! Checks against a real Db2, only when `BICRAFT_DB2_TEST_SERVER` (`host:port`, of its TLS port),
//! `BICRAFT_DB2_USER` and `BICRAFT_DB2_PASSWORD` are set (docs/formats/db2.md, *Tested*). The statements
//! that make the tables are read by the command `BICRAFT_DB2_TEST_CLIENT` names (Db2's own client,
//! `db2 -t -s`, when unset) after a `CONNECT` to `BICRAFT_DB2_TEST_DATABASE` (`TESTDB` when unset).

use std::io::Write as _;
use std::process::{Command, Stdio};

use super::*;

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    server: String,
    database: String,
    user: String,
    password: String,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_DB2_TEST_SERVER"),
        var(bicraft_db2::USER_ENV),
        var(bicraft_db2::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_DB2_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    Some(Real {
        server,
        database: var("BICRAFT_DB2_TEST_DATABASE").unwrap_or_else(|| "TESTDB".into()),
        user,
        password,
    })
}

impl Real {
    /// Runs one statement, outside the connector, which only reads.
    fn run(&self, statement: &str) {
        let client = std::env::var("BICRAFT_DB2_TEST_CLIENT").unwrap_or_else(|_| "db2 -t -s".into());
        let mut words = client.split_whitespace();
        let mut child = Command::new(words.next().unwrap())
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (database, user, password) = (&self.database, &self.user, &self.password);
        let all = format!("CONNECT TO {database} USER {user} USING {password};\n{statement};\n");
        let _ = child.stdin.take().unwrap().write_all(all.as_bytes());
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{statement}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    fn options(&self) -> SourceOptions {
        let (user, password) = (self.user.clone(), self.password.clone());
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(Db2Connector::new(
            Arc::new(move |_: &str| {
                Ok(Credential {
                    user: user.clone(),
                    password: Password::new(&password),
                })
            }),
            Settings::from_env().unwrap(),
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
    folding::check(&folding::Server {
        dialect: folding::Dialect::Db2,
        options: srv.options(),
        source: format!("DB2.Database(\"{}\", \"{}\")", srv.server, srv.database),
        table: &|t| format!("Source{{[Schema=\"BICRAFT\", Item=\"{t}\"]}}[Data]"),
        name: &|t| format!("BICRAFT.\"{t}\""),
        run: &|statement| srv.run(statement),
    });
}
