//! What a report last showed is shown again at its next opening, and only where it is still the answer.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::{MAGIC, Written, digest_of, listed, read};
use crate::kept_here::{Home, Kind};
use crate::tempdir::TempDir;
use crate::watch::data_pending;
use crate::{Session, SnapshotLimits};

thread_local! {
    /// Days added to the clock the keys read.
    pub(super) static LATER: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The visuals of the report [`build`] makes.
struct Shop {
    dir: TempDir,
    path: PathBuf,
    main: String,
    second: String,
    slicer: String,
    total: String,
    today: String,
    chart: String,
    other: String,
}

impl Shop {
    fn kept(&self) -> PathBuf {
        self.home().join("last-state")
    }

    fn home(&self) -> PathBuf {
        self.dir.join("kept")
    }

    /// A window opens the report.
    fn window(&self) -> Session {
        let mut s = Session::new();
        s.set_kept_folder(self.home());
        s.set_last_state();
        run(&mut s, "file.open", json!({"path": self.path}));
        s.revision = 0;
        s.restore_last_state();
        s
    }

    /// A window opens the report, shows it whole and closes.
    fn seen(&self) {
        let s = self.window();
        whole(&s);
        s.keep_last_state();
    }

    fn file(&self) -> PathBuf {
        let mut files = ours(&self.kept());
        assert_eq!(files.len(), 1, "{files:?}");
        files.pop().unwrap()
    }
}

fn ours(dir: &std::path::Path) -> Vec<PathBuf> {
    let list = std::fs::read_dir(dir).into_iter().flatten();
    list.map(|e| e.unwrap().path()).collect()
}

/// Sales by category, `rows` rows. "Main": a slicer, the total, the days since a date, a chart; "Second": a card.
fn build(rows: usize) -> Shop {
    let dir = TempDir::new("last-state");
    let path = dir.join("shop.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let data: Vec<String> = (0..rows)
        .map(|i| format!("{{{i}, \"{}\", {}}}", ["Wheels", "Toys", "Games"][i % 3], i % 97))
        .collect();
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": format!(
            "let Source = #table(type table [Id = Int64.Type, Category = text, Amount = Int64.Type], {{{}}}) in Source", data.join(", "))}),
    );
    for (name, dax) in [
        ("Total", "SUM(Sales[Amount])"),
        ("Most", "MAX(Sales[Id])"),
        ("Days", "INT(TODAY() - DATE(2020, 1, 1))"),
        ("Since", "[Days] + 1"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "role.add", json!({"name": "Toys"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Toys", "table": "Sales", "filter_expression": "Sales[Category] = \"Toys\""}),
    );
    run(&mut s, "report.new", json!({}));
    let main = s.report.as_ref().unwrap().pages[0].name.clone();
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let second = s.report.as_ref().unwrap().pages[1].name.clone();
    run(&mut s, "page.set_active", json!({"page": main}));
    let mut add = |page: &str, ty: &str, x: i32, fields: Value| -> String {
        let at = json!({"page": page, "visual_type": ty, "x": x, "y": 20, "width": 200, "height": 200, "fields": fields});
        run(&mut s, "visual.add", at)["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let slicer = add(
        &main,
        "slicer",
        0,
        json!([{"role": "Values", "field": "Sales[Category]"}]),
    );
    let total = add(
        &main,
        "card",
        220,
        json!([{"role": "Values", "field": "Sales[Total]"}]),
    );
    let today = add(
        &main,
        "card",
        440,
        json!([{"role": "Values", "field": "Sales[Since]"}]),
    );
    let chart = add(
        &main,
        "columnChart",
        660,
        json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "Sales[Total]"}]),
    );
    let other = add(
        &second,
        "card",
        0,
        json!([{"role": "Values", "field": "Sales[Most]"}]),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
    Shop {
        dir,
        path,
        main,
        second,
        slicer,
        total,
        today,
        chart,
        other,
    }
}

