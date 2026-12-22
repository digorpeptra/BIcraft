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
    let users: Vec<String> = (0..9).map(|i| format!("u{i}@test")).collect();
    for u in &users {
        assert_eq!(total(&mut s, "East", u), east);
    }
    let (states, _, builds, evictions) = stats(&s);
    assert_eq!(builds, 9);
    assert!(states < 9, "a cap holds the states: {states}");
    assert_eq!(evictions, 9 - states as u64);
    // the most recent is kept; the first, the least recently used, went and is built again
    total(&mut s, "East", &users[8]);
    assert_eq!(stats(&s).2, 9);
    assert_eq!(total(&mut s, "East", &users[0]), east);
    assert_eq!(stats(&s).2, 10);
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
