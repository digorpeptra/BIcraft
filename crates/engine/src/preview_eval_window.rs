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

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::system::TextStorage;

use super::super::Fail;
use super::super::store::Key;
use super::storage::rowlist::page::BlankPlace;
use super::tables::sort_cmp;
use super::tuples::Tuples;
use super::{
    Bind, ColId, Engine, Env, FCtx, FKind, Filter, Narrowed, RowB, Scope, TCol, Tab, V, arg, dax_error,
    descends, keyword, lineage_at, need, num, subset, unsupported,
};

#[path = "preview_eval_among.rs"]
pub(super) mod among;
#[path = "preview_eval_arranged.rs"]
pub(super) mod arranged;

/// The environment name `CURRENTGROUP()` reads (not a name DAX can spell).
pub(super) const CURRENT_GROUP: &str = "\u{1}currentgroup";
/// Most rows a natural join builds.
const MAX_JOIN_ROWS: usize = 2_000_000;
/// Widest relation whose pairs of columns are tried as tie-breakers.
const MAX_PAIR_SEARCH: usize = 16;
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

/// Order of two values of an `ORDERBY` key.
fn order_cmp(lang: TextOrder, a: &V, b: &V, desc: bool, blanks: Blanks) -> Ordering {
    match (a.is_blank(), b.is_blank()) {
        (true, true) => Ordering::Equal,
        (false, false) => {
            let o = sort_cmp(lang, a, b);
            if desc { o.reverse() } else { o }
        }
        (blank_a, _) => {
            let other = if blank_a { b } else { a };
            let blank_first = match blanks {
                Blanks::First => true,
                Blanks::Last => false,
                Blanks::Default => {
                    // ascending: a blank number sits between the negative numbers and zero, a
                    // blank text (or boolean) before every value
                    let before = match other {
                        V::Num(x) | V::Date(x) => *x >= 0.0,
                        V::Cur(n) | V::Whole(n) => *n >= 0,
                        V::Large(n) => **n >= 0,
                        _ => true,
                    };
                    before != desc
                }
            };
            match (blank_a, blank_first) {
                (true, true) | (false, false) => Ordering::Less,
                _ => Ordering::Greater,
            }
        }
    }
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

/// Which columns identify the current row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeysOf {
    /// The relation's columns (`OFFSET`, a relative `WINDOW`).
    Relation,
    /// The `ORDERBY`/`PARTITIONBY` columns (`RANK`, `ROWNUMBER`).
    Clauses,
    /// The `PARTITIONBY` columns (`INDEX`, an absolute `WINDOW`).
    Partition,
}

/// A relation sorted into partitions, for one row.
struct Sorted {
    tab: Tab,
    /// Partitions, each its rows (positions in `tab`) in order.
    parts: Vec<Vec<usize>>,
    /// Per row: its partition and its position there.
    at: Vec<(usize, usize)>,
    /// The rank keys (`ORDERBY` values only, without tie-breakers), column by column.
    order: Vec<Vec<V>>,
    dirs: Vec<(bool, Blanks)>,
    /// The order of texts among them.
    lang: TextOrder,
    /// The rows that are current rows.
    current: Vec<usize>,
    /// The relation's columns that tell apart the rows equal in the order asked for.
    tie: Vec<usize>,
}

/// The clauses of a window function, their values in each row of its relation.
struct Written {
    part: Vec<ClauseCol>,
    /// None: the relation's columns, in turn.
    order: Vec<ClauseCol>,
    dirs: Vec<(bool, Blanks)>,
    matchby: Vec<ClauseCol>,
    blanks: Blanks,
}

/// Why a window function has no current row: no column of its relation is one of the model, so nothing says which of its rows
/// that is. Power BI Desktop 2.161.851.0 refuses `ROWNUMBER` there, as `OFFSET`.
pub(super) fn no_current_row(f: &str) -> String {
    format!("{f}(): every column of the relation was added by a table function")
}

/// The rows, of `n`, that have the values `bound` says in each column.
fn current_of(
    n: usize,
    bound: &[(impl std::borrow::Borrow<Vec<V>>, Outer)],
    text_keys: &TextStorage,
) -> Vec<usize> {
    let holds = |r: &usize| {
        bound.iter().all(|(v, o)| {
            let k = v.borrow().get(*r).and_then(|v| v.stored_key(text_keys));
            match o {
                Ok(x) => k == *x,
                Err(set) => set.contains(&k),
            }
        })
    };
    (0..n).filter(holds).collect()
}

/// The rank (`Some(true)`: dense) or the number of the rows `current` of `w`; blank where they disagree, on a total row.
fn placed_at(w: &Sorted, current: &[usize], rank: Option<bool>) -> V {
    let mut found: Option<usize> = None;
    for r in current {
        let Some((p, pos)) = w.at.get(*r).copied() else {
            continue;
        };
        let v = match rank {
            Some(dense) => {
                let Some(rows) = w.parts.get(p) else { continue };
                rank_at(w, rows, pos, dense)
            }
            None => pos.saturating_add(1),
        };
        match found {
            None => found = Some(v),
            Some(x) if x != v => return V::Blank,
            Some(_) => {}
        }
    }
    found.map_or(V::Blank, |x| V::Num(x as f64))
}

/// A relation sorted into partitions, and its current rows: made for this row by the general evaluator,
/// or kept for every row that sees the same (`preview_eval_arranged.rs`).
enum Placed {
    Each(Sorted),
    Once(Rc<arranged::Arranged>, Vec<usize>),
}

impl Placed {
    fn tab(&self) -> &Tab {
        match self {
            Placed::Each(w) => &w.tab,
            Placed::Once(w, _) => &w.tab,
        }
    }

