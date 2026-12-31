//! Get data › Web and OData feed (lot 11) through `Session::execute`, against the in-process
//! test HTTP server of `bicraft-webdata` (feature `fake-server`; never the internet): the
//! Navigator's items, preview and load with `allow_connectors: ["web"]` / `["odata"]`, refresh,
//! PBIP and PBIX round trips, and the refusals (readers, server mode without network, web pages).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{ServerConfig, Session};
use bicraft_webdata::fake::{self, FakeHttp};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s
}

fn shop() -> FakeHttp {
    fake::start_shop().unwrap()
}

fn files_text(dir: &std::path::Path) -> String {
    let mut texts = String::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                texts.push_str(&String::from_utf8_lossy(&std::fs::read(&p).unwrap()));
            }
        }
    }
    texts
}

#[test]
fn web_json_navigator_preview_load_refresh_and_pbip_round_trip() {
    let srv = shop();
    let mut s = session();
    let url = srv.url("/data.json");
    let nav = run(&mut s, "source.navigate", json!({"kind": "web", "url": url}));
    assert_eq!(nav["kind"], "web");
    assert_eq!(nav["allow_connectors"], json!(["web"]));
    let items = nav["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{nav}");
    assert_eq!(items[0]["name"], "data");
    assert_eq!(items[0]["kind"], "List");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("Json.Document(Web.Contents(\"{url}\"))")),
        "{m}"
    );
    assert!(m.contains("Table.FromRecords(Source)"), "{m}");
    assert!(m.contains("Table.TransformColumnTypes"), "{m}");

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["web"]}),
    );
    assert_eq!(
        preview["rows"],
        json!([[1, "Ann", 9.5], [2, "Bob", 7]]),
        "{preview}"
    );
    // without the connector nothing is read
    assert!(s.execute("query.preview", &json!({"expression": m})).is_err());

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "People", "m": m}], "allow_connectors": ["web"]}),
    );
    let dir = TempDir::new("engine-web-save");
    let path = dir.join("shop.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["People"], "allow_connectors": ["web"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "People"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    run(&mut s, "file.save", json!({}));
    assert!(files_text(dir.path()).contains("Web.Contents("));
    // reopened: the query and the refreshed rows are there
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    let rows = run(&mut again, "table.rows", json!({"table": "People"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
}

#[test]
fn web_csv_lists_as_a_text_file() {
    let srv = shop();
    let mut s = session();
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "web", "url": srv.url("/data.csv")}),
    );
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(m.contains("Csv.Document(Web.Contents("), "{m}");
    assert!(m.contains("Table.PromoteHeaders"), "{m}");
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["web"]}),
    );
    assert_eq!(preview["rows"], json!([[1, "Ann"], [2, "Bob"]]), "{preview}");
}

