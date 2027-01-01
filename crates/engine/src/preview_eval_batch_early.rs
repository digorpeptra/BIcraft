//! What a plan by blocks will refuse, told before any data is read (`docs/dev/engine.md`, "From DAX text to rows"):
//! its operators are
//! followed with the columns that filter each of them. Where the filters cannot be told so, the operator refuses
//! when it runs.
//!
//! Role: validate dax-expression query

use super::*;
use bicraft_model::NameCase;

/// The columns known to have a value for each row in the filter context, and those compared with one.
#[derive(Clone, Default)]
struct Filtered {
    by: Vec<ColId>,
    when: Vec<ColId>,
    /// A relationship may be used otherwise than the model says.
    other: bool,
}

/// How deep a plan is followed.
const DEPTH: usize = 256;

impl Run<'_, '_, '_> {
    /// Refuses a table that some operator of `t` could not make.
    pub(in super::super) fn foresee_table(&mut self, t: &T) -> Out<()> {
        self.early_t(t, &Filtered::default(), 0)
    }

    pub(in super::super) fn foresee_value(&mut self, x: &X) -> Out<()> {
        self.early_x(x, &Filtered::default(), 0)
    }

    fn early_x(&mut self, x: &X, c: &Filtered, depth: usize) -> Out<()> {
        if depth > DEPTH {
            return Ok(());
        }
        if let Some(l) = &mut self.finer {
            l.fixed.insert(std::ptr::from_ref(x).addr());
        }
        let d = depth.saturating_add(1);
        match x {
            X::Const(_) | X::Raised(_) | X::Row(..) | X::Related(..) | X::Slot(_) | X::Agg(..) => Ok(()),
            X::Scoped(_) | X::Filtered(_) | X::Random | X::Crossed(_) => Ok(()),
            X::Over(o) => self.early_over(o, c, d),
            // (which item a row is under is told when it runs)
            X::Referred(_) | X::Format(_) => Ok(()),
            X::Let(bs, x) => {
                self.early_bounds(bs, c, d)?;
                self.early_x(x, c, d)
            }
            X::Fun(_, xs) | X::Asked(_, xs) | X::First(xs) => {
                xs.iter().try_for_each(|x| self.early_x(x, c, d))
            }
            X::Text(_, xs) => {
                self.foresee_whole(x)?;
                xs.iter().try_for_each(|x| self.early_x(x, c, d))
            }
            X::Cmp(_, _, xs) | X::Both(_, xs) | X::Under(_, xs) => {
                xs.iter().try_for_each(|x| self.early_x(x, c, d))
            }
            X::If(xs) => xs.iter().try_for_each(|x| self.early_x(x, c, d)),
            X::Named(_, x) | X::Fails(x) | X::Blank(x) => self.early_x(x, c, d),
            X::Caught(a, b) => {
                self.early_x(a, c, d)?;
                self.early_x(b, c, d)
            }
            X::Calc(calc, x) => {
                let inner = self.early_calc(calc, c, d)?;
                self.early_x(x, &inner, d)
            }
            X::Count(t) | X::Empty(t) | X::One(t) | X::Sole(t) => self.early_t(t, c, d),
            X::In(xs, t) => {
                xs.iter().try_for_each(|x| self.early_x(x, c, d))?;
                self.early_t(t, c, d)
            }
            X::Lone(t, x) => {
                self.early_x(x, c, d)?;
                self.early_t(t, c, d)
            }
            X::Iter(_, t, _, x) => {
                self.early_x(x, c, d)?;
                self.early_t(t, c, d)
            }
            X::Listed(l) => {
                self.early_t(&l.table, c, d)?;
                self.early_x(&l.body, c, d)?;
                l.keys.iter().try_for_each(|(x, _)| self.early_x(x, c, d))?;
                l.with.iter().try_for_each(|x| self.early_x(x, c, d))
            }
            X::Rank(k) => {
                self.early_t(&k.table, c, d)?;
                self.early_x(&k.body, c, d)?;
                self.early_x(&k.value, c, d)
            }
            X::Stands(s) => {
                self.early_x(&s.value, c, d)?;
                self.early_x(&s.asc, c, d)
            }
            X::Window(w, _) => self.early_t(&w.table, c, d),
        }
    }

    fn early_bounds(&mut self, bs: &[(Slot, Bound)], c: &Filtered, depth: usize) -> Out<()> {
        bs.iter().try_for_each(|(_, b)| match b {
            Bound::X(x) => self.early_x(x, c, depth),
            Bound::T(t) => self.early_t(t, c, depth),
        })
    }

    fn early_over(&mut self, o: &super::super::plan::Over, c: &Filtered, depth: usize) -> Out<()> {
        for w in &o.tables {
            self.early_t(&w.table, c, depth)?;
            w.made.iter().try_for_each(|x| self.early_x(x, c, depth))?;
        }
        o.args.iter().try_for_each(|x| self.early_x(x, c, depth))
    }

    fn early_t(&mut self, t: &T, c: &Filtered, depth: usize) -> Out<()> {
        if depth > DEPTH {
            return Ok(());
        }
        let d = depth.saturating_add(1);
        let all = |r: &mut Self, xs: &[X]| xs.iter().try_for_each(|x| r.early_x(x, c, d));
        match t {
            T::Fixed(..) | T::Made(_) | T::Slot(_) | T::Model(..) | T::Values(..) => Ok(()),
            T::Let(bs, t) => {
                self.early_bounds(bs, c, d)?;
                self.early_t(t, c, d)
            }
            T::Filter(t, _, xs) => {
                all(self, xs)?;
                self.early_t(t, c, d)
            }
            T::Select(t, _, _, xs) | T::Group(t, _, _, xs) => {
                self.early_t(t, c, d)?;
                all(self, xs)
            }
            T::Distinct(t) | T::Numbered(t) | T::First(t, _) | T::Levels(t, _) | T::Leveled(t, ..) => {
                self.early_t(t, c, d)
            }
            T::Window(w, _) => self.early_t(&w.table, c, d),
            T::Instead(ts) => ts.iter().try_for_each(|t| self.early_t(t, c, d)),
            T::Summed(s) => {
                self.early_t(&s.source, c, d)?;
                all(self, &s.by)?;
                all(self, &s.values)
            }
            T::Top(k, t, _, xs) => {
                self.early_x(k, c, d)?;
                self.early_t(t, c, d)?;
                xs.iter().try_for_each(|(x, _)| self.early_x(x, c, d))
            }
            T::Page(p) => {
                self.early_x(&p.take, c, d)?;
                self.early_x(&p.skip, c, d)?;
                self.early_t(&p.table, c, d)?;
                p.keys.iter().try_for_each(|(x, _)| self.early_x(x, c, d))
            }
            T::Shown(t, _) => self.early_t(
                t,
                &Filtered {
                    other: true,
                    ..Filtered::default()
                },
                d,
            ),
            T::Dates(p) => {
                p.of.iter().try_for_each(|t| self.early_t(t, c, d))?;
                all(self, &p.args)
            }
            T::Cross(ts) | T::Set(_, ts, _) => ts.iter().try_for_each(|t| self.early_t(t, c, d)),
            T::Under(_, t) => self.early_t(t, c, d),
            T::Over(o) => self.early_over(o, c, d),
            T::Joined(j) => {
                self.early_t(&j.left.table, c, d)?;
                self.early_t(&j.right.table, c, d)
            }
            T::Each(t, _, u, _) => {
                self.early_t(t, c, d)?;
                self.early_t(u, c, d)
            }
            T::Calc(calc, t) => {
                let inner = self.early_calc(calc, c, d)?;
                self.early_t(t, &inner, d)
            }
            T::Cells(of) => {
                // (in the cells of another table it is refused when it runs: there may be one cell)
                let cells = Filtered {
                    by: of.groups.clone(),
                    ..c.clone()
                };
                of.values.iter().try_for_each(|x| self.early_x(x, &cells, d))
            }
            T::One(xs) => all(self, xs),
        }
    }

    /// What surely filters inside a `CALCULATE`.
    fn early_calc(&mut self, calc: &Calc, c: &Filtered, depth: usize) -> Out<Filtered> {
        let values = calc.set.iter().map(|(.., x, _)| x);
        for x in values.chain(calc.when.iter().map(|(.., x, _)| x)) {
            self.early_x(x, c, depth)?;
        }
        for k in &calc.kept {
            self.early_t(&k.table, c, depth)?;
        }
        let mut now = c.clone();
        for r in &calc.rows {
            let mut cols: Vec<ColId> = r.cols.iter().map(|(_, c)| *c).collect();
            let turned = match r.model {
                Some(t) => {
                    // (and the tables its row leads to)
                    for (x, _) in self.eng.expanded(t) {
                        cols.extend(self.eng.table_cols(x));
                    }
                    self.eng.unique_col(t)?.into_iter().collect()
                }
                None => cols.clone(),
            };
            now.without(|c| cols.contains(&c));
            now.by.extend(turned);
        }
        // (a filter may replace those on the columns of the tables it names)
        let mut tables = Vec::new();
        now.other |= !calc.kept.is_empty() || !calc.selected.is_empty();
        now.other |= !calc
            .same
            .iter()
            .all(|e| self.names_of(&e.written, &mut tables, 0));
        let compared = calc.set.iter().map(|(c, .., keep)| (c, keep));
        for (of, keep) in compared.chain(calc.when.iter().map(|(c, .., keep)| (c, keep))) {
            if !keep {
                tables.push(self.eng.col_table(*of)?);
            }
        }
        if !tables.is_empty() {
            let homes: HashMap<ColId, TabId> = now
                .by
                .iter()
                .chain(&now.when)
                .map(|c| Ok((*c, self.eng.col_table(*c)?)))
                .collect::<Out<_>>()?;
            now.without(|c| homes.get(&c).is_none_or(|t| tables.contains(t)));
        }
        now.when.extend(calc.when.iter().map(|(c, ..)| *c));
        Ok(now)
    }

    /// Adds the tables that the filter `e` names; `false`: it may do more than filter columns of theirs.
    fn names_of(&mut self, e: &Expr, tables: &mut Vec<TabId>, depth: usize) -> bool {
        if depth > DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => match self.eng.table_id(name) {
                Some(t) if !self.env.iter().any(|(n, _)| n.same_name(name)) => {
                    tables.push(t);
                    true
                }
                _ => false,
            },
            Expr::Column {
                table: Some(t),
                variation: None,
                ..
            } => {
                let t = self.eng.table_id(t);
                tables.extend(t);
                t.is_some()
            }
            Expr::Unary { operand, .. } => self.names_of(operand, tables, d),
            Expr::Binary { lhs, rhs, .. } => self.names_of(lhs, tables, d) && self.names_of(rhs, tables, d),
            Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
                items.iter().all(|e| self.names_of(e, tables, d))
            }
            Expr::Call { name, args, .. } => {
                let of_relationships = [
                    "USERELATIONSHIP",
                    "CROSSFILTER",
                    "ALLSELECTED",
                    "ALLCROSSFILTERED",
                    super::super::super::lookup::LOOKED_UP,
                ];
                !of_relationships.iter().any(|f| name.eq_ignore_ascii_case(f))
                    && args.iter().flatten().all(|e| self.names_of(e, tables, d))
            }
            _ => false,
        }
    }
}

impl Filtered {
    fn without(&mut self, gone: impl Fn(ColId) -> bool) {
        self.by.retain(|c| !gone(*c));
        self.when.retain(|c| !gone(*c));
    }
}
