//! Fuzz smoke test: mutated Exasol server streams must give `Err` or values, never a panic, a
//! hang or an unbounded allocation. The stream is read as the client reads it: the WebSocket
//! frames (`ws::read_message`, 1 MiB cap per message, pings answered into a sink), each text
//! message through the JSON reader and the reply parsers: the status and error, the public key of
//! the sign-in and the RSA key built from it, an execute answer's result set (every value decoded
//! by its column's type), a fetch answer against the columns read so far. Mirrors the
//! `exasol_replies` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use std::io::{Read, Write};

use bicraft_exasol::json::{self, Json};
use bicraft_exasol::proto::{self, Reply};
use bicraft_exasol::rsa::PublicKey;
use bicraft_exasol::types::{self, DataType};
use bicraft_exasol::ws::{self, Message, op};

/// The server's bytes to read, the client's writes dropped.
struct Stream<'a>(&'a [u8]);

impl Read for Stream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Stream<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Reads every message of the stream and every reply in it. Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let mut s = Stream(data);
    let mut columns: Vec<DataType> = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = ws::read_message(&mut s, 1 << 20) else {
            break;
        };
        let Message::Text(text) = m else {
            continue;
        };
        let Ok(Reply::Ok(data)) = proto::reply(&text) else {
            let _ = json::parse(&text);
            continue;
        };
        if let Ok((n, e)) = proto::public_key(&data) {
            let _ = PublicKey::from_hex(&n, &e).map(|k| k.encrypt_password("pw"));
        }
        if let Ok(rs) = proto::result_set(&data) {
            columns = rs.columns.iter().map(|c| c.ty.clone()).collect();
            for (ty, col) in columns.iter().zip(&rs.data) {
                for v in col {
                    let _ = types::value(ty, v, 1 << 16);
                }
            }
        } else if !columns.is_empty()
            && let Ok((_, cols)) = proto::fetched(&data, columns.len())
        {
            for (ty, col) in columns.iter().zip(&cols) {
                for v in col {
                    let _ = types::value(ty, v, 1 << 16);
                }
            }
        }
        if let Json::Obj(members) = &data {
            for (_, v) in members {
                let _ = DataType::parse(v);
            }
        }
    }
}

fn text(t: &str) -> Vec<u8> {
    ws::frame(op::TEXT, true, t.as_bytes(), None)
}

const KEY: &str = include_str!("../testdata/login-key.txt");

fn key_part(name: &str) -> &'static str {
    KEY.lines()
        .find_map(|l| l.strip_prefix(name).and_then(|r| r.strip_prefix('=')))
        .unwrap()
}

const RESULT: &str = r#"{"status":"ok","responseData":{"numResults":1,"results":[{"resultType":"resultSet","resultSet":{"numColumns":9,"numRows":3,"numRowsInMessage":2,"resultSetHandle":1,"columns":[{"name":"A","dataType":{"type":"DECIMAL","precision":18,"scale":0}},{"name":"B","dataType":{"type":"DECIMAL","precision":36,"scale":2}},{"name":"C","dataType":{"type":"DOUBLE"}},{"name":"D","dataType":{"type":"BOOLEAN"}},{"name":"E","dataType":{"type":"VARCHAR","size":20,"characterSet":"UTF8"}},{"name":"F","dataType":{"type":"DATE"}},{"name":"G","dataType":{"type":"TIMESTAMP","withLocalTimeZone":false}},{"name":"H","dataType":{"type":"INTERVAL DAY TO SECOND","precision":2,"fraction":3}},{"name":"I","dataType":{"type":"CHAR","size":1,"characterSet":"ASCII"}}],"data":[[1,null],["12.50","-0.01"],[0.5,1E300],[true,false],["Zoë","😀"],["2026-12-13","2000-02-29"],["2026-12-13 23:59:59.999999","0001-01-01 00:00:00.000"],["+04 03:02:01.000",null],["a","b"]]}}]}}"#;

const FETCH: &str = r#"{"status":"ok","responseData":{"numRows":1,"data":[[-9],["99999999999999999999999999999999.99"],[-1.5E-3],[null],["x"],[null],["1999-12-31 00:00:00"],["-01 00:00:00.000"],[" "]]}}"#;

