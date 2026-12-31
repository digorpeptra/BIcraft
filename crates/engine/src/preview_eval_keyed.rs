//! A measure in a condition over the rows of a fact table that sees a row through a few of its
//! columns (`docs/dev/storage-engine.md`, "Filters over the fact table"; G239): the sales of the row's
//! customer, `FILTER(Sales, CALCULATE([Amount], ALLEXCEPT(Sales, Sales[Customer])) > 1000)`.
//! Role: evaluate measure row (fast-path)
//!
//! The context transition filters every column of the expanded table of `Sales` to the row's own
//! values, and the modifiers of `CALCULATE` remove some of these filters. [`Seen`] is the context
//! they leave: the filters around the row, and the columns the row still filters, each by a mark the
//! evaluator's own `CALCULATE` removes or keeps ([`Engine::calc_ctx`]). Two things can come of it:
//!
//! - **every column of the table is left**: the row is seen alone, with those equal to it, and the
//!   condition is written over its columns (`preview_eval_rowmeasure.rs`);
//! - **some are left**: the measure has one value per combination of their values, those of the
//!   filters that reach what it reads. The values are computed over all the combinations the rows
//!   have, as the cells of a grouping are ([`Engine::cell_form`]), and the condition reads them by the
//!   row's key: a name of ours in the expression ([`ByKey`]), which only the evaluation by blocks
//!   knows (`preview_eval_blocks.rs`).
//!
//! Whatever tells one filter from another of the same rows (`ISFILTERED`), reads the clock or
//! `ALLSELECTED`, or changes the relationships is left to the general path.

use bicraft_env::seams::Seam;
use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;

use super::super::super::store::Codes;
use super::super::once::inside;
use super::super::{Bind, FKind, MAX_EXPR_DEPTH, V, factrows::cond_text};
use super::blocks::stops;
use super::cells::CellItem;
use super::{ColData, ColId, Combos, Engine, Env, FCtx, Fail, Filter, Lut, NONE, Scope, TabId, internal};
use crate::preview::bound;

/// Combinations evaluated one by one when they cannot be together.
const ONE_BY_ONE: usize = 1 << 12;

/// Rows of a task and of a block.
const CHUNK: Seam = Seam::new("keyed::CHUNK", 1 << 16);
const BLOCK: usize = 1024;

/// What the name of a [`ByKey`] starts with, which no name of an expression does.
const MARK: char = '\u{1}';

/// The filter context a row of a table makes: the filters around it, and one mark for each column
/// it filters.
pub(in crate::preview::general) struct Seen {
    pub(in crate::preview::general) fc: FCtx,
    /// The columns the row filters, with the address of their marks.
    own: Vec<(ColId, Arc<Vec<ColId>>)>,
    /// The rows of the table it shows are the row and those equal to it.
    pub(in crate::preview::general) alone: bool,
}

/// The values of a measure over the rows of a table, by the row's key.
#[derive(Debug)]
pub(in crate::preview::general) struct ByKey {
    pub(in crate::preview::general) table: TabId,
    /// The columns of the table that make the key.
    pub(in crate::preview::general) cols: Vec<ColId>,
    /// The key of each row, a code of `vals`; `None`: one for all.
    pub(in crate::preview::general) codes: Option<Arc<ColData>>,
    /// The value of each key; `None`: its evaluation fails.
    pub(in crate::preview::general) vals: Vec<Option<V>>,
}

/// A column of the table whose codes, through the lookup, are part of the key.
pub(super) type Part = (Arc<ColData>, Arc<Lut>);

/// Whether `name` is one of ours: a [`ByKey`], or a function of the row alone.
pub(in crate::preview::general) fn ours(name: &str) -> bool {
    name.starts_with(MARK)
}

/// The function `up` of our own: an iterator over the rows equal to one (its body, their number).
pub(in crate::preview::general) fn own_function(up: &str) -> String {
    format!("{MARK}{up}")
}

/// Whether `e` holds a name of ours or variables, which the evaluation by blocks alone reads.
pub(in crate::preview::general) fn for_blocks(e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    depth <= MAX_EXPR_DEPTH
        && (matches!(e, Expr::Name { name, .. } | Expr::Call { name, .. } if ours(name))
            || matches!(e, Expr::Var { .. })
            || inside(e).into_iter().any(|x| for_blocks(x, d)))
}

