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
//! (with or without the type step, also as nested calls). Instead of a record of M values per
//! item, a table of them and the load's conversion of each, the document is read record by
//! record (`json::Records`) and each field is converted straight into its packed column
//! (`packed::Filled`) with the conversions `Table.TransformColumnTypes` and the load make
//! (`fastload::Conv`), with exact fast forms for whole numbers, amounts, doubles, ISO dates and
//! texts. The columns are the first record's fields, as `Table.FromRecords` takes them.
//!
//! The text is cut before records into blocks the scan pool's threads read. A cut is only a guess
//! (`}, {` may sit inside a string): a block counts when it starts where the one before it stopped,
//! and is read again from there otherwise, so the records are always those of one reading. With a
//! sink, the rows go to it as they are read when every column has its type (an untyped column's is
//! inferred from all its values: the blocks are kept until the end).
//!
//! The result is the evaluator's: same names, types, values, errors loaded as blanks, the same
//! row cap. A field holding an object or a list, a record without one of the columns, an empty
//! list, a document `Json.Document` refuses, or anything else the evaluator reports returns
//! `None`: the evaluator runs the query.

use std::borrow::Cow;

use super::ast::Expr;
use super::convert::CultureInfo;
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Conv, Step, Types, fail, types_step};
use super::fastremote::number;
use super::json::{Key, Records, Scalar, key_text};
use super::packed::{Filled, Part, Parts};
use super::value::{Facet, Kind, MType, Num, Value, plain_real};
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
    let fr = steps.call(interp, after, "Table.FromRecords")?;
    if fr.len() != 1 {
        return None;
    }
    let doc = steps.call(interp, steps.resolve(fr.first()?), "Json.Document")?;
    let content = steps.value(interp, doc.first())?;
    let encoding = super::lib::opt_number(&steps.value(interp, doc.get(1))?).ok()?;
    let Value::Binary(bin) = &content else {
        return None;
    };
    bin.file_path()?;
    let text = match super::lib::source::source_text(interp, &content, encoding) {
        Ok(t) => t,
        Err(f) => return fail(f),
    };
    if let Err(f) = interp.tick((text.len() / 16) as u64) {
        return fail(f);
    }
    let max_items = interp.limits.max_rows.saturating_mul(16);
    let depth = interp.limits.max_eval_depth.min(512);
    let text = text.trim_start_matches('\u{feff}');
    let records = Records::new(text, depth, max_items).ok()?;
    load(interp, opts, (text, max_items), records, types.as_ref(), sink)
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
    Date,
}

/// A column as the threads that read the blocks know it.
struct Plan {
    name: String,
    step: Option<Step>,
    fast: Fast,
}

/// What the blocks are read with.
struct Shape<'t> {
    text: &'t str,
    max_items: usize,
    plans: Vec<Plan>,
    /// The columns' names as keys of the text, up to the first one that has an escape there.
    keys: Vec<String>,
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
/// [`BLOCK`] bytes.
struct Cuts<'t> {
    text: &'t [u8],
    at: usize,
}

impl Iterator for Cuts<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let mut at = self.at.saturating_add(BLOCK);
        // the end of the text when nothing is found, so that it is searched once
        self.at = self.text.len();
        let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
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
    (text, max_items): (&str, usize),
    mut records: Records<'_>,
    types: Option<&Types>,
    sink: Option<CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    let start = records.position();
    // the array itself, and the blocks' values
    let mut items = records.items();
    // the first record: the columns, its fields in order (a repeated key gives one)
    let mut names: Vec<Cow<'_, str>> = Vec::new();
    let more = records
        .next(&[], |k, _| {
            if let Key::Other(k) = k
                && !names.contains(&k)
            {
                names.push(k);
            }
        })
        .ok()?;
    // an empty list: a table without columns
    if !more || names.is_empty() {
        return None;
    }
    if names.len() > interp.limits.max_columns {
        return None;
    }
    // a type step naming a column the records do not have: the evaluator reports it
    if let Some(t) = types
        && t.ops.iter().any(|(n, _)| !names.iter().any(|m| m == n))
    {
        return None;
    }
    let mut convs = Vec::with_capacity(names.len());
    let mut plans = Vec::with_capacity(names.len());
    for n in &names {
        let to = Types::of(types, n);
        plans.push(Plan {
            name: n.to_string(),
            // a type a thread cannot carry: the evaluator's
            step: match &to {
                Some(t) => Some(Step::of(t)?),
                None => None,
            },
            fast: Fast::of(to.as_ref()),
        });
        convs.push(Conv::new(n.to_string(), &MType::any(), to)?);
    }
    let shape = Shape {
        text,
        max_items,
        plans,
        keys: names.iter().map_while(|n| key_text(n)).collect(),
        culture: types.map_or_else(|| interp.culture.clone(), |t| t.culture.clone()),
        nulls: !opts.strict_errors,
        packed: sink.is_some(),
    };
    let ops = types.map_or(0, |t| t.ops.len() as u64);
    let mut cuts = Cuts {
        text: text.as_bytes(),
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
            if items > max_items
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
            let conv = Conv::new(String::new(), &MType::any(), p.step.map(Step::mtype))?;
            cols.push((Filled::new(conv.declared, self.packed), conv, 0usize));
        }
        let mut vals: Vec<Option<Scalar<'_>>> = self.plans.iter().map(|_| None).collect();
        let mut records = Records::resume(self.text, start, self.max_items);
        let mut rows = 0usize;
        while records.position() < end && !records.is_done() {
            let more = records.next(&self.keys, |k, v| {
                // the fields usually come in the columns' order
                let i = match k {
                    Key::Expected(i) => Some(i),
                    Key::Other(k) => self.plans.iter().position(|p| p.name == k),
                };
                // a field that is not a column is left out; a repeated key keeps its last value
                if let Some(slot) = i.and_then(|i| vals.get_mut(i)) {
                    *slot = Some(v);
                }
            });
            if !matches!(more, Ok(true)) {
                return None;
            }
            for (((filled, conv, errors), p), v) in cols.iter_mut().zip(&self.plans).zip(&mut vals) {
                // a record without one of the columns: the evaluator reports it
                self.push(v.take()?, p.fast, conv, filled, errors)?;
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
        let cell = match (&v, fast) {
            (Scalar::Null, _) => Some(CellValue::Null),
            (Scalar::Num(t), Fast::Int) => cv::fast_int(t).map(CellValue::Int),
            (Scalar::Num(t), Fast::Real) => plain_real(t).map(CellValue::Real),
            (Scalar::Num(t), Fast::Any) => plain_real(t).map(|x| number(x, None)),
            (Scalar::Num(t), Fast::Currency) => cv::fast_fixed(t, b'.').map(CellValue::Decimal),
            (Scalar::Str(s), Fast::Date) => cv::fast_iso_day(s).map(|d| CellValue::DateTime(d as f64)),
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
            (Kind::Date | Kind::DateTime, _) => Fast::Date,
            (Kind::Text, _) => Fast::Text,
            _ => Fast::None,
        }
    }
}
