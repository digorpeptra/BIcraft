//! Window, grouping, join and balance functions of the DAX evaluator ([`super`]): `OFFSET`,
//! `INDEX`, `WINDOW`, `RANK`, `ROWNUMBER` (with `ORDERBY`, `PARTITIONBY`, `MATCHBY`), `GROUPBY`
//! with `CURRENTGROUP()`, `NATURALINNERJOIN`, `NATURALLEFTOUTERJOIN`, `OPENINGBALANCEMONTH`,
//! `OPENINGBALANCEQUARTER`, `OPENINGBALANCEYEAR`, `CLOSINGBALANCEMONTH`, `CLOSINGBALANCEQUARTER`
//! and `CLOSINGBALANCEYEAR` (`OPENINGBALANCEWEEK`, `CLOSINGBALANCEWEEK` and the balances over a
//! calendar go to `preview_eval_calendar.rs`).
//!
//! Semantics from the public DAX reference (Microsoft Learn):
//! - A window function sorts the rows of its relation (omitted: `ALLSELECTED` of the
//!   `ORDERBY`/`PARTITIONBY` columns, which must then be columns of one table) within each
//!   partition by the `ORDERBY` expressions (omitted: every relation column not in
//!   `PARTITIONBY`, ascending). Blanks: `DEFAULT` puts a blank number between the negative
//!   numbers and zero and a blank text before every text (reversed when descending), `FIRST` and
//!   `LAST` put blanks first or last in either direction; a blanks keyword inside `ORDERBY` wins
//!   over the function's.
//! - `OFFSET`, `INDEX`, `WINDOW` and `ROWNUMBER` need a total order: when the order keys do not
//!   tell the rows of a partition apart, the fewest relation columns that do are appended
//!   (ascending), else `MATCHBY` columns; rows that nothing tells apart are an error.
//! - `MATCHBY` with `PARTITIONBY` tells every row of the relation apart, or the call is an error.
//! - The current row is found from the outer value of each of its key columns: the relation's
//!   columns (`OFFSET`, `WINDOW` with a relative bound), the `ORDERBY`/`PARTITIONBY`/`MATCHBY`
//!   columns (`RANK`, `ROWNUMBER`), the `PARTITIONBY` columns only (`INDEX`, `WINDOW` with two
//!   absolute bounds), or `MATCHBY` and `PARTITIONBY` when `MATCHBY` is given. The outer value is
//!   the innermost row context's value of that column, else the column's one value in the filter
//!   context, or the one that the filters on the column itself leave, whose rows another filter hides
//!   (the cell of a visual); a column with several values there is free, and every row whose free columns hold
//!   one of those values is a current row: table functions return the union of their rows
//!   (without repeats), `RANK` and `ROWNUMBER` their value when all agree, else blank (a total
//!   row). A current row that is not in the relation gives an empty table or blank.
//! - `RANK` ties: `SKIP` (the default) counts the rows ordered strictly before, `DENSE` the
//!   distinct order keys before. `WINDOW` bounds: `REL` counts from the current row, `ABS` from
//!   the partition's start (1-based, 0 is 1) or its end (negative); the window is clipped to the
//!   partition, empty when it lies outside or starts after it ends. `INDEX(0)` or a blank position
//!   is empty.
//! - `GROUPBY(table, columns…, name, expression…)`: the existing combinations of the group-by
//!   columns (columns of the table or of tables it reaches through many-to-one relationships) in
//!   the table's order of first appearance; each expression sees the group's rows as
//!   `CURRENTGROUP()`.
//! - The natural joins match the columns both tables share by lineage (a model table also carries
//!   the columns of the tables it reaches through many-to-one relationships), blank matching
//!   blank; the result has the left table's columns, the join columns the left table only reaches
//!   through a relationship, then the right table's other columns. `NATURALLEFTOUTERJOIN` keeps
//!   the left rows without a match, with blanks on the right.
//! - `OPENINGBALANCE{MONTH,QUARTER,YEAR}(expression, dates [, filter] [, year_end])` evaluate the
//!   expression on the day before the period that holds the first of the dates (the end of the
//!   previous period), `CLOSINGBALANCE*` on the last date of the column in the period that holds
//!   the last of the dates; like `CALCULATE` (context transition, then the filter).
//!
//! The visual-calculation forms (an axis such as `ROWS`, a reset such as `HIGHESTPARENT` or a
//! number after the relation) are an error here: the reference makes them available in visual
//! calculations only, which `preview_viscalc.rs` evaluates.

