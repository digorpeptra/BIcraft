//! Host and function helpers of G108's fifth lot (2026-12-02): `Diagnostics.ActivityId`,
//! `Diagnostics.CorrelationId`, `Function.ScalarVector`, `Function.IsDataSource`,
//! `Function.InvokeWithErrorContext`, `Action.WithErrorContext`, `Table.WithErrorContext`,
//! `Table.ReplaceRelationshipIdentity`, `Value.Versions`, `Module.Versions` and the two ordinal
//! comparers as catalogue functions. The public Power Query M reference describes the first four;
//! it marks the error-context, relationship-identity and version functions for internal use and
//! describes no result, so BIcraft gives what a host that keeps no error context, relationship
//! identity or versions gives (our reading; `docs/formats/data-sources.md`, "Added in G108").
//! `Excel.CurrentWorkbook` (sixth lot, 2026-12-11) reads the workbook a query runs in, which
//! only Excel hosts: it is refused with that reason. `Tables.GetRelationships` (seventh lot,
//! 2026-12-11) gives the relationships BIcraft's tables carry, none, and the foreign keys among
//! a connector's tables where the connector reads them (2026-12-12: SQL Server, PostgreSQL,
//! MySQL), refusing the others' tables; `Table.FilterWithDataTable`, which the
//! reference marks for internal use without describing it, is refused with that reason.
//! `SqlExpression.SchemaFrom` and `SqlExpression.ToExpression` (2026-12-12), which the reference
//! marks for internal use (the second converts SQL to M code without saying which SQL or which
//! M), are refused with that reason once their arguments are checked.

use std::rc::Rc;

use super::{Builtin, arg, b, func, native, opt_text, tbl};
use crate::m::eval::Interp;
use crate::m::remote;
use crate::m::value::{Column, Func, Kind, MType, Native, Record, Res, Value, expr_err, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Diagnostics.ActivityId", 0, 0, activity_id),
    b("Diagnostics.CorrelationId", 0, 0, correlation_id),
    b("Function.ScalarVector", 2, 2, scalar_vector),
    b("Function.IsDataSource", 1, 1, is_data_source),
    b("Function.InvokeWithErrorContext", 2, 2, invoke_with_context),
    b("Action.WithErrorContext", 2, 2, first),
    b("Table.WithErrorContext", 2, 2, first_table),
    b("Table.ReplaceRelationshipIdentity", 2, 2, first_table),
    b("Value.Versions", 1, 1, versions),
    b("Module.Versions", 0, 0, module_versions),
    b("Comparer.Ordinal", 2, 2, ordinal),
    b("Comparer.OrdinalIgnoreCase", 2, 2, ordinal_ignore_case),
    b("Excel.CurrentWorkbook", 0, 0, current_workbook),
    b("Tables.GetRelationships", 1, 2, get_relationships),
    b("Table.FilterWithDataTable", 2, 2, filter_with_data_table),
    b("SqlExpression.SchemaFrom", 1, 1, sql_schema_from),
    b("SqlExpression.ToExpression", 2, 2, sql_to_expression),
];

/// `Tables.GetRelationships(tables, dataColumn)`: the relationships among the tables in the
/// column `dataColumn` (`Data` when null) of a navigation-like table, as a table of columns
/// `FromTable`, `FromColumns`, `ToTable`, `ToColumns` (BIcraft's own shape: the reference gives
/// none), a row per foreign key, its columns in key order. A table built in M carries no
/// relationship; a connector's tables as navigated carry their source's foreign keys among
/// them, read from its catalog where the connector reads them (SQL Server, PostgreSQL, MySQL),
/// and are refused otherwise rather than answered as unrelated. A table is named by the row's
/// `Name` cell, else by its last navigation name. A cell that is not a table (or null) is an
/// error.
fn get_relationships(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    let column = opt_text(arg(a, 1))?.unwrap_or("Data");
    let Some(i) = t.index(column) else {
        return expr_err(format!("The column '{column}' of the table wasn't found."));
    };
    let name_at = t.index("Name");
    interp.tick(t.rows.len() as u64)?;
    let mut remote = Vec::new();
    let mut names = Vec::new();
    for row in &t.rows {
        match row.get(i).cloned().unwrap_or(Value::Null).check()? {
            Value::Null | Value::Table(_) | Value::Lazy(_) => {}
            Value::Remote(r) => {
                let name = match name_at.and_then(|n| row.get(n)) {
                    Some(Value::Text(n)) => n.to_string(),
                    _ => remote::table_name(&r).to_string(),
                };
                names.push(name);
                remote.push(r);
            }
            other => return super::conv_err(&other, "Table"),
        }
    }
    let keys = if remote.is_empty() {
        Vec::new()
    } else {
        remote::foreign_keys(interp, &remote)?
    };
    let name = |i: usize| Value::text(names.get(i).map_or("", String::as_str));
    let list = |c: Vec<String>| Value::list(c.into_iter().map(Value::text).collect());
    let rows = keys
        .into_iter()
        .map(|(from, columns, to, to_columns)| vec![name(from), list(columns), name(to), list(to_columns)])
        .collect();
    let col = |name: &str, kind: Kind| Column {
        name: name.into(),
        ty: MType::prim(kind),
    };
    super::table::make(
        interp,
        vec![
            col("FromTable", Kind::Text),
            col("FromColumns", Kind::List),
            col("ToTable", Kind::Text),
            col("ToColumns", Kind::List),
        ],
        rows,
    )
}

