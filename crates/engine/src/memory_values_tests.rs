//! Columns that keep their values as the backup stores them (`docs/dev/memory-and-files.md`, "Values read when a
//! query needs them"), on a star of our own whose order numbers are nearly all distinct:
//! what counts, groups or sums reads no value; what needs values reads them one at a time; a
//! dictionary that cannot be read, or not within the limit, is an error of the query that needs
//! it, and the session goes on.

use std::path::Path;
use std::sync::Arc;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::memory_budget_tests::{memory, run};
use crate::Session;
use crate::tempdir::TempDir;

const ORDERS: usize = 6_000;
const CUSTOMERS: usize = 300;

/// The order number of row `i`: every tenth row repeats the one before.
fn order(i: usize) -> String {
    let i = if i % 10 == 9 { i - 1 } else { i };
    format!("SO-{:06}-{:07}", (i * 7_919) % 100_003, i)
}

fn customer(i: usize) -> usize {
    (i * 31) % CUSTOMERS
}

fn amount(i: usize) -> usize {
    (i * 13) % 997
}

/// `Orders` (order number, customer, amount) and `Customer` (key, segment), saved at `path`.
fn build(path: &Path) {
    build_with(path, "");
}

/// [`build`], each order number followed by `pad`.
fn build_with(path: &Path, pad: &str) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Orders"}));
    let rows = |rows: Vec<String>| rows.join(", ");
    let orders = rows(
        (0..ORDERS)
            .map(|i| format!("{{\"{}{pad}\", {}, {}}}", order(i), customer(i), amount(i)))
            .collect(),
    );
    let customers = rows(
        (0..CUSTOMERS)
            .map(|k| format!("{{{k}, \"G{}\"}}", k % 4))
            .collect(),
    );
    for (name, columns, rows) in [
        (
            "Orders",
            "Order = text, CustomerKey = Int64.Type, Amount = Int64.Type",
            orders,
        ),
        ("Customer", "CustomerKey = Int64.Type, Segment = text", customers),
    ] {
        run(
            &mut s,
            "table.import",
            json!({"name": name, "m": format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source")}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Orders[CustomerKey]", "to": "Customer[CustomerKey]"}),
    );
    run(&mut s, "file.save_as", json!({ "path": path }));
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    s
}

/// The rows of `q`'s only result, or its error.
fn rows(s: &mut Session, q: &str) -> Result<Value, String> {
    let v = s.execute("dax.evaluate", &json!({ "query": q }))?;
    match v["results"][0]["rows"].clone() {
        Value::Null => panic!("{q}: {v}"),
        rows => Ok(rows),
    }
}

/// Of the columns the session holds, those with values read from their dictionary, and those with
/// every value written out.
fn read_values(s: &Session) -> (Vec<String>, Vec<String>) {
    let st = s.preview.lock();
    let (mut read, mut written) = (Vec::new(), Vec::new());
    for ((t, c), d) in &st.columns {
        let Ok(d) = d else { continue };
        if d.values.read_bytes() > 0 {
            read.push(format!("{t}[{c}]"));
        }
        if d.values.written_out() {
            written.push(format!("{t}[{c}]"));
        }
    }
    (read, written)
}

const DISTINCT: &str =
    "EVALUATE ROW(\"d\", DISTINCTCOUNT(Orders[Order]), \"n\", COUNTROWS(Orders), \"a\", SUM(Orders[Amount]))";
const BY_SEGMENT: &str = "EVALUATE SUMMARIZECOLUMNS(Customer[Segment], \"d\", DISTINCTCOUNT(Orders[Order]), \"a\", SUM(Orders[Amount])) ORDER BY Customer[Segment]";

/// What [`DISTINCT`] and [`BY_SEGMENT`] answer, by hand.
fn expected() -> [Value; 2] {
    let of = |keep: &dyn Fn(usize) -> bool| {
        let rows = || (0..ORDERS).filter(|i| keep(customer(*i)));
        let distinct: std::collections::HashSet<String> = rows().map(order).collect();
        (distinct.len(), rows().count(), rows().map(amount).sum::<usize>())
    };
    let (d, n, a) = of(&|_| true);
    let segments: Vec<Value> = (0..4)
        .map(|g| {
            let (d, _, a) = of(&|c| c % 4 == g);
            json!({"Customer[Segment]": format!("G{g}"), "[d]": d, "[a]": a})
        })
        .collect();
    [json!([{"[d]": d, "[n]": n, "[a]": a}]), json!(segments)]
}

