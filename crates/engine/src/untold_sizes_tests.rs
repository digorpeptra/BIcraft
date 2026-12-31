//! Tests of what a reader held to model roles is told of what their roles hide (untold_sizes.rs), over random
//! models and their twins: the same model with other hidden rows, more of them or fewer. Whatever is asked, by
//! every way an answer leaves a session, a reader must be told the same of both.

use serde_json::{Value, json};

use crate::{Interactions, ServedRoles, Session, served_roles};

/// xorshift: the models are drawn from a seed.
struct Draw(u64);

impl Draw {
    fn upto(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.upto(of.len() as u64)).unwrap()]
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The rows readers see, and those of each twin that they do not.
struct Drawn {
    seen: Vec<String>,
    hidden: [Vec<String>; 2],
    role: (&'static str, &'static str),
    budget: u64,
    visual: &'static str,
}

fn drawn(seed: u64) -> Drawn {
    let mut d = Draw(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let place = |i: u64| format!("Place {i}");
    let row = |d: &mut Draw, zone: &str, from: u64| {
        let (p, a) = (d.upto(40) + from, d.upto(1000));
        format!("{{\"{zone}\", \"{}\", {a}}}", place(p))
    };
    let seen = (0..1 + d.upto(60)).map(|_| row(&mut d, "North", 0)).collect();
    let few = (0..d.upto(5)).map(|_| row(&mut d, "Vault", 500)).collect();
    let many = (0..200 + d.upto(3000))
        .map(|_| row(&mut d, "Vault", 900))
        .collect();
    let role = d.pick(&[
        ("Sales", "Sales[Zone] = \"North\""),
        ("Zones", "Zones[Zone] <> \"Vault\""),
        (
            "Sales",
            "Sales[Zone] = LOOKUPVALUE(Zones[Zone], Zones[Reader], USERPRINCIPALNAME())",
        ),
    ]);
    Drawn {
        seen,
        hidden: [few, many],
        role,
        budget: d.pick(&[0, 1, 2_000, 20_000, 200_000]),
        visual: d.pick::<&str>(&["tableEx", "clusteredColumnChart", "pivotTable"]),
    }
}

fn model(d: &Drawn, twin: usize) -> (Session, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Drawn"}));
    let rows: Vec<&str> = d.seen.iter().chain(&d.hidden[twin]).map(String::as_str).collect();
    let sales = format!(
        "#table({{\"Zone\", \"Place\", \"Amount\"}}, {{{}}})",
        rows.join(", ")
    );
    let zones = "#table({\"Zone\", \"Reader\"}, {{\"North\", \"ana\"}, {\"Vault\", \"bob\"}})";
    for (table, m, columns) in [
        ("Sales", sales.as_str(), &["Zone", "Place", "Amount"][..]),
        ("Zones", zones, &["Zone", "Reader"]),
    ] {
        run(
            &mut s,
            "table.add",
            json!({"name": table, "partition": {"source_type": "m", "expression": m}}),
        );
        for c in columns {
            let ty = if *c == "Amount" { "int64" } else { "string" };
            run(
                &mut s,
                "column.add",
                json!({"table": table, "name": c, "data_type": ty}),
            );
        }
    }
    let (table, filter) = d.role;
    for (id, p) in [
        (
            "relationship.add",
            json!({"from": "Sales[Zone]", "to": "Zones[Zone]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUMX(Sales, Sales[Amount] * 2)"}),
        ),
        ("role.add", json!({"name": "Held"})),
        (
            "role.set_filter",
            json!({"role": "Held", "table": table, "filter_expression": filter}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let roles = if d.visual == "clusteredColumnChart" {
        ["Category", "Y"]
    } else {
        ["Rows", "Values"]
    };
    let first = if d.visual == "tableEx" { "Values" } else { roles[0] };
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": d.visual, "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": first, "field": "Sales[Place]"}, {"role": roles[1], "field": "[Total]"}]}),
    );
    if d.budget > 0 {
        run(&mut s, "dax.memory", json!({"query_budget": d.budget}));
    }
    (s, v["visual"].as_str().unwrap().to_string())
}

/// What the reader is told, by each way: refusals as they are worded.
fn told(s: &mut Session, visual: &str) -> Vec<(String, Result<String, String>)> {
    let pages = &s.report.as_ref().unwrap().pages;
    // (its name is drawn at random)
    let main = pages
        .iter()
        .find(|p| p.display_name == "Main")
        .unwrap()
        .name
        .clone();
    let _held = served_roles(Some(ServedRoles {
        roles: vec!["Held".into()],
        user: "ana".into(),
        custom_data: None,
    }));
    let text = |r: Result<Value, String>| {
        r.map(|mut v| {
            untimed(&mut v);
            v.to_string()
        })
    };
    let mut out = Vec::new();
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Sales[Place], \"t\", [Total]) ORDER BY Sales[Place]",
        "EVALUATE ROW(\"n\", COUNTROWS(Sales), \"d\", DISTINCTCOUNT(Sales[Place]))",
        "EVALUATE TOPN(3, ADDCOLUMNS(Sales, \"t\", CONCATENATEX(Sales, Sales[Place])), Sales[Place])",
        "EVALUATE CROSSJOIN(SELECTCOLUMNS(Sales, \"a\", [Amount]), SELECTCOLUMNS(Sales, \"b\", [Place])) ORDER BY [a], [b]",
    ] {
        let p = json!({"query": q});
        out.push((
            format!("shared {q}"),
            text(s.execute_shared("dax.evaluate", &p, None)),
        ));
        out.push((
            format!("text {q}"),
            text(
                s.execute_text("dax.evaluate", &p)
                    .map(|t| serde_json::from_str(&t).unwrap()),
            ),
        ));
    }
    let at = json!({"page": "Main", "visual": visual});
    for id in ["visual.records", "visual.rows", "visual.export_data"] {
        out.push((id.into(), text(s.execute(id, &at))));
    }
    let rows = json!({"table": "Sales"});
    out.push(("table.rows".into(), text(s.execute("table.rows", &rows))));
    let view = Interactions::default();
    let snap = s.snapshot_view(&view);
    let pages = snap["report"]["pages"].as_array().unwrap();
    let page = pages.iter().find(|p| p["name"] == json!(main)).unwrap();
    let data = &page["visuals"][0]["data"];
    assert!(data["status"].is_string(), "{page}");
    out.push(("page".into(), Ok(data.to_string())));
    for act in ["records", "rows"] {
        let mut p = at.clone();
        p["action"] = json!(act);
        out.push((
            format!("view {act}"),
            text(s.interact_view(&mut view.clone(), &p)),
        ));
    }
    let file = s.export_view(&view, "visual.export_data", &at);
    out.push(("export".into(), file.map(|f| format!("{} bytes", f.bytes.len()))));
    // (the names drawn at random, in errors too)
    let named = |t: String| t.replace(visual, "the visual").replace(&main, "the page");
    out.into_iter()
        .map(|(way, t)| (way, t.map(named).map_err(named)))
        .collect()
}

/// Takes out of `v` how long each thing took.
fn untimed(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, _| !k.ends_with("_ms"));
            o.values_mut().for_each(untimed);
        }
        Value::Array(a) => a.iter_mut().for_each(untimed),
        _ => {}
    }
}

