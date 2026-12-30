//! The first rows of a grouping of many groups (`preview_eval_topn_narrow.rs`) are those of the grouping
//! made whole.

use bicraft_locale::collation::TextOrder;

use super::V;
use super::places::ordered;
use super::same_tests::{agree, all_answers, random, session, size};
use super::storage_fuzz::Rng;
use super::subtotals::LEVEL_TOPS;
use super::tables::sort_cmp;
use super::topn::narrow::{NARROWED, SOME_ROWS};

/// `TOPN` by grouping columns and values, over groupings of several tables with and without subtotals and
/// filters, is the general evaluator's: the rows it keeps and those that tie with the last.
#[test]
fn the_first_rows_of_many_groups_are_those_of_all_of_them() {
    let _evaluator = crate::preview::by_evaluator();
    let var = |name: &str, or: u64| {
        let own = bicraft_env::var(name).ok().and_then(|v| v.parse().ok());
        own.unwrap_or(or)
    };
    let (cases, seed) = (var("BICRAFT_FUZZ_CASES", 160), var("BICRAFT_FUZZ_SEED", 0x70FA));
    let counts = || {
        let of = |c: &'static std::thread::LocalKey<std::cell::Cell<usize>>| c.with(std::cell::Cell::get);
        (of(&NARROWED), of(&LEVEL_TOPS), of(&SOME_ROWS))
    };
    let before = counts();
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(8) {
        let mut r = Rng(seed.wrapping_add(m));
        let d = random(&mut r);
        let mut s = session(&d);
        for _ in 0..8 {
            let q = first_rows(&mut r);
            let answers = all_answers(&mut s, &q);
            let Some(((_, want), others)) = answers.split_first() else {
                continue;
            };
            for (way, got) in others {
                // (an error in a group past the first rows is met only when it is made)
                if !agree(want, got, false, size(&d)) && (want.is_ok() || got.is_err()) {
                    failures.push(format!(
                        "seed {seed}+{m}, {way}: {q}\n want {want:?}\n got {got:?}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    let after = counts();
    assert!(after.0 > before.0, "no grouping read the first values alone");
    assert!(after.1 > before.1, "no grouping was read level by level");
    assert!(after.2 > before.2, "no grouping of other values was made in part");
}

fn first_rows(r: &mut Rng) -> String {
    let columns = [
        "Prod[Name]",
        "Prod[Id]",
        "Cal[Date]",
        "Cal[Month]",
        "Sales[Tag]",
        "Sales[Qty]",
        "Cat[Name]",
        "Sales[Prod]",
    ];
    let from = r.below(columns.len() as u64) as usize;
    let groups: Vec<&str> = (0..1 + r.below(3) as usize)
        .filter_map(|i| columns.get((from + i * 3) % columns.len()).copied())
        .collect();
    let values = [
        "SUM(Sales[Qty])",
        "[Amt]",
        "COUNTROWS(Sales)",
        "AVERAGE(Sales[Qty])",
    ];
    // values of several aggregations, over the cell's rows or others, blank in some cells that have rows
    let others = [
        "DIVIDE([Amt], [Units])",
        "[Net]",
        "IF([Units] > 3, [Amt])",
        "CALCULATE([Units], KEEPFILTERS(Sales[Qty] > 2))",
        "DIVIDE([Units], CALCULATE([Units], ALL(Prod)))",
        "[Units] + CALCULATE([Amt], ALLSELECTED(Cal[Date]))",
    ];
    let of = |r: &mut Rng| match r.chance(35) {
        true => r.pick::<&str>(&others).to_string(),
        false => r.pick::<&str>(&values).to_string(),
    };
    let items: Vec<String> = (0..1 + r.below(2))
        .map(|i| format!("\"v{i}\", {}", of(r)))
        .collect();
    let mut keys: Vec<String> = groups.iter().map(ToString::to_string).collect();
    let rolled = r.chance(40).then(|| r.below(groups.len() as u64) as usize);
    let by = match rolled {
        None => groups.join(", "),
        Some(plain) => {
            let (own, levels) = groups.split_at(plain);
            let levels: Vec<String> = levels
                .iter()
                .enumerate()
                .map(|(i, g)| format!("{g}, \"T{i}\""))
                .collect();
            for i in 0..levels.len() {
                let at = (plain + 2 * i).min(keys.len());
                keys.insert(at, format!("[T{i}]"));
            }
            let own = own.iter().map(ToString::to_string);
            let all: Vec<String> = own
                .chain([format!("ROLLUPADDISSUBTOTAL({})", levels.join(", "))])
                .collect();
            all.join(", ")
        }
    };
    if r.chance(25) {
        keys.insert(r.below(keys.len() as u64 + 1) as usize, "[v0]".into());
    }
    if r.chance(20) {
        keys.pop();
    }
    let filter = match r.below(4) {
        0 => ", TREATAS({1, 2, 3, 5}, Sales[Qty])",
        1 => ", FILTER(ALL(Prod[Id]), Prod[Id] > 2)",
        _ => "",
    };
    let keys: Vec<String> = keys
        .iter()
        .map(|k| format!("{k}, {}", if r.chance(50) { "ASC" } else { "DESC" }))
        .collect();
    format!(
        "EVALUATE TOPN({}, SUMMARIZECOLUMNS({by}{filter}, {}), {})",
        1 + r.below(6),
        items.join(", "),
        keys.join(", "),
    )
}

/// Rows ordered by whole numbers come in the order of a stable sort that compares their keys: blanks, texts
/// that differ by case alone, zeros of either sign, one to three keys either way.
#[test]
fn rows_ordered_by_numbers_are_those_ordered_by_comparisons() {
    let lang = TextOrder::for_culture(Some("fr-FR"));
    let texts = [
        "", "a", "A", "b", "B", "e", "é", "E", "É", "ab", "aB", "a b", "a-b", "z", "Z", "10", "9", "œ", "oe",
        "ß", "ss", "c", "C", "ç",
    ];
    let mut r = Rng(0x0DE5);
    let mut by_numbers = 0;
    for _ in 0..3_000 {
        let n = 1 + r.below(60) as usize;
        let keys: Vec<(bool, bool)> = (0..1 + r.below(3))
            .map(|_| (r.chance(50), r.chance(30)))
            .collect();
        let columns: Vec<Vec<V>> = keys
            .iter()
            .map(|_| {
                let (kind, few) = (r.below(5), 1 + r.below(texts.len() as u64));
                let value = |r: &mut Rng| match (r.below(few), kind) {
                    (0, _) if r.chance(50) => V::Blank,
                    (x, 0 | 1) => V::Text(texts[x as usize].into()),
                    (0, 2) => V::Num(if r.chance(50) { -0.0 } else { 0.0 }),
                    (x, 2) => V::Num(x as f64 - 7.5),
                    (x, 3) => V::Date(x as f64),
                    (x, _) => V::Bool(x % 2 == 0),
                };
                (0..n).map(|_| value(&mut r)).collect()
            })
            .collect();
        let at = |i: usize, k: usize| &columns[k][i];
        let compared = |a: usize, b: usize| {
            keys.iter()
                .enumerate()
                .map(|(k, (desc, stored))| {
                    let o = match (at(a, k), at(b, k)) {
                        (V::Text(x), V::Text(y)) if *stored => lang.compare(x, y),
                        (x, y) => sort_cmp(lang, x, y),
                    };
                    if *desc { o.reverse() } else { o }
                })
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        let mut want: Vec<u32> = (0..n as u32).collect();
        want.sort_by(|a, b| compared(*a as usize, *b as usize));
        if let Some(got) = ordered(lang, n, &keys, &at) {
            by_numbers += 1;
            assert_eq!(got, want, "{keys:?} {columns:?}");
        }
    }
    assert!(
        by_numbers > 2_000,
        "{by_numbers} of 3,000 orders were made by numbers"
    );
}
