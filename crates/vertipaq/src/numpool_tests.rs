use super::*;
use crate::coded::bits_and_kind;
use crate::{CodedColumn, GrowingColumn, Parts, Rows};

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

/// Some rows of a kind of numbers, and the same as cells.
fn drawn(seed: &mut u64, kind: usize, spread: usize) -> (Rows, Vec<CellValue>) {
    let n = next(seed, 200);
    let ints: Vec<i64> = (0..n).map(|_| next(seed, spread) as i64 - 9).collect();
    let blank: Vec<bool> = match next(seed, 3) {
        0 => (0..n).map(|_| next(seed, 5) == 0).collect(),
        _ => Vec::new(),
    };
    let real = |i: &i64| match i {
        3 => f64::NAN,
        4 => -0.0,
        5 => 0.0,
        i => *i as f64 / 4.0,
    };
    let reals: Vec<f64> = ints.iter().map(real).collect();
    let rows = match kind {
        0 => Rows::Int(ints.clone(), blank.clone()),
        1 => Rows::Decimal(ints.clone(), blank.clone()),
        2 => Rows::Real(reals.clone(), blank.clone()),
        _ => Rows::DateTime(reals.clone(), blank.clone()),
    };
    let cell = |row: usize| match kind {
        _ if blank.get(row) == Some(&true) => CellValue::Null,
        0 => CellValue::Int(ints[row]),
        1 => CellValue::Decimal(ints[row]),
        2 => CellValue::Real(reals[row]),
        _ => CellValue::DateTime(reals[row]),
    };
    (rows, (0..n).map(cell).collect())
}

fn bits(cells: &[CellValue]) -> Vec<Option<(u64, u64)>> {
    cells.iter().map(bits_and_kind).collect()
}

/// The kind and the bits of each distinct value of `cells`, the blank first, and the code of each row: looked for
/// one by one, with nothing of the columns under test.
fn coded(cells: &[CellValue]) -> (Vec<Option<(u64, u64)>>, Vec<u32>) {
    let mut held = std::collections::HashMap::from([(None, 0u32)]);
    let mut values = vec![None];
    let codes = bits(cells).into_iter().map(|v| {
        *held.entry(v).or_insert_with(|| {
            values.push(v);
            values.len() as u32 - 1
        })
    });
    let codes = codes.collect();
    (values, codes)
}

/// A column of many numbers, held in a pool, has the values and the codes of the one that holds a cell for
/// each: as its rows come, once columns are put together, and once another kind of value is added.
#[test]
fn a_column_of_many_numbers_is_the_one_of_cells() {
    let mut seed = 0x5EED_u64;
    let (mut pooled, mut mixed, mut joined) = (0, 0, 0);
    for case in 0..1_500 {
        let mut kind = next(&mut seed, 4);
        let spread = [20, 70, 400, 100_000][next(&mut seed, 4)];
        let (mut column, mut other) = (GrowingColumn::default(), GrowingColumn::default());
        let (mut cells, mut others) = (Vec::new(), Vec::new());
        for _ in 0..next(&mut seed, 9) {
            // (now and then the column goes on with another kind)
            if next(&mut seed, 20) == 0 {
                kind = next(&mut seed, 4);
            }
            let (rows, own) = drawn(&mut seed, kind, spread);
            let (to, all) = match next(&mut seed, 4) {
                0 => (&mut other, &mut others),
                _ => (&mut column, &mut cells),
            };
            to.append(rows, &threads).unwrap();
            all.extend(own);
            if next(&mut seed, 5) == 0 {
                to.settle(&threads).unwrap();
            }
        }
        let (mut column, other) = (column.finish(&threads).unwrap(), other.finish(&threads).unwrap());
        joined += usize::from(other.numbers().is_some() && column.numbers().is_some());
        column.append_owned(other).unwrap();
        cells.extend(others);
        let (want, mut codes) = coded(&cells);
        let mut pushed = CodedColumn::default();
        cells.iter().for_each(|v| pushed.push(v.clone()).unwrap());
        for column in [&column, &pushed] {
            assert_eq!(column.codes().to_vec(), codes, "case {case}");
            assert_eq!(column.distinct_len(), want.len());
            for code in 0..want.len() as u32 + 1 {
                let of = column.value(code).map(|v| bits_and_kind(&v.into()));
                assert_eq!(of, want.get(code as usize).copied(), "case {case}, code {code}");
            }
            assert_eq!(bits(column.distinct()), want, "case {case}");
        }
        let mut odd = column.clone();
        if let Some(numbers) = column.numbers() {
            pooled += 1;
            assert_eq!(bits(&numbers.cells()), want);
            let v = [CellValue::Text("x".into()), CellValue::Bool(true)][case % 2].clone();
            odd.push(v.clone()).unwrap();
            codes.push(want.len() as u32);
            assert!(odd.numbers().is_none());
            assert_eq!(odd.codes().to_vec(), codes);
            mixed += 1;
        }
        // its values are moved as they are held
        let held = column.distinct_len() - 1;
        let is_pool = column.numbers().is_some();
        match column.into_parts().0 {
            Parts::Numbers(n) => assert!(is_pool && n.len() == held),
            Parts::Cells(v) => assert!(!is_pool && v.len() == held + 1),
            Parts::Texts(_) => panic!("no text was given"),
        }
    }
    assert!(
        pooled > 150 && mixed > 150 && joined > 50,
        "{pooled}, {mixed}, {joined}"
    );
}

