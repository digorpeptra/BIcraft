//! Sums of doubles without an error against whole numbers of any size: the sum of the values as multiples of
//! 2^-1074, a bit after another, is rounded here by its bits.
#![allow(clippy::indexing_slicing)]

use super::*;

/// A whole number of 2,240 bits, two's complement, the lowest word first.
type Big = [u64; 35];

fn big_add(b: &mut Big, x: f64, times: u64) {
    let (whole, power) = parts(x);
    let mut v = u128::from(whole.unsigned_abs()) * u128::from(times);
    let mut term: Big = [0; 35];
    let at = (power - LEAST) as usize;
    let mut bit = at;
    while v != 0 {
        if v & 1 == 1 {
            term[bit / 64] |= 1 << (bit % 64);
        }
        v >>= 1;
        bit += 1;
    }
    let mut carry = u64::from(whole < 0);
    for (b, t) in b.iter_mut().zip(term) {
        let t = if whole < 0 { !t } else { t };
        let (s, c1) = b.overflowing_add(t);
        let (s, c2) = s.overflowing_add(carry);
        *b = s;
        carry = u64::from(c1) + u64::from(c2);
    }
}

/// The nearest double: its 53 bits from the highest one, then what the next ones say.
fn big_value(b: &Big) -> f64 {
    let negative = b[34] >> 63 == 1;
    let mut size = *b;
    if negative {
        let mut carry = 1u64;
        for w in &mut size {
            let (s, c) = (!*w).overflowing_add(carry);
            *w = s;
            carry = u64::from(c);
        }
    }
    let bit = |i: usize| size[i / 64] >> (i % 64) & 1;
    let Some(high) = (0..35 * 64).rev().find(|i| bit(*i) == 1) else {
        return 0.0;
    };
    let low = high.saturating_sub(52);
    let mut m = (low..=high).rev().fold(0u64, |m, i| m << 1 | bit(i));
    let up = low > 0 && bit(low - 1) == 1 && (m & 1 == 1 || (0..low - 1).any(|i| bit(i) == 1));
    m += u64::from(up);
    let x = m as f64 * power(low as i32 + LEAST);
    if negative { -x } else { x }
}

struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value of one of several kinds of columns.
    fn value(&mut self, kind: u64) -> f64 {
        let r = self.next();
        let sign = if r & 1 == 0 { 1.0 } else { -1.0 };
        match kind {
            0 => (r % 1_000_000) as f64 / 100.0,
            1 => sign * (r >> 11) as f64 / (1u64 << 53) as f64,
            2 => sign * (r % 1000) as f64,
            // any exponent, the smallest among them
            3 => sign * f64::from_bits((r >> 1) % (0x7FE << 52)),
            4 => sign * f64::from_bits(r % 5_000),
            // values that take each other away, and half a last bit
            5 => sign * [1e16, 1.0, 1e-16, 9007199254740993.0, 0.5, 1e300][(r >> 8) as usize % 6],
            6 => sign * 2f64.powi(((r >> 8) % 60) as i32 - 30),
            7 => sign * f64::MAX,
            _ => (r >> 11) as f64 * 2f64.powi((r % 40) as i32 - 60),
        }
    }
}

