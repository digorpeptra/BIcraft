//! Source maps: where each piece of a written script comes from, followed back through the texts
//! written on the way (TypeScript → JavaScript → the bundle → the minified bundle) to the
//! project's own files, and written as a version 3 source map (ECMA-426).
//!
//! Lines and columns count from 0, columns in UTF-16 code units, as the format asks.
//!
//! Role: map source-code

use std::collections::BTreeMap;

use serde_json::json;
use swc_common::sync::Lrc;
use swc_common::{BytePos, FileName, LineCol, SourceFile, SourceMap};

/// A place of a written text and the place of a project file it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point {
    pub line: u32,
    pub col: u32,
    /// The project file: its number in [`Sources`].
    pub src: u32,
    pub src_line: u32,
    pub src_col: u32,
}

/// Written text with its points, in order (none when no source map is asked for).
#[derive(Debug, Clone, Default)]
pub(crate) struct Piece {
    pub text: String,
    pub points: Vec<Point>,
}

/// Where a text the compiler reads comes from.
enum From {
    /// It is a project file (its number), or an unchanged copy of one.
    File(u32),
    /// It was written from project files.
    Points(Vec<Point>),
}

/// The project files of a source map, and the texts written on the way to the script, by the
/// name they have in swc's own map.
#[derive(Default)]
pub(crate) struct Sources {
    files: Vec<(String, String)>,
    from: BTreeMap<String, From>,
}

impl Sources {
    /// Adds project file `name` with its text; returns its number.
    pub(crate) fn add(&mut self, name: &str, text: &str) -> u32 {
        let n = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
        self.files.push((name.to_string(), text.to_string()));
        self.from.insert(name.to_string(), From::File(n));
        n
    }

    /// Says that the text swc knows as `copy` is the project file `name` unchanged.
    pub(crate) fn copied(&mut self, copy: &str, name: &str) {
        if let Some(From::File(n)) = self.from.get(name) {
            let n = *n;
            self.from.insert(copy.to_string(), From::File(n));
        }
    }

    /// Says where the text swc knows as `name` comes from.
    pub(crate) fn written(&mut self, name: &str, points: Vec<Point>) {
        self.from.insert(name.to_string(), From::Points(points));
    }

    /// The points of a text the code writer wrote, from its marks (a place read by swc, the place
    /// it was written at).
    pub(crate) fn trace(&self, cm: &SourceMap, marks: &[(BytePos, LineCol)]) -> Vec<Point> {
        let mut files: Vec<Lrc<SourceFile>> = cm.files().iter().cloned().collect();
        files.sort_by_key(|f| f.start_pos);
        let mut order: Vec<usize> = (0..marks.len()).collect();
        order.sort_by_key(|&i| marks.get(i).map(|m| m.0));
        let mut found: Vec<Option<(u32, u32, u32)>> = vec![None; marks.len()];
        let mut files = files.iter().peekable();
        let mut walk: Option<Walk<'_>> = None;
        // each text is read once, forwards: the marks are taken in its order
        for i in order {
            let Some((pos, _)) = marks.get(i).copied() else {
                continue;
            };
            while files.peek().is_some_and(|f| f.start_pos <= pos) {
                walk = files.next().map(Walk::new);
            }
            let Some(w) = walk.as_mut().filter(|w| pos <= w.file.end_pos) else {
                continue;
            };
            let Some((line, col)) = w.to(pos) else {
                continue;
            };
            let from = match w.file.name.as_ref() {
                FileName::Custom(name) => self.from.get(name),
                _ => None,
            };
            let at = match from {
                Some(From::File(n)) => Some((*n, line, col)),
                Some(From::Points(points)) => {
                    let after = points.partition_point(|p| (p.line, p.col) <= (line, col));
                    after
                        .checked_sub(1)
                        .and_then(|k| points.get(k))
                        .filter(|p| p.line == line)
                        .map(|p| (p.src, p.src_line, p.src_col))
                }
                None => None,
            };
            if let Some(slot) = found.get_mut(i) {
                *slot = at;
            }
        }
        let mut out: Vec<Point> = Vec::with_capacity(marks.len());
        for ((_, to), from) in marks.iter().zip(found) {
            let Some((src, src_line, src_col)) = from else {
                continue;
            };
            let point = Point {
                line: to.line,
                col: to.col,
                src,
                src_line,
                src_col,
            };
            // of two marks at one place, the end of a word and the start of the next, the start
            if out
                .last()
                .is_some_and(|p| (p.line, p.col) == (point.line, point.col))
            {
                out.pop();
            }
            let same = out.last().is_some_and(|p| {
                p.line == point.line && (p.src, p.src_line, p.src_col) == (src, src_line, src_col)
            });
            if !same {
                out.push(point);
            }
        }
        out
    }

