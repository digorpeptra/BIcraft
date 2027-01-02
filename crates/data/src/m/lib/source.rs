//! Local file formats: `Csv.Document`, `Json.Document`, `Excel.Workbook` (file access itself
//! is in [`super::files`]).
//!
//! Role: parse csv json excel

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::csv_forms::{self, Ends, Form};
use super::misc::{Split, binary, decode, positions};
use super::{Builtin, arg, b, conv_err, names, opt_number};
use crate::codepage;
use crate::csvscan::{self, Dialect, Quoting, Rec, Scan, Stop};
use crate::m::cols::{Cells, Col, Rows, moved, span};
use crate::m::convert::CultureInfo;
use crate::m::eval::Interp;
use crate::m::lib::table::{make, promote_all};
use crate::m::value::{Column, MError, MType, Native, Res, Value, err, expr_err, fatal};
use crate::m::workbooks::{self, Held, Wrong};
use crate::m::xml::{self, Event};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Csv.Document", 1, 5, csv_document),
    b("Json.Document", 1, 2, json_document),
    b("Excel.Workbook", 1, 3, excel_workbook),
];

/// Text of a `binary` or `text` source.
pub(crate) fn source_text(interp: &Interp, v: &Value, encoding: Option<f64>) -> Res<String> {
    let s = match v {
        Value::Text(t) => t.to_string(),
        Value::Binary(_) => decode(&binary(v)?, encoding)?,
        other => return conv_err(other, "Binary"),
    };
    if s.len() > interp.limits.max_bytes {
        return fatal(crate::Error::LimitExceeded(format!(
            "source text is larger than {} bytes",
            interp.limits.max_bytes
        )));
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// CSV.

/// Where the fields of a record end.
enum Fields {
    /// At any of these texts, the first of the list that is there.
    Delimiters(Vec<Rc<str>>),
    /// At a run of white space.
    Whitespace,
    /// Before the characters at these positions ([`Native::SplitByPositions`]).
    Positions(Native),
}

impl Fields {
    /// The `delimiter` argument of `Csv.Document`.
    fn of(interp: &Interp, v: &Value) -> Res<Self> {
        Ok(match v {
            Value::Null => Self::Delimiters(vec![",".into()]),
            Value::Text(t) if t.is_empty() => Self::Whitespace,
            Value::Text(t) => Self::Delimiters(vec![Rc::clone(t)]),
            Value::List(l) => match l.first() {
                Some(Value::Number(_)) => {
                    // a field per position in every record
                    crate::m::lib::table::column_count_arg(interp, &Value::num(l.len() as f64))?;
                    Self::Positions(Native::SplitByPositions(Rc::new(positions(v)?), false))
                }
                Some(_) => {
                    let texts = names(v)?;
                    if texts.iter().any(|t| t.is_empty()) {
                        return expr_err("A delimiter in a list can't be an empty text.");
                    }
                    Self::Delimiters(texts)
                }
                None => return expr_err("The list of delimiters is empty."),
            },
            other => return conv_err(other, "Text"),
        })
    }

    /// The only delimiter, when there is one.
    fn delimiter(&self) -> Option<&str> {
        match self {
            Self::Delimiters(ds) => match ds.as_slice() {
                [d] => Some(d),
                _ => None,
            },
            _ => None,
        }
    }

    /// The text after the delimiter `rest` starts with.
    fn after<'t>(&self, rest: &'t str) -> Option<&'t str> {
        match self {
            Self::Delimiters(ds) => ds.iter().find_map(|d| rest.strip_prefix(&**d)),
            Self::Whitespace => {
                let space = |c: char| c.is_whitespace() && c != '\r' && c != '\n';
                rest.starts_with(space).then(|| rest.trim_start_matches(space))
            }
            Self::Positions(_) => None,
        }
    }
}

/// How `Csv.Document` reads records.
struct CsvRules {
    fields: Fields,
    /// `QuoteStyle.Csv`: a line break inside quotes does not end a record.
    quotes_span_lines: bool,
    /// `CsvStyle.QuoteAlways`: a quote opens a quoted part anywhere in a field.
    quote_anywhere: bool,
}

/// The records of a text of fixed positions. The quotes stay in the fields and count as characters;
/// with `QuoteStyle.Csv` a line break after an odd number of them does not end the record.
fn fixed_records(
    interp: &mut Interp,
    t: &str,
    at: &Native,
    quotes_span_lines: bool,
    max: Option<usize>,
) -> Res<Vec<Vec<String>>> {
    let Some(split) = Split::of(at) else {
        return Ok(Vec::new());
    };
    let mut rows = Vec::new();
    let mut rest = t;
    while !rest.is_empty() && max.is_none_or(|m| rows.len() < m) {
        let mut quoted = false;
        let end = rest.find(|c| {
            quoted ^= c == '"' && quotes_span_lines;
            !quoted && matches!(c, '\r' | '\n')
        });
        let (line, after) = rest.split_at(end.unwrap_or(rest.len()));
        rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(['\r', '\n']))
            .unwrap_or("");
        let row = split.parts(line);
        interp.tick(split.steps(line).saturating_add(1 + (row.len() / 16) as u64))?;
        if let Some(longest) = row.iter().map(String::len).max() {
            interp.check_text(longest)?;
        }
        rows.push(row);
        interp.check_rows(rows.len())?;
    }
    Ok(rows)
}

/// Splits CSV text into records. A quoted field may contain delimiters, and line breaks too with
/// `QuoteStyle.Csv`; otherwise line breaks always end a record.
/// With `max`, only the first `max` records (the first rows are wanted, `eval::prefix`).
fn csv_records(interp: &mut Interp, t: &str, rules: &CsvRules, max: Option<usize>) -> Res<Vec<Vec<String>>> {
    let quotes_span_lines = rules.quotes_span_lines;
    if let Fields::Positions(at) = &rules.fields {
        return fixed_records(interp, t, at, quotes_span_lines, max);
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut rest = t;
    let mut field_start = true;
    let mut row_has_content = false;
    while !rest.is_empty() {
        if (field_start || rules.quote_anywhere) && rest.starts_with('"') {
            let mut body = rest.get(1..).unwrap_or("");
            loop {
                let stop = if quotes_span_lines {
                    body.find('"')
                } else {
                    body.find(['"', '\r', '\n'])
                };
                match stop {
                    None => {
                        field.push_str(body);
                        body = "";
                        break;
                    }
                    Some(i) => {
                        field.push_str(body.get(..i).unwrap_or(""));
                        let at = body.get(i..).unwrap_or("");
                        if !at.starts_with('"') {
                            body = at;
                            break;
                        }
                        let after = body.get(i + 1..).unwrap_or("");
                        if let Some(r) = after.strip_prefix('"') {
                            field.push('"');
                            body = r;
                        } else {
                            body = after;
                            break;
                        }
                    }
                }
                if field.len() > interp.limits.max_cell_bytes {
                    interp.check_text(field.len())?;
                }
            }
            rest = body;
            field_start = false;
            row_has_content = true;
            continue;
        }
        if let Some(after) = rules.fields.after(rest) {
            row.push(std::mem::take(&mut field));
            rest = after;
            field_start = true;
            row_has_content = true;
            continue;
        }
        if rest.starts_with('\r') || rest.starts_with('\n') {
            let skip = if rest.starts_with("\r\n") { 2 } else { 1 };
            rest = rest.get(skip..).unwrap_or("");
            row.push(std::mem::take(&mut field));
            rows.push(std::mem::take(&mut row));
            interp.tick(1)?;
            interp.check_rows(rows.len())?;
            if max.is_some_and(|m| rows.len() >= m) {
                return Ok(rows);
            }
            field_start = true;
            row_has_content = false;
            continue;
        }
        let mut chars = rest.chars();
        if let Some(c) = chars.next() {
            field.push(c);
        }
        rest = chars.as_str();
        field_start = false;
        row_has_content = true;
        if field.len() > interp.limits.max_cell_bytes {
            interp.check_text(field.len())?;
        }
    }
    if row_has_content || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

/// Bytes of a file read first for its first records, then four times more each time.
const FIRST_READ: usize = 64 << 10;

/// The first `n` records of a file not read yet (`Csv.Document` under `Table.FirstN`,
/// `eval::prefix`): the start of the file only, read in growing prefixes cut at a line feed
/// (never inside a character of UTF-8 or a single-byte code page) until it holds `n` whole
/// records. Text that needs more than [`crate::Limits::max_bytes`], and UTF-16 files, are read
/// whole as before, under that cap.
fn first_records(
    interp: &mut Interp,
    bin: &Rc<crate::m::value::Bin>,
    encoding: Option<f64>,
    rules: &CsvRules,
    n: usize,
) -> Res<Vec<Vec<String>>> {
    let max = interp.limits.max_bytes;
    // as `csv_records` with a count: at least the first record, which gives the width
    let n = n.max(1);
    let page = encoding.map(|c| c as i64);
    let byte_wise = page.is_none_or(|p| p == 65001 || codepage::one_byte(p));
    let mut size = FIRST_READ.min(max);
    if byte_wise {
        loop {
            let (bytes, whole) = bin.head(size)?;
            if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
                break;
            }
            if whole {
                let text = decode(&bytes, encoding)?;
                return csv_records(interp, &text, rules, Some(n));
            }
            let cut = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            let text = decode(bytes.get(..cut).unwrap_or_default(), encoding)?;
            // one record more than wanted: the last one may be cut inside a quoted line break
            let mut records = csv_records(interp, &text, rules, Some(n.saturating_add(1)))?;
            if records.len() > n {
                records.truncate(n);
                return Ok(records);
            }
            if size >= max {
                break;
            }
            size = size.saturating_mul(4).min(max);
        }
    }
    let src = source_text(interp, &Value::Binary(Rc::clone(bin)), encoding)?;
    csv_records(interp, &src, rules, Some(n))
}

fn csv_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    csv_of(interp, a, None)
}

