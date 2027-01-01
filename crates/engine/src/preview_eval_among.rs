//! Values that a row of a table finds among the rows of its group, for every row at once
//! (`docs/dev/engine.md`, "Ranks and places in a group"; G833, G846): the ranks written without a window
//! function, and any of them inside a larger expression.
//!
//! Role: rank row (fast-path)
//!
//! `ADDCOLUMNS(t, "r", COUNTROWS(FILTER(t, [g] = EARLIER([g]) && [v] > EARLIER([v]))) + 1)` reads the table
//! once for each of its rows. The rows are put by group and in order once, and each row's count is found
//! there by bisection. The parts of an expression computed so become columns of the rows, and the rest of it
//! is evaluated over them.
//!
//! **What is recognised**, `t` a variable that holds a table:
//!
//! - `RANK` and `ROWNUMBER` that one arrangement serves ([`Engine::each_ranked`]);
//! - `RANKX(t, [v], , order, ties)` and `RANKX(FILTER(t, c), [v], , order, ties)`;
//! - `COUNTROWS(FILTER(t, c && [v] > EARLIER([v])))`, or `>=`, `<`, `<=`;
//!
//! where `c` is equalities of a column of `t` with one of the row, by `EARLIER` or by a variable that is that
//! column (`VAR k = [g] RETURN COUNTROWS(FILTER(t, [g] = k && …))`), and `[v]` holds numbers.
//!
//! A blank is 0 and an empty text for `=`: a column that holds both is left to the evaluator, and so is
//! what is not of one kind, a number a double may not hold, and a NaN.

use std::collections::HashMap;

use bicraft_dax::ast::Expr;

use super::super::super::{Fail, limit, store::Key};
use super::super::once::inside;
use super::super::storage::pure_function;
use super::super::tables::extend;
use super::super::{Engine, MAX_EXPR_DEPTH, Scope, TCol, Tab, V, currency, keyword, num};
use super::arranged::{Column, Keys};

/// Fewest rows whose expressions are looked into: fewer are evaluated as fast.
const MIN_ROWS: usize = limit(64, 2);

/// The variables of an expression that are columns of the row: their names in lower case, and the columns.
type Locals = Vec<(String, Option<usize>)>;

/// How the value of the row stands beside those it is counted with.
#[derive(Clone, Copy)]
struct Beside {
    /// Those above it are counted, else those below.
    above: bool,
    /// Those equal to it too.
    equal: bool,
    /// Equal ones count once.
    dense: bool,
    /// One more: a rank. Else a count, blank when it is 0.
    rank: bool,
}

/// A call to find among the rows of a group: the table, the pairs of equal columns (of the table, of the row),
/// the columns compared, and how.
struct Among {
    of: Tab,
    equal: Vec<(usize, usize)>,
    value: (usize, usize),
    beside: Beside,
}

/// The kind of a value for `=`.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Number,
    Text,
    Bool,
}

impl Engine<'_, '_> {
    /// `body` in every row of `t`, when parts of it are found for all the rows at once; `None`: nothing in it
    /// is.
    pub(in super::super) fn each_among(
        &mut self,
        t: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        if self.store.is_none() || t.len() < MIN_ROWS || !calls(body, 0) {
            return Ok(None);
        }
        if let Some(v) = self.each_ranked(t, body, s)? {
            return Ok(Some(v));
        }
        let cols = self.tab_cols(t);
        let mut made: Vec<Vec<V>> = Vec::new();
        let mut names = Vec::new();
        let written = self.written_among(
            (t, &cols),
            body,
            s,
            &mut Vec::new(),
            &mut (&mut names, &mut made),
            0,
        )?;
        let Some(written) = written.filter(|_| !made.is_empty()) else {
            return Ok(None);
        };
        if made.len() == 1 && matches!(&written, Expr::Column { name, .. } if names.first() == Some(name)) {
            return Ok(made.pop());
        }
        let n = t.len();
        self.tick(n.saturating_mul(made.len()))?;
        let new = names.into_iter().map(|n| TCol::named(n, None)).collect();
        let mut rows: Vec<Vec<V>> = (0..n).map(|_| Vec::with_capacity(made.len())).collect();
        for column in made {
            for (row, v) in rows.iter_mut().zip(column) {
                row.push(v);
            }
        }
        let wide = extend(t.clone(), new, rows);
        self.each_row(&wide, &written, s).map(Some)
    }

