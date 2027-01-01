//! Every DAX function at its edges (G584): blank, empty text, zero, negative, very large and very
//! small numbers, dates before 1900, texts that look like numbers, True, empty tables, one row, ties,
//! missing optional arguments, errors inside, totals.
//!
//! The expected values (`tests/dax_edges/cases.json`, made by `oracles/dax-edges`) come from a
//! program that follows the public reference and shares no code with BIcraft; what the reference does
//! not settle is in the file too, with the reason, and only has to be the same on every way of
//! answering. Each call is asked with its arguments written in it, without the storage engine and
//! with it, then with its arguments in the columns of a table, by the paths a report takes: row by
//! row, a measure by category, an iterator, a filter, and the total.
//!
//! `BICRAFT_EDGES=<function>` asks one function, `BICRAFT_EDGES=all` every one, and prints what is given
//! where the reference is silent.

use std::collections::BTreeMap;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::storage_tests::evaluate;
use crate::Session;

fn corpus() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dax_edges/cases.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// An argument as DAX writes it.
fn literal(v: &Value) -> String {
    match v {
        Value::Null => "BLANK()".into(),
        Value::Bool(b) => format!("{b}()").to_uppercase(),
        Value::Number(n) => n.to_string(),
        Value::String(t) => format!("\"{}\"", t.replace('"', "\"\"")),
        v if !v["n"].is_null() => format!("CONVERT({}, DOUBLE)", v["n"]),
        v if !v["d"].is_null() => format!("CONVERT({}, DATETIME)", v["d"]),
        v => match v["c"].as_i64() {
            Some(n) => format!("CONVERT({n} / 10000, CURRENCY)"),
            None => "ERROR(\"e\")".into(),
        },
    }
}

/// `call` with `args` in place of `{0}`, `{1}`…
fn filled(call: &str, args: impl Iterator<Item = String>) -> String {
    let mut out = call.to_string();
    for (i, a) in args.enumerate() {
        out = out.replace(&format!("{{{i}}}"), &a);
    }
    out
}

/// The type of the column that holds an argument; `None`: a blank, which any holds.
fn kind(v: &Value) -> Option<&'static str> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() => "int64",
        Value::String(_) => "string",
        v if !v["d"].is_null() => "dateTime",
        v if !v["c"].is_null() => "decimal",
        _ => "double",
    })
}

fn cell(v: &Value) -> CellValue {
    match (kind(v), v) {
        (None, _) => CellValue::Null,
        (Some("boolean"), v) => CellValue::Bool(*v == json!(true)),
        (Some("int64"), v) => CellValue::Int(v.as_i64().unwrap()),
        (Some("string"), v) => CellValue::Text(v.as_str().unwrap().into()),
        (Some("dateTime"), v) => CellValue::DateTime(v["d"].as_f64().unwrap()),
        (Some("decimal"), v) => CellValue::Decimal(v["c"].as_i64().unwrap()),
        (_, v) => CellValue::Real(v.as_f64().or(v["n"].as_f64()).unwrap()),
    }
}

/// Whether the reference leaves the value open.
fn open(want: &Value) -> bool {
    !want["?"].is_null()
}

fn is_error(want: &Value) -> bool {
    !want["e"].is_null()
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(t) if t == "Infinity" => Some(f64::INFINITY),
        Value::String(t) if t == "-Infinity" => Some(f64::NEG_INFINITY),
        v => match &v["n"] {
            Value::String(t) if t == "-inf" => Some(f64::NEG_INFINITY),
            Value::String(_) => Some(f64::INFINITY),
            n => n.as_f64(),
        },
    }
}

/// Whether `got` is the value the reference gives. `column`: the texts of a column that differ by case
/// only are one text there.
fn agrees(want: &Value, got: &Value, column: bool) -> bool {
    if open(want) {
        return true;
    }
    if let (Some(x), Some(y)) = (number(want), number(got)) {
        return x == y || (x - y).abs() <= 2e-13 * x.abs();
    }
    match (&want["d"], want, got) {
        (Value::String(x), _, Value::String(y)) => x == y,
        (_, Value::String(x), Value::String(y)) if column => x.to_lowercase() == y.to_lowercase(),
        (_, x, y) => x == y,
    }
}

