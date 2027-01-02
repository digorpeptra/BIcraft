//! `Fhir.Contents` against the scripted fake FHIR server of `src/fake.rs`: the Navigator from the
//! CapabilityStatement, a search read across Bundle pages, a search query, nested elements as
//! records, lists and tables, the `<referenceId>` column, bearer sign-in (a wrong token refused and
//! never shown, anonymous access), and the refusals and bounds (a `next` link to another host or
//! repeated, endless pages, an answer that is not JSON); with the type's StructureDefinition,
//! typed columns and filters folded into the search parameters the server declares (and only
//! those), the rows the same as without folding; a row limit that stops the paging.

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, CmpOp, ConnectErrorKind, Connector, Literal, Pred, RemoteQuery, RemoteRows, RemoteType, RemoteValue,
    Source,
};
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

/// The searches of `ty` the server read (not its metadata or definitions).
fn searches(srv: &FakeServer, ty: &str) -> Vec<fake::Request> {
    let path = format!("/fhir/{ty}");
    srv.requests().into_iter().filter(|r| r.path == path).collect()
}

fn has(r: &fake::Request, name: &str, value: &str) -> bool {
    r.query.iter().any(|(k, v)| k == name && v == value)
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
    let pages = searches(&srv, "Patient");
    assert_eq!(pages.len(), 3);
    assert!(pages[2].query.iter().any(|(k, v)| k == "_offset" && v == "4"));
    // the connector's own page size when the search sets none
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    assert_eq!(fetch(src.as_mut(), "Patient").unwrap().rows.len(), 5);
    let reqs = searches(&srv, "Patient");
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].query.iter().any(|(k, v)| k == "_count" && v == "1000"));
}

