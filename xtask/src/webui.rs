//! `cargo xtask webui`: builds the browser app (`apps/bicraft-web`, docs/dev/browser-app.md, "Building and embedding")
//! and
//! `cargo xtask webui check`, the wasm32 check that `cargo xtask ci` runs.
//!
//! The bundle is the wasm-bindgen output of `bicraft-web` for wasm32-unknown-unknown:
//! `bicraft_web.js` (the module glue) and `bicraft_web_bg.wasm`, and under `parts/` what the app
//! asks its server for when it is used, as the build scripts of [`PARTS`] wrote it. Each is under `gz/` too,
//! compressed as it is served ([`squeeze`]), the module and its glue under `br/` by Brotli. Building bicraft with
//! `BICRAFT_WEBUI_DIR` set to the output folder embeds it (`crates/view/build.rs`).
//!
//! Tools, Rust only: the `wasm32-unknown-unknown` target (`rustup target add`) and the
//! wasm-bindgen CLI of exactly the version in Cargo.lock (`cargo install wasm-bindgen-cli
//! --version <v> --locked --root DIR`), found as `BICRAFT_WASM_BINDGEN`, in
//! `BICRAFT_WEBUI_TOOLS/bin` or on `PATH`. `wasm-opt` (binaryen, optional) makes the module smaller
//! when `--wasm-opt` is given, or when `BICRAFT_WASM_OPT` names it (what `cargo xtask dist` goes by).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{cargo, root, run};

/// Size budget of the bundle, gzip-compressed (what a browser downloads once, then revalidates).
pub const BUDGET_GZIP_BYTES: u64 = 8 * 1024 * 1024;

/// The parts the app leaves out of its first download: the crate whose build script writes them,
/// the start of their file names and, for a single file, the name it is asked for by
/// (`bicraft_parts`).
const PARTS: [(&str, &str, Option<&str>); 3] = [
    ("bicraft-lucide", "lucide.bin", Some("icons.bin")),
    ("bicraft-templates", "index.bin", Some("templates.bin")),
    ("bicraft-ui", "lang-", None),
];

/// The parts that are files of the repository, as they are.
const PART_FILES: [(&str, &str); 29] = [
    (
        "crates/render/fonts/emoji/NotoColorEmoji-Regular.ttf.zz",
        "color-emoji.ttf.zz",
    ),
    ("crates/render/geo/ne_50m_basemap.bin", "basemap.bin"),
    ("crates/render/geo/ne_10m_regions.bin", "regions.bin"),
    ("crates/render/geo/ne_10m_places.bin", "places.bin"),
    ("crates/render/geo/geonames.bin", "geonames.bin"),
    (
        "crates/render/fonts/carlito/Carlito-Regular-subset.ttf",
        "metric-sans-regular.ttf",
    ),
    (
        "crates/render/fonts/carlito/Carlito-Bold-subset.ttf",
        "metric-sans-bold.ttf",
    ),
    (
        "crates/render/fonts/carlito/Carlito-Italic-subset.ttf",
        "metric-sans-italic.ttf",
    ),
    (
        "crates/render/fonts/carlito/Carlito-BoldItalic-subset.ttf",
        "metric-sans-bold-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Arimo-Regular-subset.ttf",
        "arimo-regular.ttf",
    ),
    (
        "crates/render/fonts/office/Arimo-Bold-subset.ttf",
        "arimo-bold.ttf",
    ),
    (
        "crates/render/fonts/office/Arimo-Italic-subset.ttf",
        "arimo-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Arimo-BoldItalic-subset.ttf",
        "arimo-bold-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Tinos-Regular-subset.ttf",
        "tinos-regular.ttf",
    ),
    (
        "crates/render/fonts/office/Tinos-Bold-subset.ttf",
        "tinos-bold.ttf",
    ),
    (
        "crates/render/fonts/office/Tinos-Italic-subset.ttf",
        "tinos-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Tinos-BoldItalic-subset.ttf",
        "tinos-bold-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Cousine-Regular-subset.ttf",
        "cousine-regular.ttf",
    ),
    (
        "crates/render/fonts/office/Cousine-Bold-subset.ttf",
        "cousine-bold.ttf",
    ),
    (
        "crates/render/fonts/office/Cousine-Italic-subset.ttf",
        "cousine-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Cousine-BoldItalic-subset.ttf",
        "cousine-bold-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Caladea-Regular-subset.ttf",
        "caladea-regular.ttf",
    ),
    (
        "crates/render/fonts/office/Caladea-Bold-subset.ttf",
        "caladea-bold.ttf",
    ),
    (
        "crates/render/fonts/office/Caladea-Italic-subset.ttf",
        "caladea-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Caladea-BoldItalic-subset.ttf",
        "caladea-bold-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Gelasio-Regular-subset.ttf",
        "gelasio-regular.ttf",
    ),
    (
        "crates/render/fonts/office/Gelasio-Bold-subset.ttf",
        "gelasio-bold.ttf",
    ),
    (
        "crates/render/fonts/office/Gelasio-Italic-subset.ttf",
        "gelasio-italic.ttf",
    ),
    (
        "crates/render/fonts/office/Gelasio-BoldItalic-subset.ttf",
        "gelasio-bold-italic.ttf",
    ),
];