/// Whether `e` names a variable that holds a table, or a value of the row (bound to a table until it
/// is known).
fn names_tables(e: &Expr, env: &Env, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    if depth > MAX_EXPR_DEPTH {
        return true;
    }
    if let Expr::Name { name, .. } = e {
        let lower = name.to_lowercase();
        let bound = env.iter().rev().find(|(n, _)| *n == lower);
        return matches!(bound, Some((_, Bind::T(_) | Bind::L(_))));
    }
    inside(e).into_iter().any(|x| names_tables(x, env, d))
}

impl Engine<'_, '_> {
    /// The filter context a row of `t` makes in `fc`.
    pub(in crate::preview::general) fn seen_by_row(&mut self, t: TabId, fc: &FCtx) -> Result<Seen, Fail> {
        let mut cols = Vec::new();
        for (d, _) in self.expanded_in(fc, t) {
            cols.extend(self.table_cols(d));
        }
        let mut out = fc.child();
        self.remove_cols(&mut out.filters, &cols.iter().copied().collect())?;
        let mut own = Vec::with_capacity(cols.len());
        for c in cols {
            let mark = Arc::new(vec![c]);
            own.push((c, Arc::clone(&mark)));
            out.filters.push(Filter {
                table: self.col_table(c)?,
                cols: mark,
                kind: FKind::Code(0),
            });
        }
        self.seen_of(t, out, own)
    }

