//! Checks against a real FHIR R4 server without sign-in, only when `BICRAFT_FHIR_TEST_URL` names its base (with
//! `BICRAFT_FHIR_ENCRYPT=0` for `http`; docs/formats/fhir.md). It writes patients and observations of its own there: point it
//! at a server for the test alone.

use std::sync::Arc;

use bicraft_data::SourceOptions;
use bicraft_data::connect::{Arg, Connector, Connectors, RemoteQuery, RemoteValue};
use bicraft_fhir::{Credential, FUNCTION, FhirConnector, Settings};
use serde_json::json;

#[path = "../../../testsupport/folded_live.rs"]
mod folded_live;

const PATIENTS: usize = 130;

fn fill(url: &str) {
    let mut entries = Vec::new();
    for i in 0..PATIENTS {
        let mut patient = json!({"resourceType": "Patient", "id": format!("bic-{i}"), "active": i % 3 != 0,
            "gender": (["male", "female", "other", "unknown"][i % 4]), "birthDate": format!("19{:02}-0{}-1{}", i % 100, i % 9 + 1, i % 10),
            "name": [{"family": format!("Doe{}", i % 20), "given": ["Ann", format!("B{i}")]}],
            "address": [{"city": (["Paris", "Évry", "a,b|c$d\\e"][i % 3]), "postalCode": format!("7500{}", i % 10)}]});
        if i % 13 == 0 {
            for k in ["gender", "birthDate", "active"] {
                patient.as_object_mut().unwrap().remove(k);
            }
        }
        let observation = json!({"resourceType": "Observation", "id": format!("bic-o{i}"),
            "status": (["final", "amended"][i % 2]), "code": {"coding": [{"system": "http://loinc.org", "code": "8867-4"}]},
            "subject": {"reference": format!("Patient/bic-{}", i % 10)},
            "effectiveDateTime": format!("2026-0{}-10T10:20:30.125+02:00", i % 9 + 1), "valueQuantity": {"value": i as f64 / 4.0, "unit": "bpm"}});
        for r in [patient, observation] {
            let at = format!(
                "{}/{}",
                r["resourceType"].as_str().unwrap(),
                r["id"].as_str().unwrap()
            );
            entries.push(json!({"resource": r, "request": {"method": "PUT", "url": at}}));
        }
    }
    // (a server need not hold the definitions of its types; these are the elements read here)
    for (ty, elements) in [
        (
            "Patient",
            &[
                ("id", "1", "http://hl7.org/fhirpath/System.String"),
                ("active", "1", "boolean"),
                ("name", "*", "HumanName"),
                ("gender", "1", "code"),
                ("birthDate", "1", "date"),
                ("address", "*", "Address"),
            ][..],
        ),
        (
            "Observation",
            &[
                ("id", "1", "http://hl7.org/fhirpath/System.String"),
                ("status", "1", "code"),
                ("subject", "1", "Reference"),
                ("effective[x]", "1", "dateTime"),
                ("value[x]", "1", "Quantity"),
            ][..],
        ),
    ] {
        let element = |(path, max, code): &(&str, &str, &str)| json!({"id": format!("{ty}.{path}"), "path": format!("{ty}.{path}"), "min": 0, "max": max, "type": [{"code": code}]});
        let root = json!({"id": ty, "path": ty, "min": 0, "max": "*"});
        let list: Vec<_> = std::iter::once(root)
            .chain(elements.iter().map(element))
            .collect();
        entries.push(json!({"request": {"method": "PUT", "url": format!("StructureDefinition/{ty}")},
            "resource": {"resourceType": "StructureDefinition", "id": ty, "url": format!("http://hl7.org/fhir/StructureDefinition/{ty}"),
                "name": ty, "status": "active", "kind": "resource", "abstract": false, "type": ty, "snapshot": {"element": list}}}));
    }
    let bundle = json!({"resourceType": "Bundle", "type": "transaction", "entry": entries});
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .into();
    let mut r = agent
        .post(url)
        .header("Content-Type", "application/fhir+json")
        .send(bundle.to_string())
        .unwrap();
    let text = r.body_mut().read_to_string().unwrap();
    assert!(
        r.status().is_success(),
        "{}",
        text.chars().take(2000).collect::<String>()
    );
}

