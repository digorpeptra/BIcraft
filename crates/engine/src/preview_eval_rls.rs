//! The rows row-level security keeps under View as (`preview_rls.rs`), with the viewer's DAX
//! evaluator ([`super`]) on the data as stored.
//!
//! Per role (Microsoft Learn, "Row-level security (RLS) with Power BI" and the tabular model's
//! `TablePermission.FilterExpression`): each table filter is a DAX boolean expression evaluated
//! in the row context of each row of its table, with no filter; the rows it keeps then filter
//! the other tables through the model's active relationships, as a filter on the one side
//! filters the many side, and back from the many side to the one side when the relationship's
//! `securityFilteringBehavior` is `bothDirections` (`none`: the relationship carries no
//! security filter). A table filtered this way loses its rows whose key matches no kept row.
//! Several roles: the rows each role keeps are united, per table; a role that filters nothing
//! (or an administrator's) keeps every row; with only roles whose model permission is `none`
//! View as is an error (`preview_rls.rs`, as the engine refuses them).
//!
//! Checked against Analysis Services (Power BI Desktop 2.160.1151.0, `tests/dax_rls`):
//! - a filter is evaluated on the table's virtual blank row too (every column blank), so a
//!   filter that keeps blanks keeps the facts whose key matches no row;
//! - a filter that reads another table sees it unsecured;
//! - each table's filter spreads through the relationships on its own, never back into its own
//!   table, nor back across the relationship it came by, and the spreads intersect;
//! - a one-to-one relationship carries the filter both ways whatever its
//!   `securityFilteringBehavior`; a row without a partner goes with the other side's blank row;
//! - a table no role restricts keeps its blank row as stored; a restricted one when some role
//!   keeps it;
//! - several roles: a table narrowed from the many side of a relationship keeps its blank row in
//!   the union only when a kept row's key is blank (an unmatched key that is not blank is not
//!   enough), and the one-to-one partners' rows without a partner follow that; the facts whose
//!   key matches nothing still group under blank (a hidden blank row, [`Secured`]); a `none` role
//!   chosen with others reads like a role with its filters.
//!
//! On a table of tens of millions of rows ([`kept_rows`], [`cross`]): each condition a filter joins
//! by `&&` is evaluated once per value of the columns it reads, or by blocks of rows, and row by row
//! only when neither can; the rows of a value, and those a relationship reaches, are one parallel
//! scan of the column's codes each.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_dax::ast::Expr;
use bicraft_model::Role;
use bicraft_scan as scan;
use bicraft_scan::RowSet;

use super::super::store::ColData;
use super::super::{Ctx, Fail};
use super::factrows::{conjuncts, first_rows_of_combos};
use super::storage::blocks::rows_of_combos;
use super::storage::pure_function;
use super::{ColId, Engine, Env, FCtx, NONE, RowB, Scope, TCol, Tab, TabId, V, truth};

/// Longest time spent on the row filters of one View as.
pub(in crate::preview) const MAX_TOTAL: Duration = Duration::from_secs(120);
/// Rounds of propagation through relationships before giving up (each round narrows a table).
const MAX_ROUNDS: usize = 256;
/// Combinations of values a condition is evaluated for before it is tried by blocks of rows.
#[cfg(not(test))]
const FEW_VALUES: usize = 1 << 16;
#[cfg(test)]
const FEW_VALUES: usize = 16;
/// Most combinations of the values of several columns a condition is evaluated for.
#[cfg(not(test))]
const MAX_COMBOS: usize = 1 << 22;
#[cfg(test)]
const MAX_COMBOS: usize = 1 << 12;
/// Rows filtered at a time by the general evaluator.
#[cfg(not(test))]
const ROWS_AT_ONCE: usize = 1 << 20;
#[cfg(test)]
const ROWS_AT_ONCE: usize = 100;

/// [`Fail::told`] without the words before a missing value: the refusal it goes in says them.
fn fail_text(f: Fail) -> String {
    match f {
        Fail::Unsupported(r) => format!("not supported by bicraft's DAX evaluator: {r}"),
        f => f.reason(),
    }
}

/// A relationship as security filters cross it: (from table, to table, from column, to column,
/// back from the from side to the to side).
struct SecRel {
    from_t: usize,
    to_t: usize,
    from: usize,
    to: usize,
    both: bool,
    /// One-to-one: each side filters the other, whatever the security filtering direction
    /// (Desktop 2.160), and the rows without a partner go with the other side's blank row.
    one_to_one: bool,
    /// The to side has one row a key: it has a blank row for the rows without a match. The table of many owners has none, and a role
    /// on it keeps the rows that match those it keeps, as a filter does (Microsoft Learn, "Model relationships", "Limited relationships").
    to_one: bool,
}

