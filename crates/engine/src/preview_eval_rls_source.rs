//! The roles' row filters sent to the sources of DirectQuery tables (`preview_eval_rls.rs` applies them).
//!
//! Before the rows the roles keep are found, each DirectQuery table they restrict is read with a
//! condition that every row they keep meets ([`cut`]): a first cut, never the guard. The rows that come
//! back are filtered here as those of a table read whole are.
//!
//! - **A table's own filter** ([`Wide`]): comparisons, `IN`, `&&`, `||`, `NOT`, `IF`, `SWITCH` and
//!   `ISBLANK` of the table's columns with whatever does not depend on the row (`USERPRINCIPALNAME()`,
//!   `CUSTOMDATA()`, `LOOKUPVALUE` of constants…), which is evaluated here and sent as a value. A part that
//!   cannot be written is left out where that keeps more rows, and told ([`Told::kept_here`]).
//! - **A filter of a related table**: the keys of the rows it keeps, or the span of them.
//! - Where the source and the model may differ (the case and the accents of texts, the last digits of a
//!   decimal, null) the condition is wider.
//!
//! **What the rows left out still say.** Whether a table has a blank row, and which rows of others go with
//! it, depends on keys of rows no role keeps. Where that matters the keys alone of the rows the condition
//! leaves out are read, by its contrary, and stand after the table's rows as rows no role keeps
//! ([`Cut::own`]): the answers are those over the table read whole.
//!
//! A table is read whole when some role leaves it open, when a filter, a calculated column or a calculated
//! table reads it elsewhere than in its own row, and when nothing of its condition can be sent.
//!
//! Role: filter rows (direct-query)

use bicraft_model::NameCase;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use bicraft_dax::ast::Expr;
use bicraft_model::{Column, DataType, Role, Table};
use bicraft_vertipaq::CellValue;

use super::super::super::dq;
use super::super::super::store::{Codes, ColData, Derived, LiteralTable, literal_key, model_table};
use super::super::{Dir, Engine, Env, FCtx, Scope, TCol, Tab, TabId, V, compares, equal_vals, truth};
use super::{Blanks, SecRel, blank_kept, blank_stays, cross, kept_rows, own_rows, row_reads, security_rels};
use bicraft_locale::collation::TextOrder;

#[path = "preview_eval_rls_exact.rs"]
pub(in crate::preview) mod exact;

/// Deepest expression translated.
const MAX_DEPTH: usize = 64;
/// Most nodes a filter may have once its variables are written out.
const MAX_NODES: usize = 20_000;
/// Most values one condition lists.
const MAX_LISTED: usize = 1000;
/// Most keys of a related table one statement names, [`MAX_LISTED`] to a list.
const MAX_KEYS: usize = 10_000;
/// Most values a filter leaves out one by one.
const MAX_EXCLUDED: usize = 100;
/// Most values of a column read to judge a condition on it.
const MAX_JUDGED: usize = 100_000;
/// Most ranges of keys one condition sends.
const MAX_RANGES: usize = 64;
/// Largest whole number sent (exact in a double).
const MAX_EXACT: f64 = 9_007_199_254_740_992.0;

/// [`MAX_KEYS`], or the number a test gives in its place.
fn most_keys() -> usize {
    #[cfg(test)]
    if let Some(n) = FEW_KEYS.with(std::cell::Cell::get) {
        return n;
    }
    MAX_KEYS
}

#[cfg(test)]
std::thread_local! {
    /// What a test puts in the place of [`MAX_KEYS`] for the questions of its thread.
    pub(in crate::preview) static FEW_KEYS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// What a source was asked of a table for the roles.
#[derive(Debug, Clone, Default)]
pub(in crate::preview) struct Told {
    /// The read with the condition; `None`: the table is read whole.
    pub read: Option<Arc<dq::Meta>>,
    /// The parts of the roles' filters that only this evaluator applies, and why.
    pub kept_here: Vec<String>,
}

/// The tables read with the roles' conditions.
#[derive(Debug, Default)]
pub(in crate::preview) struct Cuts {
    /// By lower-cased table: how many of its rows are its own; those after them are keys of rows no role
    /// keeps.
    pub own: HashMap<String, usize>,
    pub told: HashMap<String, Told>,
    /// By the place of a role and the lower-cased table of a filter of its: the filter with what it looks up in that
    /// table itself found, for the rows read may not hold it.
    pub found: Found,
}

/// Filters as [`Cuts::found`] has them.
pub(in crate::preview) type Found = HashMap<(usize, String), Expr>;

/// One filter of one role, and how it reaches the other tables: for each, the relationship crossed first
/// (its place, whether from the one side) and the table it comes from.
struct Spread {
    role: usize,
    origin: TabId,
    text: String,
    expr: Expr,
    /// The same with what no row changes as its value: what the blank row meets, no row being read for it.
    settled: Expr,
    from: HashMap<TabId, (usize, bool, TabId)>,
}

impl Spread {
    /// The table of `later`, those not read yet, that this filter comes from or goes through on its way to `t`: what it keeps of
    /// `t` is found with the rows of that one, which would be read whole for it.
    fn awaited(&self, t: TabId, later: &[(TabId, &Table)]) -> Option<TabId> {
        let mut at = t;
        // (each table is reached once)
        for _ in 0..=self.from.len() {
            at = self.from.get(&at)?.2;
            if later.iter().any(|(x, _)| *x == at) {
                return Some(at);
            }
        }
        None
    }
}

/// What a filter keeps of a table: its rows, and its blank row (shown, reached: [`Blanks`]).
type Kept = (Vec<bool>, bool, bool);

/// A condition every row wanted meets.
#[derive(Debug, Clone, PartialEq)]
enum Wide {
    /// Nothing is asked of a row.
    Every,
    /// No row is wanted.
    Never,
    /// An M condition, in parentheses.
    If(String),
}

impl Wide {
    fn and(self, other: Wide) -> Wide {
        match (self, other) {
            (Wide::Never, _) | (_, Wide::Never) => Wide::Never,
            (Wide::Every, x) | (x, Wide::Every) => x,
            (Wide::If(a), Wide::If(b)) => Wide::If(format!("({a} and {b})")),
        }
    }

    fn or(self, other: Wide) -> Wide {
        match (self, other) {
            (Wide::Every, _) | (_, Wide::Every) => Wide::Every,
            (Wide::Never, x) | (x, Wide::Never) => x,
            (Wide::If(a), Wide::If(b)) => Wide::If(format!("({a} or {b})")),
        }
    }
}

/// What one of `parts` holds for, or all of them (`every`), written no deeper than their number asks.
fn together(mut parts: Vec<Wide>, every: bool) -> Wide {
    if parts.is_empty() {
        return if every { Wide::Every } else { Wide::Never };
    }
    while parts.len() > 1 {
        let mut next = Vec::with_capacity(parts.len().div_ceil(2));
        let mut left = parts.into_iter();
        while let Some(a) = left.next() {
            next.push(match left.next() {
                Some(b) if every => a.and(b),
                Some(b) => a.or(b),
                None => a,
            });
        }
        parts = next;
    }
    parts.pop().unwrap_or(Wide::Every)
}

/// The tables the session reads from their sources.
fn live_tables<'m>(ctx: &mut super::super::super::Ctx<'m>) -> Vec<&'m Table> {
    let model = ctx.model;
    let mut live = Vec::new();
    for t in &model.tables {
        if (crate::storage_mode::is_direct_query(model, t) && crate::direct_query::runnable(ctx.s, t).is_ok())
            || ctx.dual_from_source(t)
        {
            live.push(t);
        }
    }
    live
}

/// Reads the DirectQuery tables the `roles` restrict with their conditions into the state of `eng`, and
/// tells how. Nothing is changed where nothing can be sent.
pub(in crate::preview) fn cut(ctx: &mut super::super::super::Ctx<'_>, roles: &[&Role]) -> Cuts {
    let live = live_tables(ctx);
    let open = |r: &&Role| {
        r.model_permission
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("administrator"))
    };
    if live.is_empty() || roles.is_empty() || roles.iter().any(open) {
        return Cuts::default();
    }
    let mut eng = Engine::new(ctx);
    eng.max_time = super::MAX_TOTAL;
    eng.max_work = u64::MAX;
    // (whether a table has a blank row is asked by the keys alone: no table is read whole for it)
    eng.by_keys = true;
    let live = named(&eng, live);
    let cuts = Planner::of(&mut eng, roles, live).map_or_else(Cuts::default, |p| p.run(&mut eng));
    // (what was worked out of codes that could not be held is no condition to send)
    match super::super::super::store::unpack_refused() {
        Some(_) => Cuts::default(),
        None => cuts,
    }
}

/// `tables` with their places.
fn named<'m>(eng: &Engine<'_, '_>, tables: Vec<&'m Table>) -> Vec<(TabId, &'m Table)> {
    (tables.into_iter())
        .filter_map(|t| Some((eng.table_id(&t.name)?, t)))
        .collect()
}

struct Planner<'m> {
    roles: usize,
    live: Vec<(TabId, &'m Table)>,
    rels: Vec<SecRel>,
    spreads: Vec<Spread>,
    /// Tables whose every row something reads.
    whole: HashSet<TabId>,
    /// Those whose keys are asked for without a condition.
    keys: HashSet<TabId>,
    /// What each spread keeps of the tables read so far.
    kept: HashMap<(usize, TabId), Option<Arc<Kept>>>,
    /// The first row of each table that is none of its own.
    own: HashMap<TabId, usize>,
    /// The tables read, and those that never will be with a condition.
    done: HashSet<TabId>,
    start: Instant,
    out: Cuts,
}

