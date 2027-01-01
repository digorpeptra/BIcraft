//! The SQL Server connector end to end against the scripted fake TDS server (src/fake.rs):
//! TLS inside PRELOGIN, LOGIN7, navigation, folding into the SELECT sent, native queries, types,
//! errors as M errors. No real SQL Server is needed; `real_server_opt_in` runs against one only
//! when `BICRAFT_SQLSERVER_TEST_SERVER` is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, Connectors, RemoteQuery};
use bicraft_data::m::folding::{Folding, probe};
use bicraft_data::m::load_m_with;
use bicraft_data::wire::fake::cancelled_after;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_sqlserver::fake::{self, FakeServer, Script, tok};
use bicraft_sqlserver::{Credential, Password, Pool, Settings, SqlServerConnector, sql, tls};

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

const ORDERS_COLUMNS: &str = "SELECT TOP (0) * FROM [dbo].[Orders]";

fn orders_meta(status_type: &[u8]) -> Vec<u8> {
    tok::columns(&[
        ("id", tok::INT),
        ("day", tok::DATE),
        ("qty", tok::INT),
        ("amount", tok::DECIMAL),
        ("status", status_type),
        ("city", tok::NVARCHAR),
    ])
}

fn orders_rows() -> Vec<u8> {
    let mut t = orders_meta(tok::NVARCHAR);
    for (id, day, qty, cents, status, city) in [
        (1, 739_620, 3, 1250, Some("open"), Some("Paris")),
        (2, 739_647, 1, -325, Some("closed"), None),
        (3, 739_615, 5, 10_000, None, Some("Lyon")),
    ] {
        t.extend_from_slice(&tok::row(&[
            &tok::int(Some(id)),
            &tok::date(day),
            &tok::int(Some(qty)),
            &tok::decimal(cents),
            &tok::nvarchar(status),
            &tok::nvarchar(city),
        ]));
    }
    t
}

fn objects() -> Vec<u8> {
    let mut t = tok::columns(&[
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("type", tok::NVARCHAR),
    ]);
    for (s, o, k) in [
        ("dbo", "Orders", "U "),
        ("dbo", "Recent", "V "),
        ("sales", "Targets", "U "),
    ] {
        t.extend_from_slice(&tok::row(&[
            &tok::nvarchar(Some(s)),
            &tok::nvarchar(Some(o)),
            &tok::nvarchar(Some(k)),
        ]));
    }
    t
}

/// The catalog's foreign keys: a two-column key of `dbo.Orders` to `sales.Targets` (in key
/// order) and a key of `dbo.Orders` to itself.
fn foreign_keys() -> Vec<u8> {
    let mut t = tok::columns(&[
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
    ]);
    for (k, c, (rs, ro), rc) in [
        ("FK_Orders_Targets", "city", ("sales", "Targets"), "city"),
        ("FK_Orders_Targets", "day", ("sales", "Targets"), "day"),
        ("FK_Orders_Self", "parent", ("dbo", "Orders"), "id"),
    ] {
        let cells = [k, "dbo", "Orders", c, rs, ro, rc].map(|v| tok::nvarchar(Some(v)));
        let cells: Vec<&[u8]> = cells.iter().map(Vec::as_slice).collect();
        t.extend_from_slice(&tok::row(&cells));
    }
    t
}

/// `varbinary(8)` (`[MS-TDS]` 2.2.5.4.3, `BIGVARBINTYPE`).
const VARBINARY: &[u8] = &[0xA5, 8, 0];

/// The answers of the fake `Sales` database.
fn answer(sql: &str) -> Option<Vec<u8>> {
    let all = "SELECT [id], [day], [qty], [amount], CAST([status] AS nvarchar(50)) AS [status], [city] FROM [dbo].[Orders]";
    Some(match sql {
        s if s == sql::objects(None) => objects(),
        s if s == sql::foreign_keys(None) || s == sql::foreign_keys(Some("Sales")) => foreign_keys(),
        s if s == sql::table_keys(None, "dbo", "Orders") => {
            let mut t = tok::columns(&[("k", tok::NVARCHAR), ("c", tok::NVARCHAR)]);
            for k in [None, Some("1")] {
                t.extend_from_slice(&tok::row(&[&tok::nvarchar(k), &tok::nvarchar(Some("id"))]));
            }
            t
        }
        ORDERS_COLUMNS => orders_meta(tok::VARCHAR),
        s if s == all => orders_rows(),
        "SELECT TOP (0) * FROM [dbo].[Recent]" => tok::columns(&[("id", tok::INT), ("raw", VARBINARY)]),
        "SELECT [id] FROM [dbo].[Recent]" => {
            let mut t = tok::columns(&[("id", tok::INT)]);
            t.extend_from_slice(&tok::row(&[&tok::int(Some(7))]));
            t
        }
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC" =>
        {
            let mut t = tok::columns(&[("id", tok::INT), ("qty", tok::INT)]);
            t.extend_from_slice(&tok::row(&[&tok::int(Some(1)), &tok::int(Some(3))]));
            t
        }
        "SELECT 42 AS n, N'é' AS t" => {
            let mut t = tok::columns(&[("n", tok::INT), ("t", tok::NVARCHAR)]);
            t.extend_from_slice(&tok::row(&[&tok::int(Some(42)), &tok::nvarchar(Some("é"))]));
            t
        }
        "SELECT name FROM sys.databases WHERE HAS_DBACCESS(name) = 1 ORDER BY name" => {
            let mut t = tok::columns(&[("name", tok::NVARCHAR)]);
            for d in ["master", "Sales"] {
                t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some(d))]));
            }
            t
        }
        s if s == sql::objects(Some("Sales")) => objects(),
        "SELECT TOP (0) * FROM [Sales].[dbo].[Orders]" => orders_meta(tok::NVARCHAR),
        "SELECT TOP (1) [id], [day], [qty], [amount], [status], [city] FROM [Sales].[dbo].[Orders]" => {
            let mut t = orders_meta(tok::NVARCHAR);
            t.extend_from_slice(&tok::row(&[
                &tok::int(Some(9)),
                &tok::date(739_620),
                &tok::int(None),
                &tok::decimal(1),
                &tok::nvarchar(None),
                &tok::nvarchar(Some("x")),
            ]));
            t
        }
        "SELECT 1/0" => {
            let mut t = tok::columns(&[("", tok::INT)]);
            t.extend_from_slice(&tok::error(8134, 16, "Divide by zero error encountered."));
            t
        }
        _ => return None,
    })
}

fn server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

