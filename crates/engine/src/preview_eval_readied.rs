//! The columns a question reads of tables just imported, made ready together. Each is made ready when it is first
//! read (`preview_store_waiting.rs`), one after the other, and what one thread does of a column leaves the others
//! idle; a question that names several has them made side by side before it is evaluated. So are those that a
//! compressed file holds and nobody read yet: their blocks are decompressed together, on every thread, where the
//! few of one column leave some idle.
//!
//! The names are those of the text of the question and of the measures it calls, and the columns that relate the
//! tables so met. A column too many costs what making it later would; one missed is made when it is read.
//!
//! Role: load column (import-mode)

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;

use bicraft_dax::TokenKind;

use super::super::store::{ColData, Few, Settling, VertipaqStore, WaitingColumn, model_table};
use super::super::{Ctx, memory, rls};
use super::{ColId, Engine, TabId};

/// Texts read at most: those of the measures a question calls, and theirs.
const MOST_TEXTS: usize = 256;

/// What making a column ready takes, over what its rows take while they wait, at most.
const WHILE_MADE: usize = 8;

impl Engine<'_, '_> {
    /// Makes ready the columns that `text` and the measures it calls name, and `also`; not `shown`, which a list shows
    /// in its rows alone, when they are in a compressed file.
    pub(in crate::preview) fn ready_together(&mut self, text: &str, also: &[ColId], shown: &BTreeSet<ColId>) {
        let threads = bicraft_scan::configured_threads();
        let waits = self.ctx.may_have_waiting();
        if threads < 2 || !(waits || self.ctx.may_have_unread()) {
            return;
        }
        let mut cols: BTreeSet<ColId> = also.iter().copied().collect();
        let mut tables: BTreeSet<TabId> = BTreeSet::new();
        let mut met: HashSet<String> = HashSet::new();
        // the columns whose values are read too
        let mut sought: BTreeSet<ColId> = BTreeSet::new();
        let mut texts = vec![text.to_string()];
        let mut read: Vec<String> = Vec::new();
        while let Some(text) = texts.pop() {
            let tokens = bicraft_dax::tokenize(&text);
            let mut before = None;
            for (at, token) in tokens.iter().enumerate() {
                match &token.kind {
                    TokenKind::Ident(name) | TokenKind::QuotedTable(name) => {
                        before = self.table_id(name);
                        tables.extend(before);
                        continue;
                    }
                    TokenKind::Bracket(name) => {
                        let table = before.and_then(|t| Some(self.tabs.get(t)?.name.clone()));
                        let column = table.and_then(|t| self.col_id(&t, name));
                        if let Some(c) = column {
                            cols.insert(c);
                            // (`TREATAS({…}, T[c])`: the values given are looked for among the column's)
                            let before: Vec<_> = tokens
                                .iter()
                                .take(at)
                                .rev()
                                .skip(1)
                                .map(|t| &t.kind)
                                .take(2)
                                .collect();
                            if let [TokenKind::Comma, TokenKind::RBrace] = before.as_slice() {
                                sought.insert(c);
                            }
                        } else if met.len() < MOST_TEXTS
                            && met.insert(name.to_lowercase())
                            && let Some((t, m)) =
                                self.measure_ix.get(&name.to_lowercase()).and_then(|m| m.first())
                            && let Some(t) = self.model.tables.get(*t)
                            && let Some(m) = t.measures.get(*m)
                        {
                            texts.push(m.expression.clone());
                        }
                    }
                    _ => {}
                }
                before = None;
            }
            read.push(text);
        }
        // (nothing is read for what an earlier session found of them)
        let named: Vec<ColId> = cols.iter().copied().collect();
        if self.all_known(&named) {
            return;
        }
        // (those that are added up alone wait for no code)
        let mut put_off: HashSet<ColId> = self.only_added(&read);
        put_off.retain(|c| !also.contains(c));
        tables.extend(cols.iter().filter_map(|c| Some(self.cols.get(*c)?.table)));
        // (the rows of tables are counted without a column of them)
        let relates = !cols.is_empty();
        let mut related = Vec::new();
        for r in self.rels.iter().filter(|r| r.active && relates) {
            if tables.contains(&r.from_t) && tables.contains(&r.to_t) {
                cols.extend([r.from, r.to]);
                related.push((r.from, r.to));
            }
        }
        let named = cols
            .iter()
            .filter(|c| !shown.contains(c))
            .filter_map(|c| self.cols.get(*c))
            .filter_map(|c| Some((self.tabs.get(c.table)?.name.clone(), c.name.clone())));
        let named: Vec<(String, String)> = named.collect();
        let name = |c: ColId| {
            let c = self.cols.get(c)?;
            Some((self.tabs.get(c.table)?.name.clone(), c.name.clone()))
        };
        let related = related.into_iter().filter_map(|(a, b)| name(a).zip(name(b)));
        let related: Vec<_> = related.collect();
        let sought: Vec<Named> = sought.into_iter().filter_map(name).collect();
        self.loading(|e| e.ctx.read_together(&named, (&related, &sought), threads));
        if !waits {
            return;
        }
        // (nor do those that a list shows in a few rows, where these are read as they came)
        put_off.extend(shown.iter().copied().filter(|c| self.may_be_shown_as_read(*c)));
        // (nor what orders it, when it is of numbers)
        put_off.extend((self.listed_by.filter(|_| !shown.is_empty())).filter(|c| self.orders_as_read(*c)));
        let mut waiting = self.waiting_among(&tables, |c| cols.contains(&c) && !put_off.contains(&c));
        self.made_together(&mut waiting);
    }

