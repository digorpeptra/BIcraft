//! A CSV file read region by region, each made a table by `Csv.Document` itself (G140, G1074;
//! docs/formats/data-sources.md, *Tables read in pieces*).
//!
//! Role: load csv (streaming)
//!
//! The evaluator reads a CSV file whole under [`Limits::max_bytes`](crate::Limits): a file over that cap is
//! refused. Here the file is cut where records end ([`crate::csvscan`]), so neither it nor its table is ever held
//! whole. A region's rows are the evaluator's, exactly: the region is parsed by `Csv.Document` itself (through
//! `lib::source`, so text values and error values are the ones the general path makes, not the CSV fast path's
//! typed cells). What the first record says of the whole file, its width, is given to the other regions. A form of
//! the call, or a text, that a region cannot tell as the whole file would is left to the evaluator.

use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Instant;

use bicraft_env::deadline;

use super::reuse::Cancel;
use super::{Env, Interp, lib};
use crate::codepage;
use crate::csvscan::{self, Dialect, Quoting, Stop};
use crate::m::ast::Expr;
use crate::m::value::{Func, Record, Res, Value};

impl Base {
    /// `Csv.Document(<file>, <options>)`, when its source is a file `File.Contents` gave.
    pub(super) fn of(interp: &mut Interp, f: &Value, args: &[Expr], env: &Env) -> Res<Option<Self>> {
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
            Value::Null => Some(",".to_string()),
            Value::Text(t) => Some(t.to_string()),
            // a field from each of these positions, as many in every record
            Value::List(l) if l.iter().all(|v| matches!(v, Value::Number(_))) => None,
            _ => return Ok(None),
        };
        if delim
            .as_ref()
            .is_some_and(|d| !Dialect::valid_delim(d.as_bytes()))
        {
            return Ok(None);
        }
        let width_from_first = match &columns {
            Value::Null => delim.is_some(),
            Value::Number(_) | Value::List(_) | Value::Type(_) => false,
            _ => return Ok(None),
        };
        if Mode::of(encoding).is_none() {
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
            extra_error: extra == Some(1.0),
            encoding,
            size: meta.len(),
        }))
    }
}

/// What [`Regions::next`] read.
pub(super) enum Region {
    /// `Csv.Document` of the next records.
    Table(Value),
    End,
    /// What only the evaluator reads, or says is wrong.
    Other,
}

/// The text of a CSV file cut where a record ends, region after region.
struct Cutter {
    file: std::fs::File,
    mode: Mode,
    encoding: Option<f64>,
    quoting: Quoting,
    /// What ends a field; `None` for one of fixed positions.
    delim: Option<String>,
    max_cell: usize,
    /// Bytes read at a time, and the most held.
    limit: usize,
    cap: usize,
    /// The bytes read and not given yet.
    buf: Vec<u8>,
    eof: bool,
    ended: bool,
    halted: Halted,
}

/// What stops a file being read: the end of the evaluation, or nobody wanting its regions any more.
struct Halted {
    cancel: Option<Cancel>,
    deadline: Option<Instant>,
    left: Arc<AtomicBool>,
}

impl Halted {
    fn now(&self) -> bool {
        self.left.load(Ordering::Relaxed)
            || self.cancel.as_ref().is_some_and(Cancel::is_raised)
            || self.deadline.is_some_and(|d| Instant::now() > d)
    }
}

/// What [`Cutter::next`] gives.
enum Cut {
    Text(String),
    End,
    /// What only the evaluator reads, or says is wrong.
    Other,
}

