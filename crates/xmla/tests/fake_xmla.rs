//! The Analysis Services connector against the scripted fake XML for Analysis endpoint: the
//! credential sent, the database listing (`Discover`), a DAX statement's typed rowset
//! (`Execute`), the request's properties, a SOAP fault and an exception as data-source errors, a
//! refused credential, and the bounds that stop an answer too large, never ending or silent;
//! a database's cubes against the fake's synthetic cube: the navigation, the MDX query of a view,
//! its columns, rows and measure types, a filter folded and applied again; the same cube behind an
//! AtScale XMLA endpoint (`AtScale.Cubes`): its catalogs and cubes read by `$system` SELECTs, a
//! view's MDX query, the sign-in sent over HTTPS only and never shown.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_xmla::fake::{self, FakeServer, Reply, Request, Script};
use bicraft_xmla::{Credential, Secret, Settings, XmlaConnector};

const USER: &str = "analyst";
const PASSWORD: &str = "fake-xmla-password";
const DAX: &str = "EVALUATE SUMMARIZECOLUMNS('Sales'[Region], \"Total\", [Total])";

fn answer(r: &Request) -> Reply {
    if r.method == "Discover" && r.request_type == "DBSCHEMA_CATALOGS" {
        return Reply::rowset(
            &[("CATALOG_NAME", "xsd:string"), ("DESCRIPTION", "xsd:string")],
            &[vec!["Sales", ""], vec!["Finance & Risk", "x"]],
        );
    }
    if r.method != "Execute" || r.property("Format") != "Tabular" || r.property("Catalog") != "Sales" {
        return Reply::Fault {
            code: 1,
            text: format!("the fake cannot answer {r:?}"),
        };
    }
    match r.statement.as_str() {
        DAX => Reply::Rowset {
            columns: vec![
                ("Sales[Region]".into(), Some("xsd:string".into())),
                ("[Total]".into(), Some("xsd:double".into())),
                ("[Count]".into(), Some("xsd:long".into())),
                ("[Amount]".into(), Some("xsd:decimal".into())),
                ("Sales[At]".into(), Some("xsd:dateTime".into())),
                ("Sales[Ok]".into(), Some("xsd:boolean".into())),
            ],
            rows: vec![
                vec![
                    Some("Nord <&> Est".into()),
                    Some("1.5E3".into()),
                    Some("9007199254740993".into()),
                    Some("12.3400".into()),
                    Some("2026-01-05T10:20:30.125".into()),
                    Some("true".into()),
                ],
                vec![None, Some("-INF".into()), None, None, None, Some("false".into())],
            ],
        },
        "EVALUATE bad" => Reply::Fault {
            code: 3_238_658_052,
            text: "Query (1, 10) The syntax for 'bad' is incorrect.".into(),
        },
        "EVALUATE gone" => Reply::Exception {
            text: "The 'gone' table was not found.".into(),
        },
        "EVALUATE endless" => Reply::Endless {
            columns: vec![("[x]".into(), Some("xsd:long".into()))],
            row: vec![Some("1".into())],
        },
        "EVALUATE stall" => Reply::Stall,
        "EVALUATE html" => Reply::Raw {
            status: 500,
            body: "<html>Internal Server Error</html>".into(),
        },
        _ => Reply::Fault {
            code: 2,
            text: "unknown statement".into(),
        },
    }
}

fn server() -> FakeServer {
    fake::start(Script::basic(USER, PASSWORD, Arc::new(answer))).unwrap()
}

fn connector(credential: Credential, settings: Settings) -> XmlaConnector {
    XmlaConnector::new(
        Arc::new(move |_: &str| Ok(credential.clone())),
        Settings {
            encrypt: false,
            ..settings
        },
    )
}

fn basic() -> Credential {
    Credential::basic(USER, PASSWORD).unwrap()
}

