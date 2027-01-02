//! What the sources of DirectQuery tables are asked under roles (`preview_eval_rls_source.rs`): the roles' own
//! conditions, and the answers of the same rows imported.
//!
//! Over the fake server on every run, and over the real ones `preview_eval_dq_same_tests.rs` names.

use super::*;

/// The statements asked of `fake` for the visual of `fields` over the rows the roles keep, its rows the same as over the
/// rows imported.
fn asked_for(p: &mut Pair<'_>, fields: &[&str]) -> (Value, Vec<(String, usize)>, Value) {
    asked_by(p, fields, true)
}

/// The same, read as rows (`rows`) or asked as the visual would be without a role.
fn asked_by(p: &mut Pair<'_>, fields: &[&str], rows: bool) -> (Value, Vec<(String, usize)>, Value) {
    p.dq.direct_query.rows_only = rows;
    let list: Vec<Value> = (fields.iter())
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let q = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then: Vec::new(),
        what: format!("{fields:?}"),
    });
    let allow = json!({"allow_connectors": [p.v.connector], "max_rows": p.typed.most});
    run(&mut p.dq, "view.set_direct_query", allow);
    p.v.fake.as_ref().unwrap().asked();
    let got = q.answer(&mut p.dq).unwrap();
    let mut asked = p.v.fake.as_ref().unwrap().asked();
    asked.dedup();
    let want = q.answer(&mut p.imported).unwrap();
    // (a text is spelt as in the first row the source sent, which the roles keep)
    let any_case = |v: &Value| v["rows"].to_string().to_lowercase();
    assert_eq!(any_case(&got), any_case(&want), "{asked:#?}");
    (got["rows"].clone(), asked, got["direct_query"].clone())
}

/// Under a role a visual asks for its groups, with a condition the source keeps the role's rows by and no other: the
/// filters that can be written whole, on the facts, on a dimension, by who asks, by what is looked up, in several roles.
#[test]
fn a_visual_under_a_role_asks_for_its_groups() {
    let fake = Server::fake();
    let by_team = "Sales[Tag] = LOOKUPVALUE(Team[Squad], Team[Tag], \"me\")";
    for (roles, holds) in [
        (vec![vec![("Sales", "Sales[Qty] > 4")]], "\"Qty\" > 4"),
        (
            vec![vec![("Sales", "Sales[Tag] = \"East\"")]],
            "IN ('EAST ', 'east')",
        ),
        (vec![vec![("Sales", "Sales[Tag] <> \"east\"")]], "CASE WHEN"),
        (
            vec![vec![("Sales", "NOT Sales[Prod] IN {1, 9}")]],
            "\"Prod\" <> 1",
        ),
        (
            vec![vec![("Sales", "Sales[Tag] = USERPRINCIPALNAME()")]],
            "IN ('x')",
        ),
        (vec![vec![("Sales", by_team)]], "IN ('y')"),
        (vec![vec![("Prod", "Prod[Name] = \"A\"")]], "\"Prod\" IN (1)"),
        (
            vec![vec![("Prod", "LEFT(Prod[Name], 1) = \"a\"")]],
            "\"Prod\" IN (1)",
        ),
        // (the sales of no known product with it)
        (
            vec![vec![("Prod", "Prod[Name] <> \"a\"")]],
            "CASE WHEN \"Prod\" IN (1) THEN 0",
        ),
        // functions and orders of one column: its values that they hold for
        (vec![vec![("Sales", "LEN(Sales[Tag]) = 1")]], "IN ('"),
        (
            vec![vec![("Sales", "LEFT(Sales[Tag], 1) = \"e\"")]],
            "IN ('EAST ', 'east')",
        ),
        (vec![vec![("Sales", "Sales[Tag] < \"n\"")]], "\"Tag\" IS NULL"),
        (
            vec![vec![("Sales", "CONTAINSSTRING(Sales[Tag], \"AS\")")]],
            "'east'",
        ),
        (vec![vec![("Sales", "MOD(Sales[Qty], 2) = 1")]], "\"Qty\" IN ("),
        (
            vec![vec![("Sales", "YEAR(Sales[Date]) = 2022")]],
            "make_date(2022",
        ),
        // two columns of a row, a blank being 0
        (
            vec![vec![("Sales", "Sales[Qty] > Sales[Prod]")]],
            "\"Qty\" > \"Prod\"",
        ),
        (
            vec![vec![("Sales", "NOT Sales[Prod] = Sales[Qty]")]],
            "\"Prod\" <> \"Qty\"",
        ),
        (
            vec![vec![("Sales", "Sales[Ship] <= Sales[Date]")]],
            "\"Ship\" <= \"Date\"",
        ),
        // the caller's own row, found first
        (
            vec![vec![(
                "Sales",
                "Sales[Prod] = LOOKUPVALUE(Sales[Prod], Sales[Qty], 12)",
            )]],
            "\"Prod\" = 1",
        ),
        // decimal numbers, to their last digit
        (
            vec![vec![("Sales", "Sales[Weight] = 2.5")]],
            "\"Weight\" = '2.5'::float8",
        ),
        (
            vec![vec![("Sales", "Sales[Weight] < 2.75")]],
            "\"Weight\" < '2.75'::float8",
        ),
        (
            vec![
                vec![("Prod", "Prod[Name] = \"a\"")],
                vec![("Prod", "Prod[Name] = \"b\""), ("Sales", "Sales[Qty] = 4")],
            ],
            " OR ",
        ),
    ] {
        let mut d = sales();
        d.row("Team", &[("Tag", text("me")), ("Squad", text("y"))]);
        d.0.roles = roles;
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        for s in [&mut p.dq, &mut p.imported] {
            let roles: Vec<_> = ROLES.iter().take(d.0.roles.len()).collect();
            let view = json!({"action": "view_as", "roles": roles, "user": "x"});
            run(s, "view.interact", view);
        }
        for fields in [
            &["Prod[Name]", "Sum(Sales[Qty])"][..],
            &["Sales[Tag]", "Sum(Sales[Qty])"],
        ] {
            let (_, asked, note) = asked_by(&mut p, fields, false);
            assert_eq!(path_of(&note, "Sales"), "aggregate", "{:?}: {note:#}", d.0.roles);
            let of_sales = of(&asked, "Sales");
            assert!(
                of_sales.iter().any(|(q, _)| q.contains(holds)),
                "{:?}: {asked:#?}",
                d.0.roles
            );
            for (q, _) in of_sales {
                // (the texts it holds, among which are those equal to the role's, are asked for without it)
                let texts = values_alone(q);
                // (nor the row of the caller, which is looked up first)
                if d.0.roles[0][0].1.contains("LOOKUPVALUE(Sales") && q.ends_with("WHERE \"Qty\" = 12") {
                    continue;
                }
                assert!(q.contains(" GROUP BY "), "{:?}: {q}", d.0.roles);
                assert!(texts || q.contains("WHERE"), "{:?}: {q}", d.0.roles);
            }
        }
    }
}

/// A query under a role asks for its groups as a visual does, over the rows the role keeps.
#[test]
fn a_query_under_a_role_has_its_groups() {
    let fake = Server::fake();
    let mut d = a_sale_a_day();
    d.0.roles = vec![vec![("Sales", "Sales[Qty] > 4")]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"u\", [Units]) ORDER BY Prod[Name]",
        "EVALUATE ADDCOLUMNS(SUMMARIZE(Sales, Sales[Tag]), \"u\", [Units]) ORDER BY Sales[Tag]",
    ] {
        // (the rows of a table as small would be read)
        p.dq.direct_query.counted = true;
        p.v.fake.as_ref().unwrap().asked();
        let got = p.dq.execute("dax.evaluate", &json!({"query": q})).unwrap();
        let asked = p.v.fake.as_ref().unwrap().asked();
        let want = p.imported.execute("dax.evaluate", &json!({"query": q})).unwrap();
        assert_eq!(got["results"], want["results"], "{q}");
        assert!(
            got["direct_query"].to_string().contains("aggregate"),
            "{q}: {got}"
        );
        let kept = |(s, _): &(String, usize)| s.contains(" GROUP BY ") && s.contains("\"Qty\" > 4");
        assert!(of(&asked, "Sales").iter().any(|s| kept(s)), "{q}: {asked:#?}");
    }
}

