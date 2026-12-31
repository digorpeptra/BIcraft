//! The scripts of BIcraft's own visuals, compiled when BIcraft was built (`build.rs`): the first visual of a kind
//! in a run waits for no compiler. What the program alone knows (the visual's names, its settings, its phrases
//! and cultures, the map's outlines) is put in the places the build left for it, from the very modules the
//! compiler would read; the script is the one it would make, byte for byte, which a test checks for every visual.
//!
//! Role: load visual

use std::collections::HashMap;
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
const WRITTEN: [(&str, &str); 5] = [
    ("src/runtime/identity_keys.ts", "KEYS"),
    ("src/runtime/identity_keys.ts", "SECTIONS"),
    ("src/runtime/catalog.ts", "CULTURES"),
    ("src/runtime/catalog.ts", "WORDS"),
    ("src/map_data.ts", "MAP_DATA"),
];

/// The scripts as lines, and the runs of lines (the first, how many) of each script by the name of its visual.
struct Scripts {
    lines: Vec<&'static str>,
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
        let (names, lines) = text.split_once("\n\n")?;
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
            lines: lines.split('\n').collect(),
        })
    })
    .as_ref()
}

/// The script of the visual `name` (`ring`; `spec`), whose project is `p`; `None` when the build made none, or `p` is
/// not of the shape it knows: it is compiled then.
pub(crate) fn script(name: &str, p: &Project) -> Option<String> {
    let all = scripts()?;
    let quoted = |s: &str| serde_json::to_string(s).ok();
    let mut places = vec![
        (format!("\"{PLACE}GUID\""), quoted(&p.guid)?),
        (format!("\"{PLACE}DISPLAY_NAME\""), quoted(&p.display_name)?),
        (format!("\"{PLACE}API_VERSION\""), quoted(&p.api_version)?),
    ];
    for (module, constant) in WRITTEN {
        if let Some(source) = p.sources.get(module) {
            places.push((
                format!("{PLACE}{constant};"),
                format!("{};", literal(source, constant)?),
            ));
        }
    }
    let mut out = format!("var {} = ", p.guid);
    for &(from, count) in all.runs.get(name)? {
        for line in all.lines.get(from..from.checked_add(count)?)? {
            match line.find(PLACE) {
                None => out.push_str(line),
                Some(at) => {
                    let (before, rest) = line.split_at_checked(at)?;
                    // (a text's quote goes with it)
                    let before = before.strip_suffix('"').unwrap_or(before);
                    let rest = line.get(before.len()..).unwrap_or(rest);
                    let (place, value) = places
                        .iter()
                        .find(|(place, _)| rest.starts_with(place.as_str()))?;
                    out.push_str(before);
                    out.push_str(value);
                    out.push_str(rest.strip_prefix(place.as_str())?);
                }
            }
            out.push('\n');
        }
    }
    // (the lines stand between line ends)
    out.pop();
    Some(out)
}

/// The value of `constant` in `source`, a module written by BIcraft (`export const NAME: type = value;`), as the
/// compiler writes it in a script: the JSON it is, four spaces a level where `serde_json` writes two, one level in.
fn literal(source: &str, constant: &str) -> Option<String> {
    let (_, rest) = source.split_once(&format!("\nexport const {constant}"))?;
    let (_, rest) = rest.split_once(" = ")?;
    let value = rest.split_once(";\n").map_or(rest, |(value, _)| value);
    let mut out = String::with_capacity(value.len().saturating_mul(2));
    for (n, line) in value.split('\n').enumerate() {
        if n > 0 {
            let text = line.trim_start_matches(' ');
            let level = line.len().saturating_sub(text.len()) / 2;
            out.push('\n');
            out.extend(std::iter::repeat_n("    ", level.saturating_add(1)));
            out.push_str(text);
        } else {
            out.push_str(line);
        }
    }
    Some(out)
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
            let made = crate::visual_project::build(project).unwrap().js;
            let differs = ready.lines().zip(made.lines()).find(|(a, b)| a != b);
            (ready != made).then(|| format!("{kind}: {:?}", differs))
        });
        assert_eq!(
            wrong.unwrap().into_iter().flatten().collect::<Vec<_>>(),
            Vec::<String>::new()
        );
    }
}
