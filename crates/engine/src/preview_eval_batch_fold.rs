//! Folds over members without their pairs (`docs/dev/engine.md`, "Folds over members"): `SUMX`, `MAXX`,
//! `COUNTROWS(FILTER(…))` over the values of columns, one in another or not. What a member gives is made a function of a
//! few aggregations of its rows, whatever the wording: a condition, an `IF`, a variable, a column added and
//! read again are the same function. The store's groups by cell and member are then folded at once.
//!
//! Each rewrite has its condition beside it:
//!
//! - **Members without a row** all give what the function gives of blanks. Nothing, and they are left out; a
//!   value, and it is folded as many times as the cell has such members.
//! - **Aggregations of sums**: a sum of the members' sums is the cell's own sum, a largest of largest ones the
//!   cell's largest, an average the sum over the count of the members that have a value. Only where every row
//!   has one member and that member is listed, and only of sums that are exact however they are added.
//! - **Whole numbers of times such sums**, added and taken from one another (`[Sales] - [Cost]`, `[Sales] * 2`), add up to the same
//!   made of the cell's own sums, of amounts alone or of whole numbers alone. Times a decimal number, each member's is rounded.
//! - **Anything else** needs every group: it is folded from them, the iterators around it from its results.
//!
//! What is none of this is left to the rows of cells and members the plan makes ([`Run::met`]).
//!
//! Role: aggregate measure row

use std::borrow::Cow;

use super::super::super::Filter;
use super::super::super::storage::blocks::stops;
use super::super::super::storage::cells::percell::fold::{
    Beside, ByCell, Fold, Given, Leaf, MAX_LEAVES, Made, Many, few, plain_number, quick,
};
use super::super::super::storage::cells::percell::{Test, shown};
use super::super::super::storage::{Quick, rel_key};
use super::super::cols::Args;
use super::plain::{Got, Plain, Shared};
use super::*;

/// How deep an expression is followed.
const MAX_DEPTH: usize = 64;

/// Iterators in one another.
const MAX_LEVELS: usize = 3;

/// Times a sum is taken in [`Run::sums_of_times`], and results past which a double may not hold them.
const MOST_TIMES: f64 = 1e6;
const FAR_TIMES: f64 = 1e15;

/// Cells for each row of the frame up to which the row of each is held by its number.
const PLACES: usize = 1 << 16;

/// Why an expression is not folded so.
enum Miss {
    No,
    Stop(Stop),
}

type Found<R> = Result<R, Miss>;

/// Another way; the tests are told from where.
#[cfg_attr(test, track_caller)]
fn no<R>() -> Found<R> {
    #[cfg(test)]
    {
        let at = std::panic::Location::caller().line();
        LEFT.with(|l| l.set(at));
    }
    Err(Miss::No)
}

impl From<Stop> for Miss {
    fn from(s: Stop) -> Miss {
        match s {
            Stop::Failed(f) if stops(&f) => Miss::Stop(Stop::Failed(f)),
            _ => Miss::No,
        }
    }
}

impl From<super::super::super::Fail> for Miss {
    fn from(f: super::super::super::Fail) -> Miss {
        Miss::from(Stop::Failed(f))
    }
}

/// What a member's value is made of there: its aggregations, the codes of the innermost members' columns, the
/// row of the frame.
struct There<'g> {
    values: &'g [V],
    codes: &'g [u32],
    row: usize,
}

type Function = Arc<dyn Fn(&There<'_>) -> Result<V, Wrong> + Send + Sync>;

/// A value of a member in a cell.
#[derive(Clone)]
enum Of {
    Const(V),
    /// The same for all the members of a cell.
    Cell(Arc<Column>),
    /// An aggregation of the member's rows, or what the iterator inside gives.
    Leaf(usize),
    /// The member itself: a column of the innermost ones.
    Own(usize, Dict),
    /// (and as plain numbers, where they are all it reads)
    Made(Function, Reads, Shared),
    /// Not known so.
    Not,
}

/// What a function reads besides the aggregations.
#[derive(Clone, Copy, Default)]
struct Reads {
    codes: bool,
    row: bool,
}

impl Of {
    fn reads(&self) -> Reads {
        match self {
            Of::Cell(_) => Reads {
                row: true,
                codes: false,
            },
            Of::Own(..) => Reads {
                row: false,
                codes: true,
            },
            Of::Made(_, r, _) => *r,
            _ => Reads::default(),
        }
    }

    /// The same as plain numbers of the aggregations.
    fn plain(&self) -> Option<Plain> {
        match self {
            Of::Const(v) => Plain::constant(v),
            Of::Leaf(i) => Some(Plain::Leaf(*i)),
            Of::Made(_, _, Some(p)) => Some(Plain::Of(Arc::clone(p))),
            _ => None,
        }
    }

    /// Read as `of` where the numbers are plain ones.
    fn or_plain(self, of: impl FnOnce() -> Option<Plain>) -> Of {
        match self {
            Of::Made(f, reads, _) => Of::Made(f, reads, of().map(Arc::new)),
            other => other,
        }
    }

    #[inline]
    fn get<'v>(&'v self, at: &'v There<'_>) -> Result<Cow<'v, V>, Wrong> {
        match self {
            Of::Const(v) => Ok(Cow::Borrowed(v)),
            Of::Leaf(i) => at.values.get(*i).map(Cow::Borrowed).ok_or_else(unknown),
            Of::Cell(c) => c.read(at.row),
            Of::Own(i, d) => Ok(Cow::Owned(
                d.all()
                    .get(at.codes.get(*i).copied().ok_or_else(unknown)? as usize)
                    .into_owned(),
            )),
            Of::Made(f, ..) => f(at).map(Cow::Owned),
            Of::Not => Err(unknown()),
        }
    }
}

/// Whether what depends on the row in the filters of `f` is one value for each of some columns.
fn one_column_each(f: &Frame) -> bool {
    f.ctx.by_value() && f.ctx.by.iter().all(|b| b.cols.is_none())
}

/// What is not known here: the fold is left to another way.
fn unknown() -> Wrong {
    Wrong::new(Fail::Unsupported("a value a fold does not know".into()))
}

fn blank() -> Result<V, Wrong> {
    Ok(V::Blank)
}

/// Whether `x`, read as the condition `test` reads one, holds.
fn holds(test: &Kernel, x: &Of, at: &There<'_>) -> Result<bool, Wrong> {
    Ok(matches!(test(&Args::of(&[x.get(at)]))?, V::Bool(true)))
}

