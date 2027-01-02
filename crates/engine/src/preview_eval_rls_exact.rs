//! The roles' row filters as conditions that hold for the rows they keep and for no other, for the questions a
//! DirectQuery source answers by groups (`preview_rls_groups.rs`).
//!
//! [`super::cut`] asks a source for more rows than the roles keep and filters them here; a sum of rows a role
//! hides cannot be taken back, so what is written here is the filter itself or nothing ([`of`]):
//!
//! - each condition is written by the same [`Writer`], which says whether it kept more than its filter
//!   ([`Writer::wider`]). A text is then named as each of its spellings the source holds;
//! - a table that filters others is read, its rows filtered here, and its own condition is, where the filter could
//!   not be written, the keys of the rows kept;
//! - a filter that goes back from the many side (security in both directions) is the distinct keys of the rows
//!   its condition holds for, grouped by the source;
//! - nothing is written where a filter reaches a table two ways, where a table it restricts is not read from
//!   a source or has calculated columns, or where a relationship into it is one-to-one or carries no security.
//!
//! Role: filter rows (direct-query)

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_model::{Column, Role, SemanticModel, Table};
use bicraft_scan::RowSet;
use bicraft_vertipaq::CellValue;

use super::super::super::super::store::{literal_key, model_table};
use super::super::super::{Engine, TabId};
use super::{
    Kept, Kind, MAX_LISTED, Planner, SecRel, Spread, Wide, Writer, alone, blank_kept, blank_stays, dq, list,
    live_tables, most_keys, named, together, whole_all, whole_of,
};

#[path = "preview_eval_rls_measures.rs"]
mod measures;

/// Why the rows are read: a filter that no condition of the source's says whole.
const PART: &str = "a filter of the roles is not a condition the source tells exactly as DAX does";
/// Why: more than the relationships' own way.
const WAYS: &str = "the filters of the roles reach a table two ways, or by a relationship that is one-to-one, that several \
                    of them cross on keys held twice, or that carries no security";
/// Why: rows the source does not hold.
const TABLES: &str = "the roles restrict a table read from a source that has calculated columns, or that a filter reads \
                      elsewhere than in its own row";
/// Why: the roles, or the tables, are not known.
const UNKNOWN: &str = "the filters of the roles could not be worked out from the sources";

/// What the roles keep, written whole.
#[derive(Debug, Default)]
pub(in crate::preview) struct Exact {
    /// By lower-cased table every role restricts: the condition, in M, its rows meet (`None`: every row).
    pub conds: HashMap<String, Option<String>>,
    /// Those of them that show their blank row, where the data has one.
    pub blank: HashSet<String>,
    /// By lower-cased name, the tables every role restricts whose rows are stored here, and those the roles keep.
    pub here: HashMap<String, RowSet>,
    /// The aggregation tables, lower-cased, that hold sums of the rows the roles keep and of no other: each filter that reaches the
    /// table they summarize reaches them by the keys of the same table.
    pub alike: HashSet<String>,
    /// Several roles, one of which keeps a blank row: which rows go with it is not the relationships' alone.
    pub several: bool,
}