impl<'m> Planner<'m> {
    /// `None`: a filter does not parse, or reads what cannot be told.
    fn of(eng: &mut Engine<'_, '_>, roles: &[&Role], live: Vec<(TabId, &'m Table)>) -> Option<Self> {
        let rels = security_rels(eng);
        let mut spreads = Vec::new();
        let mut uses = Uses::default();
        let mut out = Cuts::default();
        for (role, r) in roles.iter().enumerate() {
            for tp in &r.table_permissions {
                let Some(text) = tp.filter_expression.as_deref().filter(|t| !t.trim().is_empty()) else {
                    continue;
                };
                let origin = eng.table_id(&tp.table)?;
                let (expr, diags) = bicraft_dax::parse_expression(text);
                if diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error) {
                    return None;
                }
                let mut left = MAX_NODES;
                let expr = inlined(&expr?, &mut Vec::new(), &mut left, 0)?;
                let expr = match live.iter().find(|(t, _)| *t == origin) {
                    Some((_, table)) if names_lookup(&expr, 0) => {
                        let found = found_first(eng, origin, table, &expr, 0).unwrap_or_else(|| expr.clone());
                        if found != expr {
                            out.found.insert((role, tp.table.to_lowercase()), found.clone());
                        }
                        found
                    }
                    _ => expr,
                };
                uses.walk(eng, &expr, Some(origin), true, 0);
                if looks_beside(eng, origin, &expr, 0) {
                    uses.tables.insert(origin);
                }
                spreads.push(Spread {
                    role,
                    origin,
                    text: text.to_string(),
                    from: reach(&rels, origin),
                    settled: expr.clone(),
                    expr,
                });
            }
        }
        for t in &eng.model.tables {
            let own = eng.table_id(&t.name)?;
            for e in t.columns.iter().filter_map(|c| c.expression.as_deref()) {
                uses.walk(eng, &bicraft_dax::parse_expression(e).0?, Some(own), true, 0);
            }
            let made = t
                .partitions
                .iter()
                .filter(|p| p.source_type.eq_ignore_ascii_case("calculated"));
            for e in made.filter_map(|p| p.expression.as_deref()) {
                uses.walk(eng, &bicraft_dax::parse_expression(e).0?, None, false, 0);
            }
        }
        if uses.every {
            uses.tables.extend(live.iter().map(|(t, _)| *t));
        }
        // the blank row of a table listed is that of the keys of others, theirs of others still: they are asked
        // for as they are, without the rows
        let mut asked_whole = HashSet::new();
        let mut listed: Vec<TabId> = uses.listed.iter().copied().collect();
        while let Some(t) = listed.pop() {
            for r in eng.rels.iter().filter(|r| r.to_t == t) {
                if uses.listed.insert(r.from_t) {
                    listed.push(r.from_t);
                }
                asked_whole.insert(r.from_t);
            }
        }
        Some(Planner {
            roles: roles.len(),
            live,
            rels,
            spreads,
            whole: uses.tables,
            keys: asked_whole,
            kept: HashMap::new(),
            own: HashMap::new(),
            done: HashSet::new(),
            start: Instant::now(),
            out,
        })
    }

