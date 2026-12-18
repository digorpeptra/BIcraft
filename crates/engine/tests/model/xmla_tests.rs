//! Analysis Services in import mode (G21) through `Session::execute`, against the scripted fake
//! XML for Analysis endpoint of `bicraft-xmla` (feature `fake-server`): the credential kept in
//! memory only and sent as HTTP Basic, a DAX statement's rowset previewed, loaded and refreshed
//! with `allow_connectors: ["analysisservices"]`, a SOAP fault caught by `try` as a
//! `DataSource.Error`, privacy levels and Data source settings keyed by the endpoint's URL, and the
//! refusals (no credential, Azure Analysis Services, a server name); a database's cube read
//! through `Cube.Transform` as one MDX query; AtScale (`AtScale.Cubes`): its credential, the
//! Navigator of its cubes, a view previewed, its privacy level.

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

#[test]
fn a_cube_view_previews_through_one_mdx_query() {
    let cube = fake::Cube {
        catalog: "Shop".into(),
        name: "Sales".into(),
        perspectives: Vec::new(),
        levels: vec![fake::Level {
            dimension: "[Customer]".into(),
            hierarchy: "[Customer].[City]".into(),
            unique_name: "[Customer].[City].[City]".into(),
            members: vec!["Lyon".into(), "Paris".into()],
        }],
        measures: vec![fake::Measure {
            unique_name: "[Measures].[Units]".into(),
            name: "Units".into(),
            data_type: 20,
            xsd: "xsd:long".into(),
            folder: String::new(),
        }],
        facts: vec![
            fake::Fact {
                members: vec!["Paris".into()],
                values: vec![Some(3.0)],
            },
            fake::Fact {
                members: vec!["Paris".into()],
                values: vec![Some(4.0)],
            },
        ],
    };
    let srv = fake::start(Script::basic(
        USER,
        PASSWORD,
        Arc::new(move |r: &Request| cube.answer(r).unwrap_or_else(|| answer(r))),
    ))
    .unwrap();
    let url = srv.url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": url, "user": USER, "password": PASSWORD}),
    );
    let m = format!(
        "Cube.Transform(AnalysisServices.Database(\"{url}\", \"Shop\", [TypedMeasureColumns=true, Implementation=\"2.0\"])\
         {{[Id=\"Sales\"]}}[Data]{{[Id=\"Sales\"]}}[Data], {{{{Cube.AddAndExpandDimensionColumn, \"[Customer]\", \
         {{\"[Customer].[City].[City]\"}}, {{\"Customer.City\"}}}}, {{Cube.AddMeasureColumn, \"Units\", \"[Measures].[Units]\"}}}})"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["analysisservices"]}),
    );
    assert_eq!(preview["rows"], json!([["Paris", 7]]), "{preview}");
    let sent: Vec<String> = srv
        .seen()
        .into_iter()
        .filter(|x| x.request.method == "Execute")
        .map(|x| x.request.statement)
        .collect();
    assert!(
        !sent.is_empty()
            && sent.iter().all(|q| q
                == "SELECT {[Measures].[Units]} ON 0, NON EMPTY {[Customer].[City].[City].MEMBERS} ON 1 FROM [Sales]"),
        "{sent:?}"
    );
}