/// The first snapshot of a window: nothing is evaluated.
fn first(s: &Session) -> Value {
    s.snapshot_with(&SnapshotLimits {
        data_budget_ms: 0,
        validate: false,
        last_state: true,
        ..SnapshotLimits::default()
    })
}

/// The one where every visual has its own data.
fn whole(s: &Session) -> Value {
    let snap = s.snapshot_with(&SnapshotLimits {
        data_budget_ms: 60_000,
        last_state: true,
        ..SnapshotLimits::default()
    });
    assert!(!data_pending(&snap));
    snap
}

fn data(snap: &Value, visual: &str) -> Value {
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut all = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    all.find(|v| v["name"] == visual).unwrap()["data"].clone()
}

/// The rows an earlier session kept for `visual`, `None` when it has none.
fn kept(snap: &Value, visual: &str) -> Option<Value> {
    let d = data(snap, visual);
    (d["kept"] == true).then(|| d["rows"].clone())
}

#[test]
fn a_report_opens_on_what_it_last_showed() {
    let shop = build(300);
    let bytes = std::fs::read(&shop.path).unwrap();
    shop.seen();

    let s = shop.window();
    let snap = first(&s);
    for v in [&shop.slicer, &shop.total, &shop.today, &shop.chart] {
        assert!(kept(&snap, v).is_some(), "{v}: {}", data(&snap, v));
    }
    assert!(data(&snap, &shop.other).is_null(), "a page nobody saw");
    assert!(data_pending(&snap), "each is asked again");
    // what programs read is computed, or missing
    let none = s.snapshot_with(&SnapshotLimits {
        data_budget_ms: 0,
        ..SnapshotLimits::default()
    });
    assert!(data(&none, &shop.total).is_null());

    let now = whole(&s);
    for v in [&shop.slicer, &shop.total, &shop.today, &shop.chart] {
        let mut was = data(&snap, v);
        was.as_object_mut().unwrap().remove("kept");
        assert_eq!(was, data(&now, v), "{v}");
    }
    assert_eq!(std::fs::read(&shop.path).unwrap(), bytes);
}

#[test]
fn a_file_saved_holds_nothing_of_the_last_state() {
    let shop = build(300);
    let mut s = shop.window();
    run(
        &mut s,
        "view.interact",
        json!({"action": "page", "page": shop.second}),
    );
    whole(&s);
    s.keep_last_state();
    drop(s);
    let save = |s: &mut Session, name: &str| {
        let path = shop.dir.join(name);
        run(s, "file.save_as", json!({"path": path}));
        std::fs::read(path).unwrap()
    };
    let mut plain = Session::new();
    run(&mut plain, "file.open", json!({"path": shop.path}));
    let mut window = shop.window();
    assert_eq!(first(&window)["report"]["active_page"], json!(shop.second));
    assert!(save(&mut window, "a.pbix") == save(&mut plain, "b.pbix"));
}

#[test]
fn a_report_takes_its_page_and_its_slicers_again() {
    let shop = build(300);
    let mut s = shop.window();
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_toggle", "page": shop.main, "visual": shop.slicer, "value": "Toys"}),
    );
    let toys = data(&whole(&s), &shop.total)["rows"].clone();
    // a selection ends with the visit: the state kept is the one without it
    run(
        &mut s,
        "view.interact",
        json!({"action": "select", "page": shop.main, "visual": shop.chart, "point": [{"c": 0, "v": "Toys"}]}),
    );
    s.keep_last_state();
    drop(s);

    let mut s = shop.window();
    let snap = first(&s);
    assert_eq!(kept(&snap, &shop.total), Some(toys.clone()));
    // another filter is another question
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_toggle", "page": shop.main, "visual": shop.slicer, "value": "Games"}),
    );
    let snap = first(&s);
    assert_eq!(kept(&snap, &shop.total), None);
    assert_ne!(data(&whole(&s), &shop.total)["rows"], toys);
}

