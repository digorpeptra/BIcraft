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
    if kind == 5 {
        // (numbers, some in every part, others growing)
        let of = next(seed, 900);
        let value = |i: usize, n: usize| match of % 3 {
            _ if n == 0 => CellValue::Null,
            0 => CellValue::Int((n * 7) as i64),
            1 => CellValue::Int((from + i) as i64 * 1_000_003),
            _ => CellValue::Real(n as f64 / 8.0 - 20.0),
        };
        let cells = (0..n).map(|i| value(i, next(seed, 300))).collect();
        return CodedColumn::from_values(cells).unwrap();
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
    let (mut pooled, mut repeated, mut numbers) = (0, 0, 0);
    for case in 0..2_400u64 {
        let mut seed = case.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let seed = &mut seed;
        let kind = 1 + next(seed, 5);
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
        let together = joined.together.is_some();
        assert!(from == 0 || joined.heap_bytes() > 0);
        let joined = joined.finish(&threads).unwrap();
        assert_eq!(joined.len(), appended.len(), "case {case}");
        assert_eq!(joined.codes(), appended.codes(), "case {case}");
        let in_pool = joined.pool().is_some();
        if plain && pools > 1 && first == Some(true) {
            assert!(in_pool, "case {case}: texts copied");
            pooled += 1;
        }
        repeated += usize::from(together && in_pool);
        numbers += usize::from(together && kind == 5);
        let shown = |c: &CodedColumn| format!("{:?}", c.distinct());
        assert_eq!(shown(&joined), shown(&appended), "case {case}");
    }
    // (both ways often enough for the comparison to mean something)
    assert!(
        pooled > 60 && repeated > 60 && numbers > 60,
        "{pooled} where they were, {repeated} of texts and {numbers} of numbers told apart together"
    );
}

/// Some rows of a column are those rows put in a column of their own, to the code, however its values are held.
#[test]
fn a_range_is_the_column_of_its_rows() {
    let (mut pools, mut numbers) = (0, 0);
    for case in 0..900u64 {
        let mut seed = case.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let column = part(&mut seed, 5, (case % 6) as usize);
        let from = next(&mut seed, column.len() + 1);
        let to = from + next(&mut seed, column.len() - from + 1);
        let got = column.range(from, to).unwrap();
        let want = CodedColumn::from_values(column.to_vec()[from..to].to_vec()).unwrap();
        pools += usize::from(got.pool().is_some());
        numbers += usize::from(got.numbers().is_some());
        assert_eq!(got.codes(), want.codes(), "case {case}");
        assert_eq!(
            format!("{:?}", got.to_vec()),
            format!("{:?}", want.to_vec()),
            "case {case}"
        );
        assert_eq!(got.text_bytes(), want.text_bytes(), "case {case}");
        // (and takes other rows after them)
        let (mut more, mut wanted) = (got, want);
        more.append_owned(column.clone()).unwrap();
        wanted.append_owned(column).unwrap();
        assert_eq!(more.codes(), wanted.codes(), "case {case}");
    }
    assert!(
        pools > 60 && numbers > 30,
        "{pools} of texts in a pool, {numbers} of numbers"
    );
}
