//! The scripts of BIcraft's own visuals, compiled when BIcraft was built (`build.rs`): the first visual of a kind
//! in a run waits for no compiler, and a page reads a small script. What the program alone knows (the visual's names, its settings, its phrases
//! and cultures, the map's outlines) is put in the places the build left for it, from the very modules the
//! compiler would read; the script is the one it would make, byte for byte, which a test checks for every visual.
//!
//! Role: load visual

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::sync::OnceLock;

use bicraft_scan::pool::Once as _;

use crate::visual_project::Project;

/// The scripts, packed as `build.rs` says (`pack`).
static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/visual_scripts.bin"));
/// Most bytes they are read to.
const MAX_BYTES: u64 = 64 << 20;
/// What the name of a place left by the build starts with.
const PLACE: &str = "READY_PLACE_";

/// The module of a project that gives what goes in a place, and the constant that holds it there.
const WRITTEN: [(&str, &str); 8] = [
    ("src/runtime/identity_keys.ts", "KEYS"),
    ("src/runtime/identity_keys.ts", "SECTIONS"),
    ("src/runtime/catalog.ts", "CULTURES"),
    ("src/runtime/catalog.ts", "REGIONS"),
    ("src/runtime/catalog.ts", "WORDS"),
    ("src/map_data.ts", "MAP_DATA"),
    ("src/map_data.ts", "MAP_POSTALS"),
    ("src/map_data.ts", "MAP_TOWNS"),
];

/// The scripts as pieces, and the runs of pieces (the first, how many) of each script by the name of its visual.
struct Scripts {
    pieces: Vec<&'static str>,
    runs: HashMap<&'static str, Vec<(usize, usize)>>,
}

fn scripts() -> Option<&'static Scripts> {
    static TEXT: OnceLock<String> = OnceLock::new();
    static ALL: OnceLock<Option<Scripts>> = OnceLock::new();
    ALL.once(|| {
        let text = TEXT.once(|| {
            let mut text = String::new();
            let read = flate2::read::ZlibDecoder::new(PACKED).take(MAX_BYTES);
            // (nothing whole: every script is compiled)
            let whole = { read }.read_to_string(&mut text).is_ok();
            if whole { text } else { String::new() }
        });
        let (names, pieces) = text.split_once("\n\n")?;
        let run = |r: &'static str| {
            let (from, count) = r.split_once('+')?;
            Some((from.parse().ok()?, count.parse().ok()?))
        };
        let runs = names.lines().map(|l| {
            let mut parts = l.split('\t');
            Some((parts.next()?, parts.map(run).collect::<Option<Vec<_>>>()?))
        });
        Some(Scripts {
            runs: runs.collect::<Option<_>>()?,
            pieces: pieces.split(';').collect(),
        })
    })
    .as_ref()
}

/// The script of the visual `name` (`ring`; `spec`), whose project is `p`; `None` when the build made none, or `p` is
/// not of the shape it knows: it is compiled then.
pub(crate) fn script(name: &str, p: &Project) -> Option<String> {
    let all = scripts()?;
    let mut text = String::new();
    for &(from, count) in all.runs.get(name)? {
        for piece in all.pieces.get(from..from.checked_add(count)?)? {
            text.push_str(piece);
            text.push(';');
        }
    }
    // (a `;` stands between two pieces, none after the last)
    text.pop();
    let mut rest = text.as_str();
    let mut out = String::with_capacity(rest.len().saturating_mul(2));
    while let Some((before, after)) = rest.split_once(PLACE) {
        let end = after
            .find(|c: char| !c.is_ascii_uppercase() && c != '_')
            .unwrap_or(after.len());
        let (place, after) = after.split_at_checked(end)?;
        let text = match place {
            "GUID" => Some(&p.guid),
            "DISPLAY_NAME" => Some(&p.display_name),
            "API_VERSION" => Some(&p.api_version),
            _ => None,
        };
        rest = after;
        match (text, before.strip_suffix('"')) {
            // (a text's quotes go with it)
            (Some(text), Some(before)) => {
                out.push_str(before);
                put_text(&mut out, text);
                rest = after.strip_prefix('"')?;
            }
            (Some(name), None) => {
                out.push_str(before);
                out.push_str(name);
            }
            (None, _) => {
                let (module, constant) = WRITTEN.iter().find(|(_, c)| *c == place)?;
                out.push_str(before);
                put_literal(&mut out, p.sources.get(*module)?, constant)?;
            }
        }
    }
    out.push_str(rest);
    Some(out)
}

