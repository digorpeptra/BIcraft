//! The user guide (`docs/guide/`): what a page says to click is in the interface. Each tab,
//! button, pane and field a page names is in bold (`**Home › Get data**`), and each part of it must
//! be a phrase of the interface (`crates/ui/lang/template.json`), so a renamed button fails here.
//!
//! Role: validate command (ui)

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

/// Where the pages are, and the files they work on.
pub const PAGES: &str = "docs/guide/";
pub const DATA: &str = "docs/guide/data";

/// Every phrase of the interface, in English.
pub fn phrases(root: &Path) -> Result<BTreeSet<String>, String> {
    let file = "crates/ui/lang/template.json";
    let text = std::fs::read_to_string(root.join(file)).map_err(|e| format!("{file}: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    let of = |p: &Value| p.get("en").and_then(Value::as_str).map(plain);
    let all: BTreeSet<String> = v
        .get("phrases")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(of)
        .collect();
    match all.is_empty() {
        true => Err(format!("{file}: no phrase")),
        false => Ok(all),
    }
}

/// The names in bold of a page that no phrase of the interface has, with their line.
pub fn unknown(page: &str, phrases: &BTreeSet<String>) -> Vec<(usize, String)> {
    let mut fenced = false;
    let mut text = String::new();
    for l in page.lines() {
        let fence = l.trim_start().starts_with("```");
        fenced ^= fence;
        if !(fence || fenced) {
            text += l;
        }
        text.push('\n');
    }
    let mut line = 1;
    let mut out = Vec::new();
    for (i, part) in text.split("**").enumerate() {
        if i % 2 == 1 {
            let words = part.split_whitespace().collect::<Vec<_>>().join(" ");
            let names = words.split(" › ").map(plain);
            out.extend(names.filter(|n| !phrases.contains(n)).map(|n| (line, n)));
        }
        line += part.matches('\n').count();
    }
    out
}

/// A phrase without the marks a page leaves out: `Browse…`, `Name:`.
fn plain(s: &str) -> String {
    s.trim().trim_end_matches(['…', ':']).trim_end().to_owned()
}