    /// `e` with the parts found at once as columns of the row, added to `made`; `None`: it holds none, or
    /// something this does not go through.
    fn written_among(
        &mut self,
        (t, cols): (&Tab, &[TCol]),
        e: &Expr,
        s: &Scope,
        locals: &mut Locals,
        made: &mut (&mut Vec<String>, &mut Vec<Vec<V>>),
        depth: usize,
    ) -> Result<Option<Expr>, Fail> {
        if depth > MAX_EXPR_DEPTH {
            return Ok(None);
        }
        if !calls(e, 0) {
            return Ok(Some(e.clone()));
        }
        // (its own variables are not in the scope the call would be evaluated in)
        let free = !locals
            .iter()
            .any(|(n, _)| super::super::once::names_variable(e, n, 0));
        let mut found = match free {
            true => self.each_ranked(t, e, s)?,
            false => None,
        };
        if found.is_none()
            && let Some(among) = self.among(e, cols, s, locals)
        {
            found = self.found_among(t, &among)?;
        }
        if let Some(v) = found {
            let name = format!("\u{1}among {}", made.0.len());
            made.0.push(name.clone());
            made.1.push(v);
            return Ok(Some(Expr::Column {
                table: None,
                table_span: None,
                name,
                variation: None,
                span: e.span(),
            }));
        }
        let d = depth.saturating_add(1);
        macro_rules! part {
            ($x:expr) => {
                match self.written_among((t, cols), $x, s, locals, made, d)? {
                    Some(x) => x,
                    None => return Ok(None),
                }
            };
        }
        Ok(Some(match e {
            Expr::Unary { op, operand, span } => Expr::Unary {
                op: op.clone(),
                operand: Box::new(part!(operand)),
                span: *span,
            },
            Expr::Binary { op, lhs, rhs, span } if !op.eq_ignore_ascii_case("IN") => Expr::Binary {
                op: op.clone(),
                lhs: Box::new(part!(lhs)),
                rhs: Box::new(part!(rhs)),
                span: *span,
            },
            Expr::Call {
                name,
                name_span,
                args,
                span,
            } if pure_function(&name.to_ascii_uppercase(), args.len()) => {
                let mut of = Vec::with_capacity(args.len());
                for a in args {
                    of.push(match a {
                        Some(x) => Some(part!(x)),
                        None => None,
                    });
                }
                Expr::Call {
                    name: name.clone(),
                    name_span: *name_span,
                    args: of,
                    span: *span,
                }
            }
            Expr::Var { bindings, body, span } => {
                let outer = locals.len();
                let mut of = Vec::with_capacity(bindings.len());
                for b in bindings {
                    let mut b = b.clone();
                    b.value = part!(&b.value);
                    let column = self.column_among(&b.value, cols);
                    locals.push((b.name.to_lowercase(), column));
                    of.push(b);
                }
                let body = part!(body);
                locals.truncate(outer);
                Expr::Var {
                    bindings: of,
                    body: Box::new(body),
                    span: *span,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// The column of `cols` that `e` is.
    fn column_among(&mut self, e: &Expr, cols: &[TCol]) -> Option<usize> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        let mut found = match table {
            Some(_) => {
                let c = self.col_ref(e)?;
                let is = |(i, x): (usize, &TCol)| (x.lin == Some(c)).then_some(i);
                cols.iter().enumerate().filter_map(is).collect::<Vec<_>>()
            }
            None => {
                let is = |(i, x): (usize, &TCol)| self.tcol_name(x).eq_ignore_ascii_case(name).then_some(i);
                cols.iter().enumerate().filter_map(is).collect()
            }
        };
        match found.len() {
            1 => found.pop(),
            _ => None,
        }
    }

    /// The column of the row that `e`, in the condition of a `FILTER`, reads from outside of it.
    fn outer_among(&mut self, e: &Expr, cols: &[TCol], locals: &Locals) -> Option<usize> {
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                locals.iter().rev().find(|(n, _)| *n == lower)?.1
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("EARLIER") => match args.as_slice() {
                [Some(c)] => self.column_among(c, cols),
                _ => None,
            },
            _ => None,
        }
    }

    /// `e` as a call to find among the rows of a group.
    fn among(&mut self, e: &Expr, cols: &[TCol], s: &Scope, locals: &Locals) -> Option<Among> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let table = |eng: &mut Self, e: &Expr| -> Option<Tab> {
            let Expr::Name { name, .. } = e else {
                return None;
            };
            let lower = name.to_lowercase();
            if locals.iter().any(|(n, _)| *n == lower) {
                return None;
            }
            eng.variable_table(e, s)
        };
        // the table, and the conditions on it
        let rows = |eng: &mut Self, e: &Expr| -> Option<(Tab, Vec<Expr>)> {
            match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                    let [Some(of), Some(pred)] = args.as_slice() else {
                        return None;
                    };
                    let mut conds = Vec::new();
                    conjuncts(pred, &mut conds, 0)?;
                    Some((table(eng, of)?, conds))
                }
                e => Some((table(eng, e)?, Vec::new())),
            }
        };
        match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("RANKX", [Some(src), Some(value), rest @ ..]) if rest.len() <= 3 => {
                if rest.first().is_some_and(Option::is_some) {
                    return None;
                }
                let word = |i: usize| match rest.get(i) {
                    Some(Some(e)) => keyword(e).map(Some),
                    _ => Some(None),
                };
                let above = match word(1)?.as_deref() {
                    None | Some("DESC") => true,
                    Some("ASC") => false,
                    Some(_) => return None,
                };
                let dense = match word(2)?.as_deref() {
                    None | Some("SKIP") => false,
                    Some("DENSE") => true,
                    Some(_) => return None,
                };
                let (of, conds) = rows(self, src)?;
                let own = self.tab_cols(&of);
                let mut equal = Vec::new();
                for c in &conds {
                    let ("=", pair) = self.compared_among(c, &own, cols, locals)? else {
                        return None;
                    };
                    equal.push(pair);
                }
                let value = (self.column_among(value, &own)?, self.column_among(value, cols)?);
                Some(Among {
                    of,
                    equal,
                    value,
                    beside: Beside {
                        above,
                        equal: false,
                        dense,
                        rank: true,
                    },
                })
            }
            ("COUNTROWS", [Some(src)]) => {
                let (of, conds) = rows(self, src)?;
                let own = self.tab_cols(&of);
                let (mut equal, mut value) = (Vec::new(), None);
                for c in &conds {
                    let (op, pair) = self.compared_among(c, &own, cols, locals)?;
                    match op {
                        "=" => equal.push(pair),
                        _ if value.is_some() => return None,
                        op => value = Some((op, pair)),
                    }
                }
                let (op, value) = value?;
                Some(Among {
                    of,
                    equal,
                    value,
                    beside: Beside {
                        above: op.starts_with('>'),
                        equal: op.ends_with('='),
                        dense: false,
                        rank: false,
                    },
                })
            }
            _ => None,
        }
    }

