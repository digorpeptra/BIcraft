//! The fast path of the common CSV query (`docs/formats/data-sources.md`, *Fast CSV loading*):
//!
//! Role: load csv (fast-path)
//!
//! ```text
//! let
//!     Source = Csv.Document(File.Contents("…"), [Delimiter = ",", Columns = 6, Encoding = 65001, QuoteStyle = QuoteStyle.None]),
//!     #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),
//!     #"Changed Type" = Table.TransformColumnTypes(#"Promoted Headers", {{"Date", type date}, …}, "en-US")
//! in
//!     #"Changed Type"
//! ```
//!
//! (also without the last step or the last two, and as nested calls). Instead of building an M
//! value per cell, the file is read in blocks that end at a line break, each parsed on a worker
//! thread ([`super::csvrows`], with `Csv.Document`'s rules for records) and typed straight into
//! packed columns with the conversions `Table.TransformColumnTypes` and the load make
//! (`convert::convert_to`, then `super::cell` and the coercion), with exact fast forms for the
//! usual texts. This thread reads the file ahead of the workers and takes their blocks in the
//! file's order. A line break may sit inside a quoted field, so a block that ends inside a record
//! is noticed and the record is read again with the block after it: the result is always the
//! sequential one.
//!
//! The result is the evaluator's: same names, types, values, errors as blanks (or the first
//! value error with `strict_errors`), the same row, cell, step and time limits. Anything else
//! (another shape, an option or type this path does not handle, an error the evaluator
//! reports) returns `None` and the evaluator runs the query as before. The file is not capped
//! by [`crate::Limits::max_bytes`] here but by `max_file_bytes` and the memory budget
//! `max_load_bytes`.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Mutex, mpsc};

use super::ast::{Bindings, Expr};
use super::convert::{self, CultureInfo};
use super::csvrows::{Part, Shape};
use super::eval::{Env, Interp};
use super::lib::{self, opt_number, text};
use super::value::{Column, Facet, Flow, Func, Kind, MType, Num, Value};
use crate::csvscan::{self, Budget, Dialect, Quoting, Rec, Scan, Stop};
use crate::value::{self as cv, Coercion};
use crate::{
    CellValue, Chunk, ChunkColumn, ColumnData, DataType, DateKind, Error, SourceOptions, TableData, Values,
};

/// Bytes a table kept whole is sized from (tiny in tests, as [`BLOCK`]).
const REGION: usize = if cfg!(test) { 3001 } else { 64 << 20 };
/// Most and fewest bytes read per block (tiny in tests, so small files exercise the streaming).
const BLOCK: usize = if cfg!(test) { 211 } else { 4 << 20 };
const MIN_BLOCK: usize = if cfg!(test) { 97 } else { 256 << 10 };

/// The recognised query.
struct Plan {
    path: String,
    full: PathBuf,
    size: u64,
    delim: String,
    quoting: Quoting,
    encoding: Option<f64>,
    /// `Columns = n`.
    width: Option<usize>,
    /// `ExtraValues.Error`: a record wider than the table falls back to the evaluator.
    extra_error: bool,
    promote: bool,
    ops: Vec<(String, MType)>,
    culture: CultureInfo,
}

/// Why the fast path stops.
enum Outcome {
    /// The evaluator runs the query.
    Fallback,
    /// The evaluator's error for this query.
    Fail(Error),
}

impl From<Error> for Outcome {
    fn from(e: Error) -> Self {
        Outcome::Fail(e)
    }
}

impl From<Flow> for Outcome {
    fn from(f: Flow) -> Self {
        match f {
            Flow::Fatal(e) => Outcome::Fail(e),
            Flow::Err(_) => Outcome::Fallback,
        }
    }
}

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it). `interp` is a fresh interpreter for `opts`.
#[cfg(test)]
pub(super) fn try_load(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
) -> Option<Result<TableData, Error>> {
    try_load_into(main, interp, opts, None, false).map(|r| r.map(|(t, _)| t))
}

/// Receives the rows of a table in consecutive chunks (each a table of the same columns).
pub type Sink<'s> = &'s mut (dyn FnMut(TableData) -> Result<(), Error> + Send);

/// A [`Sink`] also given, with each chunk, the error values each of its columns held (loaded
/// as blanks).
pub type CountSink<'s> = &'s mut (dyn FnMut(crate::Chunk, &[usize]) -> Result<(), Error> + Send);

/// [`try_load`], handing the rows to `sink` block by block when there is one (`packed`: their
/// columns may be packed, `super::load_m_chunks`): the table
/// returned then has the columns and no rows, with the row count beside it. A sink that saw
/// rows before a `None` (the evaluator runs the query after all) must drop them. An error after
/// some chunks (a value error found at the end) is an error of the whole load.
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let plan = match plan(main, interp, opts) {
        Ok(p) => p,
        Err(Outcome::Fallback) => return None,
        Err(Outcome::Fail(e)) => return Some(Err(e)),
    };
    match load(&plan, interp, opts, sink, packed) {
        Ok(t) => Some(Ok(t)),
        Err(Outcome::Fallback) => None,
        Err(Outcome::Fail(e)) => Some(Err(e)),
    }
}

