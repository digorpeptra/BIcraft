//! Fuzz smoke test: mutated backend message streams must give `Err` or messages, never a panic,
//! a hang or an unbounded allocation, read as PostgreSQL's and as Vertica's (its row
//! descriptions in both layouts). Mirrors the `pg_messages` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests"). IBM Netezza's messages are read as its connection reads them
//! (`netezza_messages`).

use bicraft_postgres::auth::Scram;
use bicraft_postgres::fake::{data_row, encode, error, row_description, vertica_row_description};
use bicraft_postgres::proto::{Backend, read_message};
use bicraft_postgres::types::{self, oid};

/// Reads every message of the stream; each `DataRow` is decoded against the last row
/// description, in both formats; SASL messages go through a SCRAM exchange; every message is
/// also parsed as a Vertica server's, with and without complex types. Shared logic with
/// the fuzz target.
fn exercise(data: &[u8]) {
    let mut rd = data;
    let mut fields = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = read_message(&mut rd, 1 << 20) else {
            break;
        };
        let _ = Backend::parse_vertica(&m, false);
        let _ = Backend::parse_vertica(&m, true);
        match Backend::parse(&m) {
            Ok(Backend::RowDescription(f)) => fields = f,
            Ok(Backend::DataRow(values)) => {
                for (v, f) in values.iter().zip(&fields) {
                    if let Some(b) = v {
                        let _ = types::decode(f.type_oid, 0, b);
                        let _ = types::decode(f.type_oid, 1, b);
                    }
                }
            }
            Ok(Backend::Auth(bicraft_postgres::proto::Auth::SaslContinue(d))) => {
                let mut s = Scram::with_nonce("abc");
                let _ = s.client_final(&d, "pw");
                let _ = s.verify(&d);
            }
            _ => {}
        }
    }
}

