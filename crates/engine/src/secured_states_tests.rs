//! The secured states (`preview_rls.rs`, G65): readers with different model roles each keep
//! their own state, so taking turns builds none again; a model or data change rebuilds them and
//! drops the stale ones; the least recently used goes beyond the cap (a count, and a share of
//! the memory budget), and the answers stay right after it went.

use serde_json::{Value, json};

use crate::Session;
use crate::call_scope::{ServedRoles, served_roles};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// `Sales(Region, Amount)`, 2,000 rows: East sums 10 per row (1,000 rows), West 1 per row (600),
/// North 100 per row (400). Roles East and West filter Sales on its region.
fn shop() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Roles"}));
    let rows: Vec<String> = (0..2000)
        .map(|i| match i % 5 {
            0 | 1 => "{\"East\", 10}".to_string(),
            2 | 3 if i % 10 < 8 => "{\"West\", 1}".to_string(),
            2 => "{\"East\", 10}".to_string(),
            _ => "{\"North\", 100}".to_string(),
        })
        .collect();
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": format!(
            "let Source = #table(type table [Region = text, Amount = Int64.Type], {{{}}}) in Source",
            rows.join(", ")
        )}),
    );
    for r in ["East", "West"] {
        run(&mut s, "role.add", json!({"name": r}));
        run(
            &mut s,
            "role.set_filter",
            json!({"role": r, "table": "Sales", "filter_expression": format!("Sales[Region] = \"{r}\"")}),
        );
    }
    s
}

/// The rows' amount and count as a reader with `role` (user `user`) sees them.
fn total(s: &mut Session, role: &str, user: &str) -> (i64, i64) {
    let _scope = served_roles(Some(ServedRoles {
        roles: vec![role.to_string()],
        user: user.to_string(),
        custom_data: None,
    }));
    let r = run(
        s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"a\", SUM(Sales[Amount]), \"n\", COUNTROWS(Sales))"}),
    );
    let row = r.pointer("/results/0/rows/0").cloned().unwrap_or(Value::Null);
    let num = |k: &str| {
        row.as_object()
            .and_then(|o| o.iter().find(|(name, _)| name.contains(k)))
            .and_then(|(_, v)| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or_else(|| panic!("{k} in {r}"))
    };
    (num("a"), num("n"))
}

/// (states kept, bytes, built, dropped to make room).
fn stats(s: &Session) -> (usize, usize, u64, u64) {
    s.preview.secured_stats()
}

/// The amounts and counts each role keeps (see [`shop`]).
fn expected(s: &mut Session) -> ((i64, i64), (i64, i64)) {
    let e = run(
        s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"a\", CALCULATE(SUM(Sales[Amount]), Sales[Region] = \"East\"), \"n\", CALCULATE(COUNTROWS(Sales), Sales[Region] = \"East\"), \"b\", CALCULATE(SUM(Sales[Amount]), Sales[Region] = \"West\"), \"m\", CALCULATE(COUNTROWS(Sales), Sales[Region] = \"West\"))"}),
    );
    let row = e.pointer("/results/0/rows/0").cloned().unwrap_or(Value::Null);
    let num = |k: &str| {
        row.as_object()
            .and_then(|o| o.iter().find(|(name, _)| name.contains(&format!("[{k}]"))))
            .and_then(|(_, v)| v.as_i64())
            .unwrap_or_else(|| panic!("{k} in {e}"))
    };
    ((num("a"), num("n")), (num("b"), num("m")))
}

#[test]
fn readers_with_two_roles_taking_turns_keep_their_states() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    assert_ne!(east, west);
    for _ in 0..3 {
        assert_eq!(total(&mut s, "East", "a@test"), east);
        assert_eq!(total(&mut s, "West", "b@test"), west);
    }
    let (states, bytes, builds, evictions) = stats(&s);
    // one build per role, never again however often they take turns
    assert_eq!(builds, 2);
    assert_eq!(states, 2);
    assert_eq!(evictions, 0);
    assert!(bytes > 0, "the filtered copies are counted");
}

