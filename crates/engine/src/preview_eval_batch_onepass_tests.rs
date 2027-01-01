//! One pass over the rows of a table saved and opened again: its texts and numbers are read from their compressed
//! dictionaries, the texts as far as the expression needs.

use serde_json::json;

use super::super::super::super::same_tests::{EXACT, apart, reference, var};
use super::super::super::super::storage_fuzz::Rng;
use super::super::super::tests::{as_the_reference, by_blocks, only_by_type, ways_are_counted};
use super::{OF_BLANKS, PASSES};
use crate::Session;
use crate::tempdir::TempDir;

/// Texts whose first mark is near, far or not there, some that are not ASCII, blanks; moments; numbers of every kind.
fn stored(folder: &TempDir) -> Session {
    let rows: Vec<String> = (0..var("BICRAFT_FUZZ_ROWS", 700) as usize)
        .map(|i| {
            let code = match i % 11 {
                0 => "null".to_string(),
                1 => format!("\"Été_{i}x\""),
                2 => format!("\"no mark {}\"", i % 40),
                3 => format!("\"{}_L{}\"", "long".repeat(i % 7), i % 5),
                4 => "\"\"".to_string(),
                5 => format!("\"_{i}\""),
                _ => format!("\"LC{:02}_l{}TP_{i}\"", i % 9, i % 3),
            };
            let at = match i % 13 {
                0 => "null".to_string(),
                _ => format!(
                    "#datetime(2020, {}, {}, {}, {}, {})",
                    1 + i % 12,
                    1 + i % 28,
                    i * 7 % 24,
                    i % 60,
                    i * 11 % 60
                ),
            };
            format!(
                "{{{}, {code}, {at}, {}, {}.25, {}, {}}}",
                i % 6,
                i * 7919 % 100_000,
                i * 37 % 600,
                i as i64 * 1_000_000_007 - 90_000_000_000,
                if i % 7 == 0 {
                    "null".into()
                } else {
                    format!("{}.5", i * 13 % 90)
                },
            )
        })
        .collect();
    let m = format!(
        "#table(type table [A = Int64.Type, Code = text, At = datetime, Size = Int64.Type, X = number, Far = Int64.Type, \
         Price = Currency.Type], {{{}}})",
        rows.join(", ")
    );
    let path = folder.join("stored.pbix").display().to_string();
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": "en-US"})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
        ("file.open", json!({"path": path})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

fn text(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return "T[Code]".into();
    }
    let (d, k) = (depth - 1, r.below(5));
    let mark = *r.pick(&["_", "l", "L", "?", "_l", "é", "ma", "z"]);
    match r.below(9) {
        0 | 1 => format!("LEFT({}, {k})", text(r, d)),
        2 | 3 => format!(
            "MID({}, SEARCH(\"{mark}\", {}, 1, {}) + 1, {k})",
            text(r, d),
            text(r, d),
            r.below(3)
        ),
        4 => format!("MID({}, {}, {k})", text(r, d), 1 + r.below(6)),
        5 => format!("UPPER({})", text(r, d)),
        6 => format!("IF(LEN({}) > {k}, {}, \"-\")", text(r, d), text(r, d)),
        7 => format!("VAR t = {} RETURN RIGHT(t, 1) & LEFT(t, 1)", text(r, d)),
        _ => format!(
            "IFERROR(LEFT({}, FIND(\"{mark}\", {})), \"none\")",
            text(r, d),
            text(r, d)
        ),
    }
}

fn key(r: &mut Rng) -> String {
    match r.below(6) {
        0 => format!(
            "{}(T[At])",
            r.pick(&["HOUR", "MINUTE", "SECOND", "MONTH", "YEAR", "WEEKDAY"])
        ),
        1 => "SWITCH(TRUE(), HOUR(T[At]) < 6, \"night\", HOUR(T[At]) < 18, \"day\", \"evening\")".into(),
        2 => "IF(T[Size] < 50000, \"low\", FORMAT(INT(T[Size] / 10000), \"0\"))".into(),
        _ => {
            let depth = 1 + r.below(2) as u32;
            text(r, depth)
        }
    }
}

/// The rows of `T` that have a value, or none, in some of its columns: those a key is made of, and others.
fn filtered(r: &mut Rng) -> String {
    let mut test = || {
        let c = *r.pick::<&str>(&["At", "Code", "At", "Code", "X", "Price", "Far"]);
        match r.below(8) {
            0 => format!("ISBLANK(T[{c}])"),
            1 => format!("IF(ISBLANK(T[{c}]), T[A] > 2, T[A] < 5)"),
            2 => format!("ISBLANK(T[{c}]) || T[Size] < 60000"),
            _ => format!("NOT(ISBLANK(T[{c}]))"),
        }
    };
    let (a, b) = (test(), test());
    match r.below(3) {
        0 => format!("FILTER(FILTER(T, {a}), {b})"),
        1 => format!("FILTER(T, {a} && {b})"),
        _ => format!("FILTER(T, {a})"),
    }
}

#[test]
fn stored_columns_read_in_one_pass_answer_as_the_general_evaluator() {
    let folder = TempDir::new("one-pass");
    let mut s = stored(&folder);
    PASSES.with(|p| p.set(0));
    OF_BLANKS.with(|p| p.set(0));
    let (mut wrong, asked) = (Vec::new(), var("BICRAFT_FUZZ_CASES", 160) as usize);
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x0901_0001));
    for _ in 0..asked {
        let (g0, g1) = (
            key(&mut r),
            if r.chance(30) { key(&mut r) } else { "T[A]".into() },
        );
        let v = *r.pick(&[
            "T[Size]",
            "T[X]",
            "T[Far]",
            "T[Price]",
            "T[Size] * 2",
            "T[X] + T[A]",
        ]);
        let of = if r.chance(50) {
            filtered(&mut r)
        } else {
            (*r.pick(&[
                "T",
                "FILTER(T, T[X] < 300)",
                "FILTER(T, LEFT(T[Code], 2) = \"LC\")",
            ]))
            .into()
        };
        let rows = of.as_str();
        let fold = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
        let q = format!(
            "DEFINE VAR p = SELECTCOLUMNS({rows}, \"g0\", {g0}, \"g1\", {g1}, \"n\", 1, \"v\", {v}) EVALUATE \
             GROUPBY(p, {}, \"k\", SUMX(CURRENTGROUP(), [n]), \"a\", {fold}(CURRENTGROUP(), [v]))",
            r.pick(&["[g0]", "[g0]", "[g0], [g1]"])
        );
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let (got, why) = by_blocks(&mut s, &q);
        let want = reference(&mut s, &q);
        if why.is_some() || !as_the_reference(&want, &got, false) {
            wrong.push(format!("{q}\n  {why:?} {:?}", apart(&want, &got, EXACT)));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n\n")
    );
    let made = PASSES.with(std::cell::Cell::get);
    println!("made in one pass: {made} of {asked}");
    assert!(made * 2 > asked || !ways_are_counted(), "{made}");
    let of_blanks = OF_BLANKS.with(std::cell::Cell::get);
    assert!(of_blanks * 8 > asked || !ways_are_counted(), "{of_blanks}");
}

