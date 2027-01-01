//! What the scans read, counted: the scans, the blocks and values taken out of the columns and the
//! passes over them (`docs/dev/checks.md`, "The engine's work, counted"). A test compares the counts of some
//! sixty questions with a reviewed file, since a machine shared with others times nothing well.
//!
//! Role: measure column
//!
//! Only the feature `count-work`, which the engine's tests turn on, counts: without it the hooks
//! are empty and a build has nothing of them. The counts belong to the thread that reads, and those of a
//! loop's tasks go to the thread that started it ([`Shared`]): work done twice by two of them is seen. With one
//! thread asked for ([`super::set_threads`]), the feature runs every task of a loop on the thread that
//! started it, so that they are the same on every machine.

#[cfg(feature = "count-work")]
use std::{cell::RefCell, collections::HashMap};

/// The reads of this thread since [`take`].
#[cfg(feature = "count-work")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Work {
    /// Scans started: a selection and a grouping run over the rows.
    pub scans: u64,
    /// Times a column was read from its rows on, or again from rows before those last read.
    pub passes: u64,
    /// Blocks of at most [`super::BLOCK`] values read from a column.
    pub blocks: u64,
    /// Values read, in blocks or one by one.
    pub values: u64,
}

#[cfg(feature = "count-work")]
thread_local! {
    /// The counts, and the row each column was last read from.
    static WORK: RefCell<(Work, HashMap<usize, usize>)> = RefCell::default();
}

/// The counts of this thread, which start again from nothing.
#[cfg(feature = "count-work")]
pub fn take() -> Work {
    WORK.with(|w| w.take().0)
}

/// What the tasks of a loop read on other threads than the one that started it.
#[derive(Default)]
pub(crate) struct Shared {
    #[cfg(feature = "count-work")]
    read: std::sync::Mutex<Work>,
}

impl Shared {
    /// Runs a task, whose reads on this thread are kept for the one that started the loop.
    #[inline(always)]
    pub fn task(&self, f: impl FnOnce()) {
        #[cfg(feature = "count-work")]
        let before = WORK.with(RefCell::take);
        f();
        #[cfg(feature = "count-work")]
        {
            let own = WORK.with(|w| w.replace(before).0);
            let mut all = self.read.lock().unwrap_or_else(|e| e.into_inner());
            *all = all.with(own);
        }
    }

    /// Adds what the tasks read to the counts of this thread, the one that started them.
    #[inline(always)]
    pub fn give(&self) {
        #[cfg(feature = "count-work")]
        WORK.with(|w| {
            let mut all = self.read.lock().unwrap_or_else(|e| e.into_inner());
            let work = &mut w.borrow_mut().0;
            *work = work.with(std::mem::take(&mut *all));
        });
    }
}

#[cfg(feature = "count-work")]
impl Work {
    fn with(self, other: Work) -> Work {
        Work {
            scans: self.scans.saturating_add(other.scans),
            passes: self.passes.saturating_add(other.passes),
            blocks: self.blocks.saturating_add(other.blocks),
            values: self.values.saturating_add(other.values),
        }
    }
}

/// A scan starts.
#[inline(always)]
pub(crate) fn scan() {
    #[cfg(feature = "count-work")]
    WORK.with(|w| {
        let work = &mut w.borrow_mut().0;
        work.scans = work.scans.saturating_add(1);
    });
}

/// `values` values of `column` are read, the first at row `from` or after it.
#[inline(always)]
pub(crate) fn block<T: ?Sized>(column: &T, from: usize, values: usize) {
    #[cfg(feature = "count-work")]
    WORK.with(|w| {
        let (work, last) = &mut *w.borrow_mut();
        let before = last.insert(std::ptr::from_ref(column).cast::<u8>() as usize, from);
        if before.is_none_or(|b| from < b) {
            work.passes = work.passes.saturating_add(1);
        }
        work.blocks = work.blocks.saturating_add(values.div_ceil(super::BLOCK) as u64);
        work.values = work.values.saturating_add(values as u64);
    });
    #[cfg(not(feature = "count-work"))]
    let _ = (column, from, values);
}

/// One value is read by its row.
#[inline(always)]
pub(crate) fn value() {
    #[cfg(feature = "count-work")]
    WORK.with(|w| {
        let work = &mut w.borrow_mut().0;
        work.values = work.values.saturating_add(1);
    });
}