/// How long a query took says how many rows its first run read, the hidden ones too: a reader held
/// to a server's roles is not told, whoever reads the whole data is.
#[test]
fn a_reader_is_not_told_how_long_its_rows_took() {
    let mut s = shop();
    let q = json!({"query": "EVALUATE ROW(\"a\", SUM(Sales[Amount]))", "detail": true});
    let timed = |v: &Value| v.to_string().contains("_ms\":") || v.to_string().contains("\"ms\":");
    let page = json!({"table": "Sales", "limit": 1});
    for (id, p) in [("dax.evaluate", &q), ("table.rows", &page)] {
        let open = run(&mut s, id, p.clone());
        assert!(timed(&open), "{open}");
    }
    let _scope = served_roles(Some(ServedRoles {
        roles: vec!["East".into()],
        user: "a@test".into(),
        custom_data: None,
    }));
    let held = run(&mut s, "dax.evaluate", q);
    assert!(!timed(&held), "{held}");
    let rows = run(&mut s, "table.rows", page);
    assert!(!timed(&rows), "{rows}");
    assert_eq!(held["detail"]["requests"][0]["table"], json!("Sales"), "{held}");
}

/// A caller's cap on the rows of a table counts those it sees: refused over the others, the refusal
/// would say how many there are.
#[test]
fn a_cap_on_the_rows_counts_the_readers_own() {
    let dir = crate::tempdir::TempDir::new("roles-cap");
    let path = dir.join("roles.pbix");
    run(&mut shop(), "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let _scope = served_roles(Some(ServedRoles {
        roles: vec!["West".into()],
        user: "a@test".into(),
        custom_data: None,
    }));
    let values = |most: usize| crate::preview::distinct_values(&s, "Sales", "Amount", most);
    assert_eq!(values(1_000), Ok(Some(vec![json!(1)])), "of 2,000 rows");
    assert!(values(10).is_err());
}

/// Roles nobody can be held to are told from the model alone; one whose filter fails on the data, when
/// its rows are looked for.
#[test]
fn roles_that_cannot_be_applied_are_told_before_any_visual() {
    let mut s = shop();
    run(&mut s, "role.add", json!({"name": "Fails"}));
    let p = json!({"role": "Fails", "table": "Sales", "filter_expression": "VALUE(Sales[Region]) = 1", "force": true});
    run(&mut s, "role.set_filter", p);
    // (no command writes a filter that does not parse; a file may hold one)
    let roles = &mut s.model.as_mut().unwrap().roles;
    let mut broken = roles.first().unwrap().clone();
    broken.name = "Broken".into();
    broken.table_permissions[0].filter_expression = Some("Sales[Region] = ".into());
    roles.push(broken);
    let named = |r: &str| s.roles_unusable(&[r.to_string()]);
    assert_eq!(named("East"), None);
    assert_eq!(named("Fails"), None);
    assert!(named("Ghost").is_some_and(|w| w.contains("Ghost")));
    assert!(named("Broken").is_some_and(|w| w.contains("Broken")));
    let asked = |r: &str| {
        let _scope = served_roles(Some(ServedRoles {
            roles: vec![r.into()],
            user: "a@test".into(),
            custom_data: None,
        }));
        s.roles_refused()
    };
    assert_eq!(asked("East"), None);
    // (why is the author's to know: it may quote a row)
    let why = asked("Fails").expect("refused");
    assert!(!why.contains("East") && !why.contains("VALUE"), "{why}");
    assert_eq!(s.roles_refused(), None);
}