/// What the session keeps is counted the same while a query runs: what the queries before it added
/// to the columns (an index of their values, their numbers) does not leave the count.
#[test]
fn what_queries_added_to_the_columns_stays_counted_during_the_next_one() {
    let dir = TempDir::new("values-counted");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    rows(&mut s, BY_SEGMENT).unwrap();
    let columns = |s: &Session, grown: bool| {
        let mut st = s.preview.lock();
        let st = &mut *st;
        st.memory.column_bytes(&st.columns, grown)
    };
    let before = columns(&s, true);
    let one = order(1_234);
    let q =
        format!("EVALUATE ROW(\"a\", CALCULATE(SUM(Orders[Amount]), TREATAS({{\"{one}\"}}, Orders[Order])))");
    rows(&mut s, &q).unwrap();
    // (as while the next one runs: nothing was counted since this one ended but by it)
    let during = columns(&s, false);
    let after = columns(&s, true);
    assert!(
        after > before + 4 * 5_400,
        "the query made an index: {before}, {after}"
    );
    assert!(during <= before, "it counts that itself: {before}, {during}");
    assert_eq!(columns(&s, false), after);
}

#[test]
fn counting_and_grouping_read_no_value_and_others_read_them_where_they_are() {
    let dir = TempDir::new("values-read");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let [distinct, by_segment] = expected();
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    assert_eq!(rows(&mut s, BY_SEGMENT).unwrap(), by_segment);
    let (read, _) = read_values(&s);
    let orders: Vec<&String> = read.iter().filter(|c| c.starts_with("orders[order]")).collect();
    assert!(orders.is_empty(), "values read to count them: {read:?}");
    // values shown, compared, searched and ordered
    let one = order(1_234);
    let of_one: usize = (0..ORDERS).filter(|i| order(*i) == one).map(amount).sum();
    assert_eq!(
        rows(
            &mut s,
            &format!("EVALUATE ROW(\"a\", CALCULATE(SUM(Orders[Amount]), Orders[Order] = \"{one}\"))")
        )
        .unwrap(),
        json!([{ "[a]": of_one }])
    );
    let mut all: Vec<String> = (0..ORDERS).map(order).collect();
    all.sort();
    all.dedup();
    assert_eq!(
        rows(
            &mut s,
            "EVALUATE ROW(\"lo\", MIN(Orders[Order]), \"hi\", MAX(Orders[Order]))"
        )
        .unwrap(),
        json!([{"[lo]": all.first(), "[hi]": all.last()}])
    );
    let found: Vec<Value> = all
        .iter()
        .filter(|o| o.contains("-0001"))
        .map(|o| json!({ "Orders[Order]": o }))
        .collect();
    assert_eq!(
        rows(
            &mut s,
            "EVALUATE FILTER(VALUES(Orders[Order]), CONTAINSSTRING(Orders[Order], \"-0001\")) ORDER BY Orders[Order]"
        )
        .unwrap(),
        json!(found)
    );
    let last: Vec<Value> = all
        .iter()
        .rev()
        .take(3)
        .map(|o| json!({ "Orders[Order]": o }))
        .collect();
    assert_eq!(
        rows(
            &mut s,
            "EVALUATE TOPN(3, VALUES(Orders[Order]), Orders[Order], DESC) ORDER BY Orders[Order] DESC"
        )
        .unwrap(),
        json!(last)
    );
    let (read, written) = read_values(&s);
    assert!(read.iter().any(|c| c.starts_with("orders[order]")), "{read:?}");
    assert!(written.is_empty(), "every value written out: {written:?}");
}