    /// The columns of `tables` that `which` tells and that are not ready.
    fn waiting_among(
        &mut self,
        tables: &BTreeSet<TabId>,
        which: impl Fn(ColId) -> bool,
    ) -> Vec<Arc<WaitingColumn>> {
        let mut waiting: Vec<Arc<WaitingColumn>> = Vec::new();
        for t in tables.iter().copied() {
            let own = (self.cols.iter().enumerate())
                .filter(|(c, _)| which(*c))
                .map(|(_, c)| c)
                .filter(|c| c.table == t);
            let own: Vec<String> = own.map(|c| c.name.to_lowercase()).collect();
            if own.is_empty() {
                continue;
            }
            if let Some(table) = self.waiting(t) {
                let columns = own.iter().filter_map(|name| table.waiting.get(name));
                waiting.extend(columns.filter(|c| c.ready().is_none()).cloned());
            }
        }
        waiting
    }

    /// Makes `waiting` ready side by side; one alone is made when it is read, and so are those that a memory limit has
    /// no room for beside the others.
    fn made_together(&mut self, waiting: &mut Vec<Arc<WaitingColumn>>) {
        // the longest first, so that they end together
        waiting.sort_by_key(|c| std::cmp::Reverse(c.bytes()));
        let pool = self.ctx.st.memory.pool();
        if pool.limit().is_some() {
            let bytes: Vec<usize> = waiting.iter().map(|c| c.bytes()).collect();
            let mut fit = that_fit(&bytes, pool.left()).into_iter();
            waiting.retain(|_| fit.next().unwrap_or(false));
        }
        if waiting.len() < 2 {
            return;
        }
        let threads = bicraft_scan::configured_threads();
        let next = std::sync::atomic::AtomicUsize::new(0);
        // (what is not made once the caller left is made when somebody reads it)
        let stop = self.ctx.s.stop_at(None);
        let work = || {
            while !stop.is_told()
                && let Some(c) = waiting.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
            {
                // (what cannot be made is said when it is read)
                let _ = c.data();
            }
        };
        self.loading(|_| {
            // (outside the scan pool, each has a share of its threads: `bicraft_scan::pool`)
            std::thread::scope(|s| {
                for _ in 1..threads.min(waiting.len()) {
                    let thread = std::thread::Builder::new().name("bicraft-ready".into());
                    if bicraft_env::threads::let_go_in(s, thread, work).is_err() {
                        break;
                    }
                }
                work();
            });
        });
    }
}

/// The threads that read columns of a file beside the one that asks, under sizes drawn by a test, so far.
#[cfg(test)]
pub(in crate::preview) static READ_DRAWN: AtomicUsize = AtomicUsize::new(0);

/// A column, by the names of its table and its own.
type Named = (String, String);

/// Which columns, taking `bytes` while they wait, can be made side by side in the `left` bytes: each in turn that has room beside
/// those before it.
fn that_fit(bytes: &[usize], left: usize) -> Vec<bool> {
    let mut left = left / WHILE_MADE;
    let fits = |bytes: &usize| match left.checked_sub(*bytes) {
        Some(after) => {
            left = after;
            true
        }
        None => false,
    };
    bytes.iter().map(fits).collect()
}