/// What `roles` keep; `Err`: why some of it cannot be written.
pub(in crate::preview) fn of(
    ctx: &mut super::super::super::super::Ctx<'_>,
    roles: &[&Role],
) -> Result<Exact, &'static str> {
    let live = live_tables(ctx);
    let open = |r: &&Role| {
        r.model_permission
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("administrator"))
    };
    if live.is_empty() || roles.is_empty() || roles.iter().any(open) {
        return Err(UNKNOWN);
    }
    // (a condition on a measure as the keys it keeps)
    let listed = measures::written(ctx, roles);
    let listed: Option<Vec<&Role>> = listed.as_ref().map(|r| r.iter().collect());
    let roles = listed.as_deref().unwrap_or(roles);
    ctx.st.dq_columns = needed(ctx.model, roles, &live);
    let mut eng = Engine::new(ctx);
    eng.max_time = super::super::MAX_TOTAL;
    eng.max_work = u64::MAX;
    eng.by_keys = true;
    let live = named(&eng, live);
    let mut p = Planner::of(&mut eng, roles, live).ok_or(UNKNOWN)?;
    let asked = restricted(&mut eng, &p)?;
    for f in &mut p.spreads {
        if let Some(e) = super::settled(&mut eng, f.origin, &f.expr, 0) {
            f.settled = e;
        }
    }
    let wanted = p.keys_wanted(&mut eng);
    let alike = alike(&mut eng, &p);
    let mut w = Whole {
        p,
        wanted,
        conds: HashMap::new(),
        back: HashMap::new(),
        out: Exact {
            alike,
            ..Exact::default()
        },
    };
    w.run(&mut eng, asked)?;
    // (a column that was thought of no use was asked for, or the caller left)
    // (nor is what was worked out of codes that could not be held)
    let refused = super::super::super::super::store::unpack_refused().is_some();
    match refused || eng.ctx.st.dq_short || eng.ctx.s.is_cancelled() {
        true => Err(UNKNOWN),
        false => Ok(w.out),
    }
}

/// The columns the filters and the relationships read of each of the tables `live`, where that leaves some out.
fn needed(model: &SemanticModel, roles: &[&Role], live: &[&Table]) -> HashMap<String, Vec<String>> {
    let filters: Vec<String> = roles
        .iter()
        .flat_map(|r| &r.table_permissions)
        .filter_map(|p| p.filter_expression.as_deref())
        .map(str::to_lowercase)
        .collect();
    let mut out = HashMap::new();
    for t in live
        .iter()
        .filter(|t| t.columns.iter().all(|c| c.expression.is_none()))
    {
        let of = |table: &str, c: &str, name: &str| {
            table.eq_ignore_ascii_case(&t.name) && c.eq_ignore_ascii_case(name)
        };
        let reads = |c: &&Column| {
            let name = format!("[{}]", c.name.to_lowercase());
            filters.iter().any(|f| f.contains(&name))
                || model.relationships.iter().any(|r| {
                    of(&r.from_table, &r.from_column, &c.name) || of(&r.to_table, &r.to_column, &c.name)
                })
        };
        let mut columns: Vec<String> = t.columns.iter().filter(reads).map(|c| c.name.clone()).collect();
        if columns.is_empty() {
            columns.extend(t.columns.first().map(|c| c.name.clone()));
        }
        if columns.len() < t.columns.len() {
            out.insert(t.name.to_lowercase(), columns);
        }
    }
    out
}