/// The steps of the query, read through the `let` bindings without evaluating them.
pub(super) struct Steps<'e> {
    bindings: Option<&'e Bindings>,
    shared: Vec<Rc<str>>,
    env: Env,
}

impl<'e> Steps<'e> {
    /// The steps of `main` and its result's expression.
    pub(super) fn of(main: &'e Expr, interp: &mut Interp, opts: &SourceOptions) -> (Self, &'e Expr) {
        let (bindings, body) = match main {
            Expr::Let(b, body) => (Some(b), &**body),
            e => (None, e),
        };
        let env = bindings.map(|b| interp.lazy_frame(b, &None));
        let steps = Steps {
            bindings,
            shared: opts.shared.iter().map(|(n, _)| Rc::from(n.as_str())).collect(),
            env,
        };
        (steps, body)
    }

    fn bound(&self, name: &str) -> bool {
        self.bindings.is_some_and(|b| b.iter().any(|(n, _)| &**n == name))
            || self.shared.iter().any(|n| &**n == name)
    }

    pub(super) fn resolve(&self, mut e: &'e Expr) -> &'e Expr {
        for _ in 0..64 {
            let Expr::Ident(n) = e else { break };
            let Some(x) = self.bindings.and_then(|b| b.iter().find(|(name, _)| name == n)) else {
                break;
            };
            e = &x.1;
        }
        e
    }

    /// The arguments of `e` when it calls the library function `name` (by a name no binding
    /// shadows) with an accepted number of arguments.
    pub(super) fn call(&self, interp: &mut Interp, e: &'e Expr, name: &str) -> Option<&'e [Expr]> {
        let Expr::Call(f, args) = e else { return None };
        let Expr::Ident(n) = &**f else { return None };
        if self.bound(n) {
            return None;
        }
        let Ok(Value::Function(func)) = interp.eval(f, &self.env) else {
            return None;
        };
        match &*func {
            Func::Builtin(b) if b.name == name && args.len() >= b.min && args.len() <= b.max => Some(args),
            _ => None,
        }
    }

    /// The value of an argument (`None`: null); `None` when it raises.
    pub(super) fn value(&self, interp: &mut Interp, e: Option<&Expr>) -> Option<Value> {
        self.eval(interp, e).ok()
    }

    fn eval(&self, interp: &mut Interp, e: Option<&Expr>) -> Result<Value, Outcome> {
        match e {
            None => Ok(Value::Null),
            Some(e) => interp.eval(e, &self.env).map_err(|_| Outcome::Fallback),
        }
    }
}

pub(super) fn supported(t: &MType) -> bool {
    t.fields.is_none()
        && matches!(
            t.kind,
            Kind::Any
                | Kind::AnyNonNull
                | Kind::Text
                | Kind::Number
                | Kind::Logical
                | Kind::Date
                | Kind::DateTime
                | Kind::Time
                | Kind::Duration
        )
}

fn plan(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Result<Plan, Outcome> {
    use Outcome::Fallback;
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (types_args, after_types) = match steps.call(interp, top, "Table.TransformColumnTypes") {
        Some(a) => (Some(a), steps.resolve(a.first().ok_or(Fallback)?)),
        None => (None, top),
    };
    let (promote_args, after_promote) = match steps.call(interp, after_types, "Table.PromoteHeaders") {
        Some(a) => (Some(a), steps.resolve(a.first().ok_or(Fallback)?)),
        None => (None, after_types),
    };
    let csv_args = steps
        .call(interp, after_promote, "Csv.Document")
        .ok_or(Fallback)?;
    let content = steps.resolve(csv_args.first().ok_or(Fallback)?);
    let fc_args = steps.call(interp, content, "File.Contents").ok_or(Fallback)?;
    if fc_args.len() != 1 {
        return Err(Fallback);
    }
    let path_v = steps.eval(interp, fc_args.first())?;
    let path = text(&path_v).map_err(|_| Fallback)?.to_string();

    // Csv.Document's options, read as `csv_document` reads them.
    let a: Vec<Value> = (1..5)
        .map(|i| steps.eval(interp, csv_args.get(i)))
        .collect::<Result<_, _>>()?;
    let get = |i: usize| a.get(i - 1).cloned().unwrap_or(Value::Null);
    let mut columns = get(1);
    let mut delimiter = get(2);
    let mut extra = opt_number(&get(3)).map_err(|_| Fallback)?;
    let mut encoding = opt_number(&get(4)).map_err(|_| Fallback)?;
    let mut quote_style = 1.0;
    if let Value::Record(r) = get(1) {
        columns = r.get("Columns").cloned().unwrap_or(Value::Null);
        delimiter = r.get("Delimiter").cloned().unwrap_or(Value::Null);
        if let Some(e) = r.get("ExtraValues") {
            extra = opt_number(e).map_err(|_| Fallback)?;
        }
        if let Some(e) = r.get("Encoding") {
            encoding = opt_number(e).map_err(|_| Fallback)?;
        }
        if let Some(q) = r.get("QuoteStyle") {
            quote_style = opt_number(q).map_err(|_| Fallback)?.unwrap_or(1.0);
        }
        if let Some(Value::Number(n)) = r.get("CsvStyle")
            && n.f() != 0.0
        {
            return Err(Fallback);
        }
    }
    let delim = match &delimiter {
        Value::Null => ",".to_string(),
        Value::Text(t) => t.to_string(),
        _ => return Err(Fallback),
    };
    if !Dialect::valid_delim(delim.as_bytes()) {
        return Err(Fallback);
    }
    let width = match &columns {
        Value::Null => None,
        Value::Number(_) => Some(lib::table::column_count_arg(interp, &columns).map_err(|_| Fallback)?),
        _ => return Err(Fallback),
    };
    let extra = extra.map(|e| e as i64);
    if extra == Some(0) {
        return Err(Fallback);
    }
    if !matches!(
        encoding.map(|c| c as i64),
        None | Some(65001 | 1200 | 1201 | 1252 | 28591 | 20127)
    ) {
        return Err(Fallback);
    }

    if let Some(pa) = promote_args {
        let o = steps.eval(interp, pa.get(1))?;
        lib::culture_arg(interp, &o).map_err(|_| Fallback)?;
    }
    let mut ops = Vec::new();
    let mut culture = interp.culture.clone();
    if let Some(ta) = types_args {
        let list = steps.eval(interp, ta.get(1))?;
        let c = steps.eval(interp, ta.get(2))?;
        culture = lib::culture_arg(interp, &c).map_err(|_| Fallback)?;
        for p in lib::table::pairs(&list).map_err(|_| Fallback)? {
            let name = text(p.first().unwrap_or(&Value::Null))
                .map_err(|_| Fallback)?
                .to_string();
            let ty = lib::mtype(p.get(1).unwrap_or(&Value::Null)).map_err(|_| Fallback)?;
            if !supported(&ty) || ops.iter().any(|(n, _): &(String, MType)| *n == name) {
                return Err(Fallback);
            }
            ops.push((name, ty));
        }
    }
    let (full, size) = lib::files::file_to_stream(interp, &path).map_err(|_| Fallback)?;
    if size > interp.limits.max_file_bytes {
        return Err(Outcome::Fail(Error::LimitExceeded(format!(
            "file `{path}` is larger than {} bytes",
            interp.limits.max_file_bytes
        ))));
    }
    Ok(Plan {
        path,
        full,
        size,
        delim,
        quoting: if quote_style == 1.0 {
            Quoting::MCsv
        } else {
            Quoting::MNone
        },
        encoding,
        width,
        extra_error: extra == Some(1),
        promote: promote_args.is_some(),
        ops,
        culture,
    })
}

/// The fast form of a column's conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fast {
    /// Untyped, `any` or `text`: the text.
    Text,
    Int,
    Currency,
    Number,
    Date,
    General,
}

/// One column's conversion.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spec {
    kind: Kind,
    nullable: bool,
    facet: Facet,
    pub(super) declared: DataType,
    pub(super) fast: Fast,
}

impl Spec {
    fn text() -> Self {
        Spec {
            kind: Kind::Any,
            nullable: true,
            facet: Facet::None,
            declared: DataType::String,
            fast: Fast::Text,
        }
    }

