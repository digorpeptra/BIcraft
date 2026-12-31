//! The rows of a model table as cells (`docs/dev/storage-engine.md`, "The rows of a table as cells"; G643):
//! `SUMX(Lot, [Stock] * Lot[Unit Cost])`, a measure for each row of a table that leads to others.
//! Role: evaluate measure row (fast-path)
//!
//! [`super::over`] computes a measure for the rows of a table at once, each a combination of codes. A
//! row of a model table is told by the code of its key, and filters every column of the table and of the
//! tables it leads to:
//!
//! - **the row** is an axis ([`RowAxis`]) whose filter is the whole row
//!   ([`Engine::row_filter`]), so that what a `CALCULATE` takes away of it is what the evaluator takes
//!   away: `ALLEXCEPT(Call, Call[Caller])` leaves the caller, whose codes the rows give too;
//! - **the rows it leads to** are axes as well, left out of a scan where the row implies them
//!   ([`Engine::lean_level`]: the product of a lot, for movements that know lots alone);
//! - **its own values** (`Lot[Unit Cost]`, `RELATED(Product[Price])`) are read by their codes, and the
//!   columns `SUMMARIZE` added by their place in a list of values;
//! - **the variables of the cell** the rows' expression names are listed the same way, once for each
//!   context they can see ([`Engine::handed`]).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::once::inside;
use super::super::super::{Filter, MAX_EXPR_DEPTH, NONE, Tab, arg, hops_to};
use super::over::{MAX_ROWS, Rows, Source};
use super::{At, Cells, ColId, Done, Engine, FCtx, FKind, Halt, Keys, Level, Names, Node, STEP, TabId, V};

/// Most columns read beside a row's key.
const MAX_OWN: usize = 24;

/// An axis of a [`Level`] whose code is that of a whole row of a table.
#[derive(Clone)]
pub(super) struct RowAxis {
    /// Its position in a combination.
    pub(super) pos: usize,
    pub(super) table: TabId,
    /// The column that tells the rows.
    pub(super) key: ColId,
    /// The columns the row filters.
    pub(super) cols: Arc<Vec<ColId>>,
    /// The relationship that led to it, and the table it came from; `None`: the row iterated.
    pub(super) led: Option<(usize, TabId)>,
}

/// A value among others, to list each once.
#[derive(PartialEq, Eq, Hash)]
pub(super) enum Same {
    Blank,
    Num(u64),
    Whole(i64),
    Cur(i64),
    Large(i128),
    Date(u64),
    Text(String),
    Bool(bool),
}

impl Same {
    fn of(v: &V) -> Same {
        match v {
            V::Blank => Same::Blank,
            V::Num(x) => Same::Num(x.to_bits()),
            V::Whole(n) => Same::Whole(*n),
            V::Cur(n) => Same::Cur(*n),
            V::Large(n) => Same::Large(**n),
            V::Date(x) => Same::Date(x.to_bits()),
            V::Text(t) => Same::Text(t.clone()),
            V::Bool(b) => Same::Bool(*b),
        }
    }
}

/// An expression evaluated in the context around the rows, once for each value of the variables of the row it
/// names: `ISEMPTY(FILTER(Band, Band[From] <= G && G < Band[To]))`, `G` a value of the row.
pub(super) struct Told {
    e: Rc<Expr>,
    at: At,
    /// The positions of the cells' codes it can see, and the variables it names.
    seen: Vec<usize>,
    slots: Vec<usize>,
    known: HashMap<(Vec<u32>, Vec<Same>), V>,
}

/// Values told by their place, each once.
#[derive(Default)]
pub(super) struct Listed {
    vals: Vec<V>,
    at: HashMap<Same, u32>,
}

impl Listed {
    pub(super) fn place(&mut self, v: &V) -> Done<u32> {
        let same = Same::of(v);
        if let Some(i) = self.at.get(&same) {
            return Ok(*i);
        }
        let i = u32::try_from(self.vals.len()).map_err(|_| Halt::Leave)?;
        self.vals.push(v.clone());
        self.at.insert(same, i);
        Ok(i)
    }

    pub(super) fn into_values(self) -> Rc<Vec<V>> {
        Rc::new(self.vals)
    }
}

/// The variables of the cells that the expressions of iterated rows name: their values, and the place
/// of each cell's among them.
pub(super) struct Handed {
    pub(super) keys: Rc<Keys>,
    /// The positions of the cells' codes they depend on.
    pub(super) seen: Vec<usize>,
    /// For each: its place among the variables in scope, its values, and the place of each key's.
    pub(super) vars: Vec<(usize, Rc<Vec<V>>, Vec<u32>)>,
}

