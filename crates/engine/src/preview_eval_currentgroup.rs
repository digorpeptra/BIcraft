//! `GROUPBY` of rows held by column (`docs/storage-engine.md`, "Columns made of an expression"): the groups are
//! the combinations of the codes of its columns, numbered in the order of their first rows, and an iterator over
//! `CURRENTGROUP()` whose body is a column of the rows is added up for all the groups in one pass, on the
//! worker pool. An expression of such iterators (`DIVIDE(SUMX(CURRENTGROUP(), [v]), COUNTX(CURRENTGROUP(),
//! [v]))`) is evaluated for each group with their values in their place.
//!
//! Sums are those of the evaluator: Currency in its units, decimal numbers without an error but the last
//! rounding. Values of several kinds, texts, truths, a NaN and whole numbers a double may not hold are left to it.
//!
//! Role: group table row (fast-path)

use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;
use bicraft_scan::pool;

use super::super::store::{Flat, Values};
use super::super::{Fail, limit};
use super::made::{MIN_ROWS, first_met, off, rising, through};
use super::once::inside;
use super::storage::blocks::stops;
use super::storage::cells::rowaxes::mapped;
use super::tuples::{Held, Numbers, NumbersOf, Tuples};
use super::{Bind, Bounds, Engine, Mix, NONE, Scope, Tab, V, currency, subset, whole};

/// Rows a thread adds at once.
const BLOCK: usize = 1024;

/// Values a task reads.
const READ: usize = 1 << 16;

/// Groups up to which each thread adds its own rows to sums of its own; past them each thread takes the groups of
/// a range, whose rows it looks for among all.
const OWN_GROUPS: usize = limit(1 << 12, 4);

/// Most iterators over the group in one `GROUPBY`.
const MAX_ITERATORS: usize = 256;

/// The codes of a group-by column, one for each different value, and how many there may be.
type KeyCodes = (Arc<Vec<u32>>, usize);

/// The groups of some rows.
pub(super) struct Grouped {
    /// The group of each row and the first row of each; `None`: each row is one, in turn.
    rows: Option<(Vec<u32>, Vec<usize>)>,
    len: usize,
}

impl Grouped {
    fn new(of: Vec<u32>, first: Vec<usize>) -> Grouped {
        Grouped {
            len: first.len(),
            rows: Some((of, first)),
        }
    }

    /// The rows of each group, of `rows` in all.
    fn counts(&self, rows: usize) -> Vec<u64> {
        let Some((of, _)) = &self.rows else {
            return vec![1; self.len];
        };
        let tasks = match self.len <= OWN_GROUPS {
            true => scan::configured_threads().max(1),
            false => 1,
        };
        let size = rows.div_ceil(tasks).max(1);
        let count = |k: usize| {
            let mut out = vec![0u64; self.len];
            for g in of.iter().skip(k.saturating_mul(size)).take(size) {
                if let Some(n) = out.get_mut(*g as usize) {
                    *n += 1;
                }
            }
            out
        };
        let made = pool::map(tasks, count).unwrap_or_else(|| (0..tasks).map(count).collect());
        made.into_iter()
            .reduce(|mut a, b| {
                a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
                a
            })
            .unwrap_or_default()
    }

    #[inline]
    fn of(&self, row: usize) -> u32 {
        match &self.rows {
            None => row as u32,
            Some((of, _)) => of.get(row).copied().unwrap_or(NONE),
        }
    }
}

/// The aggregation of an iterator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    Sum,
    Average,
    Count,
    Least,
    Most,
}

impl Over {
    fn of(up: &str) -> Option<Over> {
        Some(match up {
            "SUMX" => Over::Sum,
            "AVERAGEX" => Over::Average,
            "COUNTX" | "COUNTAX" => Over::Count,
            "MINX" => Over::Least,
            "MAXX" => Over::Most,
            _ => return None,
        })
    }
}

/// Numbers by row, or by the code of each row.
pub(super) struct Column {
    pub of: NumbersOf,
    bits: Bits,
    codes: Option<Arc<Vec<u32>>>,
}

enum Bits {
    Made(Arc<Numbers>),
    /// Those kept with a column.
    Kept(Arc<Flat>),
}

impl Column {
    fn made(numbers: Numbers, codes: Option<Arc<Vec<u32>>>) -> Column {
        Column {
            of: numbers.of,
            bits: Bits::Made(Arc::new(numbers)),
            codes,
        }
    }

