//! Which read replica of a workspace serves a reader (docs/server/web-deployment.md, "Read replicas of a
//! workspace"): a browser view lives in the pod that made it, so a reader stays on one pod.
//!
//! Role: find connection (server)

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A reader who has not come for this long may be placed again.
const STAY: Duration = Duration::from_secs(3600);
/// Readers remembered at most.
const MAX_READERS: usize = 4096;

/// Where each reader is: a replica, or the workspace's own pod (`None`).
type Place = (Option<SocketAddr>, Instant);

#[derive(Default)]
pub(crate) struct Places(Mutex<HashMap<(String, String), Place>>);

/// The replica of `ready` a new reader goes to: the same on every controller, spread over the
/// replicas, and moved for few readers when one comes or goes (highest hash of reader and address).
fn pick(ws: &str, reader: &str, ready: &[SocketAddr]) -> Option<SocketAddr> {
    ready.iter().copied().max_by_key(|a| {
        let mut h = DefaultHasher::new();
        (ws, reader, a).hash(&mut h);
        h.finish()
    })
}

impl Places {
    /// The place of `reader` in workspace `ws` whose replicas `ready` answer now: where they were,
    /// if it still stands.
    pub(crate) fn place(
        &self,
        ws: &str,
        reader: &str,
        ready: &[SocketAddr],
        now: Instant,
    ) -> Option<SocketAddr> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = (ws.to_string(), reader.to_string());
        let there = g
            .get(&key)
            .filter(|(_, at)| now.saturating_duration_since(*at) < STAY)
            .map(|(p, _)| *p)
            .filter(|p| p.is_none_or(|a| ready.contains(&a)));
        let place = there.unwrap_or_else(|| pick(ws, reader, ready));
        if g.len() >= MAX_READERS && !g.contains_key(&key) {
            g.retain(|_, (_, at)| now.saturating_duration_since(*at) < STAY);
            if g.len() >= MAX_READERS
                && let Some(oldest) = g.iter().min_by_key(|(_, p)| p.1).map(|(k, _)| k.clone())
            {
                g.remove(&oldest);
            }
        }
        g.insert(key, (place, now));
        place
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addr(n: u8) -> SocketAddr {
        SocketAddr::from(([10, 0, 0, n], 7878))
    }

    #[test]
    fn a_reader_stays_while_the_replica_does() {
        let p = Places::default();
        let t = Instant::now();
        let all = [addr(1), addr(2), addr(3)];
        let first = p.place("w", "ana", &all, t).unwrap();
        // more replicas, in another order: no reader moves
        let more = [addr(9), addr(3), addr(8), addr(2), addr(7), addr(1)];
        for i in 0..50 {
            let who = format!("r{i}");
            let at = p.place("w", &who, &all, t);
            assert_eq!(p.place("w", &who, &more, t), at);
        }
        // theirs gone: another one
        let rest: Vec<_> = all.into_iter().filter(|a| *a != first).collect();
        assert!(rest.contains(&p.place("w", "ana", &rest, t).unwrap()));
        // on the workspace's own pod (no replica was ready): not moved while they read, moved later
        assert_eq!(p.place("w", "bob", &[], t), None);
        assert_eq!(p.place("w", "bob", &all, t), None);
        assert!(p.place("w", "bob", &all, t + STAY).is_some());
    }

    #[test]
    fn readers_spread_and_the_memory_is_bounded() {
        let p = Places::default();
        let t = Instant::now();
        let all = [addr(1), addr(2), addr(3)];
        let mut n = HashMap::new();
        for i in 0..MAX_READERS + 50 {
            *n.entry(p.place("w", &format!("r{i}"), &all, t)).or_insert(0usize) += 1;
        }
        assert_eq!(n.len(), 3);
        assert!(n.values().all(|c| *c > MAX_READERS / 6), "{n:?}");
        assert!(p.0.lock().unwrap().len() <= MAX_READERS);
    }
}