#[test]
fn nothing_is_shown_of_a_file_or_a_model_that_changed() {
    let shop = build(300);
    shop.seen();
    // an edit not saved
    let mut s = shop.window();
    assert!(kept(&first(&s), &shop.total).is_some());
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "MAX(Sales[Amount])"}),
    );
    assert_eq!(kept(&first(&s), &shop.total), None);
    whole(&s);
    let before = std::fs::read(shop.file()).unwrap();
    s.keep_last_state();
    drop(s);
    assert!(
        std::fs::read(shop.file()).unwrap() == before,
        "edits not saved are not kept"
    );

    // the same report over other rows
    let other = build(600);
    let model = bicraft_opc::Package::open(&other.path).unwrap();
    let mut package = bicraft_opc::Package::open(&shop.path).unwrap();
    package.put("DataModel", model.get("DataModel").unwrap().data.clone(), true);
    std::fs::write(&shop.path, package.to_bytes().unwrap()).unwrap();
    let s = shop.window();
    let snap = first(&s);
    for v in [&shop.slicer, &shop.total, &shop.chart] {
        assert_eq!(kept(&snap, v), None, "{v}");
    }
}

/// The model is the same to the letter: only the data's file says that its rows are others.
#[test]
fn the_same_model_over_other_rows_is_another_question() {
    let project = |shop: Shop| {
        let path = shop.dir.join("p.pbip");
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": shop.path}));
        run(&mut s, "file.save_as", json!({"path": path}));
        Shop { path, ..shop }
    };
    let data = |shop: &Shop| shop.dir.join("p.SemanticModel/.pbi/cache.abf");
    let shop = project(build(300));
    shop.seen();
    assert!(kept(&first(&shop.window()), &shop.total).is_some());
    std::fs::copy(data(&project(build(600))), data(&shop)).unwrap();
    assert_eq!(kept(&first(&shop.window()), &shop.total), None);
}

#[test]
fn a_saved_edit_is_kept_with_the_file() {
    let shop = build(300);
    let mut s = shop.window();
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "MAX(Sales[Amount])"}),
    );
    run(&mut s, "file.save", json!({}));
    let max = data(&whole(&s), &shop.total)["rows"].clone();
    s.keep_last_state();
    drop(s);
    assert_eq!(kept(&first(&shop.window()), &shop.total), Some(max));
}

#[test]
fn roles_neither_keep_nor_get_an_answer() {
    let shop = build(300);
    shop.seen();
    let mut s = shop.window();
    let role = json!({"action": "view_as", "roles": ["Toys"]});
    run(&mut s, "view.interact", role.clone());
    assert_eq!(kept(&first(&s), &shop.total), None);
    whole(&s);
    drop(s);
    std::fs::remove_file(shop.file()).unwrap();
    // seen under the role alone: nothing to keep
    let mut s = shop.window();
    run(&mut s, "view.interact", role);
    whole(&s);
    s.keep_last_state();
    drop(s);
    let kept = read(&shop.file()).unwrap();
    assert_eq!(listed(&kept).count(), 0);
}

#[test]
fn the_next_day_asks_again_what_reads_the_day() {
    let shop = build(300);
    shop.seen();
    LATER.with(|d| d.set(1.0));
    let snap = first(&shop.window());
    LATER.with(|d| d.set(0.0));
    assert_eq!(
        kept(&snap, &shop.today),
        None,
        "[Since] reads [Days], which reads TODAY()"
    );
    assert!(kept(&snap, &shop.total).is_some(), "the total does not");
}

#[test]
fn a_language_has_its_own_answers() {
    let shop = build(300);
    shop.seen();
    let mut s = shop.window();
    s.ui_language = crate::UiLanguage::parse("fr").unwrap();
    assert_eq!(kept(&first(&s), &shop.total), None);
}

