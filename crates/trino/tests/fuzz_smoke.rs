//! Fuzz smoke test: mutated Trino answers (the JSON pages of the client protocol, an `error`
//! among them) must give `Err` or rows, never a panic, a hang or an unbounded allocation.
//! Mirrors the `trino_pages` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The reader over one input (shared logic with the fuzz target), at most 10 000 rows.
fn exercise(data: &[u8]) {
    let _ = bicraft_trino::read_answer(data, 10_000);
}

/// An answer over three pages with a column of every type the reader maps.
const ANSWER: &[u8] = br#"{"id":"q1","nextUri":"http://h:8080/v1/statement/queued/q1/1","stats":{"state":"QUEUED"}}
{"id":"q1","nextUri":"http://h:8080/v1/statement/executing/q1/2","columns":[{"name":"v","type":"varchar(3)"},{"name":"c","type":"char(3)"},{"name":"b","type":"boolean"},{"name":"t8","type":"tinyint"},{"name":"i16","type":"smallint"},{"name":"i32","type":"integer"},{"name":"i64","type":"bigint"},{"name":"d","type":"decimal(38,10)"},{"name":"f","type":"double"},{"name":"r","type":"real"},{"name":"dt","type":"date"},{"name":"tm","type":"time(12)"},{"name":"ts","type":"timestamp(12)"},{"name":"tz","type":"timestamp(3) with time zone"},{"name":"vb","type":"varbinary"},{"name":"j","type":"json"},{"name":"u","type":"uuid"},{"name":"a","type":"array(integer)"},{"name":"m","type":"map(varchar,integer)"},{"name":"row","type":"row(x integer, y varchar)"},{"name":"n","type":"unknown"}],"data":[["abc","ab ",true,-128,-32768,2147483647,-9223372036854775808,"-123.4567890123",1.5,"NaN","9999-12-31","23:59:59.999999999999","2026-01-05 10:20:30.123456789012","2026-01-05 10:20:30.125 UTC","AAEC/w==","{\"k\":1}","61f0c404-5cb3-11e7-907b-a6006ad3dba0",[1,null],{"k":1},[1,"y"],null]]}
{"id":"q1","columns":[{"name":"v","type":"varchar(3)"},{"name":"c","type":"char(3)"},{"name":"b","type":"boolean"},{"name":"t8","type":"tinyint"},{"name":"i16","type":"smallint"},{"name":"i32","type":"integer"},{"name":"i64","type":"bigint"},{"name":"d","type":"decimal(38,10)"},{"name":"f","type":"double"},{"name":"r","type":"real"},{"name":"dt","type":"date"},{"name":"tm","type":"time(12)"},{"name":"ts","type":"timestamp(12)"},{"name":"tz","type":"timestamp(3) with time zone"},{"name":"vb","type":"varbinary"},{"name":"j","type":"json"},{"name":"u","type":"uuid"},{"name":"a","type":"array(integer)"},{"name":"m","type":"map(varchar,integer)"},{"name":"row","type":"row(x integer, y varchar)"},{"name":"n","type":"unknown"}],"data":[["",null,false,0,0,0,0,"0","-Infinity",0,"0001-01-01","00:00:00","1970-01-01 00:00:00","2000-02-29 12:00:00.000 -05:30","","null","00000000-0000-0000-0000-000000000000",[],{},[null,null],null]]}"#;
const FAILED: &[u8] = br#"{"id":"q2","nextUri":"http://h/v1/statement/queued/q2/1"}
{"id":"q2","error":{"message":"line 1:8: Column 'x' cannot be resolved","errorCode":47,"errorName":"COLUMN_NOT_FOUND","errorType":"USER_ERROR"}}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        ANSWER.to_vec(),
        FAILED.to_vec(),
        b"{}".to_vec(),
        b"{\"columns\":[],\"data\":[[]]}".to_vec(),
    ]
}

#[test]
fn trino_pages() {
    let seeds = seeds();
    let rows = bicraft_trino::read_answer(&seeds[0], 10_000).unwrap();
    assert_eq!(rows.columns.len(), 21);
    assert_eq!(rows.rows.len(), 2);
    let dict: &[&[u8]] = &[
        b"\"nextUri\":",
        b"\"columns\":",
        b"\"data\":",
        b"\"error\":",
        b"\"type\":\"decimal(",
        b"with time zone",
        b"\"varbinary\"",
        b"\"Infinity\"",
        b"\"9999-99-99 99:99:99.9999999999999\"",
        b"\n",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("trino_pages", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
