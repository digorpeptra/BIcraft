//! The first rows of a step after a sort, read from a CSV file region by region (G140;
//! docs/formats/data-sources.md, *First rows only*).
//!
//! Role: load csv (streaming)
//!
//! `Table.FirstN(Table.Sort(<step>, …), n)` needs the keys of every row, and the evaluator reads
//! a CSV file whole under [`Limits::max_bytes`](crate::Limits): a file over that cap is refused.
//! When the step under the sort is a chain of the row-wise steps over
//! `Csv.Document(File.Contents(…))` — `Table.PromoteHeaders`, `Table.TransformColumnTypes`,
//! `Table.SelectRows`, `Table.AddColumn`, `Table.RenameColumns`, `Table.RemoveColumns`,
//! `Table.ReorderColumns` — the file
//! is read in regions instead, and each region's rows go through those steps into the bounded
//! heap of [`TopRows`](super::lib::table::TopRows), so neither the file nor its table is ever
//! held whole: the memory is the heap's and one region's.
//!
//! The region's rows are the evaluator's, exactly: the region is parsed by `Csv.Document` itself
//! (through `lib::source`, so text values and error values are the ones the general path makes,
//! not the CSV fast path's typed cells) and the steps are the evaluator's own functions, called
//! on the region's table. A region starts where the previous one ended, at a record boundary of
//! the file's dialect ([`crate::csvscan`]); `Table.PromoteHeaders` needs the file's first record,
//! so that record is put before each region's own rows and promoted again. Anything else keeps
//! the current path.

use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;

use super::{Env, Interp, lib};
use crate::csvscan::{self, Dialect, Quoting, Rec, Scan, Stop};
use crate::m::ast::Expr;
use crate::m::value::{Func, Record, Res, Table, Value};

/// Bytes read per region (tiny in tests, so small files exercise the streaming).
#[cfg(not(test))]
const REGION: usize = 8 << 20;
#[cfg(test)]
const REGION: usize = 3001;

/// Most steps walked from the sort down to the file.
const MAX_STEPS: usize = 64;

/// The steps of one region: the values they are called with, once, beside the table.
type Step = (Value, Vec<Value>);

/// The first `n` rows of `Table.Sort(<t>, crit)` when `t`'s rows are a CSV file's through the
/// row-wise steps: the table of the best rows, and whether they are all of its rows. `None` for
/// any other shape, which the evaluator then evaluates as before.
pub(super) fn first_rows(
    interp: &mut Interp,
    t: &Expr,
    env: &Env,
    crit: &Value,
    n: usize,
) -> Res<Option<(Value, bool)>> {
    // `Csv.Document` under a row hint reads only its first records (another preview)
    if interp.row_hint.is_some() {
        return Ok(None);
    }
    let Some(plan) = Plan::of(interp, t, env)? else {
        return Ok(None);
    };
    plan.first_rows(interp, crit, n)
}

/// The recognised query: a chain of row-wise steps over a CSV file.
struct Plan {
    /// The file, resolved by `File.Contents` under the allow-list.
    full: PathBuf,
    /// `Csv.Document` and its arguments, evaluated once (the first one is the file, replaced by
    /// each region's text).
    csv: Value,
    args: Vec<Value>,
    delim: String,
    quoting: Quoting,
    /// `Columns` was not given: the file's first record names the columns, so the first region's
    /// width is given to the others.
    width_from_first: bool,
    /// The steps above `Csv.Document`, bottom-up: the function and its arguments after the table.
    steps: Vec<Step>,
    /// `Table.PromoteHeaders` is the first step: each region needs the file's header record.
    promote: bool,
    /// The `Encoding` of the call (`decode`'s code page), which decides how a region is read.
    encoding: Option<f64>,
    /// The file's size, for the work ticks (`File.Contents` counts them).
    size: u64,
}

impl Plan {
    /// The plan of `e`, when it is the shape; the arguments it reads are evaluated as the
    /// evaluator reads them.
    fn of(interp: &mut Interp, e: &Expr, env: &Env) -> Res<Option<Self>> {
        let mut steps = Vec::new();
        let Some(base) = Self::walk(interp, e, env.clone(), &mut steps)? else {
            return Ok(None);
        };
        steps.reverse();
        // the header promotion, when the chain has one, is the step on the file
        let promote = match steps.first() {
            Some((f, _)) => builtin(f) == Some("Table.PromoteHeaders"),
            None => false,
        };
        if !promote
            && steps
                .iter()
                .any(|(f, _)| builtin(f) == Some("Table.PromoteHeaders"))
        {
            return Ok(None);
        }
        Ok(Some(Plan {
            full: base.full,
            csv: base.csv,
            args: base.args,
            delim: base.delim,
            quoting: base.quoting,
            width_from_first: base.width_from_first,
            steps,
            promote,
            encoding: base.encoding,
            size: base.size,
        }))
    }