/// What reads every value of a file on several threads gives them in the order of their codes; texts
/// read again and again are written out, but where they would take much of a memory budget.
#[test]
fn values_read_together_or_again_are_those_read_one_by_one() {
    let dir = TempDir::new("values-again");
    let path = dir.join("orders.pbix");
    build(&path);
    for (budget, kept) in [
        (None, true),
        (Some(ORDERS * 64 * 40), true),
        // (a quarter of it holds neither the letters nor where each text ends)
        (Some(ORDERS * 100), false),
    ] {
        let mut s = open(&path);
        memory(&mut s, json!({ "budget": budget }));
        let search = "EVALUATE FILTER(VALUES(Orders[Order]), CONTAINSSTRING(Orders[Order], \"-0001\")) ORDER BY Orders[Order]";
        let found = rows(&mut s, search).unwrap();
        let d = {
            let st = s.preview.lock();
            let of_order = st.columns.iter().find(|((_, c), _)| c == "order");
            of_order.and_then(|(_, d)| d.as_ref().ok().cloned()).unwrap()
        };
        let one_by_one: Vec<CellValue> = d.values.cells().map(|v| v.into_owned()).collect();
        let searched = |v: &CellValue| matches!(v, CellValue::Text(t) if t.contains("-0001"));
        assert!(
            d.values
                .each(searched)
                .into_iter()
                .eq(one_by_one.iter().map(searched))
        );
        d.values.decoded_often();
        assert_eq!(rows(&mut s, search).unwrap(), found);
        assert_eq!(!read_values(&s).1.is_empty(), kept, "budget {budget:?}");
        assert!(d.values.cells().map(|v| v.into_owned()).eq(one_by_one));
    }
}

/// The memory budget counts what the columns take at every request: the texts written out are added up
/// once, not each time (10 M names: 95 ms of every answer, however small).
#[test]
fn texts_written_out_are_added_up_once() {
    let dir = TempDir::new("values-sized");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    memory(&mut s, json!({ "budget": ORDERS * 64 * 40 }));
    let search = "EVALUATE FILTER(VALUES(Orders[Order]), CONTAINSSTRING(Orders[Order], \"-0001\")) ORDER BY Orders[Order]";
    let found = rows(&mut s, search).unwrap();
    {
        let st = s.preview.lock();
        let of_order = st.columns.iter().find(|((_, c), _)| c == "order");
        let d = of_order.and_then(|(_, d)| d.as_ref().ok()).unwrap();
        d.values.decoded_often();
    }
    assert_eq!(rows(&mut s, search).unwrap(), found);
    assert!(!read_values(&s).1.is_empty());
    let sized = || super::store::SIZED.with(std::cell::Cell::get);
    let before = sized();
    for _ in 0..3 {
        assert_eq!(rows(&mut s, DISTINCT).unwrap(), expected()[0]);
    }
    assert_eq!(sized(), before);
}

/// The texts written out take their letters and four bytes each, and stand in for the dictionary they
/// come from; let go of, they are read from it again.
#[test]
fn texts_written_out_take_the_place_of_their_dictionary() {
    let dir = TempDir::new("values-texts");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    memory(&mut s, json!({ "budget": ORDERS * 64 * 40 }));
    let search = "EVALUATE FILTER(VALUES(Orders[Order]), CONTAINSSTRING(Orders[Order], \"-0001\")) ORDER BY Orders[Order]";
    let found = rows(&mut s, search).unwrap();
    let of_order = |s: &Session| {
        let st = s.preview.lock();
        let of_order = st.columns.iter().find(|((_, c), _)| c == "order");
        Arc::clone(of_order.and_then(|(_, d)| d.as_ref().ok()).unwrap())
    };
    let one_by_one: Vec<CellValue> = {
        let d = of_order(&s);
        d.values.decoded_often();
        d.values.cells().map(|v| v.into_owned()).collect()
    };
    for _ in 0..2 {
        assert_eq!(rows(&mut s, search).unwrap(), found);
    }
    let d = of_order(&s);
    assert!(d.values.written_out());
    let letters: usize = one_by_one
        .iter()
        .map(|v| if let CellValue::Text(t) = v { t.len() } else { 0 })
        .sum();
    assert_eq!(d.values.read_bytes(), letters + 4 * one_by_one.len());
    let same = |d: &super::store::ColData| {
        assert!(
            d.values
                .cells()
                .map(|v| v.into_owned())
                .eq(one_by_one.iter().cloned())
        );
        for (code, v) in one_by_one.iter().enumerate() {
            d.values.with(code, |read| assert_eq!(read, v));
        }
    };
    same(&d);
    // (one nothing else holds)
    let mut own = store(&s).column("Orders", "Order", ORDERS).ok().unwrap();
    own.values.read().unwrap();
    own.values.keep_read_again();
    assert!(own.values.held_twice() > 0);
    own.values.forget_dictionary();
    assert_eq!((own.values.held_twice(), own.values.unread()), (0, 0));
    same(&own);
    assert!(own.values.forget_read() > 0 && own.values.read_bytes() == 0);
    same(&own);
    assert!(!own.values.written_out());
}

