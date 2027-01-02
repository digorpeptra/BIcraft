//! Table functions of the preview evaluator ([`super`]): `ADDCOLUMNS`, `SELECTCOLUMNS`,
//! `SUMMARIZE` (with `ROLLUP` and `ISSUBTOTAL`), `SUMMARIZECOLUMNS`, `GENERATESERIES`,
//! `GENERATE`/`GENERATEALL`, `CROSSJOIN`, `TOPN`, `UNION`, `INTERSECT`, `EXCEPT`, `DISTINCT` and
//! `VALUES` of a table, `CALENDAR`, `CALENDARAUTO`, `ROW` and `DATATABLE`.
//!
//! DAX semantics kept:
//! - Columns keep the lineage of the model column they come from (`SELECTCOLUMNS` of a column,
//!   group-by columns, `UNION` when every table agrees), so a result used as a filter filters
//!   those columns; computed columns have no lineage and filter nothing.
//! - The expressions of `ADDCOLUMNS`, `SELECTCOLUMNS`, `GENERATE` and `TOPN` are evaluated in a row
//!   context over the table's rows; a measure or `CALCULATE` in them turns it into a filter
//!   context (context transition).
//! - `SUMMARIZE` evaluates its expressions with the rows of the group as a filter of the
//!   summarized table (its expanded table for a model table); `ROLLUP` adds the subtotal rows,
//!   with blank in the rolled-up columns. `ISSUBTOTAL` reads the innermost `SUMMARIZE` group
//!   binding its column and is an error anywhere else (the engine, 2026-12-02).
//! - `SUMMARIZECOLUMNS` is evaluated like a visual's query: existing combinations of the
//!   group-by columns of each table under the filter tables, crossed between tables, without the
//!   rows whose expressions are all blank. `ROLLUPADDISSUBTOTAL([grandFilter,] group, "name"
//!   [, levelFilter] …)` adds the levels with the last groups rolled up (blank) and a boolean
//!   `name` column after each group, TRUE on them; a group is a column or a `ROLLUPGROUP` of
//!   columns; the grand filter applies where every group is rolled up, a level filter where its
//!   group is the last one kept.
//! - `VALUES(table)` and `ALL(table)` include the table's virtual blank row when some related row
//!   has no match; `DISTINCT(table)` does not.

use bicraft_model::NameCase;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;

use super::super::Fail;
use super::{
    Bind, ColId, Engine, Env, FCtx, RowB, Scope, TCol, Tab, V, arg, big_whole, currency, dax_error,
    days_in_month, need, num, order_vals, serial, text_of, truth, unsupported, ymd,
};

/// Most rows a table function builds.
const MAX_TABLE_ROWS: usize = 2_000_000;

#[cfg(test)]
thread_local! {
    /// Tests lower the cap of a table's rows, so small tables go past it.
    static TABLE_ROWS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Most subtotal levels `SUMMARIZECOLUMNS` builds for its `ROLLUPADDISSUBTOTAL` arguments.
const MAX_ROLLUP_LEVELS: usize = 1024;
/// Deepest nesting of an expression followed to guess its type, each measure's apart, the definitions of the variables it
/// reads one in another.
const MAX_TYPE_DEPTH: usize = 128;
/// Most parts of an expression read for its type, each measure's apart, some of them several times.
const MAX_TYPE_STEPS: u32 = 20_000;

/// How far the type of a chain is told ([`Engine::chain_type`]).
#[derive(Default)]
pub(super) struct ChainType {
    /// The operands read.
    operands: usize,
    /// The type of their value; `None`: not known.
    ty: Option<DataType>,
}

/// The variables of `env` that hold a decimal number.
fn decimals(env: &Env) -> Vec<String> {
    let last = |n: &String| env.iter().rev().find(|(m, _)| m == n);
    let decimal = |n: &String| matches!(last(n), Some((_, Bind::D(_))));
    let names = env.iter().filter(|(_, b)| matches!(b, Bind::D(_)));
    names.map(|(n, _)| n).filter(|n| decimal(n)).cloned().collect()
}

/// A type as far as Currency rules care.
pub(super) fn number_kind(t: DataType) -> currency::Kind {
    match t {
        DataType::Int64 | DataType::Boolean => currency::Kind::Int,
        DataType::Decimal => currency::Kind::Currency,
        DataType::DateTime => currency::Kind::Date,
        _ => currency::Kind::Real,
    }
}

/// The columns the row contexts `rc` give values to, the innermost first.
fn row_scope(rc: &[RowB]) -> Vec<TCol> {
    let mut scope: Vec<TCol> = Vec::new();
    for b in rc.iter().rev() {
        if let RowB::Tuple { cols, .. } = b {
            scope.extend(cols.iter().cloned());
        }
    }
    scope
}

/// A `ROLLUPADDISSUBTOTAL` of `SUMMARIZECOLUMNS`.
pub(super) struct Rollup<'e> {
    /// Applies to the rows where every group of it is rolled up.
    pub(super) grand: Option<&'e Expr>,
    pub(super) pairs: Vec<RollupPair<'e>>,
}

/// One group of a `ROLLUPADDISSUBTOTAL`: its positions among the group-by columns (several for
/// a `ROLLUPGROUP`), the name of its flag column, the filter of the rows where it is not
/// rolled up.
pub(super) struct RollupPair<'e> {
    pub(super) at: Vec<usize>,
    pub(super) name: String,
    pub(super) filter: Option<&'e Expr>,
}

/// The group-by columns a level rolls up, and its own filters.
pub(super) type RollupLevel<'e> = (Vec<usize>, Vec<&'e Expr>);

/// The levels of the subtotals `rollups`, the detail first: the group-by columns each rolls up, and its own filters.
pub(super) fn rollup_levels<'e>(rollups: &[Rollup<'e>]) -> Result<Vec<RollupLevel<'e>>, Fail> {
    let mut levels: Vec<RollupLevel> = vec![(Vec::new(), Vec::new())];
    for r in rollups {
        let mut next = Vec::new();
        for (rolled, extra) in &levels {
            for keep in (0..=r.pairs.len()).rev() {
                let mut l = rolled.clone();
                let mut x = extra.clone();
                for p in r.pairs.iter().skip(keep) {
                    l.extend(p.at.iter().copied());
                }
                match keep.checked_sub(1) {
                    Some(last) => x.extend(r.pairs.get(last).and_then(|p| p.filter)),
                    None => x.extend(r.grand),
                }
                next.push((l, x));
            }
        }
        if next.len() > MAX_ROLLUP_LEVELS {
            return unsupported(format!(
                "SUMMARIZECOLUMNS() with more than {MAX_ROLLUP_LEVELS} subtotal levels"
            ));
        }
        levels = next;
    }
    Ok(levels)
}

/// A group of `ROLLUPADDISSUBTOTAL`: a column or a `ROLLUPGROUP`.
fn is_group(e: &Expr) -> bool {
    match e {
        Expr::Column { .. } => true,
        Expr::Call { name, .. } => name.eq_ignore_ascii_case("ROLLUPGROUP"),
        _ => false,
    }
}

/// `(name, expression)` pairs from argument `from` on.
pub(super) fn pairs<'e>(
    args: &'e [Option<Expr>],
    from: usize,
    f: &str,
) -> Result<Vec<(String, &'e Expr)>, Fail> {
    let mut out = Vec::new();
    let mut i = from;
    while i < args.len() {
        let Some(Expr::Str { value, .. }) = arg(args, i) else {
            return unsupported(format!(
                "{f}() expects a column name (a string) as argument {}",
                i.saturating_add(1)
            ));
        };
        let e = need(args, i.saturating_add(1), f)?;
        out.push((value.clone(), e));
        i = i.saturating_add(2);
    }
    Ok(out)
}

/// DAX sort order: blank first, then numbers (and dates; NaN before the others), text (without
/// case, in the order of the model's language), booleans.
pub(super) fn sort_cmp(lang: TextOrder, a: &V, b: &V) -> Ordering {
    let rank = |v: &V| match v {
        V::Blank => 0,
        V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_) => 1,
        V::Text(_) => 2,
        V::Bool(_) => 3,
    };
    match rank(a).cmp(&rank(b)) {
        Ordering::Equal => order_vals(lang, a, b).unwrap_or(Ordering::Equal),
        o => o,
    }
}

/// Sorts row numbers by their order keys, in turn: `keys` gives each one's direction (descending)
/// and whether its texts sort as a stored column's do ([`TextOrder::compare`]) rather than as
/// [`sort_cmp`] orders them; `at(row, k)` the row's `k`-th key. Stable, each text's collation key
/// made once, and once for the rows that repeat it ([`super::places`]).
pub(super) fn sort_rows<'v>(
    lang: TextOrder,
    rows: &mut [usize],
    keys: &[(bool, bool)],
    at: &(dyn Fn(usize, usize) -> &'v V + Sync),
) {
    let blank: &'v V = &V::Blank;
    let of = |i: usize, k: usize| rows.get(i).map_or(blank, |r| at(*r, k));
    if let Some(order) = super::places::ordered(lang, rows.len(), keys, &of) {
        super::super::sort::arrange(rows, order);
        return;
    }
    let first = |column: &dyn Fn(usize, bool) -> Option<Ordering>| {
        keys.iter()
            .enumerate()
            .filter_map(|(k, (desc, stored))| column(k, *stored).map(|o| if *desc { o.reverse() } else { o }))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    };
    super::super::sort::sort_by_keys(
        rows,
        |r| {
            keys.iter()
                .enumerate()
                .map(|(k, (_, stored))| {
                    let v = at(*r, k);
                    Some(match v {
                        // equal to every number: no place among the others
                        V::Num(x) | V::Date(x) if x.is_nan() => return None,
                        V::Text(s) if *stored => (v, lang.sort_key(s)),
                        V::Text(s) => (v, lang.sort_key_without_case(s)),
                        _ => (v, Vec::new()),
                    })
                })
                .collect::<Option<Vec<(&V, Vec<u8>)>>>()
        },
        |a, b| {
            first(&|k, _| {
                Some(match (a.get(k)?, b.get(k)?) {
                    ((V::Text(_), x), (V::Text(_), y)) => x.cmp(y),
                    ((x, _), (y, _)) => sort_cmp(lang, x, y),
                })
            })
        },
        |a, b| {
            first(&|k, stored| {
                Some(match (at(*a, k), at(*b, k)) {
                    (V::Text(x), V::Text(y)) if stored => lang.compare(x, y),
                    (x, y) => sort_cmp(lang, x, y),
                })
            })
        },
    );
}

