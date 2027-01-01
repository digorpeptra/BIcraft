//! A large file asked for the first time: what its first questions do not read, and that their answers are those of
//! the same file read whole.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::store::ColData;
use crate::Session;
use crate::tempdir::TempDir;

/// Rows of the file.
const ROWS: usize = 6_000;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A fact whose `Bytes` are far apart and nearly all different, some of them blank, `Name` a long text of its own for
/// each row and `Kind` one of a few, related to a table of kinds; a page of one card.
fn build(dir: &Path) -> PathBuf {
    let path = dir.join("cold.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Cold"}));
    let bytes = |i: usize| match i % 97 {
        5 => "null".to_string(),
        _ => (i * 7_919 % 6_007 * 215_503 + i % 3).to_string(),
    };
    let rows: Vec<String> = (0..ROWS)
        .map(|i| {
            let name = format!(
                "{:x} scene {i} {}",
                i as u64 * 2_654_435_761 % 4_294_967_291,
                "é".repeat(i % 3)
            );
            format!("{{{i}, {}, \"{name}\", {}, {}}}", bytes(i), i % 7, i % 11)
        })
        .collect();
    let m = format!(
        "let Source = #table(type table [Id = Int64.Type, Bytes = Int64.Type, Name = text, Kind = Int64.Type, \
         Other = Int64.Type], {{{}}}) in Source",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Scenes", "m": m}));
    let kinds: Vec<String> = (0..7).map(|k| format!("{{{k}, \"kind {k}\"}}")).collect();
    let m = format!(
        "let Source = #table(type table [Kind = Int64.Type, Label = text], {{{}}}) in Source",
        kinds.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Kinds", "m": m}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Scenes[Kind]", "to": "Kinds[Kind]"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Scenes", "name": "Total", "expression": "SUM(Scenes[Bytes])"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

/// The file opened with its data left in it, compressed, or read whole.
fn open(path: &Path, left: bool) -> Session {
    super::set_ranged_min(if left { 0 } else { usize::MAX });
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    super::set_ranged_min(super::RANGED_FROM);
    s
}

fn ask(s: &mut Session, dax: &str) -> Value {
    run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE {dax}"), "max_rows": 100_000}),
    )["results"]
        .clone()
}

fn column(s: &Session, name: &str) -> Option<Arc<ColData>> {
    let key = ("scenes".to_string(), name.to_string());
    s.preview.lock().columns.get(&key).and_then(|c| c.clone().ok())
}

const LIST: &str = "TOPN(20, SELECTCOLUMNS(Scenes, \"name\", Scenes[Name], \"bytes\", Scenes[Bytes]), [bytes], DESC, [name], ASC)";

/// Whatever is asked first, and next, the answers are those of the file read whole.
#[test]
fn first_answers_are_those_of_the_whole_file() {
    let dir = TempDir::new("open-cold");
    let path = build(&dir);
    let asked = [
        "ROW(\"s\", SUM(Scenes[Bytes]), \"a\", AVERAGE(Scenes[Bytes]), \"n\", COUNT(Scenes[Bytes]), \"b\", COUNTBLANK(Scenes[Bytes]))",
        LIST,
        "ROW(\"d\", DISTINCTCOUNT(Scenes[Bytes]), \"n\", DISTINCTCOUNT(Scenes[Name]), \"m\", MAX(Scenes[Bytes]), \"l\", MIN(Scenes[Bytes]))",
        "SUMMARIZECOLUMNS(Kinds[Label], TREATAS({3, 5}, Scenes[Other]), \"s\", [Total])",
        "SUMMARIZECOLUMNS(Kinds[Label], FILTER(ALL(Scenes[Bytes]), Scenes[Bytes] >= 400000000), \"s\", [Total], \"n\", COUNTROWS(Scenes))",
        "TOPN(5, VALUES(Scenes[Bytes]), [Bytes], ASC)",
        "ROW(\"x\", MEDIAN(Scenes[Bytes]), \"y\", MAXX(Scenes, LEN(Scenes[Name])))",
        "FILTER(SELECTCOLUMNS(Scenes, \"i\", Scenes[Id], \"b\", Scenes[Bytes], \"t\", Scenes[Name]), [i] < 9 || ISBLANK([b]))",
    ];
    let mut whole = open(&path, false);
    let want: Vec<Value> = asked.iter().map(|q| ask(&mut whole, q)).collect();
    for first in 0..asked.len() {
        let mut s = open(&path, true);
        for k in 0..asked.len() {
            let i = (first + k) % asked.len();
            assert_eq!(ask(&mut s, asked[i]), want[i], "{} asked after {k}", asked[i]);
        }
    }
}

/// Whether the values of `Bytes` have their codes.
fn numbered(s: &Session) -> bool {
    let c = column(s, "bytes").unwrap();
    let numbering = c.codes.col_packed().and_then(|p| p.numbering());
    numbering
        .unwrap_or_else(|| panic!("found when it was read"))
        .is_made()
}

/// A sum of numbers on a line over their ids, or a list ordered by them, finds the code of none; who asks for one has it.
#[test]
fn a_sum_numbers_no_value() {
    let dir = TempDir::new("open-cold-sum");
    let path = build(&dir);
    let mut s = open(&path, true);
    ask(&mut s, "ROW(\"s\", SUM(Scenes[Bytes]))");
    assert!(!numbered(&s));
    ask(
        &mut s,
        "SUMMARIZECOLUMNS(Kinds[Label], \"s\", [Total], \"a\", AVERAGE(Scenes[Bytes]))",
    );
    assert!(!numbered(&s));
    ask(&mut s, "ROW(\"d\", DISTINCTCOUNT(Scenes[Bytes]))");
    assert!(numbered(&s));
}

/// No value of a column whose ids are far apart is past what is taken for the farthest, which says whether the sums of rows
/// not read may be past a whole number, and be an error to tell.
#[test]
fn the_farthest_value_bounds_those_far_apart() {
    let dir = TempDir::new("open-cold-far");
    let path = build(&dir);
    let mut s = open(&path, true);
    ask(&mut s, "ROW(\"s\", SUM(Scenes[Bytes]))");
    let c = column(&s, "bytes").unwrap();
    assert!(c.codes.affine().is_some(), "its ids lead to its values");
    let far = c.values.each(|v| match v {
        bicraft_vertipaq::CellValue::Int(x) => x.unsigned_abs(),
        _ => 0,
    });
    let largest = far.into_iter().max().unwrap();
    assert!(largest > 1 << 30);
    assert!(super::general::leading::farthest(&c) >= largest);
}

/// A list of a few rows reads their texts, not the dictionary; one of many reads it. (The file is held whole: compressed,
/// a dictionary so small is in one block, which is no less to decompress.)
#[test]
fn a_short_list_reads_its_own_texts() {
    let _evaluator = crate::preview::by_evaluator();
    let dir = TempDir::new("open-cold-list");
    let path = build(&dir);
    let mut s = open(&path, false);
    let unread = |s: &Session| column(s, "name").unwrap().values.unread() > 0;
    ask(&mut s, LIST);
    assert!(unread(&s), "the dictionary was read for twenty texts");
    ask(&mut s, "ROW(\"m\", MAXX(Scenes, LEN(Scenes[Name])))");
    assert!(!unread(&s));
}

/// The columns a question names are read together, before it is evaluated: here one that no branch taken reads.
#[test]
fn the_columns_a_question_names_are_read_together() {
    if bicraft_scan::configured_threads() < 2 {
        return;
    }
    let dir = TempDir::new("open-cold-together");
    let path = build(&dir);
    let mut s = open(&path, true);
    ask(
        &mut s,
        "ROW(\"x\", IF(COUNTROWS(Kinds) > 100, SUM(Scenes[Other]), [Total]))",
    );
    assert!(column(&s, "other").is_some() && column(&s, "bytes").is_some());
    assert!(column(&s, "name").is_none(), "nobody named it");
}

/// G960: the columns that a question names ahead are left unread once its asker left, and the same one asked again reads them.
#[test]
fn the_columns_named_ahead_are_not_read_for_an_asker_who_left() {
    let dir = TempDir::new("open-cold-left");
    let path = build(&dir);
    let s = open(&path, true);
    let limits = super::PreviewLimits {
        rows_per_visual: 10,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: 1_000_000,
        fallback_rows: 1_000,
        budget: std::time::Duration::from_secs(3600),
        now: 0.0,
        utc_offset: 0.0,
    };
    let names = ["other", "bytes", "id"];
    let named = names.map(|c| ("Scenes".to_string(), c.to_string()));
    for left in [true, false] {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(left));
        let _asked = crate::call_scope::cancel(Some(flag));
        let mut st = s.preview.acquire(&s);
        let mut ctx = super::Ctx {
            s: &s,
            st: &mut st,
            model: s.model.as_ref().unwrap(),
            limits: &limits,
        };
        ctx.read_together(&named, (&[], &[]), 2);
        drop(st);
        assert_eq!(names.map(|c| column(&s, c).is_none()), [left; 3], "left: {left}");
    }
}

