//! The streamed read of a connector's folded query (`docs/formats/data-sources.md`,
//! *Connectors*, streamed reads).
//!
//! Role: load connector (streaming)
//!
//! When a query evaluates to a remote table not read yet (a table of a database the evaluator
//! folded steps into), its rows are read chunk by chunk as the source sends them
//! ([`crate::connect::Source::fetch_columns`]) and each value goes straight into the loaded
//! column, with the conversions the evaluator and the load make (the source value as an M value,
//! then `super::cell` and the coercion of `super::to_table_data`): no M row is built and the
//! answer is never held whole. A connector that decodes its values into columns
//! ([`crate::connect::ColumnChunks`], `super::wire`) hands over columns already converted and
//! packed where every value loads straight; rows of values are turned into such columns here
//! ([`ColumnChunk::of_rows`]); the rest takes the same conversions here. With a
//! sink, each chunk goes to the sink and is dropped; without one, the columns are kept.
//!
//! The result is the evaluator's: same names, types and values, error values loaded as blanks
//! (or, with `strict_errors`, the error the evaluator reports: each column's first one, the
//! leftmost column's wins), the same caps. A column of no type (`any`) has its type inferred
//! from every value, so the chunks of such a table are kept, packed, and handed over at the end.
//! Any other value is the evaluated table, for the caller to load.

use std::rc::Rc;

use super::ast::Expr;
use super::convert::{self, CultureInfo, convert_to};
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::types_step;
use super::packed::Filled;
use super::remote::{self, Remote};
use super::value::{Flow, Kind, MType, Table, Value};
use super::wire::{Built, ColumnChunk, Pending, Stepped};
use crate::connect::{Handed, RemoteColumn, RemoteType, RemoteValue};
use crate::stamp::Losing;
use crate::value::{self as cv, Coercion};
use crate::{
    CellValue, Chunk, ChunkColumn, ColumnData, DataType, DateKind, Error, SourceOptions, TableData, Values,
};

/// What [`evaluate`] did.
pub(super) enum Outcome {
    /// The rows were streamed: the columns without rows (with a sink) or with every row
    /// (without), and the row count.
    Streamed(TableData, usize),
    /// Not a connector's folded query: the evaluated table.
    Whole(Rc<Table>),
}

/// Evaluates `main`; a connector's folded query is streamed (see the module).
pub(super) fn evaluate(
    main: &Expr,
    interp: &mut Interp,
    errors_as_null: bool,
    sink: Option<CountSink<'_>>,
) -> Result<Outcome, Error> {
    let v = match interp.eval(main, &None) {
        Ok(v) => v,
        Err(f) => return super::finish_table(Err(f)).map(Outcome::Whole),
    };
    value(interp, v, errors_as_null, sink)
}

/// The type step of a streamed query: each column's new type and the culture of the conversions.
struct Typing {
    ops: Vec<(String, MType)>,
    culture: CultureInfo,
}

impl Typing {
    fn of(t: Option<&Self>, name: &str) -> Option<MType> {
        t.and_then(|t| t.ops.iter().find(|(n, _)| n == name).map(|(_, t)| t.clone()))
    }

    /// The types a load gives the columns.
    fn stepped(t: Option<&Self>) -> Stepped {
        let ops = t.map_or(&[][..], |t| &t.ops);
        let types = ops
            .iter()
            .filter_map(|(n, t)| Some((n.clone(), super::column_type(t).ok()??)));
        Stepped(std::sync::Arc::new(types.collect()))
    }
}

/// Whether evaluating `e` reads no row: a table a connector's function navigates to, with steps that fold.
fn navigates<'e>(steps: &Steps<'e>, e: &'e Expr, opts: &SourceOptions) -> bool {
    const FOLDED: [&str; 3] = ["Table.SelectColumns", "Table.RemoveColumns", "Table.SelectRows"];
    let mut e = steps.resolve(e);
    for _ in 0..64 {
        e = match e {
            Expr::Field(x, ..) | Expr::Item(x, ..) => steps.resolve(x),
            Expr::Call(f, args) => {
                let Expr::Ident(name) = &**f else { return false };
                if steps.bound(name) {
                    return false;
                }
                if opts.connectors.find(name).is_some() {
                    return true;
                }
                match args.first() {
                    Some(x) if FOLDED.contains(&&**name) => steps.resolve(x),
                    _ => return false,
                }
            }
            _ => return false,
        };
    }
    false
}