/// `source.navigate {kind: analysisservices}`: each database's cubes and perspectives (its
/// `DBSCHEMA_CATALOGS`, then `MDSCHEMA_CUBES`), or one database's, each with the query reaching the
/// view and why it does not load as it is; the perspective's query previews once Cube.Transform
/// picks its columns.
#[test]
fn analysis_services_navigator_lists_each_database_cubes() {
    let cube = fake::Cube {
        catalog: "Shop".into(),
        name: "Sales".into(),
        perspectives: vec!["Lite".into()],
        levels: vec![fake::Level {
            dimension: "[Customer]".into(),
            hierarchy: "[Customer].[City]".into(),
            unique_name: "[Customer].[City].[City]".into(),
            members: vec!["Lyon".into()],
        }],
        measures: vec![fake::Measure {
            unique_name: "[Measures].[Units]".into(),
            name: "Units".into(),
            data_type: 20,
            xsd: "xsd:long".into(),
            folder: String::new(),
        }],
        facts: vec![fake::Fact {
            members: vec!["Lyon".into()],
            values: vec![Some(2.0)],
        }],
    };
    let srv = fake::start(Script::basic(
        USER,
        PASSWORD,
        Arc::new(move |r: &Request| {
            if r.method == "Discover" && r.request_type == "DBSCHEMA_CATALOGS" {
                return Reply::rowset(&[("CATALOG_NAME", "xsd:string")], &[vec!["Shop"]]);
            }
            cube.answer(r).unwrap_or_else(|| answer(r))
        }),
    ))
    .unwrap();
    let url = srv.url();
    let mut s = session();
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "analysisservices", "server": url}),
        )
        .unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().is_empty());
    for bad in [
        json!({"kind": "analysisservices", "server": "asazure://westeurope.asazure.windows.net/srv"}),
        json!({"kind": "analysisservices", "server": url, "query": "EVALUATE 'T'"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": url, "user": USER, "password": PASSWORD}),
    );
    let names = |nav: &Value| -> Vec<(String, String)> {
        nav["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|i| {
                (
                    i["name"].as_str().unwrap_or("").into(),
                    i["kind"].as_str().unwrap_or("").into(),
                )
            })
            .collect()
    };
    let want = [
        ("Shop.Sales".to_string(), "Cube".to_string()),
        ("Shop.Lite".to_string(), "Perspective".to_string()),
    ];
    let all = run(
        &mut s,
        "source.navigate",
        json!({"kind": "analysisservices", "server": url}),
    );
    assert_eq!(names(&all), want, "{all}");
    assert_eq!(all["allow_connectors"], json!(["analysisservices"]), "{all}");
    assert!(
        all["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["error"].as_str().is_some_and(|e| e.contains("Cube.Transform"))),
        "{all}"
    );
    let m = all["items"][1]["m"].as_str().unwrap();
    assert!(
        m.contains(&format!("AnalysisServices.Databases(\"{url}\")"))
            && m.contains("{[Name=\"Shop\",Kind=\"Database\"]}[Data]"),
        "{m}"
    );
    // one database: the cubes are its own rows
    let one = run(
        &mut s,
        "source.navigate",
        json!({"kind": "analysisservices", "server": url, "database": "Shop"}),
    );
    assert_eq!(names(&one), want, "{one}");
    let lite = one["items"][1]["m"].as_str().unwrap();
    assert!(
        lite.contains(&format!("AnalysisServices.Database(\"{url}\", \"Shop\")")),
        "{lite}"
    );
    let view = format!(
        "let Cube = {lite} in Cube.Transform(Cube, {{{{Cube.AddAndExpandDimensionColumn, \"[Customer]\", \
         {{\"[Customer].[City].[City]\"}}, {{\"City\"}}}}, {{Cube.AddMeasureColumn, \"Units\", \"[Measures].[Units]\"}}}})"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": view, "allow_connectors": ["analysisservices"]}),
    );
    assert_eq!(preview["rows"], json!([["Lyon", 2]]), "{preview}");
}

const TOKEN: &str = "engine-atscale-token";

#[test]
fn atscale_cubes_from_credentials_to_a_previewed_view() {
    let cube = fake::Cube {
        catalog: "Sales Insights".into(),
        name: "Internet Sales".into(),
        perspectives: vec!["Lite".into()],
        levels: vec![fake::Level {
            dimension: "[Customer]".into(),
            hierarchy: "[Customer].[City]".into(),
            unique_name: "[Customer].[City].[City]".into(),
            members: vec!["Lyon".into(), "Paris".into()],
        }],
        measures: vec![fake::Measure {
            unique_name: "[Measures].[Units]".into(),
            name: "Units".into(),
            data_type: 20,
            xsd: "xsd:long".into(),
            folder: String::new(),
        }],
        facts: vec![fake::Fact {
            members: vec!["Lyon".into()],
            values: vec![Some(5.0)],
        }],
    };
    let srv = fake::start(Script::bearer(
        TOKEN,
        Arc::new(move |r: &Request| cube.answer(r).unwrap_or_else(|| answer(r))),
    ))
    .unwrap();
    let url = srv.atscale_url();
    let mut s = session();
    // no credential: refused before any request, naming the ways to give one
    let e = s
        .execute("source.navigate", &json!({"kind": "atscale", "server": url}))
        .unwrap_err();
    assert!(e.contains("source.credentials") && e.contains("atscale"), "{e}");
    assert!(srv.seen().is_empty());
    // a password is never sent over plain HTTP
    let plain = url.replacen("https://", "http://", 1);
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "atscale", "server": plain, "user": USER, "password": PASSWORD}),
    );
    let e = s
        .execute("source.navigate", &json!({"kind": "atscale", "server": plain}))
        .unwrap_err();
    assert!(e.contains("HTTPS") && !e.contains(PASSWORD), "{e}");
    assert!(srv.seen().is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "atscale", "server": url, "token": TOKEN}),
    );
    assert_eq!(c["authentication"], "token", "{c}");
    assert!(!c.to_string().contains(TOKEN) && !format!("{:?}", s.atscale_credentials).contains(TOKEN));
    // the Navigator: each catalog's cubes and perspectives, each with its query and why it does
    // not load as it is
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "atscale", "server": url}),
    );
    let items: Vec<(&str, &str)> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["name"].as_str().unwrap_or(""), i["kind"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(
        items,
        [
            ("Sales Insights.Internet Sales", "Cube"),
            ("Sales Insights.Lite", "Perspective")
        ],
        "{nav}"
    );
    assert!(
        nav["items"][1]["error"]
            .as_str()
            .is_some_and(|e| e.contains("Cube.Transform")),
        "{nav}"
    );
    assert_eq!(nav["allow_connectors"], json!(["atscale"]), "{nav}");
    // the perspective's query, given its columns, previews through one MDX query
    let lite = nav["items"][1]["m"].as_str().unwrap();
    let view = format!(
        "let Cube = {lite} in Cube.Transform(Cube, {{{{Cube.AddAndExpandDimensionColumn, \"[Customer]\", \
         {{\"[Customer].[City].[City]\"}}, {{\"City\"}}}}, {{Cube.AddMeasureColumn, \"Units\", \"[Measures].[Units]\"}}}})"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": view, "allow_connectors": ["atscale"]}),
    );
    assert_eq!(preview["rows"], json!([["Lyon", 5]]), "{preview}");
    let seen = srv.seen();
    assert!(
        seen.iter().all(|x| x.authorized && x.path == "/xmla/default"),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|x| x.request.statement
            == "SELECT {[Measures].[Units]} ON 0, NON EMPTY \
                 {[Customer].[City].[City].MEMBERS} ON 1 FROM [Lite]"),
        "{seen:?}"
    );
    // its privacy level and Data source settings, keyed by the endpoint's URL
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "atscale", "source": url, "level": "organizational"}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let ours: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "atscale" && x["source"] == url.as_str())
        .collect();
    let [one] = ours.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(one["privacy"], "organizational", "{one}");
    // the plain endpoint's credential entered above is listed too, by its own URL
    assert!(
        settings["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "atscale" && x["source"] == plain.as_str() && x["credential"] == "basic"),
        "{settings}"
    );
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "atscale", "server": url, "authentication": "windows"}),
        )
        .unwrap_err();
    assert!(e.contains("Windows"), "{e}");
}

