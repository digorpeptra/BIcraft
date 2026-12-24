//! Where a `model.bim` declares its tables, columns, measures and functions: the line of each one's `name`,
//! for go to definition, and the position where a text that is not TMSL breaks. A JSON reader
//! gives no positions for what it reads, so the lines are found by walking the text's strings and
//! brackets, on a text the TMSL reader has already read.
//! Role: find measure column table tmsl (cli)

use crate::position::{self, Pos};
use crate::project::{Kind, Place};

/// Deepest nesting walked (the JSON reader refuses past 128).
const MAX_DEPTH: usize = 256;

/// The name the places of a `model.bim` give as their file.
pub const FILE: &str = "model.bim";

/// An object or array open at the cursor.
#[derive(Default)]
struct Frame {
    object: bool,
    /// The key it is the value of (`""` in an array).
    label: String,
    /// In an object, the key whose value comes next.
    key: Option<String>,
    /// Its `name` and that string's 0-based line.
    name: Option<(String, usize)>,
    /// A table's columns and measures.
    members: Vec<(Kind, String, usize)>,
}

/// The byte past the string starting at `from` (a `"`), or the text's end.
fn string_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from.saturating_add(1);
    while let Some(&c) = bytes.get(i) {
        match c {
            b'\\' => i = i.saturating_add(2),
            b'"' => return i.saturating_add(1),
            _ => i = i.saturating_add(1),
        }
    }
    bytes.len()
}

/// The tables, columns, measures and functions of a `model.bim` text, with their lines.
pub fn places(text: &str) -> Vec<Place> {
    let lines: Vec<&str> = text.split('\n').collect();
    let place = |kind, table: &str, name: &str, line: usize| {
        let l = lines.get(line).copied().unwrap_or("").trim_end_matches('\r');
        let units = |s: &str| s.chars().map(char::len_utf16).sum::<usize>();
        let lead = l.len().saturating_sub(l.trim_start().len());
        Place {
            kind,
            table: table.to_string(),
            name: name.to_string(),
            file: FILE.to_string(),
            line: line.saturating_add(1),
            start: units(l.get(..lead).unwrap_or("")),
            end: units(l),
        }
    };
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut line = 0usize;
    let mut i = 0usize;
    while let Some(&c) = bytes.get(i) {
        match c {
            b'\n' => line = line.saturating_add(1),
            b'{' | b'[' => {
                if stack.len() >= MAX_DEPTH {
                    return out;
                }
                let label = stack.last_mut().and_then(|f| f.key.take()).unwrap_or_default();
                stack.push(Frame {
                    object: c == b'{',
                    label,
                    ..Frame::default()
                });
            }
            b'}' | b']' => {
                let Some(closed) = stack.pop() else {
                    return out;
                };
                let labels: Vec<&str> = stack.iter().map(|f| f.label.as_str()).collect();
                match (labels.as_slice(), closed.name) {
                    // {"model": {"tables": [ … ]}}
                    ([_, "model", "tables"], Some((name, at))) => {
                        out.push(place(Kind::Table, &name, &name, at));
                        for (kind, member, at) in &closed.members {
                            out.push(place(*kind, &name, member, *at));
                        }
                    }
                    ([_, "model", "functions"], Some((name, at))) => {
                        out.push(place(Kind::Function, "", &name, at));
                    }
                    ([_, "model", "tables", _, list], Some((name, at))) => {
                        let kind = match *list {
                            "columns" => Kind::Column,
                            "measures" => Kind::Measure,
                            _ => {
                                i = i.saturating_add(1);
                                continue;
                            }
                        };
                        // the table is under the list
                        if let Some(table) = stack.len().checked_sub(2).and_then(|k| stack.get_mut(k)) {
                            table.members.push((kind, name, at));
                        }
                    }
                    _ => {}
                }
            }
            b'"' => {
                let end = string_end(bytes, i);
                if let Some(f) = stack.last_mut().filter(|f| f.object) {
                    let value = || {
                        text.get(i..end)
                            .and_then(|s| serde_json::from_str::<String>(s).ok())
                    };
                    match f.key.as_deref() {
                        None => f.key = value(),
                        Some("name") => {
                            f.name = value().map(|v| (v, line));
                        }
                        Some(_) => {}
                    }
                }
                i = end;
                continue;
            }
            b',' => {
                if let Some(f) = stack.last_mut() {
                    f.key = None;
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    out
}

/// Where `bicraft_tmsl::read` fails on `text`, with its message; `None` when it reads.
pub fn error_of(text: &str) -> Option<(Pos, String)> {
    let e = bicraft_tmsl::read(text).err()?;
    let at = match &e {
        bicraft_tmsl::Error::Json(j) => {
            // the reader skips a byte-order mark: its columns do not count it
            let line = j.line().saturating_sub(1);
            let bom = if line == 0 {
                text.len()
                    .saturating_sub(text.trim_start_matches('\u{feff}').len())
            } else {
                0
            };
            let byte = position::line_start(text, line)
                .saturating_add(bom)
                .saturating_add(j.column().saturating_sub(1));
            position::position(text, byte)
        }
        bicraft_tmsl::Error::Shape(_) => Pos::default(),
    };
    Some((at, e.to_string()))
}