fn connector(user: &str, password: &str, trusted: bool) -> Arc<SqlServerConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    let settings = Settings {
        extra_roots: if trusted {
            tls::pem_certificates(fake::CA_PEM).unwrap()
        } else {
            Vec::new()
        },
        ..Settings::default()
    };
    Arc::new(SqlServerConnector::new(
        Arc::new(move |_| {
            Ok(Credential::Sql {
                user: u.clone(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

fn options(c: &Arc<SqlServerConnector>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = Sql.Database(\"{}\", \"Sales\"),\n    dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector(USER, PASSWORD, true)))
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

#[test]
fn desktop_navigation_query_loads_a_table() {
    let srv = server();
    let t = load(&srv, "\nin\n    dbo_Orders").unwrap();
    assert_eq!(t.row_count(), 3);
    assert_eq!(
        col(&t, "id"),
        [CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    // decimal is Decimal.Type, Power BI's "decimal number" (a double)
    assert_eq!(t.column("amount").unwrap().data_type, DataType::Double);
    assert_eq!(
        col(&t, "amount"),
        [
            CellValue::Real(12.5),
            CellValue::Real(-3.25),
            CellValue::Real(100.0)
        ]
    );
    assert_eq!(t.column("day").unwrap().data_type, DataType::DateTime);
    // 2026-01-05 is OLE day 46027
    assert_eq!(col(&t, "day")[0], CellValue::DateTime(46_027.0));
    assert_eq!(
        col(&t, "status"),
        [
            CellValue::Text("open".into()),
            CellValue::Text("closed".into()),
            CellValue::Null
        ]
    );
    let seen = srv.seen();
    assert_eq!(seen.logins, [(USER.to_string(), "Sales".to_string())]);
    // one connection: the listing, the columns (varchar cast to nvarchar), the rows
    assert_eq!(seen.batches.len(), 3);
    assert_eq!(seen.batches[0], sql::objects(None));
    assert_eq!(seen.batches[1], ORDERS_COLUMNS);
    assert!(seen.batches[2].contains("CAST([status] AS nvarchar(50)) AS [status]"));
}

/// A table with a binary column loads without it, said, and the server is not asked for it.
#[test]
fn a_table_with_a_binary_column_loads_the_others() {
    let srv = server();
    let m = format!(
        "Sql.Database(\"{}\", \"Sales\"){{[Schema=\"dbo\",Item=\"Recent\"]}}[Data]",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector(USER, PASSWORD, true))).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(7)]);
    assert_eq!(t.left_out(), ["raw"]);
    assert_eq!(
        srv.seen().batches.last().unwrap(),
        "SELECT [id] FROM [dbo].[Recent]"
    );
}

#[test]
fn common_steps_fold_into_one_select() {
    let srv = server();
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
         Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
         Sorted = Table.Sort(Cols, {{\"id\", Order.Ascending}}),\n    \
         Resorted = Table.Sort(Sorted, {\"qty\", Order.Descending}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    let seen = srv.seen();
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
}

/// The steps over the rows of a query, and those over groups, are one statement in T-SQL's own words; the
/// live test says that they give the same rows (`tests/real_server.rs`).
#[test]
fn steps_over_the_rows_of_a_query_are_one_statement() {
    let srv = server();
    let sent = |steps: &str| {
        let m = format!(
            "let S = Sql.Database(\"{}\", \"Sales\"), T = S{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data], \
             P = Table.SelectColumns(T, {{\"id\", \"qty\"}}) in {steps}",
            srv.server()
        );
        probe(&m, &options(&connector(USER, PASSWORD, true))).unwrap()
    };
    let sorted = "Table.Sort(P, {{\"id\", Order.Ascending}})";
    let by_qty = "Table.Group(P, {\"qty\"}, {{\"n\", each Table.RowCount(_), Int64.Type}})";
    for (steps, want) in [
        (format!("Table.Skip({sorted}, 2)"), vec![" ORDER BY [id] ASC OFFSET 2 ROWS"]),
        (
            format!("Table.Range({sorted}, 2, 3)"),
            vec![" ORDER BY [id] ASC OFFSET 2 ROWS FETCH NEXT 3 ROWS ONLY"],
        ),
        // the last rows, then their order
        (
            format!("Table.LastN({sorted}, 3)"),
            vec!["(SELECT TOP (3) [id], [qty] FROM ", " ORDER BY [id] DESC) AS [bicraft_rows] ORDER BY [id] ASC"],
        ),
        (
            "Table.Distinct(Table.SelectColumns(P, {\"qty\"}))".into(),
            vec!["SELECT [qty] FROM [dbo].[Orders] GROUP BY [qty]"],
        ),
        (
            format!("Table.FirstN(Table.Sort(Table.SelectRows({by_qty}, each [n] > 1), {{{{\"n\", Order.Descending}}}}), 5)"),
            vec![
                "SELECT TOP (5) [qty], [n] FROM (SELECT [qty], COUNT_BIG(*) AS [n] ",
                " AS [bicraft_groups] WHERE [n] > 1 ORDER BY [n] DESC",
            ],
        ),
        // a constant past 32 bits stays a whole number, as its column
        (
            "Table.ReplaceValue(P, null, 2147483648, Replacer.ReplaceValue, {\"qty\"})".into(),
            vec!["CASE WHEN [qty] IS NULL THEN CAST(2147483648 AS bigint) ELSE [qty] END AS [qty]"],
        ),
        // code-page text is Unicode once in the derived table: it is converted once
        (
            "Table.Unpivot(Table.SelectColumns(T, {\"status\", \"id\", \"qty\"}), {\"id\", \"qty\"}, \"a\", \"v\")".into(),
            vec!["SELECT [status], [a], [v] FROM (SELECT [status], ", "CAST([status] AS nvarchar(50)) AS [status]"],
        ),
    ] {
        let p = sent(&steps);
        assert_eq!(p.folding, Folding::Folded, "{steps}: {p:?}");
        let native = p.native.unwrap();
        for w in want {
            assert!(native.contains(w), "{w}\n{native}");
        }
    }
    // several decimals in one column: SQL Server gives them one scale, which rounds
    let p = sent("Table.Unpivot(Table.AddColumn(T, \"b\", each 1), {\"amount\", \"b\"}, \"a\", \"v\")");
    assert_ne!(p.folding, Folding::Folded);
    let p = sent("Table.Unpivot(Table.SelectColumns(T, {\"id\", \"amount\"}), {\"amount\"}, \"a\", \"v\")");
    assert_eq!(p.folding, Folding::Folded);
}

/// Endpoints that take a part of T-SQL are sent one `SELECT` over their tables, as before.
#[test]
fn warehouses_are_sent_no_rows_as_a_table() {
    let c = connector(USER, PASSWORD, true);
    let folds = |host: &str| {
        let s = c
            .open("Sql.Database", &[Arg::Text(host.into()), Arg::Text("d".into())])
            .unwrap();
        (s.folds_rows().is_some(), s.folds_having())
    };
    assert_eq!(folds("srv.database.windows.net"), (true, true));
    for host in [
        "ws.sql.azuresynapse.net",
        "x.datawarehouse.fabric.microsoft.com",
        "abc.x-datamart.pbidedicated.windows.net",
    ] {
        assert_eq!(folds(host), (false, false), "{host}");
    }
}

#[test]
fn steps_that_do_not_fold_run_locally() {
    let srv = server();
    // text equality does not fold (SQL Server's collations and trailing blanks differ from M);
    // the sort after FirstN and the sort on text do not fold either
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(dbo_Orders, each [city] = \"Paris\" or [city] = null),\n    \
         Sorted = Table.Sort(Rows, {\"city\", Order.Descending})\nin\n    Sorted",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    let last = srv.seen().batches.last().cloned().unwrap();
    assert!(!last.contains("WHERE") && !last.contains("ORDER BY"), "{last}");
}

#[test]
fn native_query_and_databases_navigation() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let m = format!(
        "Table.SelectRows(Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 42 AS n, N'é' AS t\"]), each [n] > 0)",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(col(&t, "t"), [CellValue::Text("é".into())]);
    // the native query is sent as written, the filter runs locally
    assert_eq!(srv.seen().batches, ["SELECT 42 AS n, N'é' AS t"]);

    let m = format!(
        "let\n    Source = Sql.Databases(\"{}\"),\n    Sales = Source{{[Name=\"Sales\"]}}[Data],\n    \
         T = Sales{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data],\n    Top = Table.FirstN(T, 1)\nin\n    Top",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(9)]);
    assert_eq!(col(&t, "qty"), [CellValue::Null]);
    let m = format!(
        "Table.SelectColumns(Sql.Databases(\"{}\"), {{\"Name\", \"Kind\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [CellValue::Text("master".into()), CellValue::Text("Sales".into())]
    );
    // the navigation table of a database: Name, Data, Schema, Item, Kind
    let m = format!(
        "Table.RemoveColumns(Sql.Database(\"{}\", \"Sales\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("Orders".into()),
            CellValue::Text("Recent".into()),
            CellValue::Text("sales.Targets".into())
        ]
    );
    assert_eq!(col(&t, "Kind")[1], CellValue::Text("View".into()));
}

/// An ODBC connection string naming Microsoft's SQL Server driver runs through the connector:
/// `Odbc.DataSource` is the database's navigation table (navigated and folded as `Sql.Database`'s),
/// without a database the server's databases, and `Odbc.Query` the statement as written.
#[test]
fn odbc_connection_strings_of_the_sql_server_driver_run_through_the_connector() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let cs = format!(
        "Driver={{ODBC Driver 18 for SQL Server}};Server=tcp:{};Database={{Sales}};Encrypt=yes;APP=x",
        srv.server()
    );
    let m = format!("Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})");
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(col(&t, "Name")[0], CellValue::Text("Orders".into()));
    // the steps fold into the one SELECT `Sql.Database` sends
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\", [HierarchicalNavigation=false]),\n    \
         T = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(T, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"id\", Order.Ascending}}}}),\n    \
         Resorted = Table.Sort(Sorted, {{\"qty\", Order.Descending}}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top"
    );
    load_m_with(&m, &options(&c)).unwrap();
    let odbc = srv.seen().batches.last().cloned().unwrap();
    let native = m.replace(
        &format!("Odbc.DataSource(\"{cs}\", [HierarchicalNavigation=false])"),
        &format!("Sql.Database(\"{}\", \"Sales\")", srv.server()),
    );
    load_m_with(&native, &options(&c)).unwrap();
    assert!(odbc.contains("WHERE"), "{odbc}");
    assert_eq!(&odbc, srv.seen().batches.last().unwrap());
    assert_eq!(
        srv.seen().logins.last().unwrap(),
        &(USER.to_string(), "Sales".to_string())
    );
    let all = format!("Driver={{SQL Server}};Server={}", srv.server());
    let m = format!("Table.SelectColumns(Odbc.DataSource(\"{all}\"), {{\"Name\", \"Kind\"}})");
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "Kind")[0], CellValue::Text("Database".into()));
    let m = format!("Odbc.Query(\"{cs}\", \"SELECT 42 AS n, N'é' AS t\")");
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(srv.seen().batches.last().unwrap(), "SELECT 42 AS n, N'é' AS t");
    // a password in the connection string is refused, never shown; Windows sign-in too
    let e = load_m_with(
        &format!("Odbc.DataSource(\"{cs};UID=sa;PWD={{Hunter2;x}}\")"),
        &options(&c),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e = load_m_with(
        &format!("Odbc.DataSource(\"{cs};Trusted_Connection=yes\")"),
        &options(&c),
    )
    .unwrap_err();
    assert!(e.to_string().contains("Windows"), "{e}");
}

/// An OLE DB connection string naming a SQL Server provider runs through the connector:
/// `OleDb.DataSource` is the database's schemas then their tables (hierarchical navigation, its
/// default), flat with `HierarchicalNavigation=false`, `OleDb.Query` the statement as written,
/// and the provider for ODBC hands its attributes to the ODBC mapping. A password is refused,
/// never shown; without the connector allowed the source is external.
#[test]
fn oledb_connection_strings_of_the_sql_server_providers_run_through_the_connector() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let cs = format!(
        "Provider=MSOLEDBSQL19;Data Source=tcp:{};Initial Catalog='Sales';Use Encryption for Data=Mandatory;\
         Integrated Security=SSPI;Application Name=x",
        srv.server()
    );
    let m = format!("Table.SelectColumns(OleDb.DataSource(\"{cs}\"), {{\"Name\", \"Kind\"}})");
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "Kind")[0], CellValue::Text("Schema".into()));
    let m = format!(
        "let\n    Source = OleDb.DataSource(\"{cs}\"),\n    \
         dbo = Source{{[Name=\"dbo\",Kind=\"Schema\"]}}[Data],\n    \
         Orders = dbo{{[Name=\"Orders\",Kind=\"Table\"]}}[Data]\nin\n    Orders"
    );
    assert_eq!(load_m_with(&m, &options(&c)).unwrap().row_count(), 3);
    let oledb = srv.seen().batches.last().cloned().unwrap();
    let native = m.replace(
        &format!("OleDb.DataSource(\"{cs}\")"),
        &format!(
            "Sql.Database(\"{}\", \"Sales\", [HierarchicalNavigation=true])",
            srv.server()
        ),
    );
    load_m_with(&native, &options(&c)).unwrap();
    assert!(oledb.contains("FROM [dbo].[Orders]"), "{oledb}");
    assert_eq!(&oledb, srv.seen().batches.last().unwrap());
    let flat = format!(
        "OleDb.DataSource(\"{cs}\", [HierarchicalNavigation=false]){{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]"
    );
    assert_eq!(load_m_with(&flat, &options(&c)).unwrap().row_count(), 3);
    let m = format!("OleDb.Query(\"{cs}\", \"SELECT 42 AS n, N'é' AS t\")");
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(srv.seen().batches.last().unwrap(), "SELECT 42 AS n, N'é' AS t");
    // the provider for ODBC: the SQL Server driver's attributes, through the same connector
    let msdasql = format!(
        "Provider=MSDASQL;Driver={{ODBC Driver 18 for SQL Server}};Server={};Database=Sales",
        srv.server()
    );
    let m = format!("OleDb.Query(\"{msdasql}\", \"SELECT 42 AS n, N'é' AS t\")");
    assert_eq!(
        col(&load_m_with(&m, &options(&c)).unwrap(), "n"),
        [CellValue::Int(42)]
    );
    let e = load_m_with(
        &format!("OleDb.DataSource(\"{cs};User ID=sa;Password=\"\"Hunter2;x\"\"\")"),
        &options(&c),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e = load_m_with(&format!("OleDb.DataSource(\"{cs}\")"), &SourceOptions::default()).unwrap_err();
    assert!(
        matches!(e, Error::ExternalSource(_)) && e.to_string().contains("allow_connectors"),
        "{e}"
    );
}

/// `Tables.GetRelationships` over a database's tables: the foreign keys among them, a
/// multi-column key in key order and a key of a table to itself, as `Sql.Database`,
/// `Sql.Databases` and hierarchical navigation name the tables; a key to a table outside the
/// set is left out.
#[test]
fn relationships_are_the_foreign_keys_among_the_navigated_tables() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let relationships = |tables: &str| {
        let m = format!(
            "let\n    R = Tables.GetRelationships({tables}),\n    \
             Joined = Table.TransformColumns(R, {{{{\"FromColumns\", each Text.Combine(_, \",\")}}, \
             {{\"ToColumns\", each Text.Combine(_, \",\")}}}})\nin\n    Joined",
        );
        let t = load_m_with(&m, &options(&c)).unwrap();
        let texts = |name: &str| -> Vec<String> {
            col(&t, name)
                .iter()
                .map(|v| match v {
                    CellValue::Text(s) => s.to_string(),
                    other => format!("{other:?}"),
                })
                .collect()
        };
        (
            texts("FromTable"),
            texts("FromColumns"),
            texts("ToTable"),
            texts("ToColumns"),
        )
    };
    let both = (
        vec!["Orders".to_string(), "Orders".to_string()],
        vec!["city,day".to_string(), "parent".to_string()],
        vec!["sales.Targets".to_string(), "Orders".to_string()],
        vec!["city,day".to_string(), "id".to_string()],
    );
    let server = srv.server();
    assert_eq!(
        relationships(&format!("Sql.Database(\"{server}\", \"Sales\")")),
        both
    );
    assert_eq!(
        relationships(&format!("Sql.Databases(\"{server}\"){{[Name=\"Sales\"]}}[Data]")),
        both
    );
    // the schema `dbo` alone: the key to `sales.Targets` leaves the set
    let one = (
        vec!["Orders".to_string()],
        vec!["parent".to_string()],
        vec!["Orders".to_string()],
        vec!["id".to_string()],
    );
    assert_eq!(
        relationships(&format!(
            "Sql.Database(\"{server}\", \"Sales\", [HierarchicalNavigation=true]){{[Name=\"dbo\"]}}[Data]"
        )),
        one
    );
    let batches = srv.seen().batches;
    assert!(batches.contains(&sql::foreign_keys(None)), "{batches:?}");
    assert!(batches.contains(&sql::foreign_keys(Some("Sales"))), "{batches:?}");
}

/// A server that sends its answer one byte at a time, each well within the read timeout, is
/// stopped by the statement's command timeout instead of holding the query.
#[test]
fn a_slow_drip_answer_stops_at_the_command_timeout() {
    let srv = fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(|q| answer(q.split(" /*").next().unwrap_or(q))),
    ))
    .unwrap();
    let port = bicraft_data::wire::fake::drip_proxy(srv.port, 16 << 10, Duration::from_millis(20)).unwrap();
    let c = SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            command_timeout: Duration::from_secs(1),
            ..Settings::default()
        },
    );
    let padded = format!("SELECT 42 AS n, N'é' AS t /* {} */", "x".repeat(32 << 10));
    let args = [
        Arg::Text(format!("127.0.0.1,{port}")),
        Arg::Text("Sales".into()),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("Sql.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

/// A batch whose command is cancelled is cancelled on its server; one that ends by itself is not.
#[test]
fn a_cancelled_batch_is_cancelled_on_its_server() {
    let srv = fake::start(Script {
        endless: Some("WAITFOR".into()),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let c = SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Settings::default()
        },
    );
    let fetch = |sql: &str| {
        let args = [
            Arg::Text(srv.server()),
            Arg::Text("Sales".into()),
            Arg::Record(vec![("Query".into(), Arg::Text(sql.into()))]),
        ];
        c.open("Sql.Database", &args)?.fetch(&RemoteQuery::default(), 10)
    };
    assert!(fetch("SELECT 42 AS n, N'é' AS t").is_ok());
    let (r, on) = cancelled_after(Duration::from_millis(300), || {
        fetch("WAITFOR DELAY '01:00:00'; SELECT 1 AS n")
    });
    assert!(r.unwrap_err().message.contains("cancelled by the client"));
    assert!(on < Duration::from_secs(2), "{on:?}");
    // (the server's thread hears it a moment later)
    let begun = std::time::Instant::now();
    while srv.seen().attentions == 0 && begun.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(srv.seen().attentions, 1);
}

#[test]
fn server_errors_are_catchable_m_errors() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let m = format!(
        "let r = try Table.RowCount(Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 1/0\"])) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    assert_eq!(
        col(&t, "message"),
        [CellValue::Text(
            "Microsoft SQL: Divide by zero error encountered.".into()
        )]
    );
    let m = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT * FROM nope\"])",
        srv.server()
    );
    match load_m_with(&m, &options(&c)) {
        Err(e) => assert!(
            e.to_string().contains("Microsoft SQL: Invalid object name"),
            "{e}"
        ),
        Ok(_) => panic!("loaded a missing table"),
    }
}

#[test]
fn refused_logins_and_connections() {
    let srv = server();
    let q = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 42 AS n, N'é' AS t\"])",
        srv.server()
    );
    // a wrong password: a credentials error, which `try` does not catch, without the password
    let e = load_m_with(
        &format!("try Table.RowCount({q}) otherwise null"),
        &options(&connector(USER, "wrong", true)),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(
        matches!(e, Error::Connector(_)) && text.contains("Login failed for user 'reader'"),
        "{text}"
    );
    assert!(!text.contains("wrong"));
    // a certificate of an unknown CA
    let e = load_m_with(&q, &options(&connector(USER, PASSWORD, false))).unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    // a server without encryption
    let plain = fake::start(Script {
        encryption: 0x02,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q2 = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 1\"])",
        plain.server()
    );
    let e = load_m_with(&q2, &options(&connector(USER, PASSWORD, true))).unwrap_err();
    assert!(e.to_string().contains("encrypted"), "{e}");
    assert!(plain.seen().logins.is_empty());
    // Windows authentication on a server that takes SQL logins only
    let e = load_m_with(&q, &options(&with(Credential::Windows))).unwrap_err();
    // elsewhere than Windows there is no current Windows user, so it is refused before sign-in
    let expected = if cfg!(windows) {
        "Login failed"
    } else {
        "needs Windows"
    };
    assert!(e.to_string().contains(expected), "{e}");
    // no credentials
    let none = Arc::new(SqlServerConnector::new(
        Arc::new(|_| Err("no credentials for this server".into())),
        Settings::default(),
    ));
    let e = load_m_with(&q, &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    // a closed port
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let q3 = format!("Sql.Database(\"127.0.0.1,{port}\", \"Sales\", [Query=\"SELECT 1\"])");
    assert!(load_m_with(&q3, &options(&connector(USER, PASSWORD, true))).is_err());
}

/// The certificate a SQL Server makes for itself (X.509 version 1) is taken when the user trusts
/// any certificate, and refused otherwise.
#[test]
fn a_self_signed_version_1_certificate_needs_trust() {
    let srv = fake::start(Script {
        self_signed: true,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let e = load(&srv, " in dbo_Orders").unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    assert!(srv.seen().logins.is_empty());
    let trusting = Arc::new(SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            trust_server_certificate: true,
            ..Settings::default()
        },
    ));
    let q = format!("Table.RowCount(Sql.Database(\"{}\", \"Sales\"))", srv.server());
    load_m_with(&format!("#table({{\"n\"}}, {{{{{q}}}}})"), &options(&trusting)).unwrap();
}

/// Against a real SQL Server, only when `BICRAFT_SQLSERVER_TEST_SERVER` (and
/// `BICRAFT_SQLSERVER_USER`, `BICRAFT_SQLSERVER_PASSWORD`, optionally
/// `BICRAFT_SQLSERVER_TEST_DATABASE`, default `master`) are set.
#[test]
fn real_server_opt_in() {
    let Ok(server) = std::env::var("BICRAFT_SQLSERVER_TEST_SERVER") else {
        eprintln!("note: BICRAFT_SQLSERVER_TEST_SERVER is unset; the real SQL Server test is skipped");
        return;
    };
    let (Ok(user), Ok(password)) = (
        std::env::var(bicraft_sqlserver::USER_ENV),
        std::env::var(bicraft_sqlserver::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_SQLSERVER_USER / _PASSWORD are unset; the real SQL Server test is skipped");
        return;
    };
    let db = std::env::var("BICRAFT_SQLSERVER_TEST_DATABASE").unwrap_or_else(|_| "master".into());
    let settings = Settings::from_env().unwrap();
    let c = Arc::new(SqlServerConnector::new(
        Arc::new(move |_| {
            Ok(Credential::Sql {
                user: user.clone(),
                password: Password::new(&password),
            })
        }),
        settings,
    ));
    let m = format!(
        "Sql.Database(\"{server}\", \"{db}\", [Query=\"SELECT CAST(1 AS int) AS i, CAST(2 AS bigint) AS b, \
         CAST(1.5 AS decimal(9,2)) AS d, CAST('é' AS varchar(5)) AS v, N'ü' AS n, CAST('2026-11-18' AS date) AS dt, \
         CAST('2026-11-18T10:20:30.123' AS datetime2(3)) AS dt2, CAST('10:20:30' AS time) AS t, NEWID() AS g\"])"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "i"), [CellValue::Int(1)]);
    assert_eq!(col(&t, "n"), [CellValue::Text("ü".into())]);
    // the navigation table without its tables, which no model column holds
    let m = format!("Table.RemoveColumns(Sql.Database(\"{server}\", \"{db}\"), {{\"Data\"}})");
    load_m_with(&m, &options(&c)).unwrap();
}

/// A connector logging in with `c`, trusting the fake server's CA.
fn with(c: Credential) -> Arc<SqlServerConnector> {
    Arc::new(SqlServerConnector::new(
        Arc::new(move |_| Ok(c.clone())),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Settings::default()
        },
    ))
}

const ANSWER_QUERY: &str = "[Query=\"SELECT 42 AS n, N'é' AS t\"]";

/// The sources of connectors sharing a pool hand their idle connection to the next source of
/// the same server, database and login: one login for several queries, a `SELECT 1` before
/// each reuse. A native query logs in on its own; a connection stopped in the middle of an
/// answer or left after a server error is not reused; another password or another access
/// token never gets it; and a pooled connection the server closed is replaced by a new one.
#[test]
fn sources_sharing_a_pool_sign_in_once() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t.starts_with("eyJ.good"))),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let pool = Pool::default();
    let with_pool = |c: Credential| {
        SqlServerConnector::new(
            Arc::new(move |_| Ok(c.clone())),
            Settings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..Settings::default()
            },
        )
        .with_pool(pool.clone())
    };
    let login = |password: &str| Credential::Sql {
        user: USER.into(),
        password: Password::new(password),
    };
    let token = |t: &str| Credential::AccessToken(Password::new(t));
    let open = |c: &SqlServerConnector, server: &FakeServer, query: Option<&str>| {
        let mut args = vec![Arg::Text(server.server()), Arg::Text("Sales".into())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("Sql.Database", &args).unwrap()
    };
    let q = RemoteQuery {
        table: vec!["Orders".into()],
        ..RemoteQuery::default()
    };
    // a connector per evaluation, as the engine makes them, all on the session's pool
    for _ in 0..3 {
        let c = with_pool(login(PASSWORD));
        assert_eq!(open(&c, &srv, None).fetch(&q, 10).unwrap().rows.len(), 3);
    }
    assert_eq!(srv.seen().logins.len(), 1);
    assert_eq!(srv.seen().pings, 2);
    assert_eq!(pool.idle_count(), 1);

    let c = with_pool(login(PASSWORD));
    let native = open(&c, &srv, Some("SELECT 42 AS n, N'é' AS t"))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    assert_eq!(native.rows.len(), 1);
    assert_eq!(srv.seen().logins.len(), 2);
    assert_eq!(pool.idle_count(), 1);

    // the row cap stops the read in the middle of the answer: that connection is dropped
    let e = open(&c, &srv, None).fetch(&q, 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    assert_eq!(pool.idle_count(), 0);
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(srv.seen().logins.len(), 3);
    assert_eq!(pool.idle_count(), 1);

    // a server error (the view's columns are not there): that connection does not go back
    let view = RemoteQuery {
        table: vec!["Recent".into()],
        ..RemoteQuery::default()
    };
    let e = open(&c, &srv, None).fetch(&view, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert_eq!(pool.idle_count(), 0);
    assert_eq!(srv.seen().logins.len(), 3);

    // another password logs in itself (and is refused); the idle connection stays
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(pool.idle_count(), 1);
    let wrong = with_pool(login("not-the-password"));
    let e = open(&wrong, &srv, None).fetch(&q, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert_eq!(srv.seen().logins.len(), 5);
    assert_eq!(pool.idle_count(), 1);

    // a token's connection is reused while the token is the same, never by another token
    for _ in 0..2 {
        let c = with_pool(token("eyJ.good-1"));
        open(&c, &srv, None).fetch(&q, 10).unwrap();
    }
    assert_eq!(srv.seen().logins.len(), 6);
    let c = with_pool(token("eyJ.good-2"));
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(srv.seen().logins.len(), 7);
    assert_eq!(
        srv.seen().auth,
        ["sql", "sql", "sql", "sql", "refused", "token", "token"]
    );
    assert_eq!(pool.idle_count(), 3);

    // a server that closes a connection after the three batches of a query (the listing, the
    // columns, the rows): the pooled one fails its check (unanswered) and a new connection
    // answers
    let closing = fake::start(Script {
        close_after: Some(3),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let c = with_pool(login(PASSWORD));
    for _ in 0..2 {
        assert_eq!(open(&c, &closing, None).fetch(&q, 10).unwrap().rows.len(), 3);
    }
    assert_eq!(closing.seen().logins.len(), 2);
}

/// Sources of one question, each with a connector of its own, ask the server for a table once between them; another
/// account asks for itself.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
    let told = bicraft_data::told::Told::default();
    let read = |password: &str, told: Option<&bicraft_data::told::Told>, table: &str| {
        let c = Credential::Sql {
            user: USER.into(),
            password: Password::new(password),
        };
        let c = SqlServerConnector::new(
            Arc::new(move |_| Ok(c.clone())),
            Settings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..Settings::default()
            },
        )
        .with_told(told.cloned());
        let args = [Arg::Text(srv.server()), Arg::Text("Sales".into())];
        let mut source = c.open("Sql.Database", &args).unwrap();
        let q = RemoteQuery {
            table: vec![table.into()],
            ..RemoteQuery::default()
        };
        source.fetch(&q, 10).map(|r| r.rows.len())
    };
    let sent = |f: &dyn Fn()| {
        let before = srv.seen().batches.len();
        f();
        srv.seen().batches.len() - before
    };
    let rows = read(PASSWORD, None, "Orders").unwrap();
    let alone = sent(&|| assert_eq!(read(PASSWORD, None, "Orders").unwrap(), rows));
    let first = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "Orders").unwrap(), rows));
    assert_eq!(first, alone);
    let next = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "Orders").unwrap(), rows));
    assert_eq!(next, 1, "the rows alone");
    let e = read("not-the-password", Some(&told), "Orders").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
}

