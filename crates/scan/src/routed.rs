//! Scans whose sink reads tables by group that are larger than a cache: the rows go first to parts of
//! consecutive groups, then a worker adds one part after the other, so that what it reads of the tables
//! stays near (`docs/dev/column-store.md`, "Relationships and big dimensions").
//! Role: group row (fast-path)
//!
//! Unlike [`super::scan_groups`], the parts share no range of the sink: each worker has a sink of its own for
//! every group, and they are merged at the end.

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{
    BLOCK, Col, Key, Plan, ROUTED_DEFAULT_BYTES, Scratch, Selection, Sink, configured_threads, each_selected,
    merged, morsels, pool, routed_window,
};

/// Most parts: each worker writes to all of them at once.
const MOST_PARTS: Seam = Seam::new("scan::routed::MOST_PARTS", 512);

/// Rows of each part: the group, and the code of its value.
type Parts = Vec<Vec<(u32, u32)>>;

/// Bytes [`scan_routed`] holds for its rows.
pub fn scan_routed_bytes(rows: usize) -> usize {
    rows.saturating_mul(16).min(ROUTED_DEFAULT_BYTES.get())
}

/// [`super::scan`] on `threads` workers, for a sink that reads tables by `group / per`, a part of
/// about `per` groups at a time; it is given no row number. `None`: a worker failed.
pub fn scan_routed<S: Sink>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    per: usize,
    threads: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    routed_in(sel, key, values, (per, usize::MAX), threads, make)
}

/// [`scan_routed`] holding about `most` bytes of rows at once.
pub(super) fn routed_in<S: Sink>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    (per, most): (usize, usize),
    threads: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    let per = per.max(key.groups().div_ceil(MOST_PARTS.get())).max(1);
    let shift = per.checked_next_power_of_two()?.trailing_zeros();
    let parts = (key.groups().saturating_sub(1) >> shift).saturating_add(1);
    let threads = threads.clamp(1, configured_threads().max(1));
    let plan = Plan::new(sel, key);
    let window = routed_window(sel.rows, most);
    // (a quarter more than an even share, so that a part seldom grows)
    let reserve = (window / threads / parts).saturating_mul(5) / 4;
    let mut sinks: Vec<S> = (0..threads).map(|_| make()).collect();
    let mut from = 0usize;
    while from < sel.rows {
        let rows = window.min(sel.rows.saturating_sub(from));
        let routed = morsels(
            rows,
            threads,
            || {
                let part = || Vec::with_capacity(reserve);
                let all: Parts = std::iter::repeat_with(part).take(parts).collect();
                (all, Scratch::default())
            },
            |(out, scr): &mut (Parts, Scratch), start, end| {
                for at in (start..end).step_by(BLOCK) {
                    pool::read(BLOCK);
                    let len = BLOCK.min(end.saturating_sub(at));
                    each_selected(&plan, values, from.saturating_add(at), len, scr, |_, g, v| {
                        if let Some(p) = out.get_mut(g >> shift) {
                            p.push((g as u32, v));
                        }
                    });
                }
            },
        )?;
        let next = AtomicUsize::new(0);
        let work: Vec<std::sync::Mutex<Option<S>>> = sinks
            .into_iter()
            .map(|s| std::sync::Mutex::new(Some(s)))
            .collect();
        let done = pool::map(work.len(), |i| {
            let mut sink = work.get(i)?.lock().ok()?.take()?;
            loop {
                let p = next.fetch_add(1, Ordering::Relaxed);
                if p >= parts {
                    return Some(sink);
                }
                for (g, v) in routed.iter().filter_map(|(w, _)| w.get(p)).flatten() {
                    sink.add(*g as usize, *v, 0);
                }
            }
        })?;
        sinks = done.into_iter().collect::<Option<Vec<S>>>()?;
        from = from.saturating_add(rows);
    }
    merged(sinks)?
}