/// The tables every role restricts; `Err` when a condition on one of them would not say all.
fn restricted<'m>(
    eng: &mut Engine<'_, 'm>,
    p: &Planner<'m>,
) -> Result<Vec<(TabId, &'m Table)>, &'static str> {
    let mut out = Vec::new();
    if p.spreads.iter().any(|f| !one_way(&p.rels, f)) {
        return Err(WAYS);
    }
    for table in &eng.model.tables {
        let t = eng.table_id(&table.name).ok_or(UNKNOWN)?;
        let of = |f: &&Spread| f.origin == t || f.from.contains_key(&t);
        let by: Vec<usize> = p.spreads.iter().filter(of).map(|f| f.role).collect();
        let roles: HashSet<usize> = by.iter().copied().collect();
        if roles.len() < p.roles {
            continue;
        }
        let live = p.live.iter().any(|(x, _)| *x == t);
        if !live && !stored_whole(eng, table) {
            return Err(TABLES);
        }
        if live && (p.whole.contains(&t) || table.columns.iter().any(|c| c.expression.is_some())) {
            return Err(TABLES);
        }
        for r in &eng.model.relationships {
            let is = |name: &str| name.eq_ignore_ascii_case(&table.name);
            let one = |c: Option<&str>, no: bool| c.map_or(no, |c| c.eq_ignore_ascii_case("one"));
            if !is(&r.from_table) && !is(&r.to_table) {
                continue;
            }
            // (each side of a one-to-one filters the other, blank rows included)
            if one(r.from_cardinality.as_deref(), false) && one(r.to_cardinality.as_deref(), true) {
                return Err(WAYS);
            }
            if !is(&r.to_table) || !r.is_active {
                continue;
            }
            let none = r.extra.get("securityFilteringBehavior").and_then(|b| b.as_str());
            // (rows of a hidden member; and a key of several rows, each kept by another filter)
            if none.is_some_and(|b| b.eq_ignore_ascii_case("none"))
                || !one(r.to_cardinality.as_deref(), true) && by.len() > roles.len()
            {
                return Err(WAYS);
            }
        }
        out.push((t, table));
    }
    Ok(out)
}

/// Whether every row of `t` is stored here: an imported table, or one that is read from its source too (Dual).
fn stored_whole(eng: &Engine<'_, '_>, t: &Table) -> bool {
    matches!(crate::storage_mode::table_mode(eng.model, t), "import" | "dual")
}

/// The aggregation tables of the model whose rows sum the rows the roles keep ([`Exact::alike`]).
fn alike(eng: &mut Engine<'_, '_>, p: &Planner<'_>) -> HashSet<String> {
    let mut out = HashSet::new();
    for t in &eng.model.tables {
        let maps = t.columns.iter().filter_map(|c| {
            let map = c
                .extra
                .get("alternateOf")
                .and_then(crate::user_aggs::mapping_of)?;
            Some((c.name.as_str(), map))
        });
        let maps: Vec<_> = maps.collect();
        let Some(own) = eng.table_id(&t.name).filter(|_| !maps.is_empty()) else {
            continue;
        };
        let details: Option<HashSet<TabId>> = maps.iter().map(|(_, m)| eng.table_id(&m.base_table)).collect();
        let same = |eng: &mut Engine<'_, '_>, f: &Spread, detail: TabId| {
            let reaches = |t: TabId| f.origin == t || f.from.contains_key(&t);
            if !reaches(own) && !reaches(detail) {
                return Some(true);
            }
            // by the keys of one table, that of the aggregation table being the group of the detail's
            let (a, b) = (f.from.get(&own)?, f.from.get(&detail)?);
            let (x, y) = (p.rels.get(a.0)?, p.rels.get(b.0)?);
            let name = |c: usize| eng.cols.get(c).map(|c| c.name.clone());
            let (key, of) = (name(x.from)?, name(y.from)?);
            let grouped = maps.iter().any(|(c, m)| {
                c.eq_ignore_ascii_case(&key)
                    && m.summarization == "groupBy"
                    && eng.table_id(&m.base_table) == Some(detail)
                    && m.base_column
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(&of))
            });
            if !(a.1 && b.1 && a.2 == b.2 && x.to == y.to && grouped) {
                return None;
            }
            // (the rows without a match go with a blank row in one and with none in the other, unless the filter drops it)
            Some(x.to_one == y.to_one || blank_kept(eng, f.origin, &f.settled) == Some(false))
        };
        let details = details.unwrap_or_default();
        let every = (p.spreads.iter()).all(|f| details.iter().all(|d| same(eng, f, *d) == Some(true)));
        if !details.is_empty() && every {
            out.insert(t.name.to_lowercase());
        }
    }
    out
}