    fn run(mut self, eng: &mut Engine<'_, '_>) -> Cuts {
        let mut asked: Vec<(TabId, &'m Table)> = Vec::new();
        for (t, table) in self.live.clone() {
            let restricts = |f: &&Spread| f.origin == t || f.from.contains_key(&t);
            let by: HashSet<usize> = self.spreads.iter().filter(restricts).map(|f| f.role).collect();
            if by.is_empty() {
                continue;
            }
            if by.len() < self.roles {
                self.refuse(table, "a role held leaves this table open".into());
            } else if self.whole.contains(&t) {
                self.refuse(
                    table,
                    "a filter of a role, a calculated column or a calculated table reads other rows of it than its \
                     own, or looks a value up in it or in a table it filters"
                        .into(),
                );
            } else {
                asked.push((t, table));
                if self.keys.contains(&t) {
                    self.refuse(
                        table,
                        "its different keys are asked for whole: a filter of a role reads the blank row of a related table"
                            .into(),
                    );
                }
            }
        }
        for f in self.spreads.iter_mut().filter(|_| !asked.is_empty()) {
            if let Some(e) = settled(eng, f.origin, &f.expr, 0) {
                f.settled = e;
            }
        }
        let wanted = self.keys_wanted(eng);
        while !asked.is_empty() {
            let waits = |t: TabId| {
                let on = |f: &&Spread| f.awaited(t, &asked).is_some();
                self.spreads.iter().filter(on).count()
            };
            let own = |t: TabId| self.spreads.iter().any(|f| f.origin == t);
            let next = (0..asked.len()).min_by_key(|i| {
                asked
                    .get(*i)
                    .map_or((usize::MAX, true), |(t, _)| (waits(*t), !own(*t)))
            });
            let Some(next) = next else { break };
            let (t, table) = asked.swap_remove(next);
            self.done.extend([t]);
            self.read(eng, t, table, &wanted, &asked);
        }
        self.out
    }

    fn told(&mut self, t: &Table) -> &mut Told {
        self.out.told.entry(t.name.to_lowercase()).or_default()
    }

    fn refuse(&mut self, t: &Table, why: String) {
        let kept = &mut self.told(t).kept_here;
        if !kept.contains(&why) {
            kept.push(why);
        }
    }

    /// The key columns whose values in the rows no role keeps matter: those of the relationships into a
    /// table whose blank row may be shown or reached under the roles.
    fn keys_wanted(&self, eng: &mut Engine<'_, '_>) -> HashSet<usize> {
        // the tables whose blank row a filter of every role drops
        let mut drops: Vec<HashSet<usize>> = vec![HashSet::new(); eng.tabs.len()];
        for f in &self.spreads {
            if blank_kept(eng, f.origin, &f.settled) == Some(false)
                && let Some(d) = drops.get_mut(f.origin)
            {
                d.insert(f.role);
            }
        }
        let mut matters: Vec<bool> = drops.iter().map(|d| d.len() < self.roles).collect();
        for t in &self.whole {
            if let Some(m) = matters.get_mut(*t) {
                *m = true;
            }
        }
        // (every relationship, active or not: a measure may use one that is not)
        let mut ends = Vec::new();
        for r in &eng.model.relationships {
            if let (Some(from), Some(to)) = (
                eng.col_id(&r.from_table, &r.from_column),
                eng.col_id(&r.to_table, &r.to_column),
            ) && let (Ok(from_t), Ok(to_t)) = (eng.col_table(from), eng.col_table(to))
            {
                let one = |c: Option<&str>, no: bool| c.map_or(no, |c| c.eq_ignore_ascii_case("one"));
                let each =
                    one(r.from_cardinality.as_deref(), false) && one(r.to_cardinality.as_deref(), true);
                ends.push((from, from_t, to, to_t, each));
            }
        }
        let is = |m: &[bool], t: usize| m.get(t).copied().unwrap_or(true);
        // a blank row gives one to the tables beyond
        for _ in 0..eng.tabs.len() {
            let before = matters.clone();
            for (_, from_t, _, to_t, each) in &ends {
                if is(&matters, *to_t)
                    && let Some(m) = matters.get_mut(*from_t)
                {
                    *m = true;
                }
                if *each
                    && is(&matters, *from_t)
                    && let Some(m) = matters.get_mut(*to_t)
                {
                    *m = true;
                }
            }
            if before == matters {
                break;
            }
        }
        let mut out = HashSet::new();
        for (from, _, to, to_t, _) in ends {
            if is(&matters, to_t) {
                out.extend([from, to]);
            }
        }
        out
    }

    /// Reads `t` with what every role asks of its rows; `later`: the tables not read yet.
    fn read(
        &mut self,
        eng: &mut Engine<'_, '_>,
        t: TabId,
        table: &'m Table,
        wanted: &HashSet<usize>,
        later: &[(TabId, &Table)],
    ) {
        let s = eng.ctx.s;
        let Some(types) = dq::schema(s, eng.model, table) else {
            return self.refuse(table, "its source did not tell its columns".into());
        };
        let mut writer = Writer::of(table, t, &types);
        let mut roles: Vec<Vec<String>> = Vec::new();
        for role in 0..self.roles {
            let mut parts: Vec<Wide> = Vec::new();
            for i in 0..self.spreads.len() {
                let Some(f) = self.spreads.get(i).filter(|f| f.role == role) else {
                    continue;
                };
                if f.origin == t {
                    let mut conds = Vec::new();
                    super::conjuncts(&f.expr, &mut conds);
                    writer.filter.clone_from(&f.text);
                    for c in conds.into_iter().rev() {
                        parts.push(writer.wide(eng, c, true, 0));
                    }
                    continue;
                }
                let Some((rel, down, src)) = f.from.get(&t).copied() else {
                    continue;
                };
                if let Some(x) = f.awaited(t, later) {
                    let name = eng.tabs.get(x).map_or("", |i| i.name.as_str());
                    writer.unsent(format!("the filter that comes from '{name}'"));
                    continue;
                }
                let of = self.kept_of(eng, i, src);
                let Some((of, r)) = of.as_deref().zip(self.rels.get(rel)) else {
                    writer.unsent("a filter of a related table, which was not found".into());
                    continue;
                };
                parts.push(writer.related(eng, r, down, of));
            }
            let mut conds = Vec::new();
            for p in parts {
                match p {
                    Wide::Every => {}
                    Wide::Never => conds.push(writer.never()),
                    Wide::If(m) => conds.push(m),
                }
            }
            let conds = dq::those_taken(s, eng.model, table, conds, &mut |c| {
                writer.unsent(format!("{c}, which its source does not take"));
            });
            roles.push(conds);
        }
        for why in std::mem::take(&mut writer.unsent) {
            self.refuse(table, why);
        }
        if roles.iter().any(Vec::is_empty) {
            if !self.out.told.contains_key(&table.name.to_lowercase()) {
                self.refuse(
                    table,
                    "its filters leave no row out by a condition on its columns".into(),
                );
            }
            return;
        }
        // one role: each condition apart; several: what one of them keeps
        let conds: Vec<String> = match roles.as_slice() {
            [one] => one.clone(),
            many => {
                let each: Vec<String> = many.iter().map(|c| format!("({})", c.join(" and "))).collect();
                let any = format!("({})", each.join(" or "));
                if dq::those_taken(s, eng.model, table, vec![any.clone()], &mut |_| {}).is_empty() {
                    return self.refuse(
                        table,
                        "its source does not take the conditions of several roles".into(),
                    );
                }
                vec![any]
            }
        };
        let keys: Vec<Column> = table
            .columns
            .iter()
            .filter(|c| c.expression.is_none())
            .filter(|c| {
                eng.col_id(&table.name, &c.name)
                    .is_some_and(|c| wanted.contains(&c))
            })
            .cloned()
            .collect();
        // (a filter is evaluated on the rows that hold keys only too)
        let fails = |f: &Spread| {
            f.origin == t && alone(&f.settled, 0).is_none_or(|e| blank_kept(eng, t, &e).is_none())
        };
        if !keys.is_empty()
            && (table.columns.iter().any(|c| c.expression.is_some()) || self.spreads.iter().any(fails))
        {
            return self.refuse(
                table,
                "the keys of the rows left out are needed, beside a calculated column or a filter that fails \
                 on a blank row"
                    .into(),
            );
        }
        match dq::under_roles(s, eng.model, table, &conds, &keys, None) {
            Ok(Some((data, own, meta))) => {
                let lower = table.name.to_lowercase();
                eng.ctx
                    .st
                    .literal
                    .insert(lower.clone(), (literal_key(table), Ok(data)));
                self.own.insert(t, own);
                self.out.own.insert(lower, own);
                self.told(table).read = Some(meta);
            }
            Ok(None) => self.refuse(
                table,
                "its source does not give the keys of the rows left out by themselves".into(),
            ),
            // (a statement too long for its source, or one it does not run after all: the table is read whole)
            Err(_) => self.refuse(table, "its source failed the statement with the condition".into()),
        }
    }

    /// The rows the spread `i` keeps of `t`, which is read: of the first way it reaches it, so never fewer
    /// than it keeps in the end. `None`: a filter fails, which the evaluation tells.
    fn kept_of(&mut self, eng: &mut Engine<'_, '_>, i: usize, t: TabId) -> Option<Arc<Kept>> {
        if let Some(k) = self.kept.get(&(i, t)) {
            return k.clone();
        }
        // the way back to the filter
        let f = self.spreads.get(i)?;
        let mut way = vec![t];
        while let Some((_, _, src)) = way.last().and_then(|x| f.from.get(x)) {
            if way.contains(src) {
                return None;
            }
            way.push(*src);
        }
        let mut last: Option<Arc<Kept>> = None;
        for x in way.into_iter().rev() {
            if let Some(k) = self.kept.get(&(i, x)) {
                last = k.clone();
                continue;
            }
            let got = self.kept_at(eng, i, x, last.as_deref()).map(Arc::new);
            self.kept.insert((i, x), got.clone());
            last = got;
            last.as_ref()?;
        }
        last
    }

    fn kept_at(&self, eng: &mut Engine<'_, '_>, i: usize, t: TabId, before: Option<&Kept>) -> Option<Kept> {
        let f = self.spreads.get(i)?;
        let own = self.own.get(&t).copied();
        if f.origin == t {
            let mut m = kept_rows(eng, t, &f.expr, self.start).ok()?;
            own_rows(&mut m, own);
            let blank = blank_stays(eng, t, &f.settled, self.start).ok()?;
            return Some((m, blank, blank));
        }
        let (rel, down, src) = f.from.get(&t).copied()?;
        let (m, shown, reach) = before?;
        let tables = eng.tabs.len();
        let mut masks: Vec<Option<Vec<bool>>> = vec![None; tables];
        *masks.get_mut(src)? = Some(m.clone());
        let mut blanks = Blanks::new(tables, self.roles > 1);
        blanks.narrow(src, *shown, *reach);
        let (mut m, shown, reach) = cross(eng, &masks, &blanks, self.rels.get(rel)?, down).ok()?;
        own_rows(&mut m, own);
        Some((m, shown, reach))
    }
}

/// How a filter of `origin` first reaches each other table.
fn reach(rels: &[SecRel], origin: TabId) -> HashMap<TabId, (usize, bool, TabId)> {
    let mut out = HashMap::new();
    let mut next = vec![origin];
    let mut at = 0usize;
    while let Some(src) = next.get(at).copied() {
        at = at.saturating_add(1);
        for (i, r) in rels.iter().enumerate() {
            let ways = [
                (r.to_t == src, true, r.from_t),
                (r.from_t == src && (r.both || r.one_to_one), false, r.to_t),
            ];
            for (_, down, dst) in ways.into_iter().filter(|w| w.0) {
                if dst != origin && !out.contains_key(&dst) {
                    out.insert(dst, (i, down, src));
                    next.push(dst);
                }
            }
        }
    }
    out
}

/// `e` with each expression it is made of as `f` gives it; `None` when it gives none.
fn rebuilt(e: &Expr, f: &mut dyn FnMut(&Expr) -> Option<Expr>) -> Option<Expr> {
    fn all(v: &[Expr], f: &mut dyn FnMut(&Expr) -> Option<Expr>) -> Option<Vec<Expr>> {
        v.iter().map(f).collect()
    }
    let mut out = e.clone();
    match &mut out {
        Expr::Call { args, .. } => {
            for a in args.iter_mut().flatten() {
                *a = f(a)?;
            }
        }
        Expr::Unary { operand, .. } => **operand = f(operand)?,
        Expr::Binary { lhs, rhs, .. } => {
            **lhs = f(lhs)?;
            **rhs = f(rhs)?;
        }
        Expr::Chain { operands: v, .. } | Expr::TableCtor { rows: v, .. } | Expr::Tuple { items: v, .. } => {
            *v = all(v, f)?;
        }
        Expr::Var { bindings, body, .. } => {
            for b in bindings {
                b.value = f(&b.value)?;
            }
            **body = f(body)?;
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
    Some(out)
}

/// `e` with its variables written out where they are named; `None`: too large.
fn inlined(e: &Expr, vars: &mut Vec<(String, Expr)>, left: &mut usize, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    *left = left.checked_sub(1)?;
    let d = depth.saturating_add(1);
    match e {
        Expr::Name { name, quoted, .. } => {
            let found = vars.iter().rev().find(|(n, _)| n.same_name(name));
            Some(match found.filter(|_| !quoted) {
                Some((_, v)) => {
                    *left = left.checked_sub(nodes(v, 0))?;
                    v.clone()
                }
                None => e.clone(),
            })
        }
        Expr::Var { bindings, body, .. } => {
            let before = vars.len();
            for b in bindings {
                let v = inlined(&b.value, vars, left, d)?;
                vars.push((b.name.clone(), v));
            }
            let body = inlined(body, vars, left, d);
            vars.truncate(before);
            body
        }
        _ => rebuilt(e, &mut |x| inlined(x, vars, left, d)),
    }
}

/// `e` where what it reads of a related row is a blank.
fn alone(e: &Expr, depth: usize) -> Option<Expr> {
    match e {
        _ if depth > MAX_DEPTH => None,
        Expr::Call {
            name,
            name_span,
            span,
            ..
        } if name.eq_ignore_ascii_case("RELATED") => Some(Expr::Call {
            name: "BLANK".into(),
            name_span: *name_span,
            args: Vec::new(),
            span: *span,
        }),
        _ => rebuilt(e, &mut |x| alone(x, depth.saturating_add(1))),
    }
}

/// The expressions `e` is made of.
fn parts(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::Call { args, .. } => args.iter().flatten().collect(),
        Expr::Unary { operand, .. } => vec![operand],
        Expr::Binary { lhs, rhs, .. } => vec![lhs, rhs],
        Expr::Chain { operands: v, .. } | Expr::TableCtor { rows: v, .. } | Expr::Tuple { items: v, .. } => {
            v.iter().collect()
        }
        Expr::Var { bindings, body, .. } => bindings
            .iter()
            .map(|b| &b.value)
            .chain(std::iter::once(&**body))
            .collect(),
        _ => Vec::new(),
    }
}

fn nodes(e: &Expr, depth: usize) -> usize {
    if depth > MAX_DEPTH.saturating_mul(2) {
        return MAX_NODES;
    }
    parts(e)
        .into_iter()
        .fold(1, |n, p| n.saturating_add(nodes(p, depth.saturating_add(1))))
}

/// The tables that expressions read elsewhere than in a row of their own table.
#[derive(Default)]
struct Uses {
    tables: HashSet<TabId>,
    /// Those of them whose blank row is read with their rows.
    listed: HashSet<TabId>,
    /// One of them may read any: a measure, or a function that moves filters between tables.
    every: bool,
}

/// Functions through which a filter reaches tables their arguments do not name.
const REACHING: [&str; 13] = [
    "CALCULATE",
    "CALCULATETABLE",
    "CALENDARAUTO",
    "CROSSFILTER",
    "GROUPBY",
    "KEEPFILTERS",
    "NATURALINNERJOIN",
    "NATURALLEFTOUTERJOIN",
    "RELATEDTABLE",
    "SUMMARIZE",
    "SUMMARIZECOLUMNS",
    "TREATAS",
    "USERELATIONSHIP",
];

/// Functions that read the values a column has in the rows of its table, and no blank row.
const OF_ROWS: [&str; 7] = ["AVERAGE", "COUNT", "COUNTA", "MAX", "MIN", "RELATED", "SUM"];

impl Uses {
    /// `row`: `e` is a value of a row of `own`.
    fn walk(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, own: Option<TabId>, row: bool, depth: usize) {
        if depth > MAX_DEPTH.saturating_mul(4) {
            self.every = true;
            return;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column {
                table,
                name,
                variation,
                ..
            } => {
                if variation.is_some() || eng.measure_def(table.as_deref(), name).is_some() {
                    self.every = true;
                    return;
                }
                let of = match table {
                    Some(t) => eng.table_id(t),
                    None => own,
                };
                if !row || of != own {
                    self.tables.extend(of);
                }
            }
            Expr::Name { name, .. } => self.tables.extend(eng.table_id(name)),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                self.every |= REACHING.contains(&up.as_str()) || dq::moves_time(&up);
                let plain = super::pure_function(&up, args.len());
                if !plain && !OF_ROWS.contains(&up.as_str()) {
                    for a in args.iter().flatten() {
                        self.lists(eng, a, d);
                    }
                }
                for (i, a) in args.iter().enumerate() {
                    let Some(a) = a else { continue };
                    // `LOOKUPVALUE(result, column, value, column, value…, other)`
                    let value = up == "LOOKUPVALUE" && i >= 2 && i % 2 == 0;
                    self.walk(eng, a, own, row && (plain || value), d);
                }
            }
            _ => {
                for p in parts(e) {
                    self.walk(eng, p, own, row, d);
                }
            }
        }
    }
}

impl Uses {
    /// Notes the tables `e` names, whose blank row is read.
    fn lists(&mut self, eng: &Engine<'_, '_>, e: &Expr, depth: usize) {
        if depth > MAX_DEPTH.saturating_mul(4) {
            self.every = true;
            return;
        }
        match e {
            Expr::Name { name, .. } => self.listed.extend(eng.table_id(name)),
            Expr::Column { table: Some(t), .. } => self.listed.extend(eng.table_id(t)),
            _ => {
                for p in parts(e) {
                    self.lists(eng, p, depth.saturating_add(1));
                }
            }
        }
    }
}

/// Writes the conditions of one table in M.
struct Writer<'w> {
    table: &'w Table,
    t: TabId,
    types: &'w HashMap<String, dq::Src>,
    /// The text of the filter being written, which the parts not sent are quoted from.
    filter: String,
    unsent: Vec<String>,
    takes_any_case: HashMap<String, bool>,
    /// Texts are named one by one as their source holds them, so that no other is kept.
    exact: bool,
    /// Whether some condition written may keep a row the filter does not.
    wider: bool,
}

/// A column a condition is written on.
struct Field {
    /// `[#"name"]`.
    m: String,
    source: String,
    kind: Kind,
    /// Decimal numbers of the model, among which one may be no number.
    real: bool,
    /// Doubles at the source.
    double: bool,
    /// Whole numbers or days that the model holds as its source does.
    same: bool,
    /// Amounts, not whole at the source: the same where that one holds four decimals at most.
    amount: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Numbers, whole at the source (`exact`), or that the model may round.
    Number {
        exact: bool,
    },
    /// Whole days.
    Day,
    /// Moments: compared by the days around them.
    Moment,
    Text,
    Logical,
}

impl<'w> Writer<'w> {
    fn of(table: &'w Table, t: TabId, types: &'w HashMap<String, dq::Src>) -> Self {
        Writer {
            table,
            t,
            types,
            filter: String::new(),
            unsent: Vec::new(),
            takes_any_case: HashMap::new(),
            exact: false,
            wider: false,
        }
    }

    fn unsent(&mut self, why: String) {
        self.wider = true;
        if !self.unsent.contains(&why) {
            self.unsent.push(why);
        }
    }

