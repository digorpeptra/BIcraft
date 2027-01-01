//! Fuzz smoke test: mutated BigQuery REST answers (a `jobs.query` response, then the
//! `jobs.getQueryResults` polls and pages that follow it) must give `Err` or rows, never a
//! panic, a hang or an unbounded allocation. Mirrors the `bigquery_answers` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests").

/// The reader over one input (shared logic with the fuzz target): three frames, at most
/// 10 000 rows.
fn exercise(data: &[u8]) {
    let _ = bicraft_bigquery::read_answer(&smoke::frames(data, 3), 10_000);
}

/// A first response that is not complete, then a page with a column of every type the reader
/// maps, then the last page.
const POLL: &[u8] = br#"{"kind":"bigquery#queryResponse","jobComplete":false,"jobReference":{"projectId":"p","jobId":"job_1","location":"EU"}}"#;
const PAGE: &[u8] = br#"{"jobComplete":true,"jobReference":{"projectId":"p","jobId":"job_1"},"schema":{"fields":[{"name":"s","type":"STRING"},{"name":"c","type":"STRING","collation":"und:ci"},{"name":"i","type":"INTEGER"},{"name":"f","type":"FLOAT"},{"name":"n","type":"NUMERIC"},{"name":"bn","type":"BIGNUMERIC"},{"name":"b","type":"BOOLEAN"},{"name":"by","type":"BYTES"},{"name":"d","type":"DATE"},{"name":"dt","type":"DATETIME"},{"name":"t","type":"TIME"},{"name":"ts","type":"TIMESTAMP"},{"name":"g","type":"GEOGRAPHY"},{"name":"j","type":"JSON"},{"name":"r","type":"RECORD","mode":"REPEATED","fields":[{"name":"k","type":"STRING"},{"name":"v","type":"FLOAT64"}]}]},"rows":[{"f":[{"v":"a"},{"v":"B"},{"v":"-9223372036854775808"},{"v":"-Infinity"},{"v":"99999999999999999999999999999.999999999"},{"v":"1.5E-38"},{"v":"true"},{"v":"AQID"},{"v":"9999-12-31"},{"v":"2026-01-05T10:20:30.123456"},{"v":"23:59:59.999999"},{"v":"-6.21355968E10"},{"v":"POINT(1 2)"},{"v":"{\"a\":[1,2]}"},{"v":[{"v":{"f":[{"v":"k"},{"v":"NaN"}]}}]}]}],"pageToken":"o1"}"#;
const LAST: &[u8] = br#"{"jobComplete":true,"rows":[{"f":[{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":null},{"v":[]}]}]}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        smoke::frame(&[POLL, PAGE, LAST]),
        smoke::frame(&[PAGE, LAST, b""]),
        smoke::frame(&[br#"{"error":{"code":400,"message":"x"}}"#, b"", b""]),
        smoke::frame(&[br#"{"jobComplete":true,"schema":{"fields":[{"name":"x","type":"RECORD","fields":[{"name":"y","type":"RECORD","fields":[]}]}]},"rows":[{"f":[{"v":{"f":[{"v":{"f":[]}}]}}]}]}"#, b"", b""]),
    ]
}

#[test]
fn bigquery_answers() {
    let seeds = seeds();
    let rows = bicraft_bigquery::read_answer(&smoke::frames(&seeds[0], 3), 10_000).unwrap();
    assert_eq!(rows.columns.len(), 15);
    assert_eq!(rows.rows.len(), 2);
    let dict: &[&[u8]] = &[
        b"\"jobComplete\":false",
        b"\"pageToken\":\"o2\"",
        b"\"mode\":\"REPEATED\"",
        b"\"type\":\"RECORD\"",
        b"\"type\":\"TIMESTAMP\"",
        b"{\"v\":",
        b"{\"f\":[",
        b"\"1e100\"",
        b"\"-9.99E99\"",
        b"\"9999-99-99T99:99:99.9999999999\"",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("bigquery_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
