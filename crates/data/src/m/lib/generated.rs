//! The generated columns of a database file, computed by BIcraft's SQL subset when a table is read: the `VIRTUAL` ones of
//! SQLite (<https://www.sqlite.org/gencol.html>) and all of DuckDB's, which their files do not hold.
//!
//! Role: evaluate column sql

use crate::m::eval::Interp;
use crate::m::local_sql::ast::{Query, TableRef};
use crate::m::local_sql::collate::names_column;
use crate::m::local_sql::exec::{Catalog, Found, Rel, TableKey, run_query as run_sql};
use crate::m::local_sql::store::Column;
use crate::m::local_sql::val::Val;
use crate::m::local_sql::{Dialect, parse};
use crate::m::value::{Flow, Res, Value, err};

/// A generated column.
pub(super) struct Generated<'a> {
    /// Its place among the table's.
    pub at: usize,
    pub name: &'a str,
    /// Its expression, or why there is none to run.
    pub sql: Result<String, String>,
}

/// A table's rows under the name a generated column's statement reads them by.
struct Computed(Rel, Dialect);

impl Catalog for Computed {
    fn dialect(&self) -> Dialect {
        self.1
    }

    fn find(&self, t: &TableRef, _scope: Option<&str>) -> Res<Found> {
        Ok(Found::Table(TableKey {
            schema: "main".into(),
            name: t.name.clone(),
        }))
    }

    fn read(&self, _: &mut crate::m::eval::Interp, _: &TableKey) -> Res<Rel> {
        Ok(self.0.clone())
    }
}

/// Fills the columns `left` of `rel`'s rows: each after those its expression reads. A cell whose value is outside the subset is an
/// error naming why, and so is the whole column when its expression is. `stored`: the value as the column of that
/// place holds it.
pub(super) fn compute(
    interp: &mut Interp,
    dialect: Dialect,
    mut left: Vec<Generated<'_>>,
    mut rel: Rel,
    stored: &dyn Fn(usize, Val) -> Result<Val, String>,
) -> Res<Rel> {
    while !left.is_empty() {
        let before = left.len();
        let names: Vec<(usize, &str)> = left.iter().map(|g| (g.at, g.name)).collect();
        let mut waiting = Vec::new();
        for g in left {
            let q = match &g.sql {
                Ok(sql) => parse(&format!("SELECT ({sql}) AS v FROM t"), dialect).map_err(|e| e.to_string()),
                Err(why) => Err(why.clone()),
            };
            let reads_one_left = |q: &Query| {
                names
                    .iter()
                    .any(|(at, name)| *at != g.at && names_column(q, name))
            };
            let values: Column = match q {
                Ok(q) if reads_one_left(&q) => {
                    waiting.push(g);
                    continue;
                }
                Ok(q) => computed_cells(interp, g.name, &q, &rel, dialect)?,
                Err(why) => all_of(&not_computed(g.name, &why), rel.rows.len()),
            };
            if let Some(c) = rel.rows.column_mut(g.at) {
                *c = values.map(|v| stored(g.at, v).unwrap_or_else(|why| not_computed(g.name, &why)));
            }
        }
        // columns that read each other: the program that wrote the file refuses them
        if waiting.len() == before {
            for g in waiting {
                let rows = rel.rows.len();
                if let Some(c) = rel.rows.column_mut(g.at) {
                    *c = all_of(&not_computed(g.name, "it reads itself"), rows);
                }
            }
            break;
        }
        left = waiting;
    }
    Ok(rel)
}

/// A column of `rows` times the same value.
fn all_of(v: &Val, rows: usize) -> Column {
    let mut out = Column::default();
    (0..rows).for_each(|_| out.push(v));
    out
}

/// The value of the statement `q` for each row of `rel`. Rows it fails on are halved until the one
/// that fails is alone: it reads its own row only, so the others keep their values.
fn computed_cells(interp: &mut Interp, column: &str, q: &Query, rel: &Rel, dialect: Dialect) -> Res<Column> {
    let mut cells = Column::default();
    // the parts still to compute, the first one last
    let mut parts: Vec<_> = std::iter::once(0..rel.rows.len()).collect();
    while let Some(part) = parts.pop() {
        interp.tick(1)?;
        let rows = Computed(
            Rel {
                cols: rel.cols.clone(),
                rows: rel.rows.part(part.clone()),
            },
            dialect,
        );
        let why = match run_sql(interp, &rows, q) {
            Ok(out) => {
                (0..out.rows.len()).for_each(|row| cells.push(&out.rows.get(row, 0)));
                continue;
            }
            Err(Flow::Fatal(crate::Error::UnsupportedSource(m))) => {
                crate::Error::UnsupportedSource(m).to_string()
            }
            Err(Flow::Fatal(e)) => return Err(Flow::Fatal(e)),
            Err(Flow::Err(e)) => e.message.to_string(),
        };
        match part.len() / 2 {
            0 => part.for_each(|_| cells.push(&not_computed(column, &why))),
            half => {
                let middle = part.start + half;
                parts.extend([middle..part.end, part.start..middle]);
            }
        }
    }
    Ok(cells)
}

/// The cell of a generated column BIcraft does not compute: an error saying why.
pub(super) fn not_computed(column: &str, why: &str) -> Val {
    let message = format!("BIcraft does not compute the generated column `{column}`: {why}.");
    match err::<Value>("DataSource.Error", message) {
        Err(Flow::Err(e)) => Val::Other(Value::Error(e), "unreadable"),
        _ => Val::Null,
    }
}