/// The start of a text that is all ASCII is no reason to write the texts out; one that is not is decoded whole, whatever is
/// read of it, and counts as such.
#[test]
fn texts_decoded_whole_for_their_start_are_written_out() {
    let dir = TempDir::new("values-starts");
    for (pad, whole) in [("", false), ("é", true)] {
        let path = dir.join(format!("orders{}.pbix", pad.len()));
        build_with(&path, pad);
        let mut s = open(&path);
        rows(&mut s, "EVALUATE ROW(\"n\", COUNTROWS(Orders))").unwrap();
        let d = store(&s).column("Orders", "Order", ORDERS).ok().unwrap();
        d.values.read().unwrap();
        let (n, before) = (d.values.len(), d.values.counted());
        assert!(d.values.decoded(0..n, Some(60)).is_some());
        assert_eq!(d.values.counted() > before, whole, "{pad}");
    }
}

/// A short list of combinations that took a scan of many rows is kept for the next query.
#[test]
fn few_combinations_of_many_rows_are_listed_once() {
    let dir = TempDir::new("values-listed");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let q = "EVALUATE TOPN(50, SUMMARIZECOLUMNS(Orders[CustomerKey], TREATAS({5}, Orders[Amount])), Orders[CustomerKey], ASC) ORDER BY Orders[CustomerKey]";
    let mut keys: Vec<usize> = (0..ORDERS).filter(|i| amount(*i) == 5).map(customer).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut scanned = || {
        let r = run(&mut s, "dax.evaluate", json!({"query": q, "detail": true}));
        let listed: Vec<usize> = r["results"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["Orders[CustomerKey]"].as_u64().unwrap() as usize)
            .collect();
        assert_eq!(listed, keys);
        r["detail"]["rows_scanned"].as_u64().unwrap()
    };
    assert!(scanned() >= ORDERS as u64);
    assert_eq!(scanned(), 0);
}

#[test]
fn a_budget_smaller_than_the_values_counts_and_groups_them() {
    let dir = TempDir::new("values-budget");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    // a text and its cell take 64 bytes
    let budget = ORDERS * 64 / 4;
    memory(&mut s, json!({ "budget": budget }));
    let [distinct, by_segment] = expected();
    for _ in 0..2 {
        assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
        assert_eq!(rows(&mut s, BY_SEGMENT).unwrap(), by_segment);
        run(&mut s, "dax.clear_cache", json!({}));
    }
    let m = memory(&mut s, json!({}));
    assert_eq!(m["refused"], 0, "{m}");
    assert!(m["column_bytes"].as_u64().unwrap() <= budget as u64, "{m}");
}

/// The values read one over the other are those read one by one, also when reading one reads another.
#[test]
fn a_text_read_over_the_last_one_is_the_columns() {
    let dir = TempDir::new("values-over");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let [distinct, _] = expected();
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    let d = store(&s).column("Orders", "Order", ORDERS).ok().unwrap();
    let last = d.values.len() - 1;
    for code in 0..=last + 2 {
        d.values.with(code, |v| {
            let other = d.values.with(last - code.min(last), CellValue::clone);
            assert_eq!(other, *d.values.cell(last - code.min(last)));
            assert_eq!(*v, *d.values.cell(code), "code {code}");
        });
    }
    assert!(!d.values.written_out());
}

const MAX: &str = "EVALUATE ROW(\"hi\", MAX(Orders[Order]))";

fn store(s: &Session) -> Arc<super::store::VertipaqStore> {
    match &s.preview.lock().store {
        Some(Ok(store)) => Arc::clone(store),
        _ => panic!("no store"),
    }
}

#[test]
fn a_damaged_dictionary_fails_the_queries_that_need_it_until_it_is_read_again() {
    let dir = TempDir::new("values-damaged");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let [distinct, by_segment] = expected();
    // the columns are read, their values are not
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    let store = store(&s);
    let mut kept = Vec::new();
    store.change_dictionary("Orders", "Order", |b| {
        kept = b.to_vec();
        let n = b.len();
        b[n / 4..].fill(0xff);
    });
    for _ in 0..2 {
        let e = rows(&mut s, MAX).unwrap_err();
        assert!(!e.is_empty());
        // what needs no value of it answers
        assert_eq!(rows(&mut s, BY_SEGMENT).unwrap(), by_segment);
    }
    // nothing computed from the values that were not read stays
    store.change_dictionary("Orders", "Order", |b| b.copy_from_slice(&kept));
    let hi = (0..ORDERS).map(order).max();
    assert_eq!(rows(&mut s, MAX).unwrap(), json!([{ "[hi]": hi }]));
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
}

