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
//!   table, and the spreads intersect;
//! - a one-to-one relationship carries the filter both ways whatever its
//!   `securityFilteringBehavior`; a row without a partner goes with the other side's blank row;
//! - a table no role restricts keeps its blank row as stored; a restricted one when some role
//!   keeps it;
//! - several roles: a table narrowed from the many side of a relationship keeps its blank row in
//!   the union only when a kept row's key is blank (an unmatched key that is not blank is not
//!   enough), and the one-to-one partners' rows without a partner follow that; the facts whose
//!   key matches nothing still group under blank (a hidden blank row, [`Secured`]); a `none` role
//!   chosen with others reads like a role with its filters.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use bicraft_model::Role;

use super::super::store::Miss;
use super::super::{Ctx, Fail};
use super::{Engine, Env, FCtx, NONE, RowB, Scope, TCol, V, truth};

/// Longest time spent on the row filters of one View as.
pub(in crate::preview) const MAX_TOTAL: Duration = Duration::from_secs(120);
/// Rounds of propagation through relationships before giving up (each round narrows a table).
const MAX_ROUNDS: usize = 256;

fn fail_text(f: Fail) -> String {
    match f {
        Fail::Unsupported(r) => format!("not supported by bicraft's DAX evaluator: {r}"),
        Fail::Miss(Miss::Unavailable(r) | Miss::Error(r)) => r,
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
}

/// What the selected roles keep: lower-cased table name → rows kept, for every table some
/// selected role restricts; lower-cased table name → whether the table shows its virtual blank
/// row, for every table; and the lower-cased tables whose blank row is hidden yet still takes
/// the kept rows of other tables whose key matches none of its rows (several roles, Desktop
/// 2.160: such rows group under blank in `SUMMARIZECOLUMNS` with a measure and in `CALCULATE`
/// filters, while `VALUES`, `ALL` and the table list no blank row).
pub(in crate::preview) type Secured = (HashMap<String, Vec<u32>>, HashMap<String, bool>, HashSet<String>);

/// The rows the roles keep and the blank rows the tables show ([`Secured`]). A table no role
/// restricts shows its blank row as the stored data has it (keys of hidden rows count, Desktop
/// 2.160: a role on the facts leaves a dimension's blank row); a restricted one when some role
/// keeps it and the stored data has it.
pub(in crate::preview) fn secured_rows(ctx: &mut Ctx<'_>, roles: &[&Role]) -> Result<Secured, String> {
    let model = ctx.model;
    let mut eng = Engine::new(ctx);
    let start = Instant::now();
    let tables = eng.tabs.len();
    let mut rels = Vec::new();
    for r in model.relationships.iter().filter(|r| r.is_active) {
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
            rels.push(SecRel {
                from_t,
                to_t,
                from,
                to,
                both: behavior.eq_ignore_ascii_case("bothDirections"),
                one_to_one: r
                    .from_cardinality
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("one"))
                    && one(r.to_cardinality.as_deref()),
            });
        }
    }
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
    for role in roles {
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
                let (m, blank) = row_filter(&mut eng, t, text, start)
                    .map_err(|e| format!("role `{}`, table `{}`: {e}", role.name, tp.table))?;
                // each table's filter spreads through the relationships on its own, never back
                // into its table (Desktop 2.160: a one-to-one partner that keeps no row does not
                // take the filtered table's unmatched rows away); the spreads intersect
                let mut own: Vec<Option<Vec<bool>>> = vec![None; tables];
                let mut own_blanks = Blanks::new(tables, multi);
                if let Some(slot) = own.get_mut(t) {
                    *slot = Some(m);
                }
                own_blanks.narrow(t, blank, blank);
                propagate(&mut eng, &rels, &mut own, &mut own_blanks, t, start)?;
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
        let rows: Vec<u32> = m
            .iter()
            .enumerate()
            .filter(|(_, k)| **k)
            .filter_map(|(i, _)| u32::try_from(i).ok())
            .collect();
        out.insert(info.lower.clone(), rows);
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
    start: Instant,
) -> Result<(Vec<bool>, bool), String> {
    let (expr, diags) = bicraft_dax::parse_expression(text);
    if let Some(d) = diags.iter().find(|d| d.severity == bicraft_dax::Severity::Error) {
        return Err(format!("the filter does not parse: {}", d.message));
    }
    let expr = expr.ok_or("the filter does not parse")?;
    let n = eng.rows(t).map_err(fail_text)?;
    let fc = FCtx::default();
    let env = Env::new();
    let mut out = Vec::with_capacity(n);
    for row in 0..n {
        if start.elapsed() > MAX_TOTAL {
            return Err(format!(
                "the row filters take more than {} s",
                MAX_TOTAL.as_secs()
            ));
        }
        // the evaluator's per-expression budget applies to each row
        eng.work = 0;
        eng.start = Instant::now();
        let rc = [RowB::Row {
            table: t,
            row: u32::try_from(row).map_err(|_| "too many rows".to_string())?,
        }];
        let scope = Scope {
            fc: &fc,
            rc: &rc,
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let v = eng
            .scalar(&expr, &scope)
            .map_err(|f| format!("row {}: {}", row.saturating_add(1), fail_text(f)))?;
        out.push(truth(&v).map_err(|f| format!("row {}: {}", row.saturating_add(1), fail_text(f)))?);
    }
    eng.work = 0;
    eng.start = Instant::now();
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
    let blank = eng
        .scalar(&expr, &scope)
        .ok()
        .and_then(|v| truth(&v).ok())
        .unwrap_or(false);
    Ok((out, blank))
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
) -> Result<(), String> {
    for _ in 0..MAX_ROUNDS {
        if start.elapsed() > MAX_TOTAL {
            return Err(format!(
                "the row filters take more than {} s",
                MAX_TOTAL.as_secs()
            ));
        }
        let mut changed = false;
        let restricted = |masks: &[Option<Vec<bool>>], blanks: &Blanks, t: usize| {
            masks.get(t).is_some_and(Option::is_some) || !blanks.shown(t) || !blanks.reach(t)
        };
        for r in rels {
            // the one side filters the many side
            if restricted(masks, blanks, r.to_t) && r.from_t != origin {
                let (m, shown, reach) = cross(eng, masks, blanks, r, true)?;
                changed |= narrow(masks, r.from_t, m);
                changed |= blanks.narrow(r.from_t, shown, reach);
            }
            if (r.both || r.one_to_one) && restricted(masks, blanks, r.from_t) && r.to_t != origin {
                let (m, shown, reach) = cross(eng, masks, blanks, r, false)?;
                changed |= narrow(masks, r.to_t, m);
                changed |= blanks.narrow(r.to_t, shown, reach);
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
/// side's reached blank row. The to side's blank row, filtered from the many side, is reached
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
    let from = eng.col(r.from).map_err(fail_text)?;
    let to = eng.col(r.to).map_err(fail_text)?;
    // from code → to code
    let map = eng.rel_map_of(&from, &to).map;
    let code = |c: &super::super::store::ColData, i: usize| c.codes.get(i).unwrap_or(0) as usize;
    let partner = |i: usize| map.get(code(&from, i)).copied().filter(|t| *t != NONE);
    let rows = |t: usize, n: usize| -> Vec<bool> {
        match masks.get(t) {
            Some(Some(k)) => k.clone(),
            _ => vec![true; n],
        }
    };
    if down {
        let kept = rows(r.to_t, to.codes.len());
        let (shown, reach) = (blanks.shown(r.to_t), blanks.reach(r.to_t));
        let blank = if r.one_to_one { shown } else { reach };
        let mut ok = vec![false; to.values.len()];
        for (i, k) in kept.iter().enumerate() {
            if *k && let Some(slot) = ok.get_mut(code(&to, i)) {
                *slot = true;
            }
        }
        let m = (0..from.codes.len())
            .map(|i| match partner(i) {
                Some(t) => ok.get(t as usize).copied().unwrap_or(false),
                None => blank,
            })
            .collect();
        // a one-to-one's blank row follows the other side's; a many side has none
        if r.one_to_one {
            Ok((m, shown, reach))
        } else {
            Ok((m, true, true))
        }
    } else {
        let kept = rows(r.from_t, from.codes.len());
        let mut ok = vec![false; to.values.len()];
        let mut matched = vec![false; to.values.len()];
        let (mut unmatched, mut blank_key) = (false, false);
        for (i, k) in kept.iter().enumerate() {
            match partner(i) {
                Some(t) => {
                    if let Some(slot) = matched.get_mut(t as usize) {
                        *slot = true;
                    }
                    if *k && let Some(slot) = ok.get_mut(t as usize) {
                        *slot = true;
                    }
                }
                None => {
                    unmatched |= *k;
                    blank_key |= *k && code(&from, i) == 0;
                }
            }
        }
        let n = to.codes.len();
        if r.one_to_one {
            // the to rows without a partner go with the from side's blank row
            let (blank, reach) = (blanks.shown(r.from_t), blanks.reach(r.from_t));
            let m = (0..n)
                .map(|i| {
                    let c = code(&to, i);
                    if matched.get(c).copied().unwrap_or(false) {
                        ok.get(c).copied().unwrap_or(false)
                    } else {
                        blank
                    }
                })
                .collect();
            Ok((m, blank, reach))
        } else {
            let m = (0..n)
                .map(|i| ok.get(code(&to, i)).copied().unwrap_or(false))
                .collect();
            let shown = if blanks.by_value { blank_key } else { unmatched };
            Ok((m, shown, unmatched))
        }
    }
}