    /// `e` is not sent.
    fn left(&mut self, e: &Expr) -> Wide {
        let span = e.span();
        let text = self.filter.get(span.start..span.end).map(str::to_string);
        self.unsent(text.unwrap_or_else(|| "a part of a filter".into()));
        Wide::Every
    }

    /// A condition no row meets.
    fn never(&self) -> String {
        let c = self.table.columns.iter().find(|c| c.expression.is_none());
        let name = c.map_or("", |c| c.source_column.as_deref().unwrap_or(&c.name));
        let f = field(name);
        format!("({f} = null and {f} <> null)")
    }

    /// The column `e` names of this table, as its source holds it.
    fn field(&self, e: &Expr) -> Option<Field> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        if table
            .as_deref()
            .is_some_and(|t| !t.eq_ignore_ascii_case(&self.table.name))
        {
            return None;
        }
        let c = self.table.columns.iter().find(|c| c.name.same_name(name))?;
        self.field_of(c)
    }

    fn field_of(&self, c: &Column) -> Option<Field> {
        if c.expression.is_some() {
            return None;
        }
        let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
        let src = self.types.get(&source)?;
        let number = |t| matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal);
        let kind = match (c.data_type, src.ty) {
            (m, s) if number(m) && number(s) => Kind::Number {
                exact: s == DataType::Int64,
            },
            (DataType::DateTime, DataType::DateTime) if src.date => Kind::Day,
            (DataType::DateTime, DataType::DateTime) => Kind::Moment,
            (DataType::String, DataType::String) => Kind::Text,
            (DataType::Boolean, DataType::Boolean) => Kind::Logical,
            _ => return None,
        };
        Some(Field {
            m: field(&source),
            source,
            kind,
            double: src.ty == DataType::Double,
            amount: c.data_type == DataType::Decimal && kind == (Kind::Number { exact: false }),
            real: c.data_type == DataType::Double && kind == (Kind::Number { exact: false }),
            same: kind == Kind::Day
                || c.data_type != DataType::Double && kind == (Kind::Number { exact: true }),
        })
    }

    /// What the rows meet for which `e` is TRUE (`want`), or is not.
    fn wide(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, want: bool, depth: usize) -> Wide {
        if depth > MAX_DEPTH {
            return self.left(e);
        }
        let d = depth.saturating_add(1);
        // what no row changes
        if let Some(v) = self.constant(eng, e) {
            return match truth(&v) {
                Ok(b) if b == want => Wide::Every,
                Ok(_) => Wide::Never,
                Err(_) => self.left(e),
            };
        }
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" || op == "||" => {
                self.both(eng, lhs, rhs, (op == "&&") == want, want, d)
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                self.wide(eng, operand, !want, d)
            }
            Expr::Binary { op, lhs, rhs, .. } if op == "IN" => self.among(eng, e, lhs, rhs, want),
            Expr::Binary { op, lhs, rhs, .. } => self.compared(eng, e, op, lhs, rhs, want),
            Expr::Column { .. } => match self.field(e).filter(|f| f.kind == Kind::Logical) {
                Some(f) => logical(&f.m, want),
                None => self.other(eng, e, want),
            },
            Expr::Call { name, args, .. } => {
                let args: Vec<Option<&Expr>> = args.iter().map(Option::as_ref).collect();
                match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
                    ("NOT", [Some(a)]) => self.wide(eng, a, !want, d),
                    ("AND", [Some(a), Some(b)]) => self.both(eng, a, b, want, want, d),
                    ("OR", [Some(a), Some(b)]) => self.both(eng, a, b, !want, want, d),
                    ("ISBLANK", [Some(a)]) => match self.field(a) {
                        Some(f) if want => self.blank(eng, &f),
                        Some(f) => Wide::If(format!("({} <> null)", f.m)),
                        None => self.other(eng, e, want),
                    },
                    ("IF", [Some(test), then, rest @ ..]) => {
                        let otherwise = rest.first().copied().flatten();
                        self.either(eng, test, *then, otherwise, want, d)
                    }
                    ("SWITCH", [Some(of), rest @ ..]) if rest.len() >= 2 => {
                        self.switched(eng, of, rest, want, d)
                    }
                    _ => self.other(eng, e, want),
                }
            }
            _ => self.other(eng, e, want),
        }
    }

    /// `a` and `b` (`every`), or one of them.
    fn both(
        &mut self,
        eng: &mut Engine<'_, '_>,
        a: &Expr,
        b: &Expr,
        every: bool,
        want: bool,
        depth: usize,
    ) -> Wide {
        let (a, b) = (self.wide(eng, a, want, depth), self.wide(eng, b, want, depth));
        if every { a.and(b) } else { a.or(b) }
    }

    /// `IF(test, then, otherwise)`.
    fn either(
        &mut self,
        eng: &mut Engine<'_, '_>,
        test: &Expr,
        then: Option<&Expr>,
        otherwise: Option<&Expr>,
        want: bool,
        depth: usize,
    ) -> Wide {
        let mut branch = |w: &mut Self, held: bool, value: Option<&Expr>| {
            let value = match value {
                Some(v) => w.wide(eng, v, want, depth),
                None if want => Wide::Never,
                None => Wide::Every,
            };
            match value {
                Wide::Never => Wide::Never,
                v => w.wide(eng, test, held, depth).and(v),
            }
        };
        let yes = branch(self, true, then);
        yes.or(branch(self, false, otherwise))
    }

    /// `SWITCH(of, value, result, …, otherwise)`, a chain of `IF(of = value, result, …)`.
    fn switched(
        &mut self,
        eng: &mut Engine<'_, '_>,
        of: &Expr,
        rest: &[Option<&Expr>],
        want: bool,
        depth: usize,
    ) -> Wide {
        let truths = matches!(of, Expr::Call { name, .. } if name.eq_ignore_ascii_case("TRUE"))
            || matches!(of, Expr::Bool { value: true, .. });
        let mut before = Wide::Every;
        let mut out = Wide::Never;
        let mut left = rest;
        while let [Some(value), result, more @ ..] = left {
            let test = if truths {
                (*value).clone()
            } else {
                Expr::Binary {
                    op: "=".into(),
                    lhs: Box::new(of.clone()),
                    rhs: Box::new((*value).clone()),
                    span: value.span(),
                }
            };
            let held = self.wide(eng, &test, true, depth);
            let given = match result {
                Some(r) => self.wide(eng, r, want, depth),
                None if want => Wide::Never,
                None => Wide::Every,
            };
            out = out.or(before.clone().and(held).and(given));
            before = before.and(self.wide(eng, &test, false, depth));
            left = more;
        }
        let last = match left {
            [Some(e)] => self.wide(eng, e, want, depth),
            [None] | [] if want => Wide::Never,
            [None] | [] => Wide::Every,
            _ => {
                self.wider = true;
                return Wide::Every;
            }
        };
        out.or(before.and(last))
    }

    /// The value of `e` when no row of the table changes it.
    fn constant(&mut self, eng: &mut Engine<'_, '_>, e: &Expr) -> Option<V> {
        constant(eng, self.t, e)
    }

    /// `column op value`, either way round.
    fn compared(
        &mut self,
        eng: &mut Engine<'_, '_>,
        e: &Expr,
        op: &str,
        lhs: &Expr,
        rhs: &Expr,
        want: bool,
    ) -> Wide {
        let (f, value, turned) = match (self.field(lhs), self.field(rhs)) {
            (Some(f), None) => (f, rhs, false),
            (None, Some(f)) => (f, lhs, true),
            (Some(f), Some(g)) => {
                let told = match (f.kind, g.kind) {
                    (Kind::Text, Kind::Text) => self.two_texts(eng, &f, &g, op, want),
                    _ => self.two_columns(&f, &g, op, want),
                };
                return match told {
                    Some(w) => w,
                    None => self.other(eng, e, want),
                };
            }
            _ => return self.other(eng, e, want),
        };
        let op = if turned { other_way(op) } else { op };
        let Some(op) = (if want { Some(op) } else { contrary(op) }) else {
            return self.left(e);
        };
        // (a value that is no number is neither above nor below: the contrary of an order keeps it)
        let unordered = matches!(f.kind, Kind::Number { exact: false });
        if !want && unordered && matches!(op, "<" | "<=" | ">" | ">=") {
            return self.left(e);
        }
        let Some(v) = self.constant(eng, value) else {
            return self.other(eng, e, want);
        };
        self.leaf(eng, &f, op, &v)
            .or_else(|| self.by_values(eng, e, want))
            .unwrap_or_else(|| self.left(e))
    }

    /// The rows for which `f op g` is TRUE (`want`) or is not, both columns of the table: a blank is 0 beside a number, and a blank's
    /// equal. Numbers that the model may round are compared as their source holds them where that keeps every row: of two
    /// numbers in an order, neither is rounded past the other. `None`: not written.
    fn two_columns(&mut self, f: &Field, g: &Field, op: &str, want: bool) -> Option<Wide> {
        let op = if want { op } else { contrary(op)? };
        let (op, strict) = match op {
            "==" => ("=", true),
            "<>=" => ("<>", true),
            o => (o, false),
        };
        let numbers = |f: &Field| matches!(f.kind, Kind::Number { .. });
        // (`Currency.From` goes to a source for a column of four decimals at most alone: where one holds more, what is
        // written here is taken by none, and the rows are read)
        let amounts =
            self.exact && (f.amount || g.amount) && [f, g].iter().all(|c| c.amount || c.same && numbers(c));
        let exact = amounts || f.same && g.same && f.kind == g.kind;
        let rounded =
            want && numbers(f) && numbers(g) && f.double == g.double && matches!(op, "<" | ">" | "<>");
        if !exact && !rounded {
            return None;
        }
        self.wider |= !exact;
        let (a, b) = (&f.m, &g.m);
        let held = |f: &Field| match amounts && f.amount {
            true => format!("Currency.From({})", f.m),
            false => f.m.clone(),
        };
        let both = Wide::If(format!(
            "({a} <> null and {b} <> null and {} {op} {})",
            held(f),
            held(g)
        ));
        // (one of them a blank: by `==` no number's equal)
        let beside = |null: &Field, held: &Field, op: &str| -> Option<Wide> {
            let of = match strict {
                true if op == "=" => Wide::Never,
                true => Wide::Every,
                false if amounts => Wide::If(format!("({} {op} 0)", held.m)),
                false => number(held, op, 0.0)?,
            };
            let when = Wide::If(format!("({} = null and {} <> null)", null.m, held.m));
            Some(when.and(of))
        };
        let blanks = match matches!(op, "=" | "<=" | ">=") {
            true => Wide::If(format!("({a} = null and {b} = null)")),
            false => Wide::Never,
        };
        let one = beside(f, g, other_way(op))?.or(beside(g, f, op)?);
        Some(both.or(one).or(blanks))
    }

    /// The rows for which `f op g` is TRUE (`want`) or is not, of two texts of the table: the pairs that its source holds are
    /// asked for, each judged here, and those it holds for are named.
    fn two_texts(
        &mut self,
        eng: &Engine<'_, '_>,
        f: &Field,
        g: &Field,
        op: &str,
        want: bool,
    ) -> Option<Wide> {
        const MOST_GROUPS: usize = 64;
        let (s, model) = (eng.ctx.s, eng.model);
        let pairs = dq::text_pairs(s, model, self.table, [&f.source, &g.source])?;
        let storage = crate::datasrc::text_storage(model, true);
        let lang = TextOrder::for_culture(model.culture.as_deref());
        let held = |t: &Option<String>| match t {
            Some(t) => V::Text(storage.stored(t).into_owned()),
            None => V::Blank,
        };
        // the texts beside each, then those that have the same beside them
        let mut beside: BTreeMap<&Option<String>, BTreeSet<&Option<String>>> = BTreeMap::new();
        let mut kept = 0usize;
        for [a, b] in pairs.iter() {
            if compares(lang, op, &held(a), &held(b))? == want {
                beside.entry(a).or_default().insert(b);
                kept += 1;
            }
        }
        let mut alike: BTreeMap<BTreeSet<&Option<String>>, Vec<&Option<String>>> = BTreeMap::new();
        for (a, with) in beside {
            alike.entry(with).or_default().push(a);
        }
        if kept > most_keys() || alike.len() > MOST_GROUPS {
            return None;
        }
        let named = |f: &Field, texts: &mut dyn Iterator<Item = &Option<String>>| {
            let (mut list, mut null) = (Vec::new(), Wide::Never);
            for t in texts {
                match t {
                    Some(t) => list.push(dq::m_text(t)),
                    None => null = Wide::If(format!("({} = null)", f.m)),
                }
            }
            let lists = list.chunks(MAX_LISTED).map(|l| listing(f, l)).collect();
            together(lists, false).or(null)
        };
        let groups = alike
            .into_iter()
            .map(|(with, of)| named(f, &mut of.into_iter()).and(named(g, &mut with.into_iter())));
        Some(together(groups.collect(), false))
    }

    /// The rows whose `f` may be `op` `v` (`<>=`: the contrary of `==`); `None`: not written.
    fn leaf(&mut self, eng: &mut Engine<'_, '_>, f: &Field, op: &str, v: &V) -> Option<Wide> {
        let null = format!("{} = null", f.m);
        let some = format!("{} <> null", f.m);
        // `==`, by which a blank is a blank only
        if matches!(op, "==" | "<>=") && v.is_blank() {
            return Some(if op == "==" {
                self.blank(eng, f)
            } else {
                Wide::If(format!("({some})"))
            });
        }
        let (op, strict) = match op {
            "==" => ("=", true),
            "<>=" => ("<>", true),
            o => (o, false),
        };
        match f.kind {
            Kind::Number { .. } | Kind::Day | Kind::Moment => {
                let x = match v {
                    V::Blank => 0.0,
                    V::Num(x) | V::Date(x) => *x,
                    V::Whole(n) => *n as f64,
                    V::Cur(n) => *n as f64 / 10_000.0,
                    V::Bool(_) | V::Text(_) | V::Large(_) => return None,
                };
                let blank = match strict {
                    true => op == "<>",
                    false => compares(TextOrder::default(), op, &V::Blank, v)?,
                };
                // (the last digits of a number and a time are the source's own)
                let told = match f.kind {
                    Kind::Number { exact: false } if self.exact => self.fraction(eng, f, op, x),
                    Kind::Moment if self.exact => self.moment(eng, f, op, x),
                    _ => None,
                };
                self.wider |=
                    told.is_none() && matches!(f.kind, Kind::Number { exact: false } | Kind::Moment);
                let written = match told {
                    Some(w) => w,
                    None => number(f, op, x)?,
                };
                // (what is no number is equal to none, for DAX as for a source: G942)
                Some(match (written, blank) {
                    (Wide::Never, true) => Wide::If(format!("({null})")),
                    // (`<>` alone keeps null)
                    (Wide::Every, false) => Wide::If(format!("({some})")),
                    (Wide::If(m), true) if op != "<>" => Wide::If(format!("({m} or {null})")),
                    (Wide::If(m), false) if op == "<>" => Wide::If(format!("({m} and {some})")),
                    (w, _) => w,
                })
            }
            Kind::Text => {
                let v = match v {
                    V::Blank => String::new(),
                    V::Text(t) => t.clone(),
                    _ => return None,
                };
                // (a text of no character is a blank's equal, but for `==`)
                let as_blank = !strict && v.trim_end().is_empty();
                match op {
                    "=" | "<>" if self.exact => {
                        let same = self.same_texts(eng, f, std::slice::from_ref(&v))?;
                        let lists = same.chunks(MAX_LISTED).map(|l| listing(f, l)).collect();
                        let is = together(lists, false);
                        Some(match (op, as_blank) {
                            ("=", true) => is.or(Wide::If(format!("({null})"))),
                            ("=", false) => is,
                            (_, blank) => {
                                let not = match is {
                                    Wide::If(m) => Wide::If(format!("(({m}) <> true)")),
                                    _ => Wide::Every,
                                };
                                match blank {
                                    true => not.and(Wide::If(format!("({some})"))),
                                    false => not,
                                }
                            }
                        })
                    }
                    "=" => {
                        // (with the blanks)
                        self.wider |= strict && v.trim_end().is_empty();
                        self.texts(eng, f, std::slice::from_ref(&v))
                    }
                    "<>" => {
                        // (the other spellings come)
                        self.wider = true;
                        // (which no source takes in a text, and no stored text holds)
                        if v.contains('\0') {
                            return Some(Wide::Every);
                        }
                        let other = dq::m_text(&v);
                        let blank = strict || !v.is_empty();
                        let more = if blank {
                            String::new()
                        } else {
                            format!(" and {some}")
                        };
                        Some(Wide::If(format!("({} <> {other}{more})", f.m)))
                    }
                    _ => None,
                }
            }
            Kind::Logical => {
                let b = match v {
                    V::Blank => false,
                    V::Bool(b) => *b,
                    _ => return None,
                };
                match op {
                    // (nor is it one)
                    "=" if strict && !b => Some(Wide::If(format!("({} = false)", f.m))),
                    "=" => Some(logical(&f.m, b)),
                    // (a blank is not `== FALSE`)
                    "<>" if strict => Some(logical(&f.m, !b).or(Wide::If(format!("({null})")))),
                    "<>" => Some(logical(&f.m, !b)),
                    _ => None,
                }
            }
        }
    }

    /// The rows whose `f` is a blank in the model.
    fn blank(&mut self, eng: &mut Engine<'_, '_>, f: &Field) -> Wide {
        let null = Wide::If(format!("({} = null)", f.m));
        match f.kind {
            // (an empty text may be stored as one)
            Kind::Text if !self.exact => {
                self.wider = true;
                self.texts(eng, f, &[String::new()])
                    .map_or(Wide::Every, |w| w.or(null))
            }
            _ => null,
        }
    }

    /// `column IN values`.
    fn among(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, lhs: &Expr, rhs: &Expr, want: bool) -> Wide {
        let Some(f) = self.field(lhs) else {
            return self.other(eng, e, want);
        };
        let Some(values) = self.listed(eng, rhs) else {
            return self.other(eng, e, want);
        };
        if !want {
            // (fewer of them keep more rows)
            self.wider |= values.len() > MAX_EXCLUDED;
            let parts: Option<Vec<Wide>> = (values.iter().take(MAX_EXCLUDED))
                // (a blank is in a list that holds one, not in one that holds 0: `==`)
                .map(|v| self.leaf(eng, &f, "<>=", v))
                .collect();
            return parts.map_or_else(|| self.left(e), |p| together(p, true));
        }
        if values.len() > MAX_LISTED {
            return self.left(e);
        }
        // whole numbers and days in one list, texts in another; what a blank equals apart
        let (mut whole, mut texts, mut out) = (Vec::new(), Vec::new(), Wide::Never);
        for v in &values {
            match v {
                V::Num(x) | V::Date(x)
                    if x.fract() == 0.0
                        && *x != 0.0
                        && x.abs() <= MAX_EXACT
                        && matches!(f.kind, Kind::Number { exact: true } | Kind::Day) =>
                {
                    #[allow(clippy::cast_possible_truncation)]
                    whole.push(*x as i64);
                }
                V::Text(t) if f.kind == Kind::Text => texts.push(t.clone()),
                v => match self.leaf(eng, &f, "==", v) {
                    Some(w) => out = out.or(w),
                    None => return self.left(e),
                },
            }
        }
        if !whole.is_empty() {
            match list(&f, &whole) {
                Some(m) => out = out.or(Wide::If(m)),
                None => return self.left(e),
            }
        }
        if !texts.is_empty() {
            let written = match self.exact {
                // (`==`: a text of no character is no blank)
                true => (self.same_texts(eng, &f, &texts))
                    .map(|t| together(t.chunks(MAX_LISTED).map(|l| listing(&f, l)).collect(), false)),
                false => {
                    self.wider |= texts.iter().any(|t| t.trim_end().is_empty());
                    self.texts(eng, &f, &texts)
                }
            };
            match written {
                Some(w) => out = out.or(w),
                None => return self.left(e),
            }
        }
        out
    }

    /// The values of the one column of the table `e`, when no row changes it.
    fn listed(&mut self, eng: &mut Engine<'_, '_>, e: &Expr) -> Option<Vec<V>> {
        if let Expr::TableCtor { rows, .. } = e {
            return rows
                .iter()
                .map(|r| match r {
                    Expr::Tuple { items, .. } => match items.as_slice() {
                        [one] => self.constant(eng, one),
                        _ => None,
                    },
                    one => self.constant(eng, one),
                })
                .collect();
        }
        let mut reads = Vec::new();
        if !row_reads(eng, self.t, e, &mut reads, 0).ok()? || !reads.is_empty() || names_related(e, 0) {
            return None;
        }
        match eng.table_by_plan(e).ok()? {
            Tab::Tuples { cols, rows, .. } if cols.len() == 1 => {
                Some(rows.iter().filter_map(|r| r.first().cloned()).collect())
            }
            _ => None,
        }
    }

    /// A text the source holds is one of `values` for DAX: whatever the case, the trailing blanks and the
    /// characters beyond ASCII, or among those its source says it has.
    fn texts(&mut self, eng: &mut Engine<'_, '_>, f: &Field, values: &[String]) -> Option<Wide> {
        if values.len() > MAX_LISTED {
            return None;
        }
        // (as many as may be: what is written whole names each text)
        self.wider = true;
        let (s, model, table) = (eng.ctx.s, eng.model, self.table);
        let asks = |v: &[String]| {
            let v: Vec<String> = v.iter().map(|v| dq::m_text(v)).collect();
            format!(
                "List.Contains({{{}}}, Text.TrimEnd({}, \" \"), Comparer.OrdinalIgnoreCase)",
                v.join(", "),
                f.m
            )
        };
        let takes = *self.takes_any_case.entry(f.source.clone()).or_insert_with(|| {
            let one = vec![asks(&["a".into()])];
            !dq::those_taken(s, model, table, one, &mut |_| {}).is_empty()
        });
        // (a text of no character is a blank's equal, and null to some sources)
        let empty = if values.iter().any(|v| v.trim_end().is_empty()) {
            Wide::If(format!("({} = null)", f.m))
        } else {
            Wide::Never
        };
        if takes {
            let mut all: Vec<String> = Vec::new();
            for v in values {
                let twin = ascii_twin(v);
                for v in std::iter::once(v.clone()).chain(twin) {
                    if !all.contains(&v) {
                        all.push(v);
                    }
                }
            }
            return Some(empty.or(Wide::If(asks(&all))));
        }
        let same = self.same_texts(eng, f, values)?;
        if same.is_empty() {
            return Some(empty);
        }
        (same.len() <= MAX_LISTED).then(|| {
            empty.or(Wide::If(format!(
                "List.Contains({{{}}}, {})",
                same.join(", "),
                f.m
            )))
        })
    }

    /// The texts the source holds in `f` that DAX finds equal to one of `values`, as M writes them.
    fn same_texts(&mut self, eng: &Engine<'_, '_>, f: &Field, values: &[String]) -> Option<Vec<String>> {
        let (s, model) = (eng.ctx.s, eng.model);
        let storage = crate::datasrc::text_storage(model, true);
        let held = dq::texts(s, model, self.table, &f.source)?;
        let mut unsure = false;
        let mut is = |x: &&String| {
            let x = V::Text(storage.stored(x).into_owned());
            values.iter().any(|v| {
                equal_vals(&x, &V::Text(v.clone())).unwrap_or_else(|_| {
                    unsure = true;
                    true
                })
            })
        };
        let mut same = Vec::new();
        for x in held.iter() {
            if is(&x) {
                same.push(dq::m_text(x));
            }
        }
        self.wider |= unsure;
        Some(same)
    }

    /// The texts the source holds in `f` that a relationship matches with one of `values`, as M writes them: not all
    /// that DAX finds equal (`Key::related`).
    fn same_keys(&self, eng: &Engine<'_, '_>, f: &Field, values: &[String]) -> Option<Vec<String>> {
        let (s, model) = (eng.ctx.s, eng.model);
        let storage = crate::datasrc::text_storage(model, true);
        let keys = crate::datasrc::relationship_keys(model);
        let values: HashSet<_> = values.iter().map(|v| keys.equivalence_key(v)).collect();
        let held = dq::texts(s, model, self.table, &f.source)?;
        let same = |x: &&String| values.contains(&keys.equivalence_key(&storage.stored(x)));
        Some(held.iter().filter(same).map(|x| dq::m_text(x)).collect())
    }

    /// A condition that reads a row of one related table (`RELATED`): the keys of the rows of that table it
    /// holds for.
    fn other(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, want: bool) -> Wide {
        (self.through(eng, e, want))
            .or_else(|| self.by_values(eng, e, want))
            .unwrap_or_else(|| self.left(e))
    }

    /// A condition on one column of texts, whole numbers or days, whatever its functions and its order: the values its source
    /// holds are asked for, each judged here as the column of a row, and those it holds for are named.
    fn by_values(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, want: bool) -> Option<Wide> {
        let mut reads = Vec::new();
        if !row_reads(eng, self.t, e, &mut reads, 0).ok()? || names_related(e, 0) {
            return None;
        }
        let [one] = reads.as_slice() else {
            return None;
        };
        let name = eng.cols.get(*one)?.name.clone();
        let table = self.table;
        let c = table.columns.iter().find(|c| c.name.same_name(&name))?;
        let f = self.field_of(c)?;
        let (s, model) = (eng.ctx.s, eng.model);
        // each value as the model holds it, and as a condition names it
        let held: Vec<(V, String)> = match f.kind {
            Kind::Text => {
                let storage = crate::datasrc::text_storage(model, true);
                let texts = dq::texts(s, model, table, &f.source)?;
                (texts.iter())
                    .map(|x| (V::Text(storage.stored(x).into_owned()), dq::m_text(x)))
                    .collect()
            }
            Kind::Number { exact: true } | Kind::Day => {
                let keys = dq::values_of(s, model, table, c, MAX_JUDGED)?;
                (keys.iter())
                    .filter(|v| !matches!(v, CellValue::Null))
                    .map(|v| {
                        let n = whole_of(v)?;
                        // (as the model holds it, whatever its source does)
                        let held = match c.data_type {
                            DataType::Double => V::Num(n as f64),
                            DataType::Decimal => V::Cur(n.checked_mul(10_000)?),
                            _ => V::of_cell(v),
                        };
                        Some((held, literal(&f, n)?))
                    })
                    .collect::<Option<_>>()?
            }
            _ => return None,
        };
        let cols: Vec<TCol> = eng.value_cols(self.t).into_iter().map(TCol::of).collect();
        let at = cols.iter().position(|c| c.lin == Some(*one))?;
        // (the blank first, then each of them)
        let of: Vec<V> = (std::iter::once(V::Blank))
            .chain(held.iter().map(|(v, _)| v.clone()))
            .collect();
        let made = eng.values_in_by_plan(e, &cols, at, of).ok()?;
        let mut holds = (made.into_iter()).map(|v| Some(truth(&v.ok()?).ok()? == want));
        let blank = holds.next()??;
        let (mut kept, mut left) = (Vec::new(), Vec::new());
        for (_, m) in held {
            match holds.next()?? {
                true => kept.push(m),
                false => left.push(m),
            }
        }
        let lists = |v: &[String]| together(v.chunks(MAX_LISTED).map(|l| listing(&f, l)).collect(), false);
        if kept.len() <= most_keys().max(MAX_LISTED) {
            // (a value the source holds later is not judged: it is not kept)
            let null = Wide::If(format!("({} = null)", f.m));
            let is = lists(&kept);
            return Some(if blank { is.or(null) } else { is });
        }
        if self.exact || left.len() > most_keys() {
            return None;
        }
        self.wider = true;
        Some(match lists(&left) {
            Wide::If(m) => Wide::If(format!("(({m}) <> true)")),
            _ => Wide::Every,
        })
    }

    /// `f op x` of a number that is not whole at its source, or whose constant is not, kept by the source as here: where it
    /// holds no other number that the model may round to `x`.
    fn fraction(&mut self, eng: &Engine<'_, '_>, f: &Field, op: &str, x: f64) -> Option<Wide> {
        if !x.is_finite() || x.abs() >= MAX_EXACT {
            return None;
        }
        let near = match f.real {
            true => x.abs() * 1e-14,
            false => 0.000_1,
        };
        let m = &f.m;
        // (what a double is made of is told apart alike there and here)
        if !(f.real && f.double) {
            let (low, high) = (x - near, x + near);
            let band = format!("({m} > {low:?} and {m} < {high:?} and {m} <> {x:?})");
            if near > 0.0 && !dq::holds_no_row(eng.ctx.s, eng.model, self.table, &band)? {
                return None;
            }
        }
        Some(Wide::If(format!("({m} {op} {x:?})")))
    }

    /// `f op x` of a moment, `x` a whole day: where the source holds no moment that the model may round to it.
    fn moment(&mut self, eng: &Engine<'_, '_>, f: &Field, op: &str, x: f64) -> Option<Wide> {
        if x.fract() != 0.0 || x.abs() >= MAX_EXACT {
            return None;
        }
        #[allow(clippy::cast_possible_truncation)]
        let day = x as i64;
        let (at, before) = (literal(f, day)?, literal(f, day.checked_sub(1)?)?);
        let (last, first) = (
            before.strip_suffix("0, 0, 0)")?.to_string() + "23, 59, 59.999)",
            at.strip_suffix("0)")?.to_string() + "0.001)",
        );
        let m = &f.m;
        let band = format!("({m} > {last} and {m} < {first} and {m} <> {at})");
        dq::holds_no_row(eng.ctx.s, eng.model, self.table, &band)?
            .then(|| Wide::If(format!("({m} {op} {at})")))
    }

    fn through(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, want: bool) -> Option<Wide> {
        let mut to = None;
        let there = beyond(e, &mut to, 0)?;
        let to = eng.table_id(&to?)?;
        let rels = security_rels(eng);
        let mut ways = rels.iter().filter(|r| r.from_t == self.t && r.to_t == to);
        let r = ways.next()?;
        if ways.next().is_some() || !r.to_one {
            return None;
        }
        let mut m = kept_rows(eng, to, &there, Instant::now()).ok()?;
        let blank = blank_kept(eng, to, &there)? == want;
        if !want {
            m.iter_mut().for_each(|k| *k = !*k);
        }
        Some(self.related(eng, r, true, &(m, blank, blank)))
    }

    /// The rows of this table that go with those `kept` of the other end of `r` (`down`: its one side).
    fn related(&mut self, eng: &mut Engine<'_, '_>, r: &SecRel, down: bool, kept: &Kept) -> Wide {
        let (own, other) = if down { (r.from, r.to) } else { (r.to, r.from) };
        let name = |eng: &Engine<'_, '_>, c: usize| eng.cols.get(c).map(|i| i.name.clone());
        let what = format!("the keys of {}", eng.col_name(other));
        self.keys(eng, name(eng, own), other, r, down, kept)
            .unwrap_or_else(|| {
                self.unsent(what);
                Wide::Every
            })
    }

    fn keys(
        &mut self,
        eng: &mut Engine<'_, '_>,
        own: Option<String>,
        other: usize,
        r: &SecRel,
        down: bool,
        (mask, shown, reach): &Kept,
    ) -> Option<Wide> {
        let own = own?;
        let c = self.table.columns.iter().find(|c| c.name.same_name(&own))?;
        let f = self.field_of(c)?;
        let d = eng.col(other).ok()?;
        let held = super::codes_held(&d, Some(mask)).ok()?;
        // rows without a match are kept with the blank row
        let lone = match (r.one_to_one, down) {
            (true, _) => *shown,
            (false, true) => *reach && r.to_one,
            (false, false) => false,
        };
        let null = Wide::If(format!("({} = null)", f.m));
        let blank_key = held.first().copied().unwrap_or(false);
        let cells = d.values.cells().enumerate().skip(1);
        let of = |want: bool| {
            let held = &held;
            cells
                .clone()
                .filter(move |(i, _)| held.get(*i).copied().unwrap_or(false) == want)
                .map(|(_, v)| v.into_owned())
                .collect::<Vec<CellValue>>()
        };
        if lone {
            return Some(self.without(eng, &f, &of(false)));
        }
        let kept = of(true);
        // (a blank key goes with none, not with a blank one either: `Key::related`)
        self.wider |= blank_key && !self.exact;
        let mut out = match blank_key && !self.exact {
            true => null,
            false => Wide::Never,
        };
        if kept.is_empty() {
            return Some(out);
        }
        match f.kind {
            Kind::Text => {
                let texts: Option<Vec<String>> = kept
                    .into_iter()
                    .map(|v| match v {
                        CellValue::Text(t) => Some(t),
                        _ => None,
                    })
                    .collect();
                let texts = texts.filter(|t| t.len() <= most_keys())?;
                let mut lists = Vec::new();
                // (a key of no character is not a blank one: each as its source holds it, and nothing for a blank)
                if self.exact {
                    let same = self.same_keys(eng, &f, &texts)?;
                    lists.extend(same.chunks(MAX_LISTED).map(|l| listing(&f, l)));
                } else {
                    for some in texts.chunks(MAX_LISTED) {
                        lists.push(self.texts(eng, &f, some)?);
                    }
                }
                out = out.or(together(lists, false));
            }
            Kind::Number { .. } | Kind::Day | Kind::Moment => {
                let exact = matches!(f.kind, Kind::Number { exact: true } | Kind::Day);
                let ones = Some(&kept)
                    .filter(|k| exact && k.len() <= most_keys())
                    .and_then(|k| whole_all(k));
                let parts: Option<Vec<Wide>> = match ones {
                    Some(ones) => ones
                        .chunks(MAX_LISTED)
                        .map(|some| list(&f, some).map(Wide::If))
                        .collect(),
                    None => {
                        self.wider = true;
                        fewer(spans(kept.iter())?, MAX_RANGES)
                            .into_iter()
                            .map(|(a, b)| between(&f, a, b))
                            .collect()
                    }
                };
                out = out.or(together(parts?, false));
            }
            Kind::Logical => return None,
        }
        Some(out)
    }

    /// The rows whose key is none of `values` (as many of them as a condition says).
    fn without(&mut self, eng: &Engine<'_, '_>, f: &Field, values: &[CellValue]) -> Wide {
        let none = |list: String| Wide::If(format!("(({list}) <> true)"));
        let mut parts = Vec::new();
        match f.kind {
            Kind::Text => {
                let named = values.iter().filter_map(|v| match v {
                    CellValue::Text(t) => Some(t.clone()),
                    _ => None,
                });
                let named: Vec<String> = named.take(most_keys()).collect();
                // (another spelling of a key left out is left out too)
                let same = self.exact.then(|| self.same_keys(eng, f, &named)).flatten();
                self.wider |= same.is_none();
                let texts = same.unwrap_or_else(|| named.iter().map(|t| dq::m_text(t)).collect());
                for some in texts.chunks(MAX_LISTED) {
                    parts.push(none(format!("List.Contains({{{}}}, {})", some.join(", "), f.m)));
                }
            }
            Kind::Number { .. } | Kind::Day | Kind::Moment => {
                let whole: Vec<i64> = values.iter().filter_map(whole_of).take(most_keys()).collect();
                parts.extend(
                    whole
                        .chunks(MAX_LISTED)
                        .filter_map(|some| list(f, some).map(none)),
                );
            }
            Kind::Logical => {}
        }
        self.wider |= !matches!(f.kind, Kind::Text | Kind::Number { exact: true } | Kind::Day)
            || values
                .iter()
                .any(|v| f.kind != Kind::Text && whole_of(v).is_none());
        if values.len() > most_keys() || parts.is_empty() && !values.is_empty() {
            self.unsent(format!("some of the {} keys left out", values.len()));
        }
        together(parts, true)
    }
}

