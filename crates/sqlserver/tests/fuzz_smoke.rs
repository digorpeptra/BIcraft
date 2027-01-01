//! Fuzz smoke test: mutated TDS token streams must give `Err` or tokens, never a panic, a hang or
//! an unbounded allocation. Mirrors the `tds_tokens` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_sqlserver::fake::tok;
use bicraft_sqlserver::token::Tokens;

/// Reads every token of the stream (rows decoded against their columns). Shared logic with the
/// fuzz target.
fn exercise(data: &[u8]) {
    let mut t = Tokens::new(data, 1 << 20);
    for _ in 0..100_000 {
        match t.next_token() {
            Ok(Some(_)) => {}
            _ => break,
        }
    }
}

/// Token streams written from [MS-TDS] with the fake server's builders: a result of every
/// common type, a login answer, errors.
fn seeds() -> Vec<Vec<u8>> {
    let types: &[(&str, &[u8])] = &[
        ("i", tok::INT),
        ("b", tok::BIGINT),
        ("bit", tok::BIT),
        ("f", tok::FLOAT),
        ("d", tok::DATE),
        ("n", tok::NVARCHAR),
        ("v", tok::VARCHAR),
        ("dec", tok::DECIMAL),
        ("dt2", tok::DATETIME2),
        ("tiny", &[0x30]),
        ("money", &[0x6E, 8]),
        ("dt", &[0x6F, 8]),
        ("t", &[0x29, 7]),
        ("dto", &[0x2B, 7]),
        ("g", &[0x24, 16]),
        ("vb", &[0xA5, 0xFF, 0xFF]),
        // text: TYPE_INFO, then the table name (no parts)
        (
            "txt",
            &[0x23, 0xFF, 0xFF, 0xFF, 0x7F, 0x09, 0x04, 0xD0, 0x00, 0x34, 0],
        ),
    ];
    let mut result = tok::columns(types);
    let mut row = tok::row(&[
        &tok::int(Some(7)),
        &tok::bigint(-9),
        &tok::bit(true),
        &tok::float(2.5),
        &tok::date(739_937),
        &tok::nvarchar(Some("héllo")),
        &[3, 0, b'a', 0x80, 0xE9],
        &tok::decimal(-12_345),
        &[8, 1, 2, 3, 4, 5, 6, 7, 8],
        &[200],
        &[8, 0, 0, 0, 0, 0x40, 0xE2, 0x01, 0],
        &[8, 0, 0, 0, 0, 0, 0, 0, 0],
        &[5, 1, 2, 3, 4, 5],
        &[10, 1, 2, 3, 4, 5, 6, 7, 8, 60, 0],
        &[16, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        &[2, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0xAB, 0xCD, 0, 0, 0, 0],
        &[
            16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 2, 0, 0, 0, b'o',
            b'k',
        ],
    ]);
    result.append(&mut row);
    result.extend_from_slice(&[0xD2, 0xFF, 0xFF, 0x01]);
    result.extend_from_slice(&tok::done(2));
    let mut login = tok::envchange_database("Sales");
    login.extend_from_slice(&tok::loginack());
    login.extend_from_slice(&[
        0xE3, 0x0B, 0x00, 0x04, 0x04, b'8', 0, b'1', 0, b'9', 0, b'2', 0, 0x00,
    ]);
    login.extend_from_slice(&tok::done(0));
    let mut error = tok::error(18456, 14, "Login failed for user 'x'.");
    error.extend_from_slice(&tok::done_error());
    vec![result, login, error]
}

#[test]
fn tds_tokens() {
    let seeds = seeds();
    // every seed reads to its end without an error
    for s in &seeds {
        let mut t = Tokens::new(s.as_slice(), 1 << 20);
        while t.next_token().unwrap().is_some() {}
    }
    let dict: &[&[u8]] = &[
        b"\x81",
        b"\xD1",
        b"\xD2",
        b"\xFD",
        b"\xAA",
        b"\xE3",
        b"\xAD",
        b"\xA9",
        b"\xAE",
        b"\xFF\xFF",
        b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
        b"\xE7\xFF\xFF",
        b"\x6A\x11\x26\x00",
    ];
    smoke::run("tds_tokens", &seeds, dict, 20000, exercise);
}

/// Mutated Fabric REST answers (a listing page, its workspaces and items, an error body) give an
/// error or values, never a panic.
fn exercise_fabric(data: &[u8]) {
    use bicraft_sqlserver::fabric::{ItemKind, api_error, item, page, workspace};
    let _ = api_error(401, data);
    if let Ok(p) = page(data) {
        for v in &p.values {
            let _ = workspace(v);
            let _ = item(ItemKind::Warehouse, v);
            let _ = item(ItemKind::Lakehouse, v);
        }
    }
}

#[test]
fn fabric_answers() {
    let seeds: Vec<Vec<u8>> = [
        r#"{"value":[{"id":"6f2c-11","displayName":"Retail","type":"Workspace"}],"continuationToken":"p2","continuationUri":"https://api.fabric.microsoft.com/v1/workspaces?continuationToken=p2"}"#,
        r#"{"value":[{"id":"wh-1","type":"Warehouse","displayName":"Sales","workspaceId":"w","properties":{"connectionString":"x.datawarehouse.fabric.microsoft.com","collationType":"Latin1_General_100_BIN2_UTF8"}}]}"#,
        r#"{"value":[{"id":"lh-1","type":"Lakehouse","displayName":"Lake","properties":{"sqlEndpointProperties":{"connectionString":"y.datawarehouse.fabric.microsoft.com","id":"s","provisioningStatus":"Success"}}}],"continuationToken":null}"#,
        r#"{"requestId":"r","errorCode":"TokenExpired","message":"Access token has expired"}"#,
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for s in &seeds[..3] {
        assert!(!bicraft_sqlserver::fabric::page(s).unwrap().values.is_empty());
    }
    let dict: &[&[u8]] = &[
        b"\"value\"",
        b"\"continuationToken\"",
        b"\"properties\"",
        b"\"sqlEndpointProperties\"",
        b"null",
        b"[]",
        b"{}",
        b"\\u0000",
    ];
    smoke::run("fabric_answers", &seeds, dict, 20000, exercise_fabric);
}

/// Mutated Azure Resource Manager answers of `Synapse.Contents` (a listing page, its
/// subscriptions, workspaces and SQL pools, an error body) give an error or values, never a panic;
/// a workspace read gives its endpoints.
fn exercise_synapse(data: &[u8]) {
    use bicraft_sqlserver::synapse::{arm_error, page, sql_pool, subscription, workspace};
    let _ = arm_error(403, data);
    if let Ok(p) = page(data) {
        for v in &p.values {
            let _ = subscription(v);
            if let Some(w) = workspace(v) {
                let _ = (w.endpoint(false), w.endpoint(true));
            }
            let _ = sql_pool(v);
        }
    }
}

#[test]
fn synapse_answers() {
    let seeds: Vec<Vec<u8>> = [
        r#"{"value":[{"id":"/subscriptions/s-1","subscriptionId":"s-1","displayName":"Prod","state":"Enabled"}],"nextLink":"https://management.azure.com/subscriptions?api-version=2022-12-01&$skipToken=p2"}"#,
        r#"{"value":[{"id":"/subscriptions/s-1/resourceGroups/rg/providers/Microsoft.Synapse/workspaces/ws1","name":"ws1","type":"Microsoft.Synapse/workspaces","properties":{"connectivityEndpoints":{"dev":"https://ws1.dev.azuresynapse.net","sql":"ws1.sql.azuresynapse.net","sqlOnDemand":"ws1-ondemand.sql.azuresynapse.net"}}}]}"#,
        r#"{"value":[{"id":"/subscriptions/s-1/resourceGroups/rg/providers/Microsoft.Synapse/workspaces/ws1/sqlPools/dw","name":"dw","sku":{"name":"DW100c"},"properties":{"status":"Paused","provisioningState":"Succeeded"}}],"nextLink":null}"#,
        r#"{"error":{"code":"AuthorizationFailed","message":"The client does not have authorization"}}"#,
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for s in &seeds[..3] {
        assert!(!bicraft_sqlserver::synapse::page(s).unwrap().values.is_empty());
    }
    let dict: &[&[u8]] = &[
        b"\"value\"",
        b"\"nextLink\"",
        b"\"properties\"",
        b"\"connectivityEndpoints\"",
        b"/subscriptions/",
        b"..",
        b"null",
        b"\\u0000",
    ];
    smoke::run("synapse_answers", &seeds, dict, 20000, exercise_synapse);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
