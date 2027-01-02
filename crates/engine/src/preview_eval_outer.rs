//! Functions of the DAX evaluator ([`super`]) that look past the current row: `EARLIER`, `EARLIEST`
//! (the value of a column in an outer row), `ISAFTER`, `ISONORAFTER` (the place of a row in a sort
//! order), `PATH` (the identifiers above a row in a parent-child table).
//!
//! Role: evaluate dax-expression row
//!
//! Sources: each function's page of the public DAX reference (learn.microsoft.com/dax,
//! `<name>-function-dax`, read 2026-12-23); what the pages leave open is refused in words
//! (`docs/formats/dax-functions.md`, "Rows around the current one").
//!
//! - `EARLIER(column, n)` counts the passes over the *mentioned column*: the row contexts that hold
//!   it, from the current one out. In the condition of a `FILTER` and in the expression of an iterator
//!   such a value is the same for every row, so it is read once and becomes a variable
//!   ([`Engine::bind_outer`]): the condition then takes the paths of any comparison with a variable
//!   (`docs/dev/column-store.md`, "Conditions on one column").
//! - `ISAFTER` and `ISONORAFTER` stand for `START AT`: two values compare as `ORDER BY` sorts them,
//!   a blank before the others. The first pair whose values differ decides.
//! - `PATH` reads the parents from the whole table, once per evaluation.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;

use super::super::Fail;
use super::storage::word_argument;
use super::text::MAX_TEXT;
use super::{
    ColId, Engine, TabId, V, arg, dax_error, internal, keyword, need, order_vals, text_of, unsupported,
};

/// Functions whose value depends on their arguments' values alone.
pub(super) fn handles_order(up: &str) -> bool {
    matches!(up, "ISAFTER" | "ISONORAFTER")
}

/// The arguments of the function `up` that are values, not words ([`word_argument`]).
pub(super) fn values<'e>(up: &str, args: &'e [Option<Expr>]) -> impl Iterator<Item = &'e Expr> {
    let given = args.iter().enumerate();
    given.filter_map(|(i, a)| a.as_ref().filter(|_| !word_argument(up, i)))
}

/// Where `a` sorts beside `b`, blanks before the others (`START AT`); an error for values that do
/// not compare.
pub(super) fn sorted(lang: TextOrder, a: &V, b: &V) -> Result<Ordering, Fail> {
    match (a.is_blank(), b.is_blank()) {
        (false, false) => order_vals(lang, a, b),
        (x, y) => Ok(y.cmp(&x)),
    }
}

/// A pair of values of `ISAFTER` or `ISONORAFTER`, and whether it sorts from the last value down.
pub(super) type Pair<'e> = (&'e Expr, &'e Expr, bool);

/// The pairs of values of `ISAFTER` or `ISONORAFTER`.
pub(super) fn pairs<'e>(up: &str, args: &'e [Option<Expr>]) -> Result<Vec<Pair<'e>>, Fail> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = need(args, i, up)?;
        let b = need(args, i.saturating_add(1), up)?;
        let descending = match arg(args, i.saturating_add(2)) {
            None => false,
            Some(o) => match keyword(o).as_deref() {
                Some("ASC") => false,
                Some("DESC") => true,
                _ => {
                    return unsupported(format!(
                        "{up}() with a sort order that is not ASC or DESC, the ones the reference gives"
                    ));
                }
            },
        };
        out.push((a, b, descending));
        i = i.saturating_add(3);
    }
    Ok(out)
}

/// The parents of a table's identifiers, by code of their column.
#[derive(Debug)]
pub(super) struct Parents {
    /// The parent its first row gives each one; `None`: no row has it.
    of: Vec<Option<Parent>>,
    /// Whether several rows have it: `Some(true)` with one parent, `Some(false)` with several.
    again: Vec<Option<bool>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Parent {
    /// The top: its parent is blank.
    Top,
    Id(u32),
    /// Its parent is not an identifier of the table.
    Unknown,
}

impl Engine<'_, '_> {
    /// The table of the identifiers and the parents of a `PATH`.
    pub(super) fn path_table(&mut self, id: ColId, parent: ColId) -> Result<TabId, Fail> {
        let t = self.col_table(id)?;
        if self.col_table(parent)? != t {
            return dax_error("PATH() takes two columns of one table");
        }
        let types = [self.col_type(id), self.col_type(parent)];
        if types[0] != types[1] || !matches!(types[0], Some(DataType::Int64 | DataType::String)) {
            return dax_error("PATH() takes two columns of whole numbers, or two of text");
        }
        Ok(t)
    }

