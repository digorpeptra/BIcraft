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
//! (also without the last step or the last two, and as nested calls; with `Table.ReplaceValue` steps
//! before the last one that make a mark such as `NA` null or rewrite a separator of its columns of
//! numbers, and before or after it, that make a text null or rewrite a part of the texts of its columns of
//! texts, [`Edit`]; of a file unpacked by `Binary.Decompress(…, Compression.GZip)`; and of a file the
//! query takes out of an archive, [`archived`]). Instead of building an M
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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;
use std::sync::{Mutex, mpsc};

use super::ast::{Bindings, Expr, ListItem};
use super::convert::{self, CultureInfo};
use super::csvrows::{Edit, Part, Shape};
use super::eval::{Env, Interp};
use super::fastload::{Chosen, Columns, choices};
use super::lib::{self, opt_number, text};
use super::value::{Facet, Flow, Func, Kind, LazyFile, MType, Packing, Value};
use super::written::{self, Moment};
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
    file: LazyFile,
    /// The bytes of the text, about for a packed file.
    size: u64,
    delim: String,
    quoting: Quoting,
    encoding: Option<f64>,
    /// `Columns = n`.
    width: Option<usize>,
    /// `ExtraValues.Error`: a record wider than the table falls back to the evaluator.
    extra_error: bool,
    promote: bool,
    /// The `Table.ReplaceValue` steps before the types, and those after them, in order: the columns and
    /// what each does.
    edits: Vec<Replaced>,
    edits_after: Vec<Replaced>,
    ops: Vec<(String, MType)>,
    chosen: Chosen,
    culture: CultureInfo,
}

