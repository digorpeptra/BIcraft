//! Value traits and the evaluation environment of G108 (2026-12-01): `Value.Lineage`,
//! `Value.Traits`, `Value.VersionIdentity`, `Variable.Value`, `Variable.ValueOrDefault` and
//! `Function.InvokeAfter`. The public Power Query M reference marks the first two for internal use
//! and describes no result; BIcraft keeps no lineage, traits or versions, and its evaluation
//! environment defines no variables, so these give what a value without any of them gives (our
//! reading; `docs/formats/data-sources.md`, "Added in G108").

use super::{Builtin, arg, b, func, text};
use crate::m::eval::Interp;
use crate::m::value::{Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Value.Lineage", 1, 1, nothing),
    b("Value.Traits", 1, 1, traits),
    b("Value.VersionIdentity", 1, 1, nothing),
    b("Variable.Value", 1, 1, variable),
    b("Variable.ValueOrDefault", 1, 2, variable_or_default),
    b("Function.InvokeAfter", 2, 2, invoke_after),
];

/// `Value.Lineage`, `Value.VersionIdentity`: null, BIcraft's values carry neither.
fn nothing(_: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(Value::Null)
}

/// `Value.Traits(value)`: an empty table (no column, no row), BIcraft's values carry no traits.
fn traits(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    super::table::make(interp, Vec::new(), Vec::new())
}

/// `Variable.Value(identifier)`: no variable is defined, so an error naming it.
fn variable(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let name = text(arg(a, 0))?;
    expr_err(format!("The variable '{name}' isn't defined."))
}

/// `Variable.ValueOrDefault(identifier, defaultValue)`: the default (null when omitted), no
/// variable being defined.
fn variable_or_default(_: &mut Interp, a: &[Value]) -> Res<Value> {
    text(arg(a, 0))?;
    Ok(arg(a, 1).clone())
}

/// `Function.InvokeAfter(function, delay)`: the function's result. BIcraft never waits (an
/// evaluation is not held up by a query's own timers), so the delay, a duration, is not slept.
fn invoke_after(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = func(arg(a, 0))?.clone();
    match arg(a, 1) {
        Value::Duration(ms) if *ms >= 0 => interp.call(&f, Vec::new()),
        Value::Duration(_) => expr_err("The delay must not be negative."),
        other => super::conv_err(other, "Duration"),
    }
}
