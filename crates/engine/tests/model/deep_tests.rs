//! Measures nested as deep as people and tools nest them (G541): straight, each reading two others,
//! through `CALCULATE`, variables, `IF`, iterators, calculation items and user-defined functions.
//! Their values are those of the same recurrences computed here, over the rows, without DAX. Every
//! evaluation runs on a thread with the stack of a Windows program's main thread.

use std::collections::HashMap;

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

/// The stack of the main thread of a Windows program.
const SMALL_STACK: usize = 1 << 20;

fn on_a_small_stack(f: impl FnOnce() + Send + 'static) {
    let t = std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(f)
        .unwrap();
    if let Err(e) = t.join() {
        std::panic::resume_unwind(e);
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p)
        .unwrap_or_else(|e| panic!("{id}: {}", e.chars().take(400).collect::<String>()))
}

/// Twelve rows: `k` from 1 to 12, `g` one of three.
const ROWS: u32 = 12;

fn session(measures: &[(String, String)], items: &[(&str, &str)]) -> Session {
    let column = |name: &str, ty: &str| json!({"name": name, "dataType": ty, "sourceColumn": name, "summarizeBy": "none"});
    let rows: Vec<String> = (1..=ROWS).map(|k| format!("{{{k}, \"g{}\"}}", k % 3)).collect();
    let measures: Vec<Value> = measures
        .iter()
        .map(|(n, e)| json!({"name": n, "expression": e}))
        .collect();
    let mut tables = vec![
        json!({"name": "T", "columns": [column("k", "int64"), column("g", "string")], "measures": measures,
        "partitions": [{"name": "T", "mode": "import", "source": {"type": "m",
            "expression": format!("#table({{\"k\", \"g\"}}, {{{}}})", rows.join(", "))}}]}),
    ];
    if !items.is_empty() {
        let items: Vec<Value> = items
            .iter()
            .map(|(n, e)| json!({"name": n, "expression": e}))
            .collect();
        tables.push(json!({"name": "Items", "columns": [column("Name", "string")],
            "calculationGroup": {"precedence": 1, "calculationItems": items},
            "partitions": [{"name": "Items", "mode": "import", "source": {"type": "calculationGroup"}}]}));
    }
    let bim = json!({"name": "Deep", "compatibilityLevel": 1702, "model": {"culture": "en-US",
        "discourageImplicitMeasures": true, "defaultPowerBIDataSourceVersion": "powerBI_V3", "tables": tables,
        "functions": [{"name": "Less", "expression": "(x, y) => x - y"}]}});
    let dir = TempDir::new("deep");
    let path = dir.path().join("model.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

const KINDS: [&str; 13] = [
    "name",
    "straight",
    "two",
    "vars",
    "if",
    "function",
    "calculate",
    "two filters",
    "removed and kept",
    "items",
    "each",
    "every",
    "count",
];

/// The expression of measure `i` of a kind, which reads the one or two before it.
fn level(kind: &str, i: usize) -> String {
    let (a, b, k) = (i - 1, i.saturating_sub(2), i % 3 + 1);
    match kind {
        "name" => format!("[M{a}]"),
        "straight" => format!("[M{a}] + {i}"),
        "two" => format!("[M{a}] - [M{b}] + {i}"),
        "vars" => format!("VAR a = [M{a}] VAR b = [M{b}] RETURN a - b + {i}"),
        "if" => format!("IF([M{a}] > {i}, [M{a}] - {i}, [M{b}] + {i})"),
        "function" => format!("Less([M{a}], [M{b}]) + {i}"),
        "calculate" => format!("CALCULATE([M{a}], T[k] = {k}) + {i}"),
        "two filters" => format!("CALCULATE([M{a}], T[k] = {k}) - CALCULATE([M{b}], T[k] <= {k}) + {i}"),
        "removed and kept" => {
            format!("CALCULATE([M{a}], ALL(T[g])) - CALCULATE([M{b}], KEEPFILTERS(T[k] > {k})) + {i}")
        }
        "items" => format!("CALCULATE([M{a}], Items[Name] = \"Next\") - [M{b}] + {i}"),
        "each" => format!("SUMX(VALUES(T[g]), [M{a}]) - [M{b}] + {i}"),
        "every" => format!("MAXX(ALL(T[g]), [M{a}]) - [M{b}] + {i}"),
        "count" => format!("COUNTROWS(FILTER(ALL(T[g]), [M{a}] > {i})) + {i}"),
        other => panic!("{other}"),
    }
}

/// The filters of a context: the values of `k` (a bit each) and of `g` it leaves.
type Context = (u32, u32);
const ALL_K: u32 = (1 << (ROWS + 1)) - 2;
const ALL_G: u32 = 0b111;

/// The value of measure `i` in each context the measure `top` reads it in, from the first one up.
struct Reference {
    kind: &'static str,
    known: HashMap<(usize, Context), i64>,
}

impl Reference {
    /// The contexts measure `i` reads the measures before it in, `None` where its value is not theirs
    /// alone.
    fn reads(&self, i: usize, (ks, gs): Context) -> (Vec<Context>, Context) {
        let k = i % 3 + 1;
        let one = |g: u32| (ks, 1 << g);
        let shown = |g: &u32| gs >> g & 1 == 1 && (1..=ROWS).any(|k| ks >> k & 1 == 1 && k % 3 == *g);
        match self.kind {
            "calculate" => (vec![(1 << k, gs)], (ks, gs)),
            "two filters" => (vec![(1 << k, gs)], ((2 << k) - 2, gs)),
            "removed and kept" => (vec![(ks, ALL_G)], (ks & !((2 << k) - 1), gs)),
            "each" => ((0..3).filter(shown).map(one).collect(), (ks, gs)),
            "every" | "count" => ((0..3).map(one).collect(), (ks, gs)),
            _ => (vec![(ks, gs)], (ks, gs)),
        }
    }

    fn value(&mut self, top: usize, at: Context) -> i64 {
        // the contexts each level is read in, from the top down, then the values from the first up
        let mut wanted: Vec<Vec<Context>> = vec![Vec::new(); top + 1];
        wanted[top].push(at);
        for i in (1..=top).rev() {
            wanted[i].sort_unstable();
            wanted[i].dedup();
            for c in wanted[i].clone() {
                let (of_a, of_b) = self.reads(i, c);
                wanted[i - 1].extend(of_a);
                wanted[i.saturating_sub(2)].push(of_b);
            }
        }
        for (i, contexts) in wanted.iter().enumerate() {
            for &c in contexts {
                let v = self.level(i, c);
                self.known.insert((i, c), v);
            }
        }
        self.known[&(top, at)]
    }

    fn level(&self, i: usize, c: Context) -> i64 {
        if i == 0 {
            return (1..=ROWS)
                .filter(|k| c.0 >> k & 1 == 1 && c.1 >> (k % 3) & 1 == 1)
                .map(i64::from)
                .sum();
        }
        let (of_a, of_b) = self.reads(i, c);
        let a: Vec<i64> = of_a.iter().map(|x| self.known[&(i - 1, *x)]).collect();
        let n = i as i64;
        let b = || self.known[&(i.saturating_sub(2), of_b)];
        match self.kind {
            "name" => a[0],
            "straight" | "calculate" => a[0] + n,
            "if" if a[0] > n => a[0] - n,
            "if" => b() + n,
            "items" => a[0] + 1 - b() + n,
            "each" => a.iter().sum::<i64>() - b() + n,
            "every" => a.iter().max().unwrap() - b() + n,
            "count" => a.iter().filter(|x| **x > n).count() as i64 + n,
            _ => a[0] - b() + n,
        }
    }
}

fn nested(kind: &str, levels: usize) -> Session {
    let mut measures = vec![("M0".to_string(), "SUM(T[k])".to_string())];
    measures.extend((1..=levels).map(|i| (format!("M{i}"), level(kind, i))));
    let items: &[(&str, &str)] = match kind {
        "items" => &[("Next", "SELECTEDMEASURE() + 1")],
        _ => &[],
    };
    session(&measures, items)
}

fn rows(s: &mut Session, query: &str) -> Vec<Value> {
    run(s, "dax.evaluate", json!({"query": query}))["results"][0]["rows"]
        .as_array()
        .unwrap()
        .clone()
}

fn follows_the_reference(kinds: &'static [&'static str]) {
    on_a_small_stack(move || {
        for kind in kinds {
            for levels in [60, 200, 1000] {
                let mut s = nested(kind, levels);
                let mut reference = Reference {
                    kind,
                    known: HashMap::new(),
                };
                let got = rows(&mut s, &format!("EVALUATE ROW(\"x\", [M{levels}])"));
                let expected = reference.value(levels, (ALL_K, ALL_G)) as f64;
                assert_eq!(got[0]["[x]"].as_f64(), Some(expected), "{kind}, {levels} levels");
                // by group: a query, then a visual
                let by_group: Vec<f64> = (0..3)
                    .map(|g| reference.value(levels, (ALL_K, 1 << g)) as f64)
                    .collect();
                let query = format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"x\", [M{levels}]) ORDER BY T[g]");
                let got: Vec<f64> = rows(&mut s, &query)
                    .iter()
                    .filter_map(|r| r["[x]"].as_f64())
                    .collect();
                assert_eq!(got, by_group, "{kind}, {levels} levels, by group");
                assert_eq!(
                    shown(&mut s, levels),
                    by_group,
                    "{kind}, {levels} levels, in a visual"
                );
            }
        }
    });
}