#[cfg(test)]
use bicraft_locale::collation::TextOrder;
use bicraft_model::NameCase;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::Fail;
use super::{
    ColId, Engine, Narrowed, Scope, TCol, Tab, V, arg, dax_error, descends, keyword, num, unsupported,
};

/// The environment name `CURRENTGROUP()` reads (not a name DAX can spell).
pub(super) const CURRENT_GROUP: &str = "\u{1}currentgroup";
/// Largest position or shift that can still land in a partition (larger ones are clipped here).
const MAX_SHIFT: f64 = 1.0e15;

/// Table functions this module evaluates.
pub(super) fn handles_table(up: &str) -> bool {
    matches!(
        up,
        "OFFSET"
            | "INDEX"
            | "WINDOW"
            | "GROUPBY"
            | "CURRENTGROUP"
            | "NATURALINNERJOIN"
            | "NATURALLEFTOUTERJOIN"
    )
}

/// Scalar functions this module evaluates.
pub(super) fn handles_scalar(up: &str) -> bool {
    matches!(
        up,
        "RANK"
            | "ROWNUMBER"
            | "OPENINGBALANCEMONTH"
            | "OPENINGBALANCEQUARTER"
            | "OPENINGBALANCEYEAR"
            | "CLOSINGBALANCEMONTH"
            | "CLOSINGBALANCEQUARTER"
            | "CLOSINGBALANCEYEAR"
            | "OPENINGBALANCEWEEK"
            | "CLOSINGBALANCEWEEK"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Blanks {
    Default,
    First,
    Last,
}

fn blanks_of(k: &str) -> Option<Blanks> {
    match k {
        "DEFAULT" | "KEEP" => Some(Blanks::Default),
        "FIRST" => Some(Blanks::First),
        "LAST" => Some(Blanks::Last),
        _ => None,
    }
}

/// The axis and reset keywords of the visual-calculation forms (`ROWS`, `COLUMNS`, `ROWPAGES`,
/// `NONE`, `HIGHESTPARENT`, `LOWESTPARENT`).
fn is_visual_keyword(k: &str) -> bool {
    matches!(
        k,
        "ROWS" | "COLUMNS" | "ROWPAGES" | "NONE" | "HIGHESTPARENT" | "LOWESTPARENT"
    )
}

/// One `ORDERBY` expression.
pub(super) struct OrderKey<'e> {
    pub(super) expr: &'e Expr,
    pub(super) desc: bool,
    pub(super) blanks: Option<Blanks>,
}

/// The arguments of a window function after its leading scalars, told apart by shape.
pub(super) struct Clauses<'e> {
    pub(super) relation: Option<&'e Expr>,
    pub(super) order: Vec<OrderKey<'e>>,
    pub(super) blanks: Blanks,
    pub(super) partition: Vec<&'e Expr>,
    pub(super) matchby: Vec<&'e Expr>,
    pub(super) dense: bool,
}

/// Why a window function has no current row: no column of its relation is one of the model, so nothing says which of its rows
/// that is. Power BI Desktop 2.161.851.0 refuses `ROWNUMBER` there, as `OFFSET`.
pub(super) fn no_current_row(f: &str) -> String {
    format!("{f}(): every column of the relation was added by a table function")
}

/// A column two joined tables have in common.
#[derive(Clone, PartialEq)]
enum Common {
    /// The same column of the model.
    Of(ColId),
    /// Columns made in the query, of one name (in lower case).
    Named(String),
}