/// A cube of two dimensions: `[Customer]` with a one-level hierarchy (City) and a two-level one
/// (Geography: Country, City), `[Product]` with Color; the measures Units (in the display folder
/// Volume) and Amount (no folder).
fn field_cube(catalog: &str, name: &str) -> fake::Cube {
    let level = |dimension: &str, hierarchy: &str, unique_name: &str, members: &[&str]| fake::Level {
        dimension: dimension.into(),
        hierarchy: hierarchy.into(),
        unique_name: unique_name.into(),
        members: members.iter().map(|m| m.to_string()).collect(),
    };
    let fact = |members: [&str; 4], units: f64, amount: f64| fake::Fact {
        members: members.iter().map(|m| m.to_string()).collect(),
        values: vec![Some(units), Some(amount)],
    };
    fake::Cube {
        catalog: catalog.into(),
        name: name.into(),
        perspectives: vec!["Lite".into()],
        levels: vec![
            level(
                "[Customer]",
                "[Customer].[City]",
                "[Customer].[City].[City]",
                &["Lyon", "Paris"],
            ),
            level(
                "[Customer]",
                "[Customer].[Geography]",
                "[Customer].[Geography].[Country]",
                &["France"],
            ),
            level(
                "[Customer]",
                "[Customer].[Geography]",
                "[Customer].[Geography].[City]",
                &["Lyon", "Paris"],
            ),
            level(
                "[Product]",
                "[Product].[Color]",
                "[Product].[Color].[Color]",
                &["Red", "Blue"],
            ),
        ],
        measures: vec![
            fake::Measure {
                unique_name: "[Measures].[Units]".into(),
                name: "Units".into(),
                data_type: 20,
                xsd: "xsd:long".into(),
                folder: "Volume".into(),
            },
            fake::Measure {
                unique_name: "[Measures].[Amount]".into(),
                name: "Amount".into(),
                data_type: 5,
                xsd: "xsd:double".into(),
                folder: String::new(),
            },
        ],
        facts: vec![
            fact(["Paris", "France", "Paris", "Red"], 3.0, 30.0),
            fact(["Paris", "France", "Paris", "Blue"], 4.0, 40.0),
            fact(["Lyon", "France", "Lyon", "Red"], 2.0, 20.0),
        ],
    }
}