#[test]
fn a_dictionary_over_the_memory_limit_is_refused_and_the_session_goes_on() {
    let dir = TempDir::new("values-limit");
    let path = dir.join("orders.pbix");
    build_with(&path, &"-".repeat(40));
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    let mut s = Session::new();
    s.preview.lock().memory.pool = Some(pool);
    run(&mut s, "file.open", json!({ "path": path }));
    let [distinct, _] = expected();
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    // what the dictionary takes, without the columns beside it
    let mut dictionary = 0;
    store(&s).change_dictionary("Orders", "Order", |b| dictionary = b.len());
    pool.set_limit(Some(dictionary));
    let e = rows(&mut s, MAX).unwrap_err();
    assert!(e.contains("limit"), "{e}");
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    pool.set_limit(None);
    let hi = (0..ORDERS).map(order).max().unwrap() + &"-".repeat(40);
    assert_eq!(rows(&mut s, MAX).unwrap(), json!([{ "[hi]": hi }]));
}

/// A dictionary whose texts do not follow one another in the order of their handles is read whole:
/// each value is the one its handle names.
#[test]
fn a_dictionary_out_of_order_is_read_whole() {
    let dir = TempDir::new("values-order");
    let path = dir.join("orders.pbix");
    // over one page of texts (2^19 characters)
    let pad = "-".repeat(90);
    build_with(&path, &pad);
    let mut s = open(&path);
    let texts = |b: &[u8]| match bicraft_vertipaq::parse_dictionary(b).unwrap().values {
        bicraft_vertipaq::DictionaryValues::Text(t) => t,
        other => panic!("{other:?}"),
    };
    let (mut before, mut after, mut moved) = (Vec::new(), Vec::new(), 0);
    let [distinct, _] = expected();
    assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
    // the handles (offset and page, 4 bytes each) end the file: the first one of the second page
    // before all the others
    store(&s).change_dictionary("Orders", "Order", |b| {
        before = texts(b);
        let handles = b.len() - before.len() * 8;
        moved = b[handles..].chunks(8).position(|h| h[4] == 1).unwrap();
        b[handles..handles + (moved + 1) * 8].rotate_right(8);
        after = texts(b);
    });
    assert_eq!(after[0], before[moved]);
    for at in [0, 1, moved - 1, moved, moved + 1, before.len() - 1] {
        let (stored, shown) = (&before[at], &after[at]);
        let of: usize = (0..ORDERS)
            .filter(|i| stored.starts_with(&order(*i)))
            .map(amount)
            .sum();
        let q = format!("EVALUATE ROW(\"a\", CALCULATE(SUM(Orders[Amount]), Orders[Order] = \"{shown}\"))");
        assert_eq!(rows(&mut s, &q).unwrap(), json!([{ "[a]": of }]), "{at}");
    }
    assert_eq!(read_values(&s).1, ["orders[order]"]);
}

/// The maps of a relationship's keys stay when the columns they were made from are evicted.
#[test]
fn relationship_maps_outlive_their_columns() {
    let dir = TempDir::new("values-rels");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let [distinct, by_segment] = expected();
    assert_eq!(rows(&mut s, BY_SEGMENT).unwrap(), by_segment);
    let builds = s.preview.lock().rel_indexes.builds;
    assert!(builds > 0);
    memory(&mut s, json!({ "budget": ORDERS * 6, "query_budget": 0 }));
    for _ in 0..3 {
        run(&mut s, "dax.clear_cache", json!({}));
        assert_eq!(rows(&mut s, DISTINCT).unwrap(), distinct);
        run(&mut s, "dax.clear_cache", json!({}));
        assert_eq!(rows(&mut s, BY_SEGMENT).unwrap(), by_segment);
    }
    let m = memory(&mut s, json!({}));
    assert!(m["evictions"].as_u64().unwrap() > 0, "{m}");
    assert_eq!(s.preview.lock().rel_indexes.builds, builds, "{m}");
}