fn query_source(c: &XmlaConnector, url: &str, statement: &str, timeout_ms: Option<i64>) -> Box<dyn Source> {
    let mut opts = vec![("Query".to_string(), Arg::Text(statement.into()))];
    if let Some(ms) = timeout_ms {
        opts.push(("CommandTimeout".into(), Arg::Duration(ms)));
    }
    c.open(
        "AnalysisServices.Database",
        &[
            Arg::Text(url.into()),
            Arg::Text("Sales".into()),
            Arg::Record(opts),
        ],
    )
    .unwrap()
}

fn whole() -> RemoteQuery {
    RemoteQuery::default()
}

#[test]
fn databases_are_listed_with_basic_sign_in() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let mut src = c
        .open("AnalysisServices.Databases", &[Arg::Text(srv.url())])
        .unwrap();
    assert!(srv.seen().is_empty(), "open reaches no server");
    let names: Vec<String> = src.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Sales", "Finance & Risk"]);
    let seen = srv.seen();
    let [s] = seen.as_slice() else { panic!("{seen:?}") };
    assert!(s.authorized && s.path == "/olap/msmdpump.dll", "{s:?}");
    assert_eq!(
        s.request.soap_action,
        "\"urn:schemas-microsoft-com:xml-analysis:Discover\""
    );
    // clear text XML both ways ([MS-SSAS] 2.1.2)
    assert_eq!(s.request.negotiation, "0,0,0,0,0");
    // a database's cubes are asked for (this endpoint does not answer them)
    let e = src.list(&["Sales".to_string()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    let seen = srv.seen();
    let last = &seen.last().unwrap().request;
    assert_eq!(
        (last.request_type.as_str(), last.restriction("CATALOG_NAME")),
        ("MDSCHEMA_CUBES", "Sales")
    );
}

#[test]
fn a_dax_statement_gives_a_typed_rowset() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let mut src = query_source(&c, &srv.url(), DAX, Some(90_000));
    assert!(src.root_is_table());
    let cols = src.columns(&[]).unwrap();
    let types: Vec<(&str, RemoteType)> = cols.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        types,
        [
            ("Sales[Region]", RemoteType::Text),
            ("[Total]", RemoteType::Double),
            ("[Count]", RemoteType::Int64),
            ("[Amount]", RemoteType::Decimal),
            ("Sales[At]", RemoteType::DateTime),
            ("Sales[Ok]", RemoteType::Logical),
        ]
    );
    let rows = src.fetch(&whole(), 100).unwrap();
    assert_eq!(rows.columns, cols);
    assert_eq!(
        rows.rows[0],
        [
            RemoteValue::Text("Nord <&> Est".into()),
            RemoteValue::Double(1500.0),
            RemoteValue::Int(9_007_199_254_740_993),
            RemoteValue::Decimal("12.3400".into()),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_125
            },
            RemoteValue::Logical(true),
        ]
    );
    assert_eq!(rows.rows[1][0], RemoteValue::Null);
    assert_eq!(rows.rows[1][1], RemoteValue::Double(f64::NEG_INFINITY));
    let seen = srv.seen();
    // the columns asked once (schema only), then the rows
    let contents: Vec<&str> = seen.iter().map(|s| s.request.property("Content")).collect();
    assert_eq!(contents, ["Schema", "SchemaData"]);
    assert!(
        seen.iter()
            .all(|s| s.request.statement == DAX && s.request.property("Timeout") == "90")
    );
    assert_eq!(src.native(&whole()).unwrap().as_deref(), Some(DAX));
    assert!(
        src.fetch(&whole(), 1)
            .is_err_and(|e| e.kind == ConnectErrorKind::Limit)
    );
}

#[test]
fn faults_and_exceptions_are_data_source_errors() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let e = query_source(&c, &srv.url(), "EVALUATE bad", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("The syntax for 'bad' is incorrect"), "{e:?}");
    let e = query_source(&c, &srv.url(), "EVALUATE gone", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("'gone' table was not found"), "{e:?}");
    // an error page that is not a SOAP fault is the network's
    let e = query_source(&c, &srv.url(), "EVALUATE html", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
}

