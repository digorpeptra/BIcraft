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
//! failures in the same order; a panic while loading a table becomes that table's error. Under a
//! memory limit the tables loaded at once follow what is left of it ([`run_within`]).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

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

/// What ends a refresh's loads before the last table. A refresh writes nothing unless every table
/// loads, so once a source refused the credentials or did not answer, the tables not started yet
/// are not asked for: a model of forty tables does not send an expired password forty times (which
/// locks accounts), nor wait forty times for a server that is gone.
#[derive(Debug, Default)]
pub(crate) struct Halt {
    failed: AtomicBool,
    cancel: bicraft_data::m::Cancel,
}

impl Halt {
    /// Stops when the caller of `s` goes too.
    pub(crate) fn of(s: &crate::Session) -> Self {
        Self {
            failed: AtomicBool::new(false),
            cancel: bicraft_data::m::Cancel::new(s.cancel_flags()),
        }
    }

    /// The caller's flags, for the evaluations to check.
    pub(crate) fn cancel(&self) -> bicraft_data::m::Cancel {
        self.cancel.clone()
    }

    /// Notes why a table failed: credentials or the network end the loads.
    pub(crate) fn note(&self, e: &bicraft_data::Error) {
        if matches!(e, bicraft_data::Error::Connector(_)) {
            self.failed.store(true, Ordering::SeqCst);
        }
    }

    /// Whether a table not started yet is left out.
    pub(crate) fn stops(&self) -> bool {
        self.failed.load(Ordering::SeqCst) || self.cancel.is_raised()
    }
}

/// The end of a failure's text for the tables [`Halt`] left out.
pub(crate) fn not_tried(tables: &[String]) -> Option<String> {
    (!tables.is_empty()).then(|| {
        format!(
            "{} more not tried after that ({})",
            match tables.len() {
                1 => "1 table".to_string(),
                n => format!("{n} tables"),
            },
            tables.join(", ")
        )
    })
}

/// How the loads of a refresh share the memory left ([`run_within`]).
pub(crate) struct Within<'a, R> {
    /// Whether another job may start beside those running.
    pub room: &'a (dyn Fn() -> bool + Sync),
    /// Whether a result says that memory was refused.
    pub refused: &'a (dyn Fn(&Result<R, String>) -> bool + Sync),
}

/// The jobs not finished.
struct Queue {
    waiting: VecDeque<usize>,
    running: usize,
    width: usize,
}

/// How often a job that waits for memory looks again: a load gives some back before it ends.
const LOOK_AGAIN: Duration = Duration::from_millis(20);

/// Runs `f` on each job, at most `width` at once (the calling thread is one of them), and gives
/// the results in the jobs' order. A job whose `f` panics gives an error.
///
/// In the memory there is: a job starts beside others only while there is room, and one
/// refused memory that others shared runs again, by itself, once they are done; the jobs left then
/// run one at a time. A job refused with nothing beside it is refused.
pub(crate) fn run_within<J: Sync, R: Send>(
    width: usize,
    jobs: &[J],
    f: impl Fn(&J) -> Result<R, String> + Sync,
    within: &Within<'_, R>,
) -> Vec<Result<R, String>> {
    let one = |job: &J| {
        catch_unwind(AssertUnwindSafe(|| f(job)))
            .unwrap_or_else(|_| Err("its load stopped on an internal error".into()))
    };
    let n = jobs.len();
    let width = width.clamp(1, n.max(1));
    if width == 1 {
        return jobs.iter().map(one).collect();
    }
    let queue = Mutex::new(Queue {
        waiting: (0..n).collect(),
        running: 0,
        width,
    });
    let ended = Condvar::new();
    let results: Mutex<Vec<Option<Result<R, String>>>> = Mutex::new((0..n).map(|_| None).collect());
    let ends = bicraft_env::deadline::here();
    // the next job, and whether it runs by itself; none once all are done
    let next = || {
        let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if q.waiting.is_empty() && q.running == 0 {
                return None;
            }
            let free = q.running == 0 || (q.running < q.width && (within.room)());
            if let Some(i) = q.waiting.front().copied().filter(|_| free) {
                q.waiting.pop_front();
                q.running += 1;
                return Some((i, q.width == 1));
            }
            q = ended
                .wait_timeout(q, LOOK_AGAIN)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    };
    let work = || {
        let _ends = bicraft_env::deadline::enter(ends.clone());
        while let Some((i, alone)) = next() {
            let Some(job) = jobs.get(i) else { continue };
            let r = one(job);
            let again = !alone && (within.refused)(&r);
            if let Some(slot) = results.lock().unwrap_or_else(PoisonError::into_inner).get_mut(i)
                && !again
            {
                *slot = Some(r);
            }
            let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
            q.running = q.running.saturating_sub(1);
            if again {
                q.width = 1;
                q.waiting.push_back(i);
            }
            drop(q);
            ended.notify_all();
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

    /// [`run_within`] with room for every job.
    fn run<J: Sync, R: Send>(
        width: usize,
        jobs: &[J],
        f: impl Fn(&J) -> Result<R, String> + Sync,
    ) -> Vec<Result<R, String>> {
        let within = Within {
            room: &|| true,
            refused: &|_| false,
        };
        run_within(width, jobs, f, &within)
    }

    /// Results come back in the jobs' order whatever finishes first, and a panic is that job's
    /// error only.
    #[test]
    fn results_keep_the_jobs_order_and_a_panic_is_an_error() {
        let jobs: Vec<u64> = (0..12).collect();
        let out = run(4, &jobs, |&j| {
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

    /// Jobs that do not fit together all end as they would by themselves: those refused beside others
    /// run again alone, and one that never fits is refused once it was alone.
    #[test]
    fn jobs_refused_beside_others_run_again_alone() {
        use std::sync::atomic::AtomicUsize;
        let (used, runs) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let jobs = [60usize, 70, 10, 200, 80, 20];
        let load = |need: &usize| {
            runs.fetch_add(1, Ordering::SeqCst);
            let before = used.fetch_add(*need, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(10));
            used.fetch_sub(*need, Ordering::SeqCst);
            if before + need > 100 {
                return Err("no memory".to_string());
            }
            Ok(*need)
        };
        let within = Within {
            room: &|| used.load(Ordering::SeqCst) < 90,
            refused: &|r: &Result<usize, String>| r.is_err(),
        };
        let out = run_within(6, &jobs, load, &within);
        for (need, r) in jobs.iter().zip(&out) {
            assert_eq!(r.is_ok(), *need <= 100, "{need}: {r:?}");
        }
        assert!(runs.load(Ordering::SeqCst) > jobs.len());
    }

    /// Without room beside it, each job waits for the one before.
    #[test]
    fn jobs_wait_for_room() {
        use std::sync::atomic::AtomicUsize;
        let running = AtomicUsize::new(0);
        let within = Within {
            room: &|| false,
            refused: &|_| false,
        };
        let out = run_within(
            4,
            &[(); 6],
            |()| {
                let beside = running.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(5));
                running.fetch_sub(1, Ordering::SeqCst);
                Ok(beside)
            },
            &within,
        );
        assert!(out.iter().all(|r| r == &Ok(0)), "{out:?}");
    }
}
