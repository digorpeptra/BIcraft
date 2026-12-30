//! A column put together from the columns of a table's partitions, each loaded by its own query. Texts that a part
//! left where they were read ([`TextPool`]) stay there when no two of the parts are the same: only the codes
//! move. Without it the second partition of a table had every text copied into an allocation of its own.
//!
//! Role: merge column

use crate::encode::Runner;
use crate::textpool::all_apart;
use crate::{CodedColumn, Error, TextPool};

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
    /// Two parts have a text in common: the others are looked up as they come.
    repeats: bool,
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
    }

    /// Appends the rows of `part`.
    pub fn append(&mut self, part: CodedColumn, run: Runner<'_>) -> Result<(), Error> {
        if part.is_empty() {
            return Ok(());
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
        self.column.append_owned(part)
    }

    /// Whether `part` may be joined without looking its texts up: the column has its own in a pool, or `part`
    /// does and is the larger, and neither has another kind of value.
    fn waits(&self, part: &CodedColumn) -> bool {
        if self.repeats || self.column.is_empty() {
            return false;
        }
        let (held, more) = (self.column.pool().is_some(), part.pool().is_some());
        let large = held || (more && self.column.distinct_len() <= part.distinct_len());
        large && self.column.is_of_texts() && part.is_of_texts()
    }

    /// The column, every part joined.
    pub fn finish(mut self, run: Runner<'_>) -> Result<CodedColumn, Error> {
        self.settle(run)?;
        Ok(self.column)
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
            self.repeats = true;
            self.tags = Vec::new();
            for (part, pool) in std::iter::once(&mut self.column).chain(&mut waiting).zip(pools) {
                part.set_pool(pool);
            }
            return waiting
                .into_iter()
                .try_for_each(|part| self.column.append_owned(part));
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