/// Every way of adding `values` gives the bits of the sum rounded once.
#[test]
fn every_way_of_adding_gives_the_nearest_double() {
    for seed in 0..900u64 {
        let mut d = Draw(seed);
        let kind = seed % 9;
        let n = [1, 3, 17, 100, 2_500][(d.next() % 5) as usize];
        let mut values: Vec<f64> = (0..n).map(|_| d.value(kind)).collect();
        if seed % 2 == 1 {
            // the large values taken away again: what is left of the small ones is the whole sum
            let large: Vec<f64> = values.iter().filter(|x| x.abs() > 1e-6).map(|x| -x).collect();
            values.extend(large);
            values.extend((0..n).map(|_| d.value(kind) * 1e-25));
        }
        let n = values.len();
        let mut big: Big = [0; 35];
        values.iter().for_each(|x| big_add(&mut big, *x, 1));
        let want = big_value(&big);
        let same = |got: f64, way: &str| {
            assert_eq!(
                got.to_bits(),
                want.to_bits(),
                "seed {seed}, {way}: {got:e}, not {want:e}"
            );
        };

        let mut one = RealSum::NEW;
        values.iter().for_each(|x| one.add(*x));
        same(one.value(), "one by one");
        let mut lanes = RealSum::NEW;
        lanes.add_all(&values);
        same(lanes.value(), "in lanes");
        // in parts of any size, merged backwards
        let cut = 1 + (d.next() as usize) % n;
        let mut all = RealSum::NEW;
        for c in values.chunks(cut).rev() {
            let mut part = RealSum::NEW;
            part.add_all(c);
            all.merge(&part);
        }
        same(all.value(), "in parts");
        // by cell, then the cells together
        let of: Vec<u32> = (0..n as u32).map(|i| i % 5).collect();
        let mut by_cell = CellSums::new(5);
        by_cell.add(&of, &values);
        let mut cells = RealSum::NEW;
        (0..5).for_each(|c| cells.merge(&by_cell.sum(c).0));
        same(cells.value(), "by cell");
        let grid = Grid::of(values.iter().copied()).unwrap();
        if grid.holds(n) {
            let sum = values.iter().map(|x| grid.whole(*x)).sum();
            same(grid.value(sum), "on its grid");
        } else {
            assert!(
                seed % 2 == 1 || ![0, 1, 2, 6].contains(&kind),
                "seed {seed}: an ordinary column"
            );
        }
        // the rows of each value
        values.sort_by(f64::total_cmp);
        let mut runs = RealSum::NEW;
        for r in values.chunk_by(|a, b| a.to_bits() == b.to_bits()) {
            runs.add_times(r[0], r.len() as u64);
        }
        same(runs.value(), "by value");
    }
}

#[test]
fn many_rows_of_a_value_are_that_many_times_it() {
    for (x, n) in [
        (0.1, 3),
        (0.1, u64::MAX),
        (f64::MIN_POSITIVE / 8.0, 7),
        (-1e290, 1 << 40),
    ] {
        let mut big: Big = [0; 35];
        big_add(&mut big, x, n);
        let mut s = RealSum::NEW;
        s.add_times(x, n);
        s.add_times(1e-300, 0);
        assert_eq!(s.value().to_bits(), big_value(&big).to_bits(), "{x} {n}");
    }
}

/// The sums of cells given blocks of rows, by one or by three that are then added, are those of their values one by
/// one: of every kind of values, some growing from block to block, some infinite.
#[test]
fn sums_by_cell_are_those_of_their_values() {
    for seed in 0..120u64 {
        let mut d = Draw(seed);
        let cells = [1, 2, 7, 300, 2_000][seed as usize % 5];
        let mut want = vec![(RealSum::NEW, 0u64); cells];
        let mut parts: Vec<CellSums> = (0..3).map(|_| CellSums::new(cells)).collect();
        for block in 0..24u64 {
            // (one kind for all the blocks, or another in each)
            let kind = if seed % 2 == 0 {
                seed / 10 % 9
            } else {
                d.next() % 9
            };
            let n = 1 + d.next() as usize % 1_500;
            let scale = if seed % 3 == 0 { power(block as i32) } else { 1.0 };
            let mut values: Vec<f64> = (0..n).map(|_| d.value(kind) * scale).collect();
            if seed % 40 == 39 && block == 20 {
                values[0] = f64::INFINITY;
            }
            // (some rows are of no cell)
            let of: Vec<u32> = (0..n)
                .map(|_| match d.next() {
                    r if r % 9 == 0 => u32::MAX,
                    r => (r >> 20) as u32 % (cells as u32 + 1),
                })
                .collect();
            for (c, x) in of.iter().zip(&values) {
                if let Some((sum, rows)) = want.get_mut(*c as usize) {
                    sum.add(*x);
                    *rows += 1;
                }
            }
            parts[d.next() as usize % 3].add(&of, &values);
        }
        let mut all = parts.remove(0);
        parts.iter_mut().for_each(|p| all.merge(p));
        for (i, want) in want.iter().enumerate() {
            let (got, rows) = all.sum(i);
            let what = format!("seed {seed}, cell {i} of {cells}");
            assert_eq!(rows, want.1, "{what}");
            assert_eq!(got.value().to_bits(), want.0.value().to_bits(), "{what}");
        }
    }
}

