//! `cargo xtask sbom [--out FILE]`: a CycloneDX 1.5 JSON software bill of materials of the shipped
//! binaries, `bicraft` (package `bicraft-desktop`) and `bicraft-cli`.
//!
//! Role: create json (cli)
//!
//! The components are the crates of both binaries' dependency graphs for the release targets
//! (release.yml's build matrix, `dist::release_triples`), from one `cargo metadata --locked` run
//! with one `--filter-platform` per target: normal and build edges, no dev edges, the same walk
//! as the archives' `THIRD_PARTY_CRATES.md` (`dist::notices`). Each crates.io crate has its name,
//! version, purl (`pkg:cargo/NAME@VERSION`), licence expression from its manifest and the SHA-256
//! checksum `Cargo.lock` records; the workspace crates are components of their own (applications
//! for the two binaries, libraries for the rest) with no purl and no hash, as they are built from
//! this tree. The AppImage runtime the Linux AppImage starts with (`dist::appimage`) is one more
//! component, with its release, file hash and download address, and so is each library it carries
//! (`dist::libs`), with its Ubuntu package's. The output is the same bytes on
//! every run and every host: components and edges are sorted, there is no serial number, and the
//! timestamp is written only when `SOURCE_DATE_EPOCH` is set. Without `--out` the document goes
//! to stdout. See docs/dev/checks.md, "Assets and dependencies".

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};

use crate::dist::notices;

const USAGE: &str = "usage: cargo xtask sbom [--out FILE]";

/// The packages of the shipped binaries.
const BINARIES: [&str; 2] = ["bicraft-cli", "bicraft-desktop"];

/// The source string of crates.io in `cargo metadata` and `Cargo.lock` (git index and sparse).
const CRATES_IO: [&str; 2] = [
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
];

pub fn cmd(args: &[String]) -> Result<(), String> {
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(it.next().ok_or(USAGE)?.clone()),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("sbom: unknown argument `{other}`\n{USAGE}")),
        }
    }
    let epoch = source_date_epoch()?;
    let targets = crate::dist::release_triples();
    let meta = metadata(&targets)?;
    let lock_path = crate::root().join("Cargo.lock");
    let lock =
        std::fs::read_to_string(&lock_path).map_err(|e| format!("sbom: {}: {e}", lock_path.display()))?;
    let doc = build(&meta, &lock, &targets, epoch)?;
    match out {
        Some(path) => std::fs::write(&path, doc).map_err(|e| format!("sbom: {path}: {e}"))?,
        None => print!("{doc}"),
    }
    Ok(())
}

/// `SOURCE_DATE_EPOCH` (seconds since 1970, reproducible builds' convention), when set.
fn source_date_epoch() -> Result<Option<i64>, String> {
    match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(s) if !s.trim().is_empty() => s
            .trim()
            .parse::<u32>()
            .map(|n| Some(i64::from(n)))
            .map_err(|_| format!("sbom: SOURCE_DATE_EPOCH `{s}` is not a number of seconds")),
        _ => Ok(None),
    }
}

