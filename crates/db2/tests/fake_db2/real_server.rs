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

/// Large texts and bytes come whole: null, empty, and longer than a `VARCHAR`, than a query block and than a structure's segment.
#[test]
fn large_objects_are_read_whole() {
    let Some(srv) = real() else { return };
    srv.run("DROP TABLE IF EXISTS BICRAFT.LARGE");
    srv.run("CREATE TABLE BICRAFT.LARGE (ID INT NOT NULL PRIMARY KEY, C CLOB(2M), B BLOB(2M), G DBCLOB(1M), N CLOB(1M) NOT NULL)");
    let text = |n: usize| format!("REPEAT(CLOB('Zoë 5€ '), {n})");
    let lengths = [1usize, 9, 5_000, 40_000, 2, 3, 100_000];
    for (i, n) in lengths.iter().enumerate() {
        srv.run(&format!(
            "INSERT INTO BICRAFT.LARGE VALUES ({i}, {0}, BLOB({0}), DBCLOB({0}), {0})",
            text(*n)
        ));
    }
    srv.run("INSERT INTO BICRAFT.LARGE VALUES (7, NULL, NULL, NULL, ''), (8, '', BLOB(''), '', 'x')");
    srv.run("INSERT INTO BICRAFT.LARGE SELECT ROW_NUMBER() OVER () + 100, 'small', NULL, 'né', 'n' FROM SYSCAT.COLUMNS FETCH FIRST 3000 ROWS ONLY");
    let m = format!(
        "let S = DB2.Database(\"{}\", \"{}\"){{[Schema=\"BICRAFT\", Item=\"LARGE\"]}}[Data], \
         T = Table.AddColumn(S, \"Bytes\", each if [B] = null then null else Text.FromBinary([B])) in \
         Table.Sort(Table.RemoveColumns(T, {{\"B\"}}), {{\"ID\"}})",
        srv.server, srv.database
    );
    let t = load_m_with(&m, &srv.options()).unwrap();
    let ids = col(&t, "ID");
    assert_eq!(ids.len(), lengths.len() + 2 + 3000);
    for name in ["C", "G", "N", "Bytes"] {
        for (i, n) in lengths.iter().enumerate() {
            let CellValue::Text(got) = &col(&t, name)[i] else {
                panic!("row {i}, column {name}")
            };
            assert!(
                *got == "Zoë 5€ ".repeat(*n),
                "row {i}, column {name}: {} bytes",
                got.len()
            );
        }
    }
    let at = |name: &str, r: usize| col(&t, name)[r].clone();
    let text = |t: &str| CellValue::Text(t.into());
    assert_eq!(
        [at("C", 7), at("G", 7), at("Bytes", 7), at("N", 7)],
        [CellValue::Null, CellValue::Null, CellValue::Null, text("")]
    );
    assert_eq!(
        [at("C", 8), at("G", 8), at("N", 8)],
        [text(""), text(""), text("x")]
    );
    assert_eq!([at("C", 2000), at("G", 2000)], [text("small"), text("né")]);
}