/// A pooled connection whose server stopped answering without closing it (its liveness check
/// never answered) is dropped after the pool's short check bound, not the connection's command
/// timeout, and a new connection answers.
#[test]
fn a_silent_pooled_connection_is_replaced_within_the_check_bound() {
    let srv = fake::start(Script {
        silent_checks: true,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let c = SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            command_timeout: Duration::from_secs(30),
            ..Settings::default()
        },
    )
    .with_pool(Pool::with_check_timeout(Duration::from_millis(200)));
    let args = [Arg::Text(srv.server()), Arg::Text("Sales".into())];
    let q = RemoteQuery {
        table: vec!["Orders".into()],
        ..RemoteQuery::default()
    };
    let fetch = || c.open("Sql.Database", &args).unwrap().fetch(&q, 10).unwrap();
    assert_eq!(fetch().rows.len(), 3);
    let started = Instant::now();
    assert_eq!(fetch().rows.len(), 3);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(srv.seen().pings, 1);
    assert_eq!(srv.seen().logins.len(), 2);
}

#[test]
fn entra_access_token_login_through_fedauth() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == "eyJ.token-for-azure-sql.sig")),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let t = load_m_with(
        &q,
        &options(&with(Credential::AccessToken(Password::new(
            "eyJ.token-for-azure-sql.sig",
        )))),
    )
    .unwrap();
    assert_eq!(t.row_count(), 1);
    let seen = srv.seen();
    assert_eq!(seen.auth, ["token"]);
    // the server's FEDAUTHREQUIRED is echoed; no login name or password travels
    assert_eq!(seen.fedauth_echo, [true]);
    assert_eq!(seen.logins, [(String::new(), "Sales".to_string())]);
    // a refused token: a credentials error that never shows the token
    let e = load_m_with(
        &q,
        &options(&with(Credential::AccessToken(Password::new("expired-token-xyz")))),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(
        matches!(e, Error::Connector(_)) && text.contains("Login failed"),
        "{text}"
    );
    assert!(!text.contains("expired-token-xyz"), "{text}");
    assert_eq!(srv.seen().auth, ["token", "refused"]);
}