/// `Csv.Document` of `text` in the place of its first argument.
pub(crate) fn csv_of(interp: &mut Interp, a: &[Value], text: Option<String>) -> Res<Value> {
    let mut columns = arg(a, 1).clone();
    let mut delimiter = arg(a, 2).clone();
    let mut extra = opt_number(arg(a, 3))?;
    let mut encoding = opt_number(arg(a, 4))?;
    let mut quote_style = 1.0;
    let mut quote_anywhere = false;
    if let Value::Record(r) = arg(a, 1) {
        columns = r.get("Columns").cloned().unwrap_or(Value::Null);
        delimiter = r.get("Delimiter").cloned().unwrap_or(Value::Null);
        if let Some(e) = r.get("ExtraValues") {
            extra = opt_number(e)?;
        }
        if let Some(e) = r.get("Encoding") {
            encoding = opt_number(e)?;
        }
        if let Some(q) = r.get("QuoteStyle") {
            quote_style = opt_number(q)?.unwrap_or(1.0);
        }
        if let Some(s) = r.get("CsvStyle") {
            quote_anywhere = match opt_number(s)? {
                None => false,
                Some(n) if n == 0.0 || n == 1.0 => n == 1.0,
                Some(n) => return expr_err(format!("The value {n} is not a CsvStyle.")),
            };
        }
    }
    let rules = CsvRules {
        fields: Fields::of(interp, &delimiter)?,
        quotes_span_lines: quote_style == 1.0,
        quote_anywhere,
    };
    let max = interp.row_hint.take();
    let records = match (max, arg(a, 0)) {
        (Some(n), Value::Binary(bin)) if text.is_none() && bin.unread().is_some() => {
            first_records(interp, bin, encoding, &rules, n)?
        }
        (_, v) => {
            let mut src = match text {
                Some(text) => text,
                None => source_text(interp, v, encoding)?,
            };
            if max.is_none()
                && !interp.by_rows
                && !quote_anywhere
                && let Some(delim) = rules.fields.delimiter()
            {
                let quoting = if rules.quotes_span_lines {
                    Quoting::MCsv
                } else {
                    Quoting::MNone
                };
                match csv_columns(interp, src, delim, quoting, &columns, extra)? {
                    Ok(table) => return Ok(table),
                    Err(text) => src = text,
                }
            } else if max.is_none() && !interp.by_rows {
                match odd_columns(interp, src, &rules, &columns, extra)? {
                    Ok(table) => return Ok(table),
                    Err(text) => src = text,
                }
            }
            csv_records(interp, &src, &rules, max)?
        }
    };
    let cols = csv_header(interp, &columns, records.first().map_or(0, Vec::len))?;
    let w = cols.len();
    let mut rows = Vec::with_capacity(records.len());
    for (i, r) in records.into_iter().enumerate() {
        interp.tick(1)?;
        let mut row: Vec<Value> = Vec::with_capacity(w);
        let n = r.len();
        let mut fields = r.into_iter().map(Value::text);
        if let (Some(0), Some(last)) = (extra.map(|e| e as i64), w.checked_sub(1))
            && n > last
        {
            // `ExtraValues.List`: the last column holds a list of the fields from there on
            row.extend(fields.by_ref().take(last));
            row.push(Value::list(fields.collect()));
        } else {
            row.extend(fields.take(w));
        }
        if n > w && extra.map(|e| e as i64) == Some(1) {
            let e = Value::Error(Rc::new(MError {
                reason: "Expression.Error".into(),
                message: format!(
                    "There were more columns in the result than expected (row {}).",
                    i + 1
                ),
                detail: Value::Null,
                parameters: Value::Null,
                code: Value::Null,
                view: false,
                file: None,
                described: false,
            }));
            if let Some(last) = row.last_mut() {
                *last = e;
            }
        }
        // Missing fields of a short record are empty texts, as in Desktop (`tests_desktop`).
        row.resize(w, Value::text(""));
        rows.push(row);
    }
    make(interp, cols, rows)
}

/// The columns of `Csv.Document`, by its `columns` option; `first`: the first record's width.
fn csv_header(interp: &Interp, columns: &Value, first: usize) -> Res<Vec<Column>> {
    Ok(match columns {
        Value::Null => {
            // Without `Columns`, the first record gives the width (as Desktop does).
            crate::m::lib::table::column_count_arg(interp, &Value::num(first as f64))?;
            default_cols(first)
        }
        Value::Number(_) => default_cols(crate::m::lib::table::column_count_arg(interp, columns)?),
        Value::List(_) => names(columns)?
            .into_iter()
            .map(|n| Column {
                name: n,
                ty: MType::any(),
            })
            .collect(),
        Value::Type(t) => match &t.fields {
            Some(f) => f
                .iter()
                .map(|(n, ty)| Column {
                    name: n.clone(),
                    ty: ty.clone(),
                })
                .collect(),
            None => return expr_err("A table type was expected for the columns."),
        },
        other => return conv_err(other, "Number"),
    })
}

/// `Csv.Document` of the whole of `src`, its records found in parallel ([`csvscan`]) and its
/// columns slices of the text; the text back for [`csv_records`] when a record, an option or a
/// limit needs it.
fn csv_columns(
    interp: &mut Interp,
    src: String,
    delim: &str,
    quoting: Quoting,
    columns: &Value,
    extra: Option<f64>,
) -> Res<Result<Value, String>> {
    if !Dialect::valid_delim(delim.as_bytes()) || extra.is_some_and(|e| e as i64 == 0) {
        return Ok(Err(src));
    }
    let d = Dialect {
        quoting,
        delim: delim.as_bytes(),
        max_cell: interp.limits.max_cell_bytes,
        max_fields: usize::MAX,
    };
    let mut first = Rec::new();
    let Scan::Record(_) = csvscan::scan(&src, 0, true, &d, 0, &mut first) else {
        return Ok(Err(src));
    };
    let Ok(cols) = csv_header(interp, columns, first.count()) else {
        return Ok(Err(src));
    };
    let width = cols.len();
    let work = |from: usize, nominal_end: usize| {
        let init = || Part::new(width);
        csvscan::parse_chunk(&src, from, nominal_end, true, &d, width, init, |p, rec| {
            p.record(rec.count(), rec.terminated(), |i| rec.place(i))
        })
    };
    let parts = csvscan::run_region(&src, 0, csvscan::threads(), &work);
    if !parts.last().is_some_and(|p| p.stop == Stop::End) {
        return Ok(Err(src));
    }
    let parts = parts.into_iter().map(|p| p.out).collect();
    put_together(interp, src, parts, cols, extra)
}

/// The records of a part of a text: each column's fields, placed in the text or (`rewritten`) in `text`.
pub(super) struct Part {
    cols: Vec<Vec<u64>>,
    rewritten: Vec<(usize, usize)>,
    text: String,
    steps: u64,
    wide: bool,
}

impl Part {
    pub(super) fn new(width: usize) -> Self {
        Self {
            cols: vec![Vec::new(); width],
            rewritten: Vec::new(),
            text: String::new(),
            steps: 0,
            wide: false,
        }
    }

    /// Adds a record of `count` fields, a line break ending it or not: `field` gives the place in the text of each or, when it
    /// is not there as it reads, its text. Whether it can be held.
    pub(super) fn record<'f>(
        &mut self,
        count: usize,
        broken: bool,
        mut field: impl FnMut(usize) -> Option<Result<std::ops::Range<usize>, &'f str>>,
    ) -> bool {
        self.wide |= count > self.cols.len();
        // the record and, when a line break ends it, reading it
        self.steps += 1 + u64::from(broken);
        for (i, col) in self.cols.iter_mut().enumerate() {
            let bits = match field(i) {
                Some(Ok(r)) => span(r.start, r.len()),
                Some(Err(s)) => {
                    self.rewritten.push((i, col.len()));
                    self.text.push_str(s);
                    span(self.text.len() - s.len(), s.len())
                }
                // missing fields of a short record are empty texts
                None => span(0, 0),
            };
            match bits {
                Some(bits) => col.push(bits),
                None => return false,
            }
        }
        true
    }
}

/// The records of the parts of `src` one after the other, as the columns `cols`; the text back for [`csv_records`] when a record is
/// too wide or there are too many.
fn put_together(
    interp: &mut Interp,
    src: String,
    parts: Vec<Part>,
    cols: Vec<Column>,
    extra: Option<f64>,
) -> Res<Result<Value, String>> {
    let width = cols.len();
    let rows = parts
        .iter()
        .map(|p| p.cols.first().map_or(0, Vec::len))
        .sum::<usize>();
    let wide = extra.is_some_and(|e| e as i64 == 1) && parts.iter().any(|p| p.wide);
    if wide || width == 0 || rows > interp.limits.max_rows {
        return Ok(Err(src));
    }
    interp.tick(parts.iter().map(|p| p.steps).sum())?;
    let mut text = src;
    let mut out: Vec<Vec<u64>> = (0..width).map(|_| Vec::with_capacity(rows)).collect();
    for mut p in parts {
        for (col, row) in p.rewritten {
            if let Some(bits) = p.cols.get_mut(col).and_then(|c| c.get_mut(row)) {
                *bits = moved(*bits, text.len());
            }
        }
        text.push_str(&p.text);
        for (all, part) in out.iter_mut().zip(p.cols) {
            all.extend_from_slice(&part);
        }
    }
    let text = Arc::new(text);
    let made = out
        .into_iter()
        .map(|bits| Rc::new(Col::Cells(Cells::texts(Arc::clone(&text), bits))));
    let made = Rows::of_cols(rows, made.collect());
    crate::m::lib::table::make_rows(interp, cols, made).map(Ok)
}

/// [`csv_columns`] of a form that is not a single delimiter's ([`super::csv_forms`]).
fn odd_columns(
    interp: &mut Interp,
    src: String,
    rules: &CsvRules,
    columns: &Value,
    extra: Option<f64>,
) -> Res<Result<Value, String>> {
    if extra.is_some_and(|e| e as i64 == 0) {
        return Ok(Err(src));
    }
    let form = Form {
        ends: match &rules.fields {
            Fields::Delimiters(ds) => Ends::At(ds.iter().map(|d| d.to_string()).collect()),
            Fields::Whitespace => Ends::Space,
            Fields::Positions(Native::SplitByPositions(ps, false)) => Ends::Positions(ps.to_vec()),
            Fields::Positions(_) => return Ok(Err(src)),
        },
        quotes_span_lines: rules.quotes_span_lines,
        quote_anywhere: rules.quote_anywhere,
        max_cell: interp.limits.max_cell_bytes,
    };
    let Ok(cols) = csv_header(interp, columns, csv_forms::first_width(&src, &form)) else {
        return Ok(Err(src));
    };
    interp.check_stop()?;
    match csv_forms::parts(&src, &form, cols.len()) {
        Some(parts) => put_together(interp, src, parts, cols, extra),
        None => Ok(Err(src)),
    }
}

