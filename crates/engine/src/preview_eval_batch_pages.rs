//! Lists of the plan by blocks (`docs/dev/batch-evaluation.md`, "Pages and lists"): the first rows of a table and its
//! pages, found by the store before the table's columns are made; the order keys read one after the other, each for the
//! rows that tie on those before; the columns of a few rows, read there alone; and the rows beside a value of
//! their group.
//!
//! Role: select row (fast-path)

use super::super::super::storage::{Quick, VecPlan};
use super::super::super::tuples;
use super::super::cols::some_value;
use super::super::plan::Paged;
use super::cells::First;
use super::*;
use crate::preview::seam;
use crate::preview::sort;
use bicraft_collation::desktop::Bound;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

/// Rows of a table for each one whose columns are read alone, fewest: past that, a column is read whole.
const ROWS_PER_FEW: Seam = seam("batch::pages::ROWS_PER_FEW", 16, 2);
/// Different texts whose order is made whole, rather than looked through for the first ones.
const FEW_TEXTS: Seam = seam("batch::pages::FEW_TEXTS", 1 << 12, 4);

/// The text of a row, `None` for a blank.
type TextAt<'t> = dyn Fn(usize) -> Option<std::borrow::Cow<'t, str>> + Sync + 't;

/// Rows for each one looked at first, fewest, for the others to be left out by where these are.
const LOOKED: Seam = Seam::new("batch::pages::LOOKED", 8).among(&[1, 2, 8]);

/// A number that an amount holds, and so do the sums and products under it.
const SMALL: f64 = 9.0e14;
/// The same of whole numbers and decimal ones, no amount among them: every whole number up to it is a double.
const SMALL_WHOLE: f64 = 9.0e15;

/// The most that a number and what it is made of can be, either side of zero.
#[derive(Clone, Copy)]
struct Most {
    of: f64,
    /// Some of it is an amount.
    amount: bool,
}

impl Most {
    fn is_small(self) -> bool {
        self.of < if self.amount { SMALL } else { SMALL_WHOLE }
    }
}

/// Most rows whose texts are looked at to know whether they come back.
const REPEATED: usize = 1 << 16;

/// What a list is ordered by, as a column of its rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Column(usize),
    /// A column of the model that the rows of a table lead to.
    Related(ColId),
}

type Keys = Vec<(By, bool)>;

/// The order that the cells of a grouping are asked in, by their columns, and how many.
pub(super) type Asked<'k> = (&'k [(usize, bool)], usize);

/// The rows wanted of a list: `take` after the first `skip`.
#[derive(Clone, Copy)]
struct Page {
    skip: usize,
    take: usize,
    /// Rows that tie on every key come in the order of the table, or (`true`) the other way round, and those alone that the page has
    /// are wanted, with a few after. `None`: all of them.
    ties: Option<bool>,
}

/// The rows of a list that hold those wanted, how many are before them, and whether some that tie with the last ones were left out.
type Held = Option<(Tables, usize, bool)>;

