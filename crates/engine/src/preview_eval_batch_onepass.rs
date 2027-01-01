//! One pass over the rows of a table (`docs/dev/engine.md`, "One pass over the rows"): its rows filtered, dealt out
//! to the
//! groups of an expression and added up a block at a time, by the kernel [`scan::OnePass`]. An expression is made of
//! parts that read one column each; each different value of such a column gives its part a small number, by a table,
//! and the parts' numbers together are a cell. What a cell groups by is then computed once, at its first row, and
//! the cells that are one group are joined. Nothing as long as the rows is written.
//!
//! What it does not take goes operator after operator: too many cells, a value that is an error in some row kept,
//! numbers whose sum depends on more than their values.
//!
//! Role: group dax-expression row

use super::super::super::super::store::{ById, ColData, Kinds};
use super::super::cols::{Mixed, collected, whole_as_is};
use super::super::text::classes::{Classes, Marked, Rowed};
use super::group::{Whole, of_ones};
use super::*;
use crate::preview::general::limits::Limits;
use crate::preview::seam;
use bicraft_env::seams::Seam;
use parts::By;
use scan::{Added, Cell, Kept, OnePass, Part, Total};

/// Fewest rows read so.
const LEAST: Seam = seam("batch::onepass::LEAST", 1 << 12, 8);

/// Cells told by the codes of the columns as they are, and most cells for each row: past these the parts of an
/// expression are computed first, then another way is taken.
const RAW_CELLS: Seam = seam("batch::onepass::RAW_CELLS", 1 << 12, 24);
const ROWS_A_CELL: Seam = seam("batch::onepass::ROWS_A_CELL", 16, 1);
const MOST_CELLS: Seam = Seam::new("batch::onepass::MOST_CELLS", 1 << 20).of(16);

/// Values of a sample that tells whether an expression has few.
const SAMPLE: Seam = seam("batch::onepass::SAMPLE", 1 << 10, 8);

#[cfg(test)]
thread_local! {
    /// Passes made since they were counted.
    pub(in super::super) static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Conditions told of all the values that are no blanks at once.
    pub(in super::super) static OF_BLANKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Nothing is read so.
    pub(in super::super) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Rows of a sample that tells whether several columns have the same values together again.
const SETS: Seam = seam("batch::onepass::SETS", 1 << 12, 32);

/// Deepest tables and expressions looked through.
const MAX_DEPTH: usize = 64;

/// An iterator over the rows of a group, or of the whole table.
pub(super) struct Fold<'x> {
    /// The expression it is, for who asks for its values.
    node: &'x X,
    of: &'static str,
    whole: bool,
    /// Its rows, and what it adds up; `None`: it counts them.
    body: Option<(Rows, &'x X)>,
}

/// What is asked of the rows: the columns they are grouped by, and what is added up.
pub(super) struct Goal<'x> {
    by: &'x [usize],
    folds: &'x [Fold<'x>],
}

/// What a pass gives: the groups by their first rows, with the columns they are grouped by, and the value of
/// each fold in each group.
pub(super) struct Passed {
    count: usize,
    keys: Vec<Column>,
    folded: Vec<Column>,
}

/// The tables made of a table's rows, from the last made.
struct Above<'t> {
    t: &'t T,
    up: Option<&'t Above<'t>>,
}

/// Rows made of those beneath: the same ones kept, or columns made.
#[derive(Clone, Copy)]
struct Layer<'t> {
    own: Rows,
    /// The columns, after those beneath where `true`; `None`: the same.
    makes: Option<(bool, &'t [X])>,
}

/// Where a column comes from.
enum Origin<'t> {
    /// A column of the table.
    Own(usize),
    /// An expression, in the rows the layer reads.
    Made(usize, &'t X),
}

/// A column of the model that an expression reads: one of the table's, or one that its rows lead to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Read {
    Own(ColId),
    Led(ColId),
}

/// A part of an expression that reads one column.
#[derive(Clone, Copy)]
struct One<'t> {
    of: Read,
    /// `None`: the column itself.
    x: Option<&'t X>,
    layer: usize,
}

/// What an expression reads, found so far.
#[derive(Default)]
struct Reads {
    of: BTreeSet<Read>,
    /// It reads a variable defined around it.
    local: bool,
}

/// The rows an expression is computed for: one for each code of a column, or some of the table's.
enum Rest {
    Codes(Read, Column),
    Rows(Rel),
}

/// The rows of a table, and what is made of them.
struct Under<'t> {
    t: TabId,
    /// Its columns.
    cols: Vec<ColId>,
    layers: Vec<Layer<'t>>,
    f: Rc<Frame>,
}

/// A column of the table that tells cells apart, by code.
struct Told {
    /// `None`: the numbers are those of the rows.
    data: Option<By>,
    /// The code of the column it is told by, by that of the one read (a column that rows lead to).
    through: Option<Codes>,
    digits: Vec<(Digits, usize)>,
    card: usize,
    /// The last digit of its number says that a value is an error.
    fails: bool,
    /// It says whether a condition keeps the row (1), of rows that have columns made: an error in one of these is the
    /// table's, though the row is not kept.
    test: bool,
}

/// A number for each code of a column.
enum Digits {
    /// The code itself.
    Same,
    Codes(Codes),
    Classes(Classes),
}

impl Digits {
    #[inline]
    fn get(&self, code: u32) -> u32 {
        match self {
            Digits::Same => code,
            Digits::Codes(all) => all.get(code as usize).copied().unwrap_or(0),
            Digits::Classes(all) => all.get(code as usize),
        }
    }

    /// Makes each of `codes` its number.
    fn all(&self, codes: &mut [u32]) {
        match self {
            Digits::Same => {}
            Digits::Classes(all) => all.of_each(codes),
            Digits::Codes(_) => codes.iter_mut().for_each(|c| *c = self.get(*c)),
        }
    }
}

impl Told {
    /// Whether a condition holds, by the code of the column `data` or by row.
    fn test(data: Option<By>, holds: &[bool]) -> Told {
        let codes = holds.iter().map(|h| u32::from(*h)).collect();
        Told {
            data,
            through: None,
            digits: vec![(Digits::Codes(Arc::new(codes)), 2)],
            card: 2,
            fails: false,
            test: true,
        }
    }

    /// Makes each of `codes`, of the column read, its number below `card`.
    fn of_each(&self, codes: &mut [u32]) {
        if let Some(to) = &self.through {
            for c in codes.iter_mut() {
                *c = to.get(*c as usize).copied().unwrap_or(0);
            }
        }
        match self.digits.as_slice() {
            [(one, _)] => one.all(codes),
            all => {
                for c in codes.iter_mut() {
                    *c = all.iter().fold(0, |k, (of, card)| {
                        k.wrapping_mul(row_number(*card)).wrapping_add(of.get(*c))
                    });
                }
            }
        }
    }
}

/// A condition on whether a column has a value.
struct OfBlanks {
    data: Arc<ColData>,
    /// The codes of its blanks.
    blanks: Vec<usize>,
    /// Whether it holds of a blank, and of any other value.
    blank: bool,
    other: bool,
}

impl OfBlanks {
    /// Whether it holds of every row.
    fn of_all(&self) -> bool {
        self.other && (self.blank || self.data.codes.known_blank() == Some(false))
    }

    /// Whether it holds of the value that has the code `k`.
    fn of(&self, k: usize) -> bool {
        match self.blanks.binary_search(&k) {
            Ok(_) => self.blank,
            Err(_) => self.other,
        }
    }

    /// What tells it of a row, by numbers: those of a part of its column that `told` reads already, fewer than its codes.
    fn by(&self, told: &[Told]) -> (By, Vec<bool>) {
        for by in told.iter().filter_map(|t| t.data.as_ref()) {
            if let Some(of) = by.part_of(&self.data) {
                return (by.clone(), of.iter().map(|k| self.of(*k as usize)).collect());
            }
        }
        let mut all = vec![self.other; self.data.values.len()];
        for k in &self.blanks {
            if let Some(slot) = all.get_mut(*k) {
                *slot = self.blank;
            }
        }
        (By::Column(Arc::clone(&self.data)), all)
    }
}

/// How numbers are held while they are added, and what they are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Num,
    Date,
    Units,
}

/// What a fold adds up.
enum Adds {
    /// The same number in each row.
    Same(V),
    /// The number of rows.
    Rows,
    /// Numbers among those the pass adds.
    At(usize, Kind),
}

/// Numbers by the code of a column.
struct Source {
    data: Option<By>,
    /// The code of the values, by that of the column read (a column that rows lead to).
    through: Option<Codes>,
    of: Values,
}

enum Values {
    /// Those of the column, decimal numbers or dates, where its file holds them.
    Stored,
    /// Those of the column, decimal numbers or dates, as its sums have them.
    OnGrid(Arc<scan::RealValues>),
    /// Those of the column, one a row.
    InRows,
    Whole(Vec<i64>),
    Real(Vec<f64>),
    /// Decimal ones, one a row.
    InOrder(Vec<f64>),
    /// Decimal ones, made as the rows are read.
    Made(Box<Rowed>),
}

/// The folds of `x` over the rows of the group `slot`; `false`: it reads them in another way.
pub(super) fn folds<'x>(run: &mut Run<'_, '_, '_>, x: &'x X, slot: Slot, out: &mut Vec<Fold<'x>>) -> bool {
    let of_group = |t: &T| matches!(t, T::Slot(s) if *s == slot);
    match x {
        X::Iter(of, t, rows, body) if of_group(t) => {
            out.push(Fold {
                node: x,
                of,
                whole: run.whole.contains(rows),
                body: Some((*rows, body)),
            });
            !run.reads_slots(body, &[slot])
        }
        X::Count(t) if of_group(t) => {
            out.push(Fold {
                node: x,
                of: "COUNTX",
                whole: false,
                body: None,
            });
            true
        }
        X::Fun(_, xs) | X::Text(_, xs) | X::Asked(_, xs) | X::First(xs) => {
            xs.iter().all(|x| folds(run, x, slot, out))
        }
        X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().all(|x| folds(run, x, slot, out)),
        X::If(xs) => xs.iter().all(|x| folds(run, x, slot, out)),
        X::Named(_, x) | X::Fails(x) | X::Blank(x) => folds(run, x, slot, out),
        X::Caught(a, b) => folds(run, a, slot, out) && folds(run, b, slot, out),
        x => !run.reads_slots(x, &[slot]),
    }
}

