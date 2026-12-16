//! `Fhir.Contents` against the scripted fake FHIR server of `src/fake.rs`: the Navigator from the
//! CapabilityStatement, a search read across Bundle pages, a search query, nested elements as
//! records, lists and tables, the `<referenceId>` column, bearer sign-in (a wrong token refused and
//! never shown, anonymous access), and the refusals and bounds (a `next` link to another host or
//! repeated, endless pages, an answer that is not JSON).

use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteValue, Source};
use bicraft_fhir::fake::{self, FakeServer, Hostile, Script};
use bicraft_fhir::{Credential, FhirConnector, Settings, Token};
use serde_json::{Value, json};

// the fake server's token only
const TOKEN: &str = "fake-fhir-organizational-token-0001";

fn connector(token: Option<&str>, settings: Settings) -> FhirConnector {
    let t = token.map(str::to_string);
    FhirConnector::new(
        Arc::new(move |_: &str| {
            Ok(match &t {
                Some(t) => Credential::Bearer(Token::new(t).ok_or("bad token")?),
                None => Credential::Anonymous,
            })
        }),
        settings,
    )
}

fn settings() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn patients() -> Vec<Value> {
    (1..=5)
        .map(|i| {
            json!({"resourceType": "Patient", "id": format!("p{i}"),
                "gender": if i % 2 == 0 { "male" } else { "female" },
                "name": [{"family": format!("Doe{i}"), "given": ["Ann", "B"]}],
                "address": [{"postalCode": "98052", "city": "Redmond"}],
                "meta": {"versionId": "1"}})
        })
        .chain([
            json!({"resourceType": "Observation", "id": "o1", "status": "final",
            "subject": {"reference": "Patient/p1"},
            "category": [{"coding": [{"system": "s", "code": "vital-signs"}]}]}),
        ])
        .collect()
}

fn script(token: Option<&str>) -> Script {
    let mut sc = Script::new(token, &["Patient", "Observation"], patients());
    sc.page_size = 2;
    sc
}

fn open(c: &FhirConnector, srv: &FakeServer, search: Option<&str>) -> Box<dyn Source> {
    let q = search.map_or(Arg::Null, |s| Arg::Text(s.into()));
    c.open(bicraft_fhir::FUNCTION, &[Arg::Text(srv.url()), q])
        .unwrap()
}

fn fetch(src: &mut dyn Source, ty: &str) -> Result<RemoteRows, bicraft_data::connect::ConnectError> {
    src.fetch(
        &RemoteQuery {
            table: vec![ty.to_string()],
            ..RemoteQuery::default()
        },
        1_000_000,
    )
}

fn cell<'a>(t: &'a RemoteRows, row: usize, column: &str) -> &'a RemoteValue {
    let i = t.columns.iter().position(|c| c.name == column).unwrap();
    &t.rows[row][i]
}

/// Small pages: the connector follows the server's own page size.
fn small_pages() -> Settings {
    Settings {
        page_size: None,
        ..settings()
    }
}

#[test]
fn navigator_lists_the_searchable_resource_types() {
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    let entries = src.list(&[]).unwrap();
    let names: Vec<(&str, &str, bool)> = entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
        .collect();
    // Binary is read only: not searchable, not listed
    assert_eq!(
        names,
        [("Patient", "Table", true), ("Observation", "Table", true)]
    );
    let reqs = srv.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/fhir/metadata");
    assert!(!reqs[0].bearer, "anonymous access sends no Authorization header");
}

#[test]
fn a_search_reads_every_bundle_page() {
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    let t = fetch(src.as_mut(), "Patient").unwrap();
    assert_eq!(t.rows.len(), 5);
    let ids: Vec<&RemoteValue> = (0..5).map(|r| cell(&t, r, "id")).collect();
    assert_eq!(ids[4], &RemoteValue::Text("p5".into()));
    // pages of 2: three requests, the later ones the next links
    let searches: Vec<_> = srv
        .requests()
        .into_iter()
        .filter(|r| r.path == "/fhir/Patient")
        .collect();
    assert_eq!(searches.len(), 3);
    assert!(searches[2].query.iter().any(|(k, v)| k == "_offset" && v == "4"));
    // the connector's own page size when the search sets none
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    assert_eq!(fetch(src.as_mut(), "Patient").unwrap().rows.len(), 5);
    let reqs = srv.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].query.iter().any(|(k, v)| k == "_count" && v == "1000"));
}

#[test]
fn a_search_query_is_sent_as_written() {
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(
        &connector(None, small_pages()),
        &srv,
        Some("Patient?gender=female&_count=1"),
    );
    // the navigation table is the searched type alone, without reading /metadata
    let names: Vec<String> = src.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Patient"]);
    let t = fetch(src.as_mut(), "Patient").unwrap();
    let ids: Vec<&RemoteValue> = (0..t.rows.len()).map(|r| cell(&t, r, "id")).collect();
    assert_eq!(
        ids,
        [
            &RemoteValue::Text("p1".into()),
            &RemoteValue::Text("p3".into()),
            &RemoteValue::Text("p5".into())
        ]
    );
    let reqs = srv.requests();
    assert!(reqs.iter().all(|r| r.path != "/fhir/metadata"), "{reqs:?}");
    assert_eq!(reqs.len(), 3, "one resource a page");
    assert!(
        reqs[0].query.iter().any(|(k, v)| k == "gender" && v == "female")
            && !reqs[0].query.iter().any(|(_, v)| v == "1000")
    );
    let e = fetch(src.as_mut(), "Observation").unwrap_err();
    assert!(e.message.contains("searches Patient"), "{e}");
}