impl Handed {
    /// The variables `names` for the rows, whose combinations hold the places of the values from `first` on.
    pub(super) fn names(&self, names: &Names, first: usize) -> Names {
        let slots = names.slots.iter().enumerate().map(|(i, s)| {
            s.as_ref()?;
            let k = self.vars.iter().position(|(at, _, _)| *at == i);
            // (one no expression names is not there)
            Some(k.map_or((usize::MAX, Vec::new()), |k| (k, vec![first.saturating_add(k)])))
        });
        Names {
            slots: slots.collect(),
            env: names.env.clone(),
        }
    }
}

/// `names` as if no variable depended on the cell's codes.
pub(super) fn unseen(names: &Names) -> Names {
    let slots = names.slots.iter();
    Names {
        env: names.env.clone(),
        slots: slots.map(|s| s.as_ref().map(|(k, _)| (*k, Vec::new()))).collect(),
    }
}

impl Engine<'_, '_> {
    /// The rows `rows` of `t`, iterated in `fc` by `exprs`.
    pub(super) fn source_of_rows(
        &mut self,
        t: TabId,
        rows: &[u32],
        fc: &FCtx,
        exprs: &[&Expr],
    ) -> Done<(Source, Rows)> {
        let n = self.rows(t)?;
        if rows.len() > MAX_ROWS || !self.keyed(fc, t)? {
            return Err(Halt::Leave);
        }
        let path = self.expanded_in(fc, t);
        // (the blank row, code 0, when it leads to no other)
        if path.len() > 1 && rows.iter().any(|r| *r as usize >= n) {
            return Err(Halt::Leave);
        }
        // (under another relationship the row keeps what it led to: [`FKind::Link`])
        let replaceable = path
            .iter()
            .any(|(_, how)| how.is_some_and(|(r, _)| self.has_sibling(r)));
        if replaceable && exprs.iter().any(|e| self.moves_ways(e, &mut HashSet::new(), 0)) {
            return Err(Halt::Leave);
        }
        let mut source = Source {
            table: Some(t),
            ..Source::default()
        };
        let mut codes = Vec::new();
        let of_rows = |eng: &mut Self, c: ColId, led: Option<&[u32]>| -> Done<Arc<Vec<u32>>> {
            let d = eng.col(c)?;
            eng.tick(rows.len())?;
            let of = |r: &u32| {
                let at = match led {
                    None => *r,
                    Some(l) => l.get(*r as usize).copied().unwrap_or(NONE),
                };
                // (no row: the blank row's code)
                match at {
                    NONE => 0,
                    at => d.codes.get(at as usize).unwrap_or(0),
                }
            };
            Ok(Arc::new(rows.iter().map(of).collect()))
        };
        for (d, how) in &path {
            let key = self.unique_col(*d)?.ok_or(Halt::Leave)?;
            let led = match how {
                None => None,
                Some(_) => Some(self.leads(t, hops_to(&path, *d).ok_or(Halt::Leave)?)?),
            };
            let cols = self.row_filter(*d, 0).cols;
            source.replaced.extend(cols.iter().copied());
            source.cols.push(key);
            source.rows.push((*d, cols, *how));
            codes.push(of_rows(self, key, led.as_deref().map(Vec::as_slice))?);
        }
        let mut own = Vec::new();
        for e in exprs {
            self.own_columns(e, true, &mut own, &mut HashSet::new(), 0);
        }
        for c in own {
            let d = self.col_table(c)?;
            if !path.iter().any(|(x, _)| *x == d) {
                continue;
            }
            let led = match d == t {
                true => None,
                false => Some(self.leads(t, hops_to(&path, d).ok_or(Halt::Leave)?)?),
            };
            source.own.push(c);
            if source.own.len() > MAX_OWN {
                return Err(Halt::Leave);
            }
            codes.push(of_rows(self, c, led.as_deref().map(Vec::as_slice))?);
        }
        let len = rows.len();
        Ok((source, Rows { len, codes }))
    }

