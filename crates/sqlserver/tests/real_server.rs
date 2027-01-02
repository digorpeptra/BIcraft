//! Checks against a real SQL Server, only when `BICRAFT_SQLSERVER_TEST_SERVER` (`host,port`),
//! `BICRAFT_SQLSERVER_USER` and `BICRAFT_SQLSERVER_PASSWORD` are set (docs/formats/tds.md,
//! *Checked against a real server*). The one table they need is made in `tempdb`, from values
//! written here, and dropped at the end.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::Connectors;
use bicraft_data::m::load_m_with;
use bicraft_data::wire::fake::cancelled_after;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_sqlserver::{Credential, Password, Settings, SqlServerConnector};

#[path = "../../../testsupport/folding.rs"]
mod folding;

struct Real {
    server: String,
    options: SourceOptions,
}

fn real(password: Option<&str>) -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(set)) = (
        var("BICRAFT_SQLSERVER_TEST_SERVER"),
        var(bicraft_sqlserver::USER_ENV),
        var(bicraft_sqlserver::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_SQLSERVER_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    let password = password.map_or(set, str::to_string);
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(SqlServerConnector::new(
        Arc::new(move |_| {
            Ok(Credential::Sql {
                user: user.clone(),
                password: Password::new(&password),
            })
        }),
        Settings::from_env().unwrap(),
    )));
    Some(Real {
        server,
        options: SourceOptions {
            connectors,
            ..SourceOptions::default()
        },
    })
}

impl Real {
    /// The result of `m`, `@S` standing for the server.
    fn load(&self, m: &str) -> Result<TableData, Error> {
        load_m_with(&m.replace("@S", &self.server), &self.options)
    }

    /// The first result set of the batch `sql`, run in `tempdb`.
    fn sql(&self, sql: &str) -> Result<TableData, Error> {
        self.load(&format!(
            "Sql.Database(\"@S\", \"tempdb\", [Query=\"{}\"])",
            sql.replace('"', "\"\"")
        ))
    }
}

fn first(t: &TableData, column: &str) -> CellValue {
    t.column(column).unwrap().values[0].clone()
}

fn text(s: &str) -> CellValue {
    CellValue::Text(s.into())
}

