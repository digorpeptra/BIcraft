//! Parallel loading of tables (File › Options › Data load, G106): how many import tables a
//! project's `model.refresh` loads at once, and the bounded worker pool that loads them.
//!
//! Role: load table
//!
//! The choice is the model's `maxParallelismPerRefresh` (a public TOM model property, "the
//! maximum degree of parallelism of a refresh", where Power BI Desktop 2.160 keeps "Custom" and,
//! with the editor settings' `parallelQueryLoading` off, "One": docs/formats/pbip.md): absent or
//! below 1, BIcraft's default (the machine's cores, at most [`DEFAULT_MAX`]); 1, one table at a
//! time; more, at most that many ([`MAX_WIDTH`]). The pool hands out the tables in model order
//! and gives each its result in that order whatever the timing, so a parallel refresh writes what a serial one writes and lists its
//! failures in the same order; a panic while loading a table becomes that table's error.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use bicraft_model::SemanticModel;
use serde_json::Value;

/// The model property holding the choice.
pub(crate) const PROPERTY: &str = "maxParallelismPerRefresh";
/// Most tables loaded at once by default.
pub(crate) const DEFAULT_MAX: usize = 8;
/// Most tables loaded at once.
pub(crate) const MAX_WIDTH: usize = 64;

/// The model's choice: `None` for BIcraft's default, else the most tables loaded at once.
pub(crate) fn setting(m: &SemanticModel) -> Option<usize> {
    match m.extra.get(PROPERTY).and_then(Value::as_i64) {
        Some(n) if n >= 1 => Some(usize::try_from(n).unwrap_or(MAX_WIDTH).min(MAX_WIDTH)),
        _ => None,
    }
}

/// How many tables a refresh of `m` loads at once.
pub(crate) fn width(m: &SemanticModel) -> usize {
    setting(m).unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(DEFAULT_MAX)
    })
}

/// Runs `f` on each job, at most `width` at once (the calling thread is one of them), and gives
/// the results in the jobs' order. A job whose `f` panics gives an error.
pub(crate) fn run<J: Send, R: Send>(
    width: usize,
    jobs: Vec<J>,
    f: impl Fn(J) -> Result<R, String> + Sync,
) -> Vec<Result<R, String>> {
    let one = |job: J| {
        catch_unwind(AssertUnwindSafe(|| f(job)))
            .unwrap_or_else(|_| Err("its load stopped on an internal error".into()))
    };
    let n = jobs.len();
    let width = width.clamp(1, n.max(1));
    if width == 1 {
        return jobs.into_iter().map(one).collect();
    }
    let queue = Mutex::new(jobs.into_iter().enumerate());
    let results: Mutex<Vec<Option<Result<R, String>>>> = Mutex::new((0..n).map(|_| None).collect());
    let work = || {
        loop {
            let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some((i, job)) = next else { break };
            let r = one(job);
            if let Some(slot) = results.lock().unwrap_or_else(PoisonError::into_inner).get_mut(i) {
                *slot = Some(r);
            }
        }
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = (1..width)
            .filter_map(|i| {
                std::thread::Builder::new()
                    .name(format!("bicraft-load-{i}"))
                    .spawn_scoped(scope, work)
                    .ok()
            })
            .collect();
        // the calling thread loads too, so the tables load even if no worker could start
        work();
        for w in workers {
            // a panic outside a job (none is expected) leaves its table without a result below
            let _ = w.join();
        }
    });
    results
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err("its load did not finish".into())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results come back in the jobs' order whatever finishes first, and a panic is that job's
    /// error only.
    #[test]
    fn results_keep_the_jobs_order_and_a_panic_is_an_error() {
        let jobs: Vec<u64> = (0..12).collect();
        let out = run(4, jobs, |j| {
            // later jobs finish first
            std::thread::sleep(std::time::Duration::from_millis(12 - j));
            if j == 5 {
                panic!("job 5");
            }
            if j == 7 {
                return Err("job 7 failed".to_string());
            }
            Ok(j * 10)
        });
        assert_eq!(out.len(), 12);
        for (j, r) in out.iter().enumerate() {
            match j {
                5 => assert!(r.as_ref().is_err_and(|e| e.contains("internal error")), "{r:?}"),
                7 => assert_eq!(r, &Err("job 7 failed".to_string())),
                _ => assert_eq!(r, &Ok(j as u64 * 10)),
            }
        }
    }
}