    /// The filter context `CALCULATE(args…)` makes in `seen`, when its filter arguments read no
    /// row and no filter; `s`: the variables in scope.
    pub(in crate::preview::general) fn seen_in(
        &mut self,
        seen: &Seen,
        t: TabId,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<Seen>, Fail> {
        for f in args.iter().skip(1).flatten() {
            if !self.rowless_filter(f, s.env) {
                return Ok(None);
            }
        }
        let fc = self.calc_ctx(
            args,
            &Scope {
                fc: &seen.fc,
                rc: &[],
                ..*s
            },
        )?;
        let left = |a: &Arc<Vec<ColId>>| fc.filters.iter().any(|f| Arc::ptr_eq(&f.cols, a));
        let own = seen.own.iter().filter(|(_, a)| left(a)).cloned().collect();
        self.seen_of(t, fc, own).map(Some)
    }

    fn seen_of(&mut self, t: TabId, fc: FCtx, own: Vec<(ColId, Arc<Vec<ColId>>)>) -> Result<Seen, Fail> {
        let reach = self.reach(&fc, t)?;
        let marked = |f: &Filter| own.iter().any(|(_, a)| Arc::ptr_eq(&f.cols, a));
        let alone = self.table_cols(t).iter().all(|c| own.iter().any(|(o, _)| o == c))
            && fc
                .filters
                .iter()
                .all(|f| !reach.get(f.table).copied().unwrap_or(true) || marked(f));
        Ok(Seen { fc, own, alone })
    }

    /// Whether `e`, or a measure it uses, tells the filters on a column from others that keep the
    /// same rows.
    fn tells_filters(&mut self, e: &Expr, seen: &mut HashSet<String>, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return true;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column { table, name, .. } => self.measure_def(table.as_deref(), name).is_some_and(|def| {
                let new = seen.insert(def.name.to_lowercase());
                new && def.expr.as_ref().is_none_or(|b| self.tells_filters(b, seen, d))
            }),
            Expr::Call { name, .. }
                if ["ISFILTERED", "ISCROSSFILTERED", "HASONEFILTER", "FILTERS"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f)) =>
            {
                true
            }
            _ => inside(e).into_iter().any(|x| self.tells_filters(x, seen, d)),
        }
    }

    /// `e` in the context `seen` of a row of `t` as the name of its values by key; `None`: it sees
    /// the whole row, or something this does not follow.
    pub(in crate::preview::general) fn by_key(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        seen: &Seen,
    ) -> Result<Option<Expr>, Fail> {
        if self.reads_a_source()
            || names_tables(e, s.env, 0)
            || !self.pure_exprs(&[e])
            || self.tells_filters(e, &mut HashSet::new(), 0)
        {
            return Ok(None);
        }
        let Some(tables) = self.tables_read(e, s.env) else {
            return Ok(None);
        };
        // the columns whose filters reach what it reads
        let mut reaches = vec![false; self.tabs.len()];
        for r in tables {
            for (x, y) in reaches.iter_mut().zip(self.reach(&seen.fc, r)?.iter()) {
                *x |= *y;
            }
        }
        let mut keys: Vec<ColId> = Vec::new();
        for (d, _) in self.expanded_in(&seen.fc, t) {
            if !reaches.get(d).copied().unwrap_or(true) {
                continue;
            }
            let all = self.table_cols(d);
            let own: Vec<ColId> = all
                .iter()
                .copied()
                .filter(|c| seen.own.iter().any(|(o, _)| o == c))
                .collect();
            match self.unique_col(d)?.filter(|u| own.contains(u)) {
                // (its other columns say no more)
                Some(u) => keys.push(u),
                None if d == t && own.len() == all.len() => return Ok(None),
                None => keys.extend(own),
            }
        }
        let mut parts: Vec<Part> = Vec::with_capacity(keys.len());
        for k in &keys {
            let (d, of) = (self.col(*k)?, self.col_table(*k)?);
            // (a blank value and the blank row have one code, and are filtered apart by a row)
            if self.has_blank_row(of)? && self.blank_code_kept(&d)? {
                return Ok(None);
            }
            match self.group_lut(&seen.fc, t, *k)? {
                Some(l) => parts.push((self.col(l.col)?, l)),
                None => return Ok(None),
            }
        }
        let mut base = seen.fc.child();
        base.filters
            .retain(|f| !seen.own.iter().any(|(_, a)| Arc::ptr_eq(&f.cols, a)));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let context = self.context_fps(&base)?;
        let around = self.around_text(&[e], &base)?;
        (t, cond_text(e, s.env), around, &keys, context).hash(&mut h);
        let name = format!("{MARK}{:016x}", h.finish());
        if !self.facts.by_key.contains_key(&name) {
            let made = self.values_by_key(e, t, s, &base, &keys, &parts)?;
            self.facts.by_key.insert(name.clone(), made.map(Rc::new));
            // (its value alone does not say its type)
            self.define(&name, e);
        }
        let known = matches!(self.facts.by_key.get(&name), Some(Some(_)));
        Ok(known.then(|| Expr::Name {
            name,
            quoted: false,
            span: e.span(),
        }))
    }

    /// The values of `e` in `base` for each combination of the values of `keys` the rows of `t` have,
    /// `parts` the columns of `t` they are read from.
    fn values_by_key(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        base: &FCtx,
        keys: &[ColId],
        parts: &[Part],
    ) -> Result<Option<ByKey>, Fail> {
        if keys.is_empty() {
            let v = self.value_in(e, s, base)?;
            return self.by_place(t, &[], &[], vec![v]);
        }
        let n = self.rows(t)?;
        let key = scan::Key::new(
            parts
                .iter()
                .map(|(d, l)| scan::KeyPart {
                    codes: d.codes.col(),
                    lut: l.map.as_deref(),
                    card: l.card,
                })
                .collect(),
        );
        let Some(key) = key else {
            return Ok(None);
        };
        let groups = key.groups();
        let (states, routed) = self.grouped_scan_charge("the keys of a table's rows", n, groups, 4)?;
        self.tick_scan(n)?;
        let all = scan::Selection::all(n);
        let Some(first) = scan::scan_groups_within(&all, &key, None, 4, routed, scan::FirstRow::new) else {
            return internal();
        };
        drop(states);
        let met = first.0.iter().filter(|r| **r != NONE).count();
        let bytes = Combos::bytes_for(keys.len(), met).saturating_add(groups.saturating_mul(4));
        let _held = self.charge_bytes(&|| format!("the {met} keys of a table's rows"), bytes)?;
        let mut combos = Combos::with_capacity(keys.len(), met);
        let mut place = first.0;
        for (g, p) in place.iter_mut().enumerate() {
            if *p != NONE {
                *p = u32::try_from(combos.len()).unwrap_or(NONE);
                combos.push(&key.codes(g));
            }
        }
        drop(key);
        let size = std::mem::size_of::<Option<V>>();
        self.keep_charge(
            &|| format!("the values of a measure for {met} keys"),
            met.saturating_mul(size),
        )?;
        let Some(vals) = self.values_of_keys(e, s, base, keys, &combos)? else {
            return Ok(None);
        };
        self.by_place(t, parts, &place, vals)
    }

    /// The values `vals` by the key of a row of `t`: its codes of `parts`, numbered as [`scan::Key`]
    /// numbers them, whose value is the one `place` gives.
    pub(super) fn by_place(
        &mut self,
        t: TabId,
        parts: &[Part],
        place: &[u32],
        mut vals: Vec<Option<V>>,
    ) -> Result<Option<ByKey>, Fail> {
        let mut cols: Vec<ColId> = Vec::new();
        for (_, l) in parts {
            if !cols.contains(&l.col) {
                cols.push(l.col);
            }
        }
        if parts.is_empty() {
            vals.truncate(1);
            return Ok(Some(ByKey {
                table: t,
                cols,
                codes: None,
                vals,
            }));
        }
        // one column of the table: the values by its codes
        if let [(d, l)] = parts {
            let of = |code: usize| {
                let g = match &l.map {
                    Some(m) => m.get(code).copied().unwrap_or(0),
                    None => u32::try_from(code).unwrap_or(NONE),
                };
                let at = place.get(g as usize).copied().unwrap_or(NONE);
                // (no row has the other codes)
                vals.get(at as usize).cloned().unwrap_or(Some(V::Blank))
            };
            return Ok(Some(ByKey {
                table: t,
                cols,
                codes: Some(Arc::clone(d)),
                vals: (0..d.values.len()).map(of).collect(),
            }));
        }
        let n = self.rows(t)?;
        self.keep_charge(&|| format!("the keys of {n} rows"), n.saturating_mul(4))?;
        self.tick_scan(n)?;
        let Some(codes) = places_of_rows(n, parts, place) else {
            return internal();
        };
        Ok(Some(ByKey {
            table: t,
            cols,
            codes: Some(Arc::new(ColData {
                codes: Codes::Plain(codes),
                values: Vec::new().into(),
                derived: Default::default(),
            })),
            vals,
        }))
    }

    /// `e` in `base` under each of `combos`, codes of `keys`; `None`: too many to be evaluated one
    /// by one.
    fn values_of_keys(
        &mut self,
        e: &Expr,
        s: &Scope,
        base: &FCtx,
        keys: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<Option<V>>>, Fail> {
        let sc = Scope {
            fc: base,
            rc: &[],
            ..*s
        };
        if let Some((agg, c)) = self.direct_agg(e, s.env, 0)
            && let Some(v) = self.vector_agg(agg, c, base, keys, combos)?
        {
            return Ok(Some(v.into_iter().map(Some).collect()));
        }
        if let Some((v, _held)) = self.cell_form(CellItem::Expr(e), &sc, base, keys, combos)? {
            return Ok(Some(v.into_iter().map(Some).collect()));
        }
        if combos.len() > bound(ONE_BY_ONE, 2) {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            let mut fc = base.child();
            for (c, code) in keys.iter().zip(combo) {
                let f = self.codes_filter(*c, &[*code])?;
                fc.filters.push(f);
            }
            out.push(self.value_in(e, s, &fc)?);
        }
        Ok(Some(out))
    }

    /// `e` in `fc`, no row around it; `None`: its evaluation fails.
    fn value_in(&mut self, e: &Expr, s: &Scope, fc: &FCtx) -> Result<Option<V>, Fail> {
        match self.scalar(e, &Scope { fc, rc: &[], ..*s }) {
            Ok(v) => Ok(Some(v)),
            Err(f) if stops(&f) => Err(f),
            Err(_) => Ok(None),
        }
    }
}