impl Run<'_, '_, '_> {
    /// The rows of `src` that hold the first ones by `keys`, for the one table of `f`: found from the rows it is made
    /// of, so that what makes its columns does it for these alone. `None`: the whole table is made.
    pub(super) fn first_held(
        &mut self,
        k: &X,
        src: &T,
        own: Rows,
        keys: &[(X, bool)],
        f: &Rc<Frame>,
    ) -> Out<Option<Tables>> {
        let Some(keys) = columns(own, keys) else {
            return Ok(None);
        };
        if f.n != 1 || !self.listing(src, 0) {
            return Ok(None);
        }
        let Some(take) = self.asked_first(k, f)?.filter(|take| *take > 0) else {
            return Ok(None);
        };
        let page = Page {
            skip: 0,
            take,
            ties: None,
        };
        Ok(self.held(src, f, &keys, page, 0)?.map(|(t, ..)| t))
    }

    /// The rows of the table of `p` that hold its page, for the one row of `f`, and how many are before them: as
    /// [`Run::first_held`] finds them. `None`: the whole table is made.
    pub(super) fn page_held(
        &mut self,
        p: &Paged,
        (take, skip, ties): (&Column, &Column, Option<bool>),
        f: &Rc<Frame>,
    ) -> Out<Held> {
        let (Some(keys), 1, false) = (columns(p.rows, &p.keys), f.n, p.tied) else {
            return Ok(None);
        };
        let page = Page {
            skip: rows_asked(skip, 0),
            take: rows_asked(take, 0),
            ties,
        };
        if keys.is_empty() || page.take == 0 || !self.listing(&p.table, 0) {
            return Ok(None);
        }
        self.held(&p.table, f, &keys, page, 0)
    }

    /// Whether the rows of `t` are those of a table of the model, columns made and conditions apart: none of its rows is read to
    /// know, the values of its columns at most.
    fn listing(&mut self, t: &T, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return false;
        };
        match t {
            T::Model(_, false) => true,
            T::Slot(_) if self.hidden_are_there() => false,
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(super::Held::Later(at, t, _)) => at.n == 1 && self.listing(&t, d),
                _ => false,
            },
            T::Calc(_, t) | T::Let(_, t) => self.listing(t, d),
            T::Select(t, own, _, xs) => {
                xs.iter()
                    .all(|x| certain(x) || self.most_of(x, *own, t, 0).is_some_and(Most::is_small))
                    && self.listing(t, d)
            }
            T::Filter(t, own, tests) => self.of_model(t, d) || self.grouping_kept(t, *own, tests, d),
            T::Top(_, t, _, keys) => !keys.is_empty() && self.listing(t, d),
            T::Cells(c) => !c.groups.is_empty(),
            _ => false,
        }
    }

    /// The table of the model whose rows, each with its columns, `t` is.
    fn home_of(&self, t: &T, depth: usize) -> Option<TabId> {
        let d = depth.checked_add(1).filter(|d| *d < 64)?;
        match t {
            T::Model(t, false) => Some(*t),
            T::Slot(s) => match self.slots.get(*s).and_then(Option::as_ref) {
                Some(super::Held::Later(at, t, _)) if at.n == 1 => self.home_of(t, d),
                _ => None,
            },
            T::Calc(_, t) | T::Let(_, t) | T::Filter(t, ..) => self.home_of(t, d),
            _ => None,
        }
    }

    /// The most that the number `x` of a row of `t` can be, and what it is made of, as the values of its columns tell it: no error
    /// is hidden in the rows that are not computed where that is small. `None`: not told so.
    fn most_of(&mut self, x: &X, own: Rows, t: &T, depth: usize) -> Option<Most> {
        let d = depth.checked_add(1).filter(|d| *d < 16)?;
        match x {
            X::Const(V::Num(x)) => Some(Most {
                of: x.abs(),
                amount: false,
            }),
            X::Row(rows, i) if *rows == own => {
                let home = self.home_of(t, 0)?;
                let c = self.eng.value_cols(home).get(*i).copied()?;
                if !self.eng.col(c).ok()?.only_numbers() {
                    return None;
                }
                let d = self.eng.col(c).ok()?;
                let (amount, ..) = d.kinds();
                if let Some(of) = d.extent() {
                    return Some(Most { of, amount });
                }
                let d = self.dict(c).ok()?;
                let (xs, _) = doubles(d.all(), d.len())?;
                let of = xs.into_iter().fold(0f64, |m, x| {
                    if x.is_finite() {
                        m.max(x.abs())
                    } else {
                        f64::INFINITY
                    }
                });
                Some(Most { of, amount })
            }
            X::Cmp(op @ ("+" | "-" | "*"), _, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (self.most_of(a, own, t, d)?, self.most_of(b, own, t, d)?);
                let made = if *op == "*" { a.of * b.of } else { a.of + b.of };
                Some(Most {
                    // (a large number made smaller was large)
                    of: made.max(a.of).max(b.of),
                    amount: a.amount || b.amount,
                })
            }
            _ => None,
        }
    }

    /// Whether the rows of `t` are a table's own, each with its columns.
    fn of_model(&self, t: &T, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return false;
        };
        match t {
            T::Model(_, false) => true,
            T::Slot(s) => match self.slots.get(*s).and_then(Option::as_ref) {
                Some(super::Held::Later(at, t, _)) => at.n == 1 && self.of_model(t, d),
                _ => false,
            },
            T::Calc(_, t) | T::Let(_, t) | T::Filter(t, ..) => self.of_model(t, d),
            _ => false,
        }
    }

    /// How many columns `t` has, for the tables [`Run::listing`] knows.
    fn width_of(&self, t: &T, depth: usize) -> Option<usize> {
        let d = depth.checked_add(1).filter(|d| *d < 64)?;
        match t {
            T::Model(t, _) => Some(self.eng.value_cols(*t).len()),
            T::Slot(s) => match self.slots.get(*s).and_then(Option::as_ref) {
                Some(super::Held::Later(_, t, _)) => self.width_of(t, d),
                _ => None,
            },
            T::Calc(_, t) | T::Let(_, t) | T::Filter(t, ..) | T::Top(_, t, ..) => self.width_of(t, d),
            T::Select(t, _, true, xs) => self.width_of(t, d)?.checked_add(xs.len()),
            T::Select(_, _, false, xs) => Some(xs.len()),
            T::Cells(c) => Some(
                c.groups
                    .len()
                    .saturating_add(c.flags.len())
                    .saturating_add(c.values.len()),
            ),
            _ => None,
        }
    }

    /// The rows of `t`, a table [`Run::listing`] knows, that hold those of `page` by `keys`.
    fn held(&mut self, t: &T, f: &Rc<Frame>, keys: &Keys, page: Page, depth: usize) -> Out<Held> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return Ok(None);
        };
        match t {
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(super::Held::Later(at, t, there)) => {
                    self.as_defined(&there, |r| r.held(&t, &at, keys, page, d))
                }
                _ => Ok(None),
            },
            T::Let(bs, t) => match self.bind(bs, f)? {
                None => self.held(t, f, keys, page, d),
                Some(_) => Ok(None),
            },
            T::Calc(c, t) => match self.calculated_t(c, t, f)? {
                (inner, None) => self.held(t, &inner, keys, page, d),
                _ => Ok(None),
            },
            T::Select(src, own, keeps, xs) => {
                let kept = if *keeps { self.width_of(src, 0) } else { Some(0) };
                let Some(inner) = kept.and_then(|kept| beneath(keys, *own, kept, xs)) else {
                    return Ok(None);
                };
                let Some((t, before, more)) = self.held(src, f, &inner, page, d)? else {
                    return Ok(None);
                };
                Ok(Some((self.selected(t, *own, *keeps, xs, f)?, before, more)))
            }
            T::Top(k, src, own, inner) => {
                // the last rows of the first ones: a page of the list, when the order is the opposite one
                let Some(order) = columns(*own, inner) else {
                    return Ok(None);
                };
                let opposite = keys.len() <= order.len()
                    && keys.iter().zip(&order).all(|((a, x), (b, y))| a == b && x != y);
                if !opposite || page.skip != 0 {
                    return Ok(None);
                }
                let Some(upto) = self.asked_first(k, f)?.filter(|upto| *upto > 0) else {
                    return Ok(None);
                };
                let leading: Keys = order.iter().take(keys.len()).copied().collect();
                let wanted = Page {
                    skip: upto.saturating_sub(page.take),
                    take: page.take.min(upto),
                    ties: None,
                };
                let Some((t, before, _)) = self.held(src, f, &leading, wanted, d)? else {
                    return Ok(None);
                };
                let left = upto.saturating_sub(before);
                Ok(Some((self.topped(t, *own, (k, Some(left)), inner, f)?, 0, false)))
            }
            T::Cells(c) => {
                let of = |(k, desc): &(By, bool)| match k {
                    By::Column(i) => Some((*i, *desc)),
                    By::Related(_) => None,
                };
                let Some(order) = keys.iter().map(of).collect::<Option<Vec<_>>>() else {
                    return Ok(None);
                };
                let first = First {
                    keys: &order,
                    take: page.skip.saturating_add(page.take),
                    kept: None,
                };
                let (rel, err) = self.cells_first(c, first, f)?;
                let made = Tables {
                    err,
                    ..Tables::one(rel)
                };
                Ok(Some((made, 0, false)))
            }
            T::Model(home, false) => {
                let plain = f.n == 1 && f.ctx.alike();
                let Some(cols) = self.of_table(*home, keys).filter(|_| plain) else {
                    return Ok(None);
                };
                let base = Rc::clone(&f.ctx);
                let wanted = (page.skip, page.take, page.ties);
                let found = self.eng.rows_in_order(*home, (&base.base, None), &cols, wanted)?;
                Ok(found.map(|(rows, before, more)| (one_table(*home, rows), before, more)))
            }
            T::Filter(src, own, tests) if self.grouping_kept(src, *own, tests, 0) => {
                self.first_kept(src, (*own, tests), f, keys, page, d)
            }
            T::Filter(src, own, tests) => {
                // (conditions the store judges by value: it finds the rows without listing those they keep)
                let (g, taken) = self.kept_by_codes(src, *own, tests, f)?;
                if taken > 0 && taken == tests.len() {
                    return self.held(src, &g, keys, page, d);
                }
                let t = self.table(t, f)?;
                let one = t.count == 1 && t.err.is_none();
                let Some((home, Some(rows))) = t.rel.model.clone().filter(|_| one) else {
                    // (every row is kept: the rows are the table's; or it is an error)
                    return Ok(Some((t, 0, false)));
                };
                let Some(cols) = self.of_table(home, keys) else {
                    return Ok(Some((t, 0, false)));
                };
                let base = Rc::clone(&f.ctx);
                let wanted = (page.skip, page.take, page.ties);
                let found = self
                    .eng
                    .rows_in_order(home, (&base.base, Some(&rows)), &cols, wanted)?;
                Ok(Some(match found {
                    Some((rows, before, more)) => (one_table(home, rows), before, more),
                    None => (t, 0, false),
                }))
            }
            _ => Ok(None),
        }
    }

    /// Whether `t` is a grouping without subtotals of whose rows the conditions `tests` compare the values with numbers: none of them
    /// is an error where the values are numbers.
    fn grouping_kept(&self, t: &T, own: Rows, tests: &[X], depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return false;
        };
        match t {
            T::Slot(s) => match self.slots.get(*s).and_then(Option::as_ref) {
                Some(super::Held::Later(at, t, _)) => at.n == 1 && self.grouping_kept(t, own, tests, d),
                _ => false,
            },
            T::Cells(c) => {
                c.alone()
                    && !c.groups.is_empty()
                    && tests.iter().all(|x| compares_values(x, own, c.groups.len(), 0))
            }
            _ => false,
        }
    }

    /// [`Run::held`] of the rows that conditions keep of a grouping ([`Run::grouping_kept`]).
    fn first_kept(
        &mut self,
        t: &T,
        (own, tests): (Rows, &[X]),
        f: &Rc<Frame>,
        keys: &Keys,
        page: Page,
        depth: usize,
    ) -> Out<Held> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return Ok(None);
        };
        let c = match t {
            T::Slot(s) => {
                return match self.slots.get(*s).cloned().flatten() {
                    Some(super::Held::Later(at, t, there)) => {
                        self.as_defined(&there, |r| r.first_kept(&t, (own, tests), &at, keys, page, d))
                    }
                    _ => Ok(None),
                };
            }
            T::Cells(c) => c,
            _ => return Ok(None),
        };
        let of = |(k, desc): &(By, bool)| match k {
            By::Column(i) => Some((*i, *desc)),
            By::Related(_) => None,
        };
        let Some(order) = keys.iter().map(of).collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let first = First {
            keys: &order,
            take: page.skip.saturating_add(page.take),
            kept: Some((own, tests)),
        };
        match self.cells(c, Some(first), f) {
            Err(Stop::Refused(cells::WHOLE)) => Ok(None),
            made => {
                let (rel, err) = made?;
                let made = Tables {
                    err,
                    ..Tables::one(rel)
                };
                Ok(Some((made, 0, false)))
            }
        }
    }

    /// The columns `keys` are of the rows of the table `t`.
    fn of_table(&self, t: TabId, keys: &Keys) -> Option<Vec<(ColId, bool)>> {
        let own = self.eng.value_cols(t);
        let of = |(k, desc): &(By, bool)| match k {
            By::Column(i) => own.get(*i).map(|c| (*c, *desc)),
            By::Related(c) => Some((*c, *desc)),
        };
        keys.iter().map(of).collect()
    }

    /// The first rows of each table of `t` by `keys`: as many as `k` says for each, or `left`.
    pub(super) fn topped(
        &mut self,
        t: Tables,
        own: Rows,
        (k, left): (&X, Option<usize>),
        keys: &[(X, bool)],
        f: &Rc<Frame>,
    ) -> Out<Tables> {
        let needs = self.outer(own, |r, n| {
            r.needs_x(k, &HashSet::new(), n);
            keys.iter().for_each(|(x, _)| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened(t, own, f, &needs)?;
        let mut cols = Vec::with_capacity(keys.len());
        let mut failing = None;
        for (x, desc) in keys {
            let (c, err) = self.scalar(x, &inner)?.split();
            failing = either(failing, err);
            cols.push((c, *desc));
        }
        // (how many each table is asked for, the tables being those of the rows that ask)
        let (take, not) = match left {
            Some(left) => (vec![left; t.count], None),
            None => {
                let (asked, not) = self.asked_rows(k, f)?;
                let take = (0..t.count).map(|i| rows_asked(&asked, i));
                (take.collect(), not)
            }
        };
        // (how many first, then the table, then its keys, unless none of its rows is wanted)
        let cells = |i: usize| if t.count == 1 { 0 } else { place(&t.cell, i) };
        let wanted = |i: usize| match take.get(cells(i)) {
            Some(1..) => cells(i),
            _ => usize::MAX,
        };
        let keys = failing.and_then(|e| t.order.firsts(&e, t.count, wanted));
        let each: Vec<u32> = (0..t.count).map(row_number).collect();
        let not = not.and_then(|e| e.at(&each));
        let err = either(either(not, t.err.clone()), keys);
        let (rows, order) = if t.count == 1 {
            let rows = self.first_of_all(&cols, t.rel.n, take.first().copied().unwrap_or(0))?;
            // (the places of the rows kept alone: those of every text of a column are no part of the answer)
            let few = cols.into_iter().map(|(c, desc)| (c.at(&rows), desc)).collect();
            let rows = Some(Arc::new(rows));
            let n = rows.as_ref().map_or(0, |r| r.len());
            let order = Order::by_values(few, n, self.known.lang, &t.order.at(&rows));
            (rows, order)
        } else {
            let mut order = Vec::with_capacity(cols.len());
            for (c, desc) in &cols {
                order.push(self.order(c, t.rel.n, *desc, BlankAt::First)?);
            }
            let rows = Some(Arc::new(self.first(&t.cell, t.rel.n, t.count, &order, &take)?));
            let order = Order::Keys(Arc::new(order), Arc::new(t.order.clone())).at(&rows);
            (rows, order)
        };
        let rel = self.rel_at(&t.rel, &rows)?;
        Ok(Tables {
            cell: tables::through_cells(&t.cell, &rows),
            rel,
            err,
            order,
            ..t
        })
    }

    /// How many rows `k` asks for in each row of `f`, a number, and its errors.
    pub(super) fn asked_rows(&mut self, k: &X, f: &Rc<Frame>) -> Out<(Column, Option<Errors>)> {
        let k = self.scalar(k, f)?;
        let number: Kernel = Arc::new(|v| Ok(V::Num(super::super::super::num(v.get(0)?)?.unwrap_or(0.0))));
        Ok(self.applied(&[&k], &number, f.n)?.split())
    }

    /// How many rows `k` asks for in the one row of `f`; `None`: an error.
    fn asked_first(&mut self, k: &X, f: &Rc<Frame>) -> Out<Option<usize>> {
        let (asked, not) = self.asked_rows(k, f)?;
        Ok(not.is_none().then(|| rows_asked(&asked, 0)))
    }

    /// Of the cells `cells`, whose groups are `cols` and values `xs`, those among the first `take` by `keys`, columns
    /// of the grouping: the values they are ordered by are made for all of them, the others for these alone. `None`:
    /// a cell may be left out for its blanks, or an error is among the values, made or not.
    pub(super) fn first_cells(
        &mut self,
        cols: &[Column],
        xs: &[X],
        keys: &[(usize, bool)],
        take: usize,
        cells: &Rc<Frame>,
    ) -> Out<Option<Rel>> {
        let n = cells.n;
        if take.saturating_mul(2) >= n {
            return Ok(None);
        }
        for x in xs {
            match named(x) {
                X::Agg(agg, c) if self.sure(*agg, *c)? => {}
                _ => return Ok(None),
            }
        }
        let mut order = Vec::with_capacity(keys.len());
        let mut made: Vec<Option<Column>> = vec![None; xs.len()];
        for (i, desc) in keys {
            let c = match i.checked_sub(cols.len()) {
                None => cols.get(*i).cloned(),
                Some(v) => {
                    let Some(x) = xs.get(v) else { return Ok(None) };
                    let c = self.scalar(x, cells)?;
                    if c.fails() {
                        return Ok(None);
                    }
                    if let Some(slot) = made.get_mut(v) {
                        *slot = Some(c.clone());
                    }
                    Some(c)
                }
            };
            let Some(c) = c else { return Ok(None) };
            order.push((c, *desc));
        }
        let known: Vec<Column> = made.iter().flatten().cloned().collect();
        if known.is_empty() {
            return Ok(None);
        }
        let rows = Some(Arc::new(self.first_of_all(&order, n, take)?));
        let few = rows.as_ref().map_or(n, |r| r.len());
        // (a cell without a value is none of the grouping's: none may be among the first ones)
        let shown = known.iter().map(|c| self.at(c, &rows)).collect::<Out<Vec<_>>>()?;
        if some_value(&shown.iter().collect::<Vec<_>>(), few)
            .is_some_and(|c| (0..few).any(|i| !matches!(*c.get(i), V::Bool(true))))
        {
            return Ok(None);
        }
        let some = Frame::new(few, Some((Rc::clone(cells), rows.clone())), Rc::clone(&cells.ctx));
        let mut out = Vec::with_capacity(cols.len().saturating_add(xs.len()));
        for c in cols {
            out.push(self.at(c, &rows)?);
        }
        for (x, c) in xs.iter().zip(made) {
            let c = match c {
                Some(c) => self.at(&c, &rows)?,
                None => self.scalar(x, &some)?,
            };
            if c.fails() {
                return Ok(None);
            }
            out.push(c);
        }
        Ok(Some(Rel {
            n: few,
            cols: out,
            model: None,
        }))
    }

    /// The type of a column of the model.
    pub(in super::super) fn type_of(&self, c: ColId) -> Option<DataType> {
        self.eng.col_type(c)
    }

    /// The rows of `rel` among which are the first `take` by the columns `keys` (`true`: from the largest), in the order they have in it: what puts them
    /// in the order of the answer leaves out those that tie past the last. `typed`: the columns whose type is known, not told by their values.
    /// `None`: the type of another, or the order of these, may be told by the rows left out.
    pub(in super::super) fn shown_of(
        &mut self,
        rel: &Rel,
        keys: &[(usize, bool)],
        take: usize,
        typed: &[bool],
    ) -> Out<Option<Rel>> {
        if rel.model.is_some() || rel.cols.iter().any(Column::fails) {
            return Ok(None);
        }
        let mut order = Vec::with_capacity(keys.len());
        for (i, desc) in keys {
            let Some(c) = rel.cols.get(*i) else {
                return Ok(None);
            };
            let ordered = match &c.data {
                Data::Coded(Dict::Model(..), _) | Data::Units(..) | Data::Wholes(..) => true,
                Data::Nums(..) => !holds_nan(c),
                _ => false,
            };
            if !ordered {
                return Ok(None);
            }
            order.push((c.clone(), *desc));
        }
        let rows = match order.is_empty() {
            true => (0..take.min(rel.n)).map(row_number).collect(),
            false => self.first_of_all(&order, rel.n, take)?,
        };
        let few = self.rel_at(rel, &Some(Arc::new(rows)))?;
        for (i, c) in few.cols.iter().enumerate() {
            // (values of one type, of which one at least is shown, or none is anywhere)
            let one = matches!(c.data, Data::Nums(..) | Data::Units(..) | Data::Flags(_));
            let known = typed.get(i) == Some(&true) || matches!(c.data, Data::Const(_));
            if !(known || one && (0..few.n).any(|r| !c.get(r).is_blank())) {
                return Ok(None);
            }
        }
        Ok(Some(few))
    }

    /// The rows of `n` that are among the first `take` by `keys`, with those that tie with the last one: a key is read
    /// for the rows alone that tie on those before it.
    pub(super) fn first_of_all(&mut self, keys: &[(Column, bool)], n: usize, take: usize) -> Out<Vec<u32>> {
        if take == 0 {
            return Ok(Vec::new());
        }
        let mut out: Vec<u32> = Vec::new();
        // (none yet: every row)
        let mut tied: Option<Vec<u32>> = None;
        let mut left = take;
        for (c, desc) in keys {
            let len = tied.as_ref().map_or(n, Vec::len);
            if len <= left {
                break;
            }
            let (before, ties) = self.cut(c, *desc, (tied.as_deref(), len), left)?;
            left = left.saturating_sub(before.len());
            out.extend(before);
            tied = Some(ties);
        }
        match tied {
            None => return Ok(pool::table(n, row_number)),
            Some(ties) => out.extend(ties),
        }
        pool::sort(&mut out);
        Ok(out)
    }

    /// Of the `len` rows `rows` (none: all), those before the `take`-th by `c`, and those that tie with it.
    fn cut(
        &mut self,
        c: &Column,
        desc: bool,
        (rows, len): (Option<&[u32]>, usize),
        take: usize,
    ) -> Out<(Vec<u32>, Vec<u32>)> {
        let row = |i: usize| match rows {
            Some(rows) => rows.get(i).copied().unwrap_or(u32::MAX),
            None => row_number(i),
        };
        if let Some(found) = self.first_texts(c, desc, len, take, &|i| row(i) as usize) {
            return Ok(found);
        }
        let own;
        let c = match rows {
            None => {
                own = few_values(c, len);
                &own
            }
            Some(rows) => {
                self.step(rows.len(), rows.len().saturating_mul(8))?;
                own = few_values(&c.at(rows), rows.len());
                &own
            }
        };
        let places = self.order(c, len, desc, BlankAt::First)?;
        let place = |i: usize| places.get(i).copied().unwrap_or(u64::MAX);
        // the place of the last row wanted, from the first ones of each part
        let part = |p: usize| {
            let from = p.saturating_mul(TASK.get());
            let mut of: Vec<u64> = places
                .get(from..from.saturating_add(TASK.get()).min(len))
                .unwrap_or(&[])
                .to_vec();
            if take < of.len() {
                of.select_nth_unstable(take.saturating_sub(1));
                of.truncate(take);
            }
            of
        };
        let parts = len.div_ceil(TASK.get());
        let mut firsts: Vec<u64> = pool::joined(
            pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect::<Vec<Vec<u64>>>()),
        );
        let at = take.saturating_sub(1).min(firsts.len().saturating_sub(1));
        if firsts.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let last = *firsts.select_nth_unstable(at).1;
        let part = |p: usize| {
            let from = p.saturating_mul(TASK.get());
            let (mut before, mut ties) = (Vec::new(), Vec::new());
            for i in from..from.saturating_add(TASK.get()).min(len) {
                match place(i).cmp(&last) {
                    std::cmp::Ordering::Less => before.push(row(i)),
                    std::cmp::Ordering::Equal => ties.push(row(i)),
                    std::cmp::Ordering::Greater => {}
                }
            }
            (before, ties)
        };
        let made: Vec<(Vec<u32>, Vec<u32>)> =
            pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
        let (before, ties): (Vec<_>, Vec<_>) = made.into_iter().unzip();
        Ok((pool::joined(before), pool::joined(ties)))
    }

    /// [`Run::cut`] by a column of many texts, whose order is not made for the few that are wanted. `None`: other
    /// values, or as many wanted as there are.
    fn first_texts(
        &self,
        c: &Column,
        desc: bool,
        len: usize,
        take: usize,
        row: &(dyn Fn(usize) -> usize + Sync),
    ) -> Option<(Vec<u32>, Vec<u32>)> {
        let Data::Coded(d, codes) = &c.data else {
            return None;
        };
        if d.len() < FEW_TEXTS.get() || !d.of_texts() {
            return None;
        }
        let lang = self.known.lang;
        let key = |i: usize| {
            let t = d.text(codes.get(row(i)).copied().unwrap_or(0))?;
            Some(lang.sort_key_without_case(&t))
        };
        let by = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| if desc { b.cmp(a) } else { a.cmp(b) };
        // (the cells of a member are many rows of one text)
        let code = |i: usize| codes.get(row(i)).copied().unwrap_or(0);
        let mut met: Vec<u32> = (0..len.min(REPEATED)).map(code).collect();
        met.sort_unstable();
        met.dedup();
        if len <= REPEATED && met.len().saturating_mul(2) <= len {
            let key = |code: &u32| d.text(*code).map(|t| lang.sort_key_without_case(&t));
            let mut keyed: Vec<(Option<Vec<u8>>, usize)> = met.iter().map(key).zip(0..).collect();
            keyed.sort_unstable_by(|a, b| by(&a.0, &b.0));
            // (the place of each text, one for those that tie, and the rows of each place)
            let (mut places, mut place) = (vec![0usize; met.len()], 0usize);
            let mut before: Option<&Option<Vec<u8>>> = None;
            for (k, i) in &keyed {
                place = place.saturating_add(usize::from(before.is_some_and(|b| b != k)));
                before = Some(k);
                if let Some(p) = places.get_mut(*i) {
                    *p = place;
                }
            }
            let mut rows: Vec<Vec<u32>> = vec![Vec::new(); place.saturating_add(1)];
            for i in 0..len {
                let at = met.binary_search(&code(i)).ok().and_then(|at| places.get(at));
                if let Some(of) = at.and_then(|p| rows.get_mut(*p)) {
                    of.push(row_number(row(i)));
                }
            }
            let mut before = Vec::new();
            for of in rows {
                if before.len().saturating_add(of.len()) >= take {
                    return Some((before, of));
                }
                before.extend(of);
            }
            return Some((before, Vec::new()));
        }
        let text = |i: usize| d.text(codes.get(row(i)).copied().unwrap_or(0));
        let some = self.not_past(len, take, (&key, &text), desc);
        let found = match &some {
            Some(some) => {
                let at = |k: usize| some.get(k).map_or(usize::MAX, |i| *i as usize);
                match sort::first(some.len(), take, |k| key(at(k)), by) {
                    Some(found) => found.into_iter().map(at).collect(),
                    // (few are left: those that tie with the last one wanted are among them)
                    None => {
                        let mut all: Vec<(Option<Vec<u8>>, usize)> =
                            some.iter().map(|i| (key(*i as usize), *i as usize)).collect();
                        all.sort_by(|a, b| by(&a.0, &b.0));
                        let last = all.get(take.checked_sub(1)?)?.0.clone();
                        all.truncate(all.partition_point(|(k, _)| by(k, &last).is_le()));
                        let mut found: Vec<usize> = all.into_iter().map(|(_, i)| i).collect();
                        found.sort_unstable();
                        found
                    }
                }
            }
            None => sort::first(len, take, key, by)?,
        };
        let keys: Vec<Option<Vec<u8>>> = found.iter().map(|i| key(*i)).collect();
        // (more than one of the last place: the greatest key of those found is the last row's wanted)
        let last = keys.iter().max_by(|a, b| by(a, b))?.clone();
        let (mut before, mut ties) = (Vec::new(), Vec::new());
        for (i, k) in found.iter().zip(&keys) {
            let side = if *k == last { &mut ties } else { &mut before };
            side.push(row_number(row(*i)));
        }
        Some((before, ties))
    }

    /// The rows of `len` whose text is not after the `take`-th of some of them: the first `take` are there, and those that tie
    /// with the last one. A text is left out by its first letters, without a key. `None`: they are few, or too many are left.
    fn not_past(
        &self,
        len: usize,
        take: usize,
        (key, text): (&dyn Fn(usize) -> Option<Vec<u8>>, &TextAt<'_>),
        desc: bool,
    ) -> Option<Vec<u32>> {
        // (of `n` rows, about `take * n / some` are left when `some` were looked at: as many as these)
        let some = take.checked_mul(len)?.isqrt();
        if take == 0 || some.checked_mul(LOOKED.get())? > len {
            return None;
        }
        let step = len / some.max(1);
        let mut met: Vec<(Option<Vec<u8>>, usize)> = (0..some)
            .map(|k| k.saturating_mul(step))
            .map(|i| (key(i), i))
            .collect();
        let by = |a: &(Option<Vec<u8>>, usize), b: &(Option<Vec<u8>>, usize)| match desc {
            true => b.0.cmp(&a.0),
            false => a.0.cmp(&b.0),
        };
        let at = take.checked_sub(1).filter(|at| *at < met.len())?;
        let last = met.select_nth_unstable_by(at, by).1.1;
        // (a blank is before every text)
        let bound = Bound::new(self.known.lang, &text(last)?);
        let part = |p: usize| {
            let from = p.saturating_mul(TASK.get());
            let stays = |i: &usize| match (text(*i), desc) {
                (Some(t), false) => bound.place_of(&t).is_le(),
                (Some(t), true) => bound.place_of(&t).is_ge(),
                (None, _) => !desc,
            };
            let rows = from..from.saturating_add(TASK.get()).min(len);
            rows.filter(stays).map(row_number).collect::<Vec<u32>>()
        };
        let left = pool::joined(pool::map(len.div_ceil(TASK.get()), part)?);
        (left.len() <= len / 2).then_some(left)
    }

    // --- a few rows --------------------------------------------------------------------------

    /// The codes of the column `c` in the rows `rows` of its table, read there alone when they are few and the
    /// column is not at hand whole.
    pub(super) fn few_codes(&mut self, t: TabId, c: ColId, rows: &Map) -> Out<Option<Codes>> {
        let Some(rows) = rows else { return Ok(None) };
        if self.codes.contains_key(&c) || rows.len().saturating_mul(ROWS_PER_FEW.get()) > self.eng.rows(t)? {
            return Ok(None);
        }
        let same = |(of, at, _): &&(ColId, Codes, Codes)| *of == c && Arc::ptr_eq(at, rows);
        if let Some((.., made)) = self.few.iter().find(same) {
            return Ok(Some(Arc::clone(made)));
        }
        let found = self.eng.codes_of_rows((t, rows), c, false, &FCtx::default())?;
        let Some(tuples::Held::Codes { codes, .. }) = found else {
            return Ok(None);
        };
        self.step(rows.len(), rows.len().saturating_mul(4))?;
        remember(&mut self.few, (c, Arc::clone(rows), Arc::clone(&codes)));
        Ok(Some(codes))
    }

    // --- aggregations ------------------------------------------------------------------------

    /// Whether `agg(c)` is never an error, whatever the rows: amounts may add up to more than an amount holds.
    pub(super) fn sure(&mut self, agg: Agg, c: ColId) -> Out<bool> {
        Ok(agg != Agg::Sum
            || self.eng.adds_exactly_as_read(c) == Some(true)
            || !self.eng.col(c)?.kinds().0
            || self.adds_exactly(c)?)
    }

    /// Whether the sums of `c` over any rows are exact, and none overflows: told once for a column.
    pub(super) fn adds_exactly(&mut self, c: ColId) -> Out<bool> {
        if let Some((_, exact)) = self.summed.iter().find(|(of, _)| *of == c) {
            return Ok(*exact);
        }
        let exact = self.eng.adds_exactly(c)?;
        self.summed.push((c, exact));
        Ok(exact)
    }

    /// [`Run::aggregate_where`] where each row of the facts is seen from one row of `f` at most, and the conditions
    /// compare one of their own columns of numbers: the limits of each group first, then one pass over the rows.
    pub(super) fn beside_limits(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Option<Column>> {
        let ctx = Rc::clone(&f.ctx);
        let t = self.eng.col_table(c)?;
        let Some(on) = ctx.when.first().map(|w| w.col) else {
            return Ok(None);
        };
        // (rows and lists of values are no limits)
        let more = !(ctx.among.is_empty() && ctx.rowed.is_empty());
        if more
            || self.eng.col_table(on)? != t
            || ctx
                .when
                .iter()
                .any(|w| w.col != on || !matches!(w.op, "<" | "<=" | ">" | ">="))
        {
            return Ok(None);
        }
        let tests: Vec<&When> = ctx.when.iter().collect();
        let Some(mut limits) = self.limits(&tests, f)? else {
            return Ok(None);
        };
        if let Some(b) = self.blind(f, t)? {
            let none = (f64::INFINITY, f64::NEG_INFINITY);
            let blind = limits.iter_mut().zip(b).filter(|(_, b)| *b);
            blind.for_each(|(l, _)| *l = none);
        }
        let (cols, codes): (Vec<ColId>, Vec<Codes>) = self.reaching(f, t)?.into_iter().unzip();
        let made = self
            .eng
            .aggregate_beside((agg, c), &ctx.base, (&cols, &codes), on, &limits);
        let made = match made {
            Ok(made) => made,
            // (a group's error is that of its rows, which are read one by one then)
            Err(e) => {
                carried(e)?;
                return Ok(None);
            }
        };
        Ok(made.map(|v| built(v.len(), |i| Ok(v.get(i).cloned().unwrap_or(V::Blank)))))
    }
}

/// How many rows the number `k` of row `i` asks `TOPN` for; 0: none.
pub(super) fn rows_asked(k: &Column, i: usize) -> usize {
    match *k.get(i) {
        V::Num(x) if x >= 1.0 => x.min(1.0e12) as usize,
        _ => 0,
    }
}

/// What a measure is, its name aside.
pub(super) fn named(mut x: &X) -> &X {
    while let X::Named(_, of) = x {
        x = of;
    }
    x
}

/// The values of `plan` for `combos` as an array; `None`: a scan that holds something else, or a value that is no
/// number of one kind.
pub(super) fn numbers_of(plan: &VecPlan, combos: &Combos) -> Option<Column> {
    let n = combos.len();
    let (width, codes): (usize, &[u32]) = (combos.width, &combos.codes);
    let listed = plan.listed(combos.numbers.as_ref());
    let group = |i: usize| match listed {
        Some(groups) => groups.get(i).map(|g| *g as usize),
        None => {
            let from = i.checked_mul(width)?;
            plan.group_of(codes.get(from..from.checked_add(width)?)?)
        }
    };
    let others = std::sync::atomic::AtomicBool::new(false);
    let blanks = std::sync::atomic::AtomicBool::new(false);
    let note = |of: &std::sync::atomic::AtomicBool| {
        if !of.load(std::sync::atomic::Ordering::Relaxed) {
            of.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    // (a whole number that a double may not hold: all are made again as they are)
    let wide = std::sync::atomic::AtomicBool::new(false);
    let read = |i: usize| {
        let g = group(i);
        plan.quick(g).or_else(|| plan.counted(g))
    };
    let first = (0..n).map(read).find(|q| !matches!(q, Some(Quick::Blank)));
    let data = match first {
        None => Data::Const(V::Blank),
        Some(Some(Quick::Cur(_))) => Data::Units(
            Arc::new(pool::table(n, |i| match read(i) {
                Some(Quick::Cur(n)) => n,
                Some(Quick::Blank) => {
                    note(&blanks);
                    0
                }
                _ => {
                    note(&others);
                    0
                }
            })),
            None,
        ),
        _ => Data::Nums(
            false,
            Arc::new(pool::table(n, |i| match read(i) {
                Some(Quick::Whole(n)) if whole::is_small(n) => n as f64,
                Some(Quick::Whole(_)) => {
                    note(&wide);
                    0.0
                }
                Some(Quick::Num(x)) if !whole::is_past(x) => x,
                Some(Quick::Blank) => {
                    note(&blanks);
                    0.0
                }
                _ => {
                    note(&others);
                    0.0
                }
            })),
            None,
        ),
    };
    let data = match wide.into_inner() {
        false => data,
        true => Data::Wholes(
            Arc::new(pool::table(n, |i| match read(i) {
                Some(Quick::Whole(n)) => n,
                Some(Quick::Blank) => 0,
                _ => {
                    note(&others);
                    0
                }
            })),
            None,
        ),
    };
    if others.into_inner() {
        return None;
    }
    let data = match (blanks.into_inner(), data) {
        (false, data) => data,
        (true, data) => {
            let mask = Arc::new(pool::table(n, |i| matches!(read(i), Some(Quick::Blank))));
            match data {
                Data::Nums(dates, v, _) => Data::Nums(dates, v, Some(mask)),
                Data::Units(v, _) => Data::Units(v, Some(mask)),
                Data::Wholes(v, _) => Data::Wholes(v, Some(mask)),
                data => data,
            }
        }
    };
    Some(Column::of(data))
}

/// Whether `x` compares the values of a row `own` of a grouping, which come after its `groups` columns, with numbers or each other.
fn compares_values(x: &X, own: Rows, groups: usize, depth: usize) -> bool {
    let side = |x: &X| match x {
        X::Row(rows, i) => *rows == own && *i >= groups,
        X::Const(v) => matches!(v, V::Num(_) | V::Cur(_) | V::Blank),
        _ => false,
    };
    match x {
        X::Cmp(op, _, xs) => compares(op) && xs.iter().all(side),
        X::Both(_, xs) => {
            depth < 32
                && xs
                    .iter()
                    .all(|x| compares_values(x, own, groups, depth.saturating_add(1)))
        }
        _ => false,
    }
}

/// The columns the order `keys` of the rows `own` reads; `None`: an expression.
fn columns(own: Rows, keys: &[(X, bool)]) -> Option<Keys> {
    let of = |(x, desc): &(X, bool)| match x {
        X::Row(r, i) if *r == own => Some((By::Column(*i), *desc)),
        X::Related(r, c) if *r == own => Some((By::Related(*c), *desc)),
        _ => None,
    };
    keys.iter()
        .map(of)
        .collect::<Option<Keys>>()
        .filter(|k| !k.is_empty())
}

/// The order `keys` of the rows a `Select` makes, by the columns of those it reads: `kept` of them first, then `xs`.
fn beneath(keys: &Keys, own: Rows, kept: usize, xs: &[X]) -> Option<Keys> {
    let of = |(k, desc): &(By, bool)| {
        let By::Column(i) = k else { return None };
        let Some(made) = i.checked_sub(kept) else {
            return Some((By::Column(*i), *desc));
        };
        match xs.get(made)? {
            X::Row(r, i) if *r == own => Some((By::Column(*i), *desc)),
            X::Related(r, c) if *r == own => Some((By::Related(*c), *desc)),
            _ => None,
        }
    };
    keys.iter().map(of).collect()
}

/// Whether `x` has a value in every row, whatever the row: what is made of some rows alone says nothing of an
/// error in the others.
fn certain(x: &X) -> bool {
    matches!(x, X::Const(_) | X::Row(..) | X::Related(..))
}

/// The one table of the rows `rows` of `t`.
fn one_table(t: TabId, rows: Vec<u32>) -> Tables {
    let rel = Rel {
        n: rows.len(),
        cols: Vec::new(),
        model: Some((t, Some(Arc::new(rows)))),
    };
    Tables::one(rel)
}

/// `c` with the values of its `n` rows, when its dictionary has many more than these.
pub(super) fn few_values(c: &Column, n: usize) -> Column {
    match &c.data {
        Data::Coded(d, _) if d.len() > n => {
            let read = built(n, |i| Ok(c.get(i).into_owned()));
            Column {
                err: c.err.clone(),
                ..read
            }
        }
        _ => c.clone(),
    }
}