/// What the selected roles keep: lower-cased table name → rows kept, for every table some
/// selected role restricts; lower-cased table name → whether the table shows its virtual blank
/// row, for every table; and the lower-cased tables whose blank row is hidden yet still takes
/// the kept rows of other tables whose key matches none of its rows (several roles, Desktop
/// 2.160: such rows group under blank in `SUMMARIZECOLUMNS` with a measure and in `CALCULATE`
/// filters, while `VALUES`, `ALL` and the table list no blank row).
pub(in crate::preview) type Secured = (HashMap<String, RowSet>, HashMap<String, bool>, HashSet<String>);

#[path = "preview_eval_rls_source.rs"]
pub(in crate::preview) mod source;

/// The relationships that carry a security filter.
fn security_rels(eng: &Engine<'_, '_>) -> Vec<SecRel> {
    let mut rels = Vec::new();
    for r in eng.model.relationships.iter().filter(|r| r.is_active) {
        let behavior = r
            .extra
            .get("securityFilteringBehavior")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("oneDirection");
        if behavior.eq_ignore_ascii_case("none") {
            continue;
        }
        let (Some(from), Some(to)) = (
            eng.col_id(&r.from_table, &r.from_column),
            eng.col_id(&r.to_table, &r.to_column),
        ) else {
            continue;
        };
        let (Ok(from_t), Ok(to_t)) = (eng.col_table(from), eng.col_table(to)) else {
            continue;
        };
        let one = |c: Option<&str>| c.is_none_or(|c| c.eq_ignore_ascii_case("one"));
        if from_t != to_t {
            // (no side of a limited one has a blank row: the rows without a partner go)
            let regular = !crate::storage_mode::is_limited(eng.model, r);
            let partners = r.from_cardinality.is_some()
                && one(r.from_cardinality.as_deref())
                && one(r.to_cardinality.as_deref());
            rels.push(SecRel {
                from_t,
                to_t,
                from,
                to,
                both: behavior.eq_ignore_ascii_case("bothDirections") || partners && !regular,
                one_to_one: regular && partners,
                to_one: regular && one(r.to_cardinality.as_deref()),
            });
        }
    }
    rels
}

/// `m`, of the rows of a table, without those from `own` on, which are keys of rows no role keeps
/// ([`source::Cuts::own`]).
fn own_rows(m: &mut [bool], own: Option<usize>) {
    if let Some(m) = own.and_then(|n| m.get_mut(n..)) {
        m.fill(false);
    }
}