/// A plausible server stream: the sign-in answers, a result set over an answer and a fetch,
/// frames fragmented and pings between them; an error; the edges of the frame lengths.
fn seeds() -> Vec<Vec<u8>> {
    let login = format!(
        r#"{{"status":"ok","responseData":{{"publicKeyPem":"-","publicKeyModulus":"{}","publicKeyExponent":"{}"}}}}"#,
        key_part("n"),
        key_part("e")
    );
    let signed =
        r#"{"status":"ok","responseData":{"sessionId":1,"protocolVersion":3,"releaseVersion":"8.0.0"}}"#;
    let error = r#"{"status":"error","exception":{"text":"object T not found","sqlCode":"42000"}}"#;
    let mut stream = [text(&login), text(signed)].concat();
    let r = RESULT.as_bytes();
    let (a, b) = r.split_at(r.len() / 2);
    stream.extend(ws::frame(op::TEXT, false, a, None));
    stream.extend(ws::frame(op::PING, true, b"hb", None));
    stream.extend(ws::frame(op::CONTINUATION, true, b, None));
    stream.extend(text(FETCH));
    stream.extend(text(r#"{"status":"ok"}"#));
    stream.extend(text(error));
    stream.extend(ws::frame(op::CLOSE, true, b"\x03\xe8bye", None));
    // the 16- and 64-bit lengths
    let mut edges = ws::frame(op::TEXT, true, &[b' '; 300], None);
    edges.extend(ws::frame(op::BINARY, true, &[0; 70_000], None));
    edges.extend(text(signed));
    // a frame announcing more than it holds, and nested arrays
    let mut huge = vec![0x81, 127];
    huge.extend_from_slice(&(1u64 << 40).to_be_bytes());
    let deep = text(&format!(r#"{{"status":"ok","responseData":{}}}"#, "[".repeat(70)));
    vec![stream, edges, huge, deep]
}

#[test]
fn the_seed_stream_reads_whole() {
    let seed = &seeds()[0];
    let mut s = Stream(seed);
    let mut texts = Vec::new();
    while let Ok(m) = ws::read_message(&mut s, 1 << 20) {
        if let Message::Text(t) = m {
            texts.push(t);
        }
    }
    assert_eq!(texts.len(), 6);
    let Reply::Ok(login) = proto::reply(&texts[0]).unwrap() else {
        panic!("not ok")
    };
    let (n, e) = proto::public_key(&login).unwrap();
    PublicKey::from_hex(&n, &e).unwrap();
    let Reply::Ok(data) = proto::reply(&texts[2]).unwrap() else {
        panic!("not ok")
    };
    let rs = proto::result_set(&data).unwrap();
    let mut values = 0;
    for (c, col) in rs.columns.iter().zip(&rs.data) {
        for v in col {
            types::value(&c.ty, v, 1 << 16).unwrap();
            values += 1;
        }
    }
    let Reply::Ok(more) = proto::reply(&texts[3]).unwrap() else {
        panic!("not ok")
    };
    let (rows, cols) = proto::fetched(&more, rs.columns.len()).unwrap();
    for (c, col) in rs.columns.iter().zip(&cols) {
        for v in col {
            types::value(&c.ty, v, 1 << 16).unwrap();
        }
    }
    assert_eq!((values, rows, rs.num_rows), (18, 1, 3));
    assert!(matches!(proto::reply(&texts[5]).unwrap(), Reply::Error(_)));
}

#[test]
fn exasol_replies() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"\x81",
        b"\x01",
        b"\x00",
        b"\x89\x00",
        b"\x8a\x00",
        b"\x7e\xff\xff",
        b"\x7f",
        b"\"resultSetHandle\":",
        b"\"numRows\":",
        b"\"numRowsInMessage\":",
        b"\"dataType\":",
        b"\"DECIMAL\"",
        b"\"TIMESTAMP\"",
        b"\"status\":\"ok\"",
    ];
    smoke::run("exasol_replies", &seeds, dict, 20000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
