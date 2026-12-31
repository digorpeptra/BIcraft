//! Fuzz smoke test (M7.3): mutated TMDL documents must give `Err` or a model, never a panic, a hang
//! or an unbounded allocation; a model that reads must write and read back. Mirrors the
//! `tmdl_read` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use std::path::Path;

fn to_text(docs: Vec<(String, Vec<u8>)>) -> Vec<(String, String)> {
    docs.into_iter()
        .map(|(name, data)| (name, String::from_utf8_lossy(&data).into_owned()))
        .collect()
}

#[test]
fn tmdl_read() {
    let mut seeds = Vec::new();
    for name in ["contoso", "edge", "order"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        let docs = smoke::read_tree(&dir);
        seeds.push(smoke::pack_docs(&docs));
        // Each table file alone, too: shorter inputs mutate deeper.
        for doc in docs.iter().filter(|d| d.0.starts_with("tables/")) {
            seeds.push(smoke::pack_docs(std::slice::from_ref(doc)));
        }
    }
    let dict: &[&[u8]] = &[
        b"\t",
        b"\r\n",
        b"\n\t\t",
        b" = ",
        b": ",
        b"```",
        b"'",
        b"table ",
        b"column ",
        b"measure ",
        b"partition ",
        b"relationship ",
        b"ref ",
        b"annotation ",
        b"///",
        b"expression",
        b"fromColumn: ",
        b"\t\t\t\t\t\t\t\t",
    ];
    smoke::run("tmdl_read", &seeds, dict, 10000, |data| {
        let docs = to_text(smoke::docs(data));
        for (file, text) in &docs {
            let _ = bicraft_tmdl::parse(file, text);
        }
        if let Ok(model) = bicraft_tmdl::read_documents(&docs) {
            let written = bicraft_tmdl::write_documents(&model);
            if let Err(e) = bicraft_tmdl::read_documents(&written) {
                panic!("written model must read back: {e}");
            }
        }
    });
}

/// The three-way merge (`bicraft_tmdl::merge`, `file.merge`) on three mutated versions of one
/// document: `Err` or a merge, never a panic; a merge of three readable versions must parse, ours'
/// way and theirs' when conflicts are left.
#[test]
fn tmdl_merge() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contoso/tables");
    let mut seeds = Vec::new();
    for (_, data) in smoke::read_tree(&dir) {
        let text = String::from_utf8_lossy(&data).into_owned();
        // ours edits an expression, theirs drops the format strings
        let ours = text.replacen(" = ", " = 1 + ", 1);
        let theirs: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("formatString"))
            .map(|l| format!("{l}\n"))
            .collect();
        seeds.push(smoke::frame(&[&data, ours.as_bytes(), theirs.as_bytes()]));
    }
    let dict: &[&[u8]] = &[
        b"\t",
        b"\r\n",
        b"\n\t\t",
        b" = ",
        b": ",
        b"```",
        b"'",
        b"measure ",
        b"column ",
        b"lineageTag: ",
        b"///",
        b"ref ",
    ];
    smoke::run("tmdl_merge", &seeds, dict, 3000, |data| {
        let parts = smoke::frames(data, 3);
        let text: Vec<String> = (0..3)
            .map(|i| String::from_utf8_lossy(parts.get(i).copied().unwrap_or_default()).into_owned())
            .collect();
        let [b, o, t] = text.as_slice() else {
            return;
        };
        let readable = text.iter().all(|t| bicraft_tmdl::parse("x.tmdl", t).is_ok());
        if let Ok(m) = bicraft_tmdl::merge("x.tmdl", b, o, t)
            && readable
        {
            for text in [m.ours(), m.theirs()] {
                if let Err(e) = bicraft_tmdl::parse("x.tmdl", text) {
                    panic!("a merge must parse: {e}");
                }
            }
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
