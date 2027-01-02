//! Fuzz smoke test: mutated FHIR answers (search Bundles with their entries and links,
//! CapabilityStatements with their search parameters, StructureDefinitions, OperationOutcome
//! error bodies) must give `Err` or rows, never a panic, a
//! hang or an unbounded allocation. The cargo-fuzz target is `fuzz/fuzz_targets/fhir_answers.rs` (docs/dev/checks.md, "The smoke tests").

/// The readers over one input: a Bundle of at most 10 000 resources turned into rows (nested
/// tables read), untyped and over the typed columns of [`DEFINITION`], a CapabilityStatement's
/// resource types and search parameters, a StructureDefinition's columns and an error body.
fn exercise(data: &[u8]) {
    if let Ok(page) = bicraft_fhir::read_bundle(data, 10_000) {
        if let Ok(elements) = bicraft_fhir::schema::read_definition(DEFINITION, "Patient") {
            for r in page.resources.clone() {
                let _ = bicraft_fhir::schema::row(&elements, r);
            }
        }
        if let Ok(t) = bicraft_fhir::rows(page.resources) {
            for row in &t.rows {
                for v in row {
                    if let bicraft_data::connect::RemoteValue::Rows(n) = v {
                        let _ = n.0.rows(10_000);
                    }
                }
            }
        }
    }
    let _ = bicraft_fhir::read_types(data, 10_000);
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = bicraft_fhir::fold::read_params(&v, "Patient");
    }
    if let Ok(elements) = bicraft_fhir::schema::read_definition(data, "Patient") {
        let _ = bicraft_fhir::schema::columns(&elements);
    }
    let _ = bicraft_fhir::read_outcome(data);
}

const BUNDLE: &[u8] = br#"{"resourceType":"Bundle","type":"searchset","total":2,
"link":[{"relation":"self","url":"https://h/r4/Patient"},{"relation":"next","url":"https://h/r4/Patient?_page=2"}],
"entry":[{"fullUrl":"https://h/r4/Patient/1","resource":{"resourceType":"Patient","id":"1","active":true,"gender":"female","birthDate":"1974-12-25","_birthDate":{"extension":[{"url":"u","valueDateTime":"1974-12-25T14:35:45-05:00"}]},"name":[{"use":"official","family":"Chalmers","given":["Peter","James"]}],"multipleBirthInteger":3,"meta":{"versionId":"1"}},"search":{"mode":"match","score":1.5}},
{"resource":{"resourceType":"Organization","id":"o"},"search":{"mode":"include"}},
{"resource":{"resourceType":"OperationOutcome","issue":[{"severity":"warning","code":"processing"}]},"search":{"mode":"outcome"}}]}"#;
const CAPABILITY: &[u8] = br#"{"resourceType":"CapabilityStatement","fhirVersion":"4.0.1","rest":[{"mode":"server","resource":[{"type":"Patient","interaction":[{"code":"read"},{"code":"search-type"}]},{"type":"Observation"},{"type":"Binary","interaction":[{"code":"read"}]}]},{"mode":"client","resource":[{"type":"Device"}]}]}"#;
const DEFINITION: &[u8] = br#"{"resourceType":"StructureDefinition","id":"Patient","type":"Patient","kind":"resource","snapshot":{"element":[{"path":"Patient","max":"*"},{"path":"Patient.active","max":"1","type":[{"code":"boolean"}]},{"path":"Patient.gender","max":"1","type":[{"code":"code"}]},{"path":"Patient.birthDate","max":"1","type":[{"code":"date"}]},{"path":"Patient.name","max":"*","type":[{"code":"HumanName"}]},{"path":"Patient.multipleBirth[x]","max":"1","type":[{"code":"boolean"},{"code":"integer"}]},{"path":"Patient.deceased[x]","max":"1","type":[{"code":"boolean"},{"code":"dateTime"}]},{"path":"Patient.weight","max":"1","type":[{"code":"decimal"}]}]}}"#;
const PARAMS: &[u8] = br#"{"resourceType":"CapabilityStatement","rest":[{"mode":"server","resource":[{"type":"Patient","searchParam":[{"name":"birthdate","definition":"http://hl7.org/fhir/SearchParameter/individual-birthdate","type":"date"},{"name":"gender","type":"token"},{"name":"x","definition":"http://e/x","type":"string"}]}]}]}"#;
const OUTCOME: &[u8] = br#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"invalid","details":{"text":"Unknown search parameter"},"diagnostics":"x"}]}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        BUNDLE.to_vec(),
        CAPABILITY.to_vec(),
        OUTCOME.to_vec(),
        br#"{"resourceType":"Bundle","entry":[{"resource":{"a":[{"b":[{"c":[]}]}]}}]}"#.to_vec(),
        DEFINITION.to_vec(),
        PARAMS.to_vec(),
    ]
}

#[test]
fn fhir_answers() {
    let seeds = seeds();
    let page = bicraft_fhir::read_bundle(&seeds[0], 10_000).unwrap();
    assert_eq!(page.resources.len(), 1);
    assert!(page.next.is_some());
    assert_eq!(
        bicraft_fhir::read_types(&seeds[1], 10).unwrap(),
        ["Patient", "Observation"]
    );
    assert_eq!(
        bicraft_fhir::schema::read_definition(DEFINITION, "Patient")
            .unwrap()
            .len(),
        10
    );
    let dict: &[&[u8]] = &[
        b"\"resourceType\"",
        b"\"Bundle\"",
        b"\"entry\"",
        b"\"resource\"",
        b"\"link\"",
        b"\"relation\":\"next\"",
        b"\"search\":{\"mode\":\"include\"}",
        b"\"<referenceId>\"",
        b"\"interaction\"",
        b"\"search-type\"",
        b"\"OperationOutcome\"",
        b"18446744073709551616",
        b"\"StructureDefinition\"",
        b"\"snapshot\"",
        b"\"element\"",
        b"\"path\":\"Patient.birthDate\"",
        b"[x]",
        b"\"max\":\"1\"",
        b"\"searchParam\"",
        b"\"1979-12-31T23:59:59.999+14:00\"",
        b"\"2020-02-30\"",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("fhir_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