/// The levels of a view answer's dimensions, as `dimension > hierarchy > level` captions.
fn field_paths(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for d in v["dimensions"].as_array().into_iter().flatten() {
        for h in d["hierarchies"].as_array().into_iter().flatten() {
            for l in h["levels"].as_array().into_iter().flatten() {
                out.push(format!(
                    "{} > {} > {}",
                    d["caption"].as_str().unwrap_or(""),
                    h["caption"].as_str().unwrap_or(""),
                    l["caption"].as_str().unwrap_or("")
                ));
            }
        }
    }
    out
}

/// `source.navigate {kind: analysisservices, view}`: a cube's dimensions, hierarchies, levels
/// (the `All` levels left out) and measures with their display folders, read from its schema
/// rowsets; `fields` writes the view's `Cube.Transform` query, which previews through one MDX
/// query and loads into the model; no field keeps the reason, two levels of one hierarchy are
/// refused when the query runs, an unknown field is an error.
#[test]
fn analysis_services_cube_fields_write_a_view_that_previews_and_loads() {
    let cube = field_cube("Shop", "Sales");
    let srv = fake::start(Script::basic(
        USER,
        PASSWORD,
        Arc::new(move |r: &Request| cube.answer(r).unwrap_or_else(|| answer(r))),
    ))
    .unwrap();
    let url = srv.url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": url, "user": USER, "password": PASSWORD}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "analysisservices", "server": url, "database": "Shop"}),
    );
    assert_eq!(
        nav["items"][1]["view"],
        json!({"database": "Shop", "cube": "Sales", "view": "Lite"}),
        "{nav}"
    );
    let p = |view: Value, fields: Value| json!({"kind": "analysisservices", "server": url, "database": "Shop", "view": view, "fields": fields});
    let sales = json!({"database": "Shop", "cube": "Sales"});
    let fields = run(&mut s, "source.navigate", p(sales.clone(), json!([])));
    assert_eq!(
        field_paths(&fields),
        [
            "Customer > City > City",
            "Customer > Geography > Country",
            "Customer > Geography > City",
            "Product > Color > Color"
        ],
        "{fields}"
    );
    let measures: Vec<(&str, &str)> = fields["measures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["name"].as_str().unwrap_or(""),
                m["folder"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        measures,
        [("[Measures].[Units]", "Volume"), ("[Measures].[Amount]", "")],
        "{fields}"
    );
    assert_eq!(fields["view"]["kind"], "Cube", "{fields}");
    assert!(
        fields["error"]
            .as_str()
            .is_some_and(|e| e.contains("Cube.Transform"))
            && !fields["m"].as_str().unwrap_or("").contains("Cube.Transform("),
        "no field: the view alone, not loadable: {fields}"
    );
    // a level and a measure, chosen in any order: the cube's order in the query
    let chosen = run(
        &mut s,
        "source.navigate",
        p(
            sales.clone(),
            json!(["[Measures].[Units]", "[Customer].[City].[City]"]),
        ),
    );
    assert!(chosen["error"].is_null(), "{chosen}");
    let m = chosen["m"].as_str().unwrap();
    assert!(
        m.contains(
            "Cube.Transform(Sales_Cube, {{Cube.AddAndExpandDimensionColumn, \"[Customer]\", \
             {\"[Customer].[City].[City]\"}, {\"Customer.City\"}}, {Cube.AddMeasureColumn, \"Units\", \
             \"[Measures].[Units]\"}})"
        ),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["analysisservices"]}),
    );
    let rows = preview["rows"].as_array().cloned().unwrap_or_default();
    assert!(
        rows.contains(&json!(["Paris", 7])) && rows.contains(&json!(["Lyon", 2])) && rows.len() == 2,
        "{preview}"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}], "allow_connectors": ["analysisservices"]}),
    );
    let dir = TempDir::new("engine-xmla-cube-view");
    run(&mut s, "file.save_as", json!({"path": dir.join("cube.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Sales"], "allow_connectors": ["analysisservices"]}),
    );
    let loaded = run(&mut s, "table.rows", json!({"table": "Sales"}));
    assert_eq!(
        loaded["rows"].as_array().map(Vec::len),
        Some(2),
        "the view's rows are in the model: {loaded}"
    );
    // two levels of one hierarchy: written as chosen, refused when the query runs
    let two = run(
        &mut s,
        "source.navigate",
        p(
            sales.clone(),
            json!([
                "[Customer].[Geography].[Country]",
                "[Customer].[Geography].[City]"
            ]),
        ),
    );
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": two["m"], "allow_connectors": ["analysisservices"]}),
        )
        .unwrap_err();
    assert!(e.contains("two levels of the hierarchy"), "{e}");
    for bad in [
        p(sales.clone(), json!(["[Customer].[Nope].[Nope]"])),
        p(json!({"database": "Elsewhere", "cube": "Sales"}), json!([])),
        p(json!({"cube": "Sales"}), json!([])),
        json!({"kind": "analysisservices", "server": url, "fields": ["[Measures].[Units]"]}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
}

/// `source.navigate {kind: atscale, view}`: a perspective's fields read from AtScale's `$system`
/// statements (every cube's rows, kept by `CUBE_NAME`), and the view of a dimension's level and a
/// measure previewed through one MDX query of the perspective.
#[test]
fn atscale_cube_fields_write_a_view_of_a_perspective() {
    let cube = field_cube("Sales Insights", "Internet Sales");
    let srv = fake::start(Script::bearer(
        TOKEN,
        Arc::new(move |r: &Request| cube.answer(r).unwrap_or_else(|| answer(r))),
    ))
    .unwrap();
    let url = srv.atscale_url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "atscale", "server": url, "token": TOKEN}),
    );
    let lite = json!({"database": "Sales Insights", "cube": "Internet Sales", "view": "Lite"});
    let fields = run(
        &mut s,
        "source.navigate",
        json!({"kind": "atscale", "server": url, "view": lite}),
    );
    assert_eq!(fields["view"]["kind"], "Perspective", "{fields}");
    assert_eq!(field_paths(&fields).len(), 4, "{fields}");
    assert_eq!(fields["measures"].as_array().map(Vec::len), Some(2), "{fields}");
    let chosen = run(
        &mut s,
        "source.navigate",
        json!({"kind": "atscale", "server": url, "view": lite,
               "fields": ["[Product].[Color].[Color]", "[Measures].[Amount]"]}),
    );
    let m = chosen["m"].as_str().unwrap();
    assert!(
        m.contains("AtScale.Cubes(") && m.contains("Lite_Perspective"),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["atscale"]}),
    );
    let rows = preview["rows"].as_array().cloned().unwrap_or_default();
    assert!(
        rows.contains(&json!(["Red", 50])) && rows.contains(&json!(["Blue", 40])),
        "{preview}"
    );
    assert!(
        srv.seen().iter().any(|x| x.request.statement
            == "SELECT {[Measures].[Amount]} ON 0, NON EMPTY {[Product].[Color].[Color].MEMBERS} ON 1 FROM [Lite]"),
        "{:?}",
        srv.seen()
    );
}