/// Deviations of columns and of expressions, amounts among them, by every way that makes them.
#[test]
fn deviations_are_those_of_the_general_evaluator() {
    let folder = TempDir::new("deviations");
    let mut s = stored(&folder);
    let mut wrong = Vec::new();
    for x in [
        "T[Price]",
        "T[X]",
        "T[Size]",
        "T[Far]",
        "T[Price] * T[X]",
        "T[Price] * T[Price]",
        "T[Price] * 500000000",
        "IF(T[A] > 2, T[Price] * 500000000, T[X])",
        "T[X] * 1.1",
        "IF(T[A] > 2, T[Price], T[X])",
        "IF(T[A] > 2, T[Price])",
        "T[X] / 3E30 + T[A]",
        "BLANK()",
        "7.5",
    ] {
        for f in ["STDEVX.P", "STDEVX.S", "VARX.P", "VARX.S"] {
            for q in [
                format!("EVALUATE ROW(\"v\", {f}(T, {x}))"),
                format!("EVALUATE SUMMARIZECOLUMNS(T[A], \"v\", {f}(T, {x})) ORDER BY T[A]"),
                format!(
                    "EVALUATE SUMMARIZECOLUMNS(T[Code], \"v\", {f}(FILTER(T, T[X] > 90), {x})) ORDER BY T[Code]"
                ),
            ] {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let (got, why) = by_blocks(&mut s, &q);
                let want = reference(&mut s, &q);
                // (an amount beside a decimal number is one, in the plan alone)
                let right = as_the_reference(&want, &got, false) || only_by_type(&mut s, &q, &want, false);
                if why.is_some() || !right {
                    wrong.push(format!("{q}\n  {why:?} {:?}", apart(&want, &got, EXACT)));
                }
            }
        }
    }
    let first = &wrong[..wrong.len().min(3)];
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), first.join("\n\n"));
}

/// Numbers whose mean no double holds: a hundred that follow one another have the variance 833.25.
#[test]
fn a_variance_has_no_error_beside_a_large_mean() {
    let mut s = Session::new();
    let m =
        "Table.FromColumns({List.Transform({1..100}, each 9000000000000000 + _)}, type table [N = number])";
    s.execute("model.new", &json!({"name": "M", "culture": "en-US"}))
        .unwrap();
    s.execute("table.import", &json!({"name": "T", "m": m})).unwrap();
    for x in ["VAR.P(T[N])", "VARX.P(T, T[N])", "VARX.P(T, T[N] + 0)"] {
        let q = format!("EVALUATE ROW(\"v\", {x} = 833.25)");
        for got in [by_blocks(&mut s, &q).0, reference(&mut s, &q)] {
            assert!(format!("{got:?}").contains("true"), "{x}: {got:?}");
        }
    }
}