    fn current(&self) -> &[usize] {
        match self {
            Placed::Each(w) => &w.current,
            Placed::Once(_, current) => current,
        }
    }

    /// The partition of row `r` and its position there.
    fn at(&self, r: usize) -> Option<(usize, usize)> {
        match self {
            Placed::Each(w) => w.at.get(r).copied(),
            Placed::Once(w, _) => w.at(r),
        }
    }

    /// The rows of partition `p`.
    fn len(&self, p: usize) -> usize {
        match self {
            Placed::Each(w) => w.parts.get(p).map_or(0, Vec::len),
            Placed::Once(w, _) => w.part(p).len(),
        }
    }

    /// The row at position `i` of partition `p`.
    fn row(&self, p: usize, i: usize) -> Option<usize> {
        match self {
            Placed::Each(w) => w.parts.get(p)?.get(i).copied(),
            Placed::Once(w, _) => w.part(p).get(i).map(|r| *r as usize),
        }
    }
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

/// A row's values as keys (blank: `None`).
type RowKey = Vec<Option<Key>>;
/// The outer value of a key column (as a key), or the values it may take when it is free.
type Outer = Result<Option<Key>, HashSet<Option<Key>>>;
/// The columns that tell a current row, with their values in each row.
type Tellers = Vec<(ColId, Vec<V>)>;
/// A join side: its columns, its rows, and the columns its rows reach (with their values).
type Side = (Vec<TCol>, Tuples, Vec<(ColId, Vec<V>)>);

/// Values of a clause column for each row, with the column's lineage when it is one.
struct ClauseCol {
    vals: Vec<V>,
    lin: Option<ColId>,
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
                    && !s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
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
        let outer = self.back_of(fc);
        Self::check_told(&outer, None)?;
        if outer.filters.is_empty() {
            return self.all_tuples(cols);
        }
        if let [c] = cols {
            let codes = self.values_codes(&outer, *c, true)?;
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
        let combos = self.combos(&outer, cols, Narrowed::All, None)?;
        let code = |i: usize| move |k: &[u32]| k.get(i).copied().unwrap_or(0);
        let codes = (0..cols.len())
            .map(|i| Arc::new(combos.iter().map(code(i)).collect()))
            .collect();
        self.codes_tab(cols, codes)
    }

    /// The model column `T[c]` names (not a measure).
    fn model_col(&mut self, e: &Expr) -> Option<ColId> {
        match e {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => self.col_id(t, name),
            _ => None,
        }
    }