/// The values of a table visual of `[M{top}]` by `T[g]`.
fn shown(s: &mut Session, top: usize) -> Vec<f64> {
    run(s, "report.new", json!({"pages": ["P"]}));
    run(
        s,
        "visual.add",
        json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
            "fields": [{"role": "Values", "field": "T[g]"}, {"role": "Values", "field": format!("[M{top}]")}]}),
    );
    let snap = s.snapshot();
    let data = &snap["report"]["pages"][0]["visuals"][0]["data"];
    let mut rows: Vec<(String, f64)> = data["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no rows: {data}"))
        .iter()
        .map(|r| (r[0].as_str().unwrap().to_string(), r[1].as_f64().unwrap()))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, v)| v).collect()
}

#[test]
fn measures_in_one_context_nest_a_thousand_deep() {
    follows_the_reference(&KINDS[..6]);
}

#[test]
fn measures_that_change_the_context_nest_a_thousand_deep() {
    follows_the_reference(&KINDS[6..10]);
}

#[test]
fn measures_that_iterate_nest_a_thousand_deep() {
    follows_the_reference(&KINDS[10..]);
}

/// Near the most levels followed, where a level takes the most stack.
#[test]
fn four_thousand_levels_do_not_overflow_the_stack() {
    on_a_small_stack(|| {
        for kind in ["vars", "items", "every", "count"] {
            let mut s = nested(kind, 4000);
            let mut reference = Reference {
                kind,
                known: HashMap::new(),
            };
            let expected = reference.value(4000, (ALL_K, ALL_G)) as f64;
            let answer = s.execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"x\", [M4000])"}));
            // (an item takes a level of its own beside the measure's: half as many measures)
            match answer {
                Ok(v) => assert_eq!(
                    v["results"][0]["rows"][0]["[x]"].as_f64(),
                    Some(expected),
                    "{kind}"
                ),
                Err(e) => assert!(kind == "items" && e.contains("too deep"), "{kind}: {e}"),
            }
        }
    });
}