pub(crate) fn default_cols(n: usize) -> Vec<Column> {
    (1..=n)
        .map(|i| Column {
            name: format!("Column{i}").into(),
            ty: MType::any(),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// JSON.

fn json_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let enc = opt_number(arg(a, 1))?;
    let src = match arg(a, 0) {
        Value::Null => return Ok(Value::Null),
        v => source_text(interp, v, enc)?,
    };
    interp.tick((src.len() / 16) as u64)?;
    let max_items = interp.limits.max_rows.saturating_mul(16);
    match crate::m::json::parse(
        src.trim_start_matches('\u{feff}'),
        interp.limits.max_eval_depth.min(512),
        max_items,
    ) {
        Ok(v) => Ok(v),
        Err(e) => err(
            "DataFormat.Error",
            format!("We found an error while parsing the JSON: {}", e.0),
        ),
    }
}

// ---------------------------------------------------------------------------
// Excel.

pub(in crate::m) fn find_part<'p>(
    pkg: &'p bicraft_opc::Package,
    name: &str,
) -> Option<&'p bicraft_opc::Part> {
    let lower = name.trim_start_matches('/').to_ascii_lowercase();
    pkg.parts.iter().find(|p| p.name.to_ascii_lowercase() == lower)
}

/// A part's text, when it is there and UTF-8 (a part left in the file read whole).
pub(in crate::m) fn part<'p>(pkg: &'p bicraft_opc::Package, name: &str) -> Option<Cow<'p, str>> {
    match find_part(pkg, name)?.bytes().ok()? {
        Cow::Borrowed(b) => std::str::from_utf8(b).ok().map(Cow::Borrowed),
        Cow::Owned(v) => String::from_utf8(v).ok().map(Cow::Owned),
    }
}

/// Relationship id → target path, resolved against `base_dir`.
pub(in crate::m) fn rels(
    pkg: &bicraft_opc::Package,
    rels_path: &str,
    base_dir: &str,
) -> Vec<(String, String)> {
    let Some(x) = part(pkg, rels_path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in xml::Reader::new(&x) {
        if let Event::Start(n, a) = e
            && n == "Relationship"
            && let (Some(id), Some(t)) = (xml::attr(&a, "Id"), xml::attr(&a, "Target"))
        {
            out.push((id.to_string(), resolve(base_dir, t)));
        }
    }
    out
}

fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn col_index(r: &str) -> Option<(usize, usize)> {
    let n = r.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (letters, digits) = (r.get(..n)?, r.get(n..)?);
    let mut c = 0usize;
    for b in letters.bytes() {
        c = c
            .checked_mul(26)?
            .checked_add(usize::from(b.to_ascii_uppercase() - b'A') + 1)?;
    }
    let row: usize = digits.parse().ok()?;
    Some((row.checked_sub(1)?, c.checked_sub(1)?))
}

fn is_date_format(id: u32, custom: &[(u32, String)]) -> bool {
    if matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58) {
        return true;
    }
    let Some((_, code)) = custom.iter().find(|(i, _)| *i == id) else {
        return false;
    };
    let mut in_quote = false;
    // the text of the brackets being read: a colour, a locale, or an elapsed time (`[h]`)
    let mut bracket: Option<String> = None;
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        if let Some(b) = &mut bracket {
            if c != ']' {
                b.push(c.to_ascii_lowercase());
                continue;
            }
            let elapsed = ["h", "m", "s"].iter().any(|u| b.trim_start_matches(u).is_empty());
            if elapsed && !b.is_empty() {
                return true;
            }
            bracket = None;
            continue;
        }
        match c {
            '"' => in_quote = !in_quote,
            // the next character is shown as it is, or gives a width or a fill (18.8.31)
            '\\' | '_' | '*' if !in_quote => {
                chars.next();
            }
            '[' if !in_quote => bracket = Some(String::new()),
            'y' | 'Y' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' | 'm' | 'M' if !in_quote => {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) hidden: bool,
    /// Its part in the package of an `.xlsx`; empty in another workbook.
    path: String,
    /// Its place among the sheets of another workbook.
    at: usize,
}

/// A workbook's parts every item reads: its sheets, shared strings and date styles.
pub(crate) struct Book {
    pkg: bicraft_opc::Package,
    /// What the sheets of a workbook that is no `.xlsx` are read from ([`workbooks`]).
    other: Option<workbooks::Other>,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) shared: Vec<Rc<str>>,
    /// Which cell formats (`s`, an index into `cellXfs`) are dates.
    pub(crate) dates: Vec<bool>,
    /// Days added to a serial: 1462 in the 1904 date system.
    pub(crate) shift: i64,
    /// The defined names that are one range of a sheet, in the workbook's order.
    pub(crate) names: Vec<NameDef>,
}

/// A defined name that is one range of a sheet.
pub(crate) struct NameDef {
    /// As `Excel.Workbook` names it: a sheet's own name follows the sheet's (`Sheet1!Print_Area`).
    pub(crate) name: String,
    pub(crate) hidden: bool,
    /// An index into [`Book::sheets`].
    pub(crate) sheet: usize,
    pub(crate) area: Area,
}

/// A range's rows and columns, 0-based, both ends included; `None`: a range of whole columns
/// (its rows) or whole rows (its columns), which has those the sheet uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Area {
    rows: Option<(usize, usize)>,
    cols: Option<(usize, usize)>,
}

/// The last row and column a sheet can have, 0-based (ECMA-376 Part 1, 18.3.1.73 and 18.3.1.4:
/// 1,048,576 rows and 16,384 columns).
const LAST_ROW: usize = 1_048_575;
const LAST_COL: usize = 16_383;
/// Cells a name's range may have before it is cut to the rows and columns the sheet uses.
const NAME_CELLS: usize = 1 << 20;

impl Area {
    /// `$A$1:$B$4`, `$A$1`, `$A:$B` or `$1:$3`.
    fn parse(text: &str) -> Option<Self> {
        let corner = |t: &str| -> Option<(Option<usize>, Option<usize>)> {
            let t = t.trim().replace('$', "");
            if let Some((r, c)) = col_index(&t) {
                return (r <= LAST_ROW && c <= LAST_COL).then_some((Some(r), Some(c)));
            }
            if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
                let r = t.parse::<usize>().ok()?.checked_sub(1)?;
                return (r <= LAST_ROW).then_some((Some(r), None));
            }
            let (_, c) = col_index(&format!("{t}1"))?;
            (c <= LAST_COL).then_some((None, Some(c)))
        };
        let (a, b) = text.split_once(':').unwrap_or((text, text));
        let ((r0, c0), (r1, c1)) = (corner(a)?, corner(b)?);
        if !text.contains(':') && (r0.is_none() || c0.is_none()) {
            return None;
        }
        let span = |x: Option<usize>, y: Option<usize>, last: usize| match (x, y) {
            (None, None) => Some(None),
            (Some(x), Some(y)) if (x.min(y), x.max(y)) == (0, last) => Some(None),
            (Some(x), Some(y)) => Some(Some((x.min(y), x.max(y)))),
            _ => None,
        };
        let (rows, cols) = (span(r0, r1, LAST_ROW)?, span(c0, c1, LAST_COL)?);
        let count = |s: Option<(usize, usize)>| s.map_or(0, |(a, b)| b - a + 1);
        // a range of nearly the whole sheet, as one of the whole sheet
        if count(rows).saturating_mul(count(cols)) > NAME_CELLS {
            return Some(Area { rows: None, cols });
        }
        Some(Area { rows, cols })
    }

    /// The corners, when the range has its rows and its columns.
    pub(crate) fn corners(&self) -> Option<((usize, usize), (usize, usize))> {
        let ((r0, r1), (c0, c1)) = (self.rows?, self.cols?);
        Some(((r0, c0), (r1, c1)))
    }

    /// The range's cells in `g`, a grid of the sheet; at most `most` rows.
    fn cells(&self, g: &Grid, most: usize) -> Vec<Vec<Value>> {
        let width = g.rows.first().map_or(0, Vec::len);
        let used = |from: usize, n: usize| (from, from.saturating_add(n));
        let (r0, r1) = self
            .rows
            .map_or_else(|| used(g.origin.0, g.rows.len()), |(a, b)| (a, b + 1));
        let (c0, c1) = self
            .cols
            .map_or_else(|| used(g.origin.1, width), |(a, b)| (a, b + 1));
        (r0..r1.min(r0.saturating_add(most)))
            .map(|r| (c0..c1).map(|c| cell_at(g, r, c)).collect())
            .collect()
    }
}

/// A defined name's parts as `xl/workbook.xml` writes them.
#[derive(Default)]
struct RawName {
    name: String,
    hidden: bool,
    /// The sheet it belongs to, by its place among the workbook's sheets.
    local: Option<usize>,
    text: String,
}

/// A sheet's name as a formula writes it: in quotes unless it is a plain word.
fn formula_sheet(name: &str) -> String {
    let plain = !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '.'));
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// The names of `raw` that are one range of one of `sheets`; `all`: the names of the workbook's
/// sheets, those without a part included. A constant, a formula, a range of several pieces or of
/// another workbook is not a table: left out.
fn names_of(raw: Vec<RawName>, sheets: &[Sheet], all: &[String]) -> Vec<NameDef> {
    let mut places: HashMap<String, usize> = HashMap::new();
    for (i, s) in sheets.iter().enumerate() {
        places.entry(s.name.to_lowercase()).or_insert(i);
    }
    let one = |n: RawName| -> Option<NameDef> {
        let text = n.text.trim();
        let (sheet, range) = match text.strip_prefix('\'') {
            // the sheet's name to its closing quote, a quote in it doubled
            Some(_) => {
                let (sheet, range) = text.rsplit_once("'!")?;
                (sheet.strip_prefix('\'')?.replace("''", "'"), range)
            }
            None => {
                let (sheet, range) = text.rsplit_once('!')?;
                (sheet.to_string(), range)
            }
        };
        let sheet = *places.get(&sheet.to_lowercase())?;
        let area = Area::parse(range)?;
        let name = n.name.strip_prefix("_xlnm.").unwrap_or(&n.name);
        let name = match n.local {
            Some(i) => format!("{}!{name}", formula_sheet(all.get(i)?)),
            None => name.to_string(),
        };
        Some(NameDef {
            name,
            hidden: n.hidden,
            sheet,
            area,
        })
    };
    raw.into_iter().filter_map(one).collect()
}