    fn walk(interp: &mut Interp, e: &Expr, env: Env, steps: &mut Vec<Step>) -> Res<Option<Base>> {
        if steps.len() >= MAX_STEPS {
            return Ok(None);
        }
        match e {
            // a step of the query, not evaluated yet: its expression, in its own scope
            Expr::Ident(name) => {
                let Some((frame, i)) = interp.pending(&env, name) else {
                    return Ok(None);
                };
                let Some(expr) = Interp::pending_expr(&frame, i) else {
                    return Ok(None);
                };
                Self::walk(interp, &expr, Some(frame), steps)
            }
            Expr::Call(fe, args) => {
                let f = interp.eval(fe, &env)?;
                let name = builtin(&f).unwrap_or("");
                if name == "Csv.Document" {
                    let Some(base) = Self::base(interp, &f, args, &env)? else {
                        return Ok(None);
                    };
                    return Ok(Some(base));
                }
                if !ROW_WISE.contains(&name) {
                    return Ok(None);
                }
                let mut vals = Vec::with_capacity(args.len().saturating_sub(1));
                for a in args.iter().skip(1) {
                    vals.push(interp.eval(a, &env)?);
                }
                steps.push((f, vals));
                match args.first() {
                    Some(input) => Self::walk(interp, input, env, steps),
                    None => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    /// `Csv.Document(<file>, <options>)`, when its source is a file `File.Contents` gave.
    fn base(interp: &mut Interp, f: &Value, args: &[Expr], env: &Env) -> Res<Option<Base>> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(interp.eval(a, env)?);
        }
        let full = match vals.first() {
            Some(Value::Binary(b)) => match b.file_path() {
                Some(p) => p.to_path_buf(),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        // the options, read as `lib::source::csv_document` reads them
        let mut columns = lib::arg(&vals, 1).clone();
        let mut delimiter = lib::arg(&vals, 2).clone();
        let mut extra = lib::opt_number(lib::arg(&vals, 3))?;
        let mut encoding = lib::opt_number(lib::arg(&vals, 4))?;
        let mut quote_style = 1.0;
        if let Value::Record(r) = lib::arg(&vals, 1) {
            columns = r.get("Columns").cloned().unwrap_or(Value::Null);
            delimiter = r.get("Delimiter").cloned().unwrap_or(Value::Null);
            if let Some(e) = r.get("ExtraValues") {
                extra = lib::opt_number(e)?;
            }
            if let Some(e) = r.get("Encoding") {
                encoding = lib::opt_number(e)?;
            }
            if let Some(q) = r.get("QuoteStyle") {
                quote_style = lib::opt_number(q)?.unwrap_or(1.0);
            }
            if let Some(s) = r.get("CsvStyle")
                && !matches!(s, Value::Null)
                && !matches!(s, Value::Number(n) if n.f() == 0.0)
            {
                return Ok(None);
            }
        }
        // the last column holds lists: the evaluator's
        if extra.map(|e| e as i64) == Some(0) {
            return Ok(None);
        }
        let delim = match &delimiter {
            Value::Null => ",".to_string(),
            Value::Text(t) => t.to_string(),
            _ => return Ok(None),
        };
        if !Dialect::valid_delim(delim.as_bytes()) {
            return Ok(None);
        }
        let width_from_first = match &columns {
            Value::Null => true,
            Value::Number(_) | Value::List(_) | Value::Type(_) => false,
            _ => return Ok(None),
        };
        let modes = [None, Some(65001), Some(1252), Some(28591), Some(20127)];
        if !modes.contains(&encoding.map(|c| c as i64)) {
            return Ok(None);
        }
        let Ok(meta) = std::fs::metadata(&full) else {
            return Ok(None);
        };
        if !meta.is_file() {
            return Ok(None);
        }
        Ok(Some(Base {
            full,
            csv: f.clone(),
            args: vals,
            delim,
            quoting: if quote_style == 1.0 {
                Quoting::MCsv
            } else {
                Quoting::MNone
            },
            width_from_first,
            encoding,
            size: meta.len(),
        }))
    }

    /// Reads the file region by region into the best `n` rows by `crit`.
    fn first_rows(&self, interp: &mut Interp, crit: &Value, n: usize) -> Res<Option<(Value, bool)>> {
        let mut mode = match self.encoding.map(|c| c as i64) {
            None | Some(65001) => Mode::Utf8,
            Some(1252 | 28591 | 20127) => Mode::Single,
            _ => return Ok(None),
        };
        let Ok(mut file) = std::fs::File::open(&self.full) else {
            return Ok(None);
        };
        let limit = REGION.min(interp.limits.max_bytes.max(1)).max(1);
        let mut buf: Vec<u8> = Vec::new();
        let Some(mut eof) = read(&mut file, &mut buf, limit, interp.limits.max_bytes) else {
            return Ok(None);
        };
        // `decode`'s rules: a UTF-8 byte order mark goes, a UTF-16 one is read whole by the
        // evaluator
        if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
            return Ok(None);
        }
        if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
            // `decode` reads a file with a UTF-8 byte order mark as UTF-8, whatever its code page
            buf.drain(..3);
            mode = Mode::Utf8;
        }
        interp.tick(self.size / 64)?;
        let d = Dialect {
            quoting: self.quoting,
            delim: self.delim.as_bytes(),
            max_cell: interp.limits.max_cell_bytes,
            max_fields: usize::MAX,
        };
        let mut heap: Option<lib::table::TopRows> = None;
        let mut template: Option<Table> = None;
        let mut header = String::new();
        let mut first = true;
        let mut width = 0usize;
        let mut total = 0usize;
        loop {
            let Some(text) = decode_region(&buf, mode, self.encoding, eof) else {
                return Ok(None);
            };
            let Some((consumed, end)) = records_end(&text, eof, &d, interp)? else {
                return Ok(None);
            };
            // where the records end among the bytes: a character of a single-byte code page may take two or three as text
            let read_to = match mode {
                Mode::Utf8 => consumed,
                Mode::Single => text.get(..consumed).unwrap_or("").chars().count(),
            };
            if first && self.promote && header.is_empty() {
                let mut rec = Rec::new();
                match csvscan::scan(&text, 0, eof, &d, 0, &mut rec) {
                    Scan::Record(next) => header = text.get(..next).unwrap_or("").to_string(),
                    Scan::Incomplete => {}
                    Scan::Bad(_) => {
                        interp.check_text(interp.limits.max_cell_bytes.saturating_add(1))?;
                        return Ok(None);
                    }
                    Scan::End => return Ok(None),
                }
                // the header record is not whole yet: read more of it
                if header.is_empty() {
                    if eof {
                        return Ok(None);
                    }
                    buf.drain(..read_to.min(buf.len()));
                    eof = match read(&mut file, &mut buf, limit, interp.limits.max_bytes) {
                        Some(e) => e,
                        None => return Ok(None),
                    };
                    continue;
                }
            }
            let body = text.get(..consumed).unwrap_or("");
            if !body.is_empty() {
                let region = match (first, self.promote) {
                    (false, true) => format!("{header}{body}"),
                    _ => body.to_string(),
                };
                if region.len() > interp.limits.max_bytes {
                    return Ok(None);
                }
                let mut vals = self.args.clone();
                if let Some(v) = vals.first_mut() {
                    *v = Value::text(region);
                }
                if !first && self.width_from_first {
                    give_width(&mut vals, width);
                }
                let v = interp.call(&self.csv, vals)?;
                let t = match &v {
                    Value::Table(t) => t,
                    _ => return Ok(None),
                };
                if first {
                    width = t.columns.len();
                }
                let mut v = v;
                for (f, args) in &self.steps {
                    let mut vals = Vec::with_capacity(args.len().saturating_add(1));
                    vals.push(v);
                    vals.extend(args.iter().cloned());
                    v = interp.call(f, vals)?;
                }
                let Value::Table(t) = v else {
                    return Ok(None);
                };
                total = total.saturating_add(t.rows.len());
                interp.check_rows(total)?;
                match heap.as_mut() {
                    Some(h) => h.push(interp, &t.rows)?,
                    None => {
                        let Some(mut h) = lib::table::TopRows::new(&t, crit, n, true)? else {
                            return Ok(None);
                        };
                        h.push(interp, &t.rows)?;
                        heap = Some(h);
                        template = Some(Table {
                            columns: t.columns.clone(),
                            rows: Vec::new().into(),
                            keys: t.keys.clone(),
                            partition: t.partition.clone(),
                            cube: None,
                        });
                    }
                }
                first = false;
                if end {
                    break;
                }
            } else if eof {
                return Ok(None);
            }
            buf.drain(..read_to.min(buf.len()));
            if eof {
                return Ok(None);
            }
            eof = match read(&mut file, &mut buf, limit, interp.limits.max_bytes) {
                Some(e) => e,
                None => return Ok(None),
            };
        }
        let (Some(heap), Some(template)) = (heap, template) else {
            return Ok(None);
        };
        let all = heap.seen() <= n;
        Ok(Some((Value::table(heap.finish(&template)), all)))
    }
}

/// The file and `Csv.Document` of [`Plan::of`], before the steps above it are read.
struct Base {
    full: PathBuf,
    csv: Value,
    args: Vec<Value>,
    delim: String,
    quoting: Quoting,
    width_from_first: bool,
    encoding: Option<f64>,
    size: u64,
}

/// The steps of the editor's row transforms, which a region's table can take as the whole table
/// would (the table is not otherwise read: no index, fill or skip depends on the rows before).
const ROW_WISE: [&str; 7] = [
    "Table.PromoteHeaders",
    "Table.TransformColumnTypes",
    "Table.SelectRows",
    "Table.AddColumn",
    "Table.RenameColumns",
    "Table.RemoveColumns",
    "Table.ReorderColumns",
];

/// The library function `f` is, when it is one.
fn builtin(f: &Value) -> Option<&'static str> {
    match f {
        Value::Function(func) => match &**func {
            Func::Builtin(b) => Some(b.name),
            _ => None,
        },
        _ => None,
    }
}

/// How a region's bytes become text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// UTF-8, cut only between characters.
    Utf8,
    /// A single-byte code page (`lib::misc::decode`), where every byte is one character.
    Single,
}

