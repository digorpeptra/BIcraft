//! `about.licenses`: BIcraft's licence and the third-party notices compiled into the binary.
//!
//! The binary embeds third-party material (the MIT XPress9 port, the MIT PBIR and report theme
//! schemas, the MIT best-practice rules, the OFL Selawik fonts, the OFL Carlito and Noto subsets (the
//! renderer's fallback faces and the UI's symbols), Unicode CLDR data, the MIT DashCraft port of
//! M library functions and the M formatter, the ISC Lucide icons and the MIT Feather ones among
//! them). Their licences require the notices to travel with every copy, so the binary carries
//! them itself: `bicraft-cli licenses`, the MCP `run_command`, and the
//! container image all reach this text.
//!
//! `about.diagnostics`: the lines a bug report needs (version, build, system, what kind of file
//! is open), which the app's About copies; never a path, a file name or a model's names.

use serde_json::{Value, json};

use crate::Session;

/// The project's licence expression.
pub const LICENSE: &str = "MIT OR Apache-2.0";

/// `THIRD_PARTY_NOTICES.md` at the repository root. The files this module embeds are copies under
/// `crates/engine/about/` (the repository root's files and `licenses/`), so the published crate
/// carries them; `cargo xtask docs` checks that each copy equals its original.
pub const THIRD_PARTY_NOTICES: &str = include_str!("../about/THIRD_PARTY_NOTICES.md");

/// `(name, text)` of each licence file the notices refer to.
pub const LICENSE_FILES: &[(&str, &str)] = &[
    ("LICENSE-MIT", include_str!("../about/LICENSE-MIT")),
    ("LICENSE-APACHE", include_str!("../about/LICENSE-APACHE")),
    (
        "licenses/xpress9/LICENSE-MIT-microsoft-xpress9",
        include_str!("../about/licenses/xpress9/LICENSE-MIT-microsoft-xpress9"),
    ),
    (
        "licenses/selawik-font/OFL-Selawik.txt",
        include_str!("../about/licenses/selawik-font/OFL-Selawik.txt"),
    ),
    (
        "licenses/noto-sans-symbols2/OFL-NotoSansSymbols2.txt",
        include_str!("../about/licenses/noto-sans-symbols2/OFL-NotoSansSymbols2.txt"),
    ),
    (
        "licenses/noto-sans/OFL-NotoSans.txt",
        include_str!("../about/licenses/noto-sans/OFL-NotoSans.txt"),
    ),
    (
        "licenses/noto-sans-math/OFL-NotoSansMath.txt",
        include_str!("../about/licenses/noto-sans-math/OFL-NotoSansMath.txt"),
    ),
    (
        "licenses/noto-sans-symbols/OFL-NotoSansSymbols.txt",
        include_str!("../about/licenses/noto-sans-symbols/OFL-NotoSansSymbols.txt"),
    ),
    (
        "licenses/noto-emoji/OFL-NotoEmoji.txt",
        include_str!("../about/licenses/noto-emoji/OFL-NotoEmoji.txt"),
    ),
    (
        "licenses/carlito/OFL-Carlito.txt",
        include_str!("../about/licenses/carlito/OFL-Carlito.txt"),
    ),
    (
        "licenses/noto-sans-thai/OFL-NotoSansThai.txt",
        include_str!("../about/licenses/noto-sans-thai/OFL-NotoSansThai.txt"),
    ),
    (
        "licenses/noto-color-emoji/OFL-NotoColorEmoji.txt",
        include_str!("../about/licenses/noto-color-emoji/OFL-NotoColorEmoji.txt"),
    ),
    (
        "licenses/arimo/OFL-Arimo.txt",
        include_str!("../about/licenses/arimo/OFL-Arimo.txt"),
    ),
    (
        "licenses/tinos/OFL-Tinos.txt",
        include_str!("../about/licenses/tinos/OFL-Tinos.txt"),
    ),
    (
        "licenses/cousine/OFL-Cousine.txt",
        include_str!("../about/licenses/cousine/OFL-Cousine.txt"),
    ),
    (
        "licenses/caladea/OFL-Caladea.txt",
        include_str!("../about/licenses/caladea/OFL-Caladea.txt"),
    ),
    (
        "licenses/gelasio/OFL-Gelasio.txt",
        include_str!("../about/licenses/gelasio/OFL-Gelasio.txt"),
    ),
    (
        "licenses/bpa-rules/LICENSE",
        include_str!("../about/licenses/bpa-rules/LICENSE"),
    ),
    (
        "licenses/pbir-schemas/LICENSE",
        include_str!("../about/licenses/pbir-schemas/LICENSE"),
    ),
    (
        "licenses/report-theme-schema/LICENSE",
        include_str!("../about/licenses/report-theme-schema/LICENSE"),
    ),
    (
        "licenses/unicode-cldr/LICENSE-UNICODE",
        include_str!("../about/licenses/unicode-cldr/LICENSE-UNICODE"),
    ),
    (
        "licenses/dashcraft/LICENSE-MIT-dashcraft",
        include_str!("../about/licenses/dashcraft/LICENSE-MIT-dashcraft"),
    ),
    (
        "licenses/d3/LICENSE-BSD-d3",
        include_str!("../about/licenses/d3/LICENSE-BSD-d3"),
    ),
    (
        "licenses/d3/LICENSE-BSD-d3-array",
        include_str!("../about/licenses/d3/LICENSE-BSD-d3-array"),
    ),
    (
        "licenses/deckcraft/LICENSE-MIT-deckcraft",
        include_str!("../about/licenses/deckcraft/LICENSE-MIT-deckcraft"),
    ),
    (
        "licenses/lucide/LICENSE",
        include_str!("../about/licenses/lucide/LICENSE"),
    ),
    (
        "licenses/aws-lc/LICENSE",
        include_str!("../about/licenses/aws-lc/LICENSE"),
    ),
];

