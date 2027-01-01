//! Two texts that a column keeps apart and DAX's `=` takes for one (`É` and `é`, `straße` and `strasse`): the groups of a
//! visual become a filter of its totals, of another visual, of the rows behind a mark, and each of them keeps its own,
//! read live as imported, and where one of its columns is live beside an imported one (G1204).

use super::*;
use crate::preview::filters::{Applied, CmpOp, Cond, Item, Operand, Val};

const TAGS: [(&str, i64); 6] = [
    ("É", 400),
    ("é", 7),
    ("straße", 10),
    ("strasse", 900),
    ("x", 20),
    ("X", 3),
];

/// A sale of each tag in 2020, of the product named as it, and one of 1 in 2022; two grades, tied to nothing.
fn sales() -> Few {
    let mut d = Few::new();
    for (id, grade) in [(1, 1), (2, 3)] {
        let cells = [("Id", CellValue::Int(id)), ("Grade", CellValue::Int(grade))];
        d.row("Info", &cells);
    }
    for (day, year) in [(44_180.0, 2020), (44_562.0, 2022)] {
        let day = CellValue::DateTime(day);
        d.row("Cal", &[("Date", day), ("Year", CellValue::Int(year))]);
    }
    for (id, (tag, qty)) in (1..).zip(TAGS) {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", text(tag))]);
        for (day, qty) in [(44_180.0, qty), (44_562.0, 1)] {
            d.row(
                "Sales",
                &[
                    ("Date", CellValue::DateTime(day)),
                    ("Prod", CellValue::Int(id)),
                    ("Tag", text(tag)),
                    ("Qty", CellValue::Int(qty)),
                ],
            );
        }
    }
    d
}

