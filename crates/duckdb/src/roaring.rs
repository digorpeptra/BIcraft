//! DuckDB's Roaring compression, written from storage version 65 on for NULL masks and from 68
//! for BOOLEAN columns: containers of 2048 rows, each a list of runs, a list of rows or a plain
//! bitmap, described by metadata at the offset the segment's first word gives
//! (docs/formats/duckdb.md, *Roaring*).
//!
//! Role: decompress duckdb column

use crate::block::le_u64;
use crate::compress::{raw_at, unpack};
use crate::{Result, corrupt};

/// Rows per container.
const CONTAINER: usize = 2048;
/// A compressed container's 256-row parts, each with a count of the values it holds.
const PARTS: usize = 8;
const PART: usize = 256;
/// The cardinality byte that marks a bitmap container.
const BITSET: usize = 249;
/// Arrays of fewer values hold `u16`s, larger ones a part count each and one byte per value.
const SMALL_ARRAY: usize = 8;
/// Runs: fewer than this hold `(u16 start, u16 length)` pairs, more a part count each and two
/// bytes per run.
const SMALL_RUN: usize = 4;
/// The most values an array holds and the most runs a run container holds, as DuckDB writes them.
const MAX_ARRAY: usize = 248;
const MAX_RUN: usize = 124;
/// A bitmap container's size: one bit per row of a full container.
const BITSET_BYTES: usize = CONTAINER / 8;

fn damaged(what: impl std::fmt::Display) -> crate::Error {
    corrupt(format!("a Roaring segment with {what}"))
}

/// The values of a compressed container: each a part's first row plus a byte.
struct Parts<'a> {
    counts: &'a [u8],
    part: usize,
    taken: usize,
}

impl Parts<'_> {
    /// The first row of the part the next value is in (2048 once every part is used up).
    fn next_base(&mut self) -> usize {
        while let Some(&n) = self.counts.get(self.part) {
            if self.taken < usize::from(n) {
                break;
            }
            self.taken = 0;
            self.part += 1;
        }
        self.taken += 1;
        self.part * PART
    }
}

fn bytes(data: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    at.checked_add(len)
        .and_then(|end| data.get(at..end))
        .ok_or_else(|| damaged("a container past its block"))
}

