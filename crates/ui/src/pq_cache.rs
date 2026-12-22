//! The Power Query editor's previews already read (G221): each step's `query.preview` answer,
//! kept under a byte budget and found again by a key of what its evaluation reads, so showing a
//! step again evaluates nothing, and an edit that changes no evaluation (a renamed step or query)
//! moves the answers to their new keys instead of dropping them.
//! Role: cache step m-expression

/// Bytes of answers kept (the length of their JSON text), least recently used dropped first.
pub const BUDGET: usize = 32 << 20;

/// Previews read, keyed by what their evaluation read ([`crate::pq_editor`]'s preview keys).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Previews {
    /// (query index, key, answer, bytes), least recently used first.
    entries: Vec<(usize, u64, serde_json::Value, usize)>,
    bytes: usize,
}

impl Previews {
    /// The answer kept under `key`, now the most recently used.
    pub fn get(&mut self, key: u64) -> Option<serde_json::Value> {
        let i = self.entries.iter().position(|e| e.1 == key)?;
        let e = self.entries.remove(i);
        let v = e.2.clone();
        self.entries.push(e);
        Some(v)
    }

    /// Keeps `answer` of query `query` under `key`; older answers go past the budget.
    pub fn put(&mut self, query: usize, key: u64, answer: serde_json::Value) {
        self.remove(key);
        let bytes = answer.to_string().len();
        if bytes > BUDGET {
            return;
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.push((query, key, answer, bytes));
        while self.bytes > BUDGET && !self.entries.is_empty() {
            let e = self.entries.remove(0);
            self.bytes = self.bytes.saturating_sub(e.3);
        }
    }

    fn remove(&mut self, key: u64) {
        let bytes = &mut self.bytes;
        self.entries.retain(|e| {
            if e.1 == key {
                *bytes = bytes.saturating_sub(e.3);
            }
            e.1 != key
        });
    }

    /// An edit that changes no evaluation: each answer kept under a key of `moves` (from, to)
    /// goes to its new key.
    pub fn rekey(&mut self, moves: &[(u64, u64)]) {
        for e in &mut self.entries {
            if let Some(m) = moves.iter().find(|m| m.0 == e.1) {
                e.1 = m.1;
            }
        }
        // one answer per key: the most recently used
        let mut seen = std::collections::BTreeSet::new();
        let mut i = self.entries.len();
        while i > 0 {
            i -= 1;
            let key = self.entries.get(i).map(|e| e.1);
            if let Some(k) = key
                && !seen.insert(k)
            {
                let e = self.entries.remove(i);
                self.bytes = self.bytes.saturating_sub(e.3);
            }
        }
    }

    /// Query `query`'s steps changed: its answers under other keys than `keys` (its steps'
    /// now) are dropped, those of the steps above the change kept.
    pub fn keep_only(&mut self, query: usize, keys: &[u64]) {
        let bytes = &mut self.bytes;
        self.entries.retain(|e| {
            let keep = e.0 != query || keys.contains(&e.1);
            if !keep {
                *bytes = bytes.saturating_sub(e.3);
            }
            keep
        });
    }

    /// Query `query` was deleted: its answers go, the queries after it move up one place.
    pub fn removed(&mut self, query: usize) {
        self.keep_only(query, &[]);
        for e in &mut self.entries {
            if e.0 > query {
                e.0 = e.0.saturating_sub(1);
            }
        }
    }

    /// Queries `a` and `b` swapped places.
    pub fn swap(&mut self, a: usize, b: usize) {
        for e in &mut self.entries {
            if e.0 == a {
                e.0 = b;
            } else if e.0 == b {
                e.0 = a;
            }
        }
    }

    /// Forgets every answer (Refresh preview).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    /// The bytes kept.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_budget_drops_the_least_recently_used() {
        let mut p = Previews::default();
        let big = json!("x".repeat(BUDGET / 4));
        p.put(0, 1, big.clone());
        p.put(0, 2, big.clone());
        p.put(0, 3, big.clone());
        // 1 read again: 2 is now the oldest
        assert!(p.get(1).is_some());
        p.put(0, 4, big);
        assert!(p.bytes() <= BUDGET);
        assert!(p.get(2).is_none());
        assert!(p.get(1).is_some() && p.get(4).is_some());
    }
}
