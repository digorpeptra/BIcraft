//! `MariaDB.Contents` against a real MariaDB over TLS, only when `BICRAFT_MARIADB_TEST_SERVER`
//! (`host:port`), `BICRAFT_MARIADB_USER` and `BICRAFT_MARIADB_PASSWORD` are set, with the settings of
//! [`Settings::from_env`] (`BICRAFT_MYSQL_CA_FILE`); `oracles/real-servers/mariadb.sh` starts one
//! (docs/formats/mysql.md, *MariaDB*). The tables it needs are made in the database `bicraft_test`, which
//! must exist, from values written here, and dropped at the end.

use super::*;

struct Real {
    server: String,
    user: String,
    password: String,
    settings: Settings,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_MARIADB_TEST_SERVER"),
        var(bicraft_mysql::MARIADB_USER_ENV),
        var(bicraft_mysql::MARIADB_PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_MARIADB_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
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
    fn options_with(&self, user: &str, password: &str, settings: Settings) -> SourceOptions {
        let (user, password) = (user.to_string(), password.to_string());
        let mut connectors = bicraft_data::connect::Connectors::new();
        connectors.push(Arc::new(MySqlConnector::mariadb(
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

    fn options(&self) -> SourceOptions {
        self.options_with(&self.user, &self.password, self.settings.clone())
    }

    fn source(&self) -> String {
        format!("MariaDB.Contents(\"{}\", \"bicraft_test\")", self.server)
    }

    fn m(&self, name: &str, kind: &str, then: &str) -> String {
        format!(
            "let Source = {}, T = Source{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data] in {then}",
            self.source()
        )
    }

    fn load(&self, m: &str) -> Result<TableData, Error> {
        load_m_with(m, &self.options())
    }

    /// Runs statements through the MySQL connector, whose native queries take several.
    fn run(&self, statements: &str) {
        let c = connector_with(&self.user, &self.password, self.settings.clone());
        let query = Arg::Text(format!("{statements}; SELECT 1 AS ok"));
        let args = [
            Arg::Text(self.server.clone()),
            Arg::Text("bicraft_test".into()),
            Arg::Record(vec![("Query".into(), query)]),
        ];
        let mut source = c.open("MySQL.Database", &args).unwrap();
        if let Err(e) = source.fetch(&RemoteQuery::default(), 1) {
            panic!(
                "{}: {}",
                statements.chars().take(300).collect::<String>(),
                e.message
            );
        }
    }
}

/// G1307: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn mariadb_contents_folds_as_the_rows_imported() {
    let Some(srv) = real() else { return };
    // (a database of its own: the MySQL connector's test makes the same tables in the other)
    srv.run("CREATE DATABASE IF NOT EXISTS bicraft_contents CHARACTER SET utf8mb4");
    folding::check(&folding::Server {
        dialect: folding::Dialect::MariaDb,
        options: srv.options(),
        source: format!("MariaDB.Contents(\"{}\", \"bicraft_contents\")", srv.server),
        table: &|t| format!("Source{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]"),
        name: &|t| format!("`bicraft_contents`.`{t}`"),
        run: &|statement| srv.run(statement),
    });
}

/// G1307: every type at its edges, MariaDB's own among them; a view beside tables; a large text; a
/// million rows.
#[test]
fn mariadb_types_views_and_a_million_rows_are_read() {
    let Some(srv) = real() else { return };
    srv.run(
        "DROP VIEW IF EXISTS bicraft_kinds_view; DROP TABLE IF EXISTS bicraft_kinds; \
         CREATE TABLE bicraft_kinds (id int, ti tinyint, ok boolean, ub bigint unsigned, big bigint, \
          wide decimal(65,0), small decimal(38,38), f float, d double, v varchar(50), padded char(5), \
          tx longtext, day date, at datetime(6), st timestamp(3) NULL, tm time(3), yr year, b1 bit(1), \
          bin varbinary(4), blobs longblob, js json, u uuid, ip inet6, e enum('small','big'), s set('a','b'), \
          geo point) DEFAULT CHARSET utf8mb4; \
         SET time_zone = '+00:00'; \
         INSERT INTO bicraft_kinds VALUES (1, -128, 1, 18446744073709551615, -9223372036854775808, \
          -99999999999999999999999999999999999999999999999999999999999999999, \
          0.00000000000000000000000000000000000001, 1.5, -1.5e300, 'é日本😀 \\'\\\"\\\\', 'ab', \
          REPEAT('é😀', 100000), '1000-01-01', '1850-02-28 23:59:59.999999', '1970-01-01 00:00:01.5', \
          '23:59:59.999', 1901, b'1', x'00ff', x'0102', '{\\\"a\\\": \\\"é\\\"}', \
          '12151fd2-7586-11e9-8f9e-2a86e4085a59', '2001:db8::1', 'big', 'a,b', POINT(1, 2)), \
          (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '', NULL, NULL, NULL, NULL, NULL, NULL, NULL, \
          NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL); \
         CREATE VIEW bicraft_kinds_view AS SELECT id, v FROM bicraft_kinds",
    );
    let t = srv.load(&srv.m("bicraft_kinds", "Table", "T")).unwrap();
    assert_eq!(t.row_count(), 2);
    let mut left = t.left_out().to_vec();
    left.sort();
    assert_eq!(left, ["bin", "blobs", "geo"]);
    let first = |c: &str| t.column(c).unwrap().values[0].clone();
    let text = |s: &str| CellValue::Text(s.into());
    for (c, v) in [
        ("ti", CellValue::Int(-128)),
        ("ok", CellValue::Bool(true)),
        ("ub", CellValue::Real(18_446_744_073_709_551_615.0)),
        ("big", CellValue::Int(i64::MIN)),
        ("wide", CellValue::Real(-1e65)),
        ("small", CellValue::Real(1e-38)),
        ("f", CellValue::Real(1.5)),
        ("d", CellValue::Real(-1.5e300)),
        ("v", text("é日本😀 '\"\\")),
        ("padded", text("ab")),
        ("tx", text(&"é😀".repeat(100_000))),
        ("yr", CellValue::Int(1901)),
        ("b1", CellValue::Bool(true)),
        ("js", text("{\"a\": \"é\"}")),
        ("u", text("12151fd2-7586-11e9-8f9e-2a86e4085a59")),
        ("ip", text("2001:db8::1")),
        ("e", text("big")),
        ("s", text("a,b")),
    ] {
        assert_eq!(first(c), v, "{c}");
    }
    let said = srv
        .load(&srv.m(
            "bicraft_kinds",
            "Table",
            "Table.FromRecords({[day = Date.ToText(T{[id=1]}[day], \"yyyy-MM-dd\"), \
             at = DateTime.ToText(T{[id=1]}[at], \"yyyy-MM-dd HH:mm:ss.fff\"), \
             st = DateTime.ToText(T{[id=1]}[st], \"yyyy-MM-dd HH:mm:ss.fff\"), \
             tm = Time.ToText(T{[id=1]}[tm], \"HH:mm:ss.fff\")]})",
        ))
        .unwrap();
    for (c, v) in [
        ("day", "1000-01-01"),
        ("at", "1850-02-28 23:59:59.999"),
        ("st", "1970-01-01 00:00:01.500"),
        ("tm", "23:59:59.999"),
    ] {
        assert_eq!(said.column(c).unwrap().values, [text(v)], "{c}");
    }
    for c in t.columns().iter().filter(|c| c.name != "id" && c.name != "v") {
        assert_eq!(c.values[1], CellValue::Null, "{}", c.name);
    }
    assert_eq!(t.column("v").unwrap().values[1], text(""));
    let v = srv.load(&srv.m("bicraft_kinds_view", "View", "T")).unwrap();
    assert_eq!(v.row_count(), 2);
    // without a database, the databases first
    let v = srv
        .load(&format!(
            "MariaDB.Contents(\"{}\"){{[Name=\"bicraft_test\",Kind=\"Database\"]}}[Data]\
             {{[Name=\"bicraft_kinds_view\",Kind=\"View\"]}}[Data]",
            srv.server
        ))
        .unwrap();
    assert_eq!(v.row_count(), 2);
    srv.run("DROP VIEW bicraft_kinds_view; DROP TABLE bicraft_kinds");

    srv.run(
        "DROP TABLE IF EXISTS bicraft_million; CREATE TABLE bicraft_million AS SELECT CAST(seq AS signed) AS id, \
         CONCAT('name ', seq % 1000) AS name, CAST(seq % 1000 AS decimal(18,4)) / 8 AS amount, \
         '2020-01-01' + INTERVAL seq MINUTE AS at FROM seq_1_to_1000000",
    );
    let begun = Instant::now();
    let t = srv.load(&srv.m("bicraft_million", "Table", "T")).unwrap();
    println!("MariaDB: a million rows in {:?}", begun.elapsed());
    assert_eq!(t.row_count(), 1_000_000);
    let ids = &t.column("id").unwrap().values;
    let sum: i64 = ids
        .iter()
        .map(|v| match v {
            CellValue::Int(n) => *n,
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(sum, 500_000_500_000);
    srv.run("DROP TABLE bicraft_million");
}

/// G1307: a wrong password, a sign-in method BIcraft has not, a certificate nobody signed, a connection
/// without TLS where the server takes none, and a table that is not there are said.
#[test]
fn mariadb_refusals_are_told() {
    let Some(srv) = real() else { return };
    let m = srv.m("bicraft_not_there", "Table", "T");
    let ask = |user: &str, password: &str, settings: Settings| {
        load_m_with(&m, &srv.options_with(user, password, settings))
            .unwrap_err()
            .to_string()
    };
    let e = ask(&srv.user, &srv.password, srv.settings.clone());
    assert!(e.contains("The key didn't match any rows"), "{e}");
    let wrong = "not-the-Passw0rd";
    let e = ask(&srv.user, wrong, srv.settings.clone());
    println!("a wrong password: {e}");
    assert!(e.contains("Access denied") && !e.contains(wrong), "{e}");
    let e = ask("curve", &srv.password, srv.settings.clone());
    println!("another sign-in method: {e}");
    assert!(e.contains("client_ed25519") && !e.contains(&srv.password), "{e}");
    let unknown = Settings {
        extra_roots: Vec::new(),
        ..srv.settings.clone()
    };
    let e = ask(&srv.user, &srv.password, unknown);
    println!("an unknown authority: {e}");
    assert!(e.to_lowercase().contains("certificate"), "{e}");
    let plain = Settings {
        encrypt: false,
        ..srv.settings.clone()
    };
    let e = ask(&srv.user, &srv.password, plain);
    println!("without TLS: {e}");
    assert!(e.contains("TLS") || e.contains("secure transport"), "{e}");
}
