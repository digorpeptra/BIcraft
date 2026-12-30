//! Expressions of texts and dates in the plan by blocks: random ones over random models, each of whose values is as
//! the general evaluator's, whichever way it was computed (by value, by set of values or by row).
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::super::same_tests::{EXACT, apart, plain, reference, session, unanswered, var, wider};
use super::super::super::storage_fuzz::Rng;
use super::super::tests::{as_the_reference, by_blocks};

/// A text, of the columns `texts` and `numbers`.
fn text(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(20) {
        return (*r.pick(&[
            "Sales[Tag]",
            "Sales[Tag]",
            "RELATED(Prod[Name])",
            "RELATED(Cat[Name])",
            "FORMAT(Sales[Date], \"yyyy-mm-dd\")",
            "\"a-b 1\"",
            "\"é😀\"",
            "BLANK()",
        ]))
        .to_string();
    }
    let d = depth - 1;
    let k = r.below(5) as i64 - 1;
    match r.below(17) {
        0 => format!("LEFT({}, {})", text(r, d), number(r, d)),
        1 => format!("RIGHT({}, {k})", text(r, d)),
        2 => format!("MID({}, {}, {k})", text(r, d), number(r, d)),
        3 => format!("REPLACE({}, {}, {k}, {})", text(r, d), 1 + r.below(3), text(r, 0)),
        4 => format!("REPT({}, {k})", text(r, d)),
        5 => format!(
            "SUBSTITUTE({}, \"a\", {}, {})",
            text(r, d),
            text(r, 0),
            1 + r.below(2)
        ),
        6 => format!("SUBSTITUTE({}, {}, \"\")", text(r, d), text(r, 0)),
        7 => format!("TRIM(\" \" & {} & \"  \")", text(r, d)),
        8 => format!("UPPER({}) & LOWER({})", text(r, d), text(r, d)),
        9 => format!("CONCATENATE({}, {})", text(r, d), number(r, d)),
        10 => format!("IFERROR({}, {})", text(r, d), text(r, d)),
        11 => format!("IF({}, {}, {})", test(r, d), text(r, d), text(r, d)),
        12 => format!(
            "VAR t = {} VAR n = {} RETURN LEFT(t, 1) & n & t",
            text(r, d),
            number(r, d)
        ),
        13 => format!("COALESCE({}, {})", text(r, d), text(r, d)),
        14 => format!("Sales[Qty] & \"/\" & {}", text(r, d)),
        15 => format!("Sales[Date] & {}", text(r, d)),
        _ => format!("{} & {}", text(r, d), text(r, d)),
    }
}

fn number(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(30) {
        return (*r.pick(&["1", "2", "Sales[Qty]", "Sales[Weight]", "BLANK()"])).to_string();
    }
    let d = depth - 1;
    match r.below(9) {
        0 => format!("LEN({})", text(r, d)),
        1 => format!("SEARCH(\"?\", {}, 1, 1)", text(r, d)),
        2 => format!("FIND(\"b\", {}, {}, 0)", text(r, d), 1 + r.below(2)),
        3 => format!("SEARCH({}, {})", text(r, 0), text(r, d)),
        4 => format!("WEEKNUM(Sales[Date], {})", 1 + r.below(3)),
        5 => format!("WEEKDAY(Sales[Ship], {})", 1 + r.below(3)),
        6 => format!(
            "{}(Sales[Ship] + 0.37)",
            r.pick(&["HOUR", "MINUTE", "SECOND", "DAY", "MONTH", "YEAR", "QUARTER"])
        ),
        7 => format!("IFERROR({}, 1)", number(r, d)),
        _ => format!("({} + {})", number(r, d), number(r, d)),
    }
}

fn test(r: &mut Rng, depth: u32) -> String {
    let op = *r.pick(&["=", "==", "<>", "<", ">="]);
    match r.below(5) {
        0 => format!("EXACT({}, {})", text(r, depth), text(r, depth)),
        1 => format!("CONTAINSSTRINGEXACT({}, {})", text(r, depth), text(r, 0)),
        2 => format!("CONTAINSSTRING({}, \"a*b\")", text(r, depth)),
        3 => format!("ISERROR({})", number(r, depth)),
        _ => format!("{} {op} {}", text(r, depth), text(r, depth)),
    }
}

