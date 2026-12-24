//! Visual calculations and hidden fields, applied to a visual's evaluated data
//! (`docs/formats/visual-calculations.md`; semantics from Microsoft Learn, "Visual calculations
//! overview" and the DAX reference pages of `RUNNINGSUM`, `MOVINGAVERAGE`, `PREVIOUS`, `NEXT`,
//! `FIRST`, `LAST`, `RANGE`, `COLLAPSE`, `COLLAPSEALL`, `EXPAND`, `EXPANDALL`, `ISATLEVEL`,
//! `LOOKUP`, `LOOKUPWITHTOTALS`, `OFFSET`, `INDEX`, `WINDOW`, `RANK`, `ROWNUMBER`).
//!
//! The visual is evaluated without its calculations ([`split`]); [`apply`] then builds the
//! visual matrix from the result: its levels are the combinations of the row-axis and column-axis
//! fields kept (the data rows are the deepest level, a table's total row the top one, a matrix's
//! subtotals the levels between; other levels a calculation navigates to are evaluated like
//! "Show value as" totals). Each calculation is evaluated at every cell of every level, in the
//! order of their references to each other, and its column is inserted where the projection
//! stands. Hidden fields stay in the matrix and are flagged `hidden` in the data's columns (the
//! renderer leaves them out).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_dax::visual_calc;
use bicraft_locale::collation::TextOrder;
use bicraft_report::query::{self, projection_meta, visual_calc as calc_of};
use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use super::store::Key;
use super::{Ctx, Item, general, matrix, number_order, out_json, show, whole};

/// Most levels of the visual matrix evaluated for navigation (`COLLAPSE`, `EXPAND`…).
const MAX_LEVELS: usize = 36;
/// Nesting limit of an evaluated expression.
const MAX_DEPTH: usize = 96;
/// Most cells of a densified level of the visual matrix.
const MAX_DENSE: usize = 1_000_000;
/// Most cells one calculation visits. Each walk's partitions are ordered once per level and
/// running sums kept along them, so the window functions take a few visits per cell: a few
/// dozen passes over a visual of [`MAX_MATRIX_ROWS`] rows fit; what is still per cell and
/// window (`LOOKUP`, wide `MIN`/`MAX` windows, nested walks under variables) stops here.
const MAX_VISITS: usize = 64 * MAX_DENSE;
/// Widest window summed cell by cell; a wider one (`MOVINGAVERAGE`, an X function or `CALCULATE`
/// over `WINDOW` or `RANGE`) is the difference of two running sums along its partition.
const DIRECT_WINDOW: usize = 1024;
/// Most rows of the visual the visual matrix holds: the rows shown and those past the visual's
/// row limit, which calculations see too.
pub(super) const MAX_MATRIX_ROWS: usize = MAX_DENSE;
/// The key of the data under which the evaluator hands over the visual's rows past its row
/// limit (removed once the visual matrix holds them).
pub(super) const REST_ROWS: &str = "visual_calculation_rest_rows";

/// One visual calculation of a visual.
#[derive(Debug, Clone)]
pub(super) struct Calc {
    /// Its position among the visual's fields.
    at: usize,
    name: String,
    expression: String,
}

/// A visual with visual calculations or hidden fields, split for evaluation.
#[derive(Debug, Clone)]
pub(super) struct Split {
    /// The visual without its calculations (what the evaluator computes).
    pub(super) base: Visual,
    /// Per field of the visual: its position in `base`, `None` for a calculation.
    map: Vec<Option<usize>>,
    calcs: Vec<Calc>,
    /// Per field: the names a calculation refers to it by (its `nativeQueryRef`, its display
    /// name, its default name), the first one canonical.
    names: Vec<Vec<String>>,
    hidden: Vec<bool>,
    roles: Vec<String>,
}

impl Split {
    /// Whether the visual has visual calculations (not only hidden fields).
    pub(super) fn has_calculations(&self) -> bool {
        !self.calcs.is_empty()
    }
}

/// The split of `v`, `None` when it has neither visual calculations nor hidden fields.
pub(super) fn split(v: &Visual) -> Option<Split> {
    let q = query::effective(v);
    let meta = projection_meta(q.as_ref());
    let aligned = meta.len() == v.fields.len();
    // a matrix draws its row and column grouping fields even when they are hidden (Power BI
    // Desktop 2.160.1233.0, docs/formats/visual-calculations.md "Resets and hidden fields"): the
    // flag is kept in the file and on the field, not applied to the data
    let matrix = v.visual_type.as_deref() == Some("pivotTable");
    let hidden: Vec<bool> = (0..v.fields.len())
        .map(|i| {
            let grouping = v
                .fields
                .get(i)
                .is_some_and(|b| matches!(b.role.as_str(), "Rows" | "Columns"));
            aligned && meta.get(i).is_some_and(|m| m.1) && !(matrix && grouping)
        })
        .collect();
    let calcs: Vec<Calc> = v
        .fields
        .iter()
        .enumerate()
        .filter_map(|(at, b)| {
            calc_of(&b.field).map(|c| Calc {
                at,
                name: c.name,
                expression: c.expression,
            })
        })
        .collect();
    if calcs.is_empty() && !hidden.iter().any(|h| *h) {
        return None;
    }
    let keep: Vec<bool> = v.fields.iter().map(|b| calc_of(&b.field).is_none()).collect();
    let mut base = matrix::with_fields(v, &keep);
    if let Some(q) = &q
        && !v.fields.is_empty()
    {
        // the base keeps the query of the bindings it keeps
        let mut full = v.clone();
        full.visual_extra.insert("query".into(), q.clone());
        base = matrix::with_fields(&full, &keep);
    }
    let mut k = 0usize;
    let map = keep
        .iter()
        .map(|kept| {
            kept.then(|| {
                let i = k;
                k = k.saturating_add(1);
                i
            })
        })
        .collect();
    let names = crate::visual_calcs::field_names(v);
    Some(Split {
        base,
        map,
        calcs,
        names,
        hidden,
        roles: v.fields.iter().map(|b| b.role.clone()).collect(),
    })
}

// ---------------------------------------------------------------------------------------------
// values
// ---------------------------------------------------------------------------------------------

/// A value of the visual matrix.
#[derive(Debug, Clone, PartialEq)]
enum V {
    Blank,
    /// A decimal number, or a whole one below [`whole::FROM`].
    Num(f64),
    /// A whole number a double may not hold, as the evaluator's (`general::V`).
    Whole(i64),
    Text(String),
    Bool(bool),
}

impl V {
    fn of(j: &Value) -> V {
        match j {
            Value::Null => V::Blank,
            Value::Bool(b) => V::Bool(*b),
            Value::Number(n) => match n.as_i64().filter(|n| !whole::is_small(*n)) {
                Some(n) => V::Whole(n),
                None => n.as_f64().map_or(V::Blank, V::Num),
            },
            Value::String(s) => V::Text(s.clone()),
            other => V::Text(other.to_string()),
        }
    }

    fn json(&self) -> Value {
        match self {
            V::Blank => Value::Null,
            V::Num(x) if x.is_finite() => json!(x),
            V::Num(_) => Value::Null,
            V::Whole(n) => json!(n),
            V::Text(s) => json!(s),
            V::Bool(b) => json!(b),
        }
    }

    fn num(&self) -> Option<f64> {
        match self {
            V::Num(x) => Some(*x),
            V::Whole(n) => Some(*n as f64),
            V::Bool(b) => Some(f64::from(u8::from(*b))),
            V::Text(s) => s.trim().parse().ok(),
            V::Blank => None,
        }
    }

    /// The whole number it is, or may be: a small one may be a decimal number without a fraction.
    fn as_whole(&self) -> Option<i64> {
        match self {
            V::Whole(n) => Some(*n),
            V::Num(x) => whole::of_f64(*x),
            V::Bool(b) => Some(i64::from(*b)),
            V::Text(_) | V::Blank => None,
        }
    }

    /// The evaluator's number it is, for its rules on whole numbers.
    fn wide(&self) -> general::V {
        match self {
            V::Whole(n) => general::V::Whole(*n),
            V::Bool(b) => general::V::Bool(*b),
            v => v.num().map_or(general::V::Blank, general::V::Num),
        }
    }

    fn truthy(&self) -> Result<bool, Fail> {
        match self {
            V::Blank => Ok(false),
            V::Bool(b) => Ok(*b),
            V::Num(x) => Ok(*x != 0.0),
            V::Whole(n) => Ok(*n != 0),
            V::Text(s) => match s.to_ascii_lowercase().as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(Fail::Error(format!("cannot convert \"{s}\" to true/false"))),
            },
        }
    }

    fn text(&self) -> String {
        match self {
            V::Blank => String::new(),
            V::Num(x) => {
                if x.fract() == 0.0 && x.abs() < 1e15 {
                    format!("{x:.0}")
                } else {
                    x.to_string()
                }
            }
            V::Whole(n) => n.to_string(),
            V::Text(s) => s.clone(),
            V::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        }
    }

    /// The key of a member of an axis: a text as its column stores it (en-US: ASCII case only, so
    /// `Ωmega` and `ωmega` are two members, as `ILIK` and `ilik` are in tr-TR).
    fn key(&self, texts: &TextStorage) -> Option<Key> {
        match self {
            V::Blank => None,
            V::Num(x) => Key::of(&CellValue::Real(*x)),
            V::Whole(n) => Key::of(&CellValue::Int(*n)),
            V::Text(s) => Some(Key::Related(texts.equivalence_key(s))),
            V::Bool(b) => Some(Key::Bool(*b)),
        }
    }
}

// What numbers a double may not hold need, kept out of `eval` and `call`, which call themselves.

/// `f`, the evaluator's arithmetic on [`V::wide`] numbers.
#[cold]
#[inline(never)]
fn large(f: impl FnOnce() -> Result<general::V, super::Fail>) -> Result<V, Fail> {
    match f() {
        Ok(general::V::Num(x)) => Ok(V::Num(x)),
        Ok(general::V::Whole(n)) => Ok(V::Whole(n)),
        Ok(general::V::Bool(b)) => Ok(V::Bool(b)),
        Ok(general::V::Blank) => Ok(V::Blank),
        _ => Err(Fail::Error("a number out of range".into())),
    }
}

/// The number literal `text`, whose double is `x`.
#[cold]
#[inline(never)]
fn large_literal(text: &str, x: f64) -> V {
    match text.parse::<i64>() {
        Ok(n) if !whole::is_small(n) => V::Whole(n),
        _ => V::Num(x),
    }
}

/// `MOD(a, b)` of whole numbers (`is` as in [`binary`]), of the sign of `b`; `None`: decimal ones,
/// or `b` is 0.
#[cold]
#[inline(never)]
fn large_mod(a: &V, b: &V, is: impl FnMut(bool) -> Option<bool>) -> Option<V> {
    let (n, m) = (i128::from(a.as_whole()?), i128::from(b.as_whole()?));
    if !general::whole_operands(&a.wide(), &b.wide(), is) {
        return None;
    }
    let r = n.checked_rem(m)?;
    let r = if r != 0 && (r < 0) != (m < 0) {
        r.checked_add(m)?
    } else {
        r
    };
    // (less than a divisor of 64 bits)
    let r = i64::try_from(r).ok()?;
    Some(if whole::is_small(r) {
        V::Num(r as f64)
    } else {
        V::Whole(r)
    })
}

/// Why a calculation (or one cell of it) has no value.
#[derive(Debug, Clone, PartialEq)]
enum Fail {
    /// A construct BIcraft does not evaluate: the whole calculation is left blank.
    Unsupported(String),
    /// An error in this cell (it is blank).
    Error(String),
}

fn unsupported<T>(why: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Unsupported(why.into()))
}

/// Ascending order of axis keys: blank numbers between the negative numbers and zero, blank text
/// before every text (`DEFAULT`), or blanks first / last.
fn cmp_v(lang: TextOrder, a: &V, b: &V, blanks: Blanks) -> Ordering {
    match (a, b) {
        (V::Blank, V::Blank) => Ordering::Equal,
        (V::Blank, other) | (other, V::Blank) => {
            let blank_first = match blanks {
                Blanks::First => true,
                Blanks::Last => false,
                Blanks::Default => match other {
                    V::Num(x) => *x >= 0.0,
                    V::Whole(n) => *n >= 0,
                    _ => true,
                },
            };
            let o = if blank_first {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            if matches!(a, V::Blank) { o } else { o.reverse() }
        }
        (V::Num(x), V::Num(y)) => number_order(*x, *y),
        (V::Whole(x), V::Whole(y)) => x.cmp(y),
        (V::Whole(x), V::Num(y)) => order_places(whole::place(*x), whole::place_f64(*y)),
        (V::Num(x), V::Whole(y)) => order_places(whole::place_f64(*x), whole::place(*y)),
        (V::Text(x), V::Text(y)) => lang.compare(x, y),
        (V::Bool(x), V::Bool(y)) => x.cmp(y),
        (x, y) => rank(x).cmp(&rank(y)),
    }
}

fn order_places(a: whole::Place, b: whole::Place) -> Ordering {
    number_order(a.0, b.0).then(a.1.cmp(&b.1))
}

fn rank(v: &V) -> u8 {
    match v {
        V::Blank => 0,
        V::Num(_) | V::Whole(_) => 1,
        V::Text(_) => 2,
        V::Bool(_) => 3,
    }
}

/// A sum of numbers, as doubles and, while they may all be whole, exact.
#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    x: f64,
    exact: i128,
    /// How many numbers it adds, how many of them are surely decimal, and how many surely whole
    /// ([`V::Whole`]).
    n: u32,
    decimal: u32,
    whole: u32,
    /// Its numbers add up within what a double holds: `exact` is not kept.
    held: bool,
}

impl Sum {
    /// The sum `x` of `n` numbers, which a double holds.
    fn held(x: f64, n: usize) -> Sum {
        Sum {
            x,
            n: u32::try_from(n).unwrap_or(u32::MAX),
            held: true,
            ..Sum::default()
        }
    }

    /// Adds `v` when it is a number.
    #[inline]
    fn add(&mut self, v: &V) {
        let (x, n) = match v {
            // (`whole::of_f64` without its call to round)
            V::Num(x) => {
                let n = *x as i64;
                (*x, (n as f64 == *x && !whole::is_past(*x)).then_some(n))
            }
            V::Blank => return,
            v => match v.num() {
                Some(x) => (x, v.as_whole()),
                None => return,
            },
        };
        self.x += x;
        self.n = self.n.saturating_add(1);
        match n {
            Some(n) => self.exact = self.exact.saturating_add(i128::from(n)),
            None => self.decimal = self.decimal.saturating_add(1),
        }
        if matches!(v, V::Whole(_)) {
            self.whole = self.whole.saturating_add(1);
        }
    }