/// The value of `e` when no row of the table `t` changes it.
fn constant(eng: &mut Engine<'_, '_>, t: TabId, e: &Expr) -> Option<V> {
    let mut reads = Vec::new();
    if !row_reads(eng, t, e, &mut reads, 0).ok()? || !reads.is_empty() || names_related(e, 0) {
        return None;
    }
    let (fc, env) = (FCtx::default(), Env::new());
    eng.value_once(e, &no_row(&fc, &env)).ok()
}

fn names_lookup(e: &Expr, depth: usize) -> bool {
    depth <= MAX_DEPTH.saturating_mul(4)
        && (matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("LOOKUPVALUE"))
            || (parts(e).into_iter()).any(|p| names_lookup(p, depth.saturating_add(1))))
}

/// `e`, a filter of the rows of `t`, with each `LOOKUPVALUE` in `t` itself by what no row changes as the value it finds:
/// the caller's own row of a table of employees. It reads the whole table whatever row it stands in, so that one value is
/// every row's; the source is asked for the rows that hold what is looked for. `None`: too deep.
fn found_first(eng: &mut Engine<'_, '_>, t: TabId, table: &Table, e: &Expr, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    let e = rebuilt(e, &mut |x| found_first(eng, t, table, x, depth.saturating_add(1)))?;
    Some(looked_up(eng, t, table, &e).unwrap_or(e))
}