/// The parts of an expression that are expressions of the same rows; `None`: it is not made of such parts alone.
fn made_of(x: &X) -> Option<Vec<&X>> {
    Some(match x {
        X::Const(_) | X::Row(..) | X::Related(..) | X::Slot(_) => Vec::new(),
        X::Fun(_, xs) | X::Text(_, xs) | X::Asked(_, xs) | X::First(xs) => xs.iter().collect(),
        X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().collect(),
        X::If(xs) => xs.iter().collect(),
        X::Named(_, x) | X::Fails(x) | X::Blank(x) => vec![x],
        X::Caught(a, b) => vec![a, b],
        X::Let(bs, x) => {
            let mut all = Vec::with_capacity(bs.len().saturating_add(1));
            for (_, b) in bs {
                let Bound::X(b) = b else { return None };
                all.push(b);
            }
            all.push(x);
            all
        }
        _ => return None,
    })
}

/// Whether nothing filters one row of `f` and not another: there is one.
fn alone(f: &Frame) -> bool {
    f.n == 1 && f.ctx.alike()
}

impl<'t> Under<'t> {
    /// How many columns the rows that the layer `k` reads have.
    fn width(&self, k: usize) -> usize {
        let mut width = self.cols.len();
        for l in self.layers.get(..k).unwrap_or(&[]) {
            if let Some((keeps, xs)) = l.makes {
                width = if keeps { width } else { 0 }.saturating_add(xs.len());
            }
        }
        width
    }

    /// The column `i` of the rows that the layer `k` reads.
    fn origin(&self, k: usize, i: usize) -> Option<Origin<'t>> {
        for (j, l) in self.layers.get(..k)?.iter().enumerate().rev() {
            let Some((keeps, xs)) = l.makes else { continue };
            let kept = if keeps { self.width(j) } else { 0 };
            if let Some(made) = i.checked_sub(kept) {
                return Some(Origin::Made(j, xs.get(made)?));
            }
        }
        (i < self.cols.len()).then_some(Origin::Own(i))
    }

    /// The expression that makes `x`, when that is a column made of the rows that the layer `k` reads; else itself.
    fn made_by(&self, x: &'t X, k: usize) -> &'t X {
        let (mut x, mut k) = (x, k);
        while let X::Row(r, i) = x
            && *r == self.own(k)
            && let Some(Origin::Made(j, made)) = self.origin(k, *i)
        {
            (x, k) = (made, j);
        }
        x
    }

    /// Gives the last layer the rows `own`.
    fn top_is(&mut self, own: Rows) {
        if let Some(l) = self.layers.last_mut() {
            l.own = own;
        }
    }

    fn own(&self, k: usize) -> Rows {
        self.layers.get(k).map_or(usize::MAX, |l| l.own)
    }

    /// Whether the rows that the layer `k` reads are still the table's.
    fn rows_of_table(&self, k: usize) -> bool {
        let beneath = self.layers.get(..k).unwrap_or(&[]);
        beneath.iter().all(|l| l.makes.is_none())
    }
}

/// Whether the whole numbers added in `totals` may be together past what a double holds.
fn past_doubles(goal: &Goal<'_>, adds: &[Adds], totals: &[Total]) -> bool {
    let past = |t: &Total| match t {
        Total::Real { ends, rows, .. } => whole::is_past(ends.0.abs().max(ends.1.abs()) * *rows as f64),
        _ => false,
    };
    goal.folds.iter().zip(adds).any(|(fold, a)| match a {
        Adds::At(at, _) => fold.whole && totals.get(*at).is_some_and(past),
        _ => false,
    })
}