/// Every type at its limits, in a table read through the navigation, with its folded steps.
#[test]
fn types_and_folding() {
    let Some(srv) = real(None) else { return };
    let drop = "DROP TABLE IF EXISTS dbo.bicraft_types;";
    srv.sql(&format!(
        "{drop} CREATE TABLE dbo.bicraft_types (id int PRIMARY KEY, ti tinyint, bi bigint, b bit, f float, \
         d38 decimal(38,10), m money, dt date, dtm datetime, sdt smalldatetime, dt2 datetime2(7), \
         dto datetimeoffset(7), t time(7), vc varchar(50), vcm varchar(max), nv nvarchar(50), nvm nvarchar(max), \
         tx text, x xml, g uniqueidentifier, rv rowversion, h hierarchyid, geo geography, sv sql_variant, \
         u8 varchar(20) COLLATE Latin1_General_100_CI_AS_SC_UTF8, cy varchar(20) COLLATE Cyrillic_General_CI_AS, \
         jp varchar(20) COLLATE Japanese_CI_AS); \
         INSERT dbo.bicraft_types (id,ti,bi,b,f,d38,m,dt,dtm,sdt,dt2,dto,t,vc,vcm,nv,nvm,tx,x,g,h,geo,sv,u8,cy,jp) \
         VALUES (1,255,9223372036854775807,1,-1.5e300,-1234567890123456789012345678.0123456789,\
         -922337203685477.5808,'9999-12-31','9999-12-31T23:59:59.997','2079-06-06 23:59:00',\
         '9999-12-31T23:59:59.9999999','2024-01-01 10:00:00 +05:30','12:00','caf'+CHAR(233),\
         REPLICATE(CAST('x' AS varchar(max)),100000),N'日本😀',REPLICATE(CAST(N'é' AS nvarchar(max)),100000),\
         't'+CHAR(128),N'<a>é</a>','6F9619FF-8B86-D011-B42D-00C04FC964FF',hierarchyid::Parse('/1/2/'),\
         geography::Point(47,-122,4326),N'any',N'日本',N'Привет',N'日本'); \
         INSERT dbo.bicraft_types (id) VALUES (2); SELECT 1 AS made"
    ))
    .unwrap();
    let table =
        "let S = Sql.Database(\"@S\", \"tempdb\"), T = S{[Schema=\"dbo\",Item=\"bicraft_types\"]}[Data]";
    // the columns after the CLR ones read right only if those were read to their end
    let t = srv
        .load(&format!(
            "{table}, L = Table.TransformColumns(T, {{{{\"rv\", Binary.Length}}, {{\"h\", Binary.Length}}, \
             {{\"geo\", Binary.Length}}}}) in L"
        ))
        .unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(first(&t, "bi"), CellValue::Int(i64::MAX));
    assert_eq!(first(&t, "f"), CellValue::Real(-1.5e300));
    assert_eq!(first(&t, "vc"), text("café"));
    assert_eq!(first(&t, "vcm"), text(&"x".repeat(100_000)));
    assert_eq!(first(&t, "nv"), text("日本😀"));
    assert_eq!(first(&t, "nvm"), text(&"é".repeat(100_000)));
    assert_eq!(first(&t, "tx"), text("t€"));
    assert_eq!(first(&t, "x"), text("<a>é</a>"));
    assert_eq!(first(&t, "g"), text("6f9619ff-8b86-d011-b42d-00c04fc964ff"));
    assert_eq!(first(&t, "rv"), CellValue::Int(8));
    assert_eq!(first(&t, "sv"), text("any"));
    for (c, word) in [("u8", "日本"), ("cy", "Привет"), ("jp", "日本")] {
        assert_eq!(first(&t, c), text(word), "{c}");
    }
    assert!(
        t.columns()
            .iter()
            .filter(|c| c.name != "id" && c.name != "rv")
            .all(|c| c.values[1] == CellValue::Null)
    );

    // date and time parameters of a native query keep their values
    let t = srv
        .load(
            "Value.NativeQuery(Sql.Database(\"@S\", \"tempdb\"), \"SELECT \
             CONVERT(varchar(40), @d, 126) AS d, CONVERT(varchar(40), @t, 126) AS t, \
             CONVERT(varchar(40), @dt, 126) AS dt, CONVERT(varchar(40), @z, 126) AS z\", \
             [d = #date(2026,2,1), t = #time(8,5,0.5), dt = #datetime(2026,2,1,23,59,59.997), \
             z = #datetimezone(2026,2,1,10,0,0,-5,-30)])",
        )
        .unwrap();
    assert_eq!(first(&t, "d"), text("2026-02-01"));
    assert_eq!(first(&t, "t"), text("08:05:00.500"));
    assert_eq!(first(&t, "dt"), text("2026-02-01T23:59:59.997"));
    assert_eq!(first(&t, "z"), text("2026-02-01T10:00:00-05:30"));

    // the binary columns are left out of a load, the others are the same
    let whole = srv.load(&format!("{table} in T")).unwrap();
    assert_eq!(whole.left_out(), ["rv", "h", "geo"]);
    assert_eq!(whole.row_count(), 2);
    assert_eq!(first(&whole, "jp"), text("日本"));

    // folded filters keep the row their value came from
    for filter in [
        "[dtm] = #datetime(9999,12,31,23,59,59.997)",
        "[sdt] = #datetime(2079,6,6,23,59,0) and [dt] = #date(9999,12,31)",
        "[dt2] > #datetime(2020,1,1,0,0,0) and [d38] < 0 and [m] < -1 and [b] = true",
        "List.Contains({1,3},[id]) and [ti] = 255",
        "[nv] = \"日本😀\" and [cy] = \"Привет\"",
    ] {
        let t = srv
            .load(&format!(
                "{table}, R = Table.SelectColumns(Table.SelectRows(T, each {filter}), {{\"id\"}}) in R"
            ))
            .unwrap();
        assert_eq!(t.column("id").unwrap().values, [CellValue::Int(1)], "{filter}");
    }
    let t = srv
        .load(&format!(
            "{table}, G = Table.Group(T, {{\"nv\"}}, {{{{\"n\", each Table.RowCount(_), Int64.Type}}}}), \
             J = Table.NestedJoin(G, {{\"n\"}}, Table.FirstN(Table.Sort(T, {{{{\"id\", Order.Ascending}}}}), 1), \
             {{\"id\"}}, \"r\", JoinKind.LeftOuter), E = Table.ExpandTableColumn(J, \"r\", {{\"ti\"}}) in E"
        ))
        .unwrap();
    assert_eq!(
        t.column("ti").unwrap().values,
        [CellValue::Int(255), CellValue::Int(255)]
    );
    srv.sql(&format!("{drop} SELECT 1 AS dropped")).unwrap();
}