/// The place `place` gives the key of each of `n` rows, a key numbered as [`scan::Key`] numbers it.
fn places_of_rows(n: usize, parts: &[Part], place: &[u32]) -> Option<Vec<u32>> {
    let mut out = vec![0u32; n];
    let done = scan::pool::each(out.chunks_mut(CHUNK.get()).collect(), |i, out: &mut [u32]| {
        let mut unpacked = Vec::new();
        let mut groups = Vec::with_capacity(BLOCK);
        for (j, out) in out.chunks_mut(BLOCK).enumerate() {
            let from = i
                .saturating_mul(CHUNK.get())
                .saturating_add(j.saturating_mul(BLOCK));
            groups.clear();
            groups.resize(out.len(), 0usize);
            for (d, l) in parts {
                let codes = d.codes.col();
                let codes = codes.block(from, out.len(), &mut unpacked);
                for (g, c) in groups.iter_mut().zip(codes) {
                    let c = match &l.map {
                        Some(m) => m.get(*c as usize).copied().unwrap_or(0),
                        None => *c,
                    };
                    *g = g.saturating_mul(l.card.max(1)).saturating_add(c as usize);
                }
            }
            for (o, g) in out.iter_mut().zip(&groups) {
                *o = place.get(*g).copied().unwrap_or(NONE);
            }
        }
    });
    done.then_some(out)
}