    /// Adds to `out` the columns `e` reads of a row (`row`: outside what a `CALCULATE` or a measure evaluates),
    /// and those `ALLEXCEPT` keeps of it.
    fn own_columns(
        &mut self,
        e: &Expr,
        row: bool,
        out: &mut Vec<ColId>,
        seen: &mut HashSet<String>,
        depth: usize,
    ) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) => {
                    if seen.insert(def.name.to_lowercase())
                        && let Some(body) = &def.expr
                    {
                        self.own_columns(body, false, out, seen, d);
                    }
                }
                None => {
                    if row
                        && let Some(c) = self.col_ref(e)
                        && !out.contains(&c)
                    {
                        out.push(c);
                    }
                }
            },
            Expr::Call { name, args, .. } => {
                let kept = name.eq_ignore_ascii_case("ALLEXCEPT") || name.eq_ignore_ascii_case("RELATED");
                let row = kept || row && super::pure_function(&name.to_ascii_uppercase(), args.len());
                for a in args.iter().flatten() {
                    self.own_columns(a, row, out, seen, d);
                }
            }
            _ => {
                for x in inside(e) {
                    self.own_columns(x, row, out, seen, d);
                }
            }
        }
    }

    /// `e`, a `SUMMARIZE` of a table by one of its columns that adds aggregations of the table, under any `FILTER` and
    /// `ADDCOLUMNS`, with these columns added to the values of the column:
    /// `ADDCOLUMNS(DISTINCT(View[Visit]), "@Last", CALCULATE(MAX(View[Seen At])))`.
    pub(super) fn groups_written(&mut self, e: &Expr, depth: usize) -> Option<Expr> {
        let Expr::Call {
            name,
            name_span,
            args,
            span,
        } = e
        else {
            return None;
        };
        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.into(),
            name_span: *name_span,
            args,
            span: *span,
        };
        match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("FILTER" | "ADDCOLUMNS", [Some(t), rest @ ..]) if depth < MAX_EXPR_DEPTH => {
                let t = self.groups_written(t, depth.saturating_add(1))?;
                let args = std::iter::once(Some(t)).chain(rest.iter().cloned());
                Some(call(name, args.collect()))
            }
            (
                "SUMMARIZE",
                [
                    Some(Expr::Name { name: t, .. }),
                    Some(by @ Expr::Column { .. }),
                    added @ ..,
                ],
            ) if !added.is_empty() && added.len().is_multiple_of(2) => {
                let t = self.table_id(t)?;
                let c = self.col_ref(by)?;
                if self.col_table(c).ok()? != t {
                    return None;
                }
                let mut args = vec![Some(call("DISTINCT", vec![Some(by.clone())]))];
                for pair in added.chunks(2) {
                    let [Some(name @ Expr::Str { .. }), Some(value @ Expr::Call { .. })] = pair else {
                        return None;
                    };
                    let (_, c) = self.direct_agg(value, &super::Env::new(), 0)?;
                    if self.col_table(c).ok()? != t {
                        return None;
                    }
                    args.push(Some(name.clone()));
                    args.push(Some(call("CALCULATE", vec![Some(value.clone())])));
                }
                Some(call("ADDCOLUMNS", args))
            }
            _ => None,
        }
    }

    /// Whether the value of `e` in a row depends on what the row filters.
    pub(super) fn filters_by_row(&mut self, e: &Expr, depth: usize) -> bool {
        let related = |e: &Expr| {
            matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("RELATEDTABLE")
                || name.eq_ignore_ascii_case("CALCULATETABLE"))
        };
        depth > MAX_EXPR_DEPTH
            || related(e)
            || self.turns_row(e, depth)
            || inside(e)
                .into_iter()
                .any(|x| self.filters_by_row(x, depth.saturating_add(1)))
    }

    /// Whether `e`, or a measure it reads, changes the relationships followed.
    fn moves_ways(&mut self, e: &Expr, seen: &mut HashSet<String>, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            _ if depth > MAX_EXPR_DEPTH => true,
            Expr::Call { name, .. }
                if name.eq_ignore_ascii_case("USERELATIONSHIP")
                    || name.eq_ignore_ascii_case("CROSSFILTER") =>
            {
                true
            }
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) if seen.insert(def.name.to_lowercase()) => {
                    def.expr.as_ref().is_none_or(|b| self.moves_ways(b, seen, d))
                }
                _ => false,
            },
            _ => inside(e).into_iter().any(|x| self.moves_ways(x, seen, d)),
        }
    }

    /// The places of the values of the columns `added` to the rows of `t` (their names are not those of
    /// a model column), listed in `values`.
    pub(super) fn listed_codes(
        &mut self,
        t: &Tab,
        added: &[usize],
        values: &mut [Listed],
    ) -> Done<Vec<Arc<Vec<u32>>>> {
        let Tab::Tuples { rows, .. } = t else {
            return Err(Halt::Leave);
        };
        let mut out = Vec::with_capacity(added.len());
        for (i, listed) in added.iter().zip(values) {
            self.tick(rows.len())?;
            let mut codes = Vec::with_capacity(rows.len());
            for r in rows.iter() {
                codes.push(listed.place(r.get(*i).unwrap_or(&V::Blank))?);
            }
            out.push(Arc::new(codes));
        }
        Ok(out)
    }

    // --- filters --------------------------------------------------------------------------------

    /// The filter of the row of code `code` on the axis `r`.
    pub(super) fn axis_filter(&mut self, r: &RowAxis, code: u32) -> Done<Filter> {
        let row = match code {
            0 => u32::try_from(self.rows(r.table)?).map_err(|_| Halt::Leave)?,
            code => {
                let of = self.col(r.key)?.rows_of_codes().ok_or(Halt::Leave)?;
                let row = of.get(code as usize).copied().filter(|r| *r != u32::MAX);
                row.ok_or(Halt::Leave)?
            }
        };
        Ok(Filter {
            table: r.table,
            cols: Arc::clone(&r.cols),
            kind: FKind::Row(row),
        })
    }

    /// What the filter arguments of a `CALCULATE` left in `fc` of the filter of the row axis `r`, whose cell is not
    /// one they see: the axes that say the same.
    pub(super) fn shortened(
        &mut self,
        r: &RowAxis,
        at: &At,
        fc: &mut FCtx,
        axes: &mut Vec<(ColId, usize)>,
        rows: &mut Vec<RowAxis>,
    ) -> Done<()> {
        let of = |f: &Filter| f.table == r.table && matches!(f.kind, FKind::Row(_));
        let Some(k) = fc.filters.iter().position(of) else {
            return Ok(());
        };
        let f = fc.filters.remove(k);
        if fc.filters.iter().any(of) {
            return Err(Halt::Leave);
        }
        if f.cols.contains(&r.key) {
            axes.push((r.key, r.pos));
            rows.push(RowAxis {
                cols: f.cols,
                ..r.clone()
            });
            return Ok(());
        }
        if r.led.is_some() {
            return Err(Halt::Leave);
        }
        let blank_row = self.has_blank_row(r.table)?;
        for c in f.cols.iter() {
            let own = at.own.iter().find(|(x, _)| x == c).copied();
            // (a blank of the row's own is not the blank row's)
            let d = self.col(*c)?;
            if blank_row && self.blank_code_kept(&d)? {
                return Err(Halt::Leave);
            }
            axes.push(own.ok_or(Halt::Leave)?);
        }
        Ok(())
    }

    /// `level` for a scan of `t`, without the axes of rows that another row axis implies there; `None`: there is
    /// none.
    pub(super) fn lean_level(&mut self, level: &Level, t: TabId) -> Done<Option<Level>> {
        let mut implied = Vec::new();
        for r in &level.rows {
            if let Some((rel, from)) = r.led
                && level.rows.iter().any(|x| x.table == from)
                && self.only_way(&level.fc, t, r.table)? == Some((rel, from))
            {
                implied.push(r.pos);
            }
        }
        if implied.is_empty() {
            return Ok(None);
        }
        Ok(Some(Level {
            fc: level.fc.child(),
            axes: level
                .axes
                .iter()
                .filter(|(_, p)| !implied.contains(p))
                .copied()
                .collect(),
            rows: level
                .rows
                .iter()
                .filter(|r| !implied.contains(&r.pos))
                .cloned()
                .collect(),
            parts: level.parts,
        }))
    }

    // --- variables ------------------------------------------------------------------------------

    /// The values of the variables of the cells that `exprs` name.
    pub(super) fn handed(&mut self, exprs: &[&Expr], at: &At, cells: &mut Cells<'_>) -> Done<Handed> {
        // (a cell may be in the middle of its evaluation: its own values are put back)
        let own = cells.slots.clone();
        let handed = self.handed_of(exprs, at, cells);
        for (slot, v) in cells.slots.iter_mut().zip(own) {
            *slot = v;
        }
        handed
    }

    fn handed_of(&mut self, exprs: &[&Expr], at: &At, cells: &mut Cells<'_>) -> Done<Handed> {
        let mut named = Vec::new();
        for e in exprs {
            slots_named(e, &at.names, &mut named, 0)?;
        }
        let mut seen: Vec<usize> = named
            .iter()
            .filter_map(|i| at.names.slots.get(*i)?.as_ref())
            .flat_map(|(_, pos)| pos.iter().copied())
            .collect();
        seen.sort_unstable();
        seen.dedup();
        let keys = self.keys(&seen, cells)?;
        // those their own expressions name too, in the order they are defined
        let slot = |i: &usize| Some(at.names.slots.get(*i)?.as_ref()?.0);
        let mut all: BTreeSet<usize> = BTreeSet::new();
        let mut left: Vec<usize> = named.iter().filter_map(slot).collect();
        while let Some(k) = left.pop() {
            if all.insert(k) {
                let (e, there) = cells.given.get(k).cloned().ok_or(Halt::Leave)?;
                let mut inner = Vec::new();
                slots_named(&e, &there.names, &mut inner, 0)?;
                left.extend(
                    inner
                        .iter()
                        .filter_map(|i| Some(there.names.slots.get(*i)?.as_ref()?.0)),
                );
            }
        }
        let mut nodes = Vec::with_capacity(all.len());
        for k in all {
            if let Some((vals, pos)) = cells.fixed.get(&k) {
                nodes.push((k, Node::Lookup(Rc::clone(vals), *pos)));
                continue;
            }
            let (e, there) = cells.given.get(k).cloned().ok_or(Halt::Leave)?;
            let node = match self.node(&e, &there, cells) {
                Err(Halt::Leave) => self.one_by_one(&e, &there, cells)?,
                r => r?,
            };
            nodes.push((k, node));
        }
        let mut vars: Vec<(usize, Listed, Vec<u32>)> = named
            .iter()
            .map(|i| (*i, Listed::default(), Vec::new()))
            .collect();
        if !nodes.is_empty() {
            for k in 0..keys.count {
                if k % STEP == 0 {
                    self.tick(STEP.min(keys.count.saturating_sub(k)))?;
                }
                let i = keys.a_cell(k).ok_or(Halt::Leave)?;
                for (slot, node) in &mut nodes {
                    let v = self.cell(node, cells, i)?;
                    *cells.slots.get_mut(*slot).ok_or(Halt::Leave)? = v;
                }
                for (at_name, listed, places) in &mut vars {
                    let v = slot(at_name).and_then(|k| cells.slots.get(k));
                    places.push(listed.place(v.ok_or(Halt::Leave)?)?);
                }
            }
        }
        Ok(Handed {
            keys,
            seen,
            vars: vars
                .into_iter()
                .map(|(i, listed, places)| (i, listed.into_values(), places))
                .collect(),
        })
    }

    /// `e` in a row, when it reads the row by variables alone and no table its filters reach.
    pub(super) fn told_node(&mut self, e: &Expr, filters: &[ColId], at: &At) -> Done<Node> {
        let mut named = Vec::new();
        slots_named(e, &at.names, &mut named, 0)?;
        if named.is_empty() || self.filters_by_row(e, 0) || !self.pure_exprs(&[e]) {
            return Err(Halt::Leave);
        }
        let env = &at.names.env;
        if !self.reads_no_row(e, env, &super::super::super::once::Bound::default(), 0) {
            return Err(Halt::Leave);
        }
        let tables = self.tables_read(e, env).ok_or(Halt::Leave)?;
        let mut seen = Vec::new();
        for t in tables {
            let reach = self.reach(&at.level.fc, t)?;
            for c in filters {
                if reach.get(self.col_table(*c)?).copied().unwrap_or(true) {
                    return Err(Halt::Leave);
                }
            }
            for (c, p) in &at.level.axes {
                if reach.get(self.col_table(*c)?).copied().unwrap_or(true) && !seen.contains(p) {
                    seen.push(*p);
                }
            }
        }
        let level = Level {
            fc: at.level.fc.child(),
            axes: (at.level.axes.iter().filter(|(_, p)| seen.contains(p)))
                .copied()
                .collect(),
            rows: Vec::new(),
            parts: at.level.parts,
        };
        let slot = |i: &usize| Some(at.names.slots.get(*i)?.as_ref()?.0);
        Ok(Node::Told(Box::new(Told {
            e: Rc::new(e.clone()),
            at: At {
                level: Rc::new(level),
                row: None,
                ..at.clone()
            },
            seen,
            slots: named.iter().filter_map(slot).collect(),
            known: HashMap::new(),
        })))
    }

    /// The value of `t` in cell `i`.
    pub(super) fn told_value(&mut self, t: &mut Told, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
        let codes = t.seen.iter().filter_map(|p| combo.get(*p).copied()).collect();
        let values = t.slots.iter().filter_map(|k| cells.slots.get(*k)).map(Same::of);
        let key = (codes, values.collect());
        if let Some(v) = t.known.get(&key) {
            return Ok(v.clone());
        }
        let v = self.in_cell(&t.at, cells, i, |eng, s, _| eng.scalar(&t.e, s))?;
        t.known.insert(key, v.clone());
        Ok(v)
    }

    /// `COUNTROWS(FILTER(T, p))` or an iterator over it, `p` a condition on one column of `T`, as a `CALCULATE` with
    /// the filter `p` kept: `HOUR(Stay[Left At]) < 12`, evaluated once for each value and not for each row.
    pub(super) fn kept_by_a_column(&mut self, e: &Expr) -> Option<Expr> {
        let Expr::Call {
            name,
            name_span,
            args,
            span,
        } = e
        else {
            return None;
        };
        let (
            Expr::Call {
                name: f, args: of, ..
            },
            rest,
        ) = (arg(args, 0)?, args.get(1..)?)
        else {
            return None;
        };
        let (true, [Some(t @ Expr::Name { name: table, .. }), Some(p)]) =
            (f.eq_ignore_ascii_case("FILTER"), of.as_slice())
        else {
            return None;
        };
        let t_id = self.table_id(table)?;
        let mut of_row = Vec::new();
        self.own_columns(p, true, &mut of_row, &mut HashSet::new(), 0);
        let [c] = of_row.as_slice() else {
            return None;
        };
        let turns = std::iter::once(p)
            .chain(rest.iter().flatten())
            .any(|x| self.filters_by_row(x, 0));
        if turns || self.col_table(*c).ok()? != t_id || !self.pure_exprs(&[p]) || !row_values_alone(p, 0) {
            return None;
        }
        // (`MAX(T[c])` in the body reads the rows of the cell, not those `p` keeps)
        if rest.iter().flatten().any(|x| reads_context(x, 0)) {
            return None;
        }
        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.into(),
            name_span: *name_span,
            args,
            span: *span,
        };
        let own = std::iter::once(Some(t.clone())).chain(rest.iter().cloned());
        Some(call(
            "CALCULATE",
            vec![
                Some(call(name, own.collect())),
                Some(call("KEEPFILTERS", vec![Some(p.clone())])),
            ],
        ))
    }

    // --- expressions ----------------------------------------------------------------------------

    /// The table whose rows `x` gives, `RELATEDTABLE(T)`, `CALCULATETABLE(T, …)` or a `FILTER` of one by values of
    /// the row, and the filter arguments that leave the same rows.
    fn related_rows(&mut self, x: &Expr) -> Option<(Expr, Vec<Option<Expr>>)> {
        let Expr::Call {
            name,
            name_span,
            args,
            span,
        } = x
        else {
            return None;
        };
        let filters = match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("RELATEDTABLE", [_]) => Vec::new(),
            ("CALCULATETABLE", [_, filters @ ..]) => filters.to_vec(),
            ("FILTER", [Some(rows), Some(keep)]) => {
                let (t, mut filters) = self.related_rows(rows)?;
                let mut of = Vec::new();
                self.own_columns(keep, true, &mut of, &mut HashSet::new(), 0);
                let table = match &t {
                    Expr::Name { name, .. } => self.table_id(name)?,
                    _ => return None,
                };
                if !self.sees_values(keep) || of.iter().any(|c| self.col_table(*c).ok() != Some(table)) {
                    return None;
                }
                filters.push(Some(Expr::Call {
                    name: "KEEPFILTERS".into(),
                    name_span: *name_span,
                    args: vec![Some(keep.clone())],
                    span: *span,
                }));
                return Some((t, filters));
            }
            _ => return None,
        };
        match arg(args, 0)? {
            t @ Expr::Name { name, .. } if self.table_id(name).is_some() => Some((t.clone(), filters)),
            _ => None,
        }
    }

    /// Whether the filter argument `f` is on columns that every row of the table `over` iterates filters itself,
    /// once it is turned into filters: a measure of the row is then the same with `f` around it as without.
    fn replaced_by_rows(&mut self, f: &Expr, over: &Expr, depth: usize) -> bool {
        let Some(t) = iterated_name(over, 0).and_then(|n| self.table_id(n)) else {
            return false;
        };
        let own = self.expanded_cols(t);
        self.filters_within(f, &own, depth)
    }

    /// Whether the filter argument `f` is one of columns of `own` alone.
    fn filters_within(&mut self, f: &Expr, own: &HashSet<ColId>, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match f {
            Expr::Name { name, .. } => self
                .table_id(name)
                .is_some_and(|t| self.expanded_cols(t).is_subset(own)),
            Expr::Column { .. } => self.col_ref(f).is_some_and(|c| own.contains(&c)),
            Expr::Call { name, args, .. } => match name.to_ascii_uppercase().as_str() {
                "ALL" | "REMOVEFILTERS" | "ALLNOBLANKROW" | "ALLSELECTED" | "VALUES" | "DISTINCT" => {
                    !args.is_empty() && args.iter().flatten().all(|x| self.filters_within(x, own, d))
                }
                "KEEPFILTERS" | "FILTER" => arg(args, 0).is_some_and(|x| self.filters_within(x, own, d)),
                "TREATAS" => args
                    .iter()
                    .skip(1)
                    .flatten()
                    .all(|x| self.filters_within(x, own, d)),
                up => super::pure_function(up, args.len()) && self.tests_within(f, own, d),
            },
            Expr::Unary { .. } | Expr::Binary { .. } | Expr::Chain { .. } => self.tests_within(f, own, d),
            _ => false,
        }
    }

    /// Whether the condition `f` compares columns of `own` alone.
    fn tests_within(&mut self, f: &Expr, own: &HashSet<ColId>, depth: usize) -> bool {
        let mut of = Vec::new();
        self.own_columns(f, true, &mut of, &mut HashSet::new(), depth);
        !of.is_empty() && of.iter().all(|c| own.contains(c))
    }

    /// An iterator, `COUNTROWS` or `ISEMPTY` over `RELATEDTABLE(T)` or `CALCULATETABLE(T, …)` as the `CALCULATE`
    /// it is: `ISEMPTY` as whether that counts nothing.
    pub(super) fn of_related(&mut self, e: &Expr) -> Option<Expr> {
        let Expr::Call {
            name,
            name_span,
            args,
            span,
        } = e
        else {
            return None;
        };
        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.into(),
            name_span: *name_span,
            args,
            span: *span,
        };
        let up = name.to_ascii_uppercase();
        // (what the body reads of the filter context is not under the filters of the rows)
        let ranked = match arg(args, 0)? {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("TOPN") => args.as_slice(),
            _ => &[],
        };
        let of_rows = ranked.iter().take(1).chain(ranked.iter().skip(2));
        if of_rows
            .chain(args.iter().skip(1))
            .flatten()
            .any(|x| reads_context(x, 0))
        {
            return None;
        }
        // (a measure of a row sees the filters around the rows where the row makes none itself)
        let turns = (ranked.iter().take(1).chain(ranked.iter().skip(2)))
            .chain(args.iter().skip(1))
            .flatten()
            .any(|x| self.filters_by_row(x, 0));
        let (inner, filters) = match (up.as_str(), arg(args, 0)?) {
            ("ISEMPTY", x) => {
                let (t, filters) = self.related_rows(x)?;
                (call("COUNTROWS", vec![Some(t)]), filters)
            }
            ("COUNTROWS", x) => {
                let (t, filters) = self.related_rows(x)?;
                (call("COUNTROWS", vec![Some(t)]), filters)
            }
            ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX", Expr::Call { name, args: top, .. })
                if name.eq_ignore_ascii_case("TOPN") =>
            {
                let (t, filters) = self.related_rows(arg(top, 1)?)?;
                let mut top = top.clone();
                *top.get_mut(1)? = Some(t);
                let mut own = args.clone();
                *own.get_mut(0)? = Some(call("TOPN", top));
                (call(&up, own), filters)
            }
            ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX", x) => {
                let (t, filters) = self.related_rows(x)?;
                let mut own = args.clone();
                *own.get_mut(0)? = Some(t);
                (call(&up, own), filters)
            }
            _ => return None,
        };
        if turns
            && !filters
                .iter()
                .flatten()
                .all(|f| self.replaced_by_rows(f, &inner, 0))
        {
            return None;
        }
        let calc = call("CALCULATE", std::iter::once(Some(inner)).chain(filters).collect());
        Some(match up.as_str() {
            "ISEMPTY" => call("ISBLANK", vec![Some(calc)]),
            _ => calc,
        })
    }
}

