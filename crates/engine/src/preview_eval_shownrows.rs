//! The columns a list shows, read in its rows alone (`docs/dev/storage-engine.md`, "Lists of rows"): a file just opened has
//! its columns compressed, and `TOPN(100, SELECTCOLUMNS(Sales, …), [Amount], DESC)` needs every row of the one that
//! orders the list, but a hundred of the others. Those are not made ready with the first ([`Engine::shown_alone`]); a
//! later key of the order reads the rows that tie, and what is shown the rows kept, from the blocks they are in
//! (`preview_store_fewrows.rs`). A column that gave some rows and is asked for others is read whole, with the others
//! of the list.
//!
//! Role: read column value (incremental)

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_dax::ast::{Expr, Query};
use bicraft_dax::{Span, TokenKind};
use bicraft_vertipaq::CellValue;

use super::super::super::super::store::{ColData, FEW_ROWS, Few};
use super::super::super::tuples::Held;
use super::super::super::{ColId, Engine, Fail, Scope, TabId, V, arg};
use super::super::Lut;
use super::{BLOCK, OrderBy, OrderKey, Wrapper, codes_at, first_places, place_of_double};
use crate::preview::general::FCtx;

/// Columns, and the value of each in some rows.
type InRows = Vec<(ColId, Vec<V>)>;

/// The columns that the text at `span` names, in lower case, whatever their table; `None`: a measure may be among them, or a
/// column without its table.
fn read_in(text: &str, span: Span) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut table = false;
    for token in bicraft_dax::tokenize(text.get(span.start..span.end)?) {
        let after = std::mem::replace(
            &mut table,
            matches!(token.kind, TokenKind::Ident(_) | TokenKind::QuotedTable(_)),
        );
        if let TokenKind::Bracket(name) = token.kind {
            if !after {
                return None;
            }
            names.insert(name.to_lowercase());
        }
    }
    Some(names)
}

impl Engine<'_, '_> {
    /// The columns that the query `q`, of text `text`, lists in its first rows and reads nowhere else.
    pub(in crate::preview::general) fn shown_alone(&mut self, q: &Query, text: &str) -> BTreeSet<ColId> {
        self.listed_by = None;
        self.listed = self.listed_columns(q, text).unwrap_or_default();
        self.listed.clone()
    }