/// Whether the filter `f` reaches each table one way only.
fn one_way(rels: &[SecRel], f: &Spread) -> bool {
    rels.iter().enumerate().all(|(i, r)| {
        let ways = [(r.to_t, true, r.from_t), (r.from_t, false, r.to_t)];
        let goes = |down: bool| down || r.both || r.one_to_one;
        ways.iter()
            .filter(|(_, down, _)| goes(*down))
            .all(|(src, down, dst)| {
                let reached = *src == f.origin || f.from.contains_key(src);
                // (never back into its own table, nor by the relationship it came by)
                let back = f.from.get(src).is_some_and(|(rel, ..)| *rel == i);
                !reached || *dst == f.origin || back || f.from.get(dst) == Some(&(i, *down, *src))
            })
    })
}

/// A filter that came back from the many side: the keys it keeps, and whether some row has none of them.
struct Back {
    keys: HashSet<i64>,
    lone: bool,
}

struct Whole<'m> {
    p: Planner<'m>,
    /// The key columns whose values in the rows no role keeps matter.
    wanted: HashSet<usize>,
    /// The condition of each filter on each table it was written whole for.
    conds: HashMap<(usize, TabId), Wide>,
    back: HashMap<(usize, TabId), Back>,
    out: Exact,
}

impl<'m> Whole<'m> {
    fn run(
        &mut self,
        eng: &mut Engine<'_, '_>,
        mut asked: Vec<(TabId, &'m Table)>,
    ) -> Result<(), &'static str> {
        while !asked.is_empty() {
            let waits = |t: TabId| {
                let mut from = self.p.spreads.iter().filter_map(|f| f.from.get(&t));
                from.any(|(_, _, src)| asked.iter().any(|(x, _)| x == src))
            };
            let next = asked.iter().position(|(t, _)| !waits(*t)).ok_or(WAYS)?;
            let (t, table) = asked.swap_remove(next);
            self.write(eng, t, table).ok_or(PART)?;
        }
        Ok(())
    }

    /// Writes what the roles keep of `t`.
    fn write(&mut self, eng: &mut Engine<'_, '_>, t: TabId, table: &'m Table) -> Option<()> {
        let s = eng.ctx.s;
        if !self.p.live.iter().any(|(x, _)| *x == t) {
            return self.write_stored(eng, t, table);
        }
        // (a filter that goes back takes the keys its source groups)
        let filters = self
            .p
            .spreads
            .iter()
            .any(|f| f.from.values().any(|(_, down, src)| *down && *src == t));
        // (a table read is asked for by whatever its source finds first: its keys then name the rows)
        let (mut cond, mut wider) = self.conditions(eng, t, table, !filters)?;
        if filters {
            self.read(eng, t, table, cond.as_deref())?;
        }
        let kept = match filters {
            true => Some(self.kept(eng, t)?),
            false => None,
        };
        // (what is written whole brings no row that its filters, evaluated here, leave out)
        if let Some(kept) = kept.as_deref().filter(|_| !wider) {
            let own = self.p.own.get(&t).copied().unwrap_or(kept.len());
            if kept.iter().take(own).any(|k| !k) {
                return None;
            }
        }
        if let Some(kept) = kept.filter(|_| wider) {
            match self.by_keys(eng, t, table, &kept) {
                Some(keys) => (cond, wider) = (Some(keys), false),
                None => (cond, wider) = self.conditions(eng, t, table, true)?,
            }
        }
        if wider
            || cond
                .as_deref()
                .is_some_and(|c| !dq::takes_exactly(s, eng.model, table, c))
        {
            return None;
        }
        self.note_blank(eng, t, table)?;
        self.out.conds.insert(table.name.to_lowercase(), cond);
        Some(())
    }

    /// Notes whether the blank row of `t` is shown; `None`: not known for want of memory or of time.
    fn note_blank(&mut self, eng: &mut Engine<'_, '_>, t: TabId, table: &Table) -> Option<()> {
        for f in &self.p.spreads {
            blank_stays(eng, f.origin, &f.settled, self.p.start).ok()?;
        }
        let shown: Vec<bool> = (0..self.p.spreads.len())
            .filter_map(|i| self.shows_blank(eng, i, t))
            .collect();
        if self.p.roles > 1 {
            self.out.several |= shown.contains(&true);
        } else if !shown.contains(&false) {
            self.out.blank.insert(table.name.to_lowercase());
        }
        Some(())
    }

