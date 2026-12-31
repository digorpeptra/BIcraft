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
//!   (`docs/dev/storage-engine.md`, "Conditions of a `FILTER`").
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
use super::storage::{pure_function, word_argument};
use super::text::MAX_TEXT;
use super::{
    Bind, ColId, Engine, Env, RowB, Scope, Tab, TabId, V, arg, dax_error, internal, keyword, need, num,
    order_vals, push_row, text_of, unsupported,
};

/// Most nested operators looked into for `EARLIER`.
const MAX_DEPTH: usize = 64;

/// Functions whose value depends on their arguments' values alone.
pub(super) fn handles_order(up: &str) -> bool {
    matches!(up, "ISAFTER" | "ISONORAFTER")
}

/// The arguments of the function `up` that are values, not words ([`word_argument`]).
pub(super) fn values<'e>(up: &str, args: &'e [Option<Expr>]) -> impl Iterator<Item = &'e Expr> {
    let given = args.iter().enumerate();
    given.filter_map(|(i, a)| a.as_ref().filter(|_| !word_argument(up, i)))
}

/// Functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    handles_order(up) || matches!(up, "EARLIER" | "EARLIEST" | "PATH")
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

/// Whether `e` reads an `EARLIER` outside any inner row or filter context: under operators,
/// variables and functions of values only.
fn reads_outer(e: &Expr, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Unary { operand, .. } => reads_outer(operand, d),
        Expr::Binary { lhs, rhs, .. } => reads_outer(lhs, d) || reads_outer(rhs, d),
        Expr::Chain { operands, .. } => operands.iter().any(|x| reads_outer(x, d)),
        Expr::Var { bindings, body, .. } => {
            bindings.iter().any(|b| reads_outer(&b.value, d)) || reads_outer(body, d)
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            is_outer(&up)
                || pure_function(&up, args.len()) && args.iter().flatten().any(|a| reads_outer(a, d))
        }
        _ => false,
    }
}

fn is_outer(up: &str) -> bool {
    matches!(up, "EARLIER" | "EARLIEST")
}

/// Puts a variable in the place of each `EARLIER` that [`reads_outer`] finds in `e`; `found`: their
/// names, which no query can write, and what each one stands for.
fn replace_outer(e: &mut Expr, found: &mut Vec<(String, Expr)>, base: usize, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Unary { operand, .. } => replace_outer(operand, found, base, d),
        Expr::Binary { lhs, rhs, .. } => {
            replace_outer(lhs, found, base, d);
            replace_outer(rhs, found, base, d);
        }
        Expr::Chain { operands, .. } => {
            for x in operands {
                replace_outer(x, found, base, d);
            }
        }
        Expr::Var { bindings, body, .. } => {
            for b in bindings {
                replace_outer(&mut b.value, found, base, d);
            }
            replace_outer(body, found, base, d);
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            if is_outer(&up) {
                let name = format!("\u{0}outer {}", base.saturating_add(found.len()));
                let name = super::vartypes::own_name(&name, e);
                let var = Expr::Name {
                    name: name.clone(),
                    quoted: false,
                    span: e.span(),
                };
                found.push((name, std::mem::replace(e, var)));
            } else if pure_function(&up, args.len()) {
                for a in args.iter_mut().flatten() {
                    replace_outer(a, found, base, d);
                }
            }
        }
        _ => {}
    }
}