/// The value of `e`, a `LOOKUPVALUE` in `t`, from the rows of its source that hold what it looks for.
fn looked_up(eng: &mut Engine<'_, '_>, t: TabId, table: &Table, e: &Expr) -> Option<Expr> {
    let Expr::Call { name, args, span, .. } = e else {
        return None;
    };
    if !name.eq_ignore_ascii_case("LOOKUPVALUE") {
        return None;
    }
    let args: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let (result, pairs) = args.split_first()?;
    let (pairs, other) = pairs.as_chunks::<2>();
    if pairs.is_empty() || other.iter().any(|x| constant(eng, t, x).is_none()) {
        return None;
    }
    let s = eng.ctx.s;
    let types = dq::schema(s, eng.model, table)?;
    let mut writer = Writer::of(table, t, &types);
    let mut read = vec![column_of(&writer, result)?];
    let mut conds = Vec::with_capacity(pairs.len());
    for [column, value] in pairs {
        read.push(column_of(&writer, column)?);
        constant(eng, t, value)?;
        let same = Expr::Binary {
            op: "=".into(),
            lhs: Box::new((*column).clone()),
            rhs: Box::new((*value).clone()),
            span: *span,
        };
        // (as many rows as may be: which of them it finds is told here)
        match writer.wide(eng, &same, true, 0) {
            Wide::If(m) => conds.push(m),
            Wide::Never => conds.push(writer.never()),
            Wide::Every => {}
        }
    }
    let conds = dq::those_taken(s, eng.model, table, conds, &mut |_| {});
    if conds.is_empty() {
        return None;
    }
    let (rows, ..) = dq::under_roles(s, eng.model, table, &conds, &[], Some(&read)).ok()??;
    let mut iso = dq::isolated(eng.ctx.st);
    iso.literal
        .insert(table.name.to_lowercase(), (literal_key(table), Ok(rows)));
    iso.row_filters = true;
    let mut ctx = super::super::super::Ctx {
        s,
        st: &mut iso,
        model: eng.ctx.model,
        limits: eng.ctx.limits,
    };
    let mut alone = Engine::new(&mut ctx);
    let (fc, env) = (FCtx::default(), Env::new());
    let v = alone.value_once(e, &no_row(&fc, &env)).ok()?;
    let whole = |n: i64| Expr::Number {
        text: n.unsigned_abs().to_string(),
        span: *span,
    };
    let minus = |x: Expr| Expr::Unary {
        op: "-".into(),
        operand: Box::new(x),
        span: *span,
    };
    Some(match v {
        V::Text(value) => Expr::Str { value, span: *span },
        V::Bool(value) => Expr::Bool { value, span: *span },
        V::Whole(n) if n < 0 => minus(whole(n)),
        V::Whole(n) => whole(n),
        #[allow(clippy::cast_possible_truncation)]
        V::Num(x) if x.fract() == 0.0 && x.abs() <= MAX_EXACT => match x < 0.0 {
            true => minus(whole(x as i64)),
            false => whole(x as i64),
        },
        V::Date(serial) => Expr::Date {
            text: String::new(),
            serial,
            span: *span,
        },
        V::Blank => Expr::Call {
            name: "BLANK".into(),
            name_span: *span,
            args: Vec::new(),
            span: *span,
        },
        _ => return None,
    })
}