    /// The comparison `e` of a column of the rows filtered, at the left, with one of the row outside.
    fn compared_among(
        &mut self,
        e: &Expr,
        own: &[TCol],
        cols: &[TCol],
        locals: &Locals,
    ) -> Option<(&'static str, (usize, usize))> {
        let Expr::Binary { op, lhs, rhs, .. } = e else {
            return None;
        };
        let (op, turned) = match op.as_str() {
            "=" => ("=", "="),
            "<" => ("<", ">"),
            "<=" => ("<=", ">="),
            ">" => (">", "<"),
            ">=" => (">=", "<="),
            _ => return None,
        };
        if let Some(outer) = self.outer_among(rhs, cols, locals) {
            return Some((op, (self.column_among(lhs, own)?, outer)));
        }
        let outer = self.outer_among(lhs, cols, locals)?;
        Some((turned, (self.column_among(rhs, own)?, outer)))
    }

    /// What `among` finds in each row of `t`; `None`: its values are not of one kind.
    fn found_among(&mut self, t: &Tab, among: &Among) -> Result<Option<Vec<V>>, Fail> {
        let (n, of) = (t.len(), &among.of);
        let m = of.len();
        let bytes = m.saturating_add(n).saturating_mul(32);
        let _held = self.charge_bytes(&move || format!("the groups of {m} rows"), bytes)?;
        // the group of each row, on both sides
        let (mut group, mut asked) = (vec![0u32; m], vec![Some(0u32); n]);
        for (own, outer) in &among.equal {
            let (a, b) = (self.column_held(of, *own)?, self.column_held(t, *outer)?);
            let Some((ka, kb)) = keys_beside(&a, &b) else {
                return Ok(None);
            };
            let mut level: HashMap<(u32, &Option<Key>), u32> = HashMap::new();
            for (r, g) in group.iter_mut().enumerate() {
                let next = u32::try_from(level.len()).unwrap_or(u32::MAX);
                *g = *level.entry((*g, a.of_each(&ka, r))).or_insert(next);
            }
            for (r, g) in asked.iter_mut().enumerate() {
                *g = g.and_then(|x| level.get(&(x, b.of_each(&kb, r))).copied());
            }
        }
        let value = self.column_held(of, among.value.0)?;
        let mine = self.column_held(t, among.value.1)?;
        let (Some(value), Some(mine)) = (numbers(&value, m), numbers(&mine, n)) else {
            return Ok(None);
        };
        self.tick(m.saturating_add(n).saturating_mul(2))?;
        let mut order: Vec<(u32, f64)> = group.into_iter().zip(value).collect();
        order.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        if among.beside.dense {
            order.dedup();
        }
        let groups = order.last().map_or(0, |(g, _)| (*g as usize).saturating_add(1));
        let mut ends = vec![0usize; groups];
        for (i, (g, _)) in order.iter().enumerate() {
            if let Some(e) = ends.get_mut(*g as usize) {
                *e = i.saturating_add(1);
            }
        }
        let how = among.beside;
        let find = |r: usize| -> V {
            let of = asked.get(r).copied().flatten().map(|g| g as usize);
            let rows = of.and_then(|g| {
                let from = g.checked_sub(1).map_or(Some(0), |b| ends.get(b).copied())?;
                order.get(from..*ends.get(g)?)
            });
            let (rows, x) = (rows.unwrap_or_default(), mine.get(r).copied().unwrap_or(0.0));
            let below = rows.partition_point(|(_, y)| *y < x);
            let upto = rows.partition_point(|(_, y)| *y <= x);
            let count = match (how.above, how.equal) {
                (true, false) => rows.len().saturating_sub(upto),
                (true, true) => rows.len().saturating_sub(below),
                (false, false) => below,
                (false, true) => upto,
            };
            match (how.rank, count) {
                (true, n) => V::Num(n.saturating_add(1) as f64),
                (false, 0) => V::Blank,
                (false, n) => V::Num(n as f64),
            }
        };
        #[cfg(test)]
        HITS.with(|h| h.set(h.get() + 1));
        Ok(Some((0..n).map(find).collect()))
    }
}

