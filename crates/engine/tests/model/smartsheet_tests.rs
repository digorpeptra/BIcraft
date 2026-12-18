//! Smartsheet (G21) through `Session::execute`, against the fake Smartsheet API of
//! `bicraft-webdata` (feature `fake-server`, synthetic sheets): the token kept in memory only,
//! the Navigator's workspaces, sheets and reports and the M it writes, preview, load and refresh
//! with `allow_connectors: ["smartsheet"]`, privacy levels and Data source settings, and the
//! refusals (no token, hostile parameters).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_webdata::fake::FakeHttp;
use bicraft_webdata::fake::smartsheet::{EU_PATH, US_PATH, start_smartsheet};

/// The fake API's token: a synthetic text, never a real one.
const TOKEN: &str = "engine-smartsheet-synthetic-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session whose Smartsheet requests go to the fake API.
fn session(srv: &FakeHttp) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Plans"}));
    s.smartsheet_roots = Some((srv.url(US_PATH), srv.url(EU_PATH)));
    s
}

fn item<'a>(nav: &'a Value, name: &str) -> &'a Value {
    nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == name)
        .unwrap_or_else(|| panic!("no item {name}: {nav}"))
}

#[test]
fn smartsheet_from_navigator_to_refresh() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let mut s = session(&srv);
    let browse = json!({"kind": "smartsheet", "region": "EU"});
    // no token in the session (nor, in tests, in the environment): refused before any request
    if bicraft_env::var("BICRAFT_SMARTSHEET_TOKEN").is_err() {
        let e = s.execute("source.navigate", &browse).unwrap_err();
        assert!(
            e.contains("Smartsheet") && e.contains("source.credentials"),
            "{e}"
        );
        assert!(srv.seen().is_empty());
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "smartsheet", "token": TOKEN}),
    );
    assert_eq!(c["stored"], true, "{c}");
    assert!(!c.to_string().contains(TOKEN));

    // the root: the workspaces to open, then every sheet and report
    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["smartsheet"]));
    let names: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "Operations",
            "Operations",
            "Sheets › Tasks",
            "Sheets › Budget",
            "Sheets › Big",
            "Sheets › Busy",
            "Reports › Open tasks"
        ],
        "{nav}"
    );
    assert_eq!(nav["items"][0]["within"], json!(["9001"]));
    assert!(srv.seen().iter().all(|r| r.path().starts_with(EU_PATH)));
    // a workspace's items, each sheet with the query that reaches it level by level
    let ws = run(
        &mut s,
        "source.navigate",
        json!({"kind": "smartsheet", "region": "EU", "within": ["9001"]}),
    );
    assert_eq!(item(&ws, "Plans")["within"], json!(["9001", "7001"]));
    let m = item(&ws, "Tasks")["m"].as_str().unwrap().to_string();
    for want in [
        "Source = SmartsheetGlobal.Contents(\"EU\")",
        "Operations = Source{[Id=\"9001\"]}[Data]",
        "Tasks = Operations{[Id=\"5001\"]}[Data]",
    ] {
        assert!(m.contains(want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("web")).is_err());
    let preview = run(&mut s, "query.preview", p("smartsheet"));
    assert_eq!(preview["rows"][0][0], "Write plan", "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Tasks", "m": m}], "allow_connectors": ["smartsheet"]}),
    );
    let dir = TempDir::new("engine-smartsheet-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("plans.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Tasks"], "allow_connectors": ["smartsheet"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Tasks"}));
    assert_eq!(rows["rows"][2][0], "Ship", "{rows}");
    assert!(srv.seen().iter().all(|r| !r.target.contains(TOKEN)));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "smartsheet")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(source["source"], "Smartsheet", "{source}");
    assert_eq!(
        source["functions"],
        json!(["SmartsheetGlobal.Contents"]),
        "{source}"
    );
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "smartsheet", "source": "Smartsheet", "level": "organizational"}),
    );
    assert_eq!(level["kind"], "smartsheet", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "smartsheet", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.smartsheet_credentials.has());
}

#[test]
fn hostile_navigator_params_are_refused() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let mut s = session(&srv);
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "smartsheet", "token": TOKEN}),
    );
    let huge = "9".repeat(1 << 20);
    let deep: Vec<String> = (0..100).map(|i| i.to_string()).collect();
    for bad in [
        json!({"kind": "smartsheet", "region": "AU"}),
        json!({"kind": "smartsheet", "region": 7}),
        json!({"kind": "smartsheet", "within": "9001"}),
        json!({"kind": "smartsheet", "within": [9001]}),
        json!({"kind": "smartsheet", "within": [huge.clone()]}),
        json!({"kind": "smartsheet", "within": ["90/01"]}),
        json!({"kind": "smartsheet", "within": deep}),
        json!({"kind": "smartsheet", "within": ["9001", "sheets"]}),
        json!({"kind": "smartsheet", "url": "https://example.com/"}),
        json!({"kind": "web", "region": "US"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    assert!(
        srv.seen().is_empty(),
        "refused before any request: {:?}",
        srv.seen()
    );
    for bad in [
        json!({"kind": "smartsheet", "token": huge}),
        json!({"kind": "smartsheet", "token": ["a"]}),
        json!({"kind": "smartsheet", "token": "t", "server": "Other"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
}
