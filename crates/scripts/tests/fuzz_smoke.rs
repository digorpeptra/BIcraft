//! Fuzz smoke test: mutated answers of a Python or R process (the exchange file a script writes)
//! must give rows or an error, never a panic or a hang. Mirrors the `script_exchange` cargo-fuzz
//! target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use bicraft_scripts::exchange::{read_records, read_table, write_table};

/// Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = read_records(&text, 10_000);
    if let Ok(t) = read_table(&text, 10_000) {
        let _ = write_table(&t);
    }
}

#[test]
fn script_exchange() {
    let seeds: Vec<Vec<u8>> = [
        "a,b,c,d\nint,float,text,logical\n1,2.5,sx,1\n-9223372036854775808,NaN,\"s\"\"q\"\"\n\",0\n,Inf,,\n",
        "d,t,dt,z\ndate,time,datetime,datetimezone\n2026-01-05,23:59:59.999,2026-01-05T10:11:12.5,0001-01-01T00:00:00+14:00\n",
        "only\ntext\nsa\n\nsb\r\n",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for s in &seeds {
        let read = read_table(std::str::from_utf8(s).unwrap(), 100);
        assert!(read.is_ok(), "a seed does not read: {read:?}");
    }
    let dict: &[&[u8]] = &[
        b"\"",
        b"\"\"",
        b",",
        b"\n",
        b"\r\n",
        b"datetimezone",
        b"9999-12-31",
        b"-14:00",
        b"1e999",
        b"T",
        b"-0",
    ];
    smoke::run("script_exchange", &seeds, dict, 30_000, exercise);
}
