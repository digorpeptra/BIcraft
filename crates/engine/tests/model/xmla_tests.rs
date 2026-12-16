//! Analysis Services in import mode (G21) through `Session::execute`, against the scripted fake
//! XML for Analysis endpoint of `bicraft-xmla` (feature `fake-server`): the credential kept in
//! memory only and sent as HTTP Basic, a DAX statement's rowset previewed, loaded and refreshed
//! with `allow_connectors: ["analysisservices"]`, a SOAP fault caught by `try` as a
//! `DataSource.Error`, privacy levels and Data source settings keyed by the endpoint's URL, and the
//! refusals (no credential, Azure Analysis Services, a database without a statement).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{Session, XmlaSettings};
use bicraft_xmla::fake::{self, Reply, Request, Script};

const USER: &str = "analyst";
const PASSWORD: &str = "engine-xmla-password";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(r: &Request) -> Reply {
    match (r.property("Catalog"), r.statement.as_str()) {
        ("Sales", "EVALUATE 'Orders'") => Reply::rowset(
            &[("Orders[id]", "xsd:long"), ("Orders[qty]", "xsd:double")],
            &[vec!["1", "3"], vec!["2", "5.5"]],
        ),
        _ => Reply::Fault {
            code: 3_238_658_052,
            text: format!("Query (1, 1) The fake cannot run `{}`.", r.statement),
        },
    }
}

/// A session that reaches the fake endpoint over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.xmla_settings = Some(XmlaSettings {
        encrypt: false,
        ..XmlaSettings::default()
    });
    s
}

fn source(url: &str, statement: &str) -> String {
    format!("AnalysisServices.Database(\"{url}\", \"Sales\", [Query=\"{statement}\"])")
}

#[test]
fn analysis_services_from_query_to_refresh() {
    let srv = fake::start(Script::basic(USER, PASSWORD, Arc::new(answer))).unwrap();
    let url = srv.url();
    let mut s = session();
    let m = source(&url, "EVALUATE 'Orders'");
    let p = |c: &str, m: &str| json!({"expression": m, "allow_connectors": [c]});

    // no credential: refused before any request
    let e = s
        .execute("query.preview", &p("analysisservices", &m))
        .unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": url, "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["authentication"].as_str(), c["stored"].as_bool()),
        (Some("basic"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.xmla_credentials).contains(PASSWORD));

    assert!(s.execute("query.preview", &p("kusto", &m)).is_err());
    let preview = run(&mut s, "query.preview", p("analysisservices", &m));
    let names: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["Orders[id]", "Orders[qty]"], "{preview}");
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5.5]]), "{preview}");

    // a fault is a DataSource.Error that try catches
    let caught = format!(
        "let r = try Table.Buffer({}) in #table({{\"Reason\", \"Message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        source(&url, "EVALUATE missing")
    );
    let v = run(&mut s, "query.preview", p("analysisservices", &caught));
    assert_eq!(v["rows"][0][0], "DataSource.Error", "{v}");
    assert!(
        v["rows"][0][1]
            .as_str()
            .is_some_and(|t| t.contains("The fake cannot run `EVALUATE missing`")),
        "{v}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["analysisservices"]}),
    );
    let dir = TempDir::new("engine-xmla-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["analysisservices"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5.5]]), "{rows}");
    let seen = srv.seen();
    assert!(!seen.is_empty() && seen.iter().all(|r| r.authorized), "{seen:?}");

    // the level set for the endpoint applies whatever the case of its scheme or a trailing `/`
    let shown = format!("{}/", url.replacen("https://", "HTTPS://", 1));
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "analysisservices", "source": shown, "level": "organizational"}),
    );
    assert_eq!(level["kind"], "analysisservices", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    let ours: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "analysisservices")
        .collect();
    let [one] = ours.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(one["credential"], "basic", "{one}");
    assert_eq!(one["privacy"], "organizational", "{one}");
    assert_eq!(one["functions"], json!(["AnalysisServices.Database"]), "{one}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.xmla_credentials.get(&url).is_none());
}

#[test]
fn unsupported_servers_and_sign_ins_are_refused_with_the_reason() {
    let mut s = session();
    let p = |m: String| json!({"expression": m, "allow_connectors": ["analysisservices"]});
    for (m, want) in [
        (
            source("asazure://westeurope.asazure.windows.net/srv", "EVALUATE 'T'"),
            "Azure Analysis Services",
        ),
        (source("my-server\\\\TABULAR", "EVALUATE 'T'"), "msmdpump.dll"),
        (
            "AnalysisServices.Database(\"https://bi.example.com/olap/msmdpump.dll\", \"Sales\")".to_string(),
            "Cube.Transform",
        ),
    ] {
        let e = s.execute("query.preview", &p(m.clone())).unwrap_err();
        assert!(e.contains(want), "{m}: {e}");
    }
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "analysisservices", "server": "https://bi.example.com/olap/msmdpump.dll", "authentication": "windows"}),
        )
        .unwrap_err();
    assert!(e.contains("Windows"), "{e}");
}
