//! Compiles the interface's catalogue files (`lang/<tag>.json`, docs/dev/translating.md) into the
//! crate: the header of each and, in a file of its own (`lang-<tag>.txt`), its translated phrases,
//! without the empty ones and the
//! translators' notes. A new file in the folder is a new language, with no code to change.
//!
//! Draws the logo's styles (`assets/logo/`) as the pictures `src/logo.rs` holds.
//!
//! Role: convert language

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

/// Each style's drawings, as `logo-<style>-icon.png` and `logo-<style>-small.png`: the main logo's,
/// then those of `styles/`. A style without a plainer drawing for small sizes is drawn whole.
fn logos(to: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let from = Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("../../assets/logo");
    println!("cargo::rerun-if-changed={}", from.display());
    // the browser app, downloaded, shows none larger than 48 points
    let web = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32");
    let icon_px = if web { 128 } else { 256 };
    let mut styles = vec![(
        "modern".to_string(),
        from.join("bicraft-icon.svg"),
        from.join("bicraft-icon-small.svg"),
    )];
    for e in std::fs::read_dir(from.join("styles"))? {
        let p = e?.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if let Some(style) = name.strip_suffix("-icon.svg") {
            let small = p.with_file_name(format!("{style}-small.svg"));
            styles.push((style.to_string(), p.clone(), small));
        }
    }
    for (style, icon, small) in styles {
        let small = if small.is_file() { &small } else { &icon };
        for (svg, kind, px) in [(&icon, "icon", icon_px), (small, "small", 48)] {
            let tree = resvg::usvg::Tree::from_data(&std::fs::read(svg)?, &resvg::usvg::Options::default())
                .map_err(|e| format!("{}: {e}", svg.display()))?;
            let mut pm = tiny_skia::Pixmap::new(px, px).ok_or("no picture")?;
            let size = tree.size();
            let fit = tiny_skia::Transform::from_scale(px as f32 / size.width(), px as f32 / size.height());
            resvg::render(&tree, fit, &mut pm.as_mut());
            std::fs::write(to.join(format!("logo-{style}-{kind}.png")), pm.encode_png()?)?;
        }
    }
    Ok(())
}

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
    logos(to)?;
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
        // a file of its own: the browser app loads the language chosen (docs/dev/browser-app.md, "Parts loaded when
        // asked for")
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
