//! Fuzz smoke test: mutated SAP HANA reply streams must give `Err` or values, never a panic, a
//! hang or an unbounded allocation. Every message is read with the size cap the connection uses,
//! then each part through its parser: result-set metadata, rows of the columns described so far
//! (every value decoder), errors, field lists, the server's sign-in data and its proof, option
//! lists. Mirrors the `hana_replies` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_hana::auth::{self, SCRAMPBKDF2SHA256, SCRAMSHA256, ServerData};
use bicraft_hana::fake::{Col, metadata_part, rows_part};
use bicraft_hana::proto::{
    self, Head, OptValue, Part, Rd, ServerError, attr, function, option, part, segment,
};
use bicraft_hana::types::{self, Meta, code};
use bicraft_hana::{cesu, types::decimal};

/// Reads every message of the stream and every part of each. Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let mut rd = data;
    let mut meta: Vec<Meta> = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = proto::read(&mut rd, 1 << 20) else {
            break;
        };
        for p in &m.parts {
            match p.kind {
                part::RESULT_SET_METADATA => {
                    if let Ok(cols) = types::metadata(&p.data, p.args) {
                        meta = cols;
                    }
                }
                part::RESULT_SET if !meta.is_empty() => {
                    let mut r = Rd::new(&p.data);
                    for _ in 0..p.args {
                        if types::row(&mut r, &meta, 1 << 16).is_err() {
                            break;
                        }
                    }
                }
                part::ERROR => {
                    let _ = proto::parse_errors(&p.data, p.args);
                }
                part::AUTHENTICATION => {
                    for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                        let _ = auth::reply_proof(method, &p.data);
                    }
                    if let Ok(f) = proto::parse_fields(&p.data) {
                        for x in f {
                            for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                                let _ = auth::server_data(method, x);
                            }
                        }
                    }
                }
                part::CONNECT_OPTIONS => {
                    let _ = proto::parse_options(&p.data, p.args);
                }
                _ => {
                    let _ = cesu::decode(&p.data);
                    if let Ok(b) = <[u8; 16]>::try_from(p.data.get(..16).unwrap_or_default()) {
                        let _ = decimal(&b);
                    }
                }
            }
        }
    }
}

/// Every type the connector reads, with a value and a null.
fn columns() -> Vec<Col> {
    [
        code::TINYINT,
        code::SMALLINT,
        code::INT,
        code::BIGINT,
        code::DECIMAL,
        code::REAL,
        code::DOUBLE,
        code::NVARCHAR,
        code::VARBINARY,
        code::DATE,
        code::TIME,
        code::TIMESTAMP,
        code::LONGDATE,
        code::SECONDDATE,
        code::DAYDATE,
        code::SECONDTIME,
        code::BOOLEAN,
        code::NCLOB,
        code::BLOB,
    ]
    .iter()
    .enumerate()
    .map(|(i, c)| Col::new(&format!("C{i}"), *c))
    .collect()
}

fn values() -> Vec<Option<String>> {
    [
        "7",
        "-3",
        "123456",
        "-9000000000",
        "-12.345",
        "1.5",
        "0.25",
        "Zoë 😀",
        "00ff10",
        "2026-12-13",
        "23:59:58.999",
        "2000-02-29 01:02:03.004",
        "2026-12-02 13:45:30.250",
        "1999-12-31 23:59:59",
        "0001-01-01",
        "12:00:00",
        "true",
        "Zoë 😀",
        "00ff10",
    ]
    .iter()
    .map(|s| Some(s.to_string()))
    .collect()
}

