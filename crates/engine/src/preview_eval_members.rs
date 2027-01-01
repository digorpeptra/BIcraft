//! The members of the cells of a grouping, counted in place of being listed (`docs/dev/storage-engine.md`,
//! "Members counted in the cells"): the average sale of each customer, the new customers of a month.
//! Role: evaluate measure row (fast-path)
//!
//! [`super::over`] lists the rows of the table iterated in each cell, and computes the expression for
//! each of them: every customer of every month. Two forms need no list:
//!
//! - **An average for each member**, `AVERAGEX(VALUES(Sales[Customer]), [Amount])` where `[Amount]` is a
//!   sum of the same table. The members' sums add up to the cell's own sum, and those that are not
//!   blank are the members met in the rows that have an amount: a sum divided by a distinct count
//!   ([`Members`]). `SUMX` and `COUNTX` are one of the two. Only of exact numbers whose sums a double,
//!   or 64 bits, surely hold: a sum of doubles depends on the order of its additions.
//! - **Members that pass a comparison**, `COUNTROWS(FILTER(VALUES(Sales[Customer]), [First day] >=
//!   MIN('Date'[Date])))`, one side of which is the same for a member in every cell, and the other for a
//!   cell whatever its members ([`Passing`]). The first is computed once for each member, the second
//!   once for each cell, and each cell compares numbers over its bitmap of members.

use bicraft_env::seams::Seam;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan::pool::Once as _;

use super::super::super::once::Bound;
use super::super::super::{arg, compares, currency, need};
use super::super::{Acc, FKind, Filter, Lut};
use super::over::Own;
use super::{
    Agg, At, Cells, ColId, Combos, Done, Engine, Env, FCtx, Halt, KeyOf, Level, MAX_MEASURES, Node, TabId, V,
    VecPlan, off, scan,
};

/// The most a sum of whole numbers may reach for a double to hold every partial sum.
const WHOLE: u128 = 1 << 53;

/// Members compared in a task.
const TASK: Seam = Seam::new("members::TASK", 1 << 16).of(64);

/// `AVERAGEX`, over the members of a cell, of a sum of the rows of each.
pub(super) struct Members {
    /// The sum of the cell.
    total: Node,
    /// Its members that have one.
    count: Node,
}

/// `COUNTROWS(FILTER(VALUES(c), …))`.
pub(super) struct Passing {
    /// The members of each cell.
    met: VecPlan,
    /// The comparisons, each of which a member has to pass.
    tests: Vec<Test>,
}

/// A comparison of a number of the member with one of the cell.
struct Test {
    /// Its number (NaN: a blank) by code of the column, or by data id where the members are told apart
    /// so: a cell then reads them in their order.
    of: Vec<f64>,
    /// The type of those numbers, when some member has one.
    kind: Option<Type>,
    op: Op,
    cell: Node,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Type {
    Num,
    Cur,
    Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Less,
    LessOrEqual,
    More,
    MoreOrEqual,
}

impl Op {
    fn of(op: &str) -> Option<Op> {
        Some(match op {
            "<" => Op::Less,
            "<=" => Op::LessOrEqual,
            ">" => Op::More,
            ">=" => Op::MoreOrEqual,
            _ => return None,
        })
    }

    /// The operator with its sides exchanged.
    fn turned(self) -> Op {
        match self {
            Op::Less => Op::More,
            Op::LessOrEqual => Op::MoreOrEqual,
            Op::More => Op::Less,
            Op::MoreOrEqual => Op::LessOrEqual,
        }
    }

    fn text(self) -> &'static str {
        match self {
            Op::Less => "<",
            Op::LessOrEqual => "<=",
            Op::More => ">",
            Op::MoreOrEqual => ">=",
        }
    }

    fn holds(self, a: f64, b: f64) -> bool {
        match self {
            Op::Less => a < b,
            Op::LessOrEqual => a <= b,
            Op::More => a > b,
            Op::MoreOrEqual => a >= b,
        }
    }
}

