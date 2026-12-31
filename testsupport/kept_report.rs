//! The report that the states of a reader are put back in by the `kept_files` cargo-fuzz target and its smoke test
//! (docs/dev/checks.md, "Fuzzing"): the names in its seeds are its own, the same on every run.

use serde_json::{Value, json};

use super::Session;

/// Two pages; on the first, slicers of texts and of dates, a table and a page filter.
pub fn report() -> Session {
    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    }
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Fuzz"}));
    let csv = "A,B,D\n1,x,2026-01-05\n2,y,2026-02-07\n";
    run(&mut s, "table.import", json!({"name": "T", "csv": csv}));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let pages = &mut s.report.as_mut().unwrap().pages;
    pages[0].name = "main".into();
    pages[1].name = "second".into();
    s.report.as_mut().unwrap().active_page = Some("main".into());
    for (i, (kind, field)) in [("slicer", "T[B]"), ("slicer", "T[D]"), ("tableEx", "T[A]")]
        .into_iter()
        .enumerate()
    {
        let fields = json!([{"role": "Values", "field": field}]);
        let place = json!({"page": "main", "visual_type": kind, "x": 200 * i, "y": 0, "width": 200, "height": 200, "fields": fields});
        run(&mut s, "visual.add", place);
        s.report.as_mut().unwrap().pages[0].visuals[i].name = format!("v{i}");
    }
    run(&mut s, "page.filter", json!({"page": "main", "field": "T[B]"}));
    s
}