/// An Excel table on a sheet: its name and its range's corners (0-based row, column).
#[derive(Clone)]
pub(crate) struct TableDef {
    /// The columns' names, when the table shows no header row (its range is then data only).
    pub(crate) headless: Option<Vec<String>>,
    pub(crate) name: String,
    pub(crate) from: (usize, usize),
    pub(crate) to: (usize, usize),
}

impl Book {
    /// Whether a sheet's part is there: in memory, as UTF-8 text; left in the file, its text is
    /// checked as it is read (a sheet whose text is not UTF-8 is then left out, as one whose
    /// part is not there, by the reads that reach the bad bytes).
    pub(crate) fn has_sheet(&self, s: &Sheet) -> bool {
        if let Some(o) = &self.other {
            return o.cells(s.at).is_some();
        }
        match find_part(&self.pkg, &s.path) {
            Some(p) if p.is_deferred() => true,
            Some(p) => std::str::from_utf8(&p.data).is_ok(),
            None => false,
        }
    }

    /// A walk over a sheet's rows and cells (`None`: no sheet, [`Book::has_sheet`]). A part left
    /// in the file is inflated on another thread as the walk goes, and only as far as it goes.
    pub(crate) fn walk(&self, s: &Sheet) -> Option<Walker<'_>> {
        self.walk_as(s, false)
    }

    /// [`Book::walk`] for a walk to the sheet's end: a part left in the file is also walked on
    /// several threads, a piece at a time ([`par`]).
    pub(crate) fn walk_whole(&self, s: &Sheet) -> Option<Walker<'_>> {
        self.walk_as(s, true)
    }

    fn walk_as(&self, s: &Sheet, whole: bool) -> Option<Walker<'_>> {
        if let Some(o) = &self.other {
            return Some(Walker::of(Src::Cells(Box::new(o.cells(s.at)?))));
        }
        let p = find_part(&self.pkg, &s.path)?;
        let w = match p.stream() {
            None => Walker::new(std::str::from_utf8(&p.data).ok()?),
            Some(Ok(r)) if whole => Walker::par(r),
            Some(Ok(r)) => Walker::stream(xml::Stream::spawn(r)),
            Some(Err(e)) => Walker::stream(xml::Stream::failed(e.to_string())),
        };
        #[cfg(test)]
        let w = w.labelled(&s.name);
        Some(w)
    }

    /// The identity of a sheet part left in the file, for [`used_cache`]: its CRC-32 and sizes,
    /// and the number of shared strings (which cells hold a value depends on it).
    fn used_key(&self, s: &Sheet) -> Option<used_cache::Key> {
        let d = find_part(&self.pkg, &s.path)?.deferred.as_ref()?;
        Some(used_cache::Key {
            crc: d.crc32,
            size: d.size,
            compressed: d.compressed_size,
            shared: self.shared.len(),
        })
    }

    /// The Excel tables of a sheet whose part and range read, in the order `Excel.Workbook`
    /// lists them.
    pub(crate) fn tables(&self, s: &Sheet) -> Vec<TableDef> {
        if let Some(o) = &self.other {
            return o.tables(s.at);
        }
        let dir = s.path.rsplit_once('/').map_or("", |(d, _)| d);
        let file = s.path.rsplit_once('/').map_or(s.path.as_str(), |(_, f)| f);
        let mut out = Vec::new();
        for (_, tpath) in rels(&self.pkg, &format!("{dir}/_rels/{file}.rels"), dir) {
            if !tpath.to_ascii_lowercase().contains("tables/") {
                continue;
            }
            let Some(tx) = part(&self.pkg, &tpath) else {
                continue;
            };
            let mut name = String::new();
            let mut range = String::new();
            let mut headless = None;
            for e in xml::Reader::new(&tx) {
                let Event::Start(n, a) = e else { continue };
                if n == "table" {
                    name = xml::attr(&a, "displayName")
                        .or(xml::attr(&a, "name"))
                        .unwrap_or("")
                        .to_string();
                    range = xml::attr(&a, "ref").unwrap_or("").to_string();
                    // (ECMA-376 Part 1, 18.5.1.2: 1 when absent)
                    if xml::attr(&a, "headerRowCount") != Some("0") {
                        break;
                    }
                    headless = Some(Vec::new());
                } else if n == "tableColumn"
                    && let Some(names) = &mut headless
                {
                    names.push(workbooks::characters(xml::attr(&a, "name").unwrap_or("")).into_owned());
                }
            }
            let Some((from, to)) = range
                .split_once(':')
                .and_then(|(f, t)| Some((col_index(f)?, col_index(t)?)))
            else {
                continue;
            };
            out.push(TableDef {
                headless,
                name,
                from,
                to,
            });
        }
        out
    }
}

/// Where a workbook's bytes are.
#[derive(Clone, Copy)]
pub(crate) enum BookFrom<'a> {
    /// In memory: every part is read at once.
    Bytes(&'a [u8]),
    /// A file: its worksheets stay in it, each inflated as it is read and only as far as it is
    /// read (G137, G138).
    File(&'a std::path::Path),
}

/// The file an `Excel.Workbook` source reads, when it is a sandboxed file not read yet (checked
/// as reading it checks it).
pub(crate) fn unread_file(v: &Value) -> Res<Option<&std::path::Path>> {
    match v {
        Value::Binary(b) => b.unread_file(),
        _ => Ok(None),
    }
}

/// Whether a part stays in the file, inflated as it is read: a worksheet.
fn streamed(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("xl/worksheets/") && n.ends_with(".xml")
}

/// Why bytes that are no ZIP package are not a workbook BIcraft reads, in plain words, when their
/// start says what they are.
fn not_a_package(bytes: &[u8]) -> Option<crate::Error> {
    let head = bytes.get(..bytes.len().min(1024))?;
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    if text.is_empty() || text.contains(&0) {
        return None;
    }
    let start = String::from_utf8_lossy(text).trim_start().to_ascii_lowercase();
    if start.starts_with("<html") || start.starts_with("<!doctype html") || start.starts_with("<table") {
        return Some(crate::Error::UnsupportedSource(
            "a web page (HTML) named as a workbook; save it as .xlsx".into(),
        ));
    }
    if start.starts_with("<?xml") {
        return Some(crate::Error::UnsupportedSource(
            "an XML file named as a workbook; save it as .xlsx".into(),
        ));
    }
    text.iter()
        .all(|b| *b >= 0x20 || matches!(b, b'\t' | b'\r' | b'\n'))
        .then(|| {
            crate::Error::UnsupportedSource(
                "a text file named as a workbook; open it as a text/CSV file".into(),
            )
        })
}

/// Reads a workbook's package, sheets, shared strings and styles (`Excel.Workbook`'s errors).
pub(crate) fn open_book(interp: &mut Interp, from: BookFrom<'_>) -> Res<Book> {
    let limits = bicraft_opc::ReadLimits {
        max_part_bytes: interp.limits.max_bytes as u64,
        max_total_bytes: (interp.limits.max_bytes as u64).saturating_mul(4),
    };
    let read = match from {
        BookFrom::Bytes(bytes) => bicraft_opc::Package::read_bytes_with(bytes, &limits),
        BookFrom::File(path) => bicraft_opc::Package::open_deferring_if(path, &limits, &streamed),
    };
    let too_large = || {
        fatal(crate::Error::LimitExceeded(
            "the workbook decompresses to too many bytes".into(),
        ))
    };
    let pkg = match read {
        Ok(p) => p,
        Err(bicraft_opc::Error::PartTooLarge { .. } | bicraft_opc::Error::PackageTooLarge { .. }) => {
            return too_large();
        }
        Err(e) => {
            let most = interp.limits.max_bytes;
            let bytes = match from {
                BookFrom::Bytes(b) => Cow::Borrowed(b),
                BookFrom::File(p) => {
                    let mut bytes = Vec::new();
                    if let Ok(f) = std::fs::File::open(p) {
                        let mut start = std::io::Read::take(f, (most as u64).saturating_add(1));
                        let _ = std::io::Read::read_to_end(&mut start, &mut bytes);
                    }
                    Cow::Owned(bytes)
                }
            };
            if workbooks::is_binary(&bytes) {
                if bytes.len() > most {
                    return too_large();
                }
                return match workbooks::open_bytes(&bytes) {
                    Ok(read) => other_book(interp, read),
                    Err(w) => refused(&w),
                };
            }
            if let Some(why) = not_a_package(&bytes) {
                return fatal(why);
            }
            return err(
                "DataFormat.Error",
                format!("The file is not a valid Excel workbook: {e}."),
            );
        }
    };
    // the parts left in the file are held to the caps of the parts read, by their declared
    // sizes (a part's stream fails past its declared size)
    let total = pkg.parts.iter().fold(0u64, |t, p| t.saturating_add(p.len()));
    if total > limits.max_total_bytes || pkg.parts.iter().any(|p| p.len() > limits.max_part_bytes) {
        return too_large();
    }
    if find_part(&pkg, "xl/workbook.xml").is_none() {
        return match workbooks::open_package(pkg, limits.max_total_bytes) {
            Ok(Ok(read)) => other_book(interp, read),
            Ok(Err(_)) => err("DataFormat.Error", "The file is not a valid Excel workbook."),
            Err(w) => refused(&w),
        };
    }
    let Some(wb) = part(&pkg, "xl/workbook.xml") else {
        return err("DataFormat.Error", "The file is not a valid Excel workbook.");
    };
    let wb_rels = rels(&pkg, "xl/_rels/workbook.xml.rels", "xl");
    let mut sheets = Vec::new();
    let mut date1904 = false;
    let mut sheet_names = Vec::new();
    let mut raw: Vec<RawName> = Vec::new();
    let mut in_name = false;
    for e in xml::Reader::new(&wb) {
        if let Event::Text(t) = &e
            && in_name
            && let Some(n) = raw.last_mut()
        {
            n.text.push_str(t);
        }
        if matches!(&e, Event::End(n) if n == "definedName") {
            in_name = false;
        }
        if let Event::Start(n, a) = e {
            if n == "definedName" {
                in_name = true;
                interp.tick(1)?;
                raw.push(RawName {
                    name: xml::attr(&a, "name").unwrap_or("").to_string(),
                    hidden: matches!(xml::attr(&a, "hidden"), Some("1" | "true")),
                    local: xml::attr(&a, "localSheetId").and_then(|i| i.parse().ok()),
                    text: String::new(),
                });
            }
            if n == "sheet" {
                sheet_names.push(xml::attr(&a, "name").unwrap_or("").to_string());
            }
            if n == "workbookPr" {
                date1904 = matches!(xml::attr(&a, "date1904"), Some("1" | "true"));
            }
            if n == "sheet"
                && let (Some(name), Some(id)) = (xml::attr(&a, "name"), xml::attr(&a, "id"))
                && let Some((_, path)) = wb_rels.iter().find(|(i, _)| i == id)
            {
                sheets.push(Sheet {
                    name: name.to_string(),
                    hidden: matches!(xml::attr(&a, "state"), Some("hidden" | "veryHidden")),
                    path: path.clone(),
                    at: sheets.len(),
                });
            }
        }
    }
    let names = names_of(raw, &sheets, &sheet_names);
    // Shared strings.
    let mut shared: Vec<Rc<str>> = Vec::new();
    if let Some(sst) = wb_rels
        .iter()
        .find(|(_, p)| p.to_ascii_lowercase().ends_with("sharedstrings.xml"))
        .and_then(|(_, p)| part(&pkg, p))
        .or_else(|| part(&pkg, "xl/sharedStrings.xml"))
    {
        let mut cur = String::new();
        let (mut in_si, mut in_t, mut in_rph) = (false, false, false);
        for e in xml::Reader::new(&sst) {
            match e {
                Event::Start(n, _) if n == "si" => {
                    in_si = true;
                    cur.clear();
                }
                Event::Start(n, _) if n == "rPh" => in_rph = true,
                Event::End(n) if n == "rPh" => in_rph = false,
                Event::Start(n, _) if n == "t" => in_t = true,
                Event::End(n) if n == "t" => in_t = false,
                Event::Text(t) if in_si && in_t && !in_rph => cur.push_str(&t),
                Event::End(n) if n == "si" => {
                    in_si = false;
                    shared.push(workbooks::characters(&std::mem::take(&mut cur)).into());
                    interp.tick(1)?;
                }
                _ => {}
            }
        }
    }
    // Styles: which cell formats are dates.
    let mut dates: Vec<bool> = Vec::new();
    if let Some(st) = part(&pkg, "xl/styles.xml") {
        let mut custom: Vec<(u32, String)> = Vec::new();
        let mut in_xfs = false;
        let mut ids: Vec<u32> = Vec::new();
        for e in xml::Reader::new(&st) {
            match e {
                Event::Start(n, a) if n == "numFmt" => {
                    if let (Some(id), Some(code)) = (xml::attr(&a, "numFmtId"), xml::attr(&a, "formatCode")) {
                        custom.push((id.parse().unwrap_or(0), code.to_string()));
                    }
                }
                Event::Start(n, _) if n == "cellXfs" => in_xfs = true,
                Event::End(n) if n == "cellXfs" => in_xfs = false,
                Event::Start(n, a) if n == "xf" && in_xfs => {
                    ids.push(
                        xml::attr(&a, "numFmtId")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0),
                    );
                }
                _ => {}
            }
        }
        dates = ids.iter().map(|&id| is_date_format(id, &custom)).collect();
    }
    // a part read in memory was inflated whole
    #[cfg(test)]
    for s in &sheets {
        if let Some(p) = find_part(&pkg, &s.path)
            && !p.is_deferred()
        {
            reads::record(&s.name, true, p.data.len() as u64);
        }
    }
    Ok(Book {
        pkg,
        other: None,
        sheets,
        shared,
        dates,
        shift: if date1904 { 1462 } else { 0 },
        names,
    })
}