impl Cutter {
    fn next(&mut self) -> Cut {
        while !self.ended {
            let Some(eof) = read(&mut self.file, &mut self.buf, self.limit, self.cap, &self.halted) else {
                return Cut::Other;
            };
            self.eof = eof;
            // the text of the bytes, and those of a character that is not whole yet
            let bytes = std::mem::take(&mut self.buf);
            let (mut text, tail, single) = match self.mode {
                Mode::Utf8 => match String::from_utf8(bytes) {
                    Ok(text) => (text, Vec::new(), None),
                    Err(e) => {
                        let at = e.utf8_error();
                        let (whole, valid) = (at.error_len().is_none() && !eof, at.valid_up_to());
                        let mut bytes = e.into_bytes();
                        let tail = bytes.split_off(valid.min(bytes.len()));
                        match String::from_utf8(bytes) {
                            Ok(text) if whole => (text, tail, None),
                            _ => return Cut::Other,
                        }
                    }
                },
                // a byte order mark inside the text would be read as one by `decode`: not worth a guess
                Mode::Single
                    if [&[0xEF, 0xBB, 0xBF][..], &[0xFF, 0xFE], &[0xFE, 0xFF]]
                        .iter()
                        .any(|m| bytes.starts_with(m)) =>
                {
                    return Cut::Other;
                }
                Mode::Single => match lib::misc::decode(&bytes, self.encoding) {
                    Ok(text) => (text, Vec::new(), Some(bytes)),
                    Err(_) => return Cut::Other,
                },
            };
            let ends = match &self.delim {
                Some(delim) => records_end(
                    &text,
                    eof,
                    &Dialect {
                        quoting: self.quoting,
                        delim: delim.as_bytes(),
                        max_cell: self.max_cell,
                        max_fields: usize::MAX,
                    },
                ),
                None => Some(lines_end(&text, eof, self.quoting == Quoting::MCsv)),
            };
            let Some((at, end)) = ends else {
                return Cut::Other;
            };
            let left = text.get(at..).unwrap_or_default();
            self.buf = match single {
                None => [left.as_bytes(), &tail].concat(),
                // a byte a character
                Some(mut bytes) => {
                    let left = left.chars().count();
                    bytes.drain(..bytes.len().saturating_sub(left));
                    bytes
                }
            };
            self.ended = end;
            // a record that never ends is the evaluator's to refuse
            if eof && !end {
                return Cut::Other;
            }
            if at > 0 {
                text.truncate(at);
                return Cut::Text(text);
            }
        }
        Cut::End
    }
}

/// A CSV file read region by region, each made a table by `Csv.Document` itself.
pub(super) struct Regions {
    /// Where the regions come from: read here, or by a thread one ahead.
    from: Source,
    first: bool,
    width: usize,
}

enum Source {
    Here(Box<Cutter>),
    Ahead(Ahead),
}

/// A thread that reads the region after the one being evaluated. It has ended, and closed the file, once this is
/// dropped.
struct Ahead {
    from: Option<std::sync::mpsc::Receiver<Cut>>,
    left: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Ahead {
    /// The next region, unless the evaluation is stopped meanwhile.
    fn next(&self, interp: &Interp) -> Res<Cut> {
        loop {
            match self.from.as_ref().map(|f| f.recv_timeout(deadline::LOOK_EVERY)) {
                Some(Ok(cut)) => return Ok(cut),
                Some(Err(RecvTimeoutError::Timeout)) => interp.check_stop()?,
                // (a thread that stopped without a word)
                Some(Err(RecvTimeoutError::Disconnected)) | None => return Ok(Cut::Other),
            }
        }
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.left.store(true, Ordering::Relaxed);
        // (a region it holds out is taken by nobody: it ends)
        self.from = None;
        if let Some(thread) = self.thread.take() {
            // (what a panic there left unread was the evaluator's)
            let _ = thread.join();
        }
    }
}

impl Regions {
    /// The file of `base` read `size` bytes at a time; `None` when only the evaluator reads it.
    pub(super) fn of(interp: &mut Interp, base: &Base, size: usize) -> Res<Option<Self>> {
        let Some(mode) = Mode::of(base.encoding) else {
            return Ok(None);
        };
        let Ok(mut file) = std::fs::File::open(&base.full) else {
            return Ok(None);
        };
        let mut buf: Vec<u8> = Vec::new();
        let left = Arc::new(AtomicBool::new(false));
        let halted = Halted {
            cancel: interp.cancel.clone(),
            deadline: interp.deadline,
            left: Arc::clone(&left),
        };
        if read(&mut file, &mut buf, 3, usize::MAX, &halted).is_none() {
            interp.check_stop()?;
            return Ok(None);
        }
        // `decode`'s rules: a UTF-8 byte order mark goes, a UTF-16 one is read whole by the
        // evaluator; a file with the first is read as UTF-8, whatever its code page
        if buf.starts_with(&[0xFF, 0xFE]) || buf.starts_with(&[0xFE, 0xFF]) {
            return Ok(None);
        }
        let marked = buf == [0xEF, 0xBB, 0xBF];
        if marked {
            buf.clear();
        }
        interp.tick(base.size / 64)?;
        // (the regions of tests are tiny, but not thousands)
        let few = if cfg!(test) { base.size as usize / 50 } else { 0 };
        let limit = size.max(few).min(interp.limits.max_bytes).max(1);
        let mut cutter = Cutter {
            file,
            mode: if marked { Mode::Utf8 } else { mode },
            encoding: base.encoding,
            quoting: base.quoting,
            delim: base.delim.clone(),
            max_cell: interp.limits.max_cell_bytes,
            limit,
            cap: interp.limits.max_bytes,
            buf,
            eof: false,
            ended: false,
            halted,
        };
        // one region ahead, when there are several and a thread for it
        let ahead = base.size > limit as u64 && bicraft_scan::configured_threads() > 1;
        let from = if ahead {
            let (to, from) = std::sync::mpsc::sync_channel(0);
            let read = move || {
                loop {
                    let cut = cutter.next();
                    let last = !matches!(cut, Cut::Text(_));
                    if to.send(cut).is_err() || last {
                        return;
                    }
                }
            };
            let thread = std::thread::Builder::new().name("bicraft-m-read".into());
            match thread.spawn(read) {
                Ok(thread) => Source::Ahead(Ahead {
                    from: Some(from),
                    left,
                    thread: Some(thread),
                }),
                Err(_) => return Ok(None),
            }
        } else {
            Source::Here(Box::new(cutter))
        };
        Ok(Some(Self {
            from,
            first: true,
            width: 0,
        }))
    }