#[test]
fn a_file_cut_or_altered_gives_nothing_and_goes() {
    let shop = build(300);
    shop.seen();
    let path = shop.file();
    let good = std::fs::read(&path).unwrap();
    let mut bad: Vec<Vec<u8>> = [0, 5, 39, 41, good.len() / 2, good.len() - 1]
        .iter()
        .map(|n| good[..*n].to_vec())
        .collect();
    for at in [0, 7, 20, 45, good.len() - 1] {
        let mut b = good.clone();
        b[at] ^= 1;
        bad.push(b);
    }
    // right to its checksum, but not what a session writes
    for text in [
        "",
        "[]",
        "{\"answers\": 3}",
        "{\"answers\": [{\"key\": \"é\"}]}",
        "{\"answers\": [1",
    ] {
        use std::io::Write as _;
        let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(text.as_bytes()).unwrap();
        let packed = packed.finish().unwrap();
        bad.push([&MAGIC[..], &digest_of(&[&packed]), &packed].concat());
    }
    for (i, b) in bad.iter().enumerate() {
        std::fs::write(&path, b).unwrap();
        let s = shop.window();
        assert_eq!(kept(&first(&s), &shop.total), None, "{i}");
        whole(&s);
        s.keep_last_state();
        drop(s);
        assert!(
            kept(&first(&shop.window()), &shop.total).is_some(),
            "{i}: written again"
        );
    }
}

/// Two windows write the same file: whole whatever the order, with what both saw when one ends after the other.
#[test]
fn two_windows_on_a_report_keep_what_both_saw() {
    let shop = build(300);
    let window = |page: &str| {
        let mut s = shop.window();
        run(&mut s, "view.interact", json!({"action": "page", "page": page}));
        whole(&s);
        s
    };
    let (one, two) = (window(&shop.main), window(&shop.second));
    std::thread::scope(|t| {
        t.spawn(|| one.keep_last_state());
        two.keep_last_state();
    });
    drop((one, two));
    let list = |kept: &Value| listed(kept).map(|((page, ..), ..)| page).collect::<Vec<_>>();
    assert!(!list(&read(&shop.file()).unwrap()).is_empty());

    let (one, two) = (window(&shop.main), window(&shop.second));
    one.keep_last_state();
    drop(one);
    two.keep_last_state();
    drop(two);
    let snap = first(&shop.window());
    assert!(kept(&snap, &shop.total).is_some());
    assert!(kept(&snap, &shop.other).is_some());
}

#[test]
fn a_report_too_large_loses_its_largest_answer() {
    let dir = TempDir::new("last-large");
    let folder = dir.join("last-state");
    let home = Home::in_folder(dir.path().to_path_buf());
    let write = |i: u8, bytes: usize| {
        let path = Kind::LastState.file(&folder, &super::hex(&[i; 32]));
        // (texts that do not compress)
        let mut x = u64::from(i) + 1;
        let mut text = String::new();
        while text.len() < bytes {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            text.push_str(&format!("{x:x}"));
        }
        let one = |name: &str, text: String| {
            (
                (name.to_string(), "v".to_string(), false),
                [i; 32],
                json!({"rows": [text]}).into(),
            )
        };
        let w = Written {
            path: path.clone(),
            home: home.clone(),
            from: Vec::new(),
            base: Some([0; 32]),
            view: None,
            answers: vec![one("large", text), one("small", "x".into())],
        };
        w.write().unwrap();
        path
    };

    let path = write(9, super::MAX_TEXT + 1);
    let kept = read(&path).unwrap();
    let names: Vec<String> = listed(&kept).map(|((page, ..), ..)| page).collect();
    assert_eq!(names, ["small"]);
}

