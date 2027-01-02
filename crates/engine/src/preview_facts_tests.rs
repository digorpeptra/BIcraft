//! What is known of a column answers as its rows do, goes with them, and tells nothing to who does not see them all.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` draw more questions or others.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::crc_file::Out;
use super::{GIVEN, MAGIC, TEST_ON, TOLD, fill_now, load, write, write_columns};
use crate::Session;
use crate::preview::Agg;
use crate::preview::general::V;
use crate::preview::general::storage::aggs::disk::set_test_dir;
use crate::tempdir::TempDir;

/// The numbers a test draws.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) % n.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Facts used or not on this thread, until it is dropped.
struct Using;

impl Using {
    fn facts(on: bool) -> Using {
        TEST_ON.with(|t| t.set(Some(on)));
        Using
    }
}

impl Drop for Using {
    fn drop(&mut self) {
        TEST_ON.with(|t| t.set(None));
        set_test_dir(None, None);
    }
}

/// The answers facts gave since the last time.
fn given() -> usize {
    GIVEN.with(std::cell::Cell::take)
}

/// The cells of `Sales`: a key of `Shops`, a whole number, an amount, a double, a day, with blanks among them.
fn rows(r: &mut Rng, n: usize) -> Value {
    let one = |r: &mut Rng| {
        let qty = r.below(400) as i64 - 100;
        let cents = r.below(90_000) as i64 - 9_000;
        let real = (r.below(5_000) as f64 - 700.0) / 7.0;
        let day = format!("2024-{:02}-{:02}", 1 + r.below(12), 1 + r.below(28));
        let shop = r.below(6).to_string();
        let text = format!("t{}", r.below(40));
        let mut cells = vec![json!(shop)];
        for v in [
            qty.to_string(),
            format!("{}", cents as f64 / 100.0),
            real.to_string(),
            day,
            text,
        ] {
            cells.push(if r.below(7) == 0 { Value::Null } else { json!(v) });
        }
        Value::Array(cells)
    };
    (0..n).map(|_| one(r)).collect()
}

fn give(s: &mut Session, rows: Value, replace: bool) {
    let columns = json!([
        {"name": "Shop", "type": "whole"}, {"name": "Qty", "type": "whole"}, {"name": "Amount", "type": "fixed"},
        {"name": "Real", "type": "number"}, {"name": "Day", "type": "date"}, {"name": "Text", "type": "text"},
    ]);
    let p =
        json!({"name": "Sales", "columns": columns, "rows": rows, "culture": "en-US", "replace": replace});
    run(s, "table.enter_data", p);
}

/// `Sales`, `n` rows, related to `Shops`, five of them; a role that sees the shops of the north.
fn model(r: &mut Rng, n: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Facts"}));
    give(&mut s, rows(r, n), false);
    let shops = json!([
        ["0", "North"],
        ["1", "South"],
        ["2", "North"],
        ["3", "East"],
        ["4", "South"]
    ]);
    let columns = json!([{"name": "Id", "type": "whole"}, {"name": "Region", "type": "text"}]);
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Shops", "columns": columns, "rows": shops}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Shop]", "to": "Shops[Id]"}),
    );
    run(&mut s, "role.add", json!({"name": "North"}));
    let filter = json!({"role": "North", "table": "Shops", "filter_expression": "Shops[Region] = \"North\""});
    run(&mut s, "role.set_filter", filter);
    s
}

const COLUMNS: [&str; 6] = ["Shop", "Qty", "Amount", "Real", "Day", "Text"];