#[test]
fn nested_elements_are_records_lists_and_tables() {
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    let t = fetch(src.as_mut(), "Patient").unwrap();
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "resourceType",
            "id",
            "gender",
            "name",
            "address",
            "meta",
            "<referenceId>"
        ]
    );
    assert_eq!(
        cell(&t, 0, "<referenceId>"),
        &RemoteValue::Text("Patient/p1".into())
    );
    assert!(matches!(cell(&t, 0, "meta"), RemoteValue::Record(f) if f[0].0 == "versionId"));
    let RemoteValue::Rows(name) = cell(&t, 0, "name") else {
        panic!("{:?}", cell(&t, 0, "name"))
    };
    let name = name.0.rows(10).unwrap();
    assert_eq!(cell(&name, 0, "family"), &RemoteValue::Text("Doe1".into()));
    assert_eq!(
        cell(&name, 0, "given"),
        &RemoteValue::List(vec![
            RemoteValue::Text("Ann".into()),
            RemoteValue::Text("B".into())
        ])
    );
    let o = fetch(src.as_mut(), "Observation").unwrap();
    assert!(matches!(cell(&o, 0, "subject"), RemoteValue::Record(f)
        if f[0].1 == RemoteValue::Text("Patient/p1".into())));
    let RemoteValue::Rows(category) = cell(&o, 0, "category") else {
        panic!("{:?}", cell(&o, 0, "category"))
    };
    let category = category.0.rows(10).unwrap();
    assert!(matches!(cell(&category, 0, "coding"), RemoteValue::Rows(_)));
}

#[test]
fn a_next_link_to_another_host_is_refused() {
    let mut sc = script(None);
    sc.hostile = Some(Hostile::OtherHost);
    let srv = fake::start(sc).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    let e = fetch(src.as_mut(), "Patient").unwrap_err();
    assert!(
        e.message.contains("evil.example") && e.message.contains("not on the server's URL"),
        "{e}"
    );
    assert_eq!(srv.requests().len(), 1, "the link was never followed");
}

#[test]
fn repeated_and_endless_links_and_garbage_stop() {
    let mut sc = script(None);
    sc.hostile = Some(Hostile::SameLink);
    let srv = fake::start(sc).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    let e = fetch(src.as_mut(), "Patient").unwrap_err();
    assert!(e.message.contains("same next link"), "{e}");

    let mut sc = script(None);
    sc.hostile = Some(Hostile::Endless);
    let srv = fake::start(sc).unwrap();
    let bounded = Settings {
        max_pages: 4,
        ..small_pages()
    };
    let mut src = open(&connector(None, bounded), &srv, None);
    let e = fetch(src.as_mut(), "Patient").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert_eq!(srv.requests().len(), 4);

    let mut sc = script(None);
    sc.hostile = Some(Hostile::Garbage);
    let srv = fake::start(sc).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    assert!(src.list(&[]).is_err());
    assert!(fetch(src.as_mut(), "Patient").is_err());

    let srv = fake::start(script(None)).unwrap();
    let few = Settings {
        max_resources: 3,
        ..settings()
    };
    let mut src = open(&connector(None, few), &srv, None);
    assert_eq!(
        fetch(src.as_mut(), "Patient").unwrap_err().kind,
        ConnectErrorKind::Limit
    );
}

#[test]
fn bearer_sign_in_and_secrets_never_shown() {
    let srv = fake::start(script(Some(TOKEN))).unwrap();
    let mut src = open(&connector(Some(TOKEN), settings()), &srv, None);
    assert_eq!(src.list(&[]).unwrap().len(), 2);
    assert_eq!(fetch(src.as_mut(), "Patient").unwrap().rows.len(), 5);
    assert!(srv.requests().iter().all(|r| r.bearer && r.authorized));

    // a wrong token: refused, and the server's message, which repeats it, is masked
    let wrong = "wrong-fhir-token-that-the-server-echoes";
    let mut src = open(&connector(Some(wrong), settings()), &srv, None);
    let e = src.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(!e.message.contains(wrong) && e.message.contains("***"), "{e}");
    assert!(e.message.contains("source.credentials"), "{e}");
    // no token: the server asks for one
    let mut src = open(&connector(None, settings()), &srv, None);
    let e = fetch(src.as_mut(), "Patient").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("organizational account"), "{e}");
}

#[test]
fn plain_http_is_refused_by_default() {
    let srv = fake::start(script(None)).unwrap();
    let c = connector(None, Settings::default());
    let e = c
        .open(bicraft_fhir::FUNCTION, &[Arg::Text(srv.url())])
        .err()
        .unwrap();
    assert!(e.message.contains("plain HTTP"), "{e}");
    assert!(srv.requests().is_empty());
}