    fn of(t: &MType) -> Result<Self, Outcome> {
        let declared = match super::column_type(t) {
            Ok(Some(d)) => d,
            Ok(None) => return Ok(Self::text()),
            Err(_) => return Err(Outcome::Fallback),
        };
        let fast = match (t.kind, t.facet) {
            (Kind::Text, _) => Fast::Text,
            (Kind::Number, Facet::Int64) => Fast::Int,
            (Kind::Number, Facet::Currency) => Fast::Currency,
            (Kind::Number, Facet::None | Facet::Double) => Fast::Number,
            (Kind::Date | Kind::DateTime, _) => Fast::Date,
            _ => Fast::General,
        };
        Ok(Spec {
            kind: t.kind,
            nullable: t.nullable,
            facet: t.facet,
            declared,
            fast,
        })
    }
}

/// Why a cell did not convert.
pub(super) enum CellErr {
    /// `super::cell` refused the value (`strict_errors`).
    Cell(String),
    /// The coercion to the column type failed.
    Coerce(String),
    /// The conversion raised what the evaluator would stop on.
    Fatal,
}

/// The evaluator's conversion of one text cell; `erred` is set when it is an error value
/// (loaded as a blank).
fn general(
    s: &str,
    spec: &Spec,
    c: &CultureInfo,
    nulls: bool,
    erred: &mut bool,
) -> Result<CellValue, CellErr> {
    let ty = MType {
        kind: spec.kind,
        nullable: spec.nullable,
        facet: spec.facet,
        fields: None,
        ext: None,
    };
    let v = match Value::store(convert::convert_to(&Value::text(s), &ty, c)) {
        Ok(v) => v,
        Err(_) => return Err(CellErr::Fatal),
    };
    let cell = super::cell(&v, Some(spec.declared), nulls).map_err(CellErr::Cell)?;
    if matches!(v, Value::Error(_)) {
        *erred = true;
    }
    cv::coerce(
        cell,
        spec.declared,
        Coercion {
            parse_text: false,
            format_text: false,
        },
    )
    .map_err(CellErr::Coerce)
}

/// One text cell, as `TransformColumnTypes` and the load convert it; `erred` is set when it
/// converts to an error value (loaded as a blank).
pub(super) fn convert_cell(
    s: &str,
    spec: &Spec,
    c: &CultureInfo,
    (sep, nulls): (Option<u8>, bool),
    buf: &mut String,
    erred: &mut bool,
) -> Result<CellValue, CellErr> {
    match spec.fast {
        Fast::Text => return Ok(CellValue::Text(s.to_string())),
        Fast::General => {}
        // An empty text converts to an error, loaded as a blank.
        _ if s.is_empty() && nulls => {
            *erred = true;
            return Ok(CellValue::Null);
        }
        Fast::Int => {
            if let Some(i) = cv::fast_int(s) {
                return Ok(CellValue::Int(i));
            }
        }
        Fast::Currency => {
            if let Some(v) = sep.and_then(|sep| cv::fast_fixed(s, sep)) {
                return Ok(CellValue::Decimal(v));
            }
        }
        Fast::Number => {
            if let Some(n) = sep
                .and_then(|sep| cv::fast_plain_number(s, sep, buf))
                .and_then(Num::parse)
            {
                return Ok(CellValue::Real(n.f()));
            }
        }
        Fast::Date => {
            if let Some(d) = cv::fast_iso_day(s) {
                return Ok(CellValue::DateTime(d as f64));
            }
        }
    }
    general(s, spec, c, nulls, erred)
}

/// The table being loaded.
struct Loader<'p, 's> {
    plan: &'p Plan,
    /// Where each block's rows go (`None`: kept in `cols`).
    sink: Option<CountSink<'s>>,
    packed: bool,
    nulls: bool,
    header: Option<Header>,
    cols: Vec<Vec<CellValue>>,
    /// The first blocks of a table kept whole, until it can be sized, and their text's bytes.
    first: Vec<Part>,
    first_bytes: usize,
    rows: usize,
    records: usize,
    text_bytes: usize,
    /// Bytes held for the whole load: the table kept, a UTF-16 file's text.
    held: usize,
    cell_errs: Vec<Option<(usize, String)>>,
    coerce_errs: Vec<Option<(usize, String)>>,
    budget: Budget,
    sized: bool,
}

struct Header {
    names: Vec<Rc<str>>,
    specs: Vec<Spec>,
}

impl<'p> Loader<'p, '_> {
    fn dialect(&self, max_cell: usize) -> Dialect<'p> {
        Dialect {
            quoting: self.plan.quoting,
            delim: self.plan.delim.as_bytes(),
            max_cell,
            max_fields: usize::MAX,
        }
    }

    fn too_long(interp: &Interp) -> Outcome {
        Outcome::Fail(Error::LimitExceeded(format!(
            "a text value is longer than {} bytes",
            interp.limits.max_cell_bytes
        )))
    }

    /// Reads the first record (names and width); the offset where data starts, or `None` when
    /// the text ends inside it.
    fn header(&mut self, interp: &mut Interp, text: &str, eof: bool) -> Result<Option<usize>, Outcome> {
        let d = self.dialect(interp.limits.max_cell_bytes);
        let mut rec = Rec::new();
        let next = match csvscan::scan(text, 0, eof, &d, usize::MAX, &mut rec) {
            Scan::Record(next) => next,
            Scan::Incomplete => return Ok(None),
            Scan::Bad(_) => return Err(Self::too_long(interp)),
            // An empty file: the evaluator's table has no columns.
            Scan::End => return Err(Outcome::Fallback),
        };
        let n = rec.count();
        let width = match self.plan.width {
            Some(w) => w,
            None => {
                lib::table::column_count_arg(interp, &Value::num(n as f64)).map_err(|_| Outcome::Fallback)?
            }
        };
        if self.plan.extra_error && n > width {
            return Err(Outcome::Fallback);
        }
        let mut names: Vec<Rc<str>> = Vec::with_capacity(width);
        if self.plan.promote {
            let mut cols: Vec<Column> = Vec::with_capacity(width);
            for i in 0..width {
                let s = rec.field(text, i).map_or("", |f| f.0);
                let default = format!("Column{}", i + 1);
                let name = lib::table::unique_name(&cols, if s.is_empty() { &default } else { s });
                cols.push(Column {
                    name: name.clone(),
                    ty: MType::any(),
                });
                names.push(name);
            }
            self.records = 1;
            interp.tick(2).map_err(Outcome::from)?;
        } else {
            names.extend((1..=width).map(|i| Rc::from(format!("Column{i}"))));
        }
        let mut specs = vec![Spec::text(); width];
        for (name, ty) in &self.plan.ops {
            let i = names
                .iter()
                .position(|n| **n == **name)
                .ok_or(Outcome::Fallback)?;
            if let Some(s) = specs.get_mut(i) {
                *s = Spec::of(ty)?;
            }
        }
        self.cols = (0..width).map(|_| Vec::new()).collect();
        self.cell_errs = vec![None; width];
        self.coerce_errs = vec![None; width];
        self.header = Some(Header { names, specs });
        Ok(Some(if self.plan.promote { next } else { 0 }))
    }

    /// What the records are read into, once the header is known.
    fn shape(&self, max_cell: usize) -> Result<Shape<'p>, Outcome> {
        let h = self.header.as_ref().ok_or(Outcome::Fallback)?;
        let culture = &self.plan.culture;
        Ok(Shape {
            dialect: self.dialect(max_cell),
            specs: h.specs.clone(),
            culture,
            sep: u8::try_from(culture.decimal).ok().filter(u8::is_ascii),
            nulls: self.nulls,
            extra_error: self.plan.extra_error,
            packed: self.packed && self.sink.is_some(),
        })
    }

    /// Counts `bytes` beside what the whole load holds.
    fn need(&mut self, bytes: usize) -> Result<(), Outcome> {
        let bytes = self.held.saturating_add(bytes);
        self.budget
            .need(bytes, &format!("loading `{}`", self.plan.path))
            .map_err(Outcome::Fail)
    }

    /// Takes the columns read from the next `bytes` bytes of the text (`last`: its end), with
    /// `buffers` bytes held beside the table.
    fn take(
        &mut self,
        interp: &mut Interp,
        mut part: Part,
        stop: Stop,
        (bytes, last, buffers): (usize, bool, usize),
    ) -> Result<(), Outcome> {
        if part.fallback {
            return Err(Outcome::Fallback);
        }
        // Limits in the evaluator's order: rows as records are read, then a long text.
        self.records = self.records.saturating_add(part.records);
        interp.check_rows(self.records).map_err(Outcome::from)?;
        if let Stop::Bad(_) = stop {
            return Err(Self::too_long(interp));
        }
        let ops = self.plan.ops.len() as u64;
        interp
            .tick((part.records as u64).saturating_mul(2 + ops))
            .map_err(Outcome::from)?;
        for (errs, more) in [
            (&mut self.cell_errs, &mut part.cell_errs),
            (&mut self.coerce_errs, &mut part.coerce_errs),
        ] {
            for (e, pe) in errs.iter_mut().zip(more.iter_mut()) {
                if e.is_none()
                    && let Some((r, m)) = pe.take()
                {
                    *e = Some((self.rows + r, m));
                }
            }
        }
        self.rows += part.records;
        let width = part.cols.len();
        if self.sink.is_some() {
            let cells = part
                .records
                .saturating_mul(width)
                .saturating_mul(csvscan::CELL_BYTES);
            self.need(cells.saturating_add(part.text_bytes).saturating_add(buffers))?;
            if part.records > 0 && width > 0 {
                let chunk = self.chunk(part.cols)?;
                if let Some(sink) = self.sink.as_mut() {
                    sink(chunk, &part.errors).map_err(Outcome::Fail)?;
                }
            }
            return Ok(());
        }
        self.text_bytes = self.text_bytes.saturating_add(part.text_bytes);
        if self.sized {
            self.keep(part);
        } else {
            self.first_bytes = self.first_bytes.saturating_add(bytes);
            self.first.push(part);
            if last || self.first_bytes >= REGION {
                self.size(interp, last, buffers)?;
            }
        }
        self.held = self
            .cols
            .iter()
            .map(|c| c.capacity().saturating_mul(csvscan::CELL_BYTES))
            .fold(self.text_bytes, usize::saturating_add);
        self.need(buffers)
    }

    /// Adds a block's rows to the table kept whole.
    fn keep(&mut self, part: Part) {
        for (col, more) in self.cols.iter_mut().zip(part.cols) {
            col.append(&mut more.into_cells());
        }
    }

    /// The table's size, estimated from its first blocks, before keeping anything.
    fn size(&mut self, interp: &Interp, all: bool, buffers: usize) -> Result<(), Outcome> {
        self.sized = true;
        let parts = std::mem::take(&mut self.first);
        let records = self.rows;
        if records > 0 {
            let est = if all {
                records
            } else {
                (self.plan.size as f64 * records as f64 / self.first_bytes.max(1) as f64) as usize + 1
            };
            let per_row = self.text_bytes as f64 / records as f64;
            self.need(csvscan::table_bytes(est, self.cols.len(), per_row).saturating_add(buffers))?;
            let cap = (est as f64 * 1.03) as usize + 1024;
            let cap = cap.min(interp.limits.max_rows.saturating_add(1));
            for c in &mut self.cols {
                c.reserve_exact(cap);
            }
        }
        parts.into_iter().for_each(|p| self.keep(p));
        Ok(())
    }

    /// The table and its row count (with a sink, the columns without rows).
    fn finish(mut self) -> Result<(TableData, usize), Outcome> {
        let Some(h) = &self.header else {
            return Err(Outcome::Fallback);
        };
        let cell_errs = std::mem::take(&mut self.cell_errs);
        let coerce_errs = std::mem::take(&mut self.coerce_errs);
        for ((name, ce), oe) in h.names.iter().zip(cell_errs).zip(coerce_errs) {
            if let Some((row, message)) = ce.or(oe) {
                return Err(Outcome::Fail(Error::Value {
                    row,
                    column: name.to_string(),
                    message,
                }));
            }
        }
        let cols = std::mem::take(&mut self.cols);
        let table = self.table(cols)?;
        // A table without columns has no rows, whatever the records.
        let rows = match (&self.sink, table.columns().is_empty()) {
            (_, true) => 0,
            (Some(_), false) => self.rows,
            (None, false) => table.row_count(),
        };
        Ok((table, rows))
    }

    /// The M date type each column is declared with.
    fn date_kinds(&self, h: &Header) -> Vec<Option<DateKind>> {
        h.names
            .iter()
            .map(|n| {
                let (_, ty) = self.plan.ops.iter().find(|(name, _)| **name == **n)?;
                match ty.kind {
                    Kind::Date => Some(DateKind::Date),
                    Kind::Time => Some(DateKind::Time),
                    Kind::DateTime => Some(DateKind::DateTime),
                    Kind::DateTimeZone => Some(DateKind::DateTimeZone),
                    Kind::Duration => Some(DateKind::Duration),
                    _ => None,
                }
            })
            .collect()
    }

    /// A block's columns `cols` (one per header column) as a chunk.
    fn chunk(&self, cols: Vec<Values>) -> Result<Chunk, Outcome> {
        let h = self.header.as_ref().ok_or(Outcome::Fallback)?;
        let columns = h.names.iter().zip(&h.specs).zip(cols);
        let columns = columns
            .map(|((name, spec), values)| ChunkColumn {
                name: name.to_string(),
                data_type: spec.declared,
                values,
            })
            .collect();
        let mut data = Chunk::new(columns).map_err(Outcome::Fail)?;
        data.set_date_kinds(self.date_kinds(h));
        Ok(data)
    }

    /// The columns `cols` (one per header column) as a table.
    fn table(&self, cols: Vec<Vec<CellValue>>) -> Result<TableData, Outcome> {
        let h = self.header.as_ref().ok_or(Outcome::Fallback)?;
        let columns = h
            .names
            .iter()
            .zip(&h.specs)
            .zip(cols)
            .map(|((name, spec), mut values)| {
                if values.capacity() > values.len().saturating_add(values.len() / 8).saturating_add(4096) {
                    values.shrink_to_fit();
                }
                ColumnData {
                    name: name.to_string(),
                    data_type: spec.declared,
                    values,
                }
            })
            .collect();
        let mut data = TableData::new(columns).map_err(Outcome::Fail)?;
        data.set_date_kinds(self.date_kinds(h));
        Ok(data)
    }
}

