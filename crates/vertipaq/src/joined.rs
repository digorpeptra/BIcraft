//! A column put together from the columns of a table's partitions, each loaded by its own query. Texts that a part
//! left where they were read ([`TextPool`]) stay there when no two of the parts are the same: only the codes
//! move. Without it the second partition of a table had every text copied into an allocation of its own.
//!
//! Texts that come back from one partition to another, and numbers, are told apart by their distinct values once these are
//! many: the values of each part are numbered as the rows of a column are ([`GrowingColumn`]), on every thread, and the
//! rows of a part take the codes its values got. One thread looked each of them up in the column.
//!
//! Role: merge column

use crate::coded::Parts;
use crate::codes::Codes;
use crate::encode::Runner;
use crate::growing::{MANY, gather};
use crate::textpool::all_apart;
use crate::{CodedColumn, Error, GrowingColumn, NumberKind, NumberPool, Rows, TextPool, TextRows};

/// The parts of a column, joined in the order of their rows. [`JoinedColumn::finish`] gives the column that
/// [`CodedColumn::append_owned`] of each part makes, to the code.
#[derive(Debug, Default)]
pub struct JoinedColumn {
    column: CodedColumn,
    /// The tag of each text of `column`, one list after the other; none while no part waits.
    tags: Vec<Vec<u32>>,
    /// The parts after it, of texts and blanks alone.
    waiting: Vec<CodedColumn>,
    /// The texts of those.
    texts: usize,
    /// The parts whose values are numbered together; `column` has then no row.
    together: Option<Box<Together>>,
}

/// Parts of many values, or that have some in common: their distinct values one part after the other, as the rows of a column.
#[derive(Debug, Default)]
struct Together {
    values: GrowingColumn,
    /// The codes of each part's rows, and how many values are before its own.
    parts: Vec<(Codes, usize)>,
}

/// Distinct values made rows at once, and rows given their codes at once by a thread.
const AT_ONCE: usize = if cfg!(test) { 64 } else { 1 << 16 };
/// Such pieces of rows made before they are put in the column.
const PIECES: usize = 32;

/// The distinct values of a part, without the blank; `None`: they are of several kinds, or too long.
fn rows_of(values: &Parts, run: Runner<'_>) -> Result<Option<Vec<Rows>>, Error> {
    fn pieces<'a, T: Sync>(all: &'a [T]) -> impl Fn(usize) -> &'a [T] {
        move |i| {
            let from = i.saturating_mul(AT_ONCE);
            let to = from.saturating_add(AT_ONCE).min(all.len());
            all.get(from..to).unwrap_or_default()
        }
    }
    fn texts<'t>(some: impl ExactSizeIterator<Item = &'t str>) -> Option<Rows> {
        let count = some.len() as u32;
        let mut rows = TextRows::of_distinct(some)?;
        rows.put_codes((1..=count).collect());
        // (their hashes are made by this thread)
        rows.tags();
        Some(Rows::Texts(rows))
    }
    fn numbers(pool: &NumberPool, run: Runner<'_>) -> Result<Vec<Option<Rows>>, Error> {
        let all = pool.numbers();
        let piece = pieces(all);
        gather(all.len().div_ceil(AT_ONCE), run, |i| {
            let whole = || piece(i).iter().map(|n| i64::from_le_bytes(*n)).collect();
            let real = || piece(i).iter().map(|n| f64::from_le_bytes(*n)).collect();
            Some(match pool.kind() {
                NumberKind::Int => Rows::Int(whole(), Vec::new()),
                NumberKind::Decimal => Rows::Decimal(whole(), Vec::new()),
                NumberKind::Real => Rows::Real(real(), Vec::new()),
                NumberKind::DateTime => Rows::DateTime(real(), Vec::new()),
            })
        })
    }
    let made = match values {
        Parts::Texts(pool) => gather(pool.len().div_ceil(AT_ONCE), run, |i| {
            let from = i.saturating_mul(AT_ONCE);
            let places = from..from.saturating_add(AT_ONCE).min(pool.len());
            texts(places.map(|place| pool.get(place).unwrap_or_default()))
        })?,
        Parts::Numbers(pool) => numbers(pool, run)?,
        Parts::Cells(cells) => {
            if let Some(pool) = NumberPool::of_cells(cells) {
                numbers(&pool, run)?
            } else {
                let cells = cells.get(1..).unwrap_or_default();
                let piece = pieces(cells);
                gather(cells.len().div_ceil(AT_ONCE), run, |i| {
                    let text = |v: &crate::CellValue| match v {
                        crate::CellValue::Text(t) => Some(t.clone()),
                        _ => None,
                    };
                    let some: Option<Vec<String>> = piece(i).iter().map(text).collect();
                    texts(some?.iter().map(String::as_str))
                })?
            }
        }
    };
    Ok(made.into_iter().collect())
}