/// What a batch answers besides one plain result set.
#[test]
fn batches() {
    let Some(srv) = real(None) else { return };
    // counts and messages before the first set; the later sets are left out
    let t = srv
        .sql("DECLARE @t TABLE(a int); INSERT @t VALUES (1),(2); PRINT 'note'; RAISERROR('note',5,1); SELECT a FROM @t; SELECT 'second' AS b")
        .unwrap();
    assert_eq!(
        t.column("a").unwrap().values,
        [CellValue::Int(1), CellValue::Int(2)]
    );
    assert_eq!(t.columns().len(), 1);
    let t = srv.sql("SELECT 1, 2, 3 AS a, 4 AS a").unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Column1", "Column2", "a", "a_1"]);
    // an error after rows were sent: no partial result
    for (sql, message) in [
        (
            "SELECT 10/(3-n) AS q FROM (VALUES (1),(2),(3)) v(n)",
            "Divide by zero",
        ),
        ("SELECT 1 AS a; RAISERROR('late',16,1)", "late"),
    ] {
        let e = srv.sql(sql).unwrap_err().to_string();
        assert!(e.contains("Microsoft SQL: ") && e.contains(message), "{e}");
    }
    // char values the server cannot convert first (a native query)
    let t = srv
        .sql("SELECT CAST(N'łódź' COLLATE Polish_CI_AS AS varchar(9)) AS pl, CAST(N'Αθήνα' COLLATE SQL_Latin1_General_CP1253_CI_AS AS varchar(9)) AS el")
        .unwrap();
    assert_eq!((first(&t, "pl"), first(&t, "el")), (text("łódź"), text("Αθήνα")));
}

/// A statement past its time is given up, and a refused login names no password.
#[test]
fn time_outs_and_refusals() {
    let Some(srv) = real(None) else { return };
    let e = srv
        .load("Sql.Database(\"@S\", \"tempdb\", [Query=\"WAITFOR DELAY '00:00:30'; SELECT 1 AS a\", CommandTimeout=#duration(0,0,0,1)])")
        .unwrap_err();
    assert!(matches!(e, Error::Connector(_)), "{e}");
    let wrong = "not-the-Passw0rd";
    let srv = real(Some(wrong)).unwrap();
    let e = srv.sql("SELECT 1 AS a").unwrap_err().to_string();
    assert!(e.contains("Microsoft SQL: ") && !e.contains(wrong), "{e}");
}

/// G482: random queries over difficult tables give, folded, what they give over the rows imported.
/// The tables `dbo.bicraft_fold_a`, `_b` and `_c` are made in `tempdb` and dropped.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    let Some(srv) = real(None) else { return };
    folding::check(&folding::Server {
        dialect: folding::Dialect::SqlServer,
        options: srv.options.clone(),
        source: format!("Sql.Database(\"{}\", \"tempdb\")", srv.server),
        table: &|t| format!("Source{{[Schema=\"dbo\",Item=\"{t}\"]}}[Data]"),
        name: &|t| format!("dbo.{t}"),
        run: &|statement| {
            if let Err(e) = srv.sql(&format!("SET NOCOUNT ON; {statement}; SELECT 1 AS ok")) {
                panic!("{statement}: {e}");
            }
        },
    });
}

