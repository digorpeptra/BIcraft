//! Fuzz smoke test: mutated Azure Cosmos DB answers (pages of databases, collections and
//! documents, error bodies) must give `Err` or items, never a panic, a hang or an unbounded
//! allocation, and every document read must convert to an M value or an error. Mirrors the
//! `cosmosdb_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 items.
fn exercise(data: &[u8]) {
    let _ = bicraft_cosmosdb::read_ids(data, "Databases", 10_000);
    let _ = bicraft_cosmosdb::read_ids(data, "DocumentCollections", 10_000);
    if let Ok(p) = bicraft_cosmosdb::read_page(data, "Documents", 10_000) {
        for d in p.items {
            let _ = bicraft_cosmosdb::answer::value(d);
        }
    }
    let _ = bicraft_cosmosdb::read_error(data);
}

const DATABASES: &[u8] = br#"{"_rid":"","Databases":[{"id":"Sales","_rid":"AAAA","_self":"dbs/AAAA/","_etag":"\"0\"","_colls":"colls/","_users":"users/","_ts":1765000000}],"_count":1}"#;
const COLLECTIONS: &[u8] = br#"{"_rid":"AAAA","DocumentCollections":[{"id":"Orders","indexingPolicy":{"indexingMode":"consistent"},"_rid":"AAAAAA==","_docs":"docs/"}],"_count":1}"#;
const DOCUMENTS: &[u8] = br#"{"_rid":"AAAAAA==","Documents":[{"id":"1","customer":{"name":"Ann","tags":["a",null,1.5e3]},"total":12.5,"big":18446744073709551615,"_ts":1765000000}],"_count":1}"#;
const ERROR: &[u8] =
    br#"{"code":"Unauthorized","message":"The input authorization token can't serve the request."}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        DATABASES.to_vec(),
        COLLECTIONS.to_vec(),
        DOCUMENTS.to_vec(),
        ERROR.to_vec(),
    ]
}

#[test]
fn cosmosdb_answers() {
    let seeds = seeds();
    assert_eq!(
        bicraft_cosmosdb::read_ids(&seeds[0], "Databases", 10_000).unwrap(),
        ["Sales"]
    );
    assert_eq!(
        bicraft_cosmosdb::read_ids(&seeds[1], "DocumentCollections", 10_000).unwrap(),
        ["Orders"]
    );
    let docs = bicraft_cosmosdb::read_page(&seeds[2], "Documents", 10_000).unwrap();
    assert!(bicraft_cosmosdb::answer::value(docs.items[0].clone()).is_ok());
    assert!(bicraft_cosmosdb::read_page(&seeds[2], "Documents", 0).is_err());
    assert!(bicraft_cosmosdb::read_error(&seeds[3]).is_some());
    let dict: &[&[u8]] = &[
        b"\"Databases\":[",
        b"\"DocumentCollections\":[",
        b"\"Documents\":[",
        b"{\"id\":",
        b"\"_rid\":\"\"",
        b"\"code\":",
        b"\"message\":",
        b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
        b"{\"a\":{\"a\":{\"a\":{\"a\":{\"a\":{\"a\":",
        b"1e999",
        b"-9223372036854775809",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("cosmosdb_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
