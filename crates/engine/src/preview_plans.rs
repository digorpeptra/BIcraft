//! The DAX queries a session has read, by their text: a visual asks the same text again after each
//! slicer elsewhere, each refresh and each return to its page, and checking it against the model costs a
//! small table's question a tenth of its time. Only what the text says is kept, checked against one state
//! of the model ([`Session::revision`]): never an answer, nor anything read from the data.
//!
//! Role: cache dax-expression query

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_dax::ast::Query;

use crate::Session;

/// Longest text kept, and the most bytes of texts: a tree takes some twenty times its text.
const LONGEST: usize = 16 << 10;
const MOST_BYTES: usize = 256 << 10;

/// The queries read at one revision of the session.
#[derive(Default)]
struct Kept {
    revision: u64,
    bytes: usize,
    by_text: HashMap<String, Arc<Query>>,
}

/// See the module's documentation.
#[derive(Default)]
pub(crate) struct Plans {
    kept: Mutex<Kept>,
    /// Tests: queries found here.
    #[cfg(test)]
    pub found: std::sync::atomic::AtomicU64,
}

impl Plans {
    /// The query `text` says, when it was valid at the session's revision.
    pub fn get(&self, s: &Session, text: &str) -> Option<Arc<Query>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let q = kept.by_text.get(text).filter(|_| kept.revision == s.revision)?;
        #[cfg(test)]
        self.found.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(Arc::clone(q))
    }

    /// Keeps the query `text` says, valid for the session's own model. Past [`MOST_BYTES`] those kept
    /// before go: a report's pages ask far less.
    pub fn keep(&self, s: &Session, text: &str, q: &Arc<Query>) {
        if text.len() > LONGEST {
            return;
        }
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.revision != s.revision || kept.bytes.saturating_add(text.len()) > MOST_BYTES {
            *kept = Kept {
                revision: s.revision,
                ..Kept::default()
            };
        }
        if kept.by_text.insert(text.to_string(), Arc::clone(q)).is_none() {
            kept.bytes = kept.bytes.saturating_add(text.len());
        }
    }

    /// Revision `now` has the model of the one before.
    pub fn same_as_before(&self, now: u64) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if now.checked_sub(1) == Some(kept.revision) {
            kept.revision = now;
        }
    }
}