/// A measure over a column, now and then under a filter that leaves some of the rows, or none out.
fn measure(r: &mut Rng) -> String {
    let c = *r.pick::<&str>(&COLUMNS);
    let of = format!("Sales[{c}]");
    let numbers = ["SUM", "AVERAGE", "MEDIAN", "STDEV.P", "VAR.S"];
    let any = [
        "COUNT",
        "COUNTBLANK",
        "DISTINCTCOUNT",
        "DISTINCTCOUNTNOBLANK",
        "MIN",
        "MAX",
    ];
    let whole = match r.below(8) {
        0..=3 if !matches!(c, "Day" | "Text") => format!("{}({of})", r.pick::<&str>(&numbers)),
        4 if !matches!(c, "Day" | "Text") => {
            format!("PERCENTILE.INC({of}, {})", r.pick::<&str>(&["0.1", "0.5", "0.9"]))
        }
        _ => format!("{}({of})", r.pick::<&str>(&any)),
    };
    match r.below(8) {
        0 => format!("CALCULATE({whole}, Sales[Shop] = {})", r.below(6)),
        1 => format!("CALCULATE({whole}, Shops[Region] = \"South\")"),
        2 => format!("CALCULATE({whole}, ALL(Sales))"),
        3 => format!("CALCULATE({whole}, REMOVEFILTERS())"),
        4 => format!("CALCULATE({whole}, CROSSFILTER(Sales[Shop], Shops[Id], BOTH))"),
        _ => whole,
    }
}

fn question(r: &mut Rng) -> String {
    let (a, b) = (measure(r), measure(r));
    match r.below(4) {
        0 => format!("EVALUATE SUMMARIZECOLUMNS(Shops[Region], \"a\", {a}, \"b\", {b})"),
        1 => format!("EVALUATE FILTER(ADDCOLUMNS(VALUES(Shops[Id]), \"a\", {a}, \"b\", {b}), Shops[Id] > 1)"),
        _ => format!("EVALUATE ROW(\"a\", {a}, \"b\", {b})"),
    }
}

/// What `q` gives, its rows or its error, in no order.
fn answer(s: &mut Session, q: &str) -> Value {
    match s.execute("dax.evaluate", &json!({"query": q})) {
        Ok(v) => {
            let mut rows: Vec<String> = (v["results"][0]["rows"].as_array().into_iter().flatten())
                .map(Value::to_string)
                .collect();
            rows.sort();
            json!(rows)
        }
        Err(e) => json!({ "error": e }),
    }
}