/// `Csv.Document`'s `Columns` given as the first region's width: the file's other regions name
/// their columns as the whole file's first record does.
fn give_width(args: &mut Vec<Value>, width: usize) {
    let width = Value::num(width as f64);
    match args.get_mut(1) {
        Some(Value::Record(r)) => {
            let mut fields: Vec<(Rc<str>, Value)> =
                r.names.iter().cloned().zip(r.values.iter().cloned()).collect();
            match fields.iter_mut().find(|(n, _)| &**n == "Columns") {
                Some((_, v)) => *v = width,
                None => fields.push((Rc::from("Columns"), width)),
            }
            let (names, values): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
            let record = Record {
                names: Rc::new(names),
                values: values.into(),
                view_error: r.view_error,
                ty: r.ty.clone(),
            };
            if let Some(slot) = args.get_mut(1) {
                *slot = Value::Record(Rc::new(record));
            }
        }
        Some(v @ Value::Null) => *v = width,
        None => args.push(width),
        // an explicit count, names or a type: the same columns in every region
        Some(_) => {}
    }
}

/// Reads up to `n` more bytes into `buf`; whether the file ended (its I/O error, or a region
/// held past the byte cap `cap`: `None`).
fn read(file: &mut std::fs::File, buf: &mut Vec<u8>, n: usize, cap: usize) -> Option<bool> {
    // a record that never ends within the byte cap: the evaluator refuses the file itself
    if buf.len() > cap {
        return None;
    }
    buf.try_reserve(n).ok()?;
    let got = file.by_ref().take(n as u64).read_to_end(buf).ok()?;
    Some(got < n)
}