    fn all(&self) -> &[u64] {
        match &self.bits {
            Bits::Made(n) => &n.bits,
            Bits::Kept(f) => &f.bits,
        }
    }

    /// The bits of the row `row`.
    #[inline]
    pub(super) fn at(&self, row: usize) -> u64 {
        let at = match &self.codes {
            None => Some(row),
            Some(codes) => codes.get(row).map(|c| *c as usize),
        };
        let bits = at.and_then(|at| self.all().get(at)).copied();
        bits.unwrap_or(Numbers::blank(self.of))
    }

    /// The bits of the rows from `from` on, into `out`.
    fn read(&self, from: usize, n: usize, out: &mut Vec<u64>) {
        out.clear();
        let all = self.all();
        match &self.codes {
            None => out.extend_from_slice(all.get(from..from.saturating_add(n)).unwrap_or(&[])),
            Some(codes) => {
                let blank = Numbers::blank(self.of);
                let codes = codes.get(from..from.saturating_add(n)).unwrap_or(&[]);
                out.extend(
                    codes
                        .iter()
                        .map(|c| all.get(*c as usize).copied().unwrap_or(blank)),
                );
            }
        }
    }
}

/// The numbers of `values` by code; `None`: other values, or of several kinds.
fn by_code(values: &Values) -> Option<Numbers> {
    if !values.ready() {
        return None;
    }
    let cells: Option<Vec<Vec<V>>> = pool::map(values.len().div_ceil(READ), |b| {
        let from = b.saturating_mul(READ);
        let codes = from..from.saturating_add(READ).min(values.len());
        codes.map(|c| values.with(c, V::of_cell)).collect()
    });
    numbers_of(&cells?.into_iter().flatten().collect::<Vec<V>>())
}

/// `vals` as [`Numbers`]; `None`: other values, or of several kinds.
fn numbers_of(vals: &[V]) -> Option<Numbers> {
    let of = match vals.iter().find(|v| !v.is_blank()) {
        None | Some(V::Num(_)) => NumbersOf::Num,
        Some(V::Date(_)) => NumbersOf::Date,
        Some(V::Cur(_)) => NumbersOf::Cur,
        Some(_) => return None,
    };
    let bits = |v: &V| match (v, of) {
        (V::Blank, _) => Some(Numbers::blank(of)),
        (V::Num(x), NumbersOf::Num) | (V::Date(x), NumbersOf::Date) => (!x.is_nan()).then_some(x.to_bits()),
        (V::Cur(n), NumbersOf::Cur) => (*n != i64::MIN).then_some(*n as u64),
        _ => None,
    };
    let made = pool::map(vals.len().div_ceil(READ), |p| {
        let some = vals.iter().skip(p.saturating_mul(READ)).take(READ);
        some.map(bits).collect::<Option<Vec<u64>>>()
    })?;
    let bits = pool::joined(made.into_iter().collect::<Option<Vec<_>>>()?);
    Some(Numbers { of, bits })
}

/// The numbers of the column `h`; `None`: it holds something else.
pub(super) fn numbers_held(h: &Held) -> Option<Column> {
    Some(match h {
        Held::Codes { data, codes, .. } | Held::Made { data, codes } => {
            Column::made(by_code(&data.values)?, Some(Arc::clone(codes)))
        }
        Held::Numbers(n) => Column {
            of: n.of,
            bits: Bits::Made(Arc::clone(n)),
            codes: None,
        },
        Held::Vals(v) => Column::made(numbers_of(v)?, None),
        Held::One(..) => return None,
    })
}

/// Which rows of a column of texts have one, as numbers; `None`: another column.
fn counted(h: &Held) -> Option<Column> {
    let (Held::Codes { data, codes, .. } | Held::Made { data, codes }) = h else {
        return None;
    };
    let values = &data.values;
    let bits = |c: usize| if values.is_blank(c) { Numbers::BLANK } else { 0 };
    values.texts().then(|| {
        let bits = pool::table(values.len(), bits);
        let of = NumbersOf::Num;
        Column::made(Numbers { of, bits }, Some(Arc::clone(codes)))
    })
}

/// The sums of the groups `from..` of a thread.
struct Sums {
    from: usize,
    rows: Vec<u64>,
    units: Vec<i128>,
    reals: Option<scan::CellSums>,
    met: Vec<Bounds>,
    /// The least or greatest bits so far, a blank before any.
    best: Vec<u64>,
}

