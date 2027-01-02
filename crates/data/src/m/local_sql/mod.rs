//! A small SQL engine for the views and `Odbc.Query` statements of local SQLite and DuckDB
//! database files: one parser and one evaluator for a subset of `SELECT`, with each dialect's
//! own rules where the two differ (integer division, comparisons and type affinity, NULL order,
//! `LIKE` case, casts, function results). SQL outside the subset is refused with an error naming
//! the construct, never run approximately (docs/formats/local-sql.md).
//!
//! Role: evaluate sql query

pub mod ast;
pub mod collate;
pub(crate) mod exec;
mod funcs;
pub mod fuzz;
mod lex;
pub(crate) mod names;
mod parse;
mod parts;
mod printf;
pub(crate) mod store;
pub(crate) mod val;

pub use lex::{MAX_SQL_BYTES, MAX_TOKENS};
pub use parse::{MAX_DEPTH, MAX_NODES, MAX_TREE_DEPTH, parse, parse_view, view_path};

/// The SQL dialect a statement is read and run in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Duckdb,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Sqlite => "SQLite",
            Dialect::Duckdb => "DuckDB",
        }
    }
}

/// Why a statement is not run: a construct outside the subset, or a statement that is not
/// valid SQL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlError(pub String);

impl std::fmt::Display for SqlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The error for a construct BIcraft's SQL subset does not run.
pub(crate) fn refused(what: impl std::fmt::Display) -> SqlError {
    SqlError(format!("BIcraft's SQL subset does not run {what}"))
}
