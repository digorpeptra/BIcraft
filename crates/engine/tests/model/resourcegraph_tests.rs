//! Azure Resource Graph (G21, G58) through `Session::execute`, against the scripted fake endpoint
//! of `bicraft-resourcegraph` (feature `fake-server`): the access token kept in memory only, the
//! Navigator's item and the M it writes, the rows previewed and loaded with
//! `allow_connectors: ["resourcegraph"]`, the session's one source in privacy levels and Data
//! source settings, and the refusals (no token, another connector allowed, a bad scope).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{ResourceGraphSettings, Session};
use bicraft_resourcegraph::fake::{self, Script};

/// The fake endpoint's token: no secret.
const TOKEN: &str = "engine-test-fake-resource-graph-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn script() -> Script {
    let mut sc = Script::new(
        TOKEN,
        &[("name", "string"), ("cores", "integer")],
        vec![
            vec![json!("vm1"), json!(4)],
            vec![json!("vm2"), json!(8)],
            vec![json!("vm3"), Value::Null],
        ],
    );
    sc.page_size = 2;
    sc
}

/// A session that reaches the fake endpoint over plain HTTP.
fn session(url: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Inventory"}));
    s.resourcegraph_settings = Some(ResourceGraphSettings {
        endpoint: url.to_string(),
        encrypt: false,
        ..ResourceGraphSettings::default()
    });
    s
}

#[test]
fn query_from_navigator_to_load() {
    let srv = fake::start(script()).unwrap();
    let mut s = session(&srv.url());
    let browse = json!({
        "kind": "resourcegraph",
        "query": "Resources | project name, cores",
        "scope": "Subscription",
        "subscriptions": "sub-a, sub-b",
        "result_truncated": false,
    });
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("source.sign_in"), "{e}");
    assert!(srv.seen().requests.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "resourcegraph", "token": TOKEN}),
    );
    assert_eq!(
        (c["authentication"].as_str(), c["stored"].as_bool()),
        (Some("token"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.resourcegraph_tokens).contains(TOKEN));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["resourcegraph"]));
    let items = nav["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{nav}");
    assert_eq!(items[0]["columns"], json!(["name", "cores"]), "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(
            "AzureResourceGraph.Query(\"Resources | project name, cores\", \"Subscription\", \"sub-a, sub-b\", null, \
             [resultTruncated = false])"
        ),
        "{m}"
    );
    // two pages, each naming the subscriptions
    let seen = srv.seen().requests;
    assert_eq!(seen.len(), 2);
    assert!(
        seen.iter()
            .all(|r| r.body["subscriptions"] == json!(["sub-a", "sub-b"]))
    );

    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("kusto")).is_err());
    let preview = run(&mut s, "query.preview", p("resourcegraph"));
    assert_eq!(
        preview["rows"],
        json!([["vm1", 4], ["vm2", 8], ["vm3", null]]),
        "{preview}"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "VMs", "m": m}], "allow_connectors": ["resourcegraph"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "VMs"}));
    assert_eq!(folding["connectors"], json!(["resourcegraph"]));
    let dir = TempDir::new("engine-resourcegraph-save");
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("inventory.pbip")}),
    );
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["VMs"], "allow_connectors": ["resourcegraph"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "VMs"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(3), "{rows}");
    assert!(srv.seen().requests.iter().all(|r| r.authorized));

    // the session's one source: its level, its credential, the function that names it
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "resourcegraph", "source": "AzureResourceGraph", "level": "organizational"}),
    );
    assert_eq!(level["kind"], "resourcegraph", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    let found: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "resourcegraph")
        .collect();
    let [source] = found.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(source["privacy"], "organizational", "{source}");
    assert_eq!(
        source["functions"],
        json!(["AzureResourceGraph.Query"]),
        "{source}"
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "resourcegraph", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.resourcegraph_tokens.has());
}

#[test]
fn refusals() {
    let srv = fake::start(script()).unwrap();
    let mut s = session(&srv.url());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "resourcegraph", "token": TOKEN}),
    );
    for bad in [
        json!({"kind": "resourcegraph"}),
        json!({"kind": "resourcegraph", "query": "Resources", "scope": "Resource group"}),
        json!({"kind": "resourcegraph", "query": "Resources", "scope": "Tenant", "subscriptions": "sub-a"}),
        json!({"kind": "resourcegraph", "query": "Resources", "scope": "Management group"}),
        json!({"kind": "resourcegraph", "query": "Resources", "url": "https://management.azure.com"}),
        json!({"kind": "kusto", "server": "help.kusto.windows.net", "scope": "Tenant"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    for bad in [
        json!({"kind": "resourcegraph", "token": TOKEN, "authentication": "key"}),
        json!({"kind": "resourcegraph", "token": "a token with spaces"}),
        json!({"kind": "resourcegraph", "token": TOKEN, "server": "x"}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(TOKEN), "{e}");
    }
    let e = s
        .execute("source.sign_in", &json!({"kind": "resourcegraph", "server": "x"}))
        .unwrap_err();
    assert!(e.contains("does not apply"), "{e}");
    assert!(srv.seen().requests.is_empty());
    // without the connector allowed, the query is refused before any request
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": "AzureResourceGraph.Query(\"Resources\")"}),
        )
        .unwrap_err();
    assert!(e.contains("AzureResourceGraph.Query"), "{e}");
    assert!(srv.seen().requests.is_empty());
}
