//! Relationships over whole-number keys of every spread (G652; G490, cause 15): near one another, far
//! apart, negative, past what offsets hold, one alone, with blanks and with rows of no key. Each random
//! model is loaded from CSV files, saved, opened again, refreshed with keys of another spread, and
//! every answer is the general evaluator's.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};

use super::same_tests::{Answer, EXACT, agree, apart};
use super::set_storage_engine;
use crate::Session;
use crate::tempdir::TempDir;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        (self.0 >> 33) % n.max(1)
    }
}

/// How the keys of a table lie.
const SPREADS: [(&str, i64, i64); 7] = [
    // (what, first, step at most)
    ("near", 1, 2),
    ("some way apart", -500, 300),
    ("nine digits", 100_000_000, 9_000_000),
    ("negative and far", -900_000_000, 12_000_000),
    ("huge", 4_000_000_000_000_000, 90_000_000_000_000),
    ("up to the last offset", 0, 32_000_000),
    ("offsets past thirty bits", 500_000, 66_000_000),
];

/// `n` distinct keys of a spread, ascending, the last as far as the spread goes.
fn keys(r: &mut Rng, (_, first, step): (&str, i64, i64), n: usize) -> Vec<i64> {
    let mut at = first;
    (0..n)
        .map(|_| {
            at += 1 + r.below(step as u64) as i64;
            at
        })
        .collect()
}

/// Writes both tables. The fact's key has rows without one and rows of a key the dimension lacks; its
/// `Ref` holds the same numbers and is in no relationship. Returns its rows and the sum of `Qty`.
fn write_files(dir: &Path, r: &mut Rng, keys: &[i64], rows: usize) -> (usize, i64) {
    let mut dim = String::from("Key,Name,Weight\n");
    for (i, k) in keys.iter().enumerate() {
        writeln!(dim, "{k},N{},{}", i % 7, i % 5).unwrap();
    }
    let mut fact = String::from("Key,Ref,Qty\n");
    let mut total = 0;
    for _ in 0..rows {
        let k = keys[r.below(keys.len() as u64) as usize];
        let key = match r.below(20) {
            0 => String::new(),
            1 => (k + 1).to_string(),
            _ => k.to_string(),
        };
        let again = if r.below(12) == 0 {
            String::new()
        } else {
            k.to_string()
        };
        let qty = r.below(90) as i64 - 20;
        total += qty;
        writeln!(fact, "{key},{again},{qty}").unwrap();
    }
    std::fs::write(dir.join("dim.csv"), dim).unwrap();
    std::fs::write(dir.join("fact.csv"), fact).unwrap();
    (rows, total)
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn import(s: &mut Session, dir: &Path, name: &str, types: &str) {
    let file = dir.join(format!("{}.csv", name.to_lowercase()));
    let file = file.display().to_string().replace('\\', "\\\\");
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{file}\"), [Delimiter=\",\", Encoding=65001]), \
         P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
         T = Table.TransformColumnTypes(P, {{{types}}}) in T"
    );
    run(s, "table.import", json!({"name": name, "m": m, "data_root": dir}));
}

fn relate(s: &mut Session) {
    run(
        s,
        "relationship.add",
        json!({"from": "Fact[Key]", "to": "Dim[Key]", "from_cardinality": "many", "to_cardinality": "one"}),
    );
}

