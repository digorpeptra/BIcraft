//! The coverage of the text runs drawn last, kept from one drawing of a page to the next: a table under
//! the wheel draws again, some rows higher, nearly every text it has just drawn, and filling glyphs is
//! most of what that costs. A run is found again by what its coverage depends on ([`RunKey`]) and not by
//! how far down the page it is, which moves whole pixels alone.
//! Role: cache visual text

use std::collections::HashMap;
use std::sync::Arc;

use crate::fonts::RunKey;

/// Coverage kept, in bytes: twice this at most ([`Runs`]).
const ROOM: usize = 3 << 20;

/// How much of each pixel a run covers, before its colour's contrast curve.
pub(crate) struct Run {
    /// Its box in device pixels: from the canvas's left, and from the run's baseline.
    pub x: i64,
    pub y: i64,
    pub w: usize,
    pub h: usize,
    /// A value a pixel, or three for subpixel text.
    pub coverage: Vec<u8>,
}

/// The runs drawn since `recent` was last full, and those drawn while the one before it filled: what is
/// drawn again stays, whatever else went by.
#[derive(Default)]
pub(crate) struct Runs {
    recent: HashMap<RunKey, Arc<Run>>,
    held: usize,
    before: HashMap<RunKey, Arc<Run>>,
}

impl Runs {
    pub fn get(&mut self, key: &RunKey) -> Option<Arc<Run>> {
        if let Some(run) = self.recent.get(key) {
            return Some(Arc::clone(run));
        }
        let run = self.before.remove(key)?;
        self.keep(key.clone(), Arc::clone(&run));
        Some(run)
    }

    pub fn keep(&mut self, key: RunKey, run: Arc<Run>) {
        // what an entry takes beside its coverage
        let size = run.coverage.len().saturating_add(256);
        if size > ROOM / 4 {
            return;
        }
        if self.held.saturating_add(size) > ROOM {
            self.before = std::mem::take(&mut self.recent);
            self.held = 0;
        }
        self.held = self.held.saturating_add(size);
        self.recent.insert(key, run);
    }

    /// Bytes of coverage held, and runs.
    #[cfg(test)]
    pub fn size(&self) -> (usize, usize) {
        let all = || self.recent.values().chain(self.before.values());
        (all().map(|r| r.coverage.len()).sum(), all().count())
    }
}
