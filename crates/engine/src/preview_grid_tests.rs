//! The viewer's visuals through the storage engine ([`super::grid`], gap G70): a visual over a
//! table larger than the row-by-row evaluator's cap draws its values, the row cap applies only
//! when the visual falls back to that evaluator (named in its reason), and a varied report gives
//! the same data the old order (the row-by-row evaluator first) gave, on literal and on stored
//! data.

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

pub(super) fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

pub(super) fn add(s: &mut Session, page: &str, visual_type: &str, fields: Value) -> String {
    let r = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": visual_type, "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    );
    r["visual"].as_str().map(str::to_string).unwrap_or_default()
}

/// Each visual's `data`, by page and visual name.
type Visuals = Vec<(String, Value)>;

/// Every visual's `data` in `snap`, by page and visual name.
fn all_data(snap: &Value) -> Visuals {
    let mut out = Vec::new();
    for p in snap["report"]["pages"].as_array().into_iter().flatten() {
        for v in p["visuals"].as_array().into_iter().flatten() {
            let id = format!("{}/{} ({})", p["display_name"], v["name"], v["type"]);
            out.push((id, v["data"].clone()));
        }
    }
    out
}

fn find(snap: &Value, visual: &str) -> Value {
    for p in snap["report"]["pages"].as_array().into_iter().flatten() {
        for v in p["visuals"].as_array().into_iter().flatten() {
            if v["name"] == visual {
                return v["data"].clone();
            }
        }
    }
    panic!("visual {visual} not in the snapshot")
}

