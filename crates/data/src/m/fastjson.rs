//! The fast path of the Navigator's query of a JSON list of records
//! (`docs/formats/data-sources.md`, *Fast Excel and JSON loading*):
//!
//! Role: load json (fast-path)
//!
//! ```text
//! let
//!     Source = Json.Document(File.Contents("…")),
//!     #"Converted to Table" = Table.FromRecords(Source),
//!     #"Changed Type" = Table.TransformColumnTypes(#"Converted to Table", {{"Date", type date}, …})
//! in
//!     #"Changed Type"
//! ```
//!
//! (with or without the type step, also as nested calls), or with the names of the columns
//! (`Table.FromRecords(Source, {"Id", …}, MissingField.UseNull)`), or as the editor makes a table of a
//! list, over an array or over a file of one record a line:
//!
//! ```text
//!     Table = Table.FromList(Source, Splitter.SplitByNothing(), null, null, ExtraValues.Error),
//!     Expanded = Table.ExpandRecordColumn(Table, "Column1", {"Id", …}, {"Id", …})
//!
//!     Source = Table.FromColumns({Lines.FromBinary(File.Contents("…"), null, null, 65001)}),
//!     Parsed = Table.TransformColumns(Source, {{"Column1", Json.Document}}),
//!     Expanded = Table.ExpandRecordColumn(Parsed, "Column1", {"Id", …}, {"Id", …})
//!
//!     Source = List.Transform(Lines.FromBinary(File.Contents("…")), each Json.Document(_)),
//!     Table = Table.FromRecords(Source, {"Id", …}, MissingField.UseNull)
//! ```
//!
//! Instead of a record of M values per item, a table of them and the load's conversion of each, the document is read record by
//! record (`json::Records`) and each field is converted straight into its packed column
//! (`packed::Filled`) with the conversions `Table.TransformColumnTypes` and the load make
//! (`fastload::Conv`), with exact fast forms for whole numbers, amounts, doubles, ISO dates and
//! texts. The columns are the first record's fields, as `Table.FromRecords` takes them, or those the
//! query names: a record may then lack some (a blank), or hold objects and lists in the others.
//!
//! The text is cut before records into blocks the scan pool's threads read. A cut is only a guess
//! (`}, {` may sit inside a string; a line break may not): a block counts when it starts where the one before it stopped,
//! and is read again from there otherwise, so the records are always those of one reading. With a
//! sink, the rows go to it as they are read when every column has its type (an untyped column's is
//! inferred from all its values: the blocks are kept until the end).
//!
//! The result is the evaluator's: same names, types, values, errors loaded as blanks, the same
//! row cap. A column holding an object or a list, a record without one of the first record's fields, a
//! blank line, an empty list, a document `Json.Document` refuses, or anything else the evaluator reports returns
//! `None`: the evaluator runs the query.

use std::borrow::Cow;

use super::ast::{Expr, ListItem};
use super::convert::{self, CultureInfo};
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Step, Types, fail, types_step};
use super::fastremote::number;
use super::json::{Key, Layout, Most, Records, Scalar, key_text};
use super::lib::opt_number;
use super::lib::table::{MISSING_NULL, missing_mode};
use super::packed::{Filled, Part, Parts};
use super::value::{Facet, Func, Kind, MType, Native, Num, Value, plain_real};
use super::written::Forms;
use crate::stamp::Losing;
use crate::value as cv;
use crate::{CellValue, Error, SourceOptions, TableData};
use bicraft_scan::pool;

/// Bytes of text a thread reads at a time (tiny in tests, so small documents are cut anywhere).
const BLOCK: usize = if cfg!(test) { 157 } else { 4 << 20 };

/// Loads `main` by the fast path when it has the shape; `None` otherwise (the caller evaluates
/// it).
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let top = steps.resolve(body);
    let (types, after) = types_step(&steps, interp, top)?;
    let source = Source::of(&steps, interp, after)?;
    let Value::Binary(bin) = &source.content else {
        return None;
    };
    bin.file_path()?;
    let text = match super::lib::source::source_text(interp, &source.content, source.encoding) {
        Ok(t) => t,
        Err(f) => return fail(f),
    };
    if let Err(f) = interp.tick((text.len() / 16) as u64) {
        return fail(f);
    }
    let most = Most {
        depth: interp.limits.max_eval_depth.min(512),
        items: interp.limits.max_rows.saturating_mul(16),
    };
    let file = File {
        text: text.trim_start_matches('\u{feff}'),
        layout: source.layout,
        most,
    };
    load(interp, opts, &file, source.fields, types.as_ref(), sink)
}