/// Damage in a file whose answers were kept while it was sound: they are shown until the check finds it, then
/// every visual says the error.
#[test]
fn a_damaged_file_takes_the_answers_kept_off() {
    let shop = build(60_000);
    let blocks = crate::preview::open_seed_tests::in_small_chunks(&shop.path);
    std::fs::write(&shop.path, blocks).unwrap();
    crate::preview::set_ranged_min(0);
    shop.seen();
    let part = bicraft_opc::Package::open(&shop.path)
        .unwrap()
        .get("DataModel")
        .unwrap()
        .data
        .clone();
    let mut file = std::fs::read(&shop.path).unwrap();
    let head = part.len().min(200);
    let at = file.windows(head).position(|w| w == &part[..head]).unwrap();
    let mut shown = 0;
    for i in 1..12 {
        let there = at + part.len() * i / 12;
        file[there] ^= 0x04;
        std::fs::write(&shop.path, &file).unwrap();
        file[there] ^= 0x04;
        let mut s = Session::new();
        s.set_kept_folder(shop.home());
        s.set_last_state();
        if s.execute("file.open", &json!({"path": shop.path})).is_err() || s.model.is_none() {
            continue;
        }
        s.restore_last_state();
        shown += usize::from(kept(&first(&s), &shop.total).is_some());
        let snap = whole(&s);
        for v in [&shop.slicer, &shop.total, &shop.chart] {
            let d = data(&snap, v);
            assert_eq!(d["status"], "error", "damage {i}: {d}");
        }
        assert_eq!(kept(&first(&s), &shop.total), None);
        s.keep_last_state();
    }
    crate::preview::set_ranged_min(crate::preview::RANGED_FROM);
    assert!(shown > 2, "{shown}");
}

#[test]
fn the_setting_keeps_nothing_and_removes_what_was() {
    let shop = build(300);
    shop.seen();
    let mut s = shop.window();
    let said = run(&mut s, "view.kept", json!({}));
    let of = |v: &Value| v["kinds"][2].clone();
    assert_eq!(
        (&of(&said)["keep"], &of(&said)["files"]),
        (&json!(true), &json!(1))
    );
    let said = run(&mut s, "view.kept", json!({"kind": "last_state", "keep": false}));
    assert_eq!(
        (&of(&said)["keep"], &said["removed"]["files"]),
        (&json!(false), &json!(1))
    );
    assert_eq!(kept(&first(&s), &shop.total), None);
    assert_eq!(first(&s)["last_state"], json!({"keep": false}));
    whole(&s);
    s.keep_last_state();
    drop(s);
    assert!(ours(&shop.kept()).is_empty());
    let mut s = shop.window();
    run(&mut s, "view.kept", json!({"kind": "last_state", "keep": true}));
    drop(s);
    shop.seen();
    assert!(kept(&first(&shop.window()), &shop.total).is_some());
}

/// The rows of a project without data come from its queries, those of an edited table from the session.
#[test]
fn rows_that_are_not_the_files_are_not_kept() {
    let shop = build(300);
    let project = shop.dir.join("p.pbip");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": shop.path}));
    run(&mut s, "file.save_as", json!({"path": project, "cache": false}));
    drop(s);
    let shop = Shop {
        path: project,
        ..shop
    };
    shop.seen();
    assert_eq!(kept(&first(&shop.window()), &shop.total), None);
}

/// What a reader left of the report `s` of the fuzzers, as a file, its deflated text and that text.
pub(crate) fn seeds(s: &Session) -> [Vec<u8>; 3] {
    let mut ix = crate::Interactions::default();
    for action in [
        json!({"action": "slicer_toggle", "page": "main", "visual": "v0", "value": "x"}),
        json!({"action": "filter", "page": "main", "field": "T[B]", "in": ["y"]}),
        json!({"action": "page", "page": "second"}),
    ] {
        s.interact_view(&mut ix, &action).unwrap();
    }
    let answer = json!({"page": "main", "visual": "v2", "bound": false, "key": "5a".repeat(32), "data": {"status": "ok", "rows": [[1]]}});
    let kept = json!({"base": "0".repeat(64), "view": s.kept_state(&ix).unwrap(), "answers": [answer]});
    let text = kept.to_string().into_bytes();
    let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut packed, &text).unwrap();
    let packed = packed.finish().unwrap();
    [super::sealed(b"[]", &packed), packed, text]
}