#[test]
fn windows_login_with_a_domain_account_over_ntlm() {
    let srv = fake::start(Script {
        windows: Some(fake::WindowsLogin::Account {
            domain: "CONTOSO".into(),
            user: "ada".into(),
        }),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let account = |user: &str| Credential::WindowsAccount {
        domain: Some("CONTOSO".into()),
        user: user.into(),
        password: Password::new("pw-ntlm"),
    };
    let t = load_m_with(&q, &options(&with(account("ada")))).unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().auth, [r"windows CONTOSO\ada"]);
    let e = load_m_with(&q, &options(&with(account("bob")))).unwrap_err();
    assert!(e.to_string().contains("Login failed"), "{e}");
    assert!(!e.to_string().contains("pw-ntlm"));
}

/// The signed-in Windows user, through Windows' own SSPI on both sides (NTLM on this machine).
#[cfg(windows)]
#[test]
fn windows_login_as_the_signed_in_user() {
    let srv = fake::start(Script {
        windows: Some(fake::WindowsLogin::ThisMachine),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let t = load_m_with(&q, &options(&with(Credential::Windows))).unwrap();
    assert_eq!(t.row_count(), 1);
    let auth = srv.seen().auth;
    assert!(
        auth.len() == 1 && auth[0].starts_with("windows ") && auth[0].contains('\\'),
        "{} logins seen",
        auth.len()
    );
}

/// `CommonDataService.Database`, Power Query's Dataverse connector, over the environment's TDS
/// endpoint: a login other than a Microsoft Entra token is refused before anything is sent; with
/// a token, the flat list of tables, a navigated table whose steps fold into one `SELECT`, a
/// native query, and a native query that writes refused before it is sent.
#[test]
fn dataverse_signs_in_with_entra_only_and_reads_its_tables() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == "eyJ.token-for-dataverse.sig")),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let source = format!("CommonDataService.Database(\"{}\")", srv.server());
    let list = format!("Table.RemoveColumns({source}, {{\"Data\"}})");
    // a SQL Server login is refused before any connection
    let sql_login = Credential::Sql {
        user: USER.into(),
        password: Password::new(PASSWORD),
    };
    let e = load_m_with(&list, &options(&with(sql_login))).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    assert!(srv.seen().logins.is_empty() && srv.seen().auth.is_empty());

    let c = with(Credential::AccessToken(Password::new(
        "eyJ.token-for-dataverse.sig",
    )));
    let t = load_m_with(&list, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("Orders".into()),
            CellValue::Text("Recent".into()),
            CellValue::Text("sales.Targets".into())
        ]
    );
    let seen = srv.seen();
    // the token's login, to the environment's default database
    assert_eq!(seen.auth, ["token"]);
    assert_eq!(seen.logins, [(String::new(), String::new())]);

    // Desktop's navigation step, the common steps folded
    let m = format!(
        "let\n    Source = CommonDataService.Database(\"{}\", [CreateNavigationProperties=false]),\n    \
         dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(
        srv.seen().batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );

    // a read runs as written; a write is refused before it is sent
    let native = |q: &str| {
        load_m_with(
            &format!("Value.NativeQuery({source}, \"{q}\", null, [EnableFolding=true])"),
            &options(&c),
        )
    };
    let t = native("SELECT 42 AS n, N'é' AS t").unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    let sent = srv.seen().batches.len();
    let e = native("DELETE FROM [dbo].[Orders]").unwrap_err();
    assert!(e.to_string().contains("read-only"), "{e}");
    assert_eq!(srv.seen().batches.len(), sent);

    // the environment must be named; Learn's one option is taken, others are refused
    for bad in [
        "CommonDataService.Database()".to_string(),
        "CommonDataService.Database(\"https://org.crm.dynamics.com/\")".to_string(),
        format!(
            "CommonDataService.Database(\"{}\", [Query=\"SELECT 1\"])",
            srv.server()
        ),
    ] {
        assert!(load_m_with(&bad, &options(&c)).is_err(), "{bad}");
    }
}