/// `CUSTOMDATA()` under a server's roles: in a role's filter and in a measure, blank when the
/// server gives no text, and two texts never share a state, a kept result or a row, however the
/// readers take turns.
#[test]
fn custom_data_filters_and_never_shares_results() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    run(&mut s, "role.add", json!({"name": "Tenant"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Tenant", "table": "Sales", "filter_expression": "Sales[Region] = CUSTOMDATA()"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Tenant", "expression": "IF(ISBLANK(CUSTOMDATA()), \"none\", CUSTOMDATA())"}),
    );
    // the same roles and user each time: only the text differs
    let ask = |s: &mut Session, data: Option<&str>| {
        let _scope = served_roles(Some(ServedRoles {
            roles: vec!["Tenant".into()],
            user: "portal".into(),
            custom_data: data.map(str::to_string),
        }));
        let r = run(
            s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"a\", SUM(Sales[Amount]), \"t\", [Tenant])"}),
        );
        let row = r.pointer("/results/0/rows/0").cloned().unwrap_or(Value::Null);
        (row["[a]"].as_i64(), row["[t]"].as_str().map(str::to_string))
    };
    for _ in 0..2 {
        assert_eq!(ask(&mut s, Some("East")), (Some(east.0), Some("East".into())));
        assert_eq!(ask(&mut s, Some("West")), (Some(west.0), Some("West".into())));
        assert_eq!(ask(&mut s, None), (None, Some("none".into())));
        assert_eq!(ask(&mut s, Some("Nowhere")), (None, Some("Nowhere".into())));
    }
    // outside a server's roles there is no text
    let r = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"t\", [Tenant])"}),
    );
    assert_eq!(r["results"][0]["rows"][0]["[t]"], "none", "{r}");
}

#[test]
fn a_model_change_rebuilds_the_states_and_drops_the_stale_ones() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    total(&mut s, "East", "a@test");
    total(&mut s, "West", "b@test");
    assert_eq!(stats(&s).2, 2);
    // an edit: every state was built on the old model
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    assert_eq!(total(&mut s, "East", "a@test"), east);
    // West's state, built on the old model, went when East's evaluation ended
    assert_eq!(stats(&s).0, 1);
    assert_eq!(total(&mut s, "West", "b@test"), west);
    let (states, _, builds, _) = stats(&s);
    assert_eq!((states, builds), (2, 4));
    // an undo is a change too
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(total(&mut s, "East", "a@test"), east);
    assert_eq!(total(&mut s, "West", "b@test"), west);
    assert_eq!(stats(&s).2, 6);
}

#[test]
fn past_the_count_the_least_recently_used_state_goes_and_answers_stay_right() {
    let mut s = shop();
    let (east, _) = expected(&mut s);
    // a measure that reads the user: a state for each
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Who", "expression": "USERPRINCIPALNAME()"}),
    );
    let users: Vec<String> = (0..40).map(|i| format!("u{i}@test")).collect();
    for u in &users {
        assert_eq!(total(&mut s, "East", u), east);
    }
    let (states, _, builds, evictions) = stats(&s);
    assert_eq!(builds, 40);
    assert!(states < 40, "a cap holds the states: {states}");
    assert_eq!(evictions, 40 - states as u64);
    // the most recent is kept; the first, the least recently used, went and is built again
    total(&mut s, "East", &users[39]);
    assert_eq!(stats(&s).2, 40);
    assert_eq!(total(&mut s, "East", &users[0]), east);
    assert_eq!(stats(&s).2, 41);
}

fn reader(role: &str, user: &str) -> crate::call_scope::ServedScope {
    served_roles(Some(ServedRoles {
        roles: vec![role.to_string()],
        user: user.to_string(),
        custom_data: None,
    }))
}

/// What the only column of `query` answers `user`, who holds `role`.
fn ask(s: &mut Session, role: &str, user: &str, query: &str) -> Value {
    let _scope = reader(role, user);
    let r = run(s, "dax.evaluate", json!({ "query": query }));
    let row = r.pointer("/results/0/rows/0").and_then(Value::as_object);
    row.and_then(|o| o.values().next())
        .cloned()
        .unwrap_or_else(|| panic!("{r}"))
}

/// Readers with the same roles share one state, whatever their names, until an evaluation reads the
/// name: each then gets its own, and what the shared state computed for one is given to nobody else.
#[test]
fn readers_with_the_same_roles_share_a_state_until_one_reads_who_they_are() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    for i in 0..9 {
        assert_eq!(total(&mut s, "East", &format!("u{i}@test")), east);
    }
    assert_eq!((stats(&s).0, stats(&s).2), (1, 1), "one state for nine readers");
    // the model's text does not say that a query reads the name: only its evaluation does
    let me = "EVALUATE ROW(\"me\", USERPRINCIPALNAME())";
    for _ in 0..2 {
        for user in ["ana@test", "bob@test"] {
            assert_eq!(ask(&mut s, "East", user, me), user);
            assert_eq!(total(&mut s, "East", user), east);
        }
        assert_eq!(total(&mut s, "East", "u1@test"), east);
        assert_eq!(total(&mut s, "West", "ana@test"), west);
    }
    assert!(stats(&s).0 > 2, "a state of their own for ana and bob");
}