/// A credential entered for an Analysis Services or AtScale endpoint (Get data's entries) is
/// listed by Data source settings before any of its queries is loaded, by the endpoint's URL and
/// with its kind, and goes once cleared.
#[test]
fn endpoint_credentials_entered_for_the_session_are_listed() {
    let mut s = session();
    let atscale = "https://atscale.example.test:10502/xmla/default";
    let pump = "https://bi.example.test/olap/msmdpump.dll";
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "atscale", "server": atscale, "authentication": "token", "token": "engine-atscale-token"}),
    );
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "analysisservices", "server": pump, "user": USER, "password": PASSWORD}),
    );
    let listed = |s: &mut Session| -> Vec<(String, String, String)> {
        let v = run(s, "source.settings", json!({}));
        v["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "atscale" || x["kind"] == "analysisservices")
            .map(|x| {
                let t = |k: &str| x[k].as_str().unwrap_or_default().to_string();
                (t("kind"), t("source"), t("credential"))
            })
            .collect()
    };
    let row = |k: &str, src: &str, c: &str| (k.to_string(), src.to_string(), c.to_string());
    let mut got = listed(&mut s);
    got.sort();
    assert_eq!(
        got,
        [
            row("analysisservices", pump, "basic"),
            row("atscale", atscale, "token")
        ]
    );
    let v = run(&mut s, "source.settings", json!({}));
    assert!(!v.to_string().contains(PASSWORD) && !v.to_string().contains("engine-atscale-token"));
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "atscale", "server": atscale, "clear": true}),
    );
    assert_eq!(listed(&mut s), [row("analysisservices", pump, "basic")]);
}
