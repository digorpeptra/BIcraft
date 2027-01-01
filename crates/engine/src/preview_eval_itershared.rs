//! Row iterators shared by the filter contexts that differ by the codes of a few columns
//! (`docs/dev/engine.md`, "Expressions computed by blocks"; G643).
//! Role: reuse table measure (fast-path)
//!
//! `SUMX(Mark, Mark[Mark of 20] * Mark[Weight])` for each subject of each pupil: the general
//! evaluator opens a filter context for each, and the iterator reads the fact table there. An
//! aggregation of a column shares one grouped scan between such contexts
//! ([`Engine::aggregate_storage`](super::Engine)); so does an iterator here. The filters that keep one
//! value of a column are taken out of the context, and the iterator is computed for every combination
//! of these columns that some row holds, as the cells of a grouping by them are
//! (`preview_eval_iterx.rs`). Each context then reads its own value.
//!
//! The cells of a grouping inside a context are read the same way: the five subjects of a pupil are one
//! grouping, and there is one for each pupil ([`Engine::iterator_cells_shared`]).
//!
//! The first contexts are evaluated one by one: only their number says that there are many. A source
//! or a body that [`Engine::iterator_cells`] does not compute is noted, and left to them.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::dq::codes::Mix;
use super::super::super::limit;
use super::super::factrows::cond_text;
use super::{
    Acc, Agg, ColId, Combos, Engine, FCtx, Fail, Lut, Scope, Store, TabId, V, iterx, numbered, rel_key,
};
use crate::preview::bound;

/// Fewest rows of a table whose iterators are shared: fewer are read at once.
const MIN_ROWS: usize = limit(1 << 13, 16);

/// Contexts evaluated one by one before the values of all of them are, when these are few beside the
/// rows, and when they are many: one grouped scan costs a few of theirs, then about as many as
/// it has groups.
const FEW: usize = 4;
const MANY: usize = 16;

/// The same for sums of exact products over the cells of a context, a scan of which costs the least.
const MANY_SUMS: usize = 64;

/// Most cells of a context whose values are read from those of all the contexts.
const MAX_CELLS: usize = 1 << 12;

/// Most combinations whose values are kept.
const MAX_VALUES: usize = 1 << 20;

/// Bytes a kept value takes, about.
const VALUE_BYTES: usize = 64;

/// Iterators noted before all of them are forgotten.
const MAX_NOTED: usize = 1 << 13;

/// The part of the kept results their values may take.
const SHARE: usize = 8;

/// An iterator in the contexts that differ by the codes of some columns: its text (with the values of
/// the variables it names), the other filters by content, the columns.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    base: Vec<u64>,
    by: Vec<ColId>,
}

/// What is known of one.
#[derive(Clone)]
enum Known {
    /// The contexts it was evaluated in.
    Met(usize),
    Is(Arc<Values>),
    /// It is evaluated in each context.
    No,
}

/// Its value by the combination of the columns' codes; the others have no row.
struct Values {
    cards: Vec<usize>,
    of: HashMap<u128, V, BuildHasherDefault<Mix>>,
}

impl Values {
    fn place(cards: &[usize], codes: &[u32]) -> Option<u128> {
        let mut at = 0u128;
        for (card, c) in cards.iter().zip(codes) {
            if *c as usize >= *card {
                return None;
            }
            at = at.checked_mul(*card as u128)?.checked_add(u128::from(*c))?;
        }
        Some(at)
    }

    fn get(&self, codes: &[u32]) -> V {
        let at = Values::place(&self.cards, codes);
        at.and_then(|at| self.of.get(&at).cloned()).unwrap_or(V::Blank)
    }

    /// The value of each cell.
    fn of_cells(&self, places: &[At], combos: &Combos) -> Vec<V> {
        let mut codes = Vec::with_capacity(places.len());
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            codes.clear();
            codes.extend(places.iter().map(|p| match p {
                At::Here(code) => *code,
                At::Cell(i) => combo.get(*i).copied().unwrap_or(0),
            }));
            out.push(self.get(&codes));
        }
        out
    }
}

/// Where a column's code comes from: the context, or the place of the column in a cell.
#[derive(Clone, Copy)]
enum At {
    Here(u32),
    Cell(usize),
}

/// The iterators the storage engine knows, and the bytes of their values.
#[derive(Default)]
pub(super) struct Iterated {
    known: HashMap<Key, Known>,
    pub(super) bytes: usize,
}

impl Iterated {
    /// Those whose values are known, or are not to be shared, for the evaluations beside this one.
    pub(super) fn sharing(&self) -> Iterated {
        let told = self.known.iter().filter(|(_, k)| !matches!(k, Known::Met(_)));
        Iterated {
            known: told.map(|(k, v)| (k.clone(), v.clone())).collect(),
            bytes: self.bytes,
        }
    }

    /// How many [`Iterated::sharing`] gives.
    pub(super) fn told(&self) -> usize {
        self.known
            .values()
            .filter(|k| !matches!(k, Known::Met(_)))
            .count()
    }