fn wrong_text(w: &Wrong) -> &'static str {
    match w {
        Wrong::Locked => "a workbook protected by a password; save it without the password to open it",
        Wrong::Unsupported(what) | Wrong::Damaged(what) | Wrong::TooLarge(what) => what,
    }
}

/// The error of a workbook that is not read.
fn refused<T>(w: &Wrong) -> Res<T> {
    match w {
        Wrong::Damaged(why) => err(
            "DataFormat.Error",
            format!("The file is not a valid Excel workbook: {why}."),
        ),
        _ => fatal(crate::Error::UnsupportedSource(wrong_text(w).into())),
    }
}

/// The [`Book`] of a workbook that is no `.xlsx`.
fn other_book(interp: &mut Interp, (g, other): (workbooks::Globals, workbooks::Other)) -> Res<Book> {
    interp.tick(g.shared.len() as u64)?;
    // (each number format looked at once, however many cell formats have it)
    let mut codes: HashMap<u32, &(u32, String)> = HashMap::new();
    for c in &g.codes {
        codes.entry(c.0).or_insert(c);
    }
    let mut known: HashMap<u32, bool> = HashMap::new();
    let mut is_date = |id: u32| {
        let code = codes.get(&id).map_or(&[][..], |c| std::slice::from_ref(*c));
        *known.entry(id).or_insert_with(|| is_date_format(id, code))
    };
    let dates = g.formats.iter().map(|&id| is_date(id)).collect();
    let sheet_names: Vec<String> = g.sheets.iter().map(|s| s.name.clone()).collect();
    let sheets = g.sheets.into_iter().enumerate();
    let sheets: Vec<Sheet> = sheets
        .map(|(at, s)| Sheet {
            name: s.name,
            hidden: s.hidden,
            path: String::new(),
            at,
        })
        .collect();
    let raw = g.names.into_iter().map(|n| RawName {
        name: n.name,
        hidden: n.hidden,
        local: n.local,
        text: n.text,
    });
    Ok(Book {
        pkg: bicraft_opc::Package::default(),
        names: names_of(raw.collect(), &sheets, &sheet_names),
        other: Some(other),
        sheets,
        shared: g.shared,
        dates,
        shift: if g.date1904 { 1462 } else { 0 },
    })
}

/// How much of each sheet part was inflated, by sheet name, for the tests (G137, G138).
#[cfg(test)]
pub(crate) mod reads {
    use std::sync::Mutex;

    static READS: Mutex<Vec<(String, Reads)>> = Mutex::new(Vec::new());

    #[derive(Clone, Copy, Default, Debug)]
    pub(crate) struct Reads {
        /// Times the part was inflated to its end.
        pub(crate) whole: usize,
        /// Bytes of XML inflated, all reads together.
        pub(crate) bytes: u64,
    }

    pub(crate) fn record(sheet: &str, whole: bool, bytes: u64) {
        let mut all = READS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = match all.iter().position(|(n, _)| n == sheet) {
            Some(i) => i,
            None => {
                all.push((sheet.to_string(), Reads::default()));
                all.len() - 1
            }
        };
        if let Some((_, r)) = all.get_mut(at) {
            r.whole += usize::from(whole);
            r.bytes += bytes;
        }
    }

    pub(crate) fn of(sheet: &str) -> Reads {
        let all = READS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.iter()
            .find(|(n, _)| n == sheet)
            .map(|(_, r)| *r)
            .unwrap_or_default()
    }
}

/// An item of a workbook's navigation table: a sheet (its index in [`Book::sheets`]), an
/// Excel table (its sheet's index, its index in [`Book::tables`]) or a defined name (its index in
/// [`Book::names`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wanted {
    Sheet(usize),
    Table(usize, usize),
    Name(usize),
}

/// The items `Excel.Workbook` lists, in its order: (name, kind, hidden, which).
pub(crate) fn book_items(book: &Book) -> Vec<(String, &'static str, bool, Wanted)> {
    let mut out = Vec::new();
    for (i, s) in book.sheets.iter().enumerate() {
        if !book.has_sheet(s) {
            continue;
        }
        out.push((s.name.clone(), "Sheet", s.hidden, Wanted::Sheet(i)));
        for (k, t) in book.tables(s).into_iter().enumerate() {
            out.push((t.name, "Table", false, Wanted::Table(i, k)));
        }
    }
    for (i, n) in book.names.iter().enumerate() {
        if book.sheets.get(n.sheet).is_some_and(|s| book.has_sheet(s)) {
            out.push((n.name.clone(), "DefinedName", n.hidden, Wanted::Name(i)));
        }
    }
    out
}

/// Reads the items of a workbook but `wanted` as `Excel.Workbook` does, for the errors it
/// raises on them (a header cell holding an error, a sheet too wide): each one's header row only.
pub(crate) fn check_other_items(
    interp: &mut Interp,
    book: &Book,
    use_headers: bool,
    wanted: Wanted,
) -> Res<()> {
    nav_rows(interp, book, use_headers, (Some(0), false), Some(wanted)).map(|_| ())
}

/// Whether `Excel.Workbook`'s second argument asks for the first row as headers: a logical or the
/// field `UseHeaders` of an options record. `InferSheetDimensions` changes nothing: a sheet's
/// range is always read from its cells.
pub(crate) fn use_headers(v: &Value) -> Res<bool> {
    let logical = |v: &Value| match v {
        Value::Null => Ok(false),
        Value::Logical(b) => Ok(*b),
        _ => expr_err("Excel.Workbook: useHeaders must be a logical value, null or an options record."),
    };
    let Value::Record(r) = v else { return logical(v) };
    let mut headers = false;
    for (n, v) in r.names.iter().zip(r.values.iter()) {
        match &**n {
            "UseHeaders" => headers = logical(v)?,
            "DelayTypes" | "InferSheetDimensions" => {
                logical(v)?;
            }
            other => {
                return expr_err(format!(
                    "'{other}' isn't an option of Excel.Workbook. Its options are: DelayTypes, \
                     InferSheetDimensions, UseHeaders."
                ));
            }
        }
    }
    Ok(headers)
}

/// `Excel.Workbook`. With [`Interp::row_hint`] (only the first rows of an item are wanted,
/// `eval::prefix`), each sheet's and table's `Data` holds its first rows only (and a sheet's
/// header row when `useHeaders`), with the columns of the full read. A workbook file not read
/// yet keeps its worksheets in the file: each is inflated only as far as it is read.
/// `Excel.Workbook(bytes, null, true)`: a connector's exported workbook
/// ([`crate::connect::Connector::returns_workbook`]).
pub(crate) fn workbook(interp: &mut Interp, bytes: Value) -> Res<Value> {
    excel_workbook(interp, &[bytes, Value::Null, Value::Logical(true)])
}

