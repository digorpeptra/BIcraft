//! A limit on a computation's time that a slow or busy machine does not break, for the tests that
//! catch a time growing out of proportion (the square of an input's size, a loop without end).
//!
//! Not a crate: included with a `#[path]` attribute, as `tempdir.rs`.
//!
//! A clock alone cannot tell slow code from a machine whose cores do something else. A computation
//! over its budget is therefore done once more between two runs of a fixed piece of work, which
//! say how many times slower than a quiet machine this one is at that moment, and the budget is
//! that much longer. What the budget is there for, seconds become minutes, is over it all the same.
#![allow(dead_code)]

use std::time::{Duration, Instant};

/// At most what [`fixed_work`] takes on a quiet machine of the gate.
const QUIET: Duration = Duration::from_millis(60);
/// How long [`slowness`] looks at the machine: a moment alone can be a lucky one.
const LOOK: Duration = Duration::from_secs(1);

/// A fixed piece of work: the standard library's, compiled the same for every crate whatever its
/// `opt-level`.
fn fixed_work(text: &str) {
    for _ in 0..1000 {
        let read = std::str::from_utf8(std::hint::black_box(text.as_bytes()));
        assert!(std::hint::black_box(read).is_ok());
    }
}

/// How many times slower than a quiet machine this one is now (at least 1).
pub fn slowness() -> f64 {
    let text = "é".repeat(32 << 10);
    let started = Instant::now();
    let mut quiet = Duration::ZERO;
    while started.elapsed() < LOOK {
        fixed_work(&text);
        quiet += QUIET;
    }
    (started.elapsed().as_secs_f64() / quiet.as_secs_f64()).max(1.0)
}

/// Does `f`, whose time must stay within `budget` on a quiet machine; the error says the time it
/// took. `f` is done a second time only when the first one was over the budget.
pub fn within<T>(budget: Duration, mut f: impl FnMut() -> T) -> Result<T, String> {
    let started = Instant::now();
    let done = f();
    let first = started.elapsed();
    if first <= budget {
        return Ok(done);
    }
    let before = slowness();
    let started = Instant::now();
    let done = f();
    let second = started.elapsed();
    // (twice: the load moves while `f` runs)
    let slower = before.max(slowness()) * 2.0;
    if second <= budget.mul_f64(slower) {
        return Ok(done);
    }
    Err(format!(
        "took {first:.2?}, then {second:.2?} (budget {budget:?} on a quiet machine, this one at most \
         {slower:.1} times slower)"
    ))
}