/// `main` when it is `Table.TransformColumnTypes` over a table of a connector ([`remote::plain_columns`]),
/// streamed: each chunk's values are converted as the step converts them, so the table is never held. `None`
/// for any other query, which [`evaluate`] runs.
pub(super) fn typed(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
) -> Option<Result<Outcome, Error>> {
    if opts.connectors.is_empty() {
        return None;
    }
    let (steps, body) = Steps::of(main, interp, opts);
    let (types, table) = types_step(&steps, interp, steps.resolve(body))?;
    let mut types = types?;
    if !navigates(&steps, table, opts) {
        return None;
    }
    let v = steps.value(interp, Some(table))?;
    let columns = remote::plain_columns(&remote::streamable(&v)?)?;
    let mut ops = Vec::with_capacity(types.ops.len());
    for (name, to) in std::mem::take(&mut types.ops) {
        let from = columns.iter().find(|c| c.name == name)?;
        // (the load leaves a binary column out, a structured one too, but not once it is of another type)
        if matches!(from.ty, RemoteType::Binary | RemoteType::Any) || super::column_type(&to).ok()?.is_none()
        {
            return None;
        }
        let was = remote::column_of(from).ty;
        // a step to the type the column has converts nothing, nor one from a double or a decimal to any number
        let any = to.facet == was.facet || to.facet == MType::prim(Kind::Number).facet;
        let same = was.kind == to.kind && any && super::column_type(&was) == super::column_type(&to);
        if !(same && to.fields.is_none() && to.ext.is_none()) {
            ops.push((name, to));
        }
    }
    let typing = Typing {
        ops,
        culture: types.culture,
    };
    Some(value_typed(interp, v, Some(&typing), !opts.strict_errors, sink))
}

/// [`evaluate`] with `sink` taking each chunk on this thread, before the next one is read: on
/// a machine whose cores differ in speed, a second busy thread can slow the read down more
/// than the sink's work costs (G141).
pub(super) fn evaluate_here(
    main: &Expr,
    interp: &mut Interp,
    errors_as_null: bool,
    sink: CountSink<'_>,
) -> Result<Outcome, Error> {
    let v = match interp.eval(main, &None) {
        Ok(v) => v,
        Err(f) => return super::finish_table(Err(f)).map(Outcome::Whole),
    };
    let Some(r) = remote::streamable(&v) else {
        let forced = remote::force_value(interp, v);
        return super::finish_table(forced).map(Outcome::Whole);
    };
    drop(v);
    stream(interp, &r, None, errors_as_null, Some(sink))
}

/// [`evaluate`] of a value already evaluated.
pub(super) fn value(
    interp: &mut Interp,
    v: Value,
    errors_as_null: bool,
    sink: Option<CountSink<'_>>,
) -> Result<Outcome, Error> {
    value_typed(interp, v, None, errors_as_null, sink)
}

fn value_typed(
    interp: &mut Interp,
    v: Value,
    typing: Option<&Typing>,
    errors_as_null: bool,
    sink: Option<CountSink<'_>>,
) -> Result<Outcome, Error> {
    // (the values of the stream's columns say no offset: whoever shows them asks for the rows)
    let shown = |r: &Rc<Remote>| interp.moments && remote::may_be_zoned(r);
    let Some(r) = remote::streamable(&v).filter(|r| !shown(r)) else {
        let forced = remote::force_value(interp, v);
        return super::finish_table(forced).map(Outcome::Whole);
    };
    drop(v);
    let Some(sink) = sink else {
        return stream(interp, &r, typing, errors_as_null, None);
    };
    // the sink takes each chunk on a thread of its own while the next one is read; its error
    // stops the read and is the load's (it comes before anything read after its chunk)
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<(Chunk, Vec<usize>)>(1);
        let worker = std::thread::Builder::new()
            .name("bicraft-load".into())
            .spawn_scoped(scope, move || -> Result<(), Error> {
                for (chunk, errors) in rx {
                    sink(chunk, &errors)?;
                }
                Ok(())
            })
            .map_err(|e| Error::LimitExceeded(format!("could not start the load thread: {e}")))?;
        let mut ahead = move |chunk: Chunk, errors: &[usize]| -> Result<(), Error> {
            tx.send((chunk, errors.to_vec()))
                .map_err(|_| Error::LimitExceeded("the load stopped".into()))
        };
        let read = stream(interp, &r, typing, errors_as_null, Some(&mut ahead));
        drop(ahead);
        match worker.join() {
            Ok(Ok(())) => read,
            Ok(Err(e)) => Err(e),
            Err(_) => Err(Error::LimitExceeded("the load thread stopped".into())),
        }
    })
}

