//! A visual asked under roles of a DirectQuery source as it is asked without them: for its groups, its different rows or
//! the rows its filters keep, over tables that hold the rows the roles keep and no other (`preview_dq.rs`).
//!
//! The rows a role keeps are otherwise places in rows read whole for it (`preview_rls.rs`), and a visual then needs each
//! of them here. Where the roles' filters can be written whole ([`exact`]), the model is copied with each table they
//! restrict asked for with its condition, and the visual evaluated over that copy, on a state of its own, with no role left
//! to apply: whatever the source is asked of such a table, its keys and its counts included, is asked of the rows kept.
//!
//! **What the copy does not say** is whether a table has a blank row for keys of rows that a role hides, as the data
//! stored has one (`general::rls`). A visual whose values are those of rows does not see it; another is evaluated here
//! only where the sources say that both have it or neither ([`fits`]).
//!
//! Anything else, a failing question among it, goes the way of `preview_rls.rs`.
//!
//! Role: filter query (direct-query)

use bicraft_model::NameCase;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::super::filters::{Applied, Item, Operand};
use super::super::general::rls::source::exact::{self, Exact};
use super::super::store::{ColData, model_table};
use super::super::{Ctx, PreviewLimits, State, dq};
use super::{
    DataKey, Ident, Security, Share, ViewAs, clock, no_access, object_security, refused_model, unlimited,
};
use crate::Session;

/// Most readers whose tables are kept.
const MAX_KEPT: usize = 32;

/// The model as the roles of one reader leave it.
struct Seen {
    model: Arc<SemanticModel>,
    exact: Exact,
    /// The rows kept of the tables stored here, when the roles restrict some.
    here: Option<Arc<Security>>,
}

impl Seen {
    /// `st` evaluates over what the roles leave.
    fn lend(&self, st: &mut State) {
        st.dq_model = Some(Arc::clone(&self.model));
        st.dq_seen = Some(Arc::clone(&self.model));
        st.security.clone_from(&self.here);
    }
}

type Entry = (DataKey, u64, Ident, Told);

/// The model, or why there is none.
type Told = Result<Arc<Seen>, &'static str>;

/// Why the rows are read: a role that also hides objects.
const OBJECTS: &str = "the roles hide columns or tables";
/// Why: what the rows kept do not say.
const BLANKS: &str = "the visual may show the blank row that keys of other rows give a table, or a measure activates a \
                      relationship to a table the roles restrict, or the question over the rows kept failed";

/// The models of the last readers, `Err` where their roles' filters cannot be written whole.
#[derive(Default)]
pub(super) struct SeenModels(Mutex<VecDeque<Entry>>);

/// Whether a visual of the current caller may be asked under its roles by [`answer`].
pub(in crate::preview) fn may(s: &Session) -> bool {
    let Some(model) = s.model.as_ref() else {
        return false;
    };
    !s.direct_query.allow.is_empty()
        && !s.direct_query.rows_only
        && matches!(s.security_now(), Some(Ok(_)))
        && model
            .tables
            .iter()
            .any(|t| crate::storage_mode::is_direct_query(model, t))
}

/// What `run` gives of visual `v` under `applied` on a state that holds only what the roles of the current caller keep;
/// `None`: it is to be evaluated over the rows they keep, as `PreviewCache::acquire` gives them.
pub(in crate::preview) fn answer(
    s: &Session,
    v: &Visual,
    applied: &Applied,
    run: &mut dyn FnMut(&mut State) -> Value,
) -> Option<Value> {
    if !may(s) {
        return None;
    }
    let who = s.security_now()?;
    let served = crate::call_scope::served_now().is_some();
    let ident = s.preview.secured.ident(s, &who, served);
    let who = who.ok()?;
    let seen = seen(s, &who, &ident).ok()?;
    if !fits(s, &seen, v, applied) {
        return None;
    }
    let mut st = state(s, &who);
    seen.lend(&mut st);
    let mut d = run(&mut st);
    if s.is_cancelled() {
        return Some(d);
    }
    // (an answer that read who the caller is would be given to whoever holds the same roles)
    let shared = ident.share != Share::Own && st.asked_who.load(Ordering::Relaxed);
    if shared || d.get("status").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    tell(&mut d, &seen, served);
    Some(d)
}

/// Evaluates a question on a state and over a model, with what the caller wants beside its answer.
type Run<'a, T> = &'a mut dyn FnMut(&mut State, &SemanticModel) -> Option<(Value, T)>;

