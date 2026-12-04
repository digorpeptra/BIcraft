//! Packs the built-in report templates (`assets/templates/<id>/`, docs/templates.md) into two
//! catalogues in `OUT_DIR`: `index.bin` (each template's `meta.json` and `thumb.png`, what a
//! gallery shows) and `data.bin` (its command batches and images, what `template.new` replays).
//! Each file is deflated on its own, so reading one inflates only that one; the format is
//! described on `entries()` in `src/lib.rs`.
//!
//! Role: compress report

use std::io::Write;
use std::path::Path;

fn main() -> Result<(), String> {
    let dir = Path::new("../../assets/templates");
    println!("cargo:rerun-if-changed=../../assets/templates");
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let mut index = Pack::default();
    let mut data = Pack::default();
    for id in &ids {
        let tdir = dir.join(id);
        println!("cargo:rerun-if-changed={}", tdir.display());
        let mut names: Vec<String> = std::fs::read_dir(&tdir)
            .map_err(|e| format!("{}: {e}", tdir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let bytes = std::fs::read(tdir.join(&name)).map_err(|e| format!("{id}/{name}: {e}"))?;
            match name.as_str() {
                "meta.json" | "thumb.png" => index.add(&format!("{id}/{name}"), &bytes)?,
                // SOURCE.txt and other notes stay out of the binary
                n if n.ends_with(".json") || n.ends_with(".svg") || n.ends_with(".png") => {
                    data.add(&format!("{id}/{name}"), &bytes)?;
                }
                _ => {}
            }
        }
    }
    let out = std::env::var("OUT_DIR").map_err(|e| e.to_string())?;
    std::fs::write(Path::new(&out).join("index.bin"), index.finish()).map_err(|e| e.to_string())?;
    std::fs::write(Path::new(&out).join("data.bin"), data.finish()).map_err(|e| e.to_string())?;
    Ok(())
}

/// Lines `path \t deflated length \t inflated length`, an empty line, then the deflated files in
/// index order.
#[derive(Default)]
struct Pack {
    index: String,
    bytes: Vec<u8>,
}

impl Pack {
    fn add(&mut self, path: &str, raw: &[u8]) -> Result<(), String> {
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(raw).map_err(|e| e.to_string())?;
        let packed = z.finish().map_err(|e| e.to_string())?;
        self.index
            .push_str(&format!("{path}\t{}\t{}\n", packed.len(), raw.len()));
        self.bytes.extend_from_slice(&packed);
        Ok(())
    }

    fn finish(self) -> Vec<u8> {
        let mut out = self.index.into_bytes();
        out.push(b'\n');
        out.extend_from_slice(&self.bytes);
        out
    }
}
