//! Columns of a table just imported, read as the import kept them, in the plan by blocks (`docs/dev/engine.md`,
//! "Numbers read as they were imported"): the numbers of a column are added up or compared by row, and nobody waits
//! for the code
//! of each. What tells rows apart by a column, counts its different values or leads by it to another table asks for the codes.
//!
//! Role: aggregate column row (import-mode)

use bicraft_env::seams::Seam;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_dax::{Token, TokenKind};
use bicraft_vertipaq::system::Spellings;
use bicraft_vertipaq::{AsRead, CellValue, GrowingColumn, NumberKind, TextBlock, TextWanted, TextsRead};

#[path = "preview_eval_batch_products.rs"]
mod products;
#[path = "preview_eval_batch_shown.rs"]
mod shown;

#[cfg(test)]
pub(in super::super) use products::PRODUCTS;
use products::Product;

use super::super::super::super::store::{ColData, FEW_ROWS, WaitingColumn};
use super::super::super::trace::Kind;
use super::*;
use scan::{Added, OnePass, Part, Total};

/// Fewest rows of a column read so: the codes of fewer are there sooner than they are missed.
pub(super) const LEAST_READ: Seam = crate::preview::seam("batch::asread::LEAST_READ", 1 << 17, 1);

/// Rows for each cell, fewest: a pass over the codes deals with more cells in less memory.
const ROWS_A_CELL: Seam = crate::preview::seam("batch::asread::ROWS_A_CELL", 16, 1);
const MOST_CELLS: Seam = Seam::new("batch::asread::MOST_CELLS", 1 << 20).of(16);

/// Marks which texts of a buffer hold something; `false`: it cannot tell.
pub(in crate::preview::general) type Holds<'f> = dyn Fn(TextBlock<'_>, &mut [bool]) -> bool + Sync + 'f;

/// Numbers compared at once.
const AT_ONCE: usize = 1 << 14;

/// Words looked at before a column's name for the function it is given to.
const MOST_AROUND: usize = 64;

/// Values looked for among the rows of a column, most: past them its codes tell sooner.
const MOST_WANTED: usize = 16;