/// Statements stopped at moments all along them, silent or sending rows: each ends at once, the server runs none of them
/// any more, and the next one is answered.
#[test]
fn a_statement_of_a_real_server_stops_at_any_moment() {
    let Some(srv) = real(None) else { return };
    let running = "SELECT COUNT(*) AS n FROM sys.dm_exec_requests AS r CROSS APPLY sys.dm_exec_sql_text(r.sql_handle) AS t \
                   WHERE t.text LIKE '%bicraft_stop%' AND t.text NOT LIKE '%dm_exec_requests%'";
    let many = "sys.all_columns a CROSS JOIN sys.all_columns b CROSS JOIN sys.all_columns c";
    for sql in [
        format!("SELECT 'bicraft_stop' AS t, COUNT_BIG(*) AS n FROM {many} OPTION (MAXDOP 1)"),
        format!("SELECT 'bicraft_stop' AS t, a.name, b.name AS other FROM {many}"),
    ] {
        for after in (0..16).map(|i| Duration::from_millis(i * i * 2)) {
            let (r, on) = cancelled_after(after, || srv.sql(&sql));
            let e = r.map(|t| t.row_count()).unwrap_err();
            assert!(
                e.to_string().contains("cancelled by the client"),
                "{after:?}: {e}"
            );
            assert!(on < Duration::from_secs(2), "{after:?}: {on:?}");
            assert_eq!(
                first(&srv.sql("SELECT 42 AS n").unwrap(), "n"),
                CellValue::Int(42)
            );
        }
        let begun = Instant::now();
        while first(&srv.sql(running).unwrap(), "n") != CellValue::Int(0) {
            assert!(begun.elapsed() < Duration::from_secs(5), "still running: {sql}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// G1042: text keys under collations of Turkish, whose capital of `i` is `İ`, joined, grouped and looked for at the source:
/// what the rows imported give, `i` and `I` being two texts to M and one to a model.
#[test]
fn keys_of_a_turkish_collation_are_joined_as_their_rows() {
    let Some(srv) = real(None) else { return };
    let mut wrong = Vec::new();
    let mut folded = 0;
    for (kind, collation) in [
        ("varchar(20)", "Turkish_BIN2"),
        ("nvarchar(20)", "Turkish_BIN2"),
        ("varchar(20)", "Turkish_BIN"),
        ("varchar(20)", "Turkish_CI_AS"),
        ("nvarchar(20)", "Azeri_Latin_100_BIN2"),
    ] {
        srv.sql(&format!(
            "SET NOCOUNT ON; DROP TABLE IF EXISTS dbo.bicraft_tr_a, dbo.bicraft_tr_b; \
             CREATE TABLE dbo.bicraft_tr_a (id int PRIMARY KEY, k {kind} COLLATE {collation}); \
             CREATE TABLE dbo.bicraft_tr_b (k {kind} COLLATE {collation}, n int); \
             INSERT INTO dbo.bicraft_tr_a VALUES (1, N'izmir'), (2, N'IZMIR'), (3, N'İzmir'), (4, N'ızmir'), (5, N'bursa'), \
             (6, N'BURSA'), (7, NULL), (8, N'i'), (9, N'I'); \
             INSERT INTO dbo.bicraft_tr_b VALUES (N'izmir', 10), (N'IZMIR', 20), (N'bursa', 30), (N'I', 40), (NULL, 50); \
             SELECT 1 AS ok"
        ))
        .unwrap();
        for stored_text in [false, true] {
            let options = SourceOptions {
                stored_text,
                ..srv.options.clone()
            };
            let upper = |t: &str| {
                format!("Table.AddColumn({t}, \"u\", each Text.Upper(Text.TrimEnd([k], \" \")), type text)")
            };
            let join = |key: &str, a: &str, b: &str| {
                format!(
                    "Table.Sort(Table.SelectColumns(Table.ExpandTableColumn(Table.NestedJoin({a}, {{\"{key}\"}}, \
                     Table.SelectRows({b}, each [{key}] <> null), {{\"{key}\"}}, \"j\", JoinKind.LeftOuter), \"j\", \
                     {{\"n\"}}), {{\"id\", \"n\"}}), {{\"id\", \"n\"}})"
                )
            };
            let steps = [
                join("k", "A", "B"),
                join("u", &upper("A"), &upper("B")),
                "Table.Sort(Table.Group(A, {\"k\"}, {{\"n\", each Table.RowCount(_)}}), {\"n\", \"k\"})"
                    .to_string(),
                "Table.Sort(Table.SelectRows(A, each [k] = \"i\" or [k] = \"IZMIR\"), \"id\")".to_string(),
                "Table.Sort(Table.SelectRows(A, each List.Contains({\"I\", \"izmir\"}, [k])), \"id\")"
                    .to_string(),
            ];
            for step in &steps {
                let of = |buffer: &str| {
                    let m = format!(
                        "let S = Sql.Database(\"@S\", \"tempdb\"), \
                         A = {buffer}(S{{[Schema=\"dbo\",Item=\"bicraft_tr_a\"]}}[Data]), \
                         B = {buffer}(S{{[Schema=\"dbo\",Item=\"bicraft_tr_b\"]}}[Data]) in {step}"
                    );
                    let m = m.replace("@S", &srv.server);
                    let sent = bicraft_data::m::folding::probe(&m, &options).unwrap().native;
                    (load_m_with(&m, &options).map(|t| format!("{t:?}")), sent)
                };
                let ((at_source, sent), (rows, _)) = (of(""), of("Table.Buffer"));
                folded += usize::from(sent.is_some());
                let (at_source, rows) = (at_source.unwrap(), rows.unwrap());
                if at_source != rows {
                    wrong.push(format!(
                        "{kind} {collation}, stored {stored_text}: {step}\n sent {sent:?}\n source {at_source}\n rows   {rows}"
                    ));
                }
            }
        }
    }
    srv.sql("DROP TABLE IF EXISTS dbo.bicraft_tr_a, dbo.bicraft_tr_b; SELECT 1 AS ok")
        .unwrap();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(folded > 0);
}

/// A `datetime` counts 300ths of a second, which are read as milliseconds: a comparison with one of those, sent to the
/// server, keeps the rows that it keeps of the table read whole.
#[test]
fn moments_of_a_datetime_are_compared_as_they_are_read() {
    let Some(mut srv) = real(None) else { return };
    // (as a visual over a live database asks, which alone sends a condition on a moment)
    srv.options.stored_text = true;
    let drop = "DROP TABLE IF EXISTS dbo.bicraft_moments;";
    srv.sql(&format!(
        "{drop} CREATE TABLE dbo.bicraft_moments (id int IDENTITY PRIMARY KEY, old datetime, new datetime2(3)); \
         INSERT dbo.bicraft_moments (old, new) SELECT DATEADD(ms, n, '2024-02-29T12:34:56'), \
         DATEADD(ms, n, CAST('2024-02-29T12:34:56' AS datetime2(3))) \
         FROM (VALUES (0),(3),(4),(5),(7),(8),(10),(13),(17),(20),(997)) AS v(n); SELECT 1 AS made"
    ))
    .unwrap();
    let table =
        "let S = Sql.Database(\"@S\", \"tempdb\"), T = S{[Schema=\"dbo\",Item=\"bicraft_moments\"]}[Data]";
    let mut wrong = Vec::new();
    for column in ["old", "new"] {
        for op in ["=", "<>", "<", "<=", ">", ">="] {
            for ms in ["", ".003", ".004", ".007", ".010", ".017", ".997"] {
                let kept = |t: &str| {
                    let m = format!(
                        "{table}, K = Table.SelectRows({t}, each [{column}] {op} #datetime(2024, 2, 29, 12, 34, 56{ms})) in K"
                    );
                    srv.load(&m).unwrap().row_count()
                };
                let (folded, read) = (kept("T"), kept("Table.Buffer(T)"));
                if folded != read {
                    wrong.push(format!("{column} {op} {ms}: {folded} rows, {read} read whole"));
                }
            }
        }
    }
    srv.sql(&format!("{drop} SELECT 1 AS dropped")).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