impl Sums {
    fn new(over: Over, of: NumbersOf, from: usize, n: usize) -> Sums {
        let cur = of == NumbersOf::Cur;
        let adds = matches!(over, Over::Sum | Over::Average);
        let some = |on: bool| if on { n } else { 0 };
        Sums {
            from,
            rows: vec![0; n],
            units: vec![0; some(adds && cur)],
            reals: (adds && !cur).then(|| scan::CellSums::new(n)),
            met: vec![Bounds::NONE; some(over == Over::Average && !cur)],
            best: vec![Numbers::blank(of); some(matches!(over, Over::Least | Over::Most))],
        }
    }

    /// Adds the values of a block that are not blank, `groups` being places among its own.
    fn add(&mut self, over: Over, of: NumbersOf, groups: &[u32], bits: &[u64], room: &mut Vec<f64>) {
        for g in groups {
            if let Some(n) = self.rows.get_mut(*g as usize) {
                *n += 1;
            }
        }
        match (over, of) {
            (Over::Count, _) => {}
            (Over::Sum | Over::Average, NumbersOf::Cur) => {
                for (g, b) in groups.iter().zip(bits) {
                    if let Some(u) = self.units.get_mut(*g as usize) {
                        *u = u.saturating_add(i128::from(*b as i64));
                    }
                }
            }
            (Over::Sum | Over::Average, _) => {
                room.clear();
                room.extend(bits.iter().map(|b| f64::from_bits(*b)));
                if let Some(s) = self.reals.as_mut() {
                    s.add(groups, room);
                }
                if !self.met.is_empty() {
                    for (g, x) in groups.iter().zip(room.iter()) {
                        if let Some(m) = self.met.get_mut(*g as usize) {
                            m.add(*x);
                        }
                    }
                }
            }
            (Over::Least | Over::Most, _) => {
                for (g, b) in groups.iter().zip(bits) {
                    if let Some(best) = self.best.get_mut(*g as usize) {
                        *best = better(over, of, *best, *b);
                    }
                }
            }
        }
    }

    /// Adds the sums of the same groups of later rows.
    fn merge(&mut self, over: Over, of: NumbersOf, other: &mut Sums) {
        for (a, b) in self.rows.iter_mut().zip(&other.rows) {
            *a += b;
        }
        for (a, b) in self.units.iter_mut().zip(&other.units) {
            *a = a.saturating_add(*b);
        }
        if let (Some(a), Some(b)) = (self.reals.as_mut(), other.reals.as_mut()) {
            a.merge(b);
        }
        for (a, b) in self.met.iter_mut().zip(&other.met) {
            a.merge(b);
        }
        for (a, b) in self.best.iter_mut().zip(&other.best) {
            if *b != Numbers::blank(of) {
                *a = better(over, of, *a, *b);
            }
        }
    }

    /// The bits of the value of the group at `i`, of the kind [`result_of`] says; `None`: the evaluator is to
    /// give them.
    fn value(&self, over: Over, of: NumbersOf, i: usize) -> Option<u64> {
        let n = self.rows.get(i).copied().unwrap_or(0);
        let blank = Numbers::blank(result_of(over, of));
        if n == 0 {
            return Some(blank);
        }
        let real = |x: f64| (!x.is_nan() && !whole::is_past(x)).then_some(x.to_bits());
        let bits = match (over, of) {
            (Over::Count, _) => (n as f64).to_bits(),
            (Over::Least | Over::Most, _) => self.best.get(i).copied()?,
            (Over::Sum, NumbersOf::Cur) => i64::try_from(*self.units.get(i)?).ok()? as u64,
            (Over::Average, NumbersOf::Cur) => {
                currency::div_round(*self.units.get(i)?, i128::from(n))? as u64
            }
            (Over::Sum, _) => real(self.reals.as_ref()?.sum(i).0.value())?,
            (Over::Average, _) => {
                let sum = real(self.reals.as_ref()?.sum(i).0.value()).map(f64::from_bits)?;
                real(self.met.get(i)?.average(sum, n))?
            }
        };
        (bits != blank).then_some(bits)
    }
}

/// The kind of the values of an iterator over values of the kind `of`.
fn result_of(over: Over, of: NumbersOf) -> NumbersOf {
    match (over, of) {
        (Over::Count, _) => NumbersOf::Num,
        (Over::Sum | Over::Average, NumbersOf::Date) => NumbersOf::Num,
        (_, of) => of,
    }
}