const TYPES: &[(&str, u32, &str)] = &[
    ("b", oid::BOOL, "t"),
    ("s", oid::INT2, "-7"),
    ("i", oid::INT4, "42"),
    ("l", oid::INT8, "-9000000000"),
    ("n", oid::NUMERIC, "-12345.6780"),
    ("f", oid::FLOAT4, "0.5"),
    ("d", oid::FLOAT8, "2.25"),
    ("t", oid::TEXT, "héllo"),
    ("v", oid::VARCHAR, "x"),
    ("c", oid::BPCHAR, "ab "),
    ("dt", oid::DATE, "2026-12-02"),
    ("ts", oid::TIMESTAMP, "2026-12-02 10:20:30.5"),
    ("tz", oid::TIMESTAMPTZ, "2026-12-02 10:20:30+00"),
    ("tm", oid::TIME, "10:20:30"),
    ("u", oid::UUID, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
    ("by", oid::BYTEA, "\\x00ff"),
    ("j", oid::JSON, "{}"),
    ("jb", oid::JSONB, "{\"a\": 1}"),
];

/// Answers written with the fake server's builders: a result of every common type in both
/// formats, sign-in messages, an error.
fn seeds() -> Vec<Vec<u8>> {
    let columns: Vec<(String, u32)> = TYPES.iter().map(|(n, o, _)| (n.to_string(), *o)).collect();
    let mut out = Vec::new();
    for format in [0i16, 1] {
        let formats = vec![format; columns.len()];
        let mut s = row_description(&columns, &formats);
        let row: Vec<Option<Vec<u8>>> = TYPES
            .iter()
            .map(|(_, o, t)| Some(encode(*o, format, t)))
            .collect();
        s.extend(data_row(&row));
        s.extend(data_row(&vec![None; columns.len()]));
        s.extend_from_slice(b"C\0\0\0\x0dSELECT 2\0Z\0\0\0\x05I");
        out.push(s);
    }
    let mut sign_in = b"R\0\0\0\x0c\0\0\0\x05\x01\x02\x03\x04".to_vec();
    sign_in.extend_from_slice(b"R\0\0\0\x17\0\0\0\x0aSCRAM-SHA-256\0\0");
    let first = b"r=abcdef,s=QUJD,i=4096";
    sign_in.extend_from_slice(b"R");
    sign_in.extend_from_slice(&(8 + first.len() as i32).to_be_bytes());
    sign_in.extend_from_slice(&11i32.to_be_bytes());
    sign_in.extend_from_slice(first);
    sign_in.extend_from_slice(b"S\0\0\0\x19client_encoding\0UTF8\0K\0\0\0\x0c\0\0\0\x01\0\0\0\x02");
    sign_in.extend(error("FATAL", "28P01", "password authentication failed"));
    out.push(sign_in);
    // a Vertica answer: its row description, rows in text format, a SHA-512 sign-in request
    let mut vertica = vertica_row_description(&columns);
    let row: Vec<Option<Vec<u8>>> = TYPES.iter().map(|(_, o, t)| Some(encode(*o, 0, t))).collect();
    vertica.extend(data_row(&row));
    vertica.extend_from_slice(b"R\0\0\0\x20\0\x01\x02\0\x01\x02\x03\x04\0\0\0\x10");
    vertica.extend_from_slice(b"0123456789abcdef");
    out.push(vertica);
    out
}

#[test]
fn seeds_parse_and_decode() {
    for s in seeds() {
        exercise(&s);
        // every message of a seed frames and parses (the Vertica seed's as Vertica's)
        let mut rd = s.as_slice();
        while !rd.is_empty() {
            let m = read_message(&mut rd, 1 << 20).unwrap();
            Backend::parse(&m)
                .or_else(|_| Backend::parse_vertica(&m, false))
                .unwrap();
        }
    }
    // the seeds themselves read cleanly: every value of both rows decodes
    let s = &seeds()[1];
    let mut rd = s.as_slice();
    let Backend::RowDescription(fields) = Backend::parse(&read_message(&mut rd, 1 << 20).unwrap()).unwrap()
    else {
        panic!("no row description");
    };
    let Backend::DataRow(values) = Backend::parse(&read_message(&mut rd, 1 << 20).unwrap()).unwrap() else {
        panic!("no row");
    };
    for (v, f) in values.iter().zip(&fields) {
        types::decode(f.type_oid, 1, v.as_deref().unwrap()).unwrap();
    }
}

#[test]
fn pg_messages() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"T",
        b"D",
        b"R",
        b"E",
        b"Z\0\0\0\x05I",
        b"\xFF\xFF\xFF\xFF",
        b"\x7F\xFF\xFF\xFF",
        b"\0\0\0\x0b",
        b"\0\0\x06\xa4",
        b"\0\0\0\x14",
        b"\xc0\0",
        b"\0\0\0\x0a",
    ];
    smoke::run("pg_messages", &seeds, dict, 20000, exercise);
}

/// Reads a stream of IBM Netezza's server messages as its connection does (tag, command number,
/// length, body; a binary row's record length after the length): each row description, record
/// description, binary record, text row and error is decoded, never panicking or hanging.
fn exercise_netezza(data: &[u8]) {
    use bicraft_postgres::nz_proto as nz;
    let mut rd = data;
    let mut fields = Vec::new();
    let mut desc: Option<nz::DbosDesc> = None;
    let take = |n: usize, rd: &mut &[u8]| -> Option<Vec<u8>> {
        let head = rd.get(..n)?.to_vec();
        *rd = rd.get(n..).unwrap_or_default();
        Some(head)
    };
    for _ in 0..10_000 {
        let Some(tag) = take(1, &mut rd) else { break };
        let Some(head) = take(8, &mut rd) else { break };
        let mut len = i32::from_be_bytes([head[4], head[5], head[6], head[7]]);
        if tag[0] == b'Y' {
            let Some(r) = take(4, &mut rd) else { break };
            len = i32::from_be_bytes([r[0], r[1], r[2], r[3]]);
        }
        let Ok(len) = usize::try_from(len) else { break };
        if len > 1 << 20 {
            break;
        }
        let Some(body) = take(len, &mut rd) else { break };
        match tag[0] {
            b'T' => fields = nz::row_description(&body).unwrap_or_default(),
            b'X' => desc = nz::dbos_description(&body).ok(),
            b'Y' => {
                if let Some(d) = &desc {
                    let _ = d.values(&body);
                }
            }
            b'D' => {
                let _ = nz::text_row(&body, fields.len(), &mut |v| {
                    if let Some(b) = v {
                        for f in &fields {
                            let _ = types::decode(nz::pg_type(f.type_oid), 0, b);
                        }
                    }
                });
            }
            _ => {
                let _ = nz::message_text(&body);
            }
        }
    }
}