impl Together {
    /// Adds `part`; gives it back when its values are not of one kind.
    fn add(&mut self, part: CodedColumn, run: Runner<'_>) -> Result<Option<CodedColumn>, Error> {
        let (values, codes) = part.into_parts();
        let Some(rows) = rows_of(&values, run)? else {
            return CodedColumn::of_parts(values, codes.to_vec()).map(Some);
        };
        drop(values);
        self.parts.push((codes, self.values.len()));
        for rows in rows {
            self.values.append(rows, run)?;
        }
        // (numbered as they double, so that a value of every part is not held once for each)
        let known = self.values.numbered().distinct_len();
        let wait = self.values.len().saturating_sub(self.values.numbered().len());
        if wait > known.saturating_mul(2).max(MANY.get()) {
            self.values.settle(run)?;
        }
        Ok(None)
    }

    fn heap_bytes(&self) -> usize {
        let codes = self.parts.iter().map(|(codes, _)| codes.bytes());
        codes.fold(self.values.heap_bytes(), usize::saturating_add)
    }

    /// The column of every part's rows.
    fn finish(self, run: Runner<'_>) -> Result<CodedColumn, Error> {
        let mut column = self.values.finish(run)?;
        // (the values are the rows of this one until the rows take their place)
        let codes = column.take_codes().to_vec();
        for (part, before) in self.parts {
            let of = codes.get(before..).unwrap_or_default();
            let pieces = part.len().div_ceil(AT_ONCE);
            for first in (0..pieces).step_by(PIECES) {
                let made = gather(PIECES.min(pieces.saturating_sub(first)), run, |i| {
                    let from = first.saturating_add(i).saturating_mul(AT_ONCE);
                    let rows = AT_ONCE.min(part.len().saturating_sub(from));
                    part.map_range(from, rows, |code| {
                        let place = (code as usize).checked_sub(1);
                        place.and_then(|place| of.get(place)).copied().unwrap_or(0)
                    })
                })?;
                column.add_code_blocks(&made, run)?;
            }
        }
        Ok(column)
    }
}

impl JoinedColumn {
    /// The rows joined so far, without the parts that wait.
    pub fn joined(&self) -> &CodedColumn {
        &self.column
    }

    /// Bytes held, about.
    pub fn heap_bytes(&self) -> usize {
        let tags = self.tags.iter().map(|t| t.capacity().saturating_mul(4));
        let waiting = self.waiting.iter().map(CodedColumn::heap_bytes);
        tags.chain(waiting)
            .fold(self.column.heap_bytes(), usize::saturating_add)
            .saturating_add(self.together.as_ref().map_or(0, |t| t.heap_bytes()))
    }

    /// Appends the rows of `part`.
    pub fn append(&mut self, part: CodedColumn, run: Runner<'_>) -> Result<(), Error> {
        if part.is_empty() {
            return Ok(());
        }
        let part = match &mut self.together {
            Some(together) => match together.add(part, run)? {
                None => return Ok(()),
                Some(part) => part,
            },
            None => part,
        };
        if let Some(together) = self.together.take() {
            self.column = together.finish(run)?;
        }
        if self.waits(&part) {
            self.texts = self.texts.saturating_add(part.distinct_len().saturating_sub(1));
            self.waiting.push(part);
            // (every tag is read again each time: as the texts double, not for each of many parts)
            if self.texts >= self.column.distinct_len() {
                self.settle(run)?;
            }
            return Ok(());
        }
        self.settle(run)?;
        self.tags = Vec::new();
        self.look_up(part, run)
    }

