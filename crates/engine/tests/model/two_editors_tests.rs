//! Several editors of one session, as on `bicraft-cli serve` (`history.rs`, "Several editors"): undo
//! takes back one's own change and nothing of the other's, or changes nothing and says why.

use std::collections::{BTreeMap, BTreeSet};

use bicraft_engine::{RecoveryConfig, Session, author};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn by(s: &mut Session, who: &str, id: &str, params: Value) -> Result<Value, String> {
    let _author = author(Some(who));
    s.execute(id, &params)
}

fn ok(s: &mut Session, who: &str, id: &str, params: Value) -> Value {
    by(s, who, id, params.clone()).unwrap_or_else(|e| panic!("{who}: {id} {params}: {e}"))
}

const START: [(&str, &str); 7] = [
    ("model.new", r#"{"name": "Shop"}"#),
    ("table.add", r#"{"name": "Sales"}"#),
    (
        "column.add",
        r#"{"table": "Sales", "name": "Amount", "data_type": "double"}"#,
    ),
    (
        "column.add",
        r#"{"table": "Sales", "name": "Product", "data_type": "string"}"#,
    ),
    (
        "measure.add",
        r#"{"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}"#,
    ),
    ("report.new", "{}"),
    ("page.add", r#"{"display_name": "Second"}"#),
];

/// Sales(Amount, Product), [Total] and a report of two pages, saved: a clean `shop.pbip`.
fn session(dir: &TempDir) -> Session {
    let mut s = Session::new();
    for (id, p) in START {
        s.execute(id, &serde_json::from_str(p).unwrap()).unwrap();
    }
    let path = dir.join("shop.pbip");
    s.execute("file.save_as", &json!({ "path": path })).unwrap();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    assert!(!s.dirty && !s.report_dirty);
    s
}

fn measure(s: &Session, name: &str) -> Option<String> {
    let model = s.model.as_ref().unwrap();
    let m = model.tables.iter().flat_map(|t| &t.measures);
    m.into_iter()
        .find(|m| m.name == name)
        .map(|m| m.expression.clone())
}

fn pages(s: &Session) -> Vec<String> {
    let pages = &s.report.as_ref().unwrap().pages;
    pages.iter().map(|p| p.display_name.clone()).collect()
}

fn add(name: &str, expression: &str) -> Value {
    json!({"table": "Sales", "name": name, "expression": expression})
}

/// The model and the report, one entry a value, objects known by their tag or name.
fn values(s: &Session) -> BTreeMap<String, String> {
    fn id(v: &Value) -> Option<&str> {
        ["lineage_tag", "name"].iter().find_map(|k| v.get(*k)?.as_str())
    }
    fn walk(path: &str, v: &Value, out: &mut BTreeMap<String, String>) {
        match v {
            Value::Object(o) => o.iter().for_each(|(k, v)| walk(&format!("{path}.{k}"), v, out)),
            // an empty list says no more than a list left out
            Value::Array(a) if a.iter().all(|v| id(v).is_some()) => {
                for v in a {
                    walk(&format!("{path}[{}]", id(v).unwrap()), v, out);
                }
            }
            v => {
                out.insert(path.to_string(), v.to_string());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk("model", &json!(s.model), &mut out);
    walk("report", &json!(s.report), &mut out);
    out
}

type Change = BTreeMap<String, (Option<String>, Option<String>)>;

fn change(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Change {
    let keys = a.keys().chain(b.keys());
    keys.filter(|k| a.get(*k) != b.get(*k))
        .map(|k| (k.clone(), (a.get(k).cloned(), b.get(k).cloned())))
        .collect()
}

#[test]
fn undo_takes_back_ones_own_change_only() {
    let dir = TempDir::new("two-editors-own");
    let mut s = session(&dir);
    let start = values(&s);
    ok(&mut s, "ada", "measure.add", add("Net", "[Total] * 2"));
    ok(
        &mut s,
        "bob",
        "page.rename",
        json!({"page": "Second", "display_name": "Bob"}),
    );
    ok(&mut s, "bob", "measure.add", add("Tax", "[Total] * 0.2"));

    let r = ok(&mut s, "ada", "edit.undo", json!({}));
    assert_eq!(r["undone"][0]["commands"], json!(["measure.add"]));
    assert_eq!((&r["can_undo"], &r["can_redo"]), (&json!(false), &json!(true)));
    assert_eq!(measure(&s, "Net"), None);
    assert!(measure(&s, "Tax").is_some() && pages(&s).contains(&"Bob".into()));

    let e = by(&mut s, "ada", "edit.undo", json!({})).unwrap_err();
    assert!(e.contains("another editor's"), "{e}");
    assert_eq!(
        ok(&mut s, "bob", "edit.history", json!({}))["undo"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // the other's edits leave what one can redo
    ok(
        &mut s,
        "bob",
        "measure.set",
        json!({"name": "Tax", "expression": "[Total] * 0.3"}),
    );
    ok(&mut s, "ada", "edit.redo", json!({}));
    assert_eq!(measure(&s, "Net").as_deref(), Some("[Total] * 2"));
    assert_eq!(measure(&s, "Tax").as_deref(), Some("[Total] * 0.3"));

    // all of both undone: the file as it was opened
    ok(&mut s, "ada", "edit.undo", json!({}));
    ok(&mut s, "bob", "edit.undo", json!({"steps": 9}));
    assert_eq!(values(&s), start);
    assert!(!s.dirty && !s.report_dirty);
}

/// The order of a list is a change like another, and a renamed measure keeps what the other set.
#[test]
fn undo_puts_back_a_place_and_a_name_under_the_others_edits() {
    let dir = TempDir::new("two-editors-order");
    let mut s = session(&dir);
    let before = pages(&s);
    ok(&mut s, "ada", "page.move", json!({"page": "Second", "index": 0}));
    ok(
        &mut s,
        "bob",
        "page.rename",
        json!({"page": "Second", "display_name": "Bob"}),
    );
    ok(&mut s, "ada", "edit.undo", json!({}));
    assert_eq!(pages(&s), [before[0].as_str(), "Bob"]);

    ok(
        &mut s,
        "ada",
        "measure.rename",
        json!({"name": "Total", "new_name": "Sum"}),
    );
    ok(
        &mut s,
        "bob",
        "measure.set",
        json!({"name": "Sum", "format_string": "0.0"}),
    );
    ok(&mut s, "ada", "edit.undo", json!({}));
    let m = &s.model.as_ref().unwrap().tables[0].measures[0];
    assert_eq!(
        (m.name.as_str(), m.format_string.as_deref()),
        ("Total", Some("0.0"))
    );
}

#[test]
fn undo_is_refused_when_the_other_changed_or_uses_the_same_thing() {
    let dir = TempDir::new("two-editors-refused");
    let mut s = session(&dir);
    ok(
        &mut s,
        "ada",
        "measure.set",
        json!({"name": "Total", "expression": "1"}),
    );
    ok(
        &mut s,
        "bob",
        "measure.set",
        json!({"name": "Total", "expression": "2"}),
    );
    ok(&mut s, "ada", "measure.add", add("Net", "3"));
    ok(&mut s, "bob", "measure.add", add("Twice", "[Net] * 2"));

    let before = values(&s);
    let e = by(&mut s, "ada", "edit.undo", json!({})).unwrap_err();
    assert!(e.contains("Twice"), "{e}");
    assert_eq!(values(&s), before);
    ok(&mut s, "bob", "edit.undo", json!({}));

    // two steps: the second cannot go, so neither does
    let before = values(&s);
    let e = by(&mut s, "ada", "edit.undo", json!({"steps": 2})).unwrap_err();
    assert!(e.contains("tables[Sales].measures[Total].expression"), "{e}");
    assert_eq!(values(&s), before);
    ok(&mut s, "ada", "edit.undo", json!({}));
    assert_eq!(measure(&s, "Net"), None);

    // a page and a visual are named as they are seen
    let card = json!({"page": "Second", "visual_type": "card", "x": 0, "y": 40, "width": 200, "height": 100});
    let card = ok(&mut s, "bob", "visual.add", card)["visual"].clone();
    for (who, x) in [("ada", 10), ("bob", 30)] {
        let to = json!({"page": "Second", "visuals": [{"visual": card, "x": x}]});
        ok(&mut s, who, "visual.move", to);
    }
    let e = by(&mut s, "ada", "edit.undo", json!({})).unwrap_err();
    assert!(e.contains("page `Second`, card at 30, 40.position.x"), "{e}");
    ok(&mut s, "ada", "edit.undo", json!({"steps": 3, "anyone": true}));

    // whoever made it, when asked
    ok(&mut s, "ada", "edit.undo", json!({"anyone": true}));
    assert_eq!(measure(&s, "Total").as_deref(), Some("1"));
}

/// A null `expected_expression` is none, as for every other parameter that may be left out.
#[test]
fn a_null_expected_expression_expects_nothing() {
    let dir = TempDir::new("two-editors-null");
    let mut s = session(&dir);
    let set = |expected: Value| json!({"name": "Total", "expression": "1", "expected_expression": expected});
    by(&mut s, "ada", "measure.set", set(json!("2"))).unwrap_err();
    ok(&mut s, "ada", "measure.set", set(Value::Null));
    assert_eq!(measure(&s, "Total").as_deref(), Some("1"));
}

/// A batch that opened another file and failed gives back whose steps are whose, too.
#[test]
fn undo_after_a_failed_batch_leaves_the_others_change() {
    let dir = TempDir::new("two-editors-batch");
    let mut s = session(&dir);
    ok(&mut s, "ada", "measure.add", add("Net", "[Total] * 2"));
    ok(&mut s, "bob", "measure.add", add("Tax", "[Total] * 0.2"));
    ok(&mut s, "bob", "file.save", json!({}));
    {
        let _author = author(Some("ada"));
        s.batch_atomic(&[
            ("model.new".to_string(), json!({"name": "Other"})),
            ("measure.remove".to_string(), json!({"name": "No such measure"})),
        ])
        .unwrap_err();
    }
    ok(&mut s, "ada", "edit.undo", json!({}));
    assert_eq!(measure(&s, "Net"), None);
    assert!(measure(&s, "Tax").is_some());
}

#[test]
fn the_open_file_is_not_replaced_under_the_others_unsaved_edits() {
    let dir = TempDir::new("two-editors-open");
    let mut s = session(&dir);
    let other = json!({ "path": dir.join("shop.pbip") });
    ok(&mut s, "bob", "measure.add", add("Net", "3"));
    for (id, p) in [("file.open", other.clone()), ("model.new", json!({"name": "X"}))] {
        let e = by(&mut s, "ada", id, p).unwrap_err();
        assert!(e.contains("unsaved"), "{e}");
    }
    assert!(measure(&s, "Net").is_some());
    ok(&mut s, "ada", "file.save", json!({}));
    ok(&mut s, "ada", "file.open", other.clone());
    // one's own are one's own to drop
    ok(&mut s, "ada", "measure.add", add("Mine", "3"));
    ok(&mut s, "ada", "file.open", other);
    assert_eq!(measure(&s, "Mine"), None);
}

/// A batch that opened another file and then failed puts back the session of the two: an undo still
/// takes back one's own change only.
#[test]
fn a_batch_rolled_back_keeps_the_steps_of_both_apart() {
    let dir = TempDir::new("two-editors-rollback");
    let mut s = session(&dir);
    ok(&mut s, "ada", "measure.add", add("Net", "[Total] * 2"));
    ok(&mut s, "bob", "measure.add", add("Tax", "[Total] * 0.2"));
    ok(&mut s, "ada", "file.save", json!({}));
    {
        let _author = author(Some("ada"));
        let steps = [
            ("file.open".to_string(), json!({ "path": dir.join("shop.pbip") })),
            ("measure.remove".to_string(), json!({"name": "None"})),
        ];
        assert!(s.batch_atomic(&steps).is_err());
    }
    ok(&mut s, "ada", "edit.undo", json!({}));
    assert_eq!(measure(&s, "Net"), None);
    assert!(measure(&s, "Tax").is_some(), "the other's went with it");
}

/// An undo that goes back past a recovery copy: the lines replayed on the copy cannot undo what the
/// copy holds.
#[test]
fn a_session_undone_past_its_recovery_copy_comes_back_whole() {
    let dir = TempDir::new("two-editors-copy");
    let recovery = || Some(RecoveryConfig::new(dir.join("journals")));
    let mut s = session(&dir);
    s.set_recovery(recovery());
    ok(&mut s, "ada", "measure.add", add("First", "1"));
    let csv = json!({"name": "Rates", "csv": "Year,Rate\n2026,2\n"});
    ok(&mut s, "ada", "table.import", csv);
    ok(&mut s, "ada", "measure.add", add("Second", "2"));
    ok(&mut s, "ada", "edit.undo", json!({"steps": 2}));
    let last = values(&s);
    s.recovery_flush();
    drop(s);

    let mut s = Session::new();
    s.set_recovery(recovery());
    ok(&mut s, "ada", "file.open", json!({"path": dir.join("shop.pbip")}));
    ok(&mut s, "ada", "recovery.apply", json!({}));
    assert_eq!(change(&last, &values(&s)), Change::new());
    assert!(measure(&s, "First").is_some());
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// One act of a day: what is there and how the dice fall say what, on the same few objects.
fn act(s: &Session, d: &mut Dice, n: usize) -> (&'static str, Value) {
    let names: Vec<String> = s.model.as_ref().unwrap().tables[0]
        .measures
        .iter()
        .map(|m| m.name.clone())
        .collect();
    let report = s.report.as_ref().unwrap();
    let page = &report.pages[d.roll(report.pages.len())];
    let name = names.get(d.roll(names.len().max(1))).cloned().unwrap_or_default();
    let visual = page.visuals.get(d.roll(page.visuals.len().max(1)));
    let on = |more: Value| {
        let mut v = json!({"page": page.name, "visual": visual.map_or("none", |v| v.name.as_str())});
        v.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        v
    };
    match d.roll(18) {
        0 | 1 => ("measure.add", add(&format!("M{n}"), &format!("[{name}] + {n}"))),
        2 | 3 => ("measure.set", json!({"name": name, "expression": format!("{n}")})),
        4 => (
            "measure.set",
            json!({"name": name, "format_string": format!("0.{n}")}),
        ),
        5 => (
            "measure.rename",
            json!({"name": name, "new_name": format!("R{n}")}),
        ),
        6 => ("measure.remove", json!({"name": name})),
        7 => ("page.add", json!({"display_name": format!("P{n}")})),
        8 => (
            "page.move",
            json!({"page": page.name, "index": d.roll(report.pages.len())}),
        ),
        9 => (
            "page.rename",
            json!({"page": page.name, "display_name": format!("Q{n}")}),
        ),
        10 => ("page.remove", json!({"page": page.name})),
        11 | 12 => (
            "visual.add",
            json!({"page": page.name, "visual_type": "card", "x": n % 900, "y": 10, "width": 200,
                   "height": 100, "fields": [{"role": "Values", "field": format!("[{name}]")}]}),
        ),
        13 => (
            "visual.move",
            json!({"page": page.name, "visuals":
            [{"visual": visual.map_or("none", |v| v.name.as_str()), "x": n % 700}]}),
        ),
        14 | 15 => ("visual.set_title", on(json!({"title": format!("T{n}")}))),
        16 => ("visual.remove", on(json!({}))),
        _ => ("visual.set_type", on(json!({"visual_type": "multiRowCard"}))),
    }
}

/// The broken references, as the checks say them.
fn broken(s: &mut Session) -> BTreeSet<String> {
    fn errors(v: &Value, out: &mut BTreeSet<String>) {
        match v {
            Value::Object(o) if o.get("severity").is_some_and(|s| s == "error") => {
                out.insert(v.to_string());
            }
            Value::Object(o) => o.values().for_each(|v| errors(v, out)),
            Value::Array(a) => a.iter().for_each(|v| errors(v, out)),
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for id in ["model.validate", "report.validate"] {
        errors(&s.execute(id, &json!({})).unwrap(), &mut out);
    }
    out
}

/// What each made and has not undone, last at the end; and what it has undone.
#[derive(Default)]
struct Hand {
    done: Vec<Step>,
    undone: Vec<Step>,
}

/// What a step changed, and the references broken before and after it (one may remove what
/// is used).
#[derive(Clone)]
struct Step {
    change: Change,
    broken: (BTreeSet<String>, BTreeSet<String>),
}

fn day(seed: u64, acts: usize) -> [usize; 3] {
    let dir = TempDir::new(&format!("two-editors-day-{seed}"));
    let mut s = session(&dir);
    s.set_recovery(Some(RecoveryConfig::new(dir.join("journals"))));
    let mut d = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut hands = [Hand::default(), Hand::default()];
    // undone or redone past the other's edits, refused, edits
    let mut seen = [0; 3];
    for n in 0..acts {
        let me = d.roll(2);
        let who = ["ada", "bob"][me];
        let before = values(&s);
        let turn = d.roll(10);
        if turn < 4 {
            let undo = turn < 3;
            let id = if undo { "edit.undo" } else { "edit.redo" };
            let errors = broken(&mut s);
            let expected = if undo {
                hands[me].done.last()
            } else {
                hands[me].undone.last()
            }
            .cloned();
            let r = by(&mut s, who, id, json!({}));
            let now = change(&before, &values(&s));
            let at = format!("seed {seed}, act {n}, {who} {id}");
            match (r, expected) {
                (Ok(_), Some(step)) => {
                    // exactly that step's values, each from where it had left it (a list's order
                    // is not among them); what the other did meanwhile stays
                    for (k, (old, new)) in &now {
                        let (a, b) = step
                            .change
                            .get(k)
                            .unwrap_or_else(|| panic!("{at}: {k} was not its own"));
                        assert_eq!(if undo { (a, b) } else { (b, a) }, (new, old), "{at}: {k}");
                    }
                    for (k, (a, b)) in &step.change {
                        let v = values(&s).get(k).cloned();
                        assert_eq!(&v, if undo { a } else { b }, "{at}: {k} left");
                    }
                    let own = if undo { &step.broken.0 } else { &step.broken.1 };
                    for e in broken(&mut s) {
                        assert!(errors.contains(&e) || own.contains(&e), "{at}: broke {e}");
                    }
                    let h = &mut hands[me];
                    if undo {
                        h.undone.extend(h.done.pop());
                    } else {
                        h.done.extend(h.undone.pop());
                    }
                    seen[0] += 1;
                }
                (Err(_), step) => {
                    assert!(now.is_empty(), "{at}: refused, yet it changed {now:?}");
                    seen[1] += usize::from(step.is_some());
                }
                (Ok(_), None) => panic!("{at}: it had nothing of its own"),
            }
            continue;
        }
        let steps = s.execute("edit.history", &json!({"anyone": true})).unwrap()["undo"].clone();
        let (id, params) = act(&s, &mut d, n);
        let errors = broken(&mut s);
        let r = by(&mut s, who, id, params);
        let now = change(&before, &values(&s));
        let after = s.execute("edit.history", &json!({"anyone": true})).unwrap()["undo"].clone();
        if r.is_ok() && steps != after {
            let broken = (errors, broken(&mut s));
            hands[me].done.push(Step { change: now, broken });
            hands[me].undone.clear();
            seen[2] += 1;
        } else {
            assert!(now.is_empty(), "seed {seed}, act {n}: {id} changed {now:?}");
        }
    }
    // the server goes: the journal gives the same session back
    s.recovery_flush();
    let last = values(&s);
    let dirty = s.dirty || s.report_dirty;
    drop(s);
    let mut s = Session::new();
    s.set_recovery(Some(RecoveryConfig::new(dir.join("journals"))));
    ok(&mut s, "ada", "file.open", json!({"path": dir.join("shop.pbip")}));
    if dirty {
        let r = ok(&mut s, "ada", "recovery.apply", json!({}));
        assert_eq!(r["complete"], true, "seed {seed}: {r}");
    }
    assert_eq!(
        change(&last, &values(&s)),
        Change::new(),
        "seed {seed}: recovered"
    );
    seen
}

#[test]
fn a_day_of_two_editors_loses_nobodys_change() {
    const THREADS: u64 = 4;
    let days = std::env::var("BICRAFT_EDITOR_DAYS")
        .ok()
        .and_then(|n| n.parse().ok());
    let days: u64 = days.unwrap_or(12);
    let mut seen = [0; 3];
    std::thread::scope(|sc| {
        let of = |t: u64| (1..=days).filter(move |seed| seed % THREADS == t);
        let run = |t: u64| sc.spawn(move || of(t).map(|seed| day(seed, 60)).collect::<Vec<_>>());
        for h in (0..THREADS).map(run).collect::<Vec<_>>() {
            for one in h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)) {
                seen.iter_mut().zip(one).for_each(|(sum, n)| *sum += n);
            }
        }
    });
    println!("undone or redone, refused, edited: {seen:?}");
    assert!(seen.iter().all(|n| *n > 10), "a day that tries nothing: {seen:?}");
}

/// What a dialog writes back is what it read when it opened (`read_revision`): what the other did since stays, whatever the
/// command, or the write is refused where both changed the same thing.
#[test]
fn a_list_written_back_keeps_what_the_other_changed_since_it_was_read() {
    let dir = TempDir::new("two-editors-lists");
    let mut s = session(&dir);
    let ada = "ada";
    let read = |s: &Session| s.revision;
    let at = |mut p: Value, r: u64| {
        p["read_revision"] = json!(r);
        p
    };

    // a script of the table's TMDL, written over the other's new formula and new measure
    let script = ok(
        &mut s,
        ada,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Sales"}]}),
    )["script"]
        .clone();
    let r = read(&s);
    ok(
        &mut s,
        "bob",
        "measure.set",
        json!({"name": "Total", "expression": "1"}),
    );
    ok(&mut s, "bob", "measure.add", add("Net", "2"));
    let text = script.as_str().unwrap();
    let typed = text.lines().find(|l| l.trim() == "dataType: double").unwrap();
    let hidden = text.replacen(
        typed,
        &format!("{typed}\n{}", typed.replace("dataType: double", "isHidden")),
        1,
    );
    ok(&mut s, ada, "tmdl.apply", at(json!({"script": hidden}), r));
    assert_eq!(measure(&s, "Total").as_deref(), Some("1"));
    assert_eq!(measure(&s, "Net").as_deref(), Some("2"));
    assert!(
        s.model.as_ref().unwrap().tables[0]
            .columns
            .iter()
            .any(|c| c.is_hidden)
    );
    // one undo step, of ada's change alone
    ok(&mut s, ada, "edit.undo", json!({}));
    assert_eq!(measure(&s, "Net").as_deref(), Some("2"));
    assert!(
        !s.model.as_ref().unwrap().tables[0]
            .columns
            .iter()
            .any(|c| c.is_hidden)
    );

    // a role's filters, both changed: refused, and the session is what it was
    ok(&mut s, ada, "role.add", json!({"name": "R"}));
    let filter = |text: &str| json!({"role": "R", "table": "Sales", "filter_expression": text});
    let r = read(&s);
    ok(&mut s, "bob", "role.set_filter", filter("Sales[Amount] > 1"));
    let was = (values(&s), s.dirty, s.report_dirty);
    let refused = by(&mut s, ada, "role.set_filter", at(filter("Sales[Amount] > 2"), r)).unwrap_err();
    assert!(
        refused.contains("read it again") && refused.contains("another editor"),
        "{refused}"
    );
    assert_eq!((values(&s), s.dirty, s.report_dirty), was);
    let batch = [("role.set_filter".to_string(), at(filter("Sales[Amount] > 2"), r))];
    {
        let _ada = author(Some(ada));
        assert!(s.batch_atomic(&batch).is_err());
    }
    assert_eq!((values(&s), s.dirty, s.report_dirty), was);
    // read again, or one's own since: written
    let r = read(&s);
    for n in [3, 4] {
        ok(
            &mut s,
            ada,
            "role.set_filter",
            at(filter(&format!("Sales[Amount] > {n}")), r),
        );
        assert!(
            json!(s.model.as_ref().unwrap().roles)
                .to_string()
                .contains(&format!("> {n}"))
        );
    }

    // what the other undid since is not brought back
    ok(
        &mut s,
        "bob",
        "measure.set",
        json!({"name": "Total", "expression": "5"}),
    );
    let script = ok(
        &mut s,
        ada,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Sales"}]}),
    )["script"]
        .clone();
    let r = read(&s);
    ok(&mut s, "bob", "edit.undo", json!({}));
    ok(&mut s, ada, "tmdl.apply", at(json!({"script": script}), r));
    assert_eq!(measure(&s, "Total").as_deref(), Some("1"));
}

/// The parameter is every command's, and no command sees it.
#[test]
fn every_command_takes_the_revision_its_content_was_read_at() {
    for c in bicraft_engine::COMMANDS {
        let mut s = Session::new();
        let without = s.execute(c.id, &json!({}));
        let mut s = Session::new();
        let with = s.execute(c.id, &json!({"read_revision": 0}));
        if let (Err(a), Err(b)) = (&without, &with) {
            assert_eq!(a, b, "{}", c.id);
        }
        assert_eq!(without.is_ok(), with.is_ok(), "{}", c.id);
    }
}
