//! Fuzz smoke test: mutated server packet streams must give `Err` or values, never a panic, a
//! hang or an unbounded allocation. Mirrors the `mysql_packets` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests").

use bicraft_mysql::fake::{Col, Out, binary_result_set, err, greeting, ok, result_set};
use bicraft_mysql::proto::{
    Column, parse_binary_row, parse_column, parse_err, parse_handshake, parse_prepared, parse_row,
    read_packet, status,
};
use bicraft_mysql::types::{self, Kind, ReadOptions, field};

/// Every kind a column can have, so each value goes through every decoder.
const KINDS: &[Kind] = &[
    Kind::TinyLogical,
    Kind::Bit1,
    Kind::BitInt,
    Kind::BitWide,
    Kind::Int(bicraft_data::connect::RemoteType::Int64),
    Kind::BigUnsigned,
    Kind::Single,
    Kind::Double,
    Kind::Decimal,
    Kind::Date,
    Kind::DateTime,
    Kind::Time,
    Kind::Text,
    Kind::Binary,
    Kind::Null,
];

/// Reads every packet of the stream (the sequence ids from the first one); the first is read as
/// a handshake, each as an error, an answer to `COM_STMT_PREPARE`, a column definition, and a
/// text row and a binary row of the columns read so far, whose values go through every decoder.
/// Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let mut rd = data;
    let mut seq = data.get(3).copied().unwrap_or(0);
    let mut columns: Vec<Column> = Vec::new();
    for i in 0..10_000 {
        let Ok(p) = read_packet(&mut rd, &mut seq, 1 << 20) else {
            break;
        };
        if i == 0 {
            let _ = parse_handshake(&p);
        }
        let _ = parse_err(&p);
        let _ = parse_prepared(&p);
        let _ = status(&p);
        if let Ok(c) = parse_column(&p) {
            columns.push(c);
            if columns.len() > 64 {
                columns.remove(0);
            }
        }
        if let Ok(values) = parse_row(&p, columns.len()) {
            for (v, c) in values.iter().zip(&columns) {
                if let Some(b) = v {
                    let _ = types::decode(types::kind(c, ReadOptions::default()), b);
                    for k in KINDS {
                        let _ = types::decode(*k, b);
                    }
                }
            }
        }
        if let Ok(values) = parse_binary_row(&p, &columns) {
            for (v, c) in values.iter().zip(&columns) {
                if let Some(b) = v {
                    let _ = types::decode_binary(types::kind(c, ReadOptions::default()), c, b);
                    for k in KINDS {
                        let _ = types::decode_binary(*k, c, b);
                    }
                }
            }
        }
    }
}

fn cols() -> Vec<Col> {
    vec![
        Col::new("i", field::LONG),
        Col::new("u", field::LONGLONG).unsigned(),
        Col::new("tb", field::TINY).length(1),
        Col::new("d", field::NEWDECIMAL),
        Col::new("f", field::FLOAT),
        Col::new("db", field::DOUBLE),
        Col::new("dt", field::DATE),
        Col::new("ts", field::DATETIME),
        Col::new("tm", field::TIME),
        Col::new("y", field::YEAR),
        Col::new("v", field::VAR_STRING),
        Col::new("bn", field::VAR_STRING).binary(),
        Col::new("b1", field::BIT).length(1),
        Col::new("b12", field::BIT).length(12),
        Col::new("j", field::JSON).binary(),
    ]
}

/// Answers written with the fake server's builders: a handshake, a sign-in with a switch, a
/// result set of every common type as text rows and as binary rows, an error.
fn seeds() -> Vec<Vec<u8>> {
    let t = |s: &str| Some(s.as_bytes().to_vec());
    let mut out = Vec::new();
    let mut o = Out::new(0);
    o.packet(&greeting(true, "caching_sha2_password"));
    o.packet(b"\xfemysql_native_password\0abcdefghij0123456789\0");
    o.packet(&[1, 4]);
    o.packet(&ok(2));
    o.packet(&err(1045, "28000", "Access denied"));
    out.push(o.bytes);
    let mut o = Out::new(1);
    let rows = vec![
        vec![
            t("-7"),
            t("18446744073709551615"),
            t("1"),
            t("-12345.6780"),
            t("0.5"),
            t("2.25"),
            t("2026-12-02"),
            t("2026-12-02 10:20:30.5"),
            t("10:20:30"),
            t("2026"),
            t("héllo"),
            Some(vec![0, 0xFF]),
            Some(vec![1]),
            Some(vec![1, 2]),
            t("{\"a\": 1}"),
        ],
        vec![None; 15],
    ];
    result_set(&mut o, &cols(), &rows, 2);
    out.push(o.bytes);
    let mut o = Out::new(1);
    binary_result_set(&mut o, &cols(), &rows, 2);
    out.push(o.bytes);
    out
}

#[test]
fn seeds_parse_and_decode() {
    for s in seeds() {
        exercise(&s);
    }
    // the seeds themselves read cleanly: every value of the first row decodes
    let s = &seeds()[1];
    let mut rd = s.as_slice();
    let mut seq = 1;
    let count = read_packet(&mut rd, &mut seq, 1 << 20).unwrap();
    assert_eq!(count, [15]);
    let columns: Vec<Column> = (0..15)
        .map(|_| parse_column(&read_packet(&mut rd, &mut seq, 1 << 20).unwrap()).unwrap())
        .collect();
    read_packet(&mut rd, &mut seq, 1 << 20).unwrap();
    let row = read_packet(&mut rd, &mut seq, 1 << 20).unwrap();
    for (v, c) in parse_row(&row, 15).unwrap().iter().zip(&columns) {
        types::decode(types::kind(c, ReadOptions::default()), v.unwrap()).unwrap();
    }
    // and as a binary row, to the same values
    let s = &seeds()[2];
    let mut rd = s.as_slice();
    let mut seq = 1;
    for _ in 0..17 {
        read_packet(&mut rd, &mut seq, 1 << 20).unwrap();
    }
    let binary = read_packet(&mut rd, &mut seq, 1 << 20).unwrap();
    let text = parse_row(&row, 15).unwrap();
    for ((v, t), c) in parse_binary_row(&binary, &columns)
        .unwrap()
        .iter()
        .zip(&text)
        .zip(&columns)
    {
        let k = types::kind(c, ReadOptions::default());
        assert_eq!(
            types::decode_binary(k, c, v.unwrap()).unwrap(),
            types::decode(k, t.unwrap()).unwrap(),
            "{}",
            c.name
        );
    }
    let hs = parse_handshake(&read_packet(&mut seeds()[0].as_slice(), &mut 0, 1 << 20).unwrap()).unwrap();
    assert_eq!(
        (hs.nonce.len(), hs.plugin.as_str()),
        (20, "caching_sha2_password")
    );
}

#[test]
fn mysql_packets() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"\xff\xff\xff",
        b"\xfe",
        b"\xfb",
        b"\xfc\xff\xff",
        b"\xfd\x00\x00\x01",
        b"\xfe\x00\x00\x00\x00\x01\x00\x00\x00",
        b"\x0c",
        b"#28000",
        b"0000-00-00",
        b"838:59:59",
        b"-",
        b"\x00\x00\x00\x00",
    ];
    smoke::run("mysql_packets", &seeds, dict, 20000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