/// Under a cap that does not hold a pair per row, a distinct count under filters is made with its
/// filters applied first instead of a scan grouped by them.
#[test]
fn a_distinct_count_whose_pairs_do_not_fit_filters_first() {
    let dir = TempDir::new("values-pairs");
    let path = dir.join("orders.pbix");
    build(&path);
    let q =
        "EVALUATE ROW(\"d\", CALCULATE(DISTINCTCOUNT(Orders[Order]), Customer[Segment] IN {\"G1\", \"G3\"}))";
    let odd: std::collections::HashSet<String> =
        (0..ORDERS).filter(|i| customer(*i) % 2 == 1).map(order).collect();
    let mut s = open(&path);
    // (16 bytes a pair)
    memory(&mut s, json!({ "query_budget": ORDERS * 16 }));
    super::general::storage::set_dense_distinct_limit(0);
    let r = rows(&mut s, q);
    super::general::storage::set_dense_distinct_limit(64 << 20);
    assert_eq!(r.unwrap(), json!([{ "[d]": odd.len() }]));
}

/// The row-by-row evaluator counts codes without the values, and reserves what it takes per row:
/// beyond the memory limit the visual is refused, naming it.
#[test]
fn the_row_by_row_evaluator_keeps_to_the_memory_limit() {
    let dir = TempDir::new("values-rows");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.lock().memory.pool = Some(pool);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Orders", "name": "Numbers", "expression": "DISTINCTCOUNT(Orders[Order])"}),
    );
    run(&mut s, "page.add", json!({"display_name": "P"}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Customer[Segment]"}, {"role": "Values", "field": "[Numbers]"}]}),
    )["visual"]
        .clone();
    let shown = |s: &mut Session, rows: usize| {
        let window = json!({"page": "P", "visual": v, "offset": 0, "limit": rows});
        run(s, "visual.rows", window)["data"].clone()
    };
    crate::preview::set_row_by_row_first(true);
    // the columns' codes fit, a group and a flag per row beside them do not
    pool.set_limit(Some(ORDERS * 5));
    let refused = shown(&mut s, 99);
    pool.set_limit(None);
    let by_row = shown(&mut s, 100);
    let read = read_values(&s);
    crate::preview::set_row_by_row_first(false);
    assert_eq!(by_row["status"], "ok", "{by_row}");
    assert_eq!(by_row["rows"], shown(&mut s, 100)["rows"]);
    assert_eq!(by_row["rows"][0][1], expected()[1][0]["[d]"], "{by_row}");
    assert!(!read.0.contains(&"orders[order]".into()), "values read: {read:?}");
    let why = refused["reason"].to_string();
    assert!(
        why.contains("to group its rows") && why.contains("over the memory limit"),
        "{refused}"
    );
    assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 0);
}

/// A grouping larger than the cache of the storage engine does not empty it: the small results
/// kept before it still answer.
#[test]
fn a_large_grouping_leaves_the_small_results_kept() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("values-cache");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    // the cache takes a quarter of it, less than the sums of every order number (24 bytes each)
    memory(&mut s, json!({ "budget": ORDERS * 60, "query_budget": 0 }));
    let small = |g: usize| {
        format!("EVALUATE ROW(\"a\", CALCULATE(SUM(Orders[Amount]), Customer[Segment] = \"G{g}\"))")
    };
    rows(&mut s, &small(1)).unwrap();
    let large = "EVALUATE ROW(\"n\", COUNTROWS(FILTER(SUMMARIZECOLUMNS(Orders[Order], \"a\", SUM(Orders[Amount])), [a] >= 0)))";
    let orders: std::collections::HashSet<String> = (0..ORDERS).map(order).collect();
    assert_eq!(rows(&mut s, large).unwrap(), json!([{ "[n]": orders.len() }]));
    let v = run(&mut s, "dax.evaluate", json!({"query": small(2), "detail": true}));
    let of: usize = (0..ORDERS).filter(|i| customer(*i) % 4 == 2).map(amount).sum();
    assert_eq!(v["results"][0]["rows"], json!([{ "[a]": of }]));
    let requests = v["detail"]["requests"].as_array().unwrap();
    let sums: Vec<&Value> = requests.iter().filter(|r| r["kind"] == "aggregate").collect();
    assert!(
        !sums.is_empty() && sums.iter().all(|r| r["cache"] == "hit"),
        "{requests:?}"
    );
}