/// The value of a scalar expression; `Err`: DAX's error, `Err` starting with `refused` when BIcraft
/// does not evaluate it.
fn scalar(s: &mut Session, dax: &str, storage: bool) -> Result<Value, String> {
    let r = evaluate(s, &format!("EVALUATE ROW(\"v\", {dax})"), storage).map_err(|e| {
        match e.contains("not supported by bicraft") {
            true => format!("refused: {e}"),
            false => e,
        }
    })?;
    Ok(r["results"][0]["rows"][0]["[v]"].clone())
}

/// What is wrong with an answer.
fn wrong(want: &Value, got: &Result<Value, String>) -> Option<String> {
    let right = match got {
        _ if open(want) => true,
        Ok(v) => !is_error(want) && agrees(want, v, false),
        Err(e) => is_error(want) && !e.starts_with("refused"),
    };
    (!right).then(|| match got {
        Ok(v) => format!("gives {v}, not {want}"),
        Err(e) => format!("fails, not {want}: {e}"),
    })
}

/// The calls of one shape whose arguments are of one type each.
struct Group<'c> {
    f: &'c str,
    call: &'c str,
    kinds: Vec<&'static str>,
    /// Arguments and expected value.
    rows: Vec<(&'c [Value], &'c Value)>,
}

/// The calls that have a value, by the types of their arguments.
fn groups(corpus: &Value) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    for g in corpus["groups"].as_array().unwrap() {
        let from = out.len();
        let rows = g["rows"].as_array().unwrap().iter().filter_map(|r| {
            let (want, args) = r.as_array().unwrap().split_last().unwrap();
            let kept = !open(want) && !is_error(want) && !args.iter().any(is_error);
            kept.then_some((args, want))
        });
        // (blanks last: they join the types met)
        let (typed, blank): (Vec<_>, Vec<_>) = rows.partition(|(args, _)| args.iter().all(|a| !a.is_null()));
        for (args, want) in typed.into_iter().chain(blank) {
            let fits = |k: &[&str]| args.iter().zip(k).all(|(a, k)| kind(a).is_none_or(|x| x == *k));
            let mut met = false;
            for g in out[from..].iter_mut().filter(|g| fits(&g.kinds)) {
                g.rows.push((args, want));
                met = true;
            }
            if !met {
                out.push(Group {
                    f: g["f"].as_str().unwrap(),
                    call: g["dax"].as_str().unwrap(),
                    kinds: args.iter().map(|a| kind(a).unwrap_or("int64")).collect(),
                    rows: vec![(args, want)],
                });
            }
        }
    }
    out
}

/// A column's name, type and values.
type Column = (String, String, Vec<CellValue>);

/// A session over the tables given with their columns (name, type, values); the text column `G` of `E`
/// is related to that of `D`.
fn with_tables(given: Vec<(String, Vec<Column>)>) -> Session {
    let tables: Vec<Value> = given
        .iter()
        .map(|(t, columns)| {
            let columns: Vec<Value> = columns
                .iter()
                .map(|(c, k, _)| json!({"name": c, "dataType": k, "sourceColumn": c}))
                .collect();
            json!({"name": t, "columns": columns,
                   "partitions": [{"name": "p", "source": {"type": "m", "expression": "#table({}, {})"}}]})
        })
        .collect();
    let related = match given.iter().any(|(t, _)| t == "D") {
        true => json!([{"name": "r", "fromTable": "E", "fromColumn": "G", "toTable": "D", "toColumn": "G"}]),
        false => json!([]),
    };
    let model = json!({"name": "edges", "compatibilityLevel": 1600,
                       "model": {"culture": "en-US", "tables": tables, "relationships": related}});
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(&model.to_string()).unwrap());
    for (t, columns) in given {
        let rows = columns[0].2.len();
        let columns = columns
            .into_iter()
            .map(|(name, _, v)| {
                let mut c = ColData::from_stored(v).unwrap();
                c.codes = Codes::pack(&c, 256);
                (name, c)
            })
            .collect();
        super::super::inject_table(&s, &t, rows, columns);
    }
    s
}

