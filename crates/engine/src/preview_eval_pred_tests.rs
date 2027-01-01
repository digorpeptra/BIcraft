//! The direct comparison of plain numbers against the comparison of values it stands for.

use super::*;

/// A predicate over a row: comparisons of the column with constants, and what joins them.
fn predicate(next: &mut impl FnMut(u64) -> u64, constants: &[V], depth: u32) -> P {
    let pick = |n: u64| constants[n as usize % constants.len()].clone();
    if depth == 0 || next(3) == 0 {
        // the column against a constant as it stores texts, or a list of them
        match next(6) {
            0 => {
                let op = [Cmp::Eq, Cmp::StrictEq, Cmp::Ne][next(3) as usize];
                return P::Stored(op, Box::new(P::Col), pick(next(64)), storage(next(3)));
            }
            1 => {
                let set = (0..1 + next(3)).map(|_| pick(next(64))).collect();
                return P::In(Box::new(P::Col), set, Some(storage(next(3))));
            }
            _ => {}
        }
        let op = ["=", "==", "<>", "<", "<=", ">", ">="][next(7) as usize];
        let (a, b) = (P::Col, P::Const(pick(next(64))));
        let (a, b) = if next(2) == 0 { (a, b) } else { (b, a) };
        return P::Cmp(
            Cmp::of(op).unwrap(),
            Box::new(a),
            Box::new(b),
            TextOrder::default(),
        );
    }
    let mut two = || {
        let (a, b) = (
            predicate(next, constants, depth - 1),
            predicate(next, constants, depth - 1),
        );
        (Box::new(a), Box::new(b))
    };
    let ((a, b), join) = (two(), next(4));
    match join {
        0 => P::AndThen(a, b),
        1 => P::OrElse(a, b),
        2 => P::And(a, b),
        _ => P::Not(a),
    }
}

/// How a column stores texts: imported or not, in a model of one language or another.
fn storage(n: u64) -> TextStorage {
    match n {
        0 => TextStorage::for_culture("en-US", false),
        1 => TextStorage::for_culture("fr-FR", true),
        _ => TextStorage::for_culture("en-US", true),
    }
}

/// The direct tests are [`P::holds`] wherever they answer, and answer for plain numbers (whole ones,
/// Currency, doubles and dates, a NaN, both zeros) and for texts matched with constant ones (case,
/// accents, trailing blanks); blanks, booleans and whole numbers past the doubles' go the general
/// way, errors included.
#[test]
fn numbers_and_texts_are_tested_as_their_values() {
    let cells = [
        CellValue::Null,
        CellValue::Int(0),
        CellValue::Int(-3),
        CellValue::Int(42),
        CellValue::Int(9_100_000_000_000_001),
        CellValue::Int(9_100_000_000_000_002),
        CellValue::Decimal(420_000),
        CellValue::Decimal(-1),
        CellValue::Real(-0.0),
        CellValue::Real(0.1),
        CellValue::Real(42.0),
        CellValue::Real(f64::NAN),
        CellValue::Real(f64::INFINITY),
        CellValue::DateTime(42.0),
        CellValue::Text("42".into()),
        CellValue::Text("Été ".into()),
        CellValue::Text("ete".into()),
        CellValue::Text("ÉTÉ".into()),
        CellValue::Text("ETE ".into()),
        CellValue::Bool(true),
    ];
    let constants: Vec<V> = cells.iter().map(V::of_cell).collect();
    let mut x = 7u64;
    let mut next = |n: u64| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) % n
    };
    let (mut direct, mut texts) = (0, 0);
    for _ in 0..4_000 {
        let p = predicate(&mut next, &constants, 3);
        for cell in &cells {
            let general = p.holds(0, &V::of_cell(cell)).ok();
            assert_eq!(p.holds_cell(cell), general, "{p:?} for {cell:?}");
            direct += usize::from(plain_cell(cell).and_then(|x| p.holds_number(0, x)).is_some());
            texts += usize::from(matches!(cell, CellValue::Text(x) if p.holds_text(x).is_some()));
        }
    }
    assert!(direct > 5_000 && texts > 500, "{direct} {texts}");
}

/// Texts looked for by their bytes where they are written one after the other, or in the index of the values,
/// are those the comparison of each finds: other lengths, other cases, a text that ends as another does.
#[test]
fn a_text_is_found_by_its_bytes_as_by_comparing_each() {
    let texts: Vec<String> = (0..3_000u32)
        .map(|i| match i % 5 {
            0 => format!("ID-{:04}", i * 7),
            1 => format!("id/{i}"),
            2 => format!("X{i} "),
            3 => String::new(),
            _ => format!("{i}"),
        })
        .collect();
    let all: String = texts.concat();
    let mut end = 0u32;
    let ends: Vec<u32> = texts
        .iter()
        .map(|t| {
            end += t.len() as u32;
            end
        })
        .collect();
    let keys = [TextStorage::for_culture("en-US", false), TextStorage::exact()];
    let mut found = 0;
    for keys in keys {
        let cased = keys.by_bytes().unwrap();
        for find in [
            "id-0035", "ID-0035", "Id/16", "x22 ", "x22", "", "44", "D-0035", "none",
        ] {
            let mut out = vec![false; texts.len()];
            mark_equal(all.as_bytes(), &ends, find.as_bytes(), cased, &mut out);
            let want: Vec<bool> = texts.iter().map(|t| keys.equivalent(t, find)).collect();
            assert_eq!(out, want, "{find}");
            found += out.iter().filter(|o| **o).count();
        }
    }
    assert!(found > 8, "{found}");
    // where a language says which texts are one, or some are changed when they are stored, each is compared
    assert_eq!(TextStorage::for_culture("fr-FR", false).by_bytes(), None);
    assert_eq!(TextStorage::for_culture("en-US", true).by_bytes(), None);
}

/// Texts compared with a few where they are, as a language tells them apart, are those the comparison of each finds.
#[test]
fn a_few_texts_are_told_among_all_as_by_comparing_each() {
    let texts: Vec<CellValue> = (0..3_000)
        .map(|i| match i % 5 {
            0 => CellValue::Null,
            1 => CellValue::Text(format!("É{i}")),
            2 => CellValue::Text(format!("iI{i}")),
            _ => CellValue::Text(format!("Id-{i}")),
        })
        .collect();
    let told = TOLD_IN_PLACE.with(std::cell::Cell::get);
    for culture in ["en-US", "fr-FR", "tr-TR"] {
        let keys = TextStorage::for_culture(culture, false);
        let d =
            ColData::of_loaded(bicraft_vertipaq::CodedColumn::from_values(texts.clone()).unwrap()).unwrap();
        let wanted = ["é11", "ii7", "ID-23", "ıı12", "nobody"].map(|t| V::Text(t.into()));
        let p = P::In(Box::new(P::Col), wanted.to_vec(), Some(keys));
        let got = allowed(&p, &d).unwrap();
        let one = |code: usize| d.values.with(code, |v| p.holds(0, &V::of_cell(v)).unwrap());
        let want: Vec<bool> = (0..d.values.len())
            .map(|c| !d.values.is_blank(c) && one(c))
            .collect();
        assert_eq!(got, want, "{culture}");
        assert!(got.iter().filter(|kept| **kept).count() >= 1, "{culture}");
    }
    assert_eq!(TOLD_IN_PLACE.with(std::cell::Cell::get) - told, 3);
}
