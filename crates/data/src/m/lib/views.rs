//! Views of G108 (2026-11-30, 2026-12-01): `Table.View`, `Binary.View`, their `ViewFunction` and
//! `ViewError` functions and the `Value.*` ones. BIcraft evaluates a view
//! into a table at once: the `GetType` and `GetRows` handlers are called (written in M), a
//! missing or failing one falls back to the table given; the other handlers (`GetRowCount`,
//! `OnTake`, `OnSelectRows`, …) are not called, since the public Power Query M reference requires
//! each to give what the default operation gives, which BIcraft then works out over the rows
//! (`docs/formats/data-sources.md`, "Added in G108"). An error raised from a record a
//! `ViewError` function made is not a reason to fall back: it is raised.

use super::{Builtin, arg, b, conv_err, func, record, tbl};
use crate::m::eval::Interp;
use crate::m::value::{Flow, Kind, Record, Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Table.View", 2, 2, view),
    b("Table.ViewFunction", 1, 1, view_function),
    b("Table.ViewError", 1, 1, view_error),
    b("Value.ViewFunction", 1, 1, view_function),
    b("Value.ViewError", 1, 1, view_error),
    b("Binary.View", 2, 2, binary_view),
    b("Binary.ViewFunction", 1, 1, view_function),
    b("Binary.ViewError", 1, 1, view_error),
];

/// A handler of the record: a function, or `None` when the field is absent or null.
fn handler(h: &Record, name: &str) -> Res<Option<Value>> {
    match h.get(name).cloned().map(Value::check).transpose()? {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(func(&v)?.clone())),
    }
}

/// Calls a handler with no argument and checks its result; a catchable error gives `None` when
/// the view has a table to fall back to, and is raised otherwise.
fn call_handler(
    interp: &mut Interp,
    f: &Value,
    fallback: bool,
    check: impl FnOnce(&Value) -> Res<()>,
) -> Res<Option<Value>> {
    let r = interp
        .call(f, Vec::new())
        .and_then(Value::check)
        .and_then(|v| check(&v).map(|()| v));
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Flow::Err(e)) if fallback && !e.view => Ok(None),
        Err(e) => Err(e),
    }
}

/// `Table.View(table, handlers)`: the rows `GetRows` gives (else the table's), with the type
/// `GetType` gives (else the rows' own), its columns renamed and retyped by position as
/// `Value.ReplaceType` does. Without a table both handlers are required.
fn view(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let table = match arg(a, 0) {
        Value::Null => None,
        v => Some(tbl(v)?.clone()),
    };
    let h = record(arg(a, 1))?.clone();
    let get_type = handler(&h, "GetType")?;
    let get_rows = handler(&h, "GetRows")?;
    let fallback = table.is_some();
    let rows = match &get_rows {
        Some(f) => call_handler(interp, f, fallback, |v| tbl(v).map(|_| ()))?,
        None => None,
    };
    let rows = match (rows, table) {
        (Some(v), _) => v,
        (None, Some(t)) => Value::Table(t),
        (None, None) => return expr_err("A view without a table needs GetType and GetRows handlers."),
    };
    let ty = match &get_type {
        Some(f) => call_handler(interp, f, fallback, |v| match v {
            Value::Type(t) if t.kind == Kind::Table && t.fields.is_some() => Ok(()),
            other => conv_err(other, "Type"),
        })?,
        None if !fallback => return expr_err("A view without a table needs GetType and GetRows handlers."),
        None => None,
    };
    match ty {
        Some(t) => super::misc::replace_type(interp, &[rows, t]),
        None => Ok(rows),
    }
}

/// `Table.ViewFunction(function)`: the function itself. A view's `OnInvoke` handler is never
/// called (BIcraft's views are tables at once), so the function always applies, which is what
/// the reference gives when no handler takes the call.
fn view_function(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(func(arg(a, 0))?.clone())
}

/// `Table.ViewError(errorRecord)` (and `Value.ViewError`, `Binary.ViewError`): the record, marked
/// so that an error raised from it inside a view's handler is raised, not a reason to fall back.
fn view_error(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut r = Record::clone(record(arg(a, 0))?);
    r.view_error = true;
    Ok(Value::Record(std::rc::Rc::new(r)))
}

/// `Binary.View(binary, handlers)`: the bytes `GetStream` gives (else the binary's). Without a
/// binary `GetStream` is required; with one, a missing or failing handler falls back to it. The
/// other handlers (`GetLength`, `OnSplit`, …) are never called, as for `Table.View`.
fn binary_view(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let binary = match arg(a, 0) {
        Value::Null => None,
        v @ Value::Binary(_) => Some(v.clone()),
        other => return conv_err(other, "Binary"),
    };
    let h = record(arg(a, 1))?.clone();
    let fallback = binary.is_some();
    let bytes = match handler(&h, "GetStream")? {
        Some(f) => call_handler(interp, &f, fallback, |v| match v {
            Value::Binary(_) => Ok(()),
            other => conv_err(other, "Binary"),
        })?,
        None => None,
    };
    match (bytes, binary) {
        (Some(v), _) | (None, Some(v)) => Ok(v),
        (None, None) => expr_err("A binary view without a binary needs a GetStream handler."),
    }
}