    /// The next region.
    pub(super) fn next(&mut self, interp: &mut Interp, base: &Base) -> Res<Region> {
        interp.check_stop()?;
        let cut = match &mut self.from {
            Source::Here(c) => c.next(),
            Source::Ahead(from) => from.next(interp)?,
        };
        // (a file no longer read is not another kind of file)
        interp.check_stop()?;
        let text = match cut {
            Cut::Text(text) => text,
            // (a file without a record has a table too)
            Cut::End if !self.first => return Ok(Region::End),
            Cut::End | Cut::Other => return Ok(Region::Other),
        };
        if text.len() > interp.limits.max_bytes {
            return Ok(Region::Other);
        }
        // (the file itself is not read: its place in the arguments is the text's)
        let mut vals = base.args.clone();
        vals.resize(vals.len().max(5), Value::Null);
        if !self.first && base.width_from_first {
            give_width(&mut vals, self.width);
        }
        let v = lib::source::csv_of(interp, &vals, Some(text))?;
        let Value::Table(t) = &v else {
            return Ok(Region::Other);
        };
        // (such an error names its row in the file)
        if base.extra_error && lib::table::has_error(t) {
            return Ok(Region::Other);
        }
        if self.first {
            self.width = t.columns.len();
        }
        self.first = false;
        Ok(Region::Table(v))
    }
}

/// A file and the `Csv.Document` call that reads it.
pub(super) struct Base {
    /// The file, resolved by `File.Contents` under the allow-list.
    full: PathBuf,
    /// `Csv.Document` and its arguments, evaluated once (the first one is the file, replaced by
    /// each region's text).
    pub(super) csv: Value,
    pub(super) args: Vec<Value>,
    /// What ends a field; `None` when it is a position.
    delim: Option<String>,
    quoting: Quoting,
    /// `Columns` was not given: the file's first record names the columns, so the first region's
    /// width is given to the others.
    width_from_first: bool,
    /// `ExtraValues.Error`: a record wider than the table has an error.
    extra_error: bool,
    /// The `Encoding` of the call (`decode`'s code page), which decides how a region is read.
    encoding: Option<f64>,
    /// The file's size, for the work ticks (`File.Contents` counts them).
    size: u64,
}

impl Base {
    /// The bytes of the file.
    pub(super) fn size(&self) -> u64 {
        self.size
    }
}

/// The library function `f` is, when it is one.
pub(super) fn builtin(f: &Value) -> Option<&'static str> {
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

impl Mode {
    /// That of the `Encoding` of a call; `None` for one whose text is read whole.
    fn of(encoding: Option<f64>) -> Option<Mode> {
        match encoding.map(|c| c as i64) {
            None | Some(65001) => Some(Mode::Utf8),
            Some(page) => codepage::one_byte(page).then_some(Mode::Single),
        }
    }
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

/// Bytes of a file read between two looks at what stops it.
const LOOK: usize = 1 << 20;

/// Reads up to `n` more bytes into `buf`; whether the file ended (its I/O error, a region
/// held past the byte cap `cap`, or a reading that is stopped: `None`).
fn read(file: &mut std::fs::File, buf: &mut Vec<u8>, n: usize, cap: usize, halted: &Halted) -> Option<bool> {
    // a record that never ends within the byte cap: the evaluator refuses the file itself
    if buf.len() > cap {
        return None;
    }
    buf.try_reserve(n).ok()?;
    let mut left = n;
    while left > 0 {
        if halted.now() {
            return None;
        }
        let some = left.min(LOOK);
        if file.by_ref().take(some as u64).read_to_end(buf).ok()? < some {
            return Some(true);
        }
        left = left.saturating_sub(some);
    }
    Some(false)
}

/// Where the last whole record of `text` ends, and whether the file ends there; `None` for a text value too long,
/// as the evaluator says.
fn records_end(text: &str, eof: bool, d: &Dialect<'_>) -> Option<(usize, bool)> {
    // without a quote, each line break ends a record
    if !eof && !text.as_bytes().contains(&b'"') && !d.delim.contains(&b'\n') {
        let last = text.bytes().rposition(|b| b == b'\n');
        return Some((last.map_or(0, |at| at.saturating_add(1)), false));
    }
    let out = csvscan::parse_chunk::<()>(text, 0, usize::MAX, eof, d, 0, || (), |_, _| true);
    match out.stop {
        Stop::End => Some((out.end, true)),
        Stop::Incomplete | Stop::Nominal => Some((out.end, false)),
        Stop::Halt | Stop::Bad(_) => None,
    }
}

/// [`records_end`] of a text of fixed positions: its records are lines, a break after an odd number of quotes being part
/// of one when quotes `span` them.
fn lines_end(text: &str, eof: bool, span: bool) -> (usize, bool) {
    if eof {
        return (text.len(), true);
    }
    let bytes = text.as_bytes();
    let mut last = bytes.iter().rposition(|b| *b == b'\n');
    if span && bytes.contains(&b'"') {
        let mut quoted = false;
        last = None;
        for (i, b) in bytes.iter().enumerate() {
            quoted ^= *b == b'"';
            if !quoted && *b == b'\n' {
                last = Some(i);
            }
        }
    }
    (last.map_or(0, |at| at.saturating_add(1)), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file nobody wants the regions of any more is not read on, even within a record that never ends.
    #[test]
    fn a_file_let_go_of_is_not_read_on() {
        let dir = crate::tempdir::TempDir::new("regions-left");
        let path = dir.join("t.csv");
        std::fs::write(&path, format!("a,b\n1,\"{}", "x\n".repeat(5_000))).unwrap();
        let left = Arc::new(AtomicBool::new(false));
        let mut cutter = Cutter {
            file: std::fs::File::open(&path).unwrap(),
            mode: Mode::Utf8,
            encoding: None,
            quoting: Quoting::MCsv,
            delim: Some(",".into()),
            max_cell: 1 << 20,
            limit: 100,
            cap: 1 << 20,
            buf: Vec::new(),
            eof: false,
            ended: false,
            halted: Halted {
                cancel: None,
                deadline: None,
                left: Arc::clone(&left),
            },
        };
        assert!(matches!(cutter.next(), Cut::Text(t) if t == "a,b\n"));
        let held = cutter.buf.len();
        left.store(true, Ordering::Relaxed);
        assert!(matches!(cutter.next(), Cut::Other));
        assert_eq!(cutter.buf.len(), held);
    }
}
