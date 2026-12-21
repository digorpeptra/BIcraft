//! Positions in a document: the protocol's (line, UTF-16 code unit) pairs, the byte offsets the
//! DAX checks give, the character offsets and 1-based character columns the M and TMDL checks
//! give, and the edits a client sends. Any position, inside or past the text, maps to a valid
//! offset; nothing here can panic.
//! Role: convert text (cli)

use serde_json::{Value, json};

/// A protocol position: 0-based line and UTF-16 code unit in that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub line: usize,
    pub character: usize,
}

impl Pos {
    pub fn json(self) -> Value {
        json!({"line": self.line, "character": self.character})
    }

    /// `{line, character}` from a request's params.
    pub fn from_json(v: Option<&Value>) -> Option<Pos> {
        let v = v?;
        let n = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        Some(Pos {
            line: n("line")?,
            character: n("character")?,
        })
    }
}

/// `{start, end}` of a protocol range.
pub fn range(start: Pos, end: Pos) -> Value {
    json!({"start": start.json(), "end": end.json()})
}

/// The byte where line `line` (0-based) starts; the text's end past its last line.
pub fn line_start(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n')
        .nth(line.saturating_sub(1))
        .map_or(text.len(), |(i, _)| i.saturating_add(1))
}

/// Line `line` (0-based) without its line break.
pub fn line_text(text: &str, line: usize) -> &str {
    let start = line_start(text, line);
    let rest = text.get(start..).unwrap_or("");
    let end = rest.find('\n').unwrap_or(rest.len());
    let l = rest.get(..end).unwrap_or("");
    l.strip_suffix('\r').unwrap_or(l)
}

/// The byte offset of a protocol position (clamped to its line's end, and to the text's end).
pub fn offset(text: &str, pos: Pos) -> usize {
    let start = line_start(text, pos.line);
    let line = line_text(text, pos.line);
    let mut units = 0usize;
    for (i, c) in line.char_indices() {
        if units >= pos.character {
            return start.saturating_add(i);
        }
        units = units.saturating_add(c.len_utf16());
    }
    start.saturating_add(line.len())
}

/// The protocol position of byte `at` (a byte inside a character counts as its start).
pub fn position(text: &str, at: usize) -> Pos {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at = at.saturating_sub(1);
    }
    let before = text.get(..at).unwrap_or("");
    let line = before.matches('\n').count();
    let start = before.rfind('\n').map_or(0, |i| i.saturating_add(1));
    let character = before
        .get(start..)
        .map_or(0, |s| s.chars().map(char::len_utf16).sum());
    Pos { line, character }
}

/// The UTF-16 position of character index `chars` (0-based) in line `line` (0-based).
pub fn char_in_line(text: &str, line: usize, chars: usize) -> Pos {
    let character = line_text(text, line)
        .chars()
        .take(chars)
        .map(char::len_utf16)
        .sum();
    Pos { line, character }
}

/// The end of line `line` (0-based), as a protocol position.
pub fn line_end(text: &str, line: usize) -> Pos {
    Pos {
        line,
        character: line_text(text, line).chars().map(char::len_utf16).sum(),
    }
}

/// The byte offset of character index `chars` of `text`.
pub fn byte_of_char(text: &str, chars: usize) -> usize {
    bicraft_daxlang::byte_of_char(text, chars)
}

/// The character index of byte `at` of `text`.
pub fn char_of_byte(text: &str, at: usize) -> usize {
    bicraft_daxlang::char_of_byte(text, at)
}

/// Applies one `contentChanges` entry: a `range` with its `text`, or the whole new `text`.
/// `None` when the entry has no text.
pub fn apply_change(text: &str, change: &Value) -> Option<String> {
    let new = change.get("text")?.as_str()?;
    let Some(r) = change.get("range") else {
        return Some(new.to_string());
    };
    let start = offset(text, Pos::from_json(r.get("start"))?);
    let end = offset(text, Pos::from_json(r.get("end"))?).max(start);
    let mut out = String::with_capacity(text.len().saturating_add(new.len()));
    out.push_str(text.get(..start)?);
    out.push_str(new);
    out.push_str(text.get(end..)?);
    Some(out)
}