    /// Appends the rows of `part`, whose values may be in the column too.
    fn look_up(&mut self, part: CodedColumn, run: Runner<'_>) -> Result<(), Error> {
        if let Some(together) = &mut self.together {
            return match together.add(part, run)? {
                None => Ok(()),
                // (only columns of one kind come here once some are together)
                Some(_) => Err(crate::growing::unfinished()),
            };
        }
        let many = self.column.distinct_len().max(part.distinct_len()) > MANY.get();
        if !many || self.column.is_empty() {
            return self.column.append_owned(part);
        }
        let mut together = Together::default();
        if let Some(column) = together.add(std::mem::take(&mut self.column), run)? {
            self.column = column;
            return self.column.append_owned(part);
        }
        match together.add(part, run)? {
            None => self.together = Some(Box::new(together)),
            Some(part) => {
                self.column = together.finish(run)?;
                self.column.append_owned(part)?;
            }
        }
        Ok(())
    }

    /// Whether `part` may be joined without looking its texts up: the column has its own in a pool, or `part`
    /// does and is the larger, and neither has another kind of value.
    fn waits(&self, part: &CodedColumn) -> bool {
        if self.column.is_empty() {
            return false;
        }
        let (held, more) = (self.column.pool().is_some(), part.pool().is_some());
        let large = held || (more && self.column.distinct_len() <= part.distinct_len());
        large && self.column.is_of_texts() && part.is_of_texts()
    }

    /// The column, every part joined.
    pub fn finish(mut self, run: Runner<'_>) -> Result<CodedColumn, Error> {
        self.settle(run)?;
        match self.together {
            Some(together) => together.finish(run),
            None => Ok(self.column),
        }
    }

    /// Joins the parts that wait.
    fn settle(&mut self, run: Runner<'_>) -> Result<(), Error> {
        let mut waiting = std::mem::take(&mut self.waiting);
        self.texts = 0;
        if waiting.is_empty() {
            return Ok(());
        }
        let mut pools = Vec::with_capacity(waiting.len().saturating_add(1));
        for part in std::iter::once(&mut self.column).chain(&mut waiting) {
            // (only columns of texts wait)
            let Some((pool, _)) = part.take_pool() else {
                return Err(crate::growing::unfinished());
            };
            pools.push(pool);
        }
        for pool in pools.iter().skip(usize::from(!self.tags.is_empty())) {
            self.tags.extend(pool.tags(run)?);
        }
        if !self.apart(&pools, run)? {
            self.tags = Vec::new();
            for (part, pool) in std::iter::once(&mut self.column).chain(&mut waiting).zip(pools) {
                part.set_pool(pool);
            }
            return waiting.into_iter().try_for_each(|part| self.look_up(part, run));
        }
        let mut pools = pools.into_iter();
        let mut all = pools.next().unwrap_or_default();
        for (part, pool) in waiting.into_iter().zip(pools) {
            self.column.add_part(&part, all.len() as u32);
            all.append(&pool);
        }
        all.set_apart(true);
        self.column.set_pool(all);
        Ok(())
    }

    /// Whether no two texts of `pools` are the same, by more than their case.
    fn apart(&self, pools: &[TextPool], run: Runner<'_>) -> Result<bool, Error> {
        let mut starts = Vec::with_capacity(pools.len());
        let mut texts = 0usize;
        for pool in pools {
            starts.push(texts);
            texts = texts.saturating_add(pool.len());
        }
        if texts >= crate::MAX_CODED_DISTINCT {
            return Ok(false);
        }
        let text = |place: usize| {
            let pool = starts.partition_point(|start| *start <= place).checked_sub(1)?;
            let at = place.checked_sub(*starts.get(pool)?)?;
            pools.get(pool)?.get(at).map(str::as_bytes)
        };
        let tags: Vec<&[u32]> = self.tags.iter().map(Vec::as_slice).collect();
        all_apart(&tags, text, run)
    }
}

#[cfg(test)]
#[path = "joined_tests.rs"]
mod tests;