    /// What it adds after `first`, a sum of its first numbers.
    fn after(&self, first: &Sum) -> Sum {
        Sum {
            x: self.x - first.x,
            exact: self.exact.saturating_sub(first.exact),
            n: self.n.saturating_sub(first.n),
            decimal: self.decimal.saturating_sub(first.decimal),
            whole: self.whole.saturating_sub(first.whole),
            held: self.held,
        }
    }

    /// The exact sum when a double may not give it and its numbers are whole (`is` tells by their
    /// expression, when their values do not).
    fn past(&self, is: impl FnOnce() -> Option<bool>) -> Option<i128> {
        if self.held {
            return None;
        }
        let past = self.whole > 0 || self.exact as f64 != self.x || whole::is_past(self.x);
        (past && self.decimal == 0 && (self.whole > 0 || is() == Some(true))).then_some(self.exact)
    }

    /// `SUM`: blank over no number.
    fn total(&self, is: impl FnOnce() -> Option<bool>) -> V {
        if self.n == 0 {
            return V::Blank;
        }
        match self.past(is) {
            None => V::Num(self.x),
            Some(n) => match i64::try_from(n) {
                Ok(n) if !whole::is_small(n) => V::Whole(n),
                _ => V::Num(n as f64),
            },
        }
    }

    /// `AVERAGE`: blank over no number.
    fn average(&self, is: impl FnOnce() -> Option<bool>) -> V {
        if self.n == 0 {
            return V::Blank;
        }
        V::Num(self.past(is).map_or(self.x, |n| n as f64) / f64::from(self.n))
    }
}

// ---------------------------------------------------------------------------------------------
// the visual matrix
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ax {
    Rows,
    Cols,
    /// The small multiples (`ROWPAGES`): kept by the visual's own cells, walked only when named.
    Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blanks {
    Default,
    First,
    Last,
}

/// A level: how many fields of the row axis, of the column axis and of the small multiples it
/// keeps. The visual's own cells keep every small multiple; `COLLAPSE` along `ROWPAGES` and
/// `LOOKUPWITHTOTALS` reach the levels across them.
type Lv = (usize, usize, usize);

/// The [`V::key`]s of a cell's members.
type MemberKey = Vec<Option<Key>>;

#[derive(Debug, Clone, Default)]
struct Level {
    rows: Vec<Vec<V>>,
    index: HashMap<MemberKey, usize>,
}

/// The visual matrix: the fields' positions on each axis and the levels' cells (one row of
/// every field per cell).
#[derive(Debug, Clone, Default)]
struct Matrix {
    /// The order of texts in the model's language.
    lang: TextOrder,
    /// Which texts are one member.
    texts: TextStorage,
    /// Row-axis grouping fields, top level first (positions among the visual's fields).
    rows: Vec<usize>,
    /// Column-axis grouping fields.
    cols: Vec<usize>,
    /// Small-multiple fields: the visual's cells keep them, a walk partitions by them unless it
    /// walks `ROWPAGES`.
    pages: Vec<usize>,
    /// The row-axis fields form one level (a table's columns), not one level each.
    one_row_level: bool,
    /// Per field: the names it is referred to by.
    names: Vec<Vec<String>>,
    /// Per field: whether its values are whole numbers, by its type (`None`: not known).
    whole: Vec<Option<bool>>,
    levels: HashMap<Lv, Level>,
    /// Per grouping field whose model column has a sort-by column: the sort-by value of each of
    /// its values (by [`V::key`]); the axes are ordered by it.
    sort_keys: HashMap<usize, HashMap<Option<Key>, V>>,
    /// The visual's own sort by its grouping fields (field, descending), in sort order: a walk
    /// without `ORDERBY` follows it (Power BI Desktop 2.160.1233.0; a sort by a measure is not
    /// here and leaves the walks in the axis order).
    visual_sort: Vec<(usize, bool)>,
    /// The levels and orders a query's `WITH VISUAL SHAPE` gives, instead of the visual's.
    given: Option<shape::Axes>,
}

impl Matrix {
    /// How many fields of axis `ax` level `lv` keeps.
    fn kept_on(&self, lv: Lv, ax: Ax) -> usize {
        level_of(lv, ax)
    }

    /// The fields a walk along `axis` (its fields, outermost first) orders by, each with whether
    /// it is descending: the visual's sort by one of them comes first on a table (its rows are
    /// one level, ordered as the visual shows them) and sets its direction on a matrix, whose
    /// levels keep their nesting (Power BI Desktop 2.160.1233.0, a table of Group and Region
    /// sorted by Region, descending, walked F to A across the groups).
    fn walk_order(&self, mut axis: Vec<usize>) -> (Vec<usize>, Vec<bool>) {
        let mut desc = vec![false; axis.len()];
        if let Some(given) = &self.given {
            return given.order(&axis);
        }
        if self.one_row_level {
            for (f, d) in self.visual_sort.iter().rev() {
                if let Some(i) = axis.iter().position(|x| x == f) {
                    axis.remove(i);
                    desc.remove(i);
                    axis.insert(0, *f);
                    desc.insert(0, *d);
                }
            }
        } else {
            for (f, d) in &self.visual_sort {
                if let Some(i) = axis.iter().position(|x| x == f)
                    && let Some(slot) = desc.get_mut(i)
                {
                    *slot = *d;
                }
            }
        }
        (axis, desc)
    }

    /// Field `f` of cell (`lv`, `row`) as the axis orders it: its sort-by value when it has one.
    fn sorted(&self, lv: Lv, row: usize, f: usize) -> V {
        let v = self.cell(lv, row, f);
        self.sort_keys
            .get(&f)
            .and_then(|m| m.get(&v.key(&self.texts)))
            .cloned()
            .unwrap_or(v)
    }

    fn kept(&self, lv: Lv) -> Vec<usize> {
        self.fields_at(Ax::Pages, lv.2)
            .iter()
            .chain(self.fields_at(Ax::Rows, lv.0))
            .chain(self.fields_at(Ax::Cols, lv.1))
            .copied()
            .collect()
    }

    /// The fields of axis `ax` that its level `d` keeps.
    fn fields_at(&self, ax: Ax, d: usize) -> &[usize] {
        let all = self.axis_fields(ax);
        let n = if let Some(given) = &self.given {
            given.fields_through(ax, d)
        } else if ax == Ax::Rows && self.one_row_level {
            if d > 0 { all.len() } else { 0 }
        } else {
            d.min(all.len())
        };
        all.get(..n).unwrap_or(&[])
    }

    fn key(&self, lv: Lv, row: &[V]) -> MemberKey {
        self.members(&self.kept(lv), row)
    }

    /// The [`V::key`] of each of `fields` in `row`.
    fn members(&self, fields: &[usize], row: &[V]) -> MemberKey {
        fields
            .iter()
            .map(|f| row.get(*f).and_then(|v| v.key(&self.texts)))
            .collect()
    }

    fn add(&mut self, lv: Lv, rows: Vec<Vec<V>>) {
        if self.levels.contains_key(&lv) {
            return;
        }
        let mut level = Level::default();
        for r in rows {
            let k = self.key(lv, &r);
            if !level.index.contains_key(&k) {
                level.index.insert(k, level.rows.len());
                level.rows.push(r);
            }
        }
        self.levels.insert(lv, level);
    }

    fn cell(&self, lv: Lv, row: usize, field: usize) -> V {
        self.levels
            .get(&lv)
            .and_then(|l| l.rows.get(row))
            .and_then(|r| r.get(field))
            .cloned()
            .unwrap_or(V::Blank)
    }

    fn row(&self, lv: Lv, row: usize) -> &[V] {
        self.levels
            .get(&lv)
            .and_then(|l| l.rows.get(row))
            .map_or(&[], Vec::as_slice)
    }

    /// How many levels axis `ax` has below its total.
    fn depth(&self, ax: Ax) -> usize {
        if let Some(given) = &self.given {
            return given.depth(ax);
        }
        match ax {
            Ax::Rows if self.one_row_level => usize::from(!self.rows.is_empty()),
            Ax::Rows => self.rows.len(),
            Ax::Cols => self.cols.len(),
            Ax::Pages => self.pages.len(),
        }
    }

    fn axis_fields(&self, ax: Ax) -> &[usize] {
        match ax {
            Ax::Rows => &self.rows,
            Ax::Cols => &self.cols,
            Ax::Pages => &self.pages,
        }
    }

    /// The field named `name` (case-insensitive).
    fn field(&self, name: &str) -> Option<usize> {
        self.names
            .iter()
            .position(|n| n.iter().any(|x| x.eq_ignore_ascii_case(name)))
    }

    /// The axis and level (0-based) of grouping field `f` (a small multiple's on `ROWPAGES`).
    fn axis_of(&self, f: usize) -> Option<(Ax, usize)> {
        if let Some(given) = &self.given {
            return [Ax::Rows, Ax::Cols, Ax::Pages].into_iter().find_map(|ax| {
                let k = self.axis_fields(ax).iter().position(|x| *x == f)?;
                Some((ax, given.level_at(ax, k)))
            });
        }
        if let Some(k) = self.rows.iter().position(|x| *x == f) {
            return Some((Ax::Rows, if self.one_row_level { 0 } else { k }));
        }
        if let Some(k) = self.pages.iter().position(|x| *x == f) {
            return Some((Ax::Pages, k));
        }
        self.cols.iter().position(|x| *x == f).map(|k| (Ax::Cols, k))
    }

    /// The cell of level `to` that holds cell (`lv`, `row`) (`to` keeps fewer fields).
    fn ancestor(&self, lv: Lv, row: usize, to: Lv) -> Option<usize> {
        let k = self.key(to, self.row(lv, row));
        self.levels.get(&to)?.index.get(&k).copied()
    }
}

/// Densifies the levels that cross both axes, as the engine's visual shape does (Desktop 2.160,
/// `DENSIFY`): every member of the row axis (with its small multiple) meets every member of the
/// column axis, the cells without data blank, so a walk along an axis passes them
/// (`FIRST([x], ROWS)` in a column whose first row has no data is blank). The cells added are
/// evaluated like the others and not shown. False when a level would exceed [`MAX_DENSE`] cells
/// (then nothing is added).
fn densify(m: &mut Matrix) -> bool {
    let mut lvs: Vec<Lv> = m
        .levels
        .keys()
        .copied()
        .filter(|lv| lv.0 > 0 && lv.1 > 0)
        .collect();
    lvs.sort_unstable();
    let mut added: Vec<(Lv, Vec<Vec<V>>)> = Vec::new();
    for lv in lvs {
        let Some(level) = m.levels.get(&lv) else { continue };
        let width = level.rows.first().map_or(0, Vec::len);
        let row_fields: Vec<usize> = m
            .fields_at(Ax::Pages, lv.2)
            .iter()
            .chain(m.fields_at(Ax::Rows, lv.0))
            .copied()
            .collect();
        let col_fields: Vec<usize> = m.fields_at(Ax::Cols, lv.1).to_vec();
        let mut row_members: Vec<Vec<V>> = Vec::new();
        let mut col_members: Vec<Vec<V>> = Vec::new();
        let mut seen_r = HashSet::new();
        let mut seen_c = HashSet::new();
        for r in &level.rows {
            let pick = |fs: &[usize]| -> Vec<V> {
                fs.iter()
                    .map(|f| r.get(*f).cloned().unwrap_or(V::Blank))
                    .collect()
            };
            let (a, b) = (pick(&row_fields), pick(&col_fields));
            if seen_r.insert(m.members(&row_fields, r)) {
                row_members.push(a);
            }
            if seen_c.insert(m.members(&col_fields, r)) {
                col_members.push(b);
            }
        }
        if row_members.len().saturating_mul(col_members.len()) > MAX_DENSE {
            return false;
        }
        let mut rows = Vec::new();
        for a in &row_members {
            for b in &col_members {
                let mut r = vec![V::Blank; width];
                for (f, x) in row_fields.iter().zip(a).chain(col_fields.iter().zip(b)) {
                    if let Some(slot) = r.get_mut(*f) {
                        *slot = x.clone();
                    }
                }
                if !level.index.contains_key(&m.key(lv, &r)) {
                    rows.push(r);
                }
            }
        }
        added.push((lv, rows));
    }
    for (lv, rows) in added {
        let keys: Vec<MemberKey> = rows.iter().map(|r| m.key(lv, r)).collect();
        if let Some(level) = m.levels.get_mut(&lv) {
            for (r, k) in rows.into_iter().zip(keys) {
                level.index.insert(k, level.rows.len());
                level.rows.push(r);
            }
        }
    }
    true
}

/// The depth of `lv` on axis `ax`.
fn level_of(lv: Lv, ax: Ax) -> usize {
    match ax {
        Ax::Rows => lv.0,
        Ax::Cols => lv.1,
        Ax::Pages => lv.2,
    }
}

/// `lv` at depth `d` on axis `ax`.
fn with_level(lv: Lv, ax: Ax, d: usize) -> Lv {
    match ax {
        Ax::Rows => (d, lv.1, lv.2),
        Ax::Cols => (lv.0, d, lv.2),
        Ax::Pages => (lv.0, lv.1, d),
    }
}

/// Where an expression is evaluated: one cell, or a set of cells of one level.
#[derive(Debug, Clone, PartialEq)]
enum Cx {
    Cell(Lv, usize),
    Set(Lv, Vec<usize>),
}

impl Cx {
    fn lv(&self) -> Lv {
        match self {
            Cx::Cell(lv, _) | Cx::Set(lv, _) => *lv,
        }
    }

    fn cells(&self) -> Vec<usize> {
        match self {
            Cx::Cell(_, r) => vec![*r],
            Cx::Set(_, rs) => rs.clone(),
        }
    }

    fn of(lv: Lv, mut rows: Vec<usize>) -> Cx {
        rows.dedup();
        match rows.as_slice() {
            [one] => Cx::Cell(lv, *one),
            _ => Cx::Set(lv, rows),
        }
    }
}

#[derive(Debug, Clone)]
enum Val {
    Scalar(V),
    Table(Cx),
}

/// How a window-like function walks an axis.
#[derive(Debug, Clone)]
struct Walk<'e> {
    axes: Vec<Ax>,
    blanks: Blanks,
    reset: Reset,
    /// `ORDERBY` keys and whether descending.
    order: Vec<(OrderKey<'e>, bool)>,
    /// `PARTITIONBY` fields.
    partition: Vec<usize>,
    /// The call it comes from (its arguments' address and first walk argument): the same call
    /// walks the same partitions, so they are computed once per level.
    site: (usize, usize),
}

/// One key of an `ORDERBY`: a field of the visual, or an expression evaluated at each cell.
#[derive(Debug, Clone)]
enum OrderKey<'e> {
    Field(usize),
    Expr(&'e Expr),
}

/// A partition of a walk in order: its cells, and per position the first position tied with it
/// on the ordering keys and how many positions up to it start a new key (computed once).
#[derive(Debug)]
struct Part {
    cells: Vec<usize>,
    tie_first: Vec<usize>,
    breaks: Vec<usize>,
}

/// A walk's partitions over one level: per cell its partition and its position there, per
/// partition its cells (in level order) and, once ordered, the [`Part`].
#[derive(Debug, Default)]
struct Parts {
    of: Vec<usize>,
    pos: Vec<usize>,
    members: Vec<Vec<usize>>,
    sorted: Vec<Option<Rc<Part>>>,
}

/// The partition of the current cell along a walk and the cell's position in it; `at` names the
/// cached partition (walk, partition) the running sums are kept for.
#[derive(Debug, Clone)]
struct Walked {
    part: Rc<Part>,
    pos: usize,
    at: Option<(usize, usize)>,
}

impl Walked {
    fn cells(&self) -> &[usize] {
        &self.part.cells
    }

    fn cell(&self, i: usize) -> Option<usize> {
        self.part.cells.get(i).copied()
    }
}

/// The numbers of an expression along a cached partition, as far as they were needed: each
/// position's number, and the running sum and count of numbers through it.
#[derive(Debug, Default)]
struct Running {
    vals: Vec<Option<f64>>,
    run: Vec<f64>,
    cnt: Vec<usize>,
    /// The sum of the numbers' magnitudes.
    size: f64,
    /// The running sums with their exact value, from when a double may not hold one: most
    /// partitions never need them.
    exact: Option<Vec<Sum>>,
}

impl Running {
    fn push(&mut self, v: &V) {
        let x = v.num();
        let (run, cnt) = (
            self.run.last().copied().unwrap_or(0.0),
            self.cnt.last().copied().unwrap_or(0),
        );
        self.size += x.map_or(0.0, f64::abs);
        if self.exact.is_none() && whole::is_past(self.size) {
            self.exact = Some(self.sums());
        }
        if let Some(exact) = &mut self.exact {
            let mut sum = exact.last().copied().unwrap_or_default();
            sum.add(v);
            exact.push(sum);
        }
        self.vals.push(x);
        self.run.push(x.map_or(run, |x| run + x));
        self.cnt.push(cnt.saturating_add(usize::from(x.is_some())));
    }

    /// The exact running sums of the numbers so far, none of them a [`V::Whole`].
    #[cold]
    fn sums(&self) -> Vec<Sum> {
        let mut sum = Sum::default();
        let with = |x: &Option<f64>| {
            if let Some(x) = x {
                sum.add(&V::Num(*x));
            }
            sum
        };
        self.vals.iter().map(with).collect()
    }

    /// The sum through position `i`.
    fn at(&self, i: usize) -> Sum {
        match &self.exact {
            Some(exact) => exact.get(i).copied().unwrap_or_default(),
            None => Sum::held(
                self.run.get(i).copied().unwrap_or(0.0),
                self.cnt.get(i).copied().unwrap_or(0),
            ),
        }
    }
}

/// The positions `lo..hi` a window covers along its walk (of a level), `None` when empty.
type Span = (Lv, Option<(Walked, usize, usize)>);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Reset {
    None,
    /// Partition by the first `k` levels of the walked axes' hierarchy (and every level when the cell
    /// is at or above that one).
    Absolute(usize),
    /// Partition by the levels `k` or more above the cell's; on the hierarchy's deepest level,
    /// by its first level at least (the engine's results, Desktop 2.160.1233.0).
    Relative(usize),
    /// By a field of a walked axis and every level above it.
    Field(usize),
}

struct Eval<'m> {
    m: &'m Matrix,
    visits: usize,
    /// The walks' partitions, by (level, call site).
    walk_ids: HashMap<(Lv, (usize, usize)), usize>,
    parts: Vec<Parts>,
    /// Running sums along cached partitions, by (walk, partition, expression's address); kept
    /// only for expressions evaluated without variables.
    sums: HashMap<(usize, usize, usize), Running>,
    /// Per (level, deeper level): the cells of the deeper level under each cell's key.
    children: HashMap<(Lv, Lv), HashMap<MemberKey, Vec<usize>>>,
    /// Whether each variable of the calculation (lower case) holds whole numbers, by its type; a
    /// name defined twice with two types is not known.
    vars: HashMap<String, Option<bool>>,
}

