//! Rows added up in one pass, against the same done one row after the other.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::{Packed, Segment};

fn mixed(i: usize, k: usize) -> usize {
    i.wrapping_mul(0x9E37_79B9).rotate_left(k as u32) >> 7
}

/// Many rows (several morsels) over few and many cells, with filters, masks, blanks and numbers of every size.
#[test]
fn a_pass_gives_what_the_rows_add_up_to_one_by_one() {
    let n = 200_000;
    let a: Vec<u32> = (0..n).map(|i| (mixed(i, 3) % 50) as u32).collect();
    let b: Vec<u32> = (0..n).map(|i| (mixed(i, 9) % 700) as u32).collect();
    let rows: Vec<f64> = (0..n).map(|i| mixed(i, 5) as f64 * 1e-3 - 7e4).collect();
    let mask: Vec<bool> = (0..n).map(|i| !mixed(i, 11).is_multiple_of(5)).collect();
    // (numbers held one a row, whose ids are far from one another)
    let wide = |c: u32| (!c.is_multiple_of(9)).then(|| i64::from(c) * 1_000_003 - 5);
    let by_code: Vec<Option<i64>> = (0..700).map(wide).collect();
    let in_rows = crate::ByValue::new(Col::Plain(&b), &by_code).unwrap();
    let whole = |far: i64| {
        move |c: u32| match c % 13 {
            0 => Added::NO_WHOLE,
            _ => (i64::from(c) - 300).saturating_mul(far),
        }
    };
    // (the same numbers as those by row, where a file would hold them: by data id, that of the first row a blank)
    let words: Vec<[u8; 8]> = rows.iter().map(|x| x.to_le_bytes()).collect();
    let ids: Vec<u32> = (0..n as u32).map(|i| i + 2).collect();
    let stored = Packed::new(vec![Segment::of_ids(&ids)], (0..n as u32 + 2).collect());
    // (the same as their column's sums have them, one a row; and others, by code, with blanks)
    let of_rows: Vec<Option<f64>> = rows.iter().copied().map(Some).collect();
    let each: Vec<u32> = (0..n as u32).collect();
    let grid = RealValues::grid(&of_rows, n).unwrap();
    let in_line = RealValues::of_rows(grid, &of_rows, Col::Plain(&each)).unwrap();
    let real = |c: u32| (!c.is_multiple_of(7)).then(|| f64::from(c) * 0.3 - 40.0);
    let of_codes: Vec<Option<f64>> = (0..700).map(real).collect();
    let coded = RealValues::of_codes(RealValues::grid(&of_codes, n).unwrap(), &of_codes);
    // (amounts, by code and by row in parts of a number)
    let amount = |c: u32| (!c.is_multiple_of(5)).then(|| (f64::from(c) * 37.0 - 9_000.0) / 100.0);
    let amounts: Vec<Option<f64>> = (0..700).map(amount).collect();
    let by_amount = RealValues::of_codes(RealValues::grid(&amounts, n).unwrap(), &amounts);
    let in_parts = RealValues::beside(
        by_amount.grid_of(),
        &amounts,
        Col::Plain(&b),
        RealValues::row_form(&amounts),
    )
    .unwrap();
    assert_eq!(in_parts.bytes(), n * 4);
    let made = |from: usize, out: &mut [f64]| out.copy_from_slice(&rows[from..from + out.len()]);
    for (card, threads, above) in [(3u32, 1, 4), (3, 4, 46), (200, 1, 46), (5_000, 4, 4), (3, 1, 49)] {
        crate::set_threads(Some(threads));
        let of = move |c: u32| c.wrapping_mul(31) % card;
        let far = [1i64, 1 << 40, i64::MAX / 700];
        // (the same numbers, made as the rows are read)
        let fills = far.map(|f| {
            let b = &b;
            move |from: usize, out: &mut [i64]| {
                for (o, c) in out.iter_mut().zip(&b[from..]) {
                    *o = whole(f)(*c);
                }
            }
        });
        let ends = far.map(|f| {
            let all = (0..700).map(whole(f)).filter(|x| *x != Added::NO_WHOLE);
            (all.clone().min().unwrap(), all.max().unwrap())
        });
        let mut pass = OnePass {
            spans: Vec::new(),
            rows: n,
            parts: vec![
                Part::new(Col::Plain(&a), 50, 2, |all| all.iter_mut().for_each(|c| *c %= 2)),
                Part::of_rows(n, 3, |rows| rows.iter_mut().for_each(|r| *r /= 90_000)),
                Part::new(Col::Plain(&b), 700, card as usize, |all| {
                    all.iter_mut().for_each(|c| *c = of(*c))
                }),
            ],
            kept: vec![Kept::new(Col::Plain(&a), 50, |c| c > above)],
            masks: vec![&mask],
            added: (far.iter().map(|f| Added::whole(Col::Plain(&b), 700, whole(*f))))
                .chain([
                    Added::Rows(&rows),
                    Added::even(in_rows.summed()).unwrap(),
                    Added::Made(&made),
                    Added::Stored {
                        ids: &stored,
                        first: 3,
                        values: &words,
                    },
                    Added::on_grid(Col::Plain(&b), &in_line, true).unwrap(),
                    Added::on_grid(Col::Plain(&b), &coded, true).unwrap(),
                ])
                .chain(fills.iter().zip(ends).map(|(f, ends)| Added::MadeWhole(f, ends)))
                .chain([
                    Added::on_grid(Col::Plain(&b), &by_amount, true).unwrap(),
                    Added::on_grid(Col::Plain(&b), &in_parts, true).unwrap(),
                ])
                .collect(),
            sums_alone: false,
        };
        let made = pass.run().unwrap();
        for cell in &made {
            let [.., by_code, by_row] = cell.totals.as_slice() else {
                panic!("no totals")
            };
            assert_eq!(told(by_code), told(by_row));
        }
        // (sums alone: the same ones, of as many numbers, their size and ends no less than theirs)
        pass.sums_alone = true;
        let sums = pass.run().unwrap();
        pass.sums_alone = false;
        for (x, y) in sums.iter().zip(&made) {
            assert_eq!((x.cell, x.first, x.rows), (y.cell, y.first, y.rows));
            for (x, y) in x.totals.iter().zip(&y.totals) {
                match (x, y) {
                    (
                        Total::Whole {
                            sum,
                            size,
                            ends,
                            rows,
                        },
                        Total::Whole {
                            sum: s,
                            size: z,
                            ends: e,
                            rows: r,
                        },
                    ) => {
                        assert_eq!((sum, rows), (s, r));
                        assert!(size >= z && ends.0 <= e.0 && ends.1 >= e.1);
                    }
                    (x, y) => assert_eq!(told(x), told(y)),
                }
            }
        }
        // (without what is read by row, the rows kept are looked for first, and they alone are read when few)
        let mut k = 0;
        pass.added.retain(|_| {
            k += 1;
            ![4, 6].contains(&k)
        });
        let alone = pass.run().unwrap();
        crate::set_threads(None);
        assert_eq!(alone.len(), made.len());
        for (x, y) in alone.iter().zip(&made) {
            assert_eq!((x.cell, x.first, x.rows), (y.cell, y.first, y.rows));
            for k in 0..3 {
                assert_eq!(told(&y.totals[k]), told(&y.totals[9 + k]));
            }
            let both = (x.totals.iter()).zip([0, 1, 2, 4, 6, 7, 8, 9, 10, 11].map(|k| &y.totals[k]));
            both.for_each(|(x, y)| assert_eq!(told(x), told(y)));
        }
        let mut want: std::collections::BTreeMap<usize, (u32, u64, Vec<Total>)> = Default::default();
        for i in (0..n).filter(|i| a[*i] > above && mask[*i]) {
            let cell = ((a[i] % 2 * 3 + i as u32 / 90_000) * card + of(b[i])) as usize;
            let w = want.entry(cell).or_insert((i as u32, 0, vec![Total::None; 9]));
            w.1 += 1;
            for (t, f) in w.2.iter_mut().zip(far) {
                let x = whole(f)(b[i]);
                if x != Added::NO_WHOLE {
                    t.merge(&Total::Whole {
                        sum: x.into(),
                        size: x.unsigned_abs().into(),
                        ends: (x, x),
                        rows: 1,
                    });
                }
            }
            if let Some(x) = wide(b[i]) {
                w.2[4].merge(&Total::Whole {
                    sum: x.into(),
                    size: x.unsigned_abs().into(),
                    ends: (x, x),
                    rows: 1,
                });
            }
            let mut sum = RealSum::NEW;
            sum.add(rows[i]);
            let one = Total::Real {
                sum,
                ends: (rows[i], rows[i]),
                rows: 1,
            };
            w.2[3].merge(&one);
            w.2[5].merge(&one);
            w.2[7].merge(&one);
            if let Some(x) = real(b[i]) {
                let mut sum = RealSum::NEW;
                sum.add(x);
                w.2[8].merge(&Total::Real {
                    sum,
                    ends: (x, x),
                    rows: 1,
                });
            }
            if let Some(before) = i.checked_sub(1) {
                let mut sum = RealSum::NEW;
                sum.add(rows[before]);
                w.2[6].merge(&Total::Real {
                    sum,
                    ends: (rows[before], rows[before]),
                    rows: 1,
                });
            }
        }
        let mut want: Vec<_> = want.into_iter().collect();
        want.sort_by_key(|(_, w)| w.0);
        assert_eq!(made.len(), want.len());
        for (m, (cell, (first, k, totals))) in made.iter().zip(&want) {
            assert_eq!((m.cell, m.first, m.rows), (*cell, *first, *k));
            for (x, y) in m.totals.iter().zip(totals) {
                assert_eq!(told(x), told(y));
            }
        }
    }
}

fn told(t: &Total) -> String {
    match t {
        Total::Real { sum, ends, rows } => format!("{} {ends:?} {rows}", sum.value()),
        t => format!("{t:?}"),
    }
}