/// What a query reads its records from, and which fields of theirs.
struct Source {
    content: Value,
    encoding: Option<f64>,
    layout: Layout,
    /// The fields named, each with its column's name; `None`: the first record's, which every record has.
    fields: Option<Vec<(String, String)>>,
}

/// The texts of a list.
fn texts(v: &Value) -> Option<Vec<String>> {
    let Value::List(items) = v else { return None };
    let text = |v: &Value| super::lib::text(v).ok().map(str::to_string);
    items.iter().map(text).collect()
}

impl Source {
    /// `e` as one of the module's forms.
    fn of(steps: &Steps<'_>, interp: &mut Interp, e: &Expr) -> Option<Self> {
        if let Some(a) = steps.call(interp, e, "Table.FromRecords") {
            let fields = match a {
                [_] => None,
                [_, names, missing] => {
                    let missing = steps.value(interp, Some(missing))?;
                    if missing_mode(&missing).ok()? != MISSING_NULL {
                        return None;
                    }
                    let names = texts(&steps.value(interp, Some(names))?)?;
                    Some(names.iter().cloned().zip(names.iter().cloned()).collect())
                }
                _ => return None,
            };
            return Self::list(steps, interp, a.first()?, fields);
        }
        let a = steps.call(interp, e, "Table.ExpandRecordColumn")?;
        let column = steps.value(interp, a.get(1))?;
        let fields = texts(&steps.value(interp, a.get(2))?)?;
        let names = match steps.value(interp, a.get(3))? {
            Value::Null => fields.clone(),
            v => texts(&v)?,
        };
        // the one column of a table made of a list
        if super::lib::text(&column).ok()? != "Column1" || names.len() != fields.len() {
            return None;
        }
        let fields = Some(fields.into_iter().zip(names).collect());
        let table = steps.resolve(a.first()?);
        if let Some(list) = Self::listed(steps, interp, table) {
            return Self::list(steps, interp, list, fields);
        }
        let [lines, parse] = steps.call(interp, table, "Table.TransformColumns")? else {
            return None;
        };
        // `{{"Column1", Json.Document}}`, in one list or two
        let Value::List(items) = steps.value(interp, Some(parse))? else {
            return None;
        };
        let pair = match items.as_slice() {
            [Value::List(pair)] => pair.as_slice(),
            pair => pair,
        };
        let [Value::Text(name), parse] = pair else {
            return None;
        };
        if &**name != "Column1" || !parses(steps, parse) {
            return None;
        }
        let lines = Self::listed(steps, interp, steps.resolve(lines))?;
        Self::lines(steps, interp, lines, fields)
    }

    /// `e` as the `Json.Document` of a file, or as that of each line of one.
    fn list(
        steps: &Steps<'_>,
        interp: &mut Interp,
        e: &Expr,
        fields: Option<Vec<(String, String)>>,
    ) -> Option<Self> {
        let e = steps.resolve(e);
        if let Some([lines, parse]) = steps.call(interp, e, "List.Transform") {
            let parse = steps.value(interp, Some(parse))?;
            return Self::lines(steps, interp, lines, fields).filter(|_| parses(steps, &parse));
        }
        let a = steps.call(interp, e, "Json.Document")?;
        Some(Source {
            content: steps.value(interp, a.first())?,
            encoding: opt_number(&steps.value(interp, a.get(1))?).ok()?,
            layout: Layout::Array,
            fields,
        })
    }

    /// `e` as the `Lines.FromBinary` of a file, each line a record.
    fn lines(
        steps: &Steps<'_>,
        interp: &mut Interp,
        e: &Expr,
        fields: Option<Vec<(String, String)>>,
    ) -> Option<Self> {
        let a = steps.call(interp, steps.resolve(e), "Lines.FromBinary")?;
        // no quotes to mind, no line breaks kept
        let quotes = opt_number(&steps.value(interp, a.get(1))?).ok()?;
        let breaks = steps.value(interp, a.get(2))?;
        if quotes.is_some_and(|q| q != 0.0) || !matches!(breaks, Value::Null | Value::Logical(false)) {
            return None;
        }
        Some(Source {
            content: steps.value(interp, a.first())?,
            encoding: opt_number(&steps.value(interp, a.get(3))?).ok()?,
            layout: Layout::Lines,
            fields,
        })
    }