fn var(name: &str, or: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

/// Rows, roles and relationships change between the questions; the same session without a fact answers the same.
#[test]
fn facts_answer_as_the_rows_whatever_changes_between_the_questions() {
    let (cases, seed) = (
        var("BICRAFT_FUZZ_CASES", 240),
        var("BICRAFT_FUZZ_SEED", 0x0952_0001),
    );
    let _using = Using::facts(true);
    given();
    let (mut asked, mut session, mut filled) = (0, 0u64, 0);
    while asked < cases {
        session += 1;
        let r = &mut Rng(seed.wrapping_mul(1_000_003).wrapping_add(session));
        let mut both = [0, 0].map(|_| {
            let n = 60 + 40 * (session as usize % 3);
            model(&mut Rng(seed ^ session), n)
        });
        for _ in 0..24 {
            let change = r.below(10);
            let drawn = r.below(1 << 30) as u64;
            let q = question(r);
            let (held, blocks) = (r.below(5) == 0, r.below(2) == 0);
            let answers = both.each_mut().map(|s| match change {
                0 => {
                    let n = 40 + drawn as usize % 90;
                    give(s, rows(&mut Rng(drawn), n), true);
                }
                1 => {
                    let ends = json!({"from": "Sales[Shop]", "to": "Shops[Id]"});
                    if s.execute("relationship.remove", &ends).is_err() {
                        run(s, "relationship.add", ends);
                    }
                }
                2 => {
                    let text = ["North", "South"][drawn as usize % 2];
                    let filter = format!("Shops[Region] = \"{text}\"");
                    let p = json!({"role": "North", "table": "Shops", "filter_expression": filter});
                    run(s, "role.set_filter", p);
                }
                3 => {
                    run(s, "dax.clear_cache", json!({}));
                }
                4 | 5 => filled += fill_now(s),
                _ => {}
            });
            let [(), ()] = answers;
            let ask = |s: &mut Session, on: bool| {
                TEST_ON.with(|t| t.set(Some(on)));
                let _scope = crate::call_scope::served_roles(held.then(|| crate::call_scope::ServedRoles {
                    roles: vec!["North".into()],
                    user: "a@test".into(),
                    custom_data: None,
                }));
                let before = given();
                let v = answer(s, &q);
                // (what the first time found answers the second)
                run(s, "dax.clear_cache", json!({}));
                assert_eq!(
                    v,
                    answer(s, &q),
                    "asked again, facts: {on}, by blocks: {blocks}\n{q}"
                );
                let now = given();
                assert!(!held || now == 0, "a fact was given under a role: {q}");
                GIVEN.with(|g| g.set(before + now));
                v
            };
            let [with, without] = &mut both;
            let (a, b) = (ask(with, true), ask(without, false));
            assert_eq!(
                a, b,
                "seed {seed}, session {session}, by blocks: {blocks}, role: {held}\n{q}"
            );
            asked += 1;
        }
    }
    let given = given() as u64;
    assert!(
        given > cases / 10,
        "{given} answers from facts for {asked} questions"
    );
}

/// A `.pbix` of the model, opened again by each session of a test, and the folder of what they keep.
struct Kept {
    dir: TempDir,
    path: PathBuf,
}

const TOTALS: &str =
    "EVALUATE ROW(\"a\", SUM(Sales[Qty]), \"b\", AVERAGE(Sales[Real]), \"c\", SUM(Sales[Amount]))";

impl Kept {
    fn new() -> Kept {
        let dir = TempDir::new("facts");
        let path = dir.join("shop.pbix");
        run(
            &mut model(&mut Rng(5), 500),
            "file.save_as",
            json!({"path": path}),
        );
        set_test_dir(Some(dir.join("kept")), None);
        Kept { dir, path }
    }

    fn open(&self) -> Session {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": self.path}));
        s
    }

    /// The files of facts.
    fn files(&self) -> Vec<PathBuf> {
        let all = std::fs::read_dir(self.dir.join("kept"))
            .into_iter()
            .flatten()
            .flatten();
        all.map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == crate::kept_here::FACTS_EXT))
            .collect()
    }

    /// The file of facts a session that asks [`TOTALS`] leaves, once those made behind are in it too.
    fn asked(&self) -> PathBuf {
        let mut s = self.open();
        run(&mut s, "dax.evaluate", json!({"query": TOTALS}));
        s.background_work();
        let until = Instant::now() + Duration::from_secs(60);
        let median = |p: &Path| {
            let columns = load(p).unwrap_or_default();
            let known = columns.get(&("sales".into(), "real".into()));
            known.is_some_and(|(_, k)| k.iter().any(|(a, _)| *a == Agg::Median))
        };
        loop {
            if let [file] = self.files().as_slice()
                && median(file)
            {
                return file.clone();
            }
            assert!(Instant::now() < until, "no facts were kept");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The columns of the stored data a session has read.
fn columns_read(s: &Session) -> usize {
    s.preview.lock().columns.len()
}

#[test]
fn another_session_answers_without_reading_the_column() {
    let _using = Using::facts(true);
    let kept = Kept::new();
    kept.asked();
    for blocks in [false, true] {
        TEST_ON.with(|t| t.set(Some(false)));
        let median = "EVALUATE ROW(\"m\", MEDIAN(Sales[Real]), \"n\", COUNT(Sales[Real]), \"k\", COUNTBLANK(Sales[Qty]))";
        let mut s = kept.open();
        let want = [answer(&mut s, TOTALS), answer(&mut s, median)];
        assert!(columns_read(&s) > 0);
        TEST_ON.with(|t| t.set(Some(true)));
        let mut s = kept.open();
        assert_eq!([answer(&mut s, TOTALS), answer(&mut s, median)], want);
        assert_eq!(columns_read(&s), 0, "by blocks: {blocks}");
        // (a filter asks for the rows)
        let q = "EVALUATE ROW(\"a\", CALCULATE(SUM(Sales[Qty]), Sales[Shop] = 2))";
        let got = answer(&mut s, q);
        TEST_ON.with(|t| t.set(Some(false)));
        assert_eq!(got, answer(&mut kept.open(), q));
    }
}

/// A command that asks one question and ends keeps what it found, without the work behind.
#[test]
fn a_session_that_ends_after_its_answer_keeps_what_it_found() {
    let _using = Using::facts(true);
    let kept = Kept::new();
    let mut s = kept.open();
    let want = answer(&mut s, TOTALS);
    s.keep_what_was_found();
    drop(s);
    let mut s = kept.open();
    assert_eq!(answer(&mut s, TOTALS), want);
    assert_eq!(columns_read(&s), 0);
}

/// Making the facts of a column behind stops for whoever asks for something, and is done again after.
#[test]
fn facts_made_behind_give_way_in_the_middle_of_a_column() {
    let _using = Using::facts(true);
    let mut s = model(&mut Rng(12), 300);
    TEST_ON.with(|t| t.set(Some(false)));
    let q = "EVALUATE ROW(\"a\", SUM(Sales[Qty]), \"b\", MEDIAN(Sales[Qty]))";
    let want = answer(&mut s, q);
    TEST_ON.with(|t| t.set(Some(true)));
    let st = s.preview.lock();
    let of = st
        .columns_read()
        .into_iter()
        .find(|c| c.data.upgrade().is_some_and(|d| d.only_numbers()));
    let (column, pool) = (of.unwrap(), st.memory.pool());
    drop(st);
    let looks = std::cell::Cell::new(0);
    // (idle, but for a moment once the work has begun)
    let idle = || {
        looks.set(looks.get() + 1);
        looks.get() != 3
    };
    assert!(column.fill(&idle, pool));
    assert!(looks.get() > 5, "{} looks", looks.get());
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(answer(&mut s, q), want);
}

/// The facts of a file are of its rows and its model: under a role, after an edit, or for other rows, the rows are read.
#[test]
fn facts_of_an_earlier_session_go_with_the_data_and_the_model() {
    let _using = Using::facts(true);
    let kept = Kept::new();
    let file = kept.asked();
    let held = |kept: &Kept, change: &dyn Fn(&mut Session)| {
        let mut s = kept.open();
        change(&mut s);
        given();
        answer(&mut s, TOTALS);
        given()
    };
    assert_eq!(held(&kept, &|_| ()), 3);
    assert_eq!(held(&kept, &|s| give(s, rows(&mut Rng(9), 80), true)), 0);
    let renamed = |s: &mut Session| {
        run(
            s,
            "column.rename",
            json!({"table": "Sales", "name": "Amount", "new_name": "X"}),
        );
        run(
            s,
            "column.rename",
            json!({"table": "Sales", "name": "Qty", "new_name": "Amount"}),
        );
        run(
            s,
            "column.rename",
            json!({"table": "Sales", "name": "X", "new_name": "Qty"}),
        );
    };
    assert_eq!(held(&kept, &renamed), 0);
    {
        let _scope = crate::call_scope::served_roles(Some(crate::call_scope::ServedRoles {
            roles: vec!["North".into()],
            user: "a@test".into(),
            custom_data: None,
        }));
        assert_eq!(held(&kept, &|_| ()), 0);
    }
    // other rows in the same file
    run(
        &mut model(&mut Rng(6), 500),
        "file.save_as",
        json!({"path": kept.path, "overwrite": true}),
    );
    assert_eq!(held(&kept, &|_| ()), 0);
    assert!(file.exists());
}

/// Other rows under the very same model, and other names over the very same rows (a project, whose data keep theirs),
/// are neither given what was known.
#[test]
fn facts_of_an_earlier_session_need_both_the_same_rows_and_the_same_names() {
    let _using = Using::facts(true);
    let mut kept = Kept::new();
    let source = kept.dir.join("sales.csv");
    let save = |kept: &Kept, times: i64| {
        let rows: String = (1..400)
            .map(|i| format!("{},{},{}\n", i % 7, i * times, i))
            .collect();
        std::fs::write(&source, format!("Qty,Real,Amount\n{rows}")).unwrap();
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Facts"}));
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Qty\", Int64.Type}}, {{\"Real\", type number}}, {{\"Amount\", Int64.Type}}}}) in T",
            source.display().to_string().replace('\\', "\\\\")
        );
        let p = json!({"name": "Sales", "m": m, "data_root": kept.dir.path()});
        run(&mut s, "table.import", p);
        run(
            &mut s,
            "file.save_as",
            json!({"path": kept.path, "overwrite": true}),
        );
        let project = kept.dir.join("p.pbip");
        if !project.exists() {
            run(&mut s, "file.save_as", json!({"path": project}));
        }
    };
    let told = |kept: &Kept, change: &dyn Fn(&mut Session)| {
        let mut s = kept.open();
        change(&mut s);
        TEST_ON.with(|t| t.set(Some(false)));
        let want = answer(&mut s, TOTALS);
        TEST_ON.with(|t| t.set(Some(true)));
        run(&mut s, "dax.clear_cache", json!({}));
        given();
        assert_eq!(answer(&mut s, TOTALS), want);
        given()
    };
    save(&kept, 2);
    kept.asked();
    assert_eq!(told(&kept, &|_| ()), 3);
    save(&kept, 3);
    assert_eq!(told(&kept, &|_| ()), 0, "other rows");
    kept.path = kept.dir.join("p.pbip");
    std::fs::remove_dir_all(kept.dir.join("kept")).unwrap();
    kept.asked();
    assert_eq!(told(&kept, &|_| ()), 3);
    let swapped = |s: &mut Session| {
        for (name, new) in [("Amount", "X"), ("Qty", "Amount"), ("X", "Qty")] {
            run(
                s,
                "column.rename",
                json!({"table": "Sales", "name": name, "new_name": new}),
            );
        }
    };
    assert_eq!(told(&kept, &swapped), 0, "other names");
}

/// In a folder others may write in, a file of facts may be another's: the rows are read.
#[cfg(unix)]
#[test]
fn facts_in_a_folder_others_may_write_in_are_not_believed() {
    use std::os::unix::fs::PermissionsExt as _;
    let _using = Using::facts(true);
    let kept = Kept::new();
    let file = kept.asked();
    let told = || {
        given();
        answer(&mut kept.open(), TOTALS);
        given()
    };
    assert_eq!(told(), 3);
    let folder = file.parent().unwrap();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(told(), 0);
}

#[test]
fn a_damaged_or_hostile_file_of_facts_gives_nothing_and_goes() {
    let _using = Using::facts(true);
    let kept = Kept::new();
    let file = kept.asked();
    let good = std::fs::read(&file).unwrap();
    let whole = load(&file).unwrap();
    assert!(whole.len() >= 3);
    // (it goes with the report it was made of)
    let from = crate::preview::aggs_sources(&file).unwrap();
    assert!(
        !from.is_empty() && from.iter().all(|p| Path::new(p).exists()),
        "{from:?}"
    );
    for cut in 0..good.len() {
        std::fs::write(&file, &good[..cut]).unwrap();
        assert!(load(&file).is_none(), "cut at {cut}");
        assert!(!file.exists());
        let mut other = good.clone();
        other[cut] ^= 0x41;
        std::fs::write(&file, &other).unwrap();
        assert!(load(&file).is_none(), "altered at {cut}");
    }
    // written on purpose, its CRC-32 right: what no column can hold is refused
    let sealed = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bytes = good[..good.len() - 4].to_vec();
        change(&mut bytes);
        let crc = crc32fast::hash(&bytes);
        bytes.extend(crc.to_le_bytes());
        std::fs::write(&file, &bytes).unwrap();
        load(&file).is_some()
    };
    assert!(sealed(&|_| ()));
    let word = |at: usize, x: u64| move |b: &mut Vec<u8>| b[at..at + 8].copy_from_slice(&x.to_le_bytes());
    // the number of columns, the length of the first name
    let head = good.windows(8).position(|w| w == MAGIC).unwrap() + 8;
    for x in [0, 1, u64::MAX, 1 << 40] {
        assert!(!sealed(&word(head, x)), "{x} columns");
        assert!(!sealed(&word(head + 8, x)), "a name of {x} bytes");
    }
    // a number that is none, a count past the rows, one twice
    let s = kept.open();
    let place = {
        let mut st = s.preview.lock();
        st.sync(&s);
        st.facts_file(&s).unwrap()
    };
    assert_eq!(place.path, file);
    let kept = |facts: Vec<(Agg, V)>| {
        let columns = [(("sales".to_string(), "qty".to_string()), (10, facts))];
        write(&place, &columns.into_iter().collect()).unwrap();
        load(&file).is_some()
    };
    assert!(kept(vec![(Agg::Sum, V::Num(-2.5)), (Agg::Count, V::Num(10.0))]));
    assert!(!kept(vec![(Agg::Sum, V::Num(f64::NAN))]));
    assert!(!kept(vec![(Agg::Avg, V::Date(f64::INFINITY))]));
    assert!(!kept(vec![(Agg::Count, V::Num(11.0))]));
    assert!(!kept(vec![(Agg::Distinct, V::Num(1.5))]));
    assert!(!kept(vec![(Agg::Sum, V::Num(1.0)), (Agg::Sum, V::Num(2.0))]));
}

