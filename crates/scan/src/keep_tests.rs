//! A column kept to some of its rows holds what those rows held, in their order, whatever its
//! segments are made of.
#![allow(clippy::indexing_slicing)]

use super::*;

/// A small generator, seeded.
fn next(r: &mut u64) -> u64 {
    *r = r.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *r;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn packed_ids(ids: &[u32], base: u32, max: u32) -> Ids {
    let mut p = Packer::new(base, max);
    ids.iter().for_each(|i| p.push(*i));
    p.finish()
}

/// A segment of `rows` rows of one of three shapes, and its ids.
fn segment(r: &mut u64, rows: usize, shape: u64) -> (Segment, Vec<u32>) {
    let max = 3 + (next(r) % 5000) as u32;
    let any = |r: &mut u64| 2 + (next(r) % u64::from(max - 1)) as u32;
    let (data, ids) = match shape {
        0 => {
            let ids: Vec<u32> = (0..rows).map(|_| any(r)).collect();
            (SegData::Plain(packed_ids(&ids, 2, max)), ids)
        }
        1 => {
            let ids: Vec<u32> = (0..rows as u32).map(|i| 7 + i).collect();
            (SegData::Plain(Ids::Seq { first: 7 }), ids)
        }
        _ => {
            let (mut runs, mut sub, mut ids) = (Vec::new(), Vec::new(), Vec::new());
            while ids.len() < rows {
                let len = (1 + next(r) as usize % 300).min(rows - ids.len());
                let packed = next(r).is_multiple_of(3);
                let id = any(r);
                runs.push(Run {
                    start: ids.len() as u32,
                    len: len as u32,
                    id: if packed { sub.len() as u32 } else { id },
                    packed,
                });
                for _ in 0..len {
                    let id = if packed { any(r) } else { id };
                    if packed {
                        sub.push(id);
                    }
                    ids.push(id);
                }
            }
            let sub = packed_ids(&sub, 2, max);
            (SegData::Rle { runs, sub }, ids)
        }
    };
    let max_id = ids.iter().copied().max().unwrap_or(2);
    let seg = Segment {
        rows,
        data,
        min_id: 2,
        max_id,
    };
    (seg, ids)
}

fn read(segs: Vec<Segment>) -> Vec<u32> {
    let p = Packed::new(segs, Vec::new());
    (0..p.rows()).map(|i| p.get_id(i)).collect()
}

#[test]
fn kept_segments_hold_the_kept_rows_in_order() {
    let mut r = 0x5eed_0484;
    for round in 0..60 {
        let (mut segs, mut ids) = (Vec::new(), Vec::new());
        for k in 0..4 {
            let rows = 1 + next(&mut r) as usize % 5000;
            let (s, i) = segment(&mut r, rows, (k + round) % 3);
            segs.push(s);
            ids.extend(i);
        }
        // from no row to every row, alone or in blocks as a sorted table's
        let (share, block) = (round % 11, [1, 1, 64, 700][round as usize % 4]);
        let mut keep = false;
        let mask: Vec<bool> = (0..ids.len())
            .map(|i| {
                if i % block == 0 {
                    keep = next(&mut r) % 10 < share;
                }
                keep
            })
            .collect();
        let set = RowSet::of_mask(&mask);
        let want: Vec<u32> = ids
            .iter()
            .zip(&mask)
            .filter(|(_, k)| **k)
            .map(|(i, _)| *i)
            .collect();
        let rows: Vec<usize> = mask
            .iter()
            .enumerate()
            .filter(|(_, k)| **k)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(set.len(), want.len());
        assert_eq!(set.iter().collect::<Vec<_>>(), rows);
        let col = Packed::new(segs, Vec::new());
        let kept = set.segments_of(&col).expect("kept");
        assert_eq!(read(kept), want, "round {round}");
        let codes = set.segments_of_codes(&ids, 2).expect("codes");
        let shifted: Vec<u32> = want.iter().map(|i| i + 2).collect();
        assert_eq!(read(codes), shifted, "round {round}");
    }
}

#[test]
fn a_column_of_other_rows_is_refused() {
    let set = RowSet::of_mask(&[true, false, true]);
    assert!(set.segments_of_codes(&[1, 2], 2).is_none());
    let mut r = 1;
    let (seg, _) = segment(&mut r, 5, 0);
    assert!(set.segments_of(&Packed::new(vec![seg], Vec::new())).is_none());
}