/// `b` when it comes before (after) `a`, the first of equal ones.
#[inline]
fn better(over: Over, of: NumbersOf, a: u64, b: u64) -> u64 {
    if a == Numbers::blank(of) {
        return b;
    }
    let less = |x: u64, y: u64| match of {
        NumbersOf::Cur => (x as i64) < (y as i64),
        _ => f64::from_bits(x) < f64::from_bits(y),
    };
    let wins = match over {
        Over::Least => less(b, a),
        _ => less(a, b),
    };
    if wins { b } else { a }
}

/// The iterator `over` of the one value `v` over so many rows of each group; `None`: left to the evaluator.
fn repeated(over: Over, v: &V, rows: &[u64]) -> Option<Numbers> {
    let one = numbers_of(std::slice::from_ref(v))?;
    let bits = *one.bits.first()?;
    let of = result_of(over, one.of);
    if v.is_blank() {
        return Some(Numbers {
            of,
            bits: vec![Numbers::blank(of); rows.len()],
        });
    }
    let value = |n: &u64| -> Option<u64> {
        Some(match (over, one.of) {
            (Over::Count, _) => (*n as f64).to_bits(),
            (Over::Sum, NumbersOf::Cur) => (bits as i64).checked_mul(i64::try_from(*n).ok()?)? as u64,
            (Over::Sum, _) => {
                // (whole numbers alone: the sum of others is rounded once, not a product)
                let x = f64::from_bits(bits);
                let sum = x * *n as f64;
                (x.fract() == 0.0 && !whole::is_past(sum)).then_some(sum.to_bits())?
            }
            _ => bits,
        })
    };
    let bits = rows.iter().map(value).collect::<Option<Vec<u64>>>()?;
    Some(Numbers { of, bits })
}

/// The iterator `over` of the values `col` where each of `rows` is a group: the value itself. `None`: some sum is
/// told by the types of its values.
fn alone(over: Over, col: &Column, rows: usize) -> Option<Numbers> {
    let of = result_of(over, col.of);
    let (blank, none) = (Numbers::blank(col.of), Numbers::blank(of));
    let adds = matches!(over, Over::Sum | Over::Average) && col.of != NumbersOf::Cur;
    let past = std::sync::atomic::AtomicBool::new(false);
    let bits = pool::table(rows, |row| match col.at(row) {
        b if b == blank => none,
        _ if over == Over::Count => 1.0f64.to_bits(),
        b if adds => {
            let x = f64::from_bits(b) + 0.0;
            if whole::is_past(x) {
                past.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            x.to_bits()
        }
        b => b,
    });
    (!past.into_inner()).then_some(Numbers { of, bits })
}

/// The iterator `over` of the values `col` in each group; `None`: the evaluator is to give some of them.
fn added_up(over: Over, col: &Column, rows: usize, groups: &Grouped) -> Option<Numbers> {
    let of = col.of;
    let n = groups.len;
    let threads = scan::configured_threads().max(1);
    let blank = Numbers::blank(of);
    if groups.rows.is_none()
        && let Some(own) = alone(over, col, rows)
    {
        return Some(own);
    }
    let add = |sums: &mut Sums, from: usize, to: usize, only: Option<std::ops::Range<usize>>| {
        let mut own = Vec::with_capacity(BLOCK);
        let (mut bits, mut kept) = (Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK));
        let mut room = Vec::with_capacity(BLOCK);
        for at in (from..to).step_by(BLOCK) {
            let some = at..at.saturating_add(BLOCK).min(to);
            // (every row has a value, of a group of this thread's: as they are)
            col.read(at, some.len(), &mut bits);
            if only.is_none()
                && let Some((all, _)) = &groups.rows
                && !bits.contains(&blank)
            {
                sums.add(over, of, all.get(some).unwrap_or(&[]), &bits, &mut room);
                continue;
            }
            own.clear();
            kept.clear();
            for (row, b) in some.zip(&bits) {
                let g = groups.of(row);
                if *b != blank && only.as_ref().is_none_or(|o| o.contains(&(g as usize))) {
                    own.push(g.wrapping_sub(sums.from as u32));
                    kept.push(*b);
                }
            }
            sums.add(over, of, &own, &kept, &mut room);
        }
    };
    let values =
        |sums: &Sums, n: usize| -> Option<Vec<u64>> { (0..n).map(|i| sums.value(over, of, i)).collect() };
    let bits = if n <= OWN_GROUPS {
        let tasks = threads.min(rows.div_ceil(BLOCK)).max(1);
        let size = rows.div_ceil(tasks).max(1);
        let made = pool::map(tasks, |k| {
            let mut sums = Sums::new(over, of, 0, n);
            let from = k.saturating_mul(size).min(rows);
            add(&mut sums, from, from.saturating_add(size).min(rows), None);
            sums
        })?;
        let mut made = made.into_iter();
        let mut all = made.next()?;
        for mut next in made {
            all.merge(over, of, &mut next);
        }
        values(&all, n)?
    } else {
        // (each group of one thread; where each row is one, its rows are known)
        let size = n.div_ceil(threads.saturating_mul(4)).max(1);
        let tasks = match groups.rows {
            None => n.div_ceil(size),
            Some(_) => threads,
        };
        let size = if groups.rows.is_none() {
            size
        } else {
            n.div_ceil(threads)
        };
        let made = pool::map(tasks, |k| {
            let from = k.saturating_mul(size).min(n);
            let to = from.saturating_add(size).min(n);
            let mut sums = Sums::new(over, of, from, to.saturating_sub(from));
            match groups.rows {
                None => add(&mut sums, from, to, None),
                Some(_) => add(&mut sums, 0, rows, Some(from..to)),
            }
            values(&sums, to.saturating_sub(from))
        })?;
        pool::joined(made.into_iter().collect::<Option<Vec<_>>>()?)
    };
    Some(Numbers {
        of: result_of(over, of),
        bits,
    })
}

