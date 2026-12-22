//! Tests of DAX text comparisons against Power BI Desktop 2.161.732.0's recorded answers
//! (tests/desktop/dax_text_case.json, docs/formats/export-data.md "DAX comparisons of text"): the
//! order of accents other than acute, grave, circumflex and diaeresis, Greek and Cyrillic case
//! pairs, the spelling of texts a query computes, and how `IN`, `CONTAINS`, `LOOKUPVALUE`,
//! filters by value, `TREATAS`, `INTERSECT`, `EXCEPT` and `TOPN` match texts; then
//! (tests/desktop/dax_text_more.json) combining marks, several marks on one letter, tuples on the
//! left of `IN`, variables computed from columns, and the arguments `VALUES` refuses.

use serde_json::{Value, json};

use crate::Session;

fn doc() -> Value {
    serde_json::from_str(include_str!("../tests/desktop/dax_text_case.json")).unwrap()
}

fn more_doc() -> Value {
    serde_json::from_str(include_str!("../tests/desktop/dax_text_more.json")).unwrap()
}

fn col_doc() -> Value {
    serde_json::from_str(include_str!("../tests/desktop/dax_text_col.json")).unwrap()
}

/// The word number (1-based) of a stored value: the first word equal to it up to ASCII case, as
/// the column keeps the first spelling loaded.
fn number_of(words: &[Option<String>], v: Option<&str>) -> u64 {
    let i = words
        .iter()
        .position(|w| match (w.as_deref(), v) {
            (Some(w), Some(v)) => w.eq_ignore_ascii_case(v),
            (None, None) => true,
            _ => false,
        })
        .unwrap_or_else(|| panic!("{v:?} is not a word"));
    i as u64 + 1
}

/// `order` (word numbers) with each run of neighbours equal under DAX's `=` put in one order of
/// our own (the blank first, then by code points): Desktop's engine sorted such texts in no order
/// a rule was found for, so only the order between texts `=` tells apart is compared.
fn up_to_ties(words: &[Option<String>], order: &[u64]) -> Vec<u64> {
    use super::V;
    let val = |n: u64| words[n as usize - 1].clone().map_or(V::Blank, V::Text);
    let mut out: Vec<u64> = Vec::with_capacity(order.len());
    let mut run: Vec<u64> = Vec::new();
    for &n in order {
        if let Some(&last) = run.last()
            && super::compares(super::TextOrder::default(), "=", &val(last), &val(n)) != Some(true)
        {
            run.sort_by_key(|n| words[*n as usize - 1].clone());
            out.append(&mut run);
        }
        run.push(n);
    }
    run.sort_by_key(|n| words[*n as usize - 1].clone());
    out.append(&mut run);
    out
}