#[test]
fn a_refused_or_missing_credential_is_a_credentials_error() {
    let srv = server();
    for credential in [
        Credential::basic(USER, "wrong").unwrap(),
        Credential::Anonymous,
        Credential::Token(Secret::token("not-a-token").unwrap()),
    ] {
        let c = connector(credential, Settings::default());
        let e = query_source(&c, &srv.url(), DAX, None)
            .fetch(&whole(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(
            !e.message.contains("wrong") && !e.message.contains("not-a-token"),
            "{e:?}"
        );
    }
    assert!(srv.seen().iter().all(|s| !s.authorized));
    // none at all: no request is sent
    let none = XmlaConnector::new(
        Arc::new(|_: &str| Err("no credentials".into())),
        Settings::default(),
    );
    let n = srv.seen().len();
    let e = query_source(&none, &srv.url(), DAX, None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    // a password is never sent over plain HTTP
    let plain = srv.url().replacen("https://", "http://", 1);
    let c = connector(basic(), Settings::default());
    let e = query_source(&c, &plain, DAX, None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("HTTPS"), "{e:?}");
    assert_eq!(srv.seen().len(), n);
    // a bearer token the endpoint expects is let in
    let tok = fake::start(Script::bearer("eyJ.fake.token", Arc::new(answer))).unwrap();
    let c = connector(
        Credential::Token(Secret::token("eyJ.fake.token").unwrap()),
        Settings::default(),
    );
    assert_eq!(
        query_source(&c, &tok.url(), DAX, None)
            .fetch(&whole(), 10)
            .unwrap()
            .rows
            .len(),
        2
    );
}

#[test]
fn answers_are_bounded() {
    let srv = server();
    // too many bytes: an answer that never ends stops at the byte cap
    let c = connector(
        basic(),
        Settings {
            max_response_bytes: 1 << 20,
            ..Settings::default()
        },
    );
    let t = Instant::now();
    let e = query_source(&c, &srv.url(), "EVALUATE endless", None)
        .fetch(&whole(), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(30));
    // silence: the command timeout ends the request
    let c = connector(
        basic(),
        Settings {
            command_timeout: Duration::from_secs(2),
            ..Settings::default()
        },
    );
    let t = Instant::now();
    let e = query_source(&c, &srv.url(), "EVALUATE stall", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
    assert!(e.message.contains("timeout"), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(30));
}

// ------------------------------------------------------------------------------------------------
// Cubes

fn level(dimension: &str, hierarchy: &str, unique: &str, members: &[&str]) -> fake::Level {
    fake::Level {
        dimension: dimension.into(),
        hierarchy: hierarchy.into(),
        unique_name: unique.into(),
        members: members.iter().map(|m| m.to_string()).collect(),
    }
}

fn shop_cube() -> fake::Cube {
    let fact = |m: [&str; 4], amount: f64, units: Option<f64>| fake::Fact {
        members: m.iter().map(|x| x.to_string()).collect(),
        values: vec![Some(amount), units],
    };
    fake::Cube {
        catalog: "Shop".into(),
        name: "Sales".into(),
        perspectives: vec!["Sales Lite".into()],
        levels: vec![
            level(
                "[Customer]",
                "[Customer].[City]",
                "[Customer].[City].[City]",
                &["Lyon", "Paris", "Nantes"],
            ),
            level(
                "[Product]",
                "[Product].[Color]",
                "[Product].[Color].[Color]",
                &["Red", "Blue"],
            ),
            level(
                "[Date]",
                "[Date].[Calendar]",
                "[Date].[Calendar].[Year]",
                &["2025", "2026"],
            ),
            level(
                "[Date]",
                "[Date].[Calendar]",
                "[Date].[Calendar].[Month]",
                &["Jan", "Feb"],
            ),
        ],
        measures: vec![
            fake::Measure {
                unique_name: "[Measures].[Amount]".into(),
                name: "Amount".into(),
                data_type: 5,
                xsd: "xsd:double".into(),
                folder: String::new(),
            },
            fake::Measure {
                unique_name: "[Measures].[Units]".into(),
                name: "Units".into(),
                data_type: 20,
                xsd: "xsd:long".into(),
                folder: String::new(),
            },
        ],
        facts: vec![
            fact(["Lyon", "Red", "2025", "Jan"], 10.5, Some(2.0)),
            fact(["Lyon", "Blue", "2026", "Feb"], 4.25, Some(1.0)),
            fact(["Paris", "Red", "2026", "Jan"], 7.0, Some(3.0)),
            fact(["Paris", "Red", "2025", "Feb"], 1.0, None),
        ],
    }
}

fn cube_server() -> FakeServer {
    let cube = shop_cube();
    fake::start(Script::basic(
        USER,
        PASSWORD,
        Arc::new(move |r: &Request| {
            cube.answer(r).unwrap_or(Reply::Fault {
                code: 1,
                text: format!("the fake cannot answer {r:?}"),
            })
        }),
    ))
    .unwrap()
}

fn cube_options(srv: &FakeServer) -> bicraft_data::SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(Arc::new(connector(basic(), Settings::default())));
    let _ = srv;
    bicraft_data::SourceOptions {
        connectors,
        ..bicraft_data::SourceOptions::default()
    }
}

/// The Sales cube of the Shop database, typed measure columns or not.
fn sales(srv: &FakeServer, typed: bool) -> String {
    format!(
        "AnalysisServices.Database(\"{}\", \"Shop\", [TypedMeasureColumns={typed}, Implementation=\"2.0\"])\
         {{[Id=\"Sales\"]}}[Data]{{[Id=\"Sales\"]}}[Data]",
        srv.url()
    )
}

const CITY_COLOR_AMOUNT: &str = "{{Cube.AddAndExpandDimensionColumn, \"[Customer]\", {\"[Customer].[City].[City]\"}, \
     {\"Customer.City\"}}, {Cube.AddAndExpandDimensionColumn, \"[Product]\", {\"[Product].[Color].[Color]\"}, \
     {\"Product.Color\"}}, {Cube.AddMeasureColumn, \"Amount\", \"[Measures].[Amount]\"}}";

fn load(m: &str, srv: &FakeServer) -> bicraft_data::TableData {
    bicraft_data::m::load_m_with(m, &cube_options(srv)).unwrap_or_else(|e| panic!("{m}: {e}"))
}

/// The MDX queries the server was sent.
fn mdx_sent(srv: &FakeServer) -> Vec<String> {
    srv.seen()
        .into_iter()
        .filter(|s| s.request.method == "Execute")
        .map(|s| s.request.statement)
        .collect()
}

fn cells(t: &bicraft_data::TableData) -> Vec<(String, Vec<bicraft_data::CellValue>)> {
    t.columns()
        .iter()
        .map(|c| (c.name.clone(), c.values.clone()))
        .collect()
}

#[test]
fn a_database_lists_its_cubes_and_their_perspectives() {
    let srv = cube_server();
    let c = connector(basic(), Settings::default());
    let mut src = c
        .open(
            "AnalysisServices.Database",
            &[Arg::Text(srv.url()), Arg::Text("Shop".into())],
        )
        .unwrap();
    assert!(src.folds_cube() && !src.root_is_table());
    let cubes = src.list(&[]).unwrap();
    let shown: Vec<(&str, &str, bool, &str)> = cubes
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf, e.fields[0].1.as_str()))
        .collect();
    // the dimension cube and the perspective are not cubes of the database's table
    assert_eq!(shown, [("Sales", "Cube", false, "Sales")]);
    let views = src.list(&["Sales".to_string()]).unwrap();
    let shown: Vec<(&str, &str, bool)> = views
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
        .collect();
    assert_eq!(
        shown,
        [("Sales", "Cube", true), ("Sales Lite", "Perspective", true)]
    );
    let seen = srv.seen();
    assert_eq!(seen.len(), 1, "the listing is read once: {seen:?}");
    assert_eq!(seen[0].request.restriction("CATALOG_NAME"), "Shop");
    assert_eq!(seen[0].request.property("Catalog"), "Shop");
    // the columns of a view: its dimensions (text) and measures, from the schema rowsets
    let cols = src
        .columns(&["Sales".to_string(), "Sales Lite".to_string()])
        .unwrap();
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "[Customer]",
            "[Product]",
            "[Date]",
            "[Measures].[Amount]",
            "[Measures].[Units]"
        ]
    );
    let asked: Vec<(String, String)> = srv
        .seen()
        .iter()
        .skip(1)
        .map(|s| {
            (
                s.request.request_type.clone(),
                s.request.restriction("CUBE_NAME").to_string(),
            )
        })
        .collect();
    assert_eq!(
        asked,
        [
            ("MDSCHEMA_DIMENSIONS".to_string(), "Sales Lite".to_string()),
            ("MDSCHEMA_LEVELS".into(), "Sales Lite".into()),
            ("MDSCHEMA_MEASURES".into(), "Sales Lite".into()),
        ]
    );
    // unknown cubes and perspectives
    assert_eq!(
        src.list(&["Nope".to_string()]).unwrap_err().kind,
        ConnectErrorKind::DataSource
    );
    assert!(src.columns(&["Sales".to_string(), "Nope".to_string()]).is_err());
    // AnalysisServices.Databases: a database's cubes one level down
    let mut all = c
        .open("AnalysisServices.Databases", &[Arg::Text(srv.url())])
        .unwrap();
    let under: Vec<String> = all
        .list(&["Shop".to_string()])
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(under, ["Sales"]);
}

