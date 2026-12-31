//! Fuzz smoke test: mutated Snowflake SQL API answers (a statement's HTTP 200 answer, then its
//! result partitions, plain or gzip-compressed JSON) must give `Err` or rows, never a panic, a
//! hang or an unbounded allocation. Mirrors the `snowflake_answers` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests").

use std::io::Write as _;

/// The reader over one input (shared logic with the fuzz target): three frames, the statement's
/// answer and partitions 1 and 2, read with a 1 MiB body cap and at most 10 000 rows.
fn exercise(data: &[u8]) {
    let bodies = smoke::frames(data, 3);
    let _ = bicraft_snowflake::read_answer(&bodies, 1 << 20, 10_000);
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(bytes).unwrap();
    enc.finish().unwrap()
}

/// An answer with a column of every type the reader maps, over three partitions.
const ANSWER: &[u8] = br#"{"code":"090001","statementHandle":"01b2-c3d4_e5","resultSetMetaData":{"numRows":4,"format":"jsonv2","partitionInfo":[{"rowCount":2},{"rowCount":1},{"rowCount":1}],"rowType":[{"name":"N","type":"fixed","precision":38,"scale":0},{"name":"I","type":"fixed","precision":18,"scale":0},{"name":"M","type":"fixed","precision":18,"scale":2},{"name":"R","type":"real"},{"name":"T","type":"text","collation":"en-ci"},{"name":"B","type":"boolean"},{"name":"D","type":"date"},{"name":"TM","type":"time"},{"name":"NTZ","type":"timestamp_ntz"},{"name":"TZ","type":"timestamp_tz"},{"name":"BIN","type":"binary"},{"name":"V","type":"variant"}]},"data":[["99999999999999999999999999999999999999","-9223372036854775808","12.50","1.5e308","a","true","19782","43200.000000000","1735689600.123456789","1735689600.000000000 1500","0aFF","{\"a\":[1]}"],[null,null,null,null,null,null,null,null,null,null,null,null]]}"#;
const PARTITION: &[u8] = br#"{"data":[["1","2","-0.01","-inf","","false","-719162","86399.999999999","-62135596800.000000000","253402300799.999999999 0","","[]"]]}"#;
const PARTITION2: &[u8] =
    br#"{"data":[["-0","+7","0.001","NaN","\u0000","1","2932896","0","0","0 2880",null,"null"]]}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        smoke::frame(&[ANSWER, PARTITION, PARTITION2]),
        smoke::frame(&[ANSWER, &gzip(PARTITION), &gzip(PARTITION2)]),
        smoke::frame(&[
            br#"{"statementHandle":"h","resultSetMetaData":{"rowType":[{"name":"X","type":"text"}]},"data":[["x"]]}"#,
            b"",
            b"",
        ]),
        smoke::frame(&[
            br#"{"resultSetMetaData":{"format":"arrowv1"}}"#,
            br#"{"data":null}"#,
            br#"{"data":[1]}"#,
        ]),
    ]
}

#[test]
fn snowflake_answers() {
    let seeds = seeds();
    for s in &seeds[..2] {
        let rows = bicraft_snowflake::read_answer(&smoke::frames(s, 3), 1 << 20, 10_000).unwrap();
        assert_eq!(rows.columns.len(), 12);
        assert_eq!(rows.rows.len(), 4);
    }
    let dict: &[&[u8]] = &[
        b"\"type\":\"",
        b"fixed",
        b"timestamp_tz",
        b"\"partitionInfo\":[{},{},{},{}]",
        b"\"numRows\":18446744073709551615",
        b"\"precision\":-1",
        b"\"scale\":99",
        b"[null]",
        b"\"-1e-400\"",
        b"\"99999999999999999999.999999999\"",
        b" -99999",
        b"\x1f\x8b\x08\x00\x00\x00\x00\x00",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("snowflake_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