/// Netezza answers written with the fake Netezza server's builders: a row description, a
/// record description and records of every type it writes, text rows, an error.
fn netezza_seeds() -> Vec<Vec<u8>> {
    use bicraft_postgres::fake::netezza::{self as nzfake, Col};
    let cols: Vec<(String, Col)> = [
        ("a", Col::Int1),
        ("b", Col::Int2),
        ("c", Col::Int4),
        ("d", Col::Int8),
        ("e", Col::Float8),
        ("f", Col::Bool),
        ("g", Col::Date),
        ("h", Col::Time),
        ("i", Col::Timestamp),
        ("j", Col::Numeric(9, 2)),
        ("k", Col::Numeric(18, 4)),
        ("l", Col::Numeric(38, 6)),
        ("m", Col::Char(3)),
        ("n", Col::Varchar),
        ("o", Col::NVarchar),
    ]
    .into_iter()
    .map(|(n, c)| (n.to_string(), c))
    .collect();
    let row: Vec<Option<String>> = [
        "-7",
        "300",
        "42",
        "-9000000000",
        "0.5",
        "t",
        "2026-12-02",
        "10:20:30",
        "2026-12-02 10:20:30.5",
        "-12.25",
        "12345.6789",
        "-1234567890123456789.123456",
        "ab",
        "héllo",
        "日本",
    ]
    .iter()
    .map(|t| Some(t.to_string()))
    .collect();
    let mut s = nzfake::frame(b'T', &nzfake::row_description(&cols));
    s.extend(nzfake::frame(b'X', &nzfake::dbos_description(&cols)));
    s.extend(nzfake::record_message(&nzfake::record(&cols, &row)));
    s.extend(nzfake::record_message(&nzfake::record(
        &cols,
        &vec![None; cols.len()],
    )));
    s.extend(nzfake::frame(b'D', &nzfake::text_row(&row)));
    s.extend(nzfake::frame(b'E', b"ERROR:  no\0"));
    s.extend(nzfake::frame(b'Z', &[]));
    vec![s]
}

#[test]
fn netezza_seeds_decode() {
    use bicraft_postgres::nz_proto as nz;
    let s = &netezza_seeds()[0];
    exercise_netezza(s);
    // the seed reads cleanly: the record description fits the row's, every record decodes
    let body = |at: usize| {
        let len = i32::from_be_bytes([s[at + 5], s[at + 6], s[at + 7], s[at + 8]]) as usize;
        (s[at + 9..at + 9 + len].to_vec(), at + 9 + len)
    };
    let (t, at) = body(0);
    let fields = nz::row_description(&t).unwrap();
    let (x, at) = body(at);
    let d = nz::dbos_description(&x).unwrap();
    assert_eq!(d.fields.len(), fields.len());
    let reclen = i32::from_be_bytes([s[at + 9], s[at + 10], s[at + 11], s[at + 12]]) as usize;
    let values = d.values(&s[at + 13..at + 13 + reclen]).unwrap();
    assert!(
        values
            .iter()
            .all(|v| *v != bicraft_data::connect::RemoteValue::Null)
    );
}

#[test]
fn netezza_messages() {
    let seeds = netezza_seeds();
    let dict: &[&[u8]] = &[
        b"T",
        b"X",
        b"Y",
        b"D",
        b"\xFF\xFF\xFF\xFF",
        b"\x7F\xFF\xFF\xFF",
        b"\0\0\x0f\xa0",
        b"\0\0\0\x10",
        b"\xff\xff",
    ];
    smoke::run("netezza_messages", &seeds, dict, 20000, exercise_netezza);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