/// Streams the rows of the remote table `r` into the columns (see the module).
fn stream(
    interp: &mut Interp,
    r: &Rc<Remote>,
    typing: Option<&Typing>,
    errors_as_null: bool,
    mut sink: Option<CountSink<'_>>,
) -> Result<Outcome, Error> {
    // the source's structured and binary columns are not asked for: a model load leaves them out
    let (r, left_out) = match remote::without_unloaded(r) {
        Ok(narrowed) => narrowed,
        Err(f) => return super::finish_table(Err(f)).map(Outcome::Whole),
    };
    let mut b = Builder::new(errors_as_null);
    b.left_out = left_out;
    b.typing = typing;
    let steps = Typing::stepped(typing);
    // asked before the read: the source is busy while it hands the rows over
    b.durations = remote::durations(&r).map_err(|e| Error::Connector(e.message))?;
    b.given = remote::given(&r);
    let read = remote::stream(interp, &r, &steps, &mut |interp, got| {
        b.chunk(interp, &r, &steps, got, &mut sink).map_err(Flow::Fatal)
    });
    if let Err(f) = read {
        return super::finish_table(Err(f)).map(Outcome::Whole);
    }
    let left_out = b.left_out.clone();
    Ok(match b.finish(&mut sink)? {
        Outcome::Streamed(mut t, rows) => {
            t.set_left_out(left_out);
            Outcome::Streamed(t, rows)
        }
        whole => whole,
    })
}

/// The first error of a column: before or during the coercion, its row (1-based), the message.
type Failure = (bool, usize, String);

/// A packed column of a chunk.
enum Packed {
    /// Of the column's type.
    Typed(Values),
    /// Of a column of no type.
    Untyped(Filled),
}

/// A chunk kept until the types of its columns are known: its rows, columns and their error values.
struct Held {
    rows: usize,
    columns: Vec<Packed>,
    errors: Vec<usize>,
}

/// The loaded columns being built.
struct Builder<'t> {
    errors_as_null: bool,
    /// The type step of the query, and the type it gives each column.
    typing: Option<&'t Typing>,
    to: Vec<Option<MType>>,
    /// Where the numbers each column's type step rounds are noted.
    losing: Vec<Option<Losing>>,
    names: Vec<String>,
    /// Each column's declared type (`None`: inferred from every value).
    declared: Vec<Option<DataType>>,
    kinds: Vec<Option<DateKind>>,
    /// The current chunk's converted values not coerced yet.
    cells: Vec<Vec<CellValue>>,
    /// The current chunk's packed columns.
    packed: Vec<Option<Packed>>,
    /// The chunks read so far when a column's type is inferred.
    held: Vec<Held>,
    /// Error values loaded as blanks in `cells`, by column.
    errors: Vec<usize>,
    /// Coerced values kept (no sink).
    kept: Vec<Vec<CellValue>>,
    /// Each column's first error; once there is one nothing more is kept, the rest is read for
    /// the other columns' first errors.
    failed: Vec<Option<Failure>>,
    /// Rows converted, and the first row of `cells`.
    rows: usize,
    first: usize,
    started: bool,
    /// The columns' types once values were coerced.
    types: Option<Vec<DataType>>,
    /// The source's duration columns ([`crate::connect::Source::durations`]), until the
    /// columns are known.
    durations: Vec<String>,
    /// The types a grouping gives its columns ([`remote::given`]).
    given: Vec<Option<MType>>,
    /// The columns the load leaves out: those the source was not asked for, then the answer's
    /// binary ones (a grouping's, a join's, a native query's).
    left_out: Vec<String>,
}