/// `cargo metadata --locked` with the resolve graph limited to `targets`.
fn metadata(targets: &[&str]) -> Result<Value, String> {
    let mut c = crate::cargo();
    c.args(["metadata", "--format-version", "1", "--locked"]);
    for t in targets {
        c.args(["--filter-platform", t]);
    }
    let out = c.output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

/// The SBOM of `meta` (a full `cargo metadata` document) with the checksums of `lock`
/// (`Cargo.lock`'s text), pretty JSON ending in a newline.
pub fn build(meta: &Value, lock: &str, targets: &[&str], epoch: Option<i64>) -> Result<String, String> {
    let by_id: HashMap<&str, &Value> = notices::packages(meta)?
        .iter()
        .filter_map(|p| Some((p.get("id")?.as_str()?, p)))
        .collect();
    let nodes = notices::nodes(meta)?;
    let mut ids = BTreeSet::new();
    for b in BINARIES {
        ids.extend(notices::reachable(meta, b)?);
    }
    let checksums = lock_checksums(lock);

    // bom-ref of every package, then the components and their edges
    let mut refs = HashMap::new();
    let mut components = Vec::new();
    let mut version = String::new();
    let mut product_licenses = None;
    for &id in &ids {
        let p = by_id
            .get(id)
            .ok_or_else(|| format!("cargo metadata: no package {id}"))?;
        let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
        let (name, ver) = (s("name"), s("version"));
        // (type, bom-ref, purl and hash) by where the package comes from
        let (kind, bom_ref, registry) = match p.get("source").and_then(Value::as_str) {
            None => {
                if name == "bicraft-cli" {
                    version = ver.to_owned();
                    product_licenses = licenses(p);
                }
                let kind = if BINARIES.contains(&name) {
                    "application"
                } else {
                    "library"
                };
                (kind, format!("workspace:{name}@{ver}"), None)
            }
            Some(src) if CRATES_IO.contains(&src) => {
                let sum = checksums
                    .get(&(name, ver, src))
                    .ok_or_else(|| format!("sbom: Cargo.lock has no checksum for {name} {ver}"))?;
                let purl = format!("pkg:cargo/{name}@{ver}");
                ("library", purl.clone(), Some((purl, *sum)))
            }
            Some(src) => {
                return Err(format!(
                    "sbom: {name} {ver} comes from {src}, not crates.io (deny.toml allows crates.io only)"
                ));
            }
        };
        let mut c = serde_json::Map::new();
        c.insert("type".into(), kind.into());
        c.insert("bom-ref".into(), bom_ref.clone().into());
        c.insert("name".into(), name.into());
        c.insert("version".into(), ver.into());
        if let Some((purl, _)) = &registry {
            c.insert("purl".into(), purl.clone().into());
        }
        if let Some(l) = licenses(p) {
            c.insert("licenses".into(), l);
        }
        if let Some((_, sum)) = registry {
            c.insert("hashes".into(), json!([{"alg": "SHA-256", "content": sum}]));
        }
        refs.insert(id, bom_ref);
        components.push(((name.to_owned(), ver.to_owned()), Value::Object(c)));
    }
    components.sort_by(|a, b| a.0.cmp(&b.0));
    let (runtime_ref, runtime) = appimage_runtime();
    components.push(((String::new(), String::new()), runtime));
    let libraries = appimage_libraries();

    let product = format!("bicraft@{version}");
    let mut product_deps: Vec<String> = BINARIES
        .iter()
        .map(|b| format!("workspace:{b}@{version}"))
        .collect();
    product_deps.push(runtime_ref);
    for (bom_ref, c) in libraries {
        components.push(((String::new(), String::new()), c));
        product_deps.push(bom_ref);
    }
    let mut dependencies = vec![json!({
        "ref": product,
        "dependsOn": product_deps,
    })];
    let mut edges: Vec<(&String, BTreeSet<&String>)> = ids
        .iter()
        .filter_map(|id| {
            let from = refs.get(id)?;
            let to = nodes
                .get(id)
                .into_iter()
                .flat_map(|n| notices::shipped_deps(n))
                .filter_map(|d| refs.get(d))
                .collect();
            Some((from, to))
        })
        .collect();
    edges.sort();
    dependencies.extend(
        edges
            .into_iter()
            .map(|(from, to)| json!({"ref": from, "dependsOn": to})),
    );

    let mut product_c = json!({
        "type": "application",
        "bom-ref": product,
        "name": "bicraft",
        "version": version,
    });
    if let (Some(l), Some(o)) = (product_licenses, product_c.as_object_mut()) {
        o.insert("licenses".into(), l);
    }
    let mut metadata = json!({
        "component": product_c,
        "properties": [{"name": "bicraft:targets", "value": targets.join(" ")}],
    });
    if let (Some(secs), Some(o)) = (epoch, metadata.as_object_mut()) {
        o.insert("timestamp".into(), rfc3339(secs).into());
    }
    let doc = json!({
        "$schema": "http://cyclonedx.org/schema/bom-1.5.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": metadata,
        "components": components.into_iter().map(|(_, c)| c).collect::<Vec<_>>(),
        "dependencies": dependencies,
    });
    let mut text = serde_json::to_string_pretty(&doc).map_err(|e| format!("sbom: JSON: {e}"))?;
    text.push('\n');
    Ok(text)
}

/// The AppImage runtime the Linux AppImage starts with (dist/appimage.rs): shipped, not a crate,
/// so a component of its own with its release, file hash and download address; its bom-ref.
fn appimage_runtime() -> (String, Value) {
    use crate::dist::appimage::{RUNTIME_SHA256, RUNTIME_URL, RUNTIME_VERSION};
    let bom_ref = format!("appimage-type2-runtime@{RUNTIME_VERSION}");
    let c = json!({
        "type": "application",
        "bom-ref": bom_ref,
        "name": "appimage-type2-runtime",
        "version": RUNTIME_VERSION,
        "licenses": [{"expression": "MIT"}],
        "hashes": [{"alg": "SHA-256", "content": RUNTIME_SHA256}],
        "externalReferences": [{"type": "distribution", "url": RUNTIME_URL}],
        "properties": [{
            "name": "bicraft:statically-linked",
            "value": "musl libc, libfuse, squashfuse, libzstd, zlib (licenses/appimage-runtime/LICENSE)",
        }],
    });
    (bom_ref, c)
}

/// The libraries the Linux AppImage carries (dist/libs.rs), each with its bom-ref: the Ubuntu
/// package it comes from, that file's hash and its addresses.
fn appimage_libraries() -> Vec<(String, Value)> {
    crate::dist::libs::LIBRARIES
        .iter()
        .map(|l| {
            let purl = format!(
                "pkg:deb/ubuntu/{}@{}?arch=amd64&distro=jammy",
                l.package,
                l.version.replace(':', "%3A")
            );
            let c = json!({
                "type": "library",
                "bom-ref": purl,
                "name": l.package,
                "version": l.version,
                "purl": purl,
                "licenses": [{"license": {
                    "name": format!("MIT/X11 style (licenses/appimage-libraries/{})", l.license),
                }}],
                "hashes": [{"alg": "SHA-256", "content": l.sha256}],
                "externalReferences": l.urls()
                    .map(|url| json!({"type": "distribution", "url": url})),
            });
            (purl, c)
        })
        .collect()
}

/// A package's licences: its manifest's SPDX expression (the old `/` separator read as `OR`),
/// else the licence file it names.
fn licenses(p: &Value) -> Option<Value> {
    let s = |k: &str| p.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    if let Some(l) = s("license") {
        return Some(json!([{"expression": l.replace('/', " OR ")}]));
    }
    s("license_file").map(|f| json!([{"license": {"name": format!("see {f}")}}]))
}

/// The checksums of `Cargo.lock`, by (name, version, source).
fn lock_checksums(lock: &str) -> HashMap<(&str, &str, &str), &str> {
    let mut out = HashMap::new();
    let mut cur: [Option<&str>; 4] = [None; 4];
    for line in lock.lines().chain(["[[package]]"]) {
        let line = line.trim();
        if line.starts_with('[') {
            if let [Some(n), Some(v), Some(s), Some(c)] = cur {
                out.insert((n, v, s), c);
            }
            cur = [None; 4];
            continue;
        }
        let Some((k, v)) = line.split_once(" = ") else {
            continue;
        };
        let v = v.trim_matches('"');
        let slot = match k {
            "name" => 0,
            "version" => 1,
            "source" => 2,
            "checksum" => 3,
            _ => continue,
        };
        if let Some(c) = cur.get_mut(slot) {
            *c = Some(v);
        }
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SSZ` of Unix seconds.
fn rfc3339(secs: i64) -> String {
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        t / 3600,
        t % 3600 / 60,
        t % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn pkg(name: &str, source: Option<&str>, license: &str) -> Value {
        json!({
            "name": name, "version": "1.0.0", "id": format!("{name}-id"),
            "source": source, "license": license, "license_file": null,
        })
    }

    fn node(name: &str, deps: &[(&str, &str)]) -> Value {
        let deps: Vec<Value> = deps
            .iter()
            .map(|(d, kind)| {
                let kind = if *kind == "normal" {
                    Value::Null
                } else {
                    (*kind).into()
                };
                json!({"pkg": format!("{d}-id"), "dep_kinds": [{"kind": kind}]})
            })
            .collect();
        json!({"id": format!("{name}-id"), "deps": deps})
    }

    /// Both binaries over one library; `serde_json` shipped, `kittest` a dev dependency only,
    /// `cc` a build dependency.
    fn fixture() -> (Value, String) {
        let meta = json!({
            "packages": [
                pkg("bicraft-cli", None, "MIT OR Apache-2.0"),
                pkg("bicraft-desktop", None, "MIT OR Apache-2.0"),
                pkg("bicraft-model", None, "MIT OR Apache-2.0"),
                pkg("serde_json", Some(IO), "MIT OR Apache-2.0"),
                pkg("zeta", Some(IO), "MIT/Apache-2.0"),
                pkg("cc", Some(IO), "MIT"),
                pkg("kittest", Some(IO), "MIT"),
            ],
            "resolve": {"nodes": [
                node("bicraft-cli", &[("bicraft-model", "normal"), ("kittest", "dev")]),
                node("bicraft-desktop", &[("bicraft-model", "normal"), ("zeta", "normal"), ("cc", "build")]),
                node("bicraft-model", &[("serde_json", "normal")]),
                node("serde_json", &[]),
                node("zeta", &[]),
                node("cc", &[]),
                node("kittest", &[]),
            ]},
        });
        let mut lock = String::from("version = 4\n");
        for (n, sum) in [
            ("cc", "c0"),
            ("kittest", "d0"),
            ("serde_json", "ab12"),
            ("zeta", "ef"),
        ] {
            lock.push_str(&format!(
                "\n[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\nsource = \"{IO}\"\nchecksum = \"{sum}\"\ndependencies = [\n \"x\",\n]\n"
            ));
        }
        (meta, lock)
    }

    fn component<'a>(doc: &'a Value, name: &str) -> Option<&'a Value> {
        doc["components"].as_array()?.iter().find(|c| c["name"] == name)
    }

    #[test]
    fn lists_shipped_crates_with_licence_and_checksum() {
        let (meta, lock) = fixture();
        let doc: Value = serde_json::from_str(&build(&meta, &lock, &["t"], None).unwrap()).unwrap();
        let sj = component(&doc, "serde_json").unwrap();
        assert_eq!(sj["purl"], "pkg:cargo/serde_json@1.0.0");
        assert_eq!(sj["licenses"][0]["expression"], "MIT OR Apache-2.0");
        assert_eq!(sj["hashes"][0]["content"], "ab12");
        assert_eq!(
            component(&doc, "zeta").unwrap()["licenses"][0]["expression"],
            "MIT OR Apache-2.0"
        );
        // build dependencies are part of the graph; the workspace crates are components too
        assert!(component(&doc, "cc").is_some());
        let model = component(&doc, "bicraft-model").unwrap();
        assert_eq!(model["type"], "library");
        assert!(model.get("purl").is_none() && model.get("hashes").is_none());
        assert_eq!(component(&doc, "bicraft-cli").unwrap()["type"], "application");
        // the edge from the library to its dependency
        let deps = doc["dependencies"].as_array().unwrap();
        assert!(deps.iter().any(|d| d["ref"] == "workspace:bicraft-model@1.0.0"
            && d["dependsOn"][0] == "pkg:cargo/serde_json@1.0.0"));
    }

    /// The AppImage's runtime is a component the product depends on, with its file's hash.
    #[test]
    fn lists_the_appimage_runtime() {
        let (meta, lock) = fixture();
        let doc: Value = serde_json::from_str(&build(&meta, &lock, &["t"], None).unwrap()).unwrap();
        let rt = component(&doc, "appimage-type2-runtime").unwrap();
        assert_eq!(rt["hashes"][0]["content"], crate::dist::appimage::RUNTIME_SHA256);
        assert_eq!(
            rt["externalReferences"][0]["url"],
            crate::dist::appimage::RUNTIME_URL
        );
        let product = &doc["dependencies"][0];
        assert_eq!(product["ref"], "bicraft@1.0.0");
        assert!(
            product["dependsOn"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| *d == rt["bom-ref"])
        );
        // and the libraries it carries, each with its package's hash
        for l in &crate::dist::libs::LIBRARIES {
            let c = component(&doc, l.package).unwrap();
            assert_eq!(c["hashes"][0]["content"], l.sha256);
            assert!(
                product["dependsOn"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| *d == c["bom-ref"])
            );
        }
    }

    #[test]
    fn leaves_out_dev_only_dependencies() {
        let (meta, lock) = fixture();
        let text = build(&meta, &lock, &["t"], None).unwrap();
        let doc: Value = serde_json::from_str(&text).unwrap();
        assert!(component(&doc, "serde_json").is_some());
        assert!(component(&doc, "kittest").is_none());
        assert!(!text.contains("kittest"));
    }

    #[test]
    fn same_bytes_twice_and_timestamp_only_from_source_date_epoch() {
        let (meta, lock) = fixture();
        let a = build(&meta, &lock, &["t"], None).unwrap();
        assert_eq!(a, build(&meta, &lock, &["t"], None).unwrap());
        // the same packages listed in another order and under ids that sort the other way (a
        // workspace package's id holds its checkout's path) give the same document

        let mut ids: Vec<String> = meta["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        let mut moved = serde_json::to_string(&meta).unwrap();
        for (i, id) in ids.iter().enumerate() {
            moved = moved.replace(&format!("\"{id}\""), &format!("\"{}{id}\"", 99 - i));
        }
        let mut moved: Value = serde_json::from_str(&moved).unwrap();
        moved["packages"].as_array_mut().unwrap().reverse();
        moved["resolve"]["nodes"].as_array_mut().unwrap().reverse();
        assert_eq!(a, build(&moved, &lock, &["t"], None).unwrap());
        assert!(!a.contains("timestamp"));
        let b = build(&meta, &lock, &["t"], Some(1_700_000_000)).unwrap();
        assert!(b.contains("\"timestamp\": \"2023-11-14T22:13:20Z\""), "{b}");
    }

    #[test]
    fn refuses_other_sources_and_missing_checksums() {
        let (mut meta, lock) = fixture();
        meta["packages"][3]["source"] = "git+https://example.invalid/x".into();
        assert!(build(&meta, &lock, &["t"], None).is_err());
        let (meta, _) = fixture();
        assert!(build(&meta, "version = 4\n", &["t"], None).is_err());
        assert!(build(&json!({}), "", &["t"], None).is_err());
    }

    /// The real workspace: a known crates.io dependency with its licence and its `Cargo.lock`
    /// checksum, and egui_kittest (a dev dependency of the UI and the desktop app) absent.
    #[test]
    fn real_workspace_sbom() {
        let targets = crate::dist::release_triples();
        let meta = match metadata(&targets) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("note: cargo metadata unavailable, skipping: {e}");
                return;
            }
        };
        let lock = std::fs::read_to_string(crate::root().join("Cargo.lock")).unwrap();
        let text = build(&meta, &lock, &targets, None).unwrap();
        assert_eq!(text, build(&meta, &lock, &targets, None).unwrap());
        let doc: Value = serde_json::from_str(&text).unwrap();
        let sj = component(&doc, "serde_json").unwrap();
        let ver = sj["version"].as_str().unwrap();
        assert_eq!(sj["licenses"][0]["expression"], "MIT OR Apache-2.0");
        let sums = lock_checksums(&lock);
        assert_eq!(
            sj["hashes"][0]["content"].as_str(),
            sums.get(&("serde_json", ver, IO)).copied()
        );
        assert!(component(&doc, "egui_kittest").is_none());
        assert!(component(&doc, "bicraft-cli").is_some());
    }
}