    /// Takes from `other` those that fit under `most` bytes in all, where nothing is known.
    pub(super) fn take_from(&mut self, other: Iterated, most: usize) {
        for (key, known) in other.known {
            let bytes = match &known {
                Known::Is(v) => v.of.len().saturating_mul(VALUE_BYTES),
                Known::Met(_) => continue,
                Known::No => 0,
            };
            let mine = self.known.get(&key);
            let new = mine.is_none_or(|k| matches!(k, Known::Met(_)));
            let room = mine.is_some() || self.known.len() < MAX_NOTED;
            if new && room && self.bytes.saturating_add(bytes) <= most {
                self.bytes = self.bytes.saturating_add(bytes);
                self.known.insert(key, known);
            }
        }
    }

    fn forget(&mut self) {
        self.known.clear();
        self.bytes = 0;
    }

    fn keep(&mut self, key: Key, known: Known, most: usize) {
        let bytes = match &known {
            Known::Is(v) => v.of.len().saturating_mul(VALUE_BYTES),
            _ => 0,
        };
        let full = self.known.len() >= MAX_NOTED && !self.known.contains_key(&key);
        if full || self.bytes.saturating_add(bytes) > most {
            self.forget();
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.known.insert(key, known);
    }
}

impl Store {
    /// The most bytes the values of shared iterators take.
    pub(super) fn most_iterated(&self) -> usize {
        self.cap() / SHARE
    }
}

impl Engine<'_, '_> {
    /// `f(src, body)` over the rows of a fact table in `s`, from its values for every context that differs
    /// from `s` by the codes of the columns filtered to one value (`text`: what tells it from another
    /// iterator, but for the variables). `None`: it is evaluated in `s`.
    pub(super) fn iterate_shared(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        text: &str,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let mut one = Combos::new(0);
        one.push(&[]);
        let v = self.shared_values(f, (src, body), text, s, (&[], &one))?;
        Ok(v.and_then(|v| v.into_iter().next()))
    }

    /// [`Engine::iterator_cells`] of the cells `combos` of one context among many (the subjects of a pupil):
    /// from the values of every cell of all of them, once there are enough.
    pub(super) fn iterator_cells_shared(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        if !fc.filters.is_empty() && combos.len() <= bound(MAX_CELLS, 2) {
            let m = self.cache_tag(&[src, body], fc)?;
            let text = format!("{m}\u{0}{f}\u{0}{src:?}\u{0}{body:?}");
            let own = Scope { fc, rc: &[], ..*s };
            if let Some(v) = self.shared_values(f, (src, body), &text, &own, (groups, combos))? {
                return Ok(Some(v));
            }
        }
        self.iterator_cells(f, (src, body), (s, fc), groups, combos)
    }

    /// The values of `f(src, body)` in `s` for each of `combos`, codes of `groups`.
    fn shared_values(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        text: &str,
        s: &Scope,
        (groups, combos): (&[ColId], &Combos),
    ) -> Result<Option<Vec<V>>, Fail> {
        if iterx::off()
            || !self.groups.is_empty()
            || !self.wanted.is_empty()
            || s.fc.filters.is_empty()
            || !rel_key(s.fc).is_empty()
            || self.reads_a_source()
        {
            return Ok(None);
        }
        let Some(t) = self.iterated_table(src, s) else {
            return Ok(None);
        };
        let n = self.rows(t)?;
        if n < MIN_ROWS {
            return Ok(None);
        }
        // the columns the contexts differ by: the code of each here, or its place in a cell
        let mut by: Vec<(ColId, At, Arc<Lut>)> = Vec::with_capacity(groups.len());
        let reach = self.reach(s.fc, t)?;
        for (i, g) in groups.iter().enumerate() {
            // (a filter that does not reach the table changes nothing in it)
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(s.fc, t, *g)? else {
                return Ok(None);
            };
            by.push((*g, At::Cell(i), l));
        }
        let of_cells = by.len();
        let (keys, mut base) = self.split_filters(s.fc, t, 0)?;
        for (g, set, l, filters) in keys {
            match set.as_slice() {
                [code] if by.iter().all(|(c, _, _)| *c != g) => by.push((g, At::Here(*code), l)),
                _ => base.extend(filters),
            }
        }
        if by.len() == of_cells {
            return Ok(None);
        }
        by.sort_unstable_by_key(|(g, _, _)| *g);
        let places: Vec<At> = by.iter().map(|(_, at, _)| *at).collect();
        let mut fps = Vec::with_capacity(base.len());
        for b in &base {
            fps.push(self.filter_fp(b)?);
        }
        fps.sort_unstable();
        let key = Key {
            text: match s.env.is_empty() {
                true => text.to_string(),
                false => format!(
                    "{text}\u{0}{}\u{0}{}",
                    cond_text(src, s.env),
                    cond_text(body, s.env)
                ),
            },
            base: fps,
            by: by.iter().map(|(g, _, _)| *g).collect(),
        };
        let met = match self.store_mut()?.iterated.known.get_mut(&key) {
            Some(Known::Is(v)) => {
                let v = Arc::clone(v);
                self.tick(combos.len())?;
                hit(0);
                return Ok(Some(v.of_cells(&places, combos)));
            }
            Some(Known::No) => return Ok(None),
            Some(Known::Met(met)) => {
                *met = met.saturating_add(1);
                *met
            }
            None => {
                let store = self.store_mut()?;
                let most = store.most_iterated();
                store.iterated.keep(key, Known::Met(1), most);
                return Ok(None);
            }
        };
        let cards: Vec<usize> = by.iter().map(|(_, _, l)| l.card.max(1)).collect();
        let few = numbered::product(&cards).is_some_and(|g| g.saturating_mul(MANY) <= n);
        if met < if few { FEW } else { MANY } {
            return Ok(None);
        }
        let luts: Vec<(ColId, Arc<Lut>)> = by.into_iter().map(|(g, _, l)| (g, l)).collect();
        let fc = FCtx {
            filters: base,
            rels: s.fc.rels.clone(),
            applied: s.fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        let sums = self.linear_terms(body, t, s, &fc, 0)?.is_some();
        if sums && met < MANY_SUMS && !groups.is_empty() {
            return Ok(None);
        }
        // (the sums of exact products of a context, and its rows added one by one, are shared already:
        // [`Engine::terms_total`], [`Engine::iterate_blocks`])
        let shared = groups.is_empty() && (sums || self.by_rows(body, t, s)?);
        // (kept from one query to the next: it must depend on nothing else)
        let values = match !shared && self.pure_exprs(&[src, body]) {
            true => self.iterated_values(
                f,
                (src, body),
                (t, n),
                &Scope {
                    fc: &fc,
                    rc: &[],
                    ..*s
                },
                &luts,
            )?,
            false => None,
        };
        let v = values.as_ref().map(|v| v.of_cells(&places, combos));
        let store = self.store_mut()?;
        let most = store.most_iterated();
        let known = values.map_or(Known::No, |v| Known::Is(Arc::new(v)));
        store.iterated.keep(key, known, most);
        Ok(v)
    }

    /// The model table `src` iterates: a table, or `FILTER` of one.
    fn iterated_table(&mut self, src: &Expr, s: &Scope) -> Option<TabId> {
        let mut e = src;
        loop {
            match e {
                Expr::Name { name, .. } => {
                    let variable = s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
                    return self.table_id(name).filter(|_| !variable);
                }
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                    e = args.first()?.as_ref()?;
                }
                _ => return None,
            }
        }
    }