impl Builder<'_> {
    fn new(errors_as_null: bool) -> Self {
        Self {
            errors_as_null,
            typing: None,
            to: Vec::new(),
            losing: Vec::new(),
            names: Vec::new(),
            declared: Vec::new(),
            kinds: Vec::new(),
            cells: Vec::new(),
            packed: Vec::new(),
            held: Vec::new(),
            errors: Vec::new(),
            kept: Vec::new(),
            failed: Vec::new(),
            rows: 0,
            first: 0,
            started: false,
            types: None,
            durations: Vec::new(),
            given: Vec::new(),
            left_out: Vec::new(),
        }
    }

    /// The columns' types, `durations` (columns of no type of their own) typed `duration`.
    fn start(
        &mut self,
        interp: &Interp,
        columns: &[RemoteColumn],
        durations: &[String],
    ) -> Result<(), Error> {
        for (i, rc) in columns.iter().enumerate() {
            let mut c = remote::column_read(interp, rc);
            if let Some(Some(t)) = self.given.get(i) {
                c.ty = t.clone();
            } else if rc.ty == RemoteType::Any && durations.contains(&rc.name) {
                c.ty = MType::prim(Kind::Duration).nullable();
            }
            let to = Typing::of(self.typing, &rc.name);
            if let Some(t) = &to {
                c.ty = t.clone();
            }
            let noted = to.as_ref().and_then(|t| interp.losing(&rc.name, t));
            self.losing.push(noted);
            self.to.push(to);
            self.declared
                .push(super::column_type(&c.ty).map_err(Error::UnsupportedSource)?);
            self.kinds.push(c.ty.date_kind());
            self.names.push(c.name.to_string());
        }
        let n = columns.len();
        self.cells = vec![Vec::new(); n];
        self.packed = (0..n).map(|_| None).collect();
        self.errors = vec![0; n];
        self.kept = vec![Vec::new(); n];
        self.failed = vec![None; n];
        self.started = true;
        Ok(())
    }

    fn typed(&self) -> bool {
        self.declared.iter().all(Option::is_some)
    }

    fn failing(&self) -> bool {
        self.failed.iter().any(Option::is_some)
    }

    /// Keeps the earliest error of column `ci` (any error before the coercion comes first).
    fn fail(&mut self, ci: usize, coercing: bool, row: usize, message: String) {
        if let Some(slot) = self.failed.get_mut(ci) {
            let earlier = match slot {
                None => true,
                Some((c, r, _)) => (coercing, row) < (*c, *r),
            };
            if earlier {
                *slot = Some((coercing, row, message));
            }
        }
    }

    fn chunk(
        &mut self,
        interp: &mut Interp,
        r: &Remote,
        steps: &Stepped,
        got: Handed,
        sink: &mut Option<CountSink<'_>>,
    ) -> Result<(), Error> {
        let got = self.without_binary(got)?;
        if !self.started {
            let columns = match &got {
                Handed::Rows(rows) => rows.columns.as_slice(),
                Handed::Columns(c) => c.columns(),
            };
            let durations = std::mem::take(&mut self.durations);
            self.start(interp, columns, &durations)?;
        }
        let columns = match got {
            Handed::Rows(rows) => {
                ColumnChunk::of_rows(rows, &self.declared, steps, interp.limits.max_cell_bytes)
            }
            Handed::Columns(c) => c,
        };
        self.columns_of(interp, r, columns)?;
        self.flush(sink)
    }

    /// `got` without its binary columns, which the load leaves out; an error when it has no other.
    fn without_binary(&mut self, got: Handed) -> Result<Handed, Error> {
        fn keep<T>(v: &mut Vec<T>, kept: &[bool]) {
            let mut kept = kept.iter();
            v.retain(|_| kept.next().copied().unwrap_or(true));
        }
        let columns = match &got {
            Handed::Rows(rows) => rows.columns.as_slice(),
            Handed::Columns(c) => c.columns(),
        };
        let kept: Vec<bool> = columns.iter().map(|c| c.ty != RemoteType::Binary).collect();
        if kept.iter().all(|k| *k) {
            return Ok(got);
        }
        if !self.started {
            let binary = columns.iter().zip(&kept).filter(|(_, k)| !**k);
            self.left_out.extend(binary.map(|(c, _)| c.name.clone()));
        }
        if !kept.contains(&true) {
            return Err(remote::nothing_to_load(&self.left_out));
        }
        Ok(match got {
            Handed::Rows(mut rows) => {
                keep(&mut rows.columns, &kept);
                for row in &mut rows.rows {
                    keep(row, &kept);
                }
                Handed::Rows(rows)
            }
            Handed::Columns(mut c) => {
                keep(&mut c.columns, &kept);
                keep(&mut c.values, &kept);
                Handed::Columns(c)
            }
        })
    }

    /// Takes a chunk by column: a packed column as it is, the others' values converted in row
    /// order.
    fn columns_of(&mut self, interp: &mut Interp, r: &Remote, c: ColumnChunk) -> Result<(), Error> {
        let first = self.rows;
        let mut mixed = Vec::new();
        for (ci, built) in c.values.into_iter().enumerate() {
            let packed = match built {
                Built::Packed(values) => Some(Packed::Typed(values)),
                Built::Untyped(values) => Some(Packed::Untyped(*values)),
                Built::Mixed(values) => {
                    mixed.push((ci, values.into_iter()));
                    None
                }
            };
            if let Some(slot) = self.packed.get_mut(ci) {
                *slot = packed;
            }
        }
        for (ci, _) in &mixed {
            if let Some(col) = self.cells.get_mut(*ci) {
                col.reserve(c.rows);
            }
        }
        for i in 0..c.rows {
            let at = first.saturating_add(i).saturating_add(1);
            for (ci, values) in &mut mixed {
                match values.next() {
                    Some(Pending::Cell(v)) => self.push(*ci, v),
                    Some(Pending::Raw(v)) => self.general(interp, r, *ci, at, v)?,
                    None => {}
                }
            }
        }
        self.rows = first.saturating_add(c.rows);
        Ok(())
    }

    fn push(&mut self, ci: usize, c: CellValue) {
        if let Some(col) = self.cells.get_mut(ci) {
            col.push(c);
        }
    }

    /// A value of column `ci`, row `at`, through the general path: an M value, then the load's
    /// cell.
    fn general(
        &mut self,
        interp: &mut Interp,
        r: &Remote,
        ci: usize,
        at: usize,
        v: RemoteValue,
    ) -> Result<(), Error> {
        let declared = self.declared.get(ci).copied().flatten();
        let stopped = |f: Flow| match f {
            Flow::Fatal(e) => e,
            Flow::Err(e) => Error::Evaluation {
                reason: e.reason.clone(),
                message: e.message.clone(),
            },
        };
        let mut v = remote::value_of(interp, r, v).map_err(stopped)?;
        if let (Some(Some(to)), Some(typing)) = (self.to.get(ci), self.typing)
            && !matches!(v, Value::Error(_))
        {
            let losing = self.losing.get(ci).and_then(Option::as_ref);
            convert::note_changed(losing, &v, &typing.culture);
            v = Value::store(convert_to(&v, to, &typing.culture)).map_err(stopped)?;
        }
        if matches!(v, Value::Error(_))
            && let Some(n) = self.errors.get_mut(ci)
        {
            *n = n.saturating_add(1);
        }
        match super::cell(&v, declared, self.errors_as_null) {
            Ok(c) => self.push(ci, c),
            Err(message) => self.fail(ci, false, at, message),
        }
        Ok(())
    }

    /// The pending rows by column, each value of a typed column coerced to its type.
    fn columns(&mut self) -> Vec<Packed> {
        let cells = std::mem::take(&mut self.cells);
        let mut out = Vec::with_capacity(cells.len());
        for (ci, values) in cells.into_iter().enumerate() {
            if let Some(packed) = self.packed.get_mut(ci).and_then(Option::take) {
                out.push(packed);
                continue;
            }
            let Some(data_type) = self.declared.get(ci).copied().flatten() else {
                let mut col = Filled::new(None, true);
                values.into_iter().for_each(|v| col.push(v));
                out.push(Packed::Untyped(col));
                continue;
            };
            let mode = Coercion {
                parse_text: false,
                format_text: false,
            };
            let mut col = Vec::with_capacity(values.len());
            for (i, v) in values.into_iter().enumerate() {
                match cv::coerce(v, data_type, mode) {
                    Ok(v) => col.push(v),
                    Err(message) => {
                        self.fail(ci, true, self.row(i), message);
                        col.clear();
                        break;
                    }
                }
            }
            out.push(Packed::Typed(Values::Cells(col)));
        }
        self.cells = vec![Vec::new(); out.len()];
        out
    }

    /// The table's row (1-based) of the pending row `i`.
    fn row(&self, i: usize) -> usize {
        self.first.saturating_add(i).saturating_add(1)
    }

    /// The columns' types: declared, or those of all the values kept.
    fn types(&self) -> Vec<DataType> {
        let of = |ci: usize| {
            let chunks = self.held.iter();
            chunks.filter_map(move |h| match h.columns.get(ci)? {
                Packed::Untyped(col) => col.kind(),
                Packed::Typed(_) => None,
            })
        };
        let declared = self.declared.iter().enumerate();
        declared
            .map(|(ci, d)| d.unwrap_or_else(|| of(ci).fold(None, cv::with_kind).unwrap_or(DataType::String)))
            .collect()
    }

    /// The pending rows coerced, then handed to the sink or kept; a chunk with a column of no
    /// type waits for [`Self::release`].
    fn flush(&mut self, sink: &mut Option<CountSink<'_>>) -> Result<(), Error> {
        if self.rows == self.first {
            return Ok(());
        }
        let columns = self.columns();
        let rows = self.rows.saturating_sub(self.first);
        self.first = self.rows;
        if self.failing() {
            self.held.clear();
            return Ok(());
        }
        let errors = std::mem::replace(&mut self.errors, vec![0; columns.len()]);
        self.held.push(Held {
            rows,
            columns,
            errors,
        });
        if self.typed() {
            self.release(sink)?;
        }
        Ok(())
    }

    /// Gives the chunks kept to the sink, or their values to the table, in the columns' types.
    fn release(&mut self, sink: &mut Option<CountSink<'_>>) -> Result<(), Error> {
        let types = self.types();
        let mut first = 0usize;
        let mut chunks = Vec::with_capacity(self.held.len());
        for held in std::mem::take(&mut self.held) {
            let Held {
                rows,
                columns,
                errors,
            } = held;
            let mut values = Vec::with_capacity(columns.len());
            for ((ci, column), data_type) in columns.into_iter().enumerate().zip(&types) {
                let column = match column {
                    Packed::Typed(v) => v,
                    Packed::Untyped(col) => match col.into_values(*data_type) {
                        Ok(v) => v,
                        Err((row, message)) => {
                            self.fail(ci, true, first.saturating_add(row).saturating_add(1), message);
                            continue;
                        }
                    },
                };
                values.push(column);
            }
            first = first.saturating_add(rows);
            chunks.push((values, errors));
        }
        if self.failing() {
            return Ok(());
        }
        for (values, errors) in chunks {
            match sink.as_mut() {
                Some(sink) => (*sink)(self.chunk_of(&types, values)?, &errors)?,
                None => {
                    for (kept, values) in self.kept.iter_mut().zip(values) {
                        let mut cells = values.into_cells();
                        if kept.is_empty() {
                            *kept = cells;
                        } else {
                            kept.append(&mut cells);
                        }
                    }
                }
            }
        }
        self.types = Some(types);
        Ok(())
    }

    /// The chunk handed to the sink.
    fn chunk_of(&self, types: &[DataType], values: Vec<Values>) -> Result<Chunk, Error> {
        let columns = types.iter().zip(values).zip(&self.names);
        let mut c = Chunk::new(
            columns
                .map(|((data_type, values), name)| ChunkColumn {
                    name: name.clone(),
                    data_type: *data_type,
                    values,
                })
                .collect(),
        )?;
        c.set_date_kinds(self.kinds.clone());
        c.set_left_out(self.left_out.clone());
        Ok(c)
    }

    fn table(&self, columns: Vec<(DataType, Vec<CellValue>)>) -> Result<TableData, Error> {
        let columns = columns
            .into_iter()
            .zip(&self.names)
            .map(|((data_type, values), name)| ColumnData {
                name: name.clone(),
                data_type,
                values,
            })
            .collect();
        let mut t = TableData::new(columns)?;
        t.set_date_kinds(self.kinds.clone());
        Ok(t)
    }

    fn finish(mut self, sink: &mut Option<CountSink<'_>>) -> Result<Outcome, Error> {
        let with_sink = sink.is_some();
        self.release(sink)?;
        // the evaluator converts column by column: the leftmost column's first error is its
        // error
        if let Some((ci, (_, row, message))) = self
            .failed
            .iter()
            .enumerate()
            .find_map(|(i, f)| f.clone().map(|f| (i, f)))
        {
            return Err(Error::Value {
                row,
                column: self.names.get(ci).cloned().unwrap_or_default(),
                message,
            });
        }
        let types: Vec<DataType> = match self.types.take() {
            Some(t) => t,
            None => self
                .declared
                .iter()
                .map(|d| d.unwrap_or_else(|| cv::infer_from_values(&[])))
                .collect(),
        };
        let rows = self.rows;
        let columns: Vec<(DataType, Vec<CellValue>)> = if with_sink {
            types.into_iter().map(|t| (t, Vec::new())).collect()
        } else {
            let kept = std::mem::take(&mut self.kept);
            types.into_iter().zip(kept).collect()
        };
        Ok(Outcome::Streamed(self.table(columns)?, rows))
    }
}