fn excel_workbook(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let first = interp.row_hint.take();
    let peek = std::mem::take(&mut interp.peek_rows);
    let use_headers = use_headers(arg(a, 1))?;
    let book = match unread_file(arg(a, 0))? {
        Some(path) => open_book(interp, BookFrom::File(path))?,
        None => {
            let bytes = binary(arg(a, 0))?;
            open_book(interp, BookFrom::Bytes(&bytes))?
        }
    };
    let nav_rows = nav_rows(interp, &book, use_headers, (first, peek), None)?;
    let cols = ["Name", "Data", "Item", "Kind", "Hidden"]
        .iter()
        .map(|n| Column {
            name: (*n).into(),
            ty: MType::any(),
        })
        .collect();
    make(interp, cols, nav_rows)
}

/// The rows of a workbook's navigation table; `first` and `peek` as [`excel_workbook`] takes
/// them from the interpreter; `skip`: an item left out.
fn nav_rows(
    interp: &mut Interp,
    book: &Book,
    use_headers: bool,
    (first, peek): (Option<usize>, bool),
    skip: Option<Wanted>,
) -> Res<Vec<Vec<Value>>> {
    let mut nav_rows = Vec::new();
    // the names' rows, listed after every sheet and table
    let mut named: Vec<(usize, Vec<Value>)> = Vec::new();
    // each table's and name's rows wanted, its header row aside
    let most = first.map_or(usize::MAX, |n| n.saturating_add(usize::from(use_headers)));
    for (i, s) in book.sheets.iter().enumerate() {
        if !book.has_sheet(s) {
            continue;
        }
        // (looking for the other items' errors: a name has none, its first row read as it is)
        let mut names: Vec<(usize, &NameDef)> = match skip {
            Some(_) => Vec::new(),
            None => book
                .names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.sheet == i)
                .collect(),
        };
        if skip != Some(Wanted::Sheet(i)) {
            let keep = first.map_or(Keep::All, |n| {
                let n = n.saturating_add(usize::from(use_headers));
                if peek { Keep::Peek(n) } else { Keep::First(n) }
            });
            // a sheet whose text is not UTF-8: left out with its tables, as a part not there
            let Some(grid) = read_sheet(interp, book, s, keep)? else {
                continue;
            };
            // the names this grid has the cells of: all of them in a whole read, else those of
            // whole columns, which start where the sheet's rows do
            let mut later = Vec::new();
            for (k, n) in names {
                if first.is_some() && n.area.rows.is_some() {
                    later.push((k, n));
                } else {
                    named.push((k, name_row(interp, n, &grid, (use_headers, most))?));
                }
            }
            names = later;
            let data = grid_table(interp, grid, use_headers)?;
            nav_rows.push(vec![
                Value::text(s.name.as_str()),
                data,
                Value::text(s.name.as_str()),
                Value::text("Sheet"),
                Value::Logical(s.hidden),
            ]);
        }
        // Excel tables defined on this sheet.
        for (k, table) in book.tables(s).into_iter().enumerate() {
            let TableDef {
                headless,
                name,
                from,
                to,
            } = table;
            if skip == Some(Wanted::Table(i, k)) {
                continue;
            }
            // the first rows wanted: the header row and `n` rows under it
            let last = first.map_or(to.0, |n| to.0.min(from.0.saturating_add(n)));
            let keep = first.map_or(Keep::All, |_| Keep::Before(last.saturating_add(1)));
            let Some(grid) = read_sheet(interp, book, s, keep)? else {
                break;
            };
            check_area(interp, from, (last, to.1))?;
            let sub: Vec<Vec<Value>> = (from.0..=last)
                .map(|r| (from.1..=to.1).map(|c| cell_at(&grid, r, c)).collect())
                .collect();
            let data = match headless {
                Some(names) => {
                    let mut cols = default_cols((to.1 + 1).saturating_sub(from.1));
                    if names.len() == cols.len() {
                        for (c, n) in cols.iter_mut().zip(names) {
                            c.name = n.into();
                        }
                    }
                    make(interp, cols, sub)?
                }
                None => grid_table(
                    interp,
                    Grid {
                        origin: (0, 0),
                        rows: sub,
                    },
                    true,
                )?,
            };
            nav_rows.push(vec![
                Value::text(name.as_str()),
                data,
                Value::text(name.as_str()),
                Value::text("Table"),
                Value::Logical(false),
            ]);
        }
        // the names' first rows, the sheet read once to the last of them
        let end = names
            .iter()
            .filter_map(|(_, n)| n.area.rows)
            .map(|(a, b)| b.min(a.saturating_add(most)))
            .max();
        if let Some(end) = end
            && let Some(grid) = read_sheet(interp, book, s, Keep::Before(end.saturating_add(1)))?
        {
            for (k, n) in names {
                named.push((k, name_row(interp, n, &grid, (use_headers, most))?));
            }
        }
    }
    named.sort_by_key(|(k, _)| *k);
    nav_rows.extend(named.into_iter().map(|(_, r)| r));
    Ok(nav_rows)
}

/// A defined name's row of the navigation table, its cells taken from `grid`.
fn name_row(
    interp: &mut Interp,
    n: &NameDef,
    grid: &Grid,
    (use_headers, most): (bool, usize),
) -> Res<Vec<Value>> {
    if let Some((from, to)) = n.area.corners() {
        check_area(interp, from, (to.0.min(from.0.saturating_add(most)), to.1))?;
    }
    let rows = n.area.cells(grid, most);
    // (a whole column of an empty sheet has no row to say its width)
    let data = match (rows.is_empty(), n.area.cols) {
        (true, Some((a, b))) => make(interp, default_cols(b - a + 1), Vec::new())?,
        _ => grid_table(interp, Grid { origin: (0, 0), rows }, use_headers)?,
    };
    Ok(vec![
        Value::text(n.name.as_str()),
        data,
        Value::text(n.name.as_str()),
        Value::text("DefinedName"),
        Value::Logical(n.hidden),
    ])
}

/// Holds a range a workbook declares to the row, column and step limits before its cells are made.
fn check_area(interp: &mut Interp, from: (usize, usize), to: (usize, usize)) -> Res<()> {
    let h = to.0.saturating_add(1).saturating_sub(from.0);
    let w = to.1.saturating_add(1).saturating_sub(from.1);
    interp.check_rows(h)?;
    if w > interp.limits.max_columns {
        return fatal(crate::Error::LimitExceeded(format!(
            "a range of the workbook has more than {} columns",
            interp.limits.max_columns
        )));
    }
    interp.tick((h as u64).saturating_mul(w as u64))
}

/// Cells of a sheet, from its first used cell.
struct Grid {
    /// (row, column) of the top-left cell in sheet coordinates.
    origin: (usize, usize),
    rows: Vec<Vec<Value>>,
}

fn cell_at(g: &Grid, r: usize, c: usize) -> Value {
    r.checked_sub(g.origin.0)
        .and_then(|r| g.rows.get(r))
        .and_then(|row| c.checked_sub(g.origin.1).and_then(|c| row.get(c)))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Which rows of a sheet [`read_sheet`] reads into values.
#[derive(Clone, Copy)]
enum Keep {
    /// Every row.
    All,
    /// The first rows from the sheet's first used row (the first rows are wanted,
    /// `eval::prefix`): the others are only scanned for the sheet's used range, so the grid has
    /// the columns and the blank rows of a full read. That range is kept ([`used_cache`]): the
    /// next read of the same sheet stops after its first rows.
    First(usize),
    /// The first rows for a look at them only ([`Interp::peek_rows`], the Navigator's header
    /// check): the others are read only up to the next cell holding a value, so the grid has the
    /// rows of a full read up to these, but maybe fewer columns.
    Peek(usize),
    /// The rows before this 0-based row (an Excel table's first rows); reading stops there.
    Before(usize),
}

impl Keep {
    /// How many rows from the first used row are read into values, when not all of them.
    fn first_rows(self) -> Option<usize> {
        match self {
            Keep::First(k) | Keep::Peek(k) => Some(k),
            Keep::All | Keep::Before(_) => None,
        }
    }
}

/// `used` (first row, first column, last row, last column) widened to cell (`r`, `c`).
fn widen(used: Option<(usize, usize, usize, usize)>, r: usize, c: usize) -> (usize, usize, usize, usize) {
    match used {
        None => (r, c, r, c),
        Some((r0, c0, r1, c1)) => (r0.min(r), c0.min(c), r1.max(r), c1.max(c)),
    }
}

/// What a whole read of a sheet part left in the file found, kept for the next reads of the same
/// part (the Navigator evaluates its item's first rows twice, G138): with it, a read of the first
/// rows of a sheet whose rows are in order stops after them instead of scanning the rest for the
/// used range. Keyed by the part's CRC-32 and sizes, so a changed file is read again; at most
/// [`used_cache::MAX`] entries of a few words each.
mod par;

pub(crate) mod used_cache {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(crate) struct Key {
        pub(super) crc: u32,
        pub(super) size: u64,
        pub(super) compressed: u64,
        pub(super) shared: usize,
    }

    #[derive(Clone, Debug)]
    pub(crate) struct Entry {
        /// The used range of the cells holding a value.
        pub(super) used: Option<(usize, usize, usize, usize)>,
        /// The cells holding a value.
        pub(super) holding: u64,
        /// The row numbers of the rows and cells, in document order, never go down.
        pub(super) ordered: bool,
        /// The columns with a number that is not whole.
        pub(super) fractions: Arc<BTreeSet<usize>>,
    }

    /// Entries kept, the oldest dropped first.
    pub(super) const MAX: usize = 64;

    static CACHE: Mutex<Vec<(Key, Entry)>> = Mutex::new(Vec::new());

    pub(super) fn get(k: &Key) -> Option<Entry> {
        let all = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.iter().find(|(key, _)| key == k).map(|(_, e)| e.clone())
    }

    pub(super) fn put(k: Key, e: Entry) {
        let mut all = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        all.retain(|(key, _)| *key != k);
        all.push((k, e));
        if all.len() > MAX {
            all.remove(0);
        }
    }
}

/// A cell of a worksheet as [`Walker`] reads it (its value not made yet).
pub(crate) struct CellRef<'w> {
    /// 0-based row and column.
    pub(crate) row: usize,
    pub(crate) col: usize,
    /// The `t` attribute (`n` when absent).
    pub(crate) ctype: &'w str,
    /// The `s` attribute: an index into the date styles.
    pub(crate) style: usize,
    /// The text of its `v` elements, when it has one.
    pub(crate) val: Option<&'w str>,
    /// The text of its `t` elements (inline strings).
    pub(crate) inline: &'w str,
}

