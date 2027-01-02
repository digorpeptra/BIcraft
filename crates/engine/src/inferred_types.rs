//! The types of the columns of calculated tables whose type is inferred (`isDataTypeInferred`): when an edit gives
//! a column another type, those made from it take the one their expression now has, in the same undo step. The
//! engine infers them again at each calculation (gap G479).
//!
//! Role: infer column
//!
//! What a column is made from is its `sourceColumn` where that names a column of another table (`Sales[Id]`),
//! else the expression given with its name in the table's DAX (`SELECTCOLUMNS(Sales, "x", Sales[Id])`). A
//! column that neither says stays as it is, and so does one whose type is not the one its source had.

use std::collections::HashMap;

use bicraft_dax::ast::Expr;
use bicraft_model::{Column, DataType, NameCase, SemanticModel, Table};

use crate::Session;

/// Most tables computed from one another that a type goes through.
const MAX_DEPTH: usize = 32;
/// Deepest call looked into for the expression of a column.
const MAX_NESTING: usize = 64;

/// The type of each column, by lower-cased table and column.
pub(crate) type Types = HashMap<(String, String), DataType>;

/// Whether `c` is a column of a calculated table whose type is inferred.
fn is_inferred(c: &Column) -> bool {
    let of = |key: &str| c.extra.get(key);
    of("isDataTypeInferred").and_then(serde_json::Value::as_bool) == Some(true)
        && of("type").and_then(serde_json::Value::as_str) == Some("calculatedTableColumn")
        && c.expression.is_none()
}

fn types(m: &SemanticModel) -> Types {
    let columns = m
        .tables
        .iter()
        .flat_map(|t| t.columns.iter().map(move |c| (t, c)));
    columns
        .map(|(t, c)| ((t.name.to_lowercase(), c.name.to_lowercase()), c.data_type))
        .collect()
}

/// The expression given with the name `column` in `e`, and the table it is computed over when that is a name.
fn named<'e>(e: &'e Expr, column: &str, depth: usize) -> Option<(&'e Expr, Option<&'e str>)> {
    let Expr::Call { name, args, .. } = e else {
        let Expr::Var { body, .. } = e else { return None };
        return named(body, column, depth.checked_sub(1)?);
    };
    let gives = [
        "SELECTCOLUMNS",
        "ADDCOLUMNS",
        "SUMMARIZE",
        "SUMMARIZECOLUMNS",
        "ROW",
    ];
    if gives.iter().any(|f| name.eq_ignore_ascii_case(f)) {
        let over = match args.first() {
            Some(Some(Expr::Name { name, .. })) => Some(name.as_str()),
            _ => None,
        };
        let pairs = args.iter().zip(args.iter().skip(1));
        for (name, value) in pairs {
            if let (Some(Expr::Str { value: name, .. }), Some(value)) = (name, value)
                && name.same_name(column)
            {
                return Some((value, over));
            }
        }
    }
    // (a filter, a union or an order of rows keeps the columns of the table it is given)
    let keeps = [
        "ADDCOLUMNS",
        "FILTER",
        "DISTINCT",
        "TOPN",
        "CALCULATETABLE",
        "UNION",
    ];
    let first = usize::from(name.eq_ignore_ascii_case("TOPN"));
    match args.get(first) {
        Some(Some(of)) if keeps.iter().any(|f| name.eq_ignore_ascii_case(f)) => {
            named(of, column, depth.checked_sub(1)?)
        }
        _ => None,
    }
}

/// The type `m` gives to what the inferred column `c` of `t` is made from.
fn source_type(m: &SemanticModel, t: &Table, c: &Column) -> Option<DataType> {
    let source = c.source_column.as_deref().unwrap_or_default();
    if let Ok((table, column)) = crate::edit::parse_column_ref(source)
        && let Some(of) = m.tables.iter().find(|t| t.name.same_name(&table))
        && let Some(x) = of.columns.iter().find(|x| x.name.same_name(&column))
    {
        return Some(x.data_type);
    }
    let dax = bicraft_dax::deps::calculated_table_expression(t)?;
    let (tree, _) = bicraft_dax::parse_expression(dax);
    let tree = tree?;
    let given = source.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
    let given = given.map_or_else(|| c.name.clone(), |s| s.replace("]]", "]"));
    let (value, over) = named(&tree, &given, MAX_NESTING)?;
    let span = value.span();
    crate::edit::scalar_type(m, over, dax.get(span.start..span.end)?)
}

