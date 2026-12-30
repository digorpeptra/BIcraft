//! A fold over the values of a column whose rows a role hides counts no member that the column does not list (G901): each
//! question is answered by the general evaluator, by the engine as it is and by the plan by blocks.

use super::super::same_tests::{reference, session, several, unanswered, var, view_as_reader};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::by_plan;
use super::tests::as_the_reference;

/// The columns whose values are folded.
const MEMBERS: &[&str] = &[
    "Prod[Id]",
    "Prod[Cat]",
    "Prod[Name]",
    "Cat[Key]",
    "Cat[Name]",
    "Team[Size]",
    "Cal[Date]",
];

fn questions() -> Vec<String> {
    let mut out = vec![
        "EVALUATE ADDCOLUMNS(VALUES(Cat[Name]), \"a\", CALCULATE(SUMX(VALUES(Prod[Cat]), CALCULATE([Units]))), \
         \"p\", CALCULATE(COUNTROWS(VALUES(Prod[Cat]))))"
            .to_string(),
    ];
    for m in MEMBERS {
        for fold in ["SUMX", "AVERAGEX", "MAXX", "COUNTX"] {
            out.push(format!(
                "EVALUATE ROW(\"v\", {fold}(VALUES({m}), CALCULATE(SUM(Sales[Qty]))), \"n\", COUNTROWS(VALUES({m})))"
            ));
        }
        out.push(format!(
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Name]), \"a\", CALCULATE(SUMX(VALUES({m}), CALCULATE([Units]))), \
             \"b\", CALCULATE(AVERAGEX(DISTINCT({m}), CALCULATE([Amt]))))"
        ));
        out.push(format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", SUMX(VALUES({m}), CALCULATE(COUNTROWS(Sales))))"
        ));
    }
    out
}

#[test]
fn a_fold_over_members_counts_none_that_a_role_hides() {
    let cases = var("BICRAFT_FUZZ_CASES", 40);
    let start = var("BICRAFT_FUZZ_SEED", 0x0901_0001);
    let (mut wrong, mut hidden) = (Vec::new(), 0);
    // (the model it was found on, then others)
    for seed in std::iter::once(7_597_894_098).chain((0..cases).map(|k| start.wrapping_add(k))) {
        let d = several(&mut Rng(seed), true);
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        for q in questions() {
            let want = reference(&mut s, &q);
            if unanswered(&want) {
                continue;
            }
            let now = evaluate(&mut s, &q, true);
            let (plan, _) = by_plan(|| evaluate(&mut s, &q, true));
            hidden += usize::from(want.is_ok());
            for (who, got) in [("the engine", now), ("the plan", plan)] {
                if !as_the_reference(&want, &got, false) {
                    let text = |a: &Result<serde_json::Value, String>| match a {
                        Ok(v) => v["results"][0]["rows"]
                            .to_string()
                            .chars()
                            .take(300)
                            .collect::<String>(),
                        Err(e) => e.clone(),
                    };
                    wrong.push(format!(
                        "{seed} {who}: {q}\n  want {}\n  got  {}",
                        text(&want),
                        text(&got)
                    ));
                }
            }
        }
    }
    assert!(hidden > 100, "{hidden}");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}
