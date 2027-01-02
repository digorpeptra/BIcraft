//! The combinations of a grouping that a value can be in (`docs/dev/column-store.md`, "Combinations that rows hold").
//! Role: filter column row (fast-path)
//!
//! `SUMMARIZECOLUMNS(Customer[Name], Product[Name], …, "x", [Sales])` crosses the customers with
//! the products and keeps the pairs with a value: 200 million pairs to find the million that have
//! sales, or a refusal. A sum is blank where its table shows no row, and so is a ratio of sums:
//! when every value of the grouping is ([`Engine::rows_behind`]), the pairs that some row of
//! those tables holds are listed instead, in the order of the crossing ([`Engine::held_combos`]).
//!
//! A value is known to be blank without rows by evaluating its expression there: its
//! aggregations blank, the evaluator's own operators around them. `[Sales] + 0`, a value that
//! reads a dimension, or last year's value, which needs other rows than the cell's, is not
//! ([`Empty`]), and the grouping is crossed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::storage::cells::CellItem;
use super::storage::numbered::{Keys, Numbered, Work, product};
use super::storage::{Lut, Numbers, PredSet, RelKey, pure_function};
use super::{
    Agg, Bind, ColId, Combos, Engine, Env, FCtx, FKind, Fail, ListCodes, MAX_EXPR_DEPTH, MeasureDef,
    Narrowed, TabId, V, arg, arith, compares, divide, negate, strictly_equal, truth,
};
use crate::preview::limit;

/// Combinations up to which a grouping is crossed whatever its rows.
const FEW_COMBOS: usize = limit(1 << 15, 32);

/// Combinations crossed per row of the tables behind the values: with more, listing those the rows
/// hold costs less, and the list is kept (1 M rows, 3.65 M combinations of a product and a date:
/// 185 ms crossed, 114 ms listed, then 84 and 10 ms).
const COMBOS_PER_ROW: usize = 1;

/// Combinations looked up by one task.
const CHUNK: usize = limit(1 << 15, 16);

/// Combinations from which a list of them is kept for the next queries.
const KEPT_FROM: usize = limit(1 << 12, 8);

/// Rows read to make a list from which it is kept however short it is: ten million rows are read
/// again for the 700 combinations of three columns, not a small table's for its ten.
const KEPT_ROWS: usize = limit(1 << 16, 256);

/// Bytes a kept list takes besides its combinations, about.
const LIST_BYTES: usize = 256;

/// Rows of a table looked at to tell that it surely has more combinations than are listed ([`Engine::rows_hold`]).
const TRIED: usize = limit(1 << 18, 200);

/// How a list of combinations of codes was made.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Of {
    /// Those some row of the tables holds, among the crossing of a grouping
    /// ([`Engine::held_combos`]): which filters narrow it, and whether hidden blank rows show.
    Crossing(Vec<TabId>, Narrowed, bool),
    /// Those the rows of a table hold ([`Engine::rows_combos`]).
    Rows(TabId),
    /// Those of one table's columns, with its blank row's (`combos_scan`): whether a blank row that View as
    /// hides is among them.
    Table(TabId, bool),
}

/// What a list of combinations is kept under: how it was made, its columns, the filters and the
/// relationships.
pub(super) type ListKey = (Of, Vec<ColId>, Vec<u64>, RelKey);

/// Among the filters of a [`ListKey`]: some table was taken to have a blank row, without knowing ([`Engine::blank_not_told`]).
const ASSUMED: u64 = 0x5f37_1d29_86c4_b0ea;

/// A list of combinations kept between queries.
#[derive(Debug)]
pub(super) struct Listed {
    width: usize,
    len: usize,
    codes: Arc<Vec<u32>>,
    numbers: Option<Numbers>,
}

impl Listed {
    /// The numbers of the groups they are, when they are told.
    pub(super) fn by(&self) -> Option<&Arc<Numbered>> {
        self.numbers.as_ref().map(|(by, _)| by)
    }

    pub(super) fn bytes(&self) -> usize {
        let numbers = self.numbers.as_ref().map_or(0, |(_, g)| g.len());
        self.codes.len().saturating_add(numbers).saturating_mul(4)
    }
}

/// What an expression is where the tables it reads show no row.
#[derive(Debug, Clone)]
enum Empty {
    Is(V),
    /// One value or another: it reads other rows than the cell's.
    Any,
}

impl Empty {
    fn blank(&self) -> bool {
        matches!(self, Empty::Is(V::Blank))
    }

    /// One of the two.
    fn or(self, o: Empty) -> Empty {
        if self.blank() && o.blank() {
            self
        } else {
            Empty::Any
        }
    }
}

/// What an expression is there ([`Engine::empty`]), and the tables it reads.
type Known = (Option<Empty>, Vec<TabId>);

/// The variables in scope, those of the expression first.
type Names = Vec<(String, Empty)>;

/// Whether some filter of `fc` is on the rows of a fact table, or by a relationship.
fn on_rows(fc: &FCtx) -> bool {
    let rows = |f: &super::Filter| matches!(f.kind, FKind::Fact(..) | FKind::Link(_));
    fc.filters.iter().any(rows)
}

impl Engine<'_, '_> {
    pub(super) fn list_key(&mut self, of: Of, fc: &FCtx, cols: &[ColId]) -> Result<ListKey, Fail> {
        let (mut fps, rels) = self.context_fps(fc)?;
        // (a list with a member that may not be is another one)
        if !self.blank_assumed.is_empty() {
            fps.push(ASSUMED);
        }
        Ok((of, cols.to_vec(), fps, rels))
    }

