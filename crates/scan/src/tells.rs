//! Whether one column tells another (`docs/dev/storage-engine.md`, "Facts of a column"): every row with one value of
//! the first has the same value of the second, as an id its name. What groups by both groups by the first alone.
//!
//! Role: infer column relationship (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use crate::{Col, pool};

/// No row has the code yet.
const NONE: u32 = u32::MAX;

/// Rows of a task, and those of a block read at once.
const TASK: Seam = Seam::new("scan::tells::TASK", if cfg!(test) { 1 << 6 } else { 1 << 16 });
const BLOCK: usize = 2048;

/// The code of `other` in the rows of each code of `by`, which has `card` of them (0 for one without a row);
/// `None`: the rows of some code have several. The first rows are read alone: two columns that have nothing to
/// do with each other are seen there.
pub fn told(by: Col<'_>, card: usize, other: Col<'_>) -> Option<Vec<u32>> {
    let rows = by.len();
    if other.len() != rows {
        return None;
    }
    let met: Vec<AtomicU32> = (0..card).map(|_| AtomicU32::new(NONE)).collect();
    let several = AtomicBool::new(false);
    let task = |i: usize| {
        let from = i.saturating_mul(TASK.get());
        let end = from.saturating_add(TASK.get()).min(rows);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for at in (from..end).step_by(BLOCK) {
            if several.load(Relaxed) {
                return;
            }
            let len = BLOCK.min(end - at);
            let (a, b) = (by.block(at, len, &mut a), other.block(at, len, &mut b));
            let same = a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    let Some(slot) = met.get(*a as usize).filter(|_| *b != NONE) else {
                        return false;
                    };
                    match slot.load(Relaxed) {
                        NONE => match slot.compare_exchange(NONE, *b, Relaxed, Relaxed) {
                            Ok(_) => true,
                            Err(first) => first == *b,
                        },
                        first => first == *b,
                    }
                });
            if !same {
                several.store(true, Relaxed);
            }
        }
    };
    if rows > 0 {
        task(0);
    }
    let left = rows.div_ceil(TASK.get()).saturating_sub(1);
    if several.load(Relaxed) || !pool::run(left, |i| task(i.saturating_add(1))) || several.load(Relaxed) {
        return None;
    }
    let code = |c: AtomicU32| match c.into_inner() {
        NONE => 0,
        code => code,
    };
    Some(met.into_iter().map(code).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_tells_another_when_no_code_has_two() {
        let rows = 5_000usize;
        let by: Vec<u32> = (0..rows).map(|i| (i * 7919 % 301) as u32).collect();
        let name = |c: u32| c * 31 % 17;
        let mut other: Vec<u32> = by.iter().map(|c| name(*c)).collect();
        let want: Vec<u32> = (0..305).map(|c| if c < 301 { name(c) } else { 0 }).collect();
        assert_eq!(told(Col::Plain(&by), 305, Col::Plain(&other)), Some(want));
        // one row that differs, wherever it is
        for row in [0, 70, 2_500, rows - 1] {
            let was = other.get(row).copied().unwrap_or(0);
            other.iter_mut().skip(row).take(1).for_each(|c| *c = 40);
            assert_eq!(told(Col::Plain(&by), 305, Col::Plain(&other)), None, "row {row}");
            other.iter_mut().skip(row).take(1).for_each(|c| *c = was);
        }
        // the other way round, a few values have many
        assert_eq!(told(Col::Plain(&other), 17, Col::Plain(&by)), None);
        // (a code past those announced, other rows)
        assert_eq!(told(Col::Plain(&by), 300, Col::Plain(&other)), None);
        other.pop();
        assert_eq!(told(Col::Plain(&by), 305, Col::Plain(&other)), None);
        assert_eq!(told(Col::Plain(&[]), 2, Col::Plain(&[])), Some(vec![0, 0]));
    }
}