#[test]
fn odata_navigator_preview_load_and_pbix_round_trip() {
    let srv = shop();
    let mut s = session();
    let url = srv.url("/odata/");
    let nav = run(&mut s, "source.navigate", json!({"kind": "odata", "url": url}));
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Products", "Categories"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("OData.Feed(\"{url}\", null, [Implementation=\"2.0\"])")),
        "{m}"
    );
    assert!(
        m.contains(r#"Products_table = Source{[Name="Products",Signature="table"]}[Data]"#),
        "{m}"
    );

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 3, "allow_connectors": ["odata"]}),
    );
    let cols: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(cols, ["ID", "Name", "Price", "InStock", "Released"]);
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(3), "{preview}");
    // the preview's first rows fold into $top
    let tops: Vec<String> = srv
        .seen()
        .iter()
        .filter(|r| r.path() == "/odata/Products")
        .map(|r| r.decoded())
        .collect();
    assert!(tops.iter().any(|t| t.contains("$top=4")), "{tops:?}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Products", "m": m}], "allow_connectors": ["odata"]}),
    );
    // saved as a PBIX without rows (Desktop loads them on refresh), refreshed (every page
    // read through the nextLinks), saved again: the PBIX carries the rows
    let dir = TempDir::new("engine-odata-pbix");
    let path = dir.join("shop.pbix");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "empty_tables": true}),
    );
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Products"], "allow_connectors": ["odata"]}),
    );
    run(&mut s, "file.save", json!({}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    let rows = run(&mut again, "table.rows", json!({"table": "Products"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(5), "{rows}");
    let parts = run(&mut again, "table.get", json!({"name": "Products"}));
    assert!(parts.to_string().contains("OData.Feed("), "{parts}");
}

/// An entity set with navigation, complex, collection and duration properties loads from the
/// Navigator with the columns it loaded before they were read (G69) and its durations, says
/// which it left out, and refreshes without a navigation request; the editor's preview still
/// shows them. The Navigator lists the service's tables and its singleton, not its functions.
#[test]
fn odata_entity_set_with_navigation_loads_and_names_what_it_left_out() {
    let srv = shop();
    let mut s = session();
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "odata", "url": srv.url("/sales/")}),
    );
    let names: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(names, ["Customers", "Orders", "Me"]);
    // the singleton is a table of one row, without its nested values
    let me = nav["items"][2]["m"].as_str().unwrap().to_string();
    let one = run(
        &mut s,
        "query.preview",
        json!({"expression": me, "limit": 3, "allow_connectors": ["odata"]}),
    );
    let cols: Vec<&str> = one["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(cols, ["ID", "Name", "Wait"], "{one}");
    assert_eq!(one["rows"].as_array().map(Vec::len), Some(1), "{one}");
    let m = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "Customers")
        .and_then(|i| i["m"].as_str())
        .unwrap()
        .to_string();
    // the editor's preview shows them, unread
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 3, "allow_connectors": ["odata"]}),
    );
    let cols: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(
        cols,
        [
            "ID", "Name", "Address", "Tags", "Visits", "Wait", "Orders", "Manager"
        ]
    );
    let first = preview["rows"][0].to_string();
    assert!(
        first.contains("[Table]") && first.contains("[Record]") && first.contains("[List]"),
        "{preview}"
    );
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Customers", "m": m}], "allow_connectors": ["odata"]}),
    );
    let warnings = loaded["tables"][0]["warnings"].to_string();
    for c in ["Address", "Tags", "Visits", "Orders", "Manager"] {
        assert!(warnings.contains(c), "{loaded}");
    }
    // a duration column loads (as a decimal number of days)
    assert!(!warnings.contains("Wait"), "{loaded}");
    let dir = TempDir::new("engine-odata-nav");
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("sales.pbix"), "empty_tables": true}),
    );
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Customers"], "allow_connectors": ["odata"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Customers"}));
    let columns: Vec<&str> = rows["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(columns, ["ID", "Name", "Wait"]);
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(3), "{rows}");
    assert!(
        srv.seen().iter().all(|r| !r.path().contains("Customers(")),
        "no navigation request"
    );
}

#[test]
fn refusals() {
    let srv = shop();
    let mut s = session();
    // a web page is not read
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "web", "url": srv.url("/page.html")}),
        )
        .unwrap_err();
    assert!(e.contains("HTML"), "{e}");
    for p in [
        json!({"kind": "web"}),
        json!({"kind": "web", "url": "ftp://example.com/x"}),
        json!({"kind": "odata", "url": srv.url("/odata/"), "path": "x"}),
        json!({"url": srv.url("/data.json")}),
    ] {
        assert!(s.execute("source.navigate", &p).is_err(), "{p}");
    }
    // a 404 says so
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "web", "url": srv.url("/missing")}),
        )
        .unwrap_err();
    assert!(e.contains("404"), "{e}");

    let p = json!({"kind": "odata", "url": srv.url("/odata/")});
    assert!(s.reader_check("source.navigate", &p).is_err());
    let before = srv.seen().len();
    let dir = TempDir::new("engine-web-server");
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = server.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    let e = server
        .execute(
            "query.preview",
            &json!({"expression": "Web.Contents(\"http://127.0.0.1:9/\")", "allow_connectors": ["web"]}),
        )
        .unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().len(), before);
}