impl CellRef<'_> {
    /// Whether the cell is a number that is not whole.
    fn has_fraction(&self) -> bool {
        let number = |v: &&str| v.bytes().any(|b| matches!(b, b'.' | b'-' | b'E' | b'e'));
        let v = self.val.filter(|_| self.ctype == "n").filter(number);
        v.and_then(|v| v.trim().parse::<f64>().ok())
            .is_some_and(|x| x.fract() != 0.0)
    }

    /// Whether the cell holds a value (its [`cell_value`] is not null), without making it.
    pub(crate) fn holds(&self, shared: usize) -> bool {
        match (self.ctype, self.val) {
            ("inlineStr", _) => true,
            (_, None) => false,
            ("s", Some(v)) => v.trim().parse::<usize>().is_ok_and(|i| i < shared),
            _ => true,
        }
    }
}

/// What [`Walker::next`] read.
pub(crate) enum SheetEv<'w> {
    /// A `row` start tag: the 0-based row.
    Row(usize),
    /// A cell's end tag.
    Cell(CellRef<'w>),
}

/// Where a [`Walker`]'s tokens come from: a text in memory, or a part inflated as it is read.
enum Src<'a> {
    Text(xml::Lexer<'a>),
    Stream(Box<xml::Stream>),
    /// Walked on several threads, a piece at a time (a sheet read to its end).
    Par(Box<par::Par>),
    /// The cells of a workbook that is no `.xlsx`.
    Cells(Box<workbooks::Cells<'a>>),
}

/// Reads a worksheet's rows and cells in document order, as [`xml::Reader`]'s events give them
/// but without allocating per cell.
pub(crate) struct Walker<'a> {
    src: Src<'a>,
    st: WalkState,
    /// The sheet's name, for the tests' count of the bytes inflated ([`reads`]).
    #[cfg(test)]
    label: Option<String>,
}

/// A [`Walker`]'s place in the sheet and the cell being read.
#[derive(Clone)]
struct WalkState {
    row: usize,
    col: usize,
    next_row: usize,
    ctype: String,
    style: usize,
    val: String,
    has_val: bool,
    inline: String,
    in_cell: bool,
    in_v: bool,
    in_is_t: bool,
    /// In a phonetic run (`rPh`), whose text is not the cell's.
    in_rph: bool,
    /// The last `row` tag numbered its row.
    numbered: bool,
    /// A cell start was read.
    any_cell: bool,
    /// A cell end was read before any cell start (it gives the cell before the text walked).
    orphan_end: bool,
    /// The cell read is given next, its row being given first ([`Src::Cells`]).
    waiting: bool,
    /// Why the cells ended before the sheet did ([`Src::Cells`]).
    failed: Option<xml::StreamError>,
}

impl<'a> Walker<'a> {
    pub(crate) fn new(x: &'a str) -> Self {
        Self::of(Src::Text(xml::Lexer::new(x)))
    }

    /// A walk over the text a [`xml::Stream`] reads.
    pub(crate) fn stream(s: xml::Stream) -> Self {
        Self::of(Src::Stream(Box::new(s)))
    }

    /// A walk on several threads of the text `reader` reads ([`par`]).
    fn par(reader: Box<dyn std::io::Read + Send>) -> Self {
        Self::of(Src::Par(Box::new(par::Par::spawn(reader))))
    }

    fn of(src: Src<'a>) -> Self {
        Walker {
            src,
            st: WalkState {
                row: 0,
                col: 0,
                next_row: 0,
                ctype: String::new(),
                style: 0,
                val: String::new(),
                has_val: false,
                inline: String::new(),
                in_cell: false,
                in_v: false,
                in_is_t: false,
                in_rph: false,
                numbered: false,
                any_cell: false,
                orphan_end: false,
                waiting: false,
                failed: None,
            },
            #[cfg(test)]
            label: None,
        }
    }

    #[cfg(test)]
    fn labelled(mut self, name: &str) -> Self {
        self.label = Some(name.to_string());
        self
    }

    /// Why the walk ended before the sheet's end, if it did: its text is not UTF-8, or its part
    /// could not be read.
    pub(crate) fn error(&self) -> Option<&xml::StreamError> {
        match &self.src {
            Src::Text(_) => None,
            Src::Stream(s) => s.error(),
            Src::Par(p) => p.error(),
            Src::Cells(_) => self.st.failed.as_ref(),
        }
    }

    /// Whether the walk read the sheet to its end (once [`Walker::next`] gave `None`).
    fn at_end(&self) -> bool {
        match &self.src {
            Src::Text(l) => l.rest().is_empty(),
            Src::Stream(s) => s.at_end(),
            Src::Par(p) => p.at_end(),
            Src::Cells(_) => false,
        }
    }

    pub(crate) fn next(&mut self) -> Option<SheetEv<'_>> {
        if matches!(self.src, Src::Par(_)) {
            return match &mut self.src {
                Src::Par(p) => p.next(),
                _ => None,
            };
        }
        let st = &mut self.st;
        if let Src::Cells(cells) = &mut self.src {
            return st.next_of(cells);
        }
        // a cell is in progress from its start tag to its end tag
        loop {
            if let Src::Text(l) = &mut self.src
                && let Some(c) = l.plain_cell()
            {
                (st.row, st.col) = (c.row, c.col);
                st.any_cell = true;
                (st.in_cell, st.in_v) = (false, false);
                st.ctype.clear();
                st.ctype.push_str(c.ctype.unwrap_or("n"));
                st.style = c.style.unwrap_or(0);
                st.has_val = true;
                st.val.clear();
                st.val.push_str(c.val);
                st.inline.clear();
                st.characters();
                return Some(st.cell());
            }
            let tok = match &mut self.src {
                Src::Text(l) => l.next_tok(),
                Src::Stream(s) => s.next_tok(),
                Src::Par(_) | Src::Cells(_) => None,
            }?;
            match tok {
                xml::Tok::Start("row", a, _) => {
                    let r = xml::attr_of(a, "r").and_then(|r| r.parse::<usize>().ok());
                    st.numbered = r.is_some();
                    st.row = r.map_or(st.next_row, |r| r.saturating_sub(1));
                    st.next_row = st.row.saturating_add(1);
                    st.col = 0;
                    return Some(SheetEv::Row(st.row));
                }
                xml::Tok::Start("c", a, self_closing) => {
                    st.in_cell = true;
                    st.any_cell = true;
                    // the first `r`, `t` and `s` attributes, in one pass
                    let (mut r, mut t, mut s) = (None, None, None);
                    xml::each_attr(a, |n, v| {
                        let slot = match n {
                            "r" => &mut r,
                            "t" => &mut t,
                            "s" => &mut s,
                            _ => return true,
                        };
                        if slot.is_none() {
                            *slot = Some(xml::unescape_cow(v));
                        }
                        r.is_none() || t.is_none() || s.is_none()
                    });
                    if let Some((r, c)) = r.as_deref().and_then(col_index) {
                        st.row = r;
                        st.col = c;
                    }
                    st.ctype.clear();
                    st.ctype.push_str(t.as_deref().unwrap_or("n"));
                    st.style = s.and_then(|s| s.parse().ok()).unwrap_or(0);
                    st.has_val = false;
                    st.in_rph = false;
                    st.val.clear();
                    st.inline.clear();
                    if self_closing {
                        st.in_cell = false;
                        return Some(st.cell());
                    }
                }
                xml::Tok::Start(n @ ("v" | "t"), _, self_closing) => {
                    // a start tag in a cell opens it; a self-closing one ends at once
                    let flag = if n == "v" { &mut st.in_v } else { &mut st.in_is_t };
                    if self_closing {
                        *flag = false;
                    } else if st.in_cell {
                        *flag = true;
                    }
                }
                xml::Tok::Start("rPh", _, self_closing) => st.in_rph = !self_closing,
                xml::Tok::End("rPh") => st.in_rph = false,
                xml::Tok::End("v") => st.in_v = false,
                xml::Tok::End("t") => st.in_is_t = false,
                xml::Tok::End("c") => {
                    st.orphan_end |= !st.any_cell;
                    st.in_cell = false;
                    st.characters();
                    return Some(st.cell());
                }
                xml::Tok::Text(t) => st.text(t, true),
                xml::Tok::CData(t) => st.text(t, false),
                _ => {}
            }
        }
    }
}

/// The tests count the bytes each walk of a part left in the file inflated.
#[cfg(test)]
impl Drop for Walker<'_> {
    fn drop(&mut self) {
        match (&self.label, &self.src) {
            (Some(l), Src::Stream(s)) => reads::record(l, s.at_end(), s.received()),
            (Some(l), Src::Par(p)) => reads::record(l, p.at_end(), p.received()),
            _ => {}
        }
    }
}

impl WalkState {
    /// The next row or cell of a workbook that is no `.xlsx`, as a worksheet's XML would write it.
    fn next_of(&mut self, cells: &mut workbooks::Cells<'_>) -> Option<SheetEv<'_>> {
        if std::mem::take(&mut self.waiting) {
            return Some(self.cell());
        }
        let Some(c) = cells.next() else {
            self.failed = cells.wrong().map(|w| match w {
                Wrong::TooLarge(what) => xml::StreamError::TooLarge(what),
                w => xml::StreamError::Read(wrong_text(w).into()),
            });
            return None;
        };
        let new_row = !self.any_cell || self.row != c.row as usize;
        (self.row, self.col) = (c.row as usize, c.col as usize);
        self.any_cell = true;
        self.style = c.style as usize;
        self.has_val = true;
        self.val.clear();
        self.ctype.clear();
        let (kind, text) = match &c.value {
            Held::Number(n) => {
                workbooks::digits(*n, &mut self.val);
                ("n", "")
            }
            Held::Digits(t) => ("n", &**t),
            Held::Moment(t) => ("d", &**t),
            Held::Logical(b) => ("b", if *b { "1" } else { "0" }),
            Held::Shared(i) => {
                self.val.push_str(&i.to_string());
                ("s", "")
            }
            Held::Text(t) => ("str", &**t),
            Held::Error(t) => ("e", &**t),
        };
        self.ctype.push_str(kind);
        self.val.push_str(text);
        if new_row {
            self.waiting = true;
            return Some(SheetEv::Row(self.row));
        }
        Some(self.cell())
    }

    fn cell(&mut self) -> SheetEv<'_> {
        let col = self.col;
        self.col = self.col.saturating_add(1);
        SheetEv::Cell(CellRef {
            row: self.row,
            col,
            ctype: &self.ctype,
            style: self.style,
            val: self.has_val.then_some(self.val.as_str()),
            inline: &self.inline,
        })
    }

