//! The IDs of the objects a session's saves removed, so that one given back by an undo takes its own again.
//!
//! Role: cache model

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The IDs of removed objects, by TMSCHEMA table and lower-cased name. They are hints: one is given
/// back only while it is free and in its place, so those of another file do no harm.
#[derive(Debug, Default)]
pub struct FormerIds(Mutex<HashMap<(&'static str, String), i64>>);

thread_local! {
    static NOW: RefCell<Option<Arc<FormerIds>>> = const { RefCell::new(None) };
}

/// Runs `write`, whose writes on this thread note in `ids` what they remove and look there for what
/// they add.
pub fn with_former_ids<T>(ids: &Arc<FormerIds>, write: impl FnOnce() -> T) -> T {
    struct Back(Option<Arc<FormerIds>>);
    impl Drop for Back {
        fn drop(&mut self) {
            NOW.with(|n| *n.borrow_mut() = self.0.take());
        }
    }
    let _back = Back(NOW.with(|n| n.borrow_mut().replace(Arc::clone(ids))));
    write()
}

/// Those of the write running on this thread.
pub(crate) fn here() -> Option<Arc<FormerIds>> {
    NOW.with(|n| n.borrow().clone())
}

/// The tables whose objects are known by their name alone, and the column that has it.
const NAMED: [(&str, &str); 7] = [
    ("Expression", "Name"),
    ("Measure", "Name"),
    ("Role", "Name"),
    ("Perspective", "Name"),
    ("Culture", "Name"),
    ("Function", "Name"),
    ("QueryGroup", "Folder"),
];

/// The column with the name of the objects of `table`, when they are known by it.
pub(crate) fn name_column(table: &str) -> Option<(&'static str, &'static str)> {
    NAMED.iter().find(|(t, _)| *t == table).copied()
}

impl FormerIds {
    fn lock(&self) -> MutexGuard<'_, HashMap<(&'static str, String), i64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note(&self, table: &'static str, name: &str, id: i64) {
        self.lock().insert((table, name.to_lowercase()), id);
    }

    pub(crate) fn get(&self, table: &str, name: &str) -> Option<i64> {
        let (table, _) = name_column(table)?;
        self.lock().get(&(table, name.to_lowercase())).copied()
    }

    pub(crate) fn all(&self) -> HashSet<i64> {
        self.lock().values().copied().collect()
    }
}