/// A model with one table per group: `Case`, then a column per argument.
fn tables(groups: &[Group]) -> Session {
    let table = |(i, g): (usize, &Group)| {
        let cases = (0..g.rows.len()).map(|n| CellValue::Int(n as i64)).collect();
        let mut columns = vec![("Case".to_string(), "int64".to_string(), cases)];
        for (j, k) in g.kinds.iter().enumerate() {
            let values = g.rows.iter().map(|(a, _)| cell(&a[j])).collect();
            columns.push((format!("A{j}"), (*k).to_string(), values));
        }
        (format!("T{i}"), columns)
    };
    with_tables(groups.iter().enumerate().map(table).collect())
}

/// The value of each case of an answer whose rows have `[Case]` and `[v]`; a case it leaves out is blank.
fn by_case(r: &Value) -> BTreeMap<u64, Value> {
    let result = &r["results"][0];
    let case = result["columns"][0]["name"].as_str().unwrap();
    let rows = result["rows"].as_array().unwrap().iter();
    rows.map(|r| (r[case].as_u64().unwrap(), r["[v]"].clone()))
        .collect()
}

/// A group's calls over the columns of its table, by each path; what is wrong.
fn over_columns(s: &mut Session, i: usize, g: &Group) -> Vec<String> {
    let t = format!("T{i}");
    let row = filled(g.call, (0..g.kinds.len()).map(|j| format!("{t}[A{j}]")));
    let measure = filled(
        g.call,
        (0..g.kinds.len()).map(|j| format!("SELECTEDVALUE({t}[A{j}])")),
    );
    let mut out = Vec::new();
    let mut told = |path: &str, what: String| out.push(format!("{row} {path}: {what}"));
    let first = g.rows.iter().map(|(_, w)| *w).find(|w| !w.is_null());
    let mut listed = vec![
        (
            "row by row",
            format!("EVALUATE ADDCOLUMNS(VALUES({t}[Case]), \"v\", CALCULATE({measure}))"),
        ),
        (
            "by category",
            format!("EVALUATE SUMMARIZECOLUMNS({t}[Case], \"v\", {measure})"),
        ),
        (
            "in a table's rows",
            format!("EVALUATE SELECTCOLUMNS({t}, \"Case\", {t}[Case], \"v\", {row})"),
        ),
    ];
    // (MAXX takes no logical value)
    if first.is_some_and(|w| !w.is_boolean()) {
        listed.push((
            "in an iterator",
            format!("EVALUATE SUMMARIZECOLUMNS({t}[Case], \"v\", MAXX({t}, {row}))"),
        ));
    }
    for (path, q) in listed {
        match evaluate(s, &q, true) {
            Err(e) => told(path, format!("fails: {e}")),
            Ok(r) => {
                let got = by_case(&r);
                for (n, (args, want)) in g.rows.iter().enumerate() {
                    let v = got.get(&(n as u64)).unwrap_or(&Value::Null);
                    if !agrees(want, v, true) {
                        told(path, format!("{args:?} gives {v}, not {want}"));
                    }
                }
            }
        }
    }
    let blanks = g.rows.iter().filter(|(_, w)| w.is_null()).count();
    let asked = format!("COUNTROWS(FILTER({t}, ISBLANK({row}))) + 0");
    match scalar(s, &asked, true) {
        Ok(v) if v == blanks => {}
        r => told("in a filter", format!("{r:?} blanks, not {blanks}")),
    }
    // the total of the numbers, where their size lets a sum be compared
    let numbers: Vec<f64> = g.rows.iter().filter_map(|(_, w)| number(w)).collect();
    let texts = g.rows.iter().any(|(_, w)| !w.is_null() && number(w).is_none());
    if !texts && !numbers.is_empty() && numbers.iter().all(|x| x.abs() < 1e12) {
        let (sum, size) = numbers.iter().fold((0.0, 0.0), |(s, z), x| (s + x, z + x.abs()));
        let total = format!("CALCULATE(SUMX({t}, {row}))");
        match scalar(s, &total, true) {
            Ok(v) if number(&v).is_some_and(|x| (x - sum).abs() <= 1e-12 * size) => {}
            r => told("in a total", format!("{r:?}, not {sum}")),
        }
    }
    out
}

