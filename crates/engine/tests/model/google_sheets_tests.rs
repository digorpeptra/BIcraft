//! Get data › Google Sheets (G21, G58) through `Session::execute`, against the fake Google Drive
//! of `bicraft-webdata` (feature `fake-server`) exporting a workbook this test writes: the token
//! kept in memory only, the Navigator's sheets and the M it writes, preview, load and refresh
//! with `allow_connectors: ["googlesheets"]`, privacy levels and Data source settings, and the
//! refusals (no token, another URL, hostile parameters).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_webdata::fake::{self, FakeHttp, GOOGLE_SHEET_ID};

/// The fake Drive's token: a synthetic text, never a real one.
const TOKEN: &str = "engine-sheets-synthetic-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A workbook with one sheet `Orders`: headers, then numbers.
fn workbook() -> Vec<u8> {
    fake::workbook(&[("Orders", &[&["id", "qty"], &["1", "3"], &["2", "5"]])]).unwrap()
}

/// A session whose Google Sheets exports go to the fake Drive.
fn session(srv: &FakeHttp) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.google_sheets_api_root = Some(srv.url("/drive/v3/"));
    s
}

fn sheet_url() -> String {
    format!("https://docs.google.com/spreadsheets/d/{GOOGLE_SHEET_ID}/edit#gid=0")
}

#[test]
fn google_sheets_from_get_data_to_refresh() {
    let srv = fake::start_google_drive(workbook(), TOKEN).unwrap();
    let mut s = session(&srv);
    let browse = json!({"kind": "googlesheets", "url": sheet_url()});
    // no token in the session (nor, in tests, in the environment): refused before any request
    if bicraft_env::var("BICRAFT_GOOGLE_SHEETS_TOKEN").is_err() {
        let e = s.execute("source.navigate", &browse).unwrap_err();
        assert!(
            e.contains("Google Sheets") && e.contains("source.credentials"),
            "{e}"
        );
        assert!(srv.seen().is_empty());
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "googlesheets", "token": TOKEN}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("googlesheets"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["googlesheets"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Orders"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    // an M text literal writes `#` as `#(#)`
    let literal = sheet_url().replace('#', "#(#)");
    let source = format!("Source = GoogleSheets.Contents(\"{literal}\")");
    for want in [
        source.as_str(),
        "Orders_Sheet = Source{[Item=\"Orders\",Kind=\"Sheet\"]}[Data]",
        "Table.PromoteHeaders(Orders_Sheet, [PromoteAllScalars=true])",
        "Table.TransformColumnTypes(",
    ] {
        assert!(m.contains(want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("web")).is_err());
    let preview = run(&mut s, "query.preview", p("googlesheets"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["googlesheets"]}),
    );
    let dir = TempDir::new("engine-google-sheets-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["googlesheets"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    assert!(srv.seen().iter().all(|r| !r.target.contains(TOKEN)));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "googlesheets")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(source["source"], sheet_url(), "{source}");
    assert_eq!(source["functions"], json!(["GoogleSheets.Contents"]), "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "googlesheets", "source": sheet_url(), "level": "private"}),
    );
    assert_eq!(level["kind"], "googlesheets", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "googlesheets", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.google_sheets_credentials.has());
}

#[test]
fn other_urls_and_hostile_params_are_refused() {
    let srv = fake::start_google_drive(workbook(), TOKEN).unwrap();
    let mut s = session(&srv);
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "googlesheets", "token": TOKEN}),
    );
    let huge = "x".repeat(1 << 20);
    for bad in [
        json!({"kind": "googlesheets", "url": "https://docs.google.com/document/d/abc/edit"}),
        json!({"kind": "googlesheets", "url": "http://docs.google.com/spreadsheets/d/abc"}),
        json!({"kind": "googlesheets", "url": format!("https://docs.google.com/spreadsheets/d/{huge}")}),
        json!({"kind": "googlesheets", "url": "https://docs.google.com/spreadsheets/d/a\u{0}b"}),
        json!({"kind": "googlesheets", "url": 7}),
        json!({"kind": "googlesheets"}),
        json!({"kind": "googlesheets", "url": sheet_url(), "server": "x"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    for bad in [
        json!({"kind": "googlesheets", "token": huge}),
        json!({"kind": "googlesheets", "token": ["a"]}),
        json!({"kind": "googlesheets", "token": "t", "url": "https://example.com/"}),
        json!({"kind": "googlesheets", "source": "https://docs.google.com/document/d/x", "level": "private"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    assert!(
        s.execute(
            "source.privacy",
            &json!({"kind": "googlesheets", "source": "https://example.com/x", "level": "private"})
        )
        .is_err()
    );
    // nothing reached the fake Drive
    assert!(srv.seen().is_empty(), "{:?}", srv.seen());
}
