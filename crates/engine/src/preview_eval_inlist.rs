//! `x IN list` in the condition of a `FILTER` over a model table, written as comparisons
//! (`docs/dev/column-store.md`, "Conditions on one column"; G643).
//! Role: convert dax-expression row
//!
//! `FILTER(Entry, VALUE(LEFT(Entry[Debit] & "", 1)) IN D)`, `D` a variable that holds a table, or
//! `FILTER(Sales, Sales[Status] IN {"a", "b"})`: the paths that evaluate a condition once for each
//! value it reads, or by blocks of rows, know comparisons and no list. With a few values, the list is
//! `x == a || x == b`, which is what the evaluator's `IN` compares, in its order:
//!
//! - values it computed match strictly ([`super::strictly_equal`], as `==` does);
//! - constants beside an imported column match its texts as it stores them, by `IN` and by `==`
//!   ([`Engine::column_against_constant`]).
//!
//! The values of a table variable become variables of ours. A longer list, one of several columns, an
//! empty one or one that cannot be evaluated here stays an `IN`.

use bicraft_dax::ast::Expr;
use bicraft_model::NameCase;

use super::once::Bound;
use super::{Bind, Engine, Env, Scope, V, need, reads_data};

/// Most values of a list written so.
const MOST: usize = 32;

/// Most nested operators looked into.
const MAX_DEPTH: usize = 64;

/// Whether `e` holds a list where [`Engine::lists_in`] looks.
pub(super) fn has_list(e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    depth <= MAX_DEPTH
        && match e {
            Expr::Unary { operand, .. } => has_list(operand, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                op.eq_ignore_ascii_case("IN") || has_list(lhs, d) || has_list(rhs, d)
            }
            Expr::Call { name, args, .. } if joins(name) => args.iter().flatten().any(|a| has_list(a, d)),
            _ => false,
        }
}

/// The functions whose arguments are conditions too.
fn joins(name: &str) -> bool {
    ["NOT", "AND", "OR", "IF"]
        .iter()
        .any(|f| name.eq_ignore_ascii_case(f))
}

/// The two parts of `FILTER(table, condition)`.
fn filter_parts(e: &Expr) -> Option<(&Expr, &Expr)> {
    match e {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
            [Some(t), Some(c)] => Some((t, c)),
            _ => None,
        },
        _ => None,
    }
}

impl Engine<'_, '_> {
    /// `e`, `FILTER` of a model table (or of all its rows), with the short lists of its conditions
    /// written as comparisons, and the variables these read; `None`: it has none.
    pub(super) fn listed_filter(&mut self, e: &Expr, s: &Scope) -> Option<(Env, Expr)> {
        self.store.as_ref()?;
        let (mut src, mut any) = (e, false);
        while let Some((t, c)) = filter_parts(src) {
            any |= has_list(c, 0);
            src = t;
        }
        if !any {
            return None;
        }
        if let Expr::Call { name, args, .. } = src
            && name.eq_ignore_ascii_case("ALL")
            && let [Some(t)] = args.as_slice()
        {
            src = t;
        }
        let Expr::Name { name, .. } = src else {
            return None;
        };
        if s.env.iter().any(|(n, _)| n.same_name(name)) {
            return None;
        }
        self.table_id(name)?;
        let mut env = s.env.clone();
        let (mut out, mut told) = (e.clone(), false);
        let mut at = &mut out;
        while let Expr::Call { name, args, .. } = at
            && name.eq_ignore_ascii_case("FILTER")
            && let [Some(t), Some(c)] = args.as_mut_slice()
        {
            told |= self.lists_in(c, s, &mut env, 0);
            at = t;
        }
        told.then_some((env, out))
    }

