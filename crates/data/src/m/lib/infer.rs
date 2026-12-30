//! Type inference of G108's fifth lot (2026-12-02): `Text.InferNumberType` and
//! `Binary.InferContentType`. The public Power Query M reference names what each gives (a number
//! type; a record with `Content.Type`, `Content.Encoding` for text and `Csv.PotentialDelimiter`
//! for delimited text) but not the rules, so the rules below are BIcraft's own: the file
//! signatures of the formats' public specifications and a count of fields per line
//! (`docs/formats/data-sources.md`, "Added in G108").

use super::{Builtin, arg, b, culture_arg, text};
use crate::m::eval::Interp;
use crate::m::value::{Column, Facet, Kind, MType, Res, Value, err_about};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Text.InferNumberType", 1, 2, infer_number_type),
    b("Binary.InferContentType", 1, 1, infer_content_type),
];

/// `Text.InferNumberType(text, culture)`: the number type the text is written as: a trailing `%`
/// is `Percentage.Type`; a whole number written without a decimal separator or exponent that
/// fits 64 bits is `Int64.Type`; any other number is `Double.Type`. Text that is not a number in
/// the culture is a `DataFormat.Error`.
fn infer_number_type(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = text(arg(a, 0))?;
    let c = culture_arg(interp, arg(a, 1))?;
    let Some(n) = crate::m::convert::number_from_text(t, &c) else {
        return err_about(
            "DataFormat.Error",
            "We couldn't convert to Number.",
            arg(a, 0).clone(),
        );
    };
    let trimmed = t.trim();
    let facet = if trimmed.ends_with('%') {
        Facet::Percentage
    } else {
        let x = n.f();
        let written_whole = !trimmed.contains(c.decimal) && !trimmed.contains(['e', 'E']);
        if written_whole && x.fract() == 0.0 && x.abs() < i64::MAX as f64 {
            Facet::Int64
        } else {
            Facet::Double
        }
    };
    Ok(Value::ty(MType::facet(Kind::Number, facet)))
}

/// How many leading bytes are looked at.
const SNIFF: usize = 64 * 1024;
/// How many lines decide whether text is delimited.
const LINES: usize = 50;

/// `Binary.InferContentType(source)`: `[Content.Type = MIME type]`, plus `Content.Encoding` (a
/// code page) for text and `Csv.PotentialDelimiter` (a table of `PotentialDelimiter` and
/// `ColumnCount`, most columns first) for text whose lines all split into the same number of
/// fields (at least two) at a comma, semicolon, tab or vertical bar.
fn infer_content_type(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let bytes = super::misc::binary(arg(a, 0))?;
    let head = bytes.get(..bytes.len().min(SNIFF)).unwrap_or(&[]);
    if let Some(mime) = signature(head) {
        return Ok(Value::record(vec![("Content.Type", Value::text(mime))]));
    }
    let Some((text, code_page)) = decode(head) else {
        return Ok(Value::record(vec![(
            "Content.Type",
            Value::text("application/octet-stream"),
        )]));
    };
    let start = text.trim_start().to_ascii_lowercase();
    let start = start.get(..start.len().min(512)).unwrap_or("");
    let encoding = ("Content.Encoding", Value::num(code_page));
    let simple = |mime: &str| Value::record(vec![("Content.Type", Value::text(mime)), encoding.clone()]);
    if start.starts_with("<!doctype html") || start.starts_with("<html") {
        return Ok(simple("text/html"));
    }
    if start.starts_with('<') {
        return Ok(simple("text/xml"));
    }
    if (start.starts_with('{') || start.starts_with('['))
        && crate::m::json::parse(&text, 256, interp.limits.max_rows).is_ok()
    {
        return Ok(simple("application/json"));
    }
    let delimiters = delimiters(interp, &text, bytes.len() > head.len())?;
    if delimiters.is_empty() {
        return Ok(simple("text/plain"));
    }
    let columns = vec![
        Column {
            name: "PotentialDelimiter".into(),
            ty: MType::prim(Kind::Text),
        },
        Column {
            name: "ColumnCount".into(),
            ty: MType::facet(Kind::Number, Facet::Int64),
        },
    ];
    let rows = delimiters
        .into_iter()
        .map(|(d, n)| vec![Value::text(d.to_string()), Value::num(n as f64)])
        .collect();
    let table = super::table::make(interp, columns, rows)?;
    Ok(Value::record(vec![
        ("Content.Type", Value::text("text/csv")),
        encoding,
        ("Csv.PotentialDelimiter", table),
    ]))
}