/// The rows the roles keep and the blank rows the tables show ([`Secured`]). A table no role
/// restricts shows its blank row as the stored data has it (keys of hidden rows count, Desktop
/// 2.160: a role on the facts leaves a dimension's blank row); a restricted one when some role
/// keeps it and the stored data has it.
///
/// `own`: how many rows of a table are its own, where others stand after them ([`source::Cuts::own`]); `found`: the filters
/// that are not evaluated as they are written ([`source::Cuts::found`]).
pub(in crate::preview) fn secured_rows(
    ctx: &mut Ctx<'_>,
    roles: &[&Role],
    own: &HashMap<String, usize>,
    found: &source::Found,
) -> Result<Secured, String> {
    let mut eng = Engine::new(ctx);
    let start = Instant::now();
    // (one budget for the filters together, `MAX_TOTAL`)
    eng.start = start;
    eng.max_time = MAX_TOTAL;
    eng.max_work = u64::MAX;
    let tables = eng.tabs.len();
    let ends: Vec<Option<usize>> = eng.tabs.iter().map(|t| own.get(&t.lower).copied()).collect();
    let rels = security_rels(&eng);
    // per table: what the roles keep so far (`None`: no role restricted it yet)
    let mut union: Vec<Option<Vec<bool>>> = vec![None; tables];
    // tables some role leaves unrestricted (they keep every row)
    let mut open = vec![false; tables];
    // per table: some role restricting it keeps its blank row
    let mut union_blank = vec![false; tables];
    // several roles: a blank row is shown only for a blank key ([`Blanks`]); per table, some
    // role restricting it keeps its blank row for the unmatched keys
    let multi = roles.len() > 1;
    let mut union_reach = vec![false; tables];
    for (place, role) in roles.iter().enumerate() {
        let perm = role.model_permission.as_deref().unwrap_or("read");
        let mut masks: Vec<Option<Vec<bool>>> = vec![None; tables];
        // per table: whether its virtual blank row is kept (it takes the rows of the tables it
        // filters that match none of its rows)
        let mut blanks = Blanks::new(tables, multi);
        if perm.eq_ignore_ascii_case("administrator") {
            // administrators are not filtered
        } else if perm.eq_ignore_ascii_case("none") && !multi {
            for (t, m) in masks.iter_mut().enumerate() {
                *m = Some(vec![false; eng.rows(t).map_err(fail_text)?]);
            }
        } else {
            for tp in &role.table_permissions {
                let Some(text) = tp.filter_expression.as_deref().filter(|t| !t.trim().is_empty()) else {
                    continue;
                };
                let t = eng.table_id(&tp.table).ok_or_else(|| {
                    format!(
                        "role `{}` filters table `{}`, which is not in the model",
                        role.name, tp.table
                    )
                })?;
                let (mut m, blank) = row_filter(
                    &mut eng,
                    t,
                    text,
                    found.get(&(place, tp.table.to_lowercase())),
                    start,
                )
                .map_err(|e| format!("role `{}`, table `{}`: {e}", role.name, tp.table))?;
                own_rows(&mut m, ends.get(t).copied().flatten());
                // each table's filter spreads through the relationships on its own, never back
                // into its table (Desktop 2.160: a one-to-one partner that keeps no row does not
                // take the filtered table's unmatched rows away); the spreads intersect
                let mut own: Vec<Option<Vec<bool>>> = vec![None; tables];
                let mut own_blanks = Blanks::new(tables, multi);
                if let Some(slot) = own.get_mut(t) {
                    *slot = Some(m);
                }
                own_blanks.narrow(t, blank, blank);
                propagate(&mut eng, &rels, &mut own, &mut own_blanks, t, start, &ends)?;
                for (u, m) in own.into_iter().enumerate() {
                    if let Some(m) = m {
                        and_into(&mut masks, u, m);
                    }
                }
                for t in 0..tables {
                    blanks.narrow(t, own_blanks.shown(t), own_blanks.reach(t));
                }
            }
        }
        for t in 0..tables {
            let restricted = masks.get(t).is_some_and(Option::is_some);
            if restricted
                && blanks.shown(t)
                && let Some(u) = union_blank.get_mut(t)
            {
                *u = true;
            }
            if restricted
                && blanks.reach(t)
                && let Some(u) = union_reach.get_mut(t)
            {
                *u = true;
            }
            match masks.get_mut(t).and_then(Option::take) {
                None => {
                    if let Some(o) = open.get_mut(t) {
                        *o = true;
                    }
                }
                Some(m) => match union.get_mut(t) {
                    Some(slot @ None) => *slot = Some(m),
                    Some(Some(u)) => {
                        for (a, b) in u.iter_mut().zip(m) {
                            *a |= b;
                        }
                    }
                    None => {}
                },
            }
        }
    }
    let mut out = HashMap::new();
    let mut blank_rows = HashMap::new();
    let mut hidden_blank = HashSet::new();
    for (t, m) in union.into_iter().enumerate() {
        let stored = eng.has_blank_row(t).map_err(fail_text)?;
        let restricted = !open.get(t).copied().unwrap_or(true);
        if let Some(info) = eng.tabs.get(t) {
            let kept = !restricted || union_blank.get(t).copied().unwrap_or(false);
            blank_rows.insert(info.lower.clone(), stored && kept);
            if stored && !kept && union_reach.get(t).copied().unwrap_or(false) {
                hidden_blank.insert(info.lower.clone());
            }
        }
        if !restricted {
            continue;
        }
        let (Some(m), Some(info)) = (m, eng.tabs.get(t)) else {
            continue;
        };
        out.insert(info.lower.clone(), RowSet::of_mask(&m));
    }
    Ok((out, blank_rows, hidden_blank))
}

/// `masks[t]` narrowed to `m`.
fn and_into(masks: &mut [Option<Vec<bool>>], t: usize, m: Vec<bool>) {
    if let Some(slot) = masks.get_mut(t) {
        match slot {
            None => *slot = Some(m),
            Some(old) => {
                for (a, b) in old.iter_mut().zip(m) {
                    *a &= b;
                }
            }
        }
    }
}

/// Which rows of table `t` the filter `text` keeps (TRUE in each row's context), and whether it
/// keeps the table's virtual blank row (TRUE with every column blank: the engine evaluates the
/// filter on that row too, Desktop 2.160, so `[Region] <> "East"` keeps the facts whose region
/// matches no row and `[Region] = "East"` drops them). A filter that fails on the blank row
/// drops it.
fn row_filter(
    eng: &mut Engine<'_, '_>,
    t: usize,
    text: &str,
    found: Option<&Expr>,
    start: Instant,
) -> Result<(Vec<bool>, bool), String> {
    if let Some(expr) = found {
        let out = kept_rows(eng, t, expr, start)?;
        return Ok((out, blank_kept(eng, t, expr).unwrap_or(false)));
    }
    let (expr, diags) = bicraft_dax::parse_expression(text);
    if let Some(d) = diags.iter().find(|d| d.severity == bicraft_dax::Severity::Error) {
        return Err(format!("the filter does not parse: {}", d.message));
    }
    let expr = expr.ok_or("the filter does not parse")?;
    let out = kept_rows(eng, t, &expr, start)?;
    let blank = blank_kept(eng, t, &expr).unwrap_or(false);
    Ok((out, blank))
}

