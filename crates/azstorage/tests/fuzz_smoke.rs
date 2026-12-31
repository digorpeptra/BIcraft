//! Fuzz smoke test: mutated Azure Storage answers (the Blob service's XML listings of
//! containers and blobs, the Data Lake service's JSON path listings, the Table service's JSON
//! listings of tables and entities, error bodies) must give
//! `Err` or items, never a panic, a hang or an unbounded allocation. Mirrors the
//! `azstorage_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 items.
fn exercise(data: &[u8]) {
    let _ = bicraft_azstorage::read_containers(data, 10_000);
    let _ = bicraft_azstorage::read_blobs(data, 10_000);
    let _ = bicraft_azstorage::read_paths(data, 10_000);
    let _ = bicraft_azstorage::read_tables(data, 10_000);
    let _ = bicraft_azstorage::read_entities(data, 10_000);
    let _ = bicraft_azstorage::read_error(data);
}

const CONTAINERS: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults ServiceEndpoint="https://acct.blob.core.windows.net/"><Containers><Container><Name>raw</Name><Properties><Last-Modified>Mon, 14 Dec 2026 09:30:05 GMT</Last-Modified><Etag>"0x1"</Etag></Properties></Container><Container><Name>logs</Name></Container></Containers><NextMarker>2</NextMarker></EnumerationResults>"#;
const BLOBS: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults ServiceEndpoint="https://acct.blob.core.windows.net/" ContainerName="raw"><Blobs><Blob><Name>sales.csv</Name><Properties><Creation-Time>Sun, 13 Dec 2026 08:00:00 GMT</Creation-Time><Last-Modified>Mon, 14 Dec 2026 09:30:05 GMT</Last-Modified><Content-Length>31</Content-Length><Content-Type>text/csv</Content-Type><BlobType>BlockBlob</BlobType><ResourceType>file</ResourceType></Properties></Blob><Blob><Name Encoded="true">a%00b</Name></Blob><BlobPrefix><Name>d/</Name></BlobPrefix></Blobs><NextMarker /></EnumerationResults>"#;
const PATHS: &[u8] = br#"{"paths":[{"name":"2026","isDirectory":"true","lastModified":"Mon, 14 Dec 2026 09:30:05 GMT","contentLength":"0"},{"name":"2026/a.csv","contentLength":"31","lastModified":"Mon, 14 Dec 2026 09:30:05 GMT","etag":"0x1"},{"name":"b.csv","contentLength":12,"isDirectory":false}]}"#;
const ERROR_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><Error><Code>AuthenticationFailed</Code><Message>Server failed to authenticate the request.</Message></Error>"#;
const ERROR_JSON: &[u8] =
    br#"{"error":{"code":"PathNotFound","message":"The specified path does not exist."}}"#;
const TABLES: &[u8] = br#"{"odata.metadata":"https://acct.table.core.windows.net/$metadata#Tables","value":[{"TableName":"Customers"},{"TableName":"Orders"}]}"#;
const ENTITIES: &[u8] = br#"{"value":[{"PartitionKey":"eu","RowKey":"1","Timestamp":"2026-12-14T09:30:05.1234567Z","N@odata.type":"Edm.Int64","N":"12","D@odata.type":"Edm.Double","D":"NaN","B@odata.type":"Edm.Binary","B":"AQIDBA==","T@odata.type":"Edm.DateTime","T":"2013-08-02T17:37:43.9004348Z","I":7,"F":1.5,"S":"x","L":true}]}"#;
const ERROR_TABLE: &[u8] = br#"{"odata.error":{"code":"TableNotFound","message":{"lang":"en-US","value":"The table specified does not exist."}}}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        CONTAINERS.to_vec(),
        BLOBS.to_vec(),
        PATHS.to_vec(),
        ERROR_XML.to_vec(),
        ERROR_JSON.to_vec(),
        TABLES.to_vec(),
        ENTITIES.to_vec(),
        ERROR_TABLE.to_vec(),
    ]
}

#[test]
fn azstorage_answers() {
    let seeds = seeds();
    let c = bicraft_azstorage::read_containers(&seeds[0], 10_000).unwrap();
    assert_eq!((c.items.len(), c.next.as_deref()), (2, Some("2")));
    let b = bicraft_azstorage::read_blobs(&seeds[1], 10_000).unwrap();
    assert_eq!(b.items.len(), 2);
    assert!(bicraft_azstorage::read_blobs(&seeds[1], 1).is_err());
    assert_eq!(bicraft_azstorage::read_paths(&seeds[2], 10_000).unwrap().len(), 3);
    assert!(bicraft_azstorage::read_error(&seeds[3]).is_some());
    assert!(bicraft_azstorage::read_error(&seeds[4]).is_some());
    assert_eq!(
        bicraft_azstorage::read_tables(&seeds[5], 10_000).unwrap().len(),
        2
    );
    assert_eq!(
        bicraft_azstorage::read_entities(&seeds[6], 10_000).unwrap()[0]
            .properties
            .len(),
        8
    );
    assert!(bicraft_azstorage::read_error(&seeds[7]).is_some());
    let dict: &[&[u8]] = &[
        b"<EnumerationResults>",
        b"<Containers>",
        b"<Blobs>",
        b"<Blob><Name>",
        b"<Name Encoded=\"true\">%",
        b"<NextMarker>",
        b"<Content-Length>9999999999999999999</Content-Length>",
        b"<ResourceType>directory</ResourceType>",
        b"<!DOCTYPE x [<!ENTITY e \"ee\">]>",
        b"&amp;&#x0;",
        b"\"isDirectory\":\"true\"",
        b"\"contentLength\":\"-1\"",
        b"\"paths\":[",
        b"\"value\":[",
        b"\"TableName\":",
        b"@odata.type\":\"Edm.Int64\"",
        b"@odata.type\":\"Edm.Binary\"",
        b"@odata.type\":\"Edm.DateTime\"",
        b"\"odata.error\":",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("azstorage_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