/// The whole text: the notices, then each licence file under a heading.
pub fn licenses_text() -> String {
    let mut out = String::with_capacity(64 * 1024);
    out.push_str(&format!("BIcraft is licensed under {LICENSE}.\n\n"));
    out.push_str(THIRD_PARTY_NOTICES);
    for (name, text) in LICENSE_FILES {
        out.push_str(&format!("\n\n----- {name} -----\n\n"));
        out.push_str(text);
    }
    out
}

pub(crate) fn about_licenses(_: &Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &[])?;
    let files: Vec<Value> = LICENSE_FILES
        .iter()
        .map(|(name, text)| json!({"name": name, "text": text}))
        .collect();
    Ok(json!({
        "license": LICENSE,
        "third_party_notices": THIRD_PARTY_NOTICES,
        "files": files,
    }))
}

/// `about.diagnostics {}`: what to paste in a bug report.
pub(crate) fn about_diagnostics(s: &Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &[])?;
    let build = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    let source = crate::snapshot::source_json(s);
    let kind = source.get("kind").and_then(Value::as_str).unwrap_or("none");
    let format = source.get("format").and_then(Value::as_str);
    let tables = s.model.as_ref().map_or(0, |m| m.tables.len());
    let pages = s.report.as_ref().map_or(0, |r| r.pages.len());
    let unsaved = s.dirty || s.report_dirty;
    let (os, arch, family) = (
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::consts::FAMILY,
    );
    let version = env!("CARGO_PKG_VERSION");
    let text = format!(
        "BIcraft {version} ({build})\nEngine system: {os} {arch} ({family})\nOpen file: {}\nModel: {} ({tables} tables) · Report: {} ({pages} pages) · Unsaved edits: {}",
        format.unwrap_or("none"),
        if s.model.is_some() { "yes" } else { "no" },
        if s.report.is_some() { "yes" } else { "no" },
        if unsaved { "yes" } else { "no" },
    );
    Ok(json!({
        "product": "BIcraft",
        "version": version,
        "build": build,
        "os": os,
        "arch": arch,
        "family": family,
        "session": {
            "kind": kind,
            "format": format,
            "model": s.model.is_some(),
            "report": s.report.is_some(),
            "tables": tables,
            "pages": pages,
            "unsaved": unsaved,
        },
        "text": text,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_licence_is_embedded() {
        let text = licenses_text();
        for needle in [
            "MIT OR Apache-2.0",
            "Copyright (c) Microsoft Corporation",
            "SIL OPEN FONT LICENSE",
            "UNICODE LICENSE",
            "Apache License",
            "Michael Bostock",
        ] {
            assert!(text.to_uppercase().contains(&needle.to_uppercase()), "{needle}");
        }
        let s = Session::new();
        let v = about_licenses(&s, &json!({})).unwrap();
        assert_eq!(v["license"], LICENSE);
        assert_eq!(v["files"].as_array().map(Vec::len), Some(LICENSE_FILES.len()));
        assert!(about_licenses(&s, &json!({"x": 1})).is_err());
    }

    /// The copied text says what kind of file is open, never what it is called: a report pasted
    /// in a public issue must not leak a client's names.
    #[test]
    fn diagnostics_name_no_file_and_no_model_object() {
        let dir = crate::tempdir::TempDir::new("about-diagnostics");
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "AcmeSecretModel"}))
            .unwrap();
        s.execute("table.add", &json!({"name": "AcmeSecretTable"}))
            .unwrap();
        s.execute("report.new", &json!({})).unwrap();
        s.execute(
            "project.new",
            &json!({"dir": dir.path(), "name": "AcmeSecretFile", "format": "tmdl"}),
        )
        .unwrap();
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": dir.join("AcmeSecretFile.pbip")}))
            .unwrap();
        let v = about_diagnostics(&s, &json!({})).unwrap();
        let all = v.to_string();
        assert!(!all.contains("AcmeSecret"), "{all}");
        assert_eq!(v["session"]["tables"], 1);
        assert_eq!(v["session"]["format"], json!("pbip-tmdl"));
        let text = v["text"].as_str().unwrap();
        assert!(
            text.contains(env!("CARGO_PKG_VERSION")) && text.contains(std::env::consts::OS),
            "{text}"
        );
        assert!(about_diagnostics(&s, &json!({"x": 1})).is_err());
    }
}