/// A role whose filter reads the user keeps the same rows for several of them: they share a state, and
/// nobody gets it whose rows are others, or who reads their name.
#[test]
fn users_a_filter_keeps_the_same_rows_for_share_a_state() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    run(&mut s, "role.add", json!({"name": "Own"}));
    // `East 1`, `East 2`… read East's rows
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Own", "table": "Sales",
               "filter_expression": "Sales[Region] = LEFT(USERPRINCIPALNAME(), 4)"}),
    );
    for _ in 0..2 {
        for i in 0..5 {
            assert_eq!(total(&mut s, "Own", &format!("East {i}")), east);
            assert_eq!(total(&mut s, "Own", &format!("West {i}")), west);
        }
    }
    assert_eq!((stats(&s).0, stats(&s).2), (2, 2), "one state for each region");
    let me = "EVALUATE ROW(\"me\", USERPRINCIPALNAME())";
    for _ in 0..2 {
        for user in ["East 1", "East 2", "West 1"] {
            assert_eq!(ask(&mut s, "Own", user, me), user);
        }
        assert_eq!(total(&mut s, "Own", "East 3"), east);
        assert_eq!(total(&mut s, "Own", "West 3"), west);
    }
    assert!(
        stats(&s).0 > 2,
        "a state of their own for those who read their name"
    );
    // the rows changed with an edit: each reader's are looked at again
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Own", "table": "Sales",
               "filter_expression": "Sales[Region] = IF(RIGHT(USERPRINCIPALNAME(), 1) = \"1\", \"West\", \"East\")"}),
    );
    assert_eq!(total(&mut s, "Own", "East 1"), west);
    assert_eq!(total(&mut s, "Own", "East 2"), east);
}

/// A reader who leaves while the rows of their roles are computed leaves nothing behind: the next one
/// with these roles gets its rows, not the evaluation cut short.
#[test]
fn a_reader_who_leaves_early_spoils_nothing_for_the_next() {
    let mut s = shop();
    let (east, _) = expected(&mut s);
    let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let _scope = reader("East", "ana@test");
        let q = json!({"query": "EVALUATE ROW(\"a\", SUM(Sales[Amount]))"});
        let stopped = s.execute_shared("dax.evaluate", &q, Some(gone));
        assert!(stopped.is_err(), "{stopped:?}");
    }
    assert_eq!(total(&mut s, "East", "bob@test"), east);
}

/// A report of one card over [`shop`]: what a reader's snapshot says of it.
fn card(s: &Session, role: &str, user: &str) -> Value {
    let _scope = reader(role, user);
    let snap = s.snapshot_view(&crate::Interactions::default());
    snap.pointer("/report/pages/1/visuals/0/data/rows/0/0")
        .cloned()
        .unwrap_or_else(|| panic!("{}", snap["report"]))
}