/// The groups of the rows whose columns are `keys`, each the codes of its values and how many there may be.
fn grouped(keys: &[KeyCodes], rows: usize) -> Option<Grouped> {
    let Some(((codes, card), rest)) = keys.split_first() else {
        // no group-by column: one group of every row
        return Some(Grouped::new(vec![0; rows], vec![0]));
    };
    if rising(codes) {
        return Some(Grouped {
            rows: None,
            len: rows,
        });
    }
    let (_, mut first, place) = first_met(codes, *card);
    let mut of = through(codes, &place);
    for (codes, card) in rest {
        // the pairs of a group so far and a code of the next column
        let span = first.len().checked_mul(*card)?;
        let pair = |(g, c): (&u32, &u32)| (*g as usize).wrapping_mul(*card).wrapping_add(*c as usize);
        if span <= rows.max(1 << 16) {
            let pairs: Vec<u32> = of.iter().zip(codes.iter()).map(|p| pair(p) as u32).collect();
            let (_, met, place) = first_met(&pairs, span);
            of = through(&pairs, &place);
            first = met;
            continue;
        }
        let mut index: HashMap<u64, u32, BuildHasherDefault<Mix>> = HashMap::default();
        let mut met = Vec::new();
        let mut next = Vec::with_capacity(rows);
        for (row, p) in (0u32..).zip(of.iter().zip(codes.iter())) {
            let g = *index.entry(pair(p) as u64).or_insert_with(|| {
                met.push(row);
                (met.len() as u32).wrapping_sub(1)
            });
            next.push(g);
        }
        of = next;
        first = met;
    }
    Some(Grouped::new(of, first.into_iter().map(|r| r as usize).collect()))
}

/// The name an iterator's values stand under in an expression of several (not a name DAX can spell).
fn name_of(at: usize) -> String {
    format!("\u{1}group {at}")
}

impl Engine<'_, '_> {
    /// The codes of the column `h` as a group-by column, one for each different value, and how many there may
    /// be; `None`: it is held otherwise, or two codes may be one value.
    fn key_codes(&mut self, h: &Held) -> Result<Option<KeyCodes>, Fail> {
        Ok(match h {
            Held::Codes { col, data, codes } => match self.own_keys(*col)? {
                true => Some((Arc::clone(codes), data.values.len())),
                false => None,
            },
            Held::Made { data, codes } => Some((Arc::clone(codes), data.values.len())),
            Held::One(_, n) => Some((Arc::new(vec![0; *n]), 1)),
            Held::Vals(_) | Held::Numbers(_) => None,
        })
    }

    /// [`numbers_held`], those kept with a column of the model where it has them.
    fn numbers_kept(&mut self, h: &Held) -> Option<Column> {
        if let Held::Codes { data, codes, .. } = h
            && let Some(f) = self.flat(data)
        {
            // (a NaN has no magnitude)
            return (f.cur || f.most.is_finite()).then(|| Column {
                of: if f.cur { NumbersOf::Cur } else { NumbersOf::Num },
                bits: Bits::Kept(f),
                codes: Some(Arc::clone(codes)),
            });
        }
        numbers_held(h)
    }

