//! Two editors of one workspace at the same time, five readers looking on (docs/dev/web-deployment.md,
//! "Two editors on one report"): both see one report, an undo takes back one's own change, readers
//! only ever see a saved report whole, and a restart loses nothing.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::*;

/// Of `ed` and `ed2`, both editors of `a`, and the readers `rd` and `rd2`.
fn two_editors(dir: &TempDir, t: &Tokens, second: &str) -> HttpConfig {
    let mut c = auth(t, false);
    let entry = entry_json("ed2", &tokens::hash_token(second).unwrap(), &[], &[]);
    c.add_tokens(tokens::parse(&json!([entry])).unwrap()).unwrap();
    c.acl
        .grants
        .push(Grant::parse_text_as("token:ed2=a", Access::Editor).unwrap());
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        recovery_dir: Some(dir.path().join("recovery")),
        queue_per_workspace: 64,
        ..HttpConfig::default()
    }
}

fn command(addr: SocketAddr, token: &str, id: &str, params: Value) -> Result<Value, String> {
    let r = call(
        addr,
        token,
        "run_command",
        json!({"command": id, "params": params}),
    );
    if r["isError"] == false {
        Ok(r["structuredContent"].clone())
    } else {
        Err(r["content"][0]["text"].to_string())
    }
}

/// [`shop`] with a measure and a page that always change together: `[Stamp]` is the number in the
/// page's name. Returns the page's name and the name of the card that shows `[Stamp]`.
fn stamped(a: SocketAddr, ed: &str) -> (String, String) {
    shop(a, ed);
    let stamp = json!({"table": "Sales", "name": "Stamp", "expression": "0"});
    run(a, ed, "measure.add", stamp);
    let page = run(a, ed, "page.add", json!({"display_name": "P0"}))["page"].clone();
    let page = page.as_str().unwrap().to_string();
    let card = json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
                      "fields": [{"role": "Values", "field": "[Stamp]"}]});
    let card = run(a, ed, "visual.add", card)["visual"]
        .as_str()
        .unwrap()
        .to_string();
    ok(a, ed, "save", json!({}));
    (page, card)
}

fn stamp(page: &str, n: usize) -> Value {
    json!({"atomic": true, "commands": [
        {"command": "measure.set", "params": {"name": "Stamp", "expression": format!("{n}")}},
        {"command": "page.rename", "params": {"page": page, "display_name": format!("P{n}")}}]})
}

fn list<'v>(v: &'v Value, at: &str) -> &'v [Value] {
    v.pointer(at).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The number in the page's name and the one its card shows (`None`: the card has no data yet).
fn stamps(snap: &Value, page: &str, card: &str) -> (String, Option<String>) {
    let p = list(snap, "/report/pages").iter().find(|p| p["name"] == page);
    let p = p.unwrap_or_else(|| panic!("no page {page}: {snap}"));
    let v = list(p, "/visuals").iter().find(|v| v["name"] == card);
    let shown = v
        .unwrap_or_else(|| panic!("no card: {p}"))
        .pointer("/data/rows/0/0");
    let name = p["display_name"].as_str().or(p["displayName"].as_str());
    (
        name.unwrap().trim_start_matches('P').to_string(),
        shown
            .filter(|v| !v.is_null())
            .map(|v| v.as_f64().unwrap().to_string()),
    )
}

/// One editor: what it did that stands (the measure each step added, if any), last at the end.
struct Editor<'t> {
    token: &'t str,
    name: &'static str,
    dice: u64,
    n: usize,
    done: Vec<Option<String>>,
    /// Its measures from before a restart, which it can no longer undo.
    kept: Vec<String>,
}