    /// `PATH` of the identifier `own`; `seen`: whether the filters show the one of a code.
    pub(super) fn path_to(
        &mut self,
        (id, parent): (ColId, ColId),
        own: &V,
        seen: impl Fn(u32) -> bool,
    ) -> Result<V, Fail> {
        if own.is_blank() {
            return Ok(V::Blank);
        }
        let parents = self.parents(id, parent)?;
        let d = self.col(id)?;
        let Some(mut code) = self.code_of(id, own)? else {
            return internal();
        };
        let mut steps: Vec<String> = Vec::new();
        let mut bytes = 0usize;
        loop {
            let v = V::of_code(&d.values, code);
            let text = text_of(&v);
            if text.contains('|') {
                return dax_error(format!("PATH(): the identifier `{text}` contains a vertical bar"));
            }
            if !seen(code) {
                return unsupported(
                    "PATH() where a filter hides a parent: the reference does not say whether it is read",
                );
            }
            bytes = bytes.saturating_add(text.len()).saturating_add(1);
            steps.push(text);
            // (a path longer than the identifiers comes back to one of them)
            if steps.len() > d.values.len() {
                return dax_error(format!(
                    "PATH(): the parents of `{}` go round in a circle",
                    text_of(own)
                ));
            }
            if bytes > MAX_TEXT {
                return unsupported("PATH(): the path is too long a text");
            }
            match parents.again.get(code as usize).copied().flatten() {
                None => {}
                Some(false) => {
                    return dax_error(format!("PATH(): `{}` has rows of several parents", text_of(&v)));
                }
                Some(true) => {
                    return unsupported(format!(
                        "PATH() where several rows have the identifier `{}`: the reference tells two \
                         results",
                        text_of(&v)
                    ));
                }
            }
            code = match parents.of.get(code as usize).copied().flatten() {
                Some(Parent::Top) => break,
                Some(Parent::Id(p)) => p,
                Some(Parent::Unknown) | None => {
                    return dax_error(format!(
                        "PATH(): the parent of `{}` is not an identifier of the table",
                        text_of(&v)
                    ));
                }
            };
        }
        self.tick(steps.len())?;
        steps.reverse();
        Ok(V::Text(steps.join("|")))
    }

    /// The parent of each identifier, read once.
    fn parents(&mut self, id: ColId, parent: ColId) -> Result<Rc<Parents>, Fail> {
        if let Some(p) = self.paths.get(&(id, parent)) {
            return Ok(Rc::clone(p));
        }
        let n = self.rows(self.col_table(id)?)?;
        self.tick(n)?;
        let (ids, above) = (self.col(id)?, self.col(parent)?);
        let mut known: HashMap<u32, Parent> = HashMap::new();
        let mut out = Parents {
            of: vec![None; ids.values.len()],
            again: vec![None; ids.values.len()],
        };
        for row in 0..n {
            let (own, up) = (ids.codes.get(row).unwrap_or(0), above.codes.get(row).unwrap_or(0));
            let p = match known.get(&up) {
                Some(p) => *p,
                None => {
                    let v = V::of_code(&above.values, up);
                    let p = if v.is_blank() {
                        Parent::Top
                    } else {
                        self.code_of(id, &v)?.map_or(Parent::Unknown, Parent::Id)
                    };
                    known.insert(up, p);
                    p
                }
            };
            let own = own as usize;
            let (Some(of), Some(again)) = (out.of.get_mut(own), out.again.get_mut(own)) else {
                continue;
            };
            match of {
                None => *of = Some(p),
                Some(held) => *again = Some(*held == p && *again != Some(false)),
            }
        }
        let p = Rc::new(out);
        self.paths.insert((id, parent), Rc::clone(&p));
        Ok(p)
    }
}

#[cfg(test)]
#[path = "preview_eval_outer_judge.rs"]
mod judge;
#[cfg(test)]
pub(in crate::preview::general) use judge::handles;
