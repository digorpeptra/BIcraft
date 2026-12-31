//! Tests of what a reader held to model roles does with a filter whose items stand for values they do not see
//! (role_values.rs).

use serde_json::{Value, json};

use crate::{Interactions, ServedRoles, Session, served_roles};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales of the East and of the West, and a page filtered on `field` by a value of the West alone.
fn shop(field: &str, hidden: &Value) -> (Session, String) {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Code", "Price", "Day"}, {{"East", 1, 1.5, #date(2024, 1, 1)},
        {"East", 2, 2.5, #date(2024, 1, 2)}, {"West", 3, 3.5, #date(2024, 1, 3)}})"#;
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
    );
    for (name, ty) in [
        ("Region", "string"),
        ("Code", "int64"),
        ("Price", "decimal"),
        ("Day", "dateTime"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    for (id, p) in [
        (
            "measure.add",
            json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales) + 0"}),
        ),
        ("role.add", json!({"name": "East"})),
        (
            "role.set_filter",
            json!({"role": "East", "table": "Sales", "filter_expression": "Sales[Region] = \"East\""}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        (
            "page.filter",
            json!({"page": "Main", "field": field, "in": [hidden]}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let card = json!({"page": "Main", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
        "fields": [{"role": "Values", "field": "[Lines]"}]});
    let v = run(&mut s, "visual.add", card);
    (s, v["visual"].as_str().unwrap().to_string())
}

/// The reader gives the filter back as they were told it, kept or turned round: no row they see has the value.
#[test]
fn a_filter_of_hidden_items_alone_can_be_changed() {
    for (field, hidden, shown) in [
        ("Sales[Region]", json!("West"), (json!("East"), 2)),
        ("Sales[Code]", json!(3), (json!(2), 1)),
        ("Sales[Price]", json!(3.5), (json!(2.5), 1)),
        ("Sales[Day]", json!("2024-01-03"), (json!("2024-01-02"), 1)),
    ] {
        let (s, card) = shop(field, &hidden);
        let _held = served_roles(Some(ServedRoles {
            roles: vec!["East".into()],
            user: "ana".into(),
            custom_data: None,
        }));
        let phrase = s.ui_language_now().unseen_value().to_string();
        let mut view = Interactions::default();
        let lines = |view: &Interactions| {
            let snap = s.snapshot_view(view);
            let pages = snap["report"]["pages"].as_array().unwrap();
            let page = pages.iter().find(|p| p["display_name"] == "Main").unwrap();
            let told = page["filters"].to_string();
            assert!(
                !told.contains("922337") && !told.contains("9000-12-30"),
                "{field}: {told}"
            );
            let visuals = page["visuals"].as_array().unwrap();
            let v = visuals.iter().find(|v| v["name"] == json!(card)).unwrap();
            v["data"]["rows"][0][0].clone()
        };
        assert_eq!(lines(&view), 0, "{field}");
        for (key, item, want) in [
            ("in", json!(phrase), 0),
            ("not_in", json!(phrase), 2),
            ("in", shown.0, shown.1),
        ] {
            let p = json!({"action": "filter", "page": "Main", "field": field, key: [item]});
            let answer = s
                .interact_view(&mut view, &p)
                .unwrap_or_else(|e| panic!("{p}: {e}"));
            assert!(!answer.to_string().contains("922337"), "{field}: {answer}");
            assert_eq!(lines(&view), want, "{p}");
        }
    }
}