/// Why the fast path stops.
pub(super) enum Outcome {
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

/// Deepest expression read for its names.
const MAX_NESTED: usize = 64;
/// A `Table.ReplaceValue` step: its columns and what it does.
type Replaced = (Vec<String>, Edit);

/// Most `Table.ReplaceValue` steps read before the types, or after them.
const MAX_EDITS: usize = 64;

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

/// The bytes of the text `main` reads, about, and its columns, when it has the shape of a query read here.
pub(super) fn columns(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<(u64, Columns)> {
    let plan = plan(main, interp, opts).ok()?;
    let (mut loader, blocks) = open(&plan, interp, opts, None, false).ok()?;
    let mut blocks = Blocks {
        size: MIN_BLOCK.min(1 << 16),
        ..blocks
    };
    begin(&mut loader, interp, &mut blocks).ok()?;
    let header = loader.header?;
    let columns = header.names.iter().zip(&header.specs);
    let columns = columns.map(|(name, spec)| (name.to_string(), spec.kind, spec.facet));
    Some((plan.size, columns.collect()))
}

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

    /// Whether `e`, with the steps it reads, only reads local files and takes their bytes apart: the
    /// functions it names are `File.Contents`, `Folder.Files` and those of bytes, lists, numbers and texts.
    pub(super) fn only_takes_apart(&self, e: &Expr) -> bool {
        const FAMILIES: [&str; 8] = [
            "Binary.",
            "BinaryEncoding.",
            "Compression.",
            "List.",
            "Number.",
            "Occurrence.",
            "Text.",
            "Folder.Files",
        ];
        let mut names = Vec::new();
        if !free_names(e, &mut Vec::new(), &mut names, 0) {
            return false;
        }
        let mut seen: HashSet<Rc<str>> = HashSet::new();
        while let Some(n) = names.pop() {
            if !seen.insert(Rc::clone(&n)) {
                continue;
            }
            let step = self.bindings.and_then(|b| b.iter().find(|(name, _)| *name == n));
            let known = match step {
                Some((_, x)) => free_names(x, &mut Vec::new(), &mut names, 0),
                None if self.bound(&n) => false,
                None => &*n == "File.Contents" || FAMILIES.iter().any(|f| n.starts_with(f)),
            };
            if !known {
                return false;
            }
        }
        true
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

/// The names `e` reads that are not its own (`own`: those around it), added to `out`; `false` for an
/// expression of a kind that taking a file out of an archive does not use.
fn free_names(e: &Expr, own: &mut Vec<Rc<str>>, out: &mut Vec<Rc<str>>, depth: usize) -> bool {
    if depth > MAX_NESTED {
        return false;
    }
    let depth = depth + 1;
    let kept = own.len();
    let mut all =
        |list: &[&Expr], own: &mut Vec<Rc<str>>| list.iter().all(|e| free_names(e, own, out, depth));
    let read = match e {
        Expr::Const(_) => true,
        Expr::Ident(n) => {
            if !own.contains(n) {
                out.push(Rc::clone(n));
            }
            true
        }
        Expr::Let(b, body) => {
            own.extend(b.iter().map(|(n, _)| Rc::clone(n)));
            b.iter().all(|(_, x)| all(&[x], own)) && all(&[body], own)
        }
        Expr::Func(params, body) => {
            own.extend(params.iter().map(|p| Rc::clone(&p.name)));
            all(&[body], own)
        }
        // (a field's name hides nothing here: one read as a step is only one more name looked at)
        Expr::Record(fields) => fields.iter().all(|(_, x)| all(&[x], own)),
        Expr::If(a, b, c) => all(&[a, b, c], own),
        Expr::Call(f, args) => all(&[f], own) && args.iter().all(|a| all(&[a], own)),
        Expr::Field(x, ..) | Expr::Unary(_, x) | Expr::Error(x) => all(&[x], own),
        Expr::Item(a, b, _) | Expr::Binary(_, a, b) => all(&[a, b], own),
        Expr::List(items) => items.iter().all(|i| match i {
            ListItem::One(x) => all(&[x], own),
            ListItem::Range(a, b) => all(&[a, b], own),
        }),
        _ => false,
    };
    own.truncate(kept);
    read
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
                | Kind::DateTimeZone
                | Kind::Time
                | Kind::Duration
        )
}

/// The replacement a `Table.ReplaceValue` call makes, and its columns, when [`Shape`] can make it on some
/// of them ([`before_types`]): of a text by null, or of a part of the texts by another.
fn edit(steps: &Steps<'_>, interp: &mut Interp, args: &[Expr]) -> Option<Replaced> {
    let [_, old, new, replacer, columns] = args else {
        return None;
    };
    let mut value = |e: &Expr| steps.value(interp, Some(e));
    let old = text(&value(old)?).ok()?.to_string();
    let new = value(new)?;
    let Value::Function(f) = value(replacer)? else {
        return None;
    };
    let Func::Builtin(replacer) = &*f else { return None };
    let columns = match value(columns)? {
        Value::List(names) => names
            .iter()
            .map(|n| text(n).ok().map(|n| n.to_string()))
            .collect::<Option<Vec<_>>>()?,
        _ => return None,
    };
    let edit = match (replacer.name, new) {
        ("Replacer.ReplaceValue", Value::Null) => Edit::Blank(old),
        ("Replacer.ReplaceText", Value::Text(new)) if !old.is_empty() => Edit::Part(old, new.to_string()),
        _ => return None,
    };
    Some((columns, edit))
}

/// Whether `e` can be made on the texts of a column of type `fast` before they are converted: any on
/// texts, else of a text without a digit by null, or of a character that numbers have neither as a digit,
/// a sign nor a decimal separator.
fn before_types(e: &Edit, fast: Fast) -> bool {
    match (e, fast) {
        (_, Fast::Text) => true,
        (_, Fast::General) => false,
        (Edit::Blank(old), _) => {
            !old.is_empty()
                && !old.bytes().any(|b| b.is_ascii_digit())
                && cv::parse_bool(old.trim()).is_none()
        }
        (Edit::Part(old, _), Fast::Int | Fast::Number | Fast::Currency) => separator(old),
        (Edit::Part(..), _) => false,
    }
}

/// The `Table.ReplaceValue` steps that end with `top`, and the step they start from.
fn replaced<'e>(
    steps: &Steps<'e>,
    interp: &mut Interp,
    top: &'e Expr,
) -> Result<(Vec<Replaced>, &'e Expr), Outcome> {
    use Outcome::Fallback;
    let (mut edits, mut from) = (Vec::new(), top);
    while edits.len() < MAX_EDITS
        && let Some(a) = steps.call(interp, from, "Table.ReplaceValue")
    {
        edits.push(edit(steps, interp, a).ok_or(Fallback)?);
        from = steps.resolve(a.first().ok_or(Fallback)?);
    }
    edits.reverse();
    Ok((edits, from))
}

/// Whether `old` is one character that no number read in place has ([`super::csvrows`]).
fn separator(old: &str) -> bool {
    let mut chars = old.chars();
    let one = chars.next().filter(|_| chars.next().is_none());
    one.is_some_and(|c| !c.is_ascii() || matches!(c, ' ' | '\''))
}

fn plan(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Result<Plan, Outcome> {
    use Outcome::Fallback;
    let (steps, body) = Steps::of(main, interp, opts);
    let (last, top) = choices(&steps, interp, steps.resolve(body)).ok_or(Fallback)?;
    let (mut edits_after, top) = replaced(&steps, interp, top)?;
    let (types_args, after_types) = match steps.call(interp, top, "Table.TransformColumnTypes") {
        Some(a) => (Some(a), steps.resolve(a.first().ok_or(Fallback)?)),
        None => (None, top),
    };
    let (first, after_types) = choices(&steps, interp, after_types).ok_or(Fallback)?;
    // (one of a column that is not there any more is the evaluator's to report)
    let there = |name| first.iter().all(|(keep, names)| names.contains(name) == *keep);
    if !edits_after.iter().flat_map(|(names, _)| names).all(there) {
        return Err(Fallback);
    }
    // (columns chosen before replacements are the evaluator's)
    let (edits, after_edits) = match types_args {
        Some(_) => replaced(&steps, interp, after_types)?,
        // no types: every column is one of texts
        None => (std::mem::take(&mut edits_after), after_types),
    };
    let (promote_args, after_promote) = match steps.call(interp, after_edits, "Table.PromoteHeaders") {
        Some(a) => (Some(a), steps.resolve(a.first().ok_or(Fallback)?)),
        None => (None, after_edits),
    };
    let csv_args = steps
        .call(interp, after_promote, "Csv.Document")
        .ok_or(Fallback)?;
    let mut content = steps.resolve(csv_args.first().ok_or(Fallback)?);
    let mut gzip = false;
    if let Some(a) = steps.call(interp, content, "Binary.Decompress") {
        gzip = matches!(steps.eval(interp, a.get(1))?, Value::Number(n) if n.f() == 0.0);
        // (deflated data is a file of an archive's: [`archived`])
        if gzip {
            content = steps.resolve(a.first().ok_or(Fallback)?);
        }
    }
    let path = match steps.call(interp, content, "File.Contents") {
        Some([path]) => {
            let path = steps.eval(interp, Some(path))?;
            Ok(text(&path).map_err(|_| Fallback)?.to_string())
        }
        Some(_) => return Err(Fallback),
        None => Err(archived(&steps, interp, content, gzip).ok_or(Fallback)?),
    };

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
        if let Some(s) = r.get("CsvStyle")
            && !matches!(s, Value::Null)
            && !matches!(s, Value::Number(n) if n.f() == 0.0)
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
    if !encoding.map(|c| c as i64).is_none_or(read_by_blocks) {
        return Err(Fallback);
    }

    if let Some(pa) = promote_args {
        let o = steps.eval(interp, pa.get(1))?;
        lib::culture_arg(interp, &o).map_err(|_| Fallback)?;
    }
    let mut ops = Vec::new();
    let mut named = HashSet::new();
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
            if !supported(&ty) || !named.insert(name.clone()) {
                return Err(Fallback);
            }
            ops.push((name, ty));
        }
    }
    let (path, file, size) = match path {
        Ok(path) => {
            let (full, size) = lib::files::file_to_stream(interp, &path).map_err(|_| Fallback)?;
            let whole = LazyFile::new(full, interp.limits.max_bytes);
            let file = match gzip {
                true => whole.unpacked(Packing::Gzip, whole.max).ok_or(Fallback)?,
                false => whole,
            };
            (path, file, size)
        }
        Err(file) => {
            let size = file.stored().map_err(|_| Fallback)?;
            (file.path.display().to_string(), file, size)
        }
    };
    if size > interp.limits.max_file_bytes {
        return Err(Outcome::Fail(Error::LimitExceeded(format!(
            "file `{path}` is larger than {} bytes",
            interp.limits.max_file_bytes
        ))));
    }
    let size = match file.packings() {
        [] => size,
        [Packing::Gzip] if !file.is_archived() => unpacked_size(&file.path, size),
        _ => sampled_size(&file, size),
    };
    Ok(Plan {
        path,
        file,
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
        edits,
        edits_after,
        ops,
        chosen: Chosen { first, last },
        culture,
    })
}