/// A list reads whole what orders it first, and what it shows besides in its rows alone; the same again, other lists and
/// what else is asked then have the answers of the file read whole.
#[test]
fn a_list_reads_what_it_shows_in_its_rows_alone() {
    let dir = TempDir::new("open-cold-few");
    let path = build(&dir);
    let shown = "\"id\", Scenes[Id], \"name\", Scenes[Name], \"kind\", Scenes[Kind], \"bytes\", Scenes[Bytes], \"other\", Scenes[Other]";
    let list = |n: usize, of: &str, order: &str| {
        let by: Vec<String> = order.split(", ").map(|k| k.replace(' ', ", ")).collect();
        format!(
            "TOPN({n}, SELECTCOLUMNS({of}, {shown}), {}) ORDER BY {order}, [id] ASC",
            by.join(", ")
        )
    };
    // (the lists, and what each leaves unread the first time)
    let asked: [(String, &[&str]); 9] = [
        (
            list(20, "Scenes", "[bytes] DESC"),
            &["id", "name", "kind", "other"],
        ),
        (
            list(20, "Scenes", "[bytes] DESC, [name] ASC"),
            &["id", "name", "kind", "other"],
        ),
        // (blanks first, sixty of them, which tie)
        (
            list(10, "Scenes", "[bytes] ASC, [name] DESC, [other] ASC"),
            &["id", "name", "kind", "other"],
        ),
        (
            list(10, "Scenes", "[bytes] ASC, [other] ASC, [kind] DESC, [name] ASC"),
            &["id", "name"],
        ),
        (
            list(7, "FILTER(Scenes, Scenes[Other] = 3)", "[bytes] DESC, [id] ASC"),
            &["id", "name", "kind"],
        ),
        // (one in seven rows ties: read whole)
        (
            list(5, "Scenes", "[kind] DESC, [name] ASC"),
            &["id", "bytes", "other"],
        ),
        (list(0, "Scenes", "[bytes] DESC"), &[]),
        (
            list(3, "Scenes", "[name] DESC, [id] ASC"),
            &["id", "bytes", "kind", "other"],
        ),
        (
            "ROW(\"n\", DISTINCTCOUNT(Scenes[Name]), \"o\", SUM(Scenes[Other]), \"b\", [Total])".into(),
            &[],
        ),
    ];
    let mut whole = open(&path, false);
    let want: Vec<Value> = asked.iter().map(|(q, _)| ask(&mut whole, q)).collect();
    for first in 0..asked.len() {
        let mut s = open(&path, true);
        let (q, unread) = &asked[first];
        for again in 0..2 {
            assert_eq!(ask(&mut s, q), want[first], "{q}, asked {again} times before");
            for c in *unread {
                assert!(column(&s, c).is_none(), "{c} was read whole for {q}");
            }
            // (what orders it first is told by its ids; a list of no row is not one of these)
            if !unread.is_empty() && q.contains("[bytes] DESC") && q.contains("SELECTCOLUMNS(Scenes,") {
                assert!(!numbered(&s), "the values were numbered for {q}");
            }
        }
        for k in 1..asked.len() {
            let i = (first + k) % asked.len();
            assert_eq!(ask(&mut s, &asked[i].0), want[i], "{} after {k} more", asked[i].0);
        }
    }
}