/// `PowerBI.Datamarts(server)`, Power Query's Datamarts connector, over the datamart's TDS
/// endpoint: a login other than a Microsoft Entra token is refused before anything is sent, a
/// refused token never shows in the error; with a token, the endpoint's databases, then the
/// Navigator's tables of each (no database name guessed), one of which loads with its steps
/// folded; the call without a server and a URL as the server are refused before any connection.
#[test]
fn datamarts_sign_in_with_entra_only_and_list_each_databases_tables() {
    const DATAMART_TOKEN: &str = "eyJ.token-for-datamart.sig";
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == DATAMART_TOKEN)),
        ..Script::new(
            USER,
            PASSWORD,
            Arc::new(|s: &str| {
                if s == sql::objects(Some("master")) {
                    Some(objects())
                } else {
                    answer(s)
                }
            }),
        )
    })
    .unwrap();
    let list = format!(
        "Table.SelectColumns(PowerBI.Datamarts(\"{}\"), {{\"Name\", \"Kind\"}})",
        srv.server()
    );
    let sql_login = Credential::Sql {
        user: USER.into(),
        password: Password::new(PASSWORD),
    };
    let e = load_m_with(&list, &options(&with(sql_login))).unwrap_err();
    assert!(
        e.to_string().contains("Microsoft Entra ID") && !e.to_string().contains(PASSWORD),
        "{e}"
    );
    assert!(srv.seen().logins.is_empty() && srv.seen().auth.is_empty());
    let e = load_m_with(&list, &options(&with(token("expired-datamart-token")))).unwrap_err();
    assert!(!e.to_string().contains("expired-datamart-token"), "{e}");
    assert_eq!(srv.seen().auth, ["refused"]);

    let c = with(token(DATAMART_TOKEN));
    let t = load_m_with(&list, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [CellValue::Text("master".into()), CellValue::Text("Sales".into())]
    );
    assert_eq!(col(&t, "Kind")[1], CellValue::Text("Database".into()));

    let (items, truncated) = bicraft_data::m::navigate::datamarts(&srv.server(), &options(&c)).unwrap();
    assert!(!truncated);
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert!(
        names.contains(&"master.Orders") && names.contains(&"Sales.sales.Targets"),
        "{names:?}"
    );
    let orders = items.iter().find(|i| i.name == "Sales.Orders").unwrap();
    assert!(orders.m.contains("PowerBI.Datamarts("), "{}", orders.m);
    let t = load_m_with(&format!("Table.FirstN({}, 1)", orders.m), &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(9)]);
    assert!(srv.seen().auth.iter().skip(1).all(|a| a == "token"));
    assert_eq!(
        srv.seen().batches.last().unwrap(),
        "SELECT TOP (1) [id], [day], [qty], [amount], [status], [city] FROM [Sales].[dbo].[Orders]"
    );

    let logins = srv.seen().logins.len();
    for (bad, want) in [
        ("PowerBI.Datamarts()".to_string(), "TDS endpoint"),
        ("PowerBI.Datamarts(null)".to_string(), "TDS endpoint"),
        (
            format!("PowerBI.Datamarts(\"https://{}/\")", srv.server()),
            "without https://",
        ),
        (
            format!("PowerBI.Datamarts(\"{}\", [Query=\"SELECT 1\"])", srv.server()),
            "at most 1 argument",
        ),
    ] {
        let e = load_m_with(&format!("Table.RowCount({bad})"), &options(&c)).unwrap_err();
        assert!(e.to_string().contains(want), "{bad}: {e}");
    }
    assert_eq!(srv.seen().logins.len(), logins);
}

// ------------------------------------------------------------------------------------------------
// Microsoft Fabric: `Fabric.Warehouse` and `Lakehouse.Contents` over the fake Fabric REST server
// (src/fake_fabric.rs) and the fake TDS server.

const FABRIC_TOKEN: &str = "eyJ.token-for-fabric-api.sig";
const FABRIC_SQL_TOKEN: &str = "eyJ.token-for-fabric-sql.sig";

/// A TDS server taking the Fabric SQL token, and a Fabric REST server listing three workspaces
/// (two per page) whose second holds three warehouses, two lakehouses and two SQL databases;
/// `endpoint` gives the SQL connection string of every item.
fn fabric(
    endpoint: impl Fn(&FakeServer) -> String,
) -> (FakeServer, bicraft_sqlserver::fake_fabric::FakeFabric) {
    use bicraft_sqlserver::fake_fabric::{self, Item};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == FABRIC_SQL_TOKEN)),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let e = endpoint(&srv);
    let mut lake = Item::new("w-2", "Lakehouse", "lh-1", "Sales", &e);
    let mut building = Item::new("w-2", "Lakehouse", "lh-2", "Staging", &e);
    lake.status = "Success".into();
    building.status = "InProgress".into();
    let api = fake_fabric::start(fake_fabric::Script::new(
        FABRIC_TOKEN,
        &[("w-1", "Finance"), ("w-2", "Retail"), ("w-3", "Sandbox")],
        vec![
            Item::new("w-2", "Warehouse", "wh-1", "Archive", &e),
            Item::new("w-2", "Warehouse", "wh-2", "Sales", &e),
            Item::new("w-2", "Warehouse", "wh-3", "Ops", &e),
            lake,
            building,
            Item::new("w-1", "Warehouse", "wh-9", "Budget", &e),
            Item::new("w-2", "SQLDatabase", "sd-1", "Sales", &e),
            Item::new("w-2", "SQLDatabase", "sd-2", "Ops", &e),
        ],
    ))
    .unwrap();
    (srv, api)
}

/// A connector whose REST token is `api` and SQL credential `sql`, against the fake API.
fn fabric_connector(api_url: &str, api: Credential, sql: Credential) -> Arc<SqlServerConnector> {
    Arc::new(SqlServerConnector::new(
        fabric_tokens(api, sql),
        fabric_settings(api_url),
    ))
}

fn fabric_tokens(api: Credential, sql: Credential) -> bicraft_sqlserver::CredentialProvider {
    Arc::new(move |server: &str| {
        Ok(if server == bicraft_sqlserver::fabric::API_HOST {
            api.clone()
        } else {
            sql.clone()
        })
    })
}

fn fabric_settings(api_url: &str) -> Settings {
    Settings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        fabric_api: api_url.to_string(),
        ..Settings::default()
    }
}

fn token(t: &str) -> Credential {
    Credential::AccessToken(Password::new(t))
}