    /// Reads the characters written `_x0041_` in the texts a cell holds itself.
    fn characters(&mut self) {
        let text = match self.ctype.as_str() {
            "str" => &mut self.val,
            "inlineStr" => &mut self.inline,
            _ => return,
        };
        if let std::borrow::Cow::Owned(read) = workbooks::characters(text) {
            *text = read;
        }
    }

    fn text(&mut self, t: &str, escaped: bool) {
        let t = if escaped {
            xml::unescape_cow(t)
        } else {
            std::borrow::Cow::Borrowed(t)
        };
        if self.in_v {
            self.has_val = true;
            self.val.push_str(&t);
        } else if self.in_is_t && !self.in_rph {
            self.inline.push_str(&t);
        }
    }
}

/// A cell's value, as `Excel.Workbook` reads it.
pub(crate) fn cell_value(c: &CellRef<'_>, book: (&[Rc<str>], &[bool], i64), culture: &CultureInfo) -> Value {
    let (shared, dates, shift) = book;
    match (c.ctype, c.val) {
        ("inlineStr", _) => Value::text(c.inline),
        (_, None) => Value::Null,
        ("s", Some(v)) => match v.trim().parse::<usize>().ok().and_then(|i| shared.get(i)) {
            Some(s) => Value::Text(s.clone()),
            None => Value::Null,
        },
        ("str", Some(v)) => Value::text(v),
        ("b", Some(v)) => Value::Logical(v.trim() == "1"),
        ("e", Some(v)) => Value::Error(Rc::new(MError {
            reason: "DataFormat.Error".into(),
            message: v.trim().to_string(),
            detail: Value::Null,
            parameters: Value::Null,
            code: Value::Null,
            view: false,
            file: None,
            described: false,
        })),
        ("d", Some(v)) => match crate::m::convert::datetime_from_text(v, culture) {
            Some((t, _)) => Value::DateTime(t),
            None => Value::text(v),
        },
        (_, Some(v)) => match v.trim().parse::<f64>() {
            Ok(n) if dates.get(c.style).copied().unwrap_or(false) => {
                // Serials 0..60 of the 1900 system sit before Excel's phantom
                // 1900-02-29: one day later in OLE terms (60 itself → 1900-03-01, a time of day
                // or a duration under a day → 1899-12-31).
                let phantom = if shift == 0 && (0.0..61.0).contains(&n) {
                    1.0
                } else {
                    0.0
                };
                let days = n + shift as f64 + phantom;
                match crate::m::convert::ole_ticks(days) {
                    Some(t) if days >= 1.0 || t >= 0 => Value::DateTime(t),
                    _ => Value::num(n),
                }
            }
            // Desktop keeps the cell's text as a decimal when it fits one.
            Ok(n) => match crate::m::value::Num::parse(v.trim()) {
                Some(x) => Value::Number(x),
                None => Value::num(n),
            },
            Err(_) => Value::text(v),
        },
    }
}

/// A sheet's cells as `Excel.Workbook` reads them into its `Data`, the rows `keep` says; `None`
/// when its text is not UTF-8 (the sheet is then as a part that is not there). A part that could
/// not be read is a `DataFormat.Error`.
fn read_sheet(interp: &mut Interp, book: &Book, s: &Sheet, keep: Keep) -> Res<Option<Grid>> {
    let shared = book.shared.as_slice();
    let parts = (shared, book.dates.as_slice(), book.shift);
    let key = book.used_key(s);
    // what a whole read of the same part found, when its rows are in order: the first rows
    // then end the read (the cells after them only widen the used range to the whole sheet's)
    let known = match keep {
        Keep::First(_) => key.and_then(|k| used_cache::get(&k)).filter(|e| e.ordered),
        _ => None,
    };
    // a read to the sheet's end walks it on several threads
    let whole = matches!(keep, Keep::All) || matches!(keep, Keep::First(_)) && known.is_none();
    let walk = if whole { book.walk_whole(s) } else { book.walk(s) };
    let Some(mut w) = walk else {
        return Ok(None);
    };
    let mut cells: Vec<(usize, usize, Value)> = Vec::new();
    // the used range: (first row, first column, last row, last column) of the non-null cells
    let mut used: Option<(usize, usize, usize, usize)> = None;
    let mut first_used: Option<usize> = None;
    // the cells holding a value, and whether the row numbers never went down
    let mut holding = 0u64;
    let (mut ordered, mut last) = (true, 0usize);
    // past the rows wanted: the first row not wanted (the rest is scanned for the used range)
    let mut window: Option<usize> = None;
    let mut fractions = std::collections::BTreeSet::new();
    let mut stopped = false;
    while let Some(ev) = w.next() {
        let row = match &ev {
            SheetEv::Row(r) => *r,
            SheetEv::Cell(c) => c.row,
        };
        ordered &= row >= last;
        last = row;
        match ev {
            SheetEv::Row(row) => {
                // rows come in ascending order (ECMA-376 Part 1, 18.3.1.73)
                if let Keep::Before(end) = keep
                    && row >= end
                {
                    stopped = true;
                    break;
                }
                if window.is_none()
                    && let (Some(k), Some(f)) = (keep.first_rows(), first_used)
                    && row >= f.saturating_add(k)
                {
                    if let Some(e) = &known {
                        used = e.used;
                        interp.tick(e.holding.saturating_sub(holding))?;
                        stopped = true;
                        break;
                    }
                    window = Some(f.saturating_add(k));
                }
            }
            SheetEv::Cell(c) => {
                if c.has_fraction() {
                    fractions.insert(c.col);
                }
                if let Some(win) = window {
                    if c.holds(shared.len()) {
                        if c.row < win {
                            // a cell of the rows wanted comes later in the file: read it all
                            drop(w);
                            return read_sheet(interp, book, s, Keep::All);
                        }
                        used = Some(widen(used, c.row, c.col));
                        holding += 1;
                        interp.tick(1)?;
                        if matches!(keep, Keep::Peek(_)) {
                            stopped = true;
                            break;
                        }
                    }
                    continue;
                }
                let kept = match (keep.first_rows(), first_used) {
                    (Some(k), Some(f)) => c.row < f.saturating_add(k),
                    _ => true,
                };
                if !kept {
                    // past the rows wanted: only whether it holds a value (as below)
                    if c.holds(shared.len()) {
                        used = Some(widen(used, c.row, c.col));
                        holding += 1;
                        interp.tick(1)?;
                    }
                    continue;
                }
                let v = cell_value(&c, parts, &interp.culture);
                if !v.is_null() {
                    cells.push((c.row, c.col, v));
                    used = Some(widen(used, c.row, c.col));
                    first_used.get_or_insert(c.row);
                    holding += 1;
                    interp.tick(1)?;
                    interp.check_rows(cells.len() / 16)?;
                }
            }
        }
    }
    match w.error() {
        Some(xml::StreamError::TooLarge(what)) => {
            return fatal(crate::Error::LimitExceeded((*what).into()));
        }
        Some(xml::StreamError::NotText) => return Ok(None),
        Some(xml::StreamError::Read(e)) => {
            return err(
                "DataFormat.Error",
                format!("The file is not a valid Excel workbook: {e}."),
            );
        }
        None => {}
    }
    if !stopped
        && w.at_end()
        && let Some(k) = key
    {
        used_cache::put(
            k,
            used_cache::Entry {
                used,
                holding,
                ordered,
                fractions: std::sync::Arc::new(fractions),
            },
        );
    }
    drop(w);
    let Some((min_r, min_c, max_r, max_c)) = used else {
        return Ok(Some(Grid {
            origin: (0, 0),
            rows: Vec::new(),
        }));
    };
    let mut h = max_r - min_r + 1;
    if let Some(k) = keep.first_rows() {
        // a row out of order may have moved the first used row up: the first `k` from there
        cells.retain(|c| c.0 < min_r.saturating_add(k));
        h = h.min(k);
    }
    let w = max_c - min_c + 1;
    interp.check_rows(h)?;
    if w > interp.limits.max_columns {
        return fatal(crate::Error::LimitExceeded(format!(
            "a sheet has more than {} columns",
            interp.limits.max_columns
        )));
    }
    interp.tick((h as u64).saturating_mul(w as u64))?;
    let mut rows = vec![vec![Value::Null; w]; h];
    for (r, c, v) in cells {
        if let Some(slot) = rows.get_mut(r - min_r).and_then(|row| row.get_mut(c - min_c)) {
            *slot = v;
        }
    }
    Ok(Some(Grid {
        origin: (min_r, min_c),
        rows,
    }))
}

/// The columns of the item `item` of a workbook file, 0-based, that have a number that is not whole in
/// its sheet, when a read of its first rows has scanned the rest ([`used_cache`]).
pub(crate) fn fractions(interp: &mut Interp, file: &Value, item: &str, kind: &str) -> Vec<usize> {
    let mut found = || {
        let path = unread_file(file).ok()??;
        let book = open_book(interp, BookFrom::File(path)).ok()?;
        let wanted = book_items(&book)
            .into_iter()
            .find(|(n, k, _, _)| *n == item && *k == kind)?
            .3;
        let (sheet, table) = match wanted {
            Wanted::Sheet(i) => (book.sheets.get(i)?, None),
            Wanted::Table(i, k) => {
                let s = book.sheets.get(i)?;
                (s, Some(book.tables(s).into_iter().nth(k)?.from.1))
            }
            Wanted::Name(i) => {
                let n = book.names.get(i)?;
                (book.sheets.get(n.sheet)?, Some(n.area.corners()?.0.1))
            }
        };
        let known = used_cache::get(&book.used_key(sheet)?)?;
        let from = table.or(known.used.map(|u| u.1))?;
        Some(
            known
                .fractions
                .iter()
                .filter_map(|c| c.checked_sub(from))
                .collect(),
        )
    };
    found().unwrap_or_default()
}

fn grid_table(interp: &mut Interp, g: Grid, headers: bool) -> Res<Value> {
    let w = g.rows.first().map_or(0, Vec::len);
    let t = make(interp, default_cols(w), g.rows)?;
    if headers { promote_all(interp, &t) } else { Ok(t) }
}