/// What `run` gives of the query `text` on a state that holds only what the roles of the current caller keep, with the model as
/// they leave it; `None`: as for a visual ([`answer`]).
///
/// A query may ask of the model what it is made of (`INFO.TABLES()`), and would read the roles' conditions in it: such a one is not
/// asked so.
pub(in crate::preview) fn answer_query<T>(s: &Session, text: &str, run: Run<'_, T>) -> Option<(Value, T)> {
    if !may(s) {
        return None;
    }
    let who = s.security_now()?;
    let served = crate::call_scope::served_now().is_some();
    let ident = s.preview.secured.ident(s, &who, served);
    let who = who.ok()?;
    let seen = seen(s, &who, &ident).ok()?;
    let lower = text.to_lowercase();
    if lower.contains("info.") || !fits_named(s, &seen, &lower, std::slice::from_ref(&lower), &[], false) {
        return None;
    }
    let mut st = state(s, &who);
    seen.lend(&mut st);
    let (mut d, more) = run(&mut st, &seen.model)?;
    let shared = ident.share != Share::Own && st.asked_who.load(Ordering::Relaxed);
    if shared || s.is_cancelled() {
        return None;
    }
    tell(&mut d, &seen, served);
    Some((d, more))
}

/// Tells in the note of the answer `d` the conditions of the roles that were sent, to who may read them.
fn tell(d: &mut Value, seen: &Seen, served: bool) {
    if let Some(o) = d.get_mut("direct_query").and_then(Value::as_object_mut) {
        if served {
            // (the statements name what the roles hide, and so may the reason: their author reads them with View as)
            o.remove("top_n");
            o.remove("rows_because");
        }
        for t in o
            .get_mut("tables")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let name = t
                .get("table")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase();
            if let Some(Some(cond)) = seen.exact.conds.get(&name)
                && let Some(sent) = t.get_mut("filters_sent").and_then(Value::as_array_mut)
                // (formats are added to an answer already told)
                && !sent.contains(&json!(cond))
            {
                sent.insert(0, json!(cond));
            }
        }
    }
}

/// The conditions the tables the roles of the current caller restrict are asked for with, when they are written whole.
#[cfg(test)]
pub(crate) fn conditions(s: &Session) -> Option<std::collections::HashMap<String, Option<String>>> {
    seen_now(s).map(|x| x.exact.conds.clone())
}

/// Whether the filters of the current caller's roles are known and written whole, so that nothing of them can fail.
pub(super) fn known(s: &Session) -> bool {
    seen_now(s).is_some()
}

fn seen_now(s: &Session) -> Option<Arc<Seen>> {
    if !may(s) {
        return None;
    }
    let who = s.security_now()?;
    let ident = s
        .preview
        .secured
        .ident(s, &who, crate::call_scope::served_now().is_some());
    seen(s, &who.ok()?, &ident).ok()
}

/// Why a visual of the current caller was evaluated over the rows their roles keep.
pub(in crate::preview) fn why_rows(s: &Session) -> Option<&'static str> {
    if !may(s) {
        return None;
    }
    let who = s.security_now()?;
    let ident = s
        .preview
        .secured
        .ident(s, &who, crate::call_scope::served_now().is_some());
    seen(s, &who.ok()?, &ident).err().or(Some(BLANKS))
}

/// The column `column` of `table` in the rows the roles of the current caller keep, and whether they restrict its table;
/// `None`: it is to be read as `PreviewCache::acquire` gives it.
pub(in crate::preview) fn column(
    s: &Session,
    table: &str,
    column: &str,
    limits: &PreviewLimits,
) -> Option<(Arc<ColData>, bool)> {
    let seen = seen_now(s)?;
    let lower = table.to_lowercase();
    let mut st = state(s, &s.security_now()?.ok()?);
    seen.lend(&mut st);
    st.dq_columns.insert(lower.clone(), vec![column.to_string()]);
    let mut ctx = Ctx {
        s,
        st: &mut st,
        model: &seen.model,
        limits,
    };
    let data = ctx.column(table, column).ok()?;
    let restricted = seen.exact.conds.contains_key(&lower) || seen.exact.here.contains_key(&lower);
    (!st.dq_short).then_some((data, restricted))
}