/// A number as the load's cell, the same as the general path's (`super::cell`): a whole number
/// up to 15 digits in an untyped column (M's `Num::int`), a double otherwise.
pub(super) fn number(x: f64, declared: Option<DataType>) -> CellValue {
    match cv::int_from_f64(x) {
        Some(i) if declared.is_none() && x.abs() < 9.0e15 => CellValue::Int(i),
        _ => CellValue::Real(x),
    }
}

/// Integers up to 15 digits are M doubles (`Num::int`).
pub(super) const WHOLE: i64 = 999_999_999_999_999;

/// The loaded cell of a source value when the conversion is a plain one, the same cell as the
/// general path (the value as an M value, then `super::cell`) without building the M value;
/// the value back otherwise.
pub(super) fn direct(
    v: RemoteValue,
    declared: Option<DataType>,
    max_text: usize,
) -> Result<CellValue, RemoteValue> {
    Ok(match v {
        RemoteValue::Null => CellValue::Null,
        RemoteValue::Logical(b) => CellValue::Bool(b),
        RemoteValue::Int(i) if (-WHOLE..=WHOLE).contains(&i) && declared != Some(DataType::Decimal) => {
            number(i as f64, declared)
        }
        RemoteValue::Double(x) if declared != Some(DataType::Decimal) => number(x, declared),
        RemoteValue::Text(t) if t.len() <= max_text => CellValue::Text(t),
        RemoteValue::Decimal(t) => match decimal_cell(&t, declared) {
            Some(c) => c,
            None => return Err(RemoteValue::Decimal(t)),
        },
        RemoteValue::Date { year, month, day } => match remote::day(year, month, day) {
            Ok(n) => CellValue::DateTime(n as f64),
            Err(_) => return Err(RemoteValue::Date { year, month, day }),
        },
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        } => match remote::day(year, month, day).ok().filter(|_| millis < 86_400_000) {
            Some(n) => CellValue::DateTime(cv::ole_value(n, i64::from(millis))),
            None => {
                return Err(RemoteValue::DateTime {
                    year,
                    month,
                    day,
                    millis,
                });
            }
        },
        // (a model's datetime holds milliseconds)
        RemoteValue::Ticks { .. } => match v.coarse() {
            Some((whole @ RemoteValue::DateTime { .. }, _)) => {
                return direct(whole, declared, max_text).map_err(|_| v);
            }
            _ => return Err(v),
        },
        other => return Err(other),
    })
}

