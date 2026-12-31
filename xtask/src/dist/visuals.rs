//! BIcraft's visuals as downloads of their own (G289, docs/visuals.md): one `.pbiviz` per visual
//! under a name without a version, so a link to the latest release keeps working, and a zip of
//! them all with the licences. The bytes are those of the packages in the archives.
//!
//! Role: pack visual (cli)

use std::path::Path;

use super::archive::{self, Entry};

/// The top folder of the zip of every visual, and the zip's name without its extension.
const ALL: &str = "BIcraft-visuals";

/// The download of the visual named `name` (`bicraftVenn`: `BIcraft-Venn.pbiviz`).
pub(super) fn file_name(name: &str) -> Result<String, String> {
    match name.strip_prefix("bicraft") {
        Some(rest) if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()) => {
            Ok(format!("BIcraft-{rest}.pbiviz"))
        }
        _ => Err(format!("dist: `{name}` gives no download name (bicraft<Name>)")),
    }
}

/// Whether `file` is one of these downloads, for `SHA256SUMS`.
pub(super) fn is_download(file: &str) -> bool {
    file == format!("{ALL}.zip") || (file.starts_with("BIcraft-") && file.ends_with(".pbiviz"))
}

/// The downloads of `packages` (each visual's name and `.pbiviz` bytes): a file each, then the zip
/// of them all with `licences` (file name and text).
pub(super) fn downloads(
    packages: Vec<(String, Vec<u8>)>,
    licences: Vec<(String, Vec<u8>)>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::with_capacity(packages.len().saturating_add(1));
    for (name, data) in packages {
        files.push((file_name(&name)?, data));
    }
    let entries: Vec<Entry> = files
        .iter()
        .chain(&licences)
        .map(|(path, data)| Entry {
            path: path.clone(),
            data: data.clone(),
            exec: false,
        })
        .collect();
    files.push((format!("{ALL}.zip"), archive::zip(ALL, &entries)?));
    Ok(files)
}

