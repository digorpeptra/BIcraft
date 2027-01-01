//! The type of a variable where an operator needs it (G286): whether `a * b` past what a double holds
//! is a whole number depends on the types of `a` and `b`, and the value of a variable, a double for
//! a small number, does not say which of the two it is.
//!
//! Role: infer type
//!
//! Each scalar variable of an expression is given a name of its own, the one it is written with and a mark of
//! its definition ([`Engine::with_variables`]), and the engine keeps the definition under that name. A
//! reference then says its type wherever the evaluator carries it, whatever the variables in scope
//! there: `Engine::static_type` reads the type of its definition, and only when one is asked for.
//! The names the evaluator itself puts in the place of a part of an expression (an `EARLIER`, an
//! argument computed cell by cell) are kept the same way.

use bicraft_model::NameCase;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use bicraft_dax::ast::{Expr, Query};

use super::Engine;
use super::once::inside;

/// Between a variable's name and the mark of its definition (not a character DAX names can have).
const MARK: char = '\u{1}';
/// Nodes of a definition always kept for its type.
const FEW_NODES: usize = 500;
/// Most nodes of the larger definitions kept, all together (definitions one in another hold the same nodes again): past them, a
/// variable of a larger one keeps its name, and its type is not known.
const MAX_LARGE: usize = 200_000;
/// Nesting limit of the expressions read (the parser's own is lower).
const MAX_DEPTH: usize = 512;

/// The variables in scope, innermost last: the name written and its own one (`None`: kept).
type Names = Vec<(String, Option<String>)>;

/// Whether `e` defines a variable.
fn defines(e: &Expr, depth: usize) -> bool {
    matches!(e, Expr::Var { .. })
        || depth < MAX_DEPTH && inside(e).into_iter().any(|x| defines(x, depth.saturating_add(1)))
}

/// The nodes of `e`, counted up to `left`; what is left of it, `None` past it.
fn within(e: &Expr, left: usize, depth: usize) -> Option<usize> {
    let mut left = left.checked_sub(1)?;
    if depth > MAX_DEPTH {
        return None;
    }
    for x in inside(e) {
        left = within(x, left, depth.saturating_add(1))?;
    }
    Some(left)
}

/// The name the variable `name` of definition `value` is kept under.
pub(super) fn own_name(name: &str, value: &Expr) -> String {
    let mut h = DefaultHasher::new();
    format!("{value:?}").hash(&mut h);
    format!("{}{MARK}{:x}", name.to_lowercase(), h.finish())
}

impl Engine<'_, '_> {
    /// `e` with a name of its own for each of its scalar variables, whose definitions are kept.
    pub(super) fn with_variables(&mut self, mut e: Expr) -> Expr {
        if defines(&e, 0) {
            self.name_variables(&mut e, &mut Vec::new(), 0);
        }
        e
    }

    /// [`Engine::with_variables`] for the expressions of a query; `None`: it has no variable but those it
    /// defines itself, whose types are known.
    pub(super) fn query_with_variables(&mut self, q: &Query) -> Option<Query> {
        use bicraft_dax::ast::Define;
        let of = |d: &Define| match d {
            Define::Var { expr, .. } | Define::Table { expr, .. } | Define::Column { expr, .. } => {
                defines(expr, 0)
            }
            // (read from the model)
            Define::Measure { .. } | Define::Function { .. } => false,
        };
        if !q.defines.iter().any(of) && !q.statements.iter().any(|s| defines(&s.expr, 0)) {
            return None;
        }
        let mut q = q.clone();
        for d in &mut q.defines {
            match d {
                Define::Var { expr, .. } | Define::Table { expr, .. } | Define::Column { expr, .. } => {
                    self.name_variables(expr, &mut Vec::new(), 0);
                }
                Define::Measure { .. } | Define::Function { .. } => {}
            }
        }
        for s in &mut q.statements {
            self.name_variables(&mut s.expr, &mut Vec::new(), 0);
        }
        Some(q)
    }

    fn name_variables(&mut self, e: &mut Expr, names: &mut Names, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Name {
                name, quoted: false, ..
            } => {
                let known = names.iter().rev().find(|(n, _)| n.same_name(name));
                if let Some((_, Some(own))) = known {
                    name.clone_from(own);
                }
            }
            Expr::Var { bindings, body, .. } => {
                let outer = names.len();
                for b in bindings {
                    self.name_variables(&mut b.value, names, d);
                    let own = self.keep_definition(&b.name, &b.value);
                    names.push((b.name.clone(), own.clone()));
                    if let Some(own) = own {
                        b.name = own;
                    }
                }
                self.name_variables(body, names, d);
                names.truncate(outer);
            }
            Expr::Unary { operand, .. } => self.name_variables(operand, names, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.name_variables(lhs, names, d);
                self.name_variables(rhs, names, d);
            }
            Expr::Call { args, .. } => {
                for a in args.iter_mut().flatten() {
                    self.name_variables(a, names, d);
                }
            }
            Expr::Chain { operands: es, .. }
            | Expr::TableCtor { rows: es, .. }
            | Expr::Tuple { items: es, .. } => {
                for x in es {
                    self.name_variables(x, names, d);
                }
            }
            Expr::Name { .. }
            | Expr::Column { .. }
            | Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. } => {}
        }
    }

    /// Keeps the definition `value` of the variable `name`, and gives the name it is kept under: the same
    /// for the same definition, so that what is cached by an expression's text stays so.
    pub(super) fn keep_definition(&mut self, name: &str, value: &Expr) -> Option<String> {
        if self.is_table_expr(value, &super::Env::new()) {
            return None;
        }
        if within(value, FEW_NODES, 0).is_none() {
            let room = MAX_LARGE.saturating_sub(self.large_kept);
            let left = within(value, room, 0)?;
            self.large_kept = MAX_LARGE.saturating_sub(left);
        }
        let own = own_name(name, value);
        self.define(&own, value);
        Some(own)
    }

    /// Keeps the definition `value` under `own` ([`own_name`]).
    pub(super) fn define(&mut self, own: &str, value: &Expr) {
        if !self.definitions.contains_key(own) {
            self.definitions.insert(own.to_string(), Rc::new(value.clone()));
        }
    }
}