impl Common {
    fn is(&self, c: &TCol) -> bool {
        match self {
            Common::Of(id) => c.lin == Some(*id),
            Common::Named(n) => c.lin.is_none() && c.name.as_ref().is_some_and(|x| x.to_lowercase() == *n),
        }
    }
}

/// How deep the calls of an expression are followed.
const MAX_NESTED: usize = 256;

/// Whether `text`, or `e` that it was parsed to, asks for `ALLSELECTED`: by its name, or by a window function without a relation,
/// which is then `ALLSELECTED` of the columns of its clauses (https://learn.microsoft.com/dax/window-function-dax).
pub(super) fn goes_back(text: &str, e: impl FnOnce() -> Vec<Expr>) -> bool {
    let up = text.to_ascii_uppercase();
    let windows = ["OFFSET", "INDEX", "WINDOW", "RANK", "ROWNUMBER"];
    up.contains("ALLSELECTED")
        || windows.iter().any(|w| up.contains(w)) && e().iter().any(|e| relation_left_out(e, 0))
}

/// Whether `e` calls a window function without its relation.
fn relation_left_out(e: &Expr, depth: usize) -> bool {
    let own = match e {
        Expr::Call { name, args, .. } => no_relation(&name.to_ascii_uppercase(), args),
        _ => false,
    };
    let d = depth.saturating_add(1);
    own || depth > MAX_NESTED
        || super::once::inside(e)
            .into_iter()
            .any(|x| relation_left_out(x, d))
}

fn no_relation(up: &str, args: &[Option<Expr>]) -> bool {
    let bound = |i: usize| match arg(args, i).and_then(keyword).as_deref() {
        Some("ABS" | "REL") => i.saturating_add(1),
        _ => i,
    };
    let from = match up {
        "RANK" | "ROWNUMBER" => 0,
        "OFFSET" | "INDEX" => 1,
        // (its two bounds, each with its kind or not)
        "WINDOW" => bound(bound(1).saturating_add(1)),
        _ => return false,
    };
    let words = ["DENSE", "SKIP", "KEEP", "DEFAULT", "FIRST", "LAST"];
    !args.iter().skip(from).flatten().any(|a| match a {
        Expr::Call { name, .. } => !["ORDERBY", "PARTITIONBY", "MATCHBY"]
            .iter()
            .any(|c| name.eq_ignore_ascii_case(c)),
        Expr::Name { name, quoted, .. } => *quoted || !words.iter().any(|w| name.eq_ignore_ascii_case(w)),
        Expr::TableCtor { .. } | Expr::Var { .. } => true,
        _ => false,
    })
}

impl Engine<'_, '_> {
    /// A bare keyword argument (`DESC`, `DENSE`…): a name that is no variable and no table.
    fn window_keyword(&self, e: &Expr, s: &Scope) -> Option<String> {
        match e {
            Expr::Name { name, quoted, .. }
                if !*quoted
                    && !s.env.iter().any(|(n, _)| n.same_name(name))
                    && self.table_id(name).is_none() =>
            {
                keyword(e)
            }
            _ => None,
        }
    }

