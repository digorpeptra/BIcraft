//! How the web connectors retry a throttled request (HTTP 429, an exhausted quota): a bounded
//! number of retries and a bounded total wait, each wait the service's own when it names one
//! (`Retry-After`, `x-ms-retry-after-ms`, Google's `RetryInfo`), else an exponential backoff
//! with a cap. Past the bounds the caller reports its error, naming the wait ([`Throttle::said`]).
//!
//! Role: cap connector

use std::time::Duration;

/// The bounds of retrying one throttled request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    /// Most retries.
    pub max_retries: u32,
    /// Longest wait before one retry: a longer wait the service names is not waited.
    pub max_wait: Duration,
    /// Longest wait of all the retries together.
    pub max_total: Duration,
    /// The first backoff when the service names no wait, doubled at each retry up to
    /// `max_wait`.
    pub first_backoff: Duration,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            max_retries: 5,
            max_wait: Duration::from_secs(10),
            max_total: Duration::from_secs(30),
            first_backoff: Duration::from_secs(1),
        }
    }
}

/// The retries of one request (or one read) so far.
#[derive(Debug, Clone)]
pub struct Throttle {
    retry: Retry,
    retries: u32,
    waited: Duration,
    /// The wait the service named last, for the error.
    named: Option<Duration>,
}

impl Throttle {
    pub fn new(retry: Retry) -> Self {
        Self {
            retry,
            retries: 0,
            waited: Duration::ZERO,
            named: None,
        }
    }

    /// The wait before the next retry of a request the service throttled, naming the wait
    /// `named` (if any); `None`: the bounds are reached, report the error.
    pub fn next(&mut self, named: Option<Duration>) -> Option<Duration> {
        self.named = named;
        let r = &self.retry;
        if self.retries >= r.max_retries {
            return None;
        }
        let wait = match named {
            Some(w) if w > r.max_wait => return None,
            Some(w) => w,
            None => {
                let factor = 1u32.checked_shl(self.retries.min(31)).unwrap_or(u32::MAX);
                r.first_backoff.saturating_mul(factor).min(r.max_wait)
            }
        };
        let total = self.waited.saturating_add(wait);
        if total > r.max_total {
            return None;
        }
        self.retries = self.retries.saturating_add(1);
        self.waited = total;
        Some(wait)
    }

    /// Waits as [`Throttle::next`] says: `true` after the wait, `false` when the bounds are
    /// reached.
    pub fn wait(&mut self, named: Option<Duration>) -> bool {
        match self.next(named) {
            Some(w) => {
                bicraft_env::deadline::sleep(w);
                true
            }
            None => false,
        }
    }

    /// The retries made and the wait the service named, for the error past the bounds
    /// (`retried 3 times over 7 s; the service asked to wait 40 s`), empty before any.
    pub fn said(&self) -> String {
        let mut parts = Vec::new();
        if self.retries > 0 {
            parts.push(format!(
                "retried {} time{} over {}",
                self.retries,
                if self.retries == 1 { "" } else { "s" },
                secs(self.waited)
            ));
        }
        if let Some(w) = self.named {
            parts.push(format!("the service asked to wait {}", secs(w)));
        }
        parts.join("; ")
    }
}

/// A wait in seconds, with tenths under ten seconds.
fn secs(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 10.0 {
        format!("{s:.1} s")
    } else {
        format!("{} s", d.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retry() -> Retry {
        Retry {
            max_retries: 4,
            max_wait: Duration::from_secs(5),
            max_total: Duration::from_secs(9),
            first_backoff: Duration::from_secs(1),
        }
    }

    #[test]
    fn backoff_doubles_up_to_its_cap_and_stops_at_the_bounds() {
        let mut t = Throttle::new(retry());
        let waits: Vec<Duration> = std::iter::from_fn(|| t.next(None)).collect();
        // each wait at least the one before, none over the cap, all within the total
        assert!(waits.windows(2).all(|w| w[1] >= w[0]), "{waits:?}");
        assert!(waits.iter().all(|w| *w <= retry().max_wait), "{waits:?}");
        assert!(waits.iter().sum::<Duration>() <= retry().max_total, "{waits:?}");
        assert!(waits.len() >= 2 && waits.len() <= 4, "{waits:?}");
        assert!(t.said().contains("retried"), "{}", t.said());
    }

    #[test]
    fn the_service_wait_is_honoured_unless_too_long() {
        let mut t = Throttle::new(retry());
        let named = Duration::from_millis(2500);
        assert_eq!(t.next(Some(named)), Some(named));
        let mut t = Throttle::new(retry());
        assert_eq!(t.next(Some(Duration::from_secs(60))), None);
        assert!(t.said().contains("60 s"), "{}", t.said());
        let mut t = Throttle::new(Retry {
            max_retries: 0,
            ..retry()
        });
        assert_eq!(t.next(Some(Duration::from_millis(1))), None);
    }
}
