//! A condition over the rows of a fact table that reads a value of the cell
//! (`docs/dev/storage-engine.md`, "Filters over the fact table"; G239): the sales above the month's
//! average, `CALCULATE([Amount], FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount])))` by month.
//! Role: evaluate measure cell (fast-path)
//!
//! Each cell keeps its own rows, so the evaluator, and [`super::Calc`], scan the table once per cell.
//! But a grouping column that filters the table puts each of its rows in one cell: the value the
//! row is compared with is that of its cell. So the values are computed for every cell first, as
//! those of any measure are, and the condition reads them by the row's codes of the grouping columns
//! they depend on ([`ByKey`](super::super::keyed::ByKey)): one pass over the table finds the rows that
//! every cell keeps, a filter the cells then share.
//!
//! The filter argument replaces the filters on every column of the expanded table, the cell's
//! among them; here the cell's stay, and keep the same rows of the table. What is evaluated over them
//! must then read these rows alone: aggregations of the table's own columns, and values made of
//! them. Anything else is evaluated as before ([`Halt::Leave`]).

use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;

use bicraft_dax::ast::Expr;

use super::super::super::once::{Bound, names_variable};
use super::super::super::vartypes::own_name;
use super::super::super::{Bind, MAX_EXPR_DEPTH, MAX_MEASURE_DEPTH, reads_data};
use super::super::keyed::{Part, own_function};
use super::super::{pure_function, word_argument};
use super::{At, Cells, Done, Engine, Env, FCtx, Halt, Level, NONE, Node, PerKey, STEP, Scope, TabId};
use crate::preview::bound;

/// Fewest rows of a table whose conditions are evaluated this way.
#[cfg(not(test))]
const MIN_ROWS: usize = 4096;
#[cfg(test)]
const MIN_ROWS: usize = 1;

/// Rows from which it is worth it for a few cells.
#[cfg(not(test))]
const MANY_ROWS: usize = 1 << 16;
#[cfg(test)]
const MANY_ROWS: usize = 1;

/// Most cells whose value is evaluated in each, when they cannot be together.
const ONE_BY_ONE: usize = 1 << 12;

/// Most combinations of the codes a value depends on.
const MAX_KEYS: usize = 1 << 24;

/// The iterators whose table may be a `FILTER`.
const ITERATORS: [&str; 6] = ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX"];

/// The condition being written over the values of the cells.
struct Written {
    t: TabId,
    /// The names of ours it holds.
    made: Vec<String>,
    /// Whether one of them differs from cell to cell.
    differs: bool,
}

/// The `FILTER` an expression evaluates its rows from, if any.
fn kept_by<'e>(up: &str, args: &'e [Option<Expr>]) -> Option<&'e Expr> {
    match args {
        [Some(_), Some(f)] if up == "CALCULATE" => Some(f),
        [Some(f)] if up == "COUNTROWS" => Some(f),
        [Some(f), Some(_)] if ITERATORS.contains(&up) => Some(f),
        _ => None,
    }
    .filter(|f| matches!(f, Expr::Call { name, .. } if name.eq_ignore_ascii_case("FILTER")))
}

impl Engine<'_, '_> {
    /// Whether `e` keeps rows of a large table by a condition that reads more than the row: worth
    /// computing at once for a few cells too.
    pub(super) fn keeps_by_value(&mut self, e: &Expr) -> bool {
        let Expr::Call { name, args, .. } = e else {
            return false;
        };
        let env = Env::new();
        let Some(f) = kept_by(&name.to_ascii_uppercase(), args) else {
            return false;
        };
        let Ok((t, _, conds)) = self.conditions(f, &env) else {
            return false;
        };
        let fc = FCtx::default();
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let mut of_row = |c: &Expr| self.cond_deps(c, t, &s, &mut Vec::new(), &mut Vec::new(), 0);
        let alone = conds.iter().all(|c| matches!(of_row(c), Ok(Some(false))));
        !alone && self.rows(t).is_ok_and(|n| n >= MANY_ROWS)
    }

