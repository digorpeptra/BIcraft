//! The tables a query defines (`DEFINE TABLE T = …`), for finding and renaming a model column in it:
//! `T[Year]` of `T = SUMMARIZE(Sales, Sales[Year])` takes its name from the model column, so that a new
//! name of `Sales[Year]` is also the one of `T[Year]`, of `GROUP [Year]` in the clause of `T`'s visual
//! shape and of `[Year]` in its calculations. A column with a name of its own (`"Year", …`) is not
//! touched.
//!
//! Role: find dax-query column

use bicraft_model::{Column, SemanticModel, Table};

use crate::Span;
use crate::ast::{Define, Expr, Query};
use crate::deps::ObjectRef;
use crate::query::{Inferred, push_children, table_definitions};
use crate::rename::bracket;

/// See the module's documentation.
#[derive(Debug)]
pub struct QueryTables {
    /// The model with the query's tables (in the place of its own of the same name).
    model: SemanticModel,
    tables: Vec<Defined>,
}

#[derive(Debug)]
struct Defined {
    name: String,
    /// It has the name of a model table.
    hides: bool,
    columns: Vec<Inferred>,
    /// The column names its visual shape and its calculations write in brackets, and where.
    written: Vec<(String, Span)>,
}

impl QueryTables {
    /// The tables `query` (parsed from `text`) defines beside those of `model`; `None` when it
    /// defines none.
    pub fn of(query: &Query, text: &str, model: &SemanticModel) -> Option<QueryTables> {
        let defined = table_definitions(query, text, model);
        if defined.is_empty() {
            return None;
        }
        let mut model = model.clone();
        let mut tables = Vec::with_capacity(defined.len());
        for (name, columns) in defined {
            let columns = columns.unwrap_or_default();
            let own: Vec<Column> = columns
                .iter()
                .map(|c| Column {
                    name: c.name.clone(),
                    ..Column::default()
                })
                .collect();
            let hides = match model.table_mut(&name) {
                Some(t) => {
                    t.columns = own;
                    true
                }
                None => {
                    model.tables.push(Table {
                        name: name.clone(),
                        columns: own,
                        ..Table::default()
                    });
                    false
                }
            };
            let written = written_in_brackets(query, &name);
            tables.push(Defined {
                name,
                hides,
                columns,
                written,
            });
        }
        Some(QueryTables { model, tables })
    }

    /// The model with the query's tables: what the query's expressions are resolved against.
    pub fn model(&self) -> &SemanticModel {
        &self.model
    }

    /// Whether the query's table `name` has the name of a model table, which its own expression reads.
    pub fn hides(&self, name: &str) -> bool {
        self.table(name).is_some_and(|t| t.hides)
    }

    /// Whether the query defines a table `name`.
    pub fn defines(&self, name: &str) -> bool {
        self.table(name).is_some()
    }

    fn table(&self, name: &str) -> Option<&Defined> {
        self.tables.iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// The objects of [`QueryTables::model`] that `target`, an object of the query's model, names:
    /// itself, unless a table of the query hides it, and the columns that take its name.
    pub fn named_by(&self, target: &ObjectRef) -> Vec<ObjectRef> {
        let hidden = match target {
            ObjectRef::Table { name } | ObjectRef::Column { table: name, .. } => self.defines(name),
            _ => false,
        };
        let mut out: Vec<ObjectRef> = (!hidden).then(|| target.clone()).into_iter().collect();
        for t in &self.tables {
            let taken = t.columns.iter().filter(|c| takes(c, target));
            out.extend(taken.map(|c| ObjectRef::Column {
                table: t.name.clone(),
                name: c.name.clone(),
            }));
        }
        out
    }

    /// What naming `target` `new_name` writes in the clauses of the visual shapes and in their
    /// calculations.
    pub fn shape_edits(&self, target: &ObjectRef, new_name: &str) -> Vec<(Span, String)> {
        let mut out = Vec::new();
        for t in &self.tables {
            for c in t.columns.iter().filter(|c| takes(c, target)) {
                let at = t.written.iter().filter(|(n, _)| n.eq_ignore_ascii_case(&c.name));
                out.extend(at.map(|(_, span)| (*span, bracket(new_name))));
            }
        }
        out
    }
}

/// Whether column `c` takes its name from `target`.
fn takes(c: &Inferred, target: &ObjectRef) -> bool {
    match (&c.from, target) {
        (Some((t, n)), ObjectRef::Column { table, name }) => {
            t.eq_ignore_ascii_case(table) && n.eq_ignore_ascii_case(name)
        }
        _ => false,
    }
}

/// The `[name]`s of the visual shape of query table `table` and of its calculations.
fn written_in_brackets(query: &Query, table: &str) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    let shape = query.defines.iter().find_map(|d| match d {
        Define::Table { name, shape, .. } if name.eq_ignore_ascii_case(table) => shape.as_deref(),
        _ => None,
    });
    let Some(shape) = shape else { return out };
    for axis in &shape.axes {
        let groups = axis.groups.iter().flat_map(|g| g.columns.iter().chain(&g.total));
        for c in groups.chain(axis.order_by.iter().map(|o| &o.column)) {
            out.push((c.name.clone(), c.span));
        }
    }
    let mut stack: Vec<&Expr> = Vec::new();
    for d in &query.defines {
        if let Define::Column { table: of, expr, .. } = d
            && of.eq_ignore_ascii_case(table)
        {
            stack.push(expr);
        }
    }
    while let Some(e) = stack.pop() {
        if let Expr::Column {
            table: None,
            name,
            span,
            variation: None,
            ..
        } = e
        {
            out.push((name.clone(), *span));
        }
        push_children(e, &mut stack);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The columns of the tables `text` defines that take the name of `Sales[Year]`.
    fn named_by_year(text: &str) -> Vec<String> {
        let column = |name: &str| Column {
            name: name.into(),
            ..Column::default()
        };
        let model = SemanticModel {
            tables: vec![Table {
                name: "Sales".into(),
                columns: vec![column("Year"), column("Amount")],
                ..Table::default()
            }],
            ..SemanticModel::default()
        };
        let (query, _) = crate::parse_query(text);
        let tables = QueryTables::of(&query.unwrap(), text, &model).unwrap();
        let year = ObjectRef::Column {
            table: "Sales".into(),
            name: "Year".into(),
        };
        let named = tables.named_by(&year).into_iter();
        named
            .map(|o| match o {
                ObjectRef::Column { table, name } => format!("{table}[{name}]"),
                o => format!("{o:?}"),
            })
            .collect()
    }

    /// A query's table named like a model table is made from that one: its columns take their names from
    /// the model's, and those of a table made from it do too.
    #[test]
    fn a_table_that_hides_the_models_takes_its_columns_from_it() {
        let own = "DEFINE TABLE Sales = TOPN(3, Sales)";
        assert_eq!(named_by_year(&format!("{own} EVALUATE Sales")), ["Sales[Year]"]);
        assert_eq!(
            named_by_year(&format!("{own} TABLE T = FILTER(Sales, TRUE()) EVALUATE T")),
            ["Sales[Year]", "T[Year]"]
        );
    }
}
