//! Compiles the interface's catalogue files (`lang/<tag>.json`, docs/translating.md) into the
//! crate: the header of each and, in a file of its own (`lang-<tag>.txt`), its translated phrases,
//! without the empty ones and the
//! translators' notes. A new file in the folder is a new language, with no code to change.
//!
//! Role: convert language

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("lang");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    for e in std::fs::read_dir(&dir)? {
        let p = e?.path();
        let json = p.extension().is_some_and(|x| x == "json");
        // the template is no language; English and French are in the code
        if json && !p.file_stem().is_some_and(|s| s == "template" || s == "fr") {
            println!("cargo::rerun-if-changed={}", p.display());
            files.push(p);
        }
    }
    files.sort();
    let to = std::env::var("OUT_DIR")?;
    let to = Path::new(&to);
    let mut out = String::from("static FILES: &[File] = &[\n");
    for p in files {
        let bad = |what: &str| format!("{}: {what}; run `cargo xtask lang --check`", p.display());
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(&p)?).map_err(|e| bad(&e.to_string()))?;
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let mut phrases = String::new();
        for e in v
            .get("phrases")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("no `phrases` list"))?
        {
            let to: Vec<(String, String)> = match e.get("to") {
                Some(Value::String(t)) if !t.is_empty() => vec![(String::new(), t.clone())],
                Some(Value::Object(m)) => m
                    .iter()
                    .filter_map(|(k, t)| Some((k.clone(), t.as_str()?.to_string())))
                    .filter(|(_, t)| !t.is_empty())
                    .collect(),
                _ => continue,
            };
            // English, the French that tells two meanings apart, then form and text pairs
            for (form, text) in to {
                write!(
                    phrases,
                    "{}\u{1f}{}\u{1f}{form}\u{1f}{text}\u{1e}",
                    s(e, "en"),
                    s(e, "context")
                )?;
            }
        }
        // a file of its own: the browser app loads the language chosen (docs/webui.md)
        let part = format!("lang-{}.txt", s(&v, "language"));
        std::fs::write(to.join(&part), &phrases)?;
        writeln!(
            out,
            "    File {{ tag: {:?}, name: {:?}, reviewed: {}, translated: {}, part: {part:?}, \
             phrases: || bicraft_parts::embedded!({part:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), {:?}))) }},",
            s(&v, "language"),
            s(&v, "name"),
            s(&v, "state") == "reviewed",
            !phrases.is_empty(),
            format!("/{part}"),
        )?;
    }
    out.push_str("];\n");
    std::fs::write(to.join("languages.rs"), out)?;
    Ok(())
}