/// A number and its type; `None`: a blank, or a value compared otherwise than as a double.
fn number(v: &V) -> Option<(f64, Type)> {
    let (x, t) = match v {
        V::Num(x) => (*x, Type::Num),
        V::Cur(n) if u128::from(n.unsigned_abs()) < WHOLE => (*n as f64, Type::Cur),
        V::Date(x) => (*x, Type::Date),
        _ => return None,
    };
    (!x.is_nan()).then_some((x, t))
}

/// `v` as a number of the type `kind`, which the first one gives (NaN: a blank).
fn told(v: &V, kind: &mut Option<Type>) -> Done<f64> {
    match (v, number(v)) {
        (V::Blank, _) => Ok(f64::NAN),
        (_, Some((x, t))) if kind.is_none_or(|k| k == t) => {
            *kind = Some(t);
            Ok(x)
        }
        _ => Err(Halt::Leave),
    }
}

/// The scan a tree reads its values from alone, whatever the cell.
fn scan_of(n: &Node) -> Option<&VecPlan> {
    match n {
        Node::Scan(plan) => Some(plan),
        Node::Calc(c) => match (&c.keys.of, c.parts.as_slice()) {
            (KeyOf::One, [Some(part)]) => scan_of(part),
            _ => None,
        },
        _ => None,
    }
}

/// The comparisons `&&` joins in `e`.
fn conditions<'e>(e: &'e Expr, out: &mut Vec<(Op, &'e Expr, &'e Expr)>) -> bool {
    match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "&&" => conditions(lhs, out) && conditions(rhs, out),
        Expr::Binary { op, lhs, rhs, .. } => match Op::of(op) {
            Some(op) if out.len() < 4 => {
                out.push((op, lhs, rhs));
                true
            }
            _ => false,
        },
        _ => false,
    }
}

impl Engine<'_, '_> {
    /// The iterator `up` over the values of a column, without a list of them; [`Halt::Leave`]: the rows
    /// are listed.
    pub(super) fn members_node(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        if off()
            || at.row.is_some()
            || !at.level.rows.is_empty()
            || at.level.parts > 1
            || !self.groups.is_empty()
            || self.reads_a_source()
        {
            return Err(Halt::Leave);
        }
        let src = need(args, 0, up)?;
        match up {
            "COUNTROWS" => self.passing_node(src, at, cells),
            "AVERAGEX" | "SUMX" | "COUNTX" | "COUNTAX" => {
                self.averaged_node(up, src, need(args, 1, up)?, at, cells)
            }
            _ => Err(Halt::Leave),
        }
    }

    /// The column whose visible values `src` lists: `VALUES(c)`, or `DISTINCT(c)` of a table without a
    /// blank row.
    fn listed_members(&mut self, src: &Expr) -> Done<ColId> {
        let Expr::Call { name, args, .. } = src else {
            return Err(Halt::Leave);
        };
        let [Some(e @ Expr::Column { .. })] = args.as_slice() else {
            return Err(Halt::Leave);
        };
        let c = self.col_ref(e).ok_or(Halt::Leave)?;
        let distinct = name.eq_ignore_ascii_case("DISTINCT");
        if !(distinct || name.eq_ignore_ascii_case("VALUES"))
            || distinct && self.has_blank_row(self.col_table(c)?)?
            || !self.own_keys(c)?
        {
            return Err(Halt::Leave);
        }
        Ok(c)
    }

