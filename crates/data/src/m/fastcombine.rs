//! The fast path of files put one after the other (`docs/formats/data-sources.md`, *Fast CSV loading*):
//!
//! Role: load table (fast-path)
//!
//! ```text
//! let
//!     January = Parquet.Document(File.Contents("…")),
//!     February = Parquet.Document(File.Contents("…")),
//!     Source = Table.Combine({January, February}),
//!     #"Changed Type" = Table.TransformColumnTypes(Source, {{"Date", type date}, …})
//! in
//!     #"Changed Type"
//! ```
//!
//! or, for the files of an archive (docs/formats/archives.md):
//!
//! ```text
//!     Source = Table.Combine(List.Transform(Files, each Table.PromoteHeaders(Csv.Document([Content], …)))),
//! ```
//!
//! Each table of the list is read by the fast path of its file (`fastcsv`, `fastparquet`), one after the
//! other, into the same sink. The steps after `Table.Combine` on whole columns alone give each row
//! what they would give it in its own table, so they are made there. When the tables have not the same
//! columns, in one order and of the same types, the evaluator puts them together, as it runs any other
//! query.

use std::rc::Rc;

use super::ast::{Expr, ListItem};
use super::eval::Interp;
use super::fastcsv::{CountSink, Steps};
use super::fastload::{Columns, fail};
use super::value::Value;
use super::{fastcsv, fastparquet};
use crate::{Chunk, Error, SourceOptions, TableData};

/// Most steps after `Table.Combine`.
const MAX_STEPS: usize = 16;

/// The queries that read each table `main` combines, the steps after it made in each; `None` for a
/// query of another shape.
fn parts(main: &Expr, interp: &mut Interp, opts: &SourceOptions) -> Option<Vec<Expr>> {
    let (steps, body) = Steps::of(main, interp, opts);
    let mut after: Vec<(&Expr, &[Expr])> = Vec::new();
    let mut e = steps.resolve(body);
    let list = loop {
        if let Some(args) = steps.call(interp, e, "Table.Combine") {
            let [list] = args else { return None };
            break steps.resolve(list);
        }
        let step = [
            "Table.TransformColumnTypes",
            "Table.SelectColumns",
            "Table.RemoveColumns",
            "Table.RenameColumns",
            "Table.ReorderColumns",
        ]
        .into_iter()
        .find_map(|name| steps.call(interp, e, name))?;
        let (Expr::Call(f, _), [input, rest @ ..]) = (e, step) else {
            return None;
        };
        if after.len() >= MAX_STEPS {
            return None;
        }
        after.push((f, rest));
        e = steps.resolve(input);
    };
    let (tables, param): (Vec<(Expr, Option<Value>)>, Rc<str>) = match list {
        Expr::List(items) => {
            let one = |item: &ListItem| match item {
                ListItem::One(table) => Some((table.clone(), None)),
                ListItem::Range(..) => None,
            };
            (items.iter().map(one).collect::<Option<_>>()?, "".into())
        }
        // a function of each file of an archive
        list => {
            let [files, Expr::Func(params, table)] = steps.call(interp, list, "List.Transform")? else {
                return None;
            };
            let [param] = params.as_slice() else { return None };
            if !steps.only_takes_apart(files) {
                return None;
            }
            let Value::List(files) = steps.value(interp, Some(files))? else {
                return None;
            };
            let table = |file: &Value| ((**table).clone(), Some(file.clone()));
            (files.iter().map(table).collect(), Rc::clone(&param.name))
        }
    };
    let one = |(table, file): (Expr, Option<Value>)| {
        let mut query = table;
        for (f, rest) in after.iter().rev() {
            let args = std::iter::once(query).chain(rest.iter().cloned()).collect();
            query = Expr::Call(Box::new((*f).clone()), args);
        }
        let bindings = match main {
            Expr::Let(bindings, _) => Some(bindings),
            _ => None,
        };
        match (bindings, file) {
            // the function's parameter is a step of its own, which none has the name of
            (bindings, Some(file)) => {
                let mut with = bindings.map(|b| b.to_vec()).unwrap_or_default();
                with.push((Rc::clone(&param), Rc::new(Expr::Const(file))));
                Expr::Let(Rc::new(with), Box::new(query))
            }
            (Some(bindings), None) => Expr::Let(Rc::clone(bindings), Box::new(query)),
            (None, None) => query,
        }
    };
    if bound(main, &param) {
        return None;
    }
    let parts: Vec<Expr> = tables.into_iter().map(one).collect();
    (!parts.is_empty()).then_some(parts)
}

/// Whether a step of `main` has the name `name`.
fn bound(main: &Expr, name: &str) -> bool {
    matches!(main, Expr::Let(b, _) if b.iter().any(|(n, _)| &**n == name))
}

/// Loads `main` file by file when it has the shape and there is a sink for the rows; `None` otherwise (the
/// caller evaluates it, and the chunks the sink received are void).
pub(super) fn try_load_into(
    main: &Expr,
    interp: &mut Interp,
    opts: &SourceOptions,
    sink: Option<CountSink<'_>>,
    packed: bool,
) -> Option<Result<(TableData, usize), Error>> {
    let sink = sink?;
    // (the firewall follows the data of each step the evaluator runs)
    if interp.firewall.is_some() {
        return None;
    }
    let parts = parts(main, interp, opts)?;
    // every table is one read here, with the same columns, before any is read: columns of two types are
    // combined into one of any type, whatever their values
    let mut sizes = Vec::with_capacity(parts.len());
    let mut first: Option<Columns> = None;
    for part in &parts {
        let (size, columns) = match fastcsv::columns(part, interp, opts) {
            Some((size, columns)) => (Some(size), columns),
            None => (None, fastparquet::columns(part, interp, opts)?),
        };
        if first.as_ref().is_some_and(|first| *first != columns) {
            return None;
        }
        first.get_or_insert(columns);
        sizes.push(size);
    }
    // how far a load is, in bytes of text, is known when every file is a text
    let total: Option<u64> = sizes.iter().copied().sum();
    let mut before = 0u64;
    let mut rows = 0usize;
    let mut table = None;
    for (part, size) in parts.iter().zip(sizes) {
        let mut placed = |mut chunk: Chunk, errors: &[usize]| {
            if let (Some((done, _)), Some(total)) = (chunk.read(), total) {
                chunk.set_read(before.saturating_add(done).min(total), total);
            }
            sink(chunk, errors)
        };
        let read = match size {
            Some(_) => fastcsv::try_load_into(part, interp, opts, Some(&mut placed), packed),
            None => fastparquet::try_load_into(part, interp, opts, Some(&mut placed), packed),
        };
        let (columns, n) = match read? {
            Ok(read) => read,
            // the evaluator says which row of them all an error is at
            Err(Error::Value { .. }) => return None,
            Err(e) => return Some(Err(e)),
        };
        rows = rows.saturating_add(n);
        if let Err(e) = interp.check_rows(rows) {
            return fail(e);
        }
        before = before.saturating_add(size.unwrap_or(0));
        table.get_or_insert(columns);
    }
    table.map(|table| Ok((table, rows)))
}
