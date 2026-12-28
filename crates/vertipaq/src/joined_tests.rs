use super::*;
use crate::{CellValue, GrowingColumn, Rows, TextRows};

fn threads(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    std::thread::scope(|s| {
        for lane in 0..3 {
            s.spawn(move || (lane..n).step_by(3).for_each(task));
        }
    });
    true
}

fn next(seed: &mut u64, n: usize) -> usize {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 33) as usize % n.max(1)
}

/// The rows of a partition: texts, some of them in a pool, now and then with blanks or alone, or numbers.
fn part(seed: &mut u64, from: usize, kind: usize) -> CodedColumn {
    let n = [0, 1, 7, 150, 400][next(seed, 5)];
    if kind == 0 {
        return CodedColumn::from_values((0..n).map(|i| CellValue::Int((i % 90) as i64)).collect()).unwrap();
    }
    let blanks = next(seed, 4);
    let mut rows = TextRows::with_capacity(n);
    for i in 0..n {
        match kind {
            _ if blanks == 1 && i % 3 == 0 || kind == 1 => rows.push_blank(),
            // values the parts share, or that differ by their case alone
            2 => assert!(rows.push(&format!("é{}", next(seed, 300)))),
            3 if i == 0 => assert!(rows.push(if from == 0 { "last" } else { "LAST" })),
            _ => assert!(rows.push(&format!("name {}", from + i))),
        }
    }
    let mut column = GrowingColumn::default();
    column.append(Rows::Texts(rows), &threads).unwrap();
    column.finish(&threads).unwrap()
}

/// Parts of any size and kind, joined, make the column that appending each of them does, and the texts of parts
/// that share none are not copied.
#[test]
fn joined_parts_make_the_appended_column() {
    let (mut pooled, mut repeated) = (0, 0);
    for case in 0..2_400u64 {
        let mut seed = case.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let seed = &mut seed;
        let kind = 1 + next(seed, 4);
        let (mut joined, mut appended) = (JoinedColumn::default(), CodedColumn::default());
        let (mut from, mut pools, mut plain) = (0, 0, true);
        let mut first = None;
        for _ in 0..next(seed, 9) {
            let kind = match next(seed, 25) {
                0 => 0,
                1 => 1,
                _ => kind,
            };
            let part = part(seed, from, kind);
            from += part.len();
            pools += usize::from(part.pool().is_some());
            plain &= kind == 1 || kind == 4 || part.is_empty();
            if !part.is_empty() {
                first.get_or_insert(part.pool().is_some());
            }
            appended.append_owned(part.clone()).unwrap();
            joined.append(part, &threads).unwrap();
        }
        let joined = joined.finish(&threads).unwrap();
        assert_eq!(joined.len(), appended.len(), "case {case}");
        assert_eq!(joined.codes(), appended.codes(), "case {case}");
        let in_pool = joined.pool().is_some();
        if plain && pools > 1 && first == Some(true) {
            assert!(in_pool, "case {case}: texts copied");
            pooled += 1;
        }
        repeated += usize::from(pools > 1 && !in_pool);
        let shown = |c: &CodedColumn| format!("{:?}", c.distinct());
        assert_eq!(shown(&joined), shown(&appended), "case {case}");
    }
    // (both ways often enough for the comparison to mean something)
    assert!(pooled > 60 && repeated > 60, "{pooled} in pools, {repeated} not");
}