#[test]
fn what_is_no_finite_number() {
    let sum = |v: &[f64]| {
        let mut a = RealSum::NEW;
        a.add_all(v);
        let mut b = RealSum::NEW;
        v.iter().rev().for_each(|x| b.add(*x));
        assert_eq!(a.value().to_bits(), b.value().to_bits(), "{v:?}");
        a.value()
    };
    const MAX: f64 = f64::MAX;
    let inf = f64::INFINITY;
    assert_eq!(sum(&[1.0, inf, -MAX]), inf);
    assert!(sum(&[inf, 1.0, -inf]).is_nan());
    assert!(sum(&[1.0, f64::NAN]).is_nan());
    assert_eq!(sum(&[MAX, MAX]), inf);
    assert_eq!(sum(&[-MAX, -MAX, 1.0]), -inf);
    // (past the largest one on the way only)
    assert_eq!(sum(&[MAX, MAX, -MAX]), MAX);
    let mut many = vec![MAX; 40];
    many.push(-inf);
    assert_eq!(sum(&many), -inf);
    // a sum of zeros has no sign
    assert_eq!(sum(&[-0.0, -0.0]).to_bits(), 0);
    assert_eq!(sum(&[-0.0; 40]).to_bits(), 0);
    assert_eq!(sum(&[]).to_bits(), 0);
    assert!(Grid::of([1.0, inf]).is_none());
    assert!(!Grid::of([1e300, 1e-300]).unwrap().holds(2));
    assert_eq!(Grid::of([0.0, -0.0]).unwrap().value(0).to_bits(), 0);
}

/// Time of a value in a sum, each way (`BICRAFT_MICRO_ROWS` of them, one thread).
#[test]
#[ignore]
fn exact_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    for kind in [0, 1, 2, 8] {
        let mut d = Draw(7);
        let values: Vec<f64> = (0..n).map(|_| d.value(kind)).collect();
        let time = |way: &str, f: &dyn Fn() -> f64| {
            let best = (0..7).map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(f());
                t.elapsed().as_secs_f64()
            });
            let best = best.fold(f64::MAX, f64::min);
            println!("kind {kind}, {way}: {:.3} ns a value", best * 1e9 / n as f64);
        };
        time("one after another, rounded", &|| values.iter().sum());
        time("with a correction", &|| {
            let (mut s, mut c) = (0.0, 0.0);
            values.iter().for_each(|x| crate::neumaier(&mut s, &mut c, *x));
            s + c
        });
        time("exact, one by one", &|| {
            let mut s = RealSum::NEW;
            values.iter().for_each(|x| s.add(*x));
            s.value()
        });
        time("exact, in lanes", &|| {
            let mut s = RealSum::NEW;
            s.add_all(&values);
            s.value()
        });
        let grid = Grid::of(values.iter().copied()).unwrap();
        time("whole numbers", &|| {
            grid.value(values.iter().map(|x| grid.whole(*x)).sum())
        });
    }
}

/// The sum of the values from one place to another is that before the last without that before the first, to the last bit,
/// however far apart they are.
#[test]
fn values_taken_off_leave_the_sum_of_the_others() {
    let mut r = Draw(0x7a4e);
    for case in 0..200 {
        let span = [4, 60, 900][case % 3];
        let values: Vec<f64> = (0..60)
            .map(|_| {
                let x = (r.next() >> 11) as f64 * power((r.next() % span) as i32 - span as i32 / 2 - 52);
                if r.next().is_multiple_of(2) { -x } else { x }
            })
            .collect();
        let from = (r.next() % 60) as usize;
        let of = |v: &[f64]| {
            let mut s = RealSum::NEW;
            v.iter().for_each(|x| s.add(*x));
            s
        };
        let mut whole = of(&values);
        whole.take_off(&of(&values[..from]));
        assert_eq!(
            whole.value(),
            of(&values[from..]).value(),
            "case {case}, from {from}: {values:?}"
        );
    }
}