    pub(super) fn clauses<'e>(
        &self,
        args: &'e [Option<Expr>],
        from: usize,
        f: &str,
        s: &Scope,
        ranked: bool,
    ) -> Result<Clauses<'e>, Fail> {
        let mut c = Clauses {
            relation: None,
            order: Vec::new(),
            blanks: Blanks::Default,
            partition: Vec::new(),
            matchby: Vec::new(),
            dense: false,
        };
        for i in from..args.len() {
            let Some(a) = arg(args, i) else {
                continue;
            };
            if let Expr::Call {
                name, args: inner, ..
            } = a
            {
                match name.to_ascii_uppercase().as_str() {
                    "ORDERBY" => {
                        self.order_keys(inner, s, &mut c.order)?;
                        continue;
                    }
                    "PARTITIONBY" => {
                        c.partition.extend(inner.iter().flatten());
                        continue;
                    }
                    "MATCHBY" => {
                        c.matchby.extend(inner.iter().flatten());
                        continue;
                    }
                    _ => {}
                }
            }
            if let Some(k) = self.window_keyword(a, s) {
                match k.as_str() {
                    "DENSE" if ranked => c.dense = true,
                    "SKIP" if ranked => c.dense = false,
                    other => match blanks_of(other) {
                        Some(b) => c.blanks = b,
                        None if is_visual_keyword(other) => {
                            return dax_error(format!(
                                "{f}(): `{other}` is an axis or a reset of visual calculations and \
                                 can only be used in a visual calculation"
                            ));
                        }
                        None => return unsupported(format!("{f}() with `{other}`")),
                    },
                }
                continue;
            }
            if c.relation.is_some() {
                return dax_error(format!(
                    "{f}(): a reset argument can only be used in a visual calculation"
                ));
            }
            c.relation = Some(a);
        }
        Ok(c)
    }

    /// The expressions of an `ORDERBY(expression [, ASC|DESC [, blanks]] …)`.
    fn order_keys<'e>(
        &self,
        args: &'e [Option<Expr>],
        s: &Scope,
        out: &mut Vec<OrderKey<'e>>,
    ) -> Result<(), Fail> {
        let mut i = 0usize;
        while i < args.len() {
            let Some(e) = arg(args, i) else {
                i = i.saturating_add(1);
                continue;
            };
            i = i.saturating_add(1);
            let mut key = OrderKey {
                expr: e,
                desc: false,
                blanks: None,
            };
            if let Some(o) = arg(args, i) {
                let desc = match o {
                    Expr::Bool { value, .. } => Some(!*value),
                    Expr::Number { text, .. } => match text.trim() {
                        "0" => Some(true),
                        "1" => Some(false),
                        _ => None,
                    },
                    Expr::Call { .. } => descends(o),
                    other => match self.window_keyword(other, s).as_deref() {
                        Some("ASC") => Some(false),
                        Some("DESC") => Some(true),
                        _ => None,
                    },
                };
                if let Some(d) = desc {
                    key.desc = d;
                    i = i.saturating_add(1);
                    if let Some(b) = arg(args, i)
                        .and_then(|b| self.window_keyword(b, s))
                        .and_then(|k| blanks_of(&k))
                    {
                        key.blanks = Some(b);
                        i = i.saturating_add(1);
                    }
                }
            }
            out.push(key);
        }
        Ok(())
    }

    /// `ALLSELECTED(columns)`, columns of one table (also the relation a window function defaults
    /// to): their values, or existing combinations, that the visual's or the query's outer filters leave.
    pub(super) fn allselected_cols(&mut self, cols: &[ColId], fc: &super::FCtx) -> Result<Tab, Fail> {
        let outer = self.back_for_rows(fc, &cols.iter().copied().collect())?;
        self.combinations_under(cols, &outer)
    }

    /// `ALLSELECTED(columns)` as written. Of several columns, the filters on the other columns of their table are not kept: under
    /// two keys of the towns, `ALLSELECTED(Town[Land], Town[Town])` lists every town (Power BI Desktop 2.161.851.0, 2027-01-01;
    /// docs/formats/dax-functions.md, "What `ALLSELECTED` goes back to").
    pub(super) fn allselected_of(&mut self, cols: &[ColId], fc: &super::FCtx) -> Result<Tab, Fail> {
        let mut outer = self.back_for_rows(fc, &cols.iter().copied().collect())?;
        let others = self.others_of(cols)?;
        outer
            .filters
            .retain(|f| !f.cols.iter().all(|c| others.contains(c)));
        self.combinations_under(cols, &outer)
    }

    /// The columns of the table of `cols` that are not among them; none of one column alone, of which nobody asked.
    pub(super) fn others_of(&mut self, cols: &[ColId]) -> Result<std::collections::HashSet<ColId>, Fail> {
        let [first, _, ..] = cols else {
            return Ok(Default::default());
        };
        let t = self.col_table(*first)?;
        Ok((self.table_cols(t).into_iter())
            .filter(|c| !cols.contains(c))
            .collect())
    }

    /// The values of `cols`, or the combinations there are, under the filters `outer`.
    fn combinations_under(&mut self, cols: &[ColId], outer: &super::FCtx) -> Result<Tab, Fail> {
        if outer.filters.is_empty() {
            return self.all_tuples(cols);
        }
        if let [c] = cols {
            let codes = self.values_codes(outer, *c, true)?;
            return Ok(Tab::of_codes(*c, self.col(*c)?, codes));
        }
        let Some(t) = cols.first().map(|c| self.col_table(*c)).transpose()? else {
            return unsupported("ALLSELECTED() without columns");
        };
        for c in cols {
            if self.col_table(*c)? != t {
                return dax_error("ALLSELECTED() takes columns of one table");
            }
        }
        let combos = self.combos(outer, cols, Narrowed::All, None)?;
        let code = |i: usize| move |k: &[u32]| k.get(i).copied().unwrap_or(0);
        let codes = (0..cols.len())
            .map(|i| Arc::new(combos.iter().map(code(i)).collect()))
            .collect();
        self.codes_tab(cols, codes)
    }

    /// Whether the bound of `WINDOW` at the place `i` of `args` is counted from the start of the partition (`ABS`); `i` is
    /// then the place after it and its type.
    pub(super) fn window_bound(&self, args: &[Option<Expr>], i: &mut usize, s: &Scope) -> bool {
        *i = i.saturating_add(1);
        let mut abs = false;
        if let Some(k) = arg(args, *i).and_then(|e| self.window_keyword(e, s)) {
            match k.as_str() {
                "ABS" => {
                    abs = true;
                    *i = i.saturating_add(1);
                }
                "REL" => *i = i.saturating_add(1),
                _ => {}
            }
        } else if arg(args, *i).is_none() && *i < args.len() {
            // an empty type: REL
            *i = i.saturating_add(1);
        }
        abs
    }
}