impl Editor<'_> {
    fn roll(&mut self, n: u64) -> u64 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 7;
        self.dice ^= self.dice << 17;
        self.dice % n
    }

    /// One act; `false`: refused, with a reason.
    fn act(&mut self, a: SocketAddr, page: &str) -> bool {
        self.n += 1;
        let n = self.n * 10 + usize::from(self.name == "Bob");
        let own = format!("{}{n}", self.name);
        let add = json!({"table": "Sales", "name": own, "expression": format!("[Total] + {n}")});
        let (did, made) = match self.roll(12) {
            0..=2 => (command(a, self.token, "measure.add", add), Some(own)),
            3..=6 => {
                let r = call(a, self.token, "batch", stamp(page, n));
                let r = if r["isError"] == false {
                    Ok(r)
                } else {
                    Err(r.to_string())
                };
                (r, None)
            }
            7 => {
                let p = json!({"name": "Total", "format_string": format!("0.{n}")});
                (command(a, self.token, "measure.set", p), None)
            }
            8 | 9 => {
                let r = command(a, self.token, "edit.undo", json!({}));
                if r.is_ok() {
                    self.done.pop().expect("an undo with nothing of its own");
                }
                return r.is_ok();
            }
            10 => {
                command(a, self.token, "file.save", json!({})).unwrap();
                return true;
            }
            _ => {
                command(a, self.token, "model.refresh", json!({})).unwrap();
                return true;
            }
        };
        did.unwrap_or_else(|e| panic!("{}: {e}", self.name));
        self.done.push(made);
        true
    }

    fn measures(&self) -> impl Iterator<Item = &String> {
        self.done.iter().flatten().chain(&self.kept)
    }
}

/// What both editors see alike: the model and the report.
fn seen(a: SocketAddr, auth: &str, p: &Page) -> [Value; 2] {
    let mut snap = state(a, auth, p);
    [snap["model"].take(), snap["report"].take()]
}