#[test]
fn a_view_of_two_dimensions_and_a_measure_is_one_mdx_query() {
    let srv = cube_server();
    let t = load(
        &format!("Cube.Transform({}, {CITY_COLOR_AMOUNT})", sales(&srv, true)),
        &srv,
    );
    assert_eq!(
        mdx_sent(&srv),
        [
            "SELECT {[Measures].[Amount]} ON 0, NON EMPTY {[Customer].[City].[City].MEMBERS} * \
          {[Product].[Color].[Color].MEMBERS} ON 1 FROM [Sales]"
        ]
    );
    let props: Vec<(String, String)> = srv
        .seen()
        .into_iter()
        .filter(|s| s.request.method == "Execute")
        .flat_map(|s| s.request.properties)
        .collect();
    assert!(
        props.contains(&("Format".into(), "Multidimensional".into()))
            && props.contains(&("Catalog".into(), "Shop".into())),
        "{props:?}"
    );
    use bicraft_data::CellValue::{Real as Double, Text};
    let text = |s: &str| Text(s.into());
    // the crossjoin's order, empty combinations left out, the measure summed by the server
    assert_eq!(
        cells(&t),
        [
            (
                "Customer.City".to_string(),
                vec![text("Lyon"), text("Lyon"), text("Paris")]
            ),
            (
                "Product.Color".into(),
                vec![text("Red"), text("Blue"), text("Red")]
            ),
            ("Amount".into(), vec![Double(10.5), Double(4.25), Double(8.0)]),
        ]
    );
}

