//! Delta Sharing (G21) through `Session::execute`, against the scripted fake sharing server of
//! `bicraft-deltasharing` (feature `fake-server`): the bearer token kept in memory only, the
//! Navigator's tables and the M they write, a table read across its Parquet files (partition
//! column included) and loaded with `allow_connectors: ["deltasharing"]`, the row limit option,
//! privacy levels keyed by the server's URL, Data source settings, and the refusals (no token, a
//! wrong token never shown, OIDC, another connector allowed).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_deltasharing::fake::{self, FakeServer, File, Script, Table};
use bicraft_engine::{DeltaSharingSettings, Session};
use bicraft_parquet::write;

// the fake server's token only
const TOKEN: &str = "fake-delta-sharing-engine-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn orders_file(name: &str, ids: &[i64]) -> File {
    let bytes = write::File::new()
        .column(write::Column::int64("Id", ids.iter().map(|i| Some(*i)).collect()))
        .column(write::Column::double(
            "Amount",
            ids.iter().map(|i| Some(*i as f64 * 10.0)).collect(),
        ))
        .to_bytes();
    File::new(name, bytes)
}

fn server() -> FakeServer {
    let orders = Table::new(
        "sales",
        "eu",
        "orders",
        &[("Id", "long"), ("Region", "string"), ("Amount", "double")],
    )
    .partitioned_by("Region")
    .file(orders_file("a.parquet", &[1, 2]).partition("Region", Some("North")))
    .file(orders_file("b.parquet", &[3]).partition("Region", Some("South")));
    let mut sc = Script::new(
        TOKEN,
        vec![orders, Table::new("hr", "people", "staff", &[("Id", "long")])],
    );
    sc.page_size = 1;
    fake::start(sc).unwrap()
}

/// A session that reaches the fake server over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.deltasharing_settings = Some(DeltaSharingSettings {
        encrypt: false,
        ..DeltaSharingSettings::default()
    });
    s
}

#[test]
fn shares_to_tables_from_navigator_to_load() {
    let srv = server();
    let url = srv.endpoint();
    let mut s = session();
    let e = s
        .execute("source.navigate", &json!({"kind": "deltasharing", "url": url}))
        .unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().requests.is_empty());

    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "deltasharing", "url": format!("{url}/"), "token": TOKEN}),
    );
    assert_eq!(
        (c["url"].as_str(), c["stored"].as_bool()),
        (Some(url.as_str()), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.deltasharing_tokens).contains(TOKEN));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "deltasharing", "url": url}),
    );
    assert_eq!(nav["allow_connectors"], json!(["deltasharing"]));
    let names: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(names, ["sales.eu.orders", "hr.people.staff"], "{nav}");
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("DeltaSharing.Contents(\"{url}\")")) && m.contains("Kind=\"Share\""),
        "{m}"
    );
    let one = run(
        &mut s,
        "source.navigate",
        json!({"kind": "deltasharing", "url": url, "share": "hr"}),
    );
    assert_eq!(one["items"].as_array().map(Vec::len), Some(1), "{one}");

    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("amazons3")).is_err());
    let preview = run(&mut s, "query.preview", p("deltasharing"));
    let rows = preview["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "{preview}");
    assert!(rows[2].to_string().contains("South"), "{preview}");

    // the row limit option
    let limited = m.replace(
        &format!("DeltaSharing.Contents(\"{url}\")"),
        &format!("DeltaSharing.Contents(\"{url}\", [rowLimitHint = 2])"),
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": limited, "allow_connectors": ["deltasharing"]}),
    );
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["deltasharing"]}),
    );
    let dir = TempDir::new("engine-deltasharing-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["deltasharing"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(3), "{rows}");
    let seen = srv.seen().requests;
    assert!(seen.iter().all(|r| r.authorized), "{seen:?}");
    assert!(
        seen.iter()
            .filter(|r| r.path.starts_with("/files/"))
            .all(|r| !r.bearer)
    );

    // the server's privacy level and its token in Data source settings
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "deltasharing", "source": url, "level": "organizational"}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "deltasharing")
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(
        (row["applies"].as_str(), row["credential"].as_str()),
        (Some("organizational"), Some("token")),
        "{row}"
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "deltasharing", "url": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}

#[test]
fn refusals_name_no_token() {
    const WRONG: &str = "wrong-delta-sharing-engine-token";
    let srv = server();
    let url = srv.endpoint();
    let mut s = session();
    for bad in [
        json!({"kind": "deltasharing", "url": url, "token": TOKEN, "authentication": "oidc"}),
        json!({"kind": "deltasharing", "url": "sharing.example.com", "token": TOKEN}),
        json!({"kind": "deltasharing", "url": url, "token": ""}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(TOKEN), "{e}");
    }
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "deltasharing", "url": url, "token": TOKEN, "authentication": "oidc"}),
        )
        .unwrap_err();
    assert!(e.contains("OIDC"), "{e}");
    // a query whose connector is not allowed is refused before any request
    let expr = format!("DeltaSharing.Contents(\"{url}\"){{[Name=\"hr\",Kind=\"Share\"]}}[Data]");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "deltasharing", "url": url, "token": WRONG}),
    );
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": expr, "allow_connectors": []}),
        )
        .unwrap_err();
    assert!(!e.contains(WRONG), "{e}");
    assert!(srv.seen().requests.is_empty());
    // a wrong token: refused by the server, which repeats it, and never shown
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": expr, "allow_connectors": ["deltasharing"]}),
        )
        .unwrap_err();
    assert!(e.contains("401") && !e.contains(WRONG), "{e}");
}
