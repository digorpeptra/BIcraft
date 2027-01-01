//! Fuzz smoke test: mutated Salesforce REST answers (an sObject describe then the pages of its
//! query, and a report's synchronous run) must give `Err` or rows, never a panic, a hang or an
//! unbounded allocation. Mirrors the `salesforce_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target): three frames (a describe and
/// two query pages), and the first frame read as a report run, at most 10 000 rows.
fn exercise(data: &[u8]) {
    let frames = smoke::frames(data, 3);
    let _ = bicraft_salesforce::read_answer(&frames, 10_000);
    let _ = bicraft_salesforce::read_report(frames.first().copied().unwrap_or_default(), 10_000);
}

/// A describe with a field of every type the reader maps, then two pages of records.
const DESCRIBE: &[u8] = br#"{"name":"Account","fields":[{"name":"Id","type":"id"},{"name":"Name","type":"string"},{"name":"N","type":"int"},{"name":"R","type":"currency"},{"name":"P","type":"percent"},{"name":"B","type":"boolean"},{"name":"D","type":"date"},{"name":"T","type":"datetime"},{"name":"Tm","type":"time"},{"name":"A","type":"address"},{"name":"L","type":"location"},{"name":"X","type":"anyType"}]}"#;
const PAGE: &[u8] = br#"{"totalSize":2,"done":false,"nextRecordsUrl":"/services/data/v48.0/query/01gX-1","records":[{"attributes":{"type":"Account"},"Id":"001","Name":"a","N":-9223372036854775808,"R":1.5E-3,"P":12.5,"B":true,"D":"9999-12-31","T":"2026-01-05T10:20:30.123+0000","Tm":"23:59:59.999Z","A":{"city":"x","latitude":1.5,"geo":{"a":{"b":1}}},"L":{"latitude":-90,"longitude":180},"X":[1,"a"]}]}"#;
const LAST: &[u8] = br#"{"done":true,"records":[{"Id":null,"Name":null,"N":"12","R":"3","P":null,"B":"false","D":null,"T":"2026-01-05T10:20:30-05:30","Tm":"00:00:00","A":null,"L":null,"X":null}]}"#;
const REPORT: &[u8] = br#"{"reportMetadata":{"reportFormat":"TABULAR","detailColumns":["A","B","C","A"]},"reportExtendedMetadata":{"detailColumnInfo":{"A":{"label":"Name","dataType":"string"},"B":{"label":"Amount","dataType":"currency"},"C":{"label":"Name","dataType":"datetime"}}},"factMap":{"T!T":{"rows":[{"dataCells":[{"label":"x","value":"x"},{"label":"$1","value":{"amount":1,"currency":"USD"}},{"label":"-","value":"2026-01-01T00:00:00Z"},{"label":"y","value":{"id":"005"}}]}]}},"allData":false}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        smoke::frame(&[DESCRIBE, PAGE, LAST]),
        smoke::frame(&[REPORT, b"", b""]),
        smoke::frame(&[br#"[{"message":"x","errorCode":"INVALID_FIELD"}]"#, b"", b""]),
        smoke::frame(&[
            br#"{"reportMetadata":{"reportFormat":"MATRIX","detailColumns":[]}}"#,
            b"",
            b"",
        ]),
    ]
}

#[test]
fn salesforce_answers() {
    let seeds = seeds();
    let rows = bicraft_salesforce::read_answer(&smoke::frames(&seeds[0], 3), 10_000).unwrap();
    assert_eq!(rows.columns.len(), 12);
    assert_eq!(rows.rows.len(), 2);
    let report = bicraft_salesforce::read_report(DESCRIBE, 10).unwrap_err();
    assert!(report.message.contains("reportMetadata"));
    let report = bicraft_salesforce::read_report(REPORT, 10).unwrap();
    assert_eq!(report.columns.len(), 4);
    assert_eq!(report.rows.len(), 1);
    let dict: &[&[u8]] = &[
        b"\"done\":false",
        b"\"nextRecordsUrl\":\"/services/data/v1.0/query/x-2\"",
        b"\"type\":\"address\"",
        b"\"dataType\":\"date\"",
        b"\"reportFormat\":\"TABULAR\"",
        b"\"factMap\":{\"T!T\":{\"rows\":[",
        b"{\"amount\":",
        b"\"9999-99-99T99:99:99.9999999999+9999\"",
        b"1e400",
        b"-0",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("salesforce_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
