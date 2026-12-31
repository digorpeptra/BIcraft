//! Tests of what a reader's view keeps between two visits (interact_kept.rs): the page, slicers
//! and unlocked filter cards come back on the same report, and each is dropped on its own when
//! the report or the model no longer has its place, or its author took it from the readers.

use serde_json::{Value, json};

use super::Interactions;
use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

struct Shop {
    s: Session,
    main: String,
    second: String,
    slicer: String,
    card: String,
}

/// Two pages; on the first a slicer on Sales[Category], a card on [Total] and an unlocked page
/// filter card on Sales[Region].
fn shop() -> Shop {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Region", "Amount"},
        {{"Wheels", "East", 100}, {"Toys", "East", 5}, {"Toys", "West", 7}, {"Bikes", "West", 40}})"#;
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
    );
    for (name, ty) in [("Category", "string"), ("Region", "string"), ("Amount", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let r = s.report.as_mut().unwrap();
    let (main, second) = (r.pages[0].name.clone(), r.pages[1].name.clone());
    r.active_page = Some(main.clone());
    let mut add = |ty: &str, x: u32, fields: Value| {
        let p = json!({"page": main, "visual_type": ty, "x": x, "y": 0, "width": 100, "height": 100, "fields": fields});
        let r = run(&mut s, "visual.add", p);
        r["visual"].as_str().unwrap().to_string()
    };
    let slicer = add(
        "slicer",
        0,
        json!([{"role": "Values", "field": "Sales[Category]"}]),
    );
    let card = add("card", 200, json!([{"role": "Values", "field": "[Total]"}]));
    run(
        &mut s,
        "page.filter",
        json!({"page": main, "field": "Sales[Region]"}),
    );
    Shop {
        s,
        main,
        second,
        slicer,
        card,
    }
}

impl Shop {
    fn act(&self, view: &mut Interactions, action: Value) {
        self.s
            .interact_view(view, &action)
            .unwrap_or_else(|e| panic!("{action}: {e}"));
    }

    /// A reader who chose Toys, the West and the second page.
    fn visit(&self) -> Interactions {
        let mut view = Interactions::default();
        self.act(
            &mut view,
            json!({"action": "slicer_toggle", "page": self.main, "visual": self.slicer, "value": "Toys"}),
        );
        self.act(
            &mut view,
            json!({"action": "filter", "page": self.main, "field": "Sales[Region]", "in": ["West"]}),
        );
        self.act(&mut view, json!({"action": "page", "page": self.second}));
        view
    }

    fn total(&self, view: &Interactions) -> f64 {
        let snap = self.s.snapshot_view(view);
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let v = visuals.iter().find(|v| v["name"] == json!(self.card)).unwrap();
        v["data"]["rows"][0][0].as_f64().unwrap()
    }

    /// A new view with `kept` put back.
    fn back(&self, kept: &Value) -> Interactions {
        let mut view = Interactions::default();
        self.s.restore_kept(&mut view, kept);
        view
    }
}

#[test]
fn a_reader_comes_back_to_the_page_slicers_and_filters_they_left() {
    let shop = shop();
    assert_eq!(shop.s.kept_state(&Interactions::default()), None);
    let view = shop.visit();
    let kept = shop.s.kept_state(&view).unwrap();
    // through JSON text, as a server stores it
    let kept: Value = serde_json::from_str(&kept.to_string()).unwrap();
    let back = shop.back(&kept);
    assert_eq!(back.current_page(), Some(shop.second.as_str()));
    assert_eq!(shop.total(&back), shop.total(&view));
    assert!(shop.total(&back) < shop.total(&Interactions::default()));
    // the next click goes on from there: a second one on the item clears the slicer
    let mut next = back.clone();
    shop.act(
        &mut next,
        json!({"action": "slicer_toggle", "page": shop.main, "visual": shop.slicer, "value": "Toys"}),
    );
    assert!(shop.total(&next) > shop.total(&back));
    // the way back to the report's own state leaves nothing to keep
    shop.act(&mut next, json!({"action": "reset"}));
    assert_eq!(shop.s.kept_state(&next), None);
}

#[test]
fn what_the_report_no_longer_has_is_dropped_and_the_rest_comes_back() {
    let mut shop = shop();
    let kept = shop.s.kept_state(&shop.visit()).unwrap();
    // the slicer's column is renamed in the model: the slicer goes, the filter stays
    let (all, both) = (
        shop.total(&Interactions::default()),
        shop.total(&shop.back(&kept)),
    );
    run(
        &mut shop.s,
        "column.rename",
        json!({"table": "Sales", "name": "Category", "new_name": "Kind"}),
    );
    let west = shop.total(&shop.back(&kept));
    assert!(both < west && west < all, "{both} {west} {all}");
    // the page goes too
    let second = shop.second.clone();
    run(&mut shop.s, "page.remove", json!({"page": second}));
    assert_eq!(shop.back(&kept).current_page(), None);
    // and the filter, once its column holds other data
    run(
        &mut shop.s,
        "column.set",
        json!({"table": "Sales", "name": "Region", "data_type": "int64"}),
    );
    assert!(shop.back(&kept).is_empty());
}

#[test]
fn a_filter_the_author_locked_or_hid_since_is_not_lifted() {
    for flag in ["locked", "hidden"] {
        let mut shop = shop();
        let kept = shop.s.kept_state(&shop.visit()).unwrap();
        let main = shop.main.clone();
        run(
            &mut shop.s,
            "page.filter",
            json!({"page": main, "field": "Sales[Region]", "in": ["East"], flag: true}),
        );
        let back = shop.back(&kept);
        // Toys in the East: the reader's slicer under the author's filter
        assert_eq!(shop.total(&back), 5.0, "{flag}");
        // nor is it kept by a view that has it
        let mut view = Interactions::default();
        shop.act(&mut view, json!({"action": "page", "page": shop.second}));
        let kept = shop.s.kept_state(&view).unwrap();
        assert_eq!(kept["filters"], json!([]), "{flag}");
    }
}

#[test]
fn a_broken_kept_state_changes_nothing() {
    let shop = shop();
    let good = shop.s.kept_state(&shop.visit()).unwrap();
    let mut other = good.clone();
    other["version"] = json!(2);
    for bad in [
        json!(null),
        json!([1]),
        json!({"version": 1, "page": 5, "slicers": "x", "filters": [1, {"scope": "page"}]}),
        json!({"version": 1, "slicers": [{"page": shop.main, "visual": shop.card, "values": ["Toys"]}],
               "filters": [{"scope": "visual", "page": "x", "visual": "y", "card": {}}]}),
        other,
    ] {
        let mut view = Interactions::default();
        assert!(!shop.s.restore_kept(&mut view, &bad), "{bad}");
        assert!(view.is_empty(), "{bad}");
    }
}

/// The report's "Don't allow end users to save filters": nothing is kept, and what was kept before is not given back.
#[test]
fn a_report_that_keeps_no_filters_gives_nothing_back() {
    let mut shop = shop();
    let all = shop.total(&Interactions::default());
    let view = shop.visit();
    let kept = shop.s.kept_state(&view).unwrap();
    assert_ne!(shop.total(&shop.back(&kept)), all);
    run(
        &mut shop.s,
        "report.settings",
        json!({"persistent_filters": false}),
    );
    assert_eq!(shop.s.kept_state(&view), None);
    assert!(shop.back(&kept).is_empty());
    run(
        &mut shop.s,
        "report.settings",
        json!({"persistent_filters": true}),
    );
    assert_ne!(shop.total(&shop.back(&kept)), all);
}