/// The file's bytes in blocks that end at a line break.
struct Blocks<'p> {
    from: Box<dyn Read>,
    /// The code page of the bytes (`None`: UTF-8).
    page: Option<i64>,
    /// Bytes per block.
    size: usize,
    /// `QuoteStyle.Csv`: a line break may sit inside a quoted field.
    quoted: bool,
    /// Bytes read after the last block's end.
    rest: Vec<u8>,
    /// Buffers given back, used again.
    spare: Vec<Vec<u8>>,
    done: bool,
    plan: &'p Plan,
}

impl Blocks<'_> {
    /// The next block, or `None` after the last. `loader`'s budget covers a line longer than a
    /// block, for which more is read.
    fn next(&mut self, loader: &mut Loader<'_, '_>) -> Result<Option<Vec<u8>>, Outcome> {
        if self.done {
            return Ok(None);
        }
        let mut buf = self.spare.pop().unwrap_or_default();
        buf.clear();
        buf.append(&mut self.rest);
        loop {
            let more = self.size.max(buf.len());
            buf.try_reserve(more).map_err(|_| Outcome::Fallback)?;
            let got = self
                .from
                .by_ref()
                .take(more as u64)
                .read_to_end(&mut buf)
                .map_err(|_| Outcome::Fallback)?;
            if got < more {
                self.done = true;
                return Ok(Some(buf));
            }
            if let Some(end) = block_end(&buf, self.quoted) {
                self.rest.extend_from_slice(buf.get(end..).unwrap_or_default());
                buf.truncate(end);
                return Ok(Some(buf));
            }
            loader.need(buf.capacity().saturating_mul(2))?;
        }
    }

    /// The text of a block.
    fn text(bytes: Vec<u8>, page: Option<i64>) -> Option<String> {
        if page.is_none() || bytes.is_ascii() {
            match String::from_utf8(bytes) {
                Ok(s) => Some(s),
                Err(e) => lib::misc::decode_part(e.as_bytes(), None),
            }
        } else {
            lib::misc::decode_part(&bytes, page)
        }
    }
}