/// A visual is evaluated once for the readers who hold the same roles, and never given to others:
/// not under other roles, nor to a reader with another name once the visual reads it.
#[test]
fn a_visuals_answer_is_shared_under_the_same_roles_only() {
    let mut s = shop();
    let ((east, _), (west, _)) = expected(&mut s);
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "P"}));
    let card_of = |field: &str| {
        json!({"page": "P", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": field}], "force": true})
    };
    run(&mut s, "visual.add", card_of("Sum(Sales[Amount])"));
    let evaluated = |s: &Session| s.preview.answers_kept();
    assert_eq!(card(&s, "East", "ana@test"), json!(east));
    let once = evaluated(&s);
    assert_eq!(card(&s, "East", "bob@test"), json!(east));
    assert_eq!(evaluated(&s), once, "the second reader's answer was there");
    assert_eq!(card(&s, "West", "ana@test"), json!(west));
    assert!(evaluated(&s) > once, "other roles, another answer");
    // the same card over a measure whose function reads the name: no measure's own text says so
    run(
        &mut s,
        "function.add",
        json!({"name": "Who", "expression": "() => USERPRINCIPALNAME()"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Name", "expression": "Who()"}),
    );
    let first = s.report.as_ref().unwrap().pages[1].visuals[0].name.clone();
    run(&mut s, "visual.remove", json!({"page": "P", "visual": first}));
    run(&mut s, "visual.add", card_of("Sales[Name]"));
    for _ in 0..2 {
        assert_eq!(card(&s, "East", "ana@test"), "ana@test");
        assert_eq!(card(&s, "East", "bob@test"), "bob@test");
    }
}

#[test]
fn past_their_share_of_the_budget_the_least_recently_used_state_goes() {
    let mut s = shop();
    let (east, west) = expected(&mut s);
    total(&mut s, "East", "a@test");
    let one = stats(&s).1;
    assert!(one > 0);
    let mut s = shop();
    // room for about one state's filtered copies: a quarter of the budget
    run(&mut s, "dax.memory", json!({"budget": one * 4 + one / 2}));
    assert_eq!(total(&mut s, "East", "a@test"), east);
    assert_eq!(total(&mut s, "West", "b@test"), west);
    let (states, bytes, builds, evictions) = stats(&s);
    assert_eq!((states, builds, evictions), (1, 2, 1));
    assert!(bytes <= one * 2, "{bytes}");
    // East went to make room for West: built again, its answer the same
    assert_eq!(total(&mut s, "East", "a@test"), east);
    assert_eq!(stats(&s).2, 3);
}

// What keeps two readers apart, now that a session's answers are shared by all its callers
// (`preview_answers.rs`): each test asks for one reader, then for another who must get their own.

/// A page `P` of [`shop`] with one visual `v` of type `ty` over `fields` (role, field).
fn page(s: &mut Session, ty: &str, fields: &[(&str, &str)]) {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    run(s, "report.new", json!({}));
    run(s, "page.add", json!({"display_name": "P"}));
    run(
        s,
        "visual.add",
        json!({"page": "P", "visual_type": ty, "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": fields, "force": true}),
    );
    name_last(s, "v");
}

/// Names the visual just added to page `P`.
fn name_last(s: &mut Session, name: &str) {
    let page = &mut s.report.as_mut().unwrap().pages[1];
    page.visuals.last_mut().unwrap().name = name.into();
}

/// The rows a reader's window over visual `v` holds, or why it has none.
fn window(s: &Session, view: &crate::Interactions, p: Value) -> Value {
    let mut q = json!({"page": "P", "visual": "v"});
    q.as_object_mut().unwrap().extend(p.as_object().unwrap().clone());
    let r = crate::visual_rows::rows_in(s, view, &q).unwrap_or_else(|e| panic!("{e}"));
    match r["data"].get("rows") {
        Some(rows) => rows.clone(),
        None => r["data"]["reason"].clone(),
    }
}

/// The whole result kept for a table's windows is given to nobody whose roles keep other rows, nor
/// to who has none.
#[test]
fn a_tables_windows_are_cut_from_the_readers_own_rows() {
    let mut s = shop();
    page(
        &mut s,
        "tableEx",
        &[("Values", "Sales[Region]"), ("Values", "Sum(Sales[Amount])")],
    );
    let ((east, _), (west, _)) = expected(&mut s);
    let none = crate::Interactions::default();
    for _ in 0..2 {
        for (role, amount) in [("East", east), ("West", west)] {
            let _scope = reader(role, "ana@test");
            assert_eq!(window(&s, &none, json!({})), json!([[role, amount]]));
            assert_eq!(window(&s, &none, json!({"offset": 1})), json!([]));
        }
        assert_eq!(window(&s, &none, json!({})).as_array().unwrap().len(), 3);
    }
}

/// A table whose measure reads the user: the state is shared until it does, its windows never.
#[test]
fn a_tables_windows_that_read_the_user_are_that_users() {
    let mut s = shop();
    run(
        &mut s,
        "function.add",
        json!({"name": "Who", "expression": "() => USERPRINCIPALNAME()"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Name", "expression": "Who()"}),
    );
    page(
        &mut s,
        "tableEx",
        &[("Values", "Sales[Region]"), ("Values", "Sales[Name]")],
    );
    let none = crate::Interactions::default();
    for _ in 0..2 {
        for user in ["ana@test", "bob@test"] {
            let _scope = reader("East", user);
            assert_eq!(window(&s, &none, json!({})), json!([["East", user]]));
        }
    }
}

/// `CUSTOMDATA()` in a role's filter: a visual's answer goes to the readers whose text keeps the same
/// rows only.
#[test]
fn a_visuals_answer_follows_the_custom_data_of_a_filter() {
    let mut s = shop();
    let ((east, _), (west, _)) = expected(&mut s);
    run(&mut s, "role.add", json!({"name": "Tenant"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Tenant", "table": "Sales", "filter_expression": "Sales[Region] = CUSTOMDATA()"}),
    );
    page(&mut s, "card", &[("Values", "Sum(Sales[Amount])")]);
    for _ in 0..2 {
        for (text, amount) in [("East", east), ("West", west)] {
            // the same roles and user: only the text differs
            let _scope = served_roles(Some(ServedRoles {
                roles: vec!["Tenant".into()],
                user: "portal".into(),
                custom_data: Some(text.into()),
            }));
            let snap = s.snapshot_view(&crate::Interactions::default());
            assert_eq!(
                snap.pointer("/report/pages/1/visuals/0/data/rows/0/0"),
                Some(&json!(amount)),
                "{text}"
            );
        }
    }
}

/// Two roles that keep every row, one of which hides a column: what the other read is not shown.
#[test]
fn a_column_hidden_from_one_role_is_not_read_from_anothers_answer() {
    let mut s = shop();
    for r in ["Sees", "Blind"] {
        run(&mut s, "role.add", json!({"name": r}));
    }
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "Blind", "table": "Sales", "column": "Amount", "metadata_permission": "none"}),
    );
    page(&mut s, "tableEx", &[("Values", "Sum(Sales[Amount])")]);
    let none = crate::Interactions::default();
    for _ in 0..2 {
        for (role, sees) in [("Sees", true), ("Blind", false)] {
            let _scope = reader(role, "ana@test");
            let rows = window(&s, &none, json!({}));
            assert_eq!(rows.is_array(), sees, "{role}: {rows}");
        }
    }
}

/// View as gives its caller the rows of the roles looked through, not those of the caller before,
/// and a server's reader never the answers of an owner's View as under another name.
#[test]
fn view_as_keeps_its_answers_from_the_others() {
    let mut s = shop();
    let ((east, _), (west, _)) = expected(&mut s);
    let all = {
        let r = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"a\", SUM(Sales[Amount]))"}),
        );
        let whole = r["results"][0]["rows"][0]["[a]"].as_i64().unwrap();
        assert!(whole > east + west, "{whole}");
        whole
    };
    page(&mut s, "card", &[("Values", "Sum(Sales[Amount])")]);
    let looks = |s: &Session, p: Value| {
        let mut view = crate::Interactions::default();
        s.interact_view(&mut view, &p).unwrap();
        s.snapshot_view(&view)
            .pointer("/report/pages/1/visuals/0/data/rows/0/0")
            .cloned()
            .unwrap()
    };
    for _ in 0..2 {
        assert_eq!(
            looks(&s, json!({"action": "view_as", "roles": ["East"]})),
            json!(east)
        );
        assert_eq!(
            looks(&s, json!({"action": "view_as", "roles": ["West"]})),
            json!(west)
        );
        assert_eq!(looks(&s, json!({"action": "reset"})), json!(all));
        assert_eq!(card(&s, "West", "ana@test"), json!(west));
    }
    // the same role, another user looked through
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Name", "expression": "USERPRINCIPALNAME()"}),
    );
    run(&mut s, "visual.remove", json!({"page": "P", "visual": "v"}));
    run(
        &mut s,
        "visual.add",
        json!({"page": "P", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "Sales[Name]"}], "force": true}),
    );
    for user in ["ana@test", "bob@test"] {
        let p = json!({"action": "view_as", "roles": ["East"], "user": user});
        assert_eq!(looks(&s, p), user);
        assert_eq!(card(&s, "East", "carl@test"), "carl@test");
    }
}