    /// The first row of each group of the rows whose columns are `cols`; `None`: some column is not held by the
    /// codes of its values.
    pub(super) fn groups_held(&mut self, cols: &[Held], rows: usize) -> Result<Option<Grouped>, Fail> {
        let mut keys = Vec::with_capacity(cols.len());
        for h in cols {
            match self.key_codes(h)? {
                Some(k) => keys.push(k),
                None => return Ok(None),
            }
        }
        self.tick_scan(rows.saturating_mul(cols.len()))?;
        let what = move || format!("the groups of {rows} rows");
        let _held = self.charge_bytes(&what, rows.saturating_mul(16))?;
        Ok(grouped(&keys, rows))
    }

    /// The distinct rows of `t`, held by column: the first of each.
    pub(super) fn distinct_held(&mut self, t: &Tab) -> Result<Option<Tab>, Fail> {
        let Tab::Tuples {
            rows,
            cols,
            levels: None,
            ..
        } = t
        else {
            return Ok(None);
        };
        if off() || self.store.is_none() || rows.len() < MIN_ROWS || !rows.by_column() {
            return Ok(None);
        }
        let held: Option<Vec<Held>> = (0..cols.len()).map(|at| rows.held(at).cloned()).collect();
        let Some(held) = held.filter(|h| !h.is_empty()) else {
            return Ok(None);
        };
        let groups = self.groups_held(&held, rows.len())?;
        Ok(groups.map(|g| match g.rows {
            None => t.clone(),
            Some((_, first)) => subset(t, &first),
        }))
    }

    /// The rows of `GROUPBY(tab, columns…, name, expression…)`, the columns `keys` first, held by column; `None`:
    /// left to the evaluator.
    pub(super) fn groupby_held(
        &mut self,
        tab: &Tab,
        keys: &[&Expr],
        named: &[(String, &Expr)],
        s: &Scope,
    ) -> Result<Option<Tuples>, Fail> {
        let rows = tab.len();
        if off() || self.store.is_none() || rows < MIN_ROWS || keys.is_empty() {
            return Ok(None);
        }
        // the iterators first: nothing is read for an expression that is none of them
        let mut over: Vec<(Over, Expr)> = Vec::new();
        let mut bodies = Vec::with_capacity(named.len());
        for (_, e) in named {
            match iterators(e, &mut over) {
                Some(body) => bodies.push(body),
                None => return Ok(None),
            }
        }
        let mut cols = Vec::with_capacity(keys.len());
        for e in keys {
            match self.held_column(tab, e, s)? {
                Some(h) => cols.push(h),
                None => return Ok(None),
            }
        }
        let Some(groups) = self.groups_held(&cols, rows)? else {
            return Ok(None);
        };
        let n = groups.len;
        let what = move || format!("the values of {n} groups");
        let _held = self.charge_bytes(
            &what,
            n.saturating_mul(8)
                .saturating_mul(over.len().saturating_add(keys.len())),
        )?;
        let mut read: Vec<(Expr, Held)> = Vec::new();
        let mut sums = Vec::with_capacity(over.len());
        let mut counts: Option<Vec<u64>> = None;
        for (over, body) in &over {
            let held = match read.iter().find(|(e, _)| same(e, body)) {
                Some((_, h)) => h.clone(),
                None => {
                    let h = match self.held_column(tab, body, s)? {
                        Some(h) => h,
                        // (an error is the evaluator's to say, in its order)
                        None => match self.each_scalar(tab, body, s) {
                            Ok(v) => Held::Vals(Arc::new(v)),
                            Err(f) if stops(&f) => return Err(f),
                            Err(_) => return Ok(None),
                        },
                    };
                    read.push((body.clone(), h.clone()));
                    h
                }
            };
            if let Held::One(v, _) = &held {
                let sum = match &groups.rows {
                    // (one row each: one value for all)
                    None => repeated(*over, v, &[1]).map(|one| Numbers {
                        of: one.of,
                        bits: vec![one.bits.first().copied().unwrap_or(Numbers::blank(one.of)); groups.len],
                    }),
                    Some(_) => repeated(*over, v, counts.get_or_insert_with(|| groups.counts(rows))),
                };
                match sum {
                    Some(sum) => sums.push(Arc::new(sum)),
                    None => return Ok(None),
                }
                continue;
            }
            let col = self.numbers_kept(&held);
            let col = col.or_else(|| (*over == Over::Count).then(|| counted(&held)).flatten());
            self.tick_scan(rows)?;
            let Some(sum) = col.and_then(|col| added_up(*over, &col, rows, &groups)) else {
                return Ok(None);
            };
            sums.push(Arc::new(sum));
        }
        let mut first = Tuples::of_cols(cols);
        if let Some((_, rows)) = &groups.rows {
            first = first.subset(rows);
        }
        let mut out = Vec::with_capacity(named.len());
        for body in &bodies {
            if let Expr::Name { name, .. } = body
                && let Some(at) = (0..sums.len()).find(|at| *name == name_of(*at))
                && let Some(sum) = sums.get(at)
            {
                out.push(Held::Numbers(Arc::clone(sum)));
                continue;
            }
            // an expression of them, group by group
            self.tick(n)?;
            let mut vals = Vec::with_capacity(n);
            let mut env = s.env.clone();
            let held = env.len();
            for g in 0..n {
                env.truncate(held);
                for (at, sum) in sums.iter().enumerate() {
                    let bits = sum.bits.get(g).copied().unwrap_or(Numbers::blank(sum.of));
                    env.push((name_of(at), Bind::S(Numbers::value(sum.of, bits))));
                }
                match self.scalar(body, &Scope { env: &env, ..*s }) {
                    Ok(v) => vals.push(v),
                    Err(f) if stops(&f) => return Err(f),
                    Err(_) => return Ok(None),
                }
            }
            out.push(Held::Vals(Arc::new(vals)));
        }
        hit();
        Ok(Some(first.with_held(out)))
    }
}

