//! The ids a set has met, near one another and far apart.

use super::*;

/// Ids near one another and far apart are each found new once, in the order they come, as a set of the
/// standard library finds them; far apart, the set takes room for the rows, not for the range.
#[test]
fn an_id_is_new_once_wherever_the_others_lie() {
    let mut x = 5u64;
    let mut below = |n: u32| {
        x = x
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        ((x >> 33) % u64::from(n)) as u32
    };
    for (max, rows, step) in [
        (900, 5_000, 1),
        (1 << 30, 40_000, 1),
        (1 << 30, 40_000, 7_001),
        (1 << 24, 3_000, 1 << 12),
        ((1 << 23) - 1, 9_000, 3),
    ] {
        let mut set = IdSet::new(max, rows);
        let mut met = std::collections::HashSet::new();
        let (mut out, mut want, mut fresh) = (Vec::new(), Vec::new(), vec![0; 512]);
        let mut left = rows;
        while left > 0 {
            let n = left.min(512);
            left -= n;
            // (ids asked for again, and multiples of one number, which a poor hash puts together)
            let ids: Vec<u32> = (0..n)
                .map(|_| below(max / step + 1) / 3 * 3 * step % (max + 1))
                .collect();
            want.extend(ids.iter().copied().filter(|id| met.insert(*id)));
            set.note_new(&ids, &mut fresh, &mut out);
            let (lo, hi) = (*ids.iter().min().unwrap(), *ids.iter().max().unwrap());
            assert!(!set.all_met(lo, hi) || (lo..=hi).all(|id| met.contains(&id)));
        }
        assert_eq!(out, want, "{max} {rows} {step}");
        for _ in 0..5_000 {
            let id = below(max) + 1;
            assert_eq!(set.has(id), met.contains(&id));
        }
        assert!(want.iter().all(|id| set.has(*id)));
        assert!(!set.has(u32::MAX));
        assert!(
            set.bytes() <= (NEAR_BITS.get() / 8).max(rows * 32),
            "{max} {rows}"
        );
    }
}