#[test]
fn a_real_server_is_read_page_by_page_and_folded_steps_answer_as_its_resources() {
    let Ok(url) = std::env::var("BICRAFT_FHIR_TEST_URL") else {
        eprintln!("note: BICRAFT_FHIR_TEST_URL is unset; skipped");
        return;
    };
    fill(&url);
    let c = Arc::new(FhirConnector::new(
        Arc::new(|_: &str| Ok(Credential::Anonymous)),
        Settings::from_env().unwrap(),
    ));
    let mut source = c.open(FUNCTION, &[Arg::Text(url.clone()), Arg::Null]).unwrap();
    let names: Vec<String> = source.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert!(
        names.contains(&"Patient".into()) && names.contains(&"Observation".into()),
        "{names:?}"
    );
    let q = RemoteQuery {
        table: vec!["Patient".into()],
        ..RemoteQuery::default()
    };
    let read = source.fetch(&q, 100_000).unwrap();
    eprintln!(
        "{:?}",
        read.columns.iter().map(|c| (&c.name, c.ty)).collect::<Vec<_>>()
    );
    let id = read.columns.iter().position(|c| c.name == "id").unwrap();
    let own = |v: &RemoteValue| matches!(v, RemoteValue::Text(t) if t.starts_with("bic-"));
    let mut ids: Vec<String> = read
        .rows
        .iter()
        .filter(|r| own(&r[id]))
        .map(|r| format!("{:?}", r[id]))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), PATIENTS);
    let mut connectors = Connectors::new();
    connectors.push(c);
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    for (table, columns, steps) in [
        (
            "Patient",
            "\"id\", \"gender\", \"birthDate\", \"active\"",
            PATIENT,
        ),
        ("Observation", "\"id\", \"status\"", OBSERVATION),
    ] {
        // (sorted by the id: a search has no order of its own)
        let steps: Vec<String> = steps
            .iter()
            .map(|s| format!("Table.Sort(Table.SelectColumns({s}, {{{columns}}}), {{\"id\"}})"))
            .collect();
        let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
        let t = format!("{FUNCTION}(\"{url}\"){{[Name=\"{table}\"]}}[Data]");
        folded_live::steps_answer_as_over_the_rows(&t, &options, &steps);
    }
}

const PATIENT: &[&str] = &[
    "T",
    "Table.SelectRows(T, each [id] = \"bic-7\")",
    "Table.SelectRows(T, each [id] = \"bic-7\" or [id] = \"bic-8\")",
    "Table.SelectRows(T, each [gender] = \"male\")",
    "Table.SelectRows(T, each [gender] <> \"male\")",
    "Table.SelectRows(T, each [gender] = null)",
    "Table.SelectRows(T, each [active] = true)",
    "Table.SelectRows(T, each [active] = false)",
    "Table.SelectRows(T, each [active] <> true)",
    "Table.SelectRows(T, each [birthDate] = #date(1907, 8, 17))",
    "Table.SelectRows(T, each [birthDate] < #date(1950, 1, 1))",
    "Table.SelectRows(T, each [birthDate] >= #date(1950, 1, 1) and [gender] = \"female\")",
    "Table.SelectRows(T, each Table.MatchesAnyRows([address], each [city] = \"Paris\"))",
    "Table.SelectRows(T, each Table.MatchesAnyRows([address], each [city] = \"a,b|c$d\\e\"))",
    "Table.SelectRows(T, each Table.MatchesAnyRows([name], each [family] = \"Doe1\"))",
];

const OBSERVATION: &[&str] = &[
    "T",
    "Table.SelectRows(T, each [status] = \"final\")",
    "Table.SelectRows(T, each [status] <> \"final\")",
    "Table.SelectRows(T, each [subject][reference] = \"Patient/bic-3\")",
    "Table.SelectRows(T, each [effectiveDateTime] >= #datetimezone(2026, 4, 10, 8, 20, 30.125, 0, 0))",
    "Table.SelectRows(T, each [effectiveDateTime] < #datetimezone(2026, 4, 10, 8, 20, 30.125, 0, 0))",
];