    fn listed_columns(&mut self, q: &Query, text: &str) -> Option<BTreeSet<ColId>> {
        let [one] = q.statements.as_slice() else {
            return None;
        };
        // (the names of the list's own columns, which are not the model's)
        let own = |e: &Expr| matches!(e, Expr::Column { table: None, .. });
        if super::off() || !q.defines.is_empty() || !one.order_by.iter().all(|k| own(&k.expr)) {
            return None;
        }
        let Expr::Call { name, args, .. } = &one.expr else {
            return None;
        };
        let few = match arg(args, 0)? {
            Expr::Number { text, .. } => text.parse::<usize>().is_ok_and(|n| n <= FEW_ROWS.get() / 2),
            _ => false,
        };
        if !name.eq_ignore_ascii_case("TOPN") || !few {
            return None;
        }
        let w = Wrapper::of(arg(args, 1)?).filter(|w| w.name == "SELECTCOLUMNS")?;
        let Expr::Column {
            table: None,
            name: first,
            ..
        } = arg(args, 2)?
        else {
            return None;
        };
        let mut shown = BTreeSet::new();
        let mut key = None;
        for (item, e) in &w.items {
            let (c, false) = self.column_named(e)? else {
                return None;
            };
            shown.insert(c);
            if item.eq_ignore_ascii_case(first) {
                key = Some(c);
            }
        }
        let key = key?;
        shown.remove(&key);
        self.listed_by = Some(key);
        // (what is filtered by is read whole)
        match w.of {
            Expr::Name { .. } => {}
            Expr::Call { name, args, span, .. }
                if ["FILTER", "CALCULATETABLE"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f))
                    && matches!(arg(args, 0), Some(Expr::Name { .. })) =>
            {
                let read = read_in(text, *span)?;
                let name = |c: &ColId| self.cols.get(*c).map(|c| c.name.to_lowercase());
                shown.retain(|c| name(c).is_some_and(|name| !read.contains(&name)));
            }
            _ => return None,
        }
        Some(shown)
    }

    /// Whether the column `c` is in a compressed file, and nobody read it yet.
    pub(super) fn unread_column(&mut self, c: ColId) -> bool {
        let Some(info) = self.cols.get(c).filter(|i| i.data.is_none()) else {
            return false;
        };
        let (t, name) = (info.table, info.name.clone());
        let Some(table) = self.tabs.get(t).map(|t| t.name.clone()) else {
            return false;
        };
        !super::off() && self.group_col_data(c).is_none() && self.ctx.unread_in_file(&table, &name).is_some()
    }

    /// The columns `cols` of one table in its rows `rows`, read there alone; `None`: they are to be read whole.
    fn few(&mut self, cols: &[ColId], rows: &[u32]) -> Option<Vec<Arc<Few>>> {
        let table = self.cols.get(*cols.first()?)?.table;
        let table = self.tabs.get(table)?.name.clone();
        let of = |c: &ColId| Some((table.clone(), self.cols.get(*c)?.name.clone()));
        let named: Vec<(String, String)> = cols.iter().map(of).collect::<Option<_>>()?;
        if rows.len() > FEW_ROWS.get() {
            return None;
        }
        let read = self.loading(|e| e.ctx.few_rows(&named, rows));
        if read.is_none() {
            // (all of them at once, where the evaluation would read one after the other)
            let threads = bicraft_scan::configured_threads();
            self.loading(|e| e.ctx.read_together(&named, (&[], &[]), threads));
        }
        read
    }

    /// The values of the column `c`, which a list shows in its first rows alone and nobody read yet, in the rows `rows` of
    /// its table, and those of the others of the list with it; `None`: it is to be read whole.
    pub(in crate::preview::general) fn listed_in_rows(
        &mut self,
        c: ColId,
        rows: &[u32],
    ) -> Result<Option<InRows>, Fail> {
        if rows.is_empty() || rows.len() > FEW_ROWS.get() || self.listed.is_empty() {
            return Ok(None);
        }
        if self.listed_by == Some(c)
            && self.orders_as_read(c)
            && let Some(shown) = self.shown_as_read(c, rows)?
        {
            return Ok(Some(vec![(c, shown.iter().map(V::of_cell).collect())]));
        }
        if !self.listed.contains(&c) {
            // (what orders the list was read whole, and is told by its ids: no value is numbered for these rows)
            let d = self.col(c)?;
            let made = |p: &bicraft_scan::Packed| p.numbering().is_none_or(|n| n.is_made());
            if d.codes.col_packed().is_none_or(made) {
                return Ok(None);
            }
            let told = d.by_id().map(|value| {
                let value = |r: &u32| V::of_cell(&value(*r as usize));
                rows.iter().map(value).collect()
            });
            return Ok(told.map(|told| vec![(c, told)]));
        }
        if !self.unread_column(c) {
            // (nor is one of a table just imported, whose rows wait)
            let shown = self.shown_as_read(c, rows)?;
            return Ok(shown.map(|shown| vec![(c, shown.iter().map(V::of_cell).collect())]));
        }
        let t = self.col_table(c)?;
        let others: Vec<ColId> = self.listed.iter().copied().filter(|o| *o != c).collect();
        let mut cols = vec![c];
        for o in others {
            if self.col_table(o)? == t && self.unread_column(o) {
                cols.push(o);
            }
        }
        let of = |few: &Arc<Few>| -> Vec<V> {
            let value = |r: &u32| few.value(*r).map_or(V::Blank, V::of_cell);
            rows.iter().map(value).collect()
        };
        let few = self.few(&cols, rows);
        Ok(few.map(|few| cols.into_iter().zip(few.iter().map(of)).collect()))
    }

    /// Whether the rows of the column `c`, which a list is ordered by first, are put in order as an import kept them.
    pub(in crate::preview::general) fn orders_as_read(&mut self, c: ColId) -> bool {
        let texts = self.col_type(c) == Some(bicraft_model::DataType::String);
        self.listed_by == Some(c) && !texts && self.has_rows_to_order(c) && self.may_be_shown_as_read(c)
    }

    /// The rows of the table of `c` that are among the first `take` by its numbers (`desc`: from the last), and every one that ties
    /// with the last of them, in the order of the table: as an import kept them, no code being made of ten million numbers for a
    /// hundred rows. `None`: its codes are there or needed, or too many rows tie.
    pub(super) fn first_as_read(
        &mut self,
        (c, desc): (ColId, bool),
        take: usize,
    ) -> Result<Option<Vec<u32>>, Fail> {
        if self.listed_by != Some(c) || take > FEW_ROWS.get() {
            return Ok(None);
        }
        let Some(kept) = self.numbers_waiting(c) else {
            return Ok(None);
        };
        let Some(read) = kept.as_read(&crate::pbix_struct::on_pool) else {
            return Ok(None);
        };
        let n = read.len();
        self.tick_scan(n)?;
        let (nothing, odd) = (f64::from_bits(0x7ff8_0000_5bad_0001), AtomicBool::new(false));
        let end = |place: u64| if desc { !place } else { place };
        let fill = |from: usize, out: &mut [u64]| {
            let (mut wholes, mut reals) = ([0i64; BLOCK], [0f64; BLOCK]);
            for (from, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                if read.is_whole() {
                    let own = wholes.get_mut(..out.len()).unwrap_or_default();
                    read.wholes(from, i64::MIN, own);
                    for (o, x) in out.iter_mut().zip(own) {
                        // (two numbers may share a place: more rows than those wanted are then kept, never fewer)
                        *o = end(if *x == i64::MIN {
                            0
                        } else {
                            place_of_double(*x as f64)
                        });
                    }
                    continue;
                }
                let own = reals.get_mut(..out.len()).unwrap_or_default();
                read.reals(from, nothing, own);
                for (o, x) in out.iter_mut().zip(own) {
                    let blank = x.to_bits() == nothing.to_bits();
                    if x.is_nan() && !blank {
                        odd.store(true, Ordering::Relaxed);
                    }
                    *o = end(if blank { 0 } else { place_of_double(*x) });
                }
            }
        };
        let found = first_places(n, take, bicraft_scan::threads_for(n, 0), fill, |_, _| 0);
        let Some(found) = found.filter(|f| f.len() <= FEW_ROWS.get() && !odd.load(Ordering::Relaxed)) else {
            return Ok(None);
        };
        let mut rows: Vec<u32> = found.into_iter().map(|(_, r)| r).collect();
        rows.sort_unstable();
        Ok(Some(rows))
    }

    /// The order key that a column of the table, not read yet, is among its rows `rows`: those of its data are these,
    /// in this order (`true`), or the column was read whole.
    pub(super) fn key_among(
        &mut self,
        (c, desc): (ColId, bool),
        rows: &[u32],
    ) -> Result<Option<(OrderKey, bool)>, Fail> {
        let few: Option<Vec<CellValue>> = match self.unread_column(c) {
            // (with what the list shows of these rows: the blocks of all of them are decompressed at once)
            true => {
                let others: Vec<ColId> = self.listed.iter().copied().filter(|o| *o != c).collect();
                let mut cols = vec![c];
                cols.extend(others.into_iter().filter(|o| self.unread_column(*o)));
                let few = self.few(&cols, rows).and_then(|f| f.into_iter().next());
                let value = |few: &Few, r: &u32| few.value(*r).cloned().unwrap_or(CellValue::Null);
                few.map(|few| rows.iter().map(|r| value(&few, r)).collect())
            }
            false => self.shown_as_read(c, rows)?,
        };
        let Some(few) = few else {
            let t = self.col_table(c)?;
            let key = self.column_key(c, false, desc, t, &FCtx::default())?;
            return Ok(key.map(|k| (k, false)));
        };
        let data = Arc::new(ColData::from_stored(few).map_err(Fail::Miss)?);
        let key = OrderKey {
            column: c,
            lut: Arc::new(Lut::own(c, data.values.len())),
            own: Arc::clone(&data),
            values: data,
            desc,
        };
        Ok(Some((key, true)))
    }

    /// The columns `items` of the rows `rows` of `t`, those that nobody read yet read there alone; `None`: there is
    /// none, or some item is no column of theirs.
    pub(super) fn few_of_rows(
        &mut self,
        (t, rows): (TabId, &[u32]),
        items: &[&Expr],
        s: &Scope,
    ) -> Result<Option<Vec<Held>>, Fail> {
        if rows.is_empty() || rows.len() > FEW_ROWS.get() {
            return Ok(None);
        }
        let mut named = Vec::with_capacity(items.len());
        for e in items {
            match self.column_named(e) {
                Some(of) => named.push(of),
                None => return Ok(None),
            }
        }
        let mut unread: Vec<ColId> = Vec::new();
        for (c, related) in &named {
            if !related && self.col_table(*c)? == t && !unread.contains(c) && self.unread_column(*c) {
                unread.push(*c);
            }
        }
        let Some(few) = (!unread.is_empty()).then(|| self.few(&unread, rows)).flatten() else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(named.len());
        for (c, related) in named {
            let at = unread.iter().position(|u| *u == c && !related);
            out.push(match at.and_then(|at| few.get(at)) {
                Some(few) => {
                    let value = |r: &u32| few.value(*r).map_or(V::Blank, V::of_cell);
                    Held::Vals(Arc::new(rows.iter().map(value).collect()))
                }
                None => {
                    let d = self.col(c)?;
                    match d.by_id().filter(|_| !related) {
                        // (told by the id: no value is numbered for it)
                        Some(value) => {
                            let value = |r: &u32| V::of_cell(&value(*r as usize));
                            Held::Vals(Arc::new(rows.iter().map(value).collect()))
                        }
                        None => match self.column_key(c, related, false, t, s.fc)? {
                            Some(k) => codes_at(&k, rows),
                            None => return Ok(None),
                        },
                    }
                }
            });
        }
        super::hit();
        Ok(Some(out))
    }

    /// The key `e` of the order of the rows of `t` after another key, when it is a column of theirs nobody read yet:
    /// read among the rows that tie alone.
    pub(super) fn later_key(&mut self, e: &Expr, desc: bool, t: TabId) -> Option<OrderBy> {
        let (c, false) = self.column_named(e)? else {
            return None;
        };
        let own = self.cols.get(c)?.table == t;
        (own && self.unread_column(c)).then_some(OrderBy::Unread(c, desc))
    }
}