    /// `AVERAGEX(VALUES(c), [sum])` (`up`) as a sum and a distinct count.
    fn averaged_node(
        &mut self,
        up: &str,
        src: &Expr,
        body: &Expr,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        // (alone, an aggregation does not turn the row into filters)
        let transits = self.transits(body);
        let Some((Agg::Sum, summed)) = self
            .direct_agg(body, &Env::new(), 0)
            .filter(|_| transits && !at.names.in_expr(body))
        else {
            return Err(Halt::Leave);
        };
        let c = self.listed_members(src)?;
        let t = self.col_table(summed)?;
        let level = &at.level;
        // the cells of a member are its own filter: another on its column would be replaced
        if level.axes.iter().any(|(a, _)| *a == c) {
            return Err(Halt::Leave);
        }
        let counted = if self.col_table(c)? == t {
            // (a filter of several columns, or of rows, is not replaced whole)
            let alone = |f: &Filter| match &f.kind {
                FKind::Code(_) | FKind::Codes(_) | FKind::Limits(_) => true,
                _ => f.table != t,
            };
            if !level.fc.filters.iter().all(alone) {
                return Err(Halt::Leave);
            }
            c
        } else {
            self.key_of_members(c, t, &level.fc)?.ok_or(Halt::Leave)?
        };
        if !self.sums_exactly(summed)? {
            return Err(Halt::Leave);
        }
        let total = match up {
            "COUNTX" | "COUNTAX" => None,
            _ => Some(self.leaf(Agg::Sum, summed, at, cells)?),
        };
        if up == "SUMX" {
            return total.ok_or(Halt::Leave);
        }
        // the rows that have a value: the others give their member a blank, which is not counted
        let d = self.col(summed)?;
        let mut fc = level.fc.child();
        if self.blank_code_kept(&d)? {
            let mut some = vec![true; d.values.len()];
            if let Some(blank) = some.first_mut() {
                *blank = false;
            }
            fc.filters.push(Filter {
                table: t,
                cols: Arc::new(vec![summed]),
                kind: FKind::Codes(Arc::new(some)),
            });
        }
        let valued = At {
            level: Rc::new(Level {
                fc,
                axes: level.axes.clone(),
                rows: Vec::new(),
                parts: level.parts,
            }),
            ..at.clone()
        };
        let count = self.leaf(Agg::Distinct, counted, &valued, cells)?;
        hit();
        Ok(match total {
            Some(total) => Node::Members(Box::new(Members { total, count })),
            None => count,
        })
    }

    /// The column of `t` that tells the values of `c`, a column of another table: the key that reaches
    /// it, when each of its codes leads to a value of its own.
    pub(super) fn key_of_members(&mut self, c: ColId, t: TabId, fc: &FCtx) -> Done<Option<ColId>> {
        let l: Arc<Lut> = match self.group_lut(fc, t, c)? {
            Some(l) if !l.numbers_rows() && l.col != c => l,
            _ => return Ok(None),
        };
        let Some(map) = &l.map else {
            return Ok(None);
        };
        // (the filters on the other columns of its table: a member is one row of it)
        if self.unique_col(self.col_table(c)?)? != Some(c) {
            let d = self.col(c)?;
            let n = self.rows(self.col_table(c)?)?;
            if d.values.len() != n.saturating_add(1) || self.blank_code_kept(&d)? {
                return Ok(None);
            }
        }
        self.tick(map.len())?;
        let mut met = vec![0u64; l.card.div_ceil(64).max(1)];
        for to in map.iter() {
            let Some(w) = met.get_mut(*to as usize / 64) else {
                return Ok(None);
            };
            if *w >> (to % 64) & 1 != 0 {
                return Ok(None);
            }
            *w |= 1 << (to % 64);
        }
        Ok(Some(l.col))
    }

    /// Whether the sums of `c` over any rows are exact, and none of them overflows.
    pub(super) fn sums_exactly(&mut self, c: ColId) -> Done<bool> {
        let d = self.col(c)?;
        let n = self.rows(self.col_table(c)?)?;
        let (values, most) = match d.kinds().0 {
            true => (self.cur_codes(&d), i64::MAX.unsigned_abs().into()),
            false => (self.int_codes(c, &d)?, WHOLE),
        };
        let Some(values) = values else {
            return Ok(false);
        };
        self.tick(values.len())?;
        // (kept with the column: it is asked for each question that adds it)
        let of = || values.iter().flatten().map(|v| v.unsigned_abs()).max();
        let largest = *d.derived.get().largest.once(|| of().unwrap_or(0));
        Ok(u128::from(largest).saturating_mul(n as u128) < most)
    }

