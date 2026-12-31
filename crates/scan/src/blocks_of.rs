//! Rows given a block at a time to whoever adds them up: those a selection keeps, the group of each, and the codes of
//! some columns. For what a row does besides counting in its group: it may be in several cells, or in none by a limit of
//! each cell's own.
//!
//! Role: read row

use super::pool;
use super::{BLOCK, Col, Key, Plan, Scratch, Selection, list_rows, morsels};

/// Rows of a table next to one another.
pub struct RowBlock<'b> {
    /// The place of the first in the table.
    pub from: usize,
    /// Those kept, by their place in the block, ascending.
    pub kept: &'b [u32],
    /// The group of each row of the block.
    pub groups: &'b [u32],
    /// The codes of each row of the block in each of the columns asked for.
    pub codes: &'b [Vec<u32>],
}

/// Gives `add` the rows of `sel`, a block at a time, each worker with a state of its own. `None`: a worker failed.
pub fn row_blocks<S: Send>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    cols: &[Col<'_>],
    threads: usize,
    make: impl Fn() -> S + Sync,
    add: impl Fn(&mut S, &RowBlock<'_>) + Sync,
) -> Option<Vec<S>> {
    if sel.none {
        return Some(vec![make()]);
    }
    let (plan, by) = (Plan::new(sel, &Key::single()), Plan::beside(sel.rows, key));
    let states = morsels(
        sel.rows,
        threads,
        || (make(), Scratch::default(), vec![Vec::new(); cols.len()]),
        |(state, scr, codes), start, end| {
            let mut unpacked = Vec::new();
            for from in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end.saturating_sub(from));
                scr.ok.resize(len, false);
                let kept = plan.block(from, &mut scr.ok, &mut scr.preds);
                if kept == 0 {
                    continue;
                }
                list_rows(&scr.ok, kept, &mut scr.rows);
                by.groups(from, len, &mut scr.keys, &mut scr.groups);
                for (c, out) in cols.iter().zip(codes.iter_mut()) {
                    out.clear();
                    out.extend_from_slice(c.block(from, len, &mut unpacked));
                }
                let block = RowBlock {
                    from,
                    kept: &scr.rows,
                    groups: &scr.groups,
                    codes,
                };
                add(state, &block);
            }
        },
    )?;
    Some(states.into_iter().map(|(s, ..)| s).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{KeyPart, MORSEL};

    #[test]
    fn each_kept_row_is_given_once_with_its_group_and_codes() {
        let rows = MORSEL.get() + BLOCK + 9;
        let codes: Vec<u32> = (0..rows as u32).map(|r| r.wrapping_mul(13) % 7).collect();
        let other: Vec<u32> = (0..rows as u32).collect();
        let mask: Vec<bool> = (0..rows).map(|r| r % 3 != 0 && r / BLOCK != 2).collect();
        let sel = Selection {
            masks: vec![&mask],
            ..Selection::all(rows)
        };
        let part = KeyPart {
            codes: Col::Plain(&codes),
            lut: None,
            card: 7,
        };
        let key = Key::new(vec![part]).unwrap();
        let made = row_blocks(
            &sel,
            &key,
            &[Col::Plain(&other)],
            4,
            Vec::new,
            |out: &mut Vec<_>, b| {
                for r in b.kept {
                    let r = *r as usize;
                    out.push((
                        *b.codes.first().unwrap().get(r).unwrap(),
                        *b.groups.get(r).unwrap(),
                    ));
                }
            },
        );
        let mut got = made.unwrap().concat();
        got.sort_unstable();
        let want: Vec<(u32, u32)> = (0..rows)
            .filter(|r| *mask.get(*r).unwrap())
            .map(|r| (r as u32, *codes.get(r).unwrap()))
            .collect();
        assert_eq!(got, want);
    }
}