/// Readers with the same roles and slicers of their own: each sees their own selection.
#[test]
fn a_readers_slicer_is_not_anothers() {
    let mut s = shop();
    let ((east, _), (west, _)) = expected(&mut s);
    page(&mut s, "card", &[("Values", "Sum(Sales[Amount])")]);
    run(
        &mut s,
        "visual.add",
        json!({"page": "P", "visual_type": "slicer", "x": 400, "y": 0, "width": 200,
               "height": 200, "fields": [{"role": "Values", "field": "Sales[Region]"}], "force": true}),
    );
    name_last(&mut s, "s");
    run(&mut s, "role.add", json!({"name": "All"}));
    let _scope = reader("All", "ana@test");
    let chosen = |region: &str| {
        let mut view = crate::Interactions::default();
        let p = json!({"action": "slicer_toggle", "page": "P", "visual": "s", "value": region});
        s.interact_view(&mut view, &p).unwrap();
        let snap = s.snapshot_view(&view);
        let visuals = snap["report"]["pages"][1]["visuals"].as_array().unwrap();
        let card = visuals.iter().find(|v| v["name"] == "v").unwrap();
        card["data"]["rows"][0][0].clone()
    };
    for _ in 0..2 {
        assert_eq!(chosen("East"), json!(east));
        assert_eq!(chosen("West"), json!(west));
    }
}