/// Writes the downloads next to the archives in `out`.
pub(super) fn write(out: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    for (name, data) in files {
        let path = out.join(name);
        std::fs::write(&path, data).map_err(|e| format!("dist: {}: {e}", path.display()))?;
    }
    eprintln!("dist: wrote {} files of the visuals' own downloads", files.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::io::Read;

    /// The page readers download the visuals from.
    const PAGE: &str = "docs/visuals.md";
    /// Where the page's links lead.
    const LATEST: &str = "https://github.com/digorpeptra/BIcraft/releases/latest/download";

    struct Exported {
        name: String,
        display: String,
        version: String,
        data: Vec<u8>,
        /// Its `.pbiviz.json`.
        body: Value,
    }

    /// Every visual BIcraft embeds, as `visual export --all` writes it.
    fn exported(test: &str) -> Vec<Exported> {
        let dir = crate::tempdir::TempDir::new(&format!("xtask-visuals-{test}"));
        let answer = bicraft_engine::Session::new()
            .execute(
                "visual.export_bicraft_visual",
                &json!({"name": "all", "out": dir.to_string_lossy()}),
            )
            .unwrap();
        let text = |v: &Value, k: &str| v[k].as_str().unwrap().to_owned();
        answer["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let data = std::fs::read(text(f, "path")).unwrap();
                let mut z = zip::ZipArchive::new(std::io::Cursor::new(&data)).unwrap();
                let mut body = String::new();
                z.by_name(&format!("resources/{}.pbiviz.json", text(f, "guid")))
                    .unwrap()
                    .read_to_string(&mut body)
                    .unwrap();
                Exported {
                    name: text(f, "name"),
                    display: text(f, "display_name"),
                    version: text(f, "version"),
                    data,
                    body: serde_json::from_str(&body).unwrap(),
                }
            })
            .collect()
    }

    #[test]
    fn every_visual_is_a_download_and_in_the_zip() {
        let all = exported("downloads");
        let packages = all.iter().map(|v| (v.name.clone(), v.data.clone())).collect();
        let files = downloads(packages, vec![("LICENSE-MIT".into(), b"text".to_vec())]).unwrap();
        assert_eq!(files.len(), all.len() + 1);
        let (zip_name, zip_bytes) = files.last().unwrap();
        assert!(is_download(zip_name));
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes)).unwrap();
        assert!(z.by_name("BIcraft-visuals/LICENSE-MIT").is_ok());
        for (v, (file, data)) in all.iter().zip(&files) {
            assert!(is_download(file) && !file.contains(&v.version), "{file}");
            assert!(*data == v.data, "{file}: the bytes of the embedded package");
            let mut zipped = Vec::new();
            z.by_name(&format!("BIcraft-visuals/{file}"))
                .unwrap()
                .read_to_end(&mut zipped)
                .unwrap();
            assert!(zipped == v.data, "{file} in the zip");
        }
        assert!(file_name("venn").is_err() && file_name("bicraft../x").is_err());
    }

    /// A visual added to BIcraft needs its section, picture and link on the page.
    #[test]
    fn the_page_shows_every_visual() {
        let root = crate::root();
        let page = std::fs::read_to_string(root.join(PAGE)).unwrap();
        let sections: Vec<(&str, &str)> = page
            .split("\n## ")
            .skip(1)
            .filter_map(|s| s.split_once('\n'))
            .collect();
        let mut size = None;
        let mut missing = Vec::new();
        for v in exported("page") {
            let Some((_, text)) = sections.iter().find(|(title, _)| *title == v.display) else {
                missing.push(format!("{}: no section", v.display));
                continue;
            };
            let file = file_name(&v.name).unwrap();
            if !text.contains(&format!("({LATEST}/{file})")) {
                missing.push(format!("{}: no link to {file}", v.display));
            }
            let image = format!("images/visuals/{}.png", file.trim_end_matches(".pbiviz"));
            if !text.contains(&format!("({image})")) {
                missing.push(format!("{}: does not show {image}", v.display));
            }
            match std::fs::read(root.join("docs").join(&image)) {
                Ok(png) => {
                    let p = tiny_skia::Pixmap::decode_png(&png).unwrap();
                    let this = (p.width(), p.height());
                    if *size.get_or_insert(this) != this {
                        missing.push(format!("{image}: {this:?}, the others {size:?}"));
                    }
                }
                Err(e) => missing.push(format!("{image}: {e}")),
            }
            for role in v.body["capabilities"]["dataRoles"].as_array().unwrap() {
                let field = role["displayName"].as_str().unwrap();
                if !text.contains(&format!("| {field} |")) {
                    missing.push(format!("{}: field {field} not listed", v.display));
                }
            }
        }
        assert!(missing.is_empty(), "{PAGE}:\n{}", missing.join("\n"));
        assert!(page.contains(&format!("({LATEST}/{ALL}.zip)")));
    }

    /// The page says the visuals make no network call: no privilege asked for, and nothing in
    /// their scripts that could make one. One visual opens a link its reader clicks, through Power
    /// BI, which asks first: the page says that too.
    #[test]
    fn no_visual_can_reach_the_network() {
        for v in exported("network") {
            assert_eq!(v.body["capabilities"]["privileges"], json!([]), "{}", v.display);
            let js = v.body["content"]["js"].as_str().unwrap();
            for call in [
                "fetch(",
                "XMLHttpRequest",
                "WebSocket",
                "EventSource",
                "sendBeacon",
                "importScripts",
            ] {
                assert!(!js.contains(call), "{}: {call}", v.display);
            }
            // (the look whether the host has it, and the call in the handler of a click)
            let links = if v.display == "BIcraft Line / Area+" { 2 } else { 0 };
            assert_eq!(js.matches("launchUrl").count(), links, "{}: launchUrl", v.display);
        }
    }
}