/// The text of a region, or `None` when the bytes are not text this path reads (the evaluator's
/// own decoding then answers).
fn decode_region(buf: &[u8], mode: Mode, encoding: Option<f64>, eof: bool) -> Option<String> {
    match mode {
        // a byte order mark inside the text would be read as one by `decode`: not worth a guess
        Mode::Single
            if [&[0xEF, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]]
                .iter()
                .any(|m| buf.starts_with(m)) =>
        {
            None
        }
        Mode::Single => lib::misc::decode(buf, encoding).ok(),
        Mode::Utf8 => match std::str::from_utf8(buf) {
            Ok(s) => Some(s.to_string()),
            // an incomplete character at the end waits for the next region
            Err(e) if e.error_len().is_none() && !eof => {
                std::str::from_utf8(buf.get(..e.valid_up_to()).unwrap_or_default())
                    .ok()
                    .map(str::to_string)
            }
            Err(_) => None,
        },
    }
}

/// Where the last whole record of `text` ends, and whether the file ends there.
fn records_end(text: &str, eof: bool, d: &Dialect<'_>, interp: &Interp) -> Res<Option<(usize, bool)>> {
    let out = csvscan::parse_chunk::<()>(text, 0, usize::MAX, eof, d, 0, || (), |_, _| true);
    Ok(match out.stop {
        Stop::End => Some((out.end, true)),
        Stop::Incomplete | Stop::Nominal => Some((out.end, false)),
        Stop::Halt => None,
        // a text value too long, as the evaluator reads it
        Stop::Bad(_) => {
            interp.check_text(interp.limits.max_cell_bytes.saturating_add(1))?;
            None
        }
    })
}
