//! `OleDb.DataSource` and `OleDb.Query`: an OLE DB connection string whose provider BIcraft
//! stands in for runs through its own connector (`oledb_providers`, docs/formats/oledb.md): the
//! SQL Server providers as `Sql.Database`, the Access providers as
//! `Access.Database(File.Contents(path))`, `MSOLAP` as `AnalysisServices.Database`, and the
//! provider for ODBC as `Odbc.DataSource` over the attributes it hands on. Any other provider
//! reads a database BIcraft never opens: it raises the external-source error, naming it.
//!
//! Role: load connector

use std::rc::Rc;

use super::access::access_database;
use super::files::file_contents;
use super::odbc::{mapped_query, mapped_source, record_pairs, run_query, run_source};
use super::{Builtin, arg, b, conv_err};
use crate::m::oledb_providers::{self, Reach};
use crate::m::value::{Record, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("OleDb.DataSource", 1, 2, oledb_data_source),
    b("OleDb.Query", 2, 3, oledb_query),
];

/// What the connection (a string, or a record of text or number properties) reaches, or the
/// error: a malformed string, a provider BIcraft stands in for that cannot run it, or another
/// provider (an external source).
fn reach(function: &str, connection: &Value) -> Res<Reach> {
    let pairs = match connection {
        Value::Text(t) => match oledb_providers::parse(t) {
            Ok(p) => p,
            Err(e) => return err("DataSource.Error", format!("{e}.")),
        },
        Value::Record(r) => record_pairs(r)?,
        other => return conv_err(other, "Text"),
    };
    match oledb_providers::reach(&pairs) {
        Ok(Reach::External(why)) => fatal(crate::Error::ExternalSource(format!(
            "`{function}`: {why} (the query is kept as written)"
        ))),
        Ok(r) => Ok(r),
        Err(why) => unsupported(format!("`{function}`: {why}")),
    }
}

/// The options record's fields, or none.
fn fields(v: &Value) -> Res<Vec<(Rc<str>, Value)>> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::Record(r) => r
            .names
            .iter()
            .zip(&r.values)
            .map(|(n, v)| Ok((Rc::clone(n), v.clone().check()?)))
            .collect(),
        other => conv_err(other, "Record"),
    }
}

/// `OleDb.DataSource`'s `Query` option split from the others (Learn lists it with the
/// navigation options): with it, the call runs the statement as `OleDb.Query` would.
fn split_query(v: &Value) -> Res<(Option<Value>, Value)> {
    let all = fields(v)?;
    if !all.iter().any(|(n, _)| &**n == "Query") {
        return Ok((None, v.clone()));
    }
    let mut query = None;
    let mut rest = Vec::new();
    for (n, v) in all {
        if &*n == "Query" {
            query = Some(v).filter(|v| !matches!(v, Value::Null));
        } else {
            rest.push((n, v));
        }
    }
    let rest = if rest.is_empty() {
        Value::Null
    } else {
        Value::Record(Rc::new(Record::new(rest)))
    };
    Ok((query, rest))
}

/// `OleDb.DataSource(connectionString, options)`: the mapped connector's navigation table (for
/// SQL Server, its schemas then their tables, `HierarchicalNavigation` being true by default).
fn oledb_data_source(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    const F: &str = "OleDb.DataSource";
    let reach = reach(F, arg(a, 0))?;
    let (query, options) = split_query(arg(a, 1))?;
    if let Some(q) = query {
        return statement(interp, F, reach, &q, &options);
    }
    match reach {
        Reach::SqlServer(t) => mapped_source(interp, F, &t, &options),
        Reach::Odbc(pairs) => run_source(interp, F, pairs, &options),
        Reach::Access(path) => {
            for (n, _) in fields(&options)? {
                if !matches!(
                    &*n,
                    "CreateNavigationProperties"
                        | "HierarchicalNavigation"
                        | "ConnectionTimeout"
                        | "CommandTimeout"
                        | "SqlCompatibleWindowsAuth"
                ) {
                    return unsupported(format!("`{F}` option `{n}` over an Access database"));
                }
            }
            let file = file_contents(interp, &[Value::text(path)])?;
            access_database(interp, &[file])
        }
        Reach::AnalysisServices { server, catalog } => {
            analysis_services(interp, F, &server, catalog.as_deref(), None, &options)
        }
        Reach::External(why) => unsupported(format!("`{F}`: {why}")),
    }
}

/// `OleDb.Query(connectionString, query, options)`: the statement through the mapped connector,
/// sent as written, where it runs native statements.
fn oledb_query(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    const F: &str = "OleDb.Query";
    let reach = reach(F, arg(a, 0))?;
    statement(interp, F, reach, arg(a, 1), arg(a, 2))
}

fn statement(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    reach: Reach,
    query: &Value,
    options: &Value,
) -> Res<Value> {
    match reach {
        Reach::Odbc(pairs) => run_query(interp, function, pairs, query, options),
        reach => {
            let query = match query {
                Value::Text(q) => q.to_string(),
                other => return conv_err(other, "Text"),
            };
            match reach {
                Reach::SqlServer(t) => mapped_query(interp, function, &t, &query, options),
                Reach::AnalysisServices { server, catalog } => match catalog {
                    Some(c) => analysis_services(interp, function, &server, Some(&c), Some(&query), options),
                    None => unsupported(format!(
                        "`{function}`: the Analysis Services OLE DB connection string names no \
                         database (Initial Catalog=…) to run the statement in"
                    )),
                },
                Reach::Access(_) => unsupported(format!(
                    "`{function}`: BIcraft's Access reader runs no SQL statement; load the table \
                     with OleDb.DataSource and shape it in Power Query"
                )),
                Reach::Odbc(_) | Reach::External(_) => {
                    unsupported(format!("`{function}`: no statement runs over this connection"))
                }
            }
        }
    }
}

/// `AnalysisServices.Databases(server)`, or `AnalysisServices.Database(server, catalog)` (with
/// the statement as its `Query` option), with the timeouts of the options; without the
/// connector allowed, the endpoint is an external source, as the function's own call would be.
fn analysis_services(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    server: &str,
    catalog: Option<&str>,
    query: Option<&str>,
    options: &Value,
) -> Res<Value> {
    let target = if catalog.is_some() {
        "AnalysisServices.Database"
    } else {
        "AnalysisServices.Databases"
    };
    if interp.connector(target).is_none() {
        return fatal(crate::Error::ExternalSource(format!(
            "`{function}` reaches its database through BIcraft's analysisservices connector, which \
             this evaluation does not allow (allow_connectors: [\"analysisservices\"]); the query is \
             kept as written"
        )));
    }
    let navigation = function.ends_with(".DataSource");
    let mut passed = Vec::new();
    for (n, v) in fields(options)? {
        match &*n {
            "ConnectionTimeout" | "CommandTimeout" => passed.push((n, v)),
            "SqlCompatibleWindowsAuth" => {}
            "CreateNavigationProperties" | "HierarchicalNavigation" if navigation => {}
            n => {
                return unsupported(format!(
                    "`{function}` option `{n}` over BIcraft's analysisservices connector"
                ));
            }
        }
    }
    if let Some(q) = query {
        passed.push((Rc::from("Query"), Value::text(q)));
    }
    let mut args = vec![Value::text(server)];
    if let Some(c) = catalog {
        args.push(Value::text(c));
    }
    if !passed.is_empty() {
        args.push(Value::Record(Rc::new(Record::new(passed))));
    }
    crate::m::remote::open(interp, target, &args)
}
