//! The order of an answer's rows by whole numbers. A row's order keys are turned into numbers that grow
//! as the keys sort, side by side in one 128-bit number, and those are sorted. A text's number is its
//! place among the different texts of its key: a visual's rows repeat a few names many times, whose
//! collation keys, dear to make, are made once for each name and not once for each row.
//! Role: sort row

use std::cmp::Ordering;
use std::collections::HashMap;

use bicraft_locale::collation::TextOrder;

use super::super::sort;
use super::V;

/// Most different texts of a key: past them, and past a text for [`REPEATED`] rows, looking each one up
/// costs as much as making its key.
const TEXTS: usize = super::super::limit(4096, 16);
const REPEATED: usize = 4;
/// Most texts whose collation keys are held at once, and those a worker makes in turn.
const HELD: usize = super::super::limit(4096, 16);
const PART: usize = super::super::limit(128, 4);

/// One order key: a number for each row, and the bits it takes.
struct Places {
    of: Vec<u64>,
    bits: u32,
}

impl Places {
    /// The numbers `of`, counted from their smallest one, or down from their largest one (`desc`).
    fn new(mut of: Vec<u64>, desc: bool) -> Places {
        let (least, most) = of
            .iter()
            .fold((u64::MAX, 0), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        for x in &mut of {
            *x = if desc { most - *x } else { *x - least };
        }
        Places {
            of,
            bits: u64::BITS - most.saturating_sub(least).leading_zeros(),
        }
    }
}

/// The positions `0..n` as [`super::tables::sort_rows`] orders the rows: `keys` and `at` are its own, `at`
/// given a position. `None`: a key mixes kinds of values, or holds too many different texts, a number that
/// is none, or more than the bits there are.
pub(super) fn ordered<'v>(
    lang: TextOrder,
    n: usize,
    keys: &[(bool, bool)],
    at: &dyn Fn(usize, usize) -> &'v V,
) -> Option<Vec<u32>> {
    let rows = u32::try_from(n).ok()?;
    let row_bits = u32::BITS - rows.leading_zeros();
    let mut bits = row_bits;
    let mut packed = vec![0u128; n];
    for (k, (desc, stored)) in keys.iter().enumerate() {
        // a text's key is dear to make: only for the rows the keys before it leave together
        let text = || matches!((0..n).map(|i| at(i, k)).find(|v| !v.is_blank()), Some(V::Text(_)));
        let tied = match k > 0 && n <= sort::BLOCK && text() {
            true => Some(repeated(&packed)),
            false => None,
        };
        let places = match tied {
            Some(rows) if rows.is_empty() => continue,
            Some(rows) => {
                let of = |i: usize| rows.get(i).map_or(&V::Blank, |r| at(*r, k));
                let own = Places::new(numbers(lang, rows.len(), *stored, &of)?, *desc);
                let mut of = vec![0u64; n];
                for (r, x) in rows.iter().zip(&own.of) {
                    *of.get_mut(*r)? = *x;
                }
                Places { of, bits: own.bits }
            }
            None => Places::new(numbers(lang, n, *stored, &|i| at(i, k))?, *desc),
        };
        bits = bits.checked_add(places.bits).filter(|b| *b <= u128::BITS)?;
        for (p, x) in packed.iter_mut().zip(&places.of) {
            // (a key of 64 bits leaves room for the shift: the number has 128)
            *p = (*p << places.bits) | u128::from(*x);
        }
    }
    for (p, r) in packed.iter_mut().zip(0..rows) {
        *p = (*p << row_bits) | u128::from(r);
    }
    if n > sort::BLOCK {
        let of = |i: usize| packed.get(i).copied();
        return sort::sorted(n, of, u128::cmp);
    }
    packed.sort_unstable();
    let mask = (1u128 << row_bits) - 1;
    packed.iter().map(|p| u32::try_from(p & mask).ok()).collect()
}

/// The places whose number another place has too.
fn repeated(numbers: &[u128]) -> Vec<usize> {
    let mut sorted: Vec<(u128, usize)> = numbers.iter().copied().zip(0..).collect();
    sorted.sort_unstable();
    let mut out: Vec<usize> = Vec::new();
    for pair in sorted.windows(2) {
        if let [(x, a), (y, b)] = pair
            && x == y
        {
            // (a place is the second of one pair and the first of the next)
            if out.last() != Some(a) {
                out.push(*a);
            }
            out.push(*b);
        }
    }
    out
}