/// What the server warns of about a search is told with its rows, once for all the pages, and again for the rows kept;
/// mere information is not.
#[test]
fn what_the_server_warns_of_is_told() {
    let issue =
        |severity: &str, text: &str| json!({"severity": severity, "code": "processing", "diagnostics": text});
    let mut s = script(None);
    s.issues = vec![
        issue("information", "took 3 ms"),
        issue("warning", "the parameter `genre` is ignored"),
        json!({"severity": "error", "code": "too-costly", "details": {"text": "only recent records were searched"}}),
    ];
    let srv = fake::start(s).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    for _ in 0..2 {
        assert_eq!(fetch(src.as_mut(), "Patient").unwrap().rows.len(), 5);
        let said = src.cut();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(
            said[0].contains("the search of Patient") && said[0].contains("`genre` is ignored"),
            "{said:?}"
        );
        assert!(said[1].contains("only recent records"), "{said:?}");
    }
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    fetch(src.as_mut(), "Patient").unwrap();
    assert!(src.cut().is_empty());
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
    let reqs = searches(&srv, "Patient");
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
    assert_eq!(searches(&srv, "Patient").len(), 1, "the link was never followed");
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
    assert_eq!(searches(&srv, "Patient").len(), 4);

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

/// A StructureDefinition of Patient written for these tests (the shape of FHIR R4's
/// `structuredefinition.html`, a few of Patient's elements).
fn patient_definition() -> Value {
    let e = |path: &str, max: &str, codes: &[&str]| json!({"path": path, "max": max, "type": codes.iter().map(|c| json!({"code": c})).collect::<Vec<_>>()});
    json!({"resourceType": "StructureDefinition", "id": "Patient", "type": "Patient", "kind": "resource",
    "snapshot": {"element": [
        {"path": "Patient", "max": "*"},
        e("Patient.id", "1", &["http://hl7.org/fhirpath/System.String"]),
        e("Patient.meta", "1", &["Meta"]),
        e("Patient.active", "1", &["boolean"]),
        e("Patient.name", "*", &["HumanName"]),
        e("Patient.gender", "1", &["code"]),
        e("Patient.birthDate", "1", &["date"]),
        e("Patient.deceased[x]", "1", &["boolean", "dateTime"]),
    ]}})
}

/// Patients with birth dates, one partial; the server's definition of Patient, and its search
/// parameters `birthdate` (unless `undeclared_birthdate`) and `gender`, when `params`.
fn clinic(params: bool, undeclared_birthdate: bool) -> Script {
    let p = |id: &str, gender: &str, birth: Option<&str>| {
        let mut r = json!({"resourceType": "Patient", "id": id, "gender": gender, "active": true});
        if let Some(b) = birth {
            r["birthDate"] = json!(b);
        }
        r
    };
    let mut resources = vec![
        p("p1", "female", Some("1975-03-02")),
        p("p2", "male", Some("1970-01-01")),
        p("p3", "female", Some("1985-06-07")),
        p("p4", "female", None),
        p("p5", "male", Some("1979-12-31")),
        p("p6", "female", Some("1979-12-31")),
        // a server may match a code in any case: `gender=female` answers it, M's `=` does not
        p("p7", "FEMALE", Some("1960-01-01")),
    ];
    resources[5]["_birthDate"] = json!({"extension": []});
    resources[2]["deceasedDateTime"] = json!("2020-01-02T03:04:05Z");
    let mut sc = Script::new(None, &["Patient"], resources);
    sc.page_size = 2;
    sc.definitions = vec![patient_definition()];
    if params {
        if !undeclared_birthdate {
            sc.params.push(fake::SearchParam::new(
                "Patient",
                "birthdate",
                "date",
                "birthDate",
            ));
        }
        sc.params
            .push(fake::SearchParam::new("Patient", "gender", "token", "gender"));
    }
    sc
}

fn born_before_1980_female() -> Vec<Pred> {
    vec![Pred::And(vec![
        Pred::Compare {
            column: "birthDate".into(),
            op: CmpOp::Lt,
            value: Literal::Date {
                year: 1980,
                month: 1,
                day: 1,
            },
        },
        Pred::Compare {
            column: "gender".into(),
            op: CmpOp::Eq,
            value: Literal::Text("female".into()),
        },
    ])]
}

fn filtered(srv: &FakeServer, filter: Vec<Pred>) -> RemoteRows {
    let mut src = open(&connector(None, small_pages()), srv, None);
    src.fetch(
        &RemoteQuery {
            table: vec!["Patient".into()],
            filter,
            ..RemoteQuery::default()
        },
        1_000_000,
    )
    .unwrap()
}

fn ids(t: &RemoteRows) -> Vec<String> {
    (0..t.rows.len())
        .map(|r| match cell(t, r, "id") {
            RemoteValue::Text(s) => s.clone(),
            v => format!("{v:?}"),
        })
        .collect()
}

#[test]
fn the_structure_definition_types_the_columns() {
    let srv = fake::start(clinic(false, false)).unwrap();
    let mut src = open(&connector(None, small_pages()), &srv, None);
    // the columns without reading a row
    let cols = src.columns(&["Patient".to_string()]).unwrap();
    assert!(searches(&srv, "Patient").is_empty());
    let got: Vec<(&str, RemoteType)> = cols.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        got,
        [
            ("resourceType", RemoteType::Text),
            ("id", RemoteType::Text),
            ("meta", RemoteType::Any),
            ("active", RemoteType::Logical),
            ("name", RemoteType::Any),
            ("gender", RemoteType::Text),
            ("birthDate", RemoteType::Date),
            ("deceasedBoolean", RemoteType::Logical),
            ("deceasedDateTime", RemoteType::DateTimeZone),
            ("<referenceId>", RemoteType::Text)
        ]
    );
    let t = fetch(src.as_mut(), "Patient").unwrap();
    assert_eq!(t.columns, cols, "the rows read have the definition's columns");
    assert_eq!(
        cell(&t, 0, "birthDate"),
        &RemoteValue::Date {
            year: 1975,
            month: 3,
            day: 2
        }
    );
    assert!(matches!(
        cell(&t, 2, "deceasedDateTime"),
        RemoteValue::DateTimeZone {
            offset_minutes: 0,
            ..
        }
    ));
    assert_eq!(cell(&t, 3, "birthDate"), &RemoteValue::Null);
    assert_eq!(
        cell(&t, 0, "<referenceId>"),
        &RemoteValue::Text("Patient/p1".into())
    );
    // a type the server has no definition of: the elements of its resources, untyped
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    let t = fetch(src.as_mut(), "Patient").unwrap();
    assert!(
        t.columns
            .iter()
            .all(|c| c.ty == RemoteType::Any || c.name == "<referenceId>")
    );
}

#[test]
fn a_date_and_a_token_filter_fold_into_search_parameters() {
    let srv = fake::start(clinic(true, false)).unwrap();
    let t = filtered(&srv, born_before_1980_female());
    assert_eq!(ids(&t), ["p1", "p6"], "the server's p7 filtered out again");
    let reqs = searches(&srv, "Patient");
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert!(
        has(&reqs[0], "birthdate", "lt1980-01-01") && has(&reqs[0], "gender", "female"),
        "{reqs:?}"
    );
    // the same rows from a server that declares no parameter, where nothing folds
    let plain = fake::start(clinic(false, false)).unwrap();
    assert_eq!(filtered(&plain, born_before_1980_female()), t);
    let reqs = searches(&plain, "Patient");
    assert!(
        reqs.iter()
            .all(|r| r.query.iter().all(|(k, _)| k.starts_with('_'))),
        "{reqs:?}"
    );
    // a filter the server answers loosely is applied again: `List.Contains` folds into a
    // parameter of two codes, and an `or` part does not fold
    let srv = fake::start(clinic(true, false)).unwrap();
    let t = filtered(
        &srv,
        vec![Pred::In {
            column: "gender".into(),
            values: vec![Literal::Text("male".into()), Literal::Text("x,y".into())],
        }],
    );
    assert_eq!(ids(&t), ["p2", "p5"]);
    assert!(has(&searches(&srv, "Patient")[0], "gender", "male,x\\,y"));
}