/// The name of the column `e` names of the table of `w`, which its source holds.
fn column_of(w: &Writer<'_>, e: &Expr) -> Option<String> {
    let f = w.field(e)?;
    let c = w
        .table
        .columns
        .iter()
        .find(|c| c.expression.is_none() && c.source_column.as_deref().unwrap_or(&c.name) == f.source)?;
    Some(c.name.clone())
}

/// `e` with its functions that no row of `t` changes as their values.
fn settled(eng: &mut Engine<'_, '_>, t: TabId, e: &Expr, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    let span = e.span();
    if let Expr::Call { .. } = e
        && let Some(v) = constant(eng, t, e)
    {
        let number = |x: f64| Expr::Number {
            text: format!("{x:?}"),
            span,
        };
        return Some(match v {
            V::Text(value) => Expr::Str { value, span },
            V::Bool(value) => Expr::Bool { value, span },
            V::Num(x) if x.is_finite() && x >= 0.0 => number(x),
            V::Date(serial) => Expr::Date {
                text: String::new(),
                serial,
                span,
            },
            V::Blank => Expr::Call {
                name: "BLANK".into(),
                name_span: span,
                args: Vec::new(),
                span,
            },
            _ => e.clone(),
        });
    }
    rebuilt(e, &mut |x| settled(eng, t, x, depth.saturating_add(1)))
}

/// `[#"name"]`.
fn field(source: &str) -> String {
    format!("[#{}]", dq::m_text(source))
}

fn no_row<'e>(fc: &'e FCtx, env: &'e Env) -> Scope<'e> {
    Scope { fc, rc: &[], env }
}

/// The comparison that says of `b` and `a` what `op` does of `a` and `b`.
fn other_way(op: &str) -> &str {
    match op {
        "<" => ">",
        "<=" => ">=",
        ">" => "<",
        ">=" => "<=",
        o => o,
    }
}

/// The comparison that holds where `op` does not (`<>=`: the contrary of `==`).
fn contrary(op: &str) -> Option<&'static str> {
    Some(match op {
        "=" => "<>",
        "==" => "<>=",
        "<>" => "=",
        "<" => ">=",
        "<=" => ">",
        ">" => "<=",
        ">=" => "<",
        _ => return None,
    })
}

fn logical(m: &str, want: bool) -> Wide {
    Wide::If(if want {
        format!("({m} = true)")
    } else {
        format!("({m} = false or {m} = null)")
    })
}