    /// The combinations kept under `key`; `None` too when they are more than this evaluation lists.
    pub(super) fn listed(&mut self, key: &ListKey) -> Result<Option<Combos>, Fail> {
        let Some(l) = self.store_mut()?.listed.get(key).cloned() else {
            return Ok(None);
        };
        let (count, width) = (l.len, l.width);
        if count > self.max_candidates {
            return Ok(None);
        }
        // (its bytes are counted with what the session keeps)
        Ok(Some(Combos {
            width,
            len: count,
            codes: ListCodes::Kept(Arc::clone(&l.codes)),
            charge: Default::default(),
            numbers: l.numbers.clone(),
        }))
    }

    /// Keeps `c`, made from `read` rows, under `key` with the grouped scans, when it is long or took
    /// many rows.
    pub(super) fn keep_listed(&mut self, key: ListKey, c: &mut Combos, read: usize) -> Result<(), Fail> {
        if c.len() < KEPT_FROM && read < KEPT_ROWS {
            return Ok(());
        }
        let l = Listed {
            width: c.width,
            len: c.len(),
            codes: c.codes.share(),
            numbers: c.numbers.clone(),
        };
        let bytes = l.bytes().saturating_add(LIST_BYTES);
        // (the same bytes, counted once: by what is kept, or by the list again)
        let own = std::mem::take(&mut c.charge);
        if self.keep_soft_result(&|| "the combinations of a grouping".into(), bytes) {
            self.store_mut()?.keep_list(key, Arc::new(l), bytes);
        } else {
            c.charge = own;
        }
        Ok(())
    }

    /// The tables whose rows every one of `items` needs: each is blank in a cell (of a grouping in
    /// `fc`) where none of them shows a row. `None`: not known.
    pub(super) fn rows_behind<'e>(
        &mut self,
        items: impl Iterator<Item = CellItem<'e>>,
        env: &Env,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Option<Vec<TabId>> {
        // (a calculation group changes any measure; a source's tables are read by statements, but for an export, whose
        // columns are read anyway: every day crossed with every sale took minutes, G1114)
        let sent = self.reads_a_source() && (!self.ctx.limits.top_rows || super::chosen::every_row());
        if self.store.is_none() || sent {
            return None;
        }
        self.rows_needed(items, env, fc, groups)
    }

    /// [`Engine::rows_behind`], however the tables are read.
    pub(super) fn rows_needed<'e>(
        &mut self,
        items: impl Iterator<Item = CellItem<'e>>,
        env: &Env,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Option<Vec<TabId>> {
        if !self.groups.is_empty() {
            return None;
        }
        let mut tabs = Vec::new();
        let at = At::new(fc, groups);
        for item in items {
            let empty = match item {
                CellItem::Agg(agg, c) => self.empty_agg(agg, c, &mut tabs),
                CellItem::Expr(e) => self.empty(e, &mut Vec::new(), env, &at, &mut tabs, 0),
                CellItem::Measure(def) => self.empty_measure(def, &at, &mut tabs, 0),
            };
            if !empty?.blank() {
                return None;
            }
        }
        (!tabs.is_empty()).then_some(tabs)
    }