/// What `wasm-opt` may use: what rustc and wasm-bindgen write already, so a browser that runs the
/// module runs the optimised one.
const WASM_OPT: [&str; 7] = [
    "-Oz",
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-reference-types",
    "--enable-multivalue",
];

const TARGET: &str = "wasm32-unknown-unknown";
const PROFILE: &str = "webui";

pub fn cmd(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("check") => check(),
        _ => build(args),
    }
}

/// Whether rustup lists the wasm32 target (always true without rustup: let cargo say).
fn target_installed() -> bool {
    match Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.trim() == TARGET),
        _ => true,
    }
}

/// `cargo check` of the browser app for wasm32 (skipped, with a note, without the target).
pub fn check() -> Result<(), String> {
    if !target_installed() {
        eprintln!(
            "note: the {TARGET} target is not installed (rustup target add {TARGET}); skipping the browser app check"
        );
        return Ok(());
    }
    let mut c = cargo();
    c.args(["check", "-p", "bicraft-web", "--target", TARGET, "--bins"]);
    run(c, &format!("cargo check -p bicraft-web --target {TARGET}"))
}

/// The version of `name` in Cargo.lock.
pub fn locked_version(lock: &str, name: &str) -> Option<String> {
    let mut lines = lock.lines();
    while let Some(l) = lines.next() {
        if l.trim() == format!("name = \"{name}\"") {
            let v = lines
                .next()?
                .trim()
                .strip_prefix("version = \"")?
                .strip_suffix('"')?;
            return Some(v.to_string());
        }
    }
    None
}

/// The wasm-bindgen CLI to run, checked against `want`.
fn wasm_bindgen(want: &str) -> Result<PathBuf, String> {
    let exe = if cfg!(windows) {
        "wasm-bindgen.exe"
    } else {
        "wasm-bindgen"
    };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = bicraft_env::var_os("BICRAFT_WASM_BINDGEN") {
        candidates.push(PathBuf::from(p));
    }
    if let Some(d) = bicraft_env::var_os("BICRAFT_WEBUI_TOOLS") {
        candidates.push(PathBuf::from(d).join("bin").join(exe));
    }
    candidates.push(PathBuf::from("wasm-bindgen"));
    let install = format!(
        "cargo install wasm-bindgen-cli --version {want} --locked --root <DIR>, then set BICRAFT_WEBUI_TOOLS=<DIR>"
    );
    let mut seen = Vec::new();
    for c in candidates {
        let Ok(out) = Command::new(&c).arg("--version").output() else {
            continue;
        };
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if text.split_whitespace().nth(1) == Some(want) {
            return Ok(c);
        }
        seen.push(format!("{} ({text})", c.display()));
    }
    if seen.is_empty() {
        Err(format!("wasm-bindgen {want} not found: {install}"))
    } else {
        Err(format!(
            "wasm-bindgen must be {want} (Cargo.lock), found {}: {install}",
            seen.join(", ")
        ))
    }
}

/// The `wasm-opt` `BICRAFT_WASM_OPT` names.
pub fn named_wasm_opt() -> Option<PathBuf> {
    bicraft_env::var_os("BICRAFT_WASM_OPT")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// Makes the module `bg` smaller, in place.
fn wasm_opt(bg: &Path) -> Result<(), String> {
    let exe = named_wasm_opt().unwrap_or_else(|| PathBuf::from("wasm-opt"));
    let small = bg.with_extension("opt.wasm");
    let mut c = Command::new(&exe);
    c.args(WASM_OPT).arg("-o").arg(&small).arg(bg);
    run(c, &format!("wasm-opt {}", WASM_OPT[0]))
        .map_err(|e| format!("{e}: {} (binaryen, docs/dev/browser-app.md)", exe.display()))?;
    std::fs::rename(&small, bg).map_err(|e| format!("{}: {e}", bg.display()))
}

/// The workspace's target folder (`cargo metadata`: honours `CARGO_TARGET_DIR` and config).
fn target_dir() -> PathBuf {
    crate::metadata()
        .ok()
        .and_then(|m| m.get("target_directory")?.as_str().map(PathBuf::from))
        .or_else(|| std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from))
        .unwrap_or_else(|| root().join("target"))
}

