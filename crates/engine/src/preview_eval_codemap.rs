//! What each code of a table's column gives in a column it leads to: the grouping codes of a foreign key
//! ([`super::Lut`]). Made when it is first read whole; until then a code is followed alone.
//!
//! A table by the town, the birth date and the name of ten million members reads the dates and names of the
//! few members of its first towns: a map of every key to its date and its name cost more than the rest of
//! the question (`docs/dev/column-store.md`, "Relationships and big dimensions").
//!
//! Role: find column relationship (fast-path)

use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use super::super::super::store::ColData;
use super::scan;
use bicraft_scan::pool::Once as _;

/// Rows of a table read in order in the time one is looked up from a key.
const ROWS_PER_KEY: usize = 8;

/// A step over a many-to-one relationship: the code of the key on the one side for each code before it, and
/// what is read in the key's row. Each key has one row, in the order of its code.
pub(super) type Step = (Arc<Vec<u32>>, Arc<ColData>);

/// The code each of `len` codes gives.
pub(super) struct CodeMap {
    len: usize,
    made: OnceLock<Vec<u32>>,
    /// From the first column to the one whose codes are given; empty: `made` from the start.
    steps: Vec<Step>,
}

impl std::fmt::Debug for CodeMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CodeMap({} codes, {} steps, made: {})",
            self.len,
            self.steps.len(),
            self.made.get().is_some()
        )
    }
}

impl From<Vec<u32>> for CodeMap {
    fn from(codes: Vec<u32>) -> CodeMap {
        CodeMap {
            len: codes.len(),
            made: OnceLock::from(codes),
            steps: Vec::new(),
        }
    }
}

impl CodeMap {
    /// The codes at the end of `steps`, one at least.
    pub(super) fn through(steps: Vec<Step>) -> CodeMap {
        CodeMap {
            len: steps.first().map_or(0, |(keys, _)| keys.len()),
            made: OnceLock::new(),
            steps,
        }
    }

    /// How many codes it maps (it is not made for that).
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// What `code` gives; 0 (the blank row) when nothing matches it.
    pub(super) fn at(&self, code: u32) -> u32 {
        match self.made.get() {
            Some(made) => made.get(code as usize).copied().unwrap_or(0),
            None => self.follow(code),
        }
    }

    fn follow(&self, code: u32) -> u32 {
        let mut code = code;
        for (keys, column) in &self.steps {
            // (the key's code 0 is no row, and no key at all is past them)
            let row = keys.get(code as usize).and_then(|k| k.checked_sub(1));
            code = row.and_then(|r| column.codes.get(r as usize)).unwrap_or(0);
        }
        code
    }

    fn make(&self) -> Vec<u32> {
        let rows = self.steps.iter().map(|(_, c)| c.codes.len()).max().unwrap_or(0);
        if self.len.saturating_mul(ROWS_PER_KEY) <= rows {
            let code = |i: usize| self.follow(u32::try_from(i).unwrap_or(u32::MAX));
            return scan::pool::table(self.len, code);
        }
        // the code each row of the last table gives, then those of the table before
        let mut next: Option<Vec<u32>> = None;
        for (keys, column) in self.steps.iter().rev() {
            let given = |c: u32| match &next {
                Some(next) => next.get(c as usize).copied().unwrap_or(0),
                None => c,
            };
            let rows: Vec<u32> = scan::mapped(column.codes.col_kept(), given);
            next = Some(scan::pool::table(keys.len(), |code| {
                let row = keys.get(code).and_then(|k| k.checked_sub(1));
                row.and_then(|r| rows.get(r as usize).copied()).unwrap_or(0)
            }));
        }
        next.unwrap_or_default()
    }
}

impl Deref for CodeMap {
    type Target = [u32];

    fn deref(&self) -> &[u32] {
        self.made.once(|| self.make())
    }
}