impl Ctx<'_> {
    /// Whether the data are in a compressed file, some of whose columns may not be read.
    fn may_have_unread(&self) -> bool {
        // (it is opened by the first question that reads a column)
        let store = self.st.store.as_ref();
        store.is_none_or(|s| s.as_ref().is_ok_and(|s| s.is_compressed()))
    }

    /// The compressed file that has the column, when nobody read it, and the names it has there.
    pub(super) fn unread_in_file(
        &mut self,
        table: &str,
        column: &str,
    ) -> Option<((String, String), Arc<VertipaqStore>)> {
        if !self.may_have_unread() {
            return None;
        }
        let key = (table.to_lowercase(), column.to_lowercase());
        let seen = |s: &rls::Security| s.check_column(table, column).is_ok();
        if self.st.columns.contains_key(&key)
            || self.st.late.contains_key(&key)
            || !self.st.security.as_deref().is_none_or(seen)
            || self.st.inherited_column(&key).is_some()
        {
            return None;
        }
        // (a table read from its source is told as read when it is asked for)
        let from_source = match model_table(self.model, table) {
            Some(t) => crate::storage_mode::is_direct_query(self.model, t) || self.dual_from_source(t),
            None => true,
        };
        if from_source {
            return None;
        }
        let store = self.stored(table).ok()??;
        let there = store.is_compressed() && store.has_column(table, column);
        there.then_some((key, store))
    }

    /// The columns `named` of a table in its rows `rows`, read there alone; `None`: one of them is to be read whole.
    pub(super) fn few_rows(&mut self, named: &[(String, String)], rows: &[u32]) -> Option<Vec<Arc<Few>>> {
        let (table, column) = named.first()?;
        let (_, store) = self.unread_in_file(table, column)?;
        let most = u64::try_from(self.limits.table_rows).unwrap_or(u64::MAX);
        store.row_count(table).filter(|n| *n <= most)?;
        // (the blocks and the dictionaries they are in are held while they are read)
        let bytes = |(t, c): &(String, String)| {
            let file = store.column_file_bytes(t, c).unwrap_or(0);
            file.saturating_add(store.dictionary_bytes(t, c))
        };
        let all = named.iter().map(bytes).fold(0usize, usize::saturating_add);
        if !memory::small_beside(all, self.st.memory.budget()) {
            return None;
        }
        let _admitted = self.st.admit_column(table, column, all).ok()?;
        let few = store.few_rows(named, rows);
        store.forget_blocks();
        few.into_iter().collect()
    }

    /// Reads the columns `named` that the file has and nobody read, several at once, with the indexes it has of the
    /// relationships between those of `related` and the values of those of `sought`. One that cannot be read here is when
    /// it is asked for, which says why.
    pub(in crate::preview) fn read_together(
        &mut self,
        named: &[Named],
        (related, sought): (&[(Named, Named)], &[Named]),
        threads: usize,
    ) {
        if !self.may_have_unread() {
            return;
        }
        let mut wanted: Vec<(String, String)> = Vec::new();
        let mut from: Option<Arc<VertipaqStore>> = None;
        for (table, column) in named {
            let Some((key, store)) = self.unread_in_file(table, column) else {
                continue;
            };
            let rows = store.row_count(table).and_then(|n| usize::try_from(n).ok());
            if store.has_column(table, column) && rows.is_some_and(|n| n <= self.limits.table_rows) {
                wanted.push(key);
                from = Some(store);
            }
        }
        let Some(store) = from.filter(|_| wanted.len() > 1) else {
            return;
        };
        // under a budget they are to be little of it, and reserved before they are read as one alone is
        let budget = self.st.memory.budget();
        let bytes = |(t, c): &(String, String)| {
            let codes = store.codes_bytes(t, c);
            store
                .column_reading_bytes(t, c)
                .unwrap_or(0)
                .saturating_add(codes)
        };
        let all = wanted.iter().map(bytes).fold(0usize, usize::saturating_add);
        if !memory::small_beside(all, budget) {
            return;
        }
        let Some((t, c)) = wanted.first() else { return };
        let Ok(admitted) = self.st.admit_column(t, c, all) else {
            return;
        };
        let (cache, generation) = (&self.s.preview, self.st.generation);
        let most = self.limits.table_rows;
        // (the numbers of a column are read with it: who names it adds them up or compares them, nearly always)
        let numbers = budget.is_none() && self.st.memory.pool().limit().is_none();
        let mut lots = Vec::new();
        for lot in store.lots(&wanted) {
            let claims = lot.into_iter().filter_map(|key| {
                let mine = cache
                    .loading
                    .unmade(&(generation, key.0.clone(), key.1.clone()))?;
                Some((key, mine))
            });
            let (lot, claims): (Vec<_>, Vec<_>) = claims.unzip();
            lots.push((lot, claims));
        }
        let is = |a: &Named, b: &Named| a.0.eq_ignore_ascii_case(&b.0) && a.1.eq_ignore_ascii_case(&b.1);
        // (the time this takes is not counted, but the caller may leave: what is not read then is read when it is asked for)
        let stop = self.s.stop_at(None);
        // (the sizes that cut their loops are those of the thread that asks: in tests it may have its own)
        let around = &bicraft_env::seams::Around::here();
        // the columns of a lot made side by side, once its blocks are decompressed
        let make = |lot: &[(String, String)]| -> BTreeMap<usize, Arc<ColData>> {
            let next = AtomicUsize::new(0);
            let read = || {
                // (the evaluation waits for the check of the file at its end, as for what it reads itself)
                let _settling = Settling::begin();
                let mut read = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(key @ (t, c)) = lot.get(i).filter(|_| !stop.is_told()) else {
                        return read;
                    };
                    if let Ok(data) = store.column_with(t, c, most, true) {
                        let read_too = !data.values.texts() || sought.iter().any(|s| is(s, key));
                        if numbers && read_too && data.values.unread() > 0 {
                            // (one that cannot be read is said so when a value of it is asked for)
                            let _ = data.values.read();
                        }
                        read.push((i, Arc::new(data)));
                    }
                }
            };
            // (outside the scan pool, each has a share of its threads: `bicraft_scan::pool`)
            std::thread::scope(|s| {
                let start = |_| {
                    let thread = std::thread::Builder::new().name("bicraft-ready".into());
                    let read = || {
                        #[cfg(test)]
                        if bicraft_env::seams::is_drawn() {
                            READ_DRAWN.fetch_add(1, Ordering::Relaxed);
                        }
                        read()
                    };
                    thread.spawn_scoped(s, move || around.run(read)).ok()
                };
                let others: Vec<_> = (1..threads.min(lot.len())).filter_map(start).collect();
                let own = read();
                let others = others.into_iter().filter_map(|h| h.join().ok()).flatten();
                own.into_iter().chain(others).collect()
            })
        };
        // the blocks of a lot are decompressed while the columns of the one before are made: two lots are held at most
        let made: Vec<BTreeMap<usize, Arc<ColData>>> = std::thread::scope(|s| {
            let keys: Vec<&[(String, String)]> = lots.iter().map(|(lot, _)| lot.as_slice()).collect();
            let (ready, decoded) = sync_channel(0);
            let ahead = |lot: &[(String, String)]| store.lot_ahead(lot);
            let decode = {
                let keys = keys.clone();
                let stop = &stop;
                move || {
                    for lot in keys {
                        if stop.is_told() {
                            return;
                        }
                        if ready.send(ahead(lot)).is_err() {
                            return;
                        }
                    }
                }
            };
            // (what relates two of these columns is asked for as soon as they are read)
            let joins: Vec<&(Named, Named)> = related
                .iter()
                .filter(|(a, b)| wanted.iter().any(|w| is(w, a) || is(w, b)))
                .collect();
            if numbers && !joins.is_empty() {
                let read = || joins.into_iter().for_each(|(a, b)| store.read_join(a, b));
                // (no thread to be had: when it is asked for)
                let _ = std::thread::Builder::new()
                    .name("bicraft-ahead".into())
                    .spawn_scoped(s, || around.run(read));
            }
            let thread = std::thread::Builder::new().name("bicraft-ahead".into());
            let beside = keys.len() > 1 && thread.spawn_scoped(s, || around.run(decode)).is_ok();
            let made = keys.iter().take_while(|_| !stop.is_told()).map(|lot| {
                // (no thread to be had, or it stopped: here)
                let held = beside.then(|| decoded.recv().ok()).flatten();
                let _held = held.unwrap_or_else(|| store.lot_ahead(lot));
                make(lot)
            });
            let made = made.collect();
            drop(decoded);
            made
        });
        for ((lot, claims), mut read) in lots.into_iter().zip(made) {
            for (i, (key, mine)) in lot.into_iter().zip(claims).enumerate() {
                if let Some(data) = read.remove(&i) {
                    mine.made(&data);
                    if budget.is_some() {
                        self.st.memory.column_reads = self.st.memory.column_reads.saturating_add(1);
                        self.st.memory.touch(&key);
                    }
                    self.st.columns.insert(key, Ok(data));
                }
            }
        }
        // (they are counted with the kept ones from here)
        drop(admitted);
        self.st.enforce_budget();
    }
}

#[cfg(test)]
mod tests {
    use super::{WHILE_MADE, that_fit};

    /// Under a memory limit the columns that have room together are made so, not all of them or none.
    #[test]
    fn columns_are_made_beside_those_that_leave_room() {
        let room = |n: usize| n * WHILE_MADE;
        assert_eq!(that_fit(&[50, 30, 20], room(100)), [true, true, true]);
        assert_eq!(that_fit(&[80, 60, 20], room(100)), [true, false, true]);
        assert_eq!(that_fit(&[200, 60, 20], room(100)), [false, true, true]);
        assert_eq!(that_fit(&[20, 10], 0), [false, false]);
    }
}
