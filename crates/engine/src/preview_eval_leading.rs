//! `TOPN` over a grouping in the order of its own columns: the first groups are read from the rows
//! that can hold them (`docs/storage-engine.md`, "The first rows of many groups").
//! Role: group table row (fast-path)
//!
//! A table visual by two columns of many values asks for its first 502 rows, and its grouping has a
//! million. In the order of the grouping columns, the groups of the first values of the first
//! column come before all the others, whatever the values are: they are grouped alone, under one
//! more filter, and the others only when those were not enough.
//!
//! - The rows of each value of the first column are counted by one grouped scan. The first values
//!   holding enough rows are grouped, then more of them, then all that is left; a value holding very
//!   many rows by itself (a year, a blank) is cut by the next column of the order, the same way.
//! - Once the rows left are few beside the table's, they are found once and read alone from there on
//!   (`preview_eval_fewrows.rs`): the next column's cut, the groups and their aggregations read no other
//!   row, nor the members of a dimension that have none. So are those that hold a value, when most have none.
//! - The parts are read in the order of the answer and hold every value that ties with theirs, so
//!   that the rows of one part come before those of the next and no tie is cut.
//! - The rows of the grand total (`ROLLUPADDISSUBTOTAL` over every grouping column) are the row of
//!   the grouping without columns, read by itself.
//! - Only for values that one more filter on a grouping column leaves as they are in the rows it keeps:
//!   aggregations and operators around them, with no `CALCULATE` ([`Engine::unmoved`]), blank where
//!   the tables they read show no row ([`Engine::rows_behind`]).

use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::DataType;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::super::store::ColData;
use super::ranks::{first_codes, first_texts, in_order};
use super::storage::cells::CellItem;
use super::storage::fewrows::{Led, Left};
use super::tables::{pairs, sort_cmp};
use super::topn::TopKey;
use super::{
    Agg, Bind, ColId, Engine, Env, FCtx, MAX_EXPR_DEPTH, Scope, TCol, Tab, TabId, V, arg, compares, negate,
};
use crate::preview::{bound, limit};

/// Rows of the tables read from which the groups are looked for in some of them: over fewer, the scans that
/// count and cut cost more than the groups they save.
const LARGE: usize = limit(1 << 19, 48);

/// The same where the rows can be read alone, the combinations of the dimensions counted with them.
const LARGE_ALONE: usize = limit(1 << 17, 48);

/// Rows with a value from which they are, when all of the table's are read for them.
const MANY_ROWS: usize = limit(1 << 17, 48);

/// Texts of a column from which its first ones are tried before the rows of each of them are counted, and how
/// many for each group that is lacking.
const TRIED_FROM: usize = limit(1 << 16, 24);
const TRIED: usize = 2;

/// How many times the next of its first texts are tried.
const TRIES: usize = 4;

/// Rows of a table for each one left from which these are read alone.
const FEW_LEFT: usize = limit(4, 2);

/// Rows read alone up to which the next column of the order does not cut them: grouping them all costs less.
const NOT_CUT: usize = limit(1 << 15, 12);

/// The same where that column has about a value for each of them: its values are put in order either way.
const NOT_CUT_BY_MANY: usize = limit(1 << 18, 24);

/// Rows for each group there may be from which a grouping of aggregations is made whole.
const ROWS_PER_GROUP: usize = limit(6, 64);

/// Groups up to which it is where its rows could be read alone: past them, the scan that makes them all and their
/// list cost more than the scans that find the rows of the first ones. What else the whole takes counts with them.
const WHOLE: usize = limit(1 << 20, 64);

/// Members of a dimension read, for its combinations of several columns, that cost as much as a group: where few
/// rows have a value, and need no list of them.
const MEMBERS_PER_GROUP: usize = 8;

/// Groups that cost as much as one more value of a column to put in order.
const GROUPS_PER_NAME: usize = 2;

/// Values of a column that are put in order as fast as the rows of a small table are grouped.
const FEW_NAMES: usize = 1 << 14;

/// Groups up to which one more scan makes those of the values chosen.
const SCANNED: usize = limit(1 << 16, 64);

/// Rows for each value of a column of about as many values as rows, at most.
const ROWS_PER_VALUE: usize = 4;

/// Rows of a table whose combinations of grouping columns are counted for that.
const SMALL_TABLE: usize = limit(1 << 16, 128);

/// The fewest rows grouped at once.
const SOME_ROWS: u64 = limit(1 << 13, 6) as u64;

/// Columns whose values are counted at most, each by a scan.
const MOST_COUNTS: usize = 3;

/// Values of a column ordered at least.
const FEW_VALUES: usize = limit(64, 2);

/// Parts a column's values are read in at most, the last one all that is left; values cut by the next column
/// aside, of which there are at most so many.
const ROUNDS: usize = 4;
const MOST_CUT: usize = 16;

/// How far a sum stays from the most a whole number holds, for the operators around it.
const FACTOR: u64 = 1 << 12;

/// Most rows asked for so.
const MOST_ASKED: f64 = 100_000.0;

/// A `TOPN` over a grouping, as the parts of it are asked.
struct Cut<'a> {
    /// The grouping, its filter arguments left out.
    source: &'a Expr,
    keys_of: &'a [(&'a Expr, bool)],
    env: &'a Env,
    /// The grouping columns the rows are ordered by first, and whether from the last value.
    by: Vec<(ColId, bool)>,
    /// What counts the rows that give a group a value ([`Engine::counted_by`]).
    counts: Vec<(Agg, ColId)>,
    /// What its rows are read for alone; `None`: the values read several tables, or rows that tie by the
    /// order's columns are told apart by nothing but their place in the whole grouping.
    alone: Option<Alone>,
    /// Rows of the dimensions its columns are of.
    members: usize,
    /// A value with rows may have no group: a condition on the values leaves it out, or its rows have no member,
    /// or several, in another grouping column.
    unsure: bool,
    take: usize,
}

/// How many of a column's first values are taken: until they are as many as `values`, or have `rows` rows and are
/// as many as `least`.
#[derive(Clone, Copy)]
struct Want {
    rows: u64,
    values: usize,
    least: usize,
}

/// A grouping whose values are aggregations of one table's columns.
struct Alone {
    table: TabId,
    groups: Vec<ColId>,
    aggs: Vec<(Agg, ColId)>,
    /// The column they all aggregate, when a row without a value there changes none of them.
    valued: Option<ColId>,
}

/// `SUMMARIZECOLUMNS(…)`, maybe inside a `FILTER` on its values, taken apart.
struct Parts<'e> {
    groups: Vec<ColId>,
    /// The grouping columns as written.
    columns: Vec<&'e Expr>,
    /// The name of the column that marks the grand total.
    total: Option<&'e str>,
    filters: Vec<Option<Expr>>,
    items: Vec<(String, &'e Expr)>,
}