/// [`direct`] of a decimal's text: the cell when the conversion is a plain one.
pub(super) fn decimal_cell(t: &str, declared: Option<DataType>) -> Option<CellValue> {
    match (declared, plain_decimal(t)) {
        // a decimal has no negative zero: `-0` is the evaluator's 0
        (Some(DataType::Double), Some(_)) => t
            .parse::<f64>()
            .ok()
            .map(|x| CellValue::Real(if x == 0.0 { 0.0 } else { x })),
        (Some(DataType::Decimal), Some((neg, whole, frac))) => {
            currency(neg, whole, frac).map(CellValue::Decimal)
        }
        _ => None,
    }
}

/// A decimal's text when it is plain (`-`, at most 27 digits, an optional fraction): its sign,
/// whole and fraction digits. Such a decimal is exact, so its double is the text's.
fn plain_decimal(t: &str) -> Option<(bool, &str, &str)> {
    let (neg, rest) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (whole, frac) = rest.split_once('.').unwrap_or((rest, ""));
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    (!whole.is_empty()
        && digits(whole)
        && digits(frac)
        && whole.len().saturating_add(frac.len()) <= 27
        && (!rest.contains('.') || !frac.is_empty()))
    .then_some((neg, whole, frac))
}

/// A plain decimal with at most 4 decimals as a currency cell (ten-thousandths).
fn currency(neg: bool, whole: &str, frac: &str) -> Option<i64> {
    if frac.len() > 4 {
        return None;
    }
    let mut n: i64 = 0;
    for c in whole
        .bytes()
        .chain(frac.bytes())
        .chain(std::iter::repeat_n(b'0', 4 - frac.len()))
    {
        n = n.checked_mul(10)?.checked_add(i64::from(c - b'0'))?;
    }
    Some(if neg { -n } else { n })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceOptions;

    /// A small deterministic generator (xorshift), so a failure repeats.
    struct Gen(u64);

    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn pick<T: Clone>(&mut self, of: &[T]) -> T {
            of[(self.next() % of.len() as u64) as usize].clone()
        }

        fn digits(&mut self, n: u64) -> String {
            let n = self.next() % (n + 1);
            (0..n)
                .map(|_| char::from(b'0' + (self.next() % 10) as u8))
                .collect()
        }

        fn value(&mut self) -> RemoteValue {
            match self.next() % 8 {
                0 => {
                    let r = (self.next() as i64) >> (self.next() % 64);
                    RemoteValue::Int(self.pick(&[
                        0,
                        -1,
                        999_999_999_999_999,
                        1_000_000_000_000_000,
                        -999_999_999_999_999,
                        -1_000_000_000_000_000,
                        i64::MAX,
                        i64::MIN,
                        9_007_199_254_740_993,
                        r,
                    ]))
                }
                1 => {
                    let r = f64::from_bits(self.next());
                    RemoteValue::Double(self.pick(&[
                        0.0,
                        -0.0,
                        1.5,
                        f64::NAN,
                        f64::INFINITY,
                        9.0e15,
                        8.999_999_999_999_999e15,
                        1e300,
                        123_456.0,
                        r,
                    ]))
                }
                2 => {
                    let sign = self.pick(&["", "-", "+", " "]);
                    // zeros too: a decimal has no negative zero
                    let whole = match self.next() % 4 {
                        0 => self.pick(&["0", "00"]).to_string(),
                        _ => self.digits(30),
                    };
                    let point = self.pick(&["", ".", "."]);
                    let frac = match self.next() % 4 {
                        0 => self.pick(&["0", "000"]).to_string(),
                        _ => self.digits(8),
                    };
                    let tail = self.pick(&["", "", "", "e3", " ", "x"]);
                    RemoteValue::Decimal(format!("{sign}{whole}{point}{frac}{tail}"))
                }
                3 => RemoteValue::Text(self.pick(&["", "a", "abcdef", "é"]).to_string()),
                4 => RemoteValue::Date {
                    year: self.pick(&[1, 1899, 1900, 2024, 9999, 10_000, -5]),
                    month: self.pick(&[0, 1, 2, 12, 13]),
                    day: self.pick(&[0, 1, 28, 29, 30, 31, 32]),
                },
                5 => RemoteValue::Logical(self.next().is_multiple_of(2)),
                6 => RemoteValue::DateTime {
                    year: self.pick(&[1, 1899, 1900, 2024, 9999, 10_000, -5]),
                    month: self.pick(&[0, 1, 2, 12, 13]),
                    day: self.pick(&[0, 1, 28, 29, 30, 31, 32]),
                    millis: self.pick(&[0, 1, 43_200_000, 86_399_999, 86_400_000, u32::MAX]),
                },
                _ => RemoteValue::Null,
            }
        }
    }

    #[test]
    fn the_direct_conversion_loads_what_the_general_path_loads() {
        let opts = SourceOptions {
            limits: crate::Limits {
                max_cell_bytes: 3,
                ..crate::Limits::default()
            },
            ..SourceOptions::default()
        };
        let interp = Interp::new(&opts, Vec::new());
        let types = [
            None,
            Some(DataType::Int64),
            Some(DataType::Double),
            Some(DataType::Decimal),
            Some(DataType::String),
            Some(DataType::Boolean),
            Some(DataType::DateTime),
        ];
        let mut g = Gen(0x9E37_79B9_7F4A_7C15);
        let mut direct_hits = 0;
        for _ in 0..200_000 {
            let v = g.value();
            let declared = g.pick(&types);
            let Ok(got) = direct(v.clone(), declared, 3) else {
                continue;
            };
            direct_hits += 1;
            let general = Value::store(remote::m_value(&interp, "test", v.clone()))
                .map_err(|_| "fatal")
                .and_then(|m| super::super::cell(&m, declared, false).map_err(|_| "error"));
            assert_eq!(
                format!("{:?}", Ok::<_, &str>(got)),
                format!("{general:?}"),
                "{v:?} as {declared:?}"
            );
        }
        assert!(
            direct_hits > 50_000,
            "the direct conversion took {direct_hits} values"
        );
    }
}