impl Run<'_, '_, '_> {
    /// `GROUPBY` of the rows `src` by their columns `by`, with the values `xs`, in one pass; `None`: it is not made so.
    pub(super) fn grouped_at_once(
        &mut self,
        src: &T,
        by: &[usize],
        slot: Slot,
        xs: &[X],
        f: &Rc<Frame>,
    ) -> Out<Option<Tables>> {
        if !alone(f) {
            return Ok(None);
        }
        let mut all = Vec::new();
        if !xs.iter().all(|x| folds(self, x, slot, &mut all)) {
            return Ok(None);
        }
        let goal = Goal { by, folds: &all };
        let Some(made) = self.at_once(src, &goal, f)? else {
            return Ok(None);
        };
        if by.is_empty() && made.count == 0 {
            // (without a key no row is a group too)
            return Ok(None);
        }
        let zeros = Some(Arc::new(vec![0; made.count]));
        let groups = Frame::new(made.count, Some((Rc::clone(f), zeros)), Rc::clone(&f.ctx));
        let before = self.folded.len();
        for (fold, c) in all.iter().zip(made.folded) {
            self.folded
                .push((std::ptr::from_ref(fold.node).addr(), Rc::clone(&groups), c));
        }
        let (mut cols, mut failing, mut stop) = (made.keys, None, None);
        for x in xs {
            match self.scalar(x, &groups) {
                Ok(c) => {
                    let (c, err) = c.split();
                    failing = either(failing, err);
                    cols.push(c);
                }
                Err(e) => stop = stop.or(Some(e)),
            }
        }
        self.folded.truncate(before);
        if let Some(e) = stop {
            return Err(e);
        }
        let t = Tables::one(Rel {
            n: made.count,
            cols,
            model: None,
        });
        let err = t.with_rows(failing);
        Ok(Some(Tables { err, ..t }))
    }

    /// The iterator `x` over the rows of a table, in the one row of `f`, in one pass; `None`: it is not made so.
    pub(super) fn folded_at_once(&mut self, x: &X, f: &Rc<Frame>) -> Out<Option<Column>> {
        let X::Iter(of, t, rows, body) = x else {
            return Ok(None);
        };
        if !alone(f) || matches!(**body, X::Row(..) | X::Const(_)) {
            return Ok(None);
        }
        let fold = [Fold {
            node: x,
            of,
            whole: self.whole.contains(rows),
            body: Some((*rows, body)),
        }];
        let goal = Goal {
            by: &[],
            folds: &fold,
        };
        let Some(made) = self.at_once(t, &goal, f)? else {
            return Ok(None);
        };
        Ok(match (made.count, made.folded.into_iter().next()) {
            (1, Some(c)) => Some(c),
            _ => Some(Column::constant(V::Blank)),
        })
    }

    /// The value of the fold `x` in the groups `f`, once they were added up.
    pub(super) fn folded_before(&self, x: &X, f: &Rc<Frame>) -> Option<Column> {
        let own = std::ptr::from_ref(x).addr();
        let mut all = self.folded.iter();
        all.find(|(at, of, _)| *at == own && Rc::ptr_eq(of, f))
            .map(|(.., c)| c.clone())
    }

    /// `goal` of the rows of `t`, if they are those of a table, some conditions and some columns made of them.
    fn at_once(&mut self, t: &T, goal: &Goal<'_>, f: &Rc<Frame>) -> Out<Option<Passed>> {
        #[cfg(test)]
        if OFF.with(std::cell::Cell::get) {
            return Ok(None);
        }
        // (what another way may answer is not asked row by row here)
        let was = std::mem::replace(&mut self.stuck, true);
        let made = self.beneath(t, None, goal, f, MAX_DEPTH);
        self.stuck = was;
        match made {
            Err(Stop::Refused(_)) => Ok(None),
            made => made,
        }
    }

    fn beneath(
        &mut self,
        t: &T,
        above: Option<&Above<'_>>,
        goal: &Goal<'_>,
        f: &Rc<Frame>,
        depth: usize,
    ) -> Out<Option<Passed>> {
        let Some(d) = depth.checked_sub(1) else {
            return Ok(None);
        };
        match t {
            T::Slot(_) if self.hidden_are_there() => Ok(None),
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(at, t, there)) if alone(&at) && self.same_in(above, goal, (f, &at)) => {
                    self.as_defined(&there, |r| r.beneath(&t, above, goal, &at, d))
                }
                _ => Ok(None),
            },
            T::Calc(c, t) => {
                let (inner, err) = self.calculated_t(c, t, f)?;
                if err.is_some() || !alone(&inner) || !self.same_in(above, goal, (f, &inner)) {
                    return Ok(None);
                }
                self.beneath(t, above, goal, &inner, d)
            }
            T::Filter(src, ..) | T::Select(src, ..) => {
                self.beneath(src, Some(&Above { t, up: above }), goal, f, d)
            }
            T::Model(home, false) => {
                let mut layers = Vec::new();
                let mut tests: Vec<(usize, &X)> = Vec::new();
                let mut at = above;
                while let Some(Above { t, up }) = at {
                    match t {
                        T::Filter(_, own, all) => {
                            tests.extend(all.iter().map(|x| (layers.len(), x)));
                            layers.push(Layer {
                                own: *own,
                                makes: None,
                            });
                        }
                        T::Select(_, own, keeps, xs) => layers.push(Layer {
                            own: *own,
                            makes: Some((*keeps, xs)),
                        }),
                        _ => return Ok(None),
                    }
                    at = *up;
                }
                let under = Under {
                    t: *home,
                    cols: self.eng.value_cols(*home),
                    layers,
                    f: Rc::clone(f),
                };
                self.passed(under, &tests, goal)
            }
            _ => Ok(None),
        }
    }

    /// Whether what is made of the rows of a table is the same under the filters of the frame `to`, where they are read, as
    /// under those of `from`, which asks for it: nothing of it reads what the filters leave.
    fn same_in(
        &mut self,
        above: Option<&Above<'_>>,
        goal: &Goal<'_>,
        (from, to): (&Rc<Frame>, &Rc<Frame>),
    ) -> bool {
        let mut all: Vec<&X> = goal.folds.iter().filter_map(|f| f.body.map(|(_, x)| x)).collect();
        let mut at = above;
        while let Some(Above { t, up }) = at {
            match t {
                T::Filter(_, _, xs) | T::Select(_, _, _, xs) => all.extend(xs),
                _ => return false,
            }
            at = *up;
        }
        let turned = rel_key(&from.ctx.base) != rel_key(&to.ctx.base);
        all.into_iter().all(|x| {
            let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
            // (a related column is read by the relationships in use)
            needs.context.is_none() && !needs.shown && !(turned && !needs.whole.is_empty())
        })
    }

    /// Adds what `x` reads in the rows of the layer `k`; `false`: more than columns.
    fn read_by(
        &mut self,
        u: &Under<'_>,
        x: &X,
        k: usize,
        locals: &[Slot],
        out: &mut Reads,
        depth: usize,
    ) -> bool {
        let Some(d) = depth.checked_sub(1) else {
            return false;
        };
        match x {
            X::Row(r, i) => match u.origin(k, *i) {
                _ if *r != u.own(k) => false,
                Some(Origin::Own(i)) => u.cols.get(i).map(|c| out.of.insert(Read::Own(*c))).is_some(),
                Some(Origin::Made(j, x)) => self.read_by(u, x, j, &[], out, d),
                None => false,
            },
            X::Related(r, c) => {
                out.of.insert(Read::Led(*c));
                *r == u.own(k) && u.rows_of_table(k)
            }
            X::Slot(s) if locals.contains(s) => {
                out.local = true;
                true
            }
            X::Slot(s) => self.is_one_value(*s),
            X::Let(bs, _) => {
                let mut locals = locals.to_vec();
                locals.extend(bs.iter().map(|(s, _)| *s));
                let own = locals.len().saturating_sub(bs.len());
                let mut inside = Reads::default();
                let all = made_of(x);
                let fine = all.is_some_and(|all| {
                    all.into_iter()
                        .all(|x| self.read_by(u, x, k, &locals, &mut inside, d))
                });
                out.of.extend(inside.of);
                // (a variable of its own is no reason to compute it with what is around)
                let around = locals.get(..own).unwrap_or(&[]);
                out.local |= inside.local && !around.is_empty();
                fine
            }
            x => match made_of(x) {
                Some(all) => all.into_iter().all(|x| self.read_by(u, x, k, locals, out, d)),
                None => {
                    // (one value for every row)
                    let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
                    needs.rows.is_empty()
                        && needs.whole.is_empty()
                        // (nor one that is another at each call)
                        && !needs.shown
                        && needs
                            .slots
                            .iter()
                            .all(|s| !locals.contains(s) && self.is_one_value(*s))
                }
            },
        }
    }

    /// Whether the variable `s` has the same value in every row.
    fn is_one_value(&self, s: Slot) -> bool {
        match self.slots.get(s).and_then(Option::as_ref) {
            Some(Held::Column(at, _) | Held::Tables(at, _) | Held::Later(at, ..)) => at.n == 1,
            None => false,
        }
    }

    /// The parts of `x` that read one column each, as large as they can be; `false`: it is not made of them.
    fn parts<'t>(
        &mut self,
        u: &Under<'t>,
        (x, k): (&'t X, usize),
        locals: &[Slot],
        out: &mut Vec<One<'t>>,
        depth: usize,
    ) -> bool {
        let Some(d) = depth.checked_sub(1) else {
            return false;
        };
        // (a column made is the expression that makes it)
        if let X::Row(r, i) = x
            && *r == u.own(k)
            && let Some(Origin::Made(j, x)) = u.origin(k, *i)
        {
            return self.parts(u, (x, j), &[], out, d);
        }
        let mut reads = Reads::default();
        if !self.read_by(u, x, k, locals, &mut reads, d) {
            return false;
        }
        let mut of = reads.of.iter();
        match (of.next(), of.next()) {
            (None, _) => return true,
            (Some(read), None) if !reads.local => {
                out.push(One {
                    of: *read,
                    x: Some(x),
                    layer: k,
                });
                return true;
            }
            _ => {}
        }
        if matches!(x, X::Row(..)) {
            return false;
        }
        let mut locals = locals.to_vec();
        if let X::Let(bs, _) = x {
            locals.extend(bs.iter().map(|(s, _)| *s));
        }
        made_of(x).is_some_and(|all| all.into_iter().all(|x| self.parts(u, (x, k), &locals, out, d)))
    }

    /// The columns that `x`, in the rows of the layer `k` of `f`, reads, made for them. `false`: one is a text made,
    /// whose spelling among those that are one is that of the first row.
    fn ready(
        &mut self,
        u: &Under<'_>,
        x: &X,
        k: usize,
        f: &Rc<Frame>,
        rest: &Rest,
        depth: usize,
    ) -> Out<bool> {
        let Some(d) = depth.checked_sub(1) else {
            return Ok(false);
        };
        if k >= u.layers.len() {
            return Ok(true);
        }
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let own = u.own(k);
        if u.rows_of_table(k)
            && let Rest::Rows(rel) = rest
        {
            self.set_rows(own, f, rel.clone());
            return Ok(true);
        }
        let mut cols = vec![Column::constant(V::Blank); u.width(k)];
        for (_, i) in needs.rows.iter().filter(|(r, _)| *r == own) {
            let made = match u.origin(k, *i) {
                Some(Origin::Own(i)) => match rest {
                    Rest::Codes(Read::Own(c), of) if u.cols.get(i) == Some(c) => of.clone(),
                    Rest::Codes(..) => continue,
                    Rest::Rows(rel) => self.rel_column(rel, i)?,
                },
                Some(Origin::Made(j, made)) => {
                    let Some(c) = self.computed_at(u, made, j, f, rest, d)? else {
                        return Ok(false);
                    };
                    if !matches!(x, X::Row(..)) && spelled_apart(&c, f.n) {
                        return Ok(false);
                    }
                    c
                }
                None => return Ok(false),
            };
            if let Some(slot) = cols.get_mut(*i) {
                *slot = made;
            }
        }
        let rel = Rel {
            n: f.n,
            cols,
            model: None,
        };
        self.set_rows(own, f, rel);
        Ok(true)
    }

    /// `x`, in the rows of the layer `k`, for each of the rows `rest` that `f` stands for.
    fn computed_at(
        &mut self,
        u: &Under<'_>,
        x: &X,
        k: usize,
        f: &Rc<Frame>,
        rest: &Rest,
        depth: usize,
    ) -> Out<Option<Column>> {
        if !self.ready(u, x, k, f, rest, depth)? {
            return Ok(None);
        }
        let led = match rest {
            Rest::Codes(Read::Led(c), of) => Some((Rc::clone(f), *c, of.clone())),
            _ => None,
        };
        let was = std::mem::replace(&mut self.led_to, led);
        let made = self.scalar(x, f);
        self.led_to = was;
        made.map(Some)
    }

    /// The column that `read` is, its data, and the code there of each code of the table's own column that leads to it.
    fn read_as(&mut self, u: &Under<'_>, read: Read) -> Out<Option<(ColId, ColId, Option<Codes>)>> {
        let c = match read {
            Read::Own(c) => return Ok(Some((c, c, None))),
            Read::Led(c) => c,
        };
        let Some(lut) = self.eng.lut_unmade(&u.f.ctx.base, u.t, c)? else {
            return Ok(None);
        };
        if lut.numbers_rows() {
            return Ok(None);
        }
        lut.make();
        let own = lut.reads();
        let mut codes = pool::table(self.eng.col(own)?.values.len(), row_number);
        lut.grouped(&mut codes);
        Ok(Some((own, c, Some(Arc::new(codes)))))
    }

    /// `x` for each value of the column it reads, or for the values `some`.
    fn by_value_of(&mut self, u: &Under<'_>, one: &One<'_>, some: Option<Vec<u32>>) -> Out<Option<Column>> {
        let (Read::Own(c) | Read::Led(c)) = one.of;
        let dict = self.dict(c)?;
        let every = some.is_none();
        let codes = some.unwrap_or_else(|| pool::table(dict.len(), row_number));
        let n = codes.len();
        self.step(n, n.saturating_mul(8))?;
        let f = Frame::new(
            n,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; n])))),
            Rc::clone(&u.f.ctx),
        );
        let of = Column::of(Data::Coded(dict, Arc::new(codes)));
        let Some(x) = one.x else {
            return Ok(every.then_some(of));
        };
        self.computed_at(u, x, one.layer, &f, &Rest::Codes(one.of, of), MAX_DEPTH)
    }

    /// Whether a sample of the `len` values of the column `one` reads says that it has few itself; `most`: else, whether it
    /// may have as many as that.
    fn few_values_of(&mut self, u: &Under<'_>, one: &One<'_>, len: usize, most: Option<usize>) -> Out<bool> {
        let Some(made) = self.by_value_of(u, one, Some(sampled(len)))? else {
            return Ok(false);
        };
        let size = SAMPLE.get();
        let few = |of: &Codes| {
            let other = of.iter().collect::<HashSet<_>>().len();
            // (of `d` different values, many beside it, a sample of `s` has about `s² / 2d` met before)
            let again = size.saturating_sub(other).saturating_mul(2);
            other <= size / 2 || most.is_some_and(|m| again.saturating_mul(m) >= size.saturating_mul(size))
        };
        Ok(apart(&made, size).is_none_or(|(of, _)| few(&of)))
    }

    /// What tells the cells apart by the column `read`: the parts of the expressions that read it, when that column has
    /// too many values itself. `None`: they have too many as well.
    fn told_by_parts(
        &mut self,
        u: &Under<'_>,
        read: Read,
        parts: &[One<'_>],
        most: usize,
    ) -> Out<Option<Told>> {
        let Some((own, c, through)) = self.read_as(u, read)? else {
            return Ok(None);
        };
        let len = self.dict(c)?.len();
        let data = self.eng.col_values(own)?;
        let mut all: Vec<(Digits, usize)> = Vec::new();
        let mut bad: Option<Vec<u32>> = None;
        if parts.is_empty() {
            all.push((Digits::Same, len));
        }
        for one in parts {
            let many = len > SAMPLE.get().saturating_mul(4);
            // (a million texts nearly all different are not numbered to say that they are too many)
            if many && !self.few_values_of(u, one, len, Some(most))? {
                return Ok(None);
            }
            if let Some(made) = self.classes_of(u, one)? {
                let card = made.card;
                all.push((Digits::Classes(made), card));
                continue;
            }
            if many && !self.few_values_of(u, one, len, None)? {
                return Ok(None);
            }
            let Some(made) = self.by_value_of(u, one, None)? else {
                return Ok(None);
            };
            if let Some(e) = &made.err {
                let bad = bad.get_or_insert_with(|| vec![0; len]);
                for (b, k) in bad.iter_mut().zip(e.of.iter()).looking() {
                    *b |= u32::from(*k != 0);
                }
            }
            if matches!(made.data, Data::Const(_)) {
                continue;
            }
            let Some((of, card)) = apart(&made, len) else {
                return Ok(None);
            };
            all.push((Digits::Codes(of), card));
        }
        // (values that are errors have cells of their own: no row may be there)
        let fails = bad.is_some();
        all.extend(bad.map(|bad| (Digits::Codes(Arc::new(bad)), 2)));
        let card = all
            .iter()
            .try_fold(1usize, |k, (_, c)| k.checked_mul((*c).max(1)));
        let Some(card) = card.filter(|k| *k <= most) else {
            return Ok(None);
        };
        Ok(Some(Told {
            data: Some(By::Column(data)),
            through,
            digits: all,
            card,
            fails,
            test: false,
        }))
    }

    /// What tells the cells apart by `one`, when it reads a part of the values of its column; `None`: it does not, or has
    /// more than `most` values.
    fn told_by_a_part(&mut self, u: &Under<'_>, one: &One<'_>, most: usize) -> Out<Option<Told>> {
        let n = self.eng.rows(u.t)?;
        let Some(part) = self.parted(u, one, n)? else {
            return Ok(None);
        };
        let Some(made) = self.by_part(u, one, &part)? else {
            return Ok(None);
        };
        let (of, card) = numbered(&made, part.of.len());
        Ok((card <= most).then(|| Told {
            data: Some(part.by),
            through: None,
            digits: vec![(Digits::Codes(of), card)],
            card,
            fails: false,
            test: false,
        }))
    }

    /// Whether `one`, a condition that reads only whether its column has a value, holds of a blank and of any other value;
    /// `None`: it reads more, or is an error of either.
    fn of_blanks_alone(&mut self, u: &Under<'_>, one: &One<'_>) -> Out<Option<OfBlanks>> {
        let Read::Own(c) = one.of else {
            return Ok(None);
        };
        if !parts::reads_blanks_alone(u, one) {
            return Ok(None);
        }
        let data = self.eng.col_values(c)?;
        let blanks = data.blank_codes();
        let mut others = (0..data.values.len()).filter(|k| blanks.binary_search(k).is_err());
        let Some(other) = others.next() else {
            return Ok(None);
        };
        let made = self.by_value_of(u, one, Some(vec![0, row_number(other)]))?;
        let holds = |c: &Column, i: usize| truth(&c.get(i)).ok();
        let Some((blank, other)) = made
            .filter(|c| !c.fails())
            .and_then(|c| holds(&c, 0).zip(holds(&c, 1)))
        else {
            return Ok(None);
        };
        #[cfg(test)]
        OF_BLANKS.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(OfBlanks {
            data,
            blanks,
            blank,
            other,
        }))
    }

    /// Whether the columns that `x` reads in the rows of the layer `k` are the table's own, none made of them: what one
    /// row says of a column made says nothing of the others.
    fn reads_own(&mut self, u: &Under<'_>, x: &X, k: usize) -> bool {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let mut rows = needs.rows.iter().filter(|(r, _)| *r == u.own(k));
        rows.all(|(_, i)| matches!(u.origin(k, *i), Some(Origin::Own(_))))
    }

    /// The small numbers of the values of `one`; `None`: it has too many, or they are told in another way.
    fn classes_of(&mut self, u: &Under<'_>, one: &One<'_>) -> Out<Option<Classes>> {
        let (Read::Own(c) | Read::Led(c)) = one.of;
        let Some(x) = one.x.filter(|x| self.reads_own(u, x, one.layer)) else {
            return Ok(None);
        };
        let (dict, data) = (self.dict(c)?, self.eng.col_values(c)?);
        // (one row that says which column each part of the expression reads)
        let codes: Codes = Arc::new(vec![0]);
        let f = Frame::new(
            1,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0])))),
            Rc::clone(&u.f.ctx),
        );
        let of = Column::of(Data::Coded(dict, Arc::clone(&codes)));
        let rest = Rest::Codes(one.of, of.clone());
        if !self.ready(u, x, one.layer, &f, &rest, MAX_DEPTH)? {
            return Ok(None);
        }
        let led = matches!(one.of, Read::Led(_)).then(|| (Rc::clone(&f), c, of));
        let was = std::mem::replace(&mut self.led_to, led);
        let made = self.classes(x, &f, (&data, &codes));
        self.led_to = was;
        made
    }

    /// The one row in which what `x`, in the rows of the layer `k`, reads of the table is told, and which column each
    /// code there marks; `None`: it reads a text made, or a column that has no code in each row.
    fn marked(&mut self, u: &Under<'_>, x: &X, k: usize, n: usize) -> Out<Option<(Rc<Frame>, Vec<Marked>)>> {
        let mut reads = Reads::default();
        if !self.reads_own(u, x, k) || !self.read_by(u, x, k, &[], &mut reads, MAX_DEPTH) {
            return Ok(None);
        }
        let f = Frame::new(
            1,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0])))),
            Rc::clone(&u.f.ctx),
        );
        let mut marked = Vec::new();
        let mut cols = vec![Column::constant(V::Blank); u.cols.len()];
        for read in reads.of {
            // (what rows lead to is asked of the table's own rows)
            let Read::Own(c) = read else { return Ok(None) };
            let data = self.eng.col_values(c)?;
            let mark: Codes = Arc::new(vec![0]);
            let one = Column::of(Data::Coded(self.dict(c)?, Arc::clone(&mark)));
            for (slot, _) in cols.iter_mut().zip(&u.cols).filter(|(_, own)| **own == c) {
                *slot = one.clone();
            }
            let whole = data.values.kinds().all(Kinds::INT) && !data.values.kinds().none();
            let even = whole && (data.codes.affine().is_some() || self.eng.numbers_in_rows(&data, n, 1));
            let held = data.derived.get();
            // (each of them, whatever its id, is one that a double holds)
            let small = |(ids, _, base, step): (&scan::Packed, u32, i64, i64)| {
                let last = step
                    .checked_mul(i64::from(ids.max_id()))
                    .and_then(|x| x.checked_add(base));
                whole::is_small(base) && last.is_some_and(whole::is_small)
            };
            marked.push(Marked {
                mark,
                even: even && super::super::blocks::even(&data, &held).is_some_and(small),
                values: Arc::clone(&data),
                by: data,
                through: None,
            });
        }
        let rel = Rel {
            n: 1,
            cols,
            model: None,
        };
        if !self.ready(u, x, k, &f, &Rest::Rows(rel), MAX_DEPTH)? {
            return Ok(None);
        }
        Ok(Some((f, marked)))
    }

    /// Whether numbers that `goal` adds up are seen, by some values of the column they are made of, not to be added in
    /// the pass: errors, or whole numbers past what a double holds.
    fn sums_refused(&mut self, u: &mut Under<'_>, goal: &Goal<'_>, top: usize) -> Out<bool> {
        for fold in goal.folds {
            let Some((rows, body)) = fold.body else { continue };
            u.top_is(rows);
            let made = match body {
                X::Row(r, i) if *r == rows => u.origin(top, *i),
                _ => Some(Origin::Made(top, body)),
            };
            let Some(Origin::Made(k, x)) = made else { continue };
            let mut own = Vec::new();
            if !self.parts(u, (x, k), &[], &mut own, MAX_DEPTH) {
                return Ok(true);
            }
            let [one] = own.as_slice() else { continue };
            let (Read::Own(c) | Read::Led(c)) = one.of;
            let len = self.dict(c)?.len();
            if len <= SAMPLE.get().saturating_mul(4) || !one.x.is_some_and(|o| std::ptr::eq(o, x)) {
                continue;
            }
            let Some(made) = self.by_value_of(u, one, Some(sampled(len)))? else {
                return Ok(true);
            };
            let past = |i: usize| match &*made.get(i) {
                V::Whole(_) => true,
                V::Num(x) => fold.whole && whole::is_past(*x),
                _ => false,
            };
            if made.fails() || (0..SAMPLE.get()).any(past) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Run::told_in_rows`] where the columns that `x` reads have the same values together again and again: it is computed
    /// for each different set of them. `None`: they have not.
    fn told_by_sets(
        &mut self,
        u: &Under<'_>,
        x: &X,
        k: usize,
        (marked, n): (&[Marked], usize),
    ) -> Out<Option<Told>> {
        if n <= SETS.get().saturating_mul(4) {
            return Ok(None);
        }
        let some = |i: usize| i.saturating_mul(n / SETS.get());
        let set = |i: usize| -> Vec<u32> {
            marked
                .iter()
                .map(|m| m.by.codes.get(some(i)).unwrap_or(0))
                .collect()
        };
        // (all the sets there may be are fewer than the rows, or a sample has few)
        let mut all = marked.iter().map(|m| m.by.values.len());
        let few = all
            .try_fold(1usize, |k, n| k.checked_mul(n))
            .is_some_and(|k| k <= n);
        if !few
            && (0..SETS.get())
                .map(set)
                .collect::<HashSet<_>>()
                .len()
                .saturating_mul(4)
                > SETS.get()
        {
            return Ok(None);
        }
        let mut parts = Vec::with_capacity(marked.len());
        for m in marked {
            self.step(n, n.saturating_mul(4))?;
            let codes = Arc::new(scan::mapped(m.by.codes.col(), |c| c));
            parts.push((codes, m.by.values.len()));
        }
        self.step(n.saturating_mul(parts.len()), n.saturating_mul(8))?;
        let g = self.combined(n, &parts)?;
        drop(parts);
        let m = g.first.len();
        let f = Frame::new(
            m,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; m])))),
            Rc::clone(&u.f.ctx),
        );
        let rel = Rel {
            n: m,
            cols: Vec::new(),
            model: Some((u.t, Some(Arc::new(g.first)))),
        };
        let made = self.computed_at(u, x, k, &f, &Rest::Rows(rel), MAX_DEPTH)?;
        let Some((of, card)) = made.filter(|c| !c.fails()).and_then(|c| apart(&c, m)) else {
            return Ok(None);
        };
        Ok(Some(Told {
            data: None,
            through: Some(Arc::new(g.of)),
            card,
            digits: vec![(Digits::Codes(of), card)],
            fails: false,
            test: false,
        }))
    }

    /// Whether a sample of the rows says that `x` has more different values than a pass has cells: of `s` rows drawn among
    /// `d` values, all as frequent, some `s² / 2d` have the value of another, and more where some values are frequent.
    fn sampled_apart(&mut self, u: &Under<'_>, x: &X, k: usize, n: usize) -> Out<bool> {
        if n <= SETS.get().saturating_mul(4) {
            return Ok(false);
        }
        let some = pool::table(SETS.get(), |i| row_number(i.saturating_mul(n / SETS.get())));
        let f = Frame::new(
            SETS.get(),
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; SETS.get()])))),
            Rc::clone(&u.f.ctx),
        );
        let rel = Rel {
            n: SETS.get(),
            cols: Vec::new(),
            model: Some((u.t, Some(Arc::new(some)))),
        };
        let made = self.computed_at(u, x, k, &f, &Rest::Rows(rel), MAX_DEPTH)?;
        let Some((of, _)) = made.filter(|c| !c.fails()).and_then(|c| apart(&c, SETS.get())) else {
            return Ok(false);
        };
        let again = SETS.get().saturating_sub(of.iter().collect::<HashSet<_>>().len());
        Ok(again.saturating_mul(2).saturating_mul(most_cells(n)) < SETS.get().saturating_mul(SETS.get()))
    }

    /// The small numbers of the values that `x`, in the rows of the layer `k`, has in each row of the table.
    fn told_in_rows(&mut self, u: &Under<'_>, x: &X, k: usize, n: usize) -> Out<Option<Told>> {
        let Some((f, marked)) = self.marked(u, x, k, n)? else {
            return Ok(None);
        };
        if self.sampled_apart(u, x, k, n)? {
            return Ok(None);
        }
        if let Some(told) = self.told_by_sets(u, x, k, (&marked, n))? {
            return Ok(Some(told));
        }
        Ok(self.classes_in_rows(x, &f, &marked, n)?.map(|made| Told {
            data: None,
            through: None,
            card: made.card,
            digits: vec![(Digits::Classes(made), 1)],
            fails: false,
            test: false,
        }))
    }

    /// `x`, in the rows of the layer `k`, in every row of the table.
    fn by_row(&mut self, u: &Under<'_>, x: &X, k: usize, n: usize) -> Out<Option<Column>> {
        let f = Frame::new(
            n,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; n])))),
            Rc::clone(&u.f.ctx),
        );
        let rel = Rel {
            n,
            cols: Vec::new(),
            model: Some((u.t, None)),
        };
        let made = self.computed_at(u, x, k, &f, &Rest::Rows(rel), MAX_DEPTH)?;
        Ok(made.filter(|c| !c.fails()))
    }

    /// Notes the columns made that `x`, in the rows of the layer `k`, reads.
    fn asks(&mut self, u: &Under<'_>, x: &X, k: usize, out: &mut BTreeSet<*const X>, depth: usize) {
        let Some(d) = depth.checked_sub(1) else { return };
        let mut read = |x: &X, k: usize| self.asks(u, x, k, out, d);
        match x {
            X::Row(r, i) if *r == u.own(k) => {
                if let Some(Origin::Made(j, x)) = u.origin(k, *i)
                    && out.insert(std::ptr::from_ref(x))
                {
                    self.asks(u, x, j, out, d);
                }
            }
            X::Fun(_, xs) => xs.iter().for_each(|x| read(x, k)),
            X::Cmp(_, _, xs) => xs.iter().for_each(|x| read(x, k)),
            X::If(xs) => xs.iter().take(1).for_each(|x| read(x, k)),
            X::Both(_, xs) => xs.iter().take(1).for_each(|x| read(x, k)),
            X::First(xs) => xs.iter().take(1).for_each(|x| read(x, k)),
            X::Named(_, x) | X::Blank(x) | X::Let(_, x) => read(x, k),
            _ => {}
        }
    }

    /// Whether `x`, a column that the layer `k` makes, has a value for every value of the one column it reads; `false`: not,
    /// or it reads several.
    fn valued_all_over(&mut self, u: &Under<'_>, x: &X, k: usize) -> Out<bool> {
        let mut parts = Vec::new();
        if !self.parts(u, (x, k), &[], &mut parts, MAX_DEPTH) {
            return Ok(false);
        }
        match parts.as_slice() {
            [one] if one.x.is_some_and(|o| std::ptr::eq(o, x)) => {
                Ok(self.by_value_of(u, one, None)?.is_some_and(|c| !c.fails()))
            }
            _ => Ok(false),
        }
    }

    /// What tells the cells apart by the columns that `parts` read, each alone, and how many cells there may be; `None`:
    /// more than `most`.
    fn told_cells(
        &mut self,
        u: &Under<'_>,
        parts: &[One<'_>],
        most: usize,
    ) -> Out<Option<(Vec<Told>, usize)>> {
        let reads: BTreeSet<Read> = parts.iter().map(|p| p.of).collect();
        let mut sizes: Vec<(usize, Read)> = Vec::new();
        for read in reads {
            let (Read::Own(c) | Read::Led(c)) = read;
            sizes.push((self.dict(c)?.len().max(1), read));
        }
        sizes.sort_unstable();
        // (the smallest columns are told by their codes, as long as the cells are few)
        let (mut told, mut cells) = (Vec::new(), 1usize);
        for (len, read) in sizes {
            let raw = parts.iter().any(|p| p.of == read && p.x.is_none());
            let few = cells.saturating_mul(len) <= RAW_CELLS.get().min(most);
            let own: Vec<One<'_>> = match raw || few {
                true => Vec::new(),
                false => parts.iter().filter(|p| p.of == read).copied().collect(),
            };
            if raw && cells.saturating_mul(len) > most {
                return Ok(None);
            }
            // (what is told by a part of its values reads neither them nor their codes)
            let mut left = Vec::with_capacity(own.len());
            for one in &own {
                let part = self.told_by_a_part(u, one, most.checked_div(cells).unwrap_or(1))?;
                match part {
                    Some(t) => {
                        cells = cells.saturating_mul(t.card.max(1));
                        told.push(t);
                    }
                    None => left.push(*one),
                }
            }
            if left.is_empty() && !own.is_empty() {
                continue;
            }
            let own = left;
            let Some(t) = self.told_by_parts(u, read, &own, most.checked_div(cells).unwrap_or(1))? else {
                return Ok(None);
            };
            cells = cells.saturating_mul(t.card.max(1));
            told.push(t);
        }
        Ok(Some((told, cells)))
    }

    /// The pass itself.
    fn passed(&mut self, u: Under<'_>, tests: &[(usize, &X)], goal: &Goal<'_>) -> Out<Option<Passed>> {
        let n = self.eng.rows(u.t)?;
        if n < LEAST.get() {
            return Ok(None);
        }
        // the rows of the folds are those of the last layer
        let top = u.layers.len();
        let mut u = u;
        // (an iterator's rows are one more layer, each with a number of its own)
        u.layers.push(Layer {
            own: usize::MAX,
            makes: None,
        });
        // what tells the cells: the parts of each column that is an expression
        type Parts<'t> = (Option<(usize, &'t X)>, Vec<One<'t>>);
        let mut keys: Vec<Parts<'_>> = Vec::new();
        for i in goal.by {
            match u.origin(top, *i) {
                Some(Origin::Own(i)) => {
                    let Some(c) = u.cols.get(i) else { return Ok(None) };
                    let one = One {
                        of: Read::Own(*c),
                        x: None,
                        layer: 0,
                    };
                    keys.push((None, vec![one]));
                }
                Some(Origin::Made(j, x)) => {
                    let mut parts = Vec::new();
                    if !self.parts(&u, (x, j), &[], &mut parts, MAX_DEPTH) {
                        return Ok(None);
                    }
                    keys.push((Some((j, x)), parts));
                }
                None => return Ok(None),
            }
        }
        // (an error of a column is one of its table: a column that some row may not read has a value in every row, or another
        // way says which has none)
        let mut asked: BTreeSet<*const X> = BTreeSet::new();
        for i in goal.by {
            if let Some(Origin::Made(j, x)) = u.origin(top, *i) {
                asked.insert(std::ptr::from_ref(x));
                self.asks(&u, x, j, &mut asked, MAX_DEPTH);
            }
        }
        for (k, x) in tests {
            self.asks(&u, x, *k, &mut asked, MAX_DEPTH);
        }
        for (rows, x) in goal.folds.iter().filter_map(|f| f.body) {
            u.top_is(rows);
            self.asks(&u, x, top, &mut asked, MAX_DEPTH);
        }
        let mut unread: Vec<(usize, &X)> = Vec::new();
        for (k, l) in u.layers.iter().enumerate() {
            for x in l.makes.map_or(&[][..], |(_, xs)| xs) {
                let certain = matches!(x, X::Const(_) | X::Row(..) | X::Related(..));
                if !certain && !asked.contains(&std::ptr::from_ref(x)) {
                    unread.push((k, x));
                }
            }
        }
        for (k, x) in unread {
            if !self.valued_all_over(&u, x, k)? {
                return Ok(None);
            }
        }
        if self.sums_refused(&mut u, goal, top)? {
            return Ok(None);
        }
        let most = most_cells(n);
        let parts: Vec<One<'_>> = keys.iter().flat_map(|(_, parts)| parts).copied().collect();
        let (mut told, mut cells) = match self.told_cells(&u, &parts, most)? {
            Some(told) => told,
            // (an expression of several columns of many values has few itself, or another way is taken)
            None => {
                let several = |p: &[One<'_>]| p.iter().map(|p| p.of).collect::<BTreeSet<_>>().len() > 1;
                let (mut own, mut parts, mut cells) = (Vec::new(), Vec::new(), 1usize);
                for (x, all) in &keys {
                    let Some((k, x)) = x.filter(|_| several(all)) else {
                        parts.extend(all.iter().copied());
                        continue;
                    };
                    let Some(t) = self.told_in_rows(&u, x, k, n)? else {
                        return Ok(None);
                    };
                    cells = cells.saturating_mul(t.card.max(1));
                    own.push(t);
                }
                if own.is_empty() || cells > most {
                    return Ok(None);
                }
                let Some((told, more)) = self.told_cells(&u, &parts, most / cells)? else {
                    return Ok(None);
                };
                own.extend(told);
                (own, cells.saturating_mul(more))
            }
        };
        // the rows kept
        let mut kept: Vec<(By, Vec<bool>)> = Vec::new();
        let mut masks: Vec<Vec<bool>> = Vec::new();
        let mut within: Vec<Arc<Limits>> = Vec::new();
        for (k, x) in tests {
            // (a limit on a column of many numbers: a comparison a row, none for each value)
            if u.rows_of_table(*k)
                && let Some((_, c)) = self.reads_one(u.t, u.own(*k), x)
                && let Some(filter) = self.limits_told((u.t, u.own(*k)), c, x, &u.f)?
                && let FKind::Limits(l) = filter.kind
            {
                if !l.keep_all() {
                    within.push(l);
                }
                continue;
            }
            // (dates, or decimal numbers, of many: compared where they are stored)
            if u.rows_of_table(*k)
                && let Some((_, c)) = self.reads_one(u.t, u.own(*k), x)
                && let Some(own) = self.values_compared(u.own(*k), c, x, &u.f)?
            {
                let data = self.eng.col_values(c)?;
                let certain = data.codes.known_blank() == Some(false);
                if !own
                    .iter()
                    .enumerate()
                    .all(|(i, holds)| *holds || certain && i == 0)
                {
                    kept.push((By::Column(data), own));
                }
                continue;
            }
            let mut own = Vec::new();
            let by_value = match self.parts(&u, (x, *k), &[], &mut own, MAX_DEPTH) {
                false => None,
                true => match own.as_slice() {
                    [one] if one.x.is_some_and(|o| std::ptr::eq(o, u.made_by(x, *k))) => Some(*one),
                    _ => None,
                },
            };
            let holds = |c: &Column, len: usize| -> Option<Vec<bool>> {
                if c.fails() {
                    return None;
                }
                if let Data::Flags(all) = &c.data {
                    return all.get(..len).map(<[bool]>::to_vec);
                }
                let all = collected(len, |i| truth(&c.get(i)).ok());
                all.into_iter().collect()
            };
            let Some(one) = by_value else {
                let Some(c) = self.by_row(&u, x, *k, n)? else {
                    return Ok(None);
                };
                let Some(mask) = holds(&c, n) else {
                    return Ok(None);
                };
                match u.rows_of_table(*k) {
                    true => masks.push(mask),
                    false => told.push(Told::test(None, &mask)),
                }
                continue;
            };
            // (whether there is a value: known for all of them at once)
            if let Some(blanks) = self.of_blanks_alone(&u, &one)? {
                if !blanks.of_all() {
                    let (data, own) = blanks.by(&told);
                    match u.rows_of_table(*k) {
                        true => kept.push((data, own)),
                        false => told.push(Told::test(Some(data), &own)),
                    }
                }
                continue;
            }
            let part = match self.parted(&u, &one, n)? {
                None => None,
                Some(part) => {
                    let made = self.by_part(&u, &one, &part)?;
                    let own = made.and_then(|c| holds(&c, part.of.len()));
                    own.map(|own| (part.by, own, Some(part.of)))
                }
            };
            let (data, own, codes) = if let Some(part) = part {
                part
            } else {
                let (Read::Own(c) | Read::Led(c)) = one.of;
                let len = self.dict(c)?.len();
                let made = self.by_value_of(&u, &one, None)?;
                let Some(own) = made.and_then(|c| holds(&c, len)) else {
                    return Ok(None);
                };
                let Some((read, _, through)) = self.read_as(&u, one.of)? else {
                    return Ok(None);
                };
                let own = match &through {
                    None => own,
                    Some(to) => gathered(&own, to),
                };
                (By::Column(self.eng.col_values(read)?), own, through)
            };
            // (what holds of every value that rows have drops none, whatever the layer it is asked in)
            let certain = match one.of {
                Read::Own(c) => self.eng.col_values(c)?.codes.known_blank() == Some(false),
                Read::Led(_) => false,
            };
            let blank = |i: usize| match &codes {
                None => i == 0,
                Some(codes) => codes.get(i) == Some(&0),
            };
            if (own.iter().enumerate()).all(|(i, holds)| *holds || certain && blank(i)) {
                continue;
            }
            match u.rows_of_table(*k) {
                true => kept.push((data, own)),
                false => told.push(Told::test(Some(data), &own)),
            }
        }
        for _ in told.iter().filter(|t| t.test) {
            cells = cells.saturating_mul(2);
        }
        if cells > MOST_CELLS.get() {
            return Ok(None);
        }
        let mask = match u.f.ctx.base.filters.is_empty() {
            true => None,
            false => self.eng.mask(&u.f.ctx.base, u.t)?,
        };
        if mask.as_ref().is_some_and(|m| m.len() < n) {
            return Ok(None);
        }
        // the numbers added up
        let (mut sources, mut adds) = (Vec::new(), Vec::new());
        let mut met: Vec<(*const X, usize, Kind)> = Vec::new();
        for fold in goal.folds {
            let Some((rows, body)) = fold.body else {
                adds.push(Adds::Rows);
                continue;
            };
            u.top_is(rows);
            // (a column made is read where it is made)
            let (x, k) = match body {
                X::Row(r, i) if *r == rows => match u.origin(top, *i) {
                    Some(Origin::Made(j, x)) => (x, j),
                    Some(Origin::Own(_)) => (body, top),
                    None => return Ok(None),
                },
                _ => (body, top),
            };
            if let Some((_, at, kind)) = met.iter().find(|(p, ..)| std::ptr::eq(*p, x)) {
                adds.push(Adds::At(*at, *kind));
                continue;
            }
            let mut own = Vec::new();
            if !self.parts(&u, (x, k), &[], &mut own, MAX_DEPTH) {
                return Ok(None);
            }
            let source = match own.as_slice() {
                [] => {
                    let one = Frame::new(
                        1,
                        Some((Rc::clone(&u.f), Some(Arc::new(vec![0])))),
                        Rc::clone(&u.f.ctx),
                    );
                    let none = Rest::Rows(Rel::none());
                    let made = match x {
                        X::Const(v) => Some(Column::constant(v.clone())),
                        x => self.computed_at(&u, x, k, &one, &none, MAX_DEPTH)?,
                    };
                    match made {
                        Some(c) if !c.fails() && same(fold.of, &c.get(0), 1, n).is_some() => {
                            adds.push(Adds::Same(c.get(0).into_owned()));
                        }
                        _ => return Ok(None),
                    }
                    continue;
                }
                [one] if one.x.is_some_and(|o| std::ptr::eq(o, x)) => self.numbers_of(&u, one, n, cells)?,
                _ => {
                    let made = match self.marked(&u, x, k, n)? {
                        Some((f, marked)) => self.numbers_in_rows_of(x, &f, &marked, n)?,
                        None => None,
                    };
                    if let Some(made) = made {
                        let kind = if made.dates { Kind::Date } else { Kind::Num };
                        let of = Values::Made(Box::new(made));
                        Some((
                            Source {
                                data: None,
                                through: None,
                                of,
                            },
                            kind,
                        ))
                    } else if goal.by.is_empty() {
                        // (all the rows together are added up as soon once their numbers are made)
                        None
                    } else {
                        let made = self.by_row(&u, x, k, n)?;
                        made.and_then(|c| in_order(&c, n)).map(|(v, kind)| {
                            let of = Values::InOrder(v);
                            (
                                Source {
                                    data: None,
                                    through: None,
                                    of,
                                },
                                kind,
                            )
                        })
                    }
                }
            };
            let Some((source, kind)) = source else {
                return Ok(None);
            };
            // (whole numbers past what a double holds are told as such, and these are not)
            if fold.whole && matches!(source.of, Values::Real(_)) {
                return Ok(None);
            }
            met.push((std::ptr::from_ref(x), sources.len(), kind));
            adds.push(Adds::At(sources.len(), kind));
            sources.push(source);
        }
        // (the least and the largest are asked for, or say whether whole numbers were past a double)
        let sums_alone = goal
            .folds
            .iter()
            .all(|f| matches!(f.of, "SUMX" | "COUNTX" | "COUNTAX"));
        let ends = !sums_alone || goal.folds.iter().any(|f| f.whole);
        // the pass
        let mut added = Vec::with_capacity(sources.len());
        let derived = |s: &Source| match &s.data {
            Some(By::Column(d)) => Some(d.derived.get()),
            _ => None,
        };
        let held: Vec<_> = sources
            .iter()
            .filter(|s| matches!(s.of, Values::InRows))
            .map(derived)
            .collect();
        let mut in_rows = held.iter();
        let other = std::sync::atomic::AtomicBool::new(false);
        let fills: Vec<_> = sources
            .iter()
            .filter_map(|s| match &s.of {
                Values::Made(rowed) => Some(|from: usize, out: &mut [f64]| {
                    if !rowed.fill(from, out) {
                        other.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }),
                _ => None,
            })
            .collect();
        let mut made_in_rows = fills.iter().map(|f| f as &scan::Fill<'_>);
        for s in &sources {
            match &s.of {
                Values::InOrder(v) => {
                    added.push(Added::Rows(v));
                    continue;
                }
                Values::Made(_) => {
                    let Some(fill) = made_in_rows.next() else {
                        return Ok(None);
                    };
                    added.push(Added::Made(fill));
                    continue;
                }
                _ => {}
            }
            let Some(data) = &s.data else { return Ok(None) };
            let (col, codes) = (data.col(), data.len());
            let at = |c: u32| match &s.through {
                None => c as usize,
                Some(to) => to.get(c as usize).map_or(usize::MAX, |c| *c as usize),
            };
            added.push(match (&s.of, data) {
                (Values::InRows, By::Column(data)) => {
                    let by_row = in_rows.next().and_then(|d| d.as_ref());
                    let by_row = by_row.and_then(|d| d.by_value.get()).and_then(Option::as_ref);
                    let first = bicraft_vertipaq::FIRST_DATA_ID;
                    let made = match (data.codes.affine(), by_row) {
                        (Some((ids, base, step)), _) => {
                            Added::even((ids, scan::IdValues::Affine { first, base, step }))
                        }
                        (_, Some(by_row)) => Added::even(by_row.summed()),
                        _ => None,
                    };
                    match made {
                        Some(made) => made,
                        None => return Ok(None),
                    }
                }
                (Values::Whole(v), _) => {
                    Added::whole(col, codes, |c| v.get(at(c)).copied().unwrap_or(Added::NO_WHOLE))
                }
                (Values::InOrder(_) | Values::Made(_), _) => continue,
                (Values::OnGrid(values), _) => match Added::on_grid(col, values, ends) {
                    Some(made) => made,
                    None => return Ok(None),
                },
                (Values::InRows | Values::Stored, By::Part(..) | By::Together(..)) => return Ok(None),
                (Values::Stored, By::Column(data)) => {
                    let (Some(ids), Some(ById::Reals(values))) =
                        (data.codes.col_packed(), data.values.numbers_by_id())
                    else {
                        return Ok(None);
                    };
                    let first = bicraft_vertipaq::FIRST_DATA_ID;
                    Added::Stored { ids, first, values }
                }
                (Values::Real(v), _) => {
                    let none = f64::from_bits(Added::NO_REAL);
                    Added::real(col, codes, |c| v.get(at(c)).copied().unwrap_or(none))
                }
            });
        }
        let Some(spans) = within.iter().map(|l| l.span()).collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let pass = OnePass {
            rows: n,
            spans,
            parts: told
                .iter()
                .map(|t| match &t.data {
                    Some(d) => Part::new(d.col(), d.len(), t.card, |codes| t.of_each(codes)),
                    None => Part::of_rows(n, t.card, |rows| t.of_each(rows)),
                })
                .collect(),
            kept: kept
                .iter()
                .map(|(d, holds)| {
                    let of = |c: u32| holds.get(c as usize) == Some(&true);
                    Kept::new(d.col(), d.len(), of)
                })
                .collect(),
            masks: mask
                .iter()
                .map(|m| m.as_slice())
                .chain(masks.iter().map(Vec::as_slice))
                .filter_map(|m| m.get(..n))
                .collect(),
            added,
            sums_alone,
        };
        self.step(n, cells.saturating_mul(pass.cell_bytes()))?;
        let Some(made) = pass.run() else {
            return Ok(None);
        };
        drop(pass);
        if other.into_inner() {
            return Ok(None);
        }
        // (whole numbers together past what a double holds are added as such, and these were not)
        if made.iter().any(|c| past_doubles(goal, &adds, &c.totals)) {
            return Ok(None);
        }
        // (a value that is an error in a row kept: which one is told by another way)
        let mut below = 1usize;
        let mut holds: Vec<bool> = vec![true; made.len()];
        for t in told.iter().rev() {
            let digit = |c: &Cell| c.cell.checked_div(below).unwrap_or(0) % t.card.max(1);
            if t.fails && made.iter().any(|c| digit(c) % 2 == 1) {
                return Ok(None);
            }
            if t.test {
                for (h, c) in holds.iter_mut().zip(&made) {
                    *h &= digit(c) == 1;
                }
            }
            below = below.saturating_mul(t.card.max(1));
        }
        self.joined_cells(&u, goal, (top, n), (made, &holds), &adds)
    }

    /// The groups the cells `made` are, by what each groups by at its first row.
    fn joined_cells(
        &mut self,
        u: &Under<'_>,
        goal: &Goal<'_>,
        (top, n): (usize, usize),
        (made, holds): (Vec<Cell>, &[bool]),
        adds: &[Adds],
    ) -> Out<Option<Passed>> {
        let m = made.len();
        let first = Some(Arc::new(made.iter().map(|c| c.first).collect::<Vec<u32>>()));
        let f = Frame::new(
            m,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; m])))),
            Rc::clone(&u.f.ctx),
        );
        let rel = Rel {
            n: m,
            cols: Vec::new(),
            model: Some((u.t, first)),
        };
        let mut keys = Vec::with_capacity(goal.by.len());
        for i in goal.by {
            let c = match u.origin(top, *i) {
                Some(Origin::Own(i)) => Some(self.rel_column(&rel, i)?),
                Some(Origin::Made(j, x)) => {
                    self.computed_at(u, x, j, &f, &Rest::Rows(rel.clone()), MAX_DEPTH)?
                }
                None => None,
            };
            match c {
                Some(c) if c.fails() => return Ok(None),
                Some(c) if matches!(&c.data, Data::Coded(Dict::Model(..), _)) => keys.push(c),
                // (texts that are one value have one spelling in the whole column, that of its first row: the
                // first of some cell)
                Some(c) => keys.push(self.spelled_once(c, m)?),
                None => return Ok(None),
            }
        }
        // (the cells of rows that no condition drops)
        let (mut made, mut m) = (made, m);
        if holds.contains(&false) {
            let mut each = holds.iter();
            made.retain(|_| each.next() == Some(&true));
            let picked: Vec<u32> = (0..m)
                .filter(|i| holds.get(*i) == Some(&true))
                .map(row_number)
                .collect();
            let picked = Some(Arc::new(picked));
            keys = keys.iter().map(|c| self.at(c, &picked)).collect::<Out<_>>()?;
            m = made.len();
        }
        let g = match goal.by.is_empty() {
            true => super::super::cols::Groups {
                of: vec![0; m],
                first: (0..m.min(1)).map(row_number).collect(),
            },
            false => self.different(&keys, m, &None, 1)?,
        };
        let count = g.first.len();
        let mut rows = vec![0u64; count];
        let mut totals: Vec<Vec<Total>> = vec![Vec::new(); count];
        for (c, of) in made.into_iter().zip(&g.of) {
            let (Some(k), Some(t)) = (rows.get_mut(*of as usize), totals.get_mut(*of as usize)) else {
                continue;
            };
            *k = k.saturating_add(c.rows);
            match t.is_empty() {
                true => *t = c.totals,
                false => t.iter_mut().zip(&c.totals).for_each(|(a, b)| a.merge(b)),
            }
        }
        // (nor are those of a group of several cells, each of which was short of it)
        if totals.iter().any(|t| past_doubles(goal, adds, t)) {
            return Ok(None);
        }
        let first = Some(Arc::new(g.first));
        let keys = keys.iter().map(|c| self.at(c, &first)).collect::<Out<Vec<_>>>()?;
        let mut folded = Vec::with_capacity(adds.len());
        for (fold, a) in goal.folds.iter().zip(adds) {
            let k = |i: usize| rows.get(i).copied().unwrap_or(0);
            let of = (fold.of, fold.whole);
            folded.push(built(count, |i| match a {
                Adds::Rows => Ok(V::Num(k(i) as f64)),
                Adds::Same(v) => Ok(same(of.0, v, k(i), n).unwrap_or(V::Blank)),
                Adds::At(at, kind) => match totals.get(i).and_then(|t| t.get(*at)) {
                    Some(t) => value(of, t, *kind),
                    None => Ok(V::Blank),
                },
            }));
        }
        #[cfg(test)]
        PASSES.with(|p| p.set(p.get().saturating_add(1)));
        Ok(Some(Passed { count, keys, folded }))
    }

    /// The numbers that `one` gives by value; `None`: something else than numbers of one kind.
    fn numbers_of(
        &mut self,
        u: &Under<'_>,
        one: &One<'_>,
        n: usize,
        cells: usize,
    ) -> Out<Option<(Source, Kind)>> {
        let Some((own, c, through)) = self.read_as(u, one.of)? else {
            return Ok(None);
        };
        let data = self.eng.col_values(own)?;
        let (Read::Own(read) | Read::Led(read)) = one.of;
        let raw = match (one.x, one.of) {
            (Some(X::Row(_, i)), Read::Own(_)) => matches!(u.origin(one.layer, *i), Some(Origin::Own(_))),
            _ => false,
        };
        if raw {
            let kinds = data.values.kinds();
            let kind = match () {
                () if kinds.none() => None,
                () if kinds.all(Kinds::INT) => Some(Kind::Num),
                () if kinds.all(Kinds::CURRENCY) => Some(Kind::Units),
                () => None,
            };
            // (doubles where the file holds them, read by data id)
            let dated = data.values.doubles(0, &mut [0.0]);
            let real = dated.or((!kinds.none() && kinds.all(Kinds::REAL)).then_some(false));
            if let Some(date) = real
                && let Some(values) = self.eng.reals_of(c, &data, n)?
            {
                let kind = if date { Kind::Date } else { Kind::Num };
                return Ok(Some((
                    Source {
                        data: Some(By::Column(data)),
                        through: None,
                        of: Values::OnGrid(values),
                    },
                    kind,
                )));
            }
            if let Some(date) = dated
                && data.codes.col_packed().is_some()
                && matches!(data.values.numbers_by_id(), Some(ById::Reals(_)))
            {
                let kind = if date { Kind::Date } else { Kind::Num };
                let of = Values::Stored;
                return Ok(Some((
                    Source {
                        data: Some(By::Column(data)),
                        through: None,
                        of,
                    },
                    kind,
                )));
            }
            if let Some(kind) = kind
                && (data.codes.affine().is_some() || self.eng.numbers_in_rows(&data, n, cells))
            {
                let of = Values::InRows;
                return Ok(Some((
                    Source {
                        data: Some(By::Column(data)),
                        through: None,
                        of,
                    },
                    kind,
                )));
            }
        }
        if let Some(part) = self.parted(u, one, n)?
            && let Some(made) = self.by_part(u, one, &part)?
            && let Some((of, kind)) = numbers_by_code(&made, part.of.len())
        {
            let data = Some(part.by);
            let through = None;
            return Ok(Some((Source { data, through, of }, kind)));
        }
        let Some(made) = self.by_value_of(u, one, None)? else {
            return Ok(None);
        };
        // (which rows have the value that is an error is told by another way)
        if made.fails() {
            return Ok(None);
        }
        let len = self.dict(c)?.len();
        debug_assert_eq!(read, c);
        Ok(numbers_by_code(&made, len).map(|(of, kind)| {
            let data = Some(By::Column(data));
            (Source { data, through, of }, kind)
        }))
    }
}

/// Most cells of a pass over `n` rows.
fn most_cells(n: usize) -> usize {
    (n / ROWS_A_CELL.get()).clamp(16, MOST_CELLS.get())
}

/// [`SAMPLE`] codes of the `len` there are, far from one another.
fn sampled(len: usize) -> Vec<u32> {
    let step = len / SAMPLE.get();
    (0..SAMPLE.get())
        .map(|k| row_number(k.saturating_mul(step)))
        .collect()
}

/// Whether some of the `n` values of `c` are texts, which may be one to a grouping under other spellings.
fn spelled_apart(c: &Column, n: usize) -> bool {
    let some = |c: &Column, n: usize| match &c.data {
        Data::Vals(v) => v.iter().take(n).any(|v| matches!(v, V::Text(_))),
        Data::Texts(_) => true,
        _ => false,
    };
    match &c.data {
        Data::Coded(d @ Dict::Model(..), _) => d.of_texts(),
        Data::Coded(d @ Dict::Own(v, ..), _) => some(v, d.len()),
        _ => some(c, n),
    }
}

/// A number for each of the `n` values of `c`, another one for each other value, and one more than the largest;
/// `None`: they are not told apart so.
fn apart(c: &Column, n: usize) -> Option<(Codes, usize)> {
    let bits = |of: &(dyn Fn(usize) -> u64 + Sync), blank: &Option<Arc<Vec<bool>>>| {
        let none = |i: usize| blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
        let g = grouped::<_, Mixed>(n, |i| if none(i) { (0, 1u32) } else { (of(i), 0) });
        (Arc::new(g.of), g.first.len())
    };
    match &c.data {
        Data::Const(_) => Some((Arc::new(vec![0; n]), 1)),
        Data::Coded(d, codes) => Some((Arc::clone(codes), d.len())),
        Data::Flags(v) => Some((
            Arc::new(pool::table(n, |i| u32::from(v.get(i) == Some(&true)))),
            2,
        )),
        Data::Nums(_, v, b) => Some(bits(&|i| v.get(i).map_or(0, |x| x.to_bits()), b)),
        Data::Units(v, b) | Data::Wholes(v, b) => Some(bits(&|i| v.get(i).map_or(0, |x| *x as u64), b)),
        Data::Vals(_) | Data::Texts(_) => None,
    }
}

/// [`apart`] of any values that are no errors, few enough to be looked up one after the other.
fn numbered(c: &Column, n: usize) -> (Codes, usize) {
    if let Some(told) = apart(c, n) {
        return told;
    }
    let mut met: HashMap<(u8, u64, String), u32> = HashMap::new();
    let mut all = Vec::with_capacity(n);
    for i in (0..n).looking() {
        let key = match &*c.get(i) {
            V::Blank => (0, 0, String::new()),
            V::Num(x) => (1, x.to_bits(), String::new()),
            V::Date(x) => (2, x.to_bits(), String::new()),
            V::Bool(b) => (3, u64::from(*b), String::new()),
            V::Text(t) => (4, 0, t.clone()),
            V::Cur(x) => (5, *x as u64, String::new()),
            V::Whole(x) => (6, *x as u64, String::new()),
            V::Large(x) => (7, 0, x.to_string()),
        };
        let next = row_number(met.len());
        all.push(*met.entry(key).or_insert(next));
    }
    (Arc::new(all), met.len())
}

/// The numbers of `n` codes, and what they are; `None`: something else.
fn numbers_by_code(c: &Column, n: usize) -> Option<(Values, Kind)> {
    let blank = |b: &Option<Arc<Vec<bool>>>, i: usize| b.as_ref().is_some_and(|b| b.get(i) == Some(&true));
    let wholes = |v: &[i64], b: &Option<Arc<Vec<bool>>>| {
        // (the number that stands for none is no number here)
        (!v.contains(&Added::NO_WHOLE)).then(|| {
            Values::Whole(pool::table(n, |i| match v.get(i) {
                Some(x) if !blank(b, i) => *x,
                _ => Added::NO_WHOLE,
            }))
        })
    };
    match &c.data {
        Data::Nums(date, v, b) => {
            let kind = if *date { Kind::Date } else { Kind::Num };
            let whole = pool::table(n, |i| match v.get(i) {
                Some(x) if !blank(b, i) => whole_as_is(*x)
                    .filter(|x| whole::is_small(*x))
                    .unwrap_or(i64::MAX),
                _ => Added::NO_WHOLE,
            });
            if !whole.contains(&i64::MAX) {
                return Some((Values::Whole(whole), kind));
            }
            Some((
                Values::Real(pool::table(n, |i| match v.get(i) {
                    Some(x) if !blank(b, i) => *x,
                    _ => f64::from_bits(Added::NO_REAL),
                })),
                kind,
            ))
        }
        Data::Units(v, b) => Some((wholes(v, b)?, Kind::Units)),
        Data::Wholes(v, b) => Some((wholes(v, b)?, Kind::Num)),
        Data::Coded(d, codes) => {
            let (of, kind) = numbers_by_code(d.all(), d.len())?;
            Some(match of {
                Values::Whole(v) => {
                    let at = |i: usize| codes.get(i).and_then(|c| v.get(*c as usize)).copied();
                    (
                        Values::Whole(pool::table(n, |i| at(i).unwrap_or(Added::NO_WHOLE))),
                        kind,
                    )
                }
                Values::Real(v) => {
                    let at = |i: usize| codes.get(i).and_then(|c| v.get(*c as usize)).copied();
                    let none = f64::from_bits(Added::NO_REAL);
                    (Values::Real(pool::table(n, |i| at(i).unwrap_or(none))), kind)
                }
                Values::OnGrid(_)
                | Values::InRows
                | Values::Stored
                | Values::InOrder(_)
                | Values::Made(_) => return None,
            })
        }
        Data::Vals(v) => {
            // (a few numbers of a dictionary, held one by one)
            let of = |v: &V| match v {
                V::Blank => Some(f64::from_bits(Added::NO_REAL)),
                V::Num(x) => Some(*x),
                _ => None,
            };
            let all = v.iter().map(of).collect::<Option<Vec<f64>>>()?;
            Some((Values::Real(all), Kind::Num))
        }
        Data::Const(_) | Data::Flags(_) | Data::Texts(_) => None,
    }
}

/// The decimal numbers of `n` rows, in their order; `None`: other values, or whole numbers a double may not hold.
fn in_order(c: &Column, n: usize) -> Option<(Vec<f64>, Kind)> {
    let kind = match &c.data {
        Data::Nums(date, ..) => *date,
        Data::Coded(d, _) => match &d.all().data {
            Data::Nums(date, ..) => *date,
            _ => return None,
        },
        _ => return None,
    };
    let (mut v, blank) = doubles(c, n)?;
    for (x, _) in v
        .iter_mut()
        .zip(blank.iter().flatten())
        .filter(|(_, b)| **b)
        .looking()
    {
        *x = f64::from_bits(Added::NO_REAL);
    }
    Some((v, if kind { Kind::Date } else { Kind::Num }))
}

/// What `of` gives of `k` rows, of `n`, that all have the value `v`; `None`: another way says it.
fn same(of: &str, v: &V, k: u64, n: usize) -> Option<V> {
    match (of, v) {
        (_, V::Bool(_)) => None,
        ("COUNTX" | "COUNTAX", V::Blank) => Some(V::Blank),
        ("COUNTX" | "COUNTAX", _) => Some(V::Num(k as f64)),
        ("SUMX", V::Num(x)) if of_ones(*x, n) => Some(V::Num(k as f64 * x)),
        ("MINX" | "MAXX", V::Num(x) | V::Date(x)) if x.is_finite() => Some(v.clone()),
        _ => None,
    }
}

/// What the fold `of` gives of the numbers added up in `t`; `whole`: they are whole ones by their expression.
fn value((of, whole): (&str, bool), t: &Total, kind: Kind) -> Result<V, Wrong> {
    let dated = |v: V| match v {
        V::Num(x) if kind == Kind::Date && matches!(of, "MINX" | "MAXX") => V::Date(x),
        v => v,
    };
    Ok(match t {
        Total::None => V::Blank,
        Total::Whole { sum, ends, rows, .. } if kind == Kind::Units => {
            let units = |n: Option<i128>| V::amount_of(n).map_err(Fail::from);
            match of {
                "COUNTX" | "COUNTAX" => V::Num(*rows as f64),
                "MINX" => V::Cur(ends.0),
                "MAXX" => V::Cur(ends.1),
                "AVERAGEX" => units(currency::div_wide(*sum, i128::from(*rows)))?,
                _ => units(Some(*sum))?,
            }
        }
        Total::Whole {
            sum,
            size,
            ends,
            rows,
        } => {
            let all = Whole {
                sum: *sum,
                size: *size,
                n: *rows,
                ends: Some(*ends),
            };
            dated(all.told(of, whole && kind == Kind::Num).unwrap_or(V::Blank))
        }
        Total::Real { sum, ends, rows } => dated(V::Num(match of {
            "COUNTX" | "COUNTAX" => *rows as f64,
            "MINX" => ends.0,
            "MAXX" => ends.1,
            "AVERAGEX" => mean(sum.value(), *rows),
            _ => sum.value(),
        })),
    })
}

#[path = "preview_eval_batch_defined.rs"]
pub(in super::super) mod defined;
#[path = "preview_eval_batch_parts.rs"]
pub(super) mod parts;

#[cfg(test)]
#[path = "preview_eval_batch_onepass_tests.rs"]
mod tests;