/// About how many bytes the gzip file `path` of `size` bytes unpacks to: what its last member says of
/// itself (the length modulo 2^32), and never less than the file.
fn unpacked_size(path: &std::path::Path, size: u64) -> u64 {
    let mut last = [0u8; 4];
    let read = std::fs::File::open(path).and_then(|mut f| {
        f.seek(SeekFrom::End(-4))?;
        f.read_exact(&mut last)
    });
    match read {
        Ok(()) => u64::from(u32::from_le_bytes(last)).clamp(size, size.saturating_mul(MOST_PACKED)),
        Err(_) => size,
    }
}

/// About how many bytes a packed file of an archive, `stored` bytes there, unpacks to: as many times more as
/// its start.
fn sampled_size(file: &LazyFile, stored: u64) -> u64 {
    const SAMPLE: u64 = 64 << 10;
    let mut unpacked = 0u64;
    let mut buf = [0u8; 8192];
    // (cut, it ends in an error)
    if let Ok(mut from) = file.reader(SAMPLE) {
        while let Ok(n @ 1..) = from.read(&mut buf) {
            unpacked = unpacked.saturating_add(n as u64);
        }
    }
    let ratio = unpacked / stored.clamp(1, SAMPLE);
    stored.saturating_mul(ratio.clamp(1, MOST_PACKED))
}