/// A date given as text (`YYYY-MM-DD`, optionally with ` hh:mm:ss` or `Thh:mm:ss`).
pub(super) fn parse_date_text(t: &str) -> Option<f64> {
    let t = t.trim();
    let (d, time) = match t.find(['T', ' ']) {
        Some(i) => (t.get(..i)?, t.get(i.saturating_add(1)..)),
        None => (t, None),
    };
    let mut p = d.split(['-', '/']);
    let y: i64 = p.next()?.parse().ok()?;
    let m: i64 = p.next()?.parse().ok()?;
    let dd: i64 = p.next()?.parse().ok()?;
    if p.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&dd) || !(1..=9999).contains(&y) {
        return None;
    }
    let mut x = serial(y, m, dd.min(days_in_month(y, m))) as f64;
    if let Some(time) = time.filter(|s| !s.is_empty()) {
        let mut q = time.split(':');
        let h: f64 = q.next()?.parse().ok()?;
        let mi: f64 = q.next().map_or(Some(0.0), |s| s.parse().ok())?;
        let se: f64 = q.next().map_or(Some(0.0), |s| s.parse().ok())?;
        x += (h * 3600.0 + mi * 60.0 + se) / 86_400.0;
    }
    Some(x)
}

/// The engine refuses `EXCEPT` and `INTERSECT` straight inside `NONVISUAL` (not under `FILTER` or `CALCULATETABLE`;
/// Desktop 2.160).
pub(super) fn not_a_set(e: &Expr) -> Result<(), Fail> {
    match e {
        Expr::Call { name: set, .. }
            if set.eq_ignore_ascii_case("EXCEPT") || set.eq_ignore_ascii_case("INTERSECT") =>
        {
            dax_error(format!(
                "{}() can only filter SUMMARIZECOLUMNS() directly, not inside NONVISUAL()",
                set.to_ascii_uppercase()
            ))
        }
        _ => Ok(()),
    }
}

/// The values of a row of a `DATATABLE` of `width` columns.
pub(super) fn datatable_items(r: &Expr, width: usize) -> Result<Vec<&Expr>, Fail> {
    let items: Vec<&Expr> = match r {
        Expr::Tuple { items, .. } => items.iter().collect(),
        Expr::TableCtor { rows: inner, .. } => inner.iter().collect(),
        other => vec![other],
    };
    if items.len() != width {
        return dax_error("DATATABLE(): a row does not have a value for each column");
    }
    Ok(items)
}

/// The value `v` in a column of a `DATATABLE` of the type `ty`.
pub(super) fn typed(ty: Option<DataType>, v: &V) -> Result<V, Fail> {
    Ok(if v.is_blank() {
        V::Blank
    } else {
        match ty {
            Some(DataType::Int64) => match big_whole(v) {
                Some(n) => V::whole(n),
                None => V::whole_of(num(v)?.unwrap_or(0.0).trunc()),
            },
            Some(DataType::Double) => V::Num(num(v)?.unwrap_or(0.0)),
            Some(DataType::String) => V::Text(text_of(v)),
            Some(DataType::Boolean) => V::Bool(truth(v)?),
            Some(DataType::Decimal) => match num(v)?.and_then(currency::from_f64) {
                Some(n) => V::Cur(n),
                None => return super::overflow(),
            },
            _ => match v {
                V::Text(t) => match parse_date_text(t) {
                    Some(x) => V::Date(x),
                    None => return dax_error(format!("DATATABLE(): `{t}` is not a date")),
                },
                other => V::Date(num(other)?.unwrap_or(0.0)),
            },
        }
    })
}

/// The bounds and the increment (positive) of a `GENERATESERIES` as whole numbers, when they are
/// and a double may not hold one of them.
fn whole_series(of: [&V; 3], real: [bool; 3]) -> Option<[i128; 3]> {
    if !of.iter().any(|v| matches!(v, V::Whole(_))) {
        return None;
    }
    let mut out = [0; 3];
    for ((v, real), slot) in of.iter().zip(real).zip(&mut out) {
        *slot = i128::from(v.as_whole()?);
        if real && !matches!(v, V::Whole(_)) {
            return None;
        }
    }
    Some(out)
}

impl Engine<'_, '_> {
    /// `CALENDARAUTO`, the year ending with the month `end_month`.
    pub(super) fn calendar_auto(&mut self, end_month: i64) -> Result<Tab, Fail> {
        let Some((lo, hi)) = self.model_date_range()? else {
            return Ok(Tab::tuples(
                vec![TCol::named("Date", Some(DataType::DateTime))],
                Vec::new(),
            ));
        };
        let fiscal = |x: i64, last: bool| -> i64 {
            let (y, m, _) = ymd(x);
            if end_month == 12 {
                return if last { serial(y, 12, 31) } else { serial(y, 1, 1) };
            }
            // the fiscal year ending in `end_month` of year `fy`
            let fy = if m > end_month { y + 1 } else { y };
            if last {
                serial(fy, end_month, days_in_month(fy, end_month))
            } else {
                serial(fy - 1, end_month + 1, 1)
            }
        };
        self.calendar(fiscal(lo, false), fiscal(hi, true))
    }

    /// Two columns with one name are an error (two lineage columns of different tables may share
    /// a name).
    pub(super) fn check_names(&self, cols: &[TCol], f: &str) -> Result<(), Fail> {
        let mut seen: HashMap<String, Option<usize>> = HashMap::new();
        for c in cols {
            let name = self.tcol_name(c).to_lowercase();
            let table = match (&c.name, c.lin) {
                (None, Some(l)) => self.cols.get(l).map(|i| i.table),
                _ => None,
            };
            if let Some(prev) = seen.insert(name, table)
                && (prev.is_none() || table.is_none() || prev == table)
            {
                return dax_error(format!(
                    "{f}(): the result has two columns named `{}`",
                    self.tcol_name(c)
                ));
            }
        }
        Ok(())
    }

    pub(super) fn col_type(&self, c: ColId) -> Option<DataType> {
        if let Some(t) = self.col_types.get(&c) {
            return Some(*t);
        }
        let info = self.cols.get(c)?;
        let t = self.tabs.get(info.table)?;
        let mt = self.model.tables.iter().find(|x| x.name == t.name)?;
        mt.columns
            .iter()
            .find(|x| x.name == info.name)
            .map(|x| x.data_type)
    }