/// Whether `e`, a value of a row of `t`, looks a value up in `t` or in a table its rows filter: the value is then
/// that of the rows the row leaves, not one for every row.
fn looks_beside(eng: &Engine<'_, '_>, t: TabId, e: &Expr, depth: usize) -> bool {
    if depth > MAX_DEPTH.saturating_mul(4) {
        return true;
    }
    if let Expr::Call { name, args, .. } = e
        && name.eq_ignore_ascii_case("LOOKUPVALUE")
    {
        let Some(Some(Expr::Column { table: Some(of), .. })) = args.first() else {
            return true;
        };
        let mut near = vec![t];
        let mut at = 0usize;
        while let Some(x) = near.get(at).copied() {
            at = at.saturating_add(1);
            for r in &eng.rels {
                // (a filter goes from the one side to the many, and back where the relationship says both)
                let back = r.dir != Dir::Single || r.from_one || !r.to_one;
                for (a, b, goes) in [(r.to_t, r.from_t, true), (r.from_t, r.to_t, back)] {
                    if goes && a == x && !near.contains(&b) {
                        near.push(b);
                    }
                }
            }
        }
        if eng.table_id(of).is_none_or(|of| near.contains(&of)) {
            return true;
        }
    }
    parts(e)
        .into_iter()
        .any(|p| looks_beside(eng, t, p, depth.saturating_add(1)))
}

/// Whether `e` reads a column of a related row.
fn names_related(e: &Expr, depth: usize) -> bool {
    depth > MAX_DEPTH.saturating_mul(4)
        || matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("RELATED"))
        || parts(e)
            .into_iter()
            .any(|p| names_related(p, depth.saturating_add(1)))
}

/// `e`, a value of a row, as a value of a row of the table `to` that its `RELATED` read: `None` when it
/// reads another column, or two tables.
fn beyond(e: &Expr, to: &mut Option<String>, depth: usize) -> Option<Expr> {
    if depth > MAX_DEPTH {
        return None;
    }
    match e {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => {
            let [Some(c @ Expr::Column { table: Some(t), .. })] = args.as_slice() else {
                return None;
            };
            let same = to.get_or_insert_with(|| t.clone()).eq_ignore_ascii_case(t);
            same.then(|| c.clone())
        }
        Expr::Column { .. } | Expr::Name { .. } | Expr::Var { .. } | Expr::Chain { .. } => None,
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            let own = matches!(up.as_str(), "USERPRINCIPALNAME" | "USERNAME" | "CUSTOMDATA");
            (own || super::pure_function(&up, args.len()))
                .then(|| rebuilt(e, &mut |x| beyond(x, to, depth.saturating_add(1))))?
        }
        _ => rebuilt(e, &mut |x| beyond(x, to, depth.saturating_add(1))),
    }
}

/// The whole number or day `x` as M writes it.
fn literal(f: &Field, x: i64) -> Option<String> {
    if x.unsigned_abs() > MAX_EXACT as u64 {
        return None;
    }
    if matches!(f.kind, Kind::Number { .. }) {
        return Some(x.to_string());
    }
    let (y, m, d) = bicraft_locale::calendar::civil_from_serial(x);
    (1..=9999).contains(&y).then(|| match f.kind {
        Kind::Day => format!("#date({y}, {m}, {d})"),
        _ => format!("#datetime({y}, {m}, {d}, 0, 0, 0)"),
    })
}

/// The non-blank values of `f` that may be `op` `x` in the model: the source's own value may differ by less
/// than one where it is not whole. `None`: `x` cannot be sent.
fn number(f: &Field, op: &str, x: f64) -> Option<Wide> {
    if !x.is_finite() || x.abs() >= MAX_EXACT {
        return None;
    }
    let exact = matches!(f.kind, Kind::Number { exact: true } | Kind::Day);
    let whole = x.fract() == 0.0;
    #[allow(clippy::cast_possible_truncation)]
    let (low, high) = (x.floor() as i64, x.ceil() as i64);
    let m = &f.m;
    let above = |op: &str, n: i64| Some(format!("{m} {op} {}", literal(f, n)?));
    let up = match (whole, exact) {
        (true, true) => above(">=", low)?,
        (true, false) => above(">", low.saturating_sub(1))?,
        (false, _) => above(">", low)?,
    };
    let down = match (whole, exact) {
        (true, true) => above("<=", high)?,
        (true, false) => above("<", high.saturating_add(1))?,
        (false, _) => above("<", high)?,
    };
    Some(match op {
        "=" if whole && exact => Wide::If(format!("({})", above("=", low)?)),
        "=" if exact => Wide::Never,
        "=" => Wide::If(format!("({up} and {down})")),
        "<>" if whole => Wide::If(format!("({})", above("<>", low)?)),
        "<>" => Wide::Every,
        ">" if whole => Wide::If(format!("({})", above(">", low)?)),
        ">" | ">=" => Wide::If(format!("({up})")),
        "<" if whole => Wide::If(format!("({})", above("<", high)?)),
        "<" | "<=" => Wide::If(format!("({down})")),
        _ => return None,
    })
}

/// The rows whose `f` is one of `texts`, written in M.
fn listing(f: &Field, texts: &[String]) -> Wide {
    Wide::If(format!("List.Contains({{{}}}, {})", texts.join(", "), f.m))
}

/// `List.Contains({…}, [column])`.
fn list(f: &Field, values: &[i64]) -> Option<String> {
    let v: Vec<String> = values.iter().map(|x| literal(f, *x)).collect::<Option<_>>()?;
    Some(format!("List.Contains({{{}}}, {})", v.join(", "), f.m))
}

/// The values from `a` to `b`, and those the source holds that the model rounds into them.
fn between(f: &Field, a: i64, b: i64) -> Option<Wide> {
    Some(number(f, ">=", a as f64)?.and(number(f, "<=", b as f64)?))
}

/// A number or a date as a double.
fn as_number(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Int(n) => (n.unsigned_abs() < MAX_EXACT as u64).then_some(*n as f64),
        CellValue::Real(x) | CellValue::DateTime(x) => (x.abs() < MAX_EXACT).then_some(*x),
        CellValue::Decimal(n) => Some(*n as f64 / 10_000.0),
        _ => None,
    }
}

fn whole_of(v: &CellValue) -> Option<i64> {
    #[allow(clippy::cast_possible_truncation)]
    as_number(v).filter(|x| x.fract() == 0.0).map(|x| x as i64)
}

fn whole_all(v: &[CellValue]) -> Option<Vec<i64>> {
    v.iter().map(whole_of).collect()
}

/// The runs of whole numbers that hold `values`, in order; `None` when one is no number that can be sent.
fn spans<'v>(values: impl Iterator<Item = &'v CellValue>) -> Option<Vec<(i64, i64)>> {
    let mut out = Vec::new();
    for v in values {
        let x = as_number(v)?;
        #[allow(clippy::cast_possible_truncation)]
        out.push((x.floor() as i64, x.ceil() as i64));
    }
    out.sort_unstable();
    Some(joined(out))
}

/// `spans`, in order, those that touch as one.
fn joined(spans: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (a, b) in spans {
        match out.last_mut() {
            Some((_, end)) if a <= end.saturating_add(1) => *end = (*end).max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// At most `most` spans that hold those of `spans`: the closest ones as one.
fn fewer(spans: Vec<(i64, i64)>, most: usize) -> Vec<(i64, i64)> {
    if spans.len() <= most {
        return spans;
    }
    let mut gaps: Vec<(i64, usize)> = spans
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| match w {
            [(_, a), (b, _)] => Some((b.saturating_sub(*a), i)),
            _ => None,
        })
        .collect();
    gaps.sort_unstable_by(|a, b| b.cmp(a));
    let apart: HashSet<usize> = gaps
        .into_iter()
        .take(most.saturating_sub(1))
        .map(|(_, i)| i)
        .collect();
    let mut out: Vec<(i64, i64)> = Vec::with_capacity(most);
    let mut open = false;
    for (i, (a, b)) in spans.into_iter().enumerate() {
        match out.last_mut().filter(|_| open) {
            Some((_, end)) => *end = b,
            None => out.push((a, b)),
        }
        open = !apart.contains(&i);
    }
    out
}

/// The text of printable ASCII characters that DAX finds equal to `v`, when `v` has others and there is
/// one (`straße`: `strasse`).
fn ascii_twin(v: &str) -> Option<String> {
    let printable = |c: char| (' '..='~').contains(&c);
    if v.chars().all(printable) {
        return None;
    }
    let same = |a: &str, b: &str| equal_vals(&V::Text(a.into()), &V::Text(b.into())).unwrap_or(false);
    let mut out = String::new();
    for c in v.chars() {
        if printable(c) {
            out.push(c);
            continue;
        }
        let one = c.to_string();
        // between two letters: a character that counts for nothing is seen there
        let is = |s: &str| same(&format!("a{one}b"), &format!("a{s}b"));
        let letters = || (b' '..=b'~').map(char::from);
        let found = if is("") {
            Some(String::new())
        } else {
            letters()
                .map(String::from)
                .find(|s| is(s))
                .or_else(|| {
                    let small = || (b'a'..=b'z').map(char::from);
                    small()
                        .flat_map(|a| small().map(move |b| format!("{a}{b}")))
                        .find(|s| is(s))
                })
                .or_else(|| ["ffi", "ffl"].into_iter().find(|s| is(s)).map(str::to_string))
        };
        out.push_str(&found?);
    }
    Some(out)
}

/// `data` with, after its rows, as many as the longest of `keys` (by lower-cased column) has values: each
/// holds one of each, and nothing in the other columns.
pub(in crate::preview) fn with_keys(
    model: &bicraft_model::SemanticModel,
    data: &LiteralTable,
    keys: &HashMap<String, Vec<CellValue>>,
) -> Option<LiteralTable> {
    let more = keys.values().map(Vec::len).max().unwrap_or(0);
    let rows = data.rows.checked_add(more)?;
    let mut columns = HashMap::new();
    for (name, c) in &data.columns {
        let made = match keys.get(name) {
            Some(v) => {
                let last = v.last()?;
                let code = |i: usize| c.values.cell(c.codes.get(i).unwrap_or(0) as usize).into_owned();
                let own = (0..data.rows).map(code);
                let added = (0..more).map(|i| v.get(i).unwrap_or(last).clone());
                let all: Vec<CellValue> = own.chain(added).collect();
                ColData::from_stored(crate::datasrc::stored_values(model, true, &all)).ok()?
            }
            None => {
                let mut codes: Vec<u32> = (0..data.rows).map(|i| c.codes.get(i).unwrap_or(0)).collect();
                codes.resize(rows, 0);
                ColData {
                    codes: Codes::Plain(codes),
                    values: c.values.clone(),
                    derived: Derived::default(),
                }
            }
        };
        columns.insert(name.clone(), Arc::new(made.into_loaded()));
    }
    // (a key the answer has no column for)
    keys.keys()
        .all(|k| columns.contains_key(k))
        .then(|| LiteralTable::of(rows, columns))
}

/// Whether some table of the session may be read with the roles' conditions.
pub(in crate::preview) fn may(s: &crate::Session, model: &bicraft_model::SemanticModel) -> bool {
    !s.direct_query.allow.is_empty()
        && model.roles.iter().flat_map(|r| &r.table_permissions).any(|tp| {
            model_table(model, &tp.table).is_some()
                && tp
                    .filter_expression
                    .as_deref()
                    .is_some_and(|f| !f.trim().is_empty())
        })
}

#[cfg(test)]
#[path = "preview_eval_rls_source_tests.rs"]
mod tests;