/// Get data › Common Data Service (legacy): the Navigator's entity sets through the OData
/// connector with the environment's Microsoft Entra token (here an organizational account's
/// token stored by source.credentials), a preview with its `_display` labels, Data source
/// settings, and the refusal without a sign-in.
#[test]
fn dataverse_legacy_navigator_needs_a_sign_in_then_lists_and_previews() {
    let srv = fake::start_dynamics().unwrap();
    let mut s = session();
    let url = srv.url("/");
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "dataverse_legacy", "url": url}),
        )
        .unwrap_err();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    assert!(srv.seen().is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": url, "authentication": "organizational", "token": fake::DV_TOKEN}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "dataverse_legacy", "url": url}),
    );
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["accounts", "contacts"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(r#"entities = Source{[Group="entities"]}[Data]"#),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 5, "allow_connectors": ["odata"]}),
    );
    assert!(preview.to_string().contains("Inactive"), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Accounts", "m": m}], "allow_connectors": ["odata"]}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    assert!(settings.to_string().contains("Cds.Entities"), "{settings}");
}

/// Business Central on premises through source.navigate (`kind: business_central_onprem`): refused
/// before any request without a Basic credential, then the company's web services, a preview, a
/// load and Data source settings, each query over its own function.
#[test]
fn business_central_onprem_navigator_needs_basic_then_lists_previews_and_loads() {
    let srv = fake::start_dynamics().unwrap();
    let mut s = session();
    let url = srv.url("/nav/BC/ODataV4/");
    let params = json!({"kind": "business_central_onprem", "url": url, "company": fake::NAV_COMPANY});
    let e = s.execute("source.navigate", &params).unwrap_err();
    assert!(e.contains("Basic only"), "{e}");
    assert!(srv.seen().is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": url, "authentication": "basic", "user": fake::NAV_USER, "password": fake::NAV_KEY}),
    );
    let nav = run(&mut s, "source.navigate", params);
    assert_eq!(nav["kind"], "business_central_onprem");
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Customer", "SalesTotals"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("Dynamics365BusinessCentralOnPremises.Contents("),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 5, "allow_connectors": ["odata"]}),
    );
    assert!(preview.to_string().contains("Trey Research"), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Customers", "m": m}], "allow_connectors": ["odata"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "Customers"}));
    assert_eq!(folding["connectors"], json!(["odata"]));
    let settings = run(&mut s, "source.settings", json!({})).to_string();
    assert!(
        settings.contains("Dynamics365BusinessCentralOnPremises.Contents"),
        "{settings}"
    );
    assert!(!settings.contains(fake::NAV_KEY));
}

/// Get data › Dynamics NAV through source.navigate: refused before any request without a Basic
/// credential, then the company's web services, a preview and Data source settings.
#[test]
fn dynamics_nav_navigator_needs_basic_then_lists_and_previews() {
    let srv = fake::start_dynamics().unwrap();
    let mut s = session();
    let url = srv.url("/nav/BC/ODataV4/");
    let params = json!({"kind": "dynamics_nav", "url": url, "company": fake::NAV_COMPANY});
    let e = s.execute("source.navigate", &params).unwrap_err();
    assert!(e.contains("Basic only"), "{e}");
    assert!(srv.seen().is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": url, "authentication": "basic", "user": fake::NAV_USER, "password": fake::NAV_KEY}),
    );
    let nav = run(&mut s, "source.navigate", params);
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Customer", "SalesTotals"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 5, "allow_connectors": ["odata"]}),
    );
    assert!(preview.to_string().contains("Trey Research"), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Customers", "m": m}], "allow_connectors": ["odata"]}),
    );
    // the loaded query names the connector it needs
    let folding = run(&mut s, "query.folding", json!({"name": "Customers"}));
    assert_eq!(folding["connectors"], json!(["odata"]));
    let settings = run(&mut s, "source.settings", json!({}));
    assert!(
        settings.to_string().contains("DynamicsNav.Contents"),
        "{settings}"
    );
    assert!(!settings.to_string().contains(fake::NAV_KEY));
    // Business Central's own parameters reach its Navigator too (refused there for want of a
    // sign-in, before any request)
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "business_central", "environment": "Production", "company": "CRONUS"}),
        )
        .unwrap_err();
    assert!(e.contains("Microsoft Entra"), "{e}");
}