#[cfg(test)]
thread_local! {
    /// Columns read so since they were counted.
    pub(in super::super) static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Columns whose ends were found among the numbers of their rows, by their codes.
    pub(in super::super) static BY_CODE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Those of them added up for the members that rows lead to.
    pub(in super::super) static SHARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The times one question reads a column so: as many passes take about what its codes do.
const MOST_TIMES: Seam = Seam::new("batch::asread::MOST_TIMES", 8);

/// The aggregations that need no code.
pub(super) fn by_values(agg: Agg) -> bool {
    matches!(agg, Agg::Sum | Agg::Avg | Agg::Min | Agg::Max | Agg::Count)
}

/// The numbers of a column by row, however they are held.
enum ByRow<'a> {
    Read(AsRead<'a>),
    /// The codes of the rows, the number of each from the first one on, and the least and the greatest of whole ones.
    Coded(&'a ColData, NumberKind, &'a [[u8; 8]], (i64, i64)),
    /// Those of two columns, multiplied.
    Product(Product<'a>),
    /// The rows alone, that many: a zero for each, to be counted.
    Rows(usize),
}

impl ByRow<'_> {
    fn len(&self) -> usize {
        match self {
            ByRow::Read(read) => read.len(),
            ByRow::Coded(d, ..) => d.codes.len(),
            ByRow::Product(p) => p.len(),
            ByRow::Rows(n) => *n,
        }
    }

    fn kind(&self) -> NumberKind {
        match self {
            ByRow::Read(read) => read.kind(),
            ByRow::Coded(_, kind, ..) => *kind,
            ByRow::Product(p) => p.kind(),
            ByRow::Rows(_) => NumberKind::Int,
        }
    }

    fn is_whole(&self) -> bool {
        matches!(self.kind(), NumberKind::Int | NumberKind::Decimal)
    }

    fn ends(&self) -> (i64, i64) {
        match self {
            ByRow::Read(read) => read.ends(),
            ByRow::Coded(.., ends) => *ends,
            ByRow::Product(p) => p.ends(),
            ByRow::Rows(_) => (0, 0),
        }
    }

    /// The whole numbers of the rows from `from` on, `blank` for one without.
    fn wholes(&self, from: usize, blank: i64, out: &mut [i64]) {
        match self {
            ByRow::Read(read) => read.wholes(from, blank, out),
            ByRow::Coded(d, _, numbers, _) => coded(d, numbers, from, out, blank, i64::from_le_bytes),
            ByRow::Product(p) => p.wholes(from, blank, out),
            ByRow::Rows(_) => out.fill(0),
        }
    }

    /// The same of doubles.
    fn reals(&self, from: usize, blank: f64, out: &mut [f64]) {
        match self {
            ByRow::Read(read) => read.reals(from, blank, out),
            ByRow::Coded(d, _, numbers, _) => coded(d, numbers, from, out, blank, f64::from_le_bytes),
            ByRow::Product(p) => p.reals(from, blank, out),
            ByRow::Rows(_) => out.fill(0.0),
        }
    }
}

/// The numbers of the rows of `d` from `from` on, by their codes.
fn coded<T: Copy>(
    d: &ColData,
    numbers: &[[u8; 8]],
    from: usize,
    out: &mut [T],
    blank: T,
    of: fn([u8; 8]) -> T,
) {
    let (col, mut room) = (d.codes.col(), Vec::new());
    for (k, out) in out.chunks_mut(AT_ONCE).enumerate() {
        let codes = col.block(
            from.saturating_add(k.saturating_mul(AT_ONCE)),
            out.len(),
            &mut room,
        );
        for (o, code) in out.iter_mut().zip(codes) {
            let number = numbers.get((*code as usize).wrapping_sub(1));
            *o = number.map_or(blank, |n| of(*n));
        }
    }
}

/// The rows for each number of a column, at most, from which its least and its greatest are found among the rows' numbers.
const ROWS_A_NUMBER: usize = 4;

impl Engine<'_, '_> {
    /// Whether the least or the greatest of `c` is found among the numbers of its rows, which have codes: they are many, and nobody
    /// put them in order yet. That order takes a sort of them all, and serves every question after the first; numbers that rise have it
    /// for nothing.
    pub(super) fn ends_by_value(&mut self, agg: Agg, c: ColId) -> bool {
        matches!(agg, Agg::Min | Agg::Max) && self.with_many_numbers(c).is_some()
    }

    fn with_many_numbers(&mut self, c: ColId) -> Option<Arc<ColData>> {
        let info = self.cols.get(c)?;
        let d = match &info.data {
            Some(d) => Arc::clone(d),
            // (ready, and no question of this one read it yet)
            None => {
                let (t, name) = (info.table, info.name.to_lowercase());
                Arc::clone(self.waiting(t)?.waiting.get(&name)?.ready()?)
            }
        };
        let rows = d.codes.len();
        let many = rows >= LEAST_READ.get() && d.values.len() >= rows / ROWS_A_NUMBER;
        let derived = d.derived.get();
        let first = derived.ends_by_row.get().is_none() || self.served.iter().any(|(of, _)| *of == c);
        let unknown = first && derived.ranks.get().is_none() && self.ctx.st.security.is_none();
        let (numbers, kind) = d.values.numbers_held().filter(|_| many && unknown)?;
        let own = self.is_of_its_type(c, kind) && !are_rising(numbers, kind);
        own.then(|| Arc::clone(&d))
    }

    /// The column `c` while its rows wait to be numbered, with these; `None`: it is ready, or nearly: most rows have their codes.
    pub(super) fn as_imported(&mut self, c: ColId) -> Option<(Arc<WaitingColumn>, Arc<GrowingColumn>)> {
        self.while_it_waits(c)
            .filter(|(_, rows)| !rows.is_mostly_numbered())
    }

    /// The same, whatever its rows have.
    fn while_it_waits(&mut self, c: ColId) -> Option<(Arc<WaitingColumn>, Arc<GrowingColumn>)> {
        let info = self.cols.get(c)?;
        // (a role may hide a column, or some of its rows: who reads the codes knows)
        if info.data.is_some() || info.row_number || self.ctx.st.security.is_some() {
            return None;
        }
        let (t, name) = (info.table, info.name.to_lowercase());
        let waiting = Arc::clone(self.waiting(t)?.waiting.get(&name)?);
        // (a question that began to read them so goes on, however many it is the last of)
        let rows = match self.served.iter().find(|(of, _)| *of == c) {
            Some((_, times)) if *times >= MOST_TIMES.get() => return None,
            Some(_) => waiting.as_kept()?,
            None => waiting.as_read()?,
        };
        let whole = Some(rows.len()) == self.rows(t).ok();
        (rows.len() >= LEAST_READ.get() && whole).then_some((waiting, rows))
    }

    /// Notes that the question reads `c`, whose rows are `waiting`, so.
    fn serve(&mut self, c: ColId, waiting: &WaitingColumn) {
        match self.served.iter_mut().find(|(of, _)| *of == c) {
            Some((_, times)) => *times = times.saturating_add(1),
            None => {
                self.served.push((c, 1));
                waiting.serve();
            }
        }
        #[cfg(test)]
        READ.with(|r| r.set(r.get().saturating_add(1)));
    }

    /// The columns that `texts`, a question and its measures, only add up, compare with numbers or look for a text in, by the names they write: each time
    /// they name one, what reads it needs no code. A word missed costs a column made ready before it is asked for.
    pub(in crate::preview) fn only_added(&mut self, texts: &[String]) -> HashSet<ColId> {
        // (whether nothing needs its codes, whether nothing does but expressions over the rows, and whether all that is asked is
        // which rows are blank; last, whether no value of it is looked for)
        let mut met: HashMap<ColId, [bool; 4]> = HashMap::new();
        let mut tables: HashSet<TabId> = HashSet::new();
        for text in texts {
            let tokens = bicraft_dax::tokenize(text);
            for token in &tokens {
                if let TokenKind::Ident(name) | TokenKind::QuotedTable(name) = &token.kind {
                    tables.extend(self.table_id(name));
                }
            }
            let named = self.columns_named(&tokens);
            let of = |i: usize| Around {
                tokens: &tokens,
                at: i,
            };
            for (i, c) in &named {
                // (compared where the values of the column are filtered, it is compared by row)
                let filtered = || named.iter().any(|(k, of_k)| of_k == c && of(*k).is_filtered());
                let blank = of(*i).is_asked_blank();
                let looked_for = of(*i).is_named_among()
                    || blank
                    || of(*i).is_looked_for() && (of(*i).is_within(&["CALCULATE"]) || filtered());
                let by = of(*i).multiplied().and_then(|by| self.col_id(&by.0, &by.1));
                let by_value = of(*i).is_added()
                    || by.is_some_and(|by| self.multiplies_as_read((*c, by)))
                    || of(*i).is_filtered()
                    || looked_for
                    || (of(*i).is_compared() || of(*i).is_searched()) && filtered();
                let now = [by_value, by_value || of(*i).is_computed(), blank, !looked_for];
                let all = met.entry(*c).or_insert([true; 4]);
                all.iter_mut().zip(now).for_each(|(all, now)| *all &= now);
            }
        }
        let added = met.into_iter().filter(|(_, [_, by_row, ..])| *by_row);
        // (a key that leads to tables the question does not name is a column like another)
        let mut related: HashSet<ColId> = HashSet::new();
        let mut leads: HashSet<ColId> = HashSet::new();
        for r in &self.rels {
            for (c, other) in [(r.from, r.to_t), (r.to, r.from_t)] {
                related.insert(c);
                if tables.contains(&other) {
                    leads.insert(c);
                }
            }
        }
        self.unled = related.difference(&leads).copied().collect();
        let related = leads;
        let mut out = HashSet::new();
        let added: Vec<(ColId, [bool; 4])> = added.collect();
        let computed = added.iter().filter(|(_, [by_value, ..])| !by_value);
        let computed: Vec<ColId> = computed.map(|(c, _)| *c).collect();
        let by_row = self.are_read_by_row(&computed);
        for (c, [by_value, _, blank, compared]) in added {
            let kept = match by_value {
                true => {
                    (compared || !self.has_few_values(c))
                        && (self.adds_as_read(c) || self.is_kept_so(c, blank))
                }
                false => by_row && self.is_read_by_row(c),
            };
            if kept && !related.contains(&c) {
                out.insert(c);
            }
        }
        out
    }

    /// Whether `c` may be read as the import kept it.
    pub(in crate::preview::general) fn is_waiting(&mut self, c: ColId) -> bool {
        // (what leads by it to another table needs its codes)
        let related = |r: &super::super::super::Rel| r.from == c || r.to == c;
        let leads = !self.unled.contains(&c) && self.rels.iter().any(related);
        self.store.is_some() && !leads && self.as_imported(c).is_some()
    }

    /// Whether the rows of `c` are there, as the import kept them.
    pub(in crate::preview::general) fn has_rows_waiting(&mut self, c: ColId) -> bool {
        self.store.is_some() && self.while_it_waits(c).is_some()
    }

    /// Whether the rows of `c` can be added up as they are.
    pub(super) fn adds_as_read(&mut self, c: ColId) -> bool {
        let Some((_, rows)) = self.as_imported(c) else {
            return false;
        };
        rows.kind_as_read()
            .is_some_and(|kind| self.is_of_its_type(c, kind))
    }

    /// Whether each chunk of the rows of `c` has its values told apart: its codes are made in little more time than one value is
    /// looked for among the rows, and beside those of other columns.
    fn has_few_values(&mut self, c: ColId) -> bool {
        self.as_imported(c)
            .is_some_and(|(_, rows)| rows.told_apart() && !rows.has_waiting())
    }

    /// Whether the rows of `c` are texts to be read as they are; `blank`: or anything, asked for its blanks alone.
    fn is_kept_so(&mut self, c: ColId, blank: bool) -> bool {
        self.as_imported(c).is_some_and(|(_, rows)| {
            blank && (rows.has_waiting() || !rows.told_apart()) || rows.texts_or_few().is_some()
        })
    }

    /// Whether the sums of any rows of `c`, read as they are, are no error; `None`: it is not read so.
    pub(super) fn adds_exactly_as_read(&mut self, c: ColId) -> Option<bool> {
        let (_, rows) = self.as_imported(c)?;
        let kind = rows.kind_as_read().filter(|kind| self.is_of_its_type(c, *kind))?;
        Some(match kind {
            NumberKind::Decimal => {
                let read = rows.as_read(&crate::pbix_struct::on_pool)?;
                let (least, most) = read.ends();
                let farthest = u128::from(least.unsigned_abs().max(most.unsigned_abs()));
                farthest.saturating_mul(read.len() as u128) <= u128::from(i64::MAX.unsigned_abs())
            }
            _ => true,
        })
    }

    /// The rows of `c`, a column of numbers, as the import kept them, for who puts some of them in order; `None`: its codes are
    /// there, or it holds something else.
    pub(in crate::preview::general) fn numbers_waiting(&mut self, c: ColId) -> Option<Arc<GrowingColumn>> {
        self.store.as_ref()?;
        let (waiting, kept) = self.as_imported(c)?;
        let kind = kept.kind_as_read()?;
        self.is_of_its_type(c, kind).then(|| {
            self.serve(c, &waiting);
            kept
        })
    }

    /// Whether [`Engine::numbers_waiting`] may give the rows of `c`: codes that most of them have are finished sooner than read back.
    pub(in crate::preview::general) fn has_rows_to_order(&mut self, c: ColId) -> bool {
        self.as_imported(c).is_some()
    }

    /// Whether [`Engine::shown_as_read`] may give some rows of `c`, as far as is known without looking at its texts.
    pub(in crate::preview::general) fn may_be_shown_as_read(&mut self, c: ColId) -> bool {
        // (a few rows are as soon read among those that have their codes)
        let Some((_, kept)) = self.while_it_waits(c) else {
            return false;
        };
        match kept.kind_as_read() {
            Some(kind) => self.is_of_its_type(c, kind),
            None => self.text_keys().by_bytes().is_some() && kept.texts_as_read().is_some(),
        }
    }

    /// The values of `c` in the rows `rows` of its table, as the import kept them; `None`: its codes are there, or say which
    /// spelling of a text its column has.
    pub(in crate::preview::general) fn shown_as_read(
        &mut self,
        c: ColId,
        rows: &[u32],
    ) -> Result<Option<Vec<CellValue>>, Fail> {
        let Some((waiting, kept)) = self.while_it_waits(c).filter(|_| rows.len() <= FEW_ROWS.get()) else {
            return Ok(None);
        };
        let made = match kept.texts_as_read() {
            Some(_) if self.col_type(c) != Some(bicraft_model::DataType::String) => None,
            Some(read) => {
                self.tick_scan(kept.len())?;
                shown::texts(&read, rows, &self.text_keys())
            }
            None => (kept.as_read(&crate::pbix_struct::on_pool))
                .filter(|read| self.is_of_its_type(c, read.kind()))
                .and_then(|read| shown::numbers(&read, rows)),
        };
        if made.is_some() {
            bicraft_env::timings::mark("imported column: a few rows read as they were");
            self.serve(c, &waiting);
        }
        Ok(made)
    }

    /// Whether the numbers of `c` are of the kind its type says.
    fn is_of_its_type(&self, c: ColId, kind: NumberKind) -> bool {
        use bicraft_model::DataType;
        matches!(
            (self.col_type(c), kind),
            (Some(DataType::Int64), NumberKind::Int)
                | (Some(DataType::Decimal), NumberKind::Decimal)
                | (Some(DataType::Double), NumberKind::Real)
                | (Some(DataType::DateTime), NumberKind::DateTime)
        )
    }

    /// The columns of the model that `tokens` name with their table, each by the place of its own name.
    fn columns_named(&self, tokens: &[Token]) -> Vec<(usize, ColId)> {
        let name = |k: &TokenKind| match k {
            TokenKind::Ident(n) | TokenKind::QuotedTable(n) => Some(n.clone()),
            _ => None,
        };
        let each = tokens.windows(2).zip(1usize..).filter_map(|(two, i)| {
            let [t, c] = two else { return None };
            let TokenKind::Bracket(c) = &c.kind else {
                return None;
            };
            Some((i, self.col_id(&name(&t.kind)?, c)?))
        });
        each.collect()
    }
}

/// A column's name among the words of a text.
#[derive(Clone, Copy)]
struct Around<'t> {
    tokens: &'t [Token],
    at: usize,
}