/// A state of the session's data for the caller `who`, without their roles.
fn state(s: &Session, who: &ViewAs) -> State {
    let mut main = s.preview.acquire_raw(s);
    if let Some(model) = s.model.as_ref() {
        // (the stored data opened there, for every state to share)
        let limits = unlimited(s);
        let mut ctx = Ctx {
            s,
            st: &mut main,
            model,
            limits: &limits,
        };
        let _ = ctx.store();
        let _ = ctx.own();
    }
    let mut st = dq::isolated(&main);
    drop(main);
    st.asked_who = Arc::new(AtomicBool::new(false));
    st.user = Some(who.user.clone().unwrap_or_default());
    st.custom_data.clone_from(&who.custom_data);
    st
}

/// The model as the roles of `who` leave it: kept, or worked out.
fn seen(s: &Session, who: &ViewAs, ident: &Ident) -> Told {
    let kept = |g: &VecDeque<Entry>, key: &DataKey| {
        g.iter()
            .find(|(k, asked, i, _)| k == key && *asked == s.direct_query.retries && i == ident)
            .map(|(.., seen)| seen.clone())
    };
    let mut st = state(s, who);
    let key = (s.revision, st.source_fp.unwrap_or(0), st.generation, clock(s));
    let lock = || {
        s.preview
            .secured
            .seen
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    if let Some(seen) = kept(&lock(), &key) {
        return seen;
    }
    st.row_filters = true;
    let made = made(s, &mut st, who);
    // (a filter that read who the caller is holds for no other)
    let made = match ident.share == Share::Roles && st.asked_who.load(Ordering::Relaxed) {
        true => Err(OBJECTS),
        false => made,
    };
    let made = made.map(Arc::new);
    // (stopped, or a source that did not answer, says nothing of the roles)
    if !s.is_cancelled() && (made.is_ok() || !dq::failed(s)) {
        let mut g = lock();
        // (of another clock only: whoever sets one takes no other's)
        g.retain(|(k, _, i, _)| (k.0, k.1, k.2) == (key.0, key.1, key.2) && i != ident);
        while g.len() >= MAX_KEPT {
            g.pop_front();
        }
        g.push_back((key, s.direct_query.retries, ident.clone(), made.clone()));
    }
    made
}

fn made(s: &Session, st: &mut State, who: &ViewAs) -> Result<Seen, &'static str> {
    let own = crate::report_measures::beside(s);
    let model = own.as_ref().or(s.model.as_ref()).ok_or(OBJECTS)?;
    let roles: Vec<&bicraft_model::Role> = who
        .roles
        .iter()
        .map(|n| model.roles.iter().find(|r| r.name.same_name(n)))
        .collect::<Option<_>>()
        .ok_or(OBJECTS)?;
    // (hidden objects keep their way)
    let (tables, columns) = object_security(&roles).map_err(|_| OBJECTS)?;
    if refused_model(model).is_some()
        || no_access(&roles).is_some()
        || !tables.is_empty()
        || !columns.is_empty()
    {
        return Err(OBJECTS);
    }
    let limits = unlimited(s);
    let exact = exact::of(
        &mut Ctx {
            s,
            st,
            model,
            limits: &limits,
        },
        &roles,
    )?;
    let mut copy = model.clone();
    crate::storage_mode::settle(&mut copy);
    for t in &mut copy.tables {
        if let Some(Some(cond)) = exact.conds.get(&t.name.to_lowercase()) {
            *t = dq::only(t, cond).ok_or(OBJECTS)?;
        }
    }
    // an inactive relationship to a table the roles restrict leads to rows they hide, whose keys would then have no row:
    // no measure may use it (`preview_eval.rs`, `check_rel_args`)
    let restricted = |t: &str| exact.conds.contains_key(t) || exact.here.contains_key(t);
    let kept = |t: &str| !restricted(&t.to_lowercase());
    copy.relationships.retain(|r| r.is_active || kept(&r.to_table));
    // an aggregation table of other rows than those kept of the table it summarizes answers for it no more, nor does any for a
    // server's readers, whom they are closed to (docs/dev/auth.md, "How roles reach the engine")
    let served = crate::call_scope::served_now().is_some();
    for t in &mut copy.tables {
        if served || !exact.alike.contains(&t.name.to_lowercase()) {
            for c in &mut t.columns {
                c.extra.remove("alternateOf");
            }
        }
    }
    let here = (!exact.here.is_empty()).then(|| Arc::new(Security::beside(&exact.here, served)));
    Ok(Seen {
        model: Arc::new(copy),
        exact,
        here,
    })
}

