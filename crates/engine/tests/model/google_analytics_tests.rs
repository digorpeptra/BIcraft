//! Get data › Google Analytics (G21, G58) through `Session::execute`, against the fake Google
//! Analytics API of `bicraft-webdata` (feature `fake-server`, synthetic facts): the token kept in
//! memory only, the Navigator's properties, fields and the M it writes, preview, load and refresh
//! with `allow_connectors: ["googleanalytics"]`, privacy levels and Data source settings, and the
//! refusals (no token, hostile parameters).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_webdata::fake::google_analytics::{ADMIN_PATH, DATA_PATH, lacking, start_google_analytics};
use bicraft_webdata::fake::{FakeHttp, start};

/// The fake API's token: a synthetic text, never a real one.
const TOKEN: &str = "engine-analytics-synthetic-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session whose Google Analytics requests go to the fake API.
fn session(srv: &FakeHttp) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.google_analytics_roots = Some((srv.url(ADMIN_PATH), srv.url(DATA_PATH)));
    s
}

#[test]
fn google_analytics_from_get_data_to_refresh() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let mut s = session(&srv);
    let browse = json!({"kind": "googleanalytics"});
    // no token in the session (nor, in tests, in the environment): refused before any request
    if bicraft_env::var("BICRAFT_GOOGLE_ANALYTICS_TOKEN").is_err() {
        let e = s.execute("source.navigate", &browse).unwrap_err();
        assert!(
            e.contains("Google Analytics") && e.contains("source.credentials"),
            "{e}"
        );
        assert!(srv.seen().is_empty());
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "googleanalytics", "token": TOKEN}),
    );
    assert_eq!(c["stored"], true, "{c}");
    assert!(!c.to_string().contains(TOKEN));

    // the properties of every account, each to be given its fields
    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["googleanalytics"]));
    let props: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["property"].as_str())
        .collect();
    assert_eq!(props, ["2001", "2002", "2003", "2004"], "{nav}");
    assert!(nav["items"][0]["error"].as_str().unwrap().contains("property"));

    // a property's fields, then the query of a view of two of them
    let fields = run(
        &mut s,
        "source.navigate",
        json!({"kind": "googleanalytics", "property": "2001"}),
    );
    let ids: Vec<&str> = fields["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["id"].as_str())
        .collect();
    assert!(ids.contains(&"date") && ids.contains(&"activeUsers"), "{fields}");
    let view = run(
        &mut s,
        "source.navigate",
        json!({"kind": "googleanalytics", "property": "2001", "dimensions": ["country"], "measures": ["activeUsers"]}),
    );
    let m = view["items"][0]["m"].as_str().unwrap().to_string();
    for want in [
        "Source = GoogleAnalytics.Accounts([Implementation=\"2.0\"])",
        "#\"1001\" = Source{[Id=\"1001\"]}[Data]",
        "#\"2001\" = #\"1001\"{[Id=\"2001\"]}[Data]",
        "Cube.Transform(#\"2001\", {{Cube.AddAndExpandDimensionColumn, \"country\", {\"country\"}, {\"Country\"}}, \
         {Cube.AddMeasureColumn, \"Active users\", \"activeUsers\"}})",
    ] {
        assert!(m.contains(want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("web")).is_err());
    let preview = run(&mut s, "query.preview", p("googleanalytics"));
    // users of a country: the sum over six days and two devices of day × (country index + 1) + device
    assert_eq!(
        preview["rows"],
        json!([["France", 48], ["Japan", 90], ["Brazil", 132]]),
        "{preview}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Users", "m": m}], "allow_connectors": ["googleanalytics"]}),
    );
    let dir = TempDir::new("engine-google-analytics-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Users"], "allow_connectors": ["googleanalytics"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Users"}));
    assert_eq!(rows["rows"][2], json!(["Brazil", 132]), "{rows}");
    assert!(srv.seen().iter().all(|r| !r.target.contains(TOKEN)));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "googleanalytics")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(
        source["functions"],
        json!(["GoogleAnalytics.Accounts"]),
        "{source}"
    );
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "googleanalytics", "source": "GoogleAnalytics", "level": "organizational"}),
    );
    assert_eq!(level["kind"], "googleanalytics", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "googleanalytics", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.google_analytics_credentials.has());
}

#[test]
fn hostile_navigator_params_are_refused() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let mut s = session(&srv);
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "googleanalytics", "token": TOKEN}),
    );
    let huge = "x".repeat(1 << 20);
    for bad in [
        json!({"kind": "googleanalytics", "dimensions": ["date"]}),
        json!({"kind": "googleanalytics", "property": "2001", "dimensions": "date"}),
        json!({"kind": "googleanalytics", "property": "2001", "measures": [7]}),
        json!({"kind": "googleanalytics", "property": "2001", "measures": [huge.clone()]}),
        json!({"kind": "googleanalytics", "property": "2001", "dimensions": ["a\u{0}b"]}),
        json!({"kind": "googleanalytics", "url": "https://example.com/"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    assert!(
        srv.seen().is_empty(),
        "refused before any request: {:?}",
        srv.seen()
    );
    for bad in [
        json!({"kind": "googleanalytics", "property": "9999"}),
        json!({"kind": "googleanalytics", "property": "2001", "dimensions": ["ga:date"]}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    assert!(
        srv.seen().iter().all(|r| !r.path().ends_with(":runReport")),
        "no report ran"
    );
    for bad in [
        json!({"kind": "googleanalytics", "token": huge}),
        json!({"kind": "googleanalytics", "token": ["a"]}),
        json!({"kind": "googleanalytics", "token": "t", "server": "Other"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    // a property of the other kind is refused
    assert!(
        s.execute(
            "source.navigate",
            &json!({"kind": "bigquery", "property": "2001"})
        )
        .is_err()
    );
}

/// A report whose rows Google gathers under `(other)`, or makes from a sample, says so in the preview and at the load.
#[test]
fn a_report_that_google_gathers_or_samples_is_told() {
    let said = json!({"dataLossFromOtherRow": true, "samplingMetadatas": [{"samplesReadCount": "5", "samplingSpaceSize": "9"}]});
    let m = "let Source = GoogleAnalytics.Accounts(), P = Source{[Id=\"1001\"]}[Data]{[Id=\"2001\"]}[Data] in \
             Cube.Transform(P, {{Cube.AddAndExpandDimensionColumn, \"country\", {\"country\"}, {\"Country\"}}})";
    for (said, notes) in [(json!({}), 0), (said, 2)] {
        let srv = start(lacking(TOKEN, said)).unwrap();
        let mut s = session(&srv);
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "googleanalytics", "token": TOKEN}),
        );
        let preview = run(
            &mut s,
            "query.preview",
            json!({"expression": m, "allow_connectors": ["googleanalytics"]}),
        );
        let told = |v: &Value| {
            v.as_array()
                .into_iter()
                .flatten()
                .filter(|t| t.to_string().contains("property 2001"))
                .count()
        };
        assert_eq!(told(&preview["cut"]), notes, "{preview}");
        run(
            &mut s,
            "source.load",
            json!({"tables": [{"name": "Users", "m": m}], "allow_connectors": ["googleanalytics"]}),
        );
        let loaded = run(
            &mut s,
            "model.refresh",
            json!({"tables": ["Users"], "allow_connectors": ["googleanalytics"]}),
        );
        assert_eq!(told(&loaded["warnings"]), notes, "{loaded}");
    }
}