    /// `up(args)` whose rows are those of a table a condition with a value of each cell keeps (see
    /// the module's notes).
    pub(super) fn cell_rows_node(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let filter = kept_by(up, args).ok_or(Halt::Leave)?;
        if at.row.is_some() || at.depth >= MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        let (t, source, conds) = self.conditions(filter, &at.names.env)?;
        if self.rows(t)? < MIN_ROWS || !self.pure_exprs(&conds) {
            return Err(Halt::Leave);
        }
        // the same, over the table
        let inner = match (up, args) {
            ("CALCULATE", [Some(x), ..]) => x.clone(),
            (_, [Some(_), rest @ ..]) => {
                let of = std::iter::once(Some(source.clone()));
                Expr::Call {
                    name: up.to_string(),
                    name_span: e.span(),
                    args: of.chain(rest.iter().cloned()).collect(),
                    span: e.span(),
                }
            }
            _ => return Err(Halt::Leave),
        };
        if !self.reads_rows_of(&inner, t, &at.names.env, &mut HashSet::new(), 0)? {
            return Err(Halt::Leave);
        }
        let mut w = Written {
            t,
            made: Vec::new(),
            differs: false,
        };
        let kept = self.kept_rows(&conds, at, cells, &mut w);
        for name in &w.made {
            self.facts.by_key.remove(name);
        }
        let at = At {
            level: Rc::new(kept?),
            ..at.deeper()
        };
        let node = match up {
            "CALCULATE" | "COUNTROWS" => self.node(&inner, &at, cells),
            _ => self.iterated(&inner, &at, cells),
        }?;
        hit();
        Ok(node)
    }