/// What follows the head of a file, for [`super::super::fuzz`]: an answer of each type, and each count.
pub(crate) fn seed() -> Vec<u8> {
    let key = |c: &str| ("sales".to_string(), c.to_string());
    let whole = vec![
        (Agg::Sum, V::whole(-7)),
        (Agg::Max, V::whole(i64::MAX)),
        (Agg::Avg, V::Num(-2.5)),
        (Agg::Count, V::Num(9.0)),
        (Agg::CountBlank, V::Num(1.0)),
        (Agg::Distinct, V::Num(4.0)),
        (Agg::DistinctNoBlank, V::Num(3.0)),
        (Agg::CountRows, V::Num(10.0)),
    ];
    let others = vec![
        (Agg::Min, V::Date(45_000.25)),
        (Agg::Max, V::Bool(true)),
        (Agg::Sum, V::Cur(1_234_500)),
        (Agg::Median, V::Blank),
    ];
    let columns = [(key("qty"), (10, whole)), (key("day"), (10, others))];
    let mut w = Out::new(Vec::new(), u64::MAX);
    write_columns(&mut w, &columns.into_iter().collect()).unwrap();
    w.finish().unwrap()
}

/// Under a budget that holds one column, what was found of the others still answers, and none is read again.
#[test]
fn facts_outlast_the_columns_a_budget_lets_go_of() {
    let _using = Using::facts(true);
    let kept = Kept::new();
    set_test_dir(None, None);
    let mut s = kept.open();
    let read = |s: &mut Session| run(s, "dax.memory", json!({}))["column_reads"].as_u64().unwrap();
    let want = answer(&mut s, TOTALS);
    let whole = run(&mut s, "dax.memory", json!({}))["column_bytes"]
        .as_u64()
        .unwrap();
    run(&mut s, "dax.memory", json!({"budget": whole / 2}));
    assert!(columns_read(&s) < 3);
    let before = read(&mut s);
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(answer(&mut s, TOTALS), want);
    assert_eq!(read(&mut s), before);
}