/// Orders whose customers are told by texts, in another case than theirs for some, a customer nobody knows for others
/// and none for a few; `Paid` are amounts with cents, nearly all different, some blank.
fn build_texts(dir: &Path) -> PathBuf {
    let path = dir.join("texts.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Texts"}));
    let rows: Vec<String> = (0..ROWS)
        .map(|i| {
            let k = i * 7_919 % 700;
            let who = match i % 89 {
                3 => "null".to_string(),
                4 | 5 => format!("\"CUSTOMER {k} é\""),
                6 => format!("\"nobody {}\"", i % 5),
                _ => format!("\"customer {k} é\""),
            };
            let paid = match i % 101 {
                7 => "null".to_string(),
                _ => format!("{}.{}", i * 104_729 % 99_991 * 997, i % 4 * 25),
            };
            format!("{{{who}, {paid}}}")
        })
        .collect();
    let m = format!(
        "let Source = #table(type table [Who = text, Paid = number], {{{}}}) in Source",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Orders", "m": m}));
    let who: Vec<String> = (0..690)
        .rev()
        .map(|k| format!("{{\"customer {k} é\", \"town {}\"}}", k % 23))
        .collect();
    let m = format!(
        "let Source = #table(type table [Who = text, Town = text], {{{}}}) in Source",
        who.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Customers", "m": m}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Orders[Who]", "to": "Customers[Who]"}),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

