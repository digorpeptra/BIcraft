//! What is evaluated once and not once a cell or once a row (G643): iterators in the contexts that
//! differ by a few codes (`preview_eval_itershared.rs`), parts of a condition that read one column
//! (`preview_eval_blocks.rs`), lists written as comparisons (`preview_eval_inlist.rs`). Each answer is
//! the general evaluator's, and each path is seen to be taken.

use serde_json::{Value, json};

use super::storage_tests::{evaluate, same};
use crate::Session;
use crate::tempdir::TempDir;

/// 40 pupils, 5 subjects, `rows` marks: whole numbers and doubles, some blank.
fn school(rows: usize, dir: &TempDir) -> Session {
    school_in("en-US", rows, dir)
}

fn school_in(culture: &str, rows: usize, dir: &TempDir) -> Session {
    let column = |name: &str, ty: &str| {
        json!({"type": "calculatedTableColumn", "name": name, "dataType": ty,
               "isNameInferred": true, "isDataTypeInferred": true, "sourceColumn": format!("[{name}]")})
    };
    let table = |name: &str, columns: Vec<Value>, dax: &str| {
        json!({"name": name, "columns": columns,
               "partitions": [{"name": name, "source": {"type": "calculated", "expression": dax}}]})
    };
    let marks = format!(
        r#"SELECTCOLUMNS(GENERATESERIES(1, {rows}), "Pupil", MOD([Value] * 7, 40) + 1, "Subject", MOD(INT([Value] / 3), 5) + 1,
        "Term", MOD(INT([Value] / 11), 4) + 1, "Points", IF(MOD([Value], 13) > 0, MOD([Value] * 31, 41) / 2),
        "Weight", IF(MOD([Value], 3) = 0, 0.5, 1.5), "Paid", IF(MOD([Value], 17) > 0, ([Value] * 7919 + 13) / 8), "At", 45000 + [Value] * 0.37, "On", DATE(2020, 1, 1) + [Value])"#
    );
    let bim = json!({"name": "School", "compatibilityLevel": 1600, "model": {"culture": culture,
        "tables": [
            table("Pupil", vec![column("Pupil", "int64"), column("Class", "int64")],
                r#"SELECTCOLUMNS(GENERATESERIES(1, 40), "Pupil", [Value], "Class", MOD([Value], 4))"#),
            table("Subject", vec![column("Subject", "int64"), column("Coefficient", "int64")],
                r#"SELECTCOLUMNS(GENERATESERIES(1, 5), "Subject", [Value], "Coefficient", MOD([Value], 3) + 1)"#),
            table("Digit", vec![column("Digit", "int64")],
                r#"SELECTCOLUMNS(GENERATESERIES(1, 9), "Digit", [Value])"#),
            table("Mark", vec![column("Pupil", "int64"), column("Subject", "int64"), column("Term", "int64"),
                column("Points", "double"), column("Weight", "double"), column("Paid", "double"), column("At", "double"), column("On", "dateTime")], &marks)],
        "relationships": [
            {"name": "p", "fromTable": "Mark", "fromColumn": "Pupil", "toTable": "Pupil", "toColumn": "Pupil"},
            {"name": "s", "fromTable": "Mark", "fromColumn": "Subject", "toTable": "Subject", "toColumn": "Subject"}]}});
    let path = dir.path().join("school.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    s
}

fn as_the_general_evaluator(s: &mut Session, q: &str) {
    let want = evaluate(s, q, false).unwrap();
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = evaluate(s, q, true).unwrap();
    assert!(same(&want, &got), "{q}\n{want}\n{got}");
    assert!(want["results"][0]["row_count"].as_u64().unwrap() > 1, "{want}");
}

const AVERAGES: &str = "DEFINE MEASURE Mark[Average] = DIVIDE(SUMX(Mark, Mark[Points] * Mark[Weight]), \
    SUMX(FILTER(Mark, NOT ISBLANK(Mark[Points])), Mark[Weight])) \
    MEASURE Mark[General] = VAR S = FILTER(ADDCOLUMNS(VALUES(Subject[Subject]), \"@a\", [Average]), NOT ISBLANK([@a])) \
    RETURN AVERAGEX(S, [@a]) \
    MEASURE Mark[Passing] = COUNTROWS(FILTER(SUMMARIZE(Mark, Pupil[Pupil]), [General] >= 10)) ";

#[test]
fn an_average_of_averages_reads_the_facts_a_few_times() {
    let dir = TempDir::new("engine-itershared");
    let mut s = school(4_000, &dir);
    for by in ["Pupil[Class]", "Pupil[Class], Mark[Term]"] {
        for m in ["General", "Passing"] {
            let q = format!("{AVERAGES} EVALUATE SUMMARIZECOLUMNS({by}, \"v\", [{m}]) ORDER BY {by}");
            as_the_general_evaluator(&mut s, &q);
        }
    }
    // the facts are read as many times whatever the pupils
    for by in ["Pupil[Class]", "Pupil[Class], Mark[Term]"] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let q = format!("{AVERAGES} EVALUATE SUMMARIZECOLUMNS({by}, \"v\", [Passing])");
        let v = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        let scanned = v["detail"]["rows_scanned"].as_u64().unwrap();
        // (40 pupils, 5 subjects and 4 terms read one by one are 800 passes for each of the two iterators,
        // 200 without the terms)
        let most = if by.contains("Term") { 40 } else { 100 };
        assert!(scanned < most * 4_000, "{by}: {scanned} rows scanned");
    }
}

/// A context whose rows are none gives a blank, and one that differs by another filter is not mistaken for
/// it.
#[test]
fn a_shared_iterator_tells_its_contexts_apart() {
    let dir = TempDir::new("engine-itershared");
    let mut s = school(2_000, &dir);
    // few values and products that are not exact: the blocks and the exact sums leave them to this path
    let of = "SUMX(Mark, Mark[Points] * 1.1)";
    for q in [
        // (nine terms, four of which exist)
        format!(
            "EVALUATE ADDCOLUMNS(GENERATESERIES(1, 40), \"v\", SUMX(GENERATESERIES(1, 9), VAR t = [Value] RETURN CALCULATE({of}, Mark[Term] = t))) ORDER BY [Value]"
        ),
        format!(
            "DEFINE MEASURE Mark[Of] = {of} EVALUATE ADDCOLUMNS(GENERATESERIES(1, 40), \"v\", VAR p = [Value] RETURN CALCULATE([Of], Pupil[Pupil] = p, Mark[Term] > 2) - CALCULATE([Of], Pupil[Pupil] = p)) ORDER BY [Value]"
        ),
        // (a variable of the row in the body)
        "EVALUATE ADDCOLUMNS(GENERATESERIES(1, 40), \"v\", VAR p = [Value] RETURN CALCULATE(SUMX(Mark, Mark[Points] * MOD(p, 3)), Pupil[Pupil] = p)) ORDER BY [Value]".to_string(),
    ] {
        as_the_general_evaluator(&mut s, &q);
    }
}

/// `VALUE(LEFT(…))` and `LEN` of a column of as many values as rows, beside a value of the cell.
#[test]
fn a_function_of_one_column_is_evaluated_once_for_each_value() {
    let dir = TempDir::new("engine-itershared");
    let digits = "VAR D = VALUES(Digit[Digit]) RETURN COUNTROWS(FILTER(Mark, NOT ISBLANK(Mark[Paid]) && VALUE(LEFT(Mark[Paid] & \"\", 1)) IN D))";
    let lengths = "VAR h = MAX(Digit[Digit]) RETURN SUMX(FILTER(Mark, LEN(Mark[At] & \"\") < h + 4 && Mark[Points] > 3), Mark[Weight])";
    // (more values than `ColData::first_rows` tells the rows of; few)
    for (m, rows) in [(digits, 70_000), (lengths, 3_000)] {
        let mut s = school(rows, &dir);
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Digit[Digit], \"v\", {m}) ORDER BY Digit[Digit]");
        as_the_general_evaluator(&mut s, &q);
    }
}

/// The values of a part of many values come from the worker threads: as the evaluator's, errors, texts and
/// dates included.
#[test]
fn functions_of_texts_over_many_values_are_the_evaluators() {
    let dir = TempDir::new("engine-itershared");
    // (a language that writes the day first; more values than one thread takes)
    let mut s = school_in("fr-FR", 20_000, &dir);
    for test in [
        "VALUE(RIGHT(INT(Mark[Paid]) & \"\", 2)) > 40",
        "IFERROR(VALUE(MID(Mark[Paid] & \"\", 3, 2)), 7) < 9",
        "SEARCH(\"5\", Mark[Paid] & \"\", 1, 0) > 2",
        "LEN(UPPER(LEFT(\"a\" & Mark[Paid], 5))) = 5",
        "VALUE(LEFT(Mark[On], 2)) > 12",
        "LEFT(Mark[Paid] & \"\", 1) = \"1\"",
        "LEFT(\"€\" & Mark[Points], 2) & \"x\" = \"€1x\"",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Pupil[Class], \"n\", COUNTROWS(FILTER(Mark, Mark[Term] < 4 && NOT ISBLANK(Mark[Paid]) && {test})), \
             \"x\", VAR c = MAX(Pupil[Class]) RETURN SUMX(FILTER(Mark, NOT ISBLANK(Mark[Paid]) && {test} && Mark[Term] > c), Mark[Weight])) ORDER BY Pupil[Class]"
        );
        as_the_general_evaluator(&mut s, &q);
    }
    // (a text that is no number: the same error)
    let q = "EVALUATE SUMMARIZECOLUMNS(Pupil[Class], \"n\", COUNTROWS(FILTER(Mark, VALUE(LEFT(\"a\" & Mark[Paid], 2)) > 1)))";
    assert_eq!(evaluate(&mut s, q, false), evaluate(&mut s, q, true));
}

#[test]
fn a_list_in_a_condition_matches_as_in_does() {
    let dir = TempDir::new("engine-itershared");
    let mut s = school(1_500, &dir);
    for test in [
        "Mark[Term] IN {1, 3}",
        "NOT (Mark[Term] IN {1, 3})",
        "Mark[Points] IN {0, 2.5} || Mark[Term] IN {4}",
        "Mark[Points] IN {BLANK(), 2.5}",
        "Mark[Points] IN {0}",
        "(Mark[Term], Mark[Subject]) IN {(1, 2), (3, 4)}",
    ] {
        for of in ["Mark", "ALL(Mark)"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Pupil[Class], \"n\", COUNTROWS(FILTER({of}, {test})), \
                 \"x\", SUMX(FILTER({of}, {test}), Mark[Points] * Mark[Weight]), \
                 \"c\", CALCULATE(SUM(Mark[Weight]), FILTER({of}, {test}))) ORDER BY Pupil[Class]"
            );
            as_the_general_evaluator(&mut s, &q);
        }
    }
}