/// Which of `count` rows are set: for a NULL mask, the rows that hold a value; for a BOOLEAN
/// column, the rows that are true.
pub(crate) fn roaring(b: &[u8], count: usize) -> Result<Vec<bool>> {
    let meta_at = le_u64(b, 0)
        .and_then(|m| usize::try_from(m).ok())
        .ok_or_else(|| damaged("no header"))?;
    let data = b.get(8..).unwrap_or_default();
    let meta = data
        .get(meta_at..)
        .ok_or_else(|| damaged(format!("its metadata at {meta_at}, past its block")))?;
    let containers = count.div_ceil(CONTAINER);
    // Two bits per container (bit 1 run, bit 0 inverted), then seven per run container, then a
    // byte per other container, each list bit-packed in groups of 32.
    let types = unpack(meta, 0, containers, 2)?;
    let runs = types.iter().filter(|&&t| t & 2 != 0).count();
    let types_size = containers.div_ceil(32) * 32 * 2 / 8;
    let run_counts = unpack(meta, types_size, runs, 7)?;
    let arrays_at = types_size + runs.div_ceil(32) * 32 * 7 / 8;
    let sizes = bytes(meta, arrays_at, containers - runs)?;
    let (mut run_next, mut array_next) = (0usize, 0usize);
    let mut at = 0usize;
    let mut out = Vec::with_capacity(count);
    for c in 0..containers {
        let rows = (count - c * CONTAINER).min(CONTAINER);
        let kind = types.get(c).copied().unwrap_or_default();
        let inverted = kind & 1 == 1;
        let mut set = vec![true; rows];
        if kind & 2 != 0 {
            // Runs of rows that are not set.
            let n = run_counts.get(run_next).copied().unwrap_or_default() as usize;
            run_next += 1;
            if n >= MAX_RUN {
                return Err(damaged(format!("{n} runs in a container")));
            }
            // A run still open when its container ends is written one row longer than it is in
            // the `(start, length)` form; it stops at the container's last row.
            let mut clear = |start: usize, end: usize| -> Result<()> {
                if end <= start || end > CONTAINER + 1 {
                    return Err(damaged(format!("a run from row {start} to {end}")));
                }
                for v in set.iter_mut().take(end).skip(start) {
                    *v = false;
                }
                Ok(())
            };
            if n >= SMALL_RUN {
                let counts = bytes(data, at, PARTS)?;
                let values = bytes(data, at + PARTS, 2 * n)?;
                let mut parts = Parts {
                    counts,
                    part: 0,
                    taken: 0,
                };
                for [start, end] in values.as_chunks::<2>().0 {
                    let start = parts.next_base() + usize::from(*start);
                    let end = parts.next_base() + usize::from(*end);
                    clear(start, end)?;
                }
                at += PARTS + 2 * n;
            } else {
                at = at.next_multiple_of(4);
                for i in 0..n {
                    let start =
                        raw_at(data, at + 4 * i, 2).map_err(|_| damaged("a run past its block"))? as usize;
                    let len = raw_at(data, at + 4 * i + 2, 2).map_err(|_| damaged("a run past its block"))?
                        as usize;
                    clear(start, start + 1 + len)?;
                }
                at += 4 * n;
            }
        } else {
            let n = usize::from(sizes.get(array_next).copied().unwrap_or_default());
            array_next += 1;
            if n == BITSET {
                at = at.next_multiple_of(8);
                let bits = bytes(data, at, BITSET_BYTES)?;
                for (i, v) in set.iter_mut().enumerate() {
                    *v = bits.get(i / 8).is_some_and(|byte| byte >> (i % 8) & 1 == 1);
                }
                at += BITSET_BYTES;
            } else {
                if n > MAX_ARRAY {
                    return Err(damaged(format!("{n} values in an array container")));
                }
                // An inverted array lists the rows not set; another, the rows set.
                set.fill(inverted);
                let mut mark = |row: usize| -> Result<()> {
                    if row >= CONTAINER {
                        return Err(damaged(format!("row {row} in a container")));
                    }
                    if let Some(v) = set.get_mut(row) {
                        *v = !inverted;
                    }
                    Ok(())
                };
                if n >= SMALL_ARRAY {
                    let counts = bytes(data, at, PARTS)?;
                    let values = bytes(data, at + PARTS, n)?;
                    let mut parts = Parts {
                        counts,
                        part: 0,
                        taken: 0,
                    };
                    for &v in values {
                        mark(parts.next_base() + usize::from(v))?;
                    }
                    at += PARTS + n;
                } else {
                    at = at.next_multiple_of(2);
                    for i in 0..n {
                        mark(
                            raw_at(data, at + 2 * i, 2).map_err(|_| damaged("an array past its block"))?
                                as usize,
                        )?;
                    }
                    at += 2 * n;
                }
            }
        }
        out.extend(set);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One container of `rows` rows: `data`, then the metadata (one 2-bit kind in an 8-byte
    /// group, the run counts of a run container in a 28-byte group, the size of another).
    fn segment(kind: u8, data: &[u8], run_count: Option<u8>, size: Option<u8>) -> Vec<u8> {
        let mut b = (data.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(data);
        b.extend_from_slice(&[kind, 0, 0, 0, 0, 0, 0, 0]);
        if let Some(n) = run_count {
            let mut runs = [0u8; 28];
            runs[0] = n;
            b.extend_from_slice(&runs);
        }
        b.extend(size);
        b
    }

    fn pair(start: u16, len: u16) -> Vec<u8> {
        [start.to_le_bytes(), len.to_le_bytes()].concat()
    }

    #[test]
    fn runs_and_arrays_set_their_rows() {
        let runs = segment(3, &pair(2, 1), Some(1), None);
        let want: Vec<bool> = (0..6).map(|i| !(2..4).contains(&i)).collect();
        assert_eq!(roaring(&runs, 6).ok(), Some(want));
        // a run open at the container's end, one row longer as DuckDB writes it
        let open = segment(3, &pair(4, 2), Some(1), None);
        assert_eq!(
            roaring(&open, 6).ok(),
            Some(vec![true, true, true, true, false, false])
        );
        let values = segment(0, &[3, 0, 5, 0], None, Some(2));
        let want: Vec<bool> = (0..7).map(|i| i == 3 || i == 5).collect();
        assert_eq!(roaring(&values, 7).ok(), Some(want));
        let nulls = segment(1, &[3, 0, 5, 0], None, Some(2));
        let want: Vec<bool> = (0..7).map(|i| i != 3 && i != 5).collect();
        assert_eq!(roaring(&nulls, 7).ok(), Some(want));
    }

    #[test]
    fn a_run_container_then_an_array_container_find_their_metadata() {
        // container 0: one run, rows 2 and 3; container 1 (6 rows): row 4 listed
        let data = [pair(2, 1), vec![4, 0]].concat();
        let mut b = (data.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(&data);
        b.extend_from_slice(&[3, 0, 0, 0, 0, 0, 0, 0]);
        let mut runs = [0u8; 28];
        runs[0] = 1;
        b.extend_from_slice(&runs);
        b.push(1);
        let got = roaring(&b, CONTAINER + 6).unwrap_or_default();
        let want: Vec<bool> = (0..CONTAINER + 6)
            .map(|i| {
                if i < CONTAINER {
                    !(2..4).contains(&i)
                } else {
                    i == CONTAINER + 4
                }
            })
            .collect();
        assert!(got == want, "{:?}", got.get(CONTAINER..));
    }

    #[test]
    fn a_small_array_after_an_odd_sized_container_starts_on_an_even_byte() {
        // container 0: rows 0 to 8 listed in compressed form (8 part counts, 9 bytes); then a
        // pad byte, and container 1 (6 rows) lists row 4 as a u16
        let mut data = vec![9, 0, 0, 0, 0, 0, 0, 0];
        data.extend(0..9u8);
        data.extend([0xff, 4, 0]);
        let mut b = (data.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(&data);
        b.extend_from_slice(&[0; 8]);
        b.extend([9, 1]);
        let got = roaring(&b, CONTAINER + 6).unwrap_or_default();
        let want: Vec<bool> = (0..CONTAINER + 6).map(|i| i < 9 || i == CONTAINER + 4).collect();
        assert!(got == want, "{:?}", got.get(CONTAINER..));
    }

    #[test]
    fn runs_and_bitmaps_after_odd_sized_containers_start_on_their_alignment() {
        let listed = || {
            let mut c = vec![9, 0, 0, 0, 0, 0, 0, 0];
            c.extend(0..9u8);
            c
        };
        // rows 0 to 8 (17 bytes), pad to 20, a run of rows 2 and 3, rows 0 to 8 again (up to
        // byte 41), pad to 48, a bitmap with rows 0 and 2, then row 4 of the last 6 rows
        let mut data = listed();
        data.extend([0xff; 3]);
        data.extend(pair(2, 1));
        data.extend(listed());
        data.extend([0xff; 7]);
        let mut bitmap = vec![0u8; BITSET_BYTES];
        bitmap[0] = 0b101;
        data.extend(bitmap);
        data.extend([4, 0]);
        let mut b = (data.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(&data);
        b.extend_from_slice(&[3 << 2, 0, 0, 0, 0, 0, 0, 0]);
        let mut runs = [0u8; 28];
        runs[0] = 1;
        b.extend_from_slice(&runs);
        b.extend([9, 9, 249, 1]);
        let got = roaring(&b, 4 * CONTAINER + 6).unwrap_or_default();
        let want: Vec<bool> = (0..4 * CONTAINER + 6)
            .map(|i| match (i / CONTAINER, i % CONTAINER) {
                (0 | 2, r) => r < 9,
                (1, r) => !(2..4).contains(&r),
                (3, r) => r == 0 || r == 2,
                (_, r) => r == 4,
            })
            .collect();
        assert!(got == want, "{} rows", got.len());
    }

    #[test]
    fn hostile_segments_are_errors() {
        assert!(roaring(&[0u8; 4], 6).is_err(), "no header");
        assert!(
            roaring(&u64::MAX.to_le_bytes(), 6).is_err(),
            "metadata past the block"
        );
        assert!(
            roaring(&segment(3, &pair(2047, 5), Some(1), None), 6).is_err(),
            "a run past its container"
        );
        assert!(
            roaring(&segment(3, &pair(5, 0), Some(124), None), 6).is_err(),
            "too many runs"
        );
        assert!(
            roaring(&segment(0, &[0, 8, 0, 0], None, Some(1)), 6).is_err(),
            "a row past its container"
        );
        assert!(
            roaring(&segment(0, &[], None, Some(250)), 6).is_err(),
            "too many values"
        );
        assert!(
            roaring(&segment(0, &[], None, Some(249)), 6).is_err(),
            "a bitmap past its block"
        );
        assert!(
            roaring(&segment(3, &[], Some(100), None), 6).is_err(),
            "runs past the block"
        );
    }
}