#[test]
fn a_deep_measure_is_checked_as_a_shallow_one() {
    on_a_small_stack(|| {
        let mut s = nested("two", 1000);
        let check = |s: &mut Session, e: &str| {
            run(
                s,
                "dax.validate",
                json!({"expression": e, "table": "T", "kind": "measure"}),
            )
        };
        assert_eq!(check(&mut s, "[M1000] + 1")["valid"], json!(true));
        assert_eq!(run(&mut s, "model.validate", json!({}))["valid"], json!(true));
    });
}

#[test]
fn a_cycle_is_named_with_its_path() {
    on_a_small_stack(|| {
        let mut s = session(
            &[
                ("A".into(), "CALCULATE([B], T[k] > 1) + 1".into()),
                ("B".into(), "SUMX(VALUES(T[g]), [C])".into()),
                ("C".into(), "IFERROR([A], 0) + IFERROR([B], 0)".into()),
            ],
            &[],
        );
        let e = s
            .execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"x\", [A])"}))
            .unwrap_err();
        assert!(e.contains("circular dependency"), "{e}");
        assert!(
            e.contains("[B] -> [C] -> [B]") || e.contains("[A] -> [B] -> [C] -> [A]"),
            "{e}"
        );
    });
}

#[test]
fn nesting_without_end_is_refused() {
    on_a_small_stack(|| {
        // more levels than are followed
        let mut s = nested("straight", 6000);
        let e = s
            .execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"x\", [M6000])"}))
            .unwrap_err();
        assert!(e.contains("too deep"), "{e}");
        // an item that reads the measure it is applied to, under itself again
        let again = "CALCULATE([A], Items[Name] = \"Again\") + CALCULATE([B], Items[Name] = \"Again\")";
        let mut s = session(
            &[("A".into(), again.into()), ("B".into(), again.into())],
            &[("Again", "IFERROR([A], 1) + IFERROR([B], 1)")],
        );
        let e = s
            .execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"x\", [A])"}))
            .unwrap_err();
        assert!(e.contains("too deep") || e.contains("circular"), "{e}");
    });
}

