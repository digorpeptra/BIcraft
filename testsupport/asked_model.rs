//! The model that hostile DAX is asked of by the `dax_answers` cargo-fuzz target and its smoke test
//! (docs/dev/checks.md, "Fuzzing"): a
//! few rows, blanks, a key met twice, an unmatched one, numbers next to what their types hold, and a calculation item applied
//! within itself.

use serde_json::{Value, json};

use super::Session;

/// Questions of every operator of the plan by blocks: the seeds.
pub const QUESTIONS: &[&str] = &[
    "EVALUATE SUMMARIZECOLUMNS(P[Name], TREATAS({\"a\", BLANK()}, S[Tag]), \"n\", [Units], \"r\", RANKX(ALL(P[Name]), [Units], , ASC, DENSE))",
    "DEFINE VAR t = ADDCOLUMNS(SUMMARIZE(S, P[Name], S[Tag]), \"n\", CALCULATE(SUM(S[Qty]))) EVALUATE TOPN(3, t, [n], DESC, S[Tag], ASC) ORDER BY [n] DESC START AT 4",
    "EVALUATE GROUPBY(SELECTCOLUMNS(S, \"g\", LEFT(S[Tag], 1), \"v\", S[Qty] * S[Weight]), [g], \"s\", SUMX(CURRENTGROUP(), [v]))",
    "EVALUATE ROW(\"a\", CONCATENATEX(S, S[Tag], \",\", IF(S[Qty] > 2, \"\", IF(S[Qty] > 0, S[Qty])), DESC), \"b\", MEDIANX(S, S[Weight]))",
    "EVALUATE ADDCOLUMNS(VALUES(P[Name]), \"o\", CALCULATE([Units], OFFSET(-1, ALL(P[Name]), ORDERBY(P[Name]))), \"w\", SUMX(WINDOW(1, ABS, 0, REL, ALL(P[Name]), ORDERBY(P[Name])), [Units]))",
    "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(S[Tag], \"all\"), Turn[Name], \"u\", [Units])",
    "EVALUATE ROW(\"y\", TOTALYTD([Units], C[Date]), \"p\", CALCULATE([Units], DATEADD(C[Date], -1, MONTH)), \"d\", COUNTROWS(DATESINPERIOD(C[Date], MAX(C[Date]), -7, DAY)))",
    "EVALUATE EXCEPT(UNION(VALUES(S[Tag]), {\"z\"}), INTERSECT(ALL(S[Tag]), VALUES(S[Tag])))",
    "EVALUATE FILTER(CROSSJOIN(VALUES(S[Tag]), ALL(P)), CALCULATE(COUNTROWS(S)) > 1 && P[Name] <> S[Tag])",
    "EVALUATE GENERATE(GENERATESERIES(1, 4), TOPN([Value], ALL(S[Qty]), S[Qty]))",
    "DEFINE MEASURE S[a] = VAR m = MAX(S[Weight]) RETURN CALCULATE(COUNTROWS(S), S[Weight] < m) MEASURE S[b] = DIVIDE([a], [Units], ERROR(\"none\")) EVALUATE SUMMARIZECOLUMNS(C[Month], \"a\", [a], \"b\", IFERROR([b], -1))",
    "DEFINE FUNCTION f = (x : NUMERIC, y) => x + COUNTROWS(FILTER(S, S[Qty] > y)) EVALUATE {f(1, 2), f([Units], -9223372036854775808)}",
    "EVALUATE SELECTCOLUMNS(S, \"t\", SUBSTITUTE(S[Tag] & FORMAT(S[Weight], \"0.0#\"), \"a\", REPT(\"b\", S[Qty])), \"d\", EDATE(S[Date], S[Qty]), \"l\", RELATED(P[Name]), \"k\", LOOKUPVALUE(P[Name], P[Id], S[Prod], \"?\"))",
    "EVALUATE ROW(\"c\", CALCULATE([Units], KEEPFILTERS(FILTER(ALL(S[Tag], S[Qty]), S[Tag] IN {\"a\", \"b\"} || S[Qty] = 1)), USERELATIONSHIP(S[Ship], C[Date]), CROSSFILTER(S[Prod], P[Id], BOTH)))",
];