fn queries(r: &mut Rng, keys: &[i64]) -> Vec<String> {
    let some = |r: &mut Rng| keys[r.below(keys.len() as u64) as usize];
    let (a, b, c) = (some(r), some(r), some(r));
    let (low, high) = (a.min(b), a.max(b));
    vec![
        "EVALUATE SUMMARIZECOLUMNS(Dim[Key], \"n\", COUNTROWS(Fact), \"q\", SUM(Fact[Qty]))".into(),
        "EVALUATE SUMMARIZECOLUMNS(Dim[Name], \"n\", COUNTROWS(Fact), \"q\", SUM(Fact[Qty]), \
         \"d\", DISTINCTCOUNT(Fact[Key]), \"r\", DISTINCTCOUNT(Fact[Ref]))"
            .into(),
        "EVALUATE SUMMARIZECOLUMNS(Fact[Ref], \"q\", SUM(Fact[Qty]), \"s\", SUM(Fact[Ref]), \
         \"m\", MAX(Fact[Key]))"
            .into(),
        "EVALUATE SUMMARIZECOLUMNS(Fact[Key], Dim[Name], \"q\", SUM(Fact[Qty]), \"l\", MIN(Fact[Ref]))"
            .into(),
        "EVALUATE SUMMARIZECOLUMNS(Dim[Name], \"w\", SUMX(Fact, Fact[Qty] * RELATED(Dim[Weight])))".into(),
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Dim[Name], \"q\", CALCULATE(SUM(Fact[Qty]), Fact[Ref] >= {low}, \
             Fact[Ref] <= {high}), \"k\", CALCULATE(COUNTROWS(Fact), Dim[Key] > {c}))"
        ),
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Fact[Ref], TREATAS({{{a}, {b}, {c}, 5}}, Fact[Key]), \"n\", \
             COUNTROWS(Fact))"
        ),
        "EVALUATE TOPN(9, SELECTCOLUMNS(Fact, \"r\", Fact[Ref], \"q\", Fact[Qty], \"k\", Fact[Key]), [r], DESC, [q])".into(),
        "EVALUATE TOPN(70, FILTER(Fact, Fact[Qty] > 3), Fact[Ref], ASC, RELATED(Dim[Weight]), DESC)".into(),
        format!("EVALUATE FILTER(Fact, Fact[Ref] > {low} && Fact[Ref] <= {high})"),
        "EVALUATE ROW(\"n\", COUNTROWS(Fact), \"q\", SUM(Fact[Qty]), \"a\", AVERAGE(Fact[Ref]), \
         \"b\", COUNTBLANK(Fact[Key]), \"d\", DISTINCTCOUNT(Fact[Ref]))"
            .into(),
    ]
}

fn ask(s: &mut Session, q: &str, storage: bool) -> Answer {
    set_storage_engine(storage);
    let r = s.execute("dax.evaluate", &json!({"query": q, "max_rows": 100_000}));
    set_storage_engine(true);
    r
}

/// Every query's answer from the storage engine, cold and warm, is the general evaluator's; the rows
/// and their total are the file's.
fn check(path: &Path, r: &mut Rng, keys: &[i64], (rows, total): (usize, i64), what: &str) {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let all = ask(
        &mut s,
        "EVALUATE ROW(\"n\", COUNTROWS(Fact), \"q\", SUM(Fact[Qty]))",
        true,
    )
    .unwrap();
    let row = &all["results"][0]["rows"][0];
    assert_eq!(
        (row["[n]"].as_i64(), row["[q]"].as_i64()),
        (Some(rows as i64), Some(total)),
        "{what}"
    );
    for q in queries(r, keys) {
        let reference = ask(&mut s, &q, false);
        assert!(reference.is_ok(), "{what}\n{q}\n{reference:?}");
        for way in ["cold", "warm"] {
            if way == "cold" {
                run(&mut s, "dax.clear_cache", json!({}));
            }
            let got = ask(&mut s, &q, true);
            assert!(
                agree(&reference, &got, false, EXACT),
                "{what}, {way}\n{q}\n{:?}",
                apart(&reference, &got, EXACT)
            );
        }
    }
}

#[test]
fn keys_of_every_spread_save_refresh_and_answer() {
    let mut r = Rng(652);
    for (i, spread) in SPREADS.into_iter().enumerate() {
        let next = SPREADS[(i + 2) % SPREADS.len()];
        let dir = TempDir::new("far-keys");
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        // one key alone in one case, else some tens of them
        let count = if i == 3 { 1 } else { 40 + r.below(25) as usize };
        let first = keys(&mut r, spread, count);
        let told = write_files(&data, &mut r, &first, 900);
        let what = format!("{} ({count} keys)", spread.0);

        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Keys", "culture": "en-US"}));
        import(
            &mut s,
            &data,
            "Dim",
            "{\"Key\", Int64.Type}, {\"Name\", type text}, {\"Weight\", Int64.Type}",
        );
        import(
            &mut s,
            &data,
            "Fact",
            "{\"Key\", Int64.Type}, {\"Ref\", Int64.Type}, {\"Qty\", Int64.Type}",
        );
        run(&mut s, "report.new", json!({}));
        let path = dir.join("keys.pbix");
        let late = i % 2 == 1;
        if !late {
            relate(&mut s);
        }
        run(&mut s, "file.save_as", json!({"path": path, "data_root": data}));
        if late {
            // the relationship is drawn between two tables already saved
            let mut s = Session::new();
            run(&mut s, "file.open", json!({"path": path}));
            relate(&mut s);
            run(&mut s, "file.save", json!({}));
        }
        check(&path, &mut r, &first, told, &what);

        let what = format!("{what}, then {}", next.0);
        let second = keys(&mut r, next, 50);
        let told = write_files(&data, &mut r, &second, 700);
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path, "data_root": data}));
        run(&mut s, "model.refresh", json!({}));
        check(&path, &mut r, &second, told, &what);
    }
}