fn is_refused(t: &Result<String, String>) -> bool {
    let t = t.as_ref().unwrap_or_else(|e| e);
    t.contains("memory")
}

#[test]
fn a_reader_is_told_the_same_whatever_their_roles_hide() {
    let (mut refused, mut same) = (0, 0);
    for seed in 1..=200 {
        let d = drawn(seed);
        let [few, many] = [0, 1].map(|twin| {
            let (mut s, visual) = model(&d, twin);
            told(&mut s, &visual)
        });
        for ((way, a), (_, b)) in few.iter().zip(&many) {
            for t in [a, b].map(|t| t.as_ref().unwrap_or_else(|e| e)) {
                assert!(!names_hidden(t), "seed {seed}, {way}: {t}");
            }
            let short = [a, b].map(is_refused);
            if short == [false, true] || short == [true, false] {
                // the limit itself comes sooner; what is said of it is checked below
                let why = if short[0] { a } else { b }.as_ref().unwrap_or_else(|e| e);
                assert!(!sized(why), "seed {seed}, {way}: {why}");
                refused += 1;
                continue;
            }
            if short[0] {
                refused += 1;
                assert!(
                    !sized(a.as_ref().unwrap_or_else(|e| e)),
                    "seed {seed}, {way}: {a:?}"
                );
            }
            assert_eq!(a, b, "seed {seed}, {way}, budget {}", d.budget);
            same += 1;
        }
    }
    assert!(refused > 100 && same > 1000, "{refused} refused, {same} the same");
}