/// How many times its packed size a file of an archive may take beyond the bytes held whole: more than
/// tables of repeated values do, and far fewer than a file made to swell.
pub(super) const MOST_SWOLLEN: u64 = 200;

/// The file a query takes out of an archive in a file, to be read there: `content` read nothing else and
/// calls only the functions that take bytes apart and find one of a list (docs/formats/archives.md).
/// `gzip`: it is packed with gzip in the archive.
fn archived(steps: &Steps<'_>, interp: &mut Interp, content: &Expr, gzip: bool) -> Option<LazyFile> {
    if !steps.only_takes_apart(content) {
        return None;
    }
    let Value::Binary(bin) = steps.value(interp, Some(content))? else {
        return None;
    };
    let file = bin.origin().filter(|f| f.is_archived())?;
    match gzip {
        true => file.unpacked(Packing::Gzip, file.max),
        false => Some(file.clone()),
    }
}

/// How many times smaller than its text a file packed with gzip can be (RFC 1951: 258 bytes in two bits).
const MOST_PACKED: u64 = 1032;

/// What `from` gives, an error once it is more than `left` bytes (`Limits::max_file_bytes`).
struct Capped<R> {
    from: R,
    left: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(out)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| std::io::Error::other("larger than the cap of a file"))?;
        Ok(n)
    }
}

/// Whether a text in code page `page` is read block by block: UTF-16, UTF-8, and the pages of one byte a
/// character whose first half is ASCII.
fn read_by_blocks(page: i64) -> bool {
    let ascii: Vec<u8> = (0..128).collect();
    let same = |t: String| t.as_bytes() == ascii;
    matches!(page, 1200 | 1201) || lib::misc::decode_part(&ascii, Some(page)).is_some_and(same)
}