#[test]
fn measure_columns_are_typed_only_when_asked() {
    let srv = cube_server();
    let view = |typed: bool| {
        format!(
            "Cube.Transform({}, {{{{Cube.AddMeasureColumn, \"Units\", \"[Measures].[Units]\"}}, \
             {{Cube.AddMeasureColumn, \"Amount\", \"Amount\"}}}})",
            sales(&srv, typed)
        )
    };
    let typed = load(&view(true), &srv);
    let plain = load(&view(false), &srv);
    let types = |t: &bicraft_data::TableData| -> Vec<bicraft_data::DataType> {
        t.columns().iter().map(|c| c.data_type).collect()
    };
    assert_ne!(
        types(&typed)[0],
        types(&plain)[0],
        "Units: a whole number only when typed"
    );
    assert_eq!(types(&typed)[0], bicraft_data::DataType::Int64);
    assert_eq!(types(&plain)[0], types(&plain)[1]);
    // no dimension: one row, the totals (the measure named by its name too)
    assert_eq!(typed.row_count(), 1);
    assert_eq!(cells(&typed)[1].1, [bicraft_data::CellValue::Real(22.75)]);
    assert_eq!(
        mdx_sent(&srv)[0],
        "SELECT {[Measures].[Units], [Measures].[Amount]} ON 0 FROM [Sales]"
    );
}

