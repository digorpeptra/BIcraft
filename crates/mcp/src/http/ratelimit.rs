//! Rate limits of `bicraft-cli serve` (docs/server/auth.md, "Rate limits"): a token bucket per
//! authenticated identity (`--rate-limit`), and one per client address that only failed
//! authentications spend (`--auth-failure-limit`), checked before any credential is read.
//!
//! Role: cap http (server)
//!
//! A bucket holds at most `burst` requests and refills at `per_minute`. A request that finds it
//! empty is answered 429 with `Retry-After` (the whole seconds until one request is back). Memory
//! is bounded: at most [`MAX_BUCKETS`] buckets per kind; when full, the buckets that refilled
//! completely go first (they are the same as new ones), then the least recently used.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Buckets kept per kind at most.
pub(super) const MAX_BUCKETS: usize = 10_000;
/// One request, in thousandths of a request (the bucket's unit).
const ONE: u64 = 1000;

/// A rate: `per_minute` requests a minute on average, `burst` at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub per_minute: u32,
    pub burst: u32,
}

impl RateLimit {
    /// `PER_MINUTE` or `PER_MINUTE:BURST` (`600`, `600:100`); the burst defaults to the rate.
    pub fn parse(text: &str) -> Result<RateLimit, String> {
        let (rate, burst) = match text.split_once(':') {
            Some((r, b)) => (r, Some(b)),
            None => (text, None),
        };
        let n = |v: &str| v.trim().parse::<u32>().ok().filter(|n| *n > 0);
        let per_minute = n(rate).ok_or_else(|| {
            format!("`{text}`: a rate limit is requests per minute, optionally `:BURST` (600 or 600:100)")
        })?;
        let burst = match burst {
            None => per_minute,
            Some(b) => n(b).ok_or_else(|| format!("`{text}`: the burst is a positive integer"))?,
        };
        Ok(RateLimit { per_minute, burst })
    }
}

struct Bucket {
    /// Thousandths of a request available at `at`.
    level: u64,
    at: Instant,
}

/// The buckets of one kind (identities, or client addresses).
pub(super) struct Buckets<K> {
    limit: RateLimit,
    map: Mutex<HashMap<K, Bucket>>,
}

impl<K: Eq + Hash + Clone> Buckets<K> {
    pub(super) fn new(limit: RateLimit) -> Self {
        Self {
            limit,
            map: Mutex::new(HashMap::new()),
        }
    }

    fn capacity(&self) -> u64 {
        u64::from(self.limit.burst).saturating_mul(ONE)
    }

    /// The bucket's level at `now` (refilled since its last use).
    fn level(&self, b: &Bucket, now: Instant) -> u64 {
        let ms = u64::try_from(now.saturating_duration_since(b.at).as_millis()).unwrap_or(u64::MAX);
        // per_minute requests a minute = per_minute thousandths every 60 ms
        let refill = ms.saturating_mul(u64::from(self.limit.per_minute)) / 60;
        b.level.saturating_add(refill).min(self.capacity())
    }

    /// How long until one request is back, from `level`.
    fn wait(&self, level: u64) -> Duration {
        let missing = ONE.saturating_sub(level);
        let per_minute = u64::from(self.limit.per_minute.max(1));
        Duration::from_millis(missing.saturating_mul(60).div_ceil(per_minute))
    }

    /// Whether `key` may make a request now, without spending one: `Err` with the wait.
    pub(super) fn check(&self, key: &K, now: Instant) -> Result<(), Duration> {
        let map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(key) {
            Some(b) => {
                let level = self.level(b, now);
                if level >= ONE {
                    Ok(())
                } else {
                    Err(self.wait(level))
                }
            }
            None => Ok(()),
        }
    }

    /// Spends one request of `key`'s bucket: `Err` with the wait when it is empty (nothing is
    /// spent then).
    pub(super) fn take(&self, key: &K, now: Instant) -> Result<(), Duration> {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        if !map.contains_key(key) && map.len() >= MAX_BUCKETS {
            let full = self.capacity();
            map.retain(|_, b| self.level(b, now) < full);
            if map.len() >= MAX_BUCKETS
                && let Some(oldest) = map.iter().min_by_key(|(_, b)| b.at).map(|(k, _)| k.clone())
            {
                map.remove(&oldest);
            }
        }
        let capacity = self.capacity();
        let b = map.entry(key.clone()).or_insert(Bucket {
            level: capacity,
            at: now,
        });
        let level = self.level(b, now);
        b.at = now;
        if level < ONE {
            b.level = level;
            return Err(self.wait(level));
        }
        b.level = level.saturating_sub(ONE);
        Ok(())
    }

    /// Buckets held now.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

/// The `Retry-After` value of a wait: whole seconds, at least 1.
pub(super) fn retry_after(wait: Duration) -> String {
    let secs = wait.as_millis().div_ceil(1000).max(1);
    secs.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_then_refills_at_the_rate() {
        let b = Buckets::new(RateLimit::parse("60:3").unwrap());
        let t0 = Instant::now();
        for _ in 0..3 {
            b.take(&"ana", t0).unwrap();
        }
        // empty: one request a second comes back
        let wait = b.take(&"ana", t0).unwrap_err();
        assert!(
            wait > Duration::ZERO && wait <= Duration::from_secs(1),
            "{wait:?}"
        );
        assert_eq!(retry_after(wait), "1");
        assert!(b.check(&"ana", t0).is_err());
        // another identity has its own bucket
        b.take(&"bob", t0).unwrap();
        let later = t0 + Duration::from_millis(1100);
        b.take(&"ana", later).unwrap();
        assert!(b.take(&"ana", later).is_err());
        // never more than the burst, however long the pause
        let much_later = t0 + Duration::from_secs(3600);
        for _ in 0..3 {
            b.take(&"ana", much_later).unwrap();
        }
        assert!(b.take(&"ana", much_later).is_err());
    }

    #[test]
    fn memory_stays_bounded() {
        let b = Buckets::new(RateLimit::parse("1").unwrap());
        let t0 = Instant::now();
        for i in 0..MAX_BUCKETS + 50 {
            b.take(&i, t0).unwrap();
        }
        assert!(b.len() <= MAX_BUCKETS);
        // an evicted key starts again with a full bucket; a kept one is still spent
        let last = MAX_BUCKETS + 49;
        assert!(b.take(&last, t0).is_err());
    }

    #[test]
    fn parses_rates() {
        assert_eq!(
            RateLimit::parse("600").unwrap(),
            RateLimit {
                per_minute: 600,
                burst: 600
            }
        );
        assert_eq!(
            RateLimit::parse("600:100").unwrap(),
            RateLimit {
                per_minute: 600,
                burst: 100
            }
        );
        for bad in ["", "0", "-1", "x", "600:", "600:0", "10/s"] {
            assert!(RateLimit::parse(bad).is_err(), "{bad}");
        }
    }
}