/// `Table.FilterWithDataTable(table, dataTableIdentifier)`: the reference marks it for internal
/// use and describes no behaviour, so BIcraft refuses it instead of guessing one.
fn filter_with_data_table(_: &mut Interp, _: &[Value]) -> Res<Value> {
    unsupported(
        "`Table.FilterWithDataTable` is internal to Power Query and its reference describes no \
         behaviour; BIcraft does not run it (filter with Table.SelectRows or a join)",
    )
}

/// `SqlExpression.SchemaFrom(schema)`: internal to Power Query; its reference describes no
/// behaviour.
fn sql_schema_from(_: &mut Interp, _: &[Value]) -> Res<Value> {
    unsupported(
        "`SqlExpression.SchemaFrom` is internal to Power Query and its reference describes no \
         behaviour; BIcraft does not run it",
    )
}

/// `SqlExpression.ToExpression(sql, environment)`: M code for a SQL query, the identifiers it may
/// use defined by `environment`. The reference marks it internal and names neither the SQL
/// dialect read nor the M written, so it is refused (its arguments are checked against the
/// catalogue first, as every call's).
fn sql_to_expression(_: &mut Interp, _: &[Value]) -> Res<Value> {
    unsupported(
        "`SqlExpression.ToExpression` is internal to Power Query and its reference names neither \
         the SQL it reads nor the M code it writes; BIcraft does not convert SQL to M (run the \
         query on its source with Value.NativeQuery)",
    )
}

/// `Excel.CurrentWorkbook()`: the tables of the Excel workbook the query runs in. A query BIcraft
/// runs is in no workbook, so it is refused (Power Query in Excel runs it).
fn current_workbook(_: &mut Interp, _: &[Value]) -> Res<Value> {
    unsupported(
        "`Excel.CurrentWorkbook` reads the tables of the Excel workbook a query runs in; \
         BIcraft runs queries outside Excel (read a workbook file with Excel.Workbook)",
    )
}

/// An opaque identifier of the running evaluation, written like a GUID: the same for every call
/// in one evaluation (drawn from the caller's clock and a salt per function), null when the
/// caller gave no clock.
fn evaluation_id(interp: &Interp, salt: u64) -> Value {
    let Some(clock) = interp.clock_utc_ms() else {
        return Value::Null;
    };
    let mix = |mut z: u64| {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let hi = mix((clock as u64) ^ salt);
    let lo = mix(hi ^ salt.rotate_left(17));
    let hex = format!("{hi:016x}{lo:016x}");
    let part = |r: std::ops::Range<usize>| hex.get(r).unwrap_or_default().to_string();
    Value::text(format!(
        "{}-{}-{}-{}-{}",
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32)
    ))
}

/// `Diagnostics.ActivityId()`: an identifier of the running evaluation.
fn activity_id(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(evaluation_id(interp, 0x6163_7469_7669_7479))
}

/// `Diagnostics.CorrelationId()`: an identifier relating the evaluation's requests; BIcraft makes
/// no outgoing request of its own, so it is another identifier of the evaluation.
fn correlation_id(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(evaluation_id(interp, 0x636f_7272_656c_6174))
}