#[test]
fn a_filter_on_an_attribute_folds_and_keeps_the_rows_of_m() {
    let srv = cube_server();
    let base = format!("Cube.Transform({}, {CITY_COLOR_AMOUNT})", sales(&srv, true));
    for city in ["Paris", "paris"] {
        let folded = load(
            &format!("Table.SelectRows({base}, each [Customer.City] = \"{city}\")"),
            &srv,
        );
        let sent = mdx_sent(&srv);
        let last = sent.last().unwrap().clone();
        assert!(
            last.contains(&format!(
                "{{FILTER([Customer].[City].[City].MEMBERS, [Customer].[City].CurrentMember.Properties(\"MEMBER_CAPTION\") = \"{city}\")}}"
            )),
            "{last}"
        );
        // the same filter over the whole view's rows, after the read
        let local = load(
            &format!("Table.SelectRows(Table.Buffer({base}), each [Customer.City] = \"{city}\")"),
            &srv,
        );
        assert!(!mdx_sent(&srv).last().unwrap().contains("FILTER"));
        assert_eq!(cells(&folded), cells(&local), "{city}");
        // MDX compares captions without regard to case: M's exact comparison is applied again
        assert_eq!(folded.row_count(), if city == "Paris" { 1 } else { 0 });
    }
    // List.Contains, a limit after the filter, and a filter on a measure kept in the evaluator
    let t = load(
        &format!(
            "Table.FirstN(Table.SelectRows(Table.SelectRows({base}, each List.Contains({{\"Lyon\", \"Nantes\"}}, \
             [Customer.City])), each [Amount] > 5), 5)"
        ),
        &srv,
    );
    assert_eq!(t.row_count(), 1);
    let last = mdx_sent(&srv).last().unwrap().clone();
    assert!(
        last.contains("= \"Lyon\" OR") && last.contains("= \"Nantes\")"),
        "{last}"
    );
}

#[test]
fn collapsed_columns_aggregate_on_the_server_and_unsupported_views_are_refused() {
    let srv = cube_server();
    let t = load(
        &format!(
            "Cube.CollapseAndRemoveColumns(Cube.Transform({}, {CITY_COLOR_AMOUNT}), {{\"Customer.City\"}})",
            sales(&srv, true)
        ),
        &srv,
    );
    assert_eq!(
        mdx_sent(&srv).last().unwrap(),
        "SELECT {[Measures].[Amount]} ON 0, NON EMPTY {[Product].[Color].[Color].MEMBERS} ON 1 FROM [Sales]"
    );
    assert_eq!(
        cells(&t)[1].1,
        [
            bicraft_data::CellValue::Real(18.5),
            bicraft_data::CellValue::Real(4.25)
        ]
    );
    let refused = |steps: &str| {
        let m = format!("Cube.Transform({}, {steps})", sales(&srv, true));
        bicraft_data::m::load_m_with(&m, &cube_options(&srv))
            .unwrap_err()
            .to_string()
    };
    // two levels of one hierarchy
    let e = refused(
        "{{Cube.AddAndExpandDimensionColumn, \"[Date]\", {\"[Date].[Calendar].[Year]\", \"[Date].[Calendar].[Month]\"}}}",
    );
    assert!(e.contains("hierarchy"), "{e}");
    // a level of another dimension, an unknown measure
    let e = refused("{{Cube.AddAndExpandDimensionColumn, \"[Product]\", {\"[Customer].[City].[City]\"}}}");
    assert!(e.contains("not a level"), "{e}");
    let e = refused("{{Cube.AddMeasureColumn, \"X\", \"[Measures].[Nope]\"}}");
    assert!(e.contains("no measure"), "{e}");
}

// ------------------------------------------------------------------------------------------------
// AtScale (`AtScale.Cubes`): the same cube behind an AtScale XMLA endpoint

const TOKEN: &str = "fake-atscale-api-token";

fn atscale_server() -> FakeServer {
    let cube = shop_cube();
    fake::start(Script::bearer(
        TOKEN,
        Arc::new(move |r: &Request| {
            cube.answer(r).unwrap_or(Reply::Fault {
                code: 1,
                text: format!("the fake cannot answer {r:?}"),
            })
        }),
    ))
    .unwrap()
}