fn report(what: &str, wrong: &[String], asked: usize) {
    assert!(
        wrong.is_empty(),
        "{} of {asked} {what} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The function `BICRAFT_EDGES` names, to look at one.
fn only() -> Option<String> {
    std::env::var("BICRAFT_EDGES").ok().filter(|f| f != "all")
}

/// Prints what is given where the reference is silent, when `BICRAFT_EDGES` asks for it.
fn show(call: &str, want: &Value, got: &Result<Value, String>) {
    if open(want) && std::env::var_os("BICRAFT_EDGES").is_some() {
        println!("{call} gives {got:?}; open: {}", want["?"]);
    }
}

#[test]
fn every_call_gives_what_the_reference_says() {
    let corpus = corpus();
    let only = only();
    let mut s = Session::new();
    s.model = Some(
        bicraft_tmsl::read(
            r#"{"name": "edges", "compatibilityLevel": 1600, "model": {"culture": "en-US", "tables": []}}"#,
        )
        .unwrap(),
    );
    let (mut asked, mut bad) = (0, Vec::new());
    for g in corpus["groups"].as_array().unwrap() {
        let f = g["f"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| o != f) {
            continue;
        }
        for r in g["rows"].as_array().unwrap() {
            let (want, args) = r.as_array().unwrap().split_last().unwrap();
            let call = filled(g["dax"].as_str().unwrap(), args.iter().map(literal));
            let got = scalar(&mut s, &call, false);
            asked += 1;
            show(&call, want, &got);
            if let Some(w) = wrong(want, &got) {
                bad.push(format!("{call} {w}"));
            }
            let fast = scalar(&mut s, &call, true);
            let same = match (&got, &fast) {
                (Ok(x), Ok(y)) => super::storage_tests::same(x, y),
                (x, y) => x.is_ok() == y.is_ok(),
            };
            if !same {
                bad.push(format!(
                    "{call} gives {got:?}, and {fast:?} with the storage engine"
                ));
            }
        }
    }
    println!("{asked} calls");
    report("calls", &bad, asked);
}

#[test]
fn every_call_over_columns_gives_what_the_reference_says() {
    let corpus = corpus();
    let only = only();
    let mut groups = groups(&corpus);
    groups.retain(|g| only.as_deref().is_none_or(|o| o == g.f));
    println!("{} tables", groups.len());
    let mut bad = Vec::new();
    // (a few tables at a time: each query looks through its model's)
    for some in groups.chunks(25) {
        let mut s = tables(some);
        for (i, g) in some.iter().enumerate() {
            bad.extend(over_columns(&mut s, i, g));
        }
    }
    report("groups", &bad, groups.len());
}

/// The model of the questions that read tables.
fn session(corpus: &Value) -> Session {
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let column = |c: &Value| {
        (
            text(&c[0]),
            text(&c[1]),
            c[2].as_array().unwrap().iter().map(cell).collect(),
        )
    };
    let table = |t: &Value| {
        (
            text(&t["name"]),
            t["columns"].as_array().unwrap().iter().map(column).collect(),
        )
    };
    with_tables(corpus["tables"].as_array().unwrap().iter().map(table).collect())
}

/// Whether the rows of an answer are those expected, in any order.
fn same_rows(want: &[Value], r: &Value) -> Result<(), String> {
    let result = &r["results"][0];
    let names: Vec<&str> = result["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let mut got: Vec<Vec<&Value>> = result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| names.iter().map(|n| &r[*n]).collect())
        .collect();
    let all = format!("{got:?}");
    for w in want {
        let w = w.as_array().unwrap();
        let same = |g: &Vec<&Value>| g.len() == w.len() && g.iter().zip(w).all(|(g, w)| agrees(w, g, false));
        match got.iter().position(same) {
            Some(i) => drop(got.swap_remove(i)),
            None => return Err(format!("no row {w:?} in {all}")),
        }
    }
    got.is_empty()
        .then_some(())
        .ok_or_else(|| format!("{} rows too many in {all}", got.len()))
}

#[test]
fn every_question_over_tables_gives_what_the_reference_says() {
    let corpus = corpus();
    let only = only();
    let mut s = session(&corpus);
    let (mut asked, mut bad) = (0, Vec::new());
    let mine = |q: &&Value| only.as_deref().is_none_or(|o| q["f"] == o);
    for q in corpus["asks"].as_array().unwrap().iter().filter(mine) {
        let (dax, want) = (q["dax"].as_str().unwrap(), &q["want"]);
        for storage in [false, true] {
            asked += 1;
            let what = match want.as_array() {
                Some(rows) => match evaluate(&mut s, dax, storage) {
                    Ok(r) => same_rows(rows, &r).err(),
                    Err(e) => Some(format!("fails: {e}")),
                },
                None if dax.starts_with("EVALUATE") => match evaluate(&mut s, dax, storage) {
                    Ok(r) => Some(format!("gives {}, not an error", r["results"][0]["rows"])),
                    Err(e) => e.contains("not supported by bicraft").then_some(e),
                },
                None => {
                    let got = scalar(&mut s, dax, storage);
                    show(dax, want, &got);
                    wrong(want, &got)
                }
            };
            bad.extend(what.map(|w| format!("{dax} (storage engine {storage}) {w}")));
        }
    }
    report("questions", &bad, asked);
}

#[test]
fn every_measure_by_group_and_in_total_gives_what_the_reference_says() {
    let corpus = corpus();
    let only = only();
    let mut s = session(&corpus);
    let (mut asked, mut bad) = (0, Vec::new());
    for q in corpus["measures"].as_array().unwrap() {
        if only.as_deref().is_some_and(|o| q["f"] != o) {
            continue;
        }
        let dax = q["dax"].as_str().unwrap();
        let cells = q["cells"].as_object().unwrap();
        // each group alone, where an error stays its own
        for (g, want) in cells.iter().filter(|_| q["visual"] != true) {
            for storage in [false, true] {
                let one = match g.as_str() {
                    "*" => dax.to_string(),
                    g => format!("CALCULATE({dax}, D[G] = \"{g}\")"),
                };
                asked += 1;
                let got = scalar(&mut s, &one, storage);
                show(&one, want, &got);
                bad.extend(wrong(want, &got).map(|w| format!("{one} (storage engine {storage}) {w}")));
            }
        }
        // a visual: the groups that have a value, then the total when they all do
        let good: Vec<&String> = cells
            .iter()
            .filter(|(g, w)| *g != "*" && !open(w) && !is_error(w))
            .map(|(g, _)| g)
            .collect();
        let list = good
            .iter()
            .map(|g| format!("\"{g}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let total = good.len() + 1 == cells.len();
        // (what tells whether the group is filtered is asked without a filter of its own)
        let filter = match q["visual"] == true {
            true => String::new(),
            false => format!("TREATAS({{{list}}}, D[G]), "),
        };
        let visual =
            format!("EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(D[G], \"t\"), {filter}\"v\", {dax})");
        let rows =
            format!("EVALUATE ADDCOLUMNS(FILTER(VALUES(D[G]), D[G] IN {{{list}}}), \"v\", CALCULATE({dax}))");
        for (query, storage) in [(&visual, false), (&visual, true), (&rows, true)] {
            if good.is_empty() || query == &rows && q["visual"] == true {
                continue;
            }
            asked += 1;
            let r = match evaluate(&mut s, query, storage) {
                Ok(r) => r,
                Err(e) => {
                    bad.push(format!("{query} (storage engine {storage}) fails: {e}"));
                    continue;
                }
            };
            let rows = r["results"][0]["rows"].as_array().unwrap();
            let row = |g: Option<&str>| {
                rows.iter()
                    .find(|r| r["D[G]"].as_str() == g)
                    .map_or(&Value::Null, |r| &r["[v]"])
            };
            for g in &good {
                let (want, got) = (&cells[g.as_str()], row(Some(g)));
                if !agrees(want, got, true) {
                    bad.push(format!(
                        "{query} (storage engine {storage}) gives {got}, not {want}, for {g}"
                    ));
                }
            }
            let (want, got) = (&cells["*"], row(None));
            if total && query == &visual && !is_error(want) && !agrees(want, got, true) {
                bad.push(format!(
                    "{query} (storage engine {storage}) gives {got}, not {want}, in the total"
                ));
            }
        }
    }
    report("measures", &bad, asked);
}

/// Another evaluation may read a column's rows one by one, which unpacks it, while a sum reads it by its data ids.
#[test]
fn a_sum_is_right_when_its_column_is_unpacked_meanwhile() {
    let whole = |of: &dyn Fn(i64) -> i64| (0..600).map(|n| CellValue::Int(of(n))).collect();
    let questions = [
        "EVALUATE ROW(\"v\", SUM(T[V]))",
        "EVALUATE ROW(\"v\", AVERAGE(T[V]))",
        "EVALUATE SUMMARIZECOLUMNS(T[K], \"v\", SUM(T[V]))",
        "EVALUATE ADDCOLUMNS(VALUES(T[K]), \"v\", CALCULATE(SUM(T[V])))",
        "EVALUATE SUMMARIZECOLUMNS(T[K], \"v\", AVERAGEX(FILTER(T, T[V] > 1200), T[V]))",
    ];
    let mut met = 0;
    for q in questions {
        let make = || {
            with_tables(vec![(
                "T".to_string(),
                vec![
                    ("K".to_string(), "int64".to_string(), whole(&|n| n % 3)),
                    (
                        "V".to_string(),
                        "int64".to_string(),
                        whole(&|n| 1000 + 5 * (n % 97)),
                    ),
                ],
            )])
        };
        let want = evaluate(&mut make(), q, true).unwrap();
        super::storage::UNPACK.with(|u| u.set(true));
        let got = evaluate(&mut make(), q, true).unwrap();
        met += usize::from(!super::storage::UNPACK.with(std::cell::Cell::take));
        assert_eq!(got["results"], want["results"], "{q}");
    }
    assert!(met > 0, "no sum was read by data ids");
}

/// The least place an exclusive percentile may be asked at is the first value, though 1/49 * 49 is just under 1.
#[test]
fn the_first_exclusive_percentile_is_the_first_value() {
    for n in [48i64, 97, 102] {
        let v = (1..=n).map(CellValue::Int).collect();
        let column = ("V".to_string(), "int64".to_string(), v);
        let mut s = with_tables(vec![("T".to_string(), vec![column])]);
        for q in [
            format!("PERCENTILE.EXC(T[V], {})", 1.0 / (n + 1) as f64),
            format!("PERCENTILE.EXC(T[V], DIVIDE(1, {}))", n + 1),
            "PERCENTILEX.EXC(T, T[V], DIVIDE(1, COUNTROWS(T) + 1))".to_string(),
        ] {
            for storage in [false, true] {
                let got = evaluate(&mut s, &format!("EVALUATE ROW(\"v\", {q})"), storage).unwrap();
                let x = got["results"][0]["rows"][0]["[v]"].as_f64().unwrap();
                assert!(
                    (x - 1.0).abs() < 1e-9,
                    "{q} over {n} rows, storage {storage}: {x}"
                );
            }
        }
    }
}