    /// The list whose items are the rows of the table `e`, of one column `Column1`.
    fn listed<'e>(steps: &Steps<'e>, interp: &mut Interp, e: &'e Expr) -> Option<&'e Expr> {
        if let Some(a) = steps.call(interp, e, "Table.FromColumns") {
            let [Expr::List(lists)] = a else { return None };
            let [ListItem::One(list)] = lists.as_slice() else {
                return None;
            };
            return Some(list);
        }
        let a = steps.call(interp, e, "Table.FromList")?;
        let Value::Function(splitter) = steps.value(interp, a.get(1))? else {
            return None;
        };
        let whole = matches!(&*splitter, Func::Native(Native::SplitByNothing));
        // no names, no default
        let plain = steps.value(interp, a.get(2))?.is_null() && steps.value(interp, a.get(3))?.is_null();
        steps.value(interp, a.get(4))?;
        a.first().filter(|_| whole && plain)
    }
}

/// Whether `f` is `Json.Document`, as it is or as `each Json.Document(_)`.
fn parses(steps: &Steps<'_>, f: &Value) -> bool {
    const NAME: &str = "Json.Document";
    let Value::Function(f) = f else { return false };
    match &**f {
        Func::Builtin(b) => b.name == NAME,
        Func::Closure { params, body, .. } => match (params.as_slice(), &**body) {
            ([p], Expr::Call(called, args)) if p.ty.is_none() && !steps.bound(NAME) => {
                let is = |e: &Expr, name: &str| matches!(e, Expr::Ident(n) if &**n == name);
                &*p.name != NAME && is(called, NAME) && matches!(args.as_slice(), [a] if is(a, &p.name))
            }
            _ => false,
        },
        _ => false,
    }
}

/// A column's fast form.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fast {
    None,
    /// No type: the value as it is.
    Any,
    Text,
    Int,
    Real,
    Currency,
    Date(Kind),
}

/// A column as the threads that read the blocks know it.
struct Plan {
    field: String,
    step: Option<Step>,
    fast: Fast,
    /// [`Conv::losing`].
    losing: Option<Losing>,
}

/// The text of a file, how it holds its records, and the evaluator's limits.
#[derive(Clone, Copy)]
struct File<'t> {
    text: &'t str,
    layout: Layout,
    most: Most,
}

/// What the blocks are read with.
struct Shape<'t> {
    file: File<'t>,
    plans: Vec<Plan>,
    /// The first record's fields as keys of the text, up to the first one that has an escape there, and
    /// the column of each.
    keys: Vec<String>,
    places: Vec<Option<usize>>,
    /// A record without one of the columns holds a blank there.
    missing: bool,
    /// How JSON writes numbers.
    numbers: Forms,
    culture: CultureInfo,
    /// A value that does not convert is loaded as a blank.
    nulls: bool,
    packed: bool,
}

/// The records read from `start` to `end` (offsets just after a `,` or the `[`).
struct Block {
    start: usize,
    end: usize,
    /// The array and the text after it are read.
    done: bool,
    /// The JSON values counted.
    items: usize,
    part: Part,
}

/// Where the blocks after the one at `start` start: after the `,` of the first `}, {` in each
/// [`BLOCK`] bytes, or after the first line feed.
struct Cuts<'t> {
    text: &'t [u8],
    layout: Layout,
    at: usize,
}

impl Iterator for Cuts<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let mut at = self.at.saturating_add(BLOCK);
        // the end of the text when nothing is found, so that it is searched once
        self.at = self.text.len();
        let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
        if self.layout == Layout::Lines {
            at += self.text.get(at..)?.iter().position(|c| *c == b'\n')? + 1;
            self.at = at;
            return (at < self.text.len()).then_some(at);
        }
        loop {
            at += self.text.get(at..)?.iter().position(|c| *c == b'}')? + 1;
            let mut rest = self
                .text
                .get(at..)?
                .iter()
                .enumerate()
                .skip_while(|(_, c)| space(c));
            let Some((comma, b',')) = rest.next() else {
                continue;
            };
            if rest.find(|(_, c)| !space(c)).is_some_and(|(_, c)| *c == b'{') {
                self.at = at + comma + 1;
                return Some(self.at);
            }
        }
    }
}