/// `Sales` of `rows` rows made by M (`Id`, `Product`, `Region` with blanks, `Day`, `Amount` with
/// blanks, `Price` as currency, `Qty`) and `Product(Product, Category)` that lacks some products.
pub(super) fn model(rows: usize) -> Session {
    let mut s = Session::new();
    let sales = format!(
        "let n = List.Numbers(1, {rows}), t = Table.FromColumns({{n, \
         List.Transform(n, each \"P\" & Text.From(Number.Mod(_ * 7, 23))), \
         List.Transform(n, each if Number.Mod(_, 17) = 0 then null else \"R\" & Text.From(Number.Mod(_, 5))), \
         List.Transform(n, each Date.AddDays(#date(2024, 1, 1), Number.Mod(_, 40))), \
         List.Transform(n, each if Number.Mod(_, 13) = 0 then null else Number.Mod(_ * 37, 1000) / 10), \
         List.Transform(n, each Number.Mod(_ * 11, 97) / 4), \
         List.Transform(n, each Number.Mod(_, 9) + 1)}}, \
         {{\"Id\", \"Product\", \"Region\", \"Day\", \"Amount\", \"Price\", \"Qty\"}}) in t"
    );
    let product = "let n = List.Numbers(0, 20) in Table.FromColumns({List.Transform(n, each \"P\" & Text.From(_)), \
                   List.Transform(n, each \"C\" & Text.From(Number.Mod(_, 4)))}, {\"Product\", \"Category\"})";
    let mut steps = vec![
        ("model.new", json!({"name": "Grid"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "table.add",
            json!({"name": "Product", "partition": {"source_type": "m", "expression": product}}),
        ),
    ];
    for (t, name, ty) in [
        ("Sales", "Id", "int64"),
        ("Sales", "Product", "string"),
        ("Sales", "Region", "string"),
        ("Sales", "Day", "dateTime"),
        ("Sales", "Amount", "double"),
        ("Sales", "Price", "decimal"),
        ("Sales", "Qty", "int64"),
        ("Product", "Product", "string"),
        ("Product", "Category", "string"),
    ] {
        steps.push(("column.add", json!({"table": t, "name": name, "data_type": ty})));
    }
    for (name, e) in [
        ("Total", "SUM(Sales[Amount])"),
        ("Units", "SUM(Sales[Qty])"),
        ("Lines", "COUNTROWS(Sales)"),
        ("Average", "DIVIDE([Total], [Units])"),
        ("R1", "CALCULATE([Total], Sales[Region] = \"R1\")"),
        ("Share", "DIVIDE([Total], CALCULATE([Total], ALL(Product)))"),
        ("Products", "DISTINCTCOUNT(Sales[Product])"),
        ("Last day", "MAX(Sales[Day])"),
        ("Cost", "SUM(Sales[Price])"),
        (
            "Mixed",
            "VAR t = [Total] RETURN IF(t > 500, t - [Cost] * 2, BLANK())",
        ),
    ] {
        steps.push((
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        ));
    }
    steps.extend([
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        ("report.new", json!({})),
    ]);
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

/// [`model`] with two pages of visuals of every kind the viewer computes: cards, tables with
/// totals and implicit aggregations, matrices with subtotals, charts with series, sorts, top N,
/// measure and page filters, a slicer, items with no data, a value shown as a percentage, and a
/// reader's slicer selection and cross-filtering selection.
fn report(rows: usize) -> Session {
    let mut s = model(rows);
    let first = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    run(&mut s, "page.add", json!({"display_name": "More"}));
    let by = |cat: &str, val: &str| json!([{"role": "Category", "field": cat}, {"role": "Y", "field": val}]);
    add(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    add(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Products]"}]),
    );
    add(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Last day]"}]),
    );
    let slicer = add(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Sales[Region]"}]),
    );
    add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"},
               {"role": "Values", "field": "[Units]"}, {"role": "Values", "field": "[Average]"},
               {"role": "Values", "field": "[Cost]"}, {"role": "Values", "field": "[Mixed]"}]),
    );
    add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"},
               {"role": "Values", "field": "Sum(Sales[Amount])"}, {"role": "Values", "field": "Avg(Sales[Amount])"},
               {"role": "Values", "field": "Count(Sales[Region])"}, {"role": "Values", "field": "CountNonNull(Sales[Amount])"},
               {"role": "Values", "field": "Min(Sales[Amount])"}, {"role": "Values", "field": "Max(Sales[Day])"},
               {"role": "Values", "field": "Sum(Sales[Price])"}]),
    );
    add(
        &mut s,
        "Main",
        "pivotTable",
        json!([{"role": "Rows", "field": "Product[Category]"}, {"role": "Rows", "field": "Sales[Region]"},
               {"role": "Values", "field": "[Total]"}, {"role": "Values", "field": "[Share]"}]),
    );
    let column = add(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Series", "field": "Product[Category]"},
               {"role": "Y", "field": "[Total]"}]),
    );
    let sorted = add(
        &mut s,
        "Main",
        "clusteredBarChart",
        by("Sales[Product]", "[Units]"),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": sorted, "field": "[Units]", "direction": "desc"}),
    );
    add(&mut s, "Main", "lineChart", by("Sales[Day]", "[Lines]"));
    add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "Sales[Region]"}]),
    );
    add(&mut s, "Main", "pieChart", by("Product[Category]", "[R1]"));
    // page 2: filters, top N, items with no data, a percentage
    let top = add(
        &mut s,
        "More",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": "More", "visual": top, "field": "Sales[Product]", "top": 5, "by": "[Total]"}),
    );
    let measure = add(
        &mut s,
        "More",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "Product[Category]"},
               {"role": "Values", "field": "[Units]"}]),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": "More", "visual": measure, "field": "[Units]", "op": ">", "value": 200}),
    );
    let basic = add(
        &mut s,
        "More",
        "clusteredColumnChart",
        by("Product[Category]", "[Lines]"),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": "More", "visual": basic, "field": "Sales[Region]", "in": ["R1", "R3"]}),
    );
    let nodata = add(
        &mut s,
        "More",
        "clusteredBarChart",
        by("Product[Product]", "[R1]"),
    );
    run(
        &mut s,
        "visual.show_items_no_data",
        json!({"page": "More", "visual": nodata, "role": "Category", "show": true}),
    );
    let pct = add(&mut s, "More", "pieChart", by("Sales[Region]", "[Units]"));
    run(
        &mut s,
        "visual.show_value_as",
        json!({"page": "More", "visual": pct, "role": "Y", "index": 0, "as": "percent_of_grand_total"}),
    );
    add(
        &mut s,
        "More",
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Columns", "field": "Product[Category]"},
               {"role": "Values", "field": "[Units]"}]),
    );
    run(
        &mut s,
        "page.filter",
        json!({"page": "More", "field": "Sales[Qty]", "op": ">=", "value": 3}),
    );
    // a reader's selections on page 1: a slicer value, then a data point of the column chart
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_set", "page": "Main", "visual": slicer, "values": ["R0", "R2", "R4"]}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "select", "page": "Main", "visual": column, "point": [{"c": 0, "v": "R2"}]}),
    );
    s
}

