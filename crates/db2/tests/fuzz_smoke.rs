//! Fuzz smoke test: mutated DRDA reply streams must give `Err` or values, never a panic, a hang
//! or an unbounded allocation. Mirrors the `db2_replies` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_db2::ddm::{self, Ddm, cp, dss};
use bicraft_db2::fake::{Col, qrydsc, rows_data, sqlca, sqldard};
use bicraft_db2::types::{self, Described, Fd, Rep, Row, Slot, Wire, sqltype};

/// Reads every DSS of the stream and every object of each: SQLCAs, descriptions and
/// descriptors are parsed in both byte orders, and query data is read as rows of the columns
/// described so far, through every value decoder. Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let reps = [
        Rep::client(),
        Rep::new("QTDSQLX86", None, None, None).unwrap(),
        Rep::new("QTDSQL370", None, None, None).unwrap(),
    ];
    let mut rd = data;
    let mut described: Vec<Described> = Vec::new();
    let mut wires: Vec<Wire> = Vec::new();
    for _ in 0..10_000 {
        let Ok(d) = ddm::read_dss(&mut rd, 1 << 20) else {
            break;
        };
        let Ok(objects) = ddm::objects(&d.data) else {
            continue;
        };
        for (code, body) in objects {
            let _ = ddm::param(body, cp::SVRCOD);
            let _ = ddm::param_u16(body, cp::SECCHKCD);
            match code {
                cp::SQLCARD => {
                    for rep in reps {
                        let _ = types::sqlca(&mut Fd::new(body, rep));
                    }
                }
                cp::SQLDARD => {
                    for rep in reps {
                        if let Ok((_, cols)) = types::sqldard(&mut Fd::new(body, rep)) {
                            described = cols;
                        }
                    }
                }
                cp::QRYDSC => {
                    if let Ok(w) = types::qrydsc(body) {
                        wires = w;
                    }
                }
                cp::QRYDTA => {
                    for rep in reps {
                        let slots: Vec<Slot> = wires
                            .iter()
                            .zip(&described)
                            .filter_map(|(w, d)| {
                                Some(Slot {
                                    kind: types::kind(*w, d, rep).ok()?,
                                    nullable: w.nullable,
                                })
                            })
                            .collect();
                        let mut fd = Fd::new(body, rep);
                        for _ in 0..10_000 {
                            match types::row(&mut fd, &slots, 1 << 20) {
                                Ok(Row::Values(_) | Row::Skip) if fd.rest() > 0 => {}
                                _ => break,
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn cols() -> Vec<Col> {
    vec![
        Col::new("I", sqltype::INTEGER).not_null(),
        Col::new("S", sqltype::SMALL),
        Col::new("B", sqltype::BIGINT),
        Col::decimal("D", 11, 3),
        Col::new("F", sqltype::FLOAT),
        Col::new("R", sqltype::FLOAT).length(4),
        Col::new("DT", sqltype::DATE),
        Col::new("TM", sqltype::TIME),
        Col::new("TS", sqltype::TIMESTAMP),
        Col::new("V", sqltype::VARCHAR),
        Col::new("C", sqltype::CHAR).length(3),
        Col::new("G", sqltype::VARGRAPH),
        Col::new("BN", sqltype::VARCHAR).ccsid(0),
        Col::new("L", sqltype::BOOLEAN),
        Col::new("LC", sqltype::CLOB),
        Col::new("LB", sqltype::BLOB),
    ]
}

/// Answers written with the fake server's builders: the sign-in replies, a statement's
/// description, an open query with its descriptor and rows of every common type, an error.
fn seeds() -> Vec<Vec<u8>> {
    let t = |s: &str| Some(s.to_string());
    let rows = vec![
        vec![
            t("-7"),
            t("12"),
            t("-9000000000"),
            t("-12345.678"),
            t("2.25"),
            t("0.5"),
            t("2026-12-02"),
            t("10.20.30"),
            t("2026-12-02-10.20.30.500000"),
            t("héllo"),
            t("ab"),
            t("Zoë"),
            t("00ff"),
            t("true"),
            t("Zoë"),
            t("00ff"),
        ],
        {
            let mut r = vec![None; cols().len()];
            r[0] = t("1");
            r
        },
    ];
    let mut out = Vec::new();
    for little in [true, false] {
        let mut b = Vec::new();
        let sign_in = Ddm::new(cp::SECCHKRM).u16(cp::SVRCOD, 0).u8(cp::SECCHKCD, 0);
        b.extend(ddm::frame(dss::REPLY, 0, 1, &sign_in.encode()));
        let desc = Ddm {
            cp: cp::SQLDARD,
            data: sqldard(little, &cols()),
        };
        b.extend(ddm::frame(dss::OBJECT, 0, 2, &desc.encode()));
        let dsc = Ddm {
            cp: cp::QRYDSC,
            data: qrydsc(&cols()),
        };
        let dta = Ddm {
            cp: cp::QRYDTA,
            data: rows_data(little, &cols(), &rows).unwrap(),
        };
        b.extend(ddm::frame(dss::OBJECT, dss::CHAINED, 3, &dsc.encode()));
        b.extend(ddm::frame(dss::OBJECT, 0, 3, &dta.encode()));
        let err = Ddm {
            cp: cp::SQLCARD,
            data: sqlca(little, -204, "42704", "SHOP.NOTHERE"),
        };
        b.extend(ddm::frame(dss::OBJECT, 0, 4, &err.encode()));
        out.push(b);
    }
    out
}

#[test]
fn seeds_parse_and_decode() {
    for s in seeds() {
        exercise(&s);
    }
    // the seeds themselves read cleanly: both rows of every column, in both byte orders
    for (s, little) in seeds().iter().zip([true, false]) {
        let rep = if little {
            Rep::new("QTDSQLX86", None, None, None).unwrap()
        } else {
            Rep::client()
        };
        let mut rd = s.as_slice();
        let mut objects = Vec::new();
        while let Ok(d) = ddm::read_dss(&mut rd, 1 << 20) {
            for (c, b) in ddm::objects(&d.data).unwrap() {
                objects.push((c, b.to_vec()));
            }
        }
        let get = |code| &objects.iter().find(|(c, _)| *c == code).unwrap().1;
        let (ca, described) = types::sqldard(&mut Fd::new(get(cp::SQLDARD), rep)).unwrap();
        assert!(ca.is_none());
        assert_eq!(described.len(), cols().len());
        let wires = types::qrydsc(get(cp::QRYDSC)).unwrap();
        let slots: Vec<Slot> = wires
            .iter()
            .zip(&described)
            .map(|(w, d)| Slot {
                kind: types::kind(*w, d, rep).unwrap(),
                nullable: w.nullable,
            })
            .collect();
        let mut fd = Fd::new(get(cp::QRYDTA), rep);
        for _ in 0..2 {
            let Ok(Row::Values(v) | Row::Waiting(v, _)) = types::row(&mut fd, &slots, 1 << 20) else {
                panic!("not a row");
            };
            assert_eq!(v.len(), cols().len());
        }
        assert!(matches!(types::row(&mut fd, &slots, 1 << 20), Ok(Row::End)));
        let ca = types::sqlca(&mut Fd::new(get(cp::SQLCARD), rep))
            .unwrap()
            .unwrap();
        assert_eq!((ca.code, ca.state.as_str()), (-204, "42704"));
    }
}

#[test]
fn db2_replies() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"\xd0\x03",
        b"\xd0\x43",
        b"\x80\x08",
        b"\x24\x11",
        b"\x24\x1a",
        b"\x24\x1b",
        b"\x24\x08",
        b"\xff\xff",
        b"\x76\xd0",
        b"\x7f\x00",
        b"\x71\xe0\x54",
        b"\x0e",
        b"\x0f",
        b"\x33",
        b"\x00\x00\x00\x00",
        b"9999-99-99",
    ];
    smoke::run("db2_replies", &seeds, dict, 20000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
