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
//! renderer leaves them out). The matrix holds every row of the visual, those its data does not
//! write too ([`Every`]), eight bytes a cell (`preview_viscalc_cells.rs`).

use bicraft_model::NameCase;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_dax::visual_calc;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;
use bicraft_report::query::{self, projection_meta, visual_calc as calc_of};
use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use super::columns::ColumnRows;
use super::currency::{self, Kind};
use super::every::Every;
use super::general::calculated::{self, Cells, Evaluator, Types};
use super::general::{self, V};
use super::said::Lacks;
use super::store::Key;
use super::{CellValue as Stored, Ctx, Item, Out, matrix, number_order, show, whole};
use crate::row_slots::Slots;
use crate::visual_rows::whole_rows;

#[path = "preview_viscalc_cells.rs"]
mod cells;
#[path = "preview_viscalc_found.rs"]
mod found;

use cells::{Cell, Holds, Level, Members, Words};

/// Most levels of the visual matrix evaluated for navigation (`COLLAPSE`, `EXPAND`…).
const MAX_LEVELS: usize = 36;
/// Nesting limit of an evaluated expression.
const MAX_DEPTH: usize = 96;
/// Most rows a query's `DENSIFY` makes ([`shape`]); a level of a visual's matrix is densified up to
/// the rows of a whole result ([`whole_rows`]).
const MAX_DENSE: usize = 1_000_000;
/// Most visits one calculation makes per cell of the matrix, one of [`MAX_DENSE`] cells at least.
/// Each walk's partitions are ordered once per level, running sums and the least and greatest of runs of cells kept along them, and a
/// level's rows found by the fields `LOOKUP` names, so these functions take a few visits per cell; what is still per cell and
/// window (nested walks under variables) stops here.
const MAX_PASSES: usize = 64;
/// Widest window summed cell by cell; a wider one (`MOVINGAVERAGE`, an X function or `CALCULATE`
/// over `WINDOW` or `RANGE`) is the difference of two running sums along its partition.
const DIRECT_WINDOW: usize = 1024;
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
    /// The visual with a measure standing for each calculation ([`stand_in`]): what reads its sort
    /// and its conditional formats takes them as any other value.
    pub(super) full: Visual,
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
    /// The calculations and their numbers, by their place among the fields.
    fn in_order(&self) -> Vec<(usize, &Calc)> {
        let mut order: Vec<(usize, &Calc)> = self.calcs.iter().enumerate().collect();
        order.sort_by_key(|(_, c)| c.at);
        order
    }

    /// The role of each calculation.
    pub(super) fn calculated_roles(&self) -> Vec<&str> {
        let role = |c: &Calc| self.roles.get(c.at).map(String::as_str);
        self.calcs.iter().filter_map(role).collect()
    }

    /// Whether the visual has visual calculations (not only hidden fields).
    pub(super) fn has_calculations(&self) -> bool {
        !self.calcs.is_empty()
    }
}

/// The table of the measures that stand for calculations: no model has one of that name.
const STAND_IN: &str = "\u{1}";

/// The measure that stands for the `k`-th calculation.
fn stand_in(k: usize) -> FieldRef {
    FieldRef::Measure {
        table: STAND_IN.into(),
        measure: format!("{STAND_IN}{k}"),
    }
}

/// Whether `f` stands for a calculation.
pub(super) fn is_stand_in(f: &FieldRef) -> bool {
    matches!(f, FieldRef::Measure { table, .. } if table == STAND_IN)
}

/// `j` with the measure that stands for it in the place of each calculation of `calcs`.
fn with_stand_ins(j: &mut Value, calcs: &[Calc], depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let named = |o: &Map<String, Value>| {
        let name = o.get("NativeVisualCalculation")?.get("Name")?.as_str()?;
        let k = calcs.iter().position(|c| c.name == name)?;
        crate::visual_props::field_to_json(&stand_in(k), None)
    };
    match j {
        Value::Object(o) => match named(o) {
            Some(measure) => *j = measure,
            None => o
                .values_mut()
                .for_each(|x| with_stand_ins(x, calcs, depth.saturating_add(1))),
        },
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| with_stand_ins(x, calcs, depth.saturating_add(1))),
        _ => {}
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
    let mut full = v.clone();
    if let Some(q) = q {
        full.visual_extra.insert("query".into(), q);
    }
    for (k, c) in calcs.iter().enumerate() {
        if let Some(b) = full.fields.get_mut(c.at) {
            b.field = stand_in(k);
        }
    }
    for x in full.visual_extra.values_mut() {
        with_stand_ins(x, &calcs, 0);
    }
    Some(Split {
        base,
        full,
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

/// The value written as `j` of a field whose type is `ty`: a date is written as a text, a Currency
/// value as a number.
fn read(j: &Value, ty: Option<DataType>) -> V {
    match j {
        Value::Null => V::Blank,
        Value::Bool(b) => V::Bool(*b),
        Value::Number(n) => match n.as_i64().filter(|n| !whole::is_small(*n)) {
            Some(n) => V::Whole(n),
            None => n.as_f64().map_or(V::Blank, |x| number_of(x, ty)),
        },
        Value::String(s) => match calculated::written_date(s).filter(|_| ty == Some(DataType::DateTime)) {
            Some(x) => V::Date(x),
            None => V::Text(s.clone()),
        },
        other => V::Text(other.to_string()),
    }
}

/// The number `x` of a field whose type is `ty`: evaluated, a Currency value is given as a number.
fn number_of(x: f64, ty: Option<DataType>) -> V {
    match currency::from_f64(x).filter(|_| ty == Some(DataType::Decimal)) {
        Some(n) => V::Cur(n),
        // (a number is written without the sign of a zero)
        None => V::Num(x + 0.0),
    }
}

/// The value of a cell evaluated, of a field whose type is `ty`.
fn of_out(o: &Out, ty: Option<DataType>) -> V {
    match o {
        Out::Num(x) | Out::Cell(Stored::Real(x)) if !x.is_nan() => number_of(*x, ty),
        Out::Blank | Out::Wrong(_) | Out::Num(_) | Out::Cell(Stored::Real(_)) => V::Blank,
        Out::Cell(c) => V::of_cell(c),
        Out::Large(n) => V::Large(n.clone()),
    }
}

/// `v`, shown: an infinite number is one, as a measure's, and what is not a number is blank.
fn shown(v: V) -> Out {
    match v {
        V::Num(x) if x.is_nan() => Out::Blank,
        v => v.out(),
    }
}

/// The number `v` is, or that its text writes (a date too); `None` for a blank and for another text.
fn double(v: &V) -> Option<f64> {
    general::num(v).ok().flatten()
}

/// The place among numbers of a number or a date.
fn place_of(v: &V) -> Option<whole::Place> {
    match v {
        V::Num(x) | V::Date(x) => Some(whole::place_f64(*x)),
        V::Whole(n) => Some(whole::place(*n)),
        V::Cur(n) => Some(currency::place(*n)),
        V::Large(n) => Some(currency::wide_place(**n)),
        V::Blank | V::Text(_) | V::Bool(_) => None,
    }
}

/// The evaluator's failure in a calculation's cell.
impl From<super::Fail> for Fail {
    #[cold]
    fn from(e: super::Fail) -> Fail {
        match e {
            super::Fail::Unsupported(why) => Fail::Unsupported(why),
            super::Fail::Miss(super::Miss::Error(why) | super::Miss::Unavailable(why)) => Fail::Error(why),
            super::Fail::Dax(e) => Fail::Error(e.why),
        }
    }
}

/// The number literal `text`.
#[cold]
#[inline(never)]
fn large_literal(text: &str, x: f64) -> V {
    V::literal(text).unwrap_or(V::Num(x))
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
                Blanks::Default => place_of(other).is_none_or(|p| p.0 >= 0.0),
            };
            let o = if blank_first {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            if matches!(a, V::Blank) { o } else { o.reverse() }
        }
        (V::Text(x), V::Text(y)) => lang.compare(x, y),
        (V::Bool(x), V::Bool(y)) => x.cmp(y),
        (x, y) => match (place_of(x), place_of(y)) {
            (Some(p), Some(q)) => order_places(p, q),
            _ => rank(x).cmp(&rank(y)),
        },
    }
}

fn order_places(a: whole::Place, b: whole::Place) -> Ordering {
    number_order(a.0, b.0).then(a.1.cmp(&b.1))
}

fn rank(v: &V) -> u8 {
    match v {
        V::Blank => 0,
        V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_) => 1,
        V::Text(_) => 2,
        V::Bool(_) => 3,
    }
}

/// Numbers added one after another, and what they are.
#[derive(Default)]
struct Adding {
    sum: Sum,
    /// The numbers as doubles, their sum rounded once, as that of a measure is.
    real: bicraft_scan::RealSum,
}

impl Adding {
    /// Adds `v` unless it is blank.
    fn add(&mut self, v: &V) {
        if let Some(x) = self.sum.count(v) {
            self.real.add(x);
        }
    }

    fn made(self) -> Sum {
        Sum {
            x: self.real.value(),
            ..self.sum
        }
    }
}

/// A sum of numbers, as doubles and, while they may all be whole, exact.
#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    /// Their sum as a double, told by who adds them ([`Adding`], [`Running`]).
    x: f64,
    exact: i128,
    /// How many values it has (blanks are none), how many of them are surely decimal numbers, and
    /// how many surely whole ([`V::Whole`]).
    n: u32,
    decimal: u32,
    whole: u32,
    /// Its Currency values: their sum in 1/10 000 units, and how many they are.
    currency: i128,
    currencies: u32,
    /// Its numbers add up within what a double holds: `exact` is not kept.
    held: bool,
    /// Among its values, a text that is no number, and a truth value.
    texts: bool,
    truths: bool,
    /// Its numbers are not past these two, when that is known.
    ends: Option<(f64, f64)>,
}

impl Sum {
    /// The sum `x` of `n` values, which a double holds.
    fn held(x: f64, n: u32) -> Sum {
        Sum {
            x,
            n,
            held: true,
            ..Sum::default()
        }
    }

    /// Counts `v` among the values unless it is blank; the number it is, to be added.
    #[inline]
    fn count(&mut self, v: &V) -> Option<f64> {
        let (x, n) = match v {
            // (`whole::of_f64` without its call to round)
            V::Num(x) => {
                let n = *x as i64;
                (*x, (n as f64 == *x && !whole::is_past(*x)).then_some(n))
            }
            V::Blank => return None,
            v => match double(v) {
                Some(x) => {
                    self.truths |= matches!(v, V::Bool(_));
                    if let Some(n) = v.units() {
                        self.currency = self.currency.saturating_add(n);
                        self.currencies = self.currencies.saturating_add(1);
                    }
                    (x, v.as_whole())
                }
                None => {
                    self.texts = true;
                    self.n = self.n.saturating_add(1);
                    return None;
                }
            },
        };
        self.ends = Some(ends_with(self.ends, x));
        self.n = self.n.saturating_add(1);
        match n {
            Some(n) => self.exact = self.exact.saturating_add(i128::from(n)),
            None => self.decimal = self.decimal.saturating_add(1),
        }
        if matches!(v, V::Whole(_)) {
            self.whole = self.whole.saturating_add(1);
        }
        Some(x)
    }