/// Snapshots of `s` until every visual has its data (the time budget may leave some for later).
fn settled(s: &Session, limits: &crate::SnapshotLimits) -> Value {
    let mut snap = s.snapshot_with(limits);
    for _ in 0..50 {
        if !crate::watch::data_pending(&snap) {
            break;
        }
        snap = s.snapshot_with(limits);
    }
    snap
}

/// The data of every visual with the old order (row-by-row first) and the new one, each on a
/// fresh session.
fn old_and_new(make: &dyn Fn() -> Session) -> (Visuals, Visuals) {
    let limits = crate::SnapshotLimits::default();
    let old = {
        let s = make();
        super::set_row_by_row_first(true);
        let snap = settled(&s, &limits);
        super::set_row_by_row_first(false);
        all_data(&snap)
    };
    let new = all_data(&settled(&make(), &limits));
    (old, new)
}

/// Whether `a` and `b` are the same JSON, numbers within a relative 1e-12: real-number sums
/// differ in their last digits with the order rows are added in (the storage engine adds them in
/// parallel, with compensated sums: `docs/dev/engine.md`, "Sums of doubles").
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
            _ => x == y,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, a)| y.get(k).is_some_and(|b| same(a, b)))
        }
        _ => a == b,
    }
}

fn assert_same(old: &[(String, Value)], new: &[(String, Value)]) {
    assert_eq!(old.len(), new.len());
    let mut ok = 0;
    for ((id, a), (_, b)) in old.iter().zip(new) {
        assert!(same(a, b), "{id}: old\n{a}\nnew\n{b}");
        if a["status"] == "ok" {
            ok += 1;
        }
    }
    // the report computes: the comparison is not of errors
    assert!(
        ok >= old.len().saturating_sub(1),
        "{ok} of {} visuals ok",
        old.len()
    );
}

#[test]
fn a_varied_report_gives_the_same_data_through_the_storage_engine() {
    let (old, new) = old_and_new(&|| report(3000));
    assert_same(&old, &new);
}

#[test]
fn a_varied_report_on_stored_data_gives_the_same_data_through_the_storage_engine() {
    let dir = TempDir::new("engine-grid-stored");
    let path = dir.path().join("grid.pbix");
    {
        let mut s = report(3000);
        run(&mut s, "file.save_as", json!({"path": path, "overwrite": true}));
    }
    let open = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        s
    };
    let (old, new) = old_and_new(&open);
    assert_same(&old, &new);
}

/// A table over the row-by-row evaluator's cap: its visuals are drawn from the storage engine
/// (before, every visual over it was an error naming the cap).
#[test]
fn a_visual_over_a_table_larger_than_the_row_cap_draws_its_values() {
    let mut s = model(500);
    let first = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    let card = add(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Units]"}]),
    );
    let table = add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "[Lines]"}]),
    );
    let pairs = add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "Sales[Region]"}]),
    );
    let capped = crate::SnapshotLimits {
        data_table_rows: 100,
        ..crate::SnapshotLimits::default()
    };
    let snap = settled(&s, &capped);
    let d = find(&snap, &card);
    assert_eq!(d["status"], "ok", "{d}");
    // Qty is 1 to 9 by row number: 55 rows of each full cycle of 9 sum to 45
    let units = d["rows"][0][0].as_f64().unwrap_or_default();
    assert!(units > 500.0, "{d}");
    let t = find(&snap, &table);
    assert_eq!(t["status"], "ok", "{t}");
    let lines: f64 = t["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[1].as_f64())
        .sum();
    assert_eq!(lines, 500.0, "{t}");
    // columns of two tables only: their combinations come from the row-by-row evaluator, which
    // says why it gives none rather than another list
    let p = find(&snap, &pairs);
    assert_eq!(p["status"], "error", "{p}");
    assert!(
        p["reason"]
            .as_str()
            .unwrap_or_default()
            .contains("several tables"),
        "{p}"
    );
    // the same values as without the cap
    let free = settled(&model_again(&s), &crate::SnapshotLimits::default());
    assert_eq!(find(&free, &card)["rows"], d["rows"]);
}

