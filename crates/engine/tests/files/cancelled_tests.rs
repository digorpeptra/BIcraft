//! A refresh, a save, pictures and exports cancelled at drawn moments (G1103): each stops, and the files, the model,
//! its rows and the undo steps are those of before.

use std::time::Duration;

use super::cancelled::{KINDS, drawn, make};
use crate::tempdir::TempDir;

/// Each kind cancelled `times` times on files of `rows` rows.
fn nothing_is_left(name: &str, rows: usize, pages: usize, seed: u64, times: usize) {
    let dir = TempDir::new(name);
    let made = dir.join("made");
    std::fs::create_dir_all(&made).unwrap();
    make(&made, rows, pages).unwrap();
    let mut left = Vec::new();
    let mut stopped = 0;
    for (kind, seed) in KINDS.iter().zip(seed..) {
        let d = drawn(kind, &made, &dir.join("work"), seed, times).unwrap();
        println!(
            "{kind}: {} stopped, {} done before, {:?} at most",
            d.stopped, d.done, d.longest
        );
        left.extend(d.left);
        stopped += d.stopped;
        // (far above what it takes: a machine that builds beside it)
        assert!(d.longest < Duration::from_secs(20), "{kind}: {:?}", d.longest);
    }
    assert!(left.is_empty(), "{left:#?}");
    // where nothing hears of a cancellation, every command ends as it would have
    assert!(stopped > KINDS.len() * times / 3, "{stopped} stopped");
}

#[test]
fn what_is_cancelled_leaves_nothing() {
    nothing_is_left("cancelled", 6_000, 2, 1103, 6);
}

#[test]
#[ignore = "minutes: cargo test -p bicraft-engine-tests --test files hundreds_of_moments -- --ignored --nocapture"]
fn what_is_cancelled_leaves_nothing_at_hundreds_of_moments() {
    nothing_is_left("cancelled-many", 40_000, 4, 11_030, 150);
}
