//! Fuzz smoke test: the three-way JSON merge (`bicraft_diff::merge::merge_json`, `file.merge` of
//! `model.bim` and PBIR files) on three mutated versions must give `Err` or a merge, never a panic,
//! a hang or an unbounded allocation; a merge of three valid JSON versions must be valid JSON,
//! and so must what is left when one part of every marked conflict is kept.

use std::path::Path;

use bicraft_diff::merge::{MARKER_OURS, MARKER_SPLIT, MARKER_THEIRS};

/// `marked` with ours' part, or theirs', of every conflict.
fn one_part(marked: &str, theirs: bool) -> String {
    let (mut out, mut part) = (String::new(), None);
    for l in marked.lines() {
        match l {
            MARKER_OURS => part = Some(false),
            MARKER_SPLIT => part = Some(true),
            MARKER_THEIRS => part = None,
            _ if part.is_none_or(|p| p == theirs) => {
                out.push_str(l);
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

#[test]
fn json_merge() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let files = [
        "tmsl/tests/fixtures/sales.bim",
        "pbir/tests/fixtures/sales.Report/definition/pages/a1b2c3d4e5f6a7b8c9d0/page.json",
        "pbir/tests/fixtures/sales.Report/definition/pages/a1b2c3d4e5f6a7b8c9d0/visuals/c0ffee00000000000001/visual.json",
        "pbir/tests/fixtures/sales.Report/definition/bookmarks/bookmarks.json",
    ];
    let mut seeds = Vec::new();
    for f in files {
        let data = std::fs::read(root.join(f)).unwrap();
        let text = String::from_utf8_lossy(&data).into_owned();
        // ours renames the first name it finds, theirs changes the first number
        let ours = text.replacen("\"name\": \"", "\"name\": \"x", 1);
        let theirs = text.replacen(": 1", ": 2", 1);
        seeds.push(smoke::frame(&[&data, ours.as_bytes(), theirs.as_bytes()]));
        // both change the name
        let theirs = text.replacen("\"name\": \"", "\"name\": \"y", 1);
        seeds.push(smoke::frame(&[&data, ours.as_bytes(), theirs.as_bytes()]));
    }
    let dict: &[&[u8]] = &[
        b"\"name\": ",
        b"\"lineageTag\": ",
        b"\"pageOrder\": ",
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b"\r\n",
        b"  ",
        b"null",
    ];
    smoke::run("json_merge", &seeds, dict, 3000, |data| {
        let parts = smoke::frames(data, 3);
        let text: Vec<String> = (0..3)
            .map(|i| String::from_utf8_lossy(parts.get(i).copied().unwrap_or_default()).into_owned())
            .collect();
        let [b, o, t] = text.as_slice() else {
            return;
        };
        let valid = text
            .iter()
            .all(|t| serde_json::from_str::<serde_json::Value>(t).is_ok());
        let Ok(m) = bicraft_diff::merge::merge_json(b, o, t) else {
            return;
        };
        if !valid {
            return;
        }
        let read = |what: &str, text: &str| -> serde_json::Value {
            serde_json::from_str(text.trim_start_matches('\u{feff}'))
                .unwrap_or_else(|e| panic!("{what} must be JSON: {e}"))
        };
        let (ours, theirs) = (read("a merge", &m.text), read("theirs' way", m.theirs()));
        if !m.conflicts.is_empty() {
            assert_eq!(read("ours' part", &one_part(m.marked(), false)), ours);
            assert_eq!(read("theirs' part", &one_part(m.marked(), true)), theirs);
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