/// The columns of an import made ready behind are known before anybody asks.
#[test]
fn an_import_at_rest_knows_what_it_adds_up_to() {
    let _using = Using::facts(true);
    let mut s = model(&mut Rng(11), 300);
    let q = "EVALUATE ROW(\"a\", SUM(Sales[Qty]), \"b\", MEDIAN(Sales[Amount]))";
    TEST_ON.with(|t| t.set(Some(false)));
    let want = answer(&mut s, q);
    TEST_ON.with(|t| t.set(Some(true)));
    let (tables, pool) = {
        let st = s.preview.lock();
        let tables = st.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        (
            tables.map(std::sync::Arc::downgrade).collect::<Vec<_>>(),
            st.memory.pool(),
        )
    };
    assert!(!tables.is_empty());
    // (as `State::make_ready` does: the columns no question had numbered, then what is known of them)
    super::super::store::make_ready(tables.clone(), || true);
    super::fill_tables(&tables, &|| true, pool);
    run(&mut s, "dax.clear_cache", json!({}));
    given();
    assert_eq!(answer(&mut s, q), want);
    assert_eq!(given(), 2);
}

/// `Flat`: an id, a name and a town that it tells, unless a row says otherwise, and a number.
fn flat(s: &mut Session, r: &mut Rng, replace: bool) {
    let (n, ids) = (120 + r.below(200), 20 + r.below(50));
    let odd = if r.below(3) == 0 { r.below(n) } else { n };
    let rows: Vec<Value> = (0..n)
        .map(|i| {
            let id = r.below(ids);
            let name = if i == odd {
                "another".to_string()
            } else {
                format!("n{}", id * 7 % 61)
            };
            let town = if id.is_multiple_of(9) {
                Value::Null
            } else {
                json!(format!("t{}", id % 11))
            };
            let key = if id == 3 {
                Value::Null
            } else {
                json!(id.to_string())
            };
            json!([key, name, town, r.below(500).to_string(), i.to_string()])
        })
        .collect();
    let columns = json!([
        {"name": "Id", "type": "whole"}, {"name": "Name", "type": "text"}, {"name": "Town", "type": "text"},
        {"name": "Qty", "type": "whole"}, {"name": "Key", "type": "whole"},
    ]);
    run(
        s,
        "table.enter_data",
        json!({"name": "Flat", "columns": columns, "rows": rows, "replace": replace}),
    );
}