    /// The version 3 source map of a script with `points`, holding the sources' text.
    pub(crate) fn json(&self, points: &[Point]) -> String {
        let names: Vec<&str> = self.files.iter().map(|(n, _)| n.as_str()).collect();
        let texts: Vec<&str> = self.files.iter().map(|(_, t)| t.as_str()).collect();
        json!({
            "version": 3,
            "sources": names,
            "sourcesContent": texts,
            "names": [],
            "mappings": mappings(points),
        })
        .to_string()
    }
}

/// A text read forwards, counting its lines and columns.
struct Walk<'a> {
    file: &'a SourceFile,
    offset: usize,
    line: u32,
    col: u32,
}

impl<'a> Walk<'a> {
    fn new(file: &'a Lrc<SourceFile>) -> Self {
        Self {
            file,
            offset: 0,
            line: 0,
            col: 0,
        }
    }

    /// The line and column of `pos`, which is never before the last one asked for.
    fn to(&mut self, pos: BytePos) -> Option<(u32, u32)> {
        let offset = usize::try_from(pos.0.checked_sub(self.file.start_pos.0)?).ok()?;
        let text: &str = &self.file.src;
        let passed = text.get(self.offset..offset)?;
        let mut after = text.get(self.offset..)?.chars();
        for c in passed.chars() {
            after.next();
            if c == '\n' || (c == '\r' && after.as_str().as_bytes().first() != Some(&b'\n')) {
                self.line = self.line.saturating_add(1);
                self.col = 0;
            } else {
                let width = u32::try_from(c.len_utf16()).unwrap_or(1);
                self.col = self.col.saturating_add(width);
            }
        }
        self.offset = offset;
        Some((self.line, self.col))
    }
}

/// How many lines `text` ends (`\n`, `\r\n` or a lone `\r`).
pub(crate) fn line_ends(text: &str) -> u32 {
    let b = text.as_bytes();
    let n = b
        .iter()
        .enumerate()
        .filter(|(i, c)| **c == b'\n' || (**c == b'\r' && b.get(i.saturating_add(1)) != Some(&b'\n')))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The points of a text that is project file `src` unchanged: one per line.
pub(crate) fn line_by_line(text: &str, src: u32) -> Vec<Point> {
    (0..=line_ends(text))
        .map(|line| Point {
            line,
            col: 0,
            src,
            src_line: line,
            src_col: 0,
        })
        .collect()
}

/// The `mappings` text: lines separated by `;`, the segments of a line by `,`, each segment the
/// differences from the one before it (ECMA-426, "Mappings structure").
fn mappings(points: &[Point]) -> String {
    let mut out = String::new();
    let (mut line, mut col) = (0u32, 0i64);
    let (mut src, mut src_line, mut src_col) = (0i64, 0i64, 0i64);
    let mut first = true;
    for p in points {
        while line < p.line {
            out.push(';');
            line = line.saturating_add(1);
            col = 0;
            first = true;
        }
        if !first {
            out.push(',');
        }
        first = false;
        for (now, before) in [
            (i64::from(p.col), &mut col),
            (i64::from(p.src), &mut src),
            (i64::from(p.src_line), &mut src_line),
            (i64::from(p.src_col), &mut src_col),
        ] {
            vlq(now.saturating_sub(*before), &mut out);
            *before = now;
        }
    }
    out
}

/// One number as base64 digits of five bits each, the lowest first, the sign in the lowest bit
/// (ECMA-426, "Base64 VLQ").
fn vlq(n: i64, out: &mut String) {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut left = (n.unsigned_abs() << 1) | u64::from(n < 0);
    loop {
        let mut digit = left & 31;
        left >>= 5;
        if left > 0 {
            digit |= 32;
        }
        let at = usize::try_from(digit).unwrap_or(0);
        out.push(char::from(DIGITS.get(at).copied().unwrap_or(b'A')));
        if left == 0 {
            return;
        }
    }
}
