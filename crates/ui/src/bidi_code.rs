//! The parts of a formula or a script that are read in their own direction: its strings, its names
//! and its comments. Everything else (operators, brackets, commas) stays from left to right, so a
//! formula with Hebrew or Arabic names never looks reordered ([`crate::bidi`]).
//!
//! Role: find text (egui)

use std::ops::Range;

use bicraft_render::bidi::{self, Run};
use egui::FontFamily;
use egui::epaint::text::{LayoutJob, LayoutSection};

/// How the text of an editor is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    /// DAX, TMDL and the like: `'a table'`, `[a column]`, `"a string"`.
    Dax,
    /// Power Query: `[…]` may hold a record as well as a field, and `'` quotes nothing.
    M,
}

impl Code {
    /// The language of a text that is shown, not edited: the app writes its formulas and its scripts in the
    /// monospace face, and nothing else with letters to put in order.
    pub(crate) fn shown(job: &LayoutJob) -> Option<Code> {
        let mono = |s: &LayoutSection| s.format.font_id.family == FontFamily::Monospace;
        if job.sections.is_empty() || !job.sections.iter().all(mono) {
            return None;
        }
        let text = job.text.trim_start();
        let query = text.starts_with("let ") || text.starts_with("let\n") || text.contains("#\"");
        Some(if query || text.contains("=>") {
            Code::M
        } else {
            Code::Dax
        })
    }
}

/// The bytes of `text` in a string, a name or a comment written with Hebrew or Arabic letters,
/// without its quotes or brackets, each within one line; in order.
pub(crate) fn isolates(text: &str, code: Code) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut add = |range: Range<usize>| {
        let mut start = range.start;
        for line in text.get(range).unwrap_or("").split('\n') {
            if bidi::reorders(line) {
                out.push(start..start + line.len());
            }
            start += line.len() + 1;
        }
    };
    let mut at = 0;
    while let Some(rest) = text.get(at..)
        && let Some(c) = rest.chars().next()
    {
        let line = rest.find('\n').unwrap_or(rest.len());
        if rest.starts_with("//") || (code == Code::Dax && rest.starts_with("--")) {
            // its marks and the spaces after them stay at its left
            let comment = rest.trim_start_matches(c);
            let mark = rest.len() - comment.trim_start_matches(' ').len();
            add(at + mark..at + line.max(mark));
            at += line.max(mark);
        } else if let Some(body) = rest.strip_prefix("/*") {
            let len = body.find("*/").unwrap_or(body.len());
            add(at + 2..at + 2 + len);
            at += (2 + len + 2).min(rest.len());
        } else if let Some(len) = quoted(rest, c, line, code) {
            let end = at + 1 + len;
            add(at + 1..end);
            // past the closing mark, when it is closed
            at = (end + 1).min(text.len());
            if !text.is_char_boundary(at) {
                at = end;
            }
        } else if word(c) {
            let len = rest.find(|c| !word(c)).unwrap_or(rest.len());
            add(at..at + len);
            at += len;
        } else {
            at += c.len_utf8();
        }
    }
    out
}

/// Whether `c` belongs to a name written without quotes.
fn word(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || (!c.is_ascii() && (bidi::follows(c) || bidi::reorders(c.encode_utf8(&mut [0; 4]))))
}

/// The length of what the quote or bracket `open` that starts `rest` holds, if it opens a string or
/// a name; `line` is the length of the line.
fn quoted(rest: &str, open: char, line: usize, code: Code) -> Option<usize> {
    let close = match open {
        '"' => '"',
        '\'' if code == Code::Dax => '\'',
        '[' => ']',
        _ => return None,
    };
    let body = rest.get(1..)?;
    let mut chars = body.char_indices().peekable();
    let mut end = None;
    while let Some((i, c)) = chars.next() {
        if open != '"' && i + 1 >= line {
            break;
        }
        // a closing mark written twice is one of the text's
        if c == close && chars.next_if(|n| n.1 == close).is_none() {
            end = Some(i);
            break;
        }
    }
    match end {
        // a string being typed runs to the end of its line
        None if open == '"' => Some(line.saturating_sub(1)),
        None => None,
        Some(len) => {
            let held = body.get(..len)?;
            let name = open != '['
                || !(held.contains('"') || (code == Code::M && held.contains(['=', ',', '[', '(', '{'])));
            name.then_some(len)
        }
    }
}

/// The runs of line `line` of `text` from left to right, `isolates` being those of the whole text;
/// their bytes are counted from the line's start.
pub(crate) fn runs(text: &str, line: Range<usize>, isolates: &[Range<usize>]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut at = line.start;
    let plain = |from: usize, to: usize| Run {
        range: from - line.start..to - line.start,
        right_to_left: false,
    };
    let first = isolates.partition_point(|i| i.end <= line.start);
    for i in isolates.get(first..).unwrap_or_default() {
        let (start, end) = (i.start.max(at), i.end.min(line.end));
        if start >= end {
            break;
        }
        if at < start {
            out.push(plain(at, start));
        }
        // a name cut by the end of a line keeps its direction
        let direction = text.get(i.clone()).and_then(bidi::paragraph);
        for run in bidi::visual_runs(text.get(start..end).unwrap_or(""), direction) {
            let from = start - line.start;
            out.push(Run {
                range: from + run.range.start..from + run.range.end,
                ..run
            });
        }
        at = end;
    }
    if at < line.end {
        out.push(plain(at, line.end));
    }
    out
}