/// The MIME type of a binary format recognised by its leading bytes.
fn signature(b: &[u8]) -> Option<&'static str> {
    let starts = |p: &[u8]| b.starts_with(p);
    if starts(b"%PDF-") {
        return Some("application/pdf");
    }
    if starts(b"PK\x03\x04") {
        // an Open Packaging package names its parts in the archive's local headers
        let has = |name: &[u8]| b.windows(name.len()).any(|w| w == name);
        return Some(if has(b"xl/") {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        } else if has(b"word/") {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        } else if has(b"ppt/") {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        } else {
            "application/zip"
        });
    }
    if starts(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        return Some("application/x-ole-storage");
    }
    if starts(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if starts(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return Some("image/gif");
    }
    if starts(&[0x1F, 0x8B]) {
        return Some("application/gzip");
    }
    if starts(b"PAR1") {
        return Some("application/vnd.apache.parquet");
    }
    if starts(b"SQLite format 3\0") {
        return Some("application/vnd.sqlite3");
    }
    None
}

/// The bytes as text and their code page: a byte order mark decides (UTF-8, UTF-16 little or
/// big endian), else valid UTF-8 without NUL characters is text. A sample cut inside a character
/// keeps its whole characters.
fn decode(b: &[u8]) -> Option<(String, f64)> {
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some((utf8_prefix(rest)?, 65001.0));
    }
    let utf16 = |rest: &[u8], le: bool| {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes(*c)
                } else {
                    u16::from_be_bytes(*c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        return Some((utf16(rest, true), 1200.0));
    }
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        return Some((utf16(rest, false), 1201.0));
    }
    let s = utf8_prefix(b)?;
    (!s.contains('\0')).then_some((s, 65001.0))
}

/// The bytes as UTF-8, allowing a character cut at the end of the sample.
fn utf8_prefix(b: &[u8]) -> Option<String> {
    match std::str::from_utf8(b) {
        Ok(s) => Some(s.to_string()),
        Err(e) if e.error_len().is_none() => b
            .get(..e.valid_up_to())
            .and_then(|p| std::str::from_utf8(p).ok())
            .map(str::to_string),
        Err(_) => None,
    }
}

/// The delimiters at which every line (the first [`LINES`] non-empty ones; the last one is
/// dropped when the sample was cut) splits into the same number of fields, at least two, with
/// that number. Double quotes enclose fields, `""` inside them is a quote.
fn delimiters(interp: &mut Interp, text: &str, cut: bool) -> Res<Vec<(char, usize)>> {
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(LINES + 1)
        .collect();
    if cut || lines.len() > LINES {
        lines.pop();
    }
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for d in [',', ';', '\t', '|'] {
        let mut count = None;
        let mut same = true;
        for l in &lines {
            interp.tick(1)?;
            let n = fields(l, d);
            match count {
                None => count = Some(n),
                Some(c) if c == n => {}
                Some(_) => {
                    same = false;
                    break;
                }
            }
        }
        if same && let Some(n) = count.filter(|n| *n >= 2) {
            out.push((d, n));
        }
    }
    out.sort_by_key(|d| std::cmp::Reverse(d.1));
    Ok(out)
}

fn fields(line: &str, d: char) -> usize {
    let mut n = 1;
    let mut quoted = false;
    for c in line.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if c == d && !quoted {
            n += 1;
        }
    }
    n
}