/// Where a block of `b` ends: after its last line break, the last one with an even number of
/// quotes before it when a line break may be quoted (after a stray quote none may be: the last one
/// then). Only a guess there, checked when the blocks are put together.
fn block_end(b: &[u8], quoted: bool) -> Option<usize> {
    let mut inside = quoted && b.iter().filter(|c| **c == b'"').count() % 2 == 1;
    let mut last = None;
    for (i, c) in b.iter().enumerate().rev() {
        match c {
            b'\n' if !inside => return Some(i + 1),
            b'\n' if last.is_none() => last = Some(i + 1),
            b'"' if quoted => inside = !inside,
            _ => {}
        }
    }
    // a file whose lines end with a CR alone: after one that no LF follows
    last.or_else(|| {
        let before = b.split_last().map_or(b, |(_, before)| before);
        before.iter().rposition(|c| *c == b'\r').map(|i| i + 1)
    })
}

/// A block a worker reads.
struct Job {
    index: usize,
    bytes: Vec<u8>,
    page: Option<i64>,
    last: bool,
}

/// A block read: its text, the columns of its whole records, where the first record not read
/// starts and why the reading stopped.
struct Block {
    index: usize,
    text: String,
    part: Part,
    end: usize,
    stop: Stop,
    last: bool,
}

