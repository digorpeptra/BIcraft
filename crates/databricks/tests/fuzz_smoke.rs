//! Fuzz smoke test: mutated Databricks Statement Execution API answers (the statement's answer
//! with its manifest and first chunk, further chunks, external links' result files) must give
//! `Err` or rows, never a panic, a hang or an unbounded allocation. Mirrors the
//! `databricks_answers` cargo-fuzz target (docs/fuzzing.md).

/// The reader over one input (shared logic with the fuzz target): four frames, read in the order
/// a query asks for them (the statement's answer, then each chunk and external link's file), at
/// most 10 000 rows.
fn exercise(data: &[u8]) {
    let bodies = smoke::frames(data, 4);
    let _ = bicraft_databricks::read_answer(&bodies, 10_000);
}

/// A statement with a column of every type the reader maps: an inline first chunk, a chunk of
/// external links, the linked file, a last inline chunk.
const ANSWER: &[u8] = br#"{"statement_id":"01ef-a","status":{"state":"SUCCEEDED"},"manifest":{"format":"JSON_ARRAY","schema":{"column_count":14,"columns":[{"name":"s","type_name":"STRING","type_text":"string collate UTF8_LCASE","position":0},{"name":"b","type_name":"BOOLEAN","position":1},{"name":"i8","type_name":"TINYINT","position":2},{"name":"i16","type_name":"SMALLINT","position":3},{"name":"i32","type_name":"INT","position":4},{"name":"i64","type_name":"BIGINT","position":5},{"name":"f","type_name":"FLOAT","position":6},{"name":"d","type_name":"DOUBLE","position":7},{"name":"m","type_name":"DECIMAL","type_text":"decimal(38,18)","position":8},{"name":"dt","type_name":"DATE","position":9},{"name":"ts","type_name":"TIMESTAMP","position":10},{"name":"bin","type_name":"BINARY","position":11},{"name":"v","type_name":"VOID","position":12},{"name":"x","type_name":"INTERVAL","type_text":"interval day to second","position":13}]},"total_row_count":4,"total_chunk_count":3,"truncated":false},"result":{"chunk_index":0,"row_offset":0,"row_count":2,"data_array":[["a","true","-128","32767","-2147483648","9223372036854775807","1.5","-Infinity","-12.500000000000000000","2026-01-05","2026-01-05T10:00:00.123+02:00","SGVsbG8=",null,"1 02:03:04.000000000"],[null,null,null,null,null,null,null,null,null,null,null,null,null,null]],"next_chunk_index":1}}"#;
const LINKS: &[u8] = br#"{"chunk_index":1,"external_links":[{"chunk_index":1,"row_count":1,"external_link":"https://bucket.example.com/r?sig=x","expiration":"2026-01-05T10:15:00Z","http_headers":{"x-ms-blob-type":"BlockBlob"},"next_chunk_index":2}]}"#;
const FILE: &[u8] = br#"[["\u00e9","FALSE","0","0","0","0","NaN","1e308","0.1","0001-01-01","9999-12-31 23:59:59.9999999Z","","x","{}"]]"#;
const LAST: &[u8] = br#"{"chunk_index":2,"data_array":[["","false","1","2","3","-4","inf","5","+6","1970-01-01","1969-12-31T23:59-14:00","QQ",null,"[1,2]"]]}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        smoke::frame(&[ANSWER, LINKS, FILE, LAST]),
        smoke::frame(&[
            br#"{"statement_id":"x","status":{"state":"SUCCEEDED"},"manifest":{"truncated":true}}"#,
            b"",
            b"",
            b"",
        ]),
        smoke::frame(&[
            br#"{"status":{"state":"SUCCEEDED"},"manifest":{"schema":{"columns":[{"name":"a","position":18446744073709551615},{"name":"b"}]}},"result":{"next_chunk_index":7}}"#,
            br#"{"next_chunk_index":7}"#,
            br#"{"data_array":[["1","2"]],"next_chunk_index":0}"#,
            br#"{"data_array":[[1,2],{"a":1}]}"#,
        ]),
        smoke::frame(&[
            br#"{"status":{"state":"FAILED","error":{"error_code":"BAD_REQUEST","message":"x"}}}"#,
            b"[]",
            b"null",
            b"[[]]",
        ]),
    ]
}

#[test]
fn databricks_answers() {
    let seeds = seeds();
    let rows = bicraft_databricks::read_answer(&smoke::frames(&seeds[0], 4), 10_000).unwrap();
    assert_eq!(rows.columns.len(), 14);
    assert_eq!(rows.rows.len(), 4);
    let dict: &[&[u8]] = &[
        b"\"type_name\":\"",
        b"TIMESTAMP",
        b"DECIMAL",
        b"\"next_chunk_index\":",
        b"\"external_links\":[{}]",
        b"\"data_array\":[[",
        b"\"truncated\":true",
        b"\"position\":-1",
        b"\"9999-12-31T23:59:59-23:59\"",
        b"\"0000-00-00\"",
        b"\"====\"",
        b"\"-9223372036854775809\"",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("databricks_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