/// Measures whose value depends on more than the filters: read deep below others, where values are
/// kept, they are what they are when read directly.
#[test]
fn a_measure_read_deep_sees_what_it_sees_at_the_top() {
    on_a_small_stack(|| {
        let base = [
            ("S", "SUM(T[k])"),
            ("Selected", "CALCULATE([S], ALLSELECTED(T[g]))"),
            ("Selected all", "CALCULATE([S], ALLSELECTED())"),
            ("Scope", "IF(ISINSCOPE(T[g]), [S], -1)"),
            ("Rank", "RANKX(ALLSELECTED(T[g]), [S])"),
            ("Kept", "CALCULATE([S], KEEPFILTERS(T[k] > 6))"),
        ];
        let mut measures: Vec<(String, String)> =
            base.iter().map(|(n, e)| (n.to_string(), e.to_string())).collect();
        for (n, _) in &base[1..] {
            for i in 1..=8 {
                let below = if i == 1 {
                    n.to_string()
                } else {
                    format!("{n} {}", i - 1)
                };
                measures.push((format!("{n} {i}"), format!("IF(TRUE(), [{below}])")));
            }
        }
        let mut s = session(
            &measures,
            &[("Twice", "SELECTEDMEASURE() & \"|\" & SELECTEDMEASURE()")],
        );
        for (n, _) in &base[1..] {
            let queries = [
                "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(T[g], \"all\"), \"x\", [@]) ORDER BY [all], T[g]",
                "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(T[g], \"x\", [@]), T[k] < 9, T[g] <> \"g1\") ORDER BY T[g]",
                "EVALUATE ADDCOLUMNS(VALUES(T[g]), \"x\", [@], \"y\", SUMX(VALUES(T[k]), [@])) ORDER BY T[g]",
                "EVALUATE ADDCOLUMNS(FILTER(ALL(T[g]), T[g] <> \"g0\"), \"x\", SUMX(TOPN(2, ALL(T[g]), T[g]), [@])) ORDER BY T[g]",
                // one row under two iterations; a subtotal of one group and that group
                "EVALUATE ROW(\"x\", SUMX(FILTER(ALL(T[g]), T[g] <> \"g0\"), [@]), \"y\", SUMX(ALL(T[g]), [@]))",
                "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(T[g], \"all\"), \"x\", [@]), T[g] = \"g1\") ORDER BY [all]",
            ];
            for q in queries {
                let direct = rows(&mut s, &q.replace('@', n));
                let deep = rows(&mut s, &q.replace('@', &format!("{n} 8")));
                assert_eq!(direct, deep, "{n}: {q}");
                assert!(!direct.is_empty(), "{n}: {q}");
            }
        }
        // the item applies to each measure read under it once, the outermost
        let q = "EVALUATE CALCULATETABLE(ROW(\"x\", [Kept 8]), Items[Name] = \"Twice\")";
        assert_eq!(rows(&mut s, q)[0]["[x]"], json!("57|57"));
    });
}

/// Functions that call one another: as deep as an expression may nest once their calls are replaced, then refused in words
/// that say so; and measures through them.
#[test]
fn functions_nest_as_deep_as_an_expression() {
    on_a_small_stack(|| {
        let mut s = nested("name", 0);
        run(
            &mut s,
            "function.add",
            json!({"name": "F0", "expression": "(x) => x + 1"}),
        );
        for i in 1..200 {
            let of = format!("(x) => F{}(x) + 1", i - 1);
            run(
                &mut s,
                "function.add",
                json!({"name": format!("F{i}"), "expression": of}),
            );
        }
        for deep in [31, 40] {
            let got = rows(&mut s, &format!("EVALUATE ROW(\"x\", F{deep}(1))"));
            assert_eq!(got[0]["[x]"], deep + 2, "{deep}");
        }
        let e = s
            .execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"x\", F199(1))"}))
            .unwrap_err();
        assert!(e.contains("functions") && e.contains("deep"), "{e}");
    });
}