    /// The table whose rows every one of `items` needs, among those of a cell or of the days a cell's are shifted to
    /// ([`Shift`]): each is blank in a cell of `groups` where it shows no row under any of these filters; and whether some value
    /// reads the rows of the cell itself. `None`: not known.
    pub(super) fn rows_shifted<'e>(
        &mut self,
        items: impl Iterator<Item = CellItem<'e>>,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Option<(TabId, Vec<Shift>, bool)> {
        let sent = self.reads_a_source() && (!self.ctx.limits.top_rows || super::chosen::every_row());
        if self.store.is_none() || !self.groups.is_empty() || sent || super::chosen::every_row() {
            return None;
        }
        let mut tabs = Vec::new();
        let at = At {
            shifts: Some(RefCell::default()),
            ..At::new(fc, groups)
        };
        for item in items {
            let empty = match item {
                CellItem::Agg(agg, c) => self.empty_agg(agg, c, &mut tabs),
                CellItem::Expr(e) => self.empty(e, &mut Vec::new(), &Env::new(), &at, &mut tabs, 0),
                CellItem::Measure(def) => self.empty_measure(def, &at, &mut tabs, 0),
            };
            if !empty?.blank() {
                return None;
            }
        }
        let own = !tabs.is_empty();
        for t in at.moved.into_inner() {
            if !tabs.contains(&t) {
                tabs.push(t);
            }
        }
        let [t] = tabs.as_slice() else {
            return None;
        };
        let shifts = at.shifts?.into_inner();
        // (days that the rows of the table filter are not those of the cell alone)
        for of in shifts.iter().flat_map(|s| s.args.iter().skip(1)) {
            let Some(Expr::Call { name, args, .. }) = of else {
                continue;
            };
            if !SHIFTS.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                continue;
            }
            let days = self.named_in(args.first()?.as_ref()?)?;
            if days == *t || self.reach(fc, days).ok()?.get(*t).copied().unwrap_or(true) {
                return None;
            }
        }
        Some((*t, shifts, own))
    }

    /// The columns whose filters the arguments `all` of a `CALCULATE` replace by constants, when each is a shift of the
    /// cell's days, a comparison of columns with constants, or takes away the filters of columns.
    fn replaced(&self, all: &[Option<Expr>], at: &At<'_>) -> Option<Vec<ColId>> {
        // (a filter on the rows of a fact table is on every table it reaches)
        if on_rows(at.fc) {
            return None;
        }
        let mut out = Vec::new();
        for a in all {
            let a = a.as_ref()?;
            if self.shifts_days(Some(a), at) {
                continue;
            }
            match a {
                Expr::Call { name, args, .. }
                    if !args.is_empty()
                        && ["ALL", "REMOVEFILTERS"]
                            .iter()
                            .any(|n| name.eq_ignore_ascii_case(n)) =>
                {
                    for c in args {
                        out.push(self.plain_column_id(c.as_ref()?)?);
                    }
                }
                Expr::Binary { .. } | Expr::Unary { .. } => {
                    compared(a, &mut Vec::new(), 0).then_some(())?;
                    let mut columns = Vec::new();
                    columns_in(a, &mut columns, 0);
                    for c in columns {
                        out.push(self.plain_column_id(c)?);
                    }
                }
                _ => return None,
            }
        }
        Some(out)
    }

    /// A column named with its table.
    pub(super) fn plain_column_id(&self, e: &Expr) -> Option<ColId> {
        match e {
            Expr::Column {
                table: Some(table),
                name,
                variation: None,
                ..
            } => self.col_id(table, name),
            _ => None,
        }
    }

    /// The table of a column named with it.
    fn named_in(&self, e: &Expr) -> Option<TabId> {
        self.col_table(self.plain_column_id(e)?).ok()
    }

    /// Whether `a` shifts the days of a cell ([`SHIFTS`]): those of a table the grouping has a column of.
    fn shifts_days(&self, a: Option<&Expr>, at: &At<'_>) -> bool {
        let Some(Expr::Call { name, args, .. }) = a else {
            return false;
        };
        let known = SHIFTS.iter().any(|s| name.eq_ignore_ascii_case(s));
        let days = args.first().and_then(|d| self.named_in(d.as_ref()?));
        let grouped = |t: TabId| at.groups.iter().any(|g| self.col_table(*g).ok() == Some(t));
        let constant = |a: &Option<Expr>| match a {
            Some(Expr::Number { .. } | Expr::Name { .. }) => true,
            Some(Expr::Unary { operand, .. }) => matches!(**operand, Expr::Number { .. }),
            _ => false,
        };
        known && days.is_some_and(grouped) && args.iter().skip(1).all(constant)
    }

    fn empty_agg(&mut self, agg: Agg, c: ColId, tabs: &mut Vec<TabId>) -> Option<Empty> {
        // (a deviation of no value may be an error)
        if matches!(
            agg,
            Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP | Agg::Median | Agg::Percentile(_)
        ) {
            return None;
        }
        let t = self.col_table(c).ok()?;
        if !tabs.contains(&t) {
            tabs.push(t);
        }
        Some(Empty::Is(V::Blank))
    }

    /// [`Engine::empty`] of the measure `def`, looked for once in `at`.
    fn empty_measure(
        &mut self,
        def: &MeasureDef,
        at: &At<'_>,
        tabs: &mut Vec<TabId>,
        depth: usize,
    ) -> Option<Empty> {
        let name = def.name.to_lowercase();
        let known = at.known.borrow().get(&name).cloned();
        let (value, read) = match known {
            Some(k) => k,
            None => {
                let mut read = Vec::new();
                let body = def.expr.as_ref()?;
                let value = self.empty(body, &mut Vec::new(), &Env::new(), at, &mut read, depth);
                at.known.borrow_mut().insert(name, (value.clone(), read.clone()));
                (value, read)
            }
        };
        for t in read {
            if !tabs.contains(&t) {
                tabs.push(t);
            }
        }
        value
    }

    /// `e` where none of `tabs` shows a row, the tables it reads added to them; `None`: not known.
    fn empty(
        &mut self,
        e: &Expr,
        names: &mut Names,
        env: &Env,
        at: &At<'_>,
        tabs: &mut Vec<TabId>,
        depth: usize,
    ) -> Option<Empty> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        let known = |n: &str| names.iter().any(|(x, _)| *x == n.to_lowercase());
        if super::leading::names_none(e, &known, 0)
            && let Some((agg, c)) = self.direct_agg(e, env, 0)
        {
            return self.empty_agg(agg, c, tabs);
        }
        match e {
            Expr::Number { text, .. } => V::literal(text).map(Empty::Is),
            Expr::Str { value, .. } => Some(Empty::Is(V::Text(value.clone()))),
            Expr::Bool { value, .. } => Some(Empty::Is(V::Bool(*value))),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                if let Some((_, v)) = names.iter().rev().find(|(n, _)| *n == lower) {
                    return Some(v.clone());
                }
                match env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::S(v) | Bind::C(v) | Bind::D(v))) => Some(Empty::Is(v.clone())),
                    _ => None,
                }
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let def = self.measure_def(table.as_deref(), name)?;
                self.empty_measure(&def, at, tabs, d)
            }
            Expr::Unary { op, operand, .. } => {
                let x = self.empty(operand, names, env, at, tabs, d)?;
                Some(match (op.to_ascii_uppercase().as_str(), x) {
                    (_, Empty::Any) => Empty::Any,
                    ("-", Empty::Is(v)) => Empty::Is(negate(&v).ok()?),
                    ("+", x) => x,
                    ("NOT", Empty::Is(v)) => Empty::Is(V::Bool(!truth(&v).ok()?)),
                    _ => return None,
                })
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let a = self.empty(lhs, names, env, at, tabs, d)?;
                let b = self.empty(rhs, names, env, at, tabs, d)?;
                let op = op.to_ascii_uppercase();
                match (a, b) {
                    (Empty::Is(a), Empty::Is(b)) => self.empty_op(&op, &a, &b).map(Empty::Is),
                    // (a product with a blank, whatever the other side)
                    (a, b) if op == "*" && (a.blank() || b.blank()) => Some(Empty::Is(V::Blank)),
                    _ => Some(Empty::Any),
                }
            }
            Expr::Var { bindings, body, .. } => {
                let outer = names.len();
                let mut held = Some(());
                for b in bindings {
                    match self.empty(&b.value, names, env, at, tabs, d) {
                        Some(v) => names.push((b.name.to_lowercase(), v)),
                        None => {
                            held = None;
                            break;
                        }
                    }
                }
                let r = held.and_then(|()| self.empty(body, names, env, at, tabs, d));
                names.truncate(outer);
                r
            }
            Expr::Call { .. } => self.empty_call(e, names, env, at, tabs, d),
            _ => None,
        }
    }

    fn empty_op(&self, op: &str, a: &V, b: &V) -> Option<V> {
        match op {
            "+" | "-" | "*" | "/" | "^" | "&" => arith(op, a, b, |_| None).ok(),
            "&&" => Some(V::Bool(truth(a).ok()? && truth(b).ok()?)),
            "||" => Some(V::Bool(truth(a).ok()? || truth(b).ok()?)),
            _ => compares(self.lang, op, a, b).map(V::Bool),
        }
    }

    fn empty_call(
        &mut self,
        e: &Expr,
        names: &mut Names,
        env: &Env,
        at: &At<'_>,
        tabs: &mut Vec<TabId>,
        d: usize,
    ) -> Option<Empty> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let up = name.to_ascii_uppercase();
        let up = up.as_str();
        let mut value =
            |eng: &mut Self, i: usize| arg(args, i).and_then(|x| eng.empty(x, names, env, at, tabs, d));
        match up {
            "BLANK" => Some(Empty::Is(V::Blank)),
            "DIVIDE" => {
                let (a, b) = (value(self, 0)?, value(self, 1)?);
                let other = match arg(args, 2) {
                    Some(_) => value(self, 2)?,
                    None => Empty::Is(V::Blank),
                };
                Some(match (a, b) {
                    (Empty::Is(a), Empty::Is(b)) => match divide(&a, &b).ok()? {
                        Some(v) => Empty::Is(v),
                        None => other,
                    },
                    (a, _) if a.blank() => a.or(other),
                    _ => Empty::Any,
                })
            }
            "IF" => {
                let c = value(self, 0)?;
                let yes = value(self, 1)?;
                let no = match arg(args, 2) {
                    Some(_) => value(self, 2)?,
                    None => Empty::Is(V::Blank),
                };
                Some(match c {
                    Empty::Is(c) if truth(&c).ok()? => yes,
                    Empty::Is(_) => no,
                    Empty::Any => yes.or(no),
                })
            }
            "SWITCH" => {
                let v = value(self, 0)?;
                let mut i = 1usize;
                // what it may already be, when a case could not be told
                let mut so_far: Option<Empty> = None;
                let join = |so_far: Option<Empty>, x: Empty| match so_far {
                    Some(y) => y.or(x),
                    None => x,
                };
                while i.saturating_add(1) < args.len() {
                    let (w, x) = (value(self, i)?, value(self, i.saturating_add(1))?);
                    match (&v, w) {
                        (Empty::Is(v), Empty::Is(w)) => {
                            if strictly_equal(v, &w).ok()? {
                                return Some(join(so_far, x));
                            }
                        }
                        _ => so_far = Some(join(so_far, x)),
                    }
                    i = i.saturating_add(2);
                }
                let other = match arg(args, i) {
                    Some(_) => value(self, i)?,
                    None => Empty::Is(V::Blank),
                };
                Some(join(so_far, other))
            }
            "COALESCE" => {
                for i in 0..args.len() {
                    match value(self, i)? {
                        x if x.blank() => {}
                        x => return Some(x),
                    }
                }
                Some(Empty::Is(V::Blank))
            }
            "ISBLANK" => Some(match value(self, 0)? {
                Empty::Is(v) => Empty::Is(V::Bool(v.is_blank())),
                Empty::Any => Empty::Any,
            }),
            // no row to iterate
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "COUNTROWS" => {
                let src = match arg(args, 0)? {
                    Expr::Call {
                        name, args: inner, ..
                    } if name.eq_ignore_ascii_case("FILTER") => arg(inner, 0)?,
                    x => x,
                };
                if let Some(c) = matches!(up, "SUMX" | "AVERAGEX" | "MINX" | "MAXX")
                    .then(|| self.listed_column(src, at))
                    .flatten()
                {
                    // (a value for each member, and blank for each: each member is one more filter)
                    let groups: Vec<ColId> = at.groups.iter().copied().chain([c]).collect();
                    let each = At {
                        compared: at.compared.clone(),
                        ..At::new(at.fc, &groups)
                    };
                    let of = self.empty(arg(args, 1)?, names, env, &each, tabs, d)?;
                    return Some(if of.blank() { of } else { Empty::Any });
                }
                let Expr::Name { name, .. } = src else {
                    return None;
                };
                let lower = name.to_lowercase();
                if names.iter().any(|(n, _)| *n == lower) || env.iter().any(|(n, _)| *n == lower) {
                    return None;
                }
                let t = self.table_id(name)?;
                // (its blank row is no row of the table)
                if self.has_blank_row(t).ok()? {
                    return None;
                }
                if !tabs.contains(&t) {
                    tabs.push(t);
                }
                Some(Empty::Is(V::Blank))
            }
            "CALCULATE" => {
                let inside = args.iter().skip(1).all(|a| {
                    a.as_ref()
                        .is_some_and(|a| self.filter_adds(a, at).unwrap_or(false))
                });
                if inside {
                    return arg(args, 0).and_then(|x| self.empty(x, names, env, at, tabs, d));
                }
                if let Some(shifts) = &at.shifts
                    && let Some(replaced) = self.replaced(args.get(1..)?, at)
                {
                    let tables = replaced.iter().map(|c| self.col_table(*c).ok());
                    let inside = At {
                        compared: tables.collect::<Option<Vec<TabId>>>()?,
                        ..At::new(at.fc, at.groups)
                    };
                    let of = self.empty(arg(args, 0)?, names, env, &inside, &mut at.moved.borrow_mut(), d)?;
                    if of.blank() {
                        shifts.borrow_mut().push(Shift {
                            args: args.clone(),
                            replaced,
                        });
                    }
                    return Some(if of.blank() { of } else { Empty::Any });
                }
                // (other rows than the cell's: any value, of an expression this follows)
                let mut others = Vec::new();
                self.empty(arg(args, 0)?, names, env, at, &mut others, d)?;
                Some(Empty::Any)
            }
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => {
                if let (Some(shifts), [Some(x), Some(days)]) = (&at.shifts, args.as_slice()) {
                    let days = Some(Expr::Call {
                        name: up.replace("TOTAL", "DATES"),
                        name_span: e.span(),
                        args: vec![Some(days.clone())],
                        span: e.span(),
                    });
                    if self.shifts_days(days.as_ref(), at) {
                        let inside = At::new(at.fc, at.groups);
                        let of = self.empty(x, names, env, &inside, &mut at.moved.borrow_mut(), d)?;
                        if of.blank() {
                            shifts.borrow_mut().push(Shift {
                                args: vec![None, days],
                                replaced: Vec::new(),
                            });
                        }
                        return Some(if of.blank() { of } else { Empty::Any });
                    }
                }
                let mut others = Vec::new();
                self.empty(arg(args, 0)?, names, env, at, &mut others, d)?;
                Some(Empty::Any)
            }
            _ if pure_function(up, args.len()) => {
                let mut own: Vec<(String, V)> = Vec::new();
                let mut named = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    named.push(match a {
                        // (an omitted argument, a word such as `INTEGER`)
                        None => None,
                        Some(Expr::Name { name, .. })
                            if !names.iter().any(|(n, _)| *n == name.to_lowercase())
                                && !env.iter().any(|(n, _)| *n == name.to_lowercase()) =>
                        {
                            a.clone()
                        }
                        Some(x) => {
                            let Empty::Is(v) = self.empty(x, names, env, at, tabs, d)? else {
                                return Some(Empty::Any);
                            };
                            let name = format!("\u{1}{i}");
                            own.push((name.clone(), v));
                            Some(Expr::Name {
                                name,
                                quoted: false,
                                span: x.span(),
                            })
                        }
                    });
                }
                let span = e.span();
                let call = Expr::Call {
                    name: up.to_string(),
                    name_span: span,
                    args: named,
                    span,
                };
                let own: Vec<(&str, Result<V, Fail>)> =
                    own.iter().map(|(n, v)| (n.as_str(), Ok(v.clone()))).collect();
                super::values::of_given(self, &call, &own).ok().map(Empty::Is)
            }
            _ => None,
        }
    }

    /// Whether the filter argument `a` of `CALCULATE` leaves fewer rows in every cell: it is kept
    /// beside the filters there are, or compares a column of a table that has none and that no
    /// column of the grouping is of.
    fn filter_adds(&mut self, a: &Expr, at: &At<'_>) -> Option<bool> {
        if let Expr::Call { name, args, .. } = a {
            if name.eq_ignore_ascii_case("KEEPFILTERS") {
                return Some(true);
            }
            // (nothing to remove: the cells' rows are the same)
            let removes = ["ALL", "REMOVEFILTERS"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n));
            let mut all = args.iter().flatten();
            return Some(removes && !args.is_empty() && all.all(|x| self.unfiltered(x, at) == Some(true)));
        }
        // (a filter on the rows of a fact table is on every table it reaches)
        if on_rows(at.fc) {
            return Some(false);
        }
        let mut tables = Vec::new();
        compared(a, &mut tables, 0).then_some(())?;
        for tn in tables {
            let t = self.table_id(tn)?;
            let grouped = at.groups.iter().any(|g| self.col_table(*g).ok() == Some(t));
            if grouped || at.compared.contains(&t) || at.fc.filters.iter().any(|f| f.table == t) {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Whether no filter of the cells is on what `e` names: a column, or a table and those its rows lead to.
    fn unfiltered(&self, e: &Expr, at: &At<'_>) -> Option<bool> {
        if super::chosen::every_row() {
            return None;
        }
        let mut tables = match e {
            Expr::Column { table, name, .. } => {
                vec![self.col_table(self.col_id(table.as_deref()?, name)?).ok()?]
            }
            Expr::Name { name, .. } => {
                let mut met = vec![self.table_id(name)?];
                let mut i = 0usize;
                while let Some(t) = met.get(i).copied() {
                    i = i.saturating_add(1);
                    for r in self.rels.iter().filter(|r| r.from_t == t || r.to_t == t) {
                        let other = if r.from_t == t { r.to_t } else { r.from_t };
                        // (either way of a relationship whose two sides are of one row, or of many)
                        if (r.from_t == t || r.from_one || !r.to_one) && !met.contains(&other) {
                            met.push(other);
                        }
                    }
                }
                met
            }
            _ => return None,
        };
        let filtered = |t: TabId| {
            at.groups.iter().any(|g| self.col_table(*g).ok() == Some(t))
                || at.compared.contains(&t)
                || at.fc.filters.iter().any(|f| f.table == t)
        };
        tables.retain(|t| filtered(*t));
        Some(tables.is_empty() && !on_rows(at.fc))
    }

    /// The column whose members `e` lists, each a member of the cell: `VALUES(T[c])`, or `ALL(T[c])` where nothing filters `T`.
    fn listed_column(&self, e: &Expr, at: &At<'_>) -> Option<ColId> {
        if super::chosen::every_row() {
            return None;
        }
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let [Some(of)] = args.as_slice() else {
            return None;
        };
        let own = ["VALUES", "DISTINCT"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n));
        let every = name.eq_ignore_ascii_case("ALL") && self.unfiltered(of, at) == Some(true);
        (own || every).then(|| self.plain_column_id(of)).flatten()
    }

    /// How the rows of `t` give the codes of `groups`, and the filters of `fc` that reach them;
    /// `None`: a column does not reach the table by one path.
    pub(super) fn read_from(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<(FCtx, Keys)>, Fail> {
        let reach = self.reach(fc, t)?;
        let mut keys = Vec::with_capacity(groups.len());
        for g in groups {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(false) {
                return Ok(None);
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(None);
            };
            keys.push((*g, l));
        }
        let filters = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true));
        let base = FCtx {
            filters: filters.cloned().collect(),
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        Ok(Some((base, keys)))
    }

    /// The combinations of `groups` that the rows of `t` visible in `fc` hold, in the order of their
    /// first rows (`SUMMARIZE(T, D[c], …)`); `None`: a column does not reach the table by one path.
    pub(super) fn rows_combos(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<Combos>, Fail> {
        let key = self.list_key(Of::Rows(t), fc, groups)?;
        if let Some(kept) = self.listed(&key)? {
            return Ok(Some(kept));
        }
        let n = self.rows(t)?;
        let Some((base, keys)) = self.read_from(t, fc, groups)? else {
            return Ok(None);
        };
        let p = self.pred(&base, t)?;
        let Some((_, by)) = self.numbered((t, n), &base, p.as_ref(), &keys, (0, true))? else {
            return Ok(None);
        };
        self.tick(by.groups())?;
        let mut out = self.combos_numbered(&by, (n, p.as_ref()))?;
        self.keep_listed(key, &mut out, n)?;
        Ok(Some(out))
    }

    /// How many combinations of `groups` the rows of `t` visible in `fc` hold, by the numbers that [`Engine::held_combos`] lists them
    /// from after: these stay for it. Past `most` they are not counted: one more is told. `None`: a column does not reach the table by
    /// one path, or the numbers do not fit in memory.
    pub(super) fn rows_hold(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
        most: usize,
    ) -> Result<Option<usize>, Fail> {
        let n = self.rows(t)?;
        let Some((base, keys)) = self.read_from(t, fc, groups)? else {
            return Ok(None);
        };
        let p = self.pred(&base, t)?;
        if self.far_past(n, p.as_ref(), &keys, most)? {
            return Ok(Some(most.saturating_add(1)));
        }
        #[cfg(test)]
        COUNTED_ALL.with(|n| n.set(n.get().saturating_add(1)));
        let made = self.numbered((t, n), &base, p.as_ref(), &keys, (0, true))?;
        Ok(made.map(|(_, by)| by.groups()))
    }

    /// Whether the rows that `p` selects among `n` surely hold more than `most` combinations of `keys`, told from the first ones: the
    /// numbers of all, which stay for the list, would take the place of the sums kept for others and list nothing.
    /// Of `s` rows, `c` have the combination of one before: two rows share theirs once in `s²/2c`, so that `m` rows hold
    /// some `m - m²·c/s²` combinations at the least, and all of them no fewer than any part.
    fn far_past(
        &mut self,
        n: usize,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
        most: usize,
    ) -> Result<bool, Fail> {
        let kept = self.selected(n, p)?;
        if kept <= most {
            return Ok(false);
        }
        let read = n.min(TRIED);
        let Some(met) = self.combinations_among(read, n, p, keys)? else {
            return Ok(false);
        };
        let all = kept as f64;
        let some = all * (read as f64 / n as f64);
        let again = (some - met as f64).max(0.0) / (some * some).max(1.0);
        let at_least = match again * all * 2.0 > 1.0 {
            true => 0.25 / again,
            false => all - again * all * all,
        };
        Ok(at_least > most as f64 * 1.1)
    }

    /// The combinations of `lists` (for each table of the grouping, the places of its columns and
    /// their combinations) that some row of the tables `behind` holds, in the order of the
    /// crossing. `None`: crossing them costs less, or a column does not reach one of those tables
    /// by one path.
    pub(super) fn held_combos(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        lists: &[(Vec<usize>, Combos)],
        behind: &[TabId],
    ) -> Result<Option<Combos>, Fail> {
        let sizes: Vec<usize> = lists.iter().map(|(_, l)| l.len()).collect();
        let crossed = product(&sizes);
        if crossed.is_some_and(|n| n <= FEW_COMBOS) {
            return Ok(None);
        }
        // where each combination of the lists stands in the crossing: 64 bits
        let mut strides = vec![0u64; sizes.len()];
        let mut stride = Some(1u64);
        for (s, n) in strides.iter_mut().zip(&sizes).rev() {
            let Some(own) = stride else {
                return Ok(None);
            };
            *s = own;
            stride = own.checked_mul(*n as u64);
        }
        let many = self.many_crossed.unwrap_or(self.max_candidates);
        let mut read = Vec::with_capacity(behind.len());
        // (where a row leads to several codes of a column)
        let mut listed = Vec::new();
        let mut rows = 0usize;
        for t in behind {
            let n = self.rows(*t)?;
            let Some((base, keys)) = self.read_from(*t, fc, groups)? else {
                let Some(l) = self.fanned_combos(*t, fc, groups, crossed.is_none_or(|n| n > many))? else {
                    return Ok(None);
                };
                rows = rows.saturating_add(l.groups.len());
                listed.push(l);
                continue;
            };
            let p = self.pred(&base, *t)?;
            rows = rows.saturating_add(self.selected(n, p.as_ref())?);
            read.push((*t, n, base, p, keys));
        }
        if crossed.is_some_and(|n| n <= rows.saturating_mul(COMBOS_PER_ROW)) {
            return Ok(None);
        }
        let most = self.max_candidates;
        for (_, n, _, p, keys) in &read {
            if self.more_than(*n, p.as_ref(), keys, most)? {
                self.mem.many = rows;
                return too_many(most);
            }
        }
        let mut places = Vec::with_capacity(lists.len());
        for (at, list) in lists {
            places.push(Places::of(at, list, |i| {
                let c = at.get(i).and_then(|gi| groups.get(*gi)).copied().unwrap_or(0);
                self.col(c).map(|d| d.values.len())
            })?);
        }
        // the place of each combination in the crossing, and its group in the scans of its table
        let mut found: Vec<(u64, u32)> = Vec::new();
        let mut one = None;
        let alone = behind.len() == 1;
        // (they are put together from the tasks' own, then sorted)
        let mut meanwhile = Vec::with_capacity(behind.len());
        type Found = (u64, u32);
        let one_each = |n: usize| n.saturating_mul(std::mem::size_of::<Found>());
        let bytes = |n: usize| {
            one_each(n).saturating_add(one_each(n).max(bicraft_scan::pool::sort_bytes::<Found>(n)))
        };
        for (t, n, base, p, keys) in read {
            let made = match self.told_alone((t, n), &base, p.as_ref(), &keys)? {
                None => self.numbered((t, n), &base, p.as_ref(), &keys, (0, true))?,
                told => told,
            };
            let Some((_, by)) = made else {
                return Ok(None);
            };
            self.tick(by.groups())?;
            let n = by.groups();
            meanwhile.push(self.charge_bytes(&|| format!("the places of {n} combinations"), bytes(n))?);
            let part = bicraft_scan::pool::map(by.groups().div_ceil(CHUNK), |i| {
                let from = i.saturating_mul(CHUNK);
                let mut codes = vec![0u32; by.columns()];
                let mut out = Vec::with_capacity(CHUNK);
                let mut w = Work::default();
                for g in from..from.saturating_add(CHUNK).min(by.groups()) {
                    by.codes(g, &mut w, &mut codes);
                    let at = places.iter().zip(&strides).try_fold(0u64, |at, (p, stride)| {
                        Some(at.wrapping_add(u64::from(p.place(&codes)?).wrapping_mul(*stride)))
                    });
                    out.extend(at.zip(u32::try_from(g).ok()));
                }
                out
            });
            let Some(part) = part else {
                return super::internal();
            };
            found.reserve_exact(part.iter().map(Vec::len).sum());
            found.extend(part.into_iter().flatten());
            one = alone.then_some(by);
        }
        for l in listed {
            let n = l.groups.len();
            self.tick(n)?;
            meanwhile.push(self.charge_bytes(&|| format!("the places of {n} combinations"), bytes(n))?);
            found.extend(l.codes.iter().zip(&l.groups).filter_map(|(codes, g)| {
                let at = places.iter().zip(&strides).try_fold(0u64, |at, (p, stride)| {
                    Some(at.wrapping_add(u64::from(p.place(codes)?).wrapping_mul(*stride)))
                });
                at.map(|at| (at, *g))
            }));
            one = l.by.filter(|_| alone);
        }
        if !found.is_sorted_by_key(|(at, _)| *at) {
            bicraft_scan::pool::sort(&mut found);
        }
        found.dedup_by_key(|(at, _)| *at);
        drop(meanwhile);
        let _found = self.charge_bytes(&|| "the places of the combinations".into(), one_each(found.len()))?;
        let (count, width) = (found.len(), groups.len());
        if count > most {
            self.mem.many = found.len();
            return too_many(most);
        }
        let charge = self.charge_bytes(
            &|| format!("the {count} combinations of {width} grouping columns"),
            Combos::bytes_for(width.saturating_add(1), count),
        )?;
        let of: Vec<_> = lists.iter().map(|(at, l)| (at, l.width, &l.codes)).collect();
        let mut out = Combos::filled(width, count, |row, codes| {
            let mut at = found.get(row).map_or(0, |(at, _)| *at);
            for ((gis, width, list), stride) in of.iter().zip(&strides) {
                let i = at / (*stride).max(1);
                at -= i * stride;
                let from = usize::try_from(i).unwrap_or(usize::MAX).saturating_mul(*width);
                let tuple = list.get(from..from.saturating_add(*width)).unwrap_or(&[]);
                for (gi, c) in gis.iter().zip(tuple) {
                    if let Some(slot) = codes.get_mut(*gi) {
                        *slot = *c;
                    }
                }
            }
        })
        .charged(charge);
        out.numbers = one.map(|by| (by, Arc::new(found.iter().map(|(_, g)| *g).collect())));
        #[cfg(test)]
        LISTED.with(|l| l.set(l.get().saturating_add(1)));
        Ok(Some(out))
    }
}

/// The refusal of a grouping of more than `most` combinations.
fn too_many<T>(most: usize) -> Result<T, Fail> {
    super::unsupported(format!("more than {most} {}", super::CANDIDATES_CAP))
}

/// Where a value is evaluated: the context of a grouping and its columns.
struct At<'a> {
    fc: &'a FCtx,
    groups: &'a [ColId],
    /// What each measure met is there, by its lower-cased name, with the tables it reads: one that reads two
    /// others, which read two others, would be followed once for every path to it.
    known: RefCell<HashMap<String, Known>>,
    /// Each `CALCULATE` met whose rows are not the cell's ([`Shift`]); `None`: one is not followed.
    shifts: Option<RefCell<Vec<Shift>>>,
    /// The tables whose rows under these filters alone a value reads, not those of the cell.
    moved: RefCell<Vec<TabId>>,
    /// The tables a `CALCULATE` around compares a column of: a condition further in may take the place of its own.
    compared: Vec<TabId>,
}