impl Engine<'_, '_> {
    /// `TOPN(n, source, keys…)` by the first values of the grouping columns `source` is ordered by;
    /// `None`: another shape, or reading every group costs no more.
    pub(super) fn leading_groups(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if self.store.is_none() || !(1.0..=MOST_ASKED).contains(&n) || !self.groups.is_empty() {
            return Ok(None);
        }
        // (no room for what these steps hold: the whole grouping has ways that need less)
        let Expr::Name { name, .. } = source else {
            return self.unless_refused(|eng| eng.leading_parts(n as usize, source, keys_of, s));
        };
        let lower = name.to_lowercase();
        let Some((_, Bind::L(l))) = s.env.iter().rev().find(|(x, _)| *x == lower) else {
            return Ok(None);
        };
        let l = Rc::clone(l);
        if l.cell.get().is_some() || l.fact.is_some() {
            return Ok(None);
        }
        // evaluated where the variable is defined: the query's top level
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        let r = self.unless_refused(|eng| eng.leading_parts(n as usize, &l.expr, keys_of, &scope));
        self.restore_dynamic(saved);
        r
    }

    fn leading_parts(
        &mut self,
        take: usize,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        // a condition on the values of the grouping leaves some of its rows
        let (grouping, kept) = match source {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                match (arg(args, 0), arg(args, 1)) {
                    (Some(g), Some(c)) if args.len() == 2 => (g, Some(c)),
                    _ => return Ok(None),
                }
            }
            other => (other, None),
        };
        let Some(p) = self.taken_apart(grouping, s)? else {
            return Ok(None);
        };
        let named = |x: &str| p.items.iter().any(|(n, _)| n.eq_ignore_ascii_case(x));
        let names: Vec<&str> = p.items.iter().map(|(n, _)| n.as_str()).collect();
        if kept.is_some_and(|c| p.total.is_some() || Kept::of(c, &names, 0).is_none()) {
            return Ok(None);
        }
        // the order: the mark of the grand total, then grouping columns
        let mut keys_of = keys_of;
        let mut total_first = false;
        if let Some(total) = p.total {
            match keys_of.split_first() {
                Some((
                    (
                        Expr::Column {
                            table: None,
                            name,
                            variation: None,
                            ..
                        },
                        desc,
                    ),
                    rest,
                )) if name.eq_ignore_ascii_case(total) && !named(total) => {
                    total_first = *desc;
                    keys_of = rest;
                }
                _ => return Ok(None),
            }
        }
        let mut by: Vec<(ColId, bool)> = Vec::new();
        for (e, desc) in keys_of {
            let Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            } = e
            else {
                break;
            };
            match self.col_id(tn, name).filter(|c| p.groups.contains(c)) {
                Some(c) if self.measure_def(Some(tn), name).is_none() => {
                    if !by.iter().any(|(b, _)| *b == c) {
                        by.push((c, *desc));
                    }
                }
                _ => break,
            }
        }
        if by.is_empty() {
            return Ok(None);
        }
        let mut counted = Vec::with_capacity(p.items.len());
        let mut all_direct = true;
        for (_, e) in &p.items {
            let (e, ignored) = match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("IGNORE") => match arg(args, 0) {
                    Some(x) => (x, true),
                    None => return Ok(None),
                },
                other => (*other, false),
            };
            // (a condition on a value compares numbers)
            let direct = self.direct_agg(e, s.env, 0).is_some();
            all_direct &= direct;
            let alone = kept.is_none() && direct;
            if !alone && !self.unmoved(e, s.env, &mut Vec::new(), 0) {
                return Ok(None);
            }
            if !ignored {
                counted.push(e);
            }
        }
        if counted.is_empty() || !self.all_within(p.items.iter().map(|(_, e)| *e), s.env)? {
            return Ok(None);
        }
        let scope = Scope { rc: &[], ..*s };
        let fc = match p.filters.len() {
            0 | 1 => s.fc.child(),
            _ => self.calc_ctx(&p.filters, &scope)?,
        };
        let values = counted.iter().map(|e| CellItem::Expr(e));
        let Some(tabs) = self.rows_behind(values, s.env, &fc, &p.groups) else {
            return Ok(None);
        };
        let counts = self.counted_by(&counted, &tabs, s.env)?;
        let mut read = 0usize;
        for t in &tabs {
            read = read.saturating_add(self.rows(*t)?);
        }
        // (a bridge between two tables gives a row several members of a column, or none)
        let mut one_member = true;
        for t in &tabs {
            for g in &p.groups {
                one_member = one_member && self.lut_unmade(&fc, *t, *g)?.is_some();
            }
        }
        // (nor does a row under a blank row that the roles take away make a group: the listed members tell)
        for g in &p.groups {
            let t = self.col_table(*g)?;
            one_member = one_member && !self.loses_blank(t)?;
        }
        let alone = match tabs.as_slice() {
            [t] if one_member && p.groups.iter().all(|g| by.iter().any(|(b, _)| b == g)) => {
                self.read_alone(*t, &p, s.env)?
            }
            _ => None,
        };
        // (the combinations the members of the dimensions have are listed too, unless the rows are read alone)
        let (mut members, mut listed) = (0usize, 0usize);
        if alone.is_some() {
            let mut of: Vec<(TabId, usize)> = Vec::new();
            for c in &p.groups {
                let (t, card) = (self.col_table(*c)?, self.col(*c)?.values.len());
                match of.iter_mut().find(|(x, _)| *x == t) {
                    Some((_, n)) => *n = n.saturating_mul(card),
                    None => of.push((t, card)),
                }
            }
            for (t, n) in of.iter().filter(|(t, _)| !tabs.contains(t)) {
                let rows = self.rows(*t)?;
                members = members.saturating_add(rows);
                listed = listed.saturating_add(rows.min(*n));
            }
        }
        let least = if alone.is_some() { LARGE_ALONE } else { LARGE };
        if read.saturating_add(listed) < least {
            return Ok(None);
        }
        // the groups there may be: for the columns of one table, no more than its rows, and those it has
        // under its filters when it is small (a month and its number make no more groups than the month)
        let mut of_tables: Vec<(TabId, Vec<ColId>)> = Vec::new();
        for c in &p.groups {
            let t = self.col_table(*c)?;
            match of_tables.iter_mut().find(|(x, _)| *x == t) {
                Some((_, cols)) => cols.push(*c),
                None => of_tables.push((t, vec![*c])),
            }
        }
        let mut members_read = 0usize;
        for (t, cols) in &of_tables {
            if cols.len() > 1 && !tabs.contains(t) {
                members_read = members_read.saturating_add(self.rows(*t)?);
            }
        }
        // few for the rows: their scan is most of the work, and there is one either way (other values than
        // aggregations take longer to make)
        let mut most = 0usize;
        for c in &p.groups {
            most = most.max(self.col(*c)?.values.len());
        }
        let beside = most.saturating_mul(GROUPS_PER_NAME);
        let whole = |groups: usize| alone.is_none() || groups.saturating_add(beside) <= WHOLE;
        let little = read.saturating_add(listed) < LARGE;
        let few_of = |groups: usize| match all_direct {
            // (so few rows are grouped faster than they are looked for, unless many names are put in order)
            true if little => groups <= read && most <= bound(FEW_NAMES, 1),
            true => groups <= read / ROWS_PER_GROUP && whole(groups),
            false => groups <= read / (4 * ROWS_PER_GROUP),
        };
        // (a table that another one leads to, as the site of a device, gives a row of it one value of each column)
        let mut most_of_rows = usize::MAX;
        for (t, _) in &of_tables {
            let led = self.expanded(*t);
            if of_tables.len() > 1 && of_tables.iter().all(|(x, _)| led.iter().any(|(y, _)| x == y)) {
                most_of_rows = most_of_rows.min(self.rows(*t)?.saturating_add(1));
            }
        }
        // (the combinations a table holds are listed when the values of its columns alone do not tell)
        let mut groups = 1usize;
        let mut small: Vec<(FCtx, TabId, Vec<ColId>, usize)> = Vec::new();
        for (t, cols) in of_tables {
            let rows = self.rows(t)?.saturating_add(1);
            let mut n = 1usize;
            for c in &cols {
                n = n.saturating_mul(self.col(*c)?.values.len().max(1));
            }
            let n = n.min(rows);
            groups = groups.saturating_mul(n);
            let own = fc.on_table(t);
            if (cols.len() > 1 || !own.filters.is_empty()) && rows <= SMALL_TABLE {
                small.push((own, t, cols, n));
            }
        }
        for (own, t, cols, n) in small {
            if few_of(groups.min(most_of_rows)) {
                break;
            }
            if let Some(held) = self.combos_storage(&own, t, &cols)? {
                groups = (groups / n.max(1)).saturating_mul(held.len().min(n));
            }
        }
        let groups = groups.min(most_of_rows);
        let mut few = few_of(groups);
        // (the members are read for the combinations of several columns; the rows of values alone need none. What
        // tells how many these are may be a scan: only where it decides)
        let with_members = groups.saturating_add(members_read / MEMBERS_PER_GROUP);
        let still = if little {
            few_of(with_members)
        } else {
            whole(with_members)
        };
        if few
            && !still
            && let Some(a) = &alone
        {
            few = !self.few_have_a_value(a)?;
        }
        if few && !(all_direct && p.total.is_some()) {
            return Ok(None);
        }
        // the rows a group has at least, on average
        let of_group = (read / groups.max(1)).max(1);
        let enough = u64::try_from(take.saturating_mul(4).saturating_mul(of_group)).unwrap_or(u64::MAX);
        let read = u64::try_from(read).unwrap_or(u64::MAX);
        let enough = enough.max(SOME_ROWS.min(read / 8).max(1));
        if enough > read / 4 && !few {
            return Ok(None);
        }

        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.into(),
            name_span: grouping.span(),
            args,
            span: grouping.span(),
        };
        let named_items = || {
            p.items.iter().flat_map(|(n, e)| {
                let name = Expr::Str {
                    value: n.clone(),
                    span: e.span(),
                };
                [Some(name), Some((*e).clone())]
            })
        };
        let columns = p.columns.iter().map(|c| Some((*c).clone()));
        let mut detail = call("SUMMARIZECOLUMNS", columns.chain(named_items()).collect());
        if let Some(c) = kept {
            detail = call("FILTER", vec![Some(detail), Some(c.clone())]);
        }
        // (the grand total's row counts among the first when it comes first)
        let left = match total_first {
            true => take.saturating_sub(1),
            false => take,
        };
        let cut = Cut {
            source: &detail,
            keys_of,
            env: s.env,
            by,
            counts,
            alone,
            members,
            unsure: kept.is_some() || !one_member,
            take: left,
        };
        let mut rows = Vec::new();
        if left > 0 && (few || !self.leading(&cut, 0, &fc, None, enough, &mut rows)?) {
            // (the grand total aside, a grouping of aggregations is read from its scans)
            if !(all_direct && p.total.is_some()) {
                return Ok(None);
            }
            rows.clear();
            self.part(&cut, &fc, None, &mut rows)?;
        }
        #[cfg(test)]
        LEADING.with(|c| c.set(c.get().saturating_add(1)));
        let mut cols: Vec<TCol> = p.groups.iter().map(|c| TCol::of(*c)).collect();
        if let Some(total) = p.total {
            cols.push(TCol::named(total, Some(DataType::Boolean)));
        }
        for (n, e) in &p.items {
            cols.push(TCol::named(n.clone(), self.static_type(e, 0)));
        }
        if p.total.is_some() {
            let width = p.groups.len();
            for r in &mut rows {
                r.insert(width.min(r.len()), V::Bool(false));
            }
            if total_first || rows.len() < take {
                let whole = call("SUMMARIZECOLUMNS", named_items().collect());
                let scope = Scope { fc: &fc, ..scope };
                let t = self.table(&whole, &scope)?;
                let row = self.tab_values(&t)?.iter().next().map(|items| {
                    let blank = std::iter::repeat_n(V::Blank, width);
                    let mark = std::iter::once(V::Bool(true));
                    blank.chain(mark).chain(items.iter().cloned()).collect::<Vec<V>>()
                });
                match row {
                    Some(row) => rows.insert(if total_first { 0 } else { rows.len() }, row),
                    // no value at all: no row either
                    None => rows.clear(),
                }
            }
        }
        Ok(Some(Tab::tuples(cols, rows)))
    }

    /// `e` taken apart, when it is a `SUMMARIZECOLUMNS` whose only subtotal is the grand total.
    fn taken_apart<'e>(&mut self, e: &'e Expr, s: &Scope) -> Result<Option<Parts<'e>>, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") {
            return Ok(None);
        }
        let f = "SUMMARIZECOLUMNS";
        let mut p = Parts {
            groups: Vec::new(),
            columns: Vec::new(),
            total: None,
            filters: vec![None],
            items: Vec::new(),
        };
        let mut plain = false;
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            i = i.saturating_add(1);
            let columns: Vec<&Expr> = match a {
                Expr::Str { .. } => {
                    i = i.saturating_sub(1);
                    break;
                }
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    plain = true;
                    vec![a]
                }
                Expr::Call { name, args: ra, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    let (Some(of), Some(Expr::Str { value, .. }), 2, None) =
                        (arg(ra, 0), arg(ra, 1), ra.len(), p.total)
                    else {
                        return Ok(None);
                    };
                    p.total = Some(value);
                    match of {
                        Expr::Column { .. } => vec![of],
                        Expr::Call { name, args: ga, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                            ga.iter().flatten().collect()
                        }
                        _ => return Ok(None),
                    }
                }
                Expr::Call { name, .. } if super::topn::is_grouping_modifier_name(name) => return Ok(None),
                other if self.is_table_expr(other, s.env) => {
                    p.filters.push(Some(other.clone()));
                    continue;
                }
                _ => return Ok(None),
            };
            for c in columns {
                let Expr::Column { variation: None, .. } = c else {
                    return Ok(None);
                };
                let Ok(id) = self.col_arg(c, &[], f) else {
                    return Ok(None);
                };
                if p.groups.contains(&id) {
                    return Ok(None);
                }
                p.groups.push(id);
                p.columns.push(c);
            }
        }
        let Ok(items) = pairs(args, i, f) else {
            return Ok(None);
        };
        p.items = items;
        // (a column beside the subtotal's has a total of its own for each value)
        let shape = !(p.groups.is_empty() || p.items.is_empty() || plain && p.total.is_some());
        Ok(shape.then_some(p))
    }

    /// Whether `e` is a number made of aggregations by operators that no value makes fail: one more
    /// filter on a grouping column changes it in no group the filter keeps.
    fn unmoved(&mut self, e: &Expr, env: &Env, names: &mut Vec<String>, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        if names.is_empty()
            && let Some((agg, c)) = self.direct_agg(e, env, 0)
        {
            return match agg {
                Agg::Min | Agg::Max => matches!(
                    self.col_type(c),
                    Some(DataType::Int64 | DataType::Double | DataType::Decimal)
                ),
                _ => true,
            };
        }
        match e {
            // (a far larger one may pass what Currency holds)
            Expr::Number { text, .. } => text.len() <= 6,
            Expr::Name { name, .. } => names.iter().any(|n| n.eq_ignore_ascii_case(name)),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let Some(def) = self.measure_def(table.as_deref(), name) else {
                    return false;
                };
                let body = def.expr.as_ref();
                body.is_some_and(|b| self.unmoved(b, &Env::new(), &mut Vec::new(), d))
            }
            Expr::Unary { op, operand, .. } => {
                matches!(op.as_str(), "-" | "+") && self.unmoved(operand, env, names, d)
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                // (a product of two sums may pass what Currency holds)
                let factor = |e: &Expr| matches!(e, Expr::Number { text, .. } if text.len() <= 4);
                let op = op.as_str();
                (matches!(op, "+" | "-" | "/") || op == "*" && (factor(lhs) || factor(rhs)))
                    && self.unmoved(lhs, env, names, d)
                    && self.unmoved(rhs, env, names, d)
            }
            Expr::Call { name, args, .. } => {
                let two = name.eq_ignore_ascii_case("DIVIDE") && matches!(args.len(), 2 | 3);
                (two || name.eq_ignore_ascii_case("COALESCE"))
                    && args
                        .iter()
                        .all(|a| a.as_ref().is_some_and(|a| self.unmoved(a, env, names, d)))
            }
            Expr::Var { bindings, body, .. } => {
                let outer = names.len();
                let mut ok = true;
                for b in bindings {
                    ok = ok && self.unmoved(&b.value, env, names, d);
                    names.push(b.name.clone());
                }
                let ok = ok && self.unmoved(body, env, names, d);
                names.truncate(outer);
                ok
            }
            _ => false,
        }
    }

    /// Whether no sum in the values of a grouping can pass what a whole number or Currency holds: such an
    /// error in a group that is not read would not be told.
    fn all_within<'e>(&mut self, items: impl Iterator<Item = &'e Expr>, env: &Env) -> Result<bool, Fail> {
        // (each column summed, and how far its sum is to stay)
        let mut sums: Vec<(ColId, u64)> = Vec::new();
        for e in items {
            let factor = match self.direct_agg(e, env, 0) {
                Some(_) => 1,
                None => FACTOR,
            };
            let mut of = Vec::new();
            self.aggs_of(e, env, &mut of, 0);
            let summed = of.into_iter().filter(|(agg, _)| *agg == Agg::Sum);
            sums.extend(summed.map(|(_, c)| (c, factor)));
        }
        for (c, factor) in sums {
            let (d, n) = (self.col(c)?, self.rows(self.col_table(c)?)?);
            let most = u64::try_from(n).unwrap_or(u64::MAX).saturating_mul(factor);
            if farthest(&d)
                .checked_mul(most)
                .is_none_or(|x| i64::try_from(x).is_err())
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The aggregations `e`, which [`Engine::unmoved`] follows, reads.
    fn aggs_of(&mut self, e: &Expr, env: &Env, out: &mut Vec<(Agg, ColId)>, depth: usize) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        if let Some(read) = self.direct_agg(e, env, 0) {
            if !out.contains(&read) {
                out.push(read);
            }
            return;
        }
        match e {
            Expr::Column { table, name, .. } => {
                if let Some(def) = self.measure_def(table.as_deref(), name)
                    && let Some(b) = &def.expr
                {
                    self.aggs_of(b, &Env::new(), out, d);
                }
            }
            Expr::Unary { operand, .. } => self.aggs_of(operand, env, out, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.aggs_of(lhs, env, out, d);
                self.aggs_of(rhs, env, out, d);
            }
            Expr::Call { args, .. } => args.iter().flatten().for_each(|a| self.aggs_of(a, env, out, d)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().for_each(|b| self.aggs_of(&b.value, env, out, d));
                self.aggs_of(body, env, out, d);
            }
            _ => {}
        }
    }

    /// What the rows of `t` are read for in the grouping `p`, when they can be read alone.
    fn read_alone(&mut self, t: TabId, p: &Parts<'_>, env: &Env) -> Result<Option<Alone>, Fail> {
        let mut aggs = Vec::new();
        for (_, e) in &p.items {
            let e = match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("IGNORE") => arg(args, 0),
                other => Some(*other),
            };
            let Some(e) = e else {
                return Ok(None);
            };
            self.aggs_of(e, env, &mut aggs, 0);
        }
        for (_, c) in &aggs {
            if self.col_table(*c)? != t {
                return Ok(None);
            }
        }
        let first = aggs.first().map(|(_, c)| *c);
        let skips = |(agg, c): &(Agg, ColId)| {
            let blind = matches!(agg, Agg::Sum | Agg::Avg | Agg::Count | Agg::Min | Agg::Max);
            blind && Some(*c) == first
        };
        let mut valued = first.filter(|_| aggs.iter().all(skips));
        if let Some(c) = valued
            && self.col(c)?.codes.known_blank() == Some(false)
        {
            valued = None;
        }
        Ok((!aggs.is_empty()).then(|| Alone {
            table: t,
            groups: p.groups.clone(),
            aggs,
            valued,
        }))
    }

    /// [`Engine::leading`] over the first texts of the column `c` that is `level`-th in the order, whatever rows
    /// have them: the context of the others. `None`: they were not read.
    fn first_tried(
        &mut self,
        cut: &Cut<'_>,
        level: usize,
        (c, desc): (ColId, bool),
        fc: &FCtx,
        enough: u64,
        out: &mut Vec<Vec<V>>,
    ) -> Result<Option<FCtx>, Fail> {
        let Some(a) = &cut.alone else {
            return Ok(None);
        };
        let d = self.col(c)?;
        let (card, n) = (d.values.len(), self.rows(a.table)?);
        let most = cut.take.saturating_sub(out.len()).saturating_mul(TRIED);
        if most.saturating_mul(TRIED) >= card {
            return Ok(None);
        }
        let Some(head) = first_codes(self.lang, &d, most, card, desc) else {
            return Ok(None);
        };
        let mut others = vec![true; card];
        let (mut tried, mut at, mut most) = (0usize, 0usize, most);
        // (the values after them are ordered already: a few more cost less than counting the rows of all)
        while tried < TRIES && out.len() < cut.take {
            // (every code of the last value taken)
            let (mut codes, mut whole) = (Vec::with_capacity(most), false);
            for (code, other) in head.codes.iter().skip(at) {
                if *other && codes.len() >= most {
                    whole = true;
                    break;
                }
                codes.push(*code);
            }
            if !whole {
                break;
            }
            let taken = codes.len();
            at = at.saturating_add(taken);
            codes.sort_unstable();
            let mut first = fc.child();
            first.filters.push(self.codes_filter(c, &codes)?);
            let rows = self.rows_left(a.table, fc, Some((c, &codes)))?;
            let Some(rows) = rows.filter(|r| few_left(r.len() as u64, n)) else {
                break;
            };
            let before = out.len();
            self.leading(cut, level, &first, Some(rows), enough, out)?;
            for code in codes {
                if let Some(o) = others.get_mut(code as usize) {
                    *o = false;
                }
            }
            tried = tried.saturating_add(1);
            #[cfg(test)]
            MOST_TRIES.with(|n| n.set(n.get().max(tried)));
            // as many as the groups lacking take, were the next values to have as many as these, and a quarter
            // more; no more than the order holds
            let (made, lacks) = (
                out.len().saturating_sub(before),
                cut.take.saturating_sub(out.len()),
            );
            let next = match made {
                0 => taken.saturating_mul(8),
                _ => taken.saturating_mul(lacks).div_ceil(made),
            };
            let left = head.codes.len().saturating_sub(at);
            most = next.saturating_add(next / 4).max(FEW_VALUES);
            if most >= left && made > 0 && lacks.saturating_mul(taken) / made < left {
                most = left.saturating_sub(1);
            }
        }
        if tried == 0 {
            return Ok(None);
        }
        let others: Vec<u32> = (0u32..).zip(others).filter(|(_, o)| *o).map(|(c, _)| c).collect();
        let mut rest = fc.child();
        rest.filters.push(self.codes_filter(c, &others)?);
        Ok(Some(rest))
    }

    /// Whether the only column aggregated has a value in so few rows of its table that they are read alone.
    fn few_have_a_value(&mut self, a: &Alone) -> Result<bool, Fail> {
        let Some(v) = a.valued else {
            return Ok(false);
        };
        let (d, n) = (self.col(v)?, self.rows(a.table)?);
        let blank = self.full_counts(&d)?.and_then(|c| c.first().copied());
        Ok(few_left((n as u64).saturating_sub(blank.unwrap_or(0)), n))
    }

    /// The rows `fc` leaves that hold a value of the only column aggregated (all of them when there is none),
    /// and their context. `None`: they are not few, or not found by one scan.
    fn rows_of_values(&mut self, cut: &Cut<'_>, fc: &FCtx) -> Result<(Option<Left>, Option<FCtx>), Fail> {
        let Some(a) = &cut.alone else {
            return Ok((None, None));
        };
        let mut valued = fc.child();
        if let Some(v) = a.valued {
            let card = u32::try_from(self.col(v)?.values.len()).unwrap_or(u32::MAX);
            let with: Vec<u32> = (1..card).collect();
            valued.filters.push(self.codes_filter(v, &with)?);
        }
        let rows = self.rows_left(a.table, &valued, None)?;
        let few = rows.filter(|r| few_left(r.len() as u64, self.rows(a.table).unwrap_or(0)));
        Ok(match few {
            Some(r) => (Some(r), Some(valued)),
            None => (None, None),
        })
    }

    /// Adds to `out` the first rows of the groups in `fc`, by the values of the order's column
    /// `level` on, until it has as many as asked (`rows`: those `fc` leaves, when they are read alone).
    /// `false`: nothing was read, the groups are to be read at once (only at the first column).
    fn leading(
        &mut self,
        cut: &Cut<'_>,
        level: usize,
        fc: &FCtx,
        rows: Option<Left>,
        enough: u64,
        out: &mut Vec<Vec<V>>,
    ) -> Result<bool, Fail> {
        let mut rows = rows;
        let mut own = None;
        // (most rows have no value: those that do are read alone)
        if rows.is_none()
            && level == 0
            && let Some(a) = &cut.alone
            && self.few_have_a_value(a)?
        {
            (rows, own) = self.rows_of_values(cut, fc)?;
        }
        let fc_of_values = own;
        let fc = fc_of_values.as_ref().unwrap_or(fc);
        let card = match cut.by.get(level) {
            Some((c, _)) => self.col(*c)?.values.len(),
            None => 0,
        };
        let whole = |r: &Left| {
            r.len() <= NOT_CUT || r.len() <= NOT_CUT_BY_MANY && r.len() <= card.saturating_mul(ROWS_PER_VALUE)
        };
        let by = cut.by.get(level).copied();
        let (Some((c, desc)), false) = (by, rows.as_ref().is_some_and(whole)) else {
            return match rows.is_none() && level == 0 {
                true => Ok(false),
                false => self.part(cut, fc, rows, out).map(|()| true),
            };
        };
        // (the first texts of many are tried: counting the rows of each costs a state for every one)
        let rest = match rows.is_none() && !cut.unsure && card >= TRIED_FROM {
            true => self.first_tried(cut, level, (c, desc), fc, enough, out)?,
            false => None,
        };
        if out.len() >= cut.take {
            return Ok(true);
        }
        let tried = rest.is_some();
        let fc = rest.as_ref().unwrap_or(fc);
        let counted = match rows.as_mut() {
            Some(r) => self.codes_left(r, fc, c)?.map(|codes| count_codes(&codes, card)),
            None => self.rows_by_code(&cut.counts, c, fc)?,
        };
        let Some(mut met) = counted else {
            return match rows.is_none() && level == 0 && !tried {
                true => Ok(false),
                false => self.part(cut, fc, rows, out).map(|()| true),
            };
        };
        // the filters leave few rows with a value
        let mut own = None;
        if let (None, Some(a)) = (&rows, &cut.alone) {
            let left = met.iter().fold(0u64, |a, (_, n)| a.saturating_add(*n));
            if few_left(left, self.rows(a.table)?) {
                (rows, own) = self.rows_of_values(cut, fc)?;
            }
        }
        let fc = own.as_ref().unwrap_or(fc);
        let d = self.col(c)?;
        let deeper = cut.by.len() > level.saturating_add(1);
        // the most groups one of its values has
        let mut below = 1usize;
        for (c, _) in cut.by.iter().skip(level.saturating_add(1)) {
            below = below.saturating_mul(self.col(*c)?.values.len());
        }
        // the first values, more of them, then all the others, in no order
        let (asked, mut enough) = (enough, enough);
        let (mut round, mut cuts) = (0usize, 0usize);
        loop {
            let before = out.len();
            let left = met.iter().fold(0u64, |a, (_, n)| a.saturating_add(*n));
            if left == 0 {
                return Ok(true);
            }
            // (no more groups than rows with a value: few of them are made as fast as they are chosen)
            let first = level == 0 && round == 0 && rows.is_none() && !tried;
            if first && left < MANY_ROWS as u64 && cut.alone.is_none() {
                return Ok(false);
            }
            let lacks = cut.take.saturating_sub(out.len());
            // (one all of whose groups are needed is not cut; at the last column it is one group, better summed
            // apart from the others' rows)
            let heavy = |n: u64| n / 4 > enough && if deeper { below / 2 > lacks } else { n > left / 4 };
            self.tick(met.len())?;
            // (a value has a group at least, unless a condition leaves it out: one alone at the last column. Some
            // are blank)
            let want = match cut.unsure {
                true => usize::MAX,
                false => lacks.saturating_add(lacks / 4).max(FEW_VALUES),
            };
            let want = Want {
                rows: if deeper || cut.unsure { enough } else { u64::MAX },
                values: want,
                least: lacks.div_ceil(below.max(1)),
            };
            let ordered = match enough {
                u64::MAX => None,
                _ if rows.as_ref().is_some_and(whole) => None,
                _ => first_values(self.lang, &d, &met, want, desc),
            };
            let mut codes: Vec<u32> = Vec::new();
            // the values of `codes`: those of one alone are cut by the next column, whose order is not
            // that of the rows of several
            let mut values = 0usize;
            let of = |c: &u32| rows_of(&met, *c);
            for value in ordered.iter().flatten() {
                let apart = heavy(value.iter().map(of).sum());
                if values > 0 && apart {
                    break;
                }
                codes.extend(value);
                values = values.saturating_add(1);
                if apart {
                    break;
                }
            }
            let mut held: u64 = codes.iter().map(of).sum();
            let alone = values == 1 && heavy(held);
            // most of what is left: all of it
            if !alone && (ordered.is_none() || held > left / 2) {
                if round == 0 {
                    return match first {
                        true => Ok(false),
                        false => self.part(cut, fc, rows, out).map(|()| true),
                    };
                }
                codes = met.iter().map(|(c, _)| *c).collect();
                held = left;
            }
            codes.sort_unstable();
            let mut narrowed = fc.child();
            narrowed.filters.push(self.codes_filter(c, &codes)?);
            // (so few groups there may be that one more scan makes them all, and lists none but them)
            let held_rows = usize::try_from(held).unwrap_or(usize::MAX);
            let scanned = !alone
                && codes.len().saturating_mul(below) <= SCANNED
                && card.saturating_mul(below) <= held_rows
                && cut.members <= SMALL_TABLE.max(held_rows);
            // (the rows chosen, read alone from now on when they are few)
            let chosen = match (rows.as_mut(), &cut.alone) {
                (None, Some(_)) if scanned => {
                    self.led = Some(Led::default());
                    None
                }
                (Some(r), _) => self.rows_of_codes(r, fc, c, &codes)?,
                (None, Some(a)) if few_left(held, self.rows(a.table)?) => {
                    self.rows_left(a.table, fc, Some((c, &codes)))?
                }
                _ => None,
            };
            let made = match alone {
                true => {
                    let next = level.saturating_add(1);
                    self.leading(cut, next, &narrowed, chosen, enough, out)
                        .map(|_| ())
                }
                false => self.part(cut, &narrowed, chosen, out),
            };
            self.led = None;
            made?;
            if out.len() >= cut.take {
                return Ok(true);
            }
            met.retain(|(c, _)| codes.binary_search(c).is_err());
            // (how many groups one value has says nothing of the others: the blank of the rows without a
            // member is one for a sixth of them)
            if alone && cuts < MOST_CUT {
                (cuts, enough) = (cuts.saturating_add(1), asked);
                round = round.max(1);
                continue;
            }
            // as many values more as the groups lacking had in this part, of as many rows as those left have on
            // average; most of what is left: all of it
            let made = out.len().saturating_sub(before) as u128;
            let lacks = cut.take.saturating_sub(out.len()) as u128;
            let left_of_each = u128::from(left.saturating_sub(held)) / (met.len().max(1) as u128);
            let more = match made {
                0 => u128::from(enough) * 8,
                _ => (codes.len() as u128) * lacks * 2 / made * left_of_each.max(1),
            };
            let more = u64::try_from(more).unwrap_or(u64::MAX).max(asked);
            enough = match more > left.saturating_sub(held) / 4 || round.saturating_add(2) >= ROUNDS {
                true => u64::MAX,
                false => more,
            };
            round = round.saturating_add(1);
        }
    }

    /// Adds to `out` the first rows of the groups in `fc`, as many as it lacks, from `rows` alone when they
    /// are those it leaves.
    fn part(
        &mut self,
        cut: &Cut<'_>,
        fc: &FCtx,
        rows: Option<Left>,
        out: &mut Vec<Vec<V>>,
    ) -> Result<(), Fail> {
        #[cfg(test)]
        PARTS.with(|c| c.set(c.get().saturating_add(1)));
        let scope = Scope {
            fc,
            rc: &[],
            env: cut.env,
            depth: 0,
            mdepth: 0,
        };
        let lacks = cut.take.saturating_sub(out.len()) as f64;
        if let (Some(mut rows), Some(a)) = (rows, &cut.alone)
            && self.lead(&mut rows, fc, &a.groups, &a.aggs)?
        {
            let t = self.top_n_of(lacks, cut.source, cut.keys_of, &scope);
            self.led = None;
            let t = self.tab_values(&t?)?;
            // (rows that tie are in the order of the whole grouping's, which these groups are not)
            let places: Vec<usize> = cut
                .by
                .iter()
                .filter_map(|(c, _)| a.groups.iter().position(|g| g == c))
                .collect();
            let lang = self.lang;
            let same = |x: &Vec<V>, y: &Vec<V>| {
                let at = |r: &Vec<V>, i: usize| r.get(i).cloned().unwrap_or(V::Blank);
                let mut places = places.iter();
                places.all(|i| sort_cmp(lang, &at(x, *i), &at(y, *i)).is_eq())
            };
            let made: Vec<&Vec<V>> = t.iter().collect();
            if !made.windows(2).any(|w| matches!(w, [x, y] if same(x, y))) {
                out.extend(made.into_iter().cloned());
                return Ok(());
            }
        }
        let t = self.top_n_of(lacks, cut.source, cut.keys_of, &scope)?;
        out.extend(self.tab_values(&t)?.iter().cloned());
        Ok(())
    }

    /// The counts of rows by which the values `items` can be other than blank, over the tables `tabs`:
    /// those where a summed column holds a value, when all of them read such columns, else every row. A
    /// measure blank in most rows has few groups among the first ones.
    fn counted_by(&mut self, items: &[&Expr], tabs: &[TabId], env: &Env) -> Result<Vec<(Agg, ColId)>, Fail> {
        let mut read = Vec::new();
        for e in items {
            self.aggs_of(e, env, &mut read, 0);
        }
        let mut out = Vec::new();
        for (agg, c) in read {
            if !matches!(agg, Agg::Sum | Agg::Avg | Agg::Count) {
                out.clear();
                break;
            }
            // (an exact sum counts them as it adds; one of doubles may be made another way, which does not)
            let exact = matches!(self.col_type(c), Some(DataType::Decimal | DataType::Int64));
            let agg = if exact { agg } else { Agg::Count };
            if !out.iter().any(|(_, x)| *x == c) {
                out.push((agg, c));
            }
        }
        if out.is_empty() || out.len() > MOST_COUNTS {
            out.clear();
            for t in tabs {
                out.extend(self.value_cols(*t).first().map(|c| (Agg::CountRows, *c)));
            }
        }
        Ok(out)
    }

    /// How many of the rows `counts` counts, among those visible in `fc`, each value of the column `c` that
    /// has some has, by code; `None`: it does not reach one of their tables by one path.
    fn rows_by_code(
        &mut self,
        counts: &[(Agg, ColId)],
        c: ColId,
        fc: &FCtx,
    ) -> Result<Option<Vec<(u32, u64)>>, Fail> {
        let of = self.col_table(c)?;
        let card = self.col(c)?.values.len();
        if counts.is_empty() {
            return Ok(None);
        }
        let mut plans = Vec::with_capacity(counts.len());
        for (agg, counted) in counts {
            let t = self.col_table(*counted)?;
            let reached = self.reach(fc, t)?.get(of).copied().unwrap_or(false);
            if !reached || self.lut_unmade(fc, t, c)?.is_none() {
                return Ok(None);
            }
            match self.vector_plan(*agg, *counted, fc, &[c])? {
                Some(plan) => plans.push(plan),
                None => return Ok(None),
            }
        }
        let mut out = Vec::new();
        for code in 0..u32::try_from(card).unwrap_or(u32::MAX) {
            let mut n = 0u64;
            for plan in &plans {
                match plan.rows_held(plan.group_of(&[code])) {
                    Some(x) => n = n.saturating_add(x),
                    None => return Ok(None),
                }
            }
            if n > 0 {
                out.push((code, n));
            }
        }
        Ok(Some(out))
    }
}

