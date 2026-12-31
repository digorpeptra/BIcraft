//! Fuzz smoke test: mutated Kusto REST answers (v2 frames with rows, progressive fragments,
//! partial failures, errors among the rows; v1 tables of management commands) must give `Err`
//! or rows, never a panic, a hang or an unbounded allocation. Mirrors the `kusto_answers`
//! cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 rows.
fn exercise(data: &[u8]) {
    let _ = bicraft_kusto::read_answer(data, 10_000);
    let _ = bicraft_kusto::read_v1(data, 10_000);
}

/// A v2 answer with a column of every type the reader maps.
const ANSWER: &[u8] = br#"[{"FrameType":"DataSetHeader","IsProgressive":false,"Version":"v2.0"},
{"FrameType":"DataTable","TableId":0,"TableKind":"QueryProperties","TableName":"@ExtendedProperties","Columns":[{"ColumnName":"Value","ColumnType":"dynamic"}],"Rows":[[{"Visualization":null}]]},
{"FrameType":"DataTable","TableId":1,"TableKind":"PrimaryResult","TableName":"PrimaryResult","Columns":[{"ColumnName":"b","ColumnType":"bool"},{"ColumnName":"i","ColumnType":"int"},{"ColumnName":"l","ColumnType":"long"},{"ColumnName":"r","ColumnType":"real"},{"ColumnName":"d","ColumnType":"decimal"},{"ColumnName":"s","ColumnType":"string"},{"ColumnName":"t","ColumnType":"datetime"},{"ColumnName":"ts","ColumnType":"timespan"},{"ColumnName":"g","ColumnType":"guid"},{"ColumnName":"y","ColumnType":"dynamic"}],"Rows":[[true,-2147483648,9223372036854775807,1.5,"-123.4567890123","a\u0000b","2026-01-02T03:04:05.1234567Z","-1.02:03:04.5","74be27de-1e4e-49d9-b579-fe0b331d3642",{"a":[1,null]}],[null,null,null,"NaN",null,"",null,null,null,null]]},
{"FrameType":"DataTable","TableId":2,"TableKind":"QueryCompletionInformation","TableName":"QueryCompletionInformation","Columns":[{"ColumnName":"Payload","ColumnType":"string"}],"Rows":[]},
{"FrameType":"DataSetCompletion","HasErrors":false,"Cancelled":false}]"#;
const PROGRESSIVE: &[u8] = br#"[{"FrameType":"DataSetHeader","IsProgressive":true,"Version":"v2.0"},{"FrameType":"TableHeader","TableId":0,"TableKind":"PrimaryResult","TableName":"PrimaryResult","Columns":[{"ColumnName":"x","ColumnType":"long"}]},{"FrameType":"TableFragment","TableFragmentType":"DataAppend","TableId":0,"Rows":[[1],[2]]},{"FrameType":"TableProgress","TableId":0,"TableProgress":50.0},{"FrameType":"TableCompletion","TableId":0,"RowCount":2},{"FrameType":"DataSetCompletion","HasErrors":false,"Cancelled":false}]"#;
const PARTIAL: &[u8] = br#"[{"FrameType":"DataSetHeader","IsProgressive":false,"Version":"v2.0"},{"FrameType":"DataTable","TableId":1,"TableKind":"PrimaryResult","TableName":"PrimaryResult","Columns":[{"ColumnName":"x","ColumnType":"long"}],"Rows":[[1],{"OneApiErrors":[{"error":{"code":"Internal","message":"x"}}]}]},{"FrameType":"DataSetCompletion","HasErrors":true,"Cancelled":false,"OneApiErrors":[{"error":{"code":"LimitsExceeded","@message":"E_QUERY_RESULT_SET_TOO_LARGE"}}]}]"#;
const V1: &[u8] = br#"{"Tables":[{"TableName":"Table_0","Columns":[{"ColumnName":"DatabaseName","DataType":"String","ColumnType":"string"},{"ColumnName":"IsCurrent","DataType":"Boolean"}],"Rows":[["Samples",false],["Logs",true]]}]}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        ANSWER.to_vec(),
        PROGRESSIVE.to_vec(),
        PARTIAL.to_vec(),
        V1.to_vec(),
        br#"{"error":{"code":"General_BadRequest","message":"m","@message":"Syntax error"}}"#.to_vec(),
    ]
}

#[test]
fn kusto_answers() {
    let seeds = seeds();
    let rows = bicraft_kusto::read_answer(&seeds[0], 10_000).unwrap();
    assert_eq!(rows.columns.len(), 10);
    assert_eq!(rows.rows.len(), 2);
    assert_eq!(bicraft_kusto::read_answer(&seeds[1], 10).unwrap().rows.len(), 2);
    assert!(bicraft_kusto::read_answer(&seeds[2], 10).is_err());
    assert_eq!(bicraft_kusto::read_v1(&seeds[3], 10).unwrap().rows.len(), 2);
    let dict: &[&[u8]] = &[
        b"\"FrameType\":\"DataTable\"",
        b"\"FrameType\":\"TableFragment\"",
        b"\"TableFragmentType\":\"DataReplace\"",
        b"\"TableKind\":\"PrimaryResult\"",
        b"\"HasErrors\":true",
        b"\"ColumnType\":\"decimal\"",
        b"\"ColumnType\":\"datetime\"",
        b"\"9999-99-99T99:99:99.99999999Z\"",
        b"{\"OneApiErrors\":[]}",
        b"\"TableId\":0",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("kusto_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
