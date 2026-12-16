//! Fuzz smoke test: mutated Oracle answers must give `Err` or values, never a panic, a hang or an
//! unbounded allocation. Each input is read as a query's answer (column descriptions, rows through
//! every value decoder, bit vectors, error and status messages, piggybacks) at the TTC field
//! versions of 12.2, 19c and 23ai, as the bodies of accept, refuse and redirect packets, as packet
//! headers, and through the value decoders directly.

use bicraft_oracle::fake::{Col, describe_message, encode_value, error_message};
use bicraft_oracle::proto::{self, Rd, Wr, ccap, msg};
use bicraft_oracle::read_answer;
use bicraft_oracle::types::{self, ora};

const VERSIONS: [u8; 3] = [
    ccap::FIELD_VERSION_12_2,
    ccap::FIELD_VERSION_19_1_EXT_1,
    ccap::FIELD_VERSION_23_4,
];

fn exercise(data: &[u8]) {
    for fv in VERSIONS {
        for ncharset in [proto::CHARSET_AL16UTF16, proto::CHARSET_AL32UTF8] {
            let mut r = Rd::new(data);
            for _ in 0..64 {
                if r.is_empty()
                    || read_answer(&mut r, fv, ncharset, 1 << 16, 1000, &mut |_, _| Ok(())).is_err()
                {
                    break;
                }
            }
        }
    }
    let _ = proto::accept(data);
    let _ = proto::refuse_code(data);
    let _ = proto::redirect_target(data);
    if let Ok(h) = <[u8; 8]>::try_from(data.get(..8).unwrap_or_default()) {
        let _ = proto::packet_len(&h, true, 1 << 20);
        let _ = proto::packet_len(&h, false, 1 << 20);
    }
    let _ = types::number(data);
    let _ = types::datetime(data);
    let _ = types::binary_double(data);
    let _ = types::binary_float(data);
}

/// Every type the connector reads.
fn columns() -> Vec<Col> {
    let mut c: Vec<Col> = [
        ora::NUMBER,
        ora::BINARY_DOUBLE,
        ora::BINARY_FLOAT,
        ora::VARCHAR,
        ora::CHAR,
        ora::DATE,
        ora::TIMESTAMP,
        ora::TIMESTAMP_TZ,
        ora::RAW,
        ora::BOOLEAN,
        ora::LONG,
    ]
    .iter()
    .enumerate()
    .map(|(i, t)| Col::new(&format!("C{i}"), *t))
    .collect();
    c.push(Col::national("N"));
    c.push(Col::always_null("Z"));
    c
}

fn values() -> Vec<&'static str> {
    vec![
        "-123.45",
        "0.5",
        "1.5",
        "Zoë 😀",
        "ab",
        "2026-12-15 10:20:30",
        "2000-02-29 01:02:03.004",
        "2026-12-02 15:45:30.25 +02:00",
        "00ff10",
        "true",
        "long text",
        "Ünïcode",
        "",
    ]
}

/// A query's answer: its columns, two rows (one with values, one of nulls, then one repeating
/// values under a bit vector), the end of its rows.
fn seeds() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for fv in VERSIONS {
        let cols = columns();
        let mut w = Wr::new();
        describe_message(&mut w, fv, &cols);
        w.u8(msg::ROW_DATA);
        for (c, v) in cols.iter().zip(values()) {
            if c.buffer_size == 0 {
                continue;
            }
            w.bytes(&encode_value(c, v, proto::CHARSET_AL16UTF16).unwrap());
            if c.ora == ora::LONG {
                w.ub4(0).ub4(0);
            }
        }
        w.u8(msg::ROW_DATA);
        for c in &cols {
            if c.buffer_size == 0 {
                continue;
            }
            w.u8(0);
            if c.ora == ora::LONG {
                w.ub4(0).ub4(0);
            }
        }
        w.u8(msg::BIT_VECTOR).ub2(1).raw(&[1, 0]);
        w.u8(msg::ROW_DATA).bytes(&[0xC1, 0x02]);
        w.u8(msg::WARNING).ub2(1).ub2(0).ub2(0);
        error_message(&mut w, fv, 0, 3, "");
        error_message(&mut w, fv, 942, 3, "ORA-00942: table or view does not exist");
        out.push(w.0);
    }
    out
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
        (self.next() % (n.max(1) as u64)) as usize
    }
}

fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut d = seed.to_vec();
    for _ in 0..1 + rng.below(4) {
        let i = rng.below(d.len());
        match rng.below(6) {
            0 => d[i] ^= 1 << rng.below(8),
            1 => d[i] = [0, 0x7f, 0x80, 0xfe, 0xff, 0x04][rng.below(6)],
            2 => d.truncate(i),
            3 => d.insert(i, [0xfe, 0xff, 0x84, 0x10][rng.below(4)]),
            4 => {
                d.remove(i.min(d.len().saturating_sub(1)));
            }
            _ => d.splice(i..i, [0x84, 0x7f, 0xff, 0xff, 0xff]).for_each(drop),
        }
        if d.is_empty() {
            break;
        }
    }
    d
}

#[test]
fn seeds_read_whole() {
    for s in seeds() {
        let mut rows = 0;
        let mut r = Rd::new(&s);
        let fv = VERSIONS[seeds().iter().position(|x| *x == s).unwrap()];
        let e = read_answer(&mut r, fv, proto::CHARSET_AL16UTF16, 1 << 16, 10, &mut |_, _| {
            rows += 1;
            Ok(())
        })
        .unwrap()
        .unwrap();
        assert_eq!((rows, e.number, e.cursor_id), (3, 0, 3));
        let e = read_answer(&mut r, fv, proto::CHARSET_AL16UTF16, 1 << 16, 10, &mut |_, _| {
            Ok(())
        })
        .unwrap()
        .unwrap();
        assert_eq!(e.number, 942);
        assert!(r.is_empty());
    }
}

#[test]
fn mutated_answers_never_panic() {
    let mut rng = Rng(0x0BAC_1E5E_ED00_0001);
    for s in seeds() {
        exercise(&s);
        for _ in 0..3000 {
            exercise(&mutate(&s, &mut rng));
        }
    }
    for _ in 0..3000 {
        let n = rng.below(64);
        let d: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        exercise(&d);
    }
}