/// Whether a dimension has a blank row is told without reading the fact table's key again.
#[test]
fn a_dimension_is_listed_without_the_facts_key_read_again() {
    let dir = TempDir::new("values-orphans");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let q = "EVALUATE VALUES(Customer[Segment]) ORDER BY Customer[Segment]";
    let listed = rows(&mut s, q).unwrap();
    let key = ("orders".to_string(), "customerkey".to_string());
    assert!(s.preview.lock().columns.contains_key(&key), "read to tell it");
    // as the budget evicts them, and the caches cleared
    s.preview.lock().columns.clear();
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(rows(&mut s, q).unwrap(), listed);
    assert!(!s.preview.lock().columns.contains_key(&key));
}

/// A condition on a large column asks whether two of its values are equal: that takes a few bytes a
/// value, not the index of the values by key, and says what the index says.
#[test]
fn a_condition_on_many_values_makes_no_index_of_them() {
    let dir = TempDir::new("values-keys");
    let path = dir.join("orders.pbix");
    build(&path);
    let mut s = open(&path);
    let q = "EVALUATE ROW(\"n\", CALCULATE(COUNTROWS(Orders), Orders[Amount] * 2 > 1000), \"t\", CALCULATE(COUNTROWS(Orders), LEFT(Orders[Order], 4) = \"SO-0\"))";
    let count = |keep: &dyn Fn(usize) -> bool| (0..ORDERS).filter(|i| keep(*i)).count();
    let expected = json!([{
        "[n]": count(&|i| amount(i) * 2 > 1000),
        "[t]": count(&|i| order(i).starts_with("SO-0")),
    }]);
    assert_eq!(rows(&mut s, q).unwrap(), expected);
    let st = s.preview.lock();
    for column in ["amount", "order"] {
        let d = st.columns.get(&("orders".to_string(), column.to_string()));
        let d = d.unwrap().as_ref().unwrap();
        let derived = d.derived.get();
        assert!(derived.index.get().is_none(), "{column}");
        assert_eq!(derived.keys.get(), Some(&d.values.present()), "{column}");
    }
}

/// Counting the rows of a table reads a column the question reads too, or its smallest one: never the
/// order numbers, its first column, that nothing asks for (G776).
#[test]
fn rows_are_counted_without_a_large_column_nothing_asks_for() {
    let dir = TempDir::new("values-counted");
    let path = dir.join("orders.pbix");
    build(&path);
    let sum = |keep: &dyn Fn(usize) -> bool| (0..ORDERS).filter(|i| keep(*i)).map(amount).sum::<usize>();
    let count = |keep: &dyn Fn(usize) -> bool| (0..ORDERS).filter(|i| keep(*i)).count();
    let segments = |of: &dyn Fn(usize) -> usize| -> Value {
        let row = |g| json!({"Customer[Segment]": format!("G{g}"), "[n]": of(g)});
        (0..4).map(row).collect()
    };
    for (q, expected) in [
        (
            "EVALUATE ROW(\"n\", SUMX(FILTER(Orders, Orders[Amount] >= 500), Orders[Amount]))",
            json!([{"[n]": sum(&|i| amount(i) >= 500)}]),
        ),
        (
            "EVALUATE ROW(\"n\", COUNTROWS(Orders))",
            json!([{ "[n]": ORDERS }]),
        ),
        (
            "EVALUATE ROW(\"n\", COUNTROWS(FILTER(Orders, Orders[Amount] >= 500)))",
            json!([{"[n]": count(&|i| amount(i) >= 500)}]),
        ),
        (
            "EVALUATE SUMMARIZECOLUMNS(Customer[Segment], \"n\", COUNTROWS(Orders)) ORDER BY Customer[Segment]",
            segments(&|g| count(&|i| customer(i) % 4 == g)),
        ),
        (
            "EVALUATE SUMMARIZECOLUMNS(Customer[Segment], \"n\", CALCULATE(SUM(Orders[Amount]), Orders[Amount] > 9)) ORDER BY Customer[Segment]",
            segments(&|g| sum(&|i| customer(i) % 4 == g && amount(i) > 9)),
        ),
    ] {
        let mut s = open(&path);
        assert_eq!(rows(&mut s, q).unwrap(), expected, "{q}");
        let st = s.preview.lock();
        let read: Vec<&(String, String)> = st.columns.keys().collect();
        assert!(!read.iter().any(|(_, c)| c == "order"), "{q}: {read:?}");
    }
}