fn number(e: &Expr) -> Option<f64> {
    match e {
        Expr::Number { text, .. } => text.parse().ok(),
        Expr::Unary { op, operand, .. } if op == "-" => number(operand).map(|x| -x),
        Expr::Unary { op, operand, .. } if op == "+" => number(operand),
        _ => None,
    }
}

fn name_of(e: &Expr) -> Option<String> {
    match e {
        Expr::Name {
            name, quoted: false, ..
        } => Some(name.to_ascii_uppercase()),
        _ => None,
    }
}

fn axes_of(e: &Expr) -> Option<Vec<Ax>> {
    let n = name_of(e)?;
    if !visual_calc::is_axis(&n) {
        return None;
    }
    let mut out = Vec::new();
    for w in n.split_whitespace() {
        match w {
            "ROWS" => out.push(Ax::Rows),
            "COLUMNS" => out.push(Ax::Cols),
            "ROWPAGES" => out.push(Ax::Pages),
            _ => {}
        }
    }
    Some(out)
}

fn arg(args: &[Option<Expr>], i: usize) -> Option<&Expr> {
    args.get(i).and_then(Option::as_ref)
}

/// Whether the values of `e` over `m` are whole numbers, by its type (a condition counts as one,
/// as in arithmetic); `None`: its type is not known.
fn is_whole(m: &Matrix, vars: &HashMap<String, Option<bool>>, e: &Expr, depth: usize) -> Option<bool> {
    if depth > MAX_DEPTH {
        return None;
    }
    let of = |e: &Expr| is_whole(m, vars, e, depth.saturating_add(1));
    // whole when each is; one that is not decides
    let all = |es: &mut dyn Iterator<Item = &Expr>| {
        let mut known = None;
        for e in es {
            match of(e) {
                Some(true) => known = Some(true),
                other => return other,
            }
        }
        known
    };
    // one of several results: of one type, or not known, as for the evaluator
    let one = |mut es: &mut dyn Iterator<Item = &Expr>| {
        let first = es.next().and_then(of);
        first.filter(|_| Iterator::all(&mut es, |e| of(e) == first))
    };
    match e {
        Expr::Number { text, .. } => Some(text.bytes().all(|b| b.is_ascii_digit())),
        Expr::Bool { .. } => Some(true),
        Expr::Str { .. } => Some(false),
        Expr::Name { name, .. } => vars.get(&name.to_lowercase()).copied().flatten(),
        Expr::Column {
            table: None, name, ..
        } => m.field(name).and_then(|f| m.whole.get(f)).copied().flatten(),
        Expr::Unary { op, .. } if op.eq_ignore_ascii_case("NOT") => Some(true),
        Expr::Unary { operand, .. } => of(operand),
        Expr::Binary { op, lhs, rhs, .. } => match op.as_str() {
            "+" | "-" | "*" => all(&mut [&**lhs, &**rhs].into_iter()),
            "/" | "^" | "&" => Some(false),
            _ => Some(true),
        },
        Expr::Chain { ops, .. } if ops.contains(&"/") => Some(false),
        Expr::Chain { operands, .. } => all(&mut operands.iter()),
        Expr::Var { body, .. } => of(body),
        Expr::Call { name, args, .. } => {
            let nth = |i: usize| arg(args, i).and_then(of);
            match name.to_ascii_uppercase().as_str() {
                "COUNT" | "COUNTA" | "COUNTX" | "COUNTAX" | "COUNTBLANK" | "COUNTROWS" | "DISTINCTCOUNT"
                | "RANK" | "ROWNUMBER" | "INT" | "SIGN" | "ISBLANK" | "ISATLEVEL" | "TRUE" | "FALSE"
                | "NOT" | "AND" | "OR" => Some(true),
                "MIN" | "MAX" | "MOD" => all(&mut args.iter().flatten()),
                "SUM" | "ABS" | "ROUND" | "CALCULATE" | "COALESCE" | "RUNNINGSUM" | "FIRST" | "LAST"
                | "PREVIOUS" | "NEXT" | "COLLAPSE" | "COLLAPSEALL" | "EXPAND" | "EXPANDALL" | "LOOKUP"
                | "LOOKUPWITHTOTALS" => nth(0),
                "SUMX" | "MINX" | "MAXX" => nth(1),
                "IF" | "IF.EAGER" => one(&mut args.iter().skip(1).flatten()),
                "SWITCH" => {
                    // a value, then pairs of a case and its result, and the last alone: the others'
                    let n = args.len();
                    let result = |i: usize| i > 1 && (i.is_multiple_of(2) || i.saturating_add(1) == n);
                    one(&mut args
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| result(*i))
                        .filter_map(|(_, a)| a.as_ref()))
                }
                "AVERAGE" | "AVERAGEX" | "MOVINGAVERAGE" | "DIVIDE" | "SQRT" | "EXP" | "LN" | "POWER" => {
                    Some(false)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// [`Eval::vars`] of the calculation `e`, inner variables included.
fn variables(m: &Matrix, e: &Expr, vars: &mut HashMap<String, Option<bool>>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Var { bindings, body, .. } => {
            for b in bindings {
                variables(m, &b.value, vars, d);
                let is = is_whole(m, vars, &b.value, d);
                vars.entry(b.name.to_lowercase())
                    .and_modify(|v| *v = if *v == is { is } else { None })
                    .or_insert(is);
            }
            variables(m, body, vars, d);
        }
        Expr::Unary { operand, .. } => variables(m, operand, vars, d),
        Expr::Binary { lhs, rhs, .. } => {
            variables(m, lhs, vars, d);
            variables(m, rhs, vars, d);
        }
        Expr::Chain { operands, .. } => {
            for x in operands {
                variables(m, x, vars, d);
            }
        }
        Expr::Call { args, .. } => {
            for a in args.iter().flatten() {
                variables(m, a, vars, d);
            }
        }
        _ => {}
    }
}

impl<'m> Eval<'m> {
    /// To evaluate the calculation `e` over `m`.
    fn new(m: &'m Matrix, e: &Expr) -> Self {
        let mut vars = HashMap::new();
        variables(m, e, &mut vars, 0);
        Eval {
            vars,
            m,
            visits: 0,
            walk_ids: HashMap::new(),
            parts: Vec::new(),
            sums: HashMap::new(),
            children: HashMap::new(),
        }
    }

    /// Whether the values of `e` are whole numbers, by its type ([`is_whole`]).
    fn is_whole(&self, e: &Expr) -> Option<bool> {
        is_whole(self.m, &self.vars, e, 0)
    }

    fn tick(&mut self, n: usize) -> Result<(), Fail> {
        self.visits = self.visits.saturating_add(n);
        if self.visits > MAX_VISITS {
            return unsupported(format!("more than {MAX_VISITS} cells visited"));
        }
        Ok(())
    }

    /// The default axis: ROWS, or COLUMNS when the visual has no row axis.
    fn default_axes(&self) -> Vec<Ax> {
        if self.m.rows.is_empty() && !self.m.cols.is_empty() {
            vec![Ax::Cols]
        } else {
            vec![Ax::Rows]
        }
    }

    /// The axis, blanks, `ORDERBY` and reset arguments of a window-like function (`args[from..]`),
    /// told apart by their shape; a number is the reset.
    fn walk_args<'e>(&self, args: &'e [Option<Expr>], from: usize) -> Result<Walk<'e>, Fail> {
        let mut w = Walk {
            axes: self.default_axes(),
            blanks: Blanks::Default,
            reset: Reset::None,
            order: Vec::new(),
            partition: Vec::new(),
            site: (args.as_ptr() as usize, from),
        };
        for a in args.iter().skip(from).flatten() {
            if let Some(ax) = axes_of(a) {
                w.axes = ax;
                continue;
            }
            if let Some(n) = number(a) {
                w.reset = if n > 0.0 {
                    Reset::Absolute(n as usize)
                } else if n < 0.0 {
                    Reset::Relative((-n) as usize)
                } else {
                    Reset::None
                };
                continue;
            }
            match a {
                Expr::Name { .. } => match name_of(a).as_deref() {
                    Some("NONE") => w.reset = Reset::None,
                    Some("HIGHESTPARENT") => w.reset = Reset::Absolute(1),
                    Some("LOWESTPARENT") => w.reset = Reset::Relative(1),
                    Some("DEFAULT" | "KEEP") => w.blanks = Blanks::Default,
                    Some("FIRST") => w.blanks = Blanks::First,
                    Some("LAST") => w.blanks = Blanks::Last,
                    _ => return unsupported("an argument of a visual calculation function"),
                },
                Expr::Column {
                    table: None, name, ..
                } => match self.m.field(name) {
                    Some(f) if self.m.axis_of(f).is_some() => w.reset = Reset::Field(f),
                    _ => return unsupported(format!("reset by [{name}], which is no axis field")),
                },
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("ORDERBY") => {
                    let mut i = 0usize;
                    while let Some(e) = arg(args, i) {
                        let key = match e {
                            Expr::Column {
                                table: None, name, ..
                            } => OrderKey::Field(
                                self.m
                                    .field(name)
                                    .ok_or_else(|| Fail::Unsupported(format!("ORDERBY [{name}]")))?,
                            ),
                            other => OrderKey::Expr(other),
                        };
                        let desc = arg(args, i.saturating_add(1))
                            .and_then(name_of)
                            .filter(|k| k == "ASC" || k == "DESC");
                        i = i.saturating_add(if desc.is_some() { 2 } else { 1 });
                        w.order.push((key, desc.as_deref() == Some("DESC")));
                    }
                }
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("PARTITIONBY") => {
                    for e in args.iter().flatten() {
                        let Expr::Column {
                            table: None, name, ..
                        } = e
                        else {
                            return unsupported("PARTITIONBY of something else than a field of the visual");
                        };
                        let f = self
                            .m
                            .field(name)
                            .ok_or_else(|| Fail::Unsupported(format!("PARTITIONBY [{name}]")))?;
                        w.partition.push(f);
                    }
                }
                // the engine refuses MATCHBY of the visual's fields, on every axis (Desktop
                // 2.160.1233.0): they are not columns of the relation the function walks
                Expr::Call { name, .. } if name.eq_ignore_ascii_case("MATCHBY") => {
                    return Err(Fail::Error(
                        "MATCHBY is refused: its fields are not columns of the axis the function walks"
                            .into(),
                    ));
                }
                _ => return unsupported("an argument of a visual calculation function"),
            }
        }
        // a reset goes with neither ORDERBY nor PARTITIONBY (Learn's pages of RANK, ROWNUMBER,
        // OFFSET, INDEX and WINDOW)
        if w.reset != Reset::None && (!w.order.is_empty() || !w.partition.is_empty()) {
            return Err(Fail::Error(
                "a reset cannot be combined with ORDERBY or PARTITIONBY".into(),
            ));
        }
        // an axis that is not on the visual is ignored
        w.axes.retain(|a| self.m.depth(*a) > 0);
        // PARTITIONBY takes only fields of the walked axes (the engine refuses the others)
        for f in &w.partition {
            if !self.m.axis_of(*f).is_some_and(|(ax, _)| w.axes.contains(&ax)) {
                let name = self
                    .m
                    .names
                    .get(*f)
                    .and_then(|n| n.first())
                    .cloned()
                    .unwrap_or_default();
                return Err(Fail::Error(format!(
                    "PARTITIONBY [{name}] is refused: it is no field of the axis the function walks"
                )));
            }
        }
        Ok(w)
    }

    /// The partition of cell (`lv`, `row`) along `w`, in order, and the cell's position in it.
    /// A call's partitions are computed once per level, each ordered when first walked (for
    /// every cell again only when an `ORDERBY` expression is evaluated under variables).
    fn walk(
        &mut self,
        lv: Lv,
        row: usize,
        w: &Walk<'_>,
        env: &[(String, Val)],
        depth: usize,
    ) -> Result<Walked, Fail> {
        let alone = Walked {
            part: Rc::new(Part {
                cells: vec![row],
                tie_first: vec![0],
                breaks: vec![0],
            }),
            pos: 0,
            at: None,
        };
        if w.axes.is_empty() {
            return Ok(alone);
        }
        if !self.m.levels.contains_key(&lv) {
            return Ok(alone);
        }
        self.tick(1)?;
        let cached = env.is_empty() || w.order.iter().all(|(k, _)| matches!(k, OrderKey::Field(_)));
        if !cached {
            let parts = self.partitions(lv, w)?;
            let p = parts.of.get(row).copied().unwrap_or(0);
            let cells = parts.members.get(p).cloned().unwrap_or_default();
            let part = self.order(lv, cells, w, env, depth)?;
            let pos = part.cells.iter().position(|c| *c == row).unwrap_or(0);
            return Ok(Walked {
                part: Rc::new(part),
                pos,
                at: None,
            });
        }
        let id = match self.walk_ids.get(&(lv, w.site)) {
            Some(id) => *id,
            None => {
                let parts = self.partitions(lv, w)?;
                let id = self.parts.len();
                self.parts.push(parts);
                self.walk_ids.insert((lv, w.site), id);
                id
            }
        };
        let Some(p) = self.parts.get(id).and_then(|ps| ps.of.get(row)).copied() else {
            return Ok(alone);
        };
        let done = self
            .parts
            .get(id)
            .and_then(|ps| ps.sorted.get(p))
            .and_then(Option::clone);
        let part = match done {
            Some(part) => part,
            None => {
                let cells = self
                    .parts
                    .get_mut(id)
                    .and_then(|ps| ps.members.get_mut(p))
                    .map(std::mem::take)
                    .unwrap_or_default();
                let part = Rc::new(self.order(lv, cells, w, env, depth)?);
                if let Some(ps) = self.parts.get_mut(id) {
                    for (i, c) in part.cells.iter().enumerate() {
                        if let Some(slot) = ps.pos.get_mut(*c) {
                            *slot = i;
                        }
                    }
                    if let Some(slot) = ps.sorted.get_mut(p) {
                        *slot = Some(Rc::clone(&part));
                    }
                }
                part
            }
        };
        let pos = self
            .parts
            .get(id)
            .and_then(|ps| ps.pos.get(row))
            .copied()
            .unwrap_or(0);
        Ok(Walked {
            part,
            pos,
            at: Some((id, p)),
        })
    }

    /// The partitions of level `lv` along `w`: by the axes not walked (the small multiples unless
    /// named), the reset's fields and the `PARTITIONBY` fields.
    fn partitions(&mut self, lv: Lv, w: &Walk<'_>) -> Result<Parts, Fail> {
        let m = self.m;
        let Some(level) = m.levels.get(&lv) else {
            return Ok(Parts::default());
        };
        // the reset counts levels in the walked axes' one hierarchy, the last axis outermost
        // (ROWS COLUMNS: the column fields, then the row fields; the engine's results, Desktop
        // 2.160.1233.0): each level's fields, and whether the cell's level keeps it
        let mut levels: Vec<(&[usize], bool)> = Vec::new();
        for ax in w.axes.iter().rev() {
            let kept = m.kept_on(lv, *ax);
            for i in 0..m.depth(*ax) {
                let above = m.fields_at(*ax, i).len();
                let fields = m.fields_at(*ax, i.saturating_add(1)).get(above..).unwrap_or(&[]);
                levels.push((fields, i < kept));
            }
        }
        // the cell's depth: its deepest kept level; a relative reset counts the kept levels only
        // (a total level in between is skipped)
        let d = levels
            .iter()
            .rposition(|l| l.1)
            .map_or(0, |i| i.saturating_add(1));
        let kept: Vec<usize> = (0..levels.len())
            .filter(|i| levels.get(*i).is_some_and(|l| l.1))
            .collect();
        let n = kept.len();
        let upto = |k: usize| levels.iter().take(k).filter(|l| l.1).count();
        let reset = match w.reset {
            Reset::None => 0,
            Reset::Absolute(k) => upto(k.min(d)),
            Reset::Relative(k) if n > 0 && n == levels.len() => n.saturating_sub(k).max(1),
            Reset::Relative(k) => n.saturating_sub(k),
            Reset::Field(f) => levels
                .iter()
                .position(|l| l.0.contains(&f))
                .map_or(0, |i| upto(i.saturating_add(1).min(d))),
        };
        let mut part: Vec<usize> = Vec::new();
        for ax in [Ax::Pages, Ax::Rows, Ax::Cols] {
            if !w.axes.contains(&ax) {
                part.extend(m.fields_at(ax, m.kept_on(lv, ax)));
            }
        }
        // the first `reset` kept levels
        for i in kept.iter().take(reset) {
            part.extend(levels.get(*i).map_or(&[][..], |l| l.0).iter().copied());
        }
        part.extend(w.partition.iter().copied());
        self.tick(level.rows.len())?;
        let n = level.rows.len();
        let mut out = Parts {
            of: Vec::with_capacity(n),
            pos: vec![0; n],
            ..Parts::default()
        };
        let mut ids: HashMap<MemberKey, usize> = HashMap::new();
        for (i, r) in level.rows.iter().enumerate() {
            let next = out.members.len();
            let p = *ids.entry(m.members(&part, r)).or_insert(next);
            if p == next {
                out.members.push(Vec::new());
                out.sorted.push(None);
            }
            if let Some(cells) = out.members.get_mut(p) {
                cells.push(i);
            }
            out.of.push(p);
        }
        Ok(out)
    }

    /// The cells of one partition (of level `lv`) in the walk's order: `ORDERBY` with ties by the
    /// axes, else the walked axes' fields (the last axis outermost) in their sort-by order, in
    /// the visual's sort when it sorts by one of them ([`Matrix::walk_order`]).
    fn order(
        &mut self,
        lv: Lv,
        cells: Vec<usize>,
        w: &Walk<'_>,
        env: &[(String, Val)],
        depth: usize,
    ) -> Result<Part, Fail> {
        let m = self.m;
        self.tick(cells.len())?;
        let mut axis: Vec<usize> = Vec::new();
        for ax in w.axes.iter().rev() {
            axis.extend(m.fields_at(*ax, m.kept_on(lv, *ax)));
        }
        let (axis, axis_desc) = m.walk_order(axis);
        let mut keyed: Vec<(usize, Vec<V>, Vec<V>)> = Vec::with_capacity(cells.len());
        for r in cells {
            let tie: Vec<V> = axis.iter().map(|f| m.sorted(lv, r, *f)).collect();
            let primary = if w.order.is_empty() {
                tie.clone()
            } else {
                let mut ks = Vec::with_capacity(w.order.len());
                for (k, _) in &w.order {
                    ks.push(match k {
                        // a field by its own values, not its model sort-by column: Desktop
                        // 2.160.1233.0 walks ORDERBY([Month]) Apr, Feb, Jan…, alphabetically
                        OrderKey::Field(f) => m.cell(lv, r, *f),
                        OrderKey::Expr(e) => {
                            self.tick(1)?;
                            self.eval(e, &Cx::Cell(lv, r), env, depth)?
                        }
                    });
                }
                ks
            };
            keyed.push((r, primary, tie));
        }
        let desc: Vec<bool> = if w.order.is_empty() {
            axis_desc.clone()
        } else {
            w.order.iter().map(|(_, d)| *d).collect()
        };
        keyed.sort_by(|a, b| {
            for (i, (x, y)) in a.1.iter().zip(&b.1).enumerate() {
                let o = cmp_v(m.lang, x, y, w.blanks);
                let o = if desc.get(i).copied().unwrap_or(false) {
                    o.reverse()
                } else {
                    o
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            for (i, (x, y)) in a.2.iter().zip(&b.2).enumerate() {
                let o = cmp_v(m.lang, x, y, w.blanks);
                let o = if axis_desc.get(i).copied().unwrap_or(false) {
                    o.reverse()
                } else {
                    o
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
            a.0.cmp(&b.0)
        });
        // ties on the ordering keys: each position's first tied position, and the new keys
        // up to it (RANK's SKIP and DENSE)
        let n = keyed.len();
        let mut tie_first: Vec<usize> = Vec::with_capacity(n);
        let mut breaks: Vec<usize> = Vec::with_capacity(n);
        for i in 0..n {
            let tied = i > 0
                && match (keyed.get(i - 1), keyed.get(i)) {
                    (Some(a), Some(b)) => {
                        a.1.iter()
                            .zip(&b.1)
                            .all(|(x, y)| cmp_v(m.lang, x, y, w.blanks) == Ordering::Equal)
                    }
                    _ => false,
                };
            let (prev_first, prev_breaks) = (
                tie_first.last().copied().unwrap_or(0),
                breaks.last().copied().unwrap_or(0),
            );
            if tied {
                tie_first.push(prev_first);
                breaks.push(prev_breaks);
            } else {
                tie_first.push(i);
                breaks.push(if i > 0 { prev_breaks.saturating_add(1) } else { 0 });
            }
        }
        Ok(Part {
            cells: keyed.into_iter().map(|k| k.0).collect(),
            tie_first,
            breaks,
        })
    }

    /// The numbers of `e` along walk `wk` (of level `lv`) through position `upto` (exclusive),
    /// kept along the cached partition; `None` when `wk` is not cached or `e` is evaluated under
    /// variables (then the caller adds the cells up itself).
    fn running(
        &mut self,
        wk: &Walked,
        lv: Lv,
        e: &Expr,
        upto: usize,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<Option<(usize, usize, usize)>, Fail> {
        let Some((id, p)) = wk.at else { return Ok(None) };
        if !env.is_empty() {
            return Ok(None);
        }
        let key = (id, p, std::ptr::from_ref(e) as usize);
        loop {
            let have = self.sums.get(&key).map_or(0, |s| s.vals.len());
            if have >= upto {
                break;
            }
            let Some(r) = wk.cell(have) else { break };
            self.tick(1)?;
            let x = self.eval(e, &Cx::Cell(lv, r), env, d)?;
            let s = self.sums.entry(key).or_default();
            s.push(&x);
        }
        Ok(Some(key))
    }

    /// The sum of the numbers of `e` at positions `lo..hi` of walk `wk`: cell by cell
    /// up to [`DIRECT_WINDOW`] cells, else as the difference of the running sums (a window from
    /// the first position is its running sum: the same additions in the same order).
    fn window_sum(
        &mut self,
        wk: &Walked,
        lv: Lv,
        e: &Expr,
        (lo, hi): (usize, usize),
        env: &[(String, Val)],
        d: usize,
    ) -> Result<Sum, Fail> {
        let hi = hi.min(wk.cells().len());
        let mut sum = Sum::default();
        if lo >= hi {
            return Ok(sum);
        }
        let key = self.running(wk, lv, e, hi, env, d)?;
        match key.and_then(|k| self.sums.get(&k)) {
            Some(s) => {
                sum = s.at(hi - 1);
                if lo > 0 {
                    sum = sum.after(&s.at(lo - 1));
                    if hi - lo <= DIRECT_WINDOW {
                        sum.x = s.vals.get(lo..hi).into_iter().flatten().flatten().sum();
                    }
                }
            }
            None => {
                for i in lo..hi {
                    let Some(r) = wk.cell(i) else { continue };
                    self.tick(1)?;
                    sum.add(&self.eval(e, &Cx::Cell(lv, r), env, d)?);
                }
            }
        }
        Ok(sum)
    }

    fn cell_of(cx: &Cx) -> Result<(Lv, usize), Fail> {
        match cx {
            Cx::Cell(lv, r) => Ok((*lv, *r)),
            Cx::Set(lv, rs) if rs.len() == 1 => Ok((*lv, rs.first().copied().unwrap_or(0))),
            Cx::Set(..) => Err(Fail::Error("a window function over several cells".into())),
        }
    }

    fn eval(&mut self, e: &Expr, cx: &Cx, env: &[(String, Val)], depth: usize) -> Result<V, Fail> {
        if depth > MAX_DEPTH {
            return unsupported("the expression nests too deeply");
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { text, .. } => match text.parse::<f64>() {
                Ok(x) if whole::is_past(x) => Ok(large_literal(text, x)),
                Ok(x) => Ok(V::Num(x)),
                Err(_) => Err(Fail::Error(format!("bad number {text}"))),
            },
            Expr::Str { value, .. } => Ok(V::Text(value.clone())),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Name { name, .. } => match env.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, Val::Scalar(v))) => Ok(v.clone()),
                Some((_, Val::Table(_))) => unsupported(format!("table variable {name} used as a value")),
                None => unsupported(format!("`{name}` as a value")),
            },
            Expr::Column {
                table: None, name, ..
            } => {
                let f = self
                    .m
                    .field(name)
                    .ok_or_else(|| Fail::Unsupported(format!("no field [{name}]")))?;
                self.value(f, cx)
            }
            Expr::Column { .. } => unsupported("a model column in a visual calculation"),
            Expr::Unary { op, operand, .. } => {
                let v = self.eval(operand, cx, env, d)?;
                match op.to_ascii_uppercase().as_str() {
                    "-" => Ok(match v {
                        V::Blank => V::Blank,
                        V::Whole(_) => return large(|| general::negate(&v.wide())),
                        other => V::Num(-other.num().ok_or_else(|| Fail::Error("not a number".into()))?),
                    }),
                    "+" => Ok(v),
                    "NOT" => Ok(V::Bool(!v.truthy()?)),
                    _ => unsupported(format!("operator {op}")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let up = op.to_ascii_uppercase();
                if up == "&&" || up == "||" {
                    let a = self.eval(lhs, cx, env, d)?.truthy()?;
                    if (up == "&&" && !a) || (up == "||" && a) {
                        return Ok(V::Bool(a));
                    }
                    return Ok(V::Bool(self.eval(rhs, cx, env, d)?.truthy()?));
                }
                let a = self.eval(lhs, cx, env, d)?;
                let b = self.eval(rhs, cx, env, d)?;
                binary(self.m.lang, &up, &a, &b, |left| {
                    self.is_whole(if left { lhs } else { rhs })
                })
            }
            Expr::Chain { operands, ops, .. } => {
                let mut rest = operands.iter();
                let mut v = match rest.next() {
                    Some(x) => self.eval(x, cx, env, d)?,
                    None => V::Blank,
                };
                // whether the first `told` operands make a whole number, as [`is_whole`] tells it of
                // the tree this stands for
                let (mut told, mut so_far) = (0usize, Some(true));
                for (i, (op, x)) in ops.iter().zip(rest).enumerate() {
                    let b = self.eval(x, cx, env, d)?;
                    v = binary(self.m.lang, op, &v, &b, |left| {
                        if !left {
                            return self.is_whole(x);
                        }
                        while told <= i {
                            if told.checked_sub(1).and_then(|k| ops.get(k)) == Some(&"/") {
                                so_far = Some(false);
                            } else if so_far == Some(true) {
                                so_far = operands.get(told).and_then(|e| self.is_whole(e));
                            }
                            told = told.saturating_add(1);
                        }
                        so_far
                    })?;
                }
                Ok(v)
            }
            Expr::Var { bindings, body, .. } => {
                let mut env: Vec<(String, Val)> = env.to_vec();
                for b in bindings {
                    let v = match self.table(&b.value, cx, &env, d) {
                        Ok(t) => Val::Table(t),
                        Err(_) => Val::Scalar(self.eval(&b.value, cx, &env, d)?),
                    };
                    env.push((b.name.clone(), v));
                }
                self.eval(body, cx, &env, d)
            }
            Expr::Call { name, args, .. } => self.call(&name.to_ascii_uppercase(), args, cx, env, d),
            Expr::TableCtor { .. } | Expr::Tuple { .. } => unsupported("a table constructor"),
        }
    }

    /// Field `f` in `cx`: its cell, or over several cells their one value (an error when they
    /// differ, as the engine's; blank over no cell).
    fn value(&self, f: usize, cx: &Cx) -> Result<V, Fail> {
        let lv = cx.lv();
        let mut it = cx.cells().into_iter().map(|r| self.m.cell(lv, r, f));
        let Some(first) = it.next() else {
            return Ok(V::Blank);
        };
        let key = first.key(&self.m.texts);
        if it.all(|x| x.key(&self.m.texts) == key) {
            Ok(first)
        } else {
            Err(Fail::Error(
                "a field of the visual has several values where one is expected".into(),
            ))
        }
    }

    /// The cells an expression evaluated as a table stands for (`RANGE`, navigation-only
    /// `COLLAPSE` / `EXPAND`, a table variable).
    fn table(&mut self, e: &Expr, cx: &Cx, env: &[(String, Val)], depth: usize) -> Result<Cx, Fail> {
        if depth > MAX_DEPTH {
            return unsupported("the expression nests too deeply");
        }
        match e {
            Expr::Name { name, .. } => match env.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, Val::Table(t))) => Ok(t.clone()),
                _ => unsupported(format!("`{name}` as a table")),
            },
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    "RANGE" => {
                        let (lv, wk, lo, hi) = self.range_span(args, cx, env, depth)?;
                        Ok(span_cx(lv, &wk, lo, hi))
                    }
                    "COLLAPSE" | "COLLAPSEALL" | "EXPAND" | "EXPANDALL" => {
                        // navigation only: every argument is an axis, a number or a field
                        self.navigate(&up, args, 0, cx)
                    }
                    "OFFSET" | "INDEX" | "WINDOW" => self.window(&up, args, cx, env, depth),
                    _ => unsupported(format!("{up} as a table in a visual calculation")),
                }
            }
            _ => unsupported("a table expression"),
        }
    }

    /// The positions `RANGE` (`args`) covers along its walk from cell `cx`: `lo..hi`, within the
    /// partition.
    fn range_span(
        &mut self,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        depth: usize,
    ) -> Result<(Lv, Walked, usize, usize), Fail> {
        let (lv, row) = Self::cell_of(cx)?;
        let step = arg(args, 0)
            .and_then(number)
            .ok_or_else(|| Fail::Unsupported("RANGE's step must be a number".into()))?;
        let (include, from) = match arg(args, 1) {
            Some(Expr::Bool { value, .. }) => (*value, 2),
            Some(Expr::Call { name, args: a, .. })
                if a.is_empty()
                    && (name.eq_ignore_ascii_case("TRUE") || name.eq_ignore_ascii_case("FALSE")) =>
            {
                (name.eq_ignore_ascii_case("TRUE"), 2)
            }
            _ => (true, 1),
        };
        let w = self.walk_args(args, from)?;
        let wk = self.walk(lv, row, &w, env, depth)?;
        let pos = wk.pos;
        let s = step.abs().min(1e9) as usize;
        let (mut lo, mut hi) = if step < 0.0 {
            (pos.saturating_sub(s), pos)
        } else {
            (pos.saturating_add(1), pos.saturating_add(1).saturating_add(s))
        };
        // the current cell, when included, joins the range on its side
        if include {
            lo = lo.min(pos);
            hi = hi.max(pos.saturating_add(1));
        }
        let hi = hi.min(wk.cells().len()).max(lo);
        Ok((lv, wk, lo, hi))
    }

    /// The positions a `WINDOW` or `RANGE` table `t` covers from cell `cx` (`lo..hi` of its walk),
    /// `None` for another table; the inner `None` when the window is empty.
    fn span_of(&mut self, t: &Expr, cx: &Cx, env: &[(String, Val)], d: usize) -> Result<Option<Span>, Fail> {
        let Expr::Call { name, args, .. } = t else {
            return Ok(None);
        };
        if name.eq_ignore_ascii_case("WINDOW") {
            return self.window_span("WINDOW", args, cx, env, d).map(Some);
        }
        if name.eq_ignore_ascii_case("RANGE") {
            let (lv, wk, lo, hi) = self.range_span(args, cx, env, d)?;
            return Ok(Some((lv, Some((wk, lo, hi)))));
        }
        Ok(None)
    }

    /// `agg` (`SUM`, `AVERAGE` or `COUNT`) of the numbers of `e` over a `WINDOW` or `RANGE` table
    /// `t` wider than [`DIRECT_WINDOW`] cells, from the running sums along its partition; `None`
    /// when the cells are to be visited one by one (another table, a narrow window, variables).
    fn span_aggregate(
        &mut self,
        agg: &str,
        t: &Expr,
        e: &Expr,
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<Option<V>, Fail> {
        if !env.is_empty() {
            return Ok(None);
        }
        let Some((lv, Some((wk, lo, hi)))) = self.span_of(t, cx, env, d)? else {
            return Ok(None);
        };
        if wk.at.is_none() || hi.saturating_sub(lo) <= DIRECT_WINDOW {
            return Ok(None);
        }
        let sum = self.window_sum(&wk, lv, e, (lo, hi), env, d)?;
        Ok(Some(match agg {
            "SUM" => sum.total(|| self.is_whole(e)),
            "AVERAGE" => sum.average(|| self.is_whole(e)),
            "COUNT" => count(sum.n as usize),
            _ => V::Blank,
        }))
    }

    /// The cells of level `to` under cell (`lv`, `row`) (`to` keeps more fields), from an index
    /// of `to` built once per pair of levels.
    fn descendants(&mut self, lv: Lv, row: usize, to: Lv) -> Result<Vec<usize>, Fail> {
        let m = self.m;
        if !self.children.contains_key(&(lv, to)) {
            let mut index: HashMap<MemberKey, Vec<usize>> = HashMap::new();
            if let Some(level) = m.levels.get(&to) {
                self.tick(level.rows.len())?;
                for (i, r) in level.rows.iter().enumerate() {
                    index.entry(m.key(lv, r)).or_default().push(i);
                }
            }
            self.children.insert((lv, to), index);
        }
        let k = m.key(lv, m.row(lv, row));
        Ok(self
            .children
            .get(&(lv, to))
            .and_then(|index| index.get(&k))
            .cloned()
            .unwrap_or_default())
    }

    /// The cells `COLLAPSE` / `COLLAPSEALL` / `EXPAND` / `EXPANDALL` navigate to from `cx`; their
    /// navigation arguments start at `args[from]`.
    fn navigate(&mut self, up: &str, args: &[Option<Expr>], from: usize, cx: &Cx) -> Result<Cx, Fail> {
        let lv = cx.lv();
        let mut target = lv;
        let rest: Vec<&Expr> = args.iter().skip(from).flatten().collect();
        let collapse = up.starts_with("COLLAPSE");
        let all = up.ends_with("ALL");
        if let Some(mut axes) = rest.first().and_then(|e| axes_of(e)) {
            // an axis that is not on the visual is ignored
            axes.retain(|a| self.m.depth(*a) > 0);
            let n = match rest.get(1) {
                Some(e) => number(e)
                    .filter(|x| *x >= 0.0)
                    .ok_or_else(|| Fail::Unsupported(format!("{up}'s level count must be a number")))?
                    as usize,
                None => 1,
            };
            if all {
                for ax in &axes {
                    let to = if collapse { 0 } else { self.m.depth(*ax) };
                    target = with_level(target, *ax, to);
                }
            } else {
                // each axis named moves `n` levels, up or down, within its own hierarchy (the
                // engine's results, Desktop 2.160.1233.0: COLLAPSE over ROWS COLUMNS goes up a
                // level on both axes)
                for ax in &axes {
                    let cur = level_of(target, *ax);
                    let to = if collapse {
                        cur.saturating_sub(n)
                    } else {
                        cur.saturating_add(n).min(self.m.depth(*ax))
                    };
                    target = with_level(target, *ax, to);
                }
            }
        } else if !all && !rest.is_empty() {
            for e in &rest {
                let Expr::Column {
                    table: None, name, ..
                } = e
                else {
                    return unsupported(format!("an argument of {up}"));
                };
                let Some((ax, k)) = self.m.field(name).and_then(|f| self.m.axis_of(f)) else {
                    return unsupported(format!("{up} to [{name}], which is no axis field"));
                };
                let cur = level_of(target, ax);
                target = if collapse {
                    with_level(target, ax, cur.min(k))
                } else {
                    with_level(target, ax, cur.max(k.saturating_add(1)))
                };
            }
        } else {
            return unsupported(format!("{up} without an axis"));
        }
        if target == lv {
            return Ok(cx.clone());
        }
        if !self.m.levels.contains_key(&target) {
            return Err(Fail::Error(format!(
                "level {target:?} of the visual matrix is not available"
            )));
        }
        let mut rows = Vec::new();
        for r in cx.cells() {
            self.tick(1)?;
            if target.0 <= lv.0 && target.1 <= lv.1 && target.2 <= lv.2 {
                if let Some(a) = self.m.ancestor(lv, r, target) {
                    rows.push(a);
                }
            } else if target.0 >= lv.0 && target.1 >= lv.1 && target.2 >= lv.2 {
                let ds = self.descendants(lv, r, target)?;
                self.tick(ds.len())?;
                rows.extend(ds);
            } else {
                return unsupported(format!("{up} up one axis and down the other"));
            }
        }
        rows.sort_unstable();
        Ok(Cx::of(target, rows))
    }

    /// A position argument of `OFFSET`, `INDEX` or `WINDOW`, evaluated at `cx`: a whole number
    /// (truncated, capped), `None` when blank.
    fn position(&mut self, e: &Expr, cx: &Cx, env: &[(String, Val)], d: usize) -> Result<Option<i128>, Fail> {
        match self.eval(e, cx, env, d)? {
            V::Blank => Ok(None),
            v => {
                let x = v
                    .num()
                    .ok_or_else(|| Fail::Error(format!("the position \"{}\" is not a number", v.text())))?;
                Ok(Some(x.trunc().clamp(-1e12, 1e12) as i128))
            }
        }
    }

    /// The cells `OFFSET`, `INDEX` or `WINDOW` return from cell `cx` (none when outside the
    /// partition).
    fn window(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<Cx, Fail> {
        match self.window_span(up, args, cx, env, d)? {
            (lv, Some((wk, lo, hi))) => {
                self.tick(hi.saturating_sub(lo))?;
                Ok(span_cx(lv, &wk, lo, hi))
            }
            (lv, None) => Ok(Cx::Set(lv, Vec::new())),
        }
    }

    /// The positions `OFFSET`, `INDEX` or `WINDOW` cover along their walk from cell `cx`
    /// (`lo..hi`), `None` when outside the partition.
    fn window_span(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<Span, Fail> {
        let (lv, row) = Self::cell_of(cx)?;
        let need =
            |i: usize| arg(args, i).ok_or_else(|| Fail::Unsupported(format!("{up} without its position")));
        let is_kind = |e: Option<&Expr>| -> Option<bool> {
            match e.and_then(name_of).as_deref() {
                Some("ABS") => Some(true),
                Some("REL") => Some(false),
                _ => None,
            }
        };
        // (from, from is absolute, to, to is absolute, first walk argument)
        let (from, from_abs, to, to_abs, rest) = match up {
            "OFFSET" => {
                let n = self.position(need(0)?, cx, env, d)?;
                (n, false, n, false, 1)
            }
            "INDEX" => {
                let n = self.position(need(0)?, cx, env, d)?;
                // 0 and blank are no position
                let n = n.filter(|x| *x != 0);
                (n, true, n, true, 1)
            }
            _ => {
                // WINDOW(from[, from_type], to[, to_type], …)
                let f = self.position(need(0)?, cx, env, d)?;
                let (fa, ti) = match (args.get(1), is_kind(arg(args, 1))) {
                    (_, Some(abs)) => (abs, 2),
                    (Some(None), None) => (false, 2),
                    _ => (false, 1),
                };
                let t_expr =
                    arg(args, ti).ok_or_else(|| Fail::Unsupported("WINDOW without its end".to_string()))?;
                let t = self.position(t_expr, cx, env, d)?;
                let (ta, rest) = match is_kind(arg(args, ti.saturating_add(1))) {
                    Some(abs) => (abs, ti.saturating_add(2)),
                    None => (false, ti.saturating_add(1)),
                };
                // a blank bound counts as 0
                (Some(f.unwrap_or(0)), fa, Some(t.unwrap_or(0)), ta, rest)
            }
        };
        let w = self.walk_args(args, rest)?;
        let wk = self.walk(lv, row, &w, env, d)?;
        let len = wk.cells().len() as i128;
        let pos = wk.pos as i128;
        let at = |n: i128, abs: bool| -> i128 {
            if !abs {
                pos.saturating_add(n)
            } else if n > 0 {
                n.saturating_sub(1)
            } else if n == 0 {
                0
            } else {
                len.saturating_add(n)
            }
        };
        let (Some(f), Some(t)) = (from, to) else {
            return Ok((lv, None));
        };
        let (lo, hi) = (at(f, from_abs), at(t, to_abs));
        if up != "WINDOW" && (lo < 0 || lo >= len) {
            return Ok((lv, None));
        }
        if lo > hi || hi < 0 || lo >= len {
            return Ok((lv, None));
        }
        // within 0..len, so the conversions hold
        let lo = usize::try_from(lo.max(0)).unwrap_or(0);
        let hi = usize::try_from(hi.min(len.saturating_sub(1))).unwrap_or(0);
        Ok((lv, Some((wk, lo, hi.saturating_add(1)))))
    }

    /// `LOOKUP` / `LOOKUPWITHTOTALS`: `expression` at the one cell of the visual matrix whose
    /// fields equal the given values; the other fields are the current cell's (`LOOKUP`) or the
    /// total (`LOOKUPWITHTOTALS`).
    fn lookup(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<V, Fail> {
        let e = arg(args, 0).ok_or_else(|| Fail::Unsupported(format!("{up} without its expression")))?;
        let (lv, row) = Self::cell_of(cx)?;
        let totals = up == "LOOKUPWITHTOTALS";
        let mut pairs: Vec<(usize, V)> = Vec::new();
        let mut inferred = false;
        let mut i = 1usize;
        while i < args.len() {
            match (arg(args, i), arg(args, i.saturating_add(1))) {
                (
                    Some(Expr::Column {
                        table: None, name, ..
                    }),
                    Some(ve),
                ) => {
                    let f = self
                        .m
                        .field(name)
                        .ok_or_else(|| Fail::Unsupported(format!("no field [{name}]")))?;
                    if self.m.axis_of(f).is_none() {
                        return unsupported(format!(
                            "{up} filters [{name}], which is on no axis of the visual"
                        ));
                    }
                    let v = self.eval(ve, cx, env, d)?;
                    pairs.push((f, v));
                    i = i.saturating_add(2);
                }
                (Some(k), None) if !totals && i.saturating_add(1) == args.len() => {
                    match name_of(k).as_deref() {
                        Some("EXPLICIT") => break,
                        Some("INFERRED") => {
                            inferred = true;
                            break;
                        }
                        _ => return unsupported(format!("an argument of {up}")),
                    }
                }
                _ => return unsupported(format!("an argument of {up}")),
            }
        }
        // the level: the current one (or the total), deep enough for every field filtered
        let mut target: Lv = if totals { (0, 0, 0) } else { lv };
        for (f, _) in &pairs {
            if let Some((ax, k)) = self.m.axis_of(*f) {
                let need = k.saturating_add(1).max(level_of(target, ax));
                target = with_level(target, ax, need);
            }
        }
        let Some(level) = self.m.levels.get(&target) else {
            return Err(Fail::Error(format!(
                "level {target:?} of the visual matrix is not available"
            )));
        };
        let mut current: Vec<usize> = if totals { Vec::new() } else { self.m.kept(lv) };
        if inferred {
            // INFERRED: a field on the axes of the supplied fields that has one value among the
            // cells matching the supplied values is determined by them; it is not taken from the
            // current cell
            let axes: Vec<Ax> = pairs
                .iter()
                .filter_map(|(f, _)| self.m.axis_of(*f).map(|(ax, _)| ax))
                .collect();
            self.tick(level.rows.len())?;
            let matching: Vec<&Vec<V>> = level
                .rows
                .iter()
                .filter(|cells| {
                    pairs
                        .iter()
                        .all(|(f, v)| lookup_eq(cells.get(*f).unwrap_or(&V::Blank), v))
                })
                .collect();
            let m = self.m;
            current.retain(|f| {
                let on_axis = axes.iter().any(|ax| m.axis_fields(*ax).contains(f));
                let mut values = matching.iter().map(|c| c.get(*f).and_then(|v| v.key(&m.texts)));
                let determined = values.next().is_some_and(|first| values.all(|x| x == first));
                !(on_axis && determined)
            });
        }
        let mut want: Vec<(usize, V)> = Vec::new();
        for f in self.m.kept(target) {
            if let Some((_, v)) = pairs.iter().rev().find(|(x, _)| *x == f) {
                want.push((f, v.clone()));
            } else if current.contains(&f) {
                want.push((f, self.m.cell(lv, row, f)));
            }
        }
        self.tick(level.rows.len())?;
        let mut found: Option<usize> = None;
        for (r, cells) in level.rows.iter().enumerate() {
            let hit = want
                .iter()
                .all(|(f, v)| lookup_eq(cells.get(*f).unwrap_or(&V::Blank), v));
            if hit {
                if found.is_some() {
                    return Err(Fail::Error(format!(
                        "several cells of the visual matrix match {up}'s filters"
                    )));
                }
                found = Some(r);
            }
        }
        // no matching cell: blank, as the engine gives (Desktop 2.160.1233.0)
        match found {
            Some(r) => self.eval(e, &Cx::Cell(target, r), env, d),
            None => Ok(V::Blank),
        }
    }

    fn call(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<V, Fail> {
        let a0 = arg(args, 0);
        let need0 = || a0.ok_or_else(|| Fail::Unsupported(format!("{up} without its first argument")));
        match up {
            "RUNNINGSUM" | "FIRST" | "LAST" | "PREVIOUS" | "NEXT" | "MOVINGAVERAGE" => {
                let e = need0()?;
                let (lv, row) = Self::cell_of(cx)?;
                let (steps, from) = match up {
                    "PREVIOUS" | "NEXT" => match arg(args, 1).and_then(number) {
                        Some(n) => (n, 2),
                        None => (1.0, 1),
                    },
                    "MOVINGAVERAGE" => (
                        arg(args, 1).and_then(number).ok_or_else(|| {
                            Fail::Unsupported("MOVINGAVERAGE's window size must be a number".into())
                        })?,
                        2,
                    ),
                    _ => (0.0, 1),
                };
                let (include, from) = if up == "MOVINGAVERAGE" {
                    match arg(args, 2) {
                        Some(Expr::Bool { value, .. }) => (*value, 3),
                        _ => (true, from),
                    }
                } else {
                    (true, from)
                };
                let w = self.walk_args(args, from)?;
                let wk = self.walk(lv, row, &w, env, d)?;
                let pos = wk.pos;
                match up {
                    "RUNNINGSUM" => {
                        let sum = self.window_sum(&wk, lv, e, (0, pos.saturating_add(1)), env, d)?;
                        Ok(sum.total(|| self.is_whole(e)))
                    }
                    "MOVINGAVERAGE" => {
                        let size = steps.clamp(0.0, 1e9) as usize;
                        let span = if include {
                            (pos.saturating_add(1).saturating_sub(size), pos.saturating_add(1))
                        } else {
                            (pos.saturating_sub(size), pos)
                        };
                        let sum = self.window_sum(&wk, lv, e, span, env, d)?;
                        Ok(sum.average(|| self.is_whole(e)))
                    }
                    _ => {
                        let target = match up {
                            "FIRST" => Some(0),
                            "LAST" => wk.cells().len().checked_sub(1),
                            "PREVIOUS" => usize::try_from(i128::from(pos as u64) - steps as i128).ok(),
                            _ => usize::try_from(i128::from(pos as u64) + steps as i128).ok(),
                        };
                        match target.and_then(|t| wk.cell(t)) {
                            Some(r) => self.eval(e, &Cx::Cell(lv, r), env, d),
                            None => Ok(V::Blank),
                        }
                    }
                }
            }
            "COLLAPSE" | "COLLAPSEALL" | "EXPAND" | "EXPANDALL" => {
                let e = need0()?;
                let to = self.navigate(up, args, 1, cx)?;
                self.eval(e, &to, env, d)
            }
            "ISATLEVEL" => {
                let Some(Expr::Column {
                    table: None, name, ..
                }) = a0
                else {
                    return unsupported("ISATLEVEL of something else than a field");
                };
                let f = self
                    .m
                    .field(name)
                    .ok_or_else(|| Fail::Unsupported(format!("no field [{name}]")))?;
                let lv = cx.lv();
                Ok(V::Bool(match self.m.axis_of(f) {
                    Some((ax, k)) => k < level_of(lv, ax),
                    // not grouping: present at every level
                    None => true,
                }))
            }
            "CALCULATE" => {
                let e = need0()?;
                // SUM, AVERAGE or COUNT of a field over a wide window: from the running sums
                if let (
                    Some(Expr::Call {
                        name, args: inner, ..
                    }),
                    Some(t),
                    None,
                ) = (a0, arg(args, 1), args.get(2))
                    && inner.len() == 1
                    && let Some(f @ Expr::Column { table: None, .. }) = arg(inner, 0)
                {
                    let agg = name.to_ascii_uppercase();
                    if matches!(agg.as_str(), "SUM" | "AVERAGE" | "COUNT")
                        && let Some(v) = self.span_aggregate(&agg, t, f, cx, env, d)?
                    {
                        return Ok(v);
                    }
                }
                let mut to = cx.clone();
                for a in args.iter().skip(1).flatten() {
                    to = self.table(a, &to, env, d)?;
                }
                self.eval(e, &to, env, d)
            }
            "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" | "COUNTA" | "COUNTBLANK" | "DISTINCTCOUNT"
                if args.len() == 1 =>
            {
                let Some(Expr::Column {
                    table: None, name, ..
                }) = a0
                else {
                    return unsupported(format!("{up} of an expression (use {up}X)"));
                };
                let f = self
                    .m
                    .field(name)
                    .ok_or_else(|| Fail::Unsupported(format!("no field [{name}]")))?;
                let lv = cx.lv();
                let vals: Vec<V> = cx.cells().into_iter().map(|r| self.m.cell(lv, r, f)).collect();
                let is = || self.m.whole.get(f).copied().flatten();
                Ok(aggregate(self.m.lang, &self.m.texts, up, &vals, is))
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                if matches!(up, "SUMX" | "AVERAGEX" | "COUNTX")
                    && let Some(e) = arg(args, 1)
                    && let Some(v) = self.span_aggregate(up.trim_end_matches('X'), need0()?, e, cx, env, d)?
                {
                    return Ok(v);
                }
                let t = self.table(need0()?, cx, env, d)?;
                let e =
                    arg(args, 1).ok_or_else(|| Fail::Unsupported(format!("{up} without an expression")))?;
                let lv = t.lv();
                let mut vals = Vec::new();
                for r in t.cells() {
                    self.tick(1)?;
                    vals.push(self.eval(e, &Cx::Cell(lv, r), env, d)?);
                }
                let base = up.trim_end_matches('X');
                Ok(aggregate(
                    self.m.lang,
                    &self.m.texts,
                    if base == "COUNTA" { "COUNTA" } else { base },
                    &vals,
                    || self.is_whole(e),
                ))
            }
            "COUNTROWS" => {
                if let Some((_, span)) = self.span_of(need0()?, cx, env, d)? {
                    let n = span.map_or(0, |(_, lo, hi)| hi.saturating_sub(lo));
                    return Ok(count(n));
                }
                let t = self.table(need0()?, cx, env, d)?;
                let n = t.cells().len();
                Ok(if n == 0 { V::Blank } else { V::Num(n as f64) })
            }
            "IF" | "IF.EAGER" => {
                let c = self.eval(need0()?, cx, env, d)?.truthy()?;
                match arg(args, if c { 1 } else { 2 }) {
                    Some(e) => self.eval(e, cx, env, d),
                    None => Ok(V::Blank),
                }
            }
            "SWITCH" => {
                let v = self.eval(need0()?, cx, env, d)?;
                let mut i = 1usize;
                while let (Some(w), Some(r)) = (arg(args, i), arg(args, i.saturating_add(1))) {
                    let wv = self.eval(w, cx, env, d)?;
                    if binary(self.m.lang, "=", &v, &wv, |_| None)? == V::Bool(true) {
                        return self.eval(r, cx, env, d);
                    }
                    i = i.saturating_add(2);
                }
                match arg(args, i) {
                    Some(e) => self.eval(e, cx, env, d),
                    None => Ok(V::Blank),
                }
            }
            "DIVIDE" => {
                let n = self.eval(need0()?, cx, env, d)?;
                let m = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?,
                    None => return unsupported("DIVIDE without a denominator"),
                };
                match (n.num(), m.num()) {
                    (_, Some(0.0)) => match arg(args, 2) {
                        Some(e) => self.eval(e, cx, env, d),
                        None => Ok(V::Blank),
                    },
                    (_, None) => match arg(args, 2) {
                        Some(e) => self.eval(e, cx, env, d),
                        None => Ok(V::Blank),
                    },
                    (None, _) => Ok(V::Blank),
                    (Some(a), Some(b)) => Ok(V::Num(a / b)),
                }
            }
            "BLANK" => Ok(V::Blank),
            "TRUE" => Ok(V::Bool(true)),
            "FALSE" => Ok(V::Bool(false)),
            "ISBLANK" => Ok(V::Bool(self.eval(need0()?, cx, env, d)? == V::Blank)),
            "NOT" => Ok(V::Bool(!self.eval(need0()?, cx, env, d)?.truthy()?)),
            "AND" | "OR" => {
                let a = self.eval(need0()?, cx, env, d)?.truthy()?;
                let b = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?.truthy()?,
                    None => return unsupported(format!("{up} with one argument")),
                };
                Ok(V::Bool(if up == "AND" { a && b } else { a || b }))
            }
            // the error's text; the engine fails the visual's query (Desktop 2.160.1233.0)
            "ERROR" => {
                let v = self.eval(need0()?, cx, env, d)?;
                Err(Fail::Error(format!("ERROR(\"{}\")", v.text())))
            }
            "COALESCE" => {
                for e in args.iter().flatten() {
                    let v = self.eval(e, cx, env, d)?;
                    if v != V::Blank {
                        return Ok(v);
                    }
                }
                Ok(V::Blank)
            }
            "MIN" | "MAX" => {
                let a = self.eval(need0()?, cx, env, d)?;
                let b = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?,
                    None => return unsupported(format!("{up} with one argument")),
                };
                let vals = [a, b];
                Ok(aggregate(self.m.lang, &self.m.texts, up, &vals, || None))
            }
            "ABS" | "SQRT" | "INT" | "SIGN" | "EXP" | "LN" => {
                let v = self.eval(need0()?, cx, env, d)?;
                let Some(x) = v.num() else { return Ok(V::Blank) };
                if matches!(up, "ABS" | "INT" | "SIGN") && whole::is_past(x) {
                    return large(|| general::abs_int_sign(up, &v.wide()));
                }
                Ok(V::Num(match up {
                    "ABS" => x.abs(),
                    "SQRT" => x.sqrt(),
                    "INT" => x.floor(),
                    "SIGN" => x.signum(),
                    "EXP" => x.exp(),
                    _ => x.ln(),
                }))
            }
            "ROUND" | "POWER" | "MOD" => {
                let a = self.eval(need0()?, cx, env, d)?;
                let b = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?,
                    None => V::Num(0.0),
                };
                let (Some(x), Some(y)) = (a.num(), b.num().or(Some(0.0))) else {
                    return Ok(V::Blank);
                };
                if up == "ROUND" && matches!(a, V::Whole(_)) {
                    return large(|| general::round(&a.wide(), &b.wide()));
                }
                if up == "MOD"
                    && (matches!(a, V::Whole(_)) || matches!(b, V::Whole(_)))
                    && let Some(v) = large_mod(&a, &b, |left| {
                        arg(args, usize::from(!left)).and_then(|e| self.is_whole(e))
                    })
                {
                    return Ok(v);
                }
                Ok(V::Num(match up {
                    "ROUND" => {
                        let p = 10f64.powi(y.clamp(-15.0, 15.0) as i32);
                        (x * p).round() / p
                    }
                    "POWER" => x.powf(y),
                    _ => {
                        if y == 0.0 {
                            return Err(Fail::Error("MOD by zero".into()));
                        }
                        x - y * (x / y).floor()
                    }
                }))
            }
            "LOOKUP" | "LOOKUPWITHTOTALS" => self.lookup(up, args, cx, env, d),
            "RANK" | "ROWNUMBER" => {
                let (lv, row) = Self::cell_of(cx)?;
                let (dense, from) = match (up, a0.and_then(name_of).as_deref()) {
                    ("RANK", Some("DENSE")) => (true, 1),
                    ("RANK", Some("SKIP")) => (false, 1),
                    _ => (false, 0),
                };
                let w = self.walk_args(args, from)?;
                // a total of the walked axes is alone in its partition: rank and row number 1
                // (Desktop 2.160; Learn's pages say blank)
                if w.axes.iter().all(|a| self.m.kept_on(lv, *a) == 0) {
                    return Ok(V::Num(1.0));
                }
                let wk = self.walk(lv, row, &w, env, d)?;
                if up == "ROWNUMBER" {
                    return Ok(V::Num(wk.pos as f64 + 1.0));
                }
                // the first cell tied with this one; DENSE counts the distinct keys before it
                let first = wk.part.tie_first.get(wk.pos).copied().unwrap_or(wk.pos);
                let rank = if dense {
                    1 + wk.part.breaks.get(first).copied().unwrap_or(0)
                } else {
                    first + 1
                };
                Ok(V::Num(rank as f64))
            }
            "OFFSET" | "INDEX" | "WINDOW" => unsupported(format!(
                "{up} returns cells: use it as the table of CALCULATE or of an X function"
            )),
            _ => unsupported(format!(
                "{up} in a visual calculation is not evaluated by BIcraft"
            )),
        }
    }
}

/// The cells at positions `lo..hi` of walk `wk` (of level `lv`), in level order.
fn span_cx(lv: Lv, wk: &Walked, lo: usize, hi: usize) -> Cx {
    let mut picked: Vec<usize> = wk.cells().get(lo..hi).map(<[usize]>::to_vec).unwrap_or_default();
    picked.sort_unstable();
    Cx::Set(lv, picked)
}

/// Whether a cell's value matches a `LOOKUP` filter value: blank only matches blank, text is
/// compared case-insensitively (a number matches its text, as `2025` and `"2025"`).
fn lookup_eq(cell: &V, want: &V) -> bool {
    match (cell, want) {
        (V::Blank, V::Blank) => true,
        (V::Blank, _) | (_, V::Blank) => false,
        _ => binary(TextOrder::default(), "=", cell, want, |_| None).is_ok_and(|v| v == V::Bool(true)),
    }
}

/// `f` of `vals`; `is` tells whether they are whole numbers, by their expression.
fn aggregate(
    lang: TextOrder,
    texts: &TextStorage,
    f: &str,
    vals: &[V],
    is: impl FnOnce() -> Option<bool>,
) -> V {
    let sum = || {
        let mut sum = Sum::default();
        vals.iter().for_each(|v| sum.add(v));
        sum
    };
    match f {
        "SUM" => sum().total(is),
        "AVERAGE" => sum().average(is),
        "MIN" | "MAX" => {
            let it = vals.iter().filter(|v| **v != V::Blank);
            let best = if f == "MIN" {
                it.min_by(|a, b| cmp_v(lang, a, b, Blanks::Default))
            } else {
                it.max_by(|a, b| cmp_v(lang, a, b, Blanks::Default))
            };
            best.cloned().unwrap_or(V::Blank)
        }
        "COUNT" => count(vals.iter().filter(|v| v.num().is_some()).count()),
        "COUNTA" => count(vals.iter().filter(|v| **v != V::Blank).count()),
        "COUNTBLANK" => count(vals.iter().filter(|v| **v == V::Blank).count()),
        _ => {
            // DISTINCTCOUNT
            count(vals.iter().map(|v| v.key(texts)).collect::<HashSet<_>>().len())
        }
    }
}

fn count(n: usize) -> V {
    if n == 0 { V::Blank } else { V::Num(n as f64) }
}

/// `a op b`; `is(left)` tells whether a side is a whole number, by its expression.
fn binary(lang: TextOrder, op: &str, a: &V, b: &V, is: impl FnMut(bool) -> Option<bool>) -> Result<V, Fail> {
    let num = |v: &V| -> Result<f64, Fail> {
        match v {
            V::Blank => Ok(0.0),
            other => other
                .num()
                .ok_or_else(|| Fail::Error(format!("cannot convert \"{}\" to a number", other.text()))),
        }
    };
    // a double's result, or the evaluator's when a double may not hold it
    let held = |r: f64| {
        if whole::is_past(r) || matches!(a, V::Whole(_)) || matches!(b, V::Whole(_)) {
            large(|| general::arith(op, &a.wide(), &b.wide(), is))
        } else {
            Ok(V::Num(r))
        }
    };
    match op {
        "+" | "-" => {
            if *a == V::Blank && *b == V::Blank {
                return Ok(V::Blank);
            }
            let (x, y) = (num(a)?, num(b)?);
            held(if op == "+" { x + y } else { x - y })
        }
        "*" => {
            if *a == V::Blank || *b == V::Blank {
                return Ok(V::Blank);
            }
            held(num(a)? * num(b)?)
        }
        "/" => {
            if *a == V::Blank {
                return Ok(V::Blank);
            }
            let (x, y) = (num(a)?, num(b)?);
            // DAX gives infinity on a zero divisor: no finite value to show
            Ok(if y == 0.0 { V::Blank } else { V::Num(x / y) })
        }
        "^" => {
            if *a == V::Blank {
                return Ok(V::Blank);
            }
            Ok(V::Num(num(a)?.powf(num(b)?)))
        }
        "&" => Ok(V::Text(format!("{}{}", a.text(), b.text()))),
        "=" | "==" | "<>" | "<" | ">" | "<=" | ">=" => {
            let o = match (a, b) {
                (V::Text(_), _) | (_, V::Text(_)) => {
                    // `=` is the same in every language
                    let lang = match op {
                        "=" | "==" | "<>" => TextOrder::default(),
                        _ => lang,
                    };
                    lang.compare_without_case(&a.text(), &b.text())
                }
                // (beside a decimal number, a whole one is compared as a double)
                (V::Whole(x), V::Whole(y)) => x.cmp(y),
                _ => {
                    if op == "==" && (*a == V::Blank) != (*b == V::Blank) {
                        return Ok(V::Bool(false));
                    }
                    num(a)?.partial_cmp(&num(b)?).unwrap_or(Ordering::Equal)
                }
            };
            Ok(V::Bool(match op {
                "=" | "==" => o == Ordering::Equal,
                "<>" => o != Ordering::Equal,
                "<" => o == Ordering::Less,
                ">" => o == Ordering::Greater,
                "<=" => o != Ordering::Greater,
                _ => o != Ordering::Less,
            }))
        }
        _ => unsupported(format!("operator {op}")),
    }
}

/// Whether an expression navigates the hierarchy (needs levels the data may not hold).
fn navigates(e: &Expr) -> bool {
    match e {
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            matches!(
                up.as_str(),
                "COLLAPSE" | "COLLAPSEALL" | "EXPAND" | "EXPANDALL" | "LOOKUP" | "LOOKUPWITHTOTALS"
            ) || args.iter().flatten().any(navigates)
        }
        Expr::Unary { operand, .. } => navigates(operand),
        Expr::Binary { lhs, rhs, .. } => navigates(lhs) || navigates(rhs),
        Expr::Chain { operands, .. } => operands.iter().any(navigates),
        Expr::Var { bindings, body, .. } => bindings.iter().any(|b| navigates(&b.value)) || navigates(body),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// applying the calculations to a visual's data
// ---------------------------------------------------------------------------------------------

/// Roles whose grouping fields are the column axis (a matrix's columns, a chart's legend).
const COLUMN_ROLES: [&str; 3] = ["Columns", "Legend", "Series"];
/// The small-multiples role.
const PAGE_ROLES: [&str; 1] = ["SmallMultiple"];

/// What [`evaluate`] returns per calculation: its values per level and cell, or why it has
/// none.
type Results = Vec<Result<HashMap<Lv, Vec<V>>, String>>;

/// The calculations `calcs` evaluated over matrix `m` (whose rows already hold a slot per
/// field), in reference order; each calculation's values are written into `m` for the next.
/// Beside them, per calculation, whether it failed on an error in a cell (the engine then fails
/// the visual's query, so Desktop shows the whole visual in error), not on something BIcraft
/// does not evaluate.
fn evaluate(m: &mut Matrix, calcs: &[Calc]) -> (Results, Vec<bool>) {
    let all_names: Vec<&str> = m.names.iter().flatten().map(String::as_str).collect();
    let mut out: Results = calcs.iter().map(|_| Err(String::new())).collect();
    let mut cell_errors = vec![false; calcs.len()];
    let mut parsed: Vec<Option<Expr>> = Vec::new();
    let mut refs: Vec<(String, Vec<String>)> = Vec::new();
    for (k, c) in calcs.iter().enumerate() {
        let ch = visual_calc::check(&c.expression, &all_names, &c.name);
        if !ch.valid {
            let why = ch
                .diagnostics
                .iter()
                .find(|d| d.severity == bicraft_dax::Severity::Error)
                .map_or_else(
                    || "the expression does not parse".to_string(),
                    |d| d.message.clone(),
                );
            if let Some(slot) = out.get_mut(k) {
                *slot = Err(why);
            }
            parsed.push(None);
        } else {
            parsed.push(ch.expr);
        }
        // references by canonical names
        let canon: Vec<String> = ch
            .refs
            .iter()
            .filter_map(|r| m.field(r))
            .filter_map(|f| m.names.get(f).and_then(|n| n.first()).cloned())
            .collect();
        refs.push((c.name.clone(), canon));
    }
    let order = match visual_calc::order(&refs) {
        Ok(o) => o,
        Err(why) => {
            return (calcs.iter().map(|_| Err(why.clone())).collect(), cell_errors);
        }
    };
    let mut levels: Vec<Lv> = m.levels.keys().copied().collect();
    levels.sort_unstable();
    for k in order {
        let (Some(c), Some(Some(expr))) = (calcs.get(k), parsed.get(k)) else {
            continue;
        };
        // a calculation over a failed one fails too
        let failed_dep = refs.get(k).is_some_and(|(_, rs)| {
            rs.iter().any(|r| {
                calcs
                    .iter()
                    .position(|x| x.name.eq_ignore_ascii_case(r))
                    .is_some_and(|j| out.get(j).is_some_and(Result::is_err))
            })
        });
        if failed_dep {
            if let Some(slot) = out.get_mut(k) {
                *slot = Err("it refers to a visual calculation that has no value".into());
            }
            continue;
        }
        let mut values: HashMap<Lv, Vec<V>> = HashMap::new();
        let mut why: Option<String> = None;
        let whole;
        {
            let mut ev = Eval::new(m, expr);
            whole = ev.is_whole(expr);
            'levels: for lv in &levels {
                let n = ev.m.levels.get(lv).map_or(0, |l| l.rows.len());
                let mut col = Vec::with_capacity(n);
                for r in 0..n {
                    // an error in any cell fails the whole calculation, as the engine fails the
                    // visual's query (Desktop 2.160.1233.0)
                    match ev.eval(expr, &Cx::Cell(*lv, r), &[], 0) {
                        Ok(v) => col.push(v),
                        Err(Fail::Error(e)) => {
                            why = Some(format!("an error in a cell of the visual matrix: {e}"));
                            if let Some(flag) = cell_errors.get_mut(k) {
                                *flag = true;
                            }
                            break 'levels;
                        }
                        Err(Fail::Unsupported(w)) => {
                            why = Some(w);
                            break 'levels;
                        }
                    }
                }
                values.insert(*lv, col);
            }
        }
        if let Some(w) = why {
            if let Some(slot) = out.get_mut(k) {
                *slot = Err(w);
            }
            continue;
        }
        if let Some(slot) = m.whole.get_mut(c.at) {
            *slot = whole;
        }
        for (lv, col) in &values {
            if let Some(level) = m.levels.get_mut(lv) {
                for (row, v) in level.rows.iter_mut().zip(col) {
                    if let Some(slot) = row.get_mut(c.at) {
                        *slot = v.clone();
                    }
                }
            }
        }
        if let Some(slot) = out.get_mut(k) {
            *slot = Ok(values);
        }
    }
    (out, cell_errors)
}

/// Roles of a cartesian chart's legend and values (`clusteredColumnChart`, `lineChart`…).
const LEGEND_ROLE: &str = "Series";
const VALUE_ROLE: &str = "Y";

/// The whole-visual error of a visual with calculations (`data.error`), as Power BI Desktop
/// 2.160.1233.0 shows it (docs/formats/visual-calculations.md "What Desktop shows"): the first
/// calculation with an error in a cell, else a chart with a legend and two values or more shown
/// (fields or calculations; hidden ones left out).
fn visual_error(sp: &Split, results: &Results, cell_errors: &[bool]) -> Option<Value> {
    if let Some(k) = cell_errors.iter().position(|e| *e) {
        let name = sp.calcs.get(k).map(|c| c.name.clone()).unwrap_or_default();
        let why = match results.get(k) {
            Some(Err(w)) => w.clone(),
            _ => String::new(),
        };
        return Some(json!({"kind": "visual_calculation", "name": name,
            "reason": format!("the visual calculation {name} fails: {why}")}));
    }
    let shown = |i: usize, role: &str| {
        sp.roles.get(i).is_some_and(|r| r.eq_ignore_ascii_case(role))
            && !sp.hidden.get(i).copied().unwrap_or(false)
    };
    let fields = sp.roles.len();
    let legend = (0..fields).any(|i| shown(i, LEGEND_ROLE));
    let values = (0..fields).filter(|i| shown(*i, VALUE_ROLE)).count();
    (legend && values > 1).then(|| {
        json!({"kind": "legend_values",
            "reason": format!("the chart has a legend and {values} values: with a legend a chart takes one value")})
    })
}

/// A base row (the visual without its calculations) as a row of every field.
fn full_row(sp: &Split, base: &[Value]) -> Vec<V> {
    sp.map
        .iter()
        .map(|b| b.and_then(|i| base.get(i)).map_or(V::Blank, V::of))
        .collect()
}

/// Inserts the calculations' cells into `row` (a base row of the data), from the values of
/// level `lv` of `m`.
fn insert_cells(row: &mut Value, sp: &Split, m: &Matrix, lv: Lv, results: &Results) {
    let Some(cells) = row.as_array_mut() else { return };
    let full = full_row(sp, cells);
    let key = m.key(lv, &full);
    let at = m.levels.get(&lv).and_then(|l| l.index.get(&key)).copied();
    let mut order: Vec<usize> = (0..sp.calcs.len()).collect();
    order.sort_by_key(|k| sp.calcs.get(*k).map_or(usize::MAX, |c| c.at));
    for k in order {
        let Some(c) = sp.calcs.get(k) else { continue };
        let v = match (results.get(k), at) {
            (Some(Ok(values)), Some(r)) => values
                .get(&lv)
                .and_then(|col| col.get(r))
                .map_or(Value::Null, V::json),
            _ => Value::Null,
        };
        let pos = c.at.min(cells.len());
        cells.insert(pos, v);
    }
}

/// Adds the visual calculations of `sp` to `d` (the data of `sp.base`, evaluated as `v`, whose
/// grouping fields are `is_group`) and flags the hidden fields' columns.
pub(super) fn apply(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    sp: &Split,
    is_group: &[bool],
    filters: &[Item],
    d: &mut Value,
) {
    // the visual's rows past its row limit: in the visual matrix, not shown
    let rest = d.as_object_mut().and_then(|o| o.remove(REST_ROWS));
    // and each subtotal level's
    let level_rest: Vec<Option<Value>> = d
        .get_mut("subtotals")
        .and_then(Value::as_array_mut)
        .map(|ls| {
            ls.iter_mut()
                .map(|l| l.as_object_mut().and_then(|o| o.remove(REST_ROWS)))
                .collect()
        })
        .unwrap_or_default();
    let base_width = sp.base.fields.len();
    let aligned = v.fields.len() == base_width && is_group.len() >= base_width;
    // the axes, by role
    let mut m = Matrix {
        lang: ctx.text_order(),
        texts: crate::datasrc::relationship_keys(ctx.model),
        names: sp.names.clone(),
        ..Matrix::default()
    };
    for (full, b) in sp.map.iter().enumerate() {
        let Some(bi) = *b else { continue };
        if !is_group.get(bi).copied().unwrap_or(false) {
            continue;
        }
        let role = sp.roles.get(full).map_or("", String::as_str);
        // a cartesian chart binds its small multiples to `Rows`
        let charted = crate::visual_extras::small_multiples_types(v.visual_type.as_deref())
            && role.eq_ignore_ascii_case(crate::visual_extras::SMALL_MULTIPLES_ROLE);
        if charted || PAGE_ROLES.iter().any(|r| r.eq_ignore_ascii_case(role)) {
            m.pages.push(full);
        } else if COLUMN_ROLES.iter().any(|r| r.eq_ignore_ascii_case(role)) {
            m.cols.push(full);
        } else {
            m.rows.push(full);
        }
    }
    // the axes follow the model's sort-by columns (a month name by its month number)
    if !sp.calcs.is_empty() {
        let fields: Vec<FieldRef> = sp.base.fields.iter().map(|b| b.field.clone()).collect();
        let whole = general::whole_fields(ctx, &fields);
        m.whole = sp
            .map
            .iter()
            .map(|b| b.and_then(|i| whole.get(i)).copied().flatten())
            .collect();
        let axis: Vec<usize> = m.rows.iter().chain(&m.cols).chain(&m.pages).copied().collect();
        for full in axis {
            let Some(bi) = sp.map.get(full).copied().flatten() else {
                continue;
            };
            let Some(FieldRef::Column { table, column }) = sp.base.fields.get(bi).map(|b| &b.field) else {
                continue;
            };
            if let Some(pairs) = super::sort_by_cells(ctx, table, column) {
                let map: HashMap<Option<Key>, V> = pairs
                    .iter()
                    .map(|(value, by)| (V::of(value).key(&m.texts), V::of(by)))
                    .collect();
                m.sort_keys.insert(full, map);
            }
        }
    }
    // a table's columns are one level of its rows (Desktop sends them as one group)
    m.one_row_level = v.visual_type.as_deref() == Some("tableEx");
    // the visual's own sort by its grouping fields orders the walks without ORDERBY
    let on_axis: Vec<usize> = m.rows.iter().chain(&m.cols).chain(&m.pages).copied().collect();
    m.visual_sort = super::sort_spec(v, &super::projections(v))
        .into_iter()
        .filter(|(f, _)| on_axis.contains(f))
        .collect();
    let (n, c, p) = (m.depth(Ax::Rows), m.depth(Ax::Cols), m.depth(Ax::Pages));
    let rows_of = |x: Option<&Value>| -> Vec<Vec<V>> {
        x.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .map(|r| full_row(sp, r))
            .collect()
    };
    // the levels the data holds; the leaves are every row of the visual, the rows shown and
    // those past its row limit (Learn lists data limits among the features visual calculations
    // do not support, so calculations walk the whole axis)
    let mut leaves = rows_of(d.get("rows"));
    leaves.extend(rows_of(rest.as_ref()));
    let held = leaves.len();
    m.add((n, c, p), leaves);
    if let Some(t) = d.get("totals").and_then(Value::as_array) {
        m.add((0, 0, p), vec![full_row(sp, t)]);
    }
    let subtotal_levels: Vec<(Lv, Vec<Vec<V>>)> = d
        .get("subtotals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, l)| {
            let r = usize::try_from(l.get("rows")?.as_u64()?).ok()?;
            let k = usize::try_from(l.get("columns")?.as_u64()?).ok()?;
            let mut rows = rows_of(l.get("data"));
            rows.extend(rows_of(level_rest.get(i).and_then(Option::as_ref)));
            Some(((r.min(n), k.min(c), p), rows))
        })
        .collect();
    for (lv, rows) in subtotal_levels {
        m.add(lv, rows);
    }
    // the levels a calculation navigates to
    let mut notes: Vec<String> = Vec::new();
    let all_rows = d.get("total_rows").and_then(Value::as_u64);
    let held_all = all_rows.is_some_and(|t| usize::try_from(t).is_ok_and(|t| t <= held));
    if !sp.calcs.is_empty() && d.get("truncated").and_then(Value::as_bool) == Some(true) && !held_all {
        notes.push(format!(
            "the visual matrix holds the visual's first {held} rows: calculations do not see the others"
        ));
    }
    let nav = sp.calcs.iter().any(|x| {
        let (e, _) = visual_calc::parse(&x.expression);
        e.as_ref().is_some_and(navigates)
    });
    if nav && aligned {
        // with the levels across the small multiples (COLLAPSE along ROWPAGES, LOOKUPWITHTOTALS)
        let all: Vec<Lv> = (0..=n)
            .flat_map(|i| (0..=c).flat_map(move |j| (0..=p).map(move |k| (i, j, k))))
            .collect();
        if all.len() > MAX_LEVELS {
            notes.push(format!(
                "more than {MAX_LEVELS} levels: the visual matrix is not navigated"
            ));
        } else {
            let base_of = |full: usize| sp.map.get(full).copied().flatten();
            for lv in all {
                if m.levels.contains_key(&lv) {
                    continue;
                }
                let kept: Vec<usize> = m.kept(lv).into_iter().filter_map(base_of).collect();
                match show::totals_at(ctx, v, is_group, filters, &kept) {
                    Ok(rows) => {
                        let rows: Vec<Vec<V>> = rows
                            .iter()
                            .map(|r| full_row(sp, &r.iter().map(out_json).collect::<Vec<_>>()))
                            .collect();
                        m.add(lv, rows);
                    }
                    Err(r) => {
                        notes.push(format!(
                            "level {lv:?} of the visual matrix could not be evaluated: {r}"
                        ));
                        break;
                    }
                }
            }
        }
    }
    if aligned && !sp.calcs.is_empty() && !densify(&mut m) {
        notes.push(format!(
            "more than {MAX_DENSE} cells: the visual matrix is not densified (calculations skip the \
             member combinations without data)"
        ));
    }
    let (results, cell_errors) = if aligned {
        evaluate(&mut m, &sp.calcs)
    } else {
        (
            sp.calcs
                .iter()
                .map(|_| Err("the visual's fields could not be matched to its query".to_string()))
                .collect(),
            Vec::new(),
        )
    };
    let error = visual_error(sp, &results, &cell_errors);

    // the data: columns, rows, total row, subtotals; then the indices that follow columns
    let Some(o) = d.as_object_mut() else { return };
    let ok = o.get("status").and_then(Value::as_str) == Some("ok");
    if !ok {
        return;
    }
    if let Some(rows) = o.get_mut("rows").and_then(Value::as_array_mut) {
        for r in rows {
            insert_cells(r, sp, &m, (n, c, p), &results);
        }
    }
    if let Some(t) = o.get_mut("totals") {
        insert_cells(t, sp, &m, (0, 0, p), &results);
    }
    if let Some(levels) = o.get_mut("subtotals").and_then(Value::as_array_mut) {
        for l in levels {
            let r = l.get("rows").and_then(Value::as_u64).unwrap_or(0) as usize;
            let k = l.get("columns").and_then(Value::as_u64).unwrap_or(0) as usize;
            if let Some(data) = l.get_mut("data").and_then(Value::as_array_mut) {
                for row in data {
                    insert_cells(row, sp, &m, (r.min(n), k.min(c), p), &results);
                }
            }
        }
    }
    let new_index = |base: usize| -> usize { sp.map.iter().position(|b| *b == Some(base)).unwrap_or(base) };
    for key in ["anomalies", "forecast"] {
        if let Some(e) = o.get_mut(key)
            && let Some(x) = e.get("column").and_then(Value::as_u64)
        {
            e["column"] = json!(new_index(x as usize));
        }
    }
    for key in ["cell_styles", "error_bars", super::analytics::LINES] {
        let field = if key == "cell_styles" { "c" } else { "column" };
        if let Some(list) = o.get_mut(key).and_then(Value::as_array_mut) {
            for s in list {
                if let Some(x) = s.get(field).and_then(Value::as_u64) {
                    s[field] = json!(new_index(x as usize));
                }
            }
        }
    }
    let mut info: Vec<Value> = Vec::new();
    if let Some(cols) = o.get_mut("columns").and_then(Value::as_array_mut) {
        let mut order: Vec<usize> = (0..sp.calcs.len()).collect();
        order.sort_by_key(|k| sp.calcs.get(*k).map_or(usize::MAX, |x| x.at));
        for k in order {
            let Some(calc) = sp.calcs.get(k) else { continue };
            let numeric = match results.get(k) {
                Some(Ok(values)) => values
                    .values()
                    .flatten()
                    .all(|x| matches!(x, V::Num(_) | V::Whole(_) | V::Blank)),
                _ => true,
            };
            let boolean = match results.get(k) {
                Some(Ok(values)) => {
                    values.values().flatten().any(|x| matches!(x, V::Bool(_)))
                        && values
                            .values()
                            .flatten()
                            .all(|x| matches!(x, V::Bool(_) | V::Blank))
                }
                _ => false,
            };
            let mut col = Map::new();
            col.insert("name".into(), json!(calc.name));
            col.insert(
                "role".into(),
                json!(sp.roles.get(calc.at).cloned().unwrap_or_default()),
            );
            col.insert("kind".into(), json!("visual_calculation"));
            col.insert(
                "data_type".into(),
                json!(if boolean {
                    "boolean"
                } else if numeric {
                    "double"
                } else {
                    "string"
                }),
            );
            col.insert("expression".into(), json!(calc.expression));
            let mut entry = json!({"name": calc.name});
            if let Some(Err(why)) = results.get(k) {
                col.insert("reason".into(), json!(why));
                entry["reason"] = json!(why);
            }
            info.push(entry);
            let pos = calc.at.min(cols.len());
            cols.insert(pos, Value::Object(col));
        }
        for (i, h) in sp.hidden.iter().enumerate() {
            if *h && let Some(col) = cols.get_mut(i).and_then(Value::as_object_mut) {
                col.insert("hidden".into(), json!(true));
            }
        }
    }
    if !info.is_empty() {
        o.insert("visual_calculations".into(), Value::Array(info));
    }
    if !notes.is_empty() {
        o.insert("visual_calculations_notes".into(), json!(notes));
    }
    if let Some(e) = error {
        o.insert("error".into(), e);
    }
}

#[path = "preview_viscalc_shape.rs"]
pub(super) mod shape;

#[cfg(test)]
#[path = "preview_viscalc_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "preview_viscalc_whole_tests.rs"]
mod whole_tests;