/// `f` of `of`: known at once where they are constants.
fn made(of: &[Of], f: impl Fn(&There<'_>) -> Result<V, Wrong> + Send + Sync + 'static) -> Found<Of> {
    if of.iter().any(|o| matches!(o, Of::Not)) {
        return no();
    }
    let reads = of.iter().map(Of::reads).fold(Reads::default(), |a, b| Reads {
        codes: a.codes || b.codes,
        row: a.row || b.row,
    });
    if of.iter().all(|o| matches!(o, Of::Const(_))) {
        let nothing = There {
            values: &[],
            codes: &[],
            row: 0,
        };
        return f(&nothing).map(Of::Const).map_err(|_| Miss::No);
    }
    Ok(Of::Made(Arc::new(f), reads, None))
}

/// An aggregation of the members' rows, in the filter context of a frame.
struct At {
    agg: Agg,
    c: ColId,
    frame: Rc<Frame>,
    beside: Option<(ColId, Vec<(&'static str, Of)>)>,
}

/// An iterator over members.
struct Level {
    of: &'static str,
    cols: Vec<ColId>,
    /// The members are those some row of this table has.
    from: Option<TabId>,
    /// The conditions on the members, and what is folded of those that meet them.
    tests: Vec<Of>,
    /// Conditions that compare the one aggregation with a constant.
    plain: Vec<Option<Test>>,
    body: Of,
    /// The frame the members are listed in.
    around: Rc<Frame>,
    leaves: Vec<At>,
    /// The values of which one at least is not blank in each member, where the members are the cells of a grouping.
    shown: Vec<Of>,
    inner: Option<Box<Level>>,
    /// The values are decimal numbers by their type: they add up as such, however large.
    decimals: bool,
}

/// What is known while an expression is followed.
#[derive(Default)]
struct Scan {
    rows: HashMap<Rows, Vec<Of>>,
    slots: HashMap<Slot, Of>,
    members: HashSet<ColId>,
    /// The conditions of the `CALCULATE` around.
    beside: Option<(ColId, Vec<(&'static str, Of)>)>,
}

/// The row of the frame each cell is, by the number of the cell.
enum RowOf {
    Each(Vec<u32>),
    Met(HashMap<u64, u32>),
}

impl RowOf {
    fn get(&self, cell: u64) -> Option<usize> {
        match self {
            RowOf::Each(v) => v.get(usize::try_from(cell).ok()?).copied(),
            RowOf::Met(m) => m.get(&cell).copied(),
        }
        .filter(|r| *r != u32::MAX)
        .map(|r| r as usize)
    }
}

impl Run<'_, '_, '_> {
    /// The iterator `of` over the members `t` in each row of `f`, of `body` in the row context given (none: a
    /// count of the members). `None`: not this way.
    pub(super) fn folds(
        &mut self,
        of: &'static str,
        t: &T,
        body: Option<(Rows, &X)>,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        // (a list alone has no value to fold)
        if f.n == 0 || !f.ctx.by_value() || body.is_none() && matches!(t, T::Model(..) | T::Values(..)) {
            return Ok(None);
        }
        // (which rows a filter across a bridge shows is told with the member, not before)
        if self.eng.holds_across(&f.ctx.base)? {
            return Ok(None);
        }
        let mut s = Scan::default();
        let r = self
            .iterator(of, t, body, f, &mut s, 0)
            .and_then(|level| self.folded(level, f));
        match r {
            Ok(c) => {
                #[cfg(test)]
                FOLDED.with(|n| n.set(n.get().saturating_add(1)));
                Ok(Some(c))
            }
            Err(Miss::No) => Ok(None),
            Err(Miss::Stop(s)) => Err(s),
        }
    }

    // --- what an iterator is made of ---------------------------------------------------------

    fn iterator(
        &mut self,
        of: &'static str,
        t: &T,
        body: Option<(Rows, &X)>,
        f: &Rc<Frame>,
        s: &mut Scan,
        depth: usize,
    ) -> Found<Level> {
        let mut level = Level {
            of: if of == "COUNTROWS" { "COUNTX" } else { of },
            cols: Vec::new(),
            from: None,
            tests: Vec::new(),
            plain: Vec::new(),
            body: Of::Const(V::Num(1.0)),
            around: Rc::clone(f),
            leaves: Vec::new(),
            shown: Vec::new(),
            inner: None,
            decimals: body.is_some_and(|(rows, _)| !self.whole.contains(&rows)),
        };
        // (rows as filters, and lists of values, are not the cell's columns)
        if !one_column_each(f) {
            return no();
        }
        // a row for each of the frame's, whose member stands for all of them: what filters the
        // aggregations is read off it, never which member it is
        let probe = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::clone(&f.ctx));
        let listed = self.list(t, &probe, s, &mut level, depth)?;
        if let Some((rows, x)) = body {
            if self.goes_back(x) {
                return no();
            }
            self.stand(rows, &probe, listed, s);
            self.body(x, &probe, s, &mut level, depth)?;
        }
        if level.leaves.is_empty() && level.inner.is_none() {
            return no();
        }
        if !level.shown.is_empty() {
            level.leave_blank_cells()?;
        }
        Ok(level)
    }

    /// Whether `x`, in the rows of an iterator, reads what `ALLSELECTED` goes back to: these rows, for which one stands here
    /// (it would go back to those of an iterator further out).
    fn goes_back(&mut self, x: &X) -> bool {
        self.needs(|r, n| r.needs_x(x, &HashSet::new(), n)).shown
    }

    /// What is folded of a member: `x`, a value where a condition holds and nothing elsewhere being a condition on the
    /// members.
    fn body(&mut self, x: &X, q: &Rc<Frame>, s: &mut Scan, level: &mut Level, depth: usize) -> Found<()> {
        let d = depth
            .checked_add(1)
            .filter(|d| *d < MAX_DEPTH)
            .map_or_else(no, Ok)?;
        match x {
            // (variables that are read as they are fail nowhere)
            X::Let(bs, inside) if matches!(inside.as_ref(), X::If(_)) => {
                for (k, b) in bs {
                    let of = match b {
                        Bound::X(b) => self.made_of(b, q, s, level, d)?,
                        Bound::T(_) => Of::Not,
                    };
                    if !matches!(of, Of::Leaf(_) | Of::Const(_)) {
                        level.body = self.made_of(x, q, s, level, d)?;
                        return Ok(());
                    }
                    s.slots.insert(*k, of);
                }
                self.body(inside, q, s, level, d)
            }
            X::If(sides) if matches!(sides.as_ref(), [_, _, X::Const(V::Blank)]) => {
                let [c, a, _] = sides.as_ref();
                self.condition(c, q, s, level, d)?;
                self.body(a, q, s, level, d)
            }
            _ => {
                level.body = self.made_of(x, q, s, level, d)?;
                // (as many ones as members)
                if level.of == "SUMX" && matches!(level.body, Of::Const(V::Num(1.0))) {
                    level.of = "COUNTX";
                }
                Ok(())
            }
        }
    }

    /// Adds the condition `x` on the members.
    fn condition(
        &mut self,
        x: &X,
        q: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
        depth: usize,
    ) -> Found<()> {
        if self.goes_back(x) {
            return no();
        }
        let of = self.made_of(x, q, s, level, depth)?;
        let plain = match x {
            X::Cmp(op, _, sides) if compares(op) => {
                let [a, b] = sides.as_ref();
                let a = self.made_of(a, q, s, level, depth)?;
                plain_test(op, &a, &self.made_of(b, q, s, level, depth)?)
            }
            _ => None,
        };
        level.plain.push(plain);
        level.tests.push(of);
        Ok(())
    }

    /// The rows `rows` stand for the members listed.
    fn stand(&mut self, rows: Rows, probe: &Rc<Frame>, (rel, cols): (Rel, Vec<Of>), s: &mut Scan) {
        self.set_rows(rows, probe, rel);
        s.rows.insert(rows, cols);
    }

    /// The members `t` lists: a row that stands for them, and what each of its columns is.
    fn list(
        &mut self,
        t: &T,
        probe: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
        depth: usize,
    ) -> Found<(Rel, Vec<Of>)> {
        let d = depth
            .checked_add(1)
            .filter(|d| *d < MAX_DEPTH)
            .map_or_else(no, Ok)?;
        match t {
            T::Values(c, blank) => {
                if !blank {
                    let home = self.eng.col_table(*c)?;
                    self.from(home, level)?;
                }
                self.member(*c, probe, s, level)
            }
            T::Cross(ts) => {
                let (mut rel, mut cols) = (None::<Rel>, Vec::new());
                for t in ts {
                    let T::Values(c, true) = t else {
                        return no();
                    };
                    let (one, of) = self.member(*c, probe, s, level)?;
                    match &mut rel {
                        None => rel = Some(one),
                        Some(all) => all.cols.extend(one.cols),
                    }
                    cols.extend(of);
                }
                Ok((rel.map_or_else(no, Ok)?, cols))
            }
            // the rows of a table told by a column that has one value for each: its values but the blank row's
            T::Model(t, false) => {
                self.from(*t, level)?;
                let c = self.eng.unique_col(*t)?.map_or_else(no, Ok)?;
                let own = self.eng.value_cols(*t);
                let (_, of) = self.member(c, probe, s, level)?;
                let of = of.first().cloned().map_or_else(no, Ok)?;
                let cols = own.iter().map(|x| if *x == c { of.clone() } else { Of::Not });
                let rel = Rel {
                    n: probe.n,
                    cols: Vec::new(),
                    model: Some((*t, Some(Arc::new(vec![0; probe.n])))),
                };
                Ok((rel, cols.collect()))
            }
            T::Distinct(src) => match src.as_ref() {
                T::Values(..) => self.list(src, probe, s, level, d),
                // the combinations of columns the rows of a table have
                T::Select(rows, r, false, xs) => {
                    let T::Model(t, false) = rows.as_ref() else {
                        return no();
                    };
                    self.from(*t, level)?;
                    let own = self.eng.value_cols(*t);
                    let (mut rel, mut cols) = (None::<Rel>, Vec::new());
                    for x in xs {
                        let c = match x {
                            X::Row(k, i) if k == r => own.get(*i).copied().map_or_else(no, Ok)?,
                            X::Related(k, c) if k == r => *c,
                            _ => return Err(Miss::No),
                        };
                        let (one, of) = self.member(c, probe, s, level)?;
                        match &mut rel {
                            None => rel = Some(one),
                            Some(all) => all.cols.extend(one.cols),
                        }
                        cols.extend(of);
                    }
                    Ok((rel.map_or_else(no, Ok)?, cols))
                }
                _ => no(),
            },
            T::Filter(src, r, tests) => {
                let (rel, cols) = self.list(src, probe, s, level, d)?;
                self.stand(*r, probe, (rel.clone(), cols.clone()), s);
                for x in tests {
                    self.condition(x, probe, s, level, d)?;
                }
                Ok((rel, cols))
            }
            T::Select(src, r, keeps, xs) => {
                let (rel, cols) = self.list(src, probe, s, level, d)?;
                self.stand(*r, probe, (rel.clone(), cols.clone()), s);
                let (mut held, mut out) = match keeps {
                    true => (
                        (0..cols.len())
                            .map(|i| self.rel_column(&rel, i))
                            .collect::<Out<Vec<_>>>()?,
                        cols,
                    ),
                    false => (Vec::new(), Vec::new()),
                };
                for x in xs {
                    let of = self.made_of(x, probe, s, level, d)?;
                    // (a value made is no filter: what stands for it is not read)
                    held.push(match x {
                        X::Row(k, i) => self.row_column(*k, *i, probe)?,
                        _ => Column::constant(V::Blank),
                    });
                    out.push(of);
                }
                let rel = Rel {
                    n: probe.n,
                    cols: held,
                    model: None,
                };
                Ok((rel, out))
            }
            T::Cells(c) => self.cells_as_members(c, probe, s, level, d),
            T::Slot(k) => {
                let (at, t) = self.written.get(*k).cloned().flatten().map_or_else(no, Ok)?;
                // (the same rows of the same filters see the same table)
                if !Rc::ptr_eq(&at.ctx, &probe.ctx) || self.map(probe, &at).is_err() {
                    return no();
                }
                self.list(&t, probe, s, level, d)
            }
            _ => no(),
        }
    }

    /// The cells of a grouping of one level as members: the combinations that the rows of one table hold under its filters,
    /// with its values, each a function of what the rows of the cell add up to.
    fn cells_as_members(
        &mut self,
        c: &super::super::plan::Cells,
        probe: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
        depth: usize,
    ) -> Found<(Rel, Vec<Of>)> {
        let plain = c.alone() && !c.goes_back && c.visual.is_none() && !self.eng.shadow;
        if probe.n != 1 || !plain || c.values.is_empty() || s.beside.is_some() || !level.cols.is_empty() {
            return no();
        }
        let around = self.settled(probe, 0)?;
        let Ok(base) = self.cells_filters(&c.filters, &[], &around, probe)? else {
            return no();
        };
        let items = c.written.iter().map(super::super::super::CellItem::Expr);
        let behind = self.eng.rows_behind(items, &self.env, &base, &c.groups);
        let Some([facts]) = behind.as_deref() else {
            return no();
        };
        self.from(*facts, level)?;
        level.around = Frame::new(
            1,
            Some((Rc::clone(probe), None)),
            Rc::new(Ctx {
                base: base.child(),
                ..probe.ctx.common()
            }),
        );
        let (mut cols, mut of) = (Vec::new(), Vec::new());
        for g in &c.groups {
            let (one, own) = self.member(*g, probe, s, level)?;
            cols.extend(one.cols);
            of.extend(own);
        }
        let by = c.groups.iter().map(|g| By {
            col: *g,
            at: Rc::clone(probe),
            codes: Arc::new(vec![0]),
            none: None,
            cols: None,
            from: None,
            parts: None,
        });
        let ctx = Ctx {
            base,
            by: by.collect(),
            scope: Rc::new(c.groups.clone()),
            ..probe.ctx.common()
        };
        let cells = Frame::new(1, Some((Rc::clone(probe), None)), Rc::new(ctx));
        for x in &c.values {
            let value = self.made_of(x, &cells, s, level, depth)?;
            level.shown.push(value.clone());
            of.push(value);
            // (a value made is no filter: what stands for it is not read)
            cols.push(Column::constant(V::Blank));
        }
        let rel = Rel {
            n: 1,
            cols,
            model: None,
        };
        Ok((rel, of))
    }

    /// The members are those some row of `t` has.
    fn from(&mut self, t: TabId, level: &mut Level) -> Found<()> {
        if level.from.replace(t).is_some_and(|x| x != t) {
            return no();
        }
        Ok(())
    }

    /// A row that stands for the values of `c`.
    fn member(
        &mut self,
        c: ColId,
        probe: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
    ) -> Found<(Rel, Vec<Of>)> {
        if !s.members.insert(c) || probe.ctx.by.iter().any(|b| b.col == c) {
            return no();
        }
        // (rows may lead to a blank that a role hides from the members)
        let home = self.eng.col_table(c)?;
        if self.eng.hides_blank(home) {
            return no();
        }
        let dict = self.dict(c)?;
        let place = level.cols.len();
        level.cols.push(c);
        let codes = Arc::new(vec![0; probe.n]);
        let rel = Rel {
            n: probe.n,
            cols: vec![Column::of(Data::Coded(dict.clone(), codes))],
            model: None,
        };
        Ok((rel, vec![Of::Own(place, dict)]))
    }

    /// Whether `x`, in the frame `q`, is the same for all the members of a cell.
    fn one_for_all(&mut self, x: &X, q: &Rc<Frame>, s: &Scan) -> bool {
        let n = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let filtered = q.ctx.by.iter().any(|b| s.members.iter().any(|c| b.on(*c)));
        !(n.rows.iter().any(|(r, _)| s.rows.contains_key(r))
            || n.whole.iter().any(|r| s.rows.contains_key(r))
            || n.slots.iter().any(|k| s.slots.contains_key(k))
            || n.shown
            || n.context.is_some() && (filtered || !one_column_each(q)))
    }

    /// `x`, in the frame `q`, as a function of the aggregations of `level`.
    fn made_of(&mut self, x: &X, q: &Rc<Frame>, s: &mut Scan, level: &mut Level, depth: usize) -> Found<Of> {
        let d = depth
            .checked_add(1)
            .filter(|d| *d < MAX_DEPTH)
            .map_or_else(no, Ok)?;
        match x {
            X::Const(v) => return Ok(Of::Const(v.clone())),
            X::Row(r, i) if s.rows.contains_key(r) => {
                let cols = s.rows.get(r).map_or_else(no, Ok)?;
                return cols.get(*i).cloned().map_or_else(no, Ok);
            }
            X::Slot(k) if s.slots.contains_key(k) => return s.slots.get(k).cloned().map_or_else(no, Ok),
            _ => {}
        }
        if s.beside.is_none() && self.one_for_all(x, q, s) {
            // (a leaf that adds up the same has the finer groups: read first, the value is folded from them, not from
            // the rows again)
            if let X::Agg(agg, c) = super::pages::named(x) {
                let same = |l: &&At| l.agg == *agg && l.c == *c && l.beside.is_none();
                if let Some(of) = level.leaves.iter().find(same).map(|l| Rc::clone(&l.frame)) {
                    self.members_first((*agg, *c), &of, &level.cols)?;
                }
            }
            let c = self.scalar(x, q)?;
            return Ok(match (&c.data, &c.err) {
                (Data::Const(v), None) => Of::Const(v.clone()),
                _ => Of::Cell(Arc::new(c)),
            });
        }
        let mut all = |r: &mut Self, xs: &[X]| -> Found<Vec<Of>> {
            xs.iter().map(|x| r.made_of(x, q, s, level, d)).collect()
        };
        match x {
            X::Fun(k, xs) => {
                let of = all(self, xs)?;
                let plain = || of.iter().map(Of::plain).collect::<Option<Vec<_>>>();
                let plain = plain().and_then(|of| Plain::of_function(k, of));
                Ok(applied(of, k)?.or_plain(|| plain))
            }
            X::Cmp(op, k, xs) => {
                let of = all(self, xs.as_slice())?;
                let plain = match of.as_slice() {
                    [a, b] => a
                        .plain()
                        .zip(b.plain())
                        .and_then(|(a, b)| Plain::of_two(op, a, b)),
                    _ => None,
                };
                Ok(applied(of, k)?.or_plain(|| plain))
            }
            X::Text(op, xs) => {
                let of = all(self, xs)?;
                let (op, known) = (*op, self.known.clone());
                // (an error of a text, or a value not known so, is told another way)
                made(&of.clone(), move |at| {
                    let args = of.iter().map(|x| x.get(at).map(Cow::into_owned));
                    op.of_values(args.collect::<Result<_, _>>()?, &known)
                        .ok_or_else(unknown)
                })
            }
            X::Caught(a, b) => {
                let of = vec![self.made_of(a, q, s, level, d)?, self.made_of(b, q, s, level, d)?];
                applied(of, &catching(true))
            }
            X::Fails(a) => {
                let of = vec![self.made_of(a, q, s, level, d)?];
                applied(of, &catching(false))
            }
            X::Blank(a) => {
                let of = vec![self.made_of(a, q, s, level, d)?];
                applied(of, &super::super::func::blank())
            }
            X::If(xs) => {
                let of = all(self, xs.as_slice())?;
                let test = condition();
                let plain = match of.as_slice() {
                    [c, a, b] => (c.plain().zip(a.plain()).zip(b.plain()))
                        .map(|((c, a), b)| Plain::If(Box::new([c, a, b]))),
                    _ => None,
                };
                let chosen = made(&of.clone(), move |at| {
                    let [c, a, b] = of.as_slice() else {
                        return blank();
                    };
                    let side = if holds(&test, c, at)? { a } else { b };
                    side.get(at).map(Cow::into_owned)
                })?;
                Ok(chosen.or_plain(|| plain))
            }
            X::Both(and, xs) => {
                let of = all(self, xs.as_slice())?;
                let plain = match of.as_slice() {
                    [a, b] => (a.plain().zip(b.plain())).map(|(a, b)| Plain::Both(*and, Box::new([a, b]))),
                    _ => None,
                };
                Ok(applied(of, &joined(*and))?.or_plain(|| plain))
            }
            X::First(xs) => {
                let of = all(self, xs)?;
                made(&of.clone(), move |at| {
                    for x in &of {
                        let v = x.get(at)?;
                        if !v.is_blank() {
                            return Ok(v.into_owned());
                        }
                    }
                    blank()
                })
            }
            // (its error is told with the measure's name where it is met: another way)
            X::Named(_, x) => self.made_of(x, q, s, level, d),
            X::Let(bs, x) => {
                // (a variable in error is the value's, read or not)
                let mut read = Vec::new();
                for (k, b) in bs {
                    match b {
                        Bound::X(b) => {
                            let of = self.made_of(b, q, s, level, d)?;
                            if matches!(of, Of::Made(..) | Of::Cell(_)) {
                                read.push(of.clone());
                            }
                            s.slots.insert(*k, of);
                        }
                        Bound::T(t) => {
                            self.write(*k, q, t);
                            s.slots.insert(*k, Of::Not);
                        }
                    }
                }
                let of = self.made_of(x, q, s, level, d)?;
                if read.is_empty() {
                    return Ok(of);
                }
                read.push(of);
                made(&read.clone(), move |at| {
                    let (last, before) = read.split_last().ok_or_else(unknown)?;
                    for x in before {
                        x.get(at)?;
                    }
                    last.get(at).map(Cow::into_owned)
                })
            }
            X::Calc(c, x) => self.under(c, x, q, s, level, d),
            X::Agg(agg, c) => self.aggregation(*agg, *c, q, s, level),
            X::Count(t) => self.inside("COUNTROWS", t, None, q, s, level, d),
            X::Iter(of, t, r, x) => self.inside(of, t, Some((*r, x.as_ref())), q, s, level, d),
            _ => no(),
        }
    }

    /// An iterator in the rows of `level`: the only thing its members' values are made of.
    #[allow(clippy::too_many_arguments)]
    fn inside(
        &mut self,
        of: &'static str,
        t: &T,
        body: Option<(Rows, &X)>,
        q: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
        depth: usize,
    ) -> Found<Of> {
        // (without its member as a filter each member would give the same)
        let filtered = level.cols.iter().all(|c| q.ctx.by.iter().any(|b| b.col == *c));
        if s.beside.is_some() || !level.leaves.is_empty() || level.inner.is_some() || !filtered {
            return no();
        }
        level.inner = Some(Box::new(self.iterator(of, t, body, q, s, depth)?));
        Ok(Of::Leaf(0))
    }

    /// `x` where `CALCULATE` does `c`.
    fn under(
        &mut self,
        c: &Calc,
        x: &X,
        q: &Rc<Frame>,
        s: &mut Scan,
        level: &mut Level,
        depth: usize,
    ) -> Found<Of> {
        if !c.kept.is_empty() {
            return no();
        }
        // (a row further out may filter a member's column where that of the members does not, its value being one made:
        // `SELECTCOLUMNS(Sales, "g", RELATED(Prod[Cat]))` has no lineage)
        let turns = |own: bool, col: ColId| {
            let mut of = c.rows.iter().filter(|t| s.rows.contains_key(&t.rows) == own);
            of.any(|t| t.cols.iter().any(|(_, x)| *x == col))
        };
        if s.members.iter().any(|m| turns(false, *m) && !turns(true, *m)) {
            return no();
        }
        let alone = c.set.is_empty() && c.when.is_empty() && c.selected.is_empty();
        if s.beside.is_some() && !(alone && c.rows.is_empty() && c.same.is_empty()) {
            return no();
        }
        // the conditions on rows, their values read before the filters change
        let equal = c.set.iter().map(|(c, _, x, keep)| ((c, (), x, keep), "=="));
        let others = c.when.iter().map(|(c, t, x, keep)| ((c, (), x, keep), t.0));
        let conditions: Vec<_> = equal.chain(others).collect();
        let mut beside: Option<(ColId, Vec<(&'static str, Of)>)> = None;
        for ((on, _, x, _), op) in &conditions {
            let of = self.made_of(x, q, s, level, depth)?;
            let (col, tests) = beside.get_or_insert_with(|| (**on, Vec::new()));
            if col != *on || *op == "<>" || of.reads().codes {
                return no();
            }
            tests.push((op, of));
        }
        let plain = Calc {
            rows: c.rows.clone(),
            of_group: c.of_group,
            same: c.same.clone(),
            selected: c.selected.clone(),
            ..Calc::default()
        };
        let (inner, err) = self.calculated(&plain, q)?;
        if err.is_some() {
            return no();
        }
        // a condition that replaces the column's filters: there is none
        for ((on, _, _, keep), _) in &conditions {
            if **keep {
                continue;
            }
            let mut gone = HashSet::from([**on]);
            if self.eng.is_date_key(**on) {
                let t = self.eng.col_table(**on)?;
                gone.extend(self.eng.table_cols(t));
            }
            let base = &inner.ctx.base.filters;
            if base.iter().any(|f| f.cols.iter().any(|c| gone.contains(c)))
                || inner.ctx.by.iter().any(|b| gone.iter().any(|c| b.on(*c)))
            {
                return no();
            }
        }
        if beside.is_none() {
            return self.made_of(x, &inner, s, level, depth);
        }
        s.beside = beside;
        let of = self.made_of(x, &inner, s, level, depth);
        s.beside = None;
        of
    }

    fn aggregation(&mut self, agg: Agg, c: ColId, q: &Rc<Frame>, s: &Scan, level: &mut Level) -> Found<Of> {
        if level.inner.is_some() || !one_column_each(q) || q.ctx.by.iter().any(|b| b.none.is_some()) {
            return no();
        }
        let filtered = q.ctx.by.iter().filter(|b| s.members.contains(&b.col)).count();
        if filtered == 0 && s.beside.is_none() {
            // the members' filters are taken away: a value of the cell
            return Ok(Of::Cell(Arc::new(self.aggregate(agg, c, q)?)));
        }
        if filtered != s.members.len() {
            return no();
        }
        if s.beside.is_none() {
            for (i, l) in level.leaves.iter().enumerate() {
                if l.agg == agg && l.c == c && l.beside.is_none() && Rc::ptr_eq(&l.frame, q) {
                    return Ok(Of::Leaf(i));
                }
            }
        }
        let place = level.leaves.len();
        if place >= MAX_LEAVES {
            return no();
        }
        level.leaves.push(At {
            agg,
            c,
            frame: Rc::clone(q),
            beside: s.beside.clone(),
        });
        Ok(Of::Leaf(place))
    }

    /// Groups `agg(c)` under the filters of `q` by its cells, then the members `cols`, as the folds ask for it.
    fn members_first(&mut self, (agg, c): (Agg, ColId), q: &Rc<Frame>, cols: &[ColId]) -> Found<()> {
        let t = self.eng.col_table(c)?;
        let reach = self.eng.reach(&q.ctx.base, t)?;
        let mut all: Vec<ColId> = Vec::new();
        for b in q.ctx.telling(self.eng, t, &reach) {
            if !cols.contains(&b.col) && reach.get(self.eng.col_table(b.col)?) == Some(&true) {
                all.push(b.col);
            }
        }
        all.extend(cols);
        self.eng.vector_plan(agg, c, &q.ctx.base, &all)?;
        Ok(())
    }

    // --- the folds ---------------------------------------------------------------------------

    /// The filters of `q` as a grouping knows them: those the same for every row, by their content.
    fn filters_told(&mut self, q: &Rc<Frame>) -> Found<Vec<u64>> {
        let mut out = Vec::with_capacity(q.ctx.base.filters.len());
        for f in &q.ctx.base.filters {
            out.push(self.eng.filter_fp(f)?);
        }
        out.sort_unstable();
        Ok(out)
    }

    /// The filters of `around`, where members are listed, that `q`, where their values are computed, does not have: those
    /// on a member's own column alone, which its value replaces. A member that another one would show or hide is
    /// told by its rows no more.
    fn replaced(
        &mut self,
        around: &Rc<Frame>,
        q: &Rc<Frame>,
        cols: &[ColId],
        from: Option<TabId>,
    ) -> Found<Vec<Filter>> {
        let held = self.filters_told(q)?;
        let mut out = Vec::new();
        // (members told by the rows of a table are shown by what filters these)
        let mut homes: Vec<TabId> = from.into_iter().collect();
        for c in cols {
            homes.push(self.eng.col_table(*c)?);
        }
        let mut reached = Vec::new();
        for home in homes {
            let reach = self.eng.reach(&around.ctx.base, home)?;
            reached.resize(reach.len().max(reached.len()), false);
            for (slot, r) in reached.iter_mut().zip(reach.iter()) {
                *slot |= *r;
            }
        }
        let reaches = |t: TabId| reached.get(t) != Some(&false);
        for f in &around.ctx.base.filters {
            if !reaches(f.table) || held.contains(&self.eng.filter_fp(f)?) {
                continue;
            }
            match f.cols.as_slice() {
                [c] if cols.contains(c) => out.push(f.clone()),
                _ => return Err(Miss::No),
            }
        }
        for b in &around.ctx.by {
            let home = self.eng.col_table(b.col)?;
            // (the same filter, not another value of its column: a row around the iterator may have replaced it)
            let same = |x: &By| x.col == b.col && Rc::ptr_eq(&x.at, &b.at) && Arc::ptr_eq(&x.codes, &b.codes);
            if reaches(home) && !q.ctx.by.iter().any(same) {
                return no();
            }
        }
        Ok(out)
    }

    fn folded(&mut self, level: Level, f: &Rc<Frame>) -> Found<Column> {
        // the iterators, the outer first
        let mut levels = vec![level];
        while let Some(inner) = levels.last_mut().and_then(|l| l.inner.take()) {
            levels.push(*inner);
            if levels.len() > MAX_LEVELS {
                return no();
            }
        }
        let leaves = levels.last_mut().map(|l| std::mem::take(&mut l.leaves));
        let leaves = leaves.filter(|l| !l.is_empty()).map_or_else(no, Ok)?;
        let first = leaves.first().map_or_else(no, Ok)?;
        let members: HashSet<ColId> = levels.iter().flat_map(|l| l.cols.iter().copied()).collect();
        let q = Rc::clone(&first.frame);
        let t = self.eng.col_table(first.c)?;

        // the aggregations share their filters
        let own = self.filters_told(&q)?;
        for l in leaves.iter().skip(1) {
            if Rc::ptr_eq(&l.frame, &q) {
                continue;
            }
            let by = |f: &Rc<Frame>| f.ctx.by.iter().map(|b| b.col).collect::<Vec<_>>();
            let alike = by(&l.frame) == by(&q)
                && rel_key(&l.frame.ctx.base) == rel_key(&q.ctx.base)
                && self.filters_told(&l.frame)? == own;
            if !alike {
                return no();
            }
        }

        // the filters members are listed under, those on their own columns with them
        let mut base = q.ctx.base.child();
        for l in &levels {
            base.filters
                .extend(self.replaced(&l.around, &q, &l.cols, l.from)?);
            match l.from {
                None => {}
                Some(x) if x == t => {}
                // (a table without a blank row lists by its rows what its columns' values are)
                Some(x) => {
                    if self.eng.has_blank_row(x)? {
                        return no();
                    }
                    for c in &l.cols {
                        if self.eng.col_table(*c)? != x {
                            return no();
                        }
                    }
                }
            }
        }

        // the cells' own columns
        let reach = self.eng.reach(&base, t)?;
        let (mut axes, mut codes) = (Vec::new(), Vec::new());
        let mut by = Vec::new();
        for b in q.ctx.telling(self.eng, t, &reach) {
            if members.contains(&b.col) {
                continue;
            }
            if reach.get(self.eng.col_table(b.col)?) == Some(&true) {
                let map = self.map(&q, &b.at)?;
                axes.push(b.col);
                codes.push(self.moved(&b.codes, &map)?);
                by.push(By {
                    col: b.col,
                    at: Rc::clone(f),
                    codes: codes.last().cloned().map_or_else(no, Ok)?,
                    none: None,
                    cols: None,
                    from: None,
                    parts: None,
                });
            }
        }
        let cells = Frame::new(
            f.n,
            Some((Rc::clone(f), None)),
            Rc::new(Ctx {
                base: base.child(),
                by,
                ..f.ctx.common()
            }),
        );

        let all: Vec<ColId> = levels.iter().flat_map(|l| l.cols.iter().copied()).collect();
        if !self.eng.members_told(&all, first.c, &base)? {
            return no();
        }
        if let Some(made) = self.added_up(&mut levels, &leaves, &cells)? {
            return Ok(made);
        }

        // the number of each cell: its codes as the digits of one
        let mut cards = Vec::with_capacity(axes.len().saturating_add(all.len()));
        for c in axes.iter().chain(&all) {
            cards.push(self.eng.col(*c)?.values.len().max(1));
        }
        self.step(f.n, f.n.saturating_mul(8))?;
        let own_cards = cards.get(..axes.len()).unwrap_or(&[]);
        let mut size = 1u64;
        for c in own_cards {
            size = size.checked_mul(*c as u64).map_or_else(no, Ok)?;
        }
        let numbers: Vec<u64> = pool::table(f.n, |i| {
            codes.iter().zip(own_cards).fold(0u64, |k, (codes, card)| {
                let code = codes.get(i).copied().unwrap_or(0);
                k.wrapping_mul(*card as u64).wrapping_add(u64::from(code))
            })
        });
        let last = levels.last().map_or_else(no, Ok)?;
        let reads_codes = last.reads().codes;
        let outer = levels.iter().rev().skip(1);
        if outer.clone().any(|l| l.reads().codes) {
            return no();
        }
        let besides = leaves.iter().filter_map(|l| l.beside.as_ref());
        let row = levels.iter().any(|l| l.reads().row)
            || besides.flat_map(|(_, t)| t).any(|(_, of)| of.reads().row);
        let row_of = match row {
            true => Some(Arc::new(row_of(&numbers, size)?)),
            false => None,
        };

        let count = levels.len();
        let mut folds = Vec::with_capacity(count);
        let mut absent: Vec<V> = Vec::new();
        // (alone, and compared with constants: the scan judges it as it goes)
        let alone = leaves.len() == 1 && leaves.iter().all(|l| l.beside.is_none());
        for (i, l) in levels.iter().enumerate() {
            let one = l.function()?;
            let leaf = match l.body {
                Of::Leaf(i) if l.tests.is_empty() => Some(i),
                _ => None,
            };
            // a member without a row
            let none = self.without_a_row(l, &one, if row { f.n } else { 1 })?;
            if i > 0 && !none.is_empty() {
                return no();
            }
            // (a blank constant is not counted, and a truth is an error)
            let one_each = matches!(&l.body, Of::Const(v) if !matches!(v, V::Blank | V::Bool(_)));
            let whole = matches!(l.body, Of::Leaf(0)) || l.of == "COUNTX" && one_each;
            let plain: Option<Vec<Test>> = l.plain.iter().cloned().collect();
            let inner = i.saturating_add(1) == count;
            let plain = plain.filter(|_| whole && none.is_empty() && inner && alone);
            let (tests, made) = match (plain, l.tests.is_empty() && matches!(l.body, Of::Leaf(0))) {
                // (every value there is)
                (_, true) if none.is_empty() => (Vec::new(), None),
                (Some(tests), _) => (tests, None),
                _ => {
                    // the cell is what is left of the number once the members outside are taken away
                    let from = axes.len();
                    let to = levels.iter().take(i).map(|l| l.cols.len()).sum::<usize>();
                    let outside = cards.get(from..from.saturating_add(to)).unwrap_or(&[]);
                    let outside = outside.iter().fold(1u64, |a, c| a.saturating_mul(*c as u64));
                    let places = axes.len().saturating_add(to);
                    (
                        Vec::new(),
                        Some(match leaf.filter(|_| row_of.is_none()) {
                            Some(i) => leaf_given(i),
                            None => self::given(one, l.told(), l.of, row_of.clone(), outside, places),
                        }),
                    )
                }
            };
            if i == 0 {
                absent = none;
            }
            let told = l.told().filter(|_| made.is_some()).map(Arc::new);
            folds.push(Fold {
                many: told.map(|t| -> Many { Arc::new(move |of: &[&[f64]], n: usize| t.many(of, n)) }),
                f: l.of,
                cols: l.cols.clone(),
                tests,
                made,
                decimals: l.decimals,
            });
        }
        let outside: usize = levels.iter().rev().skip(1).map(|l| l.cols.len()).sum();
        let outside = cards
            .get(axes.len()..axes.len().saturating_add(outside))
            .unwrap_or(&[]);
        let outside = outside.iter().fold(1u64, |a, c| a.saturating_mul(*c as u64));
        // (a sum of the members' sums is that of the rows: which member each is of is no more to be known)
        let mut whole = None;
        if let ([l], Some(i), Some(own)) = (levels.as_slice(), leaves.len().checked_sub(1), leaves.last())
            && l.of == "SUMX"
            && l.tests.is_empty()
            && absent.is_empty()
            && matches!(l.body, Of::Leaf(k) if k == i)
            && own.beside.is_some()
            && leaves.iter().rev().skip(1).all(|l| l.beside.is_none())
        {
            let adds = match own.agg {
                Agg::Sum => self.adds_exactly(own.c)?,
                agg => matches!(agg, Agg::CountRows | Agg::Count),
            };
            whole = adds.then_some(i);
        }
        let asked = leaves.iter().enumerate().map(|(i, l)| Leaf {
            whole: whole == Some(i),
            agg: l.agg,
            c: l.c,
            beside: l.beside.as_ref().map(|(on, tests)| Beside {
                on: *on,
                tests: tests
                    .iter()
                    .map(|(op, of)| {
                        let of = of.clone();
                        let leaf = match &of {
                            Of::Leaf(i) if row_of.is_none() => Some(*i),
                            _ => None,
                        };
                        let made = match of {
                            Of::Leaf(i) if row_of.is_none() => leaf_given(i),
                            of => {
                                let one: Function = Arc::new(move |at| of.get(at).map(Cow::into_owned));
                                self::given(one, None, "", row_of.clone(), outside, 0)
                            }
                        };
                        (*op, made, leaf)
                    })
                    .collect(),
            }),
        });
        let asked: Vec<Leaf> = asked.collect();
        let made = self
            .eng
            .fold_members(folds, (&asked, reads_codes), &base, &axes)?;
        let made = made.filter(|m| m.cards == cards).map_or_else(no, Ok)?;
        let outer = levels.first().map_or_else(no, Ok)?;
        self.results(outer, &made, &numbers, &absent, t, f)
    }

    /// The value of each row of `f` from its cell's members, those without a row with them.
    fn results(
        &mut self,
        level: &Level,
        by: &ByCell,
        numbers: &[u64],
        absent: &[V],
        t: TabId,
        f: &Rc<Frame>,
    ) -> Found<Column> {
        self.step(f.n, f.n.saturating_mul(24))?;
        let of = level.of;
        let refused = std::sync::atomic::AtomicBool::new(false);
        let told = |v: Option<V>| {
            v.unwrap_or_else(|| {
                refused.store(true, std::sync::atomic::Ordering::Relaxed);
                V::Blank
            })
        };
        let cell = |i: usize| numbers.get(i).and_then(|c| by.at(*c));
        let made = if absent.is_empty() {
            built(f.n, |i| Ok(cell(i).map_or(V::Blank, |m| told(m.value(of)))))
        } else {
            let shown = self.members_shown(level, t, f)?;
            let decimals = level.decimals;
            let value = |i: usize| -> Option<V> {
                let mut met = cell(i)
                    .cloned()
                    .unwrap_or_else(super::super::super::storage::cells::percell::Met::none);
                let left = shown.get(i)?.checked_sub(met.seen())?;
                let v = absent.get(i).or_else(|| absent.first())?;
                met.more(quick(v)?, left, decimals)?;
                met.value(of)
            };
            built(f.n, |i| Ok(told(value(i))))
        };
        match refused.into_inner() {
            true => no(),
            false => Ok(made),
        }
    }

    /// How many members each row of `f` sees.
    fn members_shown(&mut self, level: &Level, t: TabId, f: &Rc<Frame>) -> Found<Vec<u64>> {
        let [c] = level.cols.as_slice() else {
            return no();
        };
        let home = self.eng.col_table(*c)?;
        // (members told by the rows of the facts: how many have one without a value is not known)
        if home != t && level.from == Some(t) {
            return no();
        }
        if home == t {
            // (those of the facts' own column all have a row)
            if self.eng.has_blank_row(t)? {
                return no();
            }
            let k = self.aggregate(Agg::Distinct, *c, f)?;
            let of = |i: usize| plain_number(&k.get(i)).map_or(0, |x| x as u64);
            return Ok(pool::table(f.n, of));
        }
        let t = self.table(&T::Values(*c, level.from.is_none()), f)?;
        if t.err.is_some() {
            return no();
        }
        let k = self.counts(&t);
        let of = |i: usize| if t.count == 1 { 0 } else { place(&t.of, i) };
        Ok(pool::table(f.n, |i| k.get(of(i)).map_or(0, |k| u64::from(*k))))
    }

    /// What a member without a row gives in each of `n` rows (one: the same in all of them); none: nothing.
    fn without_a_row(&mut self, l: &Level, one: &Function, n: usize) -> Found<Vec<V>> {
        let nothing = vec![V::Blank; MAX_LEAVES];
        let value = |row: usize, codes: &[u32]| {
            one(&There {
                values: &nothing,
                codes,
                row,
            })
        };
        if l.reads().codes {
            // whichever member it is
            let [c] = l.cols.as_slice() else {
                return no();
            };
            let codes = self.eng.col(*c)?.values.len();
            if n > 1 || codes > MAX_PAIRS.get() / 128 {
                return no();
            }
            self.step(codes, 0)?;
            let blank = |i: usize| value(0, &[row_number(i)]).is_ok_and(|v| v.is_blank());
            return match super::super::cols::collected(codes, blank).contains(&false) {
                true => no(),
                false => Ok(Vec::new()),
            };
        }
        self.step(n, 0)?;
        let all = super::super::cols::collected(n, |i| value(i, &[]).ok());
        let all: Vec<V> = all.into_iter().collect::<Option<_>>().map_or_else(no, Ok)?;
        if all.iter().all(V::is_blank) {
            return Ok(Vec::new());
        }
        // (a count adds one for a value of any kind)
        let counted = |v: V| match v {
            V::Blank => Ok(V::Blank),
            V::Bool(_) => no(),
            _ if matches!(l.of, "COUNTX" | "COUNTAX") => Ok(V::Num(1.0)),
            v => Ok(v),
        };
        all.into_iter().map(counted).collect()
    }

    /// A sum over members of whole numbers of times their exact sums, made of the sums of the cell. `None`: another iterator, or
    /// a result that a double may not hold.
    fn sums_of_times(&mut self, levels: &[Level], leaves: &[At], cells: &Rc<Frame>) -> Found<Option<Column>> {
        let [l] = levels else { return Ok(None) };
        let reads = l.reads();
        if l.of != "SUMX" || !l.tests.is_empty() || reads.codes || reads.row {
            return Ok(None);
        }
        let times = match &l.body {
            Of::Made(_, _, Some(p)) => p.times(leaves.len()),
            _ => None,
        };
        // (each of them is read: one that is not has nothing to say of a blank)
        let whole = |k: &f64| *k != 0.0 && k.fract() == 0.0 && k.abs() < MOST_TIMES;
        if !times.is_some_and(|times| times.iter().all(whole)) {
            return Ok(None);
        }
        let mut amounts = Vec::with_capacity(leaves.len());
        for a in leaves {
            amounts.push(match a.agg {
                Agg::CountRows | Agg::Count => false,
                Agg::Sum => {
                    let (_, amounts, wholes) = self.eng.col(a.c)?.kinds();
                    if !(amounts || wholes) || !self.adds_exactly(a.c)? {
                        return Ok(None);
                    }
                    !wholes
                }
                _ => return Ok(None),
            });
            if a.beside.is_some() {
                return Ok(None);
            }
        }
        // (decimal numbers, though whole ones, are added as decimal ones)
        if amounts
            .iter()
            .any(|a| Some(a) != amounts.first() || l.decimals && !*a)
        {
            return Ok(None);
        }
        let mut sums = Vec::with_capacity(leaves.len());
        for a in leaves {
            sums.push(self.aggregate(a.agg, a.c, cells)?);
        }
        if sums.iter().any(|c| c.err.is_some()) {
            return Ok(None);
        }
        self.step(cells.n, cells.n.saturating_mul(32))?;
        let far = std::sync::atomic::AtomicBool::new(false);
        let body = &l.body;
        let made = built(cells.n, |i| {
            let values: Vec<V> = sums.iter().map(|c| c.get(i).into_owned()).collect();
            let at = There {
                values: &values,
                codes: &[],
                row: 0,
            };
            let v = body.get(&at)?.into_owned();
            let held = match &v {
                V::Blank => true,
                V::Num(x) => x.abs() < FAR_TIMES,
                V::Cur(n) => currency::is_small(*n),
                _ => false,
            };
            if !held {
                far.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            Ok(v)
        });
        #[cfg(test)]
        TIMES.with(|n| n.set(n.get().saturating_add(1)));
        Ok((!far.into_inner() && made.err.is_none()).then_some(made))
    }

    /// The iterators whose results are aggregations of the cell itself, taken away from the innermost; the value
    /// when none is left.
    fn added_up(
        &mut self,
        levels: &mut Vec<Level>,
        leaves: &[At],
        cells: &Rc<Frame>,
    ) -> Found<Option<Column>> {
        if let Some(made) = self.sums_of_times(levels, leaves, cells)? {
            return Ok(Some(made));
        }
        let [leaf] = leaves else {
            return Ok(None);
        };
        if leaf.beside.is_some() {
            return Ok(None);
        }
        // (its values are made for an extreme alone: they may be as many as the rows)
        let numbers = matches!(leaf.agg, Agg::Min | Agg::Max)
            && matches!(self.dict(leaf.c)?.all().data, Data::Nums(..) | Data::Units(..));
        while let Some(l) = levels.last() {
            if !l.tests.is_empty() || !matches!(l.body, Of::Leaf(0)) {
                return Ok(None);
            }
            // (each row is added once, to one member's sum)
            let same = match (l.of, leaf.agg) {
                ("SUMX", Agg::Sum) => self.adds_exactly(leaf.c)?,
                ("SUMX", Agg::CountRows | Agg::Count) => true,
                ("MAXX", Agg::Max) | ("MINX", Agg::Min) => numbers,
                _ => false,
            };
            if same && levels.len() > 1 {
                levels.pop();
                continue;
            }
            if same {
                return Ok(Some(self.aggregate(leaf.agg, leaf.c, cells)?));
            }
            // the sum over the members that have a value
            let averaged = matches!(l.of, "AVERAGEX" | "COUNTX" | "COUNTAX") && leaf.agg == Agg::Sum;
            let ([c], true, 1) = (l.cols.as_slice(), averaged, levels.len()) else {
                return Ok(None);
            };
            let (c, of) = (*c, l.of);
            // (where they are few, the sums by cell and member are held, and serve what else is asked of them)
            let mut places = Some(self.eng.col(c)?.values.len().max(1));
            for b in &cells.ctx.by {
                let own = self.eng.col(b.col)?.values.len().max(1);
                places = places.and_then(|p| p.checked_mul(own));
            }
            let t = self.eng.col_table(leaf.c)?;
            if few(places, self.eng.rows(t)?) {
                return Ok(None);
            }
            if !self.adds_exactly(leaf.c)? {
                return Ok(None);
            }
            let Some((counted, base)) = self.eng.members_counted(c, leaf.c, &cells.ctx.base)? else {
                return Ok(None);
            };
            let ctx = Ctx {
                base,
                by: cells.ctx.by.clone(),
                ..cells.ctx.common()
            };
            let valued = Frame::new(cells.n, Some((Rc::clone(cells), None)), Rc::new(ctx));
            let k = self.aggregate(Agg::Distinct, counted, &valued)?;
            if of != "AVERAGEX" {
                return Ok(Some(k));
            }
            let sum = self.aggregate(Agg::Sum, leaf.c, cells)?;
            self.step(cells.n, cells.n.saturating_mul(9))?;
            // (an exact sum is averaged, or something is not as it was told)
            let odd = std::sync::atomic::AtomicBool::new(sum.err.is_some() || k.err.is_some());
            let other = || {
                odd.store(true, std::sync::atomic::Ordering::Relaxed);
                V::Blank
            };
            let made = built(cells.n, |i| {
                let (sum, k) = (sum.get(i), k.get(i));
                let Some(n) = plain_number(&k).filter(|n| *n > 0.0) else {
                    return Ok(V::Blank);
                };
                Ok(match &*sum {
                    V::Blank => V::Blank,
                    v @ (V::Cur(_) | V::Large(_)) => v
                        .units()
                        .and_then(|x| currency::div_wide(x, n as i128))
                        .map_or_else(other, V::amount),
                    V::Num(x) => V::Num(x / n),
                    _ => other(),
                })
            });
            return match odd.into_inner() {
                true => no(),
                false => Ok(Some(made)),
            };
        }
        Ok(None)
    }

    // --- tables that wait --------------------------------------------------------------------

    /// Whether the table `t` of a variable is surely no error: it need not be made before something reads it, and
    /// is then folded without its rows. Members, conditions that compare numbers, and values that are aggregations.
    pub(super) fn never_fails(&mut self, t: &T, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match t {
            T::Values(..) | T::Model(..) => true,
            T::Distinct(t) => self.never_fails(t, d),
            T::Cross(ts) => ts.iter().all(|t| self.never_fails(t, d)),
            T::Filter(t, _, xs) => {
                let compared = |r: &mut Self, x: &X| match x {
                    X::Cmp(op, _, sides) if compares(op) => sides.iter().all(|x| r.always_number(x, d)),
                    _ => false,
                };
                self.never_fails(t, d) && xs.iter().all(|x| compared(self, x))
            }
            T::Select(t, _, _, xs) => {
                let read = |r: &mut Self, x: &X| {
                    matches!(x, X::Const(_) | X::Row(..) | X::Related(..)) || r.always_number(x, d)
                };
                self.never_fails(t, d) && xs.iter().all(|x| read(self, x))
            }
            _ => false,
        }
    }

    /// Whether `x` is a number, or blank, whatever the row: an aggregation of numbers whose sums overflow nowhere.
    fn always_number(&mut self, x: &X, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match x {
            X::Const(v) => matches!(v, V::Blank | V::Num(_) | V::Cur(_) | V::Whole(_)),
            X::Calc(c, x) => {
                c.same.is_empty() && c.set.is_empty() && c.when.is_empty() && self.always_number(x, d)
            }
            X::Named(_, x) => self.always_number(x, d),
            X::Agg(Agg::CountRows | Agg::Count | Agg::Distinct | Agg::DistinctNoBlank, _) => true,
            X::Agg(Agg::Sum | Agg::Avg | Agg::Min | Agg::Max, c) => {
                let Ok(of) = self.eng.col(*c) else {
                    return false;
                };
                // (amounts alone may overflow; a text or a truth is no number)
                of.only_doubles() || of.kinds().1 && self.adds_exactly(*c).unwrap_or(false)
            }
            _ => false,
        }
    }
}

impl Level {
    fn reads(&self) -> Reads {
        let all = self.tests.iter().chain([&self.body]).map(Of::reads);
        all.fold(Reads::default(), |a, b| Reads {
            codes: a.codes || b.codes,
            row: a.row || b.row,
        })
    }

    /// Leaves out the cells all of whose values are blank, unless they give nothing as it is.
    fn leave_blank_cells(&mut self) -> Found<()> {
        let nothing = vec![V::Blank; MAX_LEAVES];
        let there = There {
            values: &nothing,
            codes: &[],
            row: 0,
        };
        let known = !self.reads().codes && !self.reads().row;
        if known && self.function()?(&there).is_ok_and(|v| v.is_blank()) {
            return Ok(());
        }
        let of = self.shown.clone();
        let some = made(&of.clone(), move |at| {
            for x in &of {
                if !x.get(at)?.is_blank() {
                    return Ok(V::Bool(true));
                }
            }
            Ok(V::Bool(false))
        })?;
        self.tests.push(some);
        self.plain.push(None);
        Ok(())
    }

    /// [`Level::function`] of plain numbers.
    fn told(&self) -> Option<Told> {
        let tests = self.tests.iter().map(Of::plain).collect::<Option<Vec<_>>>()?;
        let body = self.body.plain()?;
        Some(Told { tests, body })
    }

    /// What a member gives: nothing where a condition does not hold, else the value folded.
    fn function(&self) -> Found<Function> {
        let all = self.tests.iter().chain([&self.body]);
        if all.clone().any(|o| matches!(o, Of::Not)) {
            return no();
        }
        let (tests, body) = (self.tests.clone(), self.body.clone());
        let test = condition();
        Ok(Arc::new(move |at| {
            for t in &tests {
                if !holds(&test, t, at)? {
                    return Ok(V::Blank);
                }
            }
            body.get(at).map(Cow::into_owned)
        }))
    }
}

/// The conditions on a member and what is folded of it, of plain numbers.
struct Told {
    tests: Vec<Plain>,
    body: Plain,
}

impl Told {
    /// What the members that the conditions keep give, of `n` whose aggregations are the columns `of`, and those the general way tells
    /// of; `None`: all of them.
    fn many(&self, of: &[&[f64]], n: usize) -> Option<(Vec<f64>, Vec<u32>)> {
        super::plain::of_many(&self.tests, &self.body, of, n)
    }

    /// What a member of the aggregations `values` gives; `None`: the general way tells.
    #[inline]
    fn get(&self, values: &[Quick]) -> Option<Quick> {
        let number = |i: usize| match values.get(i)? {
            Quick::Num(x) => Some(*x),
            Quick::Whole(n) if whole::is_small(*n) => Some(*n as f64),
            _ => None,
        };
        for t in &self.tests {
            match t.get(&number)? {
                Got::Truth(true) => {}
                Got::Truth(false) => return Some(Quick::Blank),
                Got::Number(_) => return None,
            }
        }
        match self.body.get(&number)? {
            Got::Number(x) => Some(Quick::Num(x)),
            Got::Truth(_) => None,
        }
    }
}

/// `one` as the scan's folds ask it: of numbers, for a cell told by its number once the members of the iterators outside
/// (`outside` of them) are taken away; the codes of its own members follow the first `places`.
fn given(
    one: Function,
    plain: Option<Told>,
    of: &'static str,
    rows: Option<Arc<RowOf>>,
    outside: u64,
    places: usize,
) -> Made {
    Arc::new(move |g: &Given<'_>| {
        if let Some(v) = plain.as_ref().and_then(|p| p.get(g.values)) {
            return Some(v);
        }
        const NONE: V = V::Blank;
        let mut values = [NONE; MAX_LEAVES];
        for (slot, q) in values.iter_mut().zip(g.values) {
            *slot = shown(*q);
        }
        let row = match &rows {
            // (a cell nobody asks for)
            Some(rows) => match rows.get(g.cell.checked_div(outside.max(1))?) {
                Some(r) => r,
                None => return Some(Quick::Blank),
            },
            None => 0,
        };
        let v = one(&There {
            values: &values,
            codes: g.codes.get(places..).unwrap_or(&[]),
            row,
        })
        .ok()?;
        match (&v, of) {
            (V::Bool(_), _) => None,
            (V::Text(_) | V::Date(_), "COUNTX" | "COUNTAX") => Some(Quick::Num(1.0)),
            _ => quick(&v),
        }
    })
}

/// [`given`] of aggregation `i` as it is.
fn leaf_given(i: usize) -> Made {
    Arc::new(move |g: &Given<'_>| quick(&shown(*g.values.get(i)?)))
}

/// The row of each cell of `numbers`, below `size`; a miss when two rows are one cell.
fn row_of(numbers: &[u64], size: u64) -> Found<RowOf> {
    let few = usize::try_from(size)
        .ok()
        .filter(|s| *s <= numbers.len().saturating_mul(8).max(PLACES));
    if let Some(size) = few {
        let mut out = vec![u32::MAX; size];
        for (i, k) in numbers.iter().enumerate().looking() {
            let slot = usize::try_from(*k).ok().and_then(|k| out.get_mut(k));
            let slot = slot.filter(|s| **s == u32::MAX).map_or_else(no, Ok)?;
            *slot = row_number(i);
        }
        return Ok(RowOf::Each(out));
    }
    let mut out = HashMap::with_capacity(numbers.len());
    for (i, k) in numbers.iter().enumerate().looking() {
        if out.insert(*k, row_number(i)).is_some() {
            return no();
        }
    }
    Ok(RowOf::Met(out))
}

/// `k` of `of`.
fn applied(of: Vec<Of>, k: &Kernel) -> Found<Of> {
    let k = Arc::clone(k);
    made(&of.clone(), move |at| match of.as_slice() {
        // (an argument in error is the function's to read)
        [a] => k(&Args::of(&[a.get(at)])),
        [a, b] => k(&Args::of(&[a.get(at), b.get(at)])),
        all => k(&Args::of(&all.iter().map(|a| a.get(at)).collect::<Vec<_>>())),
    })
}

/// `a op b` as a comparison of a member's one aggregation with a constant number.
fn plain_test(op: &str, a: &Of, b: &Of) -> Option<Test> {
    let (op, with) = match (a, b) {
        (Of::Leaf(0), Of::Const(v)) => (op, v),
        (Of::Const(v), Of::Leaf(0)) => {
            let turned = [("<", ">"), ("<=", ">="), (">", "<"), (">=", "<=")];
            let op = turned.iter().find(|(o, _)| *o == op).map_or(op, |(_, t)| *t);
            (op, v)
        }
        _ => return None,
    };
    matches!(with, V::Blank | V::Num(_) | V::Cur(_)).then(|| Test {
        op: op.to_string(),
        with: with.clone(),
    })
}

#[cfg(test)]
thread_local! {
    /// Folds made of the cells' own sums, taken several times.
    pub(in crate::preview::general::batch) static TIMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Iterators folded without their pairs so far on this thread.
    static FOLDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The line that left the last iterator to another way.
    static LEFT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The line that left the last iterator to another way (0: none since).
#[cfg(test)]
pub(in crate::preview::general::batch) fn left_at() -> u32 {
    LEFT.with(|l| l.replace(0))
}

/// Iterators folded without their pairs so far on this thread.
#[cfg(test)]
pub(in crate::preview::general::batch) fn folded_hits() -> usize {
    FOLDED.with(std::cell::Cell::get)
}