/// Numbers made those of another kind where they are: the column of each row's own, which takes more rows after; one
/// that holds another number, or two that would be one, stays as it was.
#[test]
fn numbers_turned_into_another_kind_are_those_of_the_rows() {
    let real = |x: f64| CellValue::Real(x);
    let whole: Vec<CellValue> = (0..300).map(|i| real(f64::from(i * 7 % 211) - 40.0)).collect();
    let with = |more: &[CellValue]| [&whole[..], &[CellValue::Null], more, &whole[..9]].concat();
    let ints: Vec<CellValue> = (0..300).map(|i| CellValue::Int(i * 5 % 199 - 30)).collect();
    let past = [&ints[..], &[CellValue::Int((1 << 53) + 1)]].concat();
    let to_int = |v: &CellValue| match v {
        CellValue::Real(x) => CellValue::Int(*x as i64),
        v => v.clone(),
    };
    let to_real = |v: &CellValue| match v {
        CellValue::Int(n) => CellValue::Real(*n as f64),
        v => v.clone(),
    };
    let to_date = |v: &CellValue| match v {
        CellValue::Real(x) => CellValue::DateTime(*x),
        v => v.clone(),
    };
    type Each<'f> = &'f dyn Fn(&CellValue) -> CellValue;
    let cases: [(Vec<CellValue>, NumberKind, Option<Each<'_>>); 8] = [
        (with(&[]), NumberKind::Int, Some(&to_int)),
        (with(&[real(0.5)]), NumberKind::Int, None),
        (with(&[real(9.1e15)]), NumberKind::Int, None),
        (with(&[real(-0.0)]), NumberKind::Int, None),
        (
            with(&[real(0.5), real(f64::NAN)]),
            NumberKind::DateTime,
            Some(&to_date),
        ),
        (with(&[]), NumberKind::Decimal, None),
        (ints, NumberKind::Real, Some(&to_real)),
        (past, NumberKind::Real, None),
    ];
    for (rows, kind, each) in cases {
        let mut column = CodedColumn::from_slice(&rows).unwrap();
        assert!(column.numbers().is_some());
        assert_eq!(column.turn_into(kind), each.is_some(), "{kind:?}");
        let mut want: Vec<CellValue> = match each {
            Some(each) => rows.iter().map(each).collect(),
            None => rows,
        };
        let bits = |v: &[CellValue]| v.iter().map(bits_and_kind).collect::<Vec<_>>();
        assert_eq!(bits(&column.to_vec()), bits(&want), "{kind:?}");
        let more: Vec<CellValue> = want
            .iter()
            .rev()
            .cloned()
            .chain([CellValue::Int(77_777)])
            .collect();
        column.extend(more.iter().cloned()).unwrap();
        want.extend(more);
        let again = CodedColumn::from_slice(&want).unwrap();
        assert_eq!(bits(&column.to_vec()), bits(&want), "{kind:?}");
        assert_eq!(column.distinct_len(), again.distinct_len(), "{kind:?}");
    }
}