/// Whether two expressions are written alike.
fn same(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (
            Expr::Column {
                table: t,
                name: n,
                variation: None,
                ..
            },
            Expr::Column {
                table: u,
                name: m,
                variation: None,
                ..
            },
        ) => t == u && n == m,
        (Expr::Number { text: a, .. }, Expr::Number { text: b, .. }) => a == b,
        _ => false,
    }
}

/// Whether `e` or a part of it is such an expression.
fn holds(e: &Expr, is: &dyn Fn(&Expr) -> bool, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    depth > super::MAX_EXPR_DEPTH || is(e) || inside(e).into_iter().any(|x| holds(x, is, d))
}

/// `e` with each iterator over `CURRENTGROUP()` replaced by the name of its values, added to `over`; `None`:
/// something else reads the group.
fn iterators(e: &Expr, over: &mut Vec<(Over, Expr)>) -> Option<Expr> {
    let found = std::cell::RefCell::new(std::mem::take(over));
    let odd = std::cell::Cell::new(false);
    let of = |x: &Expr| -> Option<Expr> {
        let Expr::Call { name, args, span, .. } = x else {
            return None;
        };
        if name.eq_ignore_ascii_case("CURRENTGROUP") {
            odd.set(true);
            return None;
        }
        let up = name.to_ascii_uppercase();
        let (Some(o), [Some(Expr::Call { name: group, .. }), Some(body)]) = (Over::of(&up), args.as_slice())
        else {
            return None;
        };
        if !group.eq_ignore_ascii_case("CURRENTGROUP") {
            return None;
        }
        let mut found = found.borrow_mut();
        let known = found.iter().position(|(p, b)| *p == o && same(b, body));
        let at = known.unwrap_or(found.len());
        if known.is_none() {
            found.push((o, body.clone()));
        }
        Some(Expr::Name {
            name: name_of(at),
            quoted: false,
            span: *span,
        })
    };
    let out = mapped(e, &of);
    *over = found.into_inner();
    // (a body that reads a variable of the expression is evaluated inside it)
    if holds(e, &|x| matches!(x, Expr::Var { .. }), 0)
        && over
            .iter()
            .any(|(_, b)| holds(b, &|x| matches!(x, Expr::Name { .. }), 0))
    {
        return None;
    }
    (!odd.get() && over.len() <= MAX_ITERATORS).then_some(out)
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `GROUPBY`s of rows held by column so far on this thread.
#[cfg(test)]
pub(super) fn groupby_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn hit() {
    #[cfg(test)]
    HITS.with(|c| c.set(c.get().saturating_add(1)));
}