/// Microsoft Outlook Calendar through source.navigate (`kind: outlook_calendar`): the flat view is
/// one item, the call itself; listing the calendars is refused before any request without a
/// Microsoft Entra token for Microsoft Graph; an unknown column view is refused by name.
#[test]
fn outlook_calendar_navigator_needs_a_sign_in() {
    let mut s = session();
    let flat = run(
        &mut s,
        "source.navigate",
        json!({"kind": "outlook_calendar", "hierarchical": false, "column_view": "All"}),
    );
    assert_eq!(flat["allow_connectors"], json!(["odata"]));
    assert_eq!(flat["source"], "https://graph.microsoft.com/");
    let items = flat["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "Events");
    let m = items[0]["m"].as_str().unwrap();
    assert!(
        m.contains("MicrosoftGraphCalendar.Contents([HierarchicalNavigation = false, ColumnView = \"All\"])"),
        "{m}"
    );
    let e = s
        .execute("source.navigate", &json!({"kind": "outlook_calendar"}))
        .unwrap_err();
    assert!(
        e.contains("Microsoft Entra") && e.contains("graph.microsoft.com"),
        "{e}"
    );
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "outlook_calendar", "column_view": "Some"}),
        )
        .unwrap_err();
    assert!(e.contains("column_view"), "{e}");
}

/// The Intune Data Warehouse (v2) through source.navigate (`kind: intune`): refused before any
/// request without a Microsoft Entra token, then the feed's entity collections, a preview read
/// across pages, a load and Data source settings (the token never shown).
#[test]
fn intune_navigator_needs_a_sign_in_then_lists_previews_and_loads() {
    let srv = fake::start_intune().unwrap();
    let mut s = session();
    let url = srv.url(&format!("{}?api-version=v1.0", fake::INTUNE_FEED));
    let params = json!({"kind": "intune", "url": url, "max_history_days": 30});
    let e = s.execute("source.navigate", &params).unwrap_err();
    assert!(e.contains("Microsoft Entra"), "{e}");
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "intune", "url": url, "max_history_days": 8}),
        )
        .unwrap_err();
    assert!(e.contains("max_history_days"), "{e}");
    assert!(srv.seen().is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": srv.url(fake::INTUNE_FEED), "authentication": "organizational", "token": fake::INTUNE_TOKEN}),
    );
    let nav = run(&mut s, "source.navigate", params);
    assert_eq!(nav["kind"], "intune");
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["dates", "devices"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("IntuneV2.Contents(") && m.contains("[maxHistoryDays = 30]"),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 10, "allow_connectors": ["odata"]}),
    );
    assert!(preview.to_string().contains("20250105"), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Dates", "m": m}], "allow_connectors": ["odata"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "Dates"}));
    assert_eq!(folding["connectors"], json!(["odata"]));
    let settings = run(&mut s, "source.settings", json!({})).to_string();
    assert!(settings.contains("IntuneV2.Contents"), "{settings}");
    assert!(!settings.contains(fake::INTUNE_TOKEN));
}