    /// The values of `e` for each row of `tab` (columns `cols`): a column of the
    /// relation (by lineage, or by name for `[c]`), a column of a table the rows reach through
    /// many-to-one relationships, or any expression in the row context of each row.
    fn clause_col(&mut self, e: &Expr, tab: &Tab, cols: &[TCol], s: &Scope) -> Result<ClauseCol, Fail> {
        if let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        {
            match table {
                None => {
                    if let Some(pos) = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))
                    {
                        let lin = cols.get(pos).and_then(|c| c.lin);
                        return Ok(ClauseCol {
                            vals: self.tab_column(tab, pos)?,
                            lin,
                        });
                    }
                }
                Some(t) => {
                    if let Some(c) = self.col_id(t, name) {
                        if let Some(pos) = lineage_at(cols, c) {
                            return Ok(ClauseCol {
                                vals: self.tab_column(tab, pos)?,
                                lin: Some(c),
                            });
                        }
                        let vals = self.each_with(tab, s, |eng, inner| {
                            let own = inner.rc.last().into_iter().find_map(|b| outer_in(eng, b, c));
                            match own {
                                Some(v) => Ok(v),
                                None => eng.related_value(c, inner.rc, inner.fc, true),
                            }
                        })?;
                        return Ok(ClauseCol { vals, lin: Some(c) });
                    }
                }
            }
        }
        let vals = self.each_scalar(tab, e, s)?;
        Ok(ClauseCol { vals, lin: None })
    }

    /// The outer value of column `c`: the innermost row context's, else its one value in the
    /// filter context; `Err(values)`: free, with the values the filter context leaves.
    fn outer_value(&mut self, c: ColId, keys: &TextStorage, s: &Scope) -> Result<Outer, Fail> {
        for b in s.rc.iter().rev() {
            if let Some(v) = outer_in(self, b, c) {
                return Ok(Ok(v.stored_key(keys)));
            }
        }
        if let Some(code) = self.own_code(c, s.fc)? {
            return Ok(Ok(self.value_of_code(c, code)?.stored_key(keys)));
        }
        let codes = self.values_codes(s.fc, c, true)?;
        let mut vals = Vec::with_capacity(codes.len());
        for code in &codes {
            vals.push(self.value_of_code(c, *code)?);
        }
        match vals.as_slice() {
            [one] => Ok(Ok(one.stored_key(keys))),
            _ => Ok(Err(vals.iter().map(|v| v.stored_key(keys)).collect())),
        }
    }

    /// The one value that the filters of `fc` on column `c` alone leave of it: that of the cell of a visual, though
    /// the filter of another table hides its rows (Power BI Desktop 2.161.851.0, 2026-12-29, G1007).
    fn own_code(&mut self, c: ColId, fc: &FCtx) -> Result<Option<u32>, Fail> {
        let own = |f: &&Filter| f.cols.as_slice() == [c];
        let mut on = fc.filters.iter().filter(own);
        match (on.next(), on.next()) {
            (None, _) => return Ok(None),
            (
                Some(Filter {
                    kind: FKind::Code(x), ..
                }),
                None,
            ) => return Ok(Some(*x)),
            _ => {}
        }
        let mut alone = fc.child();
        alone.filters.retain(|f| own(&f));
        Ok(match self.values_codes(&alone, c, true)?.as_slice() {
            [one] => Some(*one),
            _ => None,
        })
    }

    /// The relation of the window function `f`, `ALLSELECTED` of its columns when it names none ([`goes_back`]).
    fn relation(&mut self, f: &str, c: &Clauses, s: &Scope) -> Result<Tab, Fail> {
        match c.relation {
            Some(e) => self.table(e, s),
            None => {
                if c.order.is_empty() {
                    return dax_error(format!("{f}() needs a relation or an ORDERBY clause"));
                }
                let mut cols = Vec::new();
                for e in c.order.iter().map(|k| k.expr).chain(c.partition.iter().copied()) {
                    let Some(col) = self.model_col(e) else {
                        return dax_error(format!(
                            "{f}() without a relation needs ORDERBY and PARTITIONBY columns of one table"
                        ));
                    };
                    if !cols.contains(&col) {
                        cols.push(col);
                    }
                }
                let t = match cols.first() {
                    Some(first) => self.col_table(*first)?,
                    None => return internal_error(),
                };
                for col in &cols {
                    if self.col_table(*col)? != t {
                        return dax_error(format!(
                            "{f}() without a relation needs ORDERBY and PARTITIONBY columns of one table"
                        ));
                    }
                }
                self.allselected_cols(&cols, s.fc)
            }
        }
    }

    /// The relation of a window function in order, with its current rows.
    fn placed(
        &mut self,
        f: &str,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Placed, Fail> {
        if self.store.is_none() {
            return self.sorted(f, c, keys_of, total, s).map(Placed::Each);
        }
        let w = self.arranged(f, c, keys_of, total, s)?;
        let current = self.current_rows(&w, s)?;
        Ok(Placed::Once(w, current))
    }

    /// Evaluates the relation and clauses of a window function, sorts its partitions and finds
    /// the current rows. `total`: tie-break the order (every function but `RANK`).
    fn sorted(
        &mut self,
        f: &str,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Sorted, Fail> {
        let tab = self.relation(f, c, s)?;
        self.sorted_of(f, tab, c, keys_of, total, s)
    }

    /// [`Engine::sorted`] of the relation `tab`.
    fn sorted_of(
        &mut self,
        f: &str,
        tab: Tab,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Sorted, Fail> {
        let cols = self.tab_cols(&tab);
        // clause values
        let mut part = Vec::with_capacity(c.partition.len());
        for e in &c.partition {
            part.push(self.clause_col(e, &tab, &cols, s)?);
        }
        let mut order = Vec::new();
        let mut dirs = Vec::new();
        for k in &c.order {
            order.push(self.clause_col(k.expr, &tab, &cols, s)?);
            dirs.push((k.desc, k.blanks.unwrap_or(c.blanks)));
        }
        let mut matchby = Vec::with_capacity(c.matchby.len());
        for e in &c.matchby {
            let m = self.clause_col(e, &tab, &cols, s)?;
            // (one that a function of tables made does not tell a row: G986)
            if m.lin.is_none() {
                return dax_error(format!("{f}() MATCHBY takes columns of the model"));
            }
            matchby.push(m);
        }
        let given = Written {
            part,
            order,
            dirs,
            matchby,
            blanks: c.blanks,
        };
        let (mut w, keys) = self.in_partitions(f, tab, given, keys_of, total)?;
        let text_keys = self.text_keys();
        let mut bound: Vec<(Vec<V>, Outer)> = Vec::with_capacity(keys.len());
        for (c, v) in keys {
            bound.push((v, self.outer_value(c, &text_keys, s)?));
        }
        let n = w.at.len();
        self.tick(n.saturating_mul(bound.len().max(1)))?;
        w.current = current_of(n, &bound, &text_keys);
        Ok(w)
    }

    /// The rows of the relation `tab` sorted into partitions by the clauses `given`, its current rows not told; and the
    /// columns that tell a current row, with their values.
    fn in_partitions(
        &mut self,
        f: &str,
        tab: Tab,
        given: Written,
        keys_of: KeysOf,
        total: bool,
    ) -> Result<(Sorted, Tellers), Fail> {
        let Written {
            part,
            mut order,
            mut dirs,
            matchby,
            blanks,
        } = given;
        let cols = self.tab_cols(&tab);
        if keys_of == KeysOf::Clauses && !cols.iter().any(|c| c.lin.is_some()) {
            return dax_error(no_current_row(f));
        }
        let vals = self.tab_values(&tab)?;
        let n = vals.len();
        self.tick(n)?;
        // rows are told apart as the engine identifies stored values, as `DISTINCT` does
        let text_keys = self.text_keys();
        let key_of = |v: &V| v.stored_key(&text_keys);
        if order.is_empty() {
            let in_part: Vec<Option<ColId>> = part.iter().map(|p| p.lin).collect();
            for (pos, col) in cols.iter().enumerate() {
                if col.lin.is_some() && in_part.contains(&col.lin) {
                    continue;
                }
                order.push(ClauseCol {
                    vals: self.tab_column(&tab, pos)?,
                    lin: col.lin,
                });
                dirs.push((false, blanks));
            }
        }
        // partitions, in order of first appearance
        let mut part_ix: HashMap<Vec<Option<Key>>, usize> = HashMap::new();
        let mut parts: Vec<Vec<usize>> = Vec::new();
        let mut part_of = Vec::with_capacity(n);
        for r in 0..n {
            let k: Vec<Option<Key>> = part.iter().map(|p| p.vals.get(r).and_then(key_of)).collect();
            let next = parts.len();
            let ix = *part_ix.entry(k).or_insert(next);
            if ix == next {
                parts.push(Vec::new());
            }
            if let Some(p) = parts.get_mut(ix) {
                p.push(r);
            }
            part_of.push(ix);
        }
        // (`MATCHBY` and `PARTITIONBY` tell the rows apart, whatever the order does: the engine refuses a relation where
        // they do not, `MATCHBY/max` of `crates/dax/tests/oracle/signatures.json`)
        if !matchby.is_empty() {
            self.tick(n.saturating_mul(matchby.len()))?;
            let mut seen: HashSet<(usize, RowKey)> = HashSet::new();
            let alone = (0..n).all(|r| {
                let of: Vec<Option<Key>> = matchby.iter().map(|m| m.vals.get(r).and_then(key_of)).collect();
                seen.insert((part_of.get(r).copied().unwrap_or(0), of))
            });
            if !alone {
                return dax_error(format!(
                    "{f}() MATCHBY columns do not identify the rows of the relation: add those that tell them apart"
                ));
            }
        }
        // tie-breakers: MATCHBY, else the fewest relation columns that tell the rows apart
        let mut tie: Vec<Vec<V>> = Vec::new();
        let mut tie_cols = Vec::new();
        if total {
            let order_keys = |r: usize| -> Vec<Option<Key>> {
                order.iter().map(|o| o.vals.get(r).and_then(key_of)).collect()
            };
            let unique = |extra: &[&Vec<V>]| -> bool {
                let mut seen: HashSet<(usize, RowKey, RowKey)> = HashSet::new();
                (0..n).all(|r| {
                    let x: Vec<Option<Key>> = extra.iter().map(|v| v.get(r).and_then(key_of)).collect();
                    seen.insert((part_of.get(r).copied().unwrap_or(0), order_keys(r), x))
                })
            };
            self.tick(n.saturating_mul(order.len().saturating_add(1)))?;
            if !matchby.is_empty() {
                if !unique(&[]) {
                    tie = matchby.iter().map(|m| m.vals.clone()).collect();
                }
            } else if !unique(&[]) {
                let columns: Vec<Vec<V>> = (0..cols.len())
                    .map(|pos| {
                        vals.iter()
                            .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                            .collect()
                    })
                    .collect();
                let mut found: Option<Vec<usize>> = None;
                for (i, col) in columns.iter().enumerate() {
                    self.tick(n)?;
                    if unique(&[col]) {
                        found = Some(vec![i]);
                        break;
                    }
                }
                if found.is_none() && columns.len() <= MAX_PAIR_SEARCH {
                    'pairs: for (i, a) in columns.iter().enumerate() {
                        for (j, b) in columns.iter().enumerate().skip(i.saturating_add(1)) {
                            self.tick(n)?;
                            if unique(&[a, b]) {
                                found = Some(vec![i, j]);
                                break 'pairs;
                            }
                        }
                    }
                }
                if found.is_none() {
                    let all: Vec<&Vec<V>> = columns.iter().collect();
                    if unique(&all) {
                        found = Some((0..columns.len()).collect());
                    }
                }
                let Some(found) = found else {
                    return dax_error(format!(
                        "{f}() cannot tell the rows of its relation apart: add MATCHBY or ORDERBY columns"
                    ));
                };
                tie = found.iter().filter_map(|i| columns.get(*i).cloned()).collect();
                tie_cols = found;
            }
        }
        // sort each partition
        let lang = self.lang;
        let cmp = |a: &usize, b: &usize| -> Ordering {
            for (o, (desc, bl)) in order.iter().zip(&dirs) {
                let (Some(x), Some(y)) = (o.vals.get(*a), o.vals.get(*b)) else {
                    continue;
                };
                let r = order_cmp(lang, x, y, *desc, *bl);
                if r != Ordering::Equal {
                    return r;
                }
            }
            for t in &tie {
                let (Some(x), Some(y)) = (t.get(*a), t.get(*b)) else {
                    continue;
                };
                let r = order_cmp(lang, x, y, false, Blanks::Default);
                if r != Ordering::Equal {
                    return r;
                }
            }
            Ordering::Equal
        };
        self.tick(n.saturating_mul(dirs.len().saturating_add(tie.len()).max(1)))?;
        for p in &mut parts {
            p.sort_by(cmp);
        }
        let mut at = vec![(0usize, 0usize); n];
        for (pi, p) in parts.iter().enumerate() {
            for (pos, r) in p.iter().enumerate() {
                if let Some(slot) = at.get_mut(*r) {
                    *slot = (pi, pos);
                }
            }
        }
        // the key columns of the current row, with their values on each row
        let mut keys: Vec<(ColId, Vec<V>)> = Vec::new();
        let push_key = |keys: &mut Vec<(ColId, Vec<V>)>, c: ColId, v: &Vec<V>| {
            if !keys.iter().any(|(k, _)| *k == c) {
                keys.push((c, v.clone()));
            }
        };
        let relation_keys = |keys: &mut Vec<(ColId, Vec<V>)>| {
            for (pos, col) in cols.iter().enumerate() {
                if let Some(c) = col.lin
                    && !keys.iter().any(|(k, _)| *k == c)
                {
                    keys.push((
                        c,
                        vals.iter()
                            .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                            .collect(),
                    ));
                }
            }
        };
        if !matchby.is_empty() && keys_of != KeysOf::Partition {
            for m in matchby.iter().chain(&part) {
                if let Some(c) = m.lin {
                    push_key(&mut keys, c, &m.vals);
                }
            }
        } else {
            match keys_of {
                KeysOf::Relation => {
                    relation_keys(&mut keys);
                    if keys.is_empty() {
                        return dax_error(no_current_row(f));
                    }
                }
                KeysOf::Clauses => {
                    for p in &part {
                        if let Some(c) = p.lin {
                            push_key(&mut keys, c, &p.vals);
                        }
                    }
                    if order.iter().all(|o| o.lin.is_some()) {
                        for o in &order {
                            if let Some(c) = o.lin {
                                push_key(&mut keys, c, &o.vals);
                            }
                        }
                        // the tie-breakers ROWNUMBER appended identify the row too
                        for (pos, col) in cols.iter().enumerate() {
                            if let Some(c) = col.lin {
                                let v: Vec<V> = vals
                                    .iter()
                                    .map(|r| r.get(pos).cloned().unwrap_or(V::Blank))
                                    .collect();
                                if tie.contains(&v) {
                                    push_key(&mut keys, c, &v);
                                }
                            }
                        }
                    } else {
                        relation_keys(&mut keys);
                    }
                }
                KeysOf::Partition => {
                    for p in &part {
                        if let Some(c) = p.lin {
                            push_key(&mut keys, c, &p.vals);
                        }
                    }
                }
            }
        }
        let made = Sorted {
            lang,
            tab,
            parts,
            at,
            order: order.into_iter().map(|o| o.vals).collect(),
            dirs,
            current: Vec::new(),
            tie: tie_cols,
        };
        Ok((made, keys))
    }

    pub(super) fn window_table(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        match up {
            "OFFSET" => {
                let delta = shift_arg(&self.scalar(need(args, 0, up)?, s)?)?;
                let c = self.clauses(args, 1, up, s, false)?;
                let w = self.placed(up, &c, KeysOf::Relation, true, s)?;
                let mut picked = Vec::new();
                if let Some(d) = delta {
                    for r in w.current() {
                        let Some((p, pos)) = w.at(*r) else { continue };
                        if let Some(t) = shifted(pos, d).and_then(|t| w.row(p, t)) {
                            picked.push(t);
                        }
                    }
                }
                Ok(union_rows(w.tab(), picked))
            }
            "INDEX" => {
                let position = shift_arg(&self.scalar(need(args, 0, up)?, s)?)?;
                let c = self.clauses(args, 1, up, s, false)?;
                let w = self.placed(up, &c, KeysOf::Partition, true, s)?;
                let mut picked = Vec::new();
                if let Some(k) = position.filter(|k| *k != 0) {
                    for p in current_parts(&w) {
                        if let Some(t) = absolute(k, w.len(p)).and_then(|t| w.row(p, t)) {
                            picked.push(t);
                        }
                    }
                }
                Ok(union_rows(w.tab(), picked))
            }
            "WINDOW" => self.window(args, s),
            "CURRENTGROUP" => match s.env.iter().rev().find(|(n, _)| n == CURRENT_GROUP) {
                Some((_, Bind::T(t))) => Ok(t.clone()),
                _ => dax_error("CURRENTGROUP() can only be used in an expression of GROUPBY"),
            },
            "GROUPBY" => self.groupby(args, s),
            _ => self.natural_join(up, args, s),
        }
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

    /// `WINDOW(from [, ABS|REL], to [, ABS|REL], …)`.
    fn window(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "WINDOW";
        let mut i = 0usize;
        let bound = |eng: &mut Self, i: &mut usize| -> Result<(Option<i128>, bool), Fail> {
            let v = eng.scalar(need(args, *i, f)?, s)?;
            let abs = eng.window_bound(args, i, s);
            Ok((shift_arg(&v)?, abs))
        };
        let (from, from_abs) = bound(self, &mut i)?;
        let (to, to_abs) = bound(self, &mut i)?;
        let c = self.clauses(args, i, f, s, false)?;
        let keys_of = if from_abs && to_abs {
            KeysOf::Partition
        } else {
            KeysOf::Relation
        };
        let (from, to) = (from.unwrap_or(0), to.unwrap_or(0));
        if from_abs
            && to_abs
            && let Some(t) = self.window_page(&c, from, to, s)?
        {
            return Ok(t);
        }
        let w = self.placed(f, &c, keys_of, true, s)?;
        // (partition, current position) pairs: one per partition when both bounds are absolute
        let starts: Vec<(usize, usize)> = if from_abs && to_abs {
            current_parts(&w).into_iter().map(|p| (p, 0)).collect()
        } else {
            w.current().iter().filter_map(|r| w.at(*r)).collect()
        };
        let mut picked = Vec::new();
        for (p, pos) in starts {
            let len = i128::try_from(w.len(p)).unwrap_or(i128::MAX);
            let place = |k: i128, abs: bool| -> i128 {
                if abs {
                    match k.cmp(&0) {
                        Ordering::Greater => k.saturating_sub(1),
                        Ordering::Equal => 0,
                        Ordering::Less => len.saturating_add(k),
                    }
                } else {
                    i128::try_from(pos).unwrap_or(i128::MAX).saturating_add(k)
                }
            };
            let lo = place(from, from_abs).max(0);
            let hi = place(to, to_abs).min(len.saturating_sub(1));
            if lo > hi {
                continue;
            }
            let (Ok(lo), Ok(hi)) = (usize::try_from(lo), usize::try_from(hi)) else {
                continue;
            };
            picked.extend((lo..=hi).filter_map(|i| w.row(p, i)));
        }
        Ok(union_rows(w.tab(), picked))
    }

    /// `WINDOW(from, ABS, to, ABS, relation, ORDERBY(…))` of rows a page of which is found without the others
    /// ([`Engine::listed_page`]). `None`: another one, or rows whose order takes the whole relation to tell.
    fn window_page(&mut self, c: &Clauses, from: i128, to: i128, s: &Scope) -> Result<Option<Tab>, Fail> {
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return Ok(None);
        };
        let (Some(of), true) = (c.relation, c.partition.is_empty() && c.matchby.is_empty()) else {
            return Ok(None);
        };
        // (0 is the first row)
        let skip = from.saturating_sub(1);
        if to <= skip || c.order.is_empty() {
            return Ok(None);
        }
        // where blanks are not first (last, from the greatest on), as a `TOPN` has them
        let mut keys = Vec::with_capacity(c.order.len());
        let mut elsewhere = Vec::with_capacity(c.order.len());
        for k in &c.order {
            let blanks = k.blanks.unwrap_or(c.blanks);
            let first = if k.desc { Blanks::Last } else { Blanks::First };
            elsewhere.push(match blanks {
                Blanks::Default => BlankPlace::BeforeZero,
                b if b == first => BlankPlace::First,
                _ => BlankPlace::Last,
            });
            keys.push((k.expr, k.desc));
        }
        let Some(page) = self.window_rows(skip, to - skip, of, &keys, elsewhere, s)? else {
            return Ok(None);
        };
        // the same order of the rows found alone
        let w = self.sorted_of("WINDOW", page.first, c, KeysOf::Partition, true, s)?;
        // rows equal in the order are told apart by the first column that does so in the whole relation: it is
        // this one when no two rows of the table have the same value there
        let mut apart = Vec::new();
        for c in self.tab_cols(&w.tab) {
            apart.push(match c.lin {
                Some(c) => self.once_each(c, page.table)?,
                None => false,
            });
        }
        let is = |i: &usize| apart.get(*i).copied().unwrap_or(false);
        // (without such a column, the rows of the relation may not be told apart: an error)
        if !apart.contains(&true) || w.tie.len() > 1 || !w.tie.iter().all(is) {
            return Ok(None);
        }
        let Some(rows) = w.parts.first() else {
            return Ok(Some(union_rows(&w.tab, Vec::new())));
        };
        let lo = skip.saturating_sub(page.before).min(rows.len());
        let hi = to.saturating_sub(page.before).min(rows.len());
        let picked = rows.get(lo..hi).unwrap_or_default().to_vec();
        Ok(Some(union_rows(&w.tab, picked)))
    }

    pub(super) fn window_scalar(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        match up {
            "RANK" | "ROWNUMBER" => {
                let rank = up == "RANK";
                let c = self.clauses(args, 0, up, s, rank)?;
                let w = match self.placed(up, &c, KeysOf::Clauses, !rank, s)? {
                    Placed::Once(w, current) => return Ok(w.rank_of(current.into_iter())),
                    Placed::Each(w) => w,
                };
                // (a rank reads the rows before its own)
                let before = |r: &usize| w.at.get(*r).map_or(0, |(_, pos)| pos.saturating_add(1));
                let read = w.current.iter().map(before).fold(0, usize::saturating_add);
                self.tick(if rank { read } else { w.current.len() })?;
                Ok(placed_at(&w, &w.current, rank.then_some(c.dense)))
            }
            _ => self.balance(up, args, s),
        }
    }

    /// The balance functions: the expression on the last day before the period (opening) or the
    /// period's last date (closing).
    fn balance(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        // a calendar reference: calendar-based time intelligence (`preview_eval_calendar.rs`)
        if let Some(cal) = arg(args, 1).and_then(|e| self.calendar_of(e)) {
            return self.calendar_balance(up, &cal, args, s);
        }
        self.refuse_nested_calendar(up, arg(args, 1))?;
        if up.ends_with("WEEK") {
            return dax_error(format!(
                "{up}() needs a calendar: week functions only work with calendar-based time intelligence"
            ));
        }
        let body = need(args, 0, up)?;
        let (c, days) = self.dates_arg(need(args, 1, up)?, s, up)?;
        let year = up.ends_with("YEAR");
        // a string literal is the fiscal year end; the other optional argument is a filter
        let (filter, year_end) = match (arg(args, 2), arg(args, 3)) {
            (Some(e @ Expr::Str { .. }), None) if year => (None, Some(e)),
            (f, ye) => (f, ye.filter(|_| year)),
        };
        if arg(args, 3).is_some() && !year {
            return dax_error(format!("{up}() takes at most 3 arguments"));
        }
        let ye = self.year_end(year_end, s)?;
        let period = |x: i64| super::period_around(up, x, ye);
        let dates = if up.starts_with("OPENING") {
            match days.first() {
                Some(x) => {
                    let day = period(*x).0.saturating_sub(1);
                    self.dates_in(c, &[(day, day)])?
                }
                None => Tab::empty_of(c),
            }
        } else {
            match days.last() {
                Some(x) => {
                    let (lo, hi) = period(*x);
                    // the period's last day that the column has, with all its times of day
                    let all = self.all_dates(c)?;
                    let end = all.partition_point(|(d, _)| *d <= hi);
                    match end.checked_sub(1).and_then(|i| all.get(i)) {
                        Some((day, _)) if *day >= lo => self.dates_in(c, &[(*day, *day)])?,
                        _ => Tab::empty_of(c),
                    }
                }
                None => Tab::empty_of(c),
            }
        };
        let filters: Vec<&Expr> = filter.into_iter().collect();
        let fc = self.calc_ctx_with(&filters, vec![dates], s)?;
        let inner = Scope {
            fc: &fc,
            rc: &[],
            ..*s
        };
        self.scalar(body, &inner)
    }

    /// `GROUPBY(table, columns…, name, expression…)`.
    fn groupby(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "GROUPBY";
        let tab = self.table(need(args, 0, f)?, s)?;
        let cols = self.tab_cols(&tab);
        let n = tab.len();
        if let Some(t) = self.groupby_columns(args, &tab, &cols, s)? {
            return Ok(t);
        }
        let width = args
            .iter()
            .skip(1)
            .take_while(|a| matches!(a, Some(Expr::Column { .. })));
        let _read = self.charge_values(&tab, width.count())?;
        let mut i = 1usize;
        let mut group_cols: Vec<TCol> = Vec::new();
        let mut group_vals: Vec<Vec<V>> = Vec::new();
        while let Some(e) = arg(args, i) {
            if matches!(e, Expr::Str { .. }) {
                break;
            }
            if !matches!(e, Expr::Column { .. }) {
                return dax_error("GROUPBY() group-by arguments must be columns");
            }
            let cc = self.clause_col(e, &tab, &cols, s)?;
            let tcol = match (cc.lin, e) {
                // (two names of one model column are two columns)
                (
                    Some(c),
                    Expr::Column {
                        table: None, name, ..
                    },
                ) => cols
                    .iter()
                    .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                    .cloned()
                    .unwrap_or_else(|| TCol::of(c)),
                (Some(c), _) => cols
                    .iter()
                    .find(|x| x.lin == Some(c))
                    .cloned()
                    .unwrap_or_else(|| TCol::of(c)),
                (None, Expr::Column { name, .. }) => cols
                    .iter()
                    .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                    .cloned()
                    .unwrap_or_else(|| TCol::named(name.clone(), None)),
                (None, _) => return internal_error(),
            };
            group_cols.push(tcol);
            group_vals.push(cc.vals);
            i = i.saturating_add(1);
        }
        let named = super::tables::pairs(args, i, f)?;
        // groups in order of first appearance
        let mut ix: HashMap<Vec<Option<Key>>, usize> = HashMap::new();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let keys = self.text_keys();
        self.tick(n.saturating_mul(group_vals.len().max(1)))?;
        for r in 0..n {
            let k: Vec<Option<Key>> = group_vals
                .iter()
                .map(|g| g.get(r).and_then(|v| v.stored_key(&keys)))
                .collect();
            let next = groups.len();
            let g = *ix.entry(k).or_insert(next);
            if g == next {
                groups.push(Vec::new());
            }
            if let Some(rows) = groups.get_mut(g) {
                rows.push(r);
            }
        }
        if group_vals.is_empty() && groups.is_empty() {
            // no group-by column: one group of every row, even none
            groups.push(Vec::new());
        }
        let mut out_cols = group_cols;
        for (name, e) in &named {
            let ty = self.static_type(e, 0);
            out_cols.push(TCol::named(name.clone(), ty));
        }
        self.check_names(&out_cols, f)?;
        let mut rows = Vec::with_capacity(groups.len());
        for g in &groups {
            let mut row: Vec<V> = group_vals
                .iter()
                .map(|v| g.first().and_then(|r| v.get(*r)).cloned().unwrap_or(V::Blank))
                .collect();
            let mut env: Env = s.env.clone();
            env.push((CURRENT_GROUP.to_string(), Bind::T(subset(&tab, g))));
            let inner = Scope { env: &env, ..*s };
            for (_, e) in &named {
                row.push(self.scalar(e, &inner)?);
            }
            rows.push(row);
        }
        Ok(Tab::tuples(out_cols, rows))
    }

    /// [`Engine::groupby`] of the rows `tab` when they are held by column (`preview_eval_currentgroup.rs`).
    fn groupby_columns(
        &mut self,
        args: &[Option<Expr>],
        tab: &Tab,
        cols: &[TCol],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let f = "GROUPBY";
        let mut keys = Vec::new();
        while let Some(e @ Expr::Column { .. }) = arg(args, keys.len().saturating_add(1)) {
            keys.push(e);
        }
        let named = super::tables::pairs(args, keys.len().saturating_add(1), f)?;
        let Some(rows) = self.groupby_held(tab, &keys, &named, s)? else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(keys.len().saturating_add(named.len()));
        for e in &keys {
            let Expr::Column { table, name, .. } = e else {
                return Ok(None);
            };
            let of = match table {
                Some(t) => match self.col_id(t, name) {
                    Some(c) => cols
                        .iter()
                        .find(|x| x.lin == Some(c))
                        .cloned()
                        .or(Some(TCol::of(c))),
                    None => None,
                },
                None => cols
                    .iter()
                    .find(|x| self.tcol_name(x).eq_ignore_ascii_case(name))
                    .cloned(),
            };
            match of {
                Some(c) => out.push(c),
                None => return Ok(None),
            }
        }
        for (name, e) in &named {
            let ty = self.static_type(e, 0);
            out.push(TCol::named(name.clone(), ty));
        }
        self.check_names(&out, f)?;
        Ok(Some(Tab::Tuples {
            cols: Arc::new(out),
            rows,
            levels: None,
        }))
    }

    /// The columns of a table value with their values on each row, plus (for a model table) the
    /// columns of the tables its rows reach through many-to-one relationships.
    fn join_side(&mut self, tab: &Tab, s: &Scope) -> Result<Side, Fail> {
        let cols = self.tab_cols(tab);
        let vals = self.tab_values(tab)?;
        let mut reach = Vec::new();
        if let Tab::Rows { table, .. } = tab {
            let own: HashSet<ColId> = self.table_cols(*table).into_iter().collect();
            let mut far: Vec<ColId> = self
                .expanded_cols(*table)
                .into_iter()
                .filter(|c| !own.contains(c) && !self.cols.get(*c).is_some_and(|i| i.row_number))
                .collect();
            far.sort_unstable();
            for c in far {
                let v = self.each_with(tab, s, |eng, inner| {
                    eng.related_value(c, inner.rc, inner.fc, true)
                })?;
                reach.push((c, v));
            }
        }
        Ok((cols, vals, reach))
    }

    fn natural_join(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let left = self.table(need(args, 0, up)?, s)?;
        let right = self.table(need(args, 1, up)?, s)?;
        let (lcols, lvals, lreach) = self.join_side(&left, s)?;
        let (rcols, rvals, rreach) = self.join_side(&right, s)?;
        let common = Shared::of(up, (&lcols, &reached(&lreach)), (&rcols, &reached(&rreach)))?;
        let rows = self.joined_rows(up, &common, (&lcols, &lvals, &lreach), (&rcols, &rvals, &rreach))?;
        Ok(Tab::tuples(common.cols, rows))
    }

    /// The rows of a natural join of two sides by what they share.
    pub(super) fn joined_rows(
        &mut self,
        up: &str,
        shared: &Shared,
        (lcols, lvals, lreach): SideOf,
        (rcols, rvals, rreach): SideOf,
    ) -> Result<Vec<Vec<V>>, Fail> {
        let Shared {
            common, extra, rkeep, ..
        } = shared;
        let value = |cols: &[TCol], vals: &[Vec<V>], reach: &[(ColId, Vec<V>)], c: &Common, r: usize| -> V {
            match cols.iter().position(|x| c.is(x)) {
                Some(p) => vals
                    .get(r)
                    .and_then(|row| row.get(p))
                    .cloned()
                    .unwrap_or(V::Blank),
                None => reach
                    .iter()
                    .find(|(x, _)| Common::Of(*x) == *c)
                    .and_then(|(_, v)| v.get(r))
                    .cloned()
                    .unwrap_or(V::Blank),
            }
        };
        let text_keys = self.text_keys();
        let key = |cols: &[TCol], vals: &[Vec<V>], reach: &[(ColId, Vec<V>)], r: usize| -> Vec<Option<Key>> {
            common
                .iter()
                .map(|c| value(cols, vals, reach, c, r).stored_key(&text_keys))
                .collect()
        };
        let mut index: HashMap<Vec<Option<Key>>, Vec<usize>> = HashMap::new();
        for r in 0..rvals.len() {
            index.entry(key(rcols, rvals, rreach, r)).or_default().push(r);
        }
        self.tick(lvals.len().saturating_add(rvals.len()))?;
        let outer = up == "NATURALLEFTOUTERJOIN";
        let mut rows: Vec<Vec<V>> = Vec::new();
        for (l, lrow) in lvals.iter().enumerate() {
            let k = key(lcols, lvals, lreach, l);
            let matches = index.get(&k).map(Vec::as_slice).unwrap_or_default();
            if matches.is_empty() && !outer {
                continue;
            }
            let mut base = lrow.clone();
            base.extend(
                extra
                    .iter()
                    .map(|c| value(lcols, lvals, lreach, &Common::Of(*c), l)),
            );
            if matches.is_empty() {
                base.extend(rkeep.iter().map(|_| V::Blank));
                rows.push(base);
                continue;
            }
            for r in matches {
                let mut row = base.clone();
                row.extend(
                    rkeep
                        .iter()
                        .map(|p| rvals.get(*r).and_then(|x| x.get(*p)).cloned().unwrap_or(V::Blank)),
                );
                rows.push(row);
                if rows.len() > MAX_JOIN_ROWS {
                    return unsupported(format!("{up}() of more than {MAX_JOIN_ROWS} rows"));
                }
            }
            self.tick(matches.len().max(1))?;
        }
        Ok(rows)
    }
}

fn reached(of: &[(ColId, Vec<V>)]) -> Vec<ColId> {
    of.iter().map(|(c, _)| *c).collect()
}

/// A side of a join, borrowed.
pub(super) type SideOf<'s> = (&'s [TCol], &'s [Vec<V>], &'s [(ColId, Vec<V>)]);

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