/// A caller who reads the report as of a day's first instant is not given what the others see during
/// that day, nor they what that caller saw.
#[test]
fn the_clock_of_one_caller_is_not_anothers() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Hour", "expression": "IF(NOW() = TODAY(), \"midnight\", \"later\")"}),
    );
    page(&mut s, "card", &[("Values", "Sales[Hour]")]);
    let today = crate::preview::filters::clock(&s).floor();
    assert_eq!(card(&s, "East", "ana@test"), "later");
    {
        let _view = crate::call_scope::view(None, None, Some(today));
        assert_eq!(card(&s, "East", "ana@test"), "midnight");
    }
    assert_eq!(card(&s, "East", "ana@test"), "later");
}

/// A calculated table whose reader left while it was computed is computed again for the next one: an
/// evaluation cut short is no answer about the table.
#[test]
fn a_calculated_table_cut_short_is_computed_again() {
    let mut s = shop();
    run(
        &mut s,
        "table.import",
        json!({"name": "Copy", "dax": "SELECTCOLUMNS(Sales, \"A\", Sales[Amount] + 0)"}),
    );
    let gone = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let q = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Copy))"});
    assert!(s.execute_shared("dax.evaluate", &q, Some(gone)).is_err());
    let r = run(&mut s, "dax.evaluate", q);
    assert_eq!(r["results"][0]["rows"][0]["[n]"], 2000, "{r}");
}

