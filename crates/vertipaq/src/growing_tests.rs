use super::*;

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

/// Rows of one of the kinds, of `spread` values about, growing or not, some of them blank.
fn drawn(seed: &mut u64, kind: usize, spread: usize, base: &mut i64) -> Rows {
    let n = next(seed, 150);
    let grows = spread == 0;
    let ints: Vec<i64> = (0..n)
        .map(|_| {
            *base += next(seed, 3) as i64;
            if grows {
                *base
            } else {
                next(seed, spread) as i64 - 7
            }
        })
        .collect();
    let blank: Vec<bool> = match next(seed, 3) {
        0 => (0..n).map(|_| next(seed, 5) == 0).collect(),
        _ => Vec::new(),
    };
    let real = |i: &i64| match i {
        // each of these is a value of its own, and compares as none of them does
        3 => f64::NAN,
        4 => -0.0,
        5 => 0.0,
        i => *i as f64 / 4.0,
    };
    match kind {
        0 => Rows::Int(ints, blank),
        1 => Rows::Decimal(ints, blank),
        2 => Rows::Real(ints.iter().map(real).collect(), blank),
        3 => Rows::DateTime(ints.iter().map(real).collect(), blank),
        _ => {
            let mut t = TextRows::with_capacity(n);
            for (row, i) in ints.iter().enumerate() {
                match blank.get(row) {
                    Some(true) => t.push_blank(),
                    _ if *i == 0 => assert!(t.push("")),
                    _ => assert!(t.push(&format!("{}{i}", "é".repeat(*i as usize % 4)))),
                }
            }
            Rows::Texts(t)
        }
    }
}

/// Appends the rows as they are pushed one by one.
fn push(rows: &Rows, column: &mut CodedColumn) {
    for row in 0..rows.len() {
        let v = match rows {
            Rows::Texts(t) => t.get(row).unwrap(),
            Rows::Int(_, blank)
            | Rows::Decimal(_, blank)
            | Rows::Real(_, blank)
            | Rows::DateTime(_, blank) => match blank.get(row) {
                Some(true) => CellValue::Null,
                _ => rows.cell(row),
            },
        };
        column.push(v).unwrap();
    }
}

fn same_columns(a: &CodedColumn, b: &CodedColumn, what: &str) {
    let shown = |c: &CodedColumn| c.distinct().iter().map(|v| format!("{v:?}")).collect::<Vec<_>>();
    assert_eq!(shown(a), shown(b), "{what}");
    assert_eq!(a.codes(), b.codes(), "{what}");
    assert_eq!(a.text_bytes() > 0, b.text_bytes() > 0, "{what}");
}

/// Any rows, in any order of kinds, settled at any time, make the column pushing each of them does.
#[test]
fn rows_numbered_together_make_the_pushed_column() {
    let cases = std::env::var("BICRAFT_GROWING_CASES").ok();
    let cases: u64 = cases.and_then(|n| n.parse().ok()).unwrap_or(400);
    let first = std::env::var("BICRAFT_GROWING_SEED").ok();
    let first: u64 = first.and_then(|n| n.parse().ok()).unwrap_or(1);
    for case in first..first + cases {
        let mut seed = case.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let seed = &mut seed;
        let kind = next(seed, 5);
        let spread = [0, 0, 6, 60, 900, 100_000][next(seed, 6)];
        let mut base = next(seed, 50) as i64;
        let mut pushed = CodedColumn::default();
        let mut growing = GrowingColumn::default();
        for _ in 0..next(seed, 14) {
            // a few columns change their kind, or stop growing
            let kind = if next(seed, 20) == 0 { next(seed, 5) } else { kind };
            let spread = if next(seed, 12) == 0 { 300 } else { spread };
            let rows = drawn(seed, kind, spread, &mut base);
            push(&rows, &mut pushed);
            growing.append(rows, &threads).unwrap();
            if next(seed, 6) == 0 {
                growing.settle(&threads).unwrap();
                assert_eq!(growing.waiting_bytes(), 0);
            }
            assert_eq!(growing.len(), pushed.len());
        }
        let mut made = growing.finish(&threads).unwrap();
        same_columns(&made, &pushed, &format!("case {case}"));
        // rows pushed after them find the values there are
        for _ in 0..3 {
            let rows = drawn(seed, kind, spread, &mut base);
            push(&rows, &mut pushed);
            rows.append_to(&mut made).unwrap();
        }
        same_columns(&made, &pushed, &format!("case {case}, more rows"));
    }
}