/// The value of column `c` in one row context, when it has that column.
fn outer_in(eng: &mut Engine<'_, '_>, b: &RowB, c: ColId) -> Option<V> {
    match b {
        RowB::Row { table, row } => {
            if eng.col_table(c).ok()? != *table {
                return None;
            }
            let d = eng.col(c).ok()?;
            let code = d.codes.get(*row as usize).unwrap_or(0);
            Some(V::of_code(&d.values, code))
        }
        RowB::Tuple { cols, vals } => lineage_at(cols, c).map(|i| vals.get(i).cloned().unwrap_or(V::Blank)),
    }
}

fn internal_error<T>() -> Result<T, Fail> {
    dax_error("internal error in the window functions")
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

/// The partitions of the current rows, each once.
fn current_parts(w: &Placed) -> Vec<usize> {
    let mut seen = HashSet::new();
    w.current()
        .iter()
        .filter_map(|r| w.at(*r).map(|(p, _)| p))
        .filter(|p| seen.insert(*p))
        .collect()
}

/// The rows `picked` of `tab`, each once, in the order first picked.
fn union_rows(tab: &Tab, picked: Vec<usize>) -> Tab {
    let mut seen = HashSet::new();
    let picked: Vec<usize> = picked.into_iter().filter(|r| seen.insert(*r)).collect();
    subset(tab, &picked)
}

/// `RANK` of the row at `pos` of the sorted partition `rows`: one more than the rows (`SKIP`) or
/// the distinct order keys (`DENSE`) ordered strictly before it.
fn rank_at(w: &Sorted, rows: &[usize], pos: usize, dense: bool) -> usize {
    let same = |a: usize, b: usize| -> bool {
        w.order
            .iter()
            .zip(&w.dirs)
            .all(|(o, (desc, bl))| match (o.get(a), o.get(b)) {
                (Some(x), Some(y)) => order_cmp(w.lang, x, y, *desc, *bl) == Ordering::Equal,
                _ => true,
            })
    };
    let mut rank = 1usize;
    let mut dense_rank = 1usize;
    for i in 1..=pos {
        let (Some(prev), Some(cur)) = (rows.get(i.saturating_sub(1)), rows.get(i)) else {
            break;
        };
        if !same(*prev, *cur) {
            rank = i.saturating_add(1);
            dense_rank = dense_rank.saturating_add(1);
        }
    }
    if dense { dense_rank } else { rank }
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