pub const DICT: &[&[u8]] = &[
    b"EVALUATE ",
    b"DEFINE ",
    b"MEASURE S[q] = ",
    b"VAR x = ",
    b" RETURN ",
    b"CALCULATE(",
    b"FILTER(",
    b"SUMX(",
    b"RANKX(",
    b"ALLSELECTED()",
    b"TOPN(",
    b"VALUES(S[Tag])",
    b"S[Qty]",
    b"S[Weight]",
    b"[Units]",
    b"[Ring]",
    b"Turn[Name] = \"Again\"",
    b"BLANK()",
    b"1E308",
    b"9223372036854775807",
    b"-1",
    b"0",
    b"1/0",
    b"\"\"",
    b", ",
    b")",
    b" ORDER BY ",
];

pub fn model() -> Session {
    fn run(s: &mut Session, id: &str, p: Value) {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Fuzz", "culture": "en-US"}));
    let odd = [
        "1.5",
        "-0.25",
        "null",
        "1e308",
        "-1e308",
        "#nan",
        "#infinity",
        "0",
    ];
    let tags = ["\"a\"", "\"A \"", "\"b\"", "null", "\"\"", "\"é\""];
    let sales: Vec<String> = (0..48usize)
        .map(|i| {
            let qty = [
                "1",
                "2",
                "null",
                "3",
                "Int64.From(\"9007199254740993\")",
                "-4",
                "0",
            ][i % 7];
            let (day, ship) = (1 + i % 27, 1 + i * 5 % 27);
            format!(
                "{{{}, {qty}, {}, {}, #date(2024, {}, {day}), #date(2024, 2, {ship})}}",
                i % 6,
                odd[i * 3 % odd.len()],
                tags[i * 5 % tags.len()],
                1 + i % 3
            )
        })
        .collect();
    let days: Vec<String> = (0..91)
        .map(|i| format!("{{Date.AddDays(#date(2024, 1, 1), {i}), {}}}", 1 + i / 31))
        .collect();
    let tables = [
        (
            "S",
            "Prod = Int64.Type, Qty = Int64.Type, Weight = Double.Type, Tag = text, Date = date, Ship = date",
            sales.join(", "),
        ),
        (
            "P",
            "Id = Int64.Type, Name = text",
            "{0, \"a\"}, {1, \"b\"}, {2, null}, {3, \"\"}, {4, \"a\"}".to_string(),
        ),
        ("C", "Date = date, Month = Int64.Type", days.join(", ")),
    ];
    for (name, types, rows) in tables {
        let m = format!("let Source = #table(type table [{types}], {{{rows}}}) in Source");
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    for (from, to, active) in [
        ("S[Prod]", "P[Id]", true),
        ("S[Date]", "C[Date]", true),
        ("S[Ship]", "C[Date]", false),
    ] {
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": to, "active": active}),
        );
    }
    for (name, dax) in [("Units", "SUM(S[Qty])"), ("Ring", "1")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "S", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "calculation_group.add", json!({"name": "Turn"}));
    for (name, dax) in [
        (
            "Again",
            "SUMX(VALUES(S[Tag]), CALCULATE(SELECTEDMEASURE(), Turn[Name] = \"Again\"))",
        ),
        ("Twice", "2 * SELECTEDMEASURE()"),
    ] {
        run(
            &mut s,
            "calculation_item.add",
            json!({"group": "Turn", "name": name, "expression": dax}),
        );
    }
    s
}

/// Asks `data` of `s`: an answer or an error in words, within its limit. A panic is a fault, though a command gives it as an error.
pub fn ask(s: &mut Session, data: &[u8]) {
    let q = String::from_utf8_lossy(data);
    let p = json!({"query": q, "max_rows": 200, "timeout_ms": 1_000});
    if let Err(e) = s.execute("dax.evaluate", &p) {
        assert!(!e.starts_with("internal error"), "{e}\n{q}");
    }
}