/// A grouping by an id and what it tells is that by the id; one row that says otherwise is seen.
#[test]
fn groups_told_by_one_column_are_those_of_the_rows() {
    let (cases, seed) = (
        var("BICRAFT_FUZZ_CASES", 240),
        var("BICRAFT_FUZZ_SEED", 0x0952_0002),
    );
    let _using = Using::facts(true);
    TOLD.with(|t| t.set(0));
    let r = &mut Rng(seed);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Flat"}));
    flat(&mut s, r, false);
    // (keys that no row of `Flat` has: it then lists a row of blanks)
    let keys: Vec<Value> = (0..40).map(|i| json!([(i * 17).to_string()])).collect();
    let p = json!({"name": "Ref", "columns": [{"name": "Of", "type": "whole"}], "rows": keys});
    run(&mut s, "table.enter_data", p);
    let related = json!({"from": "Ref[Of]", "to": "Flat[Key]"});
    run(&mut s, "relationship.add", related.clone());
    // (the towns lead to regions: a grouping by one of them is read through a column that the id tells too)
    let towns: Vec<Value> = (0..9)
        .map(|i| json!([format!("t{i}"), format!("r{}", i % 4)]))
        .collect();
    let p = json!({"name": "Towns", "columns": [{"name": "Town", "type": "text"}, {"name": "Region", "type": "text"}], "rows": towns});
    run(&mut s, "table.enter_data", p);
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Flat[Town]", "to": "Towns[Town]"}),
    );
    run(&mut s, "role.add", json!({"name": "Some"}));
    let filter = json!({"role": "Some", "table": "Flat", "filter_expression": "Flat[Qty] > 200"});
    run(&mut s, "role.set_filter", filter);
    for case in 0..cases {
        if r.below(6) == 0 {
            flat(&mut s, r, true);
        }
        if r.below(12) == 0 && s.execute("relationship.remove", &related).is_err() {
            run(&mut s, "relationship.add", related.clone());
        }
        let all = ["Flat[Id]", "Flat[Name]", "Flat[Town]", "Flat[Qty]"];
        let mut by: Vec<&str> = all.into_iter().filter(|_| r.below(3) > 0).collect();
        if by.len() < 2 {
            by = vec!["Flat[Name]", "Flat[Id]"];
        }
        if r.below(2) == 0 {
            by.reverse();
        }
        if r.below(3) == 0 {
            by.insert(r.below(by.len() + 1), "Towns[Region]");
        }
        let by = by.join(", ");
        let measure = *r.pick::<&str>(&[
            "SUM(Flat[Qty])",
            "COUNTROWS(Flat)",
            "DISTINCTCOUNT(Flat[Town])",
            "AVERAGE(Flat[Qty])",
            "CALCULATE(SUM(Flat[Qty]), ALL(Flat[Name]))",
            "COUNTROWS(Ref)",
            "SUM(Flat[Qty]) + 0",
        ]);
        let q = match r.below(5) {
            0 => format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{\"n7\", \"n14\", \"another\"}}, Flat[Name]), \"a\", {measure})"
            ),
            1 => format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, FILTER(ALL(Flat[Qty]), Flat[Qty] < 250), \"a\", {measure})"
            ),
            2 => format!("EVALUATE SUMMARIZE(Flat, {by})"),
            3 => format!("EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(Flat, {by})))"),
            _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, \"a\", {measure})"),
        };
        let (blocks, held) = (r.below(2) == 0, r.below(5) == 0);
        let _scope = crate::call_scope::served_roles(held.then(|| crate::call_scope::ServedRoles {
            roles: vec!["Some".into()],
            user: "a@test".into(),
            custom_data: None,
        }));
        let answers = [false, true, true].map(|on| {
            TEST_ON.with(|t| t.set(Some(on)));
            // (in the order given: that of the rows, however they were found)
            let v = match s.execute("dax.evaluate", &json!({"query": q})) {
                Ok(v) => v["results"][0]["rows"].clone(),
                Err(e) => json!({ "error": e }),
            };
            if !held {
                run(&mut s, "dax.clear_cache", json!({}));
            }
            v
        });
        assert_eq!(
            answers[0], answers[1],
            "seed {seed}, case {case}, by blocks: {blocks}, role: {held}\n{q}"
        );
        assert_eq!(
            answers[1], answers[2],
            "asked again: seed {seed}, case {case}\n{q}"
        );
    }
    let told = TOLD.with(std::cell::Cell::get) as u64;
    assert!(told > cases / 10, "{told} groupings told for {cases} questions");
}

