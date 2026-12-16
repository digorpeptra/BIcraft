//! FHIR (G21) through `Session::execute`, against the scripted fake FHIR server of `bicraft-fhir`
//! (feature `fake-server`): the organizational account's token kept in memory only, the
//! Navigator's resource types and the M they write, a search query, a resource type previewed
//! and loaded with `allow_connectors: ["fhir"]`, privacy levels keyed by the server's URL, Data
//! source settings, anonymous access, and the refusals (an authentication kind Learn does not
//! list, a search query with a host, a wrong token never shown, another connector allowed).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{FhirSettings, Session};
use bicraft_fhir::fake::{self, FakeServer, Script};

// the fake server's token only
const TOKEN: &str = "fake-fhir-engine-organizational-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn server(token: Option<&str>) -> FakeServer {
    let resources = vec![
        json!({"resourceType": "Patient", "id": "a", "gender": "female", "name": [{"family": "Doe"}]}),
        json!({"resourceType": "Patient", "id": "b", "gender": "male"}),
        json!({"resourceType": "Patient", "id": "c", "gender": "female"}),
        json!({"resourceType": "Observation", "id": "o", "subject": {"reference": "Patient/a"}}),
    ];
    let mut sc = Script::new(token, &["Patient", "Observation"], resources);
    sc.page_size = 2;
    fake::start(sc).unwrap()
}

/// A session that reaches the fake server over plain HTTP, with the server's page size.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Clinic"}));
    s.fhir_settings = Some(FhirSettings {
        encrypt: false,
        page_size: None,
        ..FhirSettings::default()
    });
    s
}

#[test]
fn resource_types_from_navigator_to_load() {
    let srv = server(Some(TOKEN));
    let url = srv.url();
    let mut s = session();
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "fhir", "url": format!("{url}/"), "authentication": "organizational", "token": TOKEN}),
    );
    assert_eq!(
        (c["url"].as_str(), c["stored"].as_bool()),
        (Some(url.as_str()), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.fhir_tokens).contains(TOKEN));

    let nav = run(&mut s, "source.navigate", json!({"kind": "fhir", "url": url}));
    assert_eq!(nav["allow_connectors"], json!(["fhir"]));
    let names: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(names, ["Patient", "Observation"], "{nav}");
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("Fhir.Contents(\"{url}\", null)"))
            && m.contains("Source{[Name=\"Patient\"]}[Data]"),
        "{m}"
    );

    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("deltasharing")).is_err());
    let preview = run(&mut s, "query.preview", p("fhir"));
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(3), "{preview}");
    assert!(preview.to_string().contains("Patient/c"), "{preview}");

    // a search query: its type alone, the search sent as written
    let one = run(
        &mut s,
        "source.navigate",
        json!({"kind": "fhir", "url": url, "search_query": "Patient?gender=female"}),
    );
    assert_eq!(one["items"].as_array().map(Vec::len), Some(1), "{one}");
    let m2 = one["items"][0]["m"].as_str().unwrap().to_string();
    assert!(m2.contains("\"Patient?gender=female\""), "{m2}");
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m2, "allow_connectors": ["fhir"]}),
    );
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");

    // nested values load only once expanded or removed: keep the plain columns
    let plain = format!("let Q = {m} in Table.SelectColumns(Q, {{\"id\", \"gender\", \"<referenceId>\"}})");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Patients", "m": plain}], "allow_connectors": ["fhir"]}),
    );
    let dir = TempDir::new("engine-fhir-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("clinic.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Patients"], "allow_connectors": ["fhir"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Patients"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(3), "{rows}");
    assert!(srv.requests().iter().all(|r| r.authorized));

    // the server's privacy level and its token in Data source settings
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "fhir", "source": url, "level": "organizational"}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "fhir")
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(
        (row["applies"].as_str(), row["credential"].as_str()),
        (Some("organizational"), Some("token")),
        "{row}"
    );
    assert!(!settings.to_string().contains(TOKEN));
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "fhir", "url": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}

#[test]
fn anonymous_servers_and_refusals_name_no_token() {
    const WRONG: &str = "wrong-fhir-engine-token-echoed";
    // anonymous: no credential needed, none sent
    let open = server(None);
    let mut s = session();
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "fhir", "url": open.url()}),
    );
    assert_eq!(nav["items"].as_array().map(Vec::len), Some(2), "{nav}");
    assert!(open.requests().iter().all(|r| !r.bearer));

    let srv = server(Some(TOKEN));
    let url = srv.url();
    for bad in [
        json!({"kind": "fhir", "url": url, "token": TOKEN, "authentication": "basic"}),
        json!({"kind": "fhir", "url": url, "token": TOKEN, "authentication": "anonymous"}),
        json!({"kind": "fhir", "url": "fhir.example.com", "token": TOKEN}),
        json!({"kind": "fhir", "url": url, "token": ""}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(TOKEN), "{e}");
    }
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "fhir", "url": url, "token": TOKEN, "authentication": "windows"}),
        )
        .unwrap_err();
    assert!(e.contains("anonymous or organizational"), "{e}");
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "fhir", "url": url, "search_query": "https://evil.example/Patient"}),
        )
        .unwrap_err();
    assert!(e.contains("relative to the server"), "{e}");
    assert!(srv.requests().is_empty());

    // a query whose connector is not allowed is refused before any request
    let expr = format!("Fhir.Contents(\"{url}\", null){{[Name=\"Patient\"]}}[Data]");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "fhir", "url": url, "token": WRONG}),
    );
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": expr, "allow_connectors": []}),
        )
        .unwrap_err();
    assert!(!e.contains(WRONG), "{e}");
    assert!(srv.requests().is_empty());
    // a wrong token: refused by the server, which repeats it, and never shown
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": expr, "allow_connectors": ["fhir"]}),
        )
        .unwrap_err();
    assert!(e.contains("401") && !e.contains(WRONG), "{e}");
}