#[test]
fn a_day_of_two_editors_and_five_readers() {
    const ACTS: usize = 40;
    let t = tokens();
    let second = tokens::generate().unwrap();
    let dir = workspace("viewer-editors");
    let mut server = start(&dir, two_editors(&dir, &t, &second));
    let (page_name, card_name) = stamped(server.addr(), &t.editor);
    let editor = |token, name, dice| Editor {
        token,
        name,
        dice,
        n: 0,
        done: Vec::new(),
        kept: Vec::new(),
    };
    let mut hands = [editor(&t.editor, "Ada", 77), editor(&second, "Bob", 4_242)];
    let (refused, looks) = (AtomicUsize::new(0), AtomicUsize::new(0));
    for (morning, before) in [(true, 0), (false, 14)] {
        let a = server.addr();
        let over = AtomicBool::new(false);
        std::thread::scope(|sc| {
            for token in [&t.reader, &t.reader2, &t.reader, &t.reader2, &t.reader] {
                let (over, looks, page_name, card_name) = (&over, &looks, &page_name, &card_name);
                sc.spawn(move || {
                    let auth = bearer(token);
                    let p = page(a, &auth);
                    while !over.load(Ordering::SeqCst) {
                        let (name, shown) = stamps(&state(a, &auth, &p), page_name, card_name);
                        if let Some(shown) = shown {
                            assert_eq!(name, shown, "a reader saw half a change");
                            looks.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
            let work: Vec<_> = hands
                .iter_mut()
                .map(|h| {
                    let (refused, looks, page_name) = (&refused, &looks, &page_name);
                    sc.spawn(move || {
                        for n in 0..ACTS {
                            // (on a machine with few cores, the readers have their turn all along the day)
                            let begun = std::time::Instant::now();
                            while looks.load(Ordering::SeqCst) < before + n * 14 / ACTS
                                && begun.elapsed() < Duration::from_secs(2)
                            {
                                std::thread::sleep(Duration::from_millis(1));
                            }
                            if !h.act(a, page_name) {
                                refused.fetch_add(1, Ordering::SeqCst);
                            }
                        }
                    })
                })
                .collect();
            let done: Vec<_> = work.into_iter().map(|w| w.join()).collect();
            over.store(true, Ordering::SeqCst);
            for d in done {
                d.unwrap_or_else(|e| std::panic::resume_unwind(e));
            }
        });
        // both see the same report, with every change of either that was not undone
        let [ada, bob] = [bearer(&t.editor), bearer(&second)];
        let (pa, pb) = (page(a, &ada), page(a, &bob));
        card(a, &ada, &pa, &card_name);
        card(a, &bob, &pb, &card_name);
        let [model, report] = seen(a, &ada, &pa);
        assert_eq!(
            [&model, &report],
            [&seen(a, &bob, &pb)[0], &seen(a, &bob, &pb)[1]]
        );
        let standing = |hands: &[Editor<'_>]| -> BTreeSet<String> {
            hands.iter().flat_map(Editor::measures).cloned().collect()
        };
        let there = |v: &Value| -> BTreeSet<String> {
            let of = |t: &Value| list(t, "/measures").to_vec();
            let names = list(v, "/tables").iter().flat_map(of);
            names
                .filter_map(|m| m["name"].as_str().map(str::to_string))
                .filter(|n| n.starts_with("Ada") || n.starts_with("Bob"))
                .collect()
        };
        assert_eq!(there(&model), standing(&hands));
        if morning {
            // the server goes with edits of both not saved, and comes back
            for h in &mut hands {
                let last = format!("{}Last", h.name);
                run(
                    a,
                    h.token,
                    "measure.add",
                    json!({"table": "Sales", "name": last, "expression": "1"}),
                );
                h.kept = h.measures().cloned().chain([last]).collect();
                h.done.clear();
            }
            drop(server);
            server = start(&dir, two_editors(&dir, &t, &second));
            let a = server.addr();
            // whoever opens the file again finds the edits of both
            let mut applied = Err("not tried".to_string());
            for _ in 0..100 {
                run(a, &t.editor, "file.open", json!({"path": "shop.pbip"}));
                applied = command(a, &t.editor, "recovery.apply", json!({}));
                if applied.is_ok() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(applied.unwrap()["complete"], true);
            // each still takes back their own only
            run(a, &second, "edit.undo", json!({}));
            hands[1].kept.pop();
            assert_eq!(there(&seen(a, &ada, &page(a, &ada))[0]), standing(&hands));
            run(a, &t.editor, "file.save", json!({}));
            // the steps the journal brought back are not on the hands' lists
            run(a, &t.editor, "file.open", json!({"path": "shop.pbip"}));
        }
    }
    let (refused, looks) = (refused.into_inner(), looks.into_inner());
    println!("{refused} undos refused, {looks} looks of the readers");
    assert!(looks > 20, "the readers saw nothing: {looks}");
}

/// The Undo button is each one's own: enabled for the editor whose step it would take back.
#[test]
fn undo_is_offered_to_the_editor_who_has_something_to_undo() {
    let t = tokens();
    let second = tokens::generate().unwrap();
    let dir = workspace("viewer-editors-undo");
    let server = start(&dir, two_editors(&dir, &t, &second));
    let a = server.addr();
    let (ada, bob) = (bearer(&t.editor), bearer(&second));
    ok(a, &t.editor, "open_file", json!({"path": "model.bim"}));
    run(
        a,
        &t.editor,
        "measure.add",
        json!({"table": "Product", "name": "New", "expression": "1"}),
    );
    let (pa, pb) = (page(a, &ada), page(a, &bob));
    let off = |auth: &str, p: &Page| !state(a, auth, p)["commands"]["disabled"]["edit.undo"].is_null();
    assert_eq!((off(&ada, &pa), off(&bob, &pb)), (false, true));
    // and neither opens another file over what the other has not saved
    let e = command(a, &second, "file.open", json!({"path": "model.bim"})).unwrap_err();
    assert!(e.contains("another editor has unsaved changes"), "{e}");
}