impl<'a> At<'a> {
    fn new(fc: &'a FCtx, groups: &'a [ColId]) -> At<'a> {
        At {
            fc,
            groups,
            known: RefCell::default(),
            shifts: None,
            moved: RefCell::default(),
            compared: Vec::new(),
        }
    }
}

/// The filters of a `CALCULATE` that a cell gives and constants change: its days shifted, a column compared.
#[derive(Debug)]
pub(super) struct Shift {
    /// Its arguments; the first, its expression, is not read.
    pub(super) args: Vec<Option<Expr>>,
    /// The columns whose filters it replaces by constants.
    pub(super) replaced: Vec<ColId>,
}

/// The functions whose days depend on nothing but those of the cell and on constants.
const SHIFTS: &[&str] = &[
    "SAMEPERIODLASTYEAR",
    "DATEADD",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
];

/// The columns `e`, a comparison of columns with constants ([`compared`]), reads.
fn columns_in<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>, depth: usize) {
    if depth > MAX_EXPR_DEPTH {
        return;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Column { .. } => out.push(e),
        Expr::Binary { lhs, rhs, .. } => {
            columns_in(lhs, out, d);
            columns_in(rhs, out, d);
        }
        Expr::Unary { operand, .. } => columns_in(operand, out, d),
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
            items.iter().for_each(|x| columns_in(x, out, d));
        }
        _ => {}
    }
}

