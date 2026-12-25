//! What a question does not pay twice while the model stays as it is: its text is read once, the open
//! file is looked at once, and rows already in order are not sorted again. And what changes that.

use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A saved file of a few sales and a measure, opened.
fn opened(dir: &TempDir) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Plans"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": "let Source = #table(type table [Color = text, Amount = Int64.Type], \
            {{\"red\", 1}, {\"blue\", 2}, {\"red\", 4}}) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    let path = dir.join("plans.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

const QUERY: &str = "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"t\", [Total]) ORDER BY Sales[Color]";

fn totals(s: &mut Session) -> Result<Vec<Value>, String> {
    let v = s.execute("dax.evaluate", &json!({"query": QUERY}))?;
    let rows = v["results"][0]["rows"].as_array().unwrap();
    Ok(rows.iter().map(|r| r["[t]"].clone()).collect())
}

fn found(s: &Session) -> u64 {
    s.preview.plans.found.load(Ordering::Relaxed)
}

#[test]
fn a_text_is_read_once_until_the_model_changes() {
    let dir = TempDir::new("engine-plans");
    let mut s = opened(&dir);
    assert_eq!(totals(&mut s), Ok(vec![json!(2), json!(5)]));
    assert_eq!(found(&s), 0);
    assert_eq!(totals(&mut s), Ok(vec![json!(2), json!(5)]));
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(totals(&mut s), Ok(vec![json!(2), json!(5)]));
    assert_eq!(found(&s), 2);

    // the same text over a model that says something else
    run(
        &mut s,
        "measure.set",
        json!({"name": "Total", "expression": "SUM(Sales[Amount]) * 10"}),
    );
    assert_eq!(totals(&mut s), Ok(vec![json!(20), json!(50)]));
    assert_eq!(found(&s), 2);
    run(&mut s, "measure.remove", json!({"name": "Total"}));
    let e = totals(&mut s).unwrap_err();
    assert!(e.contains("not valid") && e.contains("Total"), "{e}");
    // (an edit made right after the kept answers were forgotten counts as well)
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(totals(&mut s), Ok(vec![json!(20), json!(50)]));
    run(&mut s, "dax.clear_cache", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(totals(&mut s), Ok(vec![json!(2), json!(5)]));
}

#[test]
fn forgetting_the_kept_answers_does_not_read_the_open_file_again() {
    let dir = TempDir::new("engine-plans-file");
    let mut s = opened(&dir);
    totals(&mut s).unwrap();
    let (_, syncs, hashes) = super::work_counters(&s);
    for _ in 0..3 {
        run(&mut s, "dax.clear_cache", json!({}));
        totals(&mut s).unwrap();
    }
    let (_, again, hashed) = super::work_counters(&s);
    assert_eq!((again, hashed), (syncs, hashes));
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "1"}),
    );
    totals(&mut s).unwrap();
    assert!(super::work_counters(&s).1 > syncs);
}