fn load(
    interp: &mut Interp,
    opts: &SourceOptions,
    file: &File<'_>,
    fields: Option<Vec<(String, String)>>,
    types: Option<&Types>,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let mut records = Records::new(file.text, file.layout, file.most).ok()?;
    let start = records.position();
    // the array itself, and the blocks' values
    let mut items = records.items();
    // the first record's fields in order (a repeated key gives one)
    let mut met: Vec<Cow<'_, str>> = Vec::new();
    let named = fields.is_some();
    let more = records
        .next(
            &[],
            |_| named,
            |k, _| {
                if let Key::Other(k) = k
                    && !met.contains(&k)
                {
                    met.push(k);
                }
            },
        )
        .ok()?;
    // an empty list: a table without columns
    if !more {
        return None;
    }
    // each column's field, and its name
    let missing = fields.is_some();
    let fields = fields.unwrap_or_else(|| met.iter().map(|k| (k.to_string(), k.to_string())).collect());
    let twice = |(i, (_, name)): (usize, &(String, String))| fields.iter().take(i).any(|(_, n)| n == name);
    if fields.is_empty() || fields.len() > interp.limits.max_columns || fields.iter().enumerate().any(twice) {
        return None;
    }
    // a type step naming a column the records do not have: the evaluator reports it
    if let Some(t) = types
        && t.ops.iter().any(|(n, _)| !fields.iter().any(|(_, m)| m == n))
    {
        return None;
    }
    let mut convs = Vec::with_capacity(fields.len());
    let mut plans = Vec::with_capacity(fields.len());
    for (field, name) in &fields {
        let to = Types::of(types, name);
        plans.push(Plan {
            field: field.clone(),
            // a type a thread cannot carry: the evaluator's
            step: match &to {
                Some(t) => Some(Step::of(t)?),
                None => None,
            },
            fast: Fast::of(to.as_ref()),
            losing: None,
        });
        let conv = Conv::new(name.clone(), &MType::any(), to)?.noted(opts);
        if let Some(p) = plans.last_mut() {
            p.losing.clone_from(&conv.losing);
        }
        convs.push(conv);
    }
    // a field read into two columns: each value goes to one place here
    let place = |k: &str| plans.iter().position(|p| p.field == *k);
    if plans.iter().enumerate().any(|(i, p)| place(&p.field) != Some(i)) {
        return None;
    }
    let shape = Shape {
        file: *file,
        keys: met.iter().map_while(|n| key_text(n)).collect(),
        places: met.iter().map(|n| place(n)).collect(),
        missing,
        plans,
        numbers: CultureInfo::from_name("").forms,
        culture: types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone()),
        nulls: !opts.strict_errors,
        packed: sink.is_some(),
    };
    let ops = types.map_or(0, |t| t.ops.len() as u64);
    let mut cuts = Cuts {
        text: file.text.as_bytes(),
        layout: file.layout,
        at: start,
    };
    let at_once = crate::csvscan::threads().saturating_mul(4);
    let mut parts = Parts::new(sink);
    // the next block's guessed start, and where the records before it stopped
    let (mut next, mut at, mut done) = (Some(start), start, false);
    let mut rows = 0usize;
    while let Some(from) = next
        && !done
    {
        let mut starts = vec![from];
        starts.extend(cuts.by_ref().take(at_once));
        next = if starts.len() > at_once {
            starts.pop()
        } else {
            None
        };
        let end = |i: usize| starts.get(i + 1).copied().or(next).unwrap_or(usize::MAX);
        let read = |i: usize| shape.read(starts.get(i).copied().unwrap_or(at), end(i));
        let blocks = pool::map(starts.len(), read)?;
        for (i, block) in blocks.into_iter().enumerate() {
            if done {
                break;
            }
            let block = match block {
                Some(b) if b.start == at => b,
                // cut inside a string, or after a record that cannot be read: `None` there too
                _ => shape.read(at, end(i))?,
            };
            (at, done) = (block.end, block.done);
            rows = rows.saturating_add(block.part.rows);
            items = items.saturating_add(block.items);
            // past a cap: the evaluator reads the whole document first, and may refuse it for
            // another reason (its number of values); it reports it
            if items > file.most.items
                || interp.check_rows(rows).is_err()
                || interp
                    .tick((block.part.rows as u64).saturating_mul(1 + ops))
                    .is_err()
            {
                return None;
            }
            if let Err(e) = parts.add(&convs, block.part) {
                return Some(Err(e));
            }
        }
    }
    done.then(|| parts.finish(&convs))
}