/// Reads `text`, which starts at a record. With `QuoteStyle.None` a line break always ends a
/// record, so a block is read as a text of its own; else a record may go on in the next one.
fn read_block(index: usize, text: String, last: bool, shape: &Shape<'_>) -> Block {
    let whole = last || shape.dialect.quoting == Quoting::MNone;
    let (part, end, stop) = shape.read(&text, whole);
    Block {
        index,
        text,
        part,
        end,
        stop,
        last,
    }
}

impl Job {
    /// `None`: the evaluator runs the query.
    fn read(self, shape: &Shape<'_>) -> Option<Block> {
        let (index, last) = (self.index, self.last);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let text = Blocks::text(self.bytes, self.page)?;
            Some(read_block(index, text, last, shape))
        }))
        .ok()
        .flatten()
    }
}

/// A record that goes on after its block: its text so far, read again once `goal` bytes are
/// there (twice what was read in vain, so a long record costs time in proportion to its length).
#[derive(Default)]
struct Tail {
    text: String,
    goal: usize,
}

/// Hands the next block, in the file's order, to `loader`; returns its buffer.
fn put(
    loader: &mut Loader<'_, '_>,
    interp: &mut Interp,
    shape: &Shape<'_>,
    tail: &mut Tail,
    mut block: Block,
    buffers: usize,
) -> Result<Vec<u8>, Outcome> {
    if !tail.text.is_empty() {
        tail.text.push_str(&block.text);
        if !block.last && tail.text.len() < tail.goal {
            loader.need(tail.text.capacity().saturating_add(buffers))?;
            return Ok(block.text.into_bytes());
        }
        block = read_block(block.index, std::mem::take(&mut tail.text), block.last, shape);
    }
    let Block {
        text,
        part,
        end,
        stop,
        last,
        ..
    } = block;
    loader.take(interp, part, stop, (end, last, buffers))?;
    if let Some(rest) = text.get(end..)
        && !last
        && !rest.is_empty()
    {
        tail.text.push_str(rest);
        tail.goal = rest.len().saturating_mul(2);
    }
    Ok(text.into_bytes())
}