/// Whether the filter `expr` keeps the virtual blank row of table `t`; `None`: it fails on it.
fn blank_kept(eng: &mut Engine<'_, '_>, t: TabId, expr: &Expr) -> Option<bool> {
    if let Some(blank) = eng.blank_row_by_plan(t, expr) {
        return blank.and_then(|v| truth(&v)).ok();
    }
    let fc = FCtx::default();
    let env = Env::new();
    let cols: Vec<TCol> = eng.value_cols(t).into_iter().map(TCol::of).collect();
    let rc = [RowB::Tuple {
        vals: vec![V::Blank; cols.len()],
        cols: std::sync::Arc::new(cols),
    }];
    let scope = Scope {
        fc: &fc,
        rc: &rc,
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    eng.scalar(expr, &scope).ok().and_then(|v| truth(&v).ok())
}

/// Why a filter stopped, when it did for want of time or because its caller left.
fn stopped(eng: &Engine<'_, '_>, start: Instant) -> Result<(), String> {
    if start.elapsed() > MAX_TOTAL {
        return Err(format!(
            "the row filters take more than {} s",
            MAX_TOTAL.as_secs()
        ));
    }
    // its caller left: these rows are for nobody
    if eng.ctx.s.is_cancelled() {
        return Err(crate::CANCELLED.to_string());
    }
    Ok(())
}

/// The rows of table `t` the filter `expr` keeps, by the plan, where it reads the values of one column alone: judged in
/// the first row of each value, then given to the rows that have it. `None`: it reads more, or the plan is off.
fn kept_by_value(eng: &mut Engine<'_, '_>, t: TabId, expr: &Expr) -> Result<Option<Vec<bool>>, String> {
    if !super::batch::on() {
        return Ok(None);
    }
    let mut reads = Vec::new();
    if !row_reads(eng, t, expr, &mut reads, 0).map_err(fail_text)? {
        return Ok(None);
    }
    let [c] = reads.as_slice() else {
        return Ok(None);
    };
    let d = eng.col(*c).map_err(fail_text)?;
    if d.values.len() >= d.codes.len() {
        return Ok(None);
    }
    let Some(first) = d.rows_of_codes() else {
        return Ok(None);
    };
    let met = (0usize..)
        .zip(first.iter().copied())
        .filter(|(_, row)| *row != NONE);
    let (codes, rows): (Vec<usize>, Vec<u32>) = met.unzip();
    let Some(made) = eng.rows_by_plan(t, expr, Some(&rows)) else {
        return Ok(None);
    };
    let made = made.map_err(fail_text)?;
    let mut allowed = vec![false; d.values.len()];
    // (the error told is that of the first row that fails, as when each is judged)
    let mut failing: Option<(u32, Fail)> = None;
    for ((code, row), v) in codes.into_iter().zip(rows).zip(made.iter()) {
        match v.map_err(|e| Fail::clone(&e)).and_then(|v| truth(&v)) {
            Ok(holds) => {
                if let Some(a) = allowed.get_mut(code) {
                    *a = holds;
                }
            }
            Err(f) if failing.as_ref().is_none_or(|(at, _)| row < *at) => failing = Some((row, f)),
            Err(_) => {}
        }
    }
    match failing {
        Some((row, f)) => Err(format!("row {}: {}", row.saturating_add(1), fail_text(f))),
        None => Ok(Some(rows_of_codes(&d, &allowed))),
    }
}

/// The rows of table `t` the filter `expr` keeps: those every condition `&&` joins in it keeps,
/// the first first, each evaluated for the rows the ones before it keep.
fn kept_rows(eng: &mut Engine<'_, '_>, t: TabId, expr: &Expr, start: Instant) -> Result<Vec<bool>, String> {
    #[cfg(test)]
    if tests::row_by_row() {
        return tests::kept_rows(eng, t, expr);
    }
    let n = eng.rows(t).map_err(fail_text)?;
    if let Some(kept) = kept_by_value(eng, t, expr)? {
        stopped(eng, start)?;
        return Ok(kept);
    }
    if let Some(made) = eng.rows_by_plan(t, expr, None) {
        stopped(eng, start)?;
        let truths = made.map_err(fail_text)?.each(truth);
        return truths.map_err(|(row, f)| format!("row {}: {}", row.saturating_add(1), fail_text(f)));
    }
    let mut kept = vec![true; n];
    let mut conds = Vec::new();
    conjuncts(expr, &mut conds);
    for cond in conds.into_iter().rev() {
        // (it may fail for a row this filter never reaches: the general path tells)
        let done = condition(eng, t, cond, &kept).unwrap_or_default();
        stopped(eng, start)?;
        match done {
            Some(m) => {
                for (k, m) in kept.iter_mut().zip(m) {
                    *k &= m;
                }
            }
            None => row_by_row(eng, t, cond, &mut kept, start)?,
        }
    }
    Ok(kept)
}

/// The rows of table `t` for which `cond` holds, evaluated once per combination of the values it
/// reads, by blocks of rows, or as a filter over a fact table (`kept`: the rows wanted); `None`: only the general path can.
fn condition(
    eng: &mut Engine<'_, '_>,
    t: TabId,
    cond: &Expr,
    kept: &[bool],
) -> Result<Option<Vec<bool>>, Fail> {
    let (fc, env) = (FCtx::default(), Env::new());
    let s = Scope {
        fc: &fc,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    let mut reads = Vec::new();
    let by_value = row_reads(eng, t, cond, &mut reads, 0)?;
    let datas = reads.iter().map(|c| eng.col(*c)).collect::<Result<Vec<_>, _>>()?;
    let combos = datas.iter().fold(1usize, |n, d| n.saturating_mul(d.values.len()));
    if by_value && combos <= FEW_VALUES {
        return of_values(eng, t, cond, &s, &datas, kept.len());
    }
    if let Some(p) = eng.block_program(cond, t, &s)?
        && let Some(m) = eng.rows_by_blocks(t, &p, Some(kept))?
    {
        return Ok(Some(m));
    }
    if by_value && (datas.len() < 2 || combos <= MAX_COMBOS) {
        return of_values(eng, t, cond, &s, &datas, kept.len());
    }
    // (the last is the blank row's)
    let rows = eng.fact_rows_where(t, cond, &s)?;
    Ok(rows.map(|m| m.split_last().map_or_else(Vec::new, |(_, own)| own.to_vec())))
}

/// The rows, of the `n` of table `t`, whose values in the columns `datas` make `cond` hold: it is
/// evaluated in a row of each combination of them.
fn of_values(
    eng: &mut Engine<'_, '_>,
    t: TabId,
    cond: &Expr,
    s: &Scope<'_>,
    datas: &[Arc<ColData>],
    n: usize,
) -> Result<Option<Vec<bool>>, Fail> {
    if n == 0 {
        return Ok(Some(Vec::new()));
    }
    // the rows of `rows` it holds for
    let mut holds = |rows: Vec<u32>| match eng.filter_tab(&Tab::rows_of(t, rows), cond, s) {
        Ok(Tab::Rows { rows, .. }) => Ok(Some(rows)),
        Ok(Tab::Tuples { .. }) => Ok(None),
        Err(e) => Err(e),
    };
    match datas {
        [] => Ok(holds(vec![0])?.map(|k| vec![!k.is_empty(); n])),
        [d] => {
            let Some(first) = d.rows_of_codes() else {
                return Ok(None);
            };
            let Some(rows) = holds(first.iter().copied().filter(|r| *r != NONE).collect())? else {
                return Ok(None);
            };
            let mut allowed = vec![false; d.values.len()];
            for r in rows.iter() {
                if let Some(a) = d.codes.get(*r as usize).and_then(|c| allowed.get_mut(c as usize)) {
                    *a = true;
                }
            }
            Ok(Some(rows_of_codes(d, &allowed)))
        }
        _ => {
            let Some(combos) = first_rows_of_combos(n, datas) else {
                return Ok(None);
            };
            let Some(rows) = holds(combos.iter().map(|(r, _)| *r).collect())? else {
                return Ok(None);
            };
            let rows: HashSet<u32> = rows.iter().copied().collect();
            let combos: Vec<Vec<u32>> = combos
                .into_iter()
                .filter(|(r, _)| rows.contains(r))
                .map(|(_, codes)| codes)
                .collect();
            Ok(rows_of_combos(n, datas, &combos).map(|mut m| {
                // (one more slot, the blank row's)
                m.truncate(n);
                m
            }))
        }
    }
}

/// The rows whose code in `d` is `allowed`, by one parallel scan.
fn rows_of_codes(d: &ColData, allowed: &[bool]) -> Vec<bool> {
    let rows = d.codes.len();
    let sel = scan::Selection {
        rows,
        preds: vec![scan::Pred {
            codes: d.codes.col(),
            allowed,
        }],
        masks: Vec::new(),
        none: !allowed.contains(&true),
        ..scan::Selection::default()
    };
    scan::mask(&sel, scan::threads_for(rows, 0))
}

/// The codes of `d` held by a row of `kept` (`None`: by any row).
fn codes_held(d: &ColData, kept: Option<&[bool]>) -> Result<Vec<bool>, String> {
    let (rows, card) = (d.codes.len(), d.values.len().max(1));
    let sel = scan::Selection {
        rows,
        preds: Vec::new(),
        masks: kept.into_iter().collect(),
        none: false,
        ..scan::Selection::default()
    };
    let part = scan::KeyPart {
        codes: d.codes.col(),
        lut: None,
        card,
    };
    let counts = scan::Key::new(vec![part]).and_then(|key| {
        let threads = scan::threads_for(rows, card.saturating_mul(8));
        scan::scan(&sel, &key, None, threads, || scan::Counts::new(card))
    });
    let counts = counts.ok_or("a scan of the row filters failed")?;
    Ok(counts.0.into_iter().map(|n| n > 0).collect())
}

/// Whether `e`, in a row of table `t`, depends on that row by the values of some of its columns only,
/// then added to `out` (more than it reads, never fewer): it reads no measure, moves no row into the
/// filter context and draws no random number.
fn row_reads(
    eng: &mut Engine<'_, '_>,
    t: TabId,
    e: &Expr,
    out: &mut Vec<ColId>,
    depth: usize,
) -> Result<bool, Fail> {
    if depth > 64 {
        return Ok(false);
    }
    let d = depth.saturating_add(1);
    let mut parts: Vec<&Expr> = Vec::new();
    match e {
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. } => {}
        Expr::Column {
            table,
            name,
            variation: None,
            ..
        } => {
            if eng.measure_def(table.as_deref(), name).is_some() {
                return Ok(false);
            }
            let own = eng.tabs.get(t).map_or("", |i| i.name.as_str()).to_string();
            // (a name alone may also be a column of a table the filter makes)
            if let Some(c) = eng.col_id(table.as_deref().unwrap_or(&own), name)
                && eng.col_table(c)? == t
                && !out.contains(&c)
            {
                out.push(c);
            }
        }
        Expr::Column { .. } => return Ok(false),
        Expr::Unary { operand, .. } => parts.push(operand),
        Expr::Binary { lhs, rhs, .. } => parts.extend([&**lhs, &**rhs]),
        Expr::Chain { operands, .. } => parts.extend(operands),
        Expr::Var { bindings, body, .. } => {
            parts.extend(bindings.iter().map(|b| &b.value));
            parts.push(body);
        }
        Expr::TableCtor { rows, .. } => parts.extend(rows),
        Expr::Tuple { items, .. } => parts.extend(items),
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            if up == "RELATED" {
                let fc = FCtx::default();
                if eng.row_deps(&fc, e, t, &Env::new(), out, d)? {
                    return Ok(true);
                }
                // a row of another table's: this one's does not reach the column
                let Some(Some(Expr::Column {
                    table: Some(table), ..
                })) = args.first()
                else {
                    return Ok(false);
                };
                let to = eng.table_id(table);
                return Ok(!eng.expanded_in(&fc, t).iter().any(|(x, _)| Some(*x) == to));
            }
            if !pure_function(&up, args.len()) && !READS_BY_VALUE.contains(&up.as_str()) {
                return Ok(false);
            }
            parts.extend(args.iter().flatten());
        }
    }
    for p in parts {
        if !row_reads(eng, t, p, out, d)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Besides the pure functions, those whose value depends on the row they are evaluated in by the
/// columns their arguments name only: none turns it into filters.
const READS_BY_VALUE: [&str; 32] = [
    "ALL",
    "AVERAGE",
    "CONTAINS",
    "CONTAINSROW",
    "COUNT",
    "COUNTA",
    "COUNTROWS",
    "COUNTX",
    "CUSTOMDATA",
    "DISTINCT",
    "DISTINCTCOUNT",
    "EARLIER",
    "EXCEPT",
    "FILTER",
    "HASONEVALUE",
    "INTERSECT",
    "ISEMPTY",
    "LOOKUPVALUE",
    "MAX",
    "MAXX",
    "MIN",
    "MINX",
    "NOW",
    "SELECTCOLUMNS",
    "SELECTEDVALUE",
    "SUM",
    "SUMX",
    "TODAY",
    "UNION",
    "USERNAME",
    "USERPRINCIPALNAME",
    "VALUES",
];

/// `kept` narrowed to the rows for which `cond` holds, by the general evaluator, some rows at a
/// time.
fn row_by_row(
    eng: &mut Engine<'_, '_>,
    t: TabId,
    cond: &Expr,
    kept: &mut [bool],
    start: Instant,
) -> Result<(), String> {
    let (fc, env) = (FCtx::default(), Env::new());
    for (k, part) in kept.chunks_mut(ROWS_AT_ONCE).enumerate() {
        stopped(eng, start)?;
        let first = k.saturating_mul(ROWS_AT_ONCE);
        let rows = |part: &[bool]| -> Result<Vec<u32>, String> {
            part.iter()
                .enumerate()
                .filter(|(_, k)| **k)
                .map(|(i, _)| u32::try_from(first.saturating_add(i)).map_err(|_| "too many rows".to_string()))
                .collect()
        };
        let asked = rows(part)?;
        if asked.is_empty() {
            continue;
        }
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let held = match eng.filter_tab(&Tab::rows_of(t, asked), cond, &s) {
            Ok(Tab::Rows { rows, .. }) => rows,
            other => {
                stopped(eng, start)?;
                // one row after the other: which one fails
                for (i, k) in part.iter_mut().enumerate().filter(|(_, k)| **k) {
                    if i % 1024 == 0 {
                        stopped(eng, start)?;
                    }
                    let row = first.saturating_add(i);
                    let rc = [RowB::Row {
                        table: t,
                        row: u32::try_from(row).map_err(|_| "too many rows".to_string())?,
                    }];
                    *k = eng
                        .scalar(cond, &Scope { rc: &rc, ..s })
                        .and_then(|v| truth(&v))
                        .map_err(|f| format!("row {}: {}", row.saturating_add(1), fail_text(f)))?;
                }
                drop(other);
                continue;
            }
        };
        part.fill(false);
        for r in held.iter() {
            if let Some(k) = (*r as usize).checked_sub(first).and_then(|i| part.get_mut(i)) {
                *k = true;
            }
        }
    }
    Ok(())
}

/// Per table, whether a role keeps its virtual blank row: `shown` (listed by `VALUES`, `ALL`, the
/// table) and `reach` (the rows of other tables whose key matches none of its rows go with it).
/// They differ only with several roles (`by_value`), where a blank row filtered from the many
/// side is shown only for a kept row whose key is blank, and reached by any unmatched key
/// (Desktop 2.160).
struct Blanks {
    shown: Vec<bool>,
    reach: Vec<bool>,
    by_value: bool,
}

impl Blanks {
    fn new(tables: usize, by_value: bool) -> Self {
        Blanks {
            shown: vec![true; tables],
            reach: vec![true; tables],
            by_value,
        }
    }

    fn shown(&self, t: usize) -> bool {
        self.shown.get(t).copied().unwrap_or(true)
    }

    fn reach(&self, t: usize) -> bool {
        self.reach.get(t).copied().unwrap_or(true)
    }

    /// Narrowed to `shown` and `reach`; whether it changed.
    fn narrow(&mut self, t: usize, shown: bool, reach: bool) -> bool {
        narrow_blank(&mut self.shown, t, shown) | narrow_blank(&mut self.reach, t, reach)
    }
}

/// The rows kept filter the tables the relationships reach, until nothing narrows.
fn propagate(
    eng: &mut Engine<'_, '_>,
    rels: &[SecRel],
    masks: &mut [Option<Vec<bool>>],
    blanks: &mut Blanks,
    origin: usize,
    start: Instant,
    ends: &[Option<usize>],
) -> Result<(), String> {
    // per table, how often what it keeps changed; per relationship and way, that of the table it
    // was last crossed from (crossed again from the same rows it narrows nothing), what it changed there itself left out:
    // a filter does not go back the way it came. Back across a one-to-one relationship it would take away the rows without a
    // partner that it has just kept, for the partner's blank row went with those it has not (Desktop 2.161.851.0).
    let mut versions = vec![1usize; masks.len()];
    let mut crossed = vec![(0usize, 0usize); rels.len()];
    let mut caused = vec![(0usize, 0usize); rels.len()];
    for _ in 0..MAX_ROUNDS {
        stopped(eng, start)?;
        let mut changed = false;
        let restricted = |masks: &[Option<Vec<bool>>], blanks: &Blanks, t: usize| {
            masks.get(t).is_some_and(Option::is_some) || !blanks.shown(t) || !blanks.reach(t)
        };
        for ((r, last), caused) in rels.iter().zip(&mut crossed).zip(&mut caused) {
            // the one side filters the many side, then back
            for down in [true, false] {
                if !(down || r.both || r.one_to_one) {
                    continue;
                }
                let (src, dst) = if down {
                    (r.to_t, r.from_t)
                } else {
                    (r.from_t, r.to_t)
                };
                // (what the relationship changed in the table it is crossed from, and in the other)
                let (own, other) = if down {
                    (&caused.1, &mut caused.0)
                } else {
                    (&caused.0, &mut caused.1)
                };
                let now = versions.get(src).copied().unwrap_or(0).saturating_sub(*own);
                let last = if down { &mut last.0 } else { &mut last.1 };
                // (nothing but itself has narrowed it: its version is the first)
                let back = *own > 0 && now <= 1 && src != origin;
                if dst == origin || back || *last == now || !restricted(masks, blanks, src) {
                    continue;
                }
                *last = now;
                let (mut m, shown, reach) = cross(eng, masks, blanks, r, down)?;
                own_rows(&mut m, ends.get(dst).copied().flatten());
                if narrow(masks, dst, m) | blanks.narrow(dst, shown, reach) {
                    changed = true;
                    *other = other.saturating_add(1);
                    if let Some(v) = versions.get_mut(dst) {
                        *v = v.saturating_add(1);
                    }
                }
            }
        }
        if !changed {
            return Ok(());
        }
    }
    Err("the row filters do not settle through the relationships".into())
}

/// `blanks[t]` narrowed to `b`; whether it changed.
fn narrow_blank(blanks: &mut [bool], t: usize, b: bool) -> bool {
    match blanks.get_mut(t) {
        Some(x) if *x && !b => {
            *x = false;
            true
        }
        _ => false,
    }
}

/// `masks[t]` narrowed to `m`; whether it changed.
fn narrow(masks: &mut [Option<Vec<bool>>], t: usize, m: Vec<bool>) -> bool {
    let Some(slot) = masks.get_mut(t) else {
        return false;
    };
    match slot {
        None => {
            *slot = Some(m);
            true
        }
        Some(old) => {
            let mut changed = false;
            for (a, b) in old.iter_mut().zip(m) {
                if *a && !b {
                    *a = false;
                    changed = true;
                }
            }
            changed
        }
    }
}

/// The rows of one end of `r` related to the kept rows of the other, and whether its blank row
/// stays (shown, reached; [`Blanks`]): of the from table when `down` (from the to side), else of
/// the to table. A many-side row whose key matches no row of the other side goes with that
/// side's reached blank row, and so does the blank row of the many side, of a table between two others. The to side's blank row, filtered from the many side, is reached
/// when a kept row matches nothing and shown when such a row's key is blank (with one role: when
/// reached). Across a one-to-one relationship each blank row follows the other's, and a row
/// without a partner goes with the other's shown blank row (Desktop 2.160).
fn cross(
    eng: &mut Engine<'_, '_>,
    masks: &[Option<Vec<bool>>],
    blanks: &Blanks,
    r: &SecRel,
    down: bool,
) -> Result<(Vec<bool>, bool, bool), String> {
    #[cfg(test)]
    if tests::row_by_row() {
        return tests::cross(eng, masks, blanks, r, down);
    }
    let from = eng.col(r.from).map_err(fail_text)?;
    let to = eng.col(r.to).map_err(fail_text)?;
    // from code → to code
    let map = eng.rel_map_of(&from, &to).map_err(fail_text)?.map;
    let partner = |code: usize| map.get(code).copied().filter(|t| *t != NONE);
    let kept = |t: usize| masks.get(t).and_then(Option::as_deref);
    if down {
        let (shown, reach) = (blanks.shown(r.to_t), blanks.reach(r.to_t));
        let blank = if r.one_to_one { shown } else { reach && r.to_one };
        let ok = codes_held(&to, kept(r.to_t))?;
        let allowed: Vec<bool> = (0..from.values.len())
            .map(|c| match partner(c) {
                Some(t) => ok.get(t as usize).copied().unwrap_or(false),
                None => blank,
            })
            .collect();
        let m = rows_of_codes(&from, &allowed);
        // a one-to-one's blank row follows the other side's; so does that of a many side (a snowflake: the facts without a product
        // are without a range too), whose key is blank
        if r.one_to_one {
            Ok((m, shown, reach))
        } else {
            Ok((m, blank, blank))
        }
    } else {
        // the to codes a from code of `held` goes with
        let reached = |held: &[bool]| {
            let mut out = vec![false; to.values.len()];
            for (c, _) in held.iter().enumerate().filter(|(_, h)| **h) {
                if let Some(slot) = partner(c).and_then(|t| out.get_mut(t as usize)) {
                    *slot = true;
                }
            }
            out
        };
        let held = codes_held(&from, kept(r.from_t))?;
        let ok = reached(&held);
        if r.one_to_one {
            // the to rows without a partner go with the from side's blank row
            let (blank, reach) = (blanks.shown(r.from_t), blanks.reach(r.from_t));
            let matched = reached(&codes_held(&from, None)?);
            let allowed: Vec<bool> = ok
                .iter()
                .zip(&matched)
                .map(|(ok, matched)| if *matched { *ok } else { blank })
                .collect();
            Ok((rows_of_codes(&to, &allowed), blank, reach))
        } else {
            let mut lone = held.iter().enumerate().filter(|(_, h)| **h).map(|(c, _)| c);
            let unmatched = lone.clone().any(|c| partner(c).is_none());
            let blank_key = lone.next() == Some(0) && partner(0).is_none();
            let shown = if blanks.by_value { blank_key } else { unmatched };
            Ok((rows_of_codes(&to, &ok), shown, unmatched))
        }
    }
}

#[cfg(test)]
#[path = "preview_eval_rls_tests.rs"]
mod tests;