/// Desktop's navigation by ids: the workspaces and warehouses are listed page by page through
/// the continuation tokens, the warehouse's endpoint resolved from its connection string, its
/// database named after it, and the common steps fold into one `SELECT` there.
#[test]
fn fabric_warehouse_lists_across_pages_and_loads_a_folded_table() {
    let (srv, api) = fabric(FakeServer::server);
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let t = load_m_with(
        "Table.RemoveColumns(Fabric.Warehouse(null), {\"Data\"})",
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&t, "workspaceId"),
        ["w-1", "w-2", "w-3"].map(|w| CellValue::Text(w.into()))
    );
    assert_eq!(col(&t, "Kind")[0], CellValue::Text("Workspace".into()));
    assert_eq!(
        api.seen().requests,
        ["/v1/workspaces", "/v1/workspaces?continuationToken=p2"]
    );
    assert!(api.seen().signed.iter().all(|s| *s));

    let m = "let\n    Source = Fabric.Warehouse([]),\n    \
             Navigation = Source{[workspaceId=\"w-2\"]}[Data],\n    \
             Navigation1 = Navigation{[warehouseId=\"wh-2\"]}[Data],\n    \
             dbo_Orders = Navigation1{[Schema=\"dbo\",Item=\"Orders\"]}[Data],\n    \
             Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
             Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
             Sorted = Table.Sort(Cols, {{\"qty\", Order.Descending}, {\"id\", Order.Ascending}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top";
    let t = load_m_with(m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    let requests = api.seen().requests;
    assert!(
        requests.ends_with(&[
            "/v1/workspaces/w-2/warehouses".to_string(),
            "/v1/workspaces/w-2/warehouses?continuationToken=p2".to_string(),
        ]),
        "{requests:?}"
    );
    let seen = srv.seen();
    // the endpoint's own token, to the warehouse's database
    assert_eq!(seen.auth, ["token"]);
    assert_eq!(seen.logins, [(String::new(), "Sales".to_string())]);
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
}

/// `Lakehouse.Contents` reads a lakehouse's SQL analytics endpoint, refuses one still being
/// provisioned, and takes Learn's options (OutputMetadataRefresh only off).
#[test]
fn fabric_lakehouse_reads_its_sql_analytics_endpoint() {
    let (srv, api) = fabric(FakeServer::server);
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let nav = |options: &str, lake: &str| {
        format!(
            "Lakehouse.Contents({options}){{[workspaceId=\"w-2\"]}}[Data]{{[lakehouseId=\"{lake}\"]}}[Data]"
        )
    };
    let items = load_m_with(
        "Table.RemoveColumns(Lakehouse.Contents(){[workspaceId=\"w-2\"]}[Data], {\"Data\"})",
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&items, "lakehouseId"),
        ["lh-1", "lh-2"].map(|w| CellValue::Text(w.into()))
    );
    let m = format!(
        "{}{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]",
        nav("[EnableVorder=true, OutputMetadataRefresh=false]", "lh-1")
    );
    assert_eq!(load_m_with(&m, &options(&c)).unwrap().row_count(), 3);
    assert_eq!(srv.seen().logins, [(String::new(), "Sales".to_string())]);
    let e = load_m_with(
        &format!("{}{{[Name=\"Orders\"]}}[Data]", nav("null", "lh-2")),
        &options(&c),
    )
    .unwrap_err();
    assert!(e.to_string().contains("not ready (InProgress)"), "{e}");
    assert_eq!(srv.seen().logins.len(), 1);
}

/// The REST API and the endpoint take Microsoft Entra tokens only; a missing or refused sign-in
/// is a credentials error that never shows the token; an option bicraft cannot honour is refused
/// before any request; an endpoint outside Fabric's domain never gets a token; endless paging
/// stops at the page bound.
#[test]
fn fabric_sign_in_options_and_bounds() {
    use bicraft_sqlserver::fabric::{self, MAX_PAGES};
    let (srv, api) = fabric(FakeServer::server);
    let list = "Table.RemoveColumns(Fabric.Warehouse(), {\"Data\"})";
    let sql_login = Credential::Sql {
        user: USER.into(),
        password: Password::new(PASSWORD),
    };
    // a SQL login for the API, then no sign-in at all: refused before any request
    let c = fabric_connector(&api.api(), sql_login.clone(), token(FABRIC_SQL_TOKEN));
    let e = load_m_with(list, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    let none = Arc::new(SqlServerConnector::new(
        Arc::new(|_: &str| Err("no sign-in for api.fabric.microsoft.com".into())),
        Settings {
            fabric_api: api.api(),
            ..Settings::default()
        },
    ));
    let e = load_m_with(list, &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no sign-in"), "{e}");
    assert!(api.seen().requests.is_empty());
    // a token the API refuses: its error, not the token
    let c = fabric_connector(&api.api(), token("expired-fabric-token"), token(FABRIC_SQL_TOKEN));
    let text = load_m_with(list, &options(&c)).unwrap_err().to_string();
    assert!(
        text.contains("TokenExpired") && !text.contains("expired-fabric-token"),
        "{text}"
    );
    // a SQL login for the endpoint is refused before the TDS server sees it
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), sql_login);
    let m = "Fabric.Warehouse(){[workspaceId=\"w-2\"]}[Data]{[warehouseId=\"wh-2\"]}[Data]{[Name=\"Orders\"]}[Data]";
    let e = load_m_with(m, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    assert!(srv.seen().logins.is_empty());

    // options: refused with a reason, before any request
    let sent = api.seen().requests.len();
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    for (bad, why) in [
        ("Fabric.Warehouse([Bogus=1])", "Bogus"),
        ("Fabric.Warehouse([EnableVorder=true])", "EnableVorder"),
        ("Lakehouse.Contents([OutputMetadataRefresh=true])", "synchronize"),
        ("Fabric.Warehouse(\"w-2\")", "record"),
        ("Fabric.Warehouse(null, null)", "at most 1"),
    ] {
        let e = load_m_with(&format!("Table.RowCount({bad})"), &options(&c)).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
    assert_eq!(api.seen().requests.len(), sent);

    // an endpoint outside fabric.microsoft.com gets no token
    let (srv, api) = fabric(|_| "db.example.com".to_string());
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let e = load_m_with(m, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("not under fabric.microsoft.com"), "{e}");
    assert!(srv.seen().logins.is_empty());

    // a listing whose pages never end stops at the bound
    let api = bicraft_sqlserver::fake_fabric::start(bicraft_sqlserver::fake_fabric::Script {
        endless: true,
        ..bicraft_sqlserver::fake_fabric::Script::new(FABRIC_TOKEN, &[("w-1", "Finance")], Vec::new())
    })
    .unwrap();
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let e = load_m_with(list, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("pages"), "{e}");
    assert_eq!(api.seen().requests.len(), MAX_PAGES);
    assert!(c.handles(fabric::WAREHOUSE) && c.handles(fabric::LAKEHOUSE));
}

/// `FabricSql.Contents` lists the workspaces, then a workspace's SQL databases (`List SQL
/// Databases`), and reads one at its `serverFqdn` in its `databaseName` (not its display name),
/// the common steps folded into one `SELECT`; a token the API refuses is named by its error only.
#[test]
fn fabric_sql_database_lists_its_items_and_loads_a_folded_table() {
    use bicraft_sqlserver::fabric;
    let (srv, api) = fabric(FakeServer::server);
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let items = load_m_with(
        "Table.RemoveColumns(FabricSql.Contents([]){[workspaceId=\"w-2\"]}[Data], {\"Data\"})",
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&items, "sqlDatabaseId"),
        ["sd-1", "sd-2"].map(|w| CellValue::Text(w.into()))
    );
    assert_eq!(col(&items, "Kind")[0], CellValue::Text("SQLDatabase".into()));
    assert!(
        api.seen()
            .requests
            .ends_with(&["/v1/workspaces/w-2/sqlDatabases".to_string()]),
        "{:?}",
        api.seen().requests
    );
    let m = "let\n    Source = FabricSql.Contents(),\n    \
             Navigation = Source{[workspaceId=\"w-2\"]}[Data],\n    \
             Navigation1 = Navigation{[sqlDatabaseId=\"sd-1\"]}[Data],\n    \
             dbo_Orders = Navigation1{[Schema=\"dbo\",Item=\"Orders\"]}[Data],\n    \
             Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
             Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
             Sorted = Table.Sort(Cols, {{\"qty\", Order.Descending}, {\"id\", Order.Ascending}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top";
    let t = load_m_with(m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    let seen = srv.seen();
    assert_eq!(seen.auth, ["token"]);
    assert_eq!(seen.logins, [(String::new(), "Sales-sd-1".to_string())]);
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
    // source.navigate's listing: the database's tables, each query loading through the connector
    let nav = bicraft_data::m::navigate::fabric_sql("w-2", "sd-1", &options(&c)).unwrap();
    let orders = nav.iter().find(|i| i.m.contains("Item=\"Orders\"")).unwrap();
    assert!(
        orders
            .m
            .contains("FabricSql.Contents(){[workspaceId=\"w-2\"]}[Data]{[sqlDatabaseId=\"sd-1\"]}[Data]"),
        "{}",
        orders.m
    );
    assert_eq!(load_m_with(&orders.m, &options(&c)).unwrap().row_count(), 3);
    // options as the Warehouse entry's; a refused REST token is not shown
    for (bad, why) in [
        ("FabricSql.Contents([EnableVorder=true])", "EnableVorder"),
        ("FabricSql.Contents(null, null)", "at most 1"),
    ] {
        let e = load_m_with(&format!("Table.RowCount({bad})"), &options(&c)).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
    let c = fabric_connector(&api.api(), token("expired-fabric-token"), token(FABRIC_SQL_TOKEN));
    let text = load_m_with("Table.RowCount(FabricSql.Contents())", &options(&c))
        .unwrap_err()
        .to_string();
    assert!(
        text.contains("TokenExpired") && !text.contains("expired-fabric-token"),
        "{text}"
    );
    assert!(c.handles(fabric::FABRIC_SQL) && c.handles(fabric::SQL_ANALYTICS));
}

/// `OneLake.SqlAnalytics(workspace, database, artifactType)` reads the named item's SQL analytics
/// endpoint as `Sql.Database` reads a database (its tables at the top, the steps folded); an
/// unknown workspace id or item is refused by name, an item type or option bicraft does not read
/// before any request, and neither token ever shows in an error.
#[test]
fn onelake_sql_analytics_reads_the_named_items_endpoint() {
    let (srv, api) = fabric(FakeServer::server);
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token(FABRIC_SQL_TOKEN));
    let m = "let\n    Source = OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\", [ConnectionTimeout = 0]),\n    \
             dbo_Orders = Source{[Schema=\"dbo\",Item=\"Orders\"]}[Data],\n    \
             Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
             Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
             Sorted = Table.Sort(Cols, {{\"qty\", Order.Descending}, {\"id\", Order.Ascending}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top";
    assert_eq!(
        col(&load_m_with(m, &options(&c)).unwrap(), "id"),
        [CellValue::Int(1)]
    );
    let seen = srv.seen();
    assert_eq!(seen.logins, [(String::new(), "Sales".to_string())]);
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
    assert!(
        api.seen()
            .requests
            .ends_with(&["/v1/workspaces/w-2/lakehouses".to_string()]),
        "{:?}",
        api.seen().requests
    );
    // a warehouse, its type in any case
    let t = load_m_with(
        "OneLake.SqlAnalytics(\"w-2\", \"Ops\", \"warehouse\"){[Schema=\"dbo\",Item=\"Orders\"]}[Data]",
        &options(&c),
    )
    .unwrap();
    assert_eq!(t.row_count(), 3);
    assert_eq!(
        srv.seen().logins.last().unwrap(),
        &(String::new(), "Ops".to_string())
    );
    let nav =
        bicraft_data::m::navigate::fabric_sql_analytics("w-2", "Sales", "Lakehouse", &options(&c)).unwrap();
    let orders = nav.iter().find(|i| i.m.contains("Item=\"Orders\"")).unwrap();
    assert!(
        orders
            .m
            .contains("OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\")"),
        "{}",
        orders.m
    );
    assert_eq!(load_m_with(&orders.m, &options(&c)).unwrap().row_count(), 3);

    for (call, why) in [
        (
            "OneLake.SqlAnalytics(\"w-9\", \"Sales\", \"Lakehouse\")",
            "no workspace with id `w-9`",
        ),
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Nope\", \"Lakehouse\")",
            "no lakehouse `Nope`",
        ),
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Staging\", \"Lakehouse\")",
            "not ready (InProgress)",
        ),
    ] {
        let e = load_m_with(
            &format!("Table.RowCount({call}{{[Name=\"Orders\"]}}[Data])"),
            &options(&c),
        )
        .unwrap_err();
        assert!(e.to_string().contains(why), "{call}: {e}");
    }
    let sent = api.seen().requests.len();
    for (bad, why) in [
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"MirroredDatabase\")",
            "MirroredDatabase",
        ),
        (
            "OneLake.SqlAnalytics(\"../w-2\", \"Sales\", \"Lakehouse\")",
            "workspace id",
        ),
        ("OneLake.SqlAnalytics(\"w-2\", \"\", \"Lakehouse\")", "1 to 128"),
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Sales\")",
            "item type must be text",
        ),
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\", [Bogus=1])",
            "Bogus",
        ),
        (
            "OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\", [ConnectionTimeout=-5])",
            "ConnectionTimeout",
        ),
    ] {
        let e = load_m_with(&format!("Table.RowCount({bad})"), &options(&c)).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
    assert_eq!(api.seen().requests.len(), sent);
    // refused tokens: the API's error, the endpoint's refusal, never the token itself
    let c = fabric_connector(&api.api(), token("expired-fabric-token"), token(FABRIC_SQL_TOKEN));
    let text = load_m_with(
        "Table.RowCount(OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\"){[Name=\"Orders\"]}[Data])",
        &options(&c),
    )
    .unwrap_err()
    .to_string();
    assert!(
        text.contains("TokenExpired") && !text.contains("expired-fabric-token"),
        "{text}"
    );
    let c = fabric_connector(&api.api(), token(FABRIC_TOKEN), token("wrong-sql-token"));
    let text = load_m_with(
        "Table.RowCount(OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\"){[Name=\"Orders\"]}[Data])",
        &options(&c),
    )
    .unwrap_err()
    .to_string();
    assert!(!text.contains("wrong-sql-token"), "{text}");
}

// ------------------------------------------------------------------------------------------------
// Azure Synapse Analytics workspace: `Synapse.Contents` over the fake Azure Resource Manager
// listings (src/fake_fabric.rs) and the fake TDS server.

const ARM_TOKEN: &str = "eyJ.token-for-azure-resource-manager.sig";
const SYNAPSE_SQL_TOKEN: &str = "eyJ.token-for-synapse-sql.sig";

/// A TDS server taking the Synapse SQL token, and Azure Resource Manager listing two
/// subscriptions whose four workspaces come two per page; `retail` has an online dedicated pool
/// `Sales` and a paused one `Archive`, both endpoints given by `endpoint`.
fn synapse(
    endpoint: impl Fn(&FakeServer) -> String,
    next_host: Option<&str>,
) -> (FakeServer, bicraft_sqlserver::fake_fabric::FakeFabric) {
    use bicraft_sqlserver::fake_fabric::{self, SynapseWorkspace};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == SYNAPSE_SQL_TOKEN)),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let e = endpoint(&srv);
    let ws = |subscription: &str, name: &str, pools: &[(&str, &str)]| SynapseWorkspace {
        subscription: subscription.into(),
        group: "analytics".into(),
        name: name.into(),
        sql: e.clone(),
        serverless: e.clone(),
        pools: pools
            .iter()
            .map(|(n, s)| (n.to_string(), s.to_string()))
            .collect(),
    };
    let api = fake_fabric::start(fake_fabric::Script {
        subscriptions: vec!["sub-a".into(), "sub-b".into()],
        synapse: vec![
            ws("sub-a", "finance", &[]),
            ws("sub-a", "retail", &[("Sales", "Online"), ("Archive", "Paused")]),
            ws("sub-a", "sandbox", &[]),
            ws("sub-b", "lab", &[]),
        ],
        next_host: next_host.map(str::to_string),
        ..fake_fabric::Script::new(ARM_TOKEN, &[], Vec::new())
    })
    .unwrap();
    (srv, api)
}

/// The connector with the Azure Resource Manager token `arm` and the SQL credential `sql`; the
/// names the provider was asked with are kept in `asked`.
fn synapse_connector(
    arm_url: &str,
    arm: Credential,
    sql: Credential,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
) -> Arc<bicraft_sqlserver::synapse::SynapseConnector> {
    Arc::new(bicraft_sqlserver::synapse::SynapseConnector::new(
        Arc::new(move |server: &str| {
            asked.lock().unwrap().push(server.to_string());
            Ok(if server == bicraft_sqlserver::synapse::ARM_HOST {
                arm.clone()
            } else {
                sql.clone()
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            arm_api: arm_url.to_string(),
            ..Settings::default()
        },
    ))
}

fn synapse_options(c: &Arc<bicraft_sqlserver::synapse::SynapseConnector>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// The workspaces of every subscription are listed page after page through `nextLink`, a
/// workspace's pools (the serverless one first) through its resource id, the serverless pool's
/// databases and tables through TDS, and a dedicated pool's table folds into one `SELECT` in the
/// pool's database. The listing token goes to Azure Resource Manager only, the SQL one to the
/// endpoints only.
#[test]
fn synapse_lists_workspaces_across_pages_and_reads_a_pool_over_tds() {
    let (srv, api) = synapse(FakeServer::server, None);
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let c = synapse_connector(
        &api.arm(),
        token(ARM_TOKEN),
        token(SYNAPSE_SQL_TOKEN),
        Arc::clone(&asked),
    );
    let o = synapse_options(&c);
    let t = load_m_with("Table.RemoveColumns(Synapse.Contents(), {\"Data\"})", &o).unwrap();
    assert_eq!(
        col(&t, "Name"),
        ["finance", "retail", "sandbox", "lab"].map(|w| CellValue::Text(w.into()))
    );
    assert_eq!(col(&t, "Kind")[0], CellValue::Text("Workspace".into()));
    let requests = api.seen().requests;
    assert_eq!(
        requests,
        [
            "/subscriptions?api-version=2022-12-01",
            "/subscriptions/sub-a/providers/Microsoft.Synapse/workspaces?api-version=2021-06-01",
            "/subscriptions/sub-a/providers/Microsoft.Synapse/workspaces?api-version=2021-06-01&$skipToken=p2",
            "/subscriptions/sub-b/providers/Microsoft.Synapse/workspaces?api-version=2021-06-01",
        ]
    );
    assert!(api.seen().signed.iter().all(|s| *s));

    let pools = load_m_with(
        "Table.RemoveColumns(Synapse.Contents(){[Name=\"retail\"]}[Data], {\"Data\"})",
        &o,
    )
    .unwrap();
    assert_eq!(
        col(&pools, "Name"),
        ["Built-in", "Sales", "Archive"].map(|w| CellValue::Text(w.into()))
    );
    assert_eq!(col(&pools, "Status")[2], CellValue::Text("Paused".into()));
    assert!(
        api.seen().requests.last().unwrap().starts_with(
            "/subscriptions/sub-a/resourceGroups/analytics/providers/Microsoft.Synapse/workspaces/retail/sqlPools?"
        ),
        "{:?}",
        api.seen().requests
    );

    // the serverless pool: its databases, then a database's tables, through TDS
    let builtin = "Synapse.Contents(){[Name=\"retail\"]}[Data]{[Name=\"Built-in\"]}[Data]";
    let dbs = load_m_with(&format!("Table.RemoveColumns({builtin}, {{\"Data\"}})"), &o).unwrap();
    assert_eq!(
        col(&dbs, "Name"),
        ["master", "Sales"].map(|d| CellValue::Text(d.into()))
    );
    let top = load_m_with(
        &format!(
            "Table.FirstN({builtin}{{[Name=\"Sales\"]}}[Data]{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data], 1)"
        ),
        &o,
    )
    .unwrap();
    assert_eq!(col(&top, "id"), [CellValue::Int(9)]);

    // a dedicated pool: its one database, logged in to by name, the steps folded
    let m = "let\n    Source = Synapse.Contents(),\n    \
             retail = Source{[Name=\"retail\"]}[Data],\n    \
             Sales = retail{[Name=\"Sales\"]}[Data],\n    \
             Sales1 = Sales{[Name=\"Sales\"]}[Data],\n    \
             dbo_Orders = Sales1{[Schema=\"dbo\",Item=\"Orders\"]}[Data],\n    \
             Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
             Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
             Sorted = Table.Sort(Cols, {{\"qty\", Order.Descending}, {\"id\", Order.Ascending}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top";
    let t = load_m_with(m, &o).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    let seen = srv.seen();
    assert!(seen.auth.iter().all(|a| a == "token"), "{:?}", seen.auth);
    assert_eq!(seen.logins.last().unwrap(), &(String::new(), "Sales".to_string()));
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
    // each token was asked for its own audience: Azure Resource Manager, then the SQL endpoint
    let endpoint = srv.server();
    let asked = asked.lock().unwrap().clone();
    assert!(
        asked
            .iter()
            .all(|a| a == bicraft_sqlserver::synapse::ARM_HOST || *a == endpoint),
        "{asked:?}"
    );
    assert!(asked.contains(&endpoint) && asked.contains(&bicraft_sqlserver::synapse::ARM_HOST.to_string()));
}

/// The Navigator's queries of a pool's database (source.navigate): one per table, each
/// `Synapse.Contents(){[Name=…]}[Data]…{[Schema,Item]}[Data]`, loading through the connector.
#[test]
fn synapse_navigator_writes_the_m_of_each_table() {
    let (_srv, api) = synapse(FakeServer::server, None);
    let c = synapse_connector(
        &api.arm(),
        token(ARM_TOKEN),
        token(SYNAPSE_SQL_TOKEN),
        Arc::default(),
    );
    let nav = bicraft_data::m::navigate::synapse("retail", "Sales", "Sales", &synapse_options(&c)).unwrap();
    let orders = nav.iter().find(|i| i.m.contains("Item=\"Orders\"")).unwrap();
    assert_eq!(orders.name, "Orders");
    assert!(
        orders.m.contains(
            "Synapse.Contents(){[Name=\"retail\"]}[Data]{[Name=\"Sales\"]}[Data]{[Name=\"Sales\"]}[Data]"
        ),
        "{}",
        orders.m
    );
    assert_eq!(
        load_m_with(&orders.m, &synapse_options(&c)).unwrap().row_count(),
        3
    );
}

/// A paused dedicated pool is named with its status and never reached; a next page's link
/// elsewhere, an endpoint outside sql.azuresynapse.net, a SQL login and a refused token never
/// carry a credential anywhere; an option Learn does not document is refused before any request.
#[test]
fn synapse_refuses_paused_pools_foreign_links_and_endpoints() {
    let (srv, api) = synapse(FakeServer::server, None);
    let sql_login = Credential::Sql {
        user: USER.into(),
        password: Password::new(PASSWORD),
    };
    let c = synapse_connector(
        &api.arm(),
        token(ARM_TOKEN),
        token(SYNAPSE_SQL_TOKEN),
        Arc::default(),
    );
    let archive = "Synapse.Contents(){[Name=\"retail\"]}[Data]{[Name=\"Archive\"]}[Data]";
    for m in [
        format!("Table.RowCount({archive})"),
        format!("{archive}{{[Name=\"Archive\"]}}[Data]{{[Name=\"Orders\"]}}[Data]"),
    ] {
        let e = load_m_with(&m, &synapse_options(&c)).unwrap_err();
        assert!(
            e.to_string()
                .contains("`Archive` of workspace `retail` is Paused"),
            "{e}"
        );
    }
    assert!(srv.seen().logins.is_empty());

    // a SQL login for the endpoint never reaches it
    let c = synapse_connector(&api.arm(), token(ARM_TOKEN), sql_login.clone(), Arc::default());
    let builtin = "Table.RowCount(Synapse.Contents(){[Name=\"retail\"]}[Data]{[Name=\"Built-in\"]}[Data])";
    let e = load_m_with(builtin, &synapse_options(&c)).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    assert!(srv.seen().logins.is_empty());

    // a refused listing token: Azure Resource Manager's error, not the token
    let c = synapse_connector(
        &api.arm(),
        token("expired-arm-token"),
        token(SYNAPSE_SQL_TOKEN),
        Arc::default(),
    );
    let text = load_m_with("Table.RowCount(Synapse.Contents())", &synapse_options(&c))
        .unwrap_err()
        .to_string();
    assert!(
        text.contains("InvalidAuthenticationToken") && !text.contains("expired-arm-token"),
        "{text}"
    );
    // a SQL login for the listings is refused before any request
    let sent = api.seen().requests.len();
    let c = synapse_connector(&api.arm(), sql_login, token(SYNAPSE_SQL_TOKEN), Arc::default());
    let e = load_m_with("Table.RowCount(Synapse.Contents())", &synapse_options(&c)).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    for (bad, why) in [
        (
            "Synapse.Contents([HierarchicalNavigation=true])",
            "HierarchicalNavigation",
        ),
        ("Synapse.Contents(\"retail\")", "record"),
        ("Synapse.Contents(null, null)", "at most 1"),
    ] {
        let e = load_m_with(&format!("Table.RowCount({bad})"), &synapse_options(&c)).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
    assert_eq!(api.seen().requests.len(), sent);

    // a next page's link to another host is not followed
    let (_srv, api) = synapse(FakeServer::server, Some("192.0.2.1:9"));
    let c = synapse_connector(
        &api.arm(),
        token(ARM_TOKEN),
        token(SYNAPSE_SQL_TOKEN),
        Arc::default(),
    );
    let e = load_m_with("Table.RowCount(Synapse.Contents())", &synapse_options(&c)).unwrap_err();
    assert!(e.to_string().contains("sends no token there"), "{e}");
    assert_eq!(api.seen().requests.len(), 2);

    // an endpoint outside sql.azuresynapse.net gets no token
    let (srv, api) = synapse(|_| "retail.sql.azuresynapse.net.example.com".to_string(), None);
    let c = synapse_connector(
        &api.arm(),
        token(ARM_TOKEN),
        token(SYNAPSE_SQL_TOKEN),
        Arc::default(),
    );
    let e = load_m_with(builtin, &synapse_options(&c)).unwrap_err();
    assert!(e.to_string().contains("not under sql.azuresynapse.net"), "{e}");
    assert!(srv.seen().logins.is_empty());
}

/// An answer of many rows is handed over as it comes, each row once and in order; the cap, an error the server says after
/// them and a receiver that refuses them end it, never with half a table.
#[test]
fn many_rows_are_handed_over_as_they_come() {
    use bicraft_data::connect::{CHUNK_ROWS, ColumnChunks, ConnectError, Handed};
    const N: usize = CHUNK_ROWS * 3 + 9;
    let many = |sql: &str| {
        let fails = match sql {
            "SELECT many" => false,
            "SELECT late" => true,
            other => return answer(other),
        };
        let mut t = tok::columns(&[("n", tok::INT), ("name", tok::NVARCHAR), ("amount", tok::DECIMAL)]);
        for i in 0..N as i32 {
            let name = (i % 7 != 0).then(|| format!("é{}", i % 1000));
            t.extend_from_slice(&tok::row(&[
                &tok::int(Some(i)),
                &tok::nvarchar(name.as_deref()),
                &tok::decimal(i64::from(i) * 3),
            ]));
        }
        if fails {
            t.extend_from_slice(&tok::error(8134, 16, "Divide by zero error encountered."));
        }
        Some(t)
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(many))).unwrap();
    let c = connector(USER, PASSWORD, true);
    let m = |q: &str| format!("Sql.Database(\"{}\", \"Sales\", [Query=\"{q}\"])", srv.server());
    let whole = load_m_with(&m("SELECT many"), &options(&c)).unwrap();
    assert!(col(&whole, "n") == (0..N as i64).map(CellValue::Int).collect::<Vec<_>>());
    let names = col(&whole, "name").iter().enumerate();
    for (i, name) in names {
        let want = (i % 7 != 0).then(|| CellValue::Text(format!("é{}", i % 1000)));
        assert_eq!(*name, want.unwrap_or(CellValue::Null), "row {i}");
    }
    let said = load_m_with(&m("SELECT late"), &options(&c))
        .unwrap_err()
        .to_string();
    assert!(said.contains("Divide by zero"), "{said}");
    let open = |q: &str| {
        let query = Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]);
        let args = [Arg::Text(srv.server()), Arg::Text("Sales".into()), query];
        c.open("Sql.Database", &args).unwrap()
    };
    let all = RemoteQuery::default();
    let mut s = open("SELECT many");
    let (mut seen, mut chunks) = (0usize, 0usize);
    let mut take = |h: Handed| {
        if let Handed::Columns(c) = h {
            seen += c.row_count();
            chunks += 1;
        }
        match seen > CHUNK_ROWS * 2 {
            true => Err(ConnectError::new(ConnectErrorKind::Network, "no")),
            false => Ok(()),
        }
    };
    let refused = s
        .fetch_columns(&all, N, &mut ColumnChunks::new(1 << 20, &mut take))
        .unwrap_err();
    assert_eq!(refused.message, "no");
    assert!(
        seen < N && chunks > 1,
        "{seen} rows in {chunks} chunks: not all of them first"
    );
    let mut ignore = |_: Handed| Ok(());
    let cap = s
        .fetch_columns(&all, N - 1, &mut ColumnChunks::new(1 << 20, &mut ignore))
        .unwrap_err();
    assert_eq!(cap.kind, ConnectErrorKind::Limit);
    assert_eq!(
        s.fetch(&all, N).unwrap().rows.len(),
        N,
        "it is asked again on another connection"
    );
}

/// A value BIcraft refuses in the middle of an answer leaves the rest of it on the connection: the next question
/// is not answered by it.
#[test]
fn a_value_refused_mid_answer_leaves_no_rest_for_the_next_batch() {
    use std::sync::atomic::{AtomicBool, Ordering};
    // varchar(50) of a language whose code page is not known here
    const BOSNIAN: &[u8] = &[0xA7, 50, 0, 0x1A, 0x14, 0xD0, 0x00, 0x00];
    let first = AtomicBool::new(true);
    let script = move |_: &str| {
        if first.swap(false, Ordering::SeqCst) {
            let mut t = tok::columns(&[("c", BOSNIAN)]);
            for _ in 0..3000 {
                t.extend_from_slice(&tok::row(&[&[2, 0, 0xE6, 0xE6]]));
            }
            return Some(t);
        }
        let mut t = tok::columns(&[("n", tok::INT)]);
        t.extend_from_slice(&tok::row(&[&tok::int(Some(7))]));
        Some(t)
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(script))).unwrap();
    let c = connector(USER, PASSWORD, true);
    let query = Arg::Record(vec![("Query".into(), Arg::Text("SELECT c".into()))]);
    let args = [Arg::Text(srv.server()), Arg::Text("Sales".into()), query];
    let mut s = c.open("Sql.Database", &args).unwrap();
    let all = RemoteQuery::default();
    assert!(s.fetch(&all, 10_000).is_err());
    assert_eq!(s.fetch(&all, 10_000).unwrap().rows.len(), 1);
}

/// A server without a table: a key matches no row, rather than a column being missing.
#[test]
fn a_server_without_tables_has_no_row_for_a_key() {
    let none = |q: &str| match q {
        q if q == sql::objects(None) => Some(tok::columns(
            &["name", "name", "type"].map(|n| (n, tok::NVARCHAR)),
        )),
        q => answer(q),
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(none))).unwrap();
    let e = load(&srv, "\nin\n    dbo_Orders").unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// The same of the SQL endpoints of Fabric and Synapse, whose workspaces and items a web service lists.
#[test]
fn sources_of_a_question_ask_an_endpoint_for_a_table_once() {
    let asked = |srv: &FakeServer, api: &bicraft_sqlserver::fake_fabric::FakeFabric| {
        srv.seen().batches.len() + api.seen().requests.len()
    };
    let (srv, api) = fabric(FakeServer::server);
    told::a_question_describes_a_table_once(
        &|told, right| {
            let sql = token(if right {
                FABRIC_SQL_TOKEN
            } else {
                "eyJ.another.sig"
            });
            let settings = fabric_settings(&api.api());
            let c = SqlServerConnector::new(fabric_tokens(token(FABRIC_TOKEN), sql), settings);
            c.with_told(told).open("Fabric.Warehouse", &[]).unwrap()
        },
        &["Retail", "Sales", "Orders"],
        &|| asked(&srv, &api),
    );
    let (srv, api) = synapse(FakeServer::server, None);
    told::a_question_describes_a_table_once(
        &|told, right| {
            let sql = token(if right {
                SYNAPSE_SQL_TOKEN
            } else {
                "eyJ.another.sig"
            });
            let arm = token(ARM_TOKEN);
            let tokens = Arc::new(move |server: &str| {
                let listing = server == bicraft_sqlserver::synapse::ARM_HOST;
                Ok(if listing { arm.clone() } else { sql.clone() })
            });
            let settings = Settings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                arm_api: api.arm(),
                ..Settings::default()
            };
            let c = bicraft_sqlserver::synapse::SynapseConnector::new(tokens, settings);
            c.with_told(told).open("Synapse.Contents", &[]).unwrap()
        },
        &["retail", "Sales", "Sales", "Orders"],
        &|| asked(&srv, &api),
    );
}