/// A filter that goes back from the sales to their products, and from there to their stock: the products are those of the
/// sales kept, whose keys the source groups.
#[test]
fn a_role_both_ways_asks_for_groups() {
    let fake = Server::fake();
    let mut d = sales();
    d.0.both = true;
    d.0.secured_both = true;
    d.0.roles = vec![vec![("Sales", "Sales[Qty] = 4")]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (rows, asked, note) = asked_by(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"], false);
    assert_eq!(rows.as_array().map(Vec::len), Some(1), "{rows}");
    assert_eq!(path_of(&note, "Sales"), "aggregate", "{note:#}");
    let grouped = |(q, _): &&(String, usize)| q.contains(" GROUP BY ");
    assert!(of(&asked, "Sales").iter().all(grouped), "{asked:#?}");
}

/// The questions of this thread name at most this many keys while it is held: the thousands a statement would name otherwise.
struct FewKeys(Option<usize>);

impl FewKeys {
    fn keys(n: usize) -> FewKeys {
        FewKeys(crate::preview::general::rls::source::FEW_KEYS.replace(Some(n)))
    }
}

impl Drop for FewKeys {
    fn drop(&mut self) {
        crate::preview::general::rls::source::FEW_KEYS.set(self.0);
    }
}

/// More keys than a statement names, of those a role keeps or of those it leaves out: the source looks them up in the
/// table the role is on, and still answers by groups.
#[test]
fn a_role_that_keeps_many_keys_has_its_source_look_them_up() {
    let fake = Server::fake();
    let _few = FewKeys::keys(0);
    for (filter, holds) in [
        (
            "Prod[Name] = \"a\"",
            "\"Prod\" IN (SELECT \"Id\" FROM \"public\".\"Prod\" WHERE",
        ),
        // (the sales of no known product with it)
        (
            "Prod[Name] <> \"a\"",
            "CASE WHEN \"Prod\" IN (SELECT \"Id\" FROM \"public\".\"Prod\" WHERE",
        ),
    ] {
        let mut d = sales();
        d.0.roles = vec![vec![("Prod", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        for fields in [
            &["Prod[Name]", "Sum(Sales[Qty])"][..],
            &["Sales[Tag]", "Sum(Sales[Qty])"],
        ] {
            let (_, asked, note) = asked_by(&mut p, fields, false);
            assert_eq!(path_of(&note, "Sales"), "aggregate", "{filter}: {note:#}");
            let grouped = |(q, _): &&(String, usize)| q.contains("SUM(") && q.contains(holds);
            assert!(asked.iter().any(|q| grouped(&q)), "{filter}: {asked:#?}");
        }
    }
}

/// A role on a table that is imported, beside sales read from their source: they are asked for by its keys, and a visual that
/// shows the table itself holds the rows kept of it alone.
#[test]
fn a_role_on_an_imported_table_sends_its_keys() {
    let fake = Server::fake();
    let mut d = sales();
    d.0.roles = vec![vec![("Prod", "Prod[Name] = \"a\"")]];
    let typed = Typed {
        schema: "public".into(),
        days: true,
        narrow: false,
        collation: 0,
        other: false,
        odd: false,
        apart: true,
        most: 1_000,
        modes: vec![("Prod", "import")],
    };
    let mut p = Pair::new(&fake, typed, &d.0);
    p.view(&d.0, true);
    let (rows, asked, note) = asked_by(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"], false);
    assert_eq!(path_of(&note, "Sales"), "aggregate", "{rows} {note:#}");
    let grouped = |q: &str| q.contains("SUM(") && q.contains("\"Prod\" IN (1)");
    assert!(asked.iter().any(|(q, _)| grouped(q)), "{asked:#?}");
    let (rows, ..) = asked_by(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"], false);
    assert_eq!(rows, json!([["a", 21]]));
    let (rows, ..) = asked_by(&mut p, &["Prod[Name]"], false);
    assert_eq!(rows, json!([["a"]]));
}

/// How the note `note` says the table `t` was read.
fn path_of(note: &Value, t: &str) -> String {
    let tables = note["tables"].as_array().cloned().unwrap_or_default();
    let of = tables.iter().find(|x| x["table"] == t);
    of.and_then(|x| x["path"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// What cannot be written whole is not sent as groups: the rows are asked for, and filtered here.
#[test]
fn a_role_not_written_whole_is_asked_for_rows() {
    let fake = Server::fake();
    for filter in [
        "Sales[Qty] + Sales[Prod] = 5",
        "LEN(Sales[Tag]) = Sales[Prod]",
        "Sales[Weight] * 2 = 5",
        "Sales[Qty] = MAX(Sales[Qty])",
    ] {
        let mut d = sales();
        d.0.roles = vec![vec![("Sales", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        let (_, asked, note) = asked_by(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"], false);
        assert_eq!(path_of(&note, "Sales"), "rows", "{filter}: {note:#}");
        assert!(
            asked.iter().all(|(q, _)| !q.contains("SUM(")),
            "{filter}: {asked:#?}"
        );
    }
}

/// A condition on a measure is asked for as the measure by key, and one on two texts of a row as the pairs of them: the
/// visual has its groups, with the figures of the rows imported, those of the sales of no known product among them.
#[test]
fn a_role_on_a_measure_or_on_two_texts_asks_for_groups() {
    let fake = Server::fake();
    for (filter, way) in [
        ("[Units] > 4", "aggregate"),
        ("[Units] <= 7", "aggregate"),
        ("NOT [Units] >= 7 && Prod[Name] <> \"b\"", "aggregate"),
        ("ISBLANK([Units]) || Prod[Id] = 1", "aggregate"),
        ("8 < [Units]", "aggregate"),
        ("[Units] > 1000", "aggregate"),
        ("Prod[Name] = Prod[Cat]", "aggregate"),
        ("Prod[Name] <> Prod[Cat]", "aggregate"),
        ("NOT Prod[Name] < Prod[Cat]", "aggregate"),
        ("Prod[Name] == Prod[Cat]", "aggregate"),
        // (more than a measure: what a function, a sum or a CALCULATE makes of it)
        ("[Units] * 2 > 8", "aggregate"),
        ("([Units] + 1) * 2 > 10", "aggregate"),
        ("([Units]) > 4", "aggregate"),
        ("COALESCE([Units], 0) < 5", "aggregate"),
        ("ROUND([Units] / 3, 0) >= 2", "aggregate"),
        ("[Units] IN {4, 5, 11}", "aggregate"),
        ("IF([Units] > 4, TRUE(), FALSE())", "aggregate"),
        ("SUMX(VALUES(Cal[Year]), [Units]) > 4", "aggregate"),
        ("CALCULATE([Units], Sales[Tag] = \"x\") > 4", "aggregate"),
        ("CALCULATE(SUM(Sales[Qty]), ALL(Prod[Name])) > 4", "aggregate"),
        ("[Units] > Prod[Id] + 1", "aggregate"),
        // (by the key alone the other products' sales would count, or the row's other columns would not)
        ("CALCULATE([Units], ALL(Prod[Id])) > 4", "rows"),
        ("CALCULATE([Units], ALLEXCEPT(Prod, Prod[Id])) > 4", "rows"),
        ("IF(ISFILTERED(Prod[Name]), [Units]) > 4", "rows"),
        // (the last digit of a sum of doubles, after which something jumps)
        ("ROUND(CALCULATE(SUM(Sales[Weight])), 0) > 1", "rows"),
    ] {
        let mut d = sales();
        for (id, name, cat) in [(4, "A ", "a"), (5, "k", "K"), (6, "zed", "k")] {
            d.row(
                "Prod",
                &[
                    ("Id", CellValue::Int(id)),
                    ("Name", text(name)),
                    ("Cat", text(cat)),
                ],
            );
            d.row(
                "Sales",
                &[
                    ("Prod", CellValue::Int(id)),
                    ("Tag", text("x")),
                    ("Qty", CellValue::Int(id)),
                ],
            );
        }
        d.0.roles = vec![vec![("Prod", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        for fields in [
            &["Prod[Name]", "Sum(Sales[Qty])"][..],
            &["Sales[Tag]", "Sum(Sales[Qty])"],
        ] {
            let (_, asked, note) = asked_by(&mut p, fields, false);
            assert_eq!(path_of(&note, "Sales"), way, "{filter} {fields:?}: {note:#}");
            let rows = of(&asked, "Sales")
                .into_iter()
                .find(|(q, _)| !q.contains(" GROUP BY "));
            assert!(way == "rows" || rows.is_none(), "{filter} {fields:?}: {rows:?}");
        }
    }
}

/// Two texts of a row that no key names are compared by the pairs of them that the source holds, as DAX compares them: whatever
/// the case, a blank equal to an empty text.
#[test]
fn a_role_on_two_texts_of_the_rows_asks_for_groups() {
    let fake = Server::fake();
    for filter in [
        "Team[Tag] = Team[Squad]",
        "Team[Tag] <> Team[Squad]",
        "NOT Team[Tag] <= Team[Squad]",
        "Team[Tag] == Team[Squad] || Team[Size] = 32",
    ] {
        let mut d = sales();
        for (i, (tag, squad)) in [
            (Some("East"), Some("EAST ")),
            (Some("a"), Some("b")),
            (Some("b"), Some("a")),
            (None, Some("x")),
            (None, None),
            (Some("x"), None),
            (Some("x"), Some("X")),
        ]
        .into_iter()
        .enumerate()
        {
            let mut row = vec![("Size", CellValue::Int(1 << i))];
            row.extend(tag.map(|t| ("Tag", text(t))));
            row.extend(squad.map(|t| ("Squad", text(t))));
            d.row("Team", &row);
        }
        d.0.roles = vec![vec![("Team", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        let (_, asked, note) = asked_by(&mut p, &["Team[Tag]", "Sum(Team[Size])"], false);
        assert_eq!(path_of(&note, "Team"), "aggregate", "{filter}: {note:#}");
        let rows = of(&asked, "Team")
            .into_iter()
            .find(|(q, _)| !q.contains(" GROUP BY "));
        assert!(rows.is_none(), "{filter}: {rows:?}");
    }
}

/// What is no number is equal to none, nor over nor under one: a role that compares it leaves its rows out of a live table as
/// it does of an imported one.
#[test]
fn a_role_keeps_no_row_of_what_is_no_number() {
    let fake = Server::fake();
    for filter in [
        "Sales[Weight] >= 1",
        "Sales[Weight] <= 3",
        "Sales[Weight] = 5",
        "Sales[Weight] > 2",
    ] {
        let mut d = sales();
        let odd = [
            ("Prod", CellValue::Int(1)),
            ("Tag", text("x")),
            ("Qty", CellValue::Int(1_000)),
            ("Weight", CellValue::Real(f64::NAN)),
        ];
        d.row("Sales", &odd);
        d.0.roles = vec![vec![("Sales", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        for rows in [false, true] {
            let (shown, ..) = asked_by(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"], rows);
            assert!(!shown.to_string().contains("100"), "{filter}: {shown}");
        }
    }
}

/// The statements that read rows of table `t` (one for no row asks the types of its columns).
fn of<'q>(asked: &'q [(String, usize)], t: &str) -> Vec<&'q (String, usize)> {
    let from = format!("\"public\".\"{t}\"");
    (asked.iter())
        .filter(|(q, _)| q.contains(&from) && !q.ends_with("LIMIT 0"))
        .collect()
}

/// The filter of the sales reaches the grades through the products, which are imported: the sales were read whole to know which
/// grades it keeps, before their own condition was asked.
#[test]
fn a_filter_on_its_way_through_an_imported_table_reads_its_own_table_with_its_condition() {
    let fake = Server::fake();
    let mut d = sales();
    for (id, grade) in [(1, 1), (2, 3)] {
        let cells = [("Id", CellValue::Int(id)), ("Grade", CellValue::Int(grade))];
        d.row("Info", &cells);
    }
    (d.0.both, d.0.secured_both) = (true, true);
    d.0.roles = vec![vec![("Info", "Info[Grade] = 1"), ("Sales", "Sales[Qty] > 4")]];
    let typed = Typed {
        schema: "public".into(),
        days: true,
        narrow: false,
        collation: 0,
        other: false,
        odd: false,
        apart: false,
        most: 1_000,
        modes: vec![("Prod", "import")],
    };
    let mut p = Pair::new(&fake, typed, &d.0);
    p.view(&d.0, true);
    let (rows, asked, _) = asked_for(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"]);
    assert_eq!(rows, json!([["a", 17]]));
    for (q, n) in of(&asked, "Sales") {
        assert!(*n == 0 || q.contains(" WHERE "), "{q}: {n} rows");
    }
}

/// Eight sales: every kind of value a filter reads, and what a source holds in place of a blank.
fn sales() -> Few {
    let mut d = few_sales();
    for (day, prod, tag, qty, weight) in [
        (44_180.0, 3, "EAST ", 0, 2.5),
        (44_180.0, 1, "east", 12, 2.75),
        (44_562.0, 9, "Éast", -3, 0.0),
        (44_562.0, 1, "north\u{ad}east", 5, 9.0),
    ] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Prod", CellValue::Int(prod)),
                ("Tag", text(tag)),
                ("Qty", CellValue::Int(qty)),
                ("Weight", CellValue::Real(weight)),
                ("Paid", CellValue::Bool(qty > 0)),
            ],
        );
    }
    let lone = [("Prod", CellValue::Int(2)), ("Weight", CellValue::Real(f64::NAN))];
    d.row("Sales", &lone);
    d
}

/// Each filter a source can be asked: the condition its statement holds, and the most rows that come back.
#[test]
fn the_condition_of_a_role_goes_with_the_question() {
    let fake = Server::fake();
    for (filter, holds, most) in [
        ("Sales[Qty] = 12", "\"Qty\" = 12", 1),
        // a blank is 0 for DAX
        ("Sales[Qty] = 0", "\"Qty\" IS NULL", 2),
        ("Sales[Qty] < 1 && Sales[Qty] <> BLANK()", "\"Qty\" < 1", 2),
        ("NOT (Sales[Qty] >= 5)", "\"Qty\" < 5", 5),
        ("Sales[Qty] IN {4, 7}", "\"Qty\" IN (4, 7)", 2),
        ("NOT Sales[Qty] IN {4, 7}", "\"Qty\" <> 4", 6),
        // (a blank is not in a list that holds 0)
        ("NOT Sales[Qty] IN {0, 4}", "\"Qty\" <> 0", 6),
        (
            "Sales[Prod] = LOOKUPVALUE(Prod[Id], Prod[Name], \"b\")",
            "\"Prod\" = 2",
            3,
        ),
        ("ISBLANK(Sales[Qty])", "\"Qty\" IS NULL", 1),
        ("Sales[Qty] > 6.5 || Sales[Paid]", "\"Qty\" > 6", 3),
        // the last digits of a double are not sent: the numbers around it
        ("Sales[Weight] = 2.5", "\"Weight\" > 2", 3),
        // (what is no number, the ninth sale, equals any)
        ("Sales[Weight] >= 5", "\"Weight\" > 4", 3),
        ("Sales[Tag] = \"East\"", "IN ('EAST')", 4),
        ("Sales[Tag] <> \"x\"", "<> 'x'", 8),
        ("Sales[Qty] < Sales[Prod]", "\"Qty\" < \"Prod\"", 4),
        ("Sales[Date] = DATE(2020, 12, 15)", "make_date(2020, 12, 15)", 3),
        ("YEAR(TODAY()) > 2000 && Sales[Qty] = 7", "\"Qty\" = 7", 1),
        (
            "VAR least = 5 RETURN IF(Sales[Paid], Sales[Qty] > least, Sales[Qty] = 7)",
            "\"Paid\"",
            2,
        ),
        (
            "SWITCH(Sales[Prod], 1, Sales[Qty] > 4, 2, TRUE())",
            "\"Prod\" = 2",
            5,
        ),
        (
            "Sales[Tag] = LOOKUPVALUE(Team[Squad], Team[Tag], \"me\")",
            "IN ('Y')",
            3,
        ),
        ("RELATED(Prod[Name]) = \"a\"", "\"Prod\" IN (1)", 3),
        // a function, an order: the values they hold for
        ("LEFT(Sales[Tag], 1) = \"e\"", "IN ('EAST ', 'east')", 2),
        ("PATHCONTAINS(Sales[Tag], \"Y\")", "IN ('y')", 1),
        ("Sales[Tag] > \"w\"", "IN (", 3),
        // the caller's own row, found first
        (
            "Sales[Prod] = LOOKUPVALUE(Sales[Prod], Sales[Qty], 12)",
            "\"Prod\" = 1",
            3,
        ),
        (
            "Sales[Qty] > LOOKUPVALUE(Sales[Qty], Sales[Tag], \"x\")",
            "\"Qty\" > 4",
            4,
        ),
        // the part that cannot be written is applied here
        (
            "Sales[Qty] > 4 && LEN(Sales[Tag]) = Sales[Prod]",
            "\"Qty\" > 4",
            4,
        ),
        ("FALSE()", "IS NULL AND", 0),
    ] {
        let mut d = sales();
        d.row("Team", &[("Tag", text("me")), ("Squad", text("y"))]);
        d.0.roles = vec![vec![("Sales", filter)]];
        let mut p = over(&fake, &d.0);
        p.view(&d.0, true);
        let (_, asked, note) = asked_for(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
        let statements = of(&asked, "Sales");
        assert!(!statements.is_empty(), "{filter}");
        for (q, _) in &statements {
            // (whether the products have a blank row, which a look among them reads, takes the keys of the sales; and a function
            // is judged on the values the source holds)
            let keys = values_alone(q);
            assert!(keys || q.contains(" WHERE "), "{filter}: {asked:#?}\n{note}");
        }
        // (the keys of the rows left out, by the contrary of the condition)
        let own = filter.contains("LOOKUPVALUE(Sales");
        let looks = |q: &str| own && q.starts_with("SELECT \"Prod\", \"Qty\" FROM");
        let looks = |q: &str| looks(q) || own && q.starts_with("SELECT \"Qty\", \"Tag\" FROM");
        let rows: Vec<_> = (statements.iter())
            .filter(|(q, _)| !q.contains(" GROUP BY ") && !looks(q))
            .collect();
        assert_eq!(rows.len(), 1, "{filter}: {statements:#?}");
        assert!(rows[0].0.contains(holds), "{filter}: {}", rows[0].0);
        assert!(rows[0].1 <= most, "{filter}: {} rows by {}", rows[0].1, rows[0].0);
        let here = note["tables"][0]["role_filters_kept_here"].to_string();
        assert_eq!(
            here.contains("LEN(Sales[Tag]) = Sales[Prod]"),
            filter.contains("LEN"),
            "{note}"
        );
    }
}

/// A role on a dimension: the facts are asked by the keys it keeps, and those of what it hides are not taken for keys
/// without a product.
#[test]
fn the_facts_are_asked_by_the_keys_a_role_keeps() {
    let fake = Server::fake();
    let mut d = sales();
    d.0.roles = vec![vec![("Prod", "Prod[Name] = \"a\"")]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (rows, asked, _) = asked_for(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"]);
    assert_eq!(rows, json!([["a", 21]]));
    assert!(
        of(&asked, "Sales")
            .iter()
            .any(|(q, n)| q.contains("\"Prod\" IN (1)") && *n == 3),
        "{asked:#?}"
    );
    assert!(
        of(&asked, "Prod").iter().all(|(q, _)| q.contains(" WHERE ")),
        "{asked:#?}"
    );
    // one that keeps the blank product: the sales of no known product with it, not those of a hidden one
    d.0.roles = vec![vec![("Prod", "Prod[Name] <> \"a\"")]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (rows, asked, _) = asked_for(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"]);
    assert_eq!(rows, json!([[null, -3], ["b", 8], ["never sold", 0]]));
    assert!(
        of(&asked, "Sales")
            .iter()
            .any(|(q, _)| q.contains("CASE WHEN \"Prod\" IN (1) THEN 0")),
        "{asked:#?}"
    );
}

/// Thousands of keys far apart are all named, those left out as those kept, however deep a condition may be written.
#[test]
fn many_keys_far_apart_are_named() {
    let fake = Server::fake();
    let mut d = Few::new();
    for id in 0..2_600 {
        let name = text(if id % 2 == 0 { "even" } else { "odd" });
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", name)]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(id)), ("Qty", CellValue::Int(1))],
        );
    }
    for filter in ["Prod[Name] = \"odd\"", "Prod[Name] <> \"even\""] {
        d.0.roles = vec![vec![("Prod", filter)]];
        let mut p = over(&fake, &d.0);
        p.typed.most = 10_000;
        p.view(&d.0, true);
        let (rows, asked, _) = asked_for(&mut p, &["Prod[Name]", "Sum(Sales[Qty])"]);
        assert_eq!(rows, json!([["odd", 1_300]]), "{filter}");
        let of_sales = of(&asked, "Sales");
        let most = of_sales
            .iter()
            .filter(|(q, _)| !q.contains("GROUP BY"))
            .map(|(_, n)| *n)
            .max();
        assert_eq!(most, Some(1_300), "{filter}");
    }
}

/// A value looked up in a table the rows filter, the relationship going both ways, is that of the row's own related rows and
/// not one for every row: two products of one name gave the other value to all, and the source was asked for its rows alone.
#[test]
fn a_value_looked_up_in_a_related_table_is_the_rows_own() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row("Prod", &[("Id", CellValue::Int(4)), ("Name", text("b"))]);
    d.0.both = true;
    d.0.roles = vec![vec![(
        "Sales",
        "Sales[Prod] = LOOKUPVALUE(Prod[Id], Prod[Name], \"b\", 99)",
    )]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (rows, ..) = asked_for(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
    assert_eq!(rows, json!([["y", 7], ["z", 1]]));
}

/// Two roles keep what one of them does; a role that leaves the table open, all of it.
#[test]
fn several_roles_ask_for_what_one_of_them_keeps() {
    let fake = Server::fake();
    let mut d = sales();
    d.0.roles = vec![
        vec![("Sales", "Sales[Qty] = 12")],
        vec![("Sales", "Sales[Qty] = 4")],
    ];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (rows, asked, _) = asked_for(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
    assert_eq!(rows, json!([["east", 12], ["x", 4]]));
    assert!(
        of(&asked, "Sales")
            .iter()
            .any(|(q, n)| q.contains(" OR ") && *n == 2),
        "{asked:#?}"
    );
    d.0.roles = vec![
        vec![("Sales", "Sales[Qty] = 12")],
        vec![("Stock", "Stock[Level] = 4")],
    ];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let (_, asked, note) = asked_for(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
    assert!(
        of(&asked, "Sales").iter().all(|(q, _)| !q.contains(" WHERE ")),
        "{asked:#?}"
    );
    let why = "a role held leaves this table open";
    assert_eq!(note["tables"][0]["role_filters_kept_here"], json!([why]));
}

/// What a caller gives of itself is a value in the source's language, whatever it holds; and callers that are kept
/// other rows at the same places share nothing.
#[test]
fn what_a_reader_gives_is_a_value() {
    let fake = Server::fake();
    let hostile = [
        "x' OR '1'='1",
        "x'; DROP TABLE \"Sales\"; --",
        "x\\' OR 1=1 --",
        "\") or true or List.Contains({\"",
        "#(cr)#(lf)\"",
        "%",
        "é' OR ''='",
        "\u{0}x",
        "y",
        "z",
    ];
    let mut d = few_sales();
    for t in hostile {
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(1)),
                ("Tag", text(t)),
                ("Qty", CellValue::Int(100)),
            ],
        );
    }
    for filter in ["Sales[Tag] = USERPRINCIPALNAME()", "Sales[Tag] IN {USERNAME()}"] {
        d.0.roles = vec![vec![("Sales", filter)]];
        let mut p = over(&fake, &d.0);
        // (a name that holds a character no model stores equals its text without it, over a source only: G548)
        let named = hostile.iter().filter(|t| !t.contains('\0'));
        for who in named.chain(&["nobody' OR ''='", ""]) {
            for s in [&mut p.dq, &mut p.imported] {
                let view = json!({"action": "view_as", "roles": [ROLES[0]], "user": who});
                run(s, "view.interact", view);
            }
            let (_, asked, _) = asked_for(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
            for (q, n) in of(&asked, "Sales") {
                assert!(q.contains(" WHERE ") || q.contains("CASE WHEN"), "{who:?}: {q}");
                assert!(q.contains("CASE WHEN") || *n <= 4, "{who:?}: {n} rows by {q}");
            }
        }
    }
}

/// The same of the text a server gives of its reader, one after the other under the same roles and user name: each is told
/// its own rows, though those of two of them stand at the same place of what the source sent.
#[test]
fn the_text_a_server_gives_of_its_reader_is_a_value() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.0.roles = vec![vec![("Sales", "Sales[Tag] = CUSTOMDATA()")]];
    let mut p = over(&fake, &d.0);
    for (who, want) in [
        ("x", json!([["x", 4]])),
        ("Y ", json!([])),
        ("y", json!([["y", 7]])),
        ("z", json!([["z", 1]])),
        ("x' OR ''='", json!([])),
        ("\0", json!([])),
        ("x", json!([["x", 4]])),
    ] {
        let _scope = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
            roles: vec![ROLES[0].into()],
            user: "portal".into(),
            custom_data: Some(who.into()),
        }));
        let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"q\", SUM(Sales[Qty]))";
        fake.fake.as_ref().unwrap().asked();
        let got = run(&mut p.dq, "dax.evaluate", json!({"query": q}));
        let rows: Vec<Value> = (got["results"][0]["rows"].as_array().unwrap().iter())
            .map(|r| json!([r["Sales[Tag]"], r["[q]"]]))
            .collect();
        assert_eq!(json!(rows), want, "{who:?}");
        // (a reader is not told what the source was asked)
        assert!(!got.to_string().contains("SELECT"), "{got}");
        let asked = fake.fake.as_ref().unwrap().asked();
        // (but for the columns, and for the different texts that say which are the reader's)
        let plain = |q: &str| q.ends_with("LIMIT 0") || values_alone(q);
        let asked = of(&asked, "Sales");
        let kept = |(q, _): &&(String, usize)| plain(q) || q.contains(" WHERE ");
        assert!(asked.iter().all(kept), "{asked:#?}");
    }
}

/// A server's readers, one after the other under one role that reads their name: each is given their own groups, and told neither
/// the statements, which name what the role keeps and leaves out, nor why rows were read.
#[test]
fn a_reader_of_a_server_is_given_groups_and_told_no_statement() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.0.roles = vec![vec![("Sales", "Sales[Tag] = USERPRINCIPALNAME()")]];
    let mut p = over(&fake, &d.0);
    p.dq.direct_query.sent = true;
    let allow = json!({"allow_connectors": [p.v.connector]});
    run(&mut p.dq, "view.set_direct_query", allow);
    let fields = [
        json!({"role": "Values", "field": "Prod[Name]"}),
        json!({"role": "Values", "field": "Sum(Sales[Qty])"}),
    ];
    let add = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    let visual = run(&mut p.dq, "visual.add", add)["visual"].clone();
    let top = json!({"page": "Main", "visual": visual, "field": "Prod[Name]", "top": 2, "by": "[Units]", "direction": "top"});
    run(&mut p.dq, "visual.filter", top);
    for (who, want) in [
        ("x", json!([["a", 4]])),
        ("y", json!([["b", 7]])),
        ("nobody", json!([])),
        ("x", json!([["a", 4]])),
    ] {
        let _scope = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
            roles: vec![ROLES[0].into()],
            user: who.into(),
            custom_data: None,
        }));
        fake.fake.as_ref().unwrap().asked();
        let got = run(
            &mut p.dq,
            "visual.rows",
            json!({"page": "Main", "visual": visual, "limit": 10}),
        );
        let got = got["data"].clone();
        assert_eq!(got["rows"], want, "{who}: {got}");
        let note = got["direct_query"].as_object().cloned().unwrap_or_default();
        assert!(!got.to_string().contains("SELECT"), "{who}: {got}");
        let told = ["top_n", "rows_because"].iter().any(|k| note.contains_key(*k));
        assert!(!told, "{who}: {got}");
        let asked = fake.fake.as_ref().unwrap().asked();
        for (q, _) in of(&asked, "Sales") {
            assert!(q.contains(" GROUP BY "), "{who}: {q}");
        }
    }
}

/// Two readers of a server whose role reads their name and keeps them the same rows: the second is given what the source answered
/// the first, before any row was read; one who is kept others asks for their own.
#[test]
fn readers_the_source_is_asked_the_same_for_share_its_answer() {
    let fake = Server::fake();
    let mut d = few_sales();
    let filter = "Sales[Tag] = IF(USERPRINCIPALNAME() IN {\"ana\", \"bob\"}, \"x\", \"y\")";
    d.0.roles = vec![vec![("Sales", filter)]];
    let mut p = over(&fake, &d.0);
    p.dq.direct_query.sent = true;
    run(
        &mut p.dq,
        "view.set_direct_query",
        json!({"allow_connectors": [p.v.connector]}),
    );
    let fields = [
        json!({"role": "Values", "field": "Prod[Name]"}),
        json!({"role": "Values", "field": "Sum(Sales[Qty])"}),
    ];
    let add = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    let visual = run(&mut p.dq, "visual.add", add)["visual"].clone();
    for (who, want, asks) in [
        ("ana", json!([["a", 4]]), true),
        ("bob", json!([["a", 4]]), false),
        ("eve", json!([["b", 7]]), true),
        ("ana", json!([["a", 4]]), false),
    ] {
        let _scope = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
            roles: vec![ROLES[0].into()],
            user: who.into(),
            custom_data: None,
        }));
        fake.fake.as_ref().unwrap().asked();
        let ask = json!({"page": "Main", "visual": visual, "limit": 10});
        let got = run(&mut p.dq, "visual.rows", ask);
        assert_eq!(got["data"]["rows"], want, "{who}: {got}");
        let asked = fake.fake.as_ref().unwrap().asked();
        let sums = asked.iter().any(|(q, _)| q.contains("SUM("));
        assert_eq!(sums, asks, "{who}: {asked:#?}");
    }
}

/// Whether the products have a blank row, for a measure that has a value for each of them: the source is asked for one sale
/// without a product, not for the products of every sale.
#[test]
fn a_blank_row_is_told_by_one_row() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.0.roles = vec![vec![("Prod", "Prod[Name] = \"a\"")]];
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    for s in [&mut p.dq, &mut p.imported] {
        let add = json!({"table": "Sales", "name": "Every", "expression": "SUM(Sales[Qty]) + 0"});
        run(s, "measure.add", add);
    }
    let (_, asked, note) = asked_by(&mut p, &["Prod[Name]", "[Every]"], false);
    assert_eq!(path_of(&note, "Sales"), "aggregate", "{note:#}");
    let of_sales = of(&asked, "Sales");
    assert!(of_sales.iter().any(|(q, _)| q.ends_with("LIMIT 1")), "{asked:#?}");
    let every_key = |q: &str| values_alone(q) && !q.contains(" WHERE ");
    assert!(!of_sales.iter().any(|(q, _)| every_key(q)), "{asked:#?}");
}

/// Decimal numbers, doubles and moments compared to their last digit by a real source, which then gives groups: the fake one
/// holds no moment.
#[test]
fn a_real_source_is_asked_for_groups_by_decimals_and_moments() {
    for v in servers() {
        if !["postgresql", "mysql", "sqlserver"].contains(&v.connector) {
            continue;
        }
        for (filter, groups) in [
            ("Sales[Weight] < 2.75", true),
            ("Sales[Weight] >= 0.1", true),
            ("Sales[Amount] <> 0.1", true),
            ("Sales[Date] >= DATE(2021, 1, 1)", true),
            ("Sales[Date] = DATE(2020, 12, 15)", true),
            ("NOT Sales[Date] = DATE(2020, 12, 15)", true),
            // two exact decimals of a row, each of four decimals at most
            ("Sales[Amount] > Sales[Qty]", true),
            ("NOT Sales[Amount] = Sales[Prod]", true),
            ("Sales[Amount] <= Sales[Prod]", true),
            // (a moment so near midnight that a model may round it there)
            ("Sales[Date] < DATE(2021, 1, 3)", false),
        ] {
            let mut d = sales();
            for t in d.0.tables.iter_mut().filter(|t| t.name == "Sales") {
                for c in &mut t.columns {
                    for (i, x) in c.values.iter_mut().enumerate() {
                        match (c.name, &*x) {
                            // (equal to the quantity or to the product, a ten-thousandth from it, nothing)
                            ("Amount", _) => {
                                let units = [40_000, 70_001, 9_999, 0, 10_000, 90_000];
                                *x = units.get(i).map_or(CellValue::Null, |n| CellValue::Decimal(*n));
                            }
                            (_, CellValue::Real(y)) if y.is_nan() && !v.holds_nan() => *x = CellValue::Null,
                            _ => {}
                        }
                    }
                }
            }
            d.0.roles = vec![vec![("Sales", filter)]];
            let typed = Typed {
                schema: format!("near_{}", std::process::id()),
                days: false,
                narrow: false,
                collation: 0,
                other: false,
                odd: false,
                apart: true,
                most: 1_000,
                modes: Vec::new(),
            };
            let mut p = Pair::new(&v, typed.clone(), &d.0);
            if !groups {
                if v.connector != "postgresql" {
                    typed.drop(&v, &d.0);
                    continue;
                }
                let near = "\"Date\" = timestamp '2021-01-02 23:59:59.9999'";
                v.send(&format!(
                    "UPDATE {}.\"Sales\" SET {near} WHERE \"Qty\" = 12;",
                    typed.schema
                ));
                p.read();
            }
            p.view(&d.0, true);
            let got = ask_beside(&mut p, &["Sales[Tag]", "Sum(Sales[Qty])"]);
            let way = if groups { "aggregate" } else { "rows" };
            assert_eq!(path_of(&got, "Sales"), way, "{} {filter}: {got:#}", v.connector);
            typed.drop(&v, &d.0);
        }
    }
}

/// How the visual of `fields` was read, its rows the same as over the rows imported.
fn ask_beside(p: &mut Pair<'_>, fields: &[&str]) -> Value {
    let list: Vec<Value> = (fields.iter())
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let q = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then: Vec::new(),
        what: format!("{fields:?}"),
    });
    p.dq.direct_query.rows_only = false;
    let (got, want) = (q.answer(&mut p.dq).unwrap(), q.answer(&mut p.imported).unwrap());
    let any_case = |v: &Value| v["rows"].to_string().to_lowercase();
    assert_eq!(any_case(&got), any_case(&want), "{got:#}");
    got["direct_query"].clone()
}

/// Filters drawn over the columns of the model, by table; `plain`: of those a source may be told whole.
fn drawn(r: &mut Rng, plain: bool) -> Vec<Vec<(&'static str, &'static str)>> {
    let leaves: &[(&str, &[&str])] = &[
        (
            "Sales",
            &[
                "Sales[Qty] > 1",
                "Sales[Qty] <= 2.5",
                "Sales[Qty] = 0",
                "Sales[Qty] <> 3",
                "Sales[Qty] == 0",
                "Sales[Tag] = \"ab\"",
                "Sales[Tag] = \"strasse\"",
                "Sales[Tag] = \"É\"",
                "Sales[Tag] <> \"x\"",
                "Sales[Tag] = \"\"",
                "Sales[Tag] == BLANK()",
                "Sales[Tag] IN {\"X\", \"fi\", BLANK()}",
                "Sales[Tag] < \"b\"",
                "LEN(Sales[Tag]) > 1",
                "LEFT(Sales[Tag], 1) = \"a\"",
                "CONTAINSSTRING(Sales[Tag], \"b\")",
                "MOD(Sales[Qty], 2) = 1",
                "MONTH(Sales[Date]) <> 3",
                "Sales[Weight] > 0.5",
                "Sales[Weight] <= 1.25",
                "Sales[Amount] = 0.1",
                "Sales[Paid]",
                "Sales[Paid] = FALSE()",
                "Sales[Paid] == FALSE()",
                "Sales[Amount] = 1.5",
                "Sales[Amount] >= 2",
                "Sales[Amount] < 0",
                "Sales[Weight] = 1",
                "Sales[Weight] <= 3",
                "Sales[Weight] <> 0",
                "ISBLANK(Sales[Prod])",
                "Sales[Prod] IN {0, 3, 9}",
                "Sales[Date] >= DATE(2021, 1, 1)",
                "Sales[Date] = BLANK()",
                "Sales[Tag] = USERPRINCIPALNAME()",
                "RELATED(Prod[Name]) = \"ab\"",
                "RELATED(Prod[Price]) <> 1",
                "Sales[Prod] = LOOKUPVALUE(Prod[Id], Prod[Name], \"zz\", 3)",
                "Sales[Prod] IN SELECTCOLUMNS(FILTER(Prod, Prod[Name] = \"x\"), \"p\", Prod[Id])",
                "Sales[Qty] = MAX(Stock[Level])",
                "Sales[Prod] = LOOKUPVALUE(Sales[Prod], Sales[Qty], 3, Sales[Prod], 1, 2)",
                "Sales[Qty] >= LOOKUPVALUE(Sales[Qty], Sales[Tag], \"ab\", 1)",
                "SWITCH(TRUE(), Sales[Qty] > 3, Sales[Paid], Sales[Qty] < 1, TRUE())",
                "IF(Sales[Paid], Sales[Qty] > 1, Sales[Tag] <> \"ab\")",
                "Sales[Qty] = Sales[Prod]",
                "Sales[Qty] == Sales[Prod]",
                "NOT Sales[Qty] == Sales[Prod]",
                "Sales[Qty] <> Sales[Prod]",
                "NOT Sales[Prod] < Sales[Qty]",
                "Sales[Prod] >= Sales[Qty]",
                "Sales[Date] < Sales[Ship]",
                "NOT Sales[Date] = Sales[Ship]",
                "Sales[Weight] < Sales[Amount]",
                "Sales[Amount] > Sales[Qty]",
                "NOT Sales[Amount] = Sales[Prod]",
                "Sales[Prod] >= Sales[Amount]",
            ],
        ),
        (
            "Prod",
            &[
                "Prod[Name] = \"AB\"",
                "Prod[Name] <> \"x\"",
                "Prod[Id] > 10",
                "Prod[Id] IN {-6, -3, 0, 3}",
                "Prod[Price] > 0 || ISBLANK(Prod[Price])",
                "NOT ISBLANK(Prod[Cat])",
                "Prod[Size] >= 1",
                "Prod[Cat] = \"k0\"",
                "RELATED(Cat[Rank]) = 1",
                "PATHCONTAINS(Prod[Name], \"ab\")",
                "Prod[Id] <> 0",
                "Prod[Name] = Prod[Cat]",
                "NOT Prod[Name] = Prod[Cat]",
                "Prod[Cat] <= Prod[Name]",
                "[Units] > 3",
                "NOT [Units] >= 2",
                "ISBLANK([Units])",
                "[Units] * 2 - 1 > 4",
                "COALESCE([Units], 0) <= 3",
                "([Units] + [Lines]) / 2 >= 2",
                "ROUND([Amt], 0) > 1",
                "[Worth] > 2",
                "[Before] > 1",
                "[Units] > [Before]",
                "[Units] IN {1, 2, 3, 7}",
                "IF([Units] > 2, [Lines] < 3, TRUE())",
                "SUMX(VALUES(Cal[Year]), [Units]) > 3",
                "MAXX(VALUES(Sales[Tag]), [Units]) > 2",
                "AVERAGEX(VALUES(Cal[Month]), [Amt]) > 1",
                "CALCULATE([Units], Cal[Year] = 2021) > 1",
                "CALCULATE([Units], ALL(Prod[Name])) > 2",
                "CALCULATE([Units], ALL(Prod)) > 2",
                "CALCULATE([Units], ALL(Prod[Id])) > 2",
                "CALCULATE(DISTINCTCOUNT(Sales[Tag])) > 1",
                "DIVIDE([Units], CALCULATE([Units], ALL(Sales))) > 0.2",
                "[Units] > Prod[Id]",
            ],
        ),
        (
            "Cat",
            &[
                "[Units] + 1 > 4",
                "SUMX(VALUES(Prod[Name]), [Units]) > 4",
                "CALCULATE([Lines], Sales[Qty] > 1) >= 2",
                "Cat[Rank] <> 1",
                "Cat[Name] = \"x\"",
                "Cat[Rank] = 0",
                "Cat[Key] <> \"K0\"",
            ],
        ),
        (
            "Cal",
            &[
                "Cal[Month] <= 3",
                "Cal[Year] = 2021",
                "Cal[Date] < DATE(2021, 2, 1)",
                "NOT Cal[Month] = 1",
            ],
        ),
        ("Stock", &["Stock[Level] > 0", "Stock[Level] <> 1"]),
        (
            "Team",
            &["Team[Squad] <> \"ab\"", "Team[Squad] = \"x\"", "Team[Size] > 2"],
        ),
        ("Plans", &["Plans[Aim] > 20", "Plans[Month] = 2"]),
        ("Info", &["Info[Grade] >= 1", "Info[Grade] = 0"]),
    ];
    let roles = 1 + r.below(5) / 4;
    (0..roles)
        .map(|_| {
            let mut out: Vec<(&'static str, &'static str)> = Vec::new();
            for _ in 0..1 + r.below(3) {
                let (t, of) = *r.pick(leaves);
                let whole = |f: &&&str| {
                    let not = ["MAX(", "SELECTCOLUMNS"];
                    !plain || not.iter().all(|n| !f.contains(n))
                };
                let of: Vec<&str> = of.iter().filter(whole).copied().collect();
                let of = of.as_slice();
                let (a, b): (&str, &str) = (r.pick::<&str>(of), r.pick::<&str>(of));
                let f = match r.below(6) {
                    0 | 1 => a.to_string(),
                    2 => format!("{a} && {b}"),
                    3 => format!("{a} || {b}"),
                    4 => format!("NOT ({a} && {b})"),
                    _ => format!("VAR u = \"ab\" RETURN ({a}) && NOT ({b} || \"{}\" = u)", "no"),
                };
                if out.iter().all(|(x, _)| *x != t) {
                    out.push((t, String::leak(respelt(&f, false))));
                }
            }
            out
        })
        .collect()
}

/// Whether the filter `f` reads a measure, or calculates.
fn names_measure(f: &str) -> bool {
    let of = [
        "[Units]", "[Lines]", "[Amt]", "[Worth]", "[Before]", "[Buyers]", "[Mean]",
    ];
    f.contains("CALCULATE(") || of.iter().any(|m| f.contains(m))
}

/// A role on the products or their categories, its condition made of measures.
fn on_measures(r: &mut Rng, d: &mut Data) {
    // (relationships of the usual kind, for the measures to be grouped by the key)
    (d.many, d.both) = (None, false);
    let (table, key, other) = match r.chance(70) {
        true => ("Prod", "Prod[Id]", "Prod[Name]"),
        false => ("Cat", "Cat[Key]", "Cat[Name]"),
    };
    let side = |r: &mut Rng| {
        let m = *r.pick(&[
            "[Units]", "[Units]", "[Lines]", "[Amt]", "[Worth]", "[Before]", "[Buyers]", "[Mean]",
        ]);
        match r.below(15) {
            0..=2 => m.to_string(),
            3 => format!("({m} + [Lines]) * 2"),
            4 => format!("COALESCE({m}, {})", r.below(4)),
            5 => format!("DIVIDE({m}, [Lines])"),
            6 => format!("ROUND({m} / 2, 0)"),
            7 => format!("CALCULATE({m}, Cal[Year] = {})", 2020 + r.below(3)),
            8 | 13 => format!(
                "CALCULATE({m}, ALL({}))",
                r.pick(&[table, key, key, other, "Sales", "Cal"])
            ),
            9 => format!("CALCULATE(DISTINCTCOUNT(Sales[Tag]), {other} <> \"x\")"),
            10 => format!(
                "{}(VALUES({}), {m})",
                r.pick(&["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]),
                r.pick(&["Cal[Year]", "Cal[Month]", "Sales[Tag]", "Team[Tag]"])
            ),
            11 => format!("IF({m} > {}, [Units], [Lines])", r.below(6)),
            12 => format!(
                "CALCULATE(COUNTROWS(VALUES({other})), KEEPFILTERS(Sales[Qty] > {}))",
                r.below(4)
            ),
            _ => format!("MAXX(VALUES({key}), {m})"),
        }
    };
    let one = |r: &mut Rng| {
        let op = *r.pick(&[">", ">=", "<", "<=", "=", "<>", "=="]);
        let a = side(r);
        match r.below(8) {
            0 => format!("ISBLANK({a})"),
            1 => format!("{a} IN {{1, 2, 3, {}}}", r.below(20)),
            2 => format!("{a} {op} {}", side(r)),
            3 => format!("NOT {a} {op} {}", r.below(9)),
            4 if table == "Prod" => format!("{a} {op} Prod[Id]"),
            _ => format!("{a} {op} {}", r.below(9)),
        }
    };
    let f = match r.below(4) {
        0 => format!("{} && {}", one(r), one(r)),
        1 => format!("{} || {other} = \"ab\"", one(r)),
        _ => one(r),
    };
    d.roles = vec![vec![(table, &*String::leak(respelt(&f, false)))]];
}

/// Whether a statement asks for different values alone, no row and no figure with them.
fn values_alone(q: &str) -> bool {
    let computes = ["SUM(", "COUNT(", "MIN(", "MAX("].iter().any(|f| q.contains(f));
    q.contains(" GROUP BY ") && !computes
}

/// Models with drawn roles, one in three read as rows and the others asked for groups where they can be: the same answers
/// as over the rows imported, and no statement on a table a role restricts without a condition, but where the answer says why
/// (and, where groups are asked for, but for the different keys or texts alone that say what the condition is).
///
/// `plain`: visuals over tables that are all at the source, under filters that can mostly be written whole.
fn judged(servers: &[Server], start: u64, cases: u64, plain: bool) {
    let roles = &|r: &mut Rng, d: &mut Data| d.roles = drawn(r, plain);
    let asks = &|r: &mut Draw, k: u64| match k % 3 {
        0 if !plain => Asked::Query(query(r)),
        0 | 1 => Asked::Visual(visual(r)),
        _ => Asked::Visual(list(r)),
    };
    judged_under(servers, (start, cases), plain, (roles, asks));
}

/// What gives a model its roles, and the next question.
type Roles<'a> = (
    &'a dyn Fn(&mut Rng, &mut Data),
    &'a dyn Fn(&mut Draw, u64) -> Asked,
);

/// [`judged`], of the roles that `of_model` draws.
fn judged_under(servers: &[Server], (start, cases): (u64, u64), plain: bool, (of_model, next): Roles<'_>) {
    const EACH: u64 = 6;
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", start);
    for v in servers {
        let (mut failures, mut seen) = (Vec::<String>::new(), Seen::default());
        let (mut held, mut open, mut grouped, mut why) = (
            0usize,
            0usize,
            0usize,
            std::collections::BTreeMap::<String, usize>::new(),
        );
        for m in 0..cases.div_ceil(EACH) {
            let seed = start.wrapping_add(m);
            // (one in four with more keys than a statement names, one with none named)
            let _few = (m % 4 < 2).then(|| FewKeys::keys((m % 4) as usize * 2));
            let mut r = Rng(seed);
            let mut d = data(&mut r, true);
            at_the_limits(&mut r, &mut d, v);
            if v.fake.is_some() {
                each_column(&mut d, |_, _, _, values| {
                    for v in values {
                        if let CellValue::DateTime(x) = v {
                            *x = x.floor();
                        }
                    }
                });
            }
            one_spelling(&mut d);
            of_model(&mut r, &mut d);
            d.calc &= !plain;
            d.secured_both = d.both && r.chance(50) && d.roles.iter().flatten().all(|(t, _)| *t != "Prod");
            let mut typed = Typed::of(&mut r, format!("roles_{}_{seed}", std::process::id()));
            typed.most = 1_000_000;
            if plain {
                typed.apart = true;
                typed.modes.clear();
            }
            let mut p = Pair::new(v, typed.clone(), &d);
            p.view(&d, true);
            for s in [&mut p.dq, &mut p.imported] {
                let roles: Vec<_> = ROLES.iter().take(d.roles.len()).collect();
                run(
                    s,
                    "view.interact",
                    json!({"action": "view_as", "roles": roles, "user": "Ab"}),
                );
            }
            let _ = v.fake.as_ref().map(|f| f.asked());
            let mut r = Draw::of(r, &d);
            let rows = m % 3 == 0 && !plain;
            for k in 0..EACH {
                let q = next(&mut r, k).respelt(false);
                if let Some(e) = q.differs(&mut p, (k % 2 == 1, k % 4 > 1, rows, false), size(&d), &mut seen)
                {
                    failures.push(format!(
                        "seed {seed} number {k}: {:?}, modes {:?}, both ways {}: {}\n{e}",
                        d.roles,
                        typed.modes,
                        d.secured_both,
                        q.what()
                    ));
                    break;
                }
            }
            if let Some(fake) = &v.fake {
                let mut asked = fake.asked();
                asked.sort();
                asked.dedup();
                let told = p.dq.role_reads();
                p.dq.direct_query.rows_only = false;
                // (a table whose every row the roles keep, all the same)
                let whole = crate::preview::rls::groups::conditions(&p.dq).unwrap_or_default();
                let whole = |t: &str| whole.get(&t.to_lowercase()) == Some(&None);
                // (a measure is asked of every row, by key)
                let measured = d.roles.iter().flatten().any(|(_, f)| names_measure(f));
                for t in &d.tables {
                    let restricted = d.roles.iter().all(|r| r.iter().any(|(x, _)| *x == t.name));
                    let here = told
                        .iter()
                        .find(|(x, _)| x.eq_ignore_ascii_case(t.name))
                        .map(|(_, h)| h.clone());
                    for (q, _) in of(&asked, t.name) {
                        // (an import of the session beside, and a table not restricted by itself, are not judged)
                        if !restricted || typed.mode(t.name) != "directQuery" {
                            continue;
                        }
                        grouped += usize::from(q.contains(" WHERE ") && q.contains("SUM("));
                        // (and, whichever way, the values of a column that a filter reads by a function, to be judged here)
                        let judged = q.rsplit_once(" GROUP BY \"").is_some_and(|(_, c)| {
                            let of = |c: &str| format!("[{}]", c.trim_matches('"'));
                            let mut named = d.roles.iter().flatten();
                            named.any(|(_, f)| c.split(", ").all(|c| f.contains(&of(c))))
                        });
                        if values_alone(q) && (!rows || judged) || !rows && whole(t.name) {
                            continue;
                        }
                        if q.contains(" WHERE ") {
                            held += 1;
                        } else if !measured {
                            open += 1;
                            match &here {
                                Some(h) if !h.is_empty() => {
                                    h.iter().for_each(|h| *why.entry(h.clone()).or_default() += 1);
                                }
                                _ => failures.push(format!("seed {seed}: {:?}: {q}: {here:?}", d.roles)),
                            }
                        }
                    }
                }
            }
            typed.drop(v, &d);
            if failures.len() >= 3 {
                break;
            }
        }
        println!(
            "{}: {seen:#?}\n{held} statements with a condition ({grouped} of groups), {open} without: {why:#?}",
            v.connector
        );
        assert!(
            failures.is_empty(),
            "{} differ:\n{}",
            failures.len(),
            failures.join("\n\n")
        );
        assert!(seen.answered > seen.refused, "{seen:?}");
        assert!(
            v.fake.is_none() || held > open && (grouped > 0 || !plain),
            "{held} with a condition, {open} without"
        );
    }
}

/// The same of roles whose conditions are made of measures: by the key as by the whole row.
#[test]
fn drawn_measures_of_a_role_over_a_fake_source_keep_the_rows_of_its_tables_imported() {
    judged_under(
        &[Server::fake()],
        (0x1096_3001, 120),
        true,
        (&on_measures, &|r, _| grouped(r)),
    );
}

#[test]
fn drawn_measures_of_a_role_over_a_source_keep_the_rows_of_its_tables_imported() {
    judged_under(
        &servers(),
        (0x1096_4001, 120),
        true,
        (&on_measures, &|r, _| grouped(r)),
    );
}

#[test]
fn drawn_roles_over_a_fake_source_keep_the_rows_of_its_tables_imported() {
    judged(&[Server::fake()], 0x1116_0001, 240, false);
}

#[test]
fn drawn_roles_over_a_fake_source_ask_for_groups_that_answer_as_its_tables_imported() {
    judged(&[Server::fake()], 0x1152_0001, 240, true);
}

/// Models that the nightly run drew (G1486): one in them has a role that fails (`RELATED` through a relationship of two sources), and the
/// table read to judge it is told all the same.
#[test]
fn a_role_that_fails_tells_what_was_read_for_it() {
    judged(&[Server::fake()], 286_654_597, 30, false);
}

#[test]
fn drawn_roles_over_a_source_keep_the_rows_of_its_tables_imported() {
    judged(&servers(), 0x1116_A001, 120, false);
}

#[test]
fn drawn_roles_over_a_source_ask_for_groups_that_answer_as_its_tables_imported() {
    judged(&servers(), 0x1152_A001, 120, true);
}

/// Visuals stopped at a moment drawn within the time they take, one in two under roles: what is given all the same is
/// the whole answer, and the same session then answers as if it had not been stopped, with what it kept of the source.
fn stopped_at_any_moment(servers: &[Server], start: u64, cases: u64) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    const EACH: u64 = 6;
    const STOPS: u64 = 4;
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", cases), var("BICRAFT_FUZZ_SEED", start));
    for v in servers {
        let (mut cut, mut whole) = (0usize, 0usize);
        for m in 0..cases.div_ceil(EACH) {
            let seed = start.wrapping_add(m);
            let mut r = Rng(seed);
            let mut d = data(&mut r, true);
            at_the_limits(&mut r, &mut d, v);
            if v.fake.is_some() {
                each_column(&mut d, |_, _, _, values| {
                    for v in values {
                        if let CellValue::DateTime(x) = v {
                            *x = x.floor();
                        }
                    }
                });
            }
            one_spelling(&mut d);
            d.roles = drawn(&mut r, true);
            d.calc = false;
            d.secured_both = false;
            let mut typed = Typed::of(&mut r, format!("stops_{}_{seed}", std::process::id()));
            typed.most = 1_000_000;
            typed.apart = true;
            typed.modes.clear();
            let mut p = Pair::new(v, typed.clone(), &d);
            p.view(&d, m % 2 == 0);
            let mut r = Draw::of(r, &d);
            for k in 0..EACH {
                let q = match k % 3 {
                    0 => Asked::Visual(visual(&mut r)),
                    1 => of_rows(&mut r),
                    _ => Asked::Visual(list(&mut r)),
                };
                let (shown, own) = match q.respelt(false) {
                    Asked::Visual(v) => (v, Vec::new()),
                    Asked::Measured(v, own) => (v, own),
                    _ => continue,
                };
                let s = &mut p.dq;
                s.direct_query.counted = k % 2 == 0;
                for (name, p) in ADDED.iter().zip(&own) {
                    let add = json!({"table": "Sales", "name": name, "expression": p.text()});
                    run(s, "measure.add", add);
                }
                let visual = run(s, "visual.add", shown.add.clone())["visual"].clone();
                let took = shown.then.iter().all(|(id, p)| {
                    let mut p = p.clone();
                    (p["page"], p["visual"]) = (json!("Main"), visual.clone());
                    s.execute(id, &p).is_ok()
                });
                let ask = json!({"page": "Main", "visual": visual, "limit": 1_000});
                let rows = |s: &mut Session| s.execute("visual.rows", &ask).map(|v| v["data"].clone());
                fresh(s);
                let right = rows(s).ok().filter(|v| took && v["status"] == "ok");
                // (the time once the connections are made, as the questions stopped have it)
                fresh(s);
                let begun = Instant::now();
                let _ = rows(s);
                let time = begun.elapsed();
                for _ in 0..if right.is_some() { STOPS } else { 0 } {
                    fresh(s);
                    let after = time.mul_f64(r.below(1_000) as f64 / 1_000.0);
                    let flag = Arc::new(AtomicBool::new(false));
                    let raised = Arc::clone(&flag);
                    let raises = std::thread::spawn(move || {
                        std::thread::sleep(after);
                        raised.store(true, Ordering::SeqCst);
                    });
                    let begun = Instant::now();
                    let stopped = {
                        let _stop = crate::stop_with(flag);
                        rows(s)
                    };
                    let on = begun.elapsed().saturating_sub(after);
                    raises.join().unwrap();
                    assert!(
                        on < Duration::from_secs(5),
                        "seed {seed} number {k}: {on:?} after the stop"
                    );
                    let same = |got: &Value| {
                        let right = spelt(right.as_ref().unwrap());
                        let kept = |v: &Value| json!({"rows": v["rows"], "totals": v["totals"]});
                        close(&kept(&right), &kept(&spelt(got)), size(&d))
                    };
                    let told = format!(
                        "{}: seed {seed} number {k}, {:?}: {}",
                        v.connector, d.roles, shown.what
                    );
                    match stopped {
                        Ok(got) if got["status"] == "ok" => {
                            whole += 1;
                            assert!(
                                same(&got),
                                "cut after {after:?} of {time:?}, {told}\n{got}\n{right:?}"
                            );
                        }
                        _ => cut += 1,
                    }
                    let again = rows(s).unwrap();
                    assert!(
                        again["status"] == "ok" && same(&again),
                        "asked again, stopped after {after:?} of {time:?}, {told}\n{again}\n{right:?}"
                    );
                }
                run(s, "visual.remove", json!({"page": "Main", "visual": visual}));
                for (name, _) in ADDED.iter().zip(&own) {
                    run(s, "measure.remove", json!({"name": name, "force": true}));
                }
            }
            typed.drop(v, &d);
        }
        println!("{}: {cut} stopped, {whole} ended before", v.connector);
        assert!(cut > 0 && whole > 0, "{cut} stopped, {whole} ended before");
    }
}

#[test]
fn a_visual_of_a_fake_source_stopped_at_any_moment_answers_when_asked_again() {
    stopped_at_any_moment(&[Server::fake()], 0x1235_0001, 90);
}

#[test]
fn a_visual_of_a_source_stopped_at_any_moment_answers_when_asked_again() {
    stopped_at_any_moment(&servers(), 0x1235_1001, 90);
}
