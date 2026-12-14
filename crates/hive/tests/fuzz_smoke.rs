//! Fuzz smoke test: mutated HiveServer2 replies must give `Err` or values, never a panic, a hang
//! or an unbounded allocation. Each mutated message is read with a size cap, then through every
//! reply parser: the status, the result-set metadata, and the rows of a row set for the columns
//! described.

use bicraft_data::connect::{RemoteColumn, RemoteType};
use bicraft_hive::cli::{self, ColumnDesc};
use bicraft_hive::thrift::{self, Fields, Val, kind, ty};
use bicraft_hive::types::{self, id};

fn ok() -> Val {
    Val::Struct(Fields::new().with(1, Val::I32(0)))
}

fn metadata_reply() -> Vec<u8> {
    let desc = |name: &str, t: i32| {
        Val::Struct(
            Fields::new()
                .with(1, Val::text(name))
                .with(
                    2,
                    Val::Struct(Fields::new().with(
                        1,
                        Val::List(
                            ty::STRUCT,
                            vec![Val::Struct(
                                Fields::new().with(1, Val::Struct(Fields::new().with(1, Val::I32(t)))),
                            )],
                        ),
                    )),
                )
                .with(3, Val::I32(1)),
        )
    };
    let body = Fields::new().with(
        0,
        Val::Struct(Fields::new().with(1, ok()).with(
            2,
            Val::Struct(Fields::new().with(
                1,
                Val::List(
                    ty::STRUCT,
                    vec![
                        desc("a", id::INT),
                        desc("b", id::STRING),
                        desc("c", id::TIMESTAMP),
                    ],
                ),
            )),
        )),
    );
    thrift::message("GetResultSetMetadata", kind::REPLY, 3, &body).unwrap_or_default()
}

fn fetch_reply() -> Vec<u8> {
    let col = |member: i16, values: Val| {
        Val::Struct(Fields::new().with(
            member,
            Val::Struct(Fields::new().with(1, values).with(2, Val::Bin(vec![0b10]))),
        ))
    };
    let rowset = Fields::new()
        .with(1, Val::I64(0))
        .with(2, Val::List(ty::STRUCT, Vec::new()))
        .with(
            3,
            Val::List(
                ty::STRUCT,
                vec![
                    col(4, Val::I32s(vec![1, 2, 3])),
                    col(7, Val::Bins(vec![b"x".to_vec(), Vec::new(), b"z".to_vec()])),
                    col(
                        7,
                        Val::Bins(vec![
                            b"2026-01-02 03:04:05.6".to_vec(),
                            Vec::new(),
                            b"2026-12-31 23:59:59".to_vec(),
                        ]),
                    ),
                ],
            ),
        );
    let body = Fields::new().with(
        0,
        Val::Struct(
            Fields::new()
                .with(1, ok())
                .with(2, Val::Bool(false))
                .with(3, Val::Struct(rowset)),
        ),
    );
    thrift::message("FetchResults", kind::REPLY, 4, &body).unwrap_or_default()
}

fn columns(desc: &[ColumnDesc]) -> Vec<RemoteColumn> {
    desc.iter().map(types::column).collect()
}

/// Reads the message and runs every parser over it.
fn exercise(data: &[u8], cols: &[RemoteColumn]) {
    let Ok(m) = thrift::read_message(&mut &data[..], 1 << 20) else {
        return;
    };
    let Some(reply) = m.body.strct(0) else {
        return;
    };
    let _ = cli::status_of(reply);
    if let Ok(desc) = cli::schema_of(reply) {
        let _ = columns(&desc);
    }
    if let Some(rs) = reply.strct(3) {
        let _ = types::rows(cols, rs);
    }
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn mutated_replies_never_panic() {
    let meta = metadata_reply();
    let fetch = fetch_reply();
    let m = thrift::read_message(&mut meta.as_slice(), 1 << 20).unwrap();
    let desc = cli::schema_of(m.body.strct(0).unwrap()).unwrap();
    let cols = columns(&desc);
    assert_eq!(
        cols.iter().map(|c| c.ty).collect::<Vec<_>>(),
        [RemoteType::Int32, RemoteType::Text, RemoteType::DateTime]
    );
    let f = thrift::read_message(&mut fetch.as_slice(), 1 << 20).unwrap();
    let rows = types::rows(&cols, f.body.strct(0).unwrap().strct(3).unwrap()).unwrap();
    assert_eq!(rows.len(), 3);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for seed in [&meta, &fetch] {
        for _ in 0..20_000 {
            let mut d = seed.clone();
            for _ in 0..=rng.below(4) {
                if d.is_empty() {
                    break;
                }
                let i = rng.below(d.len());
                match rng.below(5) {
                    0 => d[i] = rng.next() as u8,
                    1 => d[i] ^= 1 << rng.below(8),
                    2 => d.truncate(i),
                    3 => d.insert(i, [0x00, 0x7F, 0xFF, ty::LIST, ty::STRUCT][rng.below(5)]),
                    _ => {
                        let n = rng.below(8).min(d.len() - i);
                        d.drain(i..i + n);
                    }
                }
            }
            exercise(&d, &cols);
        }
    }
    // random bytes
    for _ in 0..5_000 {
        let n = rng.below(64);
        let d: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        exercise(&d, &cols);
    }
}