    /// The value of `m` in cell `i`.
    pub(super) fn members_value(&mut self, m: &mut Members, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        let total = self.cell(&mut m.total, cells, i)?;
        let V::Num(n) = self.cell(&mut m.count, cells, i)? else {
            return Ok(V::Blank);
        };
        Ok(match total {
            V::Blank => V::Blank,
            v @ (V::Cur(_) | V::Large(_)) => {
                V::amount_of(v.units().and_then(|x| currency::div_wide(x, n as i128)))
                    .map_err(|_| Halt::Leave)?
            }
            V::Num(x) => V::Num(x / n),
            _ => return Err(Halt::Leave),
        })
    }

    /// `COUNTROWS(src)`, `src` a `FILTER` of the values of a column.
    fn passing_node(&mut self, src: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let Expr::Call { name, args, .. } = src else {
            return Err(Halt::Leave);
        };
        let (Some(of), Some(keep), true) = (arg(args, 0), arg(args, 1), name.eq_ignore_ascii_case("FILTER"))
        else {
            return Err(Halt::Leave);
        };
        let mut compared = Vec::new();
        if !conditions(keep, &mut compared) {
            return Err(Halt::Leave);
        }
        let c = self.listed_members(of)?;
        let t = self.col_table(c)?;
        if self.has_blank_row(t)? || self.shadow && !self.pure_exprs(&[keep]) {
            return Err(Halt::Leave);
        }
        // the context of a member, the cells' own filters left out: what it sees of them is asked
        // of each side
        let cols: Vec<ColId> = at.level.axes.iter().map(|(a, _)| *a).collect();
        let around = at.deeper();
        let mut fc = at.level.fc.child();
        self.remove_cols(&mut fc.filters, &HashSet::from([c]))?;
        let member = Rc::new(Level {
            fc,
            axes: vec![(c, 0)],
            rows: Vec::new(),
            parts: 1,
        });
        let mut sides = Vec::with_capacity(compared.len());
        for (op, a, b) in compared {
            let (op, own, cell) = match (self.is_cells(a, &around), self.is_cells(b, &around)) {
                (false, true) => (op, a, b),
                (true, false) => (op.turned(), b, a),
                _ => return Err(Halt::Leave),
            };
            if at.names.in_expr(own) || !self.sees(own, &around, 0)?.is_empty() {
                return Err(Halt::Leave);
            }
            sides.push((op, own, cell));
        }
        let met = self
            .vector_plan(Agg::Distinct, c, &at.level.fc, &cols)?
            .ok_or(Halt::Leave)?;
        let mut met = met;
        for p in &mut met.pos {
            *p = at.level.axes.get(*p).map(|(_, p)| *p).ok_or(Halt::Leave)?;
        }
        self.hold(&met.entry, cells)?;
        // (bitmaps and lists alike may tell the members by data id)
        let by_id = match &met.entry.acc {
            Acc::Distinct(s) => s.ids,
            Acc::Sparse(s) => s.ids,
            _ => return Err(Halt::Leave),
        };
        let ids = match by_id {
            // (unpacked since or not)
            true => Some(met.d.codes.as_packed().ok_or(Halt::Leave)?.lut()),
            false => None,
        };
        let mut tests = Vec::with_capacity(sides.len());
        for (op, own, cell) in sides {
            let (mut of, kind) = self.member_numbers(own, c, &member, &around, cells)?;
            if let Some(ids) = ids {
                let number = |code: &u32| of.get(*code as usize).copied().unwrap_or(f64::NAN);
                // (the first bit is the blank's)
                let blank = number(&0);
                let mut by_id: Vec<f64> = ids.iter().map(number).collect();
                if let Some(first) = by_id.first_mut() {
                    *first = blank;
                }
                of = by_id;
            }
            let cell = self.node(cell, &around, cells)?;
            tests.push(Test { of, kind, op, cell });
        }
        hit();
        Ok(Node::Passing(Box::new(Passing { met, tests })))
    }