/// The tables a filter on the table `t` reaches by the active relationships, from their one side, all in lower case.
fn filtered_by(model: &SemanticModel, t: &str) -> Vec<String> {
    let mut out = vec![t.to_string()];
    let mut at = 0usize;
    while let Some(of) = out.get(at).cloned() {
        at = at.saturating_add(1);
        for r in model.relationships.iter().filter(|r| r.is_active) {
            let from = r.from_table.to_lowercase();
            if r.to_table.to_lowercase() == of && !out.contains(&from) {
                out.push(from);
            }
        }
    }
    out
}

/// Whether visual `v` under `applied` has over the rows kept the answer it has under the roles.
fn fits(s: &Session, seen: &Seen, v: &Visual, applied: &Applied) -> bool {
    let named = format!("{} {applied:?}", serde_json::to_string(v).unwrap_or_default()).to_lowercase();
    let aggregated: Vec<String> = (v.fields.iter())
        .filter_map(|b| match &b.field {
            FieldRef::Aggregation { table, .. } => Some(table.to_lowercase()),
            _ => None,
        })
        .collect();
    let by_aggregate = |it: &Item| match it {
        Item::Cond(c) => c.operands().iter().any(|o| matches!(o, Operand::Agg { .. })),
        Item::TopN(t) => matches!(t.by, Operand::Agg { .. }),
    };
    let strict = !applied.items.iter().any(by_aggregate) && dq::valued_by_rows(&seen.model, v, applied);
    fits_named(s, seen, &named, &[], &aggregated, strict)
}

/// [`fits`] of a question that names `named` and the DAX `asks`, in lower case, and aggregates columns of the tables `aggregated`;
/// `strict`: its values are those of rows.
fn fits_named(
    s: &Session,
    seen: &Seen,
    named: &str,
    asks: &[String],
    aggregated: &[String],
    strict: bool,
) -> bool {
    let Some(model) = s.model.as_ref() else {
        return false;
    };
    let (conds, here) = (&seen.exact.conds, &seen.exact.here);
    let restricted = |t: &str| {
        let t = t.to_lowercase();
        conds.contains_key(&t) || here.contains_key(&t)
    };
    let groups = model
        .tables
        .iter()
        .filter_map(|t| t.extra.get("calculationGroup"));
    let mut items: Vec<String> = groups.map(|g| g.to_string().to_lowercase()).collect();
    items.extend(asks.iter().cloned());
    let mut dax: String = dq::reached_measures(model, named, &items).join("\n");
    dax.push_str(&items.concat());
    let dax = dax.to_lowercase();
    let inactive = |r: &&bicraft_model::Relationship| !r.is_active && restricted(&r.to_table);
    if dax.contains("userelationship") && model.relationships.iter().any(|r| inactive(&r)) {
        return false;
    }
    let one = |r: &&bicraft_model::Relationship| !dq::many_side(model, r);
    // whether a relationship of `m` gives the table `t` a blank row
    let blank = |m: &SemanticModel, t: &str| -> Option<bool> {
        let mut into = m
            .relationships
            .iter()
            .filter(|r| r.to_table.same_name(t))
            .filter(one);
        into.try_fold(false, |had, r| Some(had || dq::gives_blank(s, m, r)?))
    };
    model.tables.iter().all(|t| {
        let lower = t.name.to_lowercase();
        let several = seen.exact.several && restricted(&lower);
        // (a value of rows that a filter of the table reaches is none for its blank row; one of other rows is the same for all)
        let of_rows = || {
            strict && {
                let reached = filtered_by(model, &lower);
                let mut read = model.tables.iter().map(|x| x.name.to_lowercase());
                read.all(|x| {
                    x == lower || reached.contains(&x) || !(dax.contains(&x) || aggregated.contains(&x))
                })
            }
        };
        let shown = (named.contains(&lower) || dax.contains(&lower)) && !of_rows();
        if !(several || shown) || model_table(model, &t.name).is_none() {
            return true;
        }
        let Some(stored) = blank(model, &t.name) else {
            return false;
        };
        if several && stored {
            return false;
        }
        let kept = stored && (!restricted(&lower) || seen.exact.blank.contains(&lower));
        !shown || blank(&seen.model, &t.name) == Some(kept)
    })
}