/// Writes the value of `constant` in `source`, a module written by BIcraft (`export const NAME: type = value;`, the
/// value a JSON text), as the compiler writes it in a small script.
fn put_literal(out: &mut String, source: &str, constant: &str) -> Option<()> {
    let (_, rest) = source.split_once(&format!("\nexport const {constant}"))?;
    let (_, rest) = rest.split_once(" = ")?;
    let mut rest = rest.split_once(";\n").map_or(rest, |(value, _)| value);
    while let Some(c) = rest.chars().next() {
        let length = match c {
            '"' => {
                let mut escaped = true;
                let end = rest.bytes().position(|b| {
                    let ends = b == b'"' && !escaped;
                    escaped = b == b'\\' && !escaped;
                    ends
                })?;
                end.checked_add(1)?
            }
            '0'..='9' => rest
                .find(|c: char| !matches!(c, '0'..='9' | '.' | 'e' | 'E' | '+' | '-'))
                .unwrap_or(rest.len()),
            _ => c.len_utf8(),
        };
        let (token, after) = rest.split_at_checked(length)?;
        match c {
            '"' => put_text(out, &serde_json::from_str::<String>(token).ok()?),
            '0'..='9' => put_number(out, token)?,
            _ if c.is_ascii_whitespace() => {}
            _ => out.push(c),
        }
        rest = after;
    }
    Some(())
}

/// Writes `text` as a JavaScript string between the quotes it holds the fewer of.
fn put_text(out: &mut String, text: &str) {
    let count = |q: char| text.chars().filter(|c| *c == q).count();
    let quote = if count('"') > count('\'') { '\'' } else { '"' };
    out.push(quote);
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '\u{feff}' => out.push_str("\\uFEFF"),
            '\0'..='\u{8}' | '\u{b}'..='\u{1f}' => {
                let _ = write!(out, "\\x{:02x}", u32::from(c));
            }
            _ => {
                if c == quote {
                    out.push('\\');
                }
                out.push(c);
            }
        }
    }
    out.push(quote);
}

/// Writes the number `n` without what it does not need: `50`, `.5`, `1e3`.
fn put_number(out: &mut String, n: &str) -> Option<()> {
    let n = n.parse::<f64>().ok()?.to_string();
    let whole = n.trim_end_matches('0');
    let zeros = n.len().saturating_sub(whole.len());
    if zeros > 2 && !n.contains('.') {
        let _ = write!(out, "{whole}e{zeros}");
    } else {
        out.push_str(n.strip_prefix('0').filter(|r| r.starts_with('.')).unwrap_or(&n));
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each of BIcraft's visuals has its script ready, and it is the one the compiler makes now. (One that is not:
    /// `build.rs` gives the visual other modules than its project, or writes a value otherwise than the compiler.)
    #[test]
    fn the_ready_scripts_are_what_the_compiler_makes() {
        let mut projects = vec![("spec", crate::spec_visual::project())];
        projects.extend(
            crate::bvis::DEFS
                .iter()
                .map(|d| (d.kind, crate::bvis::project(d))),
        );
        let pack = crate::chart_pack::VISUALS.iter();
        projects.extend(pack.map(|d| (d.kind, crate::chart_pack::project(d))));
        assert_eq!(projects.len(), crate::builtin_visuals::VISUALS.len());
        let wrong = bicraft_scan::pool::map(projects.len(), |i| {
            let (kind, project) = projects.get(i)?;
            let project = project.as_ref().unwrap();
            let Some(ready) = script(kind, project) else {
                return Some(format!("{kind}: no script ready"));
            };
            let made = crate::visual_project::build_with(project, crate::visual_project::Style::OWN)
                .unwrap()
                .js;
            // (each a line of its own: where they part, and what follows)
            let same = ready
                .chars()
                .zip(made.chars())
                .take_while(|(a, b)| a == b)
                .count();
            let near = |s: &str| {
                s.chars()
                    .skip(same.saturating_sub(40))
                    .take(120)
                    .collect::<String>()
            };
            (ready != made).then(|| format!("{kind}: {:?} is {:?}", near(&ready), near(&made)))
        });
        assert_eq!(
            wrong.unwrap().into_iter().flatten().collect::<Vec<_>>(),
            Vec::<String>::new()
        );
    }
}