/// The fast form of a column's conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fast {
    /// Untyped, `any` or `text`: the text.
    Text,
    Int,
    Currency,
    Number,
    /// A date, or one with its time.
    Date,
    Time,
    Logical,
    General,
    /// The query does not keep the column: its texts are not read.
    Skip,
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

    pub(super) fn of(t: &MType) -> Result<Self, Outcome> {
        let declared = match super::column_type(t) {
            Ok(Some(d)) => d,
            Ok(None) => return Ok(Self::text()),
            Err(_) => return Err(Outcome::Fallback),
        };
        let fast = match (t.kind, t.facet) {
            (Kind::Text, _) => Fast::Text,
            (Kind::Number, Facet::Int64) => Fast::Int,
            (Kind::Number, Facet::Currency) => Fast::Currency,
            (Kind::Number, Facet::None | Facet::Double | Facet::Percentage) => Fast::Number,
            (Kind::Date | Kind::DateTime | Kind::DateTimeZone, _) => Fast::Date,
            (Kind::Time, _) => Fast::Time,
            (Kind::Logical, _) => Fast::Logical,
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

    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    /// [`Moment::serial`] of the column's type.
    pub(super) fn serial(&self, m: &Moment) -> Option<f64> {
        m.serial(self.kind)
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
pub(super) fn general(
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
    let read = match convert::text_to(s, &ty, c) {
        // an error loaded as a blank needs no message
        Some(Ok(None) | Err(Flow::Err(_))) if nulls => {
            *erred = true;
            return Ok(CellValue::Null);
        }
        Some(Ok(Some(v))) => Ok(v),
        _ => convert::convert_to(&Value::text(s), &ty, c),
    };
    let v = match Value::store(read) {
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

/// One text cell written plainly, as [`general`] converts it; `None` for any other text.
pub(super) fn plain(s: &str, spec: &Spec, c: &CultureInfo) -> Option<CellValue> {
    if spec.fast == Fast::Text {
        return Some(CellValue::Text(s.to_string()));
    }
    if s.is_empty() && convert::empty_is_null(spec.kind) {
        return Some(CellValue::Null);
    }
    match spec.fast {
        Fast::Text | Fast::General | Fast::Skip => None,
        Fast::Int => c.forms.number(s)?.int().map(CellValue::Int),
        Fast::Currency => c.forms.number(s)?.ten_thousandths().map(CellValue::Decimal),
        Fast::Number => c.forms.number(s)?.real().map(CellValue::Real),
        Fast::Date => spec.serial(&c.forms.moment(s)?).map(CellValue::DateTime),
        Fast::Time => written::time(s).map(|t| CellValue::DateTime(convert::ticks_to_ole(0, t))),
        Fast::Logical => cv::parse_bool(s.trim()).map(CellValue::Bool),
    }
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
    /// Bytes held for the whole load: the table kept.
    held: usize,
    cell_errs: Vec<Option<(usize, String)>>,
    coerce_errs: Vec<Option<(usize, String)>>,
    /// The error values of each column of a table kept whole.
    errors: Vec<usize>,
    budget: Budget,
    sized: bool,
    /// Bytes of the text the rows given to the sink were read from, and of the whole text.
    read: (u64, u64),
}

struct Header {
    /// The columns of the table.
    names: Vec<Rc<str>>,
    specs: Vec<Spec>,
    /// The columns of the file, and the place among them of each of the table's.
    fields: Vec<Spec>,
    kept: Vec<usize>,
    /// The replacements in each column of the file; empty: none at all.
    edits: Vec<Vec<Edit>>,
    /// The M date type each column is declared with.
    kinds: Vec<Option<DateKind>>,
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
            let mut unique = lib::table::UniqueNames::default();
            for i in 0..width {
                let s = rec.field(text, i).map_or("", |f| f.0);
                let default = format!("Column{}", i + 1);
                names.push(unique.name(if s.is_empty() { &default } else { s }));
            }
            self.records = 1;
            interp.tick(2).map_err(Outcome::from)?;
        } else {
            names.extend((1..=width).map(|i| Rc::from(format!("Column{i}"))));
        }
        let mut specs = vec![Spec::text(); width];
        let mut kinds = vec![None; width];
        let mut places: HashMap<&str, usize> = HashMap::with_capacity(width);
        for (i, n) in names.iter().enumerate() {
            places.entry(n).or_insert(i);
        }
        for (name, ty) in &self.plan.ops {
            let i = *places.get(name.as_str()).ok_or(Outcome::Fallback)?;
            if let (Some(s), Some(k)) = (specs.get_mut(i), kinds.get_mut(i)) {
                *s = Spec::of(ty)?;
                *k = ty.date_kind();
            }
        }
        let mut edits = Vec::new();
        if !self.plan.edits.is_empty() || !self.plan.edits_after.is_empty() {
            edits = vec![Vec::new(); width];
        }
        let before = self.plan.edits.iter().map(|e| (e, false));
        for ((names, e), after) in before.chain(self.plan.edits_after.iter().map(|e| (e, true))) {
            for name in names {
                let i = *places.get(name.as_str()).ok_or(Outcome::Fallback)?;
                let fast = specs.get(i).ok_or(Outcome::Fallback)?.fast;
                let taken = match (after, fast, e) {
                    // (a number or a date is no text)
                    (true, Fast::Int | Fast::Number | Fast::Currency, Edit::Blank(_))
                    | (true, Fast::Date | Fast::Time | Fast::Logical, Edit::Blank(_)) => continue,
                    (true, fast, _) => fast == Fast::Text,
                    (false, fast, e) => before_types(e, fast),
                };
                let of = edits.get_mut(i).filter(|_| taken).ok_or(Outcome::Fallback)?;
                of.push(e.clone());
            }
        }
        let all: Vec<(usize, Rc<str>)> = names.into_iter().enumerate().collect();
        let chosen = self.plan.chosen.of(all, &self.plan.ops, |(_, name)| name);
        let (kept, names): (Vec<usize>, Vec<_>) = chosen.ok_or(Outcome::Fallback)?.into_iter().unzip();
        let mut fields = specs.clone();
        let mut skipped = vec![true; width];
        for at in &kept {
            if let Some(skipped) = skipped.get_mut(*at) {
                *skipped = false;
            }
        }
        for (spec, _) in fields.iter_mut().zip(skipped).filter(|(_, skipped)| *skipped) {
            spec.fast = Fast::Skip;
        }
        let specs: Vec<Spec> = kept.iter().filter_map(|at| specs.get(*at).copied()).collect();
        let kinds = kept.iter().filter_map(|at| kinds.get(*at).copied()).collect();
        self.cols = kept.iter().map(|_| Vec::new()).collect();
        self.cell_errs = vec![None; kept.len()];
        self.coerce_errs = vec![None; kept.len()];
        self.header = Some(Header {
            names,
            specs,
            fields,
            kept,
            edits,
            kinds,
        });
        Ok(Some(if self.plan.promote { next } else { 0 }))
    }

    /// What the records are read into, once the header is known.
    fn shape(&self, max_cell: usize) -> Result<Shape<'p>, Outcome> {
        let h = self.header.as_ref().ok_or(Outcome::Fallback)?;
        let culture = &self.plan.culture;
        Ok(Shape {
            dialect: self.dialect(max_cell),
            specs: h.fields.clone(),
            kept: h.kept.clone(),
            culture,
            sep: u8::try_from(culture.decimal).ok().filter(u8::is_ascii),
            nulls: self.nulls,
            extra_error: self.plan.extra_error,
            packed: self.packed && self.sink.is_some(),
            edits: h.edits.clone(),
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
                self.read.0 = self.read.0.saturating_add(bytes as u64);
                let mut chunk = self.chunk(part.cols)?;
                chunk.set_read(self.read.0.min(self.read.1), self.read.1);
                if let Some(sink) = self.sink.as_mut() {
                    sink(chunk, &part.errors).map_err(Outcome::Fail)?;
                }
            }
            return Ok(());
        }
        self.text_bytes = self.text_bytes.saturating_add(part.text_bytes);
        crate::tally(&mut self.errors, &part.errors);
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
        let mut table = self.table(cols)?;
        table.set_errors(std::mem::take(&mut self.errors));
        // A table without columns has no rows, whatever the records.
        let rows = match (&self.sink, table.columns().is_empty()) {
            (_, true) => 0,
            (Some(_), false) => self.rows,
            (None, false) => table.row_count(),
        };
        Ok((table, rows))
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
        data.set_date_kinds(h.kinds.clone());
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
        data.set_date_kinds(h.kinds.clone());
        Ok(data)
    }
}

/// How the bytes of a file are its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bytes {
    Utf8,
    /// One byte a character, in a code page.
    Page(i64),
    /// Two bytes a unit, the low one first or not.
    Utf16 {
        low_first: bool,
    },
}

impl Bytes {
    /// The text of whole lines.
    fn text(self, bytes: Vec<u8>) -> Option<String> {
        match self {
            Bytes::Utf16 { low_first } => {
                let unit = |pair: &[u8; 2]| match low_first {
                    true => u16::from_le_bytes(*pair),
                    false => u16::from_be_bytes(*pair),
                };
                let units = bytes.as_chunks::<2>().0.iter().map(unit);
                let mut out = String::with_capacity(bytes.len() / 2 + bytes.len() / 16);
                for c in char::decode_utf16(units) {
                    out.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                Some(out)
            }
            Bytes::Page(page) if !bytes.is_ascii() => lib::misc::decode_part(&bytes, Some(page)),
            _ => match String::from_utf8(bytes) {
                Ok(s) => Some(s),
                Err(e) => lib::misc::decode_part(e.as_bytes(), None),
            },
        }
    }

    /// [`block_end`] of these bytes.
    fn block_end(self, b: &[u8], quoted: bool) -> Option<(usize, bool)> {
        let Bytes::Utf16 { low_first } = self else {
            return block_end(b.iter().copied(), quoted.then(|| quotes(b)));
        };
        // a unit beyond ASCII is no line break and no quote
        let unit = |pair: &[u8; 2]| match (low_first, pair) {
            (true, [c, 0]) | (false, [0, c]) => *c,
            _ => b'x',
        };
        let units = b.as_chunks::<2>().0.iter().map(unit);
        let quotes = quoted.then(|| units.clone().filter(|c| *c == b'"').count());
        block_end(units, quotes).map(|(end, cr)| (end * 2, cr))
    }
}

/// The file's bytes in blocks that end at a line break.
struct Blocks<'p> {
    from: Box<dyn Read>,
    how: Bytes,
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
    /// The next block and whether a CR alone ends it, or `None` after the last. `loader`'s budget covers a
    /// line longer than a block, for which more is read.
    fn next(&mut self, loader: &mut Loader<'_, '_>) -> Result<Option<(Vec<u8>, bool)>, Outcome> {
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
                return Ok(Some((buf, false)));
            }
            if let Some((end, cr)) = self.how.block_end(&buf, self.quoted) {
                self.rest.extend_from_slice(buf.get(end..).unwrap_or_default());
                buf.truncate(end);
                return Ok(Some((buf, cr)));
            }
            loader.need(buf.capacity().saturating_mul(2))?;
        }
    }
}