/// Whether `left` rows of a table of `rows` are few enough to be read alone.
fn few_left(left: u64, rows: usize) -> bool {
    usize::try_from(left).is_ok_and(|n| n.saturating_mul(FEW_LEFT) <= rows)
}

/// How many times each of `codes`, of a column of `card`, is there, by code.
fn count_codes(codes: &[u32], card: usize) -> Vec<(u32, u64)> {
    if card <= codes.len() {
        let mut rows = vec![0u64; card];
        for code in codes {
            if let Some(n) = rows.get_mut(*code as usize) {
                *n = n.saturating_add(1);
            }
        }
        return (0u32..).zip(rows).filter(|(_, n)| *n > 0).collect();
    }
    let mut codes = codes.to_vec();
    bicraft_scan::pool::sort(&mut codes);
    let same = codes.chunk_by(|a, b| a == b);
    same.filter_map(|c| Some((*c.first()?, c.len() as u64))).collect()
}

/// The rows `met` counts for `code`.
fn rows_of(met: &[(u32, u64)], code: u32) -> u64 {
    let at = met.binary_search_by_key(&code, |(c, _)| *c).ok();
    at.and_then(|i| met.get(i)).map_or(0, |(_, n)| *n)
}

/// [`super::super::store::DerivedSet::farthest`] of the column `d`.
pub(in crate::preview) fn farthest(d: &ColData) -> u64 {
    let find = || {
        if let Some((packed, base, step)) = d.codes.affine() {
            // (the largest id, not how many there are: they may lie far apart)
            let far = step.unsigned_abs().saturating_mul(u64::from(packed.max_id()));
            return base.unsigned_abs().saturating_add(far);
        }
        d.values.ready();
        let of = |v: &CellValue| match v {
            CellValue::Int(x) | CellValue::Decimal(x) => x.unsigned_abs(),
            // (as Currency, when others of the column are)
            CellValue::Real(x) => (x.abs() * 10_000.0) as u64,
            _ => 0,
        };
        let (n, block) = (d.values.len(), super::super::sort::BLOCK);
        let part = |b: usize| {
            let from = b.saturating_mul(block);
            let codes = from..from.saturating_add(block).min(n);
            codes.map(|c| d.values.with(c, of)).max().unwrap_or(0)
        };
        let parts = n.div_ceil(block);
        let far = bicraft_scan::pool::map(parts, part);
        far.map_or(u64::MAX, |f| f.into_iter().max().unwrap_or(0))
    };
    *d.derived.get().farthest.once(find)
}