/// `ORDER BY` a stored text column, both ways, sorts as Desktop's engine did once it had loaded
/// the column itself (tests/desktop/dax_text_col.json: 1,409 texts, every pair of combining marks
/// on one letter in both orders, marks with no letter, U+034F, Greek, Cyrillic, ligatures): in
/// DAX's order, the one `<` and `=` follow (cedilla before double acute, U+034F passed over, `ǎ`
/// as `a` with a caron, `ά` next to `α`, `і` between `и` and `й`), texts equal under `=` together.
/// With the storage engine on and off.
#[test]
fn order_by_a_stored_text_column_follows_desktops_own_sort() {
    let doc = col_doc();
    let words = words(&doc);
    let mut s = words_session(&doc);
    let mut wrong = Vec::new();
    for storage in [true, false] {
        super::set_storage_engine(storage);
        for (by, key) in [("", "order_by_asc"), (" DESC", "order_by_desc")] {
            let q = format!("EVALUATE VALUES(Words[Word])\nORDER BY Words[Word]{by}");
            let v = s.execute("dax.evaluate", &json!({"query": q})).unwrap();
            let got: Vec<u64> = v["results"][0]["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| number_of(&words, r.as_object().unwrap().values().next().unwrap().as_str()))
                .collect();
            let want: Vec<u64> = doc[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_u64().unwrap())
                .collect();
            let (mut got_t, mut want_t) = (up_to_ties(&words, &got), up_to_ties(&words, &want));
            if by == " DESC" {
                // the runs of equal texts are kept in our own order, ascending
                got_t = up_to_ties(&words, &got.iter().rev().copied().collect::<Vec<_>>());
                want_t = up_to_ties(&words, &want.iter().rev().copied().collect::<Vec<_>>());
            }
            if got_t != want_t {
                let at = got_t.iter().zip(&want_t).position(|(g, w)| g != w).unwrap_or(0);
                let show = |o: &[u64]| -> Vec<Option<String>> {
                    o.iter()
                        .skip(at)
                        .take(6)
                        .map(|n| words[*n as usize - 1].clone())
                        .collect()
                };
                wrong.push(format!(
                    "ORDER BY{by} (storage engine {storage}), from {at} of {}:\n  got  {:?}\n  want {:?}",
                    want_t.len(),
                    show(&got_t),
                    show(&want_t)
                ));
            }
        }
    }
    super::set_storage_engine(true);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The sort order BIcraft's PBIX writer stores for a text column (its attribute hierarchy, which
/// Power BI Desktop 2.161.732.0 sorts the column by until it loads the table itself) is Desktop's
/// own sort of the column once loaded (tests/desktop/dax_text_col.json `order_by_asc`, 1,409
/// texts), texts equal under DAX's `=` together: read back from the saved file.
#[test]
fn the_sort_order_a_written_pbix_stores_is_desktops_own() {
    let doc = col_doc();
    let words = words(&doc);
    let mut s = words_session(&doc);
    let dir = crate::tempdir::TempDir::new("g53-stored-order");
    let path = dir.path().join("col.pbix");
    s.execute("file.save_as", &json!({"path": path, "overwrite": true}))
        .unwrap();
    let pkg = bicraft_opc::Package::open(&path).unwrap();
    let editor = bicraft_pbix::structural::DataModelEditor::open(
        &pkg.get(bicraft_pbix::DATA_MODEL).unwrap().data,
        &Default::default(),
    )
    .unwrap();
    let got: Vec<u64> = editor
        .column_sort_order("Words", "Word")
        .unwrap()
        .iter()
        .map(|v| match v {
            bicraft_vertipaq::CellValue::Text(t) => number_of(&words, Some(t.as_str())),
            bicraft_vertipaq::CellValue::Null => number_of(&words, None),
            other => panic!("{other:?} is not a word"),
        })
        .collect();
    let want: Vec<u64> = doc["order_by_asc"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap())
        .collect();
    let (got_t, want_t) = (up_to_ties(&words, &got), up_to_ties(&words, &want));
    if let Some(at) = got_t.iter().zip(&want_t).position(|(g, w)| g != w) {
        let show = |o: &[u64]| -> Vec<Option<String>> {
            o.iter()
                .skip(at)
                .take(6)
                .map(|n| words[*n as usize - 1].clone())
                .collect()
        };
        panic!(
            "stored order from {at} of {}:\n  got  {:?}\n  want {:?}",
            want_t.len(),
            show(&got_t),
            show(&want_t)
        );
    }
    assert_eq!(got_t.len(), want_t.len());
}

/// A table visual sorted by a stored text column, each way, and its Export data list the texts as
/// Desktop's table visual and its export did (tests/desktop/dax_text_col.json `visual_asc`,
/// `visual_desc`), texts equal under DAX's `=` together.
#[test]
fn a_visual_sorted_by_a_text_column_and_its_export_follow_desktop() {
    let doc = col_doc();
    let words = words(&doc);
    let mut s = words_session(&doc);
    s.execute("report.new", &json!({})).unwrap();
    let v = s
        .execute(
            "visual.add",
            &json!({"page": "Page 1", "visual_type": "tableEx", "x": 0, "y": 0, "width": 500,
                    "height": 680, "fields": [{"role": "Values", "field": "Words[Word]"}]}),
        )
        .unwrap();
    let v = v["visual"].as_str().unwrap().to_string();
    let dir = std::env::temp_dir().join(format!("bicraft-col-sort-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut wrong = Vec::new();
    for (direction, key) in [("asc", "visual_asc"), ("desc", "visual_desc")] {
        s.execute(
            "visual.set_sort",
            &json!({"page": "Page 1", "visual": v, "field": "Words[Word]", "direction": direction}),
        )
        .unwrap();
        let out = dir.join(format!("{direction}.csv"));
        s.execute(
            "visual.export_data",
            &json!({"visual": v, "out": out.display().to_string()}),
        )
        .unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        let got: Vec<u64> = text
            .trim_start_matches('\u{feff}')
            .split_terminator("\r\n")
            .skip(1)
            .map(|l| {
                let v = match l.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
                    Some(q) => Some(q.replace("\"\"", "\"")),
                    None if l.is_empty() => None,
                    None => Some(l.to_string()),
                };
                // the `'` an export puts before a text starting with `=`, `-`, `+` or `@`
                let unquoted = v.as_deref().and_then(|v| v.strip_prefix('\''));
                match unquoted {
                    Some(u)
                        if words.iter().any(|w| w.as_deref() == Some(u))
                            && u.starts_with(['=', '-', '+', '@']) =>
                    {
                        number_of(&words, Some(u))
                    }
                    _ => number_of(&words, v.as_deref()),
                }
            })
            .collect();
        let want: Vec<u64> = doc[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap())
            .collect();
        let rev = |o: &[u64]| -> Vec<u64> {
            if direction == "desc" {
                o.iter().rev().copied().collect()
            } else {
                o.to_vec()
            }
        };
        let (got_t, want_t) = (up_to_ties(&words, &rev(&got)), up_to_ties(&words, &rev(&want)));
        if got_t != want_t {
            let at = got_t.iter().zip(&want_t).position(|(g, w)| g != w).unwrap_or(0);
            let show = |o: &[u64]| -> Vec<Option<String>> {
                o.iter()
                    .skip(at)
                    .take(6)
                    .map(|n| words[*n as usize - 1].clone())
                    .collect()
            };
            wrong.push(format!(
                "sorted {direction}, from {at} of {} ({} exported):\n  got  {:?}\n  want {:?}",
                want_t.len(),
                got_t.len(),
                show(&got_t),
                show(&want_t)
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `MIN`, `MAX`, `MINX`, `MAXX`, `TOPN` and a sorted `CONCATENATEX` over two values of a stored
/// column answer as Desktop's engine did (tests/desktop/dax_text_col.json `probes`: pairs the
/// order the file held and DAX's order tell apart), with the storage engine on and off. Over two
/// values equal under DAX's `=`, Desktop's answers followed its own order of equal texts, which
/// changed from one load to the next: there `MIN` and `MAX` are the two values, one each.
#[test]
fn min_max_and_topn_of_a_stored_column_follow_desktop() {
    use super::V;
    let doc = col_doc();
    let mut s = words_session(&doc);
    let mut wrong = Vec::new();
    for storage in [true, false] {
        super::set_storage_engine(storage);
        for p in doc["probes"].as_array().unwrap() {
            let raw: Vec<&str> = p["values"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let vals: Vec<String> = raw.iter().map(|v| lit(v)).collect();
            let [a, b] = raw[..] else {
                continue;
            };
            let tie = super::compares(
                super::TextOrder::default(),
                "=",
                &V::Text(a.into()),
                &V::Text(b.into()),
            ) == Some(true);
            let filter = format!(", Words[Word] IN {{{}}}", vals.join(", "));
            let t = format!("CALCULATETABLE(VALUES(Words[Word]){filter})");
            let q = format!(
                "EVALUATE ROW(\"min\", CALCULATE(MIN(Words[Word]){filter}), \"max\", \
             CALCULATE(MAX(Words[Word]){filter}), \"minx\", MINX({t}, Words[Word]), \"maxx\", \
             MAXX({t}, Words[Word]), \"topasc\", CONCATENATEX(TOPN(1, {t}, Words[Word], ASC), \
             Words[Word], \"|\"), \"topdesc\", CONCATENATEX(TOPN(1, {t}, Words[Word], DESC), \
             Words[Word], \"|\"), \"cat\", CONCATENATEX({t}, Words[Word], \"|\", Words[Word], ASC))"
            );
            let v = s.execute("dax.evaluate", &json!({"query": q})).unwrap();
            let r = &v["results"][0]["rows"][0];
            if tie {
                let (min, max) = (&r["[min]"], &r["[max]"]);
                if min == max || ![a, b].contains(&min.as_str().unwrap_or_default()) {
                    wrong.push(format!(
                        "{vals:?} (storage engine {storage}): MIN {min}, MAX {max}; Desktop {}, {}",
                        p["min"], p["max"]
                    ));
                }
                continue;
            }
            for k in ["min", "max", "minx", "maxx", "topasc", "topdesc", "cat"] {
                if r[format!("[{k}]")] != p[k] {
                    wrong.push(format!(
                        "{k} of {vals:?} (storage engine {storage}): got {}, Desktop {}",
                        r[format!("[{k}]")],
                        p[k]
                    ));
                }
            }
        }
    }
    super::set_storage_engine(true);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn words(doc: &Value) -> Vec<Option<String>> {
    doc["words"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().map(str::to_string))
        .collect()
}

fn lit(w: &str) -> String {
    format!("\"{}\"", w.replace('"', "\"\""))
}

/// A session holding the model the queries ran on: table `Words` (`Word`, `N`), the words stored
/// as an import, and table `Pairs` (`A`, `B`, `N`) when the record has its rows.
fn words_session(doc: &Value) -> Session {
    let rows: Vec<String> = words(doc)
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("{{{}, {n}}}", lit(w)),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    let mut s = Session::new();
    let mut cmds = vec![
        ("model.new", json!({"name": "Case"})),
        (
            "table.import",
            json!({"name": "Words", "m": format!(
                "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})", rows.join(", "))}),
        ),
    ];
    if let Some(pairs) = doc["pairs"].as_array() {
        let rows: Vec<String> = pairs
            .iter()
            .zip(1..)
            .map(|(p, n)| {
                let (a, b) = (p[0].as_str().unwrap(), p[1].as_str().unwrap());
                format!("{{{}, {}, {n}}}", lit(a), lit(b))
            })
            .collect();
        cmds.push((
            "table.import",
            json!({"name": "Pairs", "m": format!(
                "#table(type table [A = text, B = text, N = Int64.Type], {{{}}})", rows.join(", "))}),
        ));
    }
    for (id, p) in cmds {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

/// DAX `<` and `=` order and equate the other accents, Greek and Cyrillic as Desktop's engine
/// did: accents compared after the letters (acute, grave, dot, circumflex, diaeresis, caron,
/// breve, macron, tilde, ring, ogonek, double acute, then cedilla and stroke where a letter has
/// them), `ı` between `i` and `í`, a decomposed accent equal to its precomposed letter, `ά`
/// next to `α`, `ς` equal to `σ`, `ё` next to `е`, `ґ`, `і` and `ї` in the Ukrainian alphabet's
/// places.
#[test]
fn text_order_of_other_accents_and_scripts_follows_desktop() {
    assert_order_follows(&doc());
}

/// DAX `<` and `=` order and equate combining marks as Desktop's engine did: each mark after a
/// letter in its own place (cedilla between ogonek and double acute, the marks below after those
/// above), several marks on one letter as the sum of their weights in either order (`e` + U+0335
/// equal to `ế`), some precomposed letters outside Latin Extended-A in their own places (`ả` after
/// `a` + U+0309, `ạ` equal to `a` + U+0324), U+034F passed over, a mark after no letter after the
/// same text with the mark on its letter; accents on two letters compare from the left.
#[test]
fn text_order_of_combining_marks_follows_desktop() {
    assert_order_follows(&more_doc());
}

/// Every pair of the record's words compares under `<` and `=` as its groups say, and `MINX`,
/// `MAXX`, a sorted `CONCATENATEX` over each tie set and `ORDER BY` answer as Desktop did.
fn assert_order_follows(doc: &Value) {
    use super::V;
    let words = words(doc);
    let mut group = vec![usize::MAX; words.len()];
    for (g, ns) in doc["groups"].as_array().unwrap().iter().enumerate() {
        for n in ns.as_array().unwrap() {
            group[n.as_u64().unwrap() as usize - 1] = g;
        }
    }
    let val = |w: &Option<String>| w.clone().map_or(V::Blank, V::Text);
    let mut wrong = Vec::new();
    for (i, a) in words.iter().enumerate() {
        for (j, b) in words.iter().enumerate() {
            let want = group[i].cmp(&group[j]);
            let lt = super::compares(super::TextOrder::default(), "<", &val(a), &val(b));
            let eq = super::compares(super::TextOrder::default(), "=", &val(a), &val(b));
            if lt != Some(want.is_lt()) || eq != Some(want.is_eq()) {
                wrong.push(format!("{a:?} {b:?}: Desktop {want:?}, lt {lt:?} eq {eq:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} pairs differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
    // MINX, MAXX, a sorted CONCATENATEX and ORDER BY answer as Desktop did
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Order"})).unwrap();
    let rows = |s: &mut Session, q: &str| -> Vec<Value> {
        let v = s.execute("dax.evaluate", &json!({"query": q})).unwrap();
        v["results"][0]["rows"].as_array().cloned().unwrap_or_default()
    };
    for t in doc["ties"].as_array().unwrap() {
        let set: Vec<String> = t["set"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| format!("({})", lit(w.as_str().unwrap())))
            .collect();
        let set = format!("{{{}}}", set.join(", "));
        let q = format!(
            "EVALUATE ROW(\"min\", MINX({set}, [Value]), \"max\", MAXX({set}, [Value]), \"asc\", \
             CONCATENATEX({set}, [Value], \"|\", [Value], ASC), \"desc\", CONCATENATEX({set}, [Value], \"|\", [Value], DESC))"
        );
        let r = &rows(&mut s, &q)[0];
        for k in ["min", "max", "asc", "desc"] {
            assert_eq!(r[format!("[{k}]")], t[k], "{k} of {}", t["set"]);
        }
    }
    let table: Vec<String> = words
        .iter()
        .zip(1..)
        .map(|(w, n)| format!("({}, {n})", w.as_deref().map_or("BLANK()".to_string(), lit)))
        .collect();
    let table = format!("{{{}}}", table.join(", "));
    for (k, by) in [("asc", "[Value1]"), ("desc", "[Value1] DESC")] {
        let q = format!("EVALUATE {table}\nORDER BY {by}, [Value2]");
        let got: Vec<Value> = rows(&mut s, &q).iter().map(|r| r["[Value2]"].clone()).collect();
        assert_eq!(Value::Array(got), doc[format!("order_by_{k}")], "ORDER BY {by}");
    }
}

/// A cell as compared: numbers as `f64` (the engine answers whole numbers as integers).
fn cell(v: &Value) -> Value {
    match v.as_f64() {
        Some(x) if v.is_number() => json!(x),
        _ => v.clone(),
    }
}

/// Every recorded query answers as Desktop's engine did, with the storage engine on and off:
/// texts a query computes take one spelling per stored value (the first met; `INTERSECT` the
/// second table's); a model column compared with a constant (`=`, `==`, `<>`, `IN`, `CONTAINS`,
/// `CONTAINSROW`, `LOOKUPVALUE`, a filter argument) matches it as the column stores texts (en-US:
/// ASCII case only), as `TREATAS` and `INTERSECT` always do; other comparisons, ranges and `TOPN`'s
/// ties go by `=` (case ignored in every script).
#[test]
fn text_matching_and_spelling_follow_desktops_answers() {
    assert_cases_follow(&doc());
}

/// The record's other queries answer as Desktop's engine did, with the storage engine on and
/// off: a stored column against a decomposed constant matches it as stored (only the same code
/// points, ASCII case aside) and by `=` once computed; tuples of model columns on the left of `IN`
/// against constants match each column's texts as stored, and by `=` against a row's values or
/// computed texts; a variable computed from columns compares by `=`, one computed from constants
/// as a constant; `VALUES`, `ALL` and `ALLNOBLANKROW` of a table expression or a variable are
/// refused.
#[test]
fn combining_marks_tuples_variables_and_values_follow_desktops_answers() {
    assert_cases_follow(&more_doc());
}

/// Each recorded case answers with the recorded rows, or is refused where Desktop refused it.
fn assert_cases_follow(doc: &Value) {
    let mut s = words_session(doc);
    let mut wrong = Vec::new();
    for storage in [true, false] {
        super::set_storage_engine(storage);
        for c in doc["cases"].as_array().unwrap() {
            let q = c["query"].as_str().unwrap();
            let got = s.execute("dax.evaluate", &json!({"query": q}));
            if c["error"] == json!(true) {
                if got.is_ok() {
                    wrong.push(format!(
                        "{q} (storage engine {storage}): an answer, Desktop refused it"
                    ));
                }
                continue;
            }
            let got = match got {
                Ok(v) => v,
                Err(e) => {
                    wrong.push(format!("{q} (storage engine {storage}): {e}"));
                    continue;
                }
            };
            let mut rows: Vec<Value> = got["results"][0]["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|r| Value::Array(r.as_object().unwrap().values().map(cell).collect()))
                .collect();
            let mut want: Vec<Value> = c["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| Value::Array(r.as_array().unwrap().iter().map(cell).collect()))
                .collect();
            // these records' `ORDER BY Words[Word]` came from a file BIcraft wrote, opened without
            // loading the table again: the engine sorted by the order the file held, BIcraft's own
            // (docs/formats/export-data.md); Desktop's own sort is checked from dax_text_col.json
            // by `order_by_a_stored_text_column_follows_desktops_own_sort`
            if q.contains("ORDER BY Words[Word]") {
                continue;
            }
            // TOPN returns its rows in no stated order
            if q.contains("TOPN(") && !q.contains("ORDER BY") {
                rows.sort_by_key(Value::to_string);
                want.sort_by_key(Value::to_string);
            }
            if rows != want {
                wrong.push(format!(
                    "{q} (storage engine {storage}):\n  got  {}\n  want {}",
                    Value::Array(rows),
                    Value::Array(want)
                ));
            }
        }
    }
    super::set_storage_engine(true);
    assert!(
        wrong.is_empty(),
        "{} answers differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