/// A measure adding a difference of products (`Price * Qty - Price * 2`) on the canvas: a table,
/// a matrix with subtotals under a filter and a card give the row-by-row evaluator's values, and
/// the Performance analyzer names the path, scanned once for all the cells of a table.
#[test]
fn margins_of_visuals_come_from_grouped_sums_shared_by_their_cells() {
    let _evaluator = crate::preview::by_evaluator();
    let build = || {
        let mut s = model(500);
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "Margin",
                   "expression": "SUMX(Sales, Sales[Price] * Sales[Qty] - Sales[Price] * 2)"}),
        );
        let page = s
            .report
            .as_ref()
            .map(|r| r.pages[0].name.clone())
            .unwrap_or_default();
        let table = add(
            &mut s,
            &page,
            "tableEx",
            json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "[Margin]"}]),
        );
        let matrix = add(
            &mut s,
            &page,
            "pivotTable",
            json!([{"role": "Rows", "field": "Product[Category]"}, {"role": "Rows", "field": "Sales[Region]"},
                   {"role": "Values", "field": "[Margin]"}]),
        );
        run(
            &mut s,
            "visual.filter",
            json!({"page": page, "visual": matrix, "field": "Sales[Qty]", "in": [2, 3, 7]}),
        );
        let card = add(
            &mut s,
            &page,
            "card",
            json!([{"role": "Values", "field": "[Margin]"}]),
        );
        (s, [table, matrix, card])
    };
    let limits = crate::SnapshotLimits::default();
    let (mut s, names) = build();
    super::set_cells_off(true);
    let got = settled(&s, &limits);
    super::general::set_storage_engine(false);
    let (reference, others) = build();
    let want = settled(&reference, &limits);
    super::general::set_storage_engine(true);
    for (a, b) in names.iter().zip(&others) {
        let (got, want) = (find(&got, a), find(&want, b));
        assert_eq!(got["status"], "ok", "{got}");
        assert_eq!(got["rows"], want["rows"]);
        assert_eq!(got["totals"], want["totals"]);
    }
    run(&mut s, "perf.start", json!({}));
    run(&mut s, "dax.clear_cache", json!({}));
    let out = run(
        &mut s,
        "perf.refresh",
        json!({"visual": names[0], "requests": true}),
    );
    super::set_cells_off(false);
    let requests = out["visuals"][0]["detail"]["requests"].as_array().cloned();
    let terms: Vec<Value> = requests
        .into_iter()
        .flatten()
        .filter(|r| r["kind"] == "terms")
        .collect();
    assert!(terms.len() > 2, "one per cell: {out}");
    assert!(terms.iter().all(|r| r["answered"] == true), "{terms:?}");
    let scanned = terms.iter().filter(|r| r["cache"] == "miss").count();
    assert!(scanned < terms.len() - 1, "the cells share a scan: {terms:?}");
}

/// The same session's report on a fresh session (nothing cached).
fn model_again(s: &Session) -> Session {
    let mut t = model(500);
    t.report = s.report.clone();
    t
}

/// `Sales` of 25,000 rows and a table of its 25,000 ids: more grouping combinations than the
/// general evaluator takes for one visual.
fn ids() -> (Session, String) {
    ids_of(25_000)
}

/// `Sales` of `n` rows and a table of its `n` ids and units.
fn ids_of(n: usize) -> (Session, String) {
    let mut s = model(n);
    let first = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    let v = add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Id]"}, {"role": "Values", "field": "[Units]"}]),
    );
    (s, v)
}

/// A visual the storage engine refuses falls back to the row-by-row evaluator: under the cap it
/// gives the values, over it the reason names the cap instead of showing anything else.
#[test]
fn the_row_cap_applies_only_to_the_row_by_row_fallback() {
    let _evaluator = crate::preview::by_evaluator();
    let (s, v) = ids();
    let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["total_rows"], 25_000, "{}", d["total_rows"]);

    let (s, v) = ids();
    let capped = crate::SnapshotLimits {
        data_table_rows: 10_000,
        ..crate::SnapshotLimits::default()
    };
    super::set_cells_off(true);
    let d = find(&settled(&s, &capped), &v);
    super::set_cells_off(false);
    assert_eq!(d["status"], "unsupported", "{d}");
    let reason = d["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("combinations"), "{reason}");
    assert!(reason.contains("10000 rows (preview limit)"), "{reason}");
}

/// The row-by-row fallback reads a table whole (its rows streamed a block at a time) and caps
/// the groups it makes instead: over that cap the reason names it.
#[test]
fn the_row_by_row_fallback_caps_its_groups() {
    let _evaluator = crate::preview::by_evaluator();
    let (s, v) = ids_of(60_000);
    super::set_cells_off(true);
    super::set_first_rows(Some(false));
    let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
    super::set_cells_off(false);
    super::set_first_rows(None);
    assert_eq!(d["status"], "unsupported", "{d}");
    let reason = d["reason"].as_str().unwrap_or_default();
    assert!(reason.contains("combinations"), "{reason}");
    assert!(reason.contains("groups (preview limit)"), "{reason}");
}