/// A filter that reads the clock keeps the rows of the day it is asked on, and two readers it kept
/// the same rows for share them for that day only.
#[test]
fn a_role_that_reads_the_clock_keeps_the_rows_of_the_day() {
    let mut s = shop();
    let filter = "Sales[Region] = IF(YEAR(TODAY()) < 2021, \"East\", \
                  IF(USERPRINCIPALNAME() = \"ana@test\", \"West\", \"North\"))";
    run(&mut s, "role.add", json!({"name": "Recent"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Recent", "table": "Sales", "filter_expression": filter}),
    );
    let then = crate::preview::filters::parse_as_of("2020-01-01").unwrap();
    for _ in 0..2 {
        {
            let _view = crate::call_scope::view(None, None, Some(then));
            assert_eq!(total(&mut s, "Recent", "ana@test"), (8000, 800));
            assert_eq!(total(&mut s, "Recent", "bob@test"), (8000, 800));
        }
        assert_eq!(total(&mut s, "Recent", "bob@test"), (60_000, 600));
        assert_eq!(total(&mut s, "Recent", "ana@test"), (600, 600));
    }
}

/// A calculated column the data does not hold yet has under the roles the values a refresh gives it:
/// those over every row, on the rows they keep.
#[test]
fn a_column_calculated_here_has_its_own_values_under_the_roles() {
    let mut s = shop();
    run(
        &mut s,
        "table.import",
        json!({"name": "Regions", "m":
            "#table(type table [Region = text], {{\"East\"}, {\"West\"}, {\"North\"}})"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Region]", "to": "Regions[Region]"}),
    );
    for (table, name, e) in [
        ("Sales", "Double", "Sales[Amount] * 2"),
        ("Regions", "Sold", "COUNTROWS(RELATEDTABLE(Sales))"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": table, "name": name, "data_type": "int64", "expression": e}),
        );
    }
    let q = "EVALUATE ROW(\"d\", SUM(Sales[Double]), \"s\", SUM(Regions[Sold]))";
    let row = |r: &Value| r["results"][0]["rows"][0].clone();
    let whole = row(&run(&mut s, "dax.evaluate", json!({"query": q})));
    let east = {
        let _scope = reader("East", "ana@test");
        row(&run(&mut s, "dax.evaluate", json!({"query": q})))
    };
    assert_eq!(east["[d]"], 16_000, "{east}");
    assert_eq!(east["[s]"], whole["[s]"], "{east}");
    // one calculated from a column the roles hide is hidden too
    run(&mut s, "role.add", json!({"name": "Blind"}));
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "Blind", "table": "Sales", "column": "Amount", "metadata_permission": "none"}),
    );
    let _scope = reader("Blind", "ana@test");
    let q = json!({"query": "EVALUATE ROW(\"d\", SUM(Sales[Double]))"});
    let r = s.execute("dax.evaluate", &q);
    let shown = r.as_ref().is_ok_and(|r| row(r)["[d]"].is_number());
    assert!(!shown, "{r:?}");
}

/// Two readers of one role who set different dates by turns: each state was built again at every turn, the role's filter
/// evaluated again with it. Each now keeps its own, whether the filter reads the date or who asks; and one reader who walks
/// through many dates takes no state from the others.
#[test]
fn readers_of_different_dates_keep_a_state_each() {
    for filter in [
        "Sales[Region] = \"East\"",
        "Sales[Region] = USERNAME()",
        "Sales[Amount] < DAY(TODAY())",
    ] {
        let mut s = shop();
        run(
            &mut s,
            "role.set_filter",
            json!({"role": "East", "table": "Sales", "filter_expression": filter}),
        );
        let at = |s: &mut Session, day: &str| {
            let _view = crate::call_scope::view(None, None, crate::preview::filters::parse_as_of(day).ok());
            total(s, "East", "East")
        };
        let days = ["2026-01-20", "2026-01-05"];
        let first = days.map(|d| at(&mut s, d));
        assert_eq!(first[0] == first[1], !filter.contains("TODAY"), "{filter}");
        let (_, _, built, _) = stats(&s);
        for _ in 0..4 {
            assert_eq!(days.map(|d| at(&mut s, d)), first, "{filter}");
        }
        assert_eq!(stats(&s).2, built, "{filter}: states built again");
        // (of a year, a few)
        total(&mut s, "West", "ben");
        let kept = stats(&s).0;
        for day in 2..28 {
            at(&mut s, &format!("2026-02-{day:02}"));
        }
        assert!(stats(&s).0 <= kept + 2, "{filter}: {:?} after {kept}", stats(&s));
    }
}

/// A reader of a role at one date does not wait for a long evaluation of the same role at another.
#[test]
fn a_reader_at_another_date_does_not_wait_for_the_role() {
    let s = shop();
    let scope = |day: f64| {
        let roles = served_roles(Some(ServedRoles {
            roles: vec!["East".into()],
            user: "ana".into(),
            custom_data: None,
        }));
        (roles, crate::call_scope::view(None, None, Some(day)))
    };
    std::thread::scope(|sc| {
        let _first = scope(46_042.0);
        let held = s.preview.acquire(&s);
        let other = sc.spawn(|| {
            let _second = scope(46_027.0);
            drop(s.preview.acquire(&s));
        });
        let start = std::time::Instant::now();
        while !other.is_finished() && start.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let ended = other.is_finished();
        drop(held);
        other.join().unwrap();
        assert!(ended, "it waited for the state of the other date");
    });
}
