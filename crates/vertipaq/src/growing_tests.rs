use crate::{CellRef, OverLeast, TextWanted};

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
            let odd = next(seed, 6);
            let mut t = TextRows::with_capacity(n);
            for (row, i) in ints.iter().enumerate() {
                match blank.get(row) {
                    Some(true) => t.push_blank(),
                    _ if *i == 0 => assert!(t.push("")),
                    // (now and then two that differ by their case alone, or that lose a blank; or two that are
                    // one value in French alone)
                    _ if odd < 2 => {
                        let end = [["a", "A", "a ", "É"], ["É", "é", "a", "b"]][odd][next(seed, 4)];
                        assert!(t.push(&format!("{i}{end}")));
                    }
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
    let mut pooled = [0, 0];
    let mut read = 0;
    for case in first..first + cases {
        let mut seed = case.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let seed = &mut seed;
        let kind = next(seed, 5);
        let spread = [0, 0, 6, 60, 900, 100_000][next(seed, 6)];
        let mut base = next(seed, 50) as i64;
        let mut pushed = CodedColumn::default();
        let mut growing = GrowingColumn::default();
        // the same rows, nothing told of them before the column is read
        let mut later = GrowingColumn::default();
        for _ in 0..next(seed, 14) {
            // a few columns change their kind, or stop growing
            let kind = if next(seed, 20) == 0 { next(seed, 5) } else { kind };
            let spread = if next(seed, 12) == 0 { 300 } else { spread };
            let rows = drawn(seed, kind, spread, &mut base);
            push(&rows, &mut pushed);
            match next(seed, 4) {
                0 => {
                    let mut coded = CodedColumn::default();
                    push(&rows, &mut coded);
                    later.append_coded_later(coded, &threads).unwrap();
                }
                // (by the thread that read them)
                1 => match KeptRows::of(rows.clone()) {
                    Ok(kept) => {
                        let mut alone = CodedColumn::default();
                        push(&rows, &mut alone);
                        for (at, want) in alone.to_vec().into_iter().enumerate() {
                            let got = kept.get(at).unwrap();
                            let nan = |v: &CellValue| matches!(v, CellValue::Real(x) | CellValue::DateTime(x) if x.is_nan());
                            assert!(
                                got == want || nan(&got) && nan(&want),
                                "case {case}, row {at}: {got:?} for {want:?}"
                            );
                        }
                        later.append_kept(kept, &threads).unwrap();
                    }
                    Err(same) => later.append_later(*same, &threads).unwrap(),
                },
                _ => later.append_later(rows.clone(), &threads).unwrap(),
            }
            assert_eq!(later.len(), pushed.len());
            growing.append(rows, &threads).unwrap();
            if next(seed, 40) == 0 {
                later.settle(&threads).unwrap();
            }
            if next(seed, 6) == 0 {
                growing.settle(&threads).unwrap();
                assert_eq!(growing.waiting_bytes(), 0);
            }
            assert_eq!(growing.len(), pushed.len());
        }
        read_as_pushed(&later, &pushed, seed, &mut read, &format!("case {case}, read"));
        read_as_pushed(
            &growing,
            &pushed,
            seed,
            &mut read,
            &format!("case {case}, read while it grows"),
        );
        let mut made = growing.finish(&threads).unwrap();
        same_columns(
            &later.clone().finish_loose(&threads).unwrap(),
            &pushed,
            &format!("case {case}, loose"),
        );
        same_columns(
            &later.finish(&threads).unwrap(),
            &pushed,
            &format!("case {case}, later"),
        );
        if let Some(pool) = made.pool() {
            pooled[usize::from(pool.is_apart())] += 1;
        }
        // the same values once stored, whatever was known of them
        for culture in ["en-US", "fr-FR"] {
            let storage = crate::system::TextStorage::for_culture(culture, true);
            let (a, b) = (
                made.clone().canonicalize(&storage),
                pushed.clone().canonicalize(&storage),
            );
            same_columns(&a.unwrap(), &b.unwrap(), &format!("case {case}, {culture}"));
        }
        same_columns(&made, &pushed, &format!("case {case}"));
        // rows pushed after them find the values there are
        for _ in 0..3 {
            let rows = drawn(seed, kind, spread, &mut base);
            push(&rows, &mut pushed);
            rows.append_to(&mut made).unwrap();
        }
        same_columns(&made, &pushed, &format!("case {case}, more rows"));
    }
    assert!(cases < 400 || pooled.iter().all(|n| *n > 5), "{pooled:?}");
    assert!(cases < 400 || read > 200, "{read}");
}

/// The blank rows of `column`, some at a time, and the rows that have a text, in any case or in its own, are those of `pushed`.
fn blanks_and_texts_as_pushed(column: &GrowingColumn, pushed: &CodedColumn, seed: &mut u64, what: &str) {
    let of = |row: usize| pushed.value(pushed.codes().get(row).unwrap()).unwrap();
    let mut start = 0;
    for rows in column.blanks_as_read() {
        let from = next(seed, rows.len());
        let mut blank = vec![true; rows.len() - from];
        rows.fill(from, &mut blank);
        assert!(!rows.has_none() || !blank.contains(&true), "{what}");
        for (i, blank) in blank.into_iter().enumerate() {
            let row = start + from + i;
            assert_eq!(blank, matches!(of(row), CellRef::Null), "{what}, row {row}");
        }
        start += rows.len();
    }
    assert_eq!(start, pushed.len(), "{what}");
    let Some(texts) = column.texts_as_stored().filter(|_| start > 0) else {
        return;
    };
    let some: Vec<String> = (0..3)
        .filter_map(|_| match of(next(seed, start)) {
            CellRef::Text(t) => Some(t.to_uppercase()),
            _ => None,
        })
        .collect();
    for cased in [false, true] {
        let wanted: Vec<TextWanted<'_>> = some.iter().map(|t| TextWanted::new(t, cased)).collect();
        let (mut got, mut from) = (Vec::new(), 0);
        for rows in &texts {
            got.extend(rows.rows_of(&wanted).into_iter().map(|row| from + row));
            from += rows.len();
        }
        let is = |row: &usize| {
            matches!(of(*row), CellRef::Text(t) if some.iter().any(|w| match cased {
                true => w == t,
                false => w.eq_ignore_ascii_case(t),
            }))
        };
        assert_eq!(got, (0..start).filter(is).collect::<Vec<_>>(), "{what}, {some:?}");
    }
}

/// The rows of `column` read by their values, some at a time, are those of `pushed`, to the bit.
fn read_as_pushed(
    column: &GrowingColumn,
    pushed: &CodedColumn,
    seed: &mut u64,
    read: &mut usize,
    what: &str,
) {
    blanks_and_texts_as_pushed(column, pushed, seed, what);
    let Some(rows) = column.as_read(&threads) else {
        return;
    };
    *read += 1;
    assert_eq!(rows.len(), pushed.len(), "{what}");
    let (least, most) = rows.ends();
    // (between two of its numbers, the ends among them, and none)
    let number = |row: usize| match pushed.value(pushed.codes().get(row).unwrap()).unwrap() {
        CellRef::Int(x) => Some(x as f64),
        CellRef::Decimal(x) => Some(x as f64 / 10_000.0),
        CellRef::Real(x) | CellRef::DateTime(x) => Some(x),
        _ => None,
    };
    if !rows.is_empty() {
        let mut end = || number(next(seed, rows.len())).unwrap_or(0.5);
        let (low, high) = (end(), end());
        let at = next(seed, rows.len());
        for blank in [false, true] {
            let mut out = vec![false; rows.len() - at];
            let (blanks, odd) = rows.within(at, (low, high), blank, &mut out);
            let numbers = || (at..rows.len()).map(number);
            assert_eq!(blanks, numbers().any(|x| x.is_none()), "{what}");
            assert!(odd || !numbers().flatten().any(f64::is_nan), "{what}");
            let want = numbers().map(|x| x.map_or(blank, |x| x >= low && x <= high));
            assert_eq!(out, want.collect::<Vec<_>>(), "{what}, from {low} to {high}");
        }
    }
    let (mut from, mut wholes, mut reals) = (0, vec![0i64; 700], vec![0f64; 700]);
    while from < rows.len() {
        let n = (1 + next(seed, 700)).min(rows.len() - from);
        let blank = f64::from_bits(0x7ff4_0000_0000_0001);
        rows.wholes(from, i64::MIN, &mut wholes[..n]);
        rows.reals(from, blank, &mut reals[..n]);
        for i in 0..n {
            let code = pushed.codes().get(from + i).unwrap();
            let (whole, real) = match pushed.value(code).unwrap() {
                CellRef::Int(x) | CellRef::Decimal(x) => {
                    assert!((least..=most).contains(&x), "{what}");
                    (x, blank)
                }
                CellRef::Real(x) | CellRef::DateTime(x) => (i64::MIN, x),
                _ => (i64::MIN, blank),
            };
            let got = match rows.is_whole() {
                true => (wholes[i], blank),
                false => (i64::MIN, reals[i]),
            };
            assert_eq!(
                (got.0, got.1.to_bits()),
                (whole, real.to_bits()),
                "{what}, row {}",
                from + i
            );
        }
        from += n;
    }
}

/// Amounts whose chunks have two decimals, four or none, some of them blank or blanks alone, are one column: a
/// number is the same whatever the chunk it is met in.
#[test]
fn amounts_of_unlike_decimals_make_the_pushed_column() {
    for few in [true, false] {
        let (mut pushed, mut later) = (CodedColumn::default(), GrowingColumn::default());
        let mut seed = 7u64;
        for chunk in 0..40 {
            let parts = if few { [100, 1, 1] } else { [100, 1, 10_000] }[chunk % 3];
            // (from -1 on, less than 2 or 5: near enough for a place each)
            let spread = parts * if few { 2 } else { 5 };
            let real = |_| (next(&mut seed, spread) as f64 - parts as f64) / parts as f64;
            // (minus nought is a value of its own, that no whole number is)
            let values: Vec<f64> = (0..200)
                .map(real)
                .map(|x| if x == 0.0 { 0.0 } else { x })
                .collect();
            let blank = match chunk % 4 {
                0 => vec![true; values.len()],
                1 => (0..values.len()).map(|i| i % 7 == 0).collect(),
                _ => Vec::new(),
            };
            let rows = match few {
                true => Rows::Real(values, blank),
                false => Rows::DateTime(values, blank),
            };
            push(&rows, &mut pushed);
            later.append_later(rows, &threads).unwrap();
        }
        assert!(
            later.numbered().is_empty(),
            "nothing is told of the rows before they are read"
        );
        same_columns(&later.finish(&threads).unwrap(), &pushed, &format!("few: {few}"));
    }
}

/// Chunks of moments kept as whole numbers of days, of minutes, of seconds or of hundredths of a day make the column that
/// pushing each row does, whichever comes after which.
#[test]
fn moments_of_unlike_parts_make_the_pushed_column() {
    let parts = [1.0, 1_440.0, 86_400.0, 100.0];
    for case in 0..40u64 {
        let mut seed = case;
        let (mut pushed, mut later) = (CodedColumn::default(), GrowingColumn::default());
        for _ in 0..8 {
            let of = parts[next(&mut seed, if case % 2 == 0 { 3 } else { 4 })];
            let spread = (of as usize).saturating_mul(2).min(3_000);
            let values = (0..200)
                .map(|_| (next(&mut seed, spread) + 1) as f64 / of)
                .collect();
            let rows = Rows::DateTime(values, Vec::new());
            push(&rows, &mut pushed);
            later.append_later(rows, &threads).unwrap();
        }
        assert!(later.numbered().is_empty());
        same_columns(&later.finish(&threads).unwrap(), &pushed, &format!("case {case}"));
    }
}

/// The bits that say in the table of hashes that a slot is free are a number like another, met by every thread
/// among the few of a column.
#[test]
fn the_number_that_marks_a_free_slot_is_kept() {
    for case in 0..20u64 {
        let (mut pushed, mut later) = (CodedColumn::default(), GrowingColumn::default());
        for chunk in 0..20u64 {
            let value = |i: u64| match (chunk, i % 20) {
                // (the first rows go in few bytes: nothing is told of any before the column is read)
                (0, _) => 1.5,
                (_, 4) => f64::from_bits(0x7ff8_dead_beef_0001),
                (_, k) => f64::from_bits((case * 20 + k + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 2),
            };
            let rows = Rows::Real((0..100).map(value).collect(), Vec::new());
            push(&rows, &mut pushed);
            later.append_later(rows, &threads).unwrap();
        }
        assert!(later.numbered().is_empty());
        same_columns(&later.finish(&threads).unwrap(), &pushed, &format!("case {case}"));
    }
}

/// Rows by the codes of a dictionary, as files have them, make the column of their numbers: one with a number twice,
/// some that no row has, blanks, and another dictionary for each chunk, whether each chunk has one or some have none. A code
/// past the dictionary is refused.
#[test]
fn rows_by_a_dictionary_make_the_pushed_column() {
    let cases = [
        (1u64, 40usize),
        (2, 40),
        (3, 5_000_000),
        (4, 5_000_000),
        (5, 40),
        (6, 40),
        (7, 5_000_000),
    ];
    for (case, spread) in cases {
        let mut seed = case;
        let (mut pushed, mut later) = (CodedColumn::default(), GrowingColumn::default());
        for chunk in 0..12 {
            let mut entries: Vec<i64> = (0..30).map(|_| next(&mut seed, spread) as i64).collect();
            entries[7] = entries[2];
            // (in the order the rows first have them)
            let mut codes: Vec<u32> = (1..=25).collect();
            codes.extend((0..400).map(|_| next(&mut seed, 26) as u32));
            let cell = |code: &u32| match code.checked_sub(1) {
                Some(at) if case % 2 == 0 => CellValue::Real(entries[at as usize] as f64 / 100.0),
                Some(at) => CellValue::Int(entries[at as usize]),
                None => CellValue::Null,
            };
            pushed.extend(codes.iter().map(cell)).unwrap();
            let rows = match case % 2 {
                0 => Rows::Real(entries.iter().map(|n| *n as f64 / 100.0).collect(), Vec::new()),
                _ => Rows::Int(entries.clone(), Vec::new()),
            };
            if case > 4 && chunk % 4 == 1 {
                // (as the pages after a dictionary that was given up)
                let row = |code: &u32| code.checked_sub(1).map(|at| entries[at as usize]);
                let blank = codes.iter().map(|code| *code == 0).collect();
                let wholes = codes.iter().map(|code| row(code).unwrap_or(0));
                let rows = match case % 2 {
                    0 => Rows::Real(wholes.map(|n| n as f64 / 100.0).collect(), blank),
                    _ => Rows::Int(wholes.collect(), blank),
                };
                later.append_later(rows, &threads).unwrap();
            } else if chunk % 3 == 0 {
                let few = || OverLeast::One(codes.iter().map(|code| *code as u8).collect());
                let kept = match chunk % 2 {
                    0 => KeptRows::of_indexed(rows, codes.clone()).unwrap(),
                    _ => KeptRows::of_few_indexed(rows, few()).unwrap(),
                };
                let got: Vec<_> = (0..kept.len()).map(|at| kept.get(at).unwrap()).collect();
                assert_eq!(got, codes.iter().map(cell).collect::<Vec<_>>());
                later.append_kept(kept, &threads).unwrap();
            } else {
                later.append_indexed_later(rows, codes, &threads).unwrap();
            }
            if (3..=4).contains(&case) && chunk == 5 {
                later.settle(&threads).unwrap();
            }
        }
        same_columns(&later.finish(&threads).unwrap(), &pushed, &format!("case {case}"));
    }
    let past =
        GrowingColumn::default().append_indexed_later(Rows::Int(vec![1], vec![]), vec![1, 2], &threads);
    assert!(past.is_err());
    assert!(KeptRows::of_indexed(Rows::Int(vec![1], vec![]), vec![1, 2]).is_err());
    assert!(KeptRows::of_few_indexed(Rows::Int(vec![1], vec![]), OverLeast::Two(vec![1, 2])).is_none());
}

/// Numbers with more places between them than rows make the column of their rows, whoever has the first row of each: some on many
/// rows, one only on the last, blanks.
#[test]
fn numbers_far_from_one_another_make_the_pushed_column() {
    for case in 0..30u64 {
        let mut seed = case;
        let (mut pushed, mut later) = (CodedColumn::default(), GrowingColumn::default());
        for chunk in 0..8 {
            let mut values: Vec<i64> = (0..100).map(|_| next(&mut seed, 600) as i64 * 7 - 900).collect();
            values[99] = if chunk == 7 { 4_000 } else { values[0] };
            let blank = match case % 2 {
                0 => Vec::new(),
                _ => (0..100).map(|_| next(&mut seed, 5) == 0).collect(),
            };
            let rows = Rows::Int(values, blank);
            push(&rows, &mut pushed);
            later.append_later(rows, &threads).unwrap();
        }
        assert!(later.numbered().is_empty());
        same_columns(&later.finish(&threads).unwrap(), &pushed, &format!("case {case}"));
    }
}

/// Texts that come back from one chunk to the next, but not in a chunk, are not held once for each of them until
/// the column is read.
#[test]
fn texts_that_come_back_in_every_chunk_are_held_once() {
    let mut later = GrowingColumn::default();
    let texts: Vec<String> = (0..20)
        .map(|i| format!("{i} {}", "a long text ".repeat(20)))
        .collect();
    let all: usize = texts.iter().map(String::len).sum();
    for _ in 0..50 {
        let mut rows = TextRows::with_capacity(40);
        for t in &texts {
            assert!(rows.push(t) && rows.push(t));
        }
        assert!(!rows.is_apart());
        later.append_later(Rows::Texts(rows), &threads).unwrap();
    }
    assert!(
        later.heap_bytes() < all * 5,
        "{} bytes for {all}",
        later.heap_bytes()
    );
}

/// Whether each row has a number of its own is seen on the rows as they were kept, as reading them one by one says: ids in
/// order, in any order, over several chunks, with one met twice in a chunk or in two, a blank, and numbers too far apart to
/// be looked at so.
#[test]
fn rows_kept_say_whether_they_are_keys() {
    let kept = |chunks: &[Vec<i64>], blank: Option<usize>| {
        let mut column = GrowingColumn::default();
        for (at, chunk) in chunks.iter().enumerate() {
            let flags = match blank {
                Some(row) if at == 1 => (0..chunk.len()).map(|i| i == row).collect(),
                _ => Vec::new(),
            };
            column
                .append_later(Rows::Int(chunk.clone(), flags), &threads)
                .unwrap();
        }
        assert!(
            !column.kept_for_later().is_empty(),
            "the rows are kept as they came"
        );
        column.has_keys_as_read(&threads)
    };
    let rows = 40_000i64;
    let of = |value: &dyn Fn(i64) -> i64| -> Vec<Vec<i64>> {
        let chunk = |k: i64| (k * rows..(k + 1) * rows).map(value).collect();
        (0..3).map(chunk).collect()
    };
    let orders: [&dyn Fn(i64) -> i64; 4] = [
        &|i| i,
        &|i| i * 7919 % 120_011 - 60_000,
        &|i| i64::MAX - i * 3,
        &|i| i64::MIN + (i ^ 1),
    ];
    for (k, order) in orders.iter().enumerate() {
        let ids = of(order);
        assert!(kept(&ids, None), "order {k}");
        assert!(!kept(&ids, Some(7)), "order {k}: a blank");
        for (chunk, row) in [(0, 9_999), (2, 39_999), (1, 0)] {
            let mut twice = ids.clone();
            twice[chunk][row] = ids[1][20_000];
            assert!(!kept(&twice, None), "order {k}: row {row} of chunk {chunk}");
        }
    }
    // the last chunk of a file is short, and waits for others as it came
    let mut short = of(&|i| i);
    short.push((1..9).map(|i| i * -5).collect());
    assert!(kept(&short, None));
    short[3][4] = 11;
    assert!(!kept(&short, None));
    // (not known, which is said as it is of rows that are none)
    assert!(!kept(&of(&|i| i * 1_000), None));
}

/// Whole numbers near the first one, at each limit of what four bytes hold and at the ends of 64 bits, blank or not, come
/// back as they were.
#[test]
fn numbers_near_the_first_come_back() {
    const FAR: i64 = 1 << 31;
    let starts = [
        0,
        5,
        -FAR,
        i64::MAX,
        i64::MIN,
        i64::MAX - 3,
        i64::MIN + FAR - 1,
        1 << 53,
    ];
    let steps = [
        0,
        1,
        -1,
        255,
        256,
        -65_536,
        FAR - 1,
        FAR,
        FAR + 1,
        -FAR,
        -FAR - 1,
        i64::MAX,
        i64::MIN,
    ];
    for start in starts {
        for step in steps {
            for blank in [None, Some(0), Some(2_000)] {
                let mut v: Vec<i64> = (0..3_000).map(|i| start.wrapping_add(i % 2)).collect();
                v[1_500] = start.wrapping_add(step);
                let flags: Vec<bool> = match blank {
                    Some(at) => (0..v.len()).map(|i| i == at).collect(),
                    None => Vec::new(),
                };
                if let Some(at) = blank {
                    // (what a blank row holds is nothing)
                    v[at] = i64::MIN / 3;
                }
                let mut column = GrowingColumn::default();
                column
                    .append_later(Rows::Int(v.clone(), flags), &threads)
                    .unwrap();
                let (least, most) = column.as_read(&threads).unwrap().ends();
                let mut given = v.iter().enumerate().filter(|(i, _)| blank != Some(*i));
                assert!(
                    given.all(|(_, v)| (least..=most).contains(v)),
                    "{start} {step}: {least} {most}"
                );
                let got = column.finish(&threads).unwrap();
                let want = v.iter().enumerate().map(|(i, v)| match blank == Some(i) {
                    true => CellValue::Null,
                    false => CellValue::Int(*v),
                });
                assert!(
                    got.iter().eq(want.collect::<Vec<_>>().iter()),
                    "{start} {step} {blank:?}"
                );
            }
        }
    }
}