/// How many quotes `b` has, counted by the thread that reads the file for all the others: many bytes at
/// once, none of the counts of so few bytes being over 255.
fn quotes(b: &[u8]) -> usize {
    let few = |b: &[u8]| b.iter().fold(0u8, |n, c| n + u8::from(*c == b'"'));
    b.chunks(255).map(|b| usize::from(few(b))).sum()
}

/// Where a block of `b` ends: after its last line feed with an even number of quotes before it when a line
/// break may be quoted, else after its last CR alone with as many (a file whose lines end so); after a stray
/// quote none may be there: after the last line break then. And whether that is a CR alone. Only a guess
/// where breaks are quoted, checked when the blocks are put together.
/// `quotes`: how many quotes there are, when a line break may be quoted.
fn block_end(
    b: impl DoubleEndedIterator<Item = u8> + ExactSizeIterator,
    quotes: Option<usize>,
) -> Option<(usize, bool)> {
    let quoted = quotes.is_some();
    let mut inside = quotes.is_some_and(|n| n % 2 == 1);
    let (mut cr, mut quoted_lf, mut quoted_cr) = (None, None, None);
    let mut next = None;
    for (i, c) in b.enumerate().rev() {
        match c {
            b'\n' if !inside => return Some((i + 1, false)),
            b'\n' => quoted_lf = quoted_lf.or(Some((i + 1, false))),
            // what follows the last byte is not known
            b'\r' if next.is_some_and(|n| n != b'\n') => {
                let last = if inside { &mut quoted_cr } else { &mut cr };
                *last = last.or(Some((i + 1, true)));
            }
            b'"' if quoted => inside = !inside,
            _ => {}
        }
        next = Some(c);
    }
    cr.or(quoted_lf).or(quoted_cr)
}