/// The time cap counts the evaluation, not the load of the model's data: a visual whose table
/// (Power Query, 200,000 rows) takes longer to load than the cap is evaluated, not stopped.
#[test]
fn the_time_cap_does_not_count_loading_the_data() {
    let mut s = model(200_000);
    let first = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    let v = add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Units]"}]),
    );
    // (the cap is this test thread's)
    crate::preview::set_time_cap(Some(std::time::Duration::from_millis(200)));
    let snap = settled(&s, &crate::SnapshotLimits::default());
    crate::preview::set_time_cap(None);
    let d = find(&snap, &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["total_rows"], 23, "{}", d["total_rows"]);
}

/// Under a memory limit the fallback's groups are counted against it instead of capped: a
/// visual over the cap draws when the limit admits its groups, and names the limit when not.
#[test]
fn under_a_memory_limit_the_fallback_makes_the_groups_it_admits() {
    let _evaluator = crate::preview::by_evaluator();
    let roomy: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    roomy.set_limit(Some(4 << 30));
    let (s, v) = ids_of(60_000);
    s.preview.set_memory_pool(roomy);
    let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["total_rows"], 60_000, "{}", d["total_rows"]);
    assert_eq!(
        roomy.stats().class(bicraft_mem::Class::Query),
        0,
        "the groups' reservation is given back"
    );

    let tight: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    tight.set_limit(Some(64 << 20));
    let (s, v) = ids_of(200_000);
    s.preview.set_memory_pool(tight);
    super::set_cells_off(true);
    super::set_first_rows(Some(false));
    let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
    super::set_cells_off(false);
    super::set_first_rows(None);
    assert_ne!(d["status"], "ok", "{d}");
    let reason = d["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("needs more memory than the limit admits"),
        "{reason}"
    );

    // (the table that session holds counts against the limit)
    drop(s);
    // and its values computed over all its rows at once; its first rows alone are admitted
    tight.set_limit(Some(8 << 20));
    for first in [false, true] {
        let (s, v) = ids_of(200_000);
        s.preview.set_memory_pool(tight);
        super::set_first_rows((!first).then_some(false));
        let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
        super::set_first_rows(None);
        assert_eq!(d["status"] == "ok", first, "{}", d["reason"]);
        if first {
            assert_eq!(d["total_rows_over"], 1000, "{}", d["total_rows"]);
            assert_eq!(tight.stats().class(bicraft_mem::Class::Query), 0);
        }
    }
}

/// Rows `offset` to `offset + limit` of visual `v` of page `Main`, as `visual.rows` gives them.
fn window(s: &mut Session, v: &str, offset: usize, limit: usize) -> Value {
    let r = run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": v, "offset": offset, "limit": limit}),
    );
    r["data"].clone()
}

/// `whole` and `first`, a visual's data from its whole result and from its first rows: the same,
/// but that the second may only say how many rows the result has more than.
fn first_of_the_same(whole: &Value, first: &Value) -> bool {
    let mut f = first.clone();
    if f["total_rows"].is_null() {
        let (total, over) = (whole["total_rows"].as_u64(), f["total_rows_over"].as_u64());
        if f["truncated"] != true || over.is_none() || over >= total {
            return false;
        }
        f["total_rows"] = whole["total_rows"].clone();
        if let Some(o) = f.as_object_mut() {
            o.remove("total_rows_over");
        }
    }
    same(whole, &f)
}