    /// The table `f`, nested `FILTER`s, filters, its name, and their conditions in the order they apply.
    fn conditions<'e>(&mut self, f: &'e Expr, env: &Env) -> Done<(TabId, &'e Expr, Vec<&'e Expr>)> {
        let mut conds = Vec::new();
        let mut of = f;
        while let Expr::Call { name, args, .. } = of
            && name.eq_ignore_ascii_case("FILTER")
        {
            let [Some(source), Some(c)] = args.as_slice() else {
                return Err(Halt::Leave);
            };
            conds.push(c);
            of = source;
        }
        conds.reverse();
        match of {
            Expr::Name { name, .. } if !env.iter().any(|(n, _)| *n == name.to_lowercase()) => {
                Ok((self.table_id(name).ok_or(Halt::Leave)?, of, conds))
            }
            _ => Err(Halt::Leave),
        }
    }

    /// Whether the value of `e` depends on the filter context by the rows of `t` it shows alone: it is
    /// made of aggregations of the columns of `t`. `seen`: the measures looked at, each once however many
    /// others read it (one that is not made so ends the look).
    fn reads_rows_of(
        &mut self,
        e: &Expr,
        t: TabId,
        env: &Env,
        seen: &mut HashSet<String>,
        depth: usize,
    ) -> Done<bool> {
        if depth > MAX_MEASURE_DEPTH {
            return Ok(false);
        }
        if let Some((_, c)) = self.direct_agg(e, env, 0) {
            return Ok(self.col_table(c)? == t);
        }
        let d = depth.saturating_add(1);
        let inside: Vec<&Expr> = match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => return Ok(true),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let bound = env.iter().rev().find(|(n, _)| *n == lower);
                return Ok(matches!(bound, Some((_, Bind::S(_) | Bind::C(_) | Bind::D(_)))));
            }
            Expr::Column { table, name, .. } => {
                let def = self.measure_def(table.as_deref(), name);
                let Some((def, body)) = def.as_ref().and_then(|d| Some((d, d.expr.as_ref()?))) else {
                    return Ok(false);
                };
                return Ok(!seen.insert(def.name.to_lowercase())
                    || self.reads_rows_of(body, t, &Env::new(), seen, d)?);
            }
            Expr::Unary { operand, .. } => vec![operand],
            Expr::Binary { op, lhs, rhs, .. } if !op.eq_ignore_ascii_case("IN") => vec![lhs, rhs],
            Expr::Chain { operands, .. } => operands.iter().collect(),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if ITERATORS.contains(&up.as_str()) {
                    let [Some(Expr::Name { name, .. }), Some(body)] = args.as_slice() else {
                        return Ok(false);
                    };
                    let named = env.iter().any(|(n, _)| *n == name.to_lowercase());
                    if named || self.table_id(name) != Some(t) {
                        return Ok(false);
                    }
                    let fc = FCtx::default();
                    let s = Scope {
                        fc: &fc,
                        rc: &[],
                        env,
                        depth: 0,
                        mdepth: 0,
                    };
                    let of_row = self.cond_deps(body, t, &s, &mut Vec::new(), &mut Vec::new(), 0)?;
                    return Ok(of_row == Some(false));
                }
                if !pure_function(&up, args.len()) {
                    return Ok(false);
                }
                let given = args.iter().enumerate().filter(|(i, _)| !word_argument(&up, *i));
                given.filter_map(|(_, a)| a.as_ref()).collect()
            }
            _ => return Ok(false),
        };
        for x in inside {
            if !self.reads_rows_of(x, t, env, seen, d)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The context of the cells of `at` with the rows of the table that `conds` keep in the cell of
    /// each.
    fn kept_rows(&mut self, conds: &[&Expr], at: &At, cells: &mut Cells<'_>, w: &mut Written) -> Done<Level> {
        let mut written = Vec::with_capacity(conds.len());
        for c in conds {
            written.push(self.by_cell(c, at, true, at, cells, &mut Vec::new(), w, 0)?);
        }
        if !w.differs {
            return Err(Halt::Leave);
        }
        let level = &at.level;
        let s = Scope {
            fc: &level.fc,
            rc: &[],
            env: &at.names.env,
            depth: at.depth,
            mdepth: at.mdepth,
        };
        let mut mask = match self.pred(&level.fc, w.t)? {
            Some(p) => Some(self.materialize(&p)?),
            None => None,
        };
        for c in &written {
            let p = self.block_program(c, w.t, &s)?.ok_or(Halt::Leave)?;
            let rows = self.rows_by_blocks(w.t, &p, mask.as_deref())?;
            mask = Some(rows.ok_or(Halt::Leave)?);
        }
        let mask = mask.ok_or(Halt::Leave)?;
        // (two conditions that keep the same rows share their scans)
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (w.t, mask.len()).hash(&mut h);
        for rows in mask.chunks(64) {
            h.write_u64(rows.iter().fold(0, |word, k| word << 1 | u64::from(*k)));
        }
        let mut fc = level.fc.child();
        fc.filters.push(self.rows_filter(w.t, h.finish(), mask)?);
        Ok(Level {
            fc,
            axes: level.axes.clone(),
            rows: level.rows.clone(),
            parts: level.parts,
        })
    }

    /// `e` with the values that are those of a cell read by the row's cell at `at`. `e` is part of the
    /// condition (`row`; `locals`: its own variables), or of the value of a variable that `there`
    /// evaluates in each cell.
    #[allow(clippy::too_many_arguments)]
    fn by_cell(
        &mut self,
        e: &Expr,
        there: &At,
        row: bool,
        at: &At,
        cells: &mut Cells<'_>,
        locals: &mut Vec<String>,
        w: &mut Written,
        depth: usize,
    ) -> Done<Expr> {
        if depth > MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        let d = depth.saturating_add(1);
        if let Expr::Name { name, .. } = e {
            if locals.contains(&name.to_lowercase()) {
                return Ok(e.clone());
            }
            if let Some((k, _)) = there.names.slot(name) {
                let (of, there) = cells.given.get(*k).cloned().ok_or(Halt::Leave)?;
                if !self.pure_exprs(&[&of]) {
                    return Err(Halt::Leave);
                }
                return self.by_cell(&of, &there, false, at, cells, &mut Vec::new(), w, d);
            }
        }
        let own = locals.iter().any(|l| names_variable(e, l, 0));
        let slots = there.names.in_expr(e);
        let env = &there.names.env;
        if !own && !slots && (!row || self.reads_no_row(e, env, &Bound::default(), 0)) {
            if !reads_data(e, env, 0) {
                // (a constant, in the scope of the condition)
                return match row {
                    true => Ok(e.clone()),
                    false => self.cell_value(e, there, at, cells, w),
                };
            }
            return self.cell_value(e, there, at, cells, w);
        }
        let mut each = |eng: &mut Self, x: &Expr, locals: &mut Vec<String>, w: &mut Written| {
            eng.by_cell(x, there, row, at, cells, locals, w, d)
        };
        Ok(match e {
            Expr::Unary { op, operand, span } => Expr::Unary {
                op: op.clone(),
                operand: Box::new(each(self, operand, locals, w)?),
                span: *span,
            },
            Expr::Binary { op, lhs, rhs, span } if !op.eq_ignore_ascii_case("IN") => Expr::Binary {
                op: op.clone(),
                lhs: Box::new(each(self, lhs, locals, w)?),
                rhs: Box::new(each(self, rhs, locals, w)?),
                span: *span,
            },
            Expr::Chain { operands, ops, span } => {
                let mut of = Vec::with_capacity(operands.len());
                for x in operands {
                    of.push(each(self, x, locals, w)?);
                }
                Expr::Chain {
                    operands: of,
                    ops: ops.clone(),
                    span: *span,
                }
            }
            Expr::Call {
                name,
                name_span,
                args,
                span,
            } if pure_function(&name.to_ascii_uppercase(), args.len()) => {
                let up = name.to_ascii_uppercase();
                let mut of = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    of.push(match a {
                        Some(x) if !word_argument(&up, i) => Some(each(self, x, locals, w)?),
                        a => a.clone(),
                    });
                }
                Expr::Call {
                    name: name.clone(),
                    name_span: *name_span,
                    args: of,
                    span: *span,
                }
            }
            Expr::Var { bindings, body, span } if row => {
                let outer = locals.len();
                let mut of = Vec::with_capacity(bindings.len());
                for b in bindings {
                    let mut b = b.clone();
                    b.value = each(self, &b.value, locals, w)?;
                    locals.push(b.name.to_lowercase());
                    of.push(b);
                }
                let body = each(self, body, locals, w)?;
                locals.truncate(outer);
                Expr::Var {
                    bindings: of,
                    body: Box::new(body),
                    span: *span,
                }
            }
            // the row's own values
            _ if row && !own && !slots => {
                let level = &there.level;
                let given = self.row_deps(&level.fc, e, w.t, env, &mut Vec::new(), 0)?;
                if !given && (self.turns_row(e, 0) || !self.touched(e, false, there)?.is_empty()) {
                    return Err(Halt::Leave);
                }
                e.clone()
            }
            _ => return Err(Halt::Leave),
        })
    }

    /// `e` evaluated by the evaluator in each cell, or once per context it can see, when they are not too
    /// many: little beside a pass over a table for each.
    pub(super) fn one_by_one(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let seen = self.touched(e, false, at)?;
        let keys = self.keys(&seen, cells)?;
        if at.row.is_some() || keys.count.saturating_mul(at.level.parts) > bound(ONE_BY_ONE, 2) {
            return Err(Halt::Leave);
        }
        Ok(Node::PerKey(Box::new(PerKey {
            e: Rc::new(e.clone()),
            at: at.clone(),
            known: vec![None; keys.count],
            keys,
        })))
    }

    /// The value of `e` in each cell at `there`, read by a row of the table by its cell at `at`.
    fn cell_value(
        &mut self,
        e: &Expr,
        there: &At,
        at: &At,
        cells: &mut Cells<'_>,
        w: &mut Written,
    ) -> Done<Expr> {
        let mut seen = match there.row {
            // (in the row of a table iterated: the row's own columns are read as they are)
            Some(_) => there.level.axes.iter().map(|(_, p)| *p).collect(),
            None => self.touched(e, false, there)?,
        };
        seen.sort_unstable();
        seen.dedup();
        // a row's codes of the columns the value depends on
        let mut parts: Vec<Part> = Vec::with_capacity(seen.len());
        let mut size = 1usize;
        for p in &seen {
            let axis = at.level.axes.iter().find(|(_, q)| q == p);
            let (c, _) = axis.ok_or(Halt::Leave)?;
            let l = self.group_lut(&at.level.fc, w.t, *c)?.ok_or(Halt::Leave)?;
            size = size.checked_mul(l.card.max(1)).ok_or(Halt::Leave)?;
            parts.push((self.col(l.col)?, l));
        }
        if size > bound(MAX_KEYS, 8) {
            return Err(Halt::Leave);
        }
        let keys = self.keys(&seen, cells)?;
        let mut node = match self.node(e, there, cells) {
            Err(Halt::Leave) => self.one_by_one(e, there, cells)?,
            r => r?,
        };
        let bytes = size.saturating_mul(4);
        let _held = self.charge_bytes(&|| format!("the values of {size} cells"), bytes)?;
        let mut place = vec![NONE; size];
        let mut vals = Vec::with_capacity(keys.count);
        for k in 0..keys.count {
            if k % STEP == 0 {
                self.tick(STEP.min(keys.count.saturating_sub(k)))?;
            }
            let i = keys.a_cell(k).ok_or(Halt::Leave)?;
            let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
            let mut at = 0usize;
            for (p, (_, l)) in seen.iter().zip(&parts) {
                let code = combo.get(*p).copied().ok_or(Halt::Leave)? as usize;
                if code >= l.card.max(1) {
                    return Err(Halt::Leave);
                }
                at = at.saturating_mul(l.card.max(1)).saturating_add(code);
            }
            if let Some(slot) = place.get_mut(at) {
                *slot = u32::try_from(k).map_err(|_| Halt::Leave)?;
            }
            vals.push(Some(self.cell(&mut node, cells, i)?));
        }
        let of = self.by_place(w.t, &parts, &place, vals)?.ok_or(Halt::Leave)?;
        // (its type is its definition's, which the name says too: another cell's may take the number)
        let taken = (0..).map(|n| own_name(&own_function(&format!("cell {n}")), e));
        let known = &self.facts.by_key;
        let name = taken.take(1 << 16).find(|n| !known.contains_key(n));
        let name = name.ok_or(Halt::Leave)?;
        self.facts.by_key.insert(name.clone(), Some(Rc::new(of)));
        self.define(&name, e);
        w.made.push(name.clone());
        w.differs |= !seen.is_empty();
        Ok(Expr::Name {
            name,
            quoted: false,
            span: e.span(),
        })
    }
}

#[cfg(test)]
thread_local! {
    /// Expressions computed this way, and whether the path is off, for the tests.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Expressions whose rows were kept for every cell at once so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn cell_rows_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

/// One more expression.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
