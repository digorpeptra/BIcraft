//! Fuzz smoke test: mutated Delta Sharing answers (listing pages, error bodies, profile files and
//! the newline-delimited JSON of a table's metadata and query, with the Delta schema inside) must
//! give `Err` or values, never a panic, a hang or an unbounded allocation. Mirrors the
//! `deltasharing_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_deltasharing::{AnswerCaps, read_answer, read_error, read_list, read_profile, read_schema};

/// The readers over one input (shared logic with the fuzz target), at most 10 000 items and
/// files, lines of at most 1 MiB.
fn exercise(data: &[u8]) {
    let caps = AnswerCaps {
        max_line: 1 << 20,
        max_files: 10_000,
    };
    let _ = read_answer(data, &caps);
    let _ = read_list(data, 10_000);
    let _ = read_error(data);
    let _ = read_profile(data);
    let _ = read_schema(&String::from_utf8_lossy(data));
}

const ANSWER: &[u8] = br#"{"protocol":{"minReaderVersion":1}}
{"metaData":{"id":"f8d5","format":{"provider":"parquet"},"schemaString":"{\"type\":\"struct\",\"fields\":[{\"name\":\"eventTime\",\"type\":\"timestamp\",\"nullable\":true,\"metadata\":{}},{\"name\":\"amount\",\"type\":\"decimal(10,2)\",\"nullable\":true,\"metadata\":{}},{\"name\":\"date\",\"type\":\"date\",\"nullable\":true,\"metadata\":{}}]}","partitionColumns":["date"],"numFiles":2}}
{"file":{"url":"https://bucket.s3.example/part-0.parquet?sig=1","id":"8b04","partitionValues":{"date":"2021-04-28"},"size":573,"stats":"{\"numRecords\":1}"}}
{"file":{"url":"https://bucket.s3.example/part-1.parquet?sig=2","id":"591d","partitionValues":{"date":null},"size":1001}}
{"refreshToken":"r","minUrlExpirationTimestamp":1652140800000}
"#;
const LIST: &[u8] = br#"{"items":[{"name":"vaccine_share","id":"edacc4a7"},{"name":"sales_share"}],"nextPageToken":"387d4a"}"#;
const ERROR: &[u8] = br#"{"errorCode":"UNAUTHENTICATED","message":"The bearer token is not valid."}"#;
const PROFILE: &[u8] = br#"{"shareCredentialsVersion":1,"endpoint":"https://sharing.example.com/delta-sharing/","bearerToken":"faketoken","expirationTime":"2027-11-12T00:12:29.0Z"}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![ANSWER.to_vec(), LIST.to_vec(), ERROR.to_vec(), PROFILE.to_vec()]
}

#[test]
fn deltasharing_answers() {
    let seeds = seeds();
    let caps = AnswerCaps::default();
    let a = read_answer(&seeds[0], &caps).unwrap();
    assert_eq!((a.metadata.fields.len(), a.files.len()), (3, 2));
    assert_eq!(a.files[1].partition_values[0].1, None);
    let p = read_list(&seeds[1], 10_000).unwrap();
    assert_eq!((p.names.len(), p.next.as_deref()), (2, Some("387d4a")));
    assert!(read_list(&seeds[1], 1).is_err());
    assert_eq!(read_error(&seeds[2]).unwrap().code, "UNAUTHENTICATED");
    assert_eq!(
        read_profile(&seeds[3]).unwrap().endpoint,
        "https://sharing.example.com/delta-sharing/"
    );
    let dict: &[&[u8]] = &[
        b"{\"protocol\":{\"minReaderVersion\":",
        b"{\"metaData\":{",
        b"{\"file\":{\"url\":",
        b"\"schemaString\":",
        b"\"partitionColumns\":[",
        b"\"partitionValues\":{",
        b"\"deltaProtocol\"",
        b"\"deletionVectorFileId\"",
        b"{\"add\":{}}",
        b"{\"errorMessage\":\"x\"}",
        b"\"nextPageToken\":",
        b"\"items\":[",
        b"decimal(38,38)",
        b"99999999999999999999999",
        b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
        b"\\u0000",
        b"\n",
    ];
    smoke::run("deltasharing_answers", &seeds, dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