/// The name of the table that the iterator `e` iterates, by itself or its first rows alone.
fn iterated_name(e: &Expr, depth: usize) -> Option<&str> {
    match e {
        Expr::Name { name, .. } => Some(name),
        Expr::Call { name, args, .. } if depth < 3 => {
            let at = usize::from(name.eq_ignore_ascii_case("TOPN"));
            iterated_name(arg(args, at)?, depth.saturating_add(1))
        }
        _ => None,
    }
}

/// Adds to `out` the places in `names` of the variables of the cells that `e` names.
fn slots_named(e: &Expr, names: &Names, out: &mut Vec<usize>, depth: usize) -> Done<()> {
    if depth > MAX_EXPR_DEPTH {
        return Err(Halt::Leave);
    }
    if let Expr::Name { name, .. } = e {
        let lower = name.to_lowercase();
        if let Some(i) = names.env.iter().rposition(|(n, _)| *n == lower)
            && names.slots.get(i).is_some_and(Option::is_some)
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    for x in inside(e) {
        slots_named(x, names, out, depth.saturating_add(1))?;
    }
    Ok(())
}

/// Whether `e` is made of the row's columns, constants, variables, operators and pure functions alone.
fn row_values_alone(e: &Expr, depth: usize) -> bool {
    let pure = match e {
        Expr::Call { name, args, .. } => super::pure_function(&name.to_ascii_uppercase(), args.len()),
        _ => true,
    };
    depth <= MAX_EXPR_DEPTH
        && pure
        && inside(e)
            .into_iter()
            .all(|x| row_values_alone(x, depth.saturating_add(1)))
}

/// Whether `e`, evaluated in a row, may read the filter context around the rows, other than by a measure or by
/// what `CALCULATE` evaluates, where the row is a filter: `MAX(T[c])`, `COUNTROWS(T)`.
fn reads_context(e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    match e {
        _ if depth > MAX_EXPR_DEPTH => true,
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            let first = match up.as_str() {
                "RELATED" | "RELATEDTABLE" => return false,
                "CALCULATE" | "CALCULATETABLE" => 1,
                // (a table named there is read in the context)
                _ if super::iterates(&up) => {
                    if !matches!(args.first(), Some(Some(Expr::Call { .. }))) {
                        return true;
                    }
                    0
                }
                _ if super::pure_function(&up, args.len()) => 0,
                _ => return true,
            };
            args.iter().skip(first).flatten().any(|x| reads_context(x, d))
        }
        _ => inside(e).into_iter().any(|x| reads_context(x, d)),
    }
}