/// Whether `t` names a row of the vault: its zone, or a place, whose numbers alone have three digits.
fn names_hidden(t: &str) -> bool {
    let digits = |p: &str| p.bytes().take_while(u8::is_ascii_digit).count();
    t.contains("Vault") || t.split("Place ").skip(1).any(|p| digits(p) > 2)
}

/// Whether `t` gives a size of memory.
fn sized(t: &str) -> bool {
    let words: Vec<&str> = t.split_whitespace().collect();
    words.windows(2).any(|w| {
        w[0].ends_with(|c: char| c.is_ascii_digit())
            && ["bytes", "KB", "MB", "GB"].iter().any(|u| w[1].starts_with(u))
    })
}

/// The author, and a caller without roles, still read what did not fit and by how much.
#[test]
fn who_is_held_to_no_role_reads_the_sizes() {
    let d = Drawn {
        budget: 1,
        ..drawn(3)
    };
    let (mut s, _) = model(&d, 1);
    let q = json!({"query": "EVALUATE TOPN(3, ADDCOLUMNS(Sales, \"t\", CONCATENATEX(Sales, Sales[Place])))"});
    let e = s.execute("dax.evaluate", &q).unwrap_err();
    assert!(sized(&e) && e.contains("query_budget"), "{e}");
}

/// The refusals of the process' limit: with a name of the caller's own in them, too.
#[test]
fn a_refusal_of_the_process_has_no_size() {
    let refused = |share, fallback| bicraft_mem::Refused {
        class: bicraft_mem::Class::Query,
        wanted: 5 << 20,
        used: 1152 << 20,
        limit: 2048 << 20,
        beside: 0,
        fallback,
        share,
    };
    let _held = served_roles(Some(ServedRoles {
        roles: vec!["Held".into()],
        user: "ana".into(),
        custom_data: None,
    }));
    for e in [
        refused(None, false),
        refused(None, true),
        refused(Some((9 << 20, 3)), false),
    ] {
        for name in ["Sales", "over the memory limit of this server"] {
            let why = format!("column '{name}'[Zone] needs about 9.0 MB in memory: {e}");
            let mut v = json!({"status": "error", "reason": why, "rows": [[why]], "totals_reason": why, "cut": [{"why": why}]});
            super::value(&mut v);
            assert!(!sized(v["reason"].as_str().unwrap()), "{v}");
            assert!(!sized(v["totals_reason"].as_str().unwrap()), "{v}");
            assert!(!sized(v["cut"][0]["why"].as_str().unwrap()), "{v}");
            assert_eq!(v["rows"][0][0], why.as_str(), "a value of the data was changed");
            let once = super::error(why);
            assert!(!sized(&once) && bicraft_mem::Refused::is_said_in(&once), "{once}");
            assert_eq!(super::error(once.clone()), once);
        }
    }
}