/// The least and the greatest of numbers far apart: where each row's is among them is kept from the first
/// time every row was read, not looked for by each question.
#[test]
fn extremes_of_far_numbers_look_for_their_places_once() {
    let mut r = Rng(801);
    let dir = TempDir::new("far-extremes");
    let keys = keys(&mut r, SPREADS[6], 45);
    write_files(&dir, &mut r, &keys, 900);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Keys", "culture": "en-US"}));
    let types = "{\"Key\", Int64.Type}, {\"Ref\", Int64.Type}, {\"Qty\", Int64.Type}";
    import(&mut s, &dir, "Fact", types);
    run(&mut s, "report.new", json!({}));
    let path = dir.join("extremes.pbix");
    run(&mut s, "file.save_as", json!({"path": path, "data_root": &*dir}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let q = "EVALUATE SUMMARIZECOLUMNS(Fact[Qty], \"l\", MIN(Fact[Ref]), \"m\", MAX(Fact[Ref]))";
    let numbered = |s: &Session| {
        let model = s.model.as_ref().unwrap();
        let d = super::super::with_ctx(s, model, 100_000, |c| c.column_raw("Fact", "Ref")).unwrap();
        let ids = d.codes.col_packed().unwrap();
        assert!(ids.is_far());
        ids.is_numbered()
    };
    // (a sum reads the ids as they are)
    ask(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Fact[Qty], \"s\", SUM(Fact[Ref]))",
        true,
    )
    .unwrap();
    assert!(!numbered(&s));
    let got = ask(&mut s, q, true);
    assert!(numbered(&s));
    // (the general evaluator last: it unpacks the column)
    run(&mut s, "dax.clear_cache", json!({}));
    assert!(agree(&ask(&mut s, q, false), &got, false, EXACT));
}

/// How long the relationship's index is in the file, and whether the fact's key has a dictionary.
fn stored(path: &Path) -> (usize, bool) {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let (_, abf) =
        bicraft_pbix::read_data_model_keeping(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap();
    let abf = abf.unwrap();
    let parsed = bicraft_abf::Abf::parse(&abf).unwrap();
    let named = |start: &str, end: &str| {
        let files = parsed.files().iter();
        files
            .filter(|f| f.path.ends_with(end) && f.path.split('/').any(|seg| seg.starts_with(start)))
            .map(|f| parsed.data(f).unwrap().to_vec())
            .collect::<Vec<_>>()
    };
    let index = named("R$", ".idfmeta");
    let rows = index
        .iter()
        .map(|b| bicraft_vertipaq::parse_idfmeta(b).unwrap().row_count().unwrap());
    let rows = rows.max().unwrap();
    let dictionaries = named("Fact (", ".dictionary").len();
    (usize::try_from(rows).unwrap(), dictionaries > 1)
}

/// A file whose keys were saved as offsets, with an index as long as the largest of them (what BIcraft
/// wrote up to 0.14.0), opens and answers; its dimension refreshed, the fact's key gets a dictionary.
#[test]
fn a_file_saved_with_offsets_opens_and_is_corrected_by_a_refresh() {
    let dir = TempDir::new("far-keys-old");
    let path = dir.join("offsets.pbix");
    std::fs::write(&path, include_bytes!("../tests/fixtures/far-keys/offsets.pbix")).unwrap();
    let keys: Vec<i64> = (0..60).map(|i| 1 + i * 8_191).collect();
    let quantity: i64 = (0..400).map(|j| j % 13).sum();
    let answers = |s: &mut Session| {
        for q in [
            "EVALUATE SUMMARIZECOLUMNS(Dim[Name], \"n\", COUNTROWS(Fact), \"q\", SUM(Fact[Qty]))",
            "EVALUATE SUMMARIZECOLUMNS(Fact[Key], \"q\", SUM(Fact[Qty]))",
        ] {
            let got = ask(s, q, true).unwrap();
            let rows = got["results"][0]["rows"].as_array().unwrap();
            assert_eq!(rows.len(), if q.contains("Name") { 11 } else { keys.len() });
            let total: i64 = rows.iter().map(|r| r["[q]"].as_i64().unwrap()).sum();
            assert_eq!(total, quantity, "{q}");
        }
    };
    let (long, dictionary) = stored(&path);
    assert!(long > 480_000 && !dictionary, "{long} {dictionary}");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    answers(&mut s);
    run(&mut s, "model.refresh", json!({"tables": ["Dim"]}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    answers(&mut s);
    let (short, dictionary) = stored(&path);
    assert!(short < 100 && dictionary, "{short} {dictionary}");
}
