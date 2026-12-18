//! SDMX.Contents through bicraft's M evaluator against the in-process SDMX REST service of
//! `bicraft_webdata::fake::sdmx` (loopback only): a data query read into one row per observation,
//! the three display formats, the label language and its fallbacks, a missing observation value,
//! and the answers refused with an error.

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_webdata::fake::FakeHttp;
use bicraft_webdata::fake::sdmx::{self as fake_sdmx, BAD_VALUE_PATH, DATA_PATH, NO_MEASURE_PATH, XML_PATH};
use bicraft_webdata::{SdmxConnector, Settings};

fn load(m: &str) -> Result<TableData, Error> {
    let mut c = Connectors::new();
    c.push(Arc::new(SdmxConnector::new(Settings::default())));
    let opts = SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    };
    bicraft_data::m::load_m_with(m, &opts)
}

fn call(srv: &FakeHttp, path: &str, option: &str, language: Option<&str>) -> Result<TableData, Error> {
    let url = srv.url(path);
    let lang = language.map(|l| format!(", \"{l}\"")).unwrap_or_default();
    load(&format!("SDMX.Contents(\"{url}\", \"{option}\"{lang})"))
}

fn cell(v: &CellValue) -> String {
    match v {
        CellValue::Null => "null".into(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) => x.to_string(),
        CellValue::Decimal(d) => (*d as f64 / 10_000.0).to_string(),
        CellValue::Text(t) => t.clone(),
        CellValue::Bool(b) => b.to_string(),
        CellValue::DateTime(d) => format!("d{d}"),
    }
}

fn names(t: &TableData) -> Vec<String> {
    t.columns().iter().map(|c| c.name.clone()).collect()
}

fn rows(t: &TableData) -> Vec<Vec<String>> {
    (0..t.row_count())
        .map(|r| {
            t.columns()
                .iter()
                .map(|c| c.values.get(r).map(cell).unwrap_or_default())
                .collect()
        })
        .collect()
}

fn strings(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|r| r.iter().map(|s| s.to_string()).collect())
        .collect()
}

#[test]
fn a_data_query_is_one_row_per_observation_with_a_number_measure() {
    let srv = fake_sdmx::start_sdmx().unwrap();
    let t = call(&srv, DATA_PATH, "Show codes only", None).unwrap();
    assert_eq!(
        names(&t),
        [
            "DATAFLOW",
            "FREQ",
            "REF_AREA",
            "TIME_PERIOD",
            "OBS_VALUE",
            "OBS_STATUS",
            "COMMENT"
        ]
    );
    assert_eq!(
        rows(&t),
        strings(&[
            &["SYN:PRICES(1.0)", "A", "N1", "2024", "12.5", "OK", "null"],
            // the observation without a value is null, not zero or text
            &[
                "SYN:PRICES(1.0)",
                "A",
                "N1",
                "2025",
                "null",
                "MISS",
                "Not yet published"
            ],
            &[
                "SYN:PRICES(1.0)",
                "A",
                "S1",
                "2024",
                "7.25",
                "X9",
                "Revised, see notes"
            ],
        ])
    );
    let obs = t.column("OBS_VALUE").unwrap();
    assert_eq!(obs.data_type, DataType::Double);
    assert!(t.column("FREQ").unwrap().data_type != DataType::Double);
    // one anonymous GET asking for SDMX-CSV with the labels, no language preference
    let seen = srv.seen();
    assert_eq!(seen.len(), 1);
    let r = &seen[0];
    assert_eq!(r.method, "GET");
    assert!(
        r.header("Accept")
            .unwrap()
            .contains("application/vnd.sdmx.data+csv")
    );
    assert!(r.header("Authorization").is_none());
    assert!(r.header("Accept-Language").is_none());
}

#[test]
fn the_display_format_picks_codes_labels_or_both() {
    let srv = fake_sdmx::start_sdmx().unwrap();
    let both = call(&srv, DATA_PATH, "Show codes and labels", None).unwrap();
    assert_eq!(
        names(&both),
        [
            "DATAFLOW",
            "FREQ: Frequency",
            "REF_AREA: Reference area",
            "TIME_PERIOD: Time period",
            "OBS_VALUE",
            "OBS_STATUS: Observation status",
            "COMMENT: Comment"
        ]
    );
    assert_eq!(
        rows(&both)[0],
        [
            "SYN:PRICES(1.0): Synthetic prices",
            "A: Annual",
            "N1: North",
            "2024",
            "12.5",
            "OK: Normal value",
            "null"
        ]
    );
    let labels = call(&srv, DATA_PATH, "Show labels only", None).unwrap();
    assert_eq!(
        names(&labels),
        [
            "DATAFLOW",
            "Frequency",
            "Reference area",
            "Time period",
            "OBS_VALUE",
            "Observation status",
            "Comment"
        ]
    );
    assert_eq!(
        rows(&labels),
        strings(&[
            &[
                "Synthetic prices",
                "Annual",
                "North",
                "2024",
                "12.5",
                "Normal value",
                "null"
            ],
            &[
                "Synthetic prices",
                "Annual",
                "North",
                "2025",
                "null",
                "Missing value",
                "Not yet published"
            ],
            // a code the service names nowhere shows as its code
            &[
                "Synthetic prices",
                "Annual",
                "South",
                "2024",
                "7.25",
                "X9",
                "Revised, see notes"
            ],
        ])
    );
    // the display format is checked before any request
    let before = srv.seen().len();
    assert!(call(&srv, DATA_PATH, "Labels only", None).is_err());
    assert_eq!(srv.seen().len(), before);
}

#[test]
fn labels_follow_the_language_preference_and_its_fallbacks() {
    let srv = fake_sdmx::start_sdmx().unwrap();
    // no German: the service takes the next language it has, French (a `;` message with
    // `,` decimals); South has no French name, so the English one comes back
    let t = call(
        &srv,
        DATA_PATH,
        "Show labels only",
        Some("de-CH, fr-CH;q=0.8, en;q=0.5"),
    )
    .unwrap();
    assert_eq!(names(&t)[1..4], ["Fréquence", "Zone de référence", "Période"]);
    assert_eq!(
        rows(&t)[2],
        [
            "Prix synthétiques",
            "Annuel",
            "South",
            "2024",
            "7.25",
            "X9",
            "Revised, see notes"
        ]
    );
    let sent: Vec<String> = srv
        .seen()
        .iter()
        .filter_map(|r| r.header("Accept-Language").map(str::to_string))
        .collect();
    assert_eq!(sent, ["de-CH, fr-CH;q=0.8, en;q=0.5"]);
    // a language the service does not have: its default, English
    let t = call(&srv, DATA_PATH, "Show labels only", Some("ja")).unwrap();
    assert_eq!(names(&t)[1], "Frequency");
}

#[test]
fn answers_that_are_not_sdmx_csv_data_are_errors() {
    let srv = fake_sdmx::start_sdmx().unwrap();
    for (path, expect) in [
        (XML_PATH, "did not answer an SDMX-CSV data message"),
        (NO_MEASURE_PATH, "OBS_VALUE"),
        (BAD_VALUE_PATH, "not a number"),
        ("/rest/data/none", "404"),
    ] {
        let e = call(&srv, path, "Show codes only", None).unwrap_err().to_string();
        assert!(e.contains(expect), "{path}: {e}");
    }
}