/// A condition on the values of a grouping (`FILTER(SUMMARIZECOLUMNS(…, "x", …), [x] > 100)`) that
/// compares numbers, so that no row makes it fail.
#[derive(Debug)]
pub(super) enum Kept {
    Both(Box<[Kept; 2]>),
    Either(Box<[Kept; 2]>),
    Compare(String, Side, Side),
}

/// A side of a comparison of [`Kept`]: the value of an item, or a constant.
#[derive(Debug)]
pub(super) enum Side {
    Item(usize),
    Is(V),
}

impl Kept {
    /// The condition `e` on the items of `names`; `None`: it reads something else.
    pub(super) fn of(e: &Expr, names: &[&str], depth: usize) -> Option<Kept> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        let two = |a: &Expr, b: &Expr| Some(Box::new([Kept::of(a, names, d)?, Kept::of(b, names, d)?]));
        match e {
            Expr::Binary { op, lhs, rhs, .. } => match op.as_str() {
                "&&" => two(lhs, rhs).map(Kept::Both),
                "||" => two(lhs, rhs).map(Kept::Either),
                "<" | "<=" | ">" | ">=" | "=" | "<>" => {
                    let (a, b) = (Side::of(lhs, names)?, Side::of(rhs, names)?);
                    Some(Kept::Compare(op.clone(), a, b))
                }
                _ => None,
            },
            Expr::Call { name, args, .. } => match args.as_slice() {
                [Some(a), Some(b)] if name.eq_ignore_ascii_case("AND") => two(a, b).map(Kept::Both),
                [Some(a), Some(b)] if name.eq_ignore_ascii_case("OR") => two(a, b).map(Kept::Either),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether it holds where the items have the values `at` gives; `None`: a value does not compare.
    pub(super) fn holds(&self, lang: TextOrder, at: &impl Fn(usize) -> V) -> Option<bool> {
        match self {
            Kept::Both(k) => {
                let [a, b] = &**k;
                Some(a.holds(lang, at)? && b.holds(lang, at)?)
            }
            Kept::Either(k) => {
                let [a, b] = &**k;
                Some(a.holds(lang, at)? || b.holds(lang, at)?)
            }
            Kept::Compare(op, a, b) => {
                let value = |s: &Side| match s {
                    Side::Item(i) => at(*i),
                    Side::Is(v) => v.clone(),
                };
                compares(lang, op, &value(a), &value(b))
            }
        }
    }
}

impl Side {
    fn of(e: &Expr, names: &[&str]) -> Option<Side> {
        match e {
            Expr::Number { text, .. } => V::literal(text).map(Side::Is),
            Expr::Unary { op, operand, .. } if op == "-" => match operand.as_ref() {
                Expr::Number { text, .. } => negate(&V::literal(text)?).ok().map(Side::Is),
                _ => None,
            },
            Expr::Column {
                table: None,
                name,
                variation: None,
                ..
            } => names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
                .map(Side::Item),
            _ => None,
        }
    }
}

/// The first values of the column `d` in the order [`super::tables::sort_cmp`] gives them (`desc`: from
/// the last), until they are as many as `want` or have about as many of the rows `rows` counts for the codes that have some, by code:
/// the codes of each value, those of no row left out; one value at least. `None`: a value has no place among the others.
fn first_values(
    lang: TextOrder,
    d: &ColData,
    rows: &[(u32, u64)],
    want: Want,
    desc: bool,
) -> Option<Vec<Vec<u32>>> {
    let of = |code: u32| rows_of(rows, code);
    let met: Vec<u32> = rows.iter().map(|(c, _)| *c).collect();
    let all = rows.iter().fold(0u64, |a, (_, n)| a.saturating_add(*n));
    let average = (all / u64::try_from(met.len()).ok()?.max(1)).max(1);
    let most = usize::try_from(want.rows / average).unwrap_or(usize::MAX);
    let most = most.saturating_add(most / 4).max(FEW_VALUES).max(want.least);
    let most = most.min(want.values.saturating_add(1)).min(met.len());
    // the first codes of an order, by value, each with whether its value is another than the one before
    let by_value = |order: &mut dyn Iterator<Item = (u32, bool)>| {
        let (mut out, mut held, mut other): (Vec<Vec<u32>>, u64, bool) = (Vec::new(), 0, false);
        for (code, new) in order {
            other |= new;
            let enough = held >= want.rows && out.len() >= want.least;
            if other && (enough || out.len() >= want.values) {
                break;
            }
            if of(code) == 0 {
                continue;
            }
            held = held.saturating_add(of(code));
            match out.last_mut() {
                Some(value) if !other => value.push(code),
                _ => out.push(vec![code]),
            }
            other = false;
        }
        out
    };
    // (of all the values of the column, more than `most` when some have no row)
    let among = usize::try_from(
        (most as u128 * d.values.len() as u128 / met.len().max(1) as u128).min(usize::MAX as u128),
    );
    if let Some(head) = first_codes(lang, d, among.unwrap_or(most), met.len(), desc) {
        let out = by_value(&mut head.codes.iter().copied());
        if !out.is_empty() {
            return Some(out);
        }
    }
    d.values.ready();
    let value = |c: &u32| d.values.with(*c as usize, V::of_cell);
    let parts: Vec<&[u32]> = met.chunks(super::super::sort::BLOCK).collect();
    let read = |p: usize| -> Vec<V> {
        parts
            .get(p)
            .into_iter()
            .flat_map(|c| c.iter().map(value))
            .collect()
    };
    let values: Vec<V> = bicraft_scan::pool::map(parts.len(), read)?
        .into_iter()
        .flatten()
        .collect();
    if values
        .iter()
        .any(|v| matches!(v, V::Num(x) | V::Date(x) if x.is_nan()))
    {
        return None;
    }
    let at = |i: usize| values.get(i).unwrap_or(&V::Blank);
    let order: Vec<(usize, bool)> = match TopKey::read(met.len(), at) {
        Some(k) => {
            let by = |a: usize, b: usize| {
                let o = k.cmp_rows(a, b);
                if desc { o.reverse() } else { o }
            };
            let mut some = k.candidates(most, desc);
            some.sort_by(|a, b| by(*a, *b));
            let mut before = None;
            let new = |i: usize| before.replace(i).is_none_or(|b| by(b, i).is_ne());
            let new: Vec<bool> = some.iter().copied().map(new).collect();
            some.into_iter().zip(new).collect()
        }
        None => {
            let some = first_texts(lang, met.len(), most, desc, at);
            in_order(lang, &some.unwrap_or_else(|| (0..met.len()).collect()), desc, at)
        }
    };
    let mut codes = order
        .iter()
        .filter_map(|(i, new)| met.get(*i).map(|c| (*c, *new)));
    Some(by_value(&mut codes))
}

#[cfg(test)]
thread_local! {
    /// How many `TOPN`s were answered from the first values of their columns on this thread, and the parts
    /// they grouped.
    pub(super) static LEADING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static PARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The most times the next of a column's first texts were tried.
    pub(super) static MOST_TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[path = "preview_eval_leading_shown.rs"]
mod shown;
