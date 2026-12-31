//! Models of many objects (G540): the everyday acts read the model's names a number of times that
//! follows the number of objects, not its square. The names read by lookups are counted
//! (`bicraft_model::NAMES_READ`), never the time.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

/// `n` tables of three columns in a chain of relationships, a measure each (every one but the
/// first calls the one before it, eight deep), and a report of `n` visuals.
fn wide(n: usize) -> Session {
    let tables: Vec<Value> = (0..n)
        .map(|t| {
            let next = if t % 8 == 0 { String::new() } else { format!(" + [M{}]", t - 1) };
            json!({"name": format!("T{t}"),
                "columns": (0..3).map(|c| json!({"name": format!("C{t}.{c}"), "dataType": "int64",
                    "sourceColumn": format!("C{t}.{c}"), "summarizeBy": "none"})).collect::<Vec<_>>(),
                "measures": [{"name": format!("M{t}"), "expression": format!("SUM('T{t}'[C{t}.1]){next}"),
                    "lineageTag": format!("20000000-0000-0000-0000-{t:012}")}],
                "partitions": [{"name": format!("T{t}"), "mode": "import", "source": {"type": "m",
                    "expression": format!("#table({{\"C{t}.0\", \"C{t}.1\", \"C{t}.2\"}}, {{{{1, 2, 3}}}})")}}]})
        })
        .collect();
    let relationships: Vec<Value> = (1..n)
        .map(|t| {
            json!({"name": format!("r{t}"), "fromTable": format!("T{}", t - 1), "fromColumn": format!("C{}.2", t - 1),
                "toTable": format!("T{t}"), "toColumn": format!("C{t}.0")})
        })
        .collect();
    let bim = json!({"name": "Wide", "compatibilityLevel": 1567, "model": {"culture": "en-US",
        "defaultPowerBIDataSourceVersion": "powerBI_V3", "tables": tables, "relationships": relationships}});
    let dir = TempDir::new("wide");
    let path = dir.path().join("model.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let mut steps = vec![("report.new".to_string(), json!({"pages": ["P"]}))];
    steps.extend((0..n).map(|v| {
        (
            "visual.add".to_string(),
            json!({"page": "P", "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 50, "height": 50,
                "fields": [{"role": "Category", "field": format!("T{v}[C{v}.0]")}, {"role": "Y", "field": format!("[M{v}]")}]}),
        )
    }));
    s.batch_atomic(&steps).unwrap();
    s
}

/// The names lookups read while `act` runs on a model of `n` tables.
fn read(n: usize, act: impl Fn(&mut Session)) -> f64 {
    let mut s = wide(n);
    bicraft_model::NAMES_READ.with(|c| c.set(0));
    act(&mut s);
    bicraft_model::NAMES_READ.with(std::cell::Cell::get) as f64
}

/// Four times the objects: work that follows them is at most this many times more, work that
/// follows their square 16 times.
const FOLLOWS: f64 = 8.0;

fn follows(what: &str, act: impl Fn(&mut Session)) {
    const SMALL: usize = 24;
    let (small, large) = (read(SMALL, &act), read(4 * SMALL, &act));
    // a name read per object is the least a pass can do: what is under it is nothing to compare
    let small = small.max(SMALL as f64);
    assert!(
        large <= FOLLOWS * small,
        "{what}: {small} names read, then {large} for four times the objects"
    );
}

#[test]
fn everyday_acts_read_names_in_proportion_to_the_model() {
    let run = |id: &'static str, p: Value| {
        move |s: &mut Session| {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
    };
    follows("validate", run("model.validate", json!({})));
    follows("report check", run("report.validate", json!({})));
    follows("best practices", run("model.analyze", json!({})));
    follows(
        "rename",
        run("measure.rename", json!({"name": "M0", "new_name": "Base"})),
    );
    follows("one more visual", run("page.add", json!({"display_name": "Q"})));
    follows("where used", run("model.usage", json!({})));
}

#[test]
fn an_edited_pbix_is_saved_reading_names_in_proportion_to_the_model() {
    follows("save", |s| {
        let dir = TempDir::new("wide-pbix");
        let path = dir.path().join("wide.pbix");
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s.execute("measure.rename", &json!({"name": "M0", "new_name": "Base"}))
            .unwrap();
        s.execute("file.save", &json!({})).unwrap();
        let mut back = Session::new();
        back.execute("file.open", &json!({"path": path})).unwrap();
        let m = back.model.as_ref().unwrap();
        let kept = m.measure("Base").map(|(_, x)| x.lineage_tag.clone());
        assert_eq!(kept, Some(Some("20000000-0000-0000-0000-000000000000".into())));
    });
}

/// Under a memory budget the file's data is opened with it, and what the first page reads is looked for then: its measures
/// name their columns without going through the model for each.
#[test]
fn a_pbix_opened_under_a_budget_reads_names_in_proportion_to_the_model() {
    follows("open under a budget", |s| {
        let dir = TempDir::new("wide-budget");
        let path = dir.path().join("wide.pbix");
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        let mut back = Session::new();
        back.execute("dax.memory", &json!({"budget": "256M"})).unwrap();
        back.execute("file.open", &json!({"path": path})).unwrap();
    });
}

/// The check of the labels' contrast draws the charts that show labels: a report without one is
/// checked without loading a table.
#[test]
fn a_report_without_labelled_charts_is_checked_without_its_data() {
    let mut s = wide(8);
    let loaded = Arc::new(AtomicUsize::new(0));
    let told = Arc::clone(&loaded);
    s.set_loading(move |_| {
        told.fetch_add(1, Ordering::Relaxed);
    });
    s.execute("report.validate", &json!({})).unwrap();
    assert_eq!(loaded.load(Ordering::Relaxed), 0);
    // the first chart shows its labels
    let visual = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    s.execute(
        "visual.format",
        &json!({"page": "P", "visual": visual, "objects": [{"object": "labels", "property": "show", "value": true}]}),
    )
    .unwrap();
    s.execute("report.validate", &json!({})).unwrap();
    assert!(loaded.load(Ordering::Relaxed) > 0);
}
