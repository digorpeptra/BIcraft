//! The plan by blocks against the general evaluator over the questions the other comparisons draw
//! (`preview_eval_same_tests.rs`): subtotals, calculation groups, functions of dates, filters that depend on the
//! cell, over models that have calculation groups or not. What the plan leaves is counted by cause: the count goes down.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others; `BICRAFT_FUZZ_FAILURES` stops later;
//! `BICRAFT_FUZZ_COUNT=1` counts alone, without the reference; `BICRAFT_FUZZ_SHOWN` writes the queries left for a cause that
//! holds its text; `BICRAFT_FUZZ_WAITING=1` asks each of a model just imported.

use std::collections::BTreeMap;

use super::super::same_tests::{
    Data, Draw, EXACT, apart, gave_up, inject_waiting, plain, query, random, reference, session, several,
    var, view_as_reader, wider,
};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::run::single_hits;
use super::tests::{as_the_reference, by_blocks, only_by_type};

/// Queries of a model.
const PER_MODEL: u64 = 24;

/// The model of a seed: one reader.
pub(super) fn model(r: &mut Rng) -> Data {
    let mut d = random(r);
    d.roles.clear();
    d
}

#[test]
fn any_question_the_plan_takes_is_answered_as_the_general_evaluator_does() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0894_0001);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let shown = std::env::var("BICRAFT_FUZZ_SHOWN").ok();
    let count = var("BICRAFT_FUZZ_COUNT", 0) == 1;
    let waiting = var("BICRAFT_FUZZ_WAITING", 0) == 1;
    let mut wrong: Vec<String> = Vec::new();
    let (mut drawn, mut taken, mut unsure) = (0usize, 0usize, 0usize);
    let mut left: BTreeMap<String, usize> = BTreeMap::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = model(&mut r);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = query(&mut r).text();
            if waiting {
                inject_waiting(&s, &d, &mut Rng(seed ^ i), 1);
            }
            let (got, why) = by_blocks(&mut s, &q);
            drawn += 1;
            if let Some(why) = why {
                if shown.as_ref().is_some_and(|t| why.contains(t.as_str())) {
                    println!("left: seed {seed}: {why}\n  {q}");
                }
                *left.entry(why.chars().take(90).collect()).or_default() += 1;
                continue;
            }
            taken += 1;
            if count {
                continue;
            }
            let reference = reference(&mut s, &q);
            if gave_up(&reference) {
                unsure += 1;
                continue;
            }
            let ordered = q.contains("ORDER BY");
            if !as_the_reference(&reference, &got, ordered) && !only_by_type(&mut s, &q, &reference, ordered)
            {
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} query {i}\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
        if wrong.len() >= most {
            break;
        }
    }
    let mut left: Vec<(String, usize)> = left.into_iter().collect();
    left.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let alone = single_hits();
    println!(
        "drawn {drawn}, taken {taken}, without a reference {unsure}\nleft: {left:#?}\nasked row by row: {alone:#?}"
    );
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert_eq!(taken, drawn, "{left:#?}");
}

/// A question asked of the model of one seed, each way, for whoever looks for a fault: `BICRAFT_MICRO_QUERY` holds the
/// questions, one a line, `BICRAFT_FUZZ_SEED` the number a failure writes, and `BICRAFT_MICRO_MODEL` whose it is (`plain`, `wider`,
/// `several` where rows lead to several members, `held` with a reader held to roles too; this module's when unset).
/// `BICRAFT_MICRO_ALONE`: not of the general evaluator without the storage engine.
#[test]
#[ignore = "a tool: asks what its variables say"]
fn asked_each_way() {
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0));
    let d = match std::env::var("BICRAFT_MICRO_MODEL").as_deref() {
        Ok("plain") => plain(&mut r),
        Ok("wider") => wider(&mut r),
        Ok("several") => several(&mut r, false),
        Ok("held") => several(&mut r, true),
        Ok("whole") => super::super::same_tests::whole_of_them(&mut r),
        _ => model(&mut r),
    };
    let mut s = session(&d);
    view_as_reader(&mut s, &d);
    if std::env::var("BICRAFT_MICRO_MODEL").as_deref() == Ok("edges") {
        s = super::super::errors_tests::seeded(var("BICRAFT_FUZZ_SEED", 0));
    }
    if std::env::var("BICRAFT_MICRO_MODEL").as_deref() == Ok("rowkeys") {
        s = super::super::rowkeys_tests::seeded(var("BICRAFT_FUZZ_SEED", 0));
    }
    for q in std::env::var("BICRAFT_MICRO_QUERY").unwrap_or_default().lines() {
        let mut timed = |what: &str, ask: &dyn Fn(&mut crate::Session) -> String| {
            let from = std::time::Instant::now();
            let made = ask(&mut s);
            println!(
                "  {what:<9} {made} in {:.1} ms",
                from.elapsed().as_secs_f64() * 1e3
            );
        };
        println!("{q}");
        // (measures that read others twice have no end without what is kept of them)
        if std::env::var_os("BICRAFT_MICRO_ALONE").is_none() {
            timed("reference", &|s| format!("{:?}", reference(s, q)));
        }
        timed("present", &|s| format!("{:?}", evaluate(s, q, true)));
        timed("plan", &|s| {
            let (made, why) = by_blocks(s, q);
            format!("{made:?} {why:?}")
        });
    }
}