/// `bytes` as a gzip that takes long to write (half a minute for the module) and is read as any other: 4 %
/// smaller than flate2's best.
fn squeeze(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let options = zopfli::Options {
        iteration_count: std::num::NonZeroU64::MIN.saturating_add(4),
        ..zopfli::Options::default()
    };
    zopfli::compress(options, zopfli::Format::Gzip, bytes, &mut out).map_err(|e| format!("gzip: {e}"))?;
    Ok(out)
}

/// Writes `file` by Brotli into the folder `br` of `out` (two minutes for the module); its size. A browser takes
/// it over HTTPS: a quarter less to download than the gzip.
fn write_br(out: &Path, file: &Path) -> Result<u64, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        lgwin: 24,
        size_hint: bytes.len(),
        ..Default::default()
    };
    let mut small = Vec::new();
    brotli::BrotliCompress(&mut bytes.as_slice(), &mut small, &params).map_err(|e| format!("brotli: {e}"))?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let to = out.join("br").join(format!("{name}.br"));
    std::fs::write(&to, &small).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(small.len() as u64)
}

/// Writes `file` compressed into the folder `gz` of `out`; its size and the compressed one.
fn write_gz(out: &Path, file: &Path) -> Result<(u64, u64), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let small = squeeze(&bytes)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let to = out.join("gz").join(format!("{name}.gz"));
    std::fs::write(&to, &small).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok((bytes.len() as u64, small.len() as u64))
}

fn mb(n: u64) -> String {
    format!("{:.2} MB", n as f64 / 1_048_576.0)
}

/// `cargo xtask webui [--out DIR] [--wasm-opt]`.
fn build(args: &[String]) -> Result<(), String> {
    let mut out: Option<PathBuf> = None;
    let mut opt = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(it.next().ok_or("--out needs a folder")?)),
            "--wasm-opt" => opt = true,
            other => return Err(format!("webui: unknown argument `{other}`")),
        }
    }
    let out = bundle(out, opt)?;
    println!(
        "\nTo embed it, build bicraft with\n  BICRAFT_WEBUI_DIR={}\n(then `bicraft-cli view FILE`, or /w/<id>/view/app/ on `bicraft-cli serve`)",
        out.display()
    );
    Ok(())
}

/// Builds the bundle into `out` (default `<target>/webui`) and returns that folder (absolute);
/// also used by `cargo xtask dist`, whose binaries always embed it.
pub fn bundle(out: Option<PathBuf>, opt: bool) -> Result<PathBuf, String> {
    if !target_installed() {
        return Err(format!(
            "the {TARGET} target is missing: rustup target add {TARGET}"
        ));
    }
    let lock = std::fs::read_to_string(root().join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    let want = locked_version(&lock, "wasm-bindgen").ok_or("no wasm-bindgen in Cargo.lock")?;
    let bindgen = wasm_bindgen(&want)?;
    let mut c = cargo();
    c.args([
        "build",
        "-p",
        "bicraft-web",
        "--bin",
        "bicraft-web",
        "--target",
        TARGET,
        "--profile",
        PROFILE,
        "--message-format=json-render-diagnostics",
    ]);
    // the module is inside every release program: it says no more than they do of who built it
    crate::dist::paths::flags(&mut c, &target_dir(), "");
    let what = format!("cargo build -p bicraft-web --target {TARGET} --profile {PROFILE}");
    eprintln!("$ {what}");
    let built = c
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("{what}: {e}"))?;
    if !built.status.success() {
        return Err(format!("{what} failed: {}", built.status));
    }
    let messages = String::from_utf8_lossy(&built.stdout).into_owned();
    let wasm = target_dir().join(TARGET).join(PROFILE).join("bicraft-web.wasm");
    if !wasm.is_file() {
        return Err(format!("{}: not built", wasm.display()));
    }
    let module = std::fs::read(&wasm).map_err(|e| format!("{}: {e}", wasm.display()))?;
    crate::dist::paths::found("bicraft-web.wasm", &module, &target_dir())?;
    let out = out.unwrap_or_else(|| target_dir().join("webui"));
    let out = std::path::absolute(&out).unwrap_or(out);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut c = Command::new(&bindgen);
    c.args([
        "--target",
        "web",
        "--no-typescript",
        "--out-name",
        "bicraft_web",
        "--out-dir",
    ])
    .arg(&out)
    .arg(&wasm);
    run(c, "wasm-bindgen --target web")?;
    write_parts(&messages, &out.join("parts"))?;
    if opt {
        let bg = out.join("bicraft_web_bg.wasm");
        wasm_opt(&bg)?;
    }
    report(&out)?;
    Ok(out)
}