fn unread(s: &Session, table: &str, name: &str) -> bool {
    let key = (table.to_string(), name.to_string());
    let held = s.preview.lock().columns.get(&key).and_then(|c| c.clone().ok());
    held.unwrap_or_else(|| panic!("{name} was not read"))
        .values
        .unread()
        > 0
}

const BY_TOWN: &str = "SUMMARIZECOLUMNS(Customers[Town], TREATAS({\"town 3\", \"town 7\", BLANK()}, Customers[Town]), \
     \"s\", SUM(Orders[Paid]), \"n\", COUNTROWS(Orders))";

/// A question that crosses a relationship between texts reads the index the file has of it, not the texts; and once
/// the model is of another language, whose texts are others alike, matches them.
#[test]
fn a_relationship_between_texts_is_read_from_the_file() {
    let dir = TempDir::new("open-cold-texts");
    let path = build_texts(&dir);
    let asked = [
        BY_TOWN,
        "SUMMARIZECOLUMNS(Customers[Town], \"s\", SUM(Orders[Paid]), \"n\", COUNTROWS(Orders))",
        "ROW(\"b\", CALCULATE(COUNTROWS(Orders), ISBLANK(Customers[Town])), \"n\", COUNTROWS(VALUES(Customers[Town])))",
        "SUMMARIZECOLUMNS(Orders[Who], TREATAS({\"town 3\"}, Customers[Town]), \"n\", COUNTROWS(Orders))",
    ];
    // (what the keys say)
    let mut whole = open(&path, false);
    super::general::rels::set_from_file(false);
    let want: Vec<Value> = asked.iter().map(|q| ask(&mut whole, q)).collect();
    super::general::rels::set_from_file(true);
    for first in 0..asked.len() {
        let mut s = open(&path, true);
        for k in 0..asked.len() {
            let i = (first + k) % asked.len();
            assert_eq!(ask(&mut s, asked[i]), want[i], "{} asked after {k}", asked[i]);
        }
    }
    let mut s = open(&path, true);
    ask(&mut s, BY_TOWN);
    assert!(unread(&s, "orders", "who") && unread(&s, "customers", "who"));
    let mut s = open(&path, true);
    run(&mut s, "model.set", json!({"culture": "fr-FR"}));
    ask(&mut s, BY_TOWN);
    assert!(!unread(&s, "orders", "who") && !unread(&s, "customers", "who"));
}