    /// What it counts after `first`, a sum of its first numbers.
    fn after(&self, first: &Sum) -> Sum {
        Sum {
            exact: self.exact.saturating_sub(first.exact),
            n: self.n.saturating_sub(first.n),
            decimal: self.decimal.saturating_sub(first.decimal),
            whole: self.whole.saturating_sub(first.whole),
            currency: self.currency.saturating_sub(first.currency),
            currencies: self.currencies.saturating_sub(first.currencies),
            ..*self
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

    /// Whether every value is a Currency one: their sum is one too.
    fn is_currency(&self) -> bool {
        self.n > 0 && self.currencies == self.n
    }

    /// `SUM`: blank over no value.
    fn total(&self, is: impl FnOnce() -> Option<bool>) -> Result<V, Fail> {
        self.only_numbers()?;
        if self.n == 0 {
            return Ok(V::Blank);
        }
        if self.is_currency() {
            return of_units(Some(self.currency));
        }
        Ok(self.past(is).map_or(V::Num(self.x), V::whole_result))
    }

    /// `AVERAGE`: blank over no value.
    fn average(&self, is: impl FnOnce() -> Option<bool>) -> Result<V, Fail> {
        self.only_numbers()?;
        if self.n == 0 {
            return Ok(V::Blank);
        }
        if self.is_currency() {
            return of_units(currency::div_wide(self.currency, i128::from(self.n)));
        }
        let mean = self.past(is).map_or(self.x, |n| n as f64) / f64::from(self.n);
        // (a third of three times 0.1 is more than 0.1)
        Ok(V::Num(match self.ends {
            Some((least, _)) if mean.is_finite() && mean < least => least,
            Some((_, most)) if mean.is_finite() && mean > most => most,
            _ => mean,
        }))
    }

    /// Refuses to add texts up.
    fn only_numbers(&self) -> Result<(), Fail> {
        if self.texts {
            return Err(Fail::Error("cannot add up texts that are no numbers".into()));
        }
        Ok(())
    }
}

/// The least and the most of numbers whose own are `ends`, and of `x`.
#[inline]
fn ends_with(ends: Option<(f64, f64)>, x: f64) -> (f64, f64) {
    ends.map_or((x, x), |(least, most)| (least.min(x), most.max(x)))
}

/// The amount of `units`; `None`: past what 128 bits hold.
fn of_units(units: Option<i128>) -> Result<V, Fail> {
    V::amount_of(units).map_err(|_| Fail::Error("a Currency value out of its range".into()))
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

/// The [`V::stored_key`]s of a cell's members.
type MemberKey = Vec<Option<Key>>;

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
    /// Per field: the type of its values (`None`: not known).
    types: Vec<Option<DataType>>,
    levels: HashMap<Lv, Level>,
    /// The texts of the levels' cells.
    words: Words,
    /// Per grouping field whose model column has a sort-by column: the sort-by value of each of
    /// its members ([`Words::member`]); the axes are ordered by it.
    sort_keys: HashMap<usize, HashMap<u64, Cell>>,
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
    fn sorted(&self, lv: Lv, row: usize, f: usize) -> Cell {
        let c = self.held(lv, row, f);
        self.sort_keys
            .get(&f)
            .and_then(|m| m.get(&self.words.member(c)))
            .copied()
            .unwrap_or(c)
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

    /// The [`V::stored_key`] of each of `fields` in `row`.
    fn members(&self, fields: &[usize], row: &[V]) -> MemberKey {
        fields
            .iter()
            .map(|f| row.get(*f).and_then(|v| v.stored_key(&self.texts)))
            .collect()
    }

    /// Adds level `lv` of `rows`, unless it is there: the place of each row.
    fn add(&mut self, lv: Lv, rows: Vec<Vec<V>>) -> Option<Vec<u32>> {
        if self.levels.contains_key(&lv) {
            return None;
        }
        self.levels.insert(lv, Level::default());
        Some(rows.iter().map(|r| place(self.put(lv, r).0)).collect())
    }

    /// Adds `row` to level `lv` unless a row has its members there: the place of that one or of
    /// `row`, and whether it was added.
    fn put(&mut self, lv: Lv, row: &[V]) -> (usize, bool) {
        let kept = self.kept(lv);
        let row: Vec<Cell> = row.iter().map(|v| self.words.cell(v)).collect();
        self.words.classify(&self.texts);
        let level = self.levels.entry(lv).or_default();
        level.add(&self.words, &kept, &row)
    }

    /// Adds level `lv` of the rows kept as columns `rows`, unless it is there: column `c` of
    /// `columns` is the field of the matrix it gives, whose `width` fields the others leave blank.
    /// The place of each row, when two of them are one.
    fn add_every(
        &mut self,
        lv: Lv,
        rows: &ColumnRows,
        columns: &[(usize, usize)],
        width: usize,
    ) -> Option<Vec<u32>> {
        if self.levels.contains_key(&lv) {
            return None;
        }
        let mut level = Level::blank(rows.len(), width);
        for (c, field) in columns {
            let ty = self.types.get(*field).copied().flatten();
            rows.each(
                *c,
                |o| self.words.cell(&of_out(&o, ty)),
                |r, cell| level.set(r, *field, cell),
            );
        }
        self.words.classify(&self.texts);
        let places = level.settle(&self.words, &self.kept(lv), rows.len());
        // (a measure whose type cannot be told, by the dates it gives)
        for (_, field) in columns {
            if let Some(ty @ None) = self.types.get_mut(*field)
                && (0..level.len()).any(|r| self.words.holds(level.cell(r, *field)) == Holds::Date)
            {
                *ty = Some(DataType::DateTime);
            }
        }
        self.levels.insert(lv, level);
        places
    }

    fn held(&self, lv: Lv, row: usize, field: usize) -> Cell {
        self.levels.get(&lv).map_or(Cell::BLANK, |l| l.cell(row, field))
    }

    /// The type the data gives column `field`, by what its cells hold (blanks may be of any).
    fn data_type(&self, field: usize) -> &'static str {
        let mut met: Option<Holds> = None;
        for level in self.levels.values() {
            for r in 0..level.len() {
                let holds = self.words.holds(level.cell(r, field));
                match met {
                    _ if holds == Holds::Nothing => {}
                    None => met = Some(holds),
                    Some(m) if m != holds => return "string",
                    Some(_) => {}
                }
            }
        }
        match met {
            None | Some(Holds::Nothing | Holds::Number) => "double",
            Some(Holds::Truth) => "boolean",
            Some(Holds::Date) => "dateTime",
            Some(Holds::Text) => "string",
        }
    }

    fn cell(&self, lv: Lv, row: usize, field: usize) -> V {
        self.words.value(self.held(lv, row, field))
    }

    fn row(&self, lv: Lv, row: usize) -> &[Cell] {
        self.levels.get(&lv).map_or(&[], |l| l.row(row))
    }

    /// The row of level `lv` whose members are those of `row`, whose texts are the matrix's.
    fn locate(&self, lv: Lv, row: &[Cell]) -> Option<usize> {
        self.levels.get(&lv)?.find(&self.words, &self.kept(lv), row)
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

    /// Every name of a field, as [`Matrix::field`] finds them, with the type of its values.
    fn typed_names(&self) -> Vec<(String, Option<DataType>)> {
        let typed = self
            .names
            .iter()
            .zip(self.types.iter().chain(std::iter::repeat(&None)));
        typed
            .flat_map(|(names, ty)| names.iter().map(|n| (n.clone(), *ty)))
            .collect()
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
        self.locate(to, self.row(lv, row))
    }
}

/// Densifies the levels that cross both axes, as the engine's visual shape does (Desktop 2.160,
/// `DENSIFY`): every member of the row axis (with its small multiple) meets every member of the
/// column axis, the cells without data blank, so a walk along an axis passes them
/// (`FIRST([x], ROWS)` in a column whose first row has no data is blank). The cells added are
/// evaluated like the others and not shown. False when a level would exceed `most` cells (then
/// nothing is added).
fn densify(m: &mut Matrix, most: usize) -> bool {
    let mut lvs: Vec<Lv> = m
        .levels
        .keys()
        .copied()
        .filter(|lv| lv.0 > 0 && lv.1 > 0)
        .collect();
    lvs.sort_unstable();
    let mut added: Vec<(Lv, Vec<Cell>)> = Vec::new();
    for lv in lvs {
        let Some(level) = m.levels.get(&lv) else { continue };
        let row_fields: Vec<usize> = m
            .fields_at(Ax::Pages, lv.2)
            .iter()
            .chain(m.fields_at(Ax::Rows, lv.0))
            .copied()
            .collect();
        let col_fields: Vec<usize> = m.fields_at(Ax::Cols, lv.1).to_vec();
        // the first row of each member of each axis
        let members = |fields: &[usize]| -> Vec<usize> {
            let of = |r: u32| Members {
                words: &m.words,
                row: level.row(r as usize),
                fields,
            };
            let mut seen = Slots::default();
            (0..u32::try_from(level.len()).unwrap_or(u32::MAX))
                .filter(|r| seen.find_or_add(&of(*r), *r, of) == *r)
                .map(|r| r as usize)
                .collect()
        };
        let (row_members, col_members) = (members(&row_fields), members(&col_fields));
        if row_members.len().saturating_mul(col_members.len()) > most {
            return false;
        }
        let kept = m.kept(lv);
        let width = level.row(0).len();
        let mut rows = Vec::new();
        let mut r = vec![Cell::BLANK; width];
        for a in &row_members {
            for b in &col_members {
                for (f, from) in row_fields
                    .iter()
                    .map(|f| (f, a))
                    .chain(col_fields.iter().map(|f| (f, b)))
                {
                    if let Some(slot) = r.get_mut(*f) {
                        *slot = level.cell(*from, *f);
                    }
                }
                if level.find(&m.words, &kept, &r).is_none() {
                    rows.extend_from_slice(&r);
                }
            }
        }
        added.push((lv, rows));
    }
    for (lv, rows) in added {
        let kept = m.kept(lv);
        if let Some(level) = m.levels.get_mut(&lv) {
            for r in rows.chunks(level.row(0).len().max(1)) {
                level.add(&m.words, &kept, r);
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
    cells: Vec<u32>,
    tie_first: Vec<u32>,
    breaks: Vec<u32>,
}

/// A walk's partitions over one level: per cell its partition and its position there, per
/// partition its cells (in level order) and, once ordered, the [`Part`].
#[derive(Debug, Default)]
struct Parts {
    of: Vec<u32>,
    pos: Vec<u32>,
    members: Vec<Vec<u32>>,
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
    fn cells(&self) -> &[u32] {
        &self.part.cells
    }

    fn cell(&self, i: usize) -> Option<usize> {
        self.part.cells.get(i).map(|c| *c as usize)
    }
}

/// The values of an expression along a cached partition, as far as they were needed, with the least and the greatest of each run of
/// 2, 4, 8… of them: those of any window are of a few runs.
#[derive(Debug, Default)]
struct Bounds {
    read: usize,
    /// For each power of two, the least and the greatest of its whole runs.
    runs: Vec<Vec<(V, V)>>,
    /// The positions of the truth values.
    truths: Vec<usize>,
}

/// The least (or the greatest) of two, as [`aggregate`] compares them: of equal ones the first is the least, the last the greatest.
fn bound(lang: TextOrder, least: bool, a: &V, b: &V) -> V {
    let later = match (a, b) {
        (V::Blank, _) => true,
        (_, V::Blank) => false,
        _ => {
            let beside = cmp_v(lang, b, a, Blanks::Default);
            if least { beside.is_lt() } else { beside.is_ge() }
        }
    };
    if later { b.clone() } else { a.clone() }
}

impl Bounds {
    fn push(&mut self, lang: TextOrder, v: V) {
        if matches!(v, V::Bool(_)) {
            self.truths.push(self.read);
        }
        self.read = self.read.saturating_add(1);
        let mut of = (v.clone(), v);
        for k in 0.. {
            if self.runs.len() <= k {
                self.runs.push(Vec::new());
            }
            let Some(runs) = self.runs.get_mut(k) else { return };
            runs.push(of);
            let [.., a, b] = runs.as_slice() else { return };
            if runs.len() % 2 == 1 {
                return;
            }
            of = (bound(lang, true, &a.0, &b.0), bound(lang, false, &a.1, &b.1));
        }
    }

    /// The least (or the greatest) of the values of the positions from `lo` to `hi`, that one left out.
    fn of(&self, lang: TextOrder, least: bool, mut lo: usize, hi: usize) -> V {
        let mut out = V::Blank;
        while lo < hi {
            // the longest run that starts here and ends in the window
            let k = hi.saturating_sub(lo).ilog2().min(lo.trailing_zeros());
            let Some(v) = self.runs.get(k as usize).and_then(|r| r.get(lo >> k)) else {
                break;
            };
            out = bound(lang, least, &out, if least { &v.0 } else { &v.1 });
            lo = lo.saturating_add(1 << k);
        }
        out
    }

    fn has_truth(&self, lo: usize, hi: usize) -> bool {
        let first = self.truths.partition_point(|at| *at < lo);
        self.truths.get(first).is_some_and(|at| *at < hi)
    }
}

/// The numbers of an expression along a cached partition, as far as they were needed: each
/// position's number, and the running count of values (not blank) through it.
#[derive(Debug, Default)]
struct Running {
    vals: Vec<Option<f64>>,
    /// The sum of the numbers, and that of those before each [`EVERY`]th position: with the few numbers from there on, the
    /// sum of any positions is without an error.
    real: bicraft_scan::RealSum,
    before: Vec<bicraft_scan::RealSum>,
    cnt: Vec<u32>,
    /// The positions of texts that are no numbers, and of truth values, ascending.
    texts: Vec<usize>,
    truths: Vec<usize>,
    /// The sum of the numbers' magnitudes.
    size: f64,
    /// The running sums of whole numbers and of units, with what they count, from the first Currency value or from when a double
    /// may not hold one: most partitions never need them.
    exact: Option<Vec<Sum>>,
}

impl Running {
    fn push(&mut self, v: &V) {
        let x = double(v);
        let cnt = self.cnt.last().copied().unwrap_or(0);
        if self.vals.len().is_multiple_of(EVERY) {
            self.before.push(self.real.clone());
        }
        if let Some(x) = x {
            self.real.add(x);
        }
        self.size += x.map_or(0.0, f64::abs);
        if self.exact.is_none() && (whole::is_past(self.size) || matches!(v, V::Cur(_))) {
            self.exact = Some(self.sums());
        }
        if let Some(exact) = &mut self.exact {
            let mut sum = exact.last().copied().unwrap_or_default();
            sum.count(v);
            exact.push(sum);
        }
        match (v, x) {
            (V::Bool(_), _) => self.truths.push(self.vals.len()),
            (V::Text(_), None) => self.texts.push(self.vals.len()),
            _ => {}
        }
        self.vals.push(x);
        self.cnt.push(cnt.saturating_add(u32::from(*v != V::Blank)));
    }

    /// The exact running sums of the numbers so far, none of them a [`V::Whole`] or a Currency value.
    #[cold]
    fn sums(&self) -> Vec<Sum> {
        let mut sum = Sum::default();
        let with = |(x, n): (&Option<f64>, &u32)| {
            if let Some(x) = x {
                sum.count(&V::Num(*x));
            }
            sum.n = *n;
            sum
        };
        self.vals.iter().zip(&self.cnt).map(with).collect()
    }

    /// The sum of the numbers before position `i`.
    fn real_before(&self, i: usize) -> bicraft_scan::RealSum {
        let at = i / EVERY;
        let mut sum = self.before.get(at).unwrap_or(&self.real).clone();
        let rest = self.vals.get(at.saturating_mul(EVERY)..i);
        rest.into_iter().flatten().flatten().for_each(|x| sum.add(*x));
        sum
    }

    /// The sum of positions `lo..hi` (not empty, all of them known): that through the last without
    /// that before the first, or number by number when they are few or one is not finite.
    fn between(&self, lo: usize, hi: usize) -> Sum {
        let numbers = || self.vals.get(lo..hi).into_iter().flatten().flatten();
        let few = hi.saturating_sub(lo) <= DIRECT_WINDOW;
        let mut sum = self.at(hi.saturating_sub(1));
        if let Some(before) = lo.checked_sub(1) {
            sum = sum.after(&self.at(before));
        }
        let mut real = bicraft_scan::RealSum::NEW;
        if few {
            numbers().for_each(|x| real.add(*x));
        } else {
            real = self.real_before(hi);
            if lo > 0 && real.value().is_finite() {
                real.take_off(&self.real_before(lo));
            } else if lo > 0 {
                real = bicraft_scan::RealSum::NEW;
                numbers().for_each(|x| real.add(*x));
            }
        }
        sum.x = real.value();
        if few {
            sum.ends = numbers().fold(None, |ends, x| Some(ends_with(ends, *x)));
        }
        let any = |at: &[usize]| at.get(at.partition_point(|i| *i < lo)).is_some_and(|i| *i < hi);
        sum.texts = any(&self.texts);
        sum.truths = any(&self.truths);
        sum
    }

    /// What the sum through position `i` counts.
    fn at(&self, i: usize) -> Sum {
        match &self.exact {
            Some(exact) => exact.get(i).copied().unwrap_or_default(),
            None => Sum::held(0.0, self.cnt.get(i).copied().unwrap_or(0)),
        }
    }
}

/// Positions of a [`Running`] from one sum kept to the next.
const EVERY: usize = 64;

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
    evaluator: &'m mut dyn Evaluator,
    types: &'m Types,
    /// The calls the evaluator computes, by the address of their arguments ([`Asked`]).
    asked: HashMap<usize, Rc<Asked>>,
    visits: usize,
    /// Most of them.
    most: usize,
    /// The walks' partitions, by (level, call site).
    walk_ids: HashMap<(Lv, (usize, usize)), usize>,
    parts: Vec<Parts>,
    /// Running sums along cached partitions, by (walk, partition, expression's address); kept
    /// only for expressions evaluated without variables.
    sums: HashMap<(usize, usize, usize), Running>,
    /// The least and the greatest values along them, by the same.
    bounds: HashMap<(usize, usize, usize), Bounds>,
    /// The rows of a level by the fields a `LOOKUP` names; `None`: they are read one by one.
    found: HashMap<(Lv, Vec<usize>), Option<Rc<found::Found>>>,
    /// Per (level, deeper level): the cells of the deeper level under each cell.
    children: HashMap<(Lv, Lv), HashMap<usize, Vec<usize>>>,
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

impl<'m> Eval<'m> {
    /// To evaluate over `m` a calculation whose expressions have `types`.
    fn new(m: &'m Matrix, types: &'m Types, evaluator: &'m mut dyn Evaluator) -> Self {
        Eval {
            m,
            evaluator,
            types,
            asked: HashMap::new(),
            visits: 0,
            most: m
                .levels
                .values()
                .map(Level::len)
                .fold(0, usize::saturating_add)
                .max(MAX_DENSE)
                .saturating_mul(MAX_PASSES),
            walk_ids: HashMap::new(),
            parts: Vec::new(),
            sums: HashMap::new(),
            bounds: HashMap::new(),
            found: HashMap::new(),
            children: HashMap::new(),
        }
    }

    /// `v`, the value of the result `e` of a function that chooses, of the one type the function gives.
    fn chosen(&self, up: &str, args: &[Option<Expr>], e: &Expr, v: V) -> V {
        general::chosen_as(up, args, (e, v), |e| self.types.number(e))
    }

    /// The evaluator's function `up` of the numbers `a` and `b`, the values of `args`.
    fn of_numbers(&self, up: &str, a: &V, b: &V, args: &[Option<Expr>]) -> Result<V, Fail> {
        let of = |left: bool| arg(args, usize::from(!left)).and_then(|e| self.types.kind(e));
        Ok(general::of_numbers(up, a, b, of)?)
    }

    fn tick(&mut self, n: usize) -> Result<(), Fail> {
        self.visits = self.visits.saturating_add(n);
        if self.visits > self.most {
            return unsupported(format!("more than {} cells visited", self.most));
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
            if let Some(n) = a.constant_number() {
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
                cells: vec![place(row)],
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
            let p = parts.of.get(row).copied().unwrap_or(0) as usize;
            let cells = parts.members.get(p).cloned().unwrap_or_default();
            let part = self.order(lv, cells, w, env, depth)?;
            let pos = part.cells.iter().position(|c| *c as usize == row).unwrap_or(0);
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
        let Some(p) = self.parts.get(id).and_then(|ps| ps.of.get(row)) else {
            return Ok(alone);
        };
        let p = *p as usize;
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
                    for (i, c) in (0u32..).zip(&part.cells) {
                        if let Some(slot) = ps.pos.get_mut(*c as usize) {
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
            .map_or(0, |p| *p as usize);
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
        let n = level.len();
        self.tick(n)?;
        let mut out = Parts {
            of: Vec::with_capacity(n),
            pos: vec![0; n],
            ..Parts::default()
        };
        // each partition is found by the members of its first cell
        let members = |r: u32| Members {
            words: &m.words,
            row: level.row(r as usize),
            fields: &part,
        };
        let mut ids = Slots::default();
        let mut firsts: Vec<u32> = Vec::new();
        for r in 0..place(n) {
            let next = place(firsts.len());
            let p = ids.find_or_add(&members(r), next, |p| {
                members(firsts.get(p as usize).copied().unwrap_or(u32::MAX))
            });
            if p == next {
                firsts.push(r);
                out.members.push(Vec::new());
                out.sorted.push(None);
            }
            if let Some(cells) = out.members.get_mut(p as usize) {
                cells.push(r);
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
        cells: Vec<u32>,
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
        // each key as a rank a cell, and whether it is descending: two cells tie on it when their
        // ranks are one
        let ranked = |words: &Words, held: &[Cell], desc: Option<&bool>| {
            (
                words.ranks(held, m.lang, w.blanks),
                desc.copied().unwrap_or(false),
            )
        };
        let mut ties = Vec::with_capacity(axis.len());
        for (i, f) in axis.iter().enumerate() {
            let held: Vec<Cell> = cells.iter().map(|r| m.sorted(lv, *r as usize, *f)).collect();
            ties.push(ranked(&m.words, &held, axis_desc.get(i)));
        }
        let mut primary = Vec::with_capacity(w.order.len());
        for (k, desc) in &w.order {
            primary.push(match k {
                // a field by its own values, not its model sort-by column: Desktop
                // 2.160.1233.0 walks ORDERBY([Month]) Apr, Feb, Jan…, alphabetically
                OrderKey::Field(f) => {
                    let held: Vec<Cell> = cells.iter().map(|r| m.held(lv, *r as usize, *f)).collect();
                    ranked(&m.words, &held, Some(desc))
                }
                OrderKey::Expr(e) => {
                    let mut words = Words::default();
                    let mut held = Vec::with_capacity(cells.len());
                    for r in &cells {
                        self.tick(1)?;
                        let v = self.eval(e, &Cx::Cell(lv, *r as usize), env, depth)?;
                        held.push(words.cell(&v));
                    }
                    ranked(&words, &held, Some(desc))
                }
            });
        }
        let compare = |keys: &[(Vec<u32>, bool)], a: usize, b: usize| {
            let by = |(ranks, desc): &(Vec<u32>, bool)| {
                let o = ranks.get(a).cmp(&ranks.get(b));
                if *desc { o.reverse() } else { o }
            };
            keys.iter().map(by).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
        };
        // (without an ORDERBY, the axis is the order)
        let first = if w.order.is_empty() { &ties } else { &primary };
        let mut sorted: Vec<u32> = (0..place(cells.len())).collect();
        sorted.sort_unstable_by(|a, b| {
            let (x, y) = (*a as usize, *b as usize);
            compare(first, x, y)
                .then_with(|| compare(&ties, x, y))
                .then_with(|| cells.get(x).cmp(&cells.get(y)))
        });
        // ties on the ordering keys: each position's first tied position, and the new keys
        // up to it (RANK's SKIP and DENSE)
        let n = sorted.len();
        let mut tie_first: Vec<u32> = Vec::with_capacity(n);
        let mut breaks: Vec<u32> = Vec::with_capacity(n);
        let mut before: Option<usize> = None;
        for (i, x) in (0u32..).zip(&sorted) {
            let x = *x as usize;
            let tied = before.is_some_and(|b| compare(first, b, x).is_eq());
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
            before = Some(x);
        }
        Ok(Part {
            cells: sorted
                .into_iter()
                .filter_map(|x| cells.get(x as usize).copied())
                .collect(),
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
    /// up to [`DIRECT_WINDOW`] cells, else as the difference of the running sums, without an error.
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
        if lo >= hi {
            return Ok(Sum::default());
        }
        let key = self.running(wk, lv, e, hi, env, d)?;
        Ok(match key.and_then(|k| self.sums.get(&k)) {
            Some(s) => s.between(lo, hi),
            None => {
                let mut sum = Adding::default();
                for i in lo..hi {
                    let Some(r) = wk.cell(i) else { continue };
                    self.tick(1)?;
                    sum.add(&self.eval(e, &Cx::Cell(lv, r), env, d)?);
                }
                sum.made()
            }
        })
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
            Expr::Date { .. } => unsupported("dates"),
            Expr::Bool { value, .. } => Ok(V::Bool(*value)),
            Expr::Name { name, .. } => match env.iter().rev().find(|(n, _)| n.same_name(name)) {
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
                    "-" => Ok(general::negate(&v)?),
                    "+" => Ok(v),
                    "NOT" => Ok(V::Bool(!truthy(&v)?)),
                    _ => unsupported(format!("operator {op}")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let up = op.to_ascii_uppercase();
                if up == "&&" || up == "||" {
                    let a = truthy(&self.eval(lhs, cx, env, d)?)?;
                    if (up == "&&" && !a) || (up == "||" && a) {
                        return Ok(V::Bool(a));
                    }
                    return Ok(V::Bool(truthy(&self.eval(rhs, cx, env, d)?)?));
                }
                if up == "IN" {
                    return self.is_in(lhs, rhs, cx, env, d);
                }
                let a = self.eval(lhs, cx, env, d)?;
                let b = self.eval(rhs, cx, env, d)?;
                binary(self.m.lang, &up, &a, &b, |left| {
                    self.types.kind(if left { lhs } else { rhs })
                })
            }
            Expr::Chain { operands, ops, .. } => {
                let mut rest = operands.iter();
                let mut v = match rest.next() {
                    Some(x) => self.eval(x, cx, env, d)?,
                    None => V::Blank,
                };
                for (op, x) in ops.iter().zip(rest) {
                    let b = self.eval(x, cx, env, d)?;
                    v = binary(self.m.lang, op, &v, &b, |left| match left {
                        true => self.types.before(op),
                        false => self.types.kind(x),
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
        if let Cx::Cell(lv, r) = cx {
            return Ok(self.m.cell(*lv, *r, f));
        }
        let lv = cx.lv();
        let mut it = cx.cells().into_iter().map(|r| self.m.cell(lv, r, f));
        let Some(first) = it.next() else {
            return Ok(V::Blank);
        };
        let key = first.stored_key(&self.m.texts);
        if it.all(|x| x.stored_key(&self.m.texts) == key) {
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
            Expr::Name { name, .. } => match env.iter().rev().find(|(n, _)| n.same_name(name)) {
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
            .and_then(Expr::constant_number)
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

    /// `agg` (`SUM`, `AVERAGE`, `COUNT`, `COUNTA`, `MIN` or `MAX`, or their `X` function) of the values of `e` over a `WINDOW` or
    /// `RANGE` table `t` wider than [`DIRECT_WINDOW`] cells, from the running sums along its partition, or the least and the greatest
    /// of its runs; `None` when the cells are to be visited one by one (another table, a narrow window, variables).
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
        let base = match agg {
            "MAX" => agg,
            _ => agg.strip_suffix('X').unwrap_or(agg),
        };
        if matches!(base, "MIN" | "MAX") {
            let Some((id, p)) = wk.at else {
                return Ok(None);
            };
            let key = (id, p, std::ptr::from_ref(e) as usize);
            loop {
                let have = self.bounds.get(&key).map_or(0, |b| b.read);
                let Some(r) = wk.cell(have).filter(|_| have < hi) else {
                    break;
                };
                self.tick(1)?;
                let x = self.eval(e, &Cx::Cell(lv, r), env, d)?;
                self.bounds.entry(key).or_default().push(self.m.lang, x);
            }
            self.tick(1)?;
            let Some(b) = self.bounds.get(&key) else {
                return Ok(None);
            };
            if base != agg && b.has_truth(lo, hi) {
                return Err(of_truths(agg));
            }
            return Ok(Some(b.of(self.m.lang, base == "MIN", lo, hi)));
        }
        let sum = self.window_sum(&wk, lv, e, (lo, hi), env, d)?;
        if base != agg && agg != "COUNTAX" && sum.truths {
            return Err(of_truths(agg));
        }
        Ok(Some(match base {
            "SUM" => sum.total(|| self.types.is_whole(e))?,
            "AVERAGE" => sum.average(|| self.types.is_whole(e))?,
            "COUNT" | "COUNTA" => count(sum.n as usize),
            _ => return Ok(None),
        }))
    }

    /// The cells of level `to` under cell (`lv`, `row`) (`to` keeps more fields), from an index
    /// of `to` built once per pair of levels.
    fn descendants(&mut self, lv: Lv, row: usize, to: Lv) -> Result<Vec<usize>, Fail> {
        let m = self.m;
        if !self.children.contains_key(&(lv, to)) {
            let mut index: HashMap<usize, Vec<usize>> = HashMap::new();
            if let Some(level) = m.levels.get(&to) {
                self.tick(level.len())?;
                for i in 0..level.len() {
                    if let Some(above) = m.locate(lv, level.row(i)) {
                        index.entry(above).or_default().push(i);
                    }
                }
            }
            self.children.insert((lv, to), index);
        }
        Ok(self
            .children
            .get(&(lv, to))
            .and_then(|index| index.get(&row))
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
                Some(e) => e
                    .constant_number()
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
            return Err(Fail::Error("the visual calculation reads a level of the visual that is not shown: add the field of that level, or \
                 expand the visual to it".into()));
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
                let x = general::num(&v)?.unwrap_or(0.0);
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
        if !self.m.levels.contains_key(&target) {
            return Err(Fail::Error("the visual calculation reads a level of the visual that is not shown: add the field of that level, or \
                 expand the visual to it".into()));
        }
        let mut current: Vec<usize> = if totals { Vec::new() } else { self.m.kept(lv) };
        if inferred {
            // INFERRED: a field on the axes of the supplied fields that has one value among the
            // cells matching the supplied values is determined by them; it is not taken from the
            // current cell
            let axes: Vec<Ax> = pairs
                .iter()
                .filter_map(|(f, _)| self.m.axis_of(*f).map(|(ax, _)| ax))
                .collect();
            let matching = self.found(target, &pairs, usize::MAX)?;
            self.tick(matching.len())?;
            let m = self.m;
            current.retain(|f| {
                let on_axis = axes.iter().any(|ax| m.axis_fields(*ax).contains(f));
                let level = m.levels.get(&target);
                let mut values = matching
                    .iter()
                    .filter_map(|r| Some(m.words.member(level?.cell(*r, *f))));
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
        match self.found(target, &want, 2)?.as_slice() {
            [r] => self.eval(e, &Cx::Cell(target, *r), env, d),
            // no matching cell: blank, as the engine gives (Desktop 2.160.1233.0)
            [] => Ok(V::Blank),
            _ => Err(Fail::Error(format!(
                "several cells of the visual matrix match {up}'s filters"
            ))),
        }
    }

    /// The first `most` rows of level `lv` whose fields hold the values `want` ([`lookup_eq`]), from an index of the level by
    /// these fields, or one by one where a value is not of the kind the fields hold.
    fn found(&mut self, lv: Lv, want: &[(usize, V)], most: usize) -> Result<Vec<usize>, Fail> {
        let m = self.m;
        let Some(level) = m.levels.get(&lv) else {
            return Ok(Vec::new());
        };
        let fields: Vec<usize> = want.iter().map(|(f, _)| *f).collect();
        let key = (lv, fields);
        let index = match self.found.get(&key) {
            Some(index) => index.clone(),
            None => {
                self.tick(level.len())?;
                let index = found::Found::of(&m.words, level, &key.1).map(Rc::new);
                self.found.insert(key, index.clone());
                index
            }
        };
        self.tick(1)?;
        if let Some(rows) = index.as_ref().and_then(|index| index.rows(want)) {
            return Ok(rows.iter().take(most).map(|r| *r as usize).collect());
        }
        self.tick(level.len())?;
        let mut looked = Looked::new(&m.words, want);
        let rows = (0..level.len()).filter(|r| looked.matches(level.row(*r)));
        Ok(rows.take(most).collect())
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
                    "PREVIOUS" | "NEXT" => match arg(args, 1).and_then(Expr::constant_number) {
                        Some(n) => (n, 2),
                        None => (1.0, 1),
                    },
                    "MOVINGAVERAGE" => (
                        arg(args, 1).and_then(Expr::constant_number).ok_or_else(|| {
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
                        sum.total(|| self.types.is_whole(e))
                    }
                    "MOVINGAVERAGE" => {
                        let size = steps.clamp(0.0, 1e9) as usize;
                        let span = if include {
                            (pos.saturating_add(1).saturating_sub(size), pos.saturating_add(1))
                        } else {
                            (pos.saturating_sub(size), pos)
                        };
                        let sum = self.window_sum(&wk, lv, e, span, env, d)?;
                        sum.average(|| self.types.is_whole(e))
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
                // an aggregate of a field over a wide window: from the running sums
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
                    if matches!(
                        agg.as_str(),
                        "SUM" | "AVERAGE" | "COUNT" | "COUNTA" | "MIN" | "MAX"
                    ) && let Some(v) = self.span_aggregate(&agg, t, f, cx, env, d)?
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
                let is = || self.m.types.get(f)?.map(calculated::is_whole);
                aggregate(self.m.lang, &self.m.texts, up, &vals, is)
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                if let Some(e) = arg(args, 1)
                    && let Some(v) = self.span_aggregate(up, need0()?, e, cx, env, d)?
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
                if up != "COUNTAX" && vals.iter().any(|v| matches!(v, V::Bool(_))) {
                    return Err(of_truths(up));
                }
                let base = up.strip_suffix('X').unwrap_or(up);
                aggregate(self.m.lang, &self.m.texts, base, &vals, || self.types.is_whole(e))
            }
            "COUNTROWS" => {
                if let Some((_, span)) = self.span_of(need0()?, cx, env, d)? {
                    let n = span.map_or(0, |(_, lo, hi)| hi.saturating_sub(lo));
                    return Ok(count(n));
                }
                let t = self.table(need0()?, cx, env, d)?;
                let n = t.cells().len();
                Ok(count(n))
            }
            "IF" | "IF.EAGER" => {
                let c = truthy(&self.eval(need0()?, cx, env, d)?)?;
                match arg(args, if c { 1 } else { 2 }) {
                    Some(e) => self.eval(e, cx, env, d).map(|v| self.chosen(up, args, e, v)),
                    None => Ok(V::Blank),
                }
            }
            "SWITCH" => {
                let v = self.eval(need0()?, cx, env, d)?;
                let mut i = 1usize;
                while let (Some(w), Some(r)) = (arg(args, i), arg(args, i.saturating_add(1))) {
                    let wv = self.eval(w, cx, env, d)?;
                    // (a blank is a case of its own, not 0 or an empty text)
                    let hit = match (&v, &wv) {
                        (V::Blank, w) | (w, V::Blank) => *w == V::Blank,
                        _ => compared(self.m.lang, "=", &v, &wv)?,
                    };
                    if hit {
                        return self.eval(r, cx, env, d).map(|v| self.chosen(up, args, r, v));
                    }
                    i = i.saturating_add(2);
                }
                match arg(args, i) {
                    Some(e) => self.eval(e, cx, env, d).map(|v| self.chosen(up, args, e, v)),
                    None => Ok(V::Blank),
                }
            }
            "DIVIDE" => {
                let n = self.eval(need0()?, cx, env, d)?;
                let m = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?,
                    None => return unsupported("DIVIDE without a denominator"),
                };
                match (general::divide(&n, &m)?, arg(args, 2)) {
                    (Some(v), _) => Ok(v),
                    (None, Some(e)) => self.eval(e, cx, env, d).map(|v| self.chosen(up, args, e, v)),
                    (None, None) => Ok(V::Blank),
                }
            }
            "BLANK" => Ok(V::Blank),
            "TRUE" => Ok(V::Bool(true)),
            "FALSE" => Ok(V::Bool(false)),
            "ISBLANK" => Ok(V::Bool(self.eval(need0()?, cx, env, d)? == V::Blank)),
            "NOT" => Ok(V::Bool(!truthy(&self.eval(need0()?, cx, env, d)?)?)),
            "AND" | "OR" => {
                let a = truthy(&self.eval(need0()?, cx, env, d)?)?;
                let b = match arg(args, 1) {
                    Some(_) if up == "OR" && a => true,
                    Some(e) => truthy(&self.eval(e, cx, env, d)?)?,
                    None => return unsupported(format!("{up} with one argument")),
                };
                Ok(V::Bool(if up == "AND" { a && b } else { a || b }))
            }
            // the error's text; the engine fails the visual's query (Desktop 2.160.1233.0)
            "ERROR" => {
                let v = self.eval(need0()?, cx, env, d)?;
                Err(Fail::Error(format!("ERROR(\"{}\")", general::text_of(&v))))
            }
            "COALESCE" => {
                for e in args.iter().flatten() {
                    let v = self.eval(e, cx, env, d)?;
                    if v != V::Blank {
                        return Ok(self.chosen(up, args, e, v));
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
                self.of_numbers(up, &a, &b, args)
            }
            "ABS" | "SQRT" | "INT" | "SIGN" | "EXP" | "LN" => {
                let v = self.eval(need0()?, cx, env, d)?;
                self.of_numbers(up, &v, &V::Blank, args)
            }
            "ROUND" | "POWER" | "MOD" => {
                let a = self.eval(need0()?, cx, env, d)?;
                let b = match arg(args, 1) {
                    Some(e) => self.eval(e, cx, env, d)?,
                    None => V::Num(0.0),
                };
                self.of_numbers(up, &a, &b, args)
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
                let first = wk.part.tie_first.get(wk.pos).map_or(wk.pos, |p| *p as usize);
                let rank = if dense {
                    1 + wk.part.breaks.get(first).map_or(0, |b| *b as usize)
                } else {
                    first + 1
                };
                Ok(V::Num(rank as f64))
            }
            "OFFSET" | "INDEX" | "WINDOW" => unsupported(format!(
                "{up} returns cells: use it as the table of CALCULATE or of an X function"
            )),
            // a cell's error is the function's value
            "ISERROR" | "IFERROR" => match (self.eval(need0()?, cx, env, d), arg(args, 1)) {
                (Err(Fail::Unsupported(why)), _) => unsupported(why),
                (Err(Fail::Error(_)), Some(e)) => {
                    self.eval(e, cx, env, d).map(|v| self.chosen(up, args, e, v))
                }
                (Ok(v), _) if up == "IFERROR" => Ok(match arg(args, 0) {
                    Some(e) => self.chosen(up, args, e, v),
                    None => v,
                }),
                (v, _) => Ok(V::Bool(v.is_err())),
            },
            _ => self.ask(up, args, cx, env, d),
        }
    }
}

/// A call the evaluator computes: with a variable for each argument that is a value.
struct Asked {
    call: Expr,
    /// The arguments' places, with their variables.
    values: Vec<(usize, String)>,
    /// The arguments evaluated at each cell an iterator walks, with the columns they are.
    walked: Vec<(usize, String)>,
}

/// The variable that holds the cells an iterator walks.
const CELLS: &str = "\u{1}cells";

/// The iterator that ranks a value among the cells': without one, that of its expression at the current cell.
const RANKX: &str = "RANKX";

/// The iterator over the cells an aggregation of one field stands for, or `up`, an iterator, itself.
fn iterator_of(up: &str) -> Option<(&str, bool)> {
    Some(match up {
        "MEDIAN" => ("MEDIANX", false),
        "PRODUCT" => ("PRODUCTX", false),
        "GEOMEAN" => ("GEOMEANX", false),
        "STDEV.S" => ("STDEVX.S", false),
        "STDEV.P" => ("STDEVX.P", false),
        "VAR.S" => ("VARX.S", false),
        "VAR.P" => ("VARX.P", false),
        "PERCENTILE.INC" => ("PERCENTILEX.INC", false),
        "PERCENTILE.EXC" => ("PERCENTILEX.EXC", false),
        "MEDIANX" | "PRODUCTX" | "GEOMEANX" | "STDEVX.S" | "STDEVX.P" | "VARX.S" | "VARX.P"
        | "PERCENTILEX.INC" | "PERCENTILEX.EXC" | "CONCATENATEX" | RANKX => (up, true),
        _ => return None,
    })
}

impl Asked {
    /// The call of `up`, a function of values or ([`iterator_of`]) an iterator, with `args`.
    fn of(up: &str, args: &[Option<Expr>], iterates: bool) -> Asked {
        let span = args.iter().flatten().next().map(Expr::span).unwrap_or_default();
        let (mut values, mut walked) = (Vec::new(), Vec::new());
        let mut made = Vec::with_capacity(args.len());
        // (the value ranked, left out: the expression where the calculation is)
        let own = arg(args, 1).filter(|_| up == RANKX && arg(args, 2).is_none());
        let pad = own.filter(|_| args.len() == 2).map(|_| None);
        for (i, a) in args.iter().chain(&pad).enumerate() {
            let Some(a) = a.as_ref().or(own.filter(|_| i == 2)) else {
                made.push(None);
                continue;
            };
            let name = format!("\u{1}{i}");
            // (CONCATENATEX: the text, its separator, then what orders the texts and how, in turns)
            let each = iterates && (i == 1 || (up == "CONCATENATEX" && i > 2 && !i.is_multiple_of(2)));
            made.push(Some(match a {
                _ if iterates && i == 0 => Expr::Name {
                    name: CELLS.into(),
                    quoted: false,
                    span,
                },
                _ if each => {
                    walked.push((i, name.clone()));
                    Expr::Column {
                        table: None,
                        table_span: None,
                        name,
                        variation: None,
                        span,
                    }
                }
                // a keyword (`MONTH`), a constant
                Expr::Name { quoted: false, .. }
                | Expr::Number { .. }
                | Expr::Str { .. }
                | Expr::Bool { .. } => a.clone(),
                _ => {
                    values.push((i, name.clone()));
                    Expr::Name {
                        name,
                        quoted: false,
                        span,
                    }
                }
            }));
        }
        Asked {
            call: Expr::Call {
                name: up.into(),
                name_span: span,
                args: made,
                span,
            },
            values,
            walked,
        }
    }
}

impl Eval<'_> {
    /// Whether the value of `lhs` is one of those `rhs` lists.
    fn is_in(&mut self, lhs: &Expr, rhs: &Expr, cx: &Cx, env: &[(String, Val)], d: usize) -> Result<V, Fail> {
        let Expr::TableCtor { rows, .. } = rhs else {
            return unsupported("IN something else than a list of values");
        };
        let v = self.eval(lhs, cx, env, d)?;
        for x in rows {
            let x = self.eval(x, cx, env, d)?;
            if compared(self.m.lang, "==", &v, &x)? {
                return Ok(V::Bool(true));
            }
        }
        Ok(V::Bool(false))
    }

    /// The function `up` of `args` as the evaluator computes it: one of values alone, or an
    /// aggregation of the cells its table or its field stands for.
    fn ask(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        cx: &Cx,
        env: &[(String, Val)],
        d: usize,
    ) -> Result<V, Fail> {
        let iterator = iterator_of(up);
        if iterator.is_none() && !calculated::of_values(up) {
            return unsupported(format!(
                "{up} in a visual calculation is not evaluated by BIcraft"
            ));
        }
        // an aggregation of a field: the iterator over the current cells
        if let Some((over, false)) = iterator {
            let Some(Expr::Column { table: None, .. }) = arg(args, 0) else {
                return unsupported(format!("{up} of an expression (use {over})"));
            };
        }
        let key = args.as_ptr() as usize;
        let asked = match self.asked.get(&key) {
            Some(a) => Rc::clone(a),
            None => {
                let made = Rc::new(match iterator {
                    Some((over, false)) => {
                        let with_table: Vec<Option<Expr>> = std::iter::once(arg(args, 0).cloned())
                            .chain(args.iter().cloned())
                            .collect();
                        // (`MEDIAN` leaves the blanks out, which `MEDIANX` takes for 0)
                        let over = if up == "MEDIAN" { up } else { over };
                        Asked::of(over, &with_table, true)
                    }
                    Some((over, true)) => Asked::of(over, args, true),
                    None => Asked::of(up, args, false),
                });
                // (a call without arguments has no address of its own)
                if !args.is_empty() {
                    self.asked.insert(key, Rc::clone(&made));
                }
                made
            }
        };
        // an argument of the call, among those written
        let shift = usize::from(matches!(iterator, Some((_, false))));
        let written = |i: usize| {
            let e = i.checked_sub(shift).and_then(|i| arg(args, i));
            e.or_else(|| arg(args, 1).filter(|_| up == RANKX && i == 2))
        };
        let mut values = Vec::with_capacity(asked.values.len());
        for (i, name) in &asked.values {
            if let Some(e) = written(*i) {
                values.push((name.clone(), self.types.of(e), self.eval(e, cx, env, d)?));
            }
        }
        // (the variables of the calculation a constant argument names)
        for (n, v) in env {
            if let Val::Scalar(v) = v {
                values.push((n.to_lowercase(), None, v.clone()));
            }
        }
        let cells = match iterator {
            None => None,
            Some((_, table)) => {
                let over = match (table, arg(args, 0)) {
                    (true, Some(t)) => self.table(t, cx, env, d)?,
                    _ => cx.clone(),
                };
                let mut cells = Cells::default();
                for (i, name) in &asked.walked {
                    let ty = written(*i).and_then(|e| self.types.of(e));
                    cells.columns.push((name.clone(), ty));
                }
                for r in over.cells() {
                    self.tick(1)?;
                    let at = Cx::Cell(over.lv(), r);
                    let mut row = Vec::with_capacity(asked.walked.len());
                    for (i, _) in &asked.walked {
                        row.push(match written(*i) {
                            Some(e) => self.eval(e, &at, env, d)?,
                            None => V::Blank,
                        });
                    }
                    cells.rows.push(row);
                }
                Some((CELLS.to_string(), cells))
            }
        };
        Ok(self.evaluator.function(&asked.call, values, cells)?)
    }
}

/// The cells at positions `lo..hi` of walk `wk` (of level `lv`), in level order.
fn span_cx(lv: Lv, wk: &Walked, lo: usize, hi: usize) -> Cx {
    let picked = wk.cells().get(lo..hi).unwrap_or_default();
    let mut picked: Vec<usize> = picked.iter().map(|c| *c as usize).collect();
    picked.sort_unstable();
    Cx::Set(lv, picked)
}

/// A cell's number, in the four bytes the partitions take.
fn place(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The rows a `LOOKUP` looks for: those whose fields hold some values ([`lookup_eq`]), each text
/// compared once.
struct Looked<'a> {
    words: &'a Words,
    want: &'a [(usize, V)],
    told: Vec<HashMap<Cell, bool>>,
}

impl<'a> Looked<'a> {
    fn new(words: &'a Words, want: &'a [(usize, V)]) -> Self {
        Looked {
            words,
            want,
            told: vec![HashMap::new(); want.len()],
        }
    }

    fn matches(&mut self, row: &[Cell]) -> bool {
        self.want.iter().zip(&mut self.told).all(|((f, v), told)| {
            let c = row.get(*f).copied().unwrap_or(Cell::BLANK);
            if !c.is_text() {
                return lookup_eq(&self.words.value(c), v);
            }
            *told
                .entry(c)
                .or_insert_with(|| lookup_eq(&self.words.value(c), v))
        })
    }
}

/// Whether a cell's value matches a `LOOKUP` filter value: blank only matches blank, text is
/// compared case-insensitively (a number matches its text, as `2025` and `"2025"`, and a date one
/// that writes it).
fn lookup_eq(cell: &V, want: &V) -> bool {
    match (cell, want) {
        (V::Blank, V::Blank) => true,
        (V::Blank, _) | (_, V::Blank) => false,
        (V::Text(x), V::Text(y)) => TextOrder::default().compare_without_case(x, y).is_eq(),
        (V::Text(t), v) | (v, V::Text(t)) => {
            TextOrder::default()
                .compare_without_case(t, &general::text_of(v))
                .is_eq()
                || double(&V::Text(t.clone())).is_some_and(|x| double(v) == Some(x))
        }
        (V::Whole(x), V::Whole(y)) => x == y,
        _ => double(cell) == double(want),
    }
}

/// `f` of `vals`; `is` tells whether they are whole numbers, by their expression.
fn aggregate(
    lang: TextOrder,
    texts: &TextStorage,
    f: &str,
    vals: &[V],
    is: impl FnOnce() -> Option<bool>,
) -> Result<V, Fail> {
    let sum = || {
        let mut sum = Adding::default();
        vals.iter().for_each(|v| sum.add(v));
        sum.made()
    };
    Ok(match f {
        "SUM" => sum().total(is)?,
        "AVERAGE" => sum().average(is)?,
        "MIN" | "MAX" => {
            let it = vals.iter().filter(|v| **v != V::Blank);
            let best = if f == "MIN" {
                it.min_by(|a, b| cmp_v(lang, a, b, Blanks::Default))
            } else {
                it.max_by(|a, b| cmp_v(lang, a, b, Blanks::Default))
            };
            best.cloned().unwrap_or(V::Blank)
        }
        "COUNT" | "COUNTA" => count(vals.iter().filter(|v| **v != V::Blank).count()),
        "COUNTBLANK" => count(vals.iter().filter(|v| **v == V::Blank).count()),
        _ => {
            // DISTINCTCOUNT
            count(
                vals.iter()
                    .map(|v| v.stored_key(texts))
                    .collect::<HashSet<_>>()
                    .len(),
            )
        }
    })
}

/// Why the iterator `f` refuses truth values, as the evaluator does (Desktop 2.160).
#[cold]
fn of_truths(f: &str) -> Fail {
    Fail::Error(format!(
        "{f}() cannot work with values of type Boolean: count with IF(<condition>, 1, 0)"
    ))
}

fn count(n: usize) -> V {
    if n == 0 { V::Blank } else { V::Num(n as f64) }
}

/// Whether `v` holds, as a condition.
fn truthy(v: &V) -> Result<bool, Fail> {
    Ok(general::truth(v)?)
}

/// Whether the comparison `a op b` holds, as the evaluator compares.
fn compared(lang: TextOrder, op: &str, a: &V, b: &V) -> Result<bool, Fail> {
    general::compares(lang, op, a, b).ok_or_else(|| {
        Fail::Error(match (a, b) {
            (V::Text(_), _) | (_, V::Text(_)) => "cannot compare a text value with a number".into(),
            _ => "cannot compare True/False with a number".into(),
        })
    })
}

/// `a op b`; `kind(left)` tells what number a side is, by its expression.
fn binary(
    lang: TextOrder,
    op: &str,
    a: &V,
    b: &V,
    kind: impl FnMut(bool) -> Option<Kind>,
) -> Result<V, Fail> {
    match op {
        "=" | "==" | "<>" | "<" | ">" | "<=" | ">=" => Ok(V::Bool(compared(lang, op, a, b)?)),
        _ => Ok(general::arith(op, a, b, kind)?),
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

/// What [`evaluate`] returns per calculation: that its values are in the matrix, or why it has
/// none.
type Results = Vec<Result<(), String>>;

/// The calculations `calcs` evaluated over matrix `m` (whose rows already hold a slot per
/// field), in reference order; each calculation's values are written into `m` for the next.
/// Beside them, per calculation, whether it failed on an error in a cell (the engine then fails
/// the visual's query, so Desktop shows the whole visual in error), not on something BIcraft
/// does not evaluate.
fn evaluate(m: &mut Matrix, calcs: &[Calc], evaluator: &mut dyn Evaluator) -> (Results, Vec<bool>) {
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
                    .position(|x| x.name.same_name(r))
                    .is_some_and(|j| out.get(j).is_some_and(Result::is_err))
            })
        });
        if failed_dep {
            if let Some(slot) = out.get_mut(k) {
                *slot = Err("it refers to a visual calculation that has no value".into());
            }
            continue;
        }
        let mut values: Vec<(Lv, Vec<Cell>)> = Vec::new();
        let mut words = Words::default();
        let mut why: Option<String> = None;
        let types = evaluator.types(expr, &m.typed_names());
        {
            let mut ev = Eval::new(m, &types, &mut *evaluator);
            'levels: for lv in &levels {
                let n = ev.m.levels.get(lv).map_or(0, Level::len);
                let mut col = Vec::with_capacity(n);
                for r in 0..n {
                    // an error in any cell fails the whole calculation, as the engine fails the
                    // visual's query (Desktop 2.160.1233.0)
                    match ev.eval(expr, &Cx::Cell(*lv, r), &[], 0) {
                        Ok(v) => col.push(words.cell(&v)),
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
                values.push((*lv, col));
            }
        }
        if let Some(w) = why {
            if let Some(slot) = out.get_mut(k) {
                *slot = Err(w);
            }
            continue;
        }
        if let Some(slot) = m.types.get_mut(c.at) {
            *slot = types.of(expr);
        }
        if types.of(expr) == Some(DataType::DateTime) {
            all_dates(&mut words, &mut values);
        }
        for (lv, mut col) in values {
            m.words.take(&words, &mut col);
            if let Some(level) = m.levels.get_mut(&lv) {
                for (r, cell) in col.into_iter().enumerate() {
                    level.set(r, c.at, cell);
                }
            }
        }
        if let Some(slot) = out.get_mut(k) {
            *slot = Ok(());
        }
    }
    (out, cell_errors)
}

/// Makes the numbers of a calculation of dates dates too, when some of its `values` are: a blank date
/// plus a number is that number for the evaluator. (A sum of dates has numbers alone.)
fn all_dates(words: &mut Words, values: &mut [(Lv, Vec<Cell>)]) {
    let mut cells = values.iter().flat_map(|(_, col)| col);
    if !cells.any(|c| words.holds(*c) == Holds::Date) {
        return;
    }
    for c in values.iter_mut().flat_map(|(_, col)| col) {
        if let V::Num(x) = words.value(*c) {
            *c = words.cell(&V::Date(x));
        }
    }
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

/// A base row (the visual without its calculations) as a row of every field, whose types are
/// `types`.
fn full_row(sp: &Split, types: &[Option<DataType>], base: &[Value]) -> Vec<V> {
    let cell = |b: &Option<usize>| b.and_then(|i| base.get(i));
    sp.map
        .iter()
        .zip(types)
        .map(|(b, ty)| cell(b).map_or(V::Blank, |j| read(j, *ty)))
        .collect()
}

/// Inserts the calculations' cells into `row` (a base row of the data): those of row `at` of level
/// `lv` of `m`. Marks in `past` the fields whose value is past what a Currency holds.
fn insert_cells(
    row: &mut Value,
    sp: &Split,
    m: &Matrix,
    (lv, at): (Lv, usize),
    results: &Results,
    past: &mut [bool],
) {
    let Some(cells) = row.as_array_mut() else { return };
    for (k, c) in sp.in_order() {
        let v = match results.get(k) {
            Some(Ok(())) => {
                let o = shown(m.cell(lv, at, c.at));
                if let (Out::Large(_), Some(p)) = (&o, past.get_mut(c.at)) {
                    *p = true;
                }
                super::out_json(&o)
            }
            _ => Value::Null,
        };
        cells.insert(c.at.min(cells.len()), v);
    }
}

/// Adds the calculations' columns to `rows` (the base rows of level `lv` of `m`, each at its place
/// of `places` when they are not all their own).
fn insert_columns(
    rows: &mut ColumnRows,
    sp: &Split,
    m: &Matrix,
    lv: Lv,
    places: Option<&Vec<u32>>,
    results: &Results,
) {
    for (k, c) in sp.in_order() {
        let ok = matches!(results.get(k), Some(Ok(())));
        rows.add(c.at, false, |i| match ok {
            true => shown(m.cell(lv, placed(places, i), c.at)),
            false => Out::Blank,
        });
    }
}

/// The place of row `i` in its level.
fn placed(places: Option<&Vec<u32>>, i: usize) -> usize {
    places.and_then(|p| p.get(i)).map_or(i, |r| *r as usize)
}

/// `row`, the grand total of `v` as its data writes it, with its times of day and its large amounts as they were evaluated:
/// written, a time is cut to the second, and a large amount is the nearest double.
fn exact_total(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    sp: &Split,
    filters: &Result<&[Item], String>,
    mut row: Vec<V>,
) -> Vec<V> {
    let timed = |x: &V| match x {
        V::Date(x) => x.fract() != 0.0,
        V::Cur(n) => !currency::is_small(*n),
        // (an amount past a Currency, as it is written)
        V::Num(x) => x.abs() > currency::to_f64(i64::MAX),
        _ => false,
    };
    if row.iter().any(timed)
        && let Ok(filters) = filters
        && let Ok(total) = general::totals(ctx, v, filters)
    {
        for (x, b) in row.iter_mut().zip(&sp.map).filter(|(x, _)| timed(x)) {
            match b.and_then(|i| total.get(i)) {
                Some(Out::Cell(c @ (Stored::DateTime(_) | Stored::Decimal(_)))) => *x = V::of_cell(c),
                Some(Out::Large(n)) => *x = V::Large(n.clone()),
                _ => {}
            }
        }
    }
    row
}

/// Whether the saved sort of the visual names a calculation.
fn sorted_by_calculation(sp: &Split) -> bool {
    let full = &sp.full;
    let field = |i: usize| full.fields.get(i).map(|b| &b.field);
    super::sort_spec(full, &super::projections(full))
        .iter()
        .any(|(i, _)| field(*i).is_some_and(is_stand_in))
}

/// The place of each member of a level, by its members on the level's fields.
type Places = (Vec<usize>, HashMap<Vec<u64>, u32>);

/// The order of a visual's rows when its saved sort names a calculation: that of the evaluator's sort
/// by a measure.
struct Sort<'a> {
    m: &'a Matrix,
    /// The fields it sorts by, those of the axes last, and whether each is descending.
    spec: Vec<(usize, bool)>,
    /// The grouping fields.
    grouped: Vec<usize>,
    /// Per level whose members are sorted by their whole value (`preview_axis_order.rs`), outermost
    /// first; empty when one could not be evaluated.
    whole: Vec<Places>,
}

impl<'a> Sort<'a> {
    fn of(sp: &Split, m: &'a Matrix, whole: &[Lv]) -> Self {
        let fields = 0..sp.full.fields.len();
        let is_group: Vec<bool> = fields.clone().map(|f| m.axis_of(f).is_some()).collect();
        let mut sort = Sort {
            m,
            spec: super::order_spec(&sp.full, &is_group),
            grouped: fields.filter(|f| m.axis_of(*f).is_some()).collect(),
            whole: Vec::new(),
        };
        let known: Option<Vec<Places>> = whole
            .iter()
            .map(|lv| {
                let kept = m.kept(*lv);
                let order = sort.order(*lv, m.levels.get(lv)?.len(), None);
                let members = order.iter().map(|r| sort.members(*lv, *r as usize, &kept));
                let places = members.zip(0u32..).collect();
                Some((kept, places))
            })
            .collect();
        sort.whole = known.unwrap_or_default();
        sort
    }

    /// What tells apart row `row` of level `lv` on `fields`.
    fn members(&self, lv: Lv, row: usize, fields: &[usize]) -> Vec<u64> {
        let member = |f: &usize| self.m.words.member(self.m.held(lv, row, *f));
        fields.iter().map(member).collect()
    }

    /// The order of the `len` rows of level `lv` (each at its place of `places` when they are not all
    /// their own): by the places of the members above them and their own, then by the grouping fields;
    /// without such a place, by their own values.
    fn order(&self, lv: Lv, len: usize, places: Option<&Vec<u32>>) -> Vec<u32> {
        let m = self.m;
        let ranks = |f: usize| -> Vec<u32> {
            let held: Vec<Cell> = (0..len).map(|i| m.sorted(lv, placed(places, i), f)).collect();
            m.words.ranks(&held, m.lang, Blanks::First)
        };
        let kept = m.kept(lv);
        let mut keys: Vec<(Vec<u32>, bool)> = Vec::new();
        for (fields, place) in &self.whole {
            if fields.iter().all(|f| kept.contains(f)) {
                let of = |i: usize| place.get(&self.members(lv, placed(places, i), fields)).copied();
                keys.push(((0..len).map(|i| of(i).unwrap_or(u32::MAX)).collect(), false));
            }
        }
        if keys.is_empty() {
            keys.extend(self.spec.iter().map(|(f, desc)| (ranks(*f), *desc)));
        } else {
            keys.extend(self.grouped.iter().map(|f| (ranks(*f), false)));
        }
        let mut order: Vec<u32> = (0..place(len)).collect();
        order.sort_by(|a, b| {
            let by = |(ranks, desc): &(Vec<u32>, bool)| {
                let o = ranks.get(*a as usize).cmp(&ranks.get(*b as usize));
                if *desc { o.reverse() } else { o }
            };
            keys.iter().map(by).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
        });
        order
    }
}

/// Adds the visual calculations of `sp` to `d` (the data of `sp.base`, evaluated as `v`, whose
/// grouping fields are `is_group`) and to its rows kept in `every`, and flags the hidden fields'
/// columns; `filters`, those its totals are evaluated under, or why they are not. Whether the rows of `every` are in another order than those written in `d`.
pub(super) fn apply(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    sp: &Split,
    is_group: &[bool],
    filters: Result<&[Item], String>,
    d: &mut Value,
    mut every: Option<&mut Every>,
) -> bool {
    let base_width = sp.base.fields.len();
    let aligned = v.fields.len() == base_width && is_group.len() >= base_width;
    // the axes, by role
    let mut m = Matrix {
        lang: ctx.text_order(),
        texts: crate::datasrc::relationship_keys(ctx.model),
        names: sp.names.clone(),
        types: vec![None; sp.map.len()],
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
        let types = general::field_types(ctx, &fields, filters.as_ref().copied().unwrap_or_default());
        // (a share of a Currency value is no Currency value)
        let ratio = |i: usize| v.fields.get(i).is_some_and(|b| b.show_as.is_some());
        let type_of = |i: usize| match ratio(i) {
            true => Some(DataType::Double),
            false => types.get(i).copied().flatten(),
        };
        m.types = sp.map.iter().map(|b| b.and_then(type_of)).collect();
        let axis: Vec<usize> = m.rows.iter().chain(&m.cols).chain(&m.pages).copied().collect();
        for full in axis {
            let Some(bi) = sp.map.get(full).copied().flatten() else {
                continue;
            };
            let Some(FieldRef::Column { table, column }) = sp.base.fields.get(bi).map(|b| &b.field) else {
                continue;
            };
            if let Some(pairs) = super::sort_by_pairs(ctx, table, column) {
                let pairs: Vec<(Cell, Cell)> = pairs
                    .iter()
                    .map(|(value, by)| (m.words.cell(&V::of_cell(value)), m.words.cell(&V::of_cell(by))))
                    .collect();
                m.words.classify(&m.texts);
                let map = pairs.iter().map(|(value, by)| (m.words.member(*value), *by));
                m.sort_keys.insert(full, map.collect());
            }
        }
    }
    // a table's columns are one level of its rows (Desktop sends them as one group)
    m.one_row_level = v.visual_type.as_deref() == Some("tableEx");
    // the visual's own sort by its grouping fields orders the walks without ORDERBY
    let on_axis: Vec<usize> = m.rows.iter().chain(&m.cols).chain(&m.pages).copied().collect();
    m.visual_sort = super::sort_spec(v, &super::projections(v))
        .into_iter()
        .filter_map(|(f, desc)| Some((sp.map.iter().position(|b| *b == Some(f))?, desc)))
        .filter(|(f, _)| on_axis.contains(f))
        .collect();
    let (n, c, p) = (m.depth(Ax::Rows), m.depth(Ax::Cols), m.depth(Ax::Pages));
    let rows_of = |m: &Matrix, x: Option<&Value>| -> Vec<Vec<V>> {
        x.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .map(|r| full_row(sp, &m.types, r))
            .collect()
    };
    // the levels the data holds; the leaves are every row of the visual, those past its row limit
    // too (Learn lists data limits among the features visual calculations do not support, so
    // calculations walk the whole axis). The place of each row of a level kept as columns, when two
    // of them are one
    let columns: Vec<(usize, usize)> = sp
        .map
        .iter()
        .enumerate()
        .filter_map(|(full, b)| Some(((*b)?, full)))
        .collect();
    let width = sp.map.len();
    let leaves = (n, c, p);
    let mut held = 0usize;
    let mut leaf_places = None;
    let mut level_places: Vec<Option<Vec<u32>>> = Vec::new();
    let levels: Vec<Lv> = d
        .get("subtotals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| {
            let of = |k: &str| {
                l.get(k)
                    .and_then(Value::as_u64)
                    .map_or(0, |x| usize::try_from(x).unwrap_or(usize::MAX))
            };
            (of("rows").min(n), of("columns").min(c), p)
        })
        .collect();
    if !sp.calcs.is_empty() {
        match every.as_deref() {
            Some(e) => {
                held = e.main.rows.len();
                leaf_places = m.add_every(leaves, &e.main.rows, &columns, width);
            }
            None => {
                let rows = rows_of(&m, d.get("rows"));
                held = rows.len();
                leaf_places = m.add(leaves, rows);
            }
        }
        if let Some(t) = d.get("totals").and_then(Value::as_array) {
            let row = exact_total(ctx, v, sp, &filters, full_row(sp, &m.types, t));
            m.add((0, 0, p), vec![row]);
        }
        for (i, lv) in levels.iter().enumerate() {
            let kept = every
                .as_deref()
                .and_then(|e| e.levels.get(i))
                .and_then(Option::as_ref);
            level_places.push(match kept {
                Some(part) => m.add_every(*lv, &part.rows, &columns, width),
                None => {
                    let mut rows = rows_of(&m, d.pointer(&format!("/subtotals/{i}/data")));
                    if m.kept(*lv).is_empty() {
                        rows = rows
                            .into_iter()
                            .map(|r| exact_total(ctx, v, sp, &filters, r))
                            .collect();
                    }
                    m.add(*lv, rows)
                }
            });
        }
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
    // those whose members a sort by a calculation orders whole
    let sorted = aligned && sorted_by_calculation(sp);
    let mut unread: Option<String> = None;
    let whole: Vec<Lv> = match sorted && super::axis_order::applies(&sp.full) {
        true if super::is_matrix(&sp.full) => (1..=n).map(|i| (i, 0, 0)).collect(),
        true => vec![(n, 0, 0)],
        false => Vec::new(),
    };
    if aligned && (nav || !whole.is_empty()) {
        // with the levels across the small multiples (COLLAPSE along ROWPAGES, LOOKUPWITHTOTALS)
        let mut wanted: Vec<Lv> = match nav {
            true => (0..=n)
                .flat_map(|i| (0..=c).flat_map(move |j| (0..=p).map(move |k| (i, j, k))))
                .collect(),
            false => Vec::new(),
        };
        if wanted.len() > MAX_LEVELS {
            notes.push(format!(
                "more than {MAX_LEVELS} levels: the visual matrix is not navigated"
            ));
            wanted.clear();
        }
        wanted.extend(&whole);
        if !wanted.is_empty() {
            let base_of = |full: usize| sp.map.get(full).copied().flatten();
            for lv in wanted {
                if m.levels.contains_key(&lv) {
                    continue;
                }
                let kept: Vec<usize> = m.kept(lv).into_iter().filter_map(base_of).collect();
                let made = match &filters {
                    Ok(filters) => show::totals_at(ctx, v, is_group, filters, &kept),
                    Err(why) => super::unsupported(why.as_str()),
                };
                match made {
                    Ok(rows) => {
                        let rows: Vec<Vec<V>> = rows
                            .iter()
                            .map(|r| {
                                let of = |b: &Option<usize>| b.and_then(|i| r.get(i));
                                let fields = sp.map.iter().zip(&m.types);
                                fields
                                    .map(|(b, ty)| of(b).map_or(V::Blank, |o| of_out(o, *ty)))
                                    .collect()
                            })
                            .collect();
                        m.add(lv, rows);
                    }
                    Err(f) => {
                        let r = f.reason();
                        if whole.iter().any(|l| !m.levels.contains_key(l)) {
                            ctx.st.note_lack(Lacks::Order, r.as_str());
                        }
                        let why = format!("level {lv:?} of the visual matrix could not be evaluated: {r}");
                        // (a calculation that goes to a level that is not there gives another value)
                        unread = nav.then(|| why.clone());
                        notes.push(why);
                        break;
                    }
                }
            }
        }
    }
    if aligned && !sp.calcs.is_empty() && !densify(&mut m, whole_rows()) {
        notes.push(format!(
            "more than {} cells: the visual matrix is not densified (calculations skip the \
             member combinations without data)",
            whole_rows()
        ));
    }
    let (mut results, cell_errors) = if aligned {
        calculated::with_evaluator(ctx, |e| evaluate(&mut m, &sp.calcs, e))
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
    if let Some(why) = unread {
        let computed = results.iter_mut().filter(|r| r.is_ok());
        computed.for_each(|r| *r = Err(why.clone()));
    }

    // the data: columns, rows, total row, subtotals; then the indices that follow columns
    let Some(o) = d.as_object_mut() else { return false };
    let ok = o.get("status").and_then(Value::as_str) == Some("ok");
    if !ok {
        return false;
    }
    let mut moved = false;
    let mut past = vec![false; sp.map.len()];
    if !sp.calcs.is_empty() {
        for (i, r) in o
            .get_mut("rows")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let at = placed(leaf_places.as_ref(), i);
            insert_cells(r, sp, &m, (leaves, at), &results, &mut past);
        }
        if let Some(t) = o.get_mut("totals") {
            insert_cells(t, sp, &m, ((0, 0, p), 0), &results, &mut past);
        }
        for ((l, lv), places) in o
            .get_mut("subtotals")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .zip(&levels)
            .zip(&level_places)
        {
            for (i, row) in l
                .get_mut("data")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .enumerate()
            {
                insert_cells(
                    row,
                    sp,
                    &m,
                    (*lv, placed(places.as_ref(), i)),
                    &results,
                    &mut past,
                );
            }
        }
        if let Some(e) = &mut every {
            insert_columns(&mut e.main.rows, sp, &m, leaves, leaf_places.as_ref(), &results);
            for ((part, lv), places) in e.levels.iter_mut().zip(&levels).zip(&level_places) {
                if let Some(p) = part {
                    insert_columns(&mut p.rows, sp, &m, *lv, places.as_ref(), &results);
                }
            }
            for (_, c) in sp.in_order() {
                let mut kept = std::iter::once(&e.main).chain(e.levels.iter().flatten());
                let large = kept.any(|p| p.rows.field(c.at).is_some_and(|f| p.rows.past_currency(f)));
                if let Some(p) = past.get_mut(c.at).filter(|_| large) {
                    *p = true;
                }
            }
            // (what is estimated along a line of dates is written by row)
            let estimated = ["anomalies", "forecast"].iter().any(|k| o.contains_key(*k));
            moved = sorted && !estimated;
            if moved {
                let sort = Sort::of(sp, &m, &whole);
                let order = sort.order(leaves, e.main.rows.len(), leaf_places.as_ref());
                e.main.rows.reorder(&order);
                let written = o.get_mut("subtotals").and_then(Value::as_array_mut);
                let mut written = written.into_iter().flatten();
                for (i, (lv, places)) in levels.iter().zip(&level_places).enumerate() {
                    if let Some(Some(part)) = e.levels.get_mut(i) {
                        let order = sort.order(*lv, part.rows.len(), places.as_ref());
                        part.rows.reorder(&order);
                    }
                    if let Some(rows) = written
                        .next()
                        .and_then(|l| l.get_mut("data"))
                        .and_then(Value::as_array_mut)
                    {
                        let order = sort.order(*lv, rows.len(), places.as_ref());
                        let row = |r: &u32| rows.get_mut(*r as usize).map(Value::take);
                        *rows = order.iter().filter_map(row).collect();
                    }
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
    for l in o
        .get_mut("subtotals")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        for e in l
            .get_mut("error_bars")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(x) = e.get("column").and_then(Value::as_u64) {
                e["column"] = json!(new_index(x as usize));
            }
        }
    }
    let mut info: Vec<Value> = Vec::new();
    if let Some(cols) = o.get_mut("columns").and_then(Value::as_array_mut) {
        for (k, calc) in sp.in_order() {
            let ty = match results.get(k) {
                Some(Ok(())) => m.data_type(calc.at),
                _ => "double",
            };
            let mut col = Map::new();
            col.insert("name".into(), json!(calc.name));
            col.insert(
                "role".into(),
                json!(sp.roles.get(calc.at).cloned().unwrap_or_default()),
            );
            col.insert("kind".into(), json!("visual_calculation"));
            col.insert("data_type".into(), json!(ty));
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
        // (what is said of an amount past a Currency is of the fields shown)
        let hidden = |i: usize| sp.hidden.get(i) == Some(&true);
        for (i, _) in past.iter().enumerate().filter(|(i, p)| **p && !hidden(*i)) {
            let name = cols.get(i).and_then(|c| c.get("name")).and_then(Value::as_str);
            ctx.st.note_past(name.unwrap_or_default());
        }
        ctx.st.past_currency.retain(|n| {
            let named = |c: &Value| c.get("name").and_then(Value::as_str) == Some(n);
            cols.iter().enumerate().any(|(i, c)| named(c) && !hidden(i))
        });
        for (i, h) in sp.hidden.iter().enumerate() {
            if *h && let Some(col) = cols.get_mut(i).and_then(Value::as_object_mut) {
                col.insert("hidden".into(), json!(true));
            }
        }
    }
    if !info.is_empty() {
        o.insert("visual_calculations".into(), Value::Array(info));
    }
    if let Some(why) = notes.first() {
        ctx.st.note_lack(Lacks::Calculations, why.as_str());
        o.insert("visual_calculations_notes".into(), json!(notes));
    }
    if let Some(e) = error {
        o.insert("error".into(), e);
    }
    moved
}

#[path = "preview_viscalc_shape.rs"]
pub(super) mod shape;

#[cfg(test)]
#[path = "preview_viscalc_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "preview_viscalc_whole_tests.rs"]
mod whole_tests;

#[cfg(test)]
#[path = "preview_viscalc_types_tests.rs"]
mod types_tests;
