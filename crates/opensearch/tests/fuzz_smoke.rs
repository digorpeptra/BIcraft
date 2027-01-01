//! Fuzz smoke test: mutated OpenSearch SQL answers (JDBC pages with schema, datarows and cursor,
//! and error bodies), Elasticsearch SQL answers (JSON pages with columns, rows and cursor) and
//! Elasticsearch search answers (an opened point in time, `hits.hits[]` with `_id`, `fields` and
//! `sort`) must give `Err` or rows, never a panic, a hang or an unbounded allocation.
//! Mirrors the `opensearch_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target): a page of at most 10 000
/// rows, each value converted by its schema's type, and an error body.
fn exercise(data: &[u8]) {
    for d in [
        bicraft_opensearch::Dialect::OpenSearch,
        bicraft_opensearch::Dialect::Elasticsearch,
    ] {
        if let Ok(page) = bicraft_opensearch::read_page_of(d, data, 10_000) {
            let schema = page.schema.unwrap_or_default();
            for row in &page.rows {
                for ((_, ty), v) in schema.iter().zip(row) {
                    let rt = bicraft_opensearch::answer::remote_type(ty)
                        .unwrap_or(bicraft_data::connect::RemoteType::Any);
                    let _ = bicraft_opensearch::answer::value(rt, ty, v);
                }
            }
        }
    }
    let _ = bicraft_opensearch::read_error(data);
    let _ = bicraft_opensearch::search::read_pit(data);
    if let Ok(hits) = bicraft_opensearch::search::read_hits(data, 10_000) {
        for hit in &hits.hits {
            for (name, values) in &hit.fields {
                let ty = bicraft_opensearch::answer::remote_type(name)
                    .unwrap_or(bicraft_data::connect::RemoteType::Text);
                let _ = bicraft_opensearch::search::cell(ty, name, Some(values));
            }
        }
    }
}

/// A first page with a column of every type the reader maps.
const PAGE: &[u8] = br#"{"schema":[{"name":"k","type":"keyword"},{"name":"t","type":"text"},{"name":"l","type":"long"},{"name":"i","type":"integer"},{"name":"s","type":"short"},{"name":"b","type":"byte"},{"name":"d","type":"double"},{"name":"f","type":"float"},{"name":"ok","type":"boolean"},{"name":"at","type":"timestamp"},{"name":"day","type":"date"},{"name":"tm","type":"time"},{"name":"ip","type":"ip"},{"name":"o","type":"object"}],
"datarows":[["a","b",9223372036854775807,-2147483648,32767,-128,1.5e308,0.25,true,"2026-01-02 03:04:05.123456789","2026-01-02","23:59:59","::1",{"x":1}],
[null,null,null,null,null,null,null,null,null,null,null,null,null,null]],
"total":2,"size":2,"status":200,"cursor":"d:eyJhIjoxfQ=="}"#;
/// An Elasticsearch first page: `columns`, `rows`, `cursor`.
const ES_PAGE: &[u8] = br#"{"columns":[{"name":"k","type":"keyword"},{"name":"h","type":"half_float"},{"name":"sf","type":"scaled_float"},{"name":"at","type":"datetime"},{"name":"ip","type":"ip"},{"name":"u","type":"unsigned_long"}],
"rows":[["a",0.5,12.25,"2026-01-02T03:04:05.123Z","10.0.0.1",18446744073709551615],[null,null,null,null,null,null]],
"cursor":"sDXF1ZXJ5QW5kRmV0Y2gBAAAAAAAAAAEWYUpOYklQMHhRUEtld3RsNnFtYU1hQQ=="}"#;
/// A search page: the point in time's next id, hits with `_id`, `sort` and `fields` (named by
/// the type the smoke test reads them as).
const SEARCH: &[u8] = br#"{"pit_id":"46ToAwMDaWR5BXV1aWQyKwZub2RlXzMAAAAAAAAAACoBYwADaWR4","took":1,"timed_out":false,
"_shards":{"total":1,"successful":1,"skipped":0,"failed":0},
"hits":{"hits":[{"_index":"logs","_id":"a1","_score":null,"sort":[0],"fields":{"keyword":["x"],"long":[9007199254740993],"datetime":["2026-01-02T03:04:05.123Z"],"boolean":[true],"double":[1.5]}},
{"_index":"logs","_id":"a2","sort":[1],"fields":{"keyword":["y","z"],"half_float":[]}}]}}"#;
const ERROR: &[u8] = br#"{"error":{"reason":"Invalid SQL query","details":"no such index [x]","type":"IndexNotFoundException"},"status":404}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        PAGE.to_vec(),
        ERROR.to_vec(),
        br#"{"datarows":[["x"],["y"]],"cursor":"next"}"#.to_vec(),
        br#"{"message":"The security token included in the request is invalid."}"#.to_vec(),
        ES_PAGE.to_vec(),
        br#"{"error":{"root_cause":[{"type":"verification_exception","reason":"Unknown index [x]"}],"type":"verification_exception","reason":"Unknown index [x]"},"status":400}"#.to_vec(),
        SEARCH.to_vec(),
        br#"{"id":"46ToAwMDaWR5BXV1aWQyKwZub2RlXzMAAAAAAAAAACoBYwADaWR4","_shards":{"total":1,"successful":1,"skipped":0,"failed":0}}"#.to_vec(),
    ]
}

#[test]
fn opensearch_answers() {
    let seeds = seeds();
    let page = bicraft_opensearch::read_page(&seeds[0], 10_000).unwrap();
    assert_eq!(page.schema.map(|s| s.len()), Some(14));
    assert_eq!(page.rows.len(), 2);
    let hits = bicraft_opensearch::search::read_hits(SEARCH, 10_000).unwrap();
    assert_eq!(hits.hits.len(), 2);
    let dict: &[&[u8]] = &[
        b"\"schema\"",
        b"\"datarows\"",
        b"\"columns\"",
        b"\"rows\"",
        b"\"cursor\"",
        b"\"hits\"",
        b"\"_id\"",
        b"\"fields\"",
        b"\"sort\"",
        b"\"pit_id\"",
        b"\"_shards\":{\"failed\":1}",
        b"\"type\":\"nested\"",
        b"\"type\":\"date_nanos\"",
        b"\"9999-99-99 99:99:99.9999999999\"",
        b"\"NaN\"",
        b"18446744073709551616",
        b"\"error\"",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("opensearch_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