impl Around<'_> {
    fn before(&self, k: usize) -> Option<&TokenKind> {
        Some(&self.tokens.get(self.at.checked_sub(k)?)?.kind)
    }

    fn after(&self, k: usize) -> Option<&TokenKind> {
        Some(&self.tokens.get(self.at.checked_add(k)?)?.kind)
    }

    /// Whether it is all that one of the functions `of` is given.
    fn is_given_to(&self, of: &[&str]) -> bool {
        let given = matches!(
            (self.before(2), self.after(1)),
            (Some(TokenKind::LParen), Some(TokenKind::RParen))
        );
        given && self.calls(3, of)
    }

    /// Whether one of the functions `of` is named `k` words before.
    fn calls(&self, k: usize, of: &[&str]) -> bool {
        matches!(self.before(k), Some(TokenKind::Ident(f)) if of.iter().any(|n| f.eq_ignore_ascii_case(n)))
    }

    /// Whether a text written out is looked for in it.
    fn is_searched(&self) -> bool {
        let text = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Str(_)));
        let comma = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Comma));
        comma(self.before(2)) && text(self.before(3)) && self.calls(5, &["SEARCH"])
            || self.calls(3, &["CONTAINSSTRING"]) && comma(self.after(1)) && text(self.after(2))
    }

    /// Whether it is a part of an expression over the rows of its table: beside an operator, or given to a function of such.
    fn is_computed(&self) -> bool {
        let op = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op(_)));
        if op(self.before(2)) || op(self.after(1)) {
            return true;
        }
        self.is_within(&[
            "IF", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "DIVIDE", "ABS", "ROUND", "INT", "COALESCE",
        ])
    }

    /// Whether the call it is an argument of, or a part of one, is of one of the functions `of`.
    fn is_within(&self, of: &[&str]) -> bool {
        let mut open = 0usize;
        for k in 2..MOST_AROUND {
            match self.before(k) {
                Some(TokenKind::RParen) => open = open.saturating_add(1),
                Some(TokenKind::LParen) if open == 0 => return self.calls(k.saturating_add(1), of),
                Some(TokenKind::LParen) => open = open.saturating_sub(1),
                Some(_) => {}
                None => break,
            }
        }
        false
    }

    /// Whether it is to be a text written out, or one of a list.
    fn is_looked_for(&self) -> bool {
        match self.after(1) {
            Some(TokenKind::Op("=" | "==")) => matches!(self.after(2), Some(TokenKind::Str(_))),
            Some(TokenKind::Ident(word)) if word.eq_ignore_ascii_case("IN") => {
                matches!(self.after(2), Some(TokenKind::LBrace))
            }
            _ => false,
        }
    }

    /// The table and the column it is multiplied by, where an iterator adds up nothing else: `SUMX(T, T[a] * T[b])`.
    fn multiplied(&self) -> Option<(String, String)> {
        let iterates = |k: usize| self.calls(k, &["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
        let times = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op("*")));
        let closes = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::RParen));
        let (t, c) = if iterates(5) && times(self.after(1)) && closes(self.after(4)) {
            (self.after(2)?, self.after(3)?)
        } else if iterates(8) && times(self.before(2)) && closes(self.after(1)) {
            (self.before(4)?, self.before(3)?)
        } else {
            return None;
        };
        match (t, c) {
            (TokenKind::Ident(t) | TokenKind::QuotedTable(t), TokenKind::Bracket(c)) => {
                Some((t.clone(), c.clone()))
            }
            _ => None,
        }
    }

    fn is_added(&self) -> bool {
        self.is_given_to(&["SUM", "AVERAGE", "MIN", "MAX", "COUNT"])
    }

    /// Whether values written out are given to it, `TREATAS({…}, T[c])`.
    fn is_named_among(&self) -> bool {
        matches!(
            (self.before(3), self.before(2), self.after(1)),
            (
                Some(TokenKind::RBrace),
                Some(TokenKind::Comma),
                Some(TokenKind::RParen)
            )
        )
    }

    /// Whether a condition of its own, after another argument, asks whether it is blank.
    fn is_asked_blank(&self) -> bool {
        self.is_given_to(&["ISBLANK"])
    }

    /// Whether its values, those shown or all, are what a `FILTER` goes through ([`Engine::filter_codes_arg`]).
    fn is_filtered(&self) -> bool {
        self.is_given_to(&["VALUES", "DISTINCT", "ALL"]) && self.calls(5, &["FILTER"])
            || self.is_given_to(&["VALUES"]) && self.calls(5, &["KEEPFILTERS"]) && self.calls(7, &["FILTER"])
    }

    /// Whether it is compared with a number.
    fn is_compared(&self) -> bool {
        let order = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op("<" | "<=" | ">" | ">=" | "=")));
        let number = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Number(_)));
        let sign = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op("-")));
        order(self.after(1)) && (number(self.after(2)) || sign(self.after(2)) && number(self.after(3)))
            || order(self.before(2)) && number(self.before(3))
    }
}