/// Reads the header, then every record, the blocks parsed on `threads` workers.
fn stream(
    loader: &mut Loader<'_, '_>,
    interp: &mut Interp,
    mut blocks: Blocks<'_>,
    threads: usize,
) -> Result<(), Outcome> {
    let mut text = String::new();
    let start = loop {
        let Some(bytes) = blocks.next(loader)? else {
            return Err(Outcome::Fallback);
        };
        text.push_str(&Blocks::text(bytes, blocks.page).ok_or(Outcome::Fallback)?);
        if let Some(start) = loader.header(interp, &text, blocks.done)? {
            break start;
        }
    };
    let shape = loader.shape(interp.limits.max_cell_bytes)?;
    let shape = &shape;
    let mut tail = Tail::default();
    // the header's block, without it: UTF-8 whatever the file's code page
    text.drain(..start);
    let first = Job {
        index: 0,
        bytes: text.into_bytes(),
        page: None,
        last: blocks.done,
    };
    let left = blocks.plan.size as usize / blocks.size;
    let workers = threads.min(left);
    if first.last || workers <= 1 {
        let mut job = Some(first);
        while let Some(j) = job {
            let (index, held) = (j.index, j.bytes.capacity().saturating_mul(2));
            let block = j.read(shape).ok_or(Outcome::Fallback)?;
            let spare = put(loader, interp, shape, &mut tail, block, held)?;
            blocks.spare.push(spare);
            job = blocks.next(loader)?.map(|bytes| Job {
                index: index + 1,
                bytes,
                page: blocks.page,
                last: blocks.done,
            });
        }
        return Ok(());
    }
    // declared before the scope, so that the workers can borrow it
    let (jobs, queue) = mpsc::channel::<Job>();
    let queue = Mutex::new(queue);
    std::thread::scope(|scope| {
        // dropped when this returns, which ends the workers
        let jobs = jobs;
        let (done, results) = mpsc::channel::<Option<Block>>();
        for _ in 0..workers {
            let (done, queue) = (done.clone(), &queue);
            let work = move || {
                loop {
                    let job = match queue.lock() {
                        Ok(queue) => queue.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    if done.send(job.read(shape)).is_err() {
                        return;
                    }
                }
            };
            std::thread::Builder::new()
                .name("bicraft-csv".into())
                .spawn_scoped(scope, work)
                .map_err(|_| Outcome::Fallback)?;
        }
        drop(done);
        // blocks given to the workers and not taken back yet: one each, and a few ahead of them
        let window = workers.saturating_add(3);
        let held = window.saturating_mul(blocks.size).saturating_mul(2);
        let mut waiting: BTreeMap<usize, Block> = BTreeMap::new();
        let (mut sent, mut taken) = (0usize, 0usize);
        let mut job = Some(first);
        loop {
            while let Some(j) = job.take() {
                jobs.send(j).map_err(|_| Outcome::Fallback)?;
                sent += 1;
                if sent - taken >= window {
                    break;
                }
                job = blocks.next(loader)?.map(|bytes| Job {
                    index: sent,
                    bytes,
                    page: blocks.page,
                    last: blocks.done,
                });
            }
            if taken == sent {
                return Ok(());
            }
            let block = loop {
                if let Some(b) = waiting.remove(&taken) {
                    break b;
                }
                // a worker that stopped leaves the query to the evaluator
                let b = results.recv().ok().flatten().ok_or(Outcome::Fallback)?;
                waiting.insert(b.index, b);
            };
            taken += 1;
            let spare = put(loader, interp, shape, &mut tail, block, held)?;
            blocks.spare.push(spare);
            job = blocks.next(loader)?.map(|bytes| Job {
                index: sent,
                bytes,
                page: blocks.page,
                last: blocks.done,
            });
        }
    })
}

fn load(
    plan: &Plan,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Result<(TableData, usize), Outcome> {
    interp.tick(plan.size / 64).map_err(Outcome::from)?;
    let limits = interp.limits;
    let mut loader = Loader {
        plan,
        sink,
        packed,
        nulls: !opts.strict_errors,
        header: None,
        cols: Vec::new(),
        first: Vec::new(),
        first_bytes: 0,
        rows: 0,
        records: 0,
        text_bytes: 0,
        held: 0,
        cell_errs: Vec::new(),
        coerce_errs: Vec::new(),
        budget: Budget::new(&limits),
        sized: false,
    };
    let mut file = std::fs::File::open(&plan.full).map_err(|_| Outcome::Fallback)?;
    let mut rest = Vec::new();
    file.by_ref()
        .take(3)
        .read_to_end(&mut rest)
        .map_err(|_| Outcome::Fallback)?;
    let utf16 = rest.starts_with(&[0xFF, 0xFE]) || rest.starts_with(&[0xFE, 0xFF]);
    let mut page = plan.encoding.map(|c| c as i64).filter(|c| *c != 65001);
    if rest == [0xEF, 0xBB, 0xBF] {
        // a byte order mark wins over the code page
        rest.clear();
        page = None;
    }
    let threads = csvscan::threads();
    let mut blocks = Blocks {
        from: Box::new(file),
        page,
        size: (plan.size as usize / threads.saturating_mul(2)).clamp(MIN_BLOCK, BLOCK),
        quoted: plan.quoting == Quoting::MCsv,
        rest,
        spare: Vec::new(),
        done: false,
        plan,
    };
    if utf16 || matches!(page, Some(1200 | 1201)) {
        // two bytes a unit: decoded whole, as the evaluator does
        let size = usize::try_from(plan.size).unwrap_or(usize::MAX);
        loader.need(size.saturating_mul(4))?;
        let mut bytes = std::mem::take(&mut blocks.rest);
        blocks
            .from
            .read_to_end(&mut bytes)
            .map_err(|_| Outcome::Fallback)?;
        let text = lib::misc::decode(&bytes, plan.encoding).map_err(Outcome::from)?;
        loader.held = text.capacity();
        blocks.from = Box::new(std::io::Cursor::new(text.into_bytes()));
        blocks.page = None;
    }
    stream(&mut loader, interp, blocks, threads)?;
    loader.finish()
}