/// A text looked for among those of a column has the code the table of all of them gives, whatever its case or letters; the
/// table is made once many were looked for.
#[test]
fn a_text_looked_for_has_the_code_of_the_table() {
    use super::store::{CodeIndex, Key};
    use bicraft_vertipaq::CellValue;
    use bicraft_vertipaq::system::TextStorage;
    let dir = TempDir::new("open-cold-sought");
    let path = build(&dir);
    let mut s = open(&path, true);
    ask(&mut s, "ROW(\"n\", MAXX(Scenes, LEN(Scenes[Name])))");
    let c = column(&s, "name").unwrap();
    // (its file's, then the same in memory, as an import has them)
    let held = c.values.cells().map(|v| v.into_owned()).skip(1).collect();
    let held = bicraft_vertipaq::CodedColumn::from_values(held).unwrap();
    let held = std::sync::Arc::new(super::store::ColData::of_loaded(held).unwrap());
    assert!(held.values.in_place() && !c.values.in_place());
    let cultures = ["en-US", "fr-FR", "cs-CZ"].map(|culture| TextStorage::for_culture(culture, false));
    for (c, keys) in cultures.iter().flat_map(|keys| [(&c, keys), (&held, keys)]) {
        let table = CodeIndex::new(&c.values, |v| Key::related(v, keys));
        let (mut found, mut none) = (0, 0);
        for i in 0..600 {
            let own = match c.values.cell(1 + i * 7).into_owned() {
                CellValue::Text(t) => t,
                v => panic!("{v:?}"),
            };
            let text = match i % 6 {
                0 | 1 => own,
                2 => own.to_ascii_uppercase(),
                3 => own.to_uppercase(),
                4 => own.chars().take(17).collect(),
                _ => format!("{own}x"),
            };
            let wanted = Key::related(&CellValue::Text(text.clone()), keys).unwrap();
            let want = table.code(&c.values, &wanted, |v| Key::related(v, keys));
            // (as a column nobody looked in)
            c.forget_sought();
            let got = c.code_of_text(&text, keys);
            assert_eq!(got, Some(want), "{text}");
            assert_eq!(c.code_of_text(&text, keys), Some(want), "{text}, again");
            found += usize::from(want.is_some());
            none += usize::from(want.is_none());
        }
        assert!(found > 200 && none > 100, "{found} {none}");
    }
    let keys = TextStorage::for_culture("en-US", false);
    c.forget_sought();
    held.forget_sought();
    assert!(held.code_of_text("é", &keys).is_some());
    assert_eq!(c.code_of_text("é", &keys), None, "no letter to compare");
    c.forget_sought();
    // (several at once, one of them twice and one that is there already)
    let own = |code: usize| match c.values.cell(code).into_owned() {
        CellValue::Text(t) => t,
        v => panic!("{v:?}"),
    };
    let texts = [
        own(900),
        own(17).to_ascii_uppercase(),
        "nobody".into(),
        own(900),
        own(3),
    ];
    assert_eq!(c.code_of_text(&texts[1], &keys), Some(Some(17)));
    assert!(c.look_for(&texts.each_ref().map(String::as_str), &keys).is_some());
    let codes = texts.each_ref().map(|t| c.code_of_text(t, &keys));
    assert_eq!(
        codes,
        [900, 17, 0, 900, 3].map(|n| Some(Some(n).filter(|n| *n > 0)))
    );
    c.forget_sought();
    let told = (0..40).filter(|i| c.code_of_text(&format!("a{i}"), &keys).is_some());
    assert!(told.count() < 40, "the table is made in the end");
}

/// The list of the rows of one name keeps where the name is: the next question that asks for the same one does not look for it among all the
/// names again, nor is a table of them made.
#[test]
fn the_rows_of_one_name_are_looked_for_once() {
    let dir = TempDir::new("open-cold-one");
    let path = build(&dir);
    let mut whole = open(&path, false);
    {
        let mut s = open(&path, true);
        ask(&mut s, "ROW(\"n\", MAXX(Scenes, LEN(Scenes[Name])))");
        let name = ask(
            &mut whole,
            "TOPN(1, SELECTCOLUMNS(Scenes, \"n\", Scenes[Name], \"i\", Scenes[Id]), [i], DESC)",
        );
        let name = name[0]["rows"][0]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone();
        let q = format!(
            "CALCULATETABLE(Scenes, Scenes[Name] = \"{}\")",
            name.as_str().unwrap().to_ascii_uppercase()
        );
        let want = ask(&mut whole, &q);
        assert_eq!(want[0]["rows"].as_array().unwrap().len(), 1, "{q}");
        for _ in 0..3 {
            assert_eq!(ask(&mut s, &q), want, "{q}");
        }
        let c = column(&s, "name").unwrap();
        assert_eq!(c.sought(), 1);
        assert!(c.derived.get().index.get().is_none());
    }
}
