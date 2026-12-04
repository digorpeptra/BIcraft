//! Packs the vendored Lucide icons (`vendor/icons/*.svg` and their `*.json` metadata) into one
//! deflated catalogue in `OUT_DIR/lucide.bin`, which `src/lib.rs` embeds and inflates on first
//! use. The SVG bytes go in unchanged; the format is described on `catalogue()` in `src/lib.rs`.
//!
//! Role: compress png

use std::io::Write;
use std::path::Path;

fn main() -> Result<(), String> {
    let dir = Path::new("vendor/icons");
    println!("cargo:rerun-if-changed=vendor/icons");
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".svg").map(str::to_string)
        })
        .collect();
    names.sort();
    let mut index = String::new();
    let mut svgs = Vec::new();
    for name in &names {
        let svg = std::fs::read(dir.join(format!("{name}.svg"))).map_err(|e| format!("{name}.svg: {e}"))?;
        let meta = std::fs::read_to_string(dir.join(format!("{name}.json")))
            .map_err(|e| format!("{name}.json: {e}"))?;
        let meta: serde_json::Value = serde_json::from_str(&meta).map_err(|e| format!("{name}.json: {e}"))?;
        let words = |key: &str| -> String {
            let list = meta
                .get(key)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            list.iter()
                .filter_map(|v| v.as_str().or_else(|| v.get("name").and_then(|n| n.as_str())))
                // `$group:…` and `$extends:…` are Lucide's own build markers, not words
                .filter(|s| !s.starts_with('$') && !s.trim().is_empty())
                .map(|s| s.replace([',', '\t', '\n', '\r'], " ").trim().to_lowercase())
                .collect::<Vec<_>>()
                .join(",")
        };
        let deprecated = meta.get("deprecated").and_then(|v| v.as_bool()).unwrap_or(false);
        index.push_str(&format!(
            "{name}\t{}\t{}\t{}\t{}\t{}\n",
            words("categories"),
            words("tags"),
            words("aliases"),
            u8::from(deprecated),
            svg.len()
        ));
        svgs.extend_from_slice(&svg);
    }
    index.push('\n');
    let mut raw = index.into_bytes();
    raw.extend_from_slice(&svgs);
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&raw).map_err(|e| e.to_string())?;
    let packed = z.finish().map_err(|e| e.to_string())?;
    let out = std::env::var("OUT_DIR").map_err(|e| e.to_string())?;
    std::fs::write(Path::new(&out).join("lucide.bin"), &packed).map_err(|e| e.to_string())?;
    Ok(())
}