    /// The lineage of `e` when it is a column of the table whose columns are `tcols`.
    pub(super) fn lineage_in(&mut self, e: &Expr, tcols: &[TCol]) -> Option<ColId> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        match table {
            Some(t) => {
                let c = self.col_id(t, name)?;
                tcols.iter().any(|x| x.lin == Some(c)).then_some(c)
            }
            None => tcols
                .iter()
                .find(|x| self.tcol_name(x).same_name(name))
                .and_then(|x| x.lin),
        }
    }

    /// The arguments of a `ROLLUPADDISSUBTOTAL` in `SUMMARIZECOLUMNS`: `[grand total filter,]`
    /// then groups (a column or a `ROLLUPGROUP` of columns, added to `groups`), each followed by
    /// its flag column's name and an optional level filter.
    pub(super) fn rollup_arg<'e>(
        &mut self,
        ra: &'e [Option<Expr>],
        groups: &mut Vec<ColId>,
        s: &Scope,
    ) -> Result<Rollup<'e>, Fail> {
        let f = "ROLLUPADDISSUBTOTAL";
        let mut out = Rollup {
            grand: None,
            pairs: Vec::new(),
        };
        let mut k = 0usize;
        if let Some(first) = arg(ra, 0)
            && !is_group(first)
        {
            if !self.is_table_expr(first, s.env) {
                return dax_error(format!("{f}(): expected a group-by column or a filter table"));
            }
            out.grand = Some(first);
            k = 1;
        }
        while let Some(g) = arg(ra, k) {
            let cols: Vec<&Expr> = match g {
                Expr::Column { .. } => vec![g],
                Expr::Call { name, args: ga, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                    ga.iter().flatten().collect()
                }
                _ => return dax_error(format!("{f}(): expected a group-by column or ROLLUPGROUP()")),
            };
            if cols.is_empty() {
                return dax_error("ROLLUPGROUP() needs a column");
            }
            let mut at = Vec::with_capacity(cols.len());
            for c in cols {
                let Expr::Column { .. } = c else {
                    return dax_error("ROLLUPGROUP(): expected columns");
                };
                let c = self.col_arg(c, &[], f)?;
                if groups.contains(&c) {
                    return dax_error("SUMMARIZECOLUMNS(): a group-by column is given twice");
                }
                at.push(groups.len());
                groups.push(c);
            }
            let Some(Expr::Str { value, .. }) = arg(ra, k.saturating_add(1)) else {
                return dax_error(format!(
                    "{f}(): each group-by column is followed by the name of its subtotal column"
                ));
            };
            k = k.saturating_add(2);
            let filter = match arg(ra, k) {
                Some(x) if !is_group(x) => {
                    if !self.is_table_expr(x, s.env) {
                        return dax_error(format!("{f}(): expected a group-by column or a filter table"));
                    }
                    k = k.saturating_add(1);
                    Some(x)
                }
                _ => None,
            };
            out.pairs.push(RollupPair {
                at,
                name: value.clone(),
                filter,
            });
        }
        if out.pairs.is_empty() {
            return dax_error(format!(
                "{f}() needs a group-by column and the name of its subtotal column"
            ));
        }
        Ok(out)
    }

    /// `GENERATESERIES` between two values by a step; `real`: which of them are no whole numbers by their
    /// expressions; `int`: all are.
    pub(super) fn series(&mut self, [a, b, st]: [&V; 3], real: [bool; 3], int: bool) -> Result<Tab, Fail> {
        let f = "GENERATESERIES";
        if a.is_blank() || b.is_blank() || st.is_blank() {
            return dax_error("GENERATESERIES(): a blank argument");
        }
        if [a, b, st].iter().any(|v| matches!(v, V::Bool(_))) {
            return dax_error("GENERATESERIES(): True/False where it takes a number or a date and time");
        }
        let (Some(x0), Some(x1), Some(dx)) = (num(a)?, num(b)?, num(st)?) else {
            return dax_error("GENERATESERIES(): a blank argument");
        };
        if dx.partial_cmp(&0.0) != Some(Ordering::Greater)
            || !x0.is_finite()
            || !x1.is_finite()
            || !dx.is_finite()
        {
            return dax_error("GENERATESERIES(): the increment must be a positive number");
        }
        let date = matches!(a, V::Date(_)) || matches!(b, V::Date(_));
        let cur = !date && [a, b, st].iter().any(|v| v.is_amount());
        let mut vals = Vec::new();
        // whole numbers a double may not hold are counted as such
        if let Some([from, to, step]) = whole_series([a, b, st], real) {
            let rows = to.saturating_sub(from).checked_div(step).unwrap_or(0);
            if rows >= MAX_TABLE_ROWS as i128 {
                return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
            }
            self.tick(usize::try_from(rows).unwrap_or(0))?;
            let mut x = from;
            while x <= to {
                vals.push(vec![V::whole_result(x)]);
                x = x.saturating_add(step);
            }
            return Ok(Tab::tuples(
                vec![TCol::named("Value", Some(DataType::Int64))],
                vals,
            ));
        }
        // so are Currency amounts, in ten thousandths: 1.0, 1.1, 1.2 and 1.3 are up to 1.3
        if cur {
            let units = |x: f64| currency::from_f64(x).map_or_else(super::overflow, Ok);
            let (from, to, step) = (units(x0)?, units(x1)?, units(dx)?);
            if step == 0 {
                return dax_error("GENERATESERIES(): the increment must be a positive number");
            }
            let rows = i128::from(to)
                .saturating_sub(from.into())
                .checked_div(step.into());
            let rows = rows.unwrap_or(0);
            if rows >= MAX_TABLE_ROWS as i128 {
                return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
            }
            self.tick(usize::try_from(rows).unwrap_or(0))?;
            let mut x = Some(from).filter(|x| *x <= to);
            while let Some(at) = x {
                vals.push(vec![V::Cur(at)]);
                x = at.checked_add(step).filter(|x| *x <= to);
            }
            return Ok(Tab::tuples(
                vec![TCol::named("Value", Some(DataType::Decimal))],
                vals,
            ));
        }
        if x1 >= x0 {
            let span = ((x1 - x0) / dx).floor();
            if span >= MAX_TABLE_ROWS as f64 {
                return unsupported(format!("{f}() builds more than {MAX_TABLE_ROWS} rows"));
            }
            let n = span as usize;
            self.tick(n)?;
            // The engine adds the increment step by step (0.1 three times is 0.30000000000000004).
            let mut x = x0;
            for _ in 0..=n.saturating_add(1) {
                if x > x1 {
                    break;
                }
                vals.push(vec![if date { V::Date(x) } else { V::Num(x) }]);
                x += dx;
            }
        }
        let ty = if date {
            Some(DataType::DateTime)
        } else {
            Some(if int { DataType::Int64 } else { DataType::Double })
        };
        Ok(Tab::tuples(vec![TCol::named("Value", ty)], vals))
    }

    /// One `Date` column of the days `lo..=hi`.
    pub(super) fn calendar(&mut self, lo: i64, hi: i64) -> Result<Tab, Fail> {
        if lo > hi {
            return dax_error("CALENDAR(): the start date is after the end date");
        }
        let n = usize::try_from(hi.saturating_sub(lo)).unwrap_or(usize::MAX);
        if n >= MAX_TABLE_ROWS {
            return unsupported(format!("a calendar of more than {MAX_TABLE_ROWS} days"));
        }
        self.tick(n)?;
        let rows = (lo..=hi).map(|d| vec![V::Date(d as f64)]).collect();
        Ok(Tab::tuples(
            vec![TCol::named("Date", Some(DataType::DateTime))],
            rows,
        ))
    }

    /// First and last day over the date columns of the model's data tables (not calculated
    /// tables or calculated columns), as `CALENDARAUTO` reads them.
    fn model_date_range(&mut self) -> Result<Option<(i64, i64)>, Fail> {
        let model = self.model;
        let mut found: Vec<ColId> = Vec::new();
        for t in &model.tables {
            if t.partitions
                .iter()
                .any(|p| p.source_type.eq_ignore_ascii_case("calculated"))
            {
                continue;
            }
            for c in &t.columns {
                if c.expression.is_none()
                    && c.data_type == DataType::DateTime
                    && let Some(id) = self.col_id(&t.name, &c.name)
                {
                    found.push(id);
                }
            }
        }
        let mut range: Option<(i64, i64)> = None;
        for c in found {
            let d = self.all_dates(c)?;
            if let (Some(first), Some(last)) = (d.first(), d.last()) {
                range = Some(match range {
                    None => (first.0, last.0),
                    Some((a, b)) => (a.min(first.0), b.max(last.0)),
                });
            }
        }
        Ok(range)
    }

    /// The columns of a `DATATABLE` and its rows as they are written.
    pub(super) fn datatable_cols<'e>(
        &mut self,
        args: &'e [Option<Expr>],
    ) -> Result<(Vec<TCol>, &'e [Expr]), Fail> {
        let f = "DATATABLE";
        let Some(Expr::TableCtor { rows, .. }) = args.last().and_then(Option::as_ref) else {
            return unsupported("DATATABLE() without its rows");
        };
        let mut cols = Vec::new();
        let mut i = 0usize;
        while i.saturating_add(1) < args.len() {
            let Some(Expr::Str { value, .. }) = arg(args, i) else {
                return unsupported("DATATABLE() column name");
            };
            let ty = match arg(args, i.saturating_add(1)).and_then(super::keyword).as_deref() {
                Some("INTEGER") => DataType::Int64,
                Some("DOUBLE") => DataType::Double,
                Some("STRING") => DataType::String,
                Some("BOOLEAN") => DataType::Boolean,
                Some("CURRENCY") => DataType::Decimal,
                Some("DATETIME") => DataType::DateTime,
                _ => return unsupported("DATATABLE() column type"),
            };
            cols.push(TCol::named(value.clone(), Some(ty)));
            i = i.saturating_add(2);
        }
        self.check_names(&cols, f)?;
        Ok((cols, rows))
    }

    /// Whether the value of `e` is a whole number, by its type in the row contexts `rc`; `None`: its
    /// type is not known.
    pub(super) fn is_whole(
        &mut self,
        e: &Expr,
        (rc, fc): (&[RowB], Option<&FCtx>),
        env: &Env,
    ) -> Option<bool> {
        // (a value of two number types: the engine's type for it was not seen)
        let t = self.typing(env, false, (rc, fc), |eng| eng.type_in(e, &row_scope(rc)));
        t.map(|t| number_kind(t) == currency::Kind::Int)
    }

    /// The type of the value of `e`, as far as Currency rules care, in the row contexts `rc` with
    /// the variables `env`; `None`: not known. `fc`: the filter context, which says the calculation
    /// items its measures are under (`None`: under none).
    pub(super) fn kind_in(
        &mut self,
        e: &Expr,
        (rc, fc): (&[RowB], Option<&FCtx>),
        env: &Env,
    ) -> Option<currency::Kind> {
        self.type_among(e, (rc, fc), env).map(number_kind)
    }

    /// The type that [`Engine::kind_in`] tells the kind of.
    pub(super) fn type_among(
        &mut self,
        e: &Expr,
        (rc, fc): (&[RowB], Option<&FCtx>),
        env: &Env,
    ) -> Option<DataType> {
        self.typing(env, true, (rc, fc), |eng| eng.type_in(e, &row_scope(rc)))
    }

    /// [`Engine::kind_in`] of the first `n` operands of a chain, joined by its operators.
    pub(super) fn kind_of_chain(
        &mut self,
        (ops, operands): (&[&'static str], &[Expr]),
        n: usize,
        known: &mut ChainType,
        (rc, fc): (&[RowB], Option<&FCtx>),
        env: &Env,
    ) -> Option<currency::Kind> {
        let t = self.typing(env, true, (rc, fc), |eng| {
            eng.scoped(row_scope(rc), |eng| eng.chain_type(ops, operands, n, known, 0))
        });
        t.map(number_kind)
    }

    /// [`Engine::kind_of_chain`] in the scope of the types noted.
    pub(super) fn kind_before(
        &mut self,
        ops: &[&'static str],
        operands: &[Expr],
        n: usize,
        known: &mut ChainType,
    ) -> Option<currency::Kind> {
        self.typing(&Env::new(), true, (&[], None), |eng| {
            eng.chain_type(ops, operands, n, known, 0)
        })
        .map(number_kind)
    }

    /// The type `f` tells among the variables `env`; `branches`: for arithmetic, where a decimal number
    /// among the results of an `IF` makes it one. The measures it reads are in `fc`, over the rows `rc`.
    pub(super) fn typing(
        &mut self,
        env: &Env,
        branches: bool,
        (rc, fc): (&[RowB], Option<&FCtx>),
        f: impl FnOnce(&mut Self) -> Option<DataType>,
    ) -> Option<DataType> {
        let items = match fc {
            Some(fc) if !self.groups.is_empty() => self.type_items(fc, rc),
            _ => super::calc::TypeItems::default(),
        };
        self.typing_under(items, env, branches, f)
    }

    /// [`Self::typing`] with the measures under `items`.
    pub(super) fn typing_under(
        &mut self,
        items: super::calc::TypeItems,
        env: &Env,
        branches: bool,
        f: impl FnOnce(&mut Self) -> Option<DataType>,
    ) -> Option<DataType> {
        let names = std::mem::replace(&mut self.type_decimals, decimals(env));
        let outer = std::mem::replace(&mut self.type_branches, branches);
        let told = std::mem::take(&mut self.var_types);
        let items = std::mem::replace(&mut self.under_items, items);
        let t = f(self);
        self.under_items = items;
        self.type_decimals = names;
        self.type_branches = outer;
        self.var_types = told;
        t
    }

    /// `f` with `[Name]` read as a column of a table with columns `scope`.
    fn scoped<R>(&mut self, scope: Vec<TCol>, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = std::mem::replace(&mut self.type_scope, scope);
        let told = std::mem::take(&mut self.var_types);
        let r = f(self);
        self.type_scope = saved;
        self.var_types = told;
        r
    }

    /// The type of a value that is one of `results`, for [`Engine::typing`]: a decimal number when one
    /// of them is (docs/formats/dax-functions.md, "Currency arithmetic"), an amount when whole numbers are the others
    /// (Desktop 2.161.851.0), else the type of all.
    fn branch_type(&mut self, results: &[&Expr], depth: usize) -> Option<DataType> {
        let mut types = Vec::new();
        for r in results.iter().filter(|e| !says_nothing(e)) {
            types.push(self.static_type(r, depth));
        }
        if types.contains(&Some(DataType::Double)) {
            return Some(DataType::Double);
        }
        let amounts = |t: &Option<DataType>| matches!(t, Some(DataType::Decimal | DataType::Int64));
        if types.contains(&Some(DataType::Decimal)) && types.iter().all(amounts) {
            return Some(DataType::Decimal);
        }
        let first = types.first().copied().flatten();
        first.filter(|_| types.iter().all(|t| *t == first))
    }

    /// Notes that the variable `name` holds the value of `e` in row contexts `rc`, for the types of
    /// what reads it; until [`Engine::forget_types`].
    pub(super) fn note_type(&mut self, name: &str, e: &Expr, (rc, fc): (&[RowB], Option<&FCtx>), env: &Env) {
        let t = self.typing(env, true, (rc, fc), |eng| eng.type_in(e, &row_scope(rc)));
        self.type_tables.push((name.to_string(), None, t));
    }

    /// How many variables' types are noted.
    pub(super) fn noted_types(&self) -> usize {
        self.type_tables.len()
    }

    /// Forgets the types noted since there were `n`.
    pub(super) fn forget_types(&mut self, n: usize) {
        self.type_tables.truncate(n);
    }

    /// The type of the first `n` operands of a chain, joined by its operators, going on from
    /// `known`.
    fn chain_type(
        &mut self,
        ops: &[&'static str],
        operands: &[Expr],
        n: usize,
        known: &mut ChainType,
        depth: usize,
    ) -> Option<DataType> {
        let last = ops.get(n.checked_sub(2)?)?;
        match *last {
            "^" => return Some(DataType::Double),
            "+" | "-" | "*" | "/" => {}
            _ => return Some(DataType::Boolean),
        }
        while known.operands < n {
            let next = operands.get(known.operands)?;
            known.ty = match known.operands.checked_sub(1) {
                None => self.operand_type(next, depth),
                // (one operand of an unknown type: the rest is not known either)
                Some(i) => known
                    .ty
                    .zip(self.operand_type(next, depth))
                    .and_then(|(a, b)| ops.get(i).map(|op| arithmetic_type(op, a, b))),
            };
            known.operands = known.operands.saturating_add(1);
        }
        known.ty
    }

    /// [`Engine::static_type`] of an operand of arithmetic: `BLANK()` counts as a whole number there
    /// ([`currency::Kind`]), so what stands beside it decides.
    fn operand_type(&mut self, e: &Expr, depth: usize) -> Option<DataType> {
        match e {
            e if is_blank_call(e) => Some(DataType::Int64),
            e => self.static_type(e, depth),
        }
    }

    /// The type of the values of `body` on the rows of `src`, when it can be told.
    pub(super) fn iterated_type(&mut self, src: &Expr, body: &Expr) -> Option<DataType> {
        self.iterated_type_at(src, body, 0)
    }

    /// [`Engine::iterated_type`] with the variables of `env` in reach: a table one of them holds, or the rows
    /// of a group, have the columns they were computed with.
    pub(super) fn iterated_type_among(&mut self, src: &Expr, body: &Expr, env: &Env) -> Option<DataType> {
        let noted = self.noted_types();
        for (name, held) in env {
            let mut cols = match held {
                Bind::T(t) => self.tab_cols(t),
                Bind::L(l) => match l.cell.get() {
                    Some(t) => self.tab_cols(t),
                    None => match self.static_cols(&l.expr, 0) {
                        Some(cols) => cols,
                        None => continue,
                    },
                },
                Bind::S(_) | Bind::C(_) | Bind::D(_) => {
                    let mut tables = self.type_tables.iter().skip(noted);
                    if tables.any(|(n, ..)| n.same_name(name)) {
                        self.type_tables.push((name.clone(), None, None));
                    }
                    continue;
                }
            };
            // (what the definition says of a column that says nothing of itself)
            if cols.iter().any(|c| c.ty.is_none() && c.lin.is_none()) {
                let mut told = self.type_tables.iter().rev();
                let told = told.find(|(n, ..)| n.same_name(name));
                let told = told.and_then(|(_, c, _)| c.clone()).unwrap_or_default();
                for (c, t) in cols.iter_mut().zip(told) {
                    if c.lin.is_none() {
                        c.ty = c.ty.or(t.ty);
                    }
                }
            }
            self.type_tables.push((name.clone(), Some(cols), None));
        }
        let t = self.iterated_type(src, body);
        self.forget_types(noted);
        t
    }

    /// Whether `body` over `src` is a whole number by its type, as [`Engine::iterated_type_among`] reads it: a blank among its
    /// branches says nothing of their type.
    pub(super) fn iterated_whole(&mut self, src: &Expr, body: &Expr, env: &Env) -> bool {
        let whole = Some(DataType::Int64);
        self.iterated_type_among(src, body, env) == whole
            || self.iterated_by_branches(src, body, env) == whole
    }

    /// Whether `body` over `src` is an amount by its type ([`is_amount`]).
    pub(super) fn iterated_amount(&mut self, src: &Expr, body: &Expr, env: &Env) -> bool {
        let told = self.iterated_type_among(src, body, env);
        let by_branches = self.iterated_by_branches(src, body, env);
        is_amount(told, by_branches)
            || by_branches == Some(DataType::Decimal)
                && alternate(body).is_some_and(|x| is_number(self.iterated_type_among(src, x, env)))
    }

    /// [`Engine::iterated_type_among`] by the types of the branches and of the quotients.
    fn iterated_by_branches(&mut self, src: &Expr, body: &Expr, env: &Env) -> Option<DataType> {
        let outer = std::mem::replace(&mut self.type_branches, true);
        let told = self.iterated_type_among(src, body, env);
        self.type_branches = outer;
        told
    }

    /// [`Engine::iterated_type`] at a depth.
    fn iterated_type_at(&mut self, src: &Expr, body: &Expr, depth: usize) -> Option<DataType> {
        match self.static_cols(src, depth) {
            Some(cols) => self.type_with(body, cols, depth),
            None => self.static_type(body, depth),
        }
    }

    /// [`Engine::static_type`] with `[Name]` read as a column of a table with columns `scope`.
    pub(super) fn type_in(&mut self, e: &Expr, scope: &[TCol]) -> Option<DataType> {
        self.scoped(scope.to_vec(), |eng| eng.static_type(e, 0))
    }

    /// [`Engine::type_in`] at a depth, inner columns `cols` found before the outer ones.
    pub(super) fn type_with(&mut self, e: &Expr, cols: Vec<TCol>, depth: usize) -> Option<DataType> {
        let mut scope = cols;
        scope.extend(self.type_scope.iter().cloned());
        self.scoped(scope, |eng| eng.static_type(e, depth))
    }

    /// The columns `[Value]`, or `[Value1]`, `[Value2]`… of a table constructor of `width`
    /// columns, each with one type: numbers widen, any other mix is text (`{1, "a"}` is a text
    /// column, `{1, 2.5}` a double one; Desktop 2.158).
    pub(super) fn ctor_cols(&mut self, rows: &[Expr], width: usize, depth: usize) -> Vec<TCol> {
        (1..=width)
            .map(|i| {
                let name = if width == 1 {
                    "Value".to_string()
                } else {
                    format!("Value{i}")
                };
                let mut ty: Option<DataType> = None;
                for r in rows {
                    let item = match r {
                        Expr::Tuple { items, .. } => items.get(i.saturating_sub(1)),
                        other => Some(other),
                    };
                    if let Some(t) = item.and_then(|e| self.static_type(e, depth)) {
                        ty = Some(match (ty, t) {
                            (None, t) => t,
                            (Some(a), b) if a == b => a,
                            (Some(DataType::Int64), DataType::Decimal)
                            | (Some(DataType::Decimal), DataType::Int64) => DataType::Decimal,
                            (
                                Some(DataType::Int64 | DataType::Double | DataType::Decimal),
                                DataType::Int64 | DataType::Double | DataType::Decimal,
                            ) => DataType::Double,
                            _ => DataType::String,
                        });
                    }
                }
                TCol::named(name, ty)
            })
            .collect()
    }

    /// Puts the variables of `bindings` in scope for the type of an expression, each with the
    /// columns of the table it holds and the type of the scalar it holds, as far as they can be
    /// told without evaluating it (a binding reads the ones before it).
    fn bind_types(&mut self, bindings: &[bicraft_dax::ast::Binding], depth: usize) {
        for b in bindings {
            let c = self.static_cols(&b.value, depth);
            let t = if c.is_none() {
                self.static_type(&b.value, depth)
            } else {
                None
            };
            self.type_tables.push((b.name.clone(), c, t));
        }
    }

    /// The columns of a table expression, with their types, when they can be told without
    /// evaluating it: what `[Name]` reads in an iterator over it (`SUMX(SELECTCOLUMNS(…, "i",
    /// T[Int]), [i])` is an integer, as in the engine; Desktop 2.160).
    pub(super) fn static_cols(&mut self, e: &Expr, depth: usize) -> Option<Vec<TCol>> {
        self.told_within(depth, |eng| eng.cols_told(e, depth))
    }

    /// What `f` tells of a part of an expression at `depth`; `None` when it is too deep, or the whole takes too long to read.
    fn told_within<R>(&mut self, depth: usize, f: impl FnOnce(&mut Self) -> Option<R>) -> Option<R> {
        if depth > MAX_TYPE_DEPTH {
            return None;
        }
        let around = self.type_steps;
        let left = around.unwrap_or(MAX_TYPE_STEPS).checked_sub(1)?;
        self.type_steps = Some(left);
        let told = self.roomy(|eng| Ok::<_, Fail>(f(eng))).ok().flatten();
        // (a part not read may have been of another type)
        let whole = self.type_steps != Some(0);
        if around.is_none() {
            self.type_steps = None;
        }
        told.filter(|_| whole)
    }

    fn cols_told(&mut self, e: &Expr, depth: usize) -> Option<Vec<TCol>> {
        let d = depth.saturating_add(1);
        let col = |eng: &Self, e: &Expr| match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => eng.col_id(t, name).map(TCol::of),
            _ => None,
        };
        match e {
            Expr::Name { name, .. } => {
                if let Some((_, c, _)) = self.type_tables.iter().rev().find(|(n, ..)| n.same_name(name)) {
                    return c.clone();
                }
                let t = self.table_id(name)?;
                Some(self.value_cols(t).into_iter().map(TCol::of).collect())
            }
            Expr::Var { bindings, body, .. } => {
                let n = self.type_tables.len();
                self.bind_types(bindings, d);
                let out = self.static_cols(body, d);
                self.type_tables.truncate(n);
                out
            }
            Expr::TableCtor { rows, .. } => {
                let width = match rows.first() {
                    Some(Expr::Tuple { items, .. }) => items.len(),
                    _ => 1,
                };
                Some(self.ctor_cols(rows, width, d))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    "FILTER" | "CALCULATETABLE" | "KEEPFILTERS" | "EXCEPT" | "INTERSECT" => {
                        self.static_cols(arg(args, 0)?, d)
                    }
                    "TOPN" | "SAMPLE" | "TOPNSKIP" => self.static_cols(arg(args, 1)?, d),
                    "CURRENTGROUP" => {
                        let mut held = self.type_tables.iter().rev();
                        held.find(|(n, ..)| n == super::window::CURRENT_GROUP)?.1.clone()
                    }
                    // the first table's columns, each of a type wide enough for every table
                    "UNION" => {
                        let mut out = self.static_cols(arg(args, 0)?, d)?;
                        for a in args.iter().skip(1).flatten() {
                            let more = self.static_cols(a, d)?;
                            for (c, m) in out.iter_mut().zip(&more) {
                                let ty = |eng: &Self, c: &TCol| {
                                    c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)))
                                };
                                let w = widen(ty(self, c), ty(self, m));
                                *c = TCol::named(self.tcol_name(c), w);
                            }
                        }
                        Some(out)
                    }
                    "VALUES" | "DISTINCT" | "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" => {
                        let first = arg(args, 0)?;
                        if matches!(first, Expr::Column { .. }) {
                            args.iter().flatten().map(|a| col(self, a)).collect()
                        } else {
                            self.static_cols(first, d)
                        }
                    }
                    "SELECTCOLUMNS" => {
                        let inner = self.static_cols(arg(args, 0)?, d).unwrap_or_default();
                        let mut out = Vec::new();
                        let mut i = 1usize;
                        while i < args.len() {
                            match arg(args, i) {
                                Some(Expr::Str { value, .. }) => {
                                    let e = arg(args, i.saturating_add(1))?;
                                    out.push(TCol::named(value.clone(), self.type_with(e, inner.clone(), d)));
                                    i = i.saturating_add(2);
                                }
                                Some(e @ Expr::Column { name, .. }) => {
                                    out.push(TCol::named(name.clone(), self.type_with(e, inner.clone(), d)));
                                    i = i.saturating_add(1);
                                }
                                _ => return None,
                            }
                        }
                        Some(out)
                    }
                    "ADDCOLUMNS" => {
                        let mut out = self.static_cols(arg(args, 0)?, d)?;
                        for (n, e) in pairs(args, 1, &up).ok()? {
                            let ty = self.type_with(e, out.clone(), d);
                            out.push(TCol::named(n, ty));
                        }
                        Some(out)
                    }
                    "ROW" => {
                        let mut out = Vec::new();
                        for (n, e) in pairs(args, 0, &up).ok()? {
                            out.push(TCol::named(n, self.static_type(e, d)));
                        }
                        Some(out)
                    }
                    // group-by columns (inside ROLLUP, ROLLUPGROUP or ROLLUPADDISSUBTOTAL too),
                    // then the named expressions
                    "SUMMARIZE" | "GROUPBY" | "SUMMARIZECOLUMNS" => {
                        let from = if up == "SUMMARIZECOLUMNS" { 0 } else { 1 };
                        let mut out = Vec::new();
                        let mut i = from;
                        while let Some(a) = arg(args, i) {
                            match a {
                                Expr::Str { .. } => break,
                                Expr::Column { .. } => out.push(col(self, a)?),
                                Expr::Call {
                                    name, args: inner, ..
                                } if name.eq_ignore_ascii_case("ROLLUP")
                                    || name.eq_ignore_ascii_case("ROLLUPGROUP") =>
                                {
                                    for c in inner.iter().flatten() {
                                        match c {
                                            Expr::Call { args: g, .. } => {
                                                for c in g.iter().flatten() {
                                                    out.push(col(self, c)?);
                                                }
                                            }
                                            c => out.push(col(self, c)?),
                                        }
                                    }
                                }
                                // subtotal flags: not told here
                                Expr::Call { name, .. }
                                    if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") =>
                                {
                                    return None;
                                }
                                // a filter table
                                _ if up == "SUMMARIZECOLUMNS" => {}
                                _ => return None,
                            }
                            i = i.saturating_add(1);
                        }
                        for (n, e) in pairs(args, i, &up).ok()? {
                            out.push(TCol::named(n, self.static_type(e, d)));
                        }
                        Some(out)
                    }
                    "DATATABLE" => {
                        let mut out = Vec::new();
                        let mut i = 0usize;
                        while let (Some(Expr::Str { value, .. }), Some(t)) =
                            (arg(args, i), arg(args, i.saturating_add(1)))
                        {
                            let ty = match super::keyword(t).as_deref() {
                                Some("INTEGER") => DataType::Int64,
                                Some("DOUBLE") => DataType::Double,
                                Some("CURRENCY") => DataType::Decimal,
                                Some("STRING") => DataType::String,
                                Some("BOOLEAN") => DataType::Boolean,
                                Some("DATETIME") => DataType::DateTime,
                                _ => return None,
                            };
                            out.push(TCol::named(value.clone(), Some(ty)));
                            i = i.saturating_add(2);
                        }
                        Some(out)
                    }
                    "GENERATESERIES" => {
                        let mut of = Vec::with_capacity(3);
                        for a in args.iter().flatten() {
                            of.push(self.static_type(a, d)?);
                        }
                        Some(vec![TCol::named("Value", series_type(&of))])
                    }
                    "CROSSJOIN"
                    | "NATURALINNERJOIN"
                    | "NATURALLEFTOUTERJOIN"
                    | "GENERATE"
                    | "GENERATEALL" => {
                        let mut out = Vec::new();
                        for a in args.iter().flatten() {
                            out.extend(self.static_cols(a, d)?);
                        }
                        Some(out)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Adds a variable or a table the query defines to those in scope where types are guessed.
    pub(super) fn define_type(&mut self, name: String, cols: Option<Vec<TCol>>, ty: Option<DataType>) {
        self.type_tables.push((name, cols, ty));
        self.type_defined = self.type_tables.len();
        self.measure_types.clear();
        self.var_types.clear();
    }

    /// The data type of a measure's value, told once: a measure of many operands that names another of
    /// many, a few levels down, would be read millions of times. The measures it reads are told
    /// before it, not by recursion: they nest as deep as people write them.
    pub(super) fn measure_type(&mut self, m: &Rc<super::MeasureDef>) -> Option<DataType> {
        let key = |m: &super::MeasureDef, branches: bool| (m.name.to_lowercase(), branches);
        let branches = self.type_branches;
        if let Some(t) = self.measure_types.get(&key(m, branches)) {
            return *t;
        }
        // (a measure that reads itself has none)
        self.measure_types.insert(key(m, branches), None);
        let mut stack = vec![(Rc::clone(m), self.measures_read(m))];
        while let Some((at, reads)) = stack.last_mut() {
            if let Some(next) = reads.pop() {
                if let std::collections::hash_map::Entry::Vacant(e) =
                    self.measure_types.entry(key(&next, branches))
                {
                    e.insert(None);
                    let reads = self.measures_read(&next);
                    stack.push((next, reads));
                }
                continue;
            }
            let at = Rc::clone(at);
            stack.pop();
            let t = self.type_of_body(&at);
            self.measure_types.insert(key(&at, branches), t);
        }
        self.measure_types.get(&key(m, branches)).copied().flatten()
    }

    /// The type of `m`'s own expression.
    fn type_of_body(&mut self, m: &super::MeasureDef) -> Option<DataType> {
        let body = m.expr.as_ref()?;
        let items = std::mem::take(&mut self.under_items);
        let t = self.type_apart(body);
        self.under_items = items;
        t
    }

    /// The type of the measure `m` under the calculation items left to apply: that of the first one's
    /// expression, `SELECTEDMEASURE()` being `m` under the others, as its value is computed
    /// (`preview_eval_calc.rs`). Told once for each measure and number of items left.
    pub(super) fn type_under_items(&mut self, m: &Rc<super::MeasureDef>) -> Option<DataType> {
        let Some((item, rest)) = self.under_items.next() else {
            return self.measure_type(m);
        };
        let key = (m.name.to_lowercase(), rest);
        if let Some(t) = self.under_items.told.get(&key) {
            return *t;
        }
        self.under_items.told.insert(key.clone(), None);
        let left = std::mem::replace(&mut self.under_items.left, rest);
        let selected = self.under_items.selected.replace(Rc::clone(m));
        let outer = self.under_items.within(Some(Rc::clone(&item)));
        let t = self.type_apart(&item);
        self.under_items.within(outer);
        self.under_items.selected = selected;
        self.under_items.left = left;
        self.under_items.told.insert(key, t);
        t
    }

    /// The type of `body`, which sees neither the rows nor the variables around where it is read.
    fn type_apart(&mut self, body: &Expr) -> Option<DataType> {
        let around = self
            .type_tables
            .split_off(self.type_defined.min(self.type_tables.len()));
        let decimals = std::mem::take(&mut self.type_decimals);
        let steps = self.type_steps.take();
        let t = self.scoped(Vec::new(), |eng| eng.static_type(body, 0));
        self.type_steps = steps;
        self.type_decimals = decimals;
        self.type_tables.truncate(self.type_defined);
        self.type_tables.extend(around);
        t
    }

    /// The data type of a scalar expression when it can be told without evaluating it.
    pub(super) fn static_type(&mut self, e: &Expr, depth: usize) -> Option<DataType> {
        self.told_within(depth, |eng| eng.type_told(e, depth))
    }

    fn type_told(&mut self, e: &Expr, depth: usize) -> Option<DataType> {
        use DataType as D;
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { text, .. } => Some(if text.contains(['.', 'e', 'E']) {
                D::Double
            } else {
                D::Int64
            }),
            Expr::Str { .. } => Some(D::String),
            Expr::Date { .. } => Some(D::DateTime),
            Expr::Bool { .. } => Some(D::Boolean),
            // a table of one value is that value
            Expr::TableCtor { rows, .. } => match rows.as_slice() {
                [Expr::Tuple { items, .. }] => match items.as_slice() {
                    [one] => self.static_type(one, d),
                    _ => None,
                },
                [one] => self.static_type(one, d),
                _ => None,
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if table.is_none()
                    && let Some(c) = self
                        .type_scope
                        .iter()
                        .find(|c| self.tcol_name(c).same_name(name))
                        .cloned()
                {
                    return c.ty.or_else(|| c.lin.and_then(|l| self.col_type(l)));
                }
                if let Some(m) = self.measure_def(table.as_deref(), name) {
                    return self.type_under_items(&m);
                }
                if bicraft_dax::format_string_ref(name)
                    .is_some_and(|m| self.measure_def(table.as_deref(), m).is_some())
                {
                    return Some(D::String);
                }
                let t = table.as_deref()?;
                let c = self.col_id(t, name)?;
                self.col_type(c)
            }
            Expr::Unary { op, operand, .. } => match op.to_ascii_uppercase().as_str() {
                "NOT" => Some(D::Boolean),
                // the opposite of a date is a number (Desktop 2.159)
                "-" => match self.static_type(operand, d) {
                    Some(D::DateTime) => Some(D::Double),
                    t => t,
                },
                _ => self.static_type(operand, d),
            },
            Expr::Binary { op, lhs, rhs, .. } => match op.to_ascii_uppercase().as_str() {
                "&" => Some(D::String),
                "=" | "==" | "<>" | "<" | "<=" | ">" | ">=" | "&&" | "||" | "IN" => Some(D::Boolean),
                "^" => Some(D::Double),
                _ => {
                    // (a sum is as deep as it is long: its left sides are read one after the other, as
                    // a chain's operands)
                    let (mut left, mut rest) = (&**lhs, vec![(op, rhs)]);
                    while let Expr::Binary { op, lhs, rhs, .. } = left
                        && matches!(op.as_str(), "+" | "-" | "*" | "/")
                    {
                        rest.push((op, rhs));
                        left = &**lhs;
                    }
                    let mut t = self.operand_type(left, d)?;
                    for (op, rhs) in rest.into_iter().rev() {
                        t = arithmetic_type(op, t, self.operand_type(rhs, d)?);
                    }
                    Some(t)
                }
            },
            Expr::Chain { ops, operands, .. } => {
                self.chain_type(ops, operands, operands.len(), &mut ChainType::default(), d)
            }
            Expr::Var { bindings, body, .. } => {
                // the tables and scalars it binds, for an iterator over them and the variables
                // the body reads (`VAR x = 1 RETURN x` is an integer, as in the engine; Desktop
                // 2.161.851.0)
                let n = self.type_tables.len();
                self.bind_types(bindings, d);
                let t = self.static_type(body, d);
                self.type_tables.truncate(n);
                t
            }
            // a variable: the type of the scalar it holds, or of its definition
            Expr::Name { name, .. } => {
                let bound = self.type_tables.iter().rev().find(|(n, ..)| n.same_name(name));
                match bound {
                    Some((_, None, t)) => *t,
                    // (a table of one row and one column is its value)
                    Some((_, Some(cols), _)) => match cols.as_slice() {
                        [one] => one.ty.or_else(|| one.lin.and_then(|l| self.col_type(l))),
                        _ => None,
                    },
                    // (what the variable holds says more than its definition)
                    None if self.type_decimals.contains(&name.to_lowercase()) => Some(D::Double),
                    // told once: variables of many operands that name each other, a few levels
                    // down, would be read millions of times
                    None => {
                        let key = (name.clone(), depth);
                        if let Some(t) = self.var_types.get(&key) {
                            return *t;
                        }
                        let value = Rc::clone(self.definitions.get(name)?);
                        let t = self.static_type(&value, d);
                        self.var_types.insert(key, t);
                        t
                    }
                }
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let first = |eng: &mut Self| arg(args, 0).and_then(|a| eng.static_type(a, d));
                // an iterator over the rows equal to one: of its body
                if super::storage::keyed::ours(name) {
                    return if up.contains("COUNT") {
                        Some(D::Int64)
                    } else {
                        match first(self) {
                            Some(D::Int64) if up.ends_with("AVERAGEX") => Some(D::Double),
                            t => t,
                        }
                    };
                }
                match up.as_str() {
                    "COUNTROWS"
                    | "COUNT"
                    | "COUNTA"
                    | "COUNTX"
                    | "COUNTAX"
                    | "COUNTBLANK"
                    | "DISTINCTCOUNT"
                    | "DISTINCTCOUNTNOBLANK"
                    | "RANKX"
                    | "DATEDIFF"
                    | "YEAR"
                    | "MONTH"
                    | "DAY"
                    | "QUARTER"
                    | "WEEKDAY"
                    | "WEEKNUM"
                    | "HOUR"
                    | "MINUTE"
                    | "SECOND"
                    | "LEN"
                    | "ROWNUMBER"
                    | "RANK"
                    | "FIND"
                    | "SEARCH"
                    | "UNICODE"
                    | "SIGN"
                    | "GCD"
                    | "LCM"
                    | "QUOTIENT"
                    | "BITAND"
                    | "BITOR"
                    | "BITXOR"
                    | "BITLSHIFT"
                    | "BITRSHIFT"
                    | "PATHLENGTH"
                    | "NETWORKDAYS"
                    | "RANDBETWEEN" => Some(D::Int64),
                    // (that of an amount is an amount, docs/formats/dax-functions.md, "Currency arithmetic")
                    "INT" => match first(self) {
                        Some(D::Decimal) => Some(D::Decimal),
                        _ => Some(D::Int64),
                    },
                    "PI" | "SIN" | "COS" | "TAN" | "ASIN" | "ACOS" | "ATAN" | "SINH" | "COSH" | "TANH"
                    | "ASINH" | "ACOSH" | "ATANH" | "COT" | "COTH" | "DEGREES" | "RADIANS" | "LOG10"
                    | "SQRTPI" | "FACT" | "COMBIN" | "COMBINA" | "PERMUT" | "YEARFRAC" | "ACOT" | "ACOTH"
                    | "RAND" | "XNPV" | "XIRR" => Some(D::Double),
                    _ if super::bonds::gives_a_date(&up) => Some(D::DateTime),
                    _ if super::finance::handles(&up) || super::stats::handles(&up) => Some(D::Double),
                    // Rounded to a multiple: the type of the significance (a whole number gives an
                    // integer; Desktop 2.159).
                    "CEILING" | "FLOOR" | "MROUND" | "ISO.CEILING" => {
                        let sig = arg(args, 1).map(|a| self.static_type(a, d));
                        if first(self) == Some(D::Decimal) || sig == Some(Some(D::Decimal)) {
                            Some(D::Decimal)
                        } else {
                            match sig {
                                None | Some(Some(D::Int64 | D::Boolean)) => Some(D::Int64),
                                _ => Some(D::Double),
                            }
                        }
                    }
                    "EVEN" | "ODD" => match first(self) {
                        Some(D::Double) => Some(D::Double),
                        _ => Some(D::Int64),
                    },
                    "TIME" | "TIMEVALUE" => Some(D::DateTime),
                    "ISEVEN" | "ISODD" | "ISNUMBER" | "ISTEXT" | "ISNONTEXT" | "ISLOGICAL" | "ISERROR"
                    | "ISNUMERIC" | "ISSTRING" | "ISBOOLEAN" | "ISDATETIME" | "ISCURRENCY" | "ISDECIMAL"
                    | "ISINTEGER" | "ISINT64" | "ISDOUBLE" | "ISAFTER" | "ISONORAFTER" | "PATHCONTAINS" => {
                        Some(D::Boolean)
                    }
                    "CONVERT" => match arg(args, 1).and_then(super::keyword).as_deref() {
                        Some("INTEGER") => Some(D::Int64),
                        Some("DOUBLE") => Some(D::Double),
                        Some("CURRENCY") => Some(D::Decimal),
                        Some("STRING") => Some(D::String),
                        Some("BOOLEAN") => Some(D::Boolean),
                        Some("DATETIME") => Some(D::DateTime),
                        _ => None,
                    },
                    "PATHITEM" | "PATHITEMREVERSE" => match arg(args, 2) {
                        None => Some(D::String),
                        Some(e) => match (super::keyword(e).as_deref(), e) {
                            (Some("INTEGER"), _) => Some(D::Int64),
                            (Some("TEXT"), _) => Some(D::String),
                            (_, Expr::Number { text, .. }) => {
                                Some(if text == "1" { D::Int64 } else { D::String })
                            }
                            _ => None,
                        },
                    },
                    "IFERROR" => {
                        let a = first(self);
                        let b = arg(args, 1).and_then(|x| self.static_type(x, d));
                        widen(a, b)
                    }
                    "VALUE" => Some(D::Double),
                    "MOD" => match (first(self), arg(args, 1).and_then(|a| self.static_type(a, d))) {
                        (Some(D::Int64), Some(D::Int64)) => Some(D::Int64),
                        (Some(D::Decimal), _) => Some(D::Decimal),
                        _ => Some(D::Double),
                    },
                    // visual calculations: the value of the cells they walk to
                    "RUNNINGSUM" | "PREVIOUS" | "NEXT" | "FIRST" | "LAST" | "COLLAPSE" | "COLLAPSEALL"
                    | "EXPAND" | "EXPANDALL" | "LOOKUP" | "LOOKUPWITHTOTALS" => first(self),
                    "ISATLEVEL" => Some(D::Boolean),
                    // (a Currency's stay one, docs/formats/dax-functions.md, "Currency arithmetic")
                    "DIVIDE" if self.type_branches => {
                        let b = arg(args, 1).and_then(|x| self.static_type(x, d))?;
                        Some(arithmetic_type("/", first(self)?, b))
                    }
                    "AVERAGEX" | "MEDIANX" | "STDEV.S" | "STDEV.P" if self.type_branches => {
                        let of = if up.ends_with('X') {
                            self.iterated_type_at(arg(args, 0)?, arg(args, 1)?, d)?
                        } else {
                            first(self)?
                        };
                        Some(if of == D::Decimal { of } else { D::Double })
                    }
                    "MOVINGAVERAGE" | "AVERAGE" | "AVERAGEX" | "MEDIAN" | "MEDIANX" | "DIVIDE"
                    | "STDEV.S" | "STDEV.P" | "VAR.S" | "VAR.P" | "SQRT" | "POWER" | "LN" | "LOG" | "EXP"
                    | "PERCENTILE.INC" => match (up.as_str(), first(self)) {
                        ("MOVINGAVERAGE" | "AVERAGE" | "MEDIAN", Some(D::Decimal)) => Some(D::Decimal),
                        // (Desktop 2.159, `fn-averagex-blank` of `tests/dax_coverage`)
                        ("AVERAGEX" | "MEDIANX", _)
                            if let (Some(t), Some(x)) = (arg(args, 0), arg(args, 1))
                                && self.iterated_type_at(t, x, d) == Some(D::Decimal) =>
                        {
                            Some(D::Decimal)
                        }
                        _ => Some(D::Double),
                    },
                    // two-argument MIN and MAX: the wider type of both (Desktop 2.159)
                    "MIN" | "MAX" if args.len() == 2 => {
                        let a = first(self);
                        let b = arg(args, 1).and_then(|x| self.static_type(x, d));
                        widen(a, b)
                    }
                    // (nothing but blanks: `fn-abs-blank`, `fn-coalesce-blank` of `tests/dax_coverage`)
                    "ABS" | "COALESCE" if args.iter().flatten().all(is_blank_call) => Some(D::Int64),
                    // (https://learn.microsoft.com/dax/selectedvalue-function-dax: an `IF` of the column and the other)
                    // (the column, and what stands for no row)
                    "LOOKUPVALUE" if self.type_branches && args.len().is_multiple_of(2) => {
                        let other = args.last().and_then(Option::as_ref);
                        let results: Vec<&Expr> = arg(args, 0).into_iter().chain(other).collect();
                        self.branch_type(&results, d)
                    }
                    "COALESCE" if self.type_branches => {
                        let results: Vec<&Expr> = args.iter().flatten().collect();
                        self.branch_type(&results, d)
                    }
                    "COALESCE" => {
                        let mut types = Vec::with_capacity(args.len());
                        for x in args.iter().flatten().filter(|x| !says_nothing(x)) {
                            types.push(self.static_type(x, d));
                        }
                        let one = types.first().copied().flatten();
                        match types.contains(&Some(D::Double)) {
                            true => Some(D::Double),
                            false => one.filter(|_| types.iter().all(|t| *t == one)),
                        }
                    }
                    "SELECTEDVALUE" if self.type_branches && args.len() > 1 => {
                        let other = arg(args, 1).filter(|x| !is_blank_call(x));
                        let other = other.and_then(|x| self.static_type(x, d));
                        widen(first(self), other)
                    }
                    "CALCULATE" if !self.groups.is_empty() => self.type_calculated(args, d),
                    // rounding keeps the type: ROUND(5, 2) and TRUNC(5) are integers (Desktop 2.159)
                    "SUM" | "MIN" | "MAX" | "FIRSTNONBLANK" | "LASTNONBLANK" | "ABS" | "CALCULATE"
                    | "SELECTEDVALUE" | "ROUND" | "ROUNDUP" | "ROUNDDOWN" => first(self),
                    "TRUNC" => match first(self) {
                        Some(t @ (D::Int64 | D::Decimal)) => Some(t),
                        _ => Some(D::Double),
                    },
                    // `[Name]` read in the table's columns; over a table whose columns are not
                    // known here: a number, as most are
                    "SUMX" | "MINX" | "MAXX" => {
                        let cols = arg(args, 0).and_then(|t| self.static_cols(t, d));
                        let t = match (arg(args, 1), cols) {
                            (Some(a), Some(cols)) => self.type_with(a, cols, d),
                            (Some(a), None) => self.static_type(a, d),
                            (None, _) => None,
                        };
                        match t {
                            Some(t) => Some(t),
                            None if up == "SUMX" => Some(D::Double),
                            None => None,
                        }
                    }
                    "DATE" | "EOMONTH" | "EDATE" | "TODAY" | "NOW" | "UTCTODAY" | "UTCNOW" | "DATEVALUE"
                    | "MINDATE" => Some(D::DateTime),
                    "FORMAT" | "CONCATENATE" | "CONCATENATEX" | "LEFT" | "RIGHT" | "MID" | "UPPER"
                    | "LOWER" | "TRIM" | "SUBSTITUTE" | "REPLACE" | "REPT" | "FIXED" | "UNICHAR"
                    | "COMBINEVALUES" | "NAMEOF" | "PATH" | "TOCSV" | "TOJSON" => Some(D::String),
                    "CURRENCY" => Some(D::Decimal),
                    "SELECTEDMEASURE" => {
                        match self.under_items.selected.clone() {
                            Some(m) => self.type_under_items(&m),
                            // (asked while an item's value is computed)
                            None => {
                                let m = self.selected.last().cloned()?;
                                let fc = self.selected_in.last()?.child();
                                self.shown_type(&m, &fc, &[])
                            }
                        }
                    }
                    "TRUE"
                    | "FALSE"
                    | "NOT"
                    | "AND"
                    | "OR"
                    | "ISBLANK"
                    | "ISEMPTY"
                    | "HASONEVALUE"
                    | "ISFILTERED"
                    | "ISINSCOPE"
                    | "ISSUBTOTAL"
                    | "CONTAINS"
                    | "CONTAINSSTRING"
                    | "CONTAINSSTRINGEXACT"
                    | "EXACT" => Some(D::Boolean),
                    "IF" | "IF.EAGER" if self.type_branches => {
                        let results: Vec<&Expr> = args.iter().skip(1).flatten().collect();
                        self.branch_type(&results, d)
                    }
                    "SWITCH" if self.type_branches => {
                        let n = args.len();
                        let result = |i: &usize| i.is_multiple_of(2) || i.saturating_add(1) == n;
                        let results: Vec<&Expr> =
                            (2..n).filter(result).filter_map(|i| arg(args, i)).collect();
                        self.branch_type(&results, d)
                    }
                    "IF" | "IF.EAGER" => {
                        let a = arg(args, 1).and_then(|x| self.static_type(x, d));
                        let b = match arg(args, 2) {
                            Some(x) => self.static_type(x, d),
                            None => a,
                        };
                        if a == b { a } else { None }
                    }
                    // a value, then a case and its result in turns, and the others' result
                    "SWITCH" => {
                        let n = args.len();
                        let results = (2..n).filter(|i| i % 2 == 0 || i.saturating_add(1) == n);
                        let mut of = results.map(|i| arg(args, i).and_then(|x| self.static_type(x, d)));
                        let t = of.next().flatten();
                        if of.all(|x| x == t) { t } else { None }
                    }
                    "RELATED" | "IGNORE" | "MAXA" | "MINA" | "EARLIER" | "EARLIEST" | "EVALUATEANDLOG" => {
                        first(self)
                    }
                    // the expression's type, as CALCULATE (Desktop 2.160: an integer measure's
                    // TOTALYTD is int64)
                    "TOTALYTD"
                    | "TOTALQTD"
                    | "TOTALMTD"
                    | "TOTALWTD"
                    | "OPENINGBALANCEWEEK"
                    | "OPENINGBALANCEMONTH"
                    | "OPENINGBALANCEQUARTER"
                    | "OPENINGBALANCEYEAR"
                    | "CLOSINGBALANCEWEEK"
                    | "CLOSINGBALANCEMONTH"
                    | "CLOSINGBALANCEQUARTER"
                    | "CLOSINGBALANCEYEAR" => first(self),
                    "LOOKUPVALUE" => first(self),
                    "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" => {
                        arg(args, 1).and_then(|a| self.static_type(a, d))
                    }
                    "RANK.EQ" => Some(D::Int64),
                    "PRODUCT" | "PRODUCTX" | "GEOMEAN" | "GEOMEANX" | "AVERAGEA" | "PERCENTILE.EXC"
                    | "PERCENTILEX.INC" | "PERCENTILEX.EXC" | "STDEVX.S" | "STDEVX.P" | "VARX.S"
                    | "VARX.P" => Some(D::Double),
                    "CONTAINSROW" | "HASONEFILTER" | "ISCROSSFILTERED" => Some(D::Boolean),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// Whether an expression is an amount by its type `told`, and by that which the types of its branches and of its quotients give
/// it: a quotient of an amount is one, so that an amount times it is not; and so is an `IF` of an amount and a whole number,
/// which has no one type otherwise.
pub(super) fn is_amount(told: Option<DataType>, by_branches: Option<DataType>) -> bool {
    match told {
        Some(DataType::Decimal) => by_branches != Some(DataType::Double),
        Some(_) => false,
        None => by_branches == Some(DataType::Decimal),
    }
}

/// Whether the type `t` of the alternate result of a quotient that is an amount is one that [`as_type`] makes an amount.
pub(super) fn is_number(t: Option<DataType>) -> bool {
    matches!(t, Some(DataType::Int64 | DataType::Double))
}

/// Whether the function `name` gives one of the values of several expressions.
pub(super) fn chooses(name: &str) -> bool {
    let all = [
        "IF",
        "IF.EAGER",
        "SWITCH",
        "COALESCE",
        "IFERROR",
        "DIVIDE",
        "SELECTEDVALUE",
        "LOOKUPVALUE",
    ];
    all.iter().any(|f| name.eq_ignore_ascii_case(f))
}

/// Whether a function that [`chooses`] gives one type that holds the numbers of all its results; the others have that of the
/// first: `DIVIDE` is of the type of its quotient, whatever its alternate result is.
pub(super) fn merges(name: &str) -> bool {
    !name.eq_ignore_ascii_case("DIVIDE")
}

/// The one type of what the function `up` gives, `of` being those of its results: known before a value is computed, and that of
/// each value, whichever is taken. `None`: it varies, or is not known, and each value keeps its own (docs/formats/dax-functions.md,
/// "One type for an expression").
pub(super) fn given_type(up: &str, of: impl Iterator<Item = Option<DataType>>) -> Option<DataType> {
    use DataType as D;
    let of = of.collect::<Option<Vec<_>>>()?;
    let first = *of.first()?;
    if of.iter().all(|t| *t == first) {
        return Some(first);
    }
    let amounts = of.iter().all(|t| matches!(t, D::Int64 | D::Decimal));
    let numbers = of.iter().all(|t| matches!(t, D::Int64 | D::Decimal | D::Double));
    if !merges(up) {
        // (a whole number beside a quotient that is no amount is the double it is)
        return (numbers && of.contains(&D::Decimal)).then_some(first);
    }
    match amounts {
        true => Some(D::Decimal),
        false => numbers.then_some(D::Double),
    }
}

/// The type of a column that holds the values of two: that wide enough for both numbers. `None`: one of the two is not known, or
/// they are no two types of numbers.
pub(super) fn one_type(a: Option<DataType>, b: Option<DataType>) -> Option<DataType> {
    let number = |t: DataType| matches!(t, DataType::Int64 | DataType::Decimal | DataType::Double);
    let (a, b) = a.zip(b)?;
    match a == b {
        true => Some(a),
        false => (number(a) && number(b)).then(|| widen(Some(a), Some(b)))?,
    }
}

/// The types of the columns of `UNION(tables)`, where those of each table are `own`. A column written as `BLANK()` has none, and leaves the
/// others theirs, as in a list.
pub(super) fn types_of_union(
    tables: &[Option<Expr>],
    own: &[Vec<Option<DataType>>],
) -> Vec<Option<DataType>> {
    let width = own.first().map_or(0, Vec::len);
    let of = |i: usize| {
        let mut told = (tables.iter().flatten().zip(own))
            .filter(|(t, _)| !blank_column(t, i))
            .map(|(_, types)| types.get(i).copied().flatten());
        let first = told.next()?;
        told.fold(first, one_type)
    };
    (0..width).map(of).collect()
}

/// Whether the column `i` of the table written `t` is `BLANK()`: of `ROW`, or of a list of one row.
fn blank_column(t: &Expr, i: usize) -> bool {
    let of = match t {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("ROW") => {
            (args.get(i.saturating_mul(2).saturating_add(1))).and_then(Option::as_ref)
        }
        Expr::TableCtor { rows, .. } => match rows.as_slice() {
            [Expr::Tuple { items, .. }] => items.get(i),
            [one] if i == 0 => Some(one),
            _ => None,
        },
        _ => None,
    };
    of.is_some_and(is_blank_call)
}

/// Whether [`as_type`] may change a value of the type `own` that is given as one of the type `to`.
pub(super) fn turns(own: DataType, to: DataType) -> bool {
    use DataType as D;
    matches!(
        (own, to),
        (D::Int64 | D::Double, D::Decimal) | (D::Int64 | D::Decimal, D::Double)
    )
}

/// `v`, of an expression of the type `own`, as a value of the type `to` where it [`turns`] into one. A whole number a double
/// holds is one ([`V::Num`]).
pub(super) fn as_type(v: &V, own: DataType, to: DataType) -> V {
    if !turns(own, to) {
        return v.clone();
    }
    match (v, to) {
        (V::Num(_) | V::Whole(_), DataType::Decimal) => match v.as_whole() {
            Some(n) => V::amount(super::whole::units_of(n)),
            None => (num(v).ok().flatten().and_then(currency::from_f64)).map_or_else(|| v.clone(), V::Cur),
        },
        (V::Whole(n), DataType::Double) => V::Num(*n as f64),
        (V::Cur(n), DataType::Double) => V::Num(currency::to_f64(*n)),
        (V::Large(n), DataType::Double) => V::Num(currency::wide_to_f64(**n)),
        _ => v.clone(),
    }
}

/// `v`, of the type `own`, as a value of a column of the type `to` ([`as_type`]): a whole number past what an amount holds stays one.
pub(super) fn in_a_column(v: &V, own: DataType, to: DataType) -> V {
    match as_type(v, own, to) {
        V::Large(_) => v.clone(),
        made => made,
    }
}

/// `v`, the value of the result `e` of the function `up` over `args`, of the one type it gives ([`given_type`]); `of`: the type of
/// an expression, when it is known.
pub(in super::super) fn chosen_as(
    up: &str,
    args: &[Option<Expr>],
    (e, v): (&Expr, V),
    of: impl Fn(&Expr) -> Option<DataType>,
) -> V {
    match of(e).zip(type_given(up, args, &of)) {
        Some((own, to)) => as_type(&v, own, to),
        None => v,
    }
}

/// [`given_type`] of the function `up` over `args`, `of` telling the type of an expression.
fn type_given(
    up: &str,
    args: &[Option<Expr>],
    mut of: impl FnMut(&Expr) -> Option<DataType>,
) -> Option<DataType> {
    let results: Vec<&Expr> = match up {
        "IF" | "IF.EAGER" => args.iter().skip(1).flatten().collect(),
        "SWITCH" => {
            let n = args.len();
            let result = |i: &usize| i.is_multiple_of(2) || i.saturating_add(1) == n;
            (2..n).filter(result).filter_map(|i| arg(args, i)).collect()
        }
        "DIVIDE" => arg(args, 2).into_iter().collect(),
        // (the column, and what stands for no row, after pairs of a column and a value)
        "LOOKUPVALUE" => {
            let other = args.last().filter(|_| args.len().is_multiple_of(2));
            args.first().into_iter().chain(other).flatten().collect()
        }
        _ => args.iter().flatten().collect(),
    };
    let mut types = Vec::with_capacity(results.len().saturating_add(1));
    if let ("DIVIDE", Some(a), Some(b)) = (up, arg(args, 0), arg(args, 1)) {
        types.push(of(a).zip(of(b)).map(|(a, b)| arithmetic_type("/", a, b)));
    }
    types.extend(results.into_iter().filter(|e| !says_nothing(e)).map(&mut of));
    given_type(up, types.into_iter())
}

/// Whether `e`, or a variable of `env` it names that is not computed yet, holds a function that [`chooses`].
pub(super) fn chooses_within(e: &Expr, env: &Env, depth: usize) -> bool {
    let Some(d) = depth.checked_add(1).filter(|d| *d <= super::MAX_EXPR_DEPTH) else {
        return true;
    };
    match e {
        Expr::Name { name, .. } => {
            let held = env.iter().rev().find(|(n, _)| n.same_name(name));
            matches!(held, Some((_, Bind::L(l))) if chooses_within(&l.expr, env, d))
        }
        // (a quotient alone chooses nothing, nor does a column looked up)
        Expr::Call { name, args, .. }
            if chooses(name)
                && (args.len() > 2 || !name.eq_ignore_ascii_case("DIVIDE"))
                && (args.len().is_multiple_of(2) || !name.eq_ignore_ascii_case("LOOKUPVALUE")) =>
        {
            true
        }
        e => super::once::inside(e)
            .into_iter()
            .any(|x| chooses_within(x, env, d)),
    }
}

impl Engine<'_, '_> {
    /// The one type of what the function `up` gives over `args` in the scope `s`, by [`Engine::type_among`]; `None`: that of a result
    /// is not known.
    pub(super) fn type_chosen(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Option<Option<DataType>> {
        let mut known = true;
        let to = type_given(up, args, |e| {
            let t = self.type_among(e, (s.rc, Some(s.fc)), s.env);
            known &= t.is_some();
            t
        });
        known.then_some(to)
    }
}

/// Whether `e` is a result that has no type of its own: `BLANK()`, or an error.
pub(super) fn says_nothing(e: &Expr) -> bool {
    is_blank_call(e) || matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("ERROR"))
}

/// The alternate result of `e`, a `DIVIDE`: a number there is an amount where the quotient is one ([`given_type`]).
pub(super) fn alternate(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DIVIDE") => arg(args, 2),
        _ => None,
    }
}

/// `DIVIDE` as `e` is written, without its alternate result.
pub(super) fn quotient_of(e: &Expr) -> Expr {
    let mut e = e.clone();
    if let Expr::Call { args, .. } = &mut e {
        args.truncate(2);
    }
    e
}

/// Whether `e` is `BLANK()`.
pub(super) fn is_blank_call(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, args, .. } if args.is_empty() && name.eq_ignore_ascii_case("BLANK"))
}

/// The type of `a op b` for `+`, `-`, `*` and `/`. Numbers: the engine's rules, as the evaluator
/// applies them (`currency::binary_kind`: Currency × Currency is a double, Currency × double is
/// Currency, …).
pub(super) fn arithmetic_type(op: &str, a: DataType, b: DataType) -> DataType {
    use DataType as D;
    let kind = |t: DataType| match t {
        D::Int64 | D::Boolean => Some(currency::Kind::Int),
        D::Decimal => Some(currency::Kind::Currency),
        D::Double => Some(currency::Kind::Real),
        _ => None,
    };
    let c = op.chars().next().unwrap_or('+');
    match (a, b) {
        // a date plus a number, or a date minus anything, is a date; a number minus a date is a
        // number (Desktop 2.159)
        (D::DateTime, _) | (_, D::DateTime) if c == '+' => D::DateTime,
        (D::DateTime, _) if c == '-' => D::DateTime,
        (D::Decimal, D::DateTime) | (D::DateTime, D::Decimal) if c == '*' => D::Decimal,
        _ => match (kind(a), kind(b)) {
            (Some(ka), Some(kb)) => match currency::binary_kind(c, ka, kb) {
                currency::Kind::Int => D::Int64,
                currency::Kind::Currency => D::Decimal,
                currency::Kind::Real | currency::Kind::Date => D::Double,
            },
            _ => D::Double,
        },
    }
}

/// The type of the values of `GENERATESERIES` whose start, end and increment are of the types `of`, as [`Engine::series`] makes
/// them: dates from or to a date, amounts when one of the three is, whole numbers when all are.
fn series_type(of: &[DataType]) -> Option<DataType> {
    use DataType as D;
    if of.iter().take(2).any(|t| *t == D::DateTime) {
        return Some(D::DateTime);
    }
    let any = |t: DataType| of.contains(&t);
    Some(if any(D::Decimal) {
        D::Decimal
    } else if any(D::Double) || any(D::DateTime) {
        D::Double
    } else if of.iter().all(|t| *t == D::Int64) {
        D::Int64
    } else {
        return None;
    })
}

/// The type of a value that is one of two types: a number type wide enough for both (an integer
/// and a Currency make a Currency, a double wins), else the type they share.
fn widen(a: Option<DataType>, b: Option<DataType>) -> Option<DataType> {
    use DataType as D;
    let num = |t: DataType| match t {
        D::Int64 | D::Boolean => Some(0),
        D::Decimal => Some(1),
        D::Double => Some(2),
        _ => None,
    };
    match (a, b) {
        (Some(x), Some(y)) if x == y => Some(x),
        (Some(x), Some(y)) => match (num(x), num(y)) {
            (Some(i), Some(j)) => Some(match i.max(j) {
                0 => D::Int64,
                1 => D::Decimal,
                _ => D::Double,
            }),
            _ => None,
        },
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::sort_tests::{TEXTS, splitmix};
    use super::super::V;
    use super::{parse_date_text, sort_cmp, sort_rows};
    use bicraft_locale::collation::TextOrder;
    use std::cmp::Ordering;

    #[test]
    fn dates_and_sort_order() {
        assert_eq!(parse_date_text("2024-01-01"), Some(45_292.0));
        assert_eq!(parse_date_text("2024-01-01 12:00:00"), Some(45_292.5));
        assert_eq!(parse_date_text("x"), None);
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Blank, &V::Num(-5.0)),
            Ordering::Less
        );
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Num(2.0), &V::Text("a".into())),
            Ordering::Less
        );
        assert_eq!(
            sort_cmp(TextOrder::default(), &V::Text("B".into()), &V::Text("a".into())),
            Ordering::Greater
        );
    }

    #[test]
    fn rows_sort_by_their_order_keys_as_the_values_compare() {
        for case in 0..150u64 {
            let seed = splitmix(case);
            // each language's own letters, and accents compared from the end (fr)
            let lang = TextOrder::for_culture(
                [None, Some("fr-FR"), Some("tr-TR"), Some("da-DK")][(seed >> 5) as usize % 4],
            );
            let n = [0, 1, 2, 31, 33, 64, 600, 2_000][(case % 8) as usize];
            // each key: its direction, whether it is a stored column's, the values it holds
            let keys: Vec<(bool, bool, u64)> = (0..1 + seed % 3)
                .map(|k| splitmix(seed ^ k))
                .map(|r| (r % 2 == 0, r >> 8 & 1 == 0, (r >> 16) % 4))
                .collect();
            let value = |kind: u64, r: u64| match (kind, r % 11) {
                (_, 0) => V::Blank,
                (0 | 1, _) | (3, 1..=3) => {
                    V::Text(format!("{}{}", TEXTS[(r >> 8) as usize % 30], (r >> 20) % 4))
                }
                (_, 4 | 5) => V::Num([f64::INFINITY, -0.0, 0.0, 2.0][(r >> 8) as usize % 4]),
                (_, 6 | 7) => V::Cur((r >> 8) as i64 % 9 * 5_000),
                (3, 8) => V::Bool(r >> 8 & 1 == 0),
                _ => V::Date((r >> 8) as f64 % 5.0),
            };
            let rows: Vec<Vec<V>> = (0..n)
                .map(|r| {
                    keys.iter()
                        .enumerate()
                        .map(|(k, (_, _, kind))| value(*kind, splitmix(seed ^ (r << 9) ^ k as u64)))
                        .collect()
                })
                .collect();
            let mut want: Vec<usize> = (0..rows.len()).collect();
            want.sort_by(|a, b| {
                for (k, (desc, stored, _)) in keys.iter().enumerate() {
                    let o = match (&rows[*a][k], &rows[*b][k]) {
                        (V::Text(x), V::Text(y)) if *stored => lang.compare(x, y),
                        (x, y) => sort_cmp(lang, x, y),
                    };
                    let o = if *desc { o.reverse() } else { o };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                Ordering::Equal
            });
            let mut got: Vec<usize> = (0..rows.len()).collect();
            let directions: Vec<(bool, bool)> = keys.iter().map(|k| (k.0, k.1)).collect();
            sort_rows(lang, &mut got, &directions, &|r, k| &rows[r][k]);
            assert_eq!(got, want, "case {case}: {n} rows, keys {keys:?}");
        }
    }
}

#[cfg(test)]
#[path = "preview_eval_tables_judge.rs"]
mod judge;
#[cfg(test)]
pub(in crate::preview::general) use judge::stored_row_key;