/// Asks `ask` of the tables imported, live, and live with the products or the sales imported, and gives what the first
/// answers, the others' being the same. A relationship between an imported table and a live one is limited: those answer as
/// the tables all imported whose relationship is many to many.
fn everywhere(ask: &dyn Fn(&mut Session) -> Value) -> Value {
    let d = sales();
    let fake = Server::fake();
    let mut want = None;
    let mut wrong = Vec::new();
    for modes in [vec![], vec![("Prod", "import")], vec![("Sales", "import")]] {
        let what = format!("{modes:?}");
        let mut p = over_with(&fake, &d.0, modes);
        let right = ask(&mut p.imported);
        want.get_or_insert_with(|| right.clone());
        // (its dimensions read whole, joined at the source, its first items asked of it, its rows)
        let ways = [
            (false, false, false),
            (true, false, false),
            (true, true, false),
            (false, false, true),
        ];
        for way in ways {
            let of = &mut p.dq.direct_query;
            (of.joined, of.sent, of.rows_only) = way;
            fresh(&mut p.dq);
            let got = ask(&mut p.dq);
            if got != right {
                wrong.push(format!("{what} {way:?}:\n  {got}\n  {right}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    want.unwrap()
}

/// Adds a visual of `(role, field)`s with `then` done to it.
fn add(s: &mut Session, kind: &str, fields: &[(&str, &str)], then: &[(&str, Value)]) -> Value {
    let list: Vec<Value> = fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    let v = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    let name = run(s, "visual.add", v)["visual"].clone();
    for (id, p) in then {
        let mut p = p.clone();
        p["page"] = json!("Main");
        p["visual"] = name.clone();
        run(s, id, p);
    }
    name
}

/// The rows, the total and the subtotals of the visual `name`.
fn shown(s: &mut Session, name: &Value) -> Value {
    let at = json!({"page": "Main", "visual": name, "limit": 1_000});
    let d = run(s, "visual.rows", at)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    let columns = d["columns"].as_array().unwrap().iter();
    let missing: Vec<Value> = columns.map(|c| c["total_missing"].clone()).collect();
    let levels = d["subtotals"].as_array().into_iter().flatten();
    let levels: Vec<Value> = levels
        .map(|l| json!([l["rows"], l["columns"], l["data"]]))
        .collect();
    json!({"rows": d["rows"], "totals": d["totals"], "why": d["totals_reason"], "missing": missing, "levels": levels})
}

/// The filter that keeps the texts sold least: `é`, not `É`; `straße`, not `strasse`.
fn least() -> (&'static str, Value) {
    (
        "visual.filter",
        json!({"field": "Sum(Sales[Qty])", "op": "<=", "value": 100}),
    )
}

/// The totals and shares of the groups that a filter on a measure keeps were those of `É` and `strasse` too.
#[test]
fn a_total_filtered_by_a_measure_is_that_of_the_groups_shown() {
    let kept = json!([["é", 8], ["straße", 11], ["x", 25]]);
    for by in ["Sales[Tag]", "Prod[Name]"] {
        let fields = [("Values", by), ("Values", "Sum(Sales[Qty])")];
        let got = everywhere(&|s| {
            let v = add(s, "tableEx", &fields, &[least()]);
            shown(s, &v)
        });
        assert_eq!((&got["rows"], &got["totals"]), (&kept, &json!([null, 44])));
        let share = json!({"role": "Values", "index": 1, "as": "percent_of_grand_total"});
        let got = everywhere(&|s| {
            let v = add(
                s,
                "tableEx",
                &fields,
                &[least(), ("visual.show_value_as", share.clone())],
            );
            shown(s, &v)
        });
        assert_eq!(got["rows"][1], json!(["straße", 0.25]));
    }
    // two columns at once, which may be of a table read live and of one imported
    let fields = [
        ("Values", "Prod[Name]"),
        ("Values", "Sales[Tag]"),
        ("Values", "Sum(Sales[Qty])"),
    ];
    let got = everywhere(&|s| {
        let v = add(s, "tableEx", &fields, &[least()]);
        shown(s, &v)
    });
    assert_eq!(got["totals"], json!([null, null, 44]));
}

/// No relationship leads from the grades to the sales, so that no grade kept, or none, filters them: the total is that of every
/// sale, though the filter on the measure leaves no row. The source sent no group that the filter drops, and read live the
/// total was missing.
#[test]
fn a_total_beside_a_table_tied_to_nothing_is_that_of_every_sale() {
    let none = || {
        (
            "visual.filter",
            json!({"field": "Sum(Sales[Qty])", "op": "=", "value": 5}),
        )
    };
    let every: i64 = TAGS.iter().map(|(_, qty)| qty + 1).sum();
    let asked = |kind: &str, by: (&str, &str)| {
        let fields = [by, ("Values", "Sum(Sales[Qty])")];
        everywhere(&|s| {
            let v = add(s, kind, &fields, &[none()]);
            shown(s, &v)
        })
    };
    let got = asked("tableEx", ("Values", "Info[Grade]"));
    assert_eq!(
        (&got["rows"], &got["totals"]),
        (&json!([]), &json!([null, every]))
    );
    let got = asked("pivotTable", ("Rows", "Info[Grade]"));
    assert_eq!(got["levels"], json!([[0, 0, [[null, every]]]]));
    // (a product filters its sales: without one there are none)
    let got = asked("tableEx", ("Values", "Prod[Name]"));
    assert_eq!((&got["rows"], &got["totals"]), (&json!([]), &json!([null, null])));
}

/// The groups kept are the filter of the whole visual where its rows do not say them: a matrix with columns, a measure that goes
/// back to what the visual shows. `É` and `strasse` were lines of the matrix.
#[test]
fn a_visual_evaluated_again_over_the_groups_kept_has_no_other() {
    let measure = "DIVIDE(SUM(Sales[Qty]), CALCULATE(SUM(Sales[Qty]), ALLSELECTED()))";
    let got = everywhere(&|s| {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": "Of shown", "expression": measure}),
        );
        let v = add(
            s,
            "tableEx",
            &[("Values", "Sales[Tag]"), ("Values", "[Of shown]")],
            &[least()],
        );
        let got = shown(s, &v);
        run(s, "measure.remove", json!({"name": "Of shown", "force": true}));
        got
    });
    assert_eq!(got["rows"][1], json!(["straße", 0.25]));
    for value in ["Sum(Sales[Qty])", "[Lines]"] {
        let fields = [
            ("Rows", "Prod[Name]"),
            ("Rows", "Sales[Tag]"),
            ("Columns", "Cal[Year]"),
            ("Values", value),
        ];
        let got = everywhere(&|s| {
            let v = add(s, "pivotTable", &fields, &[least()]);
            shown(s, &v)
        });
        assert!(!got.to_string().contains("strasse"), "{got}");
    }
}

/// A chart filtered by the last items of a column it does not show, asked of the source or found over its rows, and what a click
/// in another chart lights up in it, whose filter is then the list of them: more than the whole of a column was lit.
#[test]
fn the_last_items_are_not_those_equal_to_them() {
    for by in ["Sales[Tag]", "Prod[Name]"] {
        let last = json!({"field": by, "top": 2, "by": "Sum(Sales[Qty])", "direction": "bottom"});
        let got = everywhere(&|s| {
            let fields = [("Category", "Cal[Year]"), ("Y", "Sum(Sales[Qty])")];
            let to = add(
                s,
                "clusteredColumnChart",
                &fields,
                &[("visual.filter", last.clone())],
            );
            let from = add(s, "clusteredColumnChart", &fields, &[]);
            let point = json!([{"c": 0, "v": 2020}]);
            let click = json!({"action": "select", "page": "Main", "visual": from, "point": point});
            run(s, "view.interact", click);
            let snap = s.snapshot();
            run(s, "view.interact", json!({"action": "reset"}));
            let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
            let d = &visuals.iter().find(|v| v["name"] == to).unwrap()["data"];
            json!([d["rows"], d["highlights"]])
        });
        assert_eq!(got, json!([[[2020, 17], [2022, 2]], [[null, 17], [null, null]]]));
    }
}

/// The members followed in a decomposition tree, and its root under a filter on a measure.
#[test]
fn a_tree_follows_the_member_shown() {
    let got = everywhere(&|s| {
        let fields = [
            ("Analyze", "Sum(Sales[Qty])"),
            ("ExplainBy", "Prod[Name]"),
            ("ExplainBy", "Cal[Year]"),
        ];
        let v = add(s, "decompositionTreeVisual", &fields, &[]);
        let levels = json!({"levels": [{"column": 1, "ai": null}, {"column": 2, "ai": null}], "path": ["é"]});
        let visuals = &mut s.report.as_mut().unwrap().pages[0].visuals;
        let of = visuals.iter_mut().find(|x| json!(x.name) == v).unwrap();
        of.visual_extra
            .insert(crate::preview::DECOMP_STATE.into(), levels);
        let at = json!({"page": "Main", "visual": v});
        let all = run(s, "visual.rows", at.clone())["data"]["decomp"].clone();
        let (id, mut p) = least();
        p["page"] = json!("Main");
        p["visual"] = v.clone();
        run(s, id, p);
        json!([all, run(s, "visual.rows", at)["data"]["decomp"]])
    });
    let followed = &got[0]["levels"][1]["nodes"];
    assert_eq!(followed, &json!([[2020, 7], [2022, 1]]), "{got}");
}

/// An item picked in a slicer or by a click, what it filters, and the rows behind it and behind the mark of it.
#[test]
fn an_item_picked_is_not_those_equal_to_it() {
    for (by, picked, sold) in [("Sales[Tag]", "é", 7), ("Prod[Name]", "straße", 10)] {
        let got = everywhere(&|s| {
            let sums = add(
                s,
                "tableEx",
                &[("Values", "Cal[Year]"), ("Values", "Sum(Sales[Qty])")],
                &[],
            );
            let slicer = add(s, "slicer", &[("Values", by)], &[]);
            let bars = add(
                s,
                "tableEx",
                &[
                    ("Values", by),
                    ("Values", "Cal[Year]"),
                    ("Values", "Sum(Sales[Qty])"),
                ],
                &[],
            );
            let of = |action: &str, visual: &Value, more: Value| {
                let mut p = more;
                p["action"] = json!(action);
                p["page"] = json!("Main");
                p["visual"] = visual.clone();
                p
            };
            let mut out = Vec::new();
            let read = |s: &mut Session, out: &mut Vec<Value>| {
                let rows = run(s, "view.interact", of("rows", &sums, json!({})));
                out.push(rows["rows"]["data"]["rows"].clone());
                let point = json!({"point": [{"c": 0, "v": 2020}]});
                let records = run(s, "view.interact", of("records", &sums, point));
                out.push(records["records"]["row_count"].clone());
                run(s, "view.interact", json!({"action": "reset"}));
            };
            run(
                s,
                "view.interact",
                of("slicer_toggle", &slicer, json!({"value": picked})),
            );
            read(s, &mut out);
            // all but it
            run(
                s,
                "view.interact",
                of(
                    "slicer_set",
                    &slicer,
                    json!({"values": [picked], "inverted": true}),
                ),
            );
            read(s, &mut out);
            for point in [
                json!([{"c": 0, "v": picked}]),
                json!([{"c": 0, "v": picked}, {"c": 1, "v": 2020}]),
            ] {
                run(s, "view.interact", of("select", &bars, json!({"point": point})));
                read(s, &mut out);
                let behind = json!({"page": "Main", "visual": bars, "point": point});
                out.push(run(s, "visual.records", behind)["row_count"].clone());
            }
            json!(out)
        });
        assert_eq!(got[0], json!([[2020, sold], [2022, 1]]));
        assert_eq!((&got[1], &got[3]), (&json!(1), &json!(5)), "{got}");
        assert_eq!(got[6], json!(2), "{got}");
        assert_eq!((&got[7], &got[9]), (&json!([[2020, sold]]), &json!(1)), "{got}");
    }
}

/// The rows behind a visual that clicks on marks of two tables filter: one mark, and two at once, whose filter is a list of
/// both columns.
#[test]
fn the_rows_under_marks_of_two_tables_are_their_own() {
    let got = everywhere(&|s| {
        let fields = [
            ("Values", "Prod[Name]"),
            ("Values", "Cal[Year]"),
            ("Values", "Sum(Sales[Qty])"),
        ];
        let from = add(s, "tableEx", &fields, &[]);
        let to = add(s, "tableEx", &[("Values", "Cal[Month]"), fields[2]], &[]);
        let mark = |name: &str| json!([{"c": 0, "v": name}, {"c": 1, "v": 2020}]);
        let mut out = Vec::new();
        for names in [vec!["é"], vec!["é", "straße"]] {
            let marks: Vec<Value> = names.into_iter().map(mark).collect();
            let click = json!({"action": "select", "page": "Main", "visual": from, "point": marks[0], "points": marks});
            run(s, "view.interact", click);
            let all =
                json!({"action": "records", "page": "Main", "visual": to, "point": [{"c": 0, "v": null}]});
            let records = run(s, "view.interact", all)["records"].clone();
            run(s, "view.interact", json!({"action": "reset"}));
            out.push(json!([records["row_count"], records["not_applied"]]));
        }
        json!(out)
    });
    assert_eq!(got, json!([[1, []], [2, []]]));
}

/// The conditions of See records and of the performance analyzer, written in DAX: a list of texts within an `Or`, all but
/// one, with a blank, over columns of several tables, related or not. `IN` and `=` took the rows of `É` for `é` where the
/// column is read live.
#[test]
fn a_list_of_texts_in_a_condition_written_in_dax_keeps_its_own() {
    let on = |t: &str, c: &str| Operand::Col {
        table: t.into(),
        column: c.into(),
    };
    let of = |t: &str| Val::Text(t.into());
    let tags = |v: Vec<Val>| Cond::In {
        exprs: vec![on("Sales", "Tag")],
        rows: v.into_iter().map(|v| vec![v]).collect(),
    };
    let cmp = |op: CmpOp, left: Operand, x: f64| Cond::Cmp {
        op,
        left,
        right: Val::Num(x),
    };
    let or = |a: Cond, b: Cond| Cond::Or(Box::new(a), Box::new(b));
    let not = |a: Cond| Cond::Not(Box::new(a));
    let pairs = |a: Operand, b: Operand, x: f64| Cond::In {
        exprs: vec![a, b],
        rows: vec![vec![of("é"), Val::Num(x)], vec![of("straße"), Val::Num(x)]],
    };
    let several = pairs(on("Prod", "Name"), on("Cal", "Year"), 2020.0);
    // (the rows of the sales that each keeps, of twelve)
    for (cond, rows) in [
        (tags(vec![of("é"), Val::Null]), 2),
        (not(tags(vec![of("é"), Val::Null])), 10),
        (
            or(tags(vec![of("é")]), cmp(CmpOp::Gt, on("Sales", "Qty"), 800.0)),
            3,
        ),
        (several.clone(), 2),
        (not(several.clone()), 10),
        (or(several, cmp(CmpOp::Gt, on("Sales", "Qty"), 800.0)), 3),
        (pairs(on("Sales", "Tag"), on("Info", "Grade"), 1.0), 4),
    ] {
        let got = everywhere(&|s| {
            let model = s.model.clone().unwrap();
            let scope = crate::preview::records::RecordScope {
                fact: "Sales",
                groups: &[],
                model: &model,
                clicked: &[],
            };
            let arg = crate::preview::records::cond_arg(&cond, Some(&scope)).unwrap();
            let q = format!("EVALUATE ROW(\"n\", COUNTROWS(CALCULATETABLE(Sales, {arg})))");
            let records = run(s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"].clone();
            let v = json!({"name": "v", "visual_type": "card", "fields": [
                {"role": "Values", "field": {"kind": "aggregation", "table": "Sales", "column": "Qty", "function": "CountNonNull"}}]});
            let v = serde_json::from_value(v).unwrap();
            let applied = Applied {
                items: vec![Item::Cond(cond.clone())],
                ..Applied::default()
            };
            let q = crate::preview::perf::query_text(&v, &applied, Some(&model));
            let q = q.text.unwrap_or_else(|| panic!("{:?}", q.notes));
            let analyzed = run(s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"].clone();
            json!([
                records[0]["[n]"],
                analyzed[0].as_object().unwrap().values().next()
            ])
        });
        assert_eq!(got[0], json!(rows), "{cond:?}: {got}");
    }
}