/// Whether `a` compares columns with constants, their tables added to `tables`.
fn compared<'e>(a: &'e Expr, tables: &mut Vec<&'e str>, depth: usize) -> bool {
    if depth > MAX_EXPR_DEPTH {
        return false;
    }
    let d = depth.saturating_add(1);
    match a {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
        Expr::Column {
            table: Some(t),
            variation: None,
            ..
        } => {
            tables.push(t);
            true
        }
        Expr::Unary { operand, .. } => compared(operand, tables, d),
        Expr::Binary { lhs, rhs, .. } => compared(lhs, tables, d) && compared(rhs, tables, d),
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
            items.iter().all(|x| compared(x, tables, d))
        }
        _ => false,
    }
}

/// The place of each combination of one table's grouping columns in its list.
struct Places {
    /// The places of the columns in the grouping.
    at: Vec<usize>,
    of: PlaceOf,
}

enum PlaceOf {
    /// By the code of the only column (`u32::MAX`: not listed).
    Code(Vec<u32>),
    /// By the number of the combination.
    Held(Numbered, Vec<u32>),
}

impl Places {
    /// `card`: the codes of the `i`-th column.
    fn of(
        at: &[usize],
        list: &Combos,
        mut card: impl FnMut(usize) -> Result<usize, Fail>,
    ) -> Result<Places, Fail> {
        let of = if at.len() == 1 {
            let mut places = vec![u32::MAX; card(0)?];
            for (i, c) in (0u32..).zip(list.iter()) {
                if let Some(slot) = c.first().and_then(|c| places.get_mut(*c as usize)) {
                    *slot = i;
                }
            }
            PlaceOf::Code(places)
        } else {
            // (as long as the list, which does not say how long it is)
            let column = |i: usize| -> Vec<u32> {
                let mut codes = Vec::with_capacity(list.len());
                codes.extend(list.iter().map(|c| c.get(i).copied().unwrap_or(0)));
                codes
            };
            let mut columns = Vec::with_capacity(at.len());
            for i in 0..at.len() {
                columns.push((column(i), card(i)?));
            }
            let columns: Vec<(&[u32], usize)> =
                columns.iter().map(|(c, card)| (c.as_slice(), *card)).collect();
            let Some((held, ids)) = Numbered::of_list(&columns, list.len())? else {
                return super::internal();
            };
            let mut places = vec![u32::MAX; held.groups()];
            for (i, id) in (0u32..).zip(&ids) {
                if let Some(slot) = places.get_mut(*id as usize) {
                    *slot = i;
                }
            }
            PlaceOf::Held(held, places)
        };
        Ok(Places { at: at.to_vec(), of })
    }