/// A plausible reply stream: a sign-in answer, a connect answer, a result set over two
/// messages, an error.
fn seeds() -> Vec<Vec<u8>> {
    let reply = |f: u16| Head::Reply {
        kind: segment::REPLY,
        function: f,
    };
    let cols = columns();
    let rows = vec![values(), vec![None; cols.len()]];
    let server = auth::server_data_fields(&ServerData {
        salt: vec![1; 16],
        challenge: vec![2; 48],
        iterations: Some(15_000),
    })
    .unwrap();
    let auth_part = Part::new(
        part::AUTHENTICATION,
        1,
        proto::fields(&[SCRAMPBKDF2SHA256.as_bytes(), &server]).unwrap(),
    );
    let options = Part::new(
        part::CONNECT_OPTIONS,
        2,
        proto::options(&[
            (option::CLIENT_LOCALE, OptValue::Text("en_US".into())),
            (option::DATA_FORMAT_VERSION2, OptValue::Int(4)),
        ]),
    );
    let error = proto::error_part(&[ServerError {
        code: 259,
        position: 14,
        level: 1,
        state: "HY000".into(),
        text: "invalid table name".into(),
    }]);
    let proof = proto::fields(&[&[0x11; 32]]).unwrap();
    let connect_part = Part::new(
        part::AUTHENTICATION,
        1,
        proto::fields(&[SCRAMPBKDF2SHA256.as_bytes(), &proof]).unwrap(),
    );
    let mut stream = Vec::new();
    stream.extend(proto::encode(0, 0, reply(function::NIL), &[auth_part]).unwrap());
    stream.extend(proto::encode(9, 1, reply(function::CONNECT), &[connect_part, options]).unwrap());
    stream.extend(
        proto::encode(
            9,
            2,
            reply(function::SELECT),
            &[
                metadata_part(&cols),
                Part::new(part::RESULT_SET_ID, 1, 5u64.to_le_bytes().to_vec()),
                rows_part(&cols, &rows, 0).unwrap(),
            ],
        )
        .unwrap(),
    );
    stream.extend(
        proto::encode(
            9,
            3,
            reply(function::FETCH),
            &[rows_part(&cols, &rows, attr::LAST_PACKET).unwrap()],
        )
        .unwrap(),
    );
    let err = Head::Reply {
        kind: segment::ERROR,
        function: function::NIL,
    };
    stream.extend(proto::encode(9, 4, err, &[error]).unwrap());

    // decimals at the ends of decimal128's exponent range and past it (each once rendered as
    // thousands of digits or misread)
    let dec = [Col::new("D", code::DECIMAL)];
    let mut values = Vec::new();
    for biased in [0u128, 12_287, 12_288, 0x3FFF] {
        values.extend_from_slice(&(7u128 | (biased << 113)).to_le_bytes());
    }
    let mut decimals = Part::new(part::RESULT_SET, 4, values);
    decimals.attributes = attr::LAST_PACKET;
    let edges = proto::encode(
        9,
        2,
        reply(function::SELECT),
        &[
            metadata_part(&dec),
            Part::new(part::RESULT_SET_ID, 1, 6u64.to_le_bytes().to_vec()),
            decimals,
        ],
    )
    .unwrap();

    // headers that claim huge lengths and counts
    let mut huge = vec![0u8; 32];
    huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut counts = vec![0u8; 32];
    counts[12..16].copy_from_slice(&64u32.to_le_bytes());
    counts[20..22].copy_from_slice(&i16::MAX.to_le_bytes());
    counts.extend([0xFF; 64]);
    vec![stream, edges, huge, counts]
}

#[test]
fn the_seed_stream_reads_whole() {
    let seed = &seeds()[0];
    let mut rd = seed.as_slice();
    let mut messages = 0;
    let mut meta = Vec::new();
    let mut rows = 0;
    while let Ok(m) = proto::read(&mut rd, 1 << 20) {
        messages += 1;
        if let Some(p) = m.part(part::RESULT_SET_METADATA) {
            meta = types::metadata(&p.data, p.args).unwrap();
        }
        if let Some(p) = m.part(part::RESULT_SET) {
            let mut r = Rd::new(&p.data);
            for _ in 0..p.args {
                types::row(&mut r, &meta, 1 << 16).unwrap();
                rows += 1;
            }
            assert_eq!(r.rest(), 0);
        }
    }
    assert_eq!((messages, rows, meta.len()), (5, 4, columns().len()));
}

#[test]
fn hana_replies() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"\xff\xff\xff\xff",
        b"\xf6",
        b"\xf7",
        b"\x30",
        b"\x21",
        b"\x05",
        b"\x06",
        b"\x70",
        b"\x80\x80",
        SCRAMSHA256.as_bytes(),
        SCRAMPBKDF2SHA256.as_bytes(),
    ];
    smoke::run("hana_replies", &seeds, dict, 20000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