/// A table's first rows, made without its others, are those its whole result gives, whatever its
/// fields, order and filters: same rows in the same order, same total row, same count (or a lower
/// one it says it passes), in the snapshot and in each window.
#[test]
fn the_first_rows_of_a_table_are_those_of_its_whole_result() {
    let _evaluator = crate::preview::by_evaluator();
    let tables: [&[&str]; 9] = [
        &["Sales[Id]"],
        &["Sales[Region]", "Sales[Day]", "Sales[Product]"],
        &["Product[Category]", "Sales[Qty]", "Sales[Amount]"],
        &["Sales[Amount]", "Product[Product]", "Sales[Region]"],
        &["Sales[Day]", "Sales[Product]", "Sales[Region]", "[Total]"],
        &["Sales[Id]", "Product[Category]", "[Average]", "[Lines]"],
        &[
            "Sales[Product]",
            "Sales[Qty]",
            "Sum(Sales[Price])",
            "Max(Sales[Day])",
        ],
        &["[Units]", "Sales[Region]", "Sales[Amount]", "[Products]"],
        &["Sales[Day]", "Sales[Region]", "[R1]"],
    ];
    let mut s = model(3_000);
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    let mut visuals = Vec::new();
    for (i, fields) in tables.into_iter().enumerate() {
        let list: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let kind = match (fields.len(), i % 3) {
            (1, _) => "slicer",
            (_, 0) => "multiRowCard",
            _ => "tableEx",
        };
        // its fields' order, then sorted by each field, both ways, with and without a filter
        for sort in 0..=fields.len() {
            for (dir, filter) in [("asc", false), ("desc", true)] {
                let v = add(&mut s, "Main", kind, json!(list));
                if let Some(f) = sort.checked_sub(1).and_then(|k| fields.get(k)) {
                    run(
                        &mut s,
                        "visual.set_sort",
                        json!({"page": "Main", "visual": v, "field": f, "direction": dir}),
                    );
                }
                if filter {
                    run(
                        &mut s,
                        "visual.filter",
                        json!({"page": "Main", "visual": v, "field": "Sales[Region]", "in": ["R1", "R3", null]}),
                    );
                }
                visuals.push((v, format!("{fields:?} by {sort} {dir}")));
            }
        }
    }
    // what reads every row: a filter on a measure, a value shown as a part of the total
    let rest = [("[Units]", "visual.filter"), ("[Lines]", "visual.show_value_as")];
    for (value, how) in rest {
        let v = add(
            &mut s,
            "Main",
            "tableEx",
            json!([{"role": "Values", "field": "Sales[Id]"}, {"role": "Values", "field": value}]),
        );
        let p = match how {
            "visual.filter" => json!({"page": "Main", "visual": v, "field": value, "op": ">", "value": 7}),
            _ => {
                json!({"page": "Main", "visual": v, "role": "Values", "index": 1, "as": "percent_of_grand_total"})
            }
        };
        run(&mut s, how, p);
        visuals.push((v, format!("{value} {how}")));
    }
    // (few rows given: every table has more)
    let limits = crate::SnapshotLimits {
        data_rows_per_visual: 40,
        ..crate::SnapshotLimits::default()
    };
    let snaps: Vec<Value> = [false, true]
        .map(|always| {
            super::set_first_rows(Some(always));
            settled(&s, &limits)
        })
        .into();
    let mut uncounted = 0;
    for (i, (v, what)) in visuals.iter().enumerate() {
        let mut pairs = vec![(find(&snaps[0], v), find(&snaps[1], v))];
        for (offset, limit) in [(0, 7), (35, 11), (150, 100), (100_000, 5)] {
            let [whole, first] = [false, true].map(|always| {
                super::set_first_rows(Some(always));
                // the windows of every other table are not cut from a result kept (a "Show value
                // as" reads them from there only)
                let alone = i % 2 == 1 && !what.ends_with("show_value_as");
                crate::visual_rows::set_keep_none(always && alone);
                window(&mut s, v, offset, limit)
            });
            pairs.push((whole, first));
        }
        crate::visual_rows::set_keep_none(false);
        for (whole, first) in pairs {
            assert_eq!(whole["status"], "ok", "{what}: {whole}");
            assert!(first_of_the_same(&whole, &first), "{what}:\n{whole}\n{first}");
            uncounted += usize::from(first["total_rows"].is_null());
        }
    }
    super::set_first_rows(None);
    assert!(uncounted > 0, "no table's rows were made without counting them");
}