    /// Writes the short lists of the condition `e` as comparisons, their values among the variables
    /// `env`; whether there was one.
    pub(super) fn lists_in(&mut self, e: &mut Expr, s: &Scope, env: &mut Env, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Unary { operand, .. } => self.lists_in(operand, s, env, d),
            Expr::Binary { op, lhs, rhs, .. } if !op.eq_ignore_ascii_case("IN") => {
                let a = self.lists_in(lhs, s, env, d);
                self.lists_in(rhs, s, env, d) || a
            }
            Expr::Binary { lhs, rhs, .. } => {
                let Some(values) = self.list_values(lhs, rhs, s, env) else {
                    return false;
                };
                let Some(told) = compared(lhs, &values) else {
                    return false;
                };
                *e = told;
                true
            }
            Expr::Call { name, args, .. } if joins(name) => {
                let mut any = false;
                for a in args.iter_mut().flatten() {
                    any |= self.lists_in(a, s, env, d);
                }
                any
            }
            _ => false,
        }
    }

    /// The values of the list `rhs`, one or more and few, that `lhs` is compared with.
    fn list_values(&mut self, lhs: &Expr, rhs: &Expr, s: &Scope, env: &mut Env) -> Option<Vec<Expr>> {
        if matches!(lhs, Expr::Tuple { .. }) {
            return None;
        }
        match rhs {
            // (of one kind: a column of a table has one type)
            Expr::TableCtor { rows, .. } => {
                let first = rows.first().filter(|_| rows.len() <= MOST)?;
                let kind = std::mem::discriminant(first);
                let literal = |e: &Expr| {
                    matches!(
                        e,
                        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. }
                    )
                };
                let alike = literal(first) && rows.iter().all(|r| std::mem::discriminant(r) == kind);
                (alike || self.constants_alike(rows, s)).then(|| rows.clone())
            }
            Expr::Name { name, span, .. } => {
                let lower = name.to_lowercase();
                let (_, Bind::T(t)) = s.env.iter().rev().find(|(n, _)| *n == lower)? else {
                    return None;
                };
                let t = t.clone();
                if t.len() == 0 || t.len() > MOST || self.tab_cols(&t).len() != 1 {
                    return None;
                }
                // (a constant beside the column of the table is matched as that stores it)
                if self.in_stored(lhs, rhs, &t, s).ok()? {
                    return None;
                }
                let rows = self.tab_values(&t).ok()?;
                let values: Vec<V> = rows
                    .iter()
                    .map(|r| r.first().cloned())
                    .collect::<Option<Vec<V>>>()?;
                let mut out = Vec::with_capacity(values.len());
                for v in values {
                    let own = format!("\u{2}in{}", env.len());
                    env.push((own.clone(), Bind::C(v)));
                    out.push(Expr::Name {
                        name: own,
                        quoted: false,
                        span: *span,
                    });
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// Whether `rows` are constants, some of them computed (`DATE(2024, 5, 1)`, `TRUE()`, `-1`), whose values
    /// are of one kind and no texts: the list compares them as they are.
    fn constants_alike(&mut self, rows: &[Expr], s: &Scope) -> bool {
        let mut kind = None;
        rows.iter().all(|e| {
            if matches!(e, Expr::Tuple { .. })
                || reads_data(e, s.env, 0)
                || !self.reads_no_row(e, s.env, &Bound::default(), 0)
            {
                return false;
            }
            // (one that fails is the list's error)
            match self.value_once(e, s) {
                Ok(V::Text(_) | V::Blank) | Err(_) => false,
                Ok(v) => {
                    let own = std::mem::discriminant(&v);
                    *kind.get_or_insert(own) == own
                }
            }
        })
    }

    /// The arguments of an iterator, or of `COUNTROWS`, over [`Engine::listed_filter`].
    pub(super) fn listed_args(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Option<(Env, Vec<Option<Expr>>)> {
        let (env, src) = self.listed_filter(need(args, 0, f).ok()?, s)?;
        let mut args = args.to_vec();
        *args.first_mut()? = Some(src);
        Some((env, args))
    }
}

/// `x == a || x == b || …`, as high as its number of values asks for.
fn compared(x: &Expr, values: &[Expr]) -> Option<Expr> {
    let span = x.span();
    let of = |op: &str, lhs: Expr, rhs: Expr| Expr::Binary {
        op: op.to_string(),
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        span,
    };
    match values {
        [] => None,
        [v] => Some(of("==", x.clone(), v.clone())),
        _ => {
            let (a, b) = values.split_at_checked(values.len() / 2)?;
            Some(of("||", compared(x, a)?, compared(x, b)?))
        }
    }
}