impl Shape<'_> {
    /// Reads the records from `start` until one starts at `end` or after it; `None` when the
    /// evaluator must run the query.
    fn read(&self, start: usize, end: usize) -> Option<Block> {
        let mut cols = Vec::with_capacity(self.plans.len());
        for p in &self.plans {
            let mut conv = Conv::new(String::new(), &MType::any(), p.step.map(Step::mtype))?;
            conv.losing.clone_from(&p.losing);
            cols.push((Filled::new(conv.declared, self.packed), conv, 0usize));
        }
        let mut vals: Vec<Option<Scalar<'_>>> = self.plans.iter().map(|_| None).collect();
        let mut records = Records::resume(self.file.text, start, self.file.layout, self.file.most);
        // the fields usually come in the first record's order
        let place = |k: &Key<'_>| match k {
            Key::Expected(i) => self.places.get(*i).copied().flatten(),
            Key::Other(k) => self.plans.iter().position(|p| p.field == *k),
        };
        let mut rows = 0usize;
        while records.position() < end && !records.is_done() {
            let skip = |k: &Key<'_>| self.missing && place(k).is_none();
            // a number nothing reads that is none: `Json.Document` refuses the text
            let mut bad = false;
            let more = records.next(&self.keys, skip, |k, v| {
                // a field that is not a column is left out; a repeated key keeps its last value
                let left = match place(&k).and_then(|i| vals.get_mut(i)) {
                    Some(slot) => slot.replace(v),
                    None => Some(v),
                };
                bad |= matches!(left, Some(Scalar::Num(t)) if Num::parse(t).is_none());
            });
            if bad || !matches!(more, Ok(true)) {
                return None;
            }
            for (((filled, conv, errors), p), v) in cols.iter_mut().zip(&self.plans).zip(&mut vals) {
                let v = match v.take() {
                    Some(v) => v,
                    None if self.missing => Scalar::Null,
                    // a record without one of the columns: the evaluator reports it
                    None => return None,
                };
                self.push(v, p.fast, conv, filled, errors)?;
            }
            rows += 1;
        }
        Some(Block {
            start,
            end: records.position(),
            done: records.is_done(),
            items: records.items(),
            part: Part {
                rows,
                errors: cols.iter().map(|(_, _, errors)| *errors).collect(),
                cols: cols.into_iter().map(|(filled, ..)| filled).collect(),
            },
        })
    }

    /// One field's value into its column as the evaluator loads it; `None` when `Json.Document`
    /// refuses it or the load does (the evaluator reports it).
    #[inline]
    fn push(
        &self,
        v: Scalar<'_>,
        fast: Fast,
        conv: &Conv,
        out: &mut Filled,
        errors: &mut usize,
    ) -> Option<()> {
        let written = |t: &str| self.numbers.number(t);
        let real = |t: &str| plain_real(t).or_else(|| written(t)?.real());
        let cell = match (&v, fast) {
            (Scalar::Null, _) => Some(CellValue::Null),
            (Scalar::Num(t), Fast::Int) => cv::fast_int(t)
                .or_else(|| {
                    if conv.losing.is_some() {
                        let v = Value::Number(Num::parse(t)?);
                        convert::note_changed(conv.losing.as_ref(), &v, &self.culture);
                    }
                    written(t)?.int()
                })
                .map(CellValue::Int),
            (Scalar::Num(t), Fast::Real) => real(t).map(CellValue::Real),
            (Scalar::Num(t), Fast::Any) => real(t).map(|x| number(x, None)),
            (Scalar::Num(t), Fast::Currency) => cv::fast_fixed(t, b'.')
                .or_else(|| written(t)?.ten_thousandths())
                .map(CellValue::Decimal),
            (Scalar::Str(s), Fast::Date(kind)) => self
                .culture
                .forms
                .moment(s)
                .and_then(|m| m.serial(kind))
                .map(CellValue::DateTime),
            (Scalar::Str(s), Fast::Text | Fast::Any) => {
                out.push_text(s);
                return Some(());
            }
            _ => None,
        };
        let cell = match cell {
            Some(c) => c,
            None => {
                let m = match v {
                    Scalar::Null => Value::Null,
                    Scalar::Bool(b) => Value::Logical(b),
                    Scalar::Num(t) => Value::Number(Num::parse(t)?),
                    Scalar::Str(s) => Value::text(&*s),
                };
                let mut erred = false;
                let cell = conv.load(m, &self.culture, self.nulls, &mut erred)?;
                *errors += usize::from(erred);
                cell
            }
        };
        out.push(cell);
        Some(())
    }
}

impl Fast {
    /// The fast form of the type step's type for a column.
    fn of(to: Option<&MType>) -> Self {
        let Some(t) = to else { return Fast::Any };
        match (t.kind, t.facet) {
            (Kind::Any | Kind::AnyNonNull, _) => Fast::Any,
            (Kind::Number, Facet::Int64) => Fast::Int,
            (Kind::Number, Facet::Currency) => Fast::Currency,
            (Kind::Number, Facet::None | Facet::Double) => Fast::Real,
            (kind @ (Kind::Date | Kind::DateTime | Kind::DateTimeZone), _) => Fast::Date(kind),
            (Kind::Text, _) => Fast::Text,
            _ => Fast::None,
        }
    }
}