/// A step of a Power Query query changed and applied is a refresh of its table: its facts go, those of the others stay.
#[test]
fn an_applied_step_lets_go_of_the_facts_of_its_table_alone() {
    let rows = |factor: usize, step: &str| {
        let cells: Vec<String> = (1..200).map(|i| format!("{{{}}}", i * factor)).collect();
        let all = cells.join(", ");
        format!("let S = #table(type table [Qty = Int64.Type], {{{all}}}){step}")
    };
    let _using = Using::facts(true);
    let dir = TempDir::new("facts-step");
    let path = dir.join("two.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Two"}));
    for (name, factor) in [("A", 1), ("B", 3)] {
        run(
            &mut s,
            "table.import",
            json!({"name": name, "m": rows(factor, " in S")}),
        );
    }
    run(&mut s, "file.save_as", json!({"path": path}));
    let ask = |s: &mut Session, table: &str| {
        given();
        let q = format!("EVALUATE ROW(\"q\", SUM({table}[Qty]))");
        let v = run(s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"][0]["[q]"].clone();
        run(s, "dax.clear_cache", json!({}));
        (v, given())
    };
    for blocks in [false, true] {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        for (table, total) in [("A", 19_900), ("B", 59_700)] {
            assert_eq!(ask(&mut s, table), (json!(total), 0));
            assert_eq!(ask(&mut s, table), (json!(total), 1), "asked again");
        }
        let kept = ", K = Table.SelectRows(S, each [Qty] > 100) in K";
        run(
            &mut s,
            "query.apply",
            json!({"queries": [{"name": "A", "expression": rows(1, kept)}]}),
        );
        assert_eq!(
            ask(&mut s, "A"),
            (json!(14_850), 0),
            "the rows read, by blocks: {blocks}"
        );
        assert_eq!(
            ask(&mut s, "B"),
            (json!(59_700), 1),
            "untouched, by blocks: {blocks}"
        );
    }
}