    /// What the roles keep of `t`, whose rows are stored here: these rows, and where it is read from its source too their
    /// condition.
    fn write_stored(&mut self, eng: &mut Engine<'_, '_>, t: TabId, table: &'m Table) -> Option<()> {
        let s = eng.ctx.s;
        let kept = self.kept(eng, t)?;
        let lower = table.name.to_lowercase();
        if crate::storage_mode::table_mode(eng.model, table) != "import"
            && crate::direct_query::runnable(s, table).is_ok()
        {
            let cond = match self.conditions(eng, t, table, true)? {
                (cond, false) => cond,
                (_, true) => Some(self.by_keys(eng, t, table, &kept)?),
            };
            if (cond.as_deref()).is_some_and(|c| !dq::takes_exactly(s, eng.model, table, c)) {
                return None;
            }
            self.out.conds.insert(lower.clone(), cond);
        }
        self.note_blank(eng, t, table)?;
        self.out.here.insert(lower, RowSet::of_mask(&kept));
        Some(())
    }

    /// The condition on the rows of `t`, and whether it may keep others than the roles do.
    fn conditions(
        &mut self,
        eng: &mut Engine<'_, '_>,
        t: TabId,
        table: &'m Table,
        exact: bool,
    ) -> Option<(Option<String>, bool)> {
        let types = dq::schema(eng.ctx.s, eng.model, table)?;
        let mut writer = Writer::of(table, t, &types);
        writer.exact = exact;
        let mut wider = false;
        let mut roles = Vec::with_capacity(self.p.roles);
        for role in 0..self.p.roles {
            let mut parts = Vec::new();
            for i in 0..self.p.spreads.len() {
                let Some(f) = self.p.spreads.get(i).filter(|f| f.role == role) else {
                    continue;
                };
                if f.origin != t && !f.from.contains_key(&t) {
                    continue;
                }
                let part = self.part(eng, &mut writer, i, t)?;
                if !writer.wider {
                    self.conds.insert((i, t), part.clone());
                }
                wider |= writer.wider;
                parts.push(part);
            }
            roles.push(together(parts, true));
        }
        Some(match together(roles, false) {
            Wide::Every => (None, wider),
            Wide::Never => (Some(writer.never()), wider),
            Wide::If(m) => (Some(m), wider),
        })
    }

    /// What the filter `i` asks of the rows of `t`, which it reaches; `writer` says whether it may keep others.
    fn part(
        &mut self,
        eng: &mut Engine<'_, '_>,
        writer: &mut Writer<'_>,
        i: usize,
        t: TabId,
    ) -> Option<Wide> {
        writer.wider = false;
        let f = self.p.spreads.get(i)?;
        if f.origin == t {
            let mut conds = Vec::new();
            super::super::conjuncts(&f.expr, &mut conds);
            writer.filter.clone_from(&f.text);
            let all = conds.into_iter().rev().map(|c| writer.wide(eng, c, true, 0));
            return Some(together(all.collect(), true));
        }
        let (rel, down, src) = f.from.get(&t).copied()?;
        if !down {
            return self.backwards(eng, writer, i, (rel, src), t);
        }
        let of = self.p.kept_of(eng, i, src)?;
        let keys = writer.related(eng, self.p.rels.get(rel)?, true, &of);
        // (more keys than a statement names: the source looks them up in the other table)
        if writer.wider
            && let Some(rows) = self.within(eng, writer, i, (rel, src), &of)
        {
            writer.wider = false;
            return Some(rows);
        }
        Some(keys)
    }