#[test]
fn texts_are_the_general_evaluators() {
    let cases = var("BICRAFT_FUZZ_CASES", 200);
    let start = var("BICRAFT_FUZZ_SEED", 0x0886);
    let (mut wrong, mut taken, mut answered) = (Vec::new(), 0u64, 0u64);
    let mut left: std::collections::BTreeMap<String, u64> = Default::default();
    for m in 0..cases.div_ceil(20) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        // (the second kind has whole numbers a double does not hold, and texts that are numbers)
        let d = if m % 2 == 0 { plain(&mut r) } else { wider(&mut r) };
        let mut s = session(&d);
        for _ in 0..20 {
            let (a, b) = (text(&mut r, 3), number(&mut r, 2));
            // (an error of a row that is caught leaves the others to be compared; of the others the first is told)
            let (a, b) = match r.below(4) {
                0 => (a, b),
                _ => (format!("IFERROR({a}, \"error\")"), format!("IFERROR({b}, -1)")),
            };
            let p = format!("SELECTCOLUMNS(Sales, \"g0\", {a}, \"g1\", {b}, \"n\", 1)");
            let q = match r.below(4) {
                0 => format!("EVALUATE {p}"),
                1 => format!("DEFINE VAR p = {p} EVALUATE DISTINCT(SELECTCOLUMNS(p, \"g0\", [g0]))"),
                2 => format!("DEFINE VAR p = {p} EVALUATE FILTER(p, {})", test(&mut r, 1)),
                _ => format!(
                    "DEFINE VAR p = {p} EVALUATE GROUPBY(p, [g0], \"a0\", SUMX(CURRENTGROUP(), [n]), \"a1\", MAXX(CURRENTGROUP(), [g1]))"
                ),
            };
            let (got, why) = by_blocks(&mut s, &q);
            if let Some(why) = why {
                *left.entry(why).or_default() += 1;
                continue;
            }
            taken += 1;
            let reference = reference(&mut s, &q);
            if unanswered(&reference) {
                continue;
            }
            answered += u64::from(reference.is_ok());
            if !as_the_reference(&reference, &got, false) {
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "seed {seed}\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
        if wrong.len() >= 3 {
            break;
        }
    }
    println!("taken {taken}, answered {answered} of {cases}; left: {left:#?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(left.is_empty(), "left to the evaluator: {left:#?}");
    assert!(answered * 3 > cases, "{answered} answered of {cases}");
}

/// Texts of nine languages, one for nearly each row, put in capitals, taken in the order of their language and searched for a piece:
/// the answers are the general evaluator's, whichever way the texts are told apart and searched.
///
/// `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.
#[test]
fn texts_of_nine_languages_are_grouped_ordered_and_searched_alike() {
    use super::super::super::pred::SEARCHED_TOGETHER;
    let languages: [(&str, &[&str]); 9] = [
        ("en-US", &["a", "B", "c", "D", "-", "'", " ", "é", "1", "3"]),
        ("fr-FR", &["é", "É", "è", "e", "œ", "Œ", "ç", "à", "-", "3"]),
        ("de-DE", &["ß", "ss", "ü", "Ü", "ä", "a", "o", "ö", "S", "3"]),
        ("es-ES", &["ñ", "Ñ", "n", "á", "a", "ll", "¿", "o", "z", "3"]),
        ("pl-PL", &["ł", "Ł", "ą", "ż", "ź", "z", "n", "ń", "ŋ", "3"]),
        ("tr-TR", &["i", "I", "ı", "İ", "ş", "ğ", "s", "g", "k", "3"]),
        ("ru-RU", &["ж", "Ж", "ё", "е", "й", "и", "щ", "Щ", "-", "3"]),
        (
            "ja-JP",
            &["ア", "ｱ", "あ", "カ", "ガ", "ｶﾞ", "漢", "３", "3", "Ａ"],
        ),
        ("el-GR", &["σ", "Σ", "ς", "ά", "α", "Α", "ω", "Ω", "x", "3"]),
    ];
    let alone = || super::ONE_EACH.with(std::cell::Cell::get);
    let each = alone();
    let cases = var("BICRAFT_FUZZ_CASES", 18);
    let start = var("BICRAFT_FUZZ_SEED", 0x1126);
    let (recased, searched) = (
        super::RECASED.with(|k| k.get()),
        SEARCHED_TOGETHER.with(|k| k.get()),
    );
    let (mut wrong, mut answered) = (Vec::new(), 0);
    let mut left: std::collections::BTreeMap<String, u32> = Default::default();
    for case in 0..cases {
        let seed = start.wrapping_mul(1_000).wrapping_add(case);
        let mut r = Rng(seed);
        let (culture, letters) = languages[(case % 9) as usize];
        // (one letter written in one way alone leaves the texts of its rows apart in capitals)
        let plain = case % 2 == 0;
        let drawn = |r: &mut Rng, most: u32| -> String {
            let n = 1 + r.below(most.into());
            (0..n).map(|_| *r.pick(letters)).collect()
        };
        let rows: Vec<String> = (0..700)
            .map(|i| {
                // (some columns have a text of its own for each row, and no blank)
                let t = match if case % 4 == 0 { 11 } else { r.below(12) } {
                    0 => "null".to_string(),
                    1 => format!("\"{} \"", drawn(&mut r, 3)),
                    _ if plain => format!("\"id-{:03}{}\"", i * 11 % 700, ["a", "b"][i % 2]),
                    _ => format!("\"{}{}\"", drawn(&mut r, 6), i % 300),
                };
                format!("{{{t}, {}}}", i % 13)
            })
            .collect();
        let m = format!(
            "#table(type table [C = text, N = Int64.Type], {{{}}})",
            rows.join(", ")
        );
        let mut s = crate::Session::new();
        for (id, p) in [
            ("model.new", serde_json::json!({"name": "M", "culture": culture})),
            ("table.import", serde_json::json!({"name": "T", "m": m})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let mut asked = Vec::new();
        for up in ["UPPER", "LOWER"] {
            let p = format!(
                "SELECTCOLUMNS(FILTER(T, NOT(ISBLANK(T[C]))), \"g\", {up}(T[C]), \"n\", 1, \"v\", T[N])"
            );
            for (desc, by) in [("ASC", "[a], DESC, [g], ASC"), ("DESC", "[g], DESC")] {
                asked.push(format!(
                    "DEFINE VAR p = {p} EVALUATE TOPN({}, GROUPBY(p, [g], \"a\", SUMX(CURRENTGROUP(), [n]), \
                     \"b\", SUMX(CURRENTGROUP(), [v])), {by}) ORDER BY [g] {desc}",
                    1 + r.below(9)
                ));
            }
        }
        for _ in 0..6 {
            let mut piece = drawn(&mut r, 3);
            match r.below(8) {
                0 => piece.push_str("?3"),
                1 => piece.insert(0, '*'),
                2 => piece = "D-1".into(),
                _ => {}
            }
            for holds in [
                format!("CONTAINSSTRING(T[C], \"{piece}\")"),
                format!("NOT(CONTAINSSTRING(T[C], \"{piece}\"))"),
                format!("SEARCH(\"{piece}\", T[C], 1, 0) >= 1"),
                format!("NOT(CONTAINSSTRINGEXACT(T[C], \"{piece}\"))"),
            ] {
                asked.push(format!(
                    "EVALUATE SUMMARIZECOLUMNS(T[N], FILTER(KEEPFILTERS(VALUES(T[C])), {holds}), \"rows\", COUNTROWS(T))"
                ));
            }
            asked.push(format!(
                "EVALUATE SELECTCOLUMNS(T, \"c\", T[C], \"at\", SEARCH(\"{piece}\", T[C], 1, 0), \"x\", FIND(\"{piece}\", T[C], 1, 0))"
            ));
        }
        for q in asked {
            let (got, why) = by_blocks(&mut s, &q);
            let reference = reference(&mut s, &q);
            assert!(why.is_none(), "{why:?}: {q}");
            answered += usize::from(reference.is_ok());
            if let Err(e) = &reference {
                *left.entry(format!("{e:?}")).or_insert(0) += 1;
            }
            if !as_the_reference(&reference, &got, false) {
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} {culture}\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(4)].join("\n\n")
    );
    assert!(answered > 500, "{answered} answered; {left:#?}");
    assert!(alone() - each > 1, "{} of a row for each group", alone() - each);
    let (recased, searched) = (
        super::RECASED.with(|k| k.get()) - recased,
        SEARCHED_TOGETHER.with(|k| k.get()) - searched,
    );
    assert!(
        recased > 1 && searched > 100,
        "{recased} put in capitals at once, {searched} searched at once"
    );
}