    /// The place of the table's columns of `codes`, a combination of the grouping.
    fn place(&self, codes: &[u32]) -> Option<u32> {
        let own = |k: usize| codes.get(*self.at.get(k)?).copied();
        let place = match &self.of {
            PlaceOf::Code(places) => places.get(own(0)? as usize),
            PlaceOf::Held(held, places) => places.get(held.group(own)?),
        };
        place.copied().filter(|p| *p != u32::MAX)
    }
}

#[cfg(test)]
thread_local! {
    /// Combinations counted by the numbers of all ([`Engine::rows_hold`]), for the tests.
    pub(super) static COUNTED_ALL: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Groupings listed from the rows, for the tests.
    pub(super) static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::super::storage::Store;
    use super::*;

    /// A list larger than the numbers leave room for is not kept, and the lists kept before it stay: each
    /// query that made one dropped them all for nothing.
    #[test]
    fn a_list_too_long_to_keep_drops_no_other() {
        let mut kept = Store::default();
        kept.cap = 4_000;
        let mut keep = |t: TabId, len: usize| {
            let l = Listed {
                width: 1,
                len,
                codes: vec![0; len].into(),
                numbers: None,
            };
            let (key, bytes) = ((Of::Rows(t), vec![0], vec![], RelKey::default()), l.bytes());
            kept.keep_list(key, Arc::new(l), bytes);
            let mut of: Vec<usize> = kept.listed.values().map(|l| l.len).collect();
            of.sort_unstable();
            of
        };
        assert_eq!(keep(0, 100), [100]);
        assert_eq!(keep(1, 5_000), [100]);
        assert_eq!(keep(2, 200), [100, 200]);
        // one that fits alone takes the place of the others
        assert_eq!(keep(3, 400), [400]);
    }

    /// The codes of a list kept are those of the list itself, not a copy; one added to leaves what
    /// is kept as it was.
    #[test]
    fn a_list_and_the_one_kept_share_their_codes() {
        let mut list = Combos::with_capacity(2, 3);
        for i in 0..3 {
            list.push(&[i, i + 10]);
        }
        let kept = list.codes.share();
        assert!(std::ptr::eq(kept.as_slice(), &*list.codes));
        assert!(Arc::ptr_eq(&kept, &list.codes.share()));
        list.push(&[7]);
        assert_eq!((list.len(), list.get(3)), (4, Some(&[7u32, 0][..])));
        assert_eq!(*kept, [0, 10, 1, 11, 2, 12]);
    }
}