#[test]
fn an_undeclared_parameter_is_never_sent() {
    let srv = fake::start(clinic(true, true)).unwrap();
    let t = filtered(&srv, born_before_1980_female());
    assert_eq!(ids(&t), ["p1", "p6"], "the date filter applied to the rows read");
    let reqs = searches(&srv, "Patient");
    assert!(
        reqs.iter().all(|r| r.query.iter().all(|(k, _)| k != "birthdate")),
        "{reqs:?}"
    );
    assert!(has(&reqs[0], "gender", "female"), "{reqs:?}");
}

#[test]
fn a_row_limit_stops_the_paging() {
    let pages_of_two = Settings {
        page_size: Some(2),
        ..settings()
    };
    let limited = |limit: u64, filter: Vec<Pred>| RemoteQuery {
        table: vec!["Patient".into()],
        filter,
        limit: Some(limit),
        ..RemoteQuery::default()
    };
    // no definition: pages of two, three of them for five patients; a limit of 3 reads two
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, pages_of_two.clone()), &srv, None);
    let t = src.fetch(&limited(3, Vec::new()), 100).unwrap();
    assert_eq!(t.rows.len(), 3);
    assert_eq!(searches(&srv, "Patient").len(), 2);
    // a limit below the page size asks pages of that size, and reads one
    let srv = fake::start(script(None)).unwrap();
    let mut src = open(&connector(None, settings()), &srv, None);
    assert_eq!(src.fetch(&limited(1, Vec::new()), 100).unwrap().rows.len(), 1);
    let reqs = searches(&srv, "Patient");
    assert_eq!(reqs.len(), 1);
    assert!(has(&reqs[0], "_count", "1"), "{reqs:?}");
    // a filter applied here: pages until the limit's rows are kept (p3 is on the second page)
    let srv = fake::start(clinic(false, false)).unwrap();
    let mut src = open(&connector(None, pages_of_two.clone()), &srv, None);
    let after_1980 = vec![Pred::Compare {
        column: "birthDate".into(),
        op: CmpOp::Gt,
        value: Literal::Date {
            year: 1980,
            month: 1,
            day: 1,
        },
    }];
    assert_eq!(ids(&src.fetch(&limited(1, after_1980), 100).unwrap()), ["p3"]);
    assert_eq!(searches(&srv, "Patient").len(), 2);
    // a limit of 0 with a definition: the columns, no search
    let t = src.fetch(&limited(0, Vec::new()), 100).unwrap();
    assert!(t.rows.is_empty() && t.columns.len() == 10);
    assert_eq!(searches(&srv, "Patient").len(), 2);
}

#[test]
fn m_filters_and_previews_fold() {
    let load = |srv: &FakeServer, m: &str| {
        let mut connectors = bicraft_data::connect::Connectors::new();
        connectors.push(Arc::new(connector(None, small_pages())));
        let o = bicraft_data::SourceOptions {
            connectors,
            ..bicraft_data::SourceOptions::default()
        };
        let m = m.replace("URL", &srv.url());
        bicraft_data::m::load_m_with(&m, &o).unwrap()
    };
    let m = "let Patients = Fhir.Contents(\"URL\", null){[Name = \"Patient\"]}[Data] in \
             Table.SelectColumns(Table.SelectRows(Patients, each [birthDate] < #date(1980, 1, 1) and \
             [gender] = \"female\"), {\"id\", \"birthDate\"})";
    let srv = fake::start(clinic(true, false)).unwrap();
    let folded = load(&srv, m);
    assert_eq!(folded.row_count(), 2);
    let reqs = searches(&srv, "Patient");
    assert_eq!(reqs.len(), 2, "{reqs:?}");
    assert!(
        has(&reqs[0], "birthdate", "lt1980-01-01") && has(&reqs[0], "gender", "female"),
        "{reqs:?}"
    );
    let plain = fake::start(clinic(false, false)).unwrap();
    assert_eq!(load(&plain, m), folded, "the same table without folding");
    // a preview's `Table.FirstN` reads one page of the server's three
    let srv = fake::start(script(None)).unwrap();
    let t = load(
        &srv,
        "Table.SelectColumns(Table.FirstN(Fhir.Contents(\"URL\", null){[Name = \"Patient\"]}[Data], 2), \
         {\"id\", \"gender\"})",
    );
    assert_eq!(t.row_count(), 2);
    assert_eq!(searches(&srv, "Patient").len(), 1);
}