/// SIS-CC SDMX through source.navigate (`kind: sdmx`): a display format other than Learn's three
/// is refused before any request, an SDMX-ML answer at Connect; a data query is one item named
/// after its dataflow, whose `SDMX.Contents(url, option, language)` call previews in the language
/// asked and loads.
#[test]
fn sdmx_navigator_gives_the_call_as_one_item_previews_and_loads() {
    use bicraft_webdata::fake::sdmx::{DATA_PATH, XML_PATH, start_sdmx};
    let srv = start_sdmx().unwrap();
    let mut s = session();
    let url = srv.url(DATA_PATH);
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "sdmx", "url": url, "option": "Show everything"}),
        )
        .unwrap_err();
    assert!(e.contains("Show codes only"), "{e}");
    assert!(srv.seen().is_empty());
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "sdmx", "url": srv.url(XML_PATH), "option": "Show codes only"}),
        )
        .unwrap_err();
    assert!(e.contains("SDMX-CSV") || e.contains("DATAFLOW"), "{e}");
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "sdmx", "url": url, "option": "Show labels only", "language": "fr"}),
    );
    assert_eq!(nav["allow_connectors"], json!(["sdmx"]));
    let items = nav["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["name"], "PRICES");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("SDMX.Contents(\"{url}\", \"Show labels only\", \"fr\")")),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 10, "allow_connectors": ["sdmx"]}),
    );
    assert!(preview.to_string().contains("Fréquence"), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "PRICES", "m": m}], "allow_connectors": ["sdmx"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "PRICES"}));
    assert_eq!(folding["connectors"], json!(["sdmx"]));
}

/// Cognite Data Fusion (OData) through source.navigate (`kind: cognite`): refused before any
/// request without a Microsoft Entra token, then the project service's entity sets at the URL
/// built from the project and the CDF API URL, a preview read across pages and a load run by the
/// OData connector (the token never shown).
#[test]
fn cognite_navigator_needs_a_sign_in_then_lists_previews_and_loads() {
    let srv = fake::start_cognite().unwrap();
    let mut s = session();
    let environment = srv.url("/20230821");
    let params = json!({"kind": "cognite", "project": fake::COGNITE_PROJECT, "environment": environment});
    let e = s.execute("source.navigate", &params).unwrap_err();
    assert!(e.contains("Microsoft Entra"), "{e}");
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "cognite", "project": "publicdata?$filter=Id eq 1", "environment": environment}),
        )
        .unwrap_err();
    assert!(e.contains("custom OData queries"), "{e}");
    assert!(srv.seen().is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": srv.url("/odata"), "authentication": "organizational", "token": fake::COGNITE_TOKEN}),
    );
    let nav = run(&mut s, "source.navigate", params);
    assert_eq!(nav["kind"], "cognite");
    assert_eq!(nav["allow_connectors"], json!(["odata"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Assets", "Events"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains("Cognite.Contents("), "{m}");
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 10, "allow_connectors": ["odata"]}),
    );
    assert!(preview.to_string().contains("Pump 2"), "{preview}");
    assert!(
        srv.seen()
            .iter()
            .all(|r| r.path().starts_with("/odata/20230821/projects/publicdata")),
        "the version segment of the CDF API URL is the service's"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Assets", "m": m}], "allow_connectors": ["odata"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "Assets"}));
    assert_eq!(folding["connectors"], json!(["odata"]));
    let settings = run(&mut s, "source.settings", json!({})).to_string();
    assert!(!settings.contains(fake::COGNITE_TOKEN));
}

/// G1239: a preview evaluates its query several times, and sends each web call once, a failed one too.
#[test]
fn one_preview_sends_each_web_call_once() {
    let srv = shop();
    let calls = |m: String| {
        let before = srv.seen().len();
        let mut s = session();
        let p = json!({"expression": m, "allow_connectors": ["web"], "explain": true});
        let answer = s.execute("query.preview", &p);
        (srv.seen().len() - before, answer)
    };
    let (n, answer) = calls(format!(
        "Json.Document(Web.Contents(\"{}\"))",
        srv.url("/nothing-here")
    ));
    assert_eq!(n, 1, "{answer:?}");
    // a step after the reading fails
    let m = format!(
        "let Source = Json.Document(Web.Contents(\"{}\")), T = Table.FromRecords(Source), \
         R = Table.RenameColumns(T, {{{{\"Nobody\", \"x\"}}}}) in R",
        srv.url("/data.json")
    );
    let (n, answer) = calls(m);
    assert_eq!(n, 1, "{answer:?}");
    assert!(answer.unwrap()["error"]["message"].is_string());
}