/// What a natural join is by: the columns its sides share, and those it gives.
pub(super) struct Shared {
    common: Vec<Common>,
    /// The columns shared that the rows of the first side only lead to.
    pub(super) extra: Vec<ColId>,
    /// The columns of the second side that are not shared.
    pub(super) rkeep: Vec<usize>,
    pub(super) cols: Vec<TCol>,
}

impl Shared {
    /// Of two sides: the columns of each, and those its rows lead to.
    pub(super) fn of(
        up: &str,
        (lcols, lreach): (&[TCol], &[ColId]),
        (rcols, rreach): (&[TCol], &[ColId]),
    ) -> Result<Shared, Fail> {
        let lineage = |cols: &[TCol], reach: &[ColId]| -> Vec<ColId> {
            cols.iter()
                .filter_map(|c| c.lin)
                .chain(reach.iter().copied())
                .collect()
        };
        let (llin, rlin) = (lineage(lcols, lreach), lineage(rcols, rreach));
        let named = |c: &TCol| match (c.lin, &c.name) {
            (None, Some(n)) => Some(Common::Named(n.to_lowercase())),
            _ => None,
        };
        let made: Vec<Common> = rcols.iter().filter_map(named).collect();
        let common: Vec<Common> = llin
            .iter()
            .filter(|c| rlin.contains(c))
            .map(|c| Common::Of(*c))
            .chain(lcols.iter().filter_map(named).filter(|c| made.contains(c)))
            .collect();
        if common.is_empty() {
            return dax_error(format!("{up}() needs at least one common join column"));
        }
        // output columns: the left ones, the join columns the left side only reaches, the right
        // side's other own columns
        let extra: Vec<ColId> = common
            .iter()
            .filter(|c| !lcols.iter().any(|x| c.is(x)))
            .filter_map(|c| match c {
                Common::Of(c) => Some(*c),
                Common::Named(_) => None,
            })
            .collect();
        let rkeep: Vec<usize> = (0..rcols.len())
            .filter(|p| rcols.get(*p).is_none_or(|c| !common.iter().any(|x| x.is(c))))
            .collect();
        let mut cols: Vec<TCol> = lcols.to_vec();
        cols.extend(extra.iter().map(|c| TCol::of(*c)));
        cols.extend(rkeep.iter().filter_map(|p| rcols.get(*p).cloned()));
        Ok(Shared {
            common,
            extra,
            rkeep,
            cols,
        })
    }

