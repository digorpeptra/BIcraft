//! Runs of no row, whole numbers far apart and infinite numbers: what a second reading of the kernels found (G1032).

#![allow(clippy::indexing_slicing)]

use crate::membersets::{Every, Groups, SetOf, Step, Within, count};
use crate::*;

#[test]
fn a_run_of_no_row_gives_no_row_its_id() {
    let run = |start, len, id| Run {
        start,
        len,
        id,
        packed: false,
    };
    let seg = Segment {
        rows: 6,
        data: SegData::Rle {
            runs: vec![run(0, 3, 3), run(3, 0, 5), run(3, 3, 4)],
            sub: Ids::Seq { first: 0 },
        },
        min_id: 3,
        max_id: 5,
    };
    let p = Packed::new(vec![seg], vec![0, 0, 0, 1, 2, 3]);
    let one_by_one: Vec<u32> = (0..6).map(|r| p.get(r)).collect();
    assert_eq!(one_by_one, [1, 1, 1, 2, 2, 2]);
    let mut all = vec![0; 6];
    p.fill(0, &mut all);
    assert_eq!(all, one_by_one);
}

#[test]
fn a_run_of_no_row_is_no_id_met() {
    let mut ids: Vec<u32> = (0..4000u32)
        .map(|i| 3 + i.wrapping_mul(2_654_435_761) % 1_000_003)
        .collect();
    ids.dedup();
    let run = |start: usize, len, id| Run {
        start: start as u32,
        len,
        id,
        packed: false,
    };
    let mut runs: Vec<Run> = ids.iter().enumerate().map(|(i, id)| run(i, 1, *id)).collect();
    runs.insert(100, run(100, 0, 2_000_000));
    let seg = Segment {
        rows: ids.len(),
        data: SegData::Rle {
            runs,
            sub: Ids::Seq { first: 0 },
        },
        min_id: 3,
        max_id: 2_000_000,
    };
    let met = first_met(&[seg], 2, 256).unwrap();
    assert_eq!(met.ids, ids);
    assert_eq!(met.table.code(ids[100]), 101);
    assert_eq!(met.ranges[0].1, *ids.iter().max().unwrap());
}

#[test]
fn the_ends_of_even_numbers_far_apart_are_theirs() {
    let (low, step) = (-9_000_000_000_000_000_000i64, 1i64 << 33);
    let by_code = [
        None,
        Some(low),
        Some(low + step),
        Some(low + step * 1_000_000_000),
        Some(low + step * 1_000_000_000 + step * 1_000_000_000),
    ];
    let codes: Vec<u32> = (0..3000).map(|r| r % 5).collect();
    let held = ByValue::new(Col::Plain(&codes), &by_code).unwrap();
    assert_eq!(held.get(4), by_code[4]);
    let run = |added| {
        OnePass {
            rows: codes.len(),
            added: vec![added],
            ..OnePass::default()
        }
        .run()
        .unwrap()[0]
            .totals[0]
            .clone()
    };
    let table = run(Added::whole(Col::Plain(&codes), 5, |c| {
        by_code[c as usize].unwrap_or(Added::NO_WHOLE)
    }));
    let even = run(Added::even(held.summed()).unwrap());
    let (
        Total::Whole {
            sum: a,
            ends: x,
            rows: n,
            ..
        },
        Total::Whole {
            sum: b,
            ends: y,
            rows: m,
            ..
        },
    ) = (table, even)
    else {
        panic!()
    };
    assert_eq!((a, n), (b, m));
    assert_eq!(x, (by_code[1].unwrap(), by_code[4].unwrap()));
    assert_eq!(x, y);
}

#[test]
fn an_infinite_number_is_within_limits_without_end() {
    let card = 64 * 3000;
    let lists = SparseDistinct {
        card,
        offsets: vec![0, 2],
        codes: vec![1, 2],
        ids: false,
    };
    let mut numbers = vec![0.0; card];
    numbers[1] = f64::INFINITY;
    let set = |of| SetOf {
        of,
        first: vec![0, 1],
        held: vec![Every {
            first: 0,
            step: 1,
            count: 1,
        }],
    };
    let within = [Within {
        numbers,
        limits: vec![(0.0, f64::INFINITY)],
    }];
    let steps = [Step::Set(0), Step::Within(0), Step::Both];
    let few = count(&[set(Groups::Lists(&lists))], &within, &steps, &[0], card).unwrap();
    let mut bits = Distinct::new(1, card, usize::MAX).unwrap();
    bits.bits[0] = 0b110;
    let words = count(&[set(Groups::Bits(&bits))], &within, &steps, &[0], card).unwrap();
    assert_eq!((few, words), (vec![2], vec![2]));
}