/// `e` with what `of` gives in the place of the expressions it gives something for.
pub(in crate::preview::general) fn mapped(e: &Expr, of: &dyn Fn(&Expr) -> Option<Expr>) -> Expr {
    if let Some(x) = of(e) {
        return x;
    }
    let mut out = e.clone();
    let each = |es: &mut Vec<Expr>| es.iter_mut().for_each(|x| *x = mapped(x, of));
    match &mut out {
        Expr::Unary { operand, .. } => **operand = mapped(operand, of),
        Expr::Binary { lhs, rhs, .. } => {
            **lhs = mapped(lhs, of);
            **rhs = mapped(rhs, of);
        }
        Expr::Call { args, .. } => args.iter_mut().flatten().for_each(|x| *x = mapped(x, of)),
        Expr::Var { bindings, body, .. } => {
            bindings.iter_mut().for_each(|b| b.value = mapped(&b.value, of));
            **body = mapped(body, of);
        }
        Expr::Chain { operands: es, .. }
        | Expr::TableCtor { rows: es, .. }
        | Expr::Tuple { items: es, .. } => {
            each(es);
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
    out
}

/// `e` with each variable of `tables` written where a table is iterated or counted in the context it is
/// defined in; `None`: one is read anywhere else.
pub(super) fn tables_written(
    e: &Expr,
    tables: &[(String, Expr)],
    source: bool,
    depth: usize,
) -> Option<Expr> {
    if depth > MAX_EXPR_DEPTH {
        return None;
    }
    let d = depth.saturating_add(1);
    let named = |x: &Expr| {
        tables
            .iter()
            .any(|(n, _)| super::super::super::once::names_variable(x, n, 0))
    };
    if !named(e) {
        return Some(e.clone());
    }
    let mut out = e.clone();
    match &mut out {
        Expr::Name { name, .. } if source => {
            let of = tables.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name));
            return of.map(|(_, t)| t.clone());
        }
        Expr::Unary { operand, .. } => **operand = tables_written(operand, tables, false, d)?,
        Expr::Binary { lhs, rhs, .. } => {
            **lhs = tables_written(lhs, tables, false, d)?;
            **rhs = tables_written(rhs, tables, false, d)?;
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            let iterates = matches!(
                up.as_str(),
                "SUMX"
                    | "AVERAGEX"
                    | "MINX"
                    | "MAXX"
                    | "COUNTX"
                    | "COUNTAX"
                    | "COUNTROWS"
                    | "FILTER"
                    | "ADDCOLUMNS"
                    | "RANKX"
            );
            let (first, rest) = args.split_first_mut()?;
            if iterates {
                // (in the rows, the table would be made again for each)
                if rest.iter().flatten().any(named) {
                    return None;
                }
                *first = Some(tables_written(first.as_ref()?, tables, true, d)?);
            } else if matches!(up.as_str(), "DIVIDE" | "IF" | "SWITCH" | "COALESCE" | "ISBLANK")
                || super::pure_function(&up, rest.len().saturating_add(1))
            {
                for a in std::iter::once(first).chain(rest).flatten() {
                    *a = tables_written(a, tables, false, d)?;
                }
            } else {
                return None;
            }
        }
        _ => return None,
    }
    Some(out)
}
