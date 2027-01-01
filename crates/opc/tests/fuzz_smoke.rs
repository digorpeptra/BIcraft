//! Fuzz smoke test (M7.3): mutated ZIP packages and text parts must give `Err` or a value, never
//! a panic, a hang or an unbounded allocation. Mirrors the `opc_package` and `opc_text` cargo-fuzz
//! targets (docs/dev/checks.md, "The smoke tests") with a deterministic mutation loop that runs in `cargo test`.

use bicraft_opc::{Encoding, Package, decode_text, encode_text};

fn package_seeds() -> Vec<Vec<u8>> {
    let layout = r#"{"sections":[{"name":"ReportSection","displayName":"Page 1","visualContainers":[]}]}"#;
    let mut a = Package::default();
    a.put(
        "[Content_Types].xml",
        b"<?xml version=\"1.0\"?><Types/>".to_vec(),
        false,
    );
    a.put("Version", encode_text("1.28", Encoding::Utf16Le), true);
    a.put("Report/Layout", encode_text(layout, Encoding::Utf16Le), false);
    a.put("Settings", encode_text("{}", Encoding::Utf16LeBom), true);
    a.put("Report/StaticResources/x.png", vec![0x89, b'P', b'N', b'G'], true);
    let mut b = Package::default();
    b.put(
        "definition/report.json",
        encode_text("{\"a\":1}", Encoding::Utf8Bom),
        true,
    );
    b.put("definition/version.json", encode_text("{}", Encoding::Utf8), true);
    let mut c = Package::default();
    c.put(
        "DataModel",
        (0..2048u32).map(|i| (i * 7 % 251) as u8).collect(),
        false,
    );
    vec![
        a.to_bytes().unwrap(),
        b.to_bytes().unwrap(),
        c.to_bytes().unwrap(),
        Package::default().to_bytes().unwrap(),
    ]
}

#[test]
fn opc_package() {
    let dict: &[&[u8]] = &[
        b"PK\x03\x04",
        b"PK\x01\x02",
        b"PK\x05\x06",
        b"\xff\xfe",
        b"\xef\xbb\xbf",
    ];
    smoke::run("opc_package", &package_seeds(), dict, 30000, |data| {
        if let Ok(pkg) = Package::read_bytes(data) {
            for part in &pkg.parts {
                let _ = decode_text(&part.name, &part.data);
            }
            // A package that was read must write back.
            let _ = pkg.to_bytes();
        }
    });
}

#[test]
fn opc_text() {
    let seeds = vec![
        encode_text("{\"x\": \"é\"}", Encoding::Utf8),
        encode_text("{\"x\": \"é\"}", Encoding::Utf8Bom),
        encode_text("1.28", Encoding::Utf16Le),
        encode_text("{\"sections\":[]}", Encoding::Utf16LeBom),
        vec![0xFF, 0xFE, 0x3D, 0xD8, 0x00, 0xDE],
    ];
    let dict: &[&[u8]] = &[b"\xff\xfe", b"\xef\xbb\xbf", b"\x00", b"\x00\xd8", b"\x00\xdc"];
    smoke::run("opc_text", &seeds, dict, 50000, |data| {
        if let Ok((text, enc)) = decode_text("part", data) {
            let again = encode_text(&text, enc);
            assert_eq!(decode_text("part", &again).ok().map(|t| t.0), Some(text));
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