/// Where the build script of crate `name` wrote, among cargo's JSON messages.
fn out_dir(messages: &str, name: &str) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|m| m["reason"] == "build-script-executed")
        // `path+file:///…/crates/lucide#bicraft-lucide@0.12.0`
        .find(|m| {
            m["package_id"].as_str().is_some_and(|id| {
                let id = id.rsplit('#').next().unwrap_or_default();
                id.split('@').next() == Some(name)
            })
        })
        .and_then(|m| m["out_dir"].as_str().map(PathBuf::from))
}

/// Writes the files of [`PARTS`] and [`PART_FILES`] into `to`.
fn write_parts(messages: &str, to: &Path) -> Result<(), String> {
    let err = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    std::fs::create_dir_all(to).map_err(|e| err(to, e))?;
    for (krate, start, name) in PARTS {
        let from = out_dir(messages, krate).ok_or_else(|| format!("{krate}: no build script output"))?;
        let mut found = false;
        for e in std::fs::read_dir(&from).map_err(|e| err(&from, e))? {
            let path = e.map_err(|e| err(&from, e))?.path();
            let file = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // a language without a phrase yet is not offered
            if !file.starts_with(start) || path.metadata().is_ok_and(|m| m.len() == 0) {
                continue;
            }
            std::fs::copy(&path, to.join(name.unwrap_or(&file))).map_err(|e| err(&path, e))?;
            found = true;
        }
        if !found {
            return Err(format!("{}: no {start}*", from.display()));
        }
    }
    for (file, name) in PART_FILES {
        let from = root().join(file);
        std::fs::copy(&from, to.join(name)).map_err(|e| err(&from, e))?;
    }
    Ok(())
}

/// Whether the binary `bin` embeds the browser app (`bicraft-cli build-info`).
pub fn binary_embeds(bin: &Path) -> Result<bool, String> {
    let o = Command::new(bin)
        .arg("build-info")
        .output()
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    if !o.status.success() {
        return Err(format!("{} build-info failed", bin.display()));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&o.stdout).map_err(|e| format!("{} build-info: {e}", bin.display()))?;
    Ok(v.pointer("/webui/embedded").and_then(serde_json::Value::as_bool) == Some(true))
}

/// Compresses each file as it is served, and prints the sizes against the budget.
fn report(out: &Path) -> Result<(), String> {
    for to in [out.join("gz"), out.join("br")] {
        std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    let mut raw = 0u64;
    let mut gz = 0u64;
    println!("\nbrowser app bundle in {}:", out.display());
    for f in ["bicraft_web.js", "bicraft_web_bg.wasm"] {
        let file = out.join(f);
        let (by_gzip, by_brotli) = std::thread::scope(|s| {
            let br = s.spawn(|| write_br(out, &file));
            (write_gz(out, &file), br.join())
        });
        let (len, g) = by_gzip?;
        let br = by_brotli.map_err(|_| "brotli: it stopped".to_string())??;
        println!(
            "  {f:<22} {:>10}   gzip {:>10}   brotli {:>10}",
            mb(len),
            mb(g),
            mb(br)
        );
        raw += len;
        gz += g;
    }
    println!(
        "  total                  {:>10}   gzip {:>10}   (budget {} gzip{})",
        mb(raw),
        mb(gz),
        mb(BUDGET_GZIP_BYTES),
        if gz > BUDGET_GZIP_BYTES { ": OVER" } else { "" }
    );
    println!("  loaded when used:");
    let parts = out.join("parts");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&parts)
        .map_err(|e| format!("{}: {e}", parts.display()))?
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    files.sort();
    for f in files {
        let (len, g) = write_gz(out, &f)?;
        println!(
            "  {:<22} {:>10}   gzip {:>10}",
            f.file_name().unwrap_or_default().to_string_lossy(),
            mb(len),
            mb(g)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is served is read back by what reads any gzip.
    #[test]
    fn a_squeezed_file_is_a_gzip_of_it() {
        let text = include_bytes!("webui.rs");
        let small = squeeze(text).unwrap();
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&*small), &mut back).unwrap();
        assert!(back == text && small.len() < text.len());
    }

    #[test]
    fn lock_versions() {
        let lock = "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.129\"\nsource = \"x\"\n\n[[package]]\nname = \"wasm-bindgen-futures\"\nversion = \"0.4.79\"\n";
        assert_eq!(locked_version(lock, "wasm-bindgen").as_deref(), Some("0.2.129"));
        assert_eq!(
            locked_version(lock, "wasm-bindgen-futures").as_deref(),
            Some("0.4.79")
        );
        assert_eq!(locked_version(lock, "nope"), None);
        // the real lock pins the crate the app uses
        let real = std::fs::read_to_string(root().join("Cargo.lock")).unwrap();
        assert!(locked_version(&real, "wasm-bindgen").is_some());
    }
}