/// A whole result kept as columns gives the windows, the searches and the counts of the one written
/// row by row, whatever its fields, order and filters (values that tie, blanks, a column sorted by
/// another, a dimension that lacks some keys, numbers too large for a double).
#[test]
fn a_whole_result_kept_as_columns_gives_the_same_windows() {
    let tables: [&[&str]; 13] = [
        &["Sales[Id]"],
        &["Product[Product]"],
        &["Product[Product]", "Sales[Qty]", "[Units]"],
        &["Sales[Region]"],
        &["Sales[Amount]"],
        &["Product[Category]"],
        &["Sales[Day]"],
        &["Sales[Region]", "Sales[Day]", "Sales[Product]"],
        &["Sales[Id]", "Product[Category]", "[Total]"],
        &["Product[Category]", "[Average]", "Sales[Id]", "[Net]"],
        &["Sales[Day]", "Sales[Product]", "Sales[Region]", "[Mixed]"],
        &["Sales[Id]", "[Last day]", "Sum(Sales[Price])"],
        &["Sales[Region]", "Sales[Big]", "[R1]"],
    ];
    let mut s = model(3_000);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (id, p) in [
        ("page.rename", json!({"page": page, "display_name": "Main"})),
        // (negative for some rows)
        (
            "measure.add",
            json!({"table": "Sales", "name": "Net", "expression": "[Total] - 4 * [Cost]"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Big", "data_type": "int64",
                   "expression": "9007199254740990 + Sales[Id]"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Place", "data_type": "int64",
                   "expression": "10 - VALUE(RIGHT(Product[Category], 1))"}),
        ),
        (
            "column.set",
            json!({"table": "Product", "name": "Product", "sort_by_column": "Place"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let mut visuals = Vec::new();
    for fields in tables {
        let list: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        for sort in 0..=fields.len() {
            for (dir, filter) in [("asc", false), ("desc", true)] {
                let kind = if fields.len() == 1 {
                    "listSlicer"
                } else {
                    "tableEx"
                };
                let v = add(&mut s, "Main", kind, json!(list));
                let at = json!({"page": "Main", "visual": v});
                let with = |more: Value| {
                    let mut p = at.clone();
                    let more = more.as_object().cloned().unwrap_or_default();
                    p.as_object_mut().unwrap().extend(more);
                    p
                };
                if let Some(f) = sort.checked_sub(1).and_then(|k| fields.get(k)) {
                    run(
                        &mut s,
                        "visual.set_sort",
                        with(json!({"field": f, "direction": dir})),
                    );
                }
                if filter {
                    let keep = json!({"field": "Sales[Region]", "in": ["R1", "R3", null]});
                    run(&mut s, "visual.filter", with(keep));
                }
                visuals.push((v, format!("{fields:?} by {sort} {dir}")));
            }
        }
    }
    let before = super::columns::columns_made();
    for (v, what) in &visuals {
        for (offset, limit, search) in [
            (0, 7, None),
            (35, 11, None),
            (150, 100, None),
            (2_995, 50, None),
            (100_000, 5, None),
            (0, 40, Some("1")),
            (3, 40, Some("blank")),
        ] {
            let [rows, columns] = [true, false].map(|off| {
                super::columns::set_columns_off(off);
                let p =
                    json!({"page": "Main", "visual": v, "offset": offset, "limit": limit, "search": search});
                run(&mut s, "visual.rows", p)["data"].to_string()
            });
            assert!(rows.contains("\"status\":\"ok\""), "{what}: {rows}");
            assert_eq!(rows, columns, "{what} from {offset}, {search:?}");
        }
    }
    let made = super::columns::columns_made() - before;
    // (values that are dates and ties of a slicer's own are written row by row)
    assert!(made * 3 > visuals.len() * 2, "{made} of {}", visuals.len());
}

/// A table of more rows than the evaluators hold draws its first rows on the canvas, those its
/// export writes, in its order and with its total row, and scrolls through them.
#[test]
fn a_detail_table_past_the_caps_shows_its_first_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model(60_000);
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    let tables: [(&[&str], &str); 4] = [
        (&["Sales[Id]", "Sales[Product]", "Sales[Day]"], "Sales[Id]"),
        (&["Sales[Day]", "Sales[Id]", "[Units]"], "Sales[Day]"),
        (
            &["Sales[Id]", "Product[Category]", "[Units]", "[Total]"],
            "[Total]",
        ),
        (&["Sales[Id]", "[Average]"], "Sales[Id]"),
    ];
    for (fields, sort) in tables {
        let list: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let v = add(&mut s, "Main", "tableEx", json!(list));
        run(
            &mut s,
            "visual.set_sort",
            json!({"page": "Main", "visual": v, "field": sort, "direction": "desc"}),
        );
        super::set_cells_off(true);
        super::set_first_rows(Some(false));
        let refused = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
        super::set_first_rows(None);
        assert_eq!(refused["status"], "unsupported", "{fields:?}: {refused}");
        let d = find(&settled(&s, &crate::SnapshotLimits::default()), &v);
        assert_eq!(d["status"], "ok", "{fields:?}: {}", d["reason"]);
        assert_eq!(d["truncated"], true, "{fields:?}");
        let rows = d["rows"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 1_000, "{fields:?}");
        let over = d["total_rows"].as_u64().or(d["total_rows_over"].as_u64());
        assert!(over.is_some_and(|n| n >= 1_000), "{fields:?}: {over:?}");
        // the total row is the whole table's
        let units = fields.iter().position(|f| *f == "[Units]");
        if let Some(k) = units {
            let all: u64 = (1..=60_000u64).map(|i| i % 9 + 1).sum();
            assert_eq!(
                d["totals"][k].as_f64(),
                Some(all as f64),
                "{fields:?}: {}",
                d["totals"]
            );
        }
        // the rows of the export, wherever they are read from
        let dir = TempDir::new("first-rows");
        let out = dir.path().join("t.csv");
        let e = run(
            &mut s,
            "visual.export_data",
            json!({"page": "Main", "visual": v, "out": out.to_string_lossy()}),
        );
        let export = std::fs::read_to_string(&out).unwrap();
        let lines: Vec<&str> = export.lines().skip(1).collect();
        assert!(lines.len() >= 5_000, "{e}");
        for offset in [0, 990, 4_321] {
            let w = window(&mut s, &v, offset, 20);
            assert_eq!(w["status"], "ok", "{fields:?}: {}", w["reason"]);
            let got = w["rows"].as_array().cloned().unwrap_or_default();
            assert_eq!(got.len(), 20, "{fields:?} from {offset}");
            assert!(same(&w["totals"], &d["totals"]), "{fields:?} from {offset}");
            for (k, r) in got.iter().enumerate() {
                if let Some(first) = rows.get(offset + k) {
                    assert!(same(r, first), "{fields:?} row {}: {r} {first}", offset + k);
                }
                // (a whole number is written as it is)
                let id = fields.iter().position(|f| *f == "Sales[Id]").unwrap();
                let cell = lines[offset + k].split([',', ';']).nth(id).unwrap_or_default();
                assert_eq!(cell, r[id].to_string(), "{fields:?} row {}", offset + k);
            }
        }
        super::set_cells_off(false);
    }
}

/// A table of more rows than the evaluators hold is shown when a column read from a file has blanks, which have
/// a code of their own beside that of no value: its rows are in order, each once.
#[test]
fn a_detail_table_with_blanks_from_a_file_shows_its_first_rows() {
    let dir = TempDir::new("first-rows-blanks");
    let n = 60_000u32;
    let lines = (1..=n).map(|i| match i % 3 {
        0 => format!("{i},\n"),
        _ => format!("{i},{}\n", i * 7_919 % 60_013),
    });
    let csv = dir.path().join("t.csv");
    std::fs::write(&csv, format!("Id,Seconds\n{}", lines.collect::<String>())).unwrap();
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\"]), \
         Headers = Table.PromoteHeaders(Source), \
         Typed = Table.TransformColumnTypes(Headers, {{{{\"Id\", Int64.Type}}, {{\"Seconds\", Int64.Type}}}}) in Typed",
        csv.to_string_lossy().replace('\\', "/")
    );
    let file = dir.path().join("t.pbix");
    let root = dir.path().to_string_lossy().into_owned();
    let mut s = crate::Session::new();
    run(&mut s, "model.new", json!({"name": "Blanks", "culture": "en-US"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Calls", "m": m, "data_root": root.clone()}),
    );
    run(&mut s, "report.new", json!({}));
    run(
        &mut s,
        "file.save_as",
        json!({"path": file.to_string_lossy(), "data_root": root}),
    );
    run(&mut s, "file.open", json!({"path": file.to_string_lossy()}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone()).unwrap();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    let v = add(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Calls[Seconds]"}, {"role": "Values", "field": "Calls[Id]"}]),
    );
    super::set_cells_off(true);
    let windows: Vec<Value> = [0, 4_990].map(|from| window(&mut s, &v, from, 20)).into();
    super::set_cells_off(false);
    for (w, from) in windows.iter().zip([0u64, 4_990]) {
        assert_eq!(w["status"], "ok", "from {from}: {}", w["reason"]);
        let ids: Vec<u64> = w["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                assert!(r[0].is_null(), "{r}");
                r[1].as_u64().unwrap()
            })
            .collect();
        // (one row in three is blank, and the blanks come first)
        let want: Vec<u64> = (from + 1..=from + 20).map(|k| k * 3).collect();
        assert_eq!(ids, want, "from {from}");
    }
}