    /// The values of `f(src, body)` for every combination of the codes of `luts` that a row of `t` holds
    /// in `s`; `None`: too many, or not computed so.
    fn iterated_values(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (t, n): (TabId, usize),
        s: &Scope,
        luts: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Values>, Fail> {
        let Some(any) = self.counted_col(t) else {
            return Ok(None);
        };
        let d = self.col(any)?;
        let base = s.fc.filters.clone();
        let Some(held) = self.entry(Agg::CountRows, any, &d, t, n, s.fc, base, luts)? else {
            return Ok(None);
        };
        let Acc::Rows(rows) = &held.acc else {
            return Ok(None);
        };
        let count = rows.iter().filter(|n| **n > 0).count();
        let store = self.store_mut()?;
        if count > bound(MAX_VALUES, 2)
            || count.saturating_mul(VALUE_BYTES) > store.most_iterated()
            || !self.keep_soft(
                &move || format!("the values of an iterator in {count} contexts"),
                count.saturating_mul(VALUE_BYTES),
            )
        {
            return Ok(None);
        }
        let mut combos = Combos::with_capacity(luts.len(), count);
        let mut codes = vec![0u32; held.columns()];
        let mut w = numbered::Work::default();
        for (g, _) in rows.iter().enumerate().filter(|(_, n)| **n > 0) {
            held.codes(g, &mut w, &mut codes);
            combos.push(&codes);
        }
        let groups: Vec<ColId> = luts.iter().map(|(g, _)| *g).collect();
        let Some(vals) = self.iterator_cells(f, (src, body), (s, s.fc), &groups, &combos)? else {
            return Ok(None);
        };
        hit(1);
        let cards: Vec<usize> = luts.iter().map(|(_, l)| l.card.max(1)).collect();
        let mut of = HashMap::with_capacity_and_hasher(count, BuildHasherDefault::default());
        for (combo, v) in combos.iter().zip(vals) {
            let Some(at) = Values::place(&cards, combo) else {
                return Ok(None);
            };
            if !v.is_blank() {
                of.insert(at, v);
            }
        }
        Ok(Some(Values { cards, of }))
    }
}

#[cfg(test)]
thread_local! {
    /// (contexts that read a shared value, iterators computed for all of them), for the tests.
    static HITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
fn hit(path: usize) {
    HITS.with(|h| {
        let (a, b) = h.get();
        h.set(if path == 0 { (a + 1, b) } else { (a, b + 1) });
    });
}

#[cfg(not(test))]
fn hit(_path: usize) {}

/// Contexts that read a shared value, and iterators computed for all of them, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn shared_hits() -> (usize, usize) {
    HITS.with(|h| h.get())
}