impl Engine<'_, '_> {
    /// A function of [`handles`].
    pub(super) fn outer_function(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        match up {
            "EARLIER" | "EARLIEST" => self.earlier(up, args, s),
            "PATH" => self.path(args, s),
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
    }

    /// The value of the column `e` in the row context `b`, when `b` holds it.
    fn held_value(&mut self, e: &Expr, b: &RowB) -> Result<Option<V>, Fail> {
        let Expr::Column { table, name, .. } = e else {
            return Ok(None);
        };
        let one = std::slice::from_ref(b);
        if table.is_none()
            && let Some(v) = self.named_value(name, one)
        {
            return Ok(Some(v));
        }
        let Ok(c) = self.resolve_col(e, table.as_deref(), name, one) else {
            return Ok(None);
        };
        let t = self.col_table(c)?;
        let holds = match b {
            RowB::Row { table, .. } => *table == t,
            RowB::Tuple { cols, .. } => cols.iter().any(|x| x.lin == Some(c)),
        };
        if holds {
            self.row_value(c, one).map(Some)
        } else {
            Ok(None)
        }
    }

    /// `EARLIER(column [, n])`: the column's value `n` passes over it out from the current one;
    /// `EARLIEST(column)`: the one pass out, when there is one only.
    fn earlier(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let e = need(args, 0, up)?;
        if !matches!(e, Expr::Column { .. }) {
            return unsupported(format!("{up}() of something other than a column"));
        }
        let n = match arg(args, 1) {
            Some(x) => num(&self.scalar(x, s)?)?.unwrap_or(0.0),
            None => 1.0,
        };
        if n < 1.0 || n.fract() != 0.0 {
            return dax_error(format!("{up}(): the number of passes is a whole number from 1"));
        }
        let mut found = Vec::new();
        for b in s.rc.iter().rev() {
            if let Some(v) = self.held_value(e, b)? {
                found.push(v);
                if up == "EARLIER" && found.len() as f64 > n {
                    break;
                }
            }
        }
        // (written for an error only: this runs once a row)
        let label = || super::expr_label(e);
        match (up, found.len()) {
            (_, 0) => dax_error(format!("{up}(): no row context holds {}", label())),
            (_, 1) if s.rc.len() > 1 => unsupported(format!(
                "{up}() where one row context only holds {}: the reference does not say whether \
                 those of other tables count",
                label()
            )),
            ("EARLIEST", k) if k > 2 => unsupported(format!(
                "EARLIEST() where {k} row contexts hold {0}: the reference does not say which one it \
                 reads; EARLIER({0}, n) does",
                label()
            )),
            ("EARLIEST", 2) => found.pop().map_or_else(internal, Ok),
            (_, k) if k as f64 > n => found.pop().map_or_else(internal, Ok),
            _ => dax_error(format!(
                "{up}(): there is no row context that far out for {}",
                label()
            )),
        }
    }

    /// `e`, evaluated for each row of `t` in the scope `s`, with each `EARLIER` it reads outside
    /// any inner row or filter context replaced by a variable that holds its value, the same for
    /// every row. `None`: it reads none, or one cannot be read (left to the evaluation of the rows,
    /// which reports it when there is one).
    pub(super) fn bind_outer(&mut self, t: &Tab, e: &Expr, s: &Scope) -> Option<(Env, Expr)> {
        if self.store.is_none() || s.rc.is_empty() || !reads_outer(e, 0) {
            return None;
        }
        let mut rc: Vec<RowB> = s.rc.to_vec();
        // (any row: a pass further out is never the row's own)
        if push_row(t, 0, &mut rc) == 0 {
            return None;
        }
        let mut found = Vec::new();
        let mut body = e.clone();
        replace_outer(&mut body, &mut found, s.env.len(), 0);
        let mut env = s.env.clone();
        for (name, call) in found {
            let v = self.scalar(&call, &Scope { rc: &rc, ..*s }).ok()?;
            // (its value alone does not say its type)
            self.define(&name, &call);
            env.push((name, Bind::C(v)));
        }
        Some((env, body))
    }

    /// `PATH(id, parent)`: the identifiers from the top down to the current row's, `|` between
    /// them.
    fn path(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let id = self.col_arg(need(args, 0, "PATH")?, s.rc, "PATH")?;
        let parent = self.col_arg(need(args, 1, "PATH")?, s.rc, "PATH")?;
        let t = self.path_table(id, parent)?;
        let own = self.row_value(id, s.rc)?;
        let mask = self.mask(s.fc, t)?;
        let visible = match &mask {
            Some(_) => Some(self.values_codes(s.fc, id, true)?),
            None => None,
        };
        self.path_to((id, parent), &own, |code| {
            visible.as_ref().is_none_or(|v| v.contains(&code))
        })
    }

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