/// What [`after`] compares with. `None`: nothing to follow.
pub(crate) fn before(s: &Session, id: &str) -> Option<Types> {
    let aside = ["file.", "project.", "edit.", "recovery."];
    if !crate::is_mutating(id) || aside.iter().any(|p| id.starts_with(p)) {
        return None;
    }
    let m = s.model.as_ref()?;
    let any = m.tables.iter().flat_map(|t| &t.columns).any(is_inferred);
    any.then(|| types(m))
}

/// Gives the inferred columns whose source had another type in `was` the type it has now.
pub(crate) fn after(s: &mut Session, was: Option<Types>) {
    let (Some(was), Some(m)) = (was, &mut s.model) else {
        return;
    };
    let other = |t: &Table, c: &Column| {
        let was = was.get(&(t.name.to_lowercase(), c.name.to_lowercase()));
        was.copied().filter(|ty| *ty != c.data_type)
    };
    let mut columns = m
        .tables
        .iter()
        .flat_map(|t| t.columns.iter().map(move |c| (t, c)));
    if !columns.any(|(t, c)| other(t, c).is_some()) {
        return;
    }
    // the model with the types it had
    let mut then = m.clone();
    for (t, table) in then.tables.iter_mut().zip(&m.tables) {
        for (c, now) in t.columns.iter_mut().zip(&table.columns) {
            if let Some(ty) = other(table, now) {
                c.data_type = ty;
            }
        }
    }
    for _ in 0..MAX_DEPTH {
        let mut new = Vec::new();
        for (i, (t, old)) in m.tables.iter().zip(&then.tables).enumerate() {
            for (j, (c, o)) in t.columns.iter().zip(&old.columns).enumerate() {
                if !is_inferred(c) || c.data_type != o.data_type {
                    continue;
                }
                if let (Some(a), Some(b)) = (source_type(&then, old, o), source_type(m, t, c))
                    && a == c.data_type
                    && b != a
                {
                    new.push((i, j, b));
                }
            }
        }
        if new.is_empty() {
            break;
        }
        for (i, j, now) in new {
            if let Some(c) = m.tables.get_mut(i).and_then(|t| t.columns.get_mut(j)) {
                c.data_type = now;
                s.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(dax: &str, column: &str) -> Option<(String, Option<String>)> {
        let (tree, _) = bicraft_dax::parse_expression(dax);
        let tree = tree.unwrap();
        let (value, over) = named(&tree, column, MAX_NESTING)?;
        let span = value.span();
        Some((dax[span.start..span.end].to_string(), over.map(str::to_string)))
    }

    #[test]
    fn the_expression_of_a_column_is_the_one_given_with_its_name() {
        let of = |e: &str, t: Option<&str>| Some((e.to_string(), t.map(str::to_string)));
        let dax = "SELECTCOLUMNS(T, \"a\", T[x], \"b\", T[x] & \"a\")";
        assert_eq!(given(dax, "A"), of("T[x]", Some("T")));
        assert_eq!(given(dax, "b"), of("T[x] & \"a\"", Some("T")));
        assert_eq!(given(dax, "c"), None);
        let dax =
            "VAR v = 1 RETURN FILTER(ADDCOLUMNS(SELECTCOLUMNS(T, \"a\", T[x]), \"n\", [a] + v), [n] > 1)";
        assert_eq!(given(dax, "a"), of("T[x]", Some("T")));
        assert_eq!(given(dax, "n"), of("[a] + v", None));
        // another table's names are not the ones of the result
        assert_eq!(given("VALUES(T[x])", "x"), None);
    }
}