/// A block a worker reads.
struct Job {
    index: usize,
    bytes: Vec<u8>,
    how: Bytes,
    last: bool,
    /// A CR alone ends it.
    cr: bool,
}

/// A block read: its text, the columns of its whole records, where the first record not read
/// starts and why the reading stopped.
struct Block {
    index: usize,
    text: String,
    /// Whether the last byte of `text` is the LF of [`read_block`].
    cr: bool,
    part: Part,
    end: usize,
    stop: Stop,
    last: bool,
}

/// Reads `text`, which starts at a record. With `QuoteStyle.None` a line break always ends a
/// record, so a block is read as a text of its own; else a record may go on in the next one. A CR that
/// ends the text is followed by no LF (`cr`): one is added, or the record would wait for it.
fn read_block(index: usize, mut text: String, (last, cr): (bool, bool), shape: &Shape<'_>) -> Block {
    let cr = cr && text.ends_with('\r');
    if cr {
        text.push('\n');
    }
    let whole = last || shape.dialect.quoting == Quoting::MNone;
    let (part, end, stop) = shape.read(&text, whole);
    Block {
        index,
        text,
        cr,
        part,
        end,
        stop,
        last,
    }
}

impl Job {
    /// `None`: the evaluator runs the query.
    fn read(self, shape: &Shape<'_>) -> Option<Block> {
        let (index, ends) = (self.index, (self.last, self.cr));
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let text = self.how.text(self.bytes)?;
            Some(read_block(index, text, ends, shape))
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
    if block.cr && (!tail.text.is_empty() || block.end < block.text.len()) {
        // the record goes on: the LF added is not of the file
        block.text.pop();
    }
    if !tail.text.is_empty() {
        tail.text.push_str(&block.text);
        if !block.last && tail.text.len() < tail.goal {
            loader.need(tail.text.capacity().saturating_add(buffers))?;
            return Ok(block.text.into_bytes());
        }
        let ends = (block.last, block.cr);
        block = read_block(block.index, std::mem::take(&mut tail.text), ends, shape);
        if block.cr && block.end < block.text.len() {
            block.text.pop();
        }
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

/// Reads the header: the text read for it, where the data starts in it and whether a CR alone ends it.
fn begin(
    loader: &mut Loader<'_, '_>,
    interp: &mut Interp,
    blocks: &mut Blocks<'_>,
) -> Result<(String, usize, bool), Outcome> {
    let mut text = String::new();
    loop {
        let Some((bytes, cr)) = blocks.next(loader)? else {
            return Err(Outcome::Fallback);
        };
        text.push_str(&blocks.how.text(bytes).ok_or(Outcome::Fallback)?);
        if let Some(start) = loader.header(interp, &text, blocks.done)? {
            return Ok((text, start, cr));
        }
    }
}

/// Reads the header, then every record, the blocks parsed on `threads` workers.
fn stream(
    loader: &mut Loader<'_, '_>,
    interp: &mut Interp,
    mut blocks: Blocks<'_>,
    threads: usize,
) -> Result<(), Outcome> {
    let (mut text, start, cr) = begin(loader, interp, &mut blocks)?;
    let shape = loader.shape(interp.limits.max_cell_bytes)?;
    let shape = &shape;
    let mut tail = Tail::default();
    // the header's block, without it: UTF-8 whatever the file's code page
    text.drain(..start);
    let first = Job {
        index: 0,
        bytes: text.into_bytes(),
        how: Bytes::Utf8,
        last: blocks.done,
        cr,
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
            job = blocks.next(loader)?.map(|(bytes, cr)| Job {
                index: index + 1,
                bytes,
                how: blocks.how,
                last: blocks.done,
                cr,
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
                job = blocks.next(loader)?.map(|(bytes, cr)| Job {
                    index: sent,
                    bytes,
                    how: blocks.how,
                    last: blocks.done,
                    cr,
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
            job = blocks.next(loader)?.map(|(bytes, cr)| Job {
                index: sent,
                bytes,
                how: blocks.how,
                last: blocks.done,
                cr,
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
    let (mut loader, blocks) = open(plan, interp, opts, sink, packed)?;
    stream(&mut loader, interp, blocks, csvscan::threads())?;
    loader.finish()
}

/// The loader of a file, and its blocks from the start.
fn open<'p, 's>(
    plan: &'p Plan,
    interp: &Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'s>>,
    packed: bool,
) -> Result<(Loader<'p, 's>, Blocks<'p>), Outcome> {
    let limits = interp.limits;
    let loader = Loader {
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
        errors: Vec::new(),
        budget: Budget::new(&limits),
        sized: false,
        read: (0, plan.size),
    };
    // data that does not unpack is the evaluator's to report
    let mut file = plan.file.reader(u64::MAX).map_err(|_| Outcome::Fallback)?;
    if !plan.file.packings().is_empty() {
        let most = match plan.file.is_archived() {
            true => {
                let stored = plan.file.stored().map_err(|_| Outcome::Fallback)?;
                stored.saturating_mul(MOST_SWOLLEN).max(limits.max_bytes as u64)
            }
            false => u64::MAX,
        };
        file = Box::new(Capped {
            from: file,
            left: most.min(limits.max_file_bytes),
        });
    }
    let mut rest = Vec::new();
    file.by_ref()
        .take(3)
        .read_to_end(&mut rest)
        .map_err(|_| Outcome::Fallback)?;
    // a byte order mark wins over the code page
    let (how, mark) = match (rest.as_slice(), plan.encoding.map(|c| c as i64)) {
        ([0xEF, 0xBB, 0xBF], _) => (Bytes::Utf8, 3),
        ([0xFF, 0xFE, ..], _) => (Bytes::Utf16 { low_first: true }, 2),
        ([0xFE, 0xFF, ..], _) => (Bytes::Utf16 { low_first: false }, 2),
        (_, Some(1200)) => (Bytes::Utf16 { low_first: true }, 0),
        (_, Some(1201)) => (Bytes::Utf16 { low_first: false }, 0),
        (_, None | Some(65001)) => (Bytes::Utf8, 0),
        (_, Some(page)) => (Bytes::Page(page), 0),
    };
    rest.drain(..mark);
    let threads = csvscan::threads();
    let blocks = Blocks {
        from: file,
        how,
        size: (plan.size as usize / threads.saturating_mul(2)).clamp(MIN_BLOCK, BLOCK),
        quoted: plan.quoting == Quoting::MCsv,
        rest,
        spare: Vec::new(),
        done: false,
        plan,
    };
    Ok((loader, blocks))
}
