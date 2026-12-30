//! The first rows of a grouping with subtotals (`preview_eval_subtotals.rs`) are those the general
//! evaluator chooses among all of them: random models, columns, levels, filters, values and orders.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::subtotals::LEVEL_TOPS;
use super::*;

/// `TOPN` over a matrix; the same through a variable of the query now and then.
fn matrix(r: &mut Draw) -> Part {
    let many = [
        "Cal[Date]",
        "Sales[Ship]",
        "Prod[Id]",
        "Prod[Price]",
        "Sales[Prod]",
    ];
    let mut groups: Vec<&str> = Vec::new();
    for _ in 0..2 + r.below(3) {
        let g = r.group();
        if !groups.contains(&g) && !many.contains(&g) {
            groups.push(g);
        }
    }
    if groups.len() < 2 {
        groups = vec!["Cat[Name]", "Sales[Tag]"];
    }
    let (g, h) = (groups[0], groups[1]);
    let (levels, flags): (String, &[&str]) = match (r.below(6), groups.get(2)) {
        (0, _) => (format!("ROLLUPADDISSUBTOTAL({g}, \"t0\"), {h}"), &["t0"]),
        (1, _) => (
            format!("ROLLUPADDISSUBTOTAL(ROLLUPGROUP({g}, {h}), \"t0\")"),
            &["t0"],
        ),
        (2, _) => (
            format!("ROLLUPADDISSUBTOTAL({g}, \"t0\"), ROLLUPADDISSUBTOTAL({h}, \"t1\")"),
            &["t0", "t1"],
        ),
        (3 | 4, Some(k)) => (
            format!("ROLLUPADDISSUBTOTAL({g}, \"t0\", ROLLUPGROUP({h}, {k}), \"t1\")"),
            &["t0", "t1"],
        ),
        _ => (
            format!("ROLLUPADDISSUBTOTAL({g}, \"t0\", {h}, \"t1\")"),
            &["t0", "t1"],
        ),
    };
    let named: Vec<&str> = groups.iter().copied().filter(|g| levels.contains(g)).collect();
    // as a matrix orders its rows, or any keys
    let mut keys: Vec<String> = Vec::new();
    if r.chance(60) {
        for (i, g) in named.iter().enumerate() {
            keys.extend(flags.get(i).map(|f| format!("[{f}], DESC")));
            keys.push(format!("{g}, {}", r.pick(&["ASC", "ASC", "DESC"])));
        }
    } else {
        for _ in 0..1 + r.below(4) {
            let k = match r.below(4) {
                0 => format!("[{}]", r.pick(flags)),
                1 => "[v0]".to_string(),
                _ => (*r.pick(&named)).to_string(),
            };
            if !keys.iter().any(|x| x.starts_with(&k)) {
                keys.push(format!("{k}, {}", r.pick(&["ASC", "DESC"])));
            }
        }
    }
    let most = if r.chance(50) { 6 } else { 60 };
    let n = 1 + r.below(most);
    let mut inside = Vec::new();
    if r.chance(35) {
        let c = *r.pick(&["Prod[Name]", "Cat[Name]", "Sales[Tag]"]);
        let of = format!("TREATAS({{{}, {}}}, {c})", text_literal(r), text_literal(r));
        inside.push(Part::leaf(Kind::Fixed, of));
    }
    let filters = Part::new(
        Kind::Fixed,
        if inside.is_empty() { "$" } else { "$, " },
        vec![Part::list(usize::from(!inside.is_empty()), inside)],
    );
    let plain = r.chance(60);
    let values = (0..1 + r.below(3) as usize).map(|i| {
        let of = match plain {
            true => Part::leaf(
                Kind::Number,
                *r.pick(&[
                    "SUM(Sales[Amount])",
                    "SUM(Sales[Qty])",
                    "SUM(Sales[Weight])",
                    "COUNTROWS(Sales)",
                    "MAX(Sales[Qty])",
                    "AVERAGE(Sales[Amount])",
                    "DISTINCTCOUNT(Sales[Prod])",
                ]),
            ),
            false => number(r, 1),
        };
        item(i, of)
    });
    let values = Part::list(1, values.collect());
    let keys = keys.join(", ");
    let order: Vec<String> = flags.iter().map(|f| format!("[{f}]")).collect();
    let order = format!("ORDER BY {}, {}", order.join(", "), named.join(", "));
    let pattern = match r.chance(30) {
        true => format!(
            "DEFINE VAR core = SUMMARIZECOLUMNS({levels}, $$) EVALUATE TOPN({n}, core, {keys}) {order}"
        ),
        false => format!("EVALUATE TOPN({n}, SUMMARIZECOLUMNS({levels}, $$), {keys}) {order}"),
    };
    Part::new(Kind::Query, &pattern, vec![filters, values])
}

/// Whether the answers `differs` tells apart are one error: a variable read on first use says it
/// without its name.
pub(super) fn same_refusal(why: &str, variable: &str) -> bool {
    let errors: Vec<&str> = why
        .split("error: ")
        .skip(1)
        .map(|e| e.lines().next().unwrap_or(e))
        .collect();
    matches!(errors.as_slice(), [want, got] if want.strip_prefix(&format!("VAR {variable}: ")) == Some(got))
}

#[test]
fn the_first_rows_of_a_matrix_are_the_general_evaluators() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0762_0001);
    let read = LEVEL_TOPS.with(std::cell::Cell::get);
    let mut tally = Tally::default();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let q = matrix(&mut r);
            let secured = !d.roles.is_empty() && k % 3 != 0;
            view(&mut s, &d, secured);
            if differs(&mut s, &q.text(), size, &mut tally).is_some_and(|w| !same_refusal(&w, "core")) {
                panic!("seed {seed} query {k}: {}", shrink(&d, q, secured));
            }
        }
    }
    println!(
        "{} answered, {} refused: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    assert!(tally.answered > tally.refused * 2, "{tally:?}");
    let read = LEVEL_TOPS.with(std::cell::Cell::get) - read;
    assert!(
        read as u64 > cases,
        "{read} of {cases} queries read level by level"
    );
}