/// Whether `e` holds a call this module looks at, outside of the calls it does not go through.
fn calls(e: &Expr, depth: usize) -> bool {
    if depth > MAX_EXPR_DEPTH {
        return false;
    }
    match e {
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            match up.as_str() {
                "RANK" | "ROWNUMBER" => true,
                "RANKX" | "COUNTROWS" => match args.first() {
                    Some(Some(Expr::Call { name, args, .. })) if name.eq_ignore_ascii_case("FILTER") => {
                        matches!(args.first(), Some(Some(Expr::Name { .. })))
                    }
                    Some(Some(Expr::Name { .. })) => up == "RANKX",
                    _ => false,
                },
                _ => {
                    let d = depth.saturating_add(1);
                    pure_function(&up, args.len()) && inside(e).into_iter().any(|x| calls(x, d))
                }
            }
        }
        _ => {
            let d = depth.saturating_add(1);
            inside(e).into_iter().any(|x| calls(x, d))
        }
    }
}

/// The conditions `e` joins by `&&`.
fn conjuncts(e: &Expr, out: &mut Vec<Expr>, depth: usize) -> Option<()> {
    if depth > MAX_EXPR_DEPTH {
        return None;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "&&" => {
            conjuncts(lhs, out, d)?;
            conjuncts(rhs, out, d)
        }
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("AND") => match args.as_slice() {
            [Some(a), Some(b)] => {
                conjuncts(a, out, d)?;
                conjuncts(b, out, d)
            }
            _ => None,
        },
        e => {
            out.push(e.clone());
            Some(())
        }
    }
}

/// The keys by which `=` compares the values of two columns; `None`: they are not all of one kind, or a blank
/// stands beside a value it is equal to.
fn keys_beside(a: &Column, b: &Column) -> Option<(Keys, Keys)> {
    let (mut kind, mut blank, mut empty) = (None, false, false);
    for v in a.vals.iter().chain(b.vals.iter()) {
        let (k, e) = match v {
            V::Blank => {
                blank = true;
                continue;
            }
            V::Num(x) | V::Date(x) if !x.is_nan() => (Kind::Number, *x == 0.0),
            V::Cur(n) if currency::is_small(*n) => (Kind::Number, *n == 0),
            V::Text(t) => (Kind::Text, t.is_empty()),
            V::Bool(b) => (Kind::Bool, !*b),
            V::Num(_) | V::Date(_) | V::Cur(_) | V::Whole(_) | V::Large(_) => return None,
        };
        empty |= e;
        if *kind.get_or_insert(k) != k {
            return None;
        }
    }
    let key = |v: &V| match (kind, num(v)) {
        // (numbers are compared as doubles, whatever their type; -0 is 0)
        (Some(Kind::Number), Ok(Some(x))) => Some(Key::Num((x + 0.0).to_bits())),
        _ => v.equal_key(),
    };
    let of = |c: &Column| c.vals.iter().map(key).collect();
    (!(blank && empty)).then(|| (of(a), of(b)))
}

/// The number of each of `rows` rows, a blank as 0; `None`: not numbers a double holds.
fn numbers(c: &Column, rows: usize) -> Option<Vec<f64>> {
    let number = |v: &V| match v {
        V::Blank => Some(0.0),
        V::Num(x) | V::Date(x) if !x.is_nan() => Some(x + 0.0),
        V::Cur(n) if currency::is_small(*n) => Some(currency::to_f64(*n)),
        _ => None,
    };
    (0..rows).map(|r| number(c.get(r))).collect()
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Calls found among the rows of a group so far on this thread.
#[cfg(test)]
pub(in super::super) fn among_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}