    /// The condition of the filter `i` on `src`, written whole.
    fn whole(&mut self, eng: &mut Engine<'_, '_>, i: usize, src: TabId) -> Option<Wide> {
        if let Some(known) = self.conds.get(&(i, src)) {
            return Some(known.clone());
        }
        // (known already where the source is asked for it)
        if !self.p.live.iter().any(|(t, _)| *t == src) {
            return None;
        }
        let table = model_table(eng.model, &eng.tabs.get(src)?.name)?;
        let types = dq::schema(eng.ctx.s, eng.model, table)?;
        let mut writer = Writer::of(table, src, &types);
        writer.exact = true;
        // (each table is reached once: the way back to the filter ends)
        let part = self.part(eng, &mut writer, i, src).filter(|_| !writer.wider)?;
        self.conds.insert((i, src), part.clone());
        Some(part)
    }

    /// The rows of the table of `writer` that go with those the filter `i` keeps of the one side `src`, `kept`, by the keys
    /// the source finds there itself.
    fn within(
        &mut self,
        eng: &mut Engine<'_, '_>,
        writer: &Writer<'_>,
        i: usize,
        (rel, src): (usize, TabId),
        (mask, _, reach): &Kept,
    ) -> Option<Wide> {
        let cond = self.whole(eng, i, src)?;
        let (from, to, to_one) = {
            let r = self.p.rels.get(rel)?;
            (r.from, r.to, r.to_one)
        };
        let lone = *reach && to_one;
        let model = eng.model;
        let table = model_table(model, &eng.tabs.get(src)?.name)?;
        let types = dq::schema(eng.ctx.s, model, table)?;
        let column = |of: &'_ Table, c: usize| {
            let name = &eng.cols.get(c)?.name;
            of.columns.iter().find(|c| c.name.same_name(name)).cloned()
        };
        let whole = |f: &super::Field| matches!(f.kind, Kind::Number { exact: true } | Kind::Day);
        let own = writer.field_of(&column(writer.table, from)?).filter(whole)?;
        let key = Writer::of(table, src, &types)
            .field_of(&column(table, to)?)
            .filter(whole)?;
        // the keys kept, or where the rows without a match are kept too, those left out
        let asked = match (lone, cond) {
            (false, Wide::Never) => return Some(Wide::Never),
            (true, Wide::Every) => return Some(Wide::Every),
            (false, Wide::Every) | (true, Wide::Never) => String::new(),
            (false, Wide::If(m)) => format!(" and {m}"),
            (true, Wide::If(m)) => format!(" and ({m} <> true)"),
        };
        if lone {
            // (a key of two rows, of which one is kept, is kept)
            let mut others: Vec<bool> = mask.iter().map(|k| !k).collect();
            super::own_rows(&mut others, self.p.own.get(&src).copied());
            let d = eng.col(to).ok()?;
            let held = super::super::codes_held(&d, Some(mask)).ok()?;
            let left = super::super::codes_held(&d, Some(&others)).ok()?;
            if held.iter().zip(&left).skip(1).any(|(a, b)| *a && *b) {
                return None;
            }
        }
        let query = crate::direct_query::source_query(table)?;
        let list = format!(
            "List.Contains(Table.Column(Table.SelectRows((\n{query}\n), each {} <> null{asked}), {}), {})",
            key.m,
            dq::m_text(&key.source),
            own.m
        );
        Some(Wide::If(match lone {
            true => format!("(({list}) <> true)"),
            false => format!("({list})"),
        }))
    }

    /// The rows of the one side `t` that go with those the filter `i` keeps of the many side `src`.
    fn backwards(
        &mut self,
        eng: &mut Engine<'_, '_>,
        writer: &mut Writer<'_>,
        i: usize,
        (rel, src): (usize, TabId),
        t: TabId,
    ) -> Option<Wide> {
        let (s, model) = (eng.ctx.s, eng.model);
        let r = self.p.rels.get(rel)?;
        let column = |c: usize| eng.cols.get(c).map(|c| c.name.clone());
        let (many, one) = (column(r.from)?, column(r.to)?);
        let rows = model_table(model, &eng.tabs.get(src)?.name)?;
        let only;
        let rows = match self.conds.get(&(i, src))? {
            Wide::Every => rows,
            Wide::Never => {
                self.back.insert(
                    (i, t),
                    Back {
                        keys: HashSet::new(),
                        lone: false,
                    },
                );
                return Some(Wide::Never);
            }
            Wide::If(m) => {
                only = dq::only(rows, m)?;
                &only
            }
        };
        let held = dq::keys_of(s, model, rows, &many)?;
        let own = dq::keys_of(s, model, writer.table, &one)?;
        // (a blank may go with a blank)
        if own.iter().any(|v| matches!(v, CellValue::Null)) {
            return None;
        }
        let c = writer.table.columns.iter().find(|c| c.name.same_name(&one))?;
        let f = writer.field_of(c)?;
        let keys: Vec<CellValue> = held
            .iter()
            .filter(|v| !matches!(v, CellValue::Null))
            .cloned()
            .collect();
        if keys.len() > most_keys() || !matches!(f.kind, Kind::Number { exact: true } | Kind::Day) {
            return None;
        }
        let keys = whole_all(&keys)?;
        let lists: Option<Vec<Wide>> = keys
            .chunks(MAX_LISTED)
            .map(|some| list(&f, some).map(Wide::If))
            .collect();
        let lone = dq::unmatched(model, &held, &own);
        let keys = keys.into_iter().collect();
        self.back.insert((i, t), Back { keys, lone });
        Some(together(lists?, false))
    }

    /// Reads the rows of `t` that meet `cond`, and the keys of the others where they matter.
    fn read(
        &mut self,
        eng: &mut Engine<'_, '_>,
        t: TabId,
        table: &'m Table,
        cond: Option<&str>,
    ) -> Option<()> {
        let (s, model) = (eng.ctx.s, eng.model);
        let lower = table.name.to_lowercase();
        let conds: Vec<String> = cond.iter().map(|c| (*c).to_string()).collect();
        let conds = dq::those_taken(s, model, table, conds, &mut |_| {});
        if !conds.is_empty() {
            let is = |c: &&Column| {
                eng.col_id(&table.name, &c.name)
                    .is_some_and(|c| self.wanted.contains(&c))
            };
            let keys: Vec<Column> = table.columns.iter().filter(is).cloned().collect();
            // (a filter is evaluated on the rows that hold keys only too)
            let fails = |f: &Spread| {
                f.origin == t && alone(&f.settled, 0).is_none_or(|e| blank_kept(eng, t, &e).is_none())
            };
            if !keys.is_empty() && self.p.spreads.iter().any(fails) {
                return None;
            }
            let columns = eng.ctx.st.dq_columns.get(&lower).cloned();
            let (data, own, _) =
                dq::under_roles(s, model, table, &conds, &keys, columns.as_deref()).ok()??;
            eng.ctx.st.literal.insert(lower, (literal_key(table), Ok(data)));
            self.p.own.insert(t, own);
        }
        // the filters that came back from the many side: by their keys, whose rows are not here
        for i in 0..self.p.spreads.len() {
            let (Some(b), Some(f)) = (self.back.get(&(i, t)), self.p.spreads.get(i)) else {
                continue;
            };
            let to = self.p.rels.get(f.from.get(&t)?.0)?.to;
            let d = eng.col(to).ok()?;
            let codes: Vec<bool> = d
                .values
                .cells()
                .map(|v| whole_of(&v).is_some_and(|k| b.keys.contains(&k)))
                .collect();
            let mut mask = super::super::rows_of_codes(&d, &codes);
            super::own_rows(&mut mask, self.p.own.get(&t).copied());
            self.p.kept.insert((i, t), Some(Arc::new((mask, b.lone, b.lone))));
        }
        Some(())
    }

    /// Which rows of `t`, which is read, the roles keep.
    fn kept(&mut self, eng: &mut Engine<'_, '_>, t: TabId) -> Option<Vec<bool>> {
        let rows = eng.rows(t).ok()?;
        let mut any = vec![false; rows];
        for role in 0..self.p.roles {
            let mut all = vec![true; rows];
            for i in 0..self.p.spreads.len() {
                let of = |f: &&Spread| f.role == role && (f.origin == t || f.from.contains_key(&t));
                if self.p.spreads.get(i).filter(of).is_none() {
                    continue;
                }
                let kept = self.p.kept_of(eng, i, t)?;
                for (a, k) in all.iter_mut().zip(&kept.0) {
                    *a &= k;
                }
            }
            for (a, b) in any.iter_mut().zip(all) {
                *a |= b;
            }
        }
        super::own_rows(&mut any, self.p.own.get(&t).copied());
        Some(any)
    }

    /// The keys of the rows `any` of `t`, which is read, as a condition: by the column its related tables
    /// name, when a row has a key of its own.
    fn by_keys(&self, eng: &mut Engine<'_, '_>, t: TabId, table: &'m Table, any: &[bool]) -> Option<String> {
        let mut others: Vec<bool> = any.iter().map(|k| !k).collect();
        super::own_rows(&mut others, self.p.own.get(&t).copied());
        let types = dq::schema(eng.ctx.s, eng.model, table)?;
        let writer = Writer::of(table, t, &types);
        let ends: Vec<usize> = self
            .p
            .rels
            .iter()
            .filter(|r| r.to_t == t && r.to_one)
            .map(|r| r.to)
            .collect();
        for c in ends {
            let name = eng.cols.get(c)?.name.clone();
            let Some(key) = table.columns.iter().find(|x| x.name.same_name(&name)) else {
                continue;
            };
            let Some(f) = writer
                .field_of(key)
                .filter(|f| matches!(f.kind, Kind::Number { exact: true } | Kind::Day))
            else {
                continue;
            };
            let d = eng.col(c).ok()?;
            let held = super::super::codes_held(&d, Some(any)).ok()?;
            let left = super::super::codes_held(&d, Some(&others)).ok()?;
            let shared = held.iter().zip(&left).any(|(a, b)| *a && *b);
            let keys: Vec<CellValue> = d
                .values
                .cells()
                .zip(&held)
                .filter(|(_, h)| **h)
                .map(|(v, _)| v.into_owned())
                .collect();
            if shared || held.first() == Some(&true) || keys.len() > most_keys() {
                continue;
            }
            let Some(keys) = whole_all(&keys) else { continue };
            if keys.is_empty() {
                return Some(writer.never());
            }
            let lists: Option<Vec<Wide>> = keys
                .chunks(MAX_LISTED)
                .map(|some| list(&f, some).map(Wide::If))
                .collect();
            // (no other row of the source has one of them)
            if let Wide::If(m) = together(lists?, false)
                && dq::held_once(eng.ctx.s, eng.model, &dq::only(table, &m)?, key) == Some(keys.len())
            {
                return Some(m);
            }
        }
        None
    }

    /// Whether the filter `i` keeps the blank row of `t`; `None`: it does not reach it.
    fn shows_blank(&self, eng: &mut Engine<'_, '_>, i: usize, t: TabId) -> Option<bool> {
        let f = self.p.spreads.get(i)?;
        let mut at = t;
        for _ in 0..=f.from.len() {
            if at == f.origin {
                return Some(blank_kept(eng, at, &f.settled).unwrap_or(false));
            }
            let (rel, down, src) = f.from.get(&at).copied()?;
            if !down {
                return Some(self.back.get(&(i, at)).is_none_or(|b| b.lone));
            }
            if !self.p.rels.get(rel)?.to_one {
                return Some(false);
            }
            at = src;
        }
        None
    }
}