impl Engine<'_, '_> {
    /// The filter on `c` that keeps its values from the first of `between` to the last, and the blank if `blank`, compared by
    /// row; `with_row`: the blank row that unmatched rows of other tables lead to is among the values. `None`: its codes are there,
    /// or tell.
    pub(in crate::preview::general) fn between_as_read(
        &mut self,
        c: ColId,
        between: (f64, f64),
        (blank, with_row): (bool, bool),
    ) -> Result<Option<Filter>, Fail> {
        // (what removes a filter on a date key looks for one on its values)
        if self.is_date_key(c) {
            return Ok(None);
        }
        let Some((waiting, rows)) = self.as_imported(c) else {
            return Ok(None);
        };
        let Some(read) = rows
            .as_read(&crate::pbix_struct::on_pool)
            .filter(|r| self.is_of_its_type(c, r.kind()))
        else {
            return Ok(None);
        };
        let n = read.len();
        let (low, high) = between;
        let (blanks, strange) = (AtomicBool::new(false), AtomicBool::new(false));
        if read.is_whole() {
            let (least, most) = read.ends();
            if !whole::is_small(least) || !whole::is_small(most) {
                return Ok(None);
            }
        }
        // (what is no number is a value, which its comparisons tell)
        let mut kept = pool::filled(n, |from, out: &mut [bool]| {
            for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
                let (none, odd) = read.within(from, (low, high), blank, out);
                if none {
                    blanks.store(true, Ordering::Relaxed);
                }
                if odd {
                    strange.store(true, Ordering::Relaxed);
                }
            }
        });
        self.tick_scan(n)?;
        if strange.into_inner() {
            return Ok(None);
        }
        let t = self.col_table(c)?;
        let held = blanks.into_inner() || with_row && self.has_blank_row(t)?;
        kept.push(blank && held);
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps its blanks, or its values and not them; `with_row` as for [`Engine::between_as_read`].
    pub(in crate::preview::general) fn blanks_as_read(
        &mut self,
        c: ColId,
        blank: bool,
        with_row: bool,
    ) -> Result<Option<Filter>, Fail> {
        if self.is_date_key(c) {
            return Ok(None);
        }
        // (rows that have codes, or chunks that do, are numbered in no more time, beside the other columns)
        let Some((waiting, rows)) = self
            .as_imported(c)
            .filter(|(_, rows)| rows.has_waiting() || !rows.told_apart())
        else {
            return Ok(None);
        };
        let n = rows.len();
        self.tick_scan(n)?;
        let read = rows.blanks_as_read();
        let mut starts = Vec::with_capacity(read.len());
        let mut all = 0usize;
        for piece in &read {
            starts.push(all);
            all = all.saturating_add(piece.len());
        }
        let blanks = AtomicBool::new(false);
        let mut kept = pool::filled(n, |from, out: &mut [bool]| {
            let mut k = starts.partition_point(|start| *start <= from).saturating_sub(1);
            let (mut rest, mut row) = (out, from);
            while !rest.is_empty()
                && let Some((start, piece)) = starts.get(k).zip(read.get(k))
            {
                k = k.saturating_add(1);
                let at = row.saturating_sub(*start);
                let (now, after) = rest.split_at_mut(piece.len().saturating_sub(at).min(rest.len()));
                row = row.saturating_add(now.len());
                rest = after;
                if piece.has_none() {
                    now.fill(!blank);
                    continue;
                }
                piece.fill(at, now);
                if now.contains(&true) {
                    blanks.store(true, Ordering::Relaxed);
                }
                if !blank {
                    now.iter_mut().for_each(|o| *o = !*o);
                }
            }
        });
        let held = blanks.into_inner() || with_row && self.has_blank_row(self.col_table(c)?)?;
        kept.push(blank && held);
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps the values `wanted`, looked for among its rows; `None`: its codes are there, or tell.
    pub(in crate::preview::general) fn among_as_read<'v>(
        &mut self,
        c: ColId,
        wanted: impl Iterator<Item = &'v V>,
    ) -> Result<Option<Filter>, Fail> {
        let mut texts: Vec<&str> = Vec::new();
        let mut number = None;
        for v in wanted {
            match v {
                // (an empty text may be a blank to who asks)
                V::Text(t) if !t.is_empty() && number.is_none() => {
                    if !texts.contains(&t.as_str()) {
                        texts.push(t);
                    }
                    if texts.len() > MOST_WANTED {
                        return Ok(None);
                    }
                }
                V::Num(x) if texts.is_empty() && x.is_finite() && number.is_none_or(|n| n == *x) => {
                    number = Some(*x);
                }
                _ => return Ok(None),
            }
        }
        if !self.is_waiting(c) || self.has_few_values(c) {
            return Ok(None);
        }
        if let Some(x) = number {
            use bicraft_model::DataType;
            return match self.col_type(c) {
                Some(DataType::Int64 | DataType::Double) => self.between_as_read(c, (x, x), (false, false)),
                _ => Ok(None),
            };
        }
        let keys = self.text_keys();
        let wanted: Option<Vec<TextWanted<'_>>> = texts.iter().map(|t| keys.wanted(t)).collect();
        let Some(wanted) = wanted.filter(|wanted| !wanted.is_empty()) else {
            return Ok(None);
        };
        let Some((waiting, rows)) = self.as_imported(c) else {
            return Ok(None);
        };
        let n = rows.len();
        let found = match waiting.found(&texts) {
            Some(found) => found,
            None => {
                let Some(read) = rows.texts_as_stored() else {
                    return Ok(None);
                };
                self.tick_scan(n)?;
                let of = |i: usize| read.get(i).map(|piece| piece.rows_of(&wanted));
                let Some(own) = pool::map(read.len(), of) else {
                    return Ok(None);
                };
                let (mut found, mut from) = (Vec::new(), 0usize);
                for (piece, own) in read.iter().zip(own) {
                    found.extend(
                        own.unwrap_or_default()
                            .into_iter()
                            .map(|row| from.saturating_add(row)),
                    );
                    from = from.saturating_add(piece.len());
                }
                let found = Arc::new(found);
                waiting.keep_found(&texts, &found);
                found
            }
        };
        let mut kept = vec![false; n.saturating_add(1)];
        for row in found.iter() {
            if let Some(kept) = kept.get_mut(*row) {
                *kept = true;
            }
        }
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps the texts `holds` marks among those of a buffer, or, where it cannot tell, those of which `alone`
    /// says so, and the blank as [`Engine::between_as_read`] does; `sought`: the letters looked for, small ones, when they are known. `None`:
    /// its codes are there, or tell.
    pub(in crate::preview::general) fn holding_as_read(
        &mut self,
        c: ColId,
        (holds, alone): (&Holds<'_>, &(dyn Fn(&str) -> bool + Sync)),
        sought: Option<&[char]>,
        (blank, with_row): (bool, bool),
    ) -> Result<Option<Filter>, Fail> {
        let Some((waiting, rows)) = self.as_imported(c) else {
            return Ok(None);
        };
        // (of two texts that a column takes for one, only the case of a letter in ASCII differs, or a language says it)
        let keys = self.text_keys();
        let spellings = match keys.by_bytes() {
            Some(_) => None,
            None => match sought.and_then(|sought| keys.spellings(sought)) {
                Some(spellings) => Some(spellings),
                None => return Ok(None),
            },
        };
        let Some(read) = rows.texts_or_few() else {
            return Ok(None);
        };
        let n = rows.len();
        self.tick_scan(n)?;
        let (blanks, other) = (AtomicBool::new(false), AtomicBool::new(false));
        let mut kept = Vec::with_capacity(n.saturating_add(1));
        kept.resize(n, false);
        let mut rest = kept.as_mut_slice();
        let mut parts = Vec::with_capacity(read.len());
        for piece in &read {
            let (now, after) = rest.split_at_mut(piece.len().min(rest.len()));
            parts.push(now);
            rest = after;
        }
        let done = pool::each(parts, |i, out: &mut [bool]| {
            let Some(piece) = read.get(i) else { return };
            // (whichever spelling of a text its column keeps, the text looked for is in it or not)
            let mut held = vec![false; piece.kept().saturating_add(1)];
            let Some((first, texts)) = held.split_first_mut() else {
                return;
            };
            if spellings.is_some_and(|spellings| !agree(spellings, piece)) {
                return other.store(true, Ordering::Relaxed);
            }
            // (`false`: nothing is marked)
            if !piece.block().is_some_and(|block| holds(block, texts)) {
                // (each is looked at by itself)
                for (i, t) in texts.iter_mut().enumerate() {
                    *t = piece.text(i).is_some_and(alone);
                }
            }
            *first = blank;
            let mut out = out.iter_mut();
            piece.each_codes(|codes| {
                if codes.contains(&0) {
                    blanks.store(true, Ordering::Relaxed);
                }
                for (code, o) in codes.iter().zip(&mut out) {
                    *o = held.get(*code as usize).copied().unwrap_or(false);
                }
            });
        });
        if !done || other.into_inner() {
            return Ok(None);
        }
        let held = blanks.into_inner() || with_row && self.has_blank_row(self.col_table(c)?)?;
        kept.push(blank && held);
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps the rows `kept`.
    fn kept_as_read(&mut self, c: ColId, kept: Vec<bool>, waiting: &WaitingColumn) -> Result<Filter, Fail> {
        bicraft_env::timings::mark("imported column: compared as it was read");
        let (n, kept) = (kept.len(), Arc::new(kept));
        self.hold_mask(&kept, &move || format!("a row mask of {n} rows"))?;
        self.serve(c, waiting);
        Ok(Filter {
            table: self.col_table(c)?,
            cols: Arc::new(vec![c]),
            kind: FKind::Rows(kept),
        })
    }
}

impl Run<'_, '_, '_> {
    /// The rows of the table of `c`, while `c` waits, for each of `count` groups of `cols` under `base`, when neither reaches the
    /// table: they are known without a column. `None`: counted by codes.
    fn rows_as_read(&mut self, c: ColId, base: &FCtx, cols: &[ColId], count: usize) -> Out<Option<Column>> {
        if self.eng.while_it_waits(c).is_none() {
            return Ok(None);
        }
        let t = self.eng.col_table(c)?;
        let reach = self.eng.reach(base, t)?;
        let reaches = |t: TabId| reach.get(t).copied().unwrap_or(true);
        if base.filters.iter().any(|f| reaches(f.table)) {
            return Ok(None);
        }
        for g in cols {
            if reaches(self.eng.col_table(*g)?) {
                return Ok(None);
            }
        }
        let rows = match self.eng.rows(t)? {
            0 => V::Blank,
            n => V::Num(n as f64),
        };
        Ok(Some(built(count, |_| Ok(rows.clone()))))
    }

    /// `agg(c)` for each combination of codes, the numbers of `c` read as the import kept them; `None`: its codes are there or
    /// are needed.
    pub(super) fn of_combos_as_read(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Option<Column>> {
        if agg == Agg::CountRows {
            if let Some(made) = self.rows_as_read(c, base, cols, combos.len())? {
                return Ok(Some(made));
            }
            // (which rows are counted, the filters and the cells tell: no column of ten million values is numbered for it)
            if self.eng.as_imported(c).is_none() {
                return Ok(None);
            }
            let t = self.eng.col_table(c)?;
            let n = self.eng.rows(t)?;
            return self.added_by_combos((Agg::Count, &[c]), &ByRow::Rows(n), base, cols, combos);
        }
        if !by_values(agg) {
            return Ok(None);
        }
        let imported = self.eng.as_imported(c);
        let ready = match (&imported, agg) {
            (None, Agg::Min | Agg::Max) => self.eng.with_many_numbers(c),
            _ => None,
        };
        let read = match (&imported, &ready) {
            (Some((_, rows)), _) => rows.as_read(&crate::pbix_struct::on_pool).map(ByRow::Read),
            (None, Some(d)) => numbers_by_code(d),
            (None, None) => None,
        };
        let Some(read) = read else {
            return Ok(None);
        };
        let dates = read.kind() == NumberKind::DateTime;
        if !self.eng.is_of_its_type(c, read.kind()) || dates && matches!(agg, Agg::Sum | Agg::Avg) {
            return Ok(None);
        }
        let Some(made) = self.added_by_combos((agg, &[c]), &read, base, cols, combos)? else {
            return Ok(None);
        };
        if let Some((waiting, _)) = &imported {
            self.eng.serve(c, waiting);
        }
        if let Some(d) = &ready {
            // (the rest of this question goes on so)
            let _ = d.derived.get().ends_by_row.set(());
            if !self.eng.served.iter().any(|(of, _)| *of == c) {
                self.eng.served.push((c, 1));
            }
            #[cfg(test)]
            BY_CODE.with(|r| r.set(r.get().saturating_add(1)));
        }
        Ok(Some(made))
    }

    /// `agg` of the numbers `read`, those of the columns `of` of one table, for each combination of codes.
    fn added_by_combos(
        &mut self,
        (agg, of): (Agg, &[ColId]),
        read: &ByRow<'_>,
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Option<Column>> {
        let Some(c) = of.first() else {
            return Ok(None);
        };
        let dates = read.kind() == NumberKind::DateTime;
        let (t, n) = (self.eng.col_table(*c)?, read.len());
        // (values of the column itself that a filter keeps are told by their codes)
        let by_code = |f: &Filter| {
            matches!(f.kind, FKind::Codes(_) | FKind::Code(_) | FKind::Limits(_))
                && f.cols.iter().any(|c| of.contains(c))
        };
        if base.filters.iter().any(by_code) {
            return Ok(None);
        }
        let by = self.eng.read_unmade(base, t, cols)?;
        // (the groups of the members a row leads to are added to each of them)
        let classes = match by.fanned.is_empty() {
            true => None,
            false => match self.eng.by_classes(t, &by)? {
                Some(classes) => Some(classes),
                None => return Ok(None),
            },
        };
        let keys = classes.as_ref().map_or(&by.keys, |classes| &classes.scanned);
        // (a class of members is no code of a column, and is told by that of one)
        if by.keys.iter().any(|(_, l)| l.numbers_rows()) || keys.iter().any(|(_, l)| l.has_ids()) {
            return Ok(None);
        }
        let cells = keys
            .iter()
            .try_fold(1usize, |n, (_, l)| n.checked_mul(l.card.max(1)));
        let Some(cells) =
            cells.filter(|n| *n <= (read.len() / ROWS_A_CELL.get()).clamp(16, MOST_CELLS.get()))
        else {
            return Ok(None);
        };
        if self.eng.tracing() {
            let groups: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
            self.eng
                .trace_begin(Kind::Aggregate(agg), t, of, &groups, &by.base.filters);
        }
        let made = self.added_as_read(agg, read, keys, (&by.base, t, cells), dates);
        let answered = matches!(&made, Ok(Some(_)));
        self.eng.trace_end(answered, answered.then_some(cells));
        let Some(made) = made? else { return Ok(None) };
        let (totals, digits) = match &classes {
            Some(classes) => match self.eng.dealt(classes, made)? {
                Some(totals) => {
                    #[cfg(test)]
                    SHARED.with(|r| r.set(r.get().saturating_add(1)));
                    (totals, classes.cards.clone())
                }
                None => return Ok(None),
            },
            None => {
                let mut totals: Vec<Total> = vec![Total::None; cells];
                for cell in made {
                    let slot = totals.get_mut(cell.cell);
                    if let (Some(slot), Some(total)) = (slot, cell.totals.into_iter().next()) {
                        *slot = total;
                    }
                }
                let digits = by.keys.iter().zip(&by.pos);
                (totals, digits.map(|((_, l), at)| (*at, l.card.max(1))).collect())
            }
        };
        let count = combos.len();
        self.step(count.saturating_add(n / TASK.get()), count.saturating_mul(16))?;
        let kind = read.kind();
        let cells = (0..count).map(|i| {
            let codes = combos.get(i).unwrap_or(&[]);
            digits.iter().try_fold(0usize, |cell, (at, card)| {
                // (a value that no row leads to)
                let code = codes.get(*at).map(|c| *c as usize).filter(|c| c < card)?;
                cell.checked_mul(*card)?.checked_add(code)
            })
        });
        let cells: Vec<Option<usize>> = cells.collect();
        Ok(Some(built(count, |i| {
            match cells.get(i).copied().flatten().and_then(|c| totals.get(c)) {
                Some(total) => value(agg, total, kind),
                None => Ok(V::Blank),
            }
        })))
    }

    /// The cells of the rows of `read` that `base` shows, by the columns `keys`, and what they add up to.
    fn added_as_read(
        &mut self,
        agg: Agg,
        read: &ByRow<'_>,
        keys: &[(ColId, Arc<Lut>)],
        (base, t, cells): (&FCtx, TabId, usize),
        dates: bool,
    ) -> Out<Option<Vec<scan::Cell>>> {
        let n = read.len();
        let mask = self.eng.mask(base, t)?;
        if mask.as_ref().is_some_and(|m| m.len() < n) {
            return Ok(None);
        }
        let mut data = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            l.make();
            data.push(self.eng.col(l.reads())?);
        }
        // (adding by code reads a zero as the first zero of the column, whichever sign this one has: it tells in what is a zero)
        let odd = AtomicBool::new(false);
        let whole = |from: usize, out: &mut [i64]| read.wholes(from, Added::NO_WHOLE, out);
        let real = |from: usize, out: &mut [f64]| {
            read.reals(from, f64::from_bits(Added::NO_REAL), out);
            if out.iter().any(|x| x.to_bits() == (-0.0f64).to_bits()) {
                odd.store(true, Ordering::Relaxed);
            }
        };
        let added = match read.is_whole() && !dates {
            true => Added::MadeWhole(&whole, read.ends()),
            false => Added::Made(&real),
        };
        let pass = OnePass {
            rows: n,
            parts: (keys.iter().zip(&data))
                .map(|((_, l), d)| Part::new(d.codes.col(), d.values.len(), l.card, |codes| l.grouped(codes)))
                .collect(),
            masks: mask.iter().filter_map(|m| m.get(..n)).collect(),
            added: vec![added],
            ..OnePass::default()
        };
        self.step(n, cells.saturating_mul(pass.cell_bytes()))?;
        let made = pass.run();
        bicraft_env::timings::mark("imported column: added up as it was read");
        drop(pass);
        let zero = |t: &Total| match t {
            Total::Real { sum, ends, .. } => match agg {
                Agg::Count => false,
                Agg::Min => ends.0 == 0.0,
                Agg::Max => ends.1 == 0.0,
                _ => sum.value() == 0.0,
            },
            _ => false,
        };
        // (a product that no number of its type holds is an error, or a number of another type)
        if matches!(read, ByRow::Product(p) if p.is_past()) {
            return Ok(None);
        }
        let odd = odd.into_inner();
        Ok(made.filter(|cells| !(odd && cells.iter().any(|c| c.totals.iter().any(zero)))))
    }
}

/// Whether the texts of `piece` that others are one with hold what is sought when these do.
fn agree(spellings: Spellings, piece: &TextsRead<'_>) -> bool {
    match piece.block().filter(|block| block.gap == 0) {
        Some(block) => {
            let last = block.ends.last().map_or(block.start, |end| *end);
            (block.all.get(block.start as usize..last as usize)).is_some_and(|texts| spellings.agree(texts))
        }
        None => (0..piece.kept()).all(|place| {
            piece
                .text(place)
                .is_some_and(|text| spellings.agree(text.as_bytes()))
        }),
    }
}

/// Whether each number is no less than the one before it.
fn are_rising(numbers: &[[u8; 8]], kind: NumberKind) -> bool {
    match kind {
        NumberKind::Int | NumberKind::Decimal => numbers.is_sorted_by_key(|n| i64::from_le_bytes(*n)),
        NumberKind::Real | NumberKind::DateTime => {
            numbers.is_sorted_by(|a, b| f64::from_le_bytes(*a) <= f64::from_le_bytes(*b))
        }
    }
}

/// The numbers of the rows of `d`, which has codes.
fn numbers_by_code(d: &ColData) -> Option<ByRow<'_>> {
    const PART: usize = 1 << 16;
    let (numbers, kind) = d.values.numbers_held()?;
    let ends = |part: usize| {
        let from = part.saturating_mul(PART);
        let some = numbers.get(from..from.saturating_add(PART).min(numbers.len()));
        let some = some.unwrap_or_default().iter().map(|n| i64::from_le_bytes(*n));
        some.fold((i64::MAX, i64::MIN), |(lo, hi), n| (lo.min(n), hi.max(n)))
    };
    let whole = matches!(kind, NumberKind::Int | NumberKind::Decimal);
    let parts = if whole { numbers.len().div_ceil(PART) } else { 0 };
    let ends = pool::map(parts, ends)?.into_iter();
    let ends = ends.fold((i64::MAX, i64::MIN), |all, some| {
        (all.0.min(some.0), all.1.max(some.1))
    });
    Some(ByRow::Coded(
        d,
        kind,
        numbers,
        if ends.0 > ends.1 { (0, 0) } else { ends },
    ))
}

/// What the numbers of a cell give, as the store's sums by code do.
fn value(agg: Agg, t: &Total, kind: NumberKind) -> Result<V, Wrong> {
    let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
    Ok(match t {
        Total::None => V::Blank,
        Total::Whole { sum, ends, rows, .. } => {
            let of = |x: i64| match kind {
                NumberKind::Decimal => V::Cur(x),
                _ => V::of_cell(&CellValue::Int(x)),
            };
            let units = |x: Option<i128>| V::amount_of(x).map_err(Fail::from);
            match agg {
                Agg::Count => blank_or(*rows),
                Agg::Min => of(ends.0),
                Agg::Max => of(ends.1),
                Agg::Avg if kind == NumberKind::Decimal => {
                    units(currency::div_wide(*sum, i128::from(*rows)))?
                }
                Agg::Avg => V::Num(*sum as f64 / *rows as f64),
                _ if kind == NumberKind::Decimal => units(Some(*sum))?,
                _ => V::whole_result(*sum),
            }
        }
        Total::Real { sum, ends, rows } => {
            let of = |x: f64| match kind {
                NumberKind::DateTime => V::Date(x),
                _ => V::Num(x),
            };
            match agg {
                Agg::Count => blank_or(*rows),
                Agg::Min => of(ends.0),
                Agg::Max => of(ends.1),
                Agg::Avg => V::Num(sum.value() / *rows as f64),
                _ => V::Num(sum.value()),
            }
        }
    })
}