    /// Where each column shared is among those of a side, `cols`, or which column of the model its rows lead to.
    pub(super) fn places(&self, cols: &[TCol]) -> Vec<Result<usize, ColId>> {
        let of = |c: &Common| match (cols.iter().position(|x| c.is(x)), c) {
            (Some(i), _) => Ok(i),
            (None, Common::Of(c)) => Err(*c),
            // (one is shared where both sides have it)
            (None, Common::Named(_)) => Ok(usize::MAX),
        };
        self.common.iter().map(of).collect()
    }
}

/// A shift or position argument, truncated (and clipped far outside any partition); `None`:
/// blank or not a number.
pub(super) fn shift_arg(v: &V) -> Result<Option<i128>, Fail> {
    Ok(match num(v)? {
        Some(x) if !x.is_nan() => Some(x.trunc().clamp(-MAX_SHIFT, MAX_SHIFT) as i128),
        _ => None,
    })
}

/// `pos + d` when it is a position.
pub(super) fn shifted(pos: usize, d: i128) -> Option<usize> {
    usize::try_from(i128::try_from(pos).ok()?.checked_add(d)?).ok()
}

/// The position of the absolute (1-based, negative from the end) position `k` in `len` rows.
pub(super) fn absolute(k: i128, len: usize) -> Option<usize> {
    let len = i128::try_from(len).ok()?;
    let p = if k > 0 {
        k.checked_sub(1)?
    } else {
        len.checked_add(k)?
    };
    if p < 0 || p >= len {
        return None;
    }
    usize::try_from(p).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blanks_order_between_negatives_and_zero() {
        let mut v = vec![V::Num(1.0), V::Blank, V::Num(-2.0), V::Num(0.0)];
        v.sort_by(|a, b| order_cmp(TextOrder::default(), a, b, false, Blanks::Default));
        assert_eq!(v, vec![V::Num(-2.0), V::Blank, V::Num(0.0), V::Num(1.0)]);
        v.sort_by(|a, b| order_cmp(TextOrder::default(), a, b, true, Blanks::Default));
        assert_eq!(v, vec![V::Num(1.0), V::Num(0.0), V::Blank, V::Num(-2.0)]);
        v.sort_by(|a, b| order_cmp(TextOrder::default(), a, b, true, Blanks::First));
        assert_eq!(v.first(), Some(&V::Blank));
        v.sort_by(|a, b| order_cmp(TextOrder::default(), a, b, false, Blanks::Last));
        assert_eq!(v.last(), Some(&V::Blank));
        let mut t = [V::Text("b".into()), V::Blank, V::Text(String::new())];
        t.sort_by(|a, b| order_cmp(TextOrder::default(), a, b, false, Blanks::Default));
        assert_eq!(t.first(), Some(&V::Blank));
    }

    #[test]
    fn positions_never_overflow() {
        assert_eq!(absolute(1, 3), Some(0));
        assert_eq!(absolute(-1, 3), Some(2));
        assert_eq!(absolute(4, 3), None);
        assert_eq!(absolute(-4, 3), None);
        assert_eq!(absolute(i128::MIN, 3), None);
        assert_eq!(shifted(0, -1), None);
        assert_eq!(shifted(usize::MAX, i128::MAX), None);
        assert_eq!(shift_arg(&V::Num(f64::NAN)).ok(), Some(None));
        assert_eq!(
            shift_arg(&V::Num(f64::NEG_INFINITY)).ok(),
            Some(Some(-1_000_000_000_000_000))
        );
        assert_eq!(shift_arg(&V::Num(1e300)).ok(), Some(Some(1_000_000_000_000_000)));
    }
}

#[cfg(test)]
#[path = "preview_eval_window_judge.rs"]
mod judge;
#[cfg(test)]
pub(in crate::preview::general) use judge::order_cmp;