/// `Function.ScalarVector(scalarFunctionType, vectorFunction)`: a function of the scalar type
/// whose call passes `vectorFunction` a one-row table of its arguments (a column per parameter,
/// by name and position) and returns the one item of the list it gives. BIcraft never batches
/// calls (each row of a `Table.AddColumn` is one call), which gives the same results when the
/// vector function gives each row its own result, as the reference requires.
fn scalar_vector(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = super::types::kind_arg(arg(a, 0), Kind::Function, "function type")?;
    let f = func(arg(a, 1))?.clone();
    Ok(native(Native::ScalarVector(Rc::new(t), f)))
}

/// Calls a `Function.ScalarVector` function.
pub(crate) fn call_scalar_vector(
    interp: &mut Interp,
    t: &MType,
    f: &Value,
    mut args: Vec<Value>,
) -> Res<Value> {
    let params = t.ext().sig.map(|s| s.params.clone()).unwrap_or_default();
    let required = params.iter().filter(|p| !p.2).count();
    if args.len() < required || args.len() > params.len() {
        return expr_err(format!(
            "{} arguments were passed to a function which expects {}.",
            args.len(),
            crate::m::eval::arity_text(required, params.len())
        ));
    }
    args.resize(params.len(), Value::Null);
    let columns = params
        .iter()
        .map(|(name, ty, _)| Column {
            name: name.clone(),
            ty: ty.clone(),
        })
        .collect();
    let input = super::table::make(interp, columns, vec![args])?;
    match interp.call(f, vec![input])? {
        Value::List(l) if l.len() == 1 => l.first().cloned().unwrap_or(Value::Null).check(),
        Value::List(l) => expr_err(format!(
            "The vector function gave {} results for 1 row; it must give one result per row.",
            l.len()
        )),
        other => super::conv_err(&other, "List"),
    }
}

/// `Function.IsDataSource(function)`: whether the function reads a source: a file or folder
/// function, an allowed connector, or a function of a connector namespace BIcraft never opens.
fn is_data_source(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let Value::Function(f) = func(arg(a, 0))? else {
        return Ok(Value::Logical(false));
    };
    Ok(Value::Logical(match &**f {
        Func::Connector(_) => true,
        Func::Library(name) => super::files::external(name).is_some(),
        Func::Builtin(b) => {
            matches!(b.name, "File.Contents" | "Folder.Contents" | "Folder.Files")
                || super::files::external(b.name).is_some()
        }
        Func::Closure { .. } | Func::Native(_) => false,
    }))
}

/// `Function.InvokeWithErrorContext(function, context)`: the function called without
/// arguments; BIcraft keeps no error context, so an error it raises comes through as it is.
fn invoke_with_context(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = func(arg(a, 0))?.clone();
    interp.call(&f, Vec::new())
}

/// `Action.WithErrorContext(action, context)`: the action as it is (no error context kept).
fn first(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).clone())
}

/// `Table.WithErrorContext(table, context)`, `Table.ReplaceRelationshipIdentity(table,
/// identity)`: the table as it is (BIcraft keeps neither error contexts nor relationship
/// identities).
fn first_table(_: &mut Interp, a: &[Value]) -> Res<Value> {
    tbl(arg(a, 0))?;
    Ok(arg(a, 0).clone())
}

/// `Value.Versions(value)`: a table of the value's versions; BIcraft's values have none, so an
/// empty table (as `Value.VersionIdentity` gives null).
fn versions(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    super::table::make(interp, Vec::new(), Vec::new())
}

/// `Module.Versions()`: a record of the loaded modules' versions; BIcraft loads no extension
/// module, so an empty record.
fn module_versions(_: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(Value::Record(Rc::new(Record::new(Vec::new()))))
}

/// `Comparer.Ordinal(x, y)` and `Comparer.OrdinalIgnoreCase(x, y)` as catalogue functions: the
/// evaluator resolves the names to the comparer values first, so these builtins only describe
/// them (their counts and parameter types) and give the same results.
fn ordinal(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    compare(interp, a, false)
}

fn ordinal_ignore_case(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    compare(interp, a, true)
}

fn compare(interp: &mut Interp, a: &[Value], ignore_case: bool) -> Res<Value> {
    super::call_native(
        interp,
        &Native::Comparer {
            ignore_case,
            culture: None,
        },
        a.to_vec(),
    )
}
