//! The rows whose value lies between two limits of their own group: the sales above the average of
//! their customer.
//!
//! Role: filter row (fast-path)
//!
//! The groups' limits are known before the scan, so a row is read once, whatever the number of
//! different values: no group of a value and a member is made (`docs/storage-engine.md`, "Rows beside a
//! value of their group").

use crate::{BLOCK, Col, Key, MORSEL, Plan, RealValues, Scratch, pool};

/// The numbers compared with the limits.
#[derive(Clone, Copy)]
pub enum Beside<'a> {
    /// By the codes of a column; a NaN is within no limits.
    Codes(Col<'a>, &'a [f64]),
    /// One a row, as [`RealValues::by_rows`] has them; whether a row without one is compared as zero, or is within none.
    Rows(&'a [f64], bool),
}

/// Whether each of `rows` rows has a value within the limits of its group of `key`, both of them kept: `limits` by group.
/// `None`: a worker failed.
pub fn rows_between(
    rows: usize,
    key: &Key<'_>,
    values: Beside<'_>,
    limits: &[(f64, f64)],
) -> Option<Vec<bool>> {
    let plan = Plan::beside(rows, key);
    let mut out = vec![false; rows];
    let done = pool::each(out.chunks_mut(MORSEL).collect(), |i, out: &mut [bool]| {
        let first = i.saturating_mul(MORSEL);
        let (mut scr, mut unpacked) = (Scratch::default(), Vec::new());
        for (k, out) in out.chunks_mut(BLOCK).enumerate() {
            let from = first.saturating_add(k.saturating_mul(BLOCK));
            plan.groups(from, out.len(), &mut scr.keys, &mut scr.groups);
            match values {
                Beside::Codes(codes, values) => {
                    let codes = codes.block(from, out.len(), &mut unpacked);
                    for ((kept, group), code) in out.iter_mut().zip(&scr.groups).zip(codes) {
                        if let (Some(x), Some((least, most))) =
                            (values.get(*code as usize), limits.get(*group as usize))
                        {
                            *kept = (x >= least) & (x <= most);
                        }
                    }
                }
                Beside::Rows(values, blank) => {
                    let own = values.get(from..).unwrap_or(&[]);
                    for ((kept, group), x) in out.iter_mut().zip(&scr.groups).zip(own) {
                        if let Some((least, most)) = limits.get(*group as usize) {
                            let some = blank | (x.to_bits() != RealValues::NONE.to_bits());
                            *kept = (x >= least) & (x <= most) & some;
                        }
                    }
                }
            }
        }
    });
    done.then_some(out)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::KeyPart;

    /// Rows over several morsels, each beside the limits of its group: what reading them one by one gives.
    #[test]
    fn a_row_is_kept_by_the_limits_of_its_own_group() {
        let rows = MORSEL + BLOCK + 7;
        let groups: Vec<u32> = (0..rows as u32).map(|r| r.wrapping_mul(7) % 5).collect();
        let codes: Vec<u32> = (0..rows as u32).map(|r| r.wrapping_mul(31) % 11).collect();
        let mut values: Vec<f64> = (0..11).map(|x| f64::from(x) - 4.0).collect();
        values.splice(3..4, [f64::NAN]);
        let limits = [
            (0.0, 3.0),
            (f64::INFINITY, f64::NEG_INFINITY),
            (-9.0, 9.0),
            (2.0, 2.0),
            (-4.0, 0.0),
        ];
        let part = KeyPart {
            codes: Col::Plain(&groups),
            lut: None,
            card: 5,
        };
        let key = Key::new(vec![part]).unwrap();
        let kept = rows_between(rows, &key, Beside::Codes(Col::Plain(&codes), &values), &limits).unwrap();
        // (the same one a row, the value that is none as a row without one)
        let none = |x: f64| if x.is_nan() { RealValues::NONE } else { x };
        let each: Vec<f64> = codes.iter().map(|c| none(values[*c as usize])).collect();
        let by_row = rows_between(rows, &key, Beside::Rows(&each, false), &limits).unwrap();
        assert_eq!(by_row, kept);
        let as_zero = rows_between(rows, &key, Beside::Rows(&each, true), &limits).unwrap();
        for ((k, code), group) in as_zero.iter().zip(&codes).zip(&groups) {
            let (x, (least, most)) = (values[*code as usize], limits[*group as usize]);
            let x = if x.is_nan() { 0.0 } else { x };
            assert_eq!(*k, x >= least && x <= most, "code {code} of group {group}");
        }
        for ((k, code), group) in kept.iter().zip(&codes).zip(&groups) {
            let (x, limits) = (values.get(*code as usize), limits.get(*group as usize));
            let (x, (least, most)) = (*x.unwrap(), limits.unwrap());
            assert_eq!(*k, x >= *least && x <= *most, "code {code} of group {group}");
        }
        assert!(kept.iter().any(|k| *k) && kept.iter().any(|k| !*k));
    }
}