/// The values of a key as numbers in the order [`super::tables::sort_cmp`] gives them, 0 for a blank.
fn numbers<'v>(lang: TextOrder, n: usize, stored: bool, at: &dyn Fn(usize) -> &'v V) -> Option<Vec<u64>> {
    let kind = (0..n).map(at).find(|v| !v.is_blank());
    if let Some(V::Text(_)) = kind {
        return texts(lang, n, stored, at);
    }
    (0..n)
        .map(|i| {
            Some(match (at(i), kind) {
                (V::Blank, _) => 0,
                // (compared as doubles; two of one double are told apart for whole numbers only, whose
                // places depend on the double alone)
                (V::Num(x), Some(V::Num(_))) | (V::Date(x), Some(V::Date(_))) => double(*x)?,
                (V::Cur(x), Some(V::Cur(_))) => double(super::currency::to_f64(*x))?,
                (V::Bool(b), Some(V::Bool(_))) => 1 + u64::from(*b),
                _ => return None,
            })
        })
        .collect()
}

/// A number above 0 that grows with `x`; `None`: not a number.
fn double(x: f64) -> Option<u64> {
    // (-0 is 0)
    let bits = (x + 0.0).to_bits();
    (!x.is_nan()).then_some(if x < 0.0 { !bits } else { bits | 1 << 63 })
}

/// [`numbers`] of texts: their places among the different ones, those the order holds for equal at one.
fn texts<'v>(lang: TextOrder, n: usize, stored: bool, at: &dyn Fn(usize) -> &'v V) -> Option<Vec<u64>> {
    let most = TEXTS.max(n / REPEATED);
    let mut found: HashMap<&'v str, usize> = HashMap::new();
    let mut names: Vec<&'v str> = Vec::new();
    // 0: a blank
    let mut of: Vec<u64> = Vec::with_capacity(n);
    for i in 0..n {
        of.push(match at(i) {
            V::Blank => 0,
            V::Text(t) => {
                let next = names.len();
                let number = *found.entry(t).or_insert(next);
                if number == next {
                    if next >= most {
                        return None;
                    }
                    names.push(t);
                }
                number as u64 + 1
            }
            _ => return None,
        });
    }
    let key = |i: usize| {
        let t = names.get(i).copied().unwrap_or_default();
        match stored {
            true => lang.sort_key(t),
            false => lang.sort_key_without_case(t),
        }
    };
    // (few keys are made once, and held; of more, only those being sorted)
    let (order, tied) = if names.len() <= HELD {
        let parts = bicraft_scan::pool::map(names.len().div_ceil(PART), |p| {
            let from = p.saturating_mul(PART);
            let to = from.saturating_add(PART).min(names.len());
            (from..to).map(key).collect::<Vec<_>>()
        })?;
        let keys = parts.concat();
        let of = |i: usize| keys.get(i).map_or(&[][..], Vec::as_slice);
        let mut order: Vec<u32> = (0..u32::try_from(names.len()).ok()?).collect();
        order.sort_by(|a, b| of(*a as usize).cmp(of(*b as usize)));
        let same = |w: &[u32]| matches!(w, [a, b] if of(*a as usize) == of(*b as usize));
        let tied = std::iter::once(false).chain(order.windows(2).map(same)).collect();
        (order, tied)
    } else {
        let cmp = |a: &Vec<u8>, b: &Vec<u8>| -> Ordering { a.cmp(b) };
        let order = sort::sorted(names.len(), |i| Some(key(i)), cmp)?;
        // (equal keys of a stored column are equal texts)
        let tied = match stored {
            true => Vec::new(),
            false => sort::ties(&order, |i, _| key(i), cmp),
        };
        (order, tied)
    };
    #[cfg(test)]
    super::ranks::TEXTS_KEYED.with(|n| n.set(n.get().saturating_add(names.len())));
    let mut places = vec![0u64; names.len() + 1];
    let mut place = 0;
    for (i, name) in order.iter().enumerate() {
        if !tied.get(i).copied().unwrap_or(false) {
            place += 1;
        }
        *places.get_mut(*name as usize + 1)? = place;
    }
    for x in &mut of {
        *x = places.get(usize::try_from(*x).ok()?).copied()?;
    }
    Some(of)
}