fn atscale(credential: Credential) -> XmlaConnector {
    XmlaConnector::atscale(
        Arc::new(move |_: &str| Ok(credential.clone())),
        Settings {
            encrypt: false,
            ..Settings::default()
        },
    )
}

fn token() -> Credential {
    Credential::Token(Secret::token(TOKEN).unwrap())
}

#[test]
fn atscale_lists_catalogs_then_cubes_through_its_system_selects() {
    let srv = atscale_server();
    let c = atscale(token());
    assert!(c.handles("AtScale.Cubes") && !c.handles("AnalysisServices.Database"));
    let mut src = c.open("AtScale.Cubes", &[Arg::Text(srv.atscale_url())]).unwrap();
    assert!(src.folds_cube() && !src.root_is_table());
    let names = |v: Vec<bicraft_data::connect::NavEntry>| -> Vec<(String, String)> {
        v.into_iter().map(|e| (e.name, e.kind)).collect()
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(names(src.list(&[]).unwrap()), [pair("Shop", "Database")]);
    let shop = ["Shop".to_string()];
    assert_eq!(names(src.list(&shop).unwrap()), [pair("Sales", "Cube")]);
    let sales = ["Shop".to_string(), "Sales".to_string()];
    assert_eq!(
        names(src.list(&sales).unwrap()),
        [pair("Sales", "Cube"), pair("Sales Lite", "Perspective")]
    );
    // a view's columns: the rowsets of every cube are read and only this view's rows kept
    let view = ["Shop".to_string(), "Sales".to_string(), "Sales Lite".to_string()];
    let cols: Vec<String> = src.columns(&view).unwrap().into_iter().map(|c| c.name).collect();
    assert_eq!(
        cols,
        [
            "[Customer]",
            "[Product]",
            "[Date]",
            "[Measures].[Amount]",
            "[Measures].[Units]"
        ]
    );
    let seen = srv.seen();
    assert!(
        seen.iter()
            .all(|s| s.authorized && s.path == "/xmla/default" && s.request.method == "Execute"),
        "{seen:?}"
    );
    let asked: Vec<(&str, &str)> = seen
        .iter()
        .map(|s| (s.request.statement.as_str(), s.request.property("Catalog")))
        .collect();
    assert_eq!(
        asked,
        [
            ("SELECT CATALOG_NAME FROM $system.DBSCHEMA_CATALOGS", ""),
            (
                "SELECT CUBE_NAME, CUBE_TYPE, BASE_CUBE_NAME FROM $system.MDSCHEMA_CUBES",
                "Shop"
            ),
            (
                "SELECT CUBE_NAME, DIMENSION_UNIQUE_NAME, DIMENSION_TYPE FROM $system.MDSCHEMA_DIMENSIONS",
                "Shop"
            ),
            (
                "SELECT CUBE_NAME, DIMENSION_UNIQUE_NAME, HIERARCHY_UNIQUE_NAME, LEVEL_UNIQUE_NAME, LEVEL_TYPE \
                 FROM $system.MDSCHEMA_LEVELS",
                "Shop"
            ),
            (
                "SELECT CUBE_NAME, MEASURE_NAME, MEASURE_UNIQUE_NAME, DATA_TYPE FROM $system.MDSCHEMA_MEASURES",
                "Shop"
            ),
        ]
    );
    let e = src.list(&["Shop".to_string(), "Nope".to_string()]).unwrap_err();
    assert!(e.message.starts_with("AtScale: "), "{e:?}");
}

#[test]
fn an_atscale_view_is_one_mdx_query_and_its_rows() {
    let srv = atscale_server();
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(Arc::new(atscale(token())));
    let opts = bicraft_data::SourceOptions {
        connectors,
        ..bicraft_data::SourceOptions::default()
    };
    let m = format!(
        "Cube.Transform(AtScale.Cubes(\"{}\", [TypedMeasureColumns=true]){{[Name=\"Shop\"]}}[Data]\
         {{[Id=\"Sales\"]}}[Data]{{[Id=\"Sales Lite\"]}}[Data], {CITY_COLOR_AMOUNT})",
        srv.atscale_url()
    );
    let t = bicraft_data::m::load_m_with(&m, &opts).unwrap_or_else(|e| panic!("{m}: {e}"));
    assert_eq!(
        mdx_sent(&srv).last().map(String::as_str),
        Some(
            "SELECT {[Measures].[Amount]} ON 0, NON EMPTY {[Customer].[City].[City].MEMBERS} * \
             {[Product].[Color].[Color].MEMBERS} ON 1 FROM [Sales Lite]"
        )
    );
    use bicraft_data::CellValue::{Real as Double, Text};
    let text = |s: &str| Text(s.into());
    assert_eq!(
        cells(&t),
        [
            (
                "Customer.City".to_string(),
                vec![text("Lyon"), text("Lyon"), text("Paris")]
            ),
            (
                "Product.Color".into(),
                vec![text("Red"), text("Blue"), text("Red")]
            ),
            ("Amount".into(), vec![Double(10.5), Double(4.25), Double(8.0)]),
        ]
    );
}

#[test]
fn atscale_signs_in_over_https_only_and_never_shows_the_secret() {
    let srv = atscale_server();
    let list = |c: &XmlaConnector, url: &str| {
        c.open("AtScale.Cubes", &[Arg::Text(url.into())])
            .unwrap()
            .list(&[])
    };
    // a user name and password the endpoint refuses: a credentials error without the password
    let e = list(&atscale(basic()), &srv.atscale_url()).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(
        e.message.starts_with("AtScale: ") && !e.message.contains(PASSWORD),
        "{e:?}"
    );
    let wrong = Credential::Token(Secret::token("not-the-token").unwrap());
    let e = list(&atscale(wrong), &srv.atscale_url()).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(!e.message.contains("not-the-token"), "{e:?}");
    assert!(srv.seen().iter().all(|s| !s.authorized));
    // over plain HTTP neither a token nor a password is sent
    let n = srv.seen().len();
    let plain = srv.atscale_url().replacen("https://", "http://", 1);
    for c in [token(), basic()] {
        let e = list(&atscale(c), &plain).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(
            e.message.contains("HTTPS") && !e.message.contains(PASSWORD),
            "{e:?}"
        );
    }
    assert_eq!(srv.seen().len(), n);
    // the endpoint's sign-in: the token, as a bearer token
    let basic_srv = fake::start(Script::basic(
        USER,
        PASSWORD,
        Arc::new(|r: &Request| {
            shop_cube().answer(r).unwrap_or(Reply::Fault {
                code: 1,
                text: "no".into(),
            })
        }),
    ))
    .unwrap();
    assert_eq!(
        list(&atscale(basic()), &basic_srv.atscale_url()).unwrap().len(),
        1
    );
    assert_eq!(list(&atscale(token()), &srv.atscale_url()).unwrap().len(), 1);
}

#[test]
fn atscale_arguments_and_options_are_checked() {
    let c = atscale(token());
    let t = |s: &str| Arg::Text(s.into());
    let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
    let url = "https://atscale.example.com:10502/xmla/default";
    let ok = rec(vec![
        ("TypedMeasureColumns", Arg::Logical(true)),
        ("CommandTimeout", Arg::Duration(60_000)),
        ("ConnectionTimeout", Arg::Duration(5_000)),
    ]);
    assert!(c.open("AtScale.Cubes", &[t(url), ok]).is_ok());
    for bad in [
        vec![],
        vec![t("atscale.example.com")],
        vec![t("https://u:p@atscale.example.com/xmla/default")],
        vec![t("https://atscale.example.com")],
        vec![t(url), rec(vec![("Query", t("SELECT 1"))])],
        vec![t(url), rec(vec![("Implementation", t("2.0"))])],
        vec![t(url), Arg::Null, Arg::Null],
    ] {
        assert!(c.open("AtScale.Cubes", &bad).is_err(), "{bad:?}");
    }
}
