//! `Value.NativeQuery` on a value that is not a connector's navigation node: refused. A
//! connector's node is handled before the call (`m::remote`, `docs/formats/data-sources.md`,
//! *Native queries*).
//!
//! Role: evaluate query connector

use super::{Builtin, b};
use crate::m::eval::Interp;
use crate::m::value::{Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[b("Value.NativeQuery", 2, 4, native_query)];

/// `Value.NativeQuery(target, query, parameters, options)` whose target is not a database of an
/// allowed connector: only those run queries in their own language.
fn native_query(_: &mut Interp, _: &[Value]) -> Res<Value> {
    expr_err(
        "Value.NativeQuery: the target is not a database of an allowed connector that runs native queries \
         (SQL Server, PostgreSQL, MySQL, Snowflake, Databricks)",
    )
}