    /// The positions of the grouping columns the value of `e` can depend on ([`Engine::touched`]), those
    /// left out whose filters the `ALL` of a `CALCULATE` removes: the first sale of a customer, whatever
    /// the month.
    fn sees(&mut self, e: &Expr, at: &At, depth: usize) -> Done<Vec<usize>> {
        if depth > MAX_MEASURES {
            return Err(Halt::Leave);
        }
        let args = match e {
            Expr::Column { table, name, .. } => {
                let body = self
                    .measure_def(table.as_deref(), name)
                    .and_then(|def| def.expr.clone());
                return match body {
                    // (a variable of the cell is not one of the measure)
                    Some(body) => self.sees(&body, at, depth.saturating_add(1)),
                    None => self.touched(e, false, at),
                };
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => args,
            _ => return self.touched(e, false, at),
        };
        let mut removed: HashSet<ColId> = HashSet::new();
        let mut all = false;
        for f in args.iter().skip(1).flatten() {
            let Expr::Call { name, args, .. } = f else {
                return self.touched(e, false, at);
            };
            if !["ALL", "REMOVEFILTERS"]
                .iter()
                .any(|m| name.eq_ignore_ascii_case(m))
            {
                return self.touched(e, false, at);
            }
            all |= args.iter().flatten().next().is_none();
            for a in args.iter().flatten() {
                match a {
                    Expr::Name { name, .. } => {
                        let t = self.table_id(name).ok_or(Halt::Leave)?;
                        removed.extend(self.expanded_cols(t));
                    }
                    a => {
                        removed.insert(self.col_ref(a).ok_or(Halt::Leave)?);
                    }
                }
            }
        }
        let mut out = self.touched(need(args, 0, "CALCULATE")?, false, at)?;
        out.retain(|p| {
            let axis = at.level.axes.iter().find(|(_, at)| at == p);
            !all && axis.is_none_or(|(c, _)| !removed.contains(c))
        });
        Ok(out)
    }

    /// Whether `e`, in the rows of a table of values, is the value the cell gives it.
    fn is_cells(&mut self, e: &Expr, at: &At) -> bool {
        self.reads_no_row(e, &at.names.env, &Bound::default(), 0)
    }

    /// The number `e` is for each value of `c`, by code (NaN: a blank), and its type.
    fn member_numbers(
        &mut self,
        e: &Expr,
        c: ColId,
        level: &Rc<Level>,
        around: &At,
        cells: &mut Cells<'_>,
    ) -> Done<(Vec<f64>, Option<Type>)> {
        let card = self.col(c)?.values.len();
        let own = Rc::new(Own::of_column(c));
        let bytes = card.saturating_mul(12 + std::mem::size_of::<V>());
        let charge = self.charge_bytes(&|| format!("the values of a measure over {card} rows"), bytes)?;
        self.tick(card)?;
        let mut combos = Combos::with_capacity(1, card);
        for code in 0..u32::try_from(card).map_err(|_| Halt::Leave)? {
            combos.push(&[code]);
        }
        let at = At {
            level: Rc::clone(level),
            row: Some(own),
            ..around.clone()
        };
        let mut rows = Cells::of(&combos);
        let mut node = self.node(e, &at, &mut rows)?;
        // (the first member makes the tree whole)
        self.cell(&mut node, &mut rows, 0)?;
        if let Some(read) = scan_of(&node)
            && let Some(numbers) = self.scanned_numbers(read, card)?
        {
            cells.charges.push(charge);
            return Ok(numbers);
        }
        let values = self.cell_all(&mut node, &mut rows)?;
        let mut kind = None;
        let mut out = Vec::with_capacity(card);
        for v in &values {
            out.push(told(v, &mut kind)?);
        }
        drop(values);
        cells.charges.push(charge);
        Ok((out, kind))
    }

    /// The numbers of the `card` codes `plan` groups by, read from its states at once; `None`: it is
    /// grouped otherwise, or its state is another.
    fn scanned_numbers(&mut self, plan: &VecPlan, card: usize) -> Done<Option<(Vec<f64>, Option<Type>)>> {
        let e = &plan.entry;
        if e.by.is_some() || e.cards != [card] || plan.pos != [0] {
            return Ok(None);
        }
        let mut kind = None;
        let out = match &e.acc {
            Acc::Ranks {
                min,
                max,
                seen,
                order,
            } => {
                let of = if plan.agg == Agg::Max { max } else { min };
                let most = of.iter().zip(seen).filter(|(_, s)| **s).map(|(r, _)| *r).max();
                let ranks = most.map_or(0, |r| r.saturating_add(1));
                self.tick(ranks as usize)?;
                let mut numbers = Vec::with_capacity(ranks as usize);
                for r in 0..ranks {
                    let code = self.code_of_rank(&plan.d, order.as_ref(), r);
                    numbers.push(told(&V::of_code(&plan.d.values, code), &mut kind)?);
                }
                let number = |r: &u32| numbers.get(*r as usize).copied().unwrap_or(f64::NAN);
                let each = of.iter().zip(seen);
                each.map(|(r, seen)| if *seen { number(r) } else { f64::NAN })
                    .collect()
            }
            Acc::Cur(sums) | Acc::Int(sums) if plan.agg == Agg::Sum => {
                kind = Some(match &e.acc {
                    Acc::Cur(_) => Type::Cur,
                    _ => Type::Num,
                });
                let mut out = Vec::with_capacity(card);
                for (sum, n) in sums.iter() {
                    if n > 0 && sum.unsigned_abs() >= WHOLE {
                        return Err(Halt::Leave);
                    }
                    out.push(if n == 0 { f64::NAN } else { sum as f64 });
                }
                out
            }
            _ => return Ok(None),
        };
        Ok(Some((out, kind)))
    }

    /// The members of cell `i` that pass.
    pub(super) fn passing_value(&mut self, p: &mut Passing, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        let Some(g) = p.met.group_at(cells.combos, i) else {
            return Ok(V::Blank);
        };
        // what each member's number is compared with, and whether a blank passes
        let mut with = Vec::with_capacity(p.tests.len());
        for test in &mut p.tests {
            let v = self.cell(&mut test.cell, cells, i)?;
            let (x, t) = number(&v).ok_or(Halt::Leave)?;
            if test.kind.is_some_and(|k| k != t) {
                return Err(Halt::Leave);
            }
            let blank = compares(self.lang, test.op.text(), &V::Blank, &v).ok_or(Halt::Leave)?;
            with.push((test.of.as_slice(), test.op, x, blank));
        }
        let passes = |member: usize| {
            with.iter().all(|(of, op, x, blank)| match of.get(member) {
                Some(a) if a.is_nan() => *blank,
                Some(a) => op.holds(*a, *x),
                None => false,
            })
        };
        let n: usize = match &p.met.entry.acc {
            Acc::Distinct(s) => {
                let words = s.words();
                let start = g.saturating_mul(words);
                let bits = s.bits.get(start..start.saturating_add(words)).unwrap_or(&[]);
                let of_words = |from: usize, bits: &[u64]| {
                    let mut n = 0usize;
                    for (at, w) in (from..).zip(bits) {
                        let mut w = *w;
                        while w != 0 {
                            n += usize::from(passes(at * 64 + w.trailing_zeros() as usize));
                            w &= w - 1;
                        }
                    }
                    n
                };
                tasks(bits.len(), TASK.get() / 64, |r| {
                    of_words(r.start, bits.get(r).unwrap_or(&[]))
                })
            }
            Acc::Sparse(s) => {
                let codes = s.group(g);
                tasks(codes.len(), TASK.get(), |r| {
                    let codes = codes.get(r).unwrap_or(&[]);
                    codes.iter().filter(|c| passes(**c as usize)).count()
                })
            }
            _ => return Err(Halt::Leave),
        };
        cells.folded = cells.folded.saturating_add(n);
        Ok(if n == 0 { V::Blank } else { V::Num(n as f64) })
    }
}

/// The sum of `f` over the ranges of `each` that make `0..n`, on the pool when they are several.
fn tasks(n: usize, each: usize, f: impl Fn(std::ops::Range<usize>) -> usize + Sync) -> usize {
    let part = |i: usize| {
        let from = i.saturating_mul(each);
        f(from..from.saturating_add(each).min(n))
    };
    if n <= each.saturating_mul(2) {
        return f(0..n);
    }
    let count = n.div_ceil(each);
    scan::pool::map(count, part).map_or_else(|| f(0..n), |all| all.into_iter().sum())
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Measures whose members were counted so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn members_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

/// One more measure.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
