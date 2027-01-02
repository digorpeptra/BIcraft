//! `file.open` hands the backup it decompressed (to read the model) to the first query, which
//! reads the stored data from it instead of decompressing the `DataModel` part again.

use bicraft_xpress9::{CompressionMode, FramingPlan};
use std::path::Path;

use bicraft_scan::pool::Once as _;
use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const QUERY: &str =
    "EVALUATE ROW(\"s\", SUM(Sales[Amount]), \"n\", COUNTROWS(Sales), \"c\", DISTINCTCOUNT(Sales[Color]))";

/// A PBIX with one table of `rows` rows, saved at `path`.
fn build(path: &Path, rows: usize) {
    build_with(path, rows, 0);
}

/// [`build`], with a text of its own of `letters` letters on each row, which hardly compresses.
fn build_with(path: &Path, rows: usize, letters: usize) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Seed"}));
    let data: Vec<String> = (0..rows)
        .map(|i| {
            let color = ["red", "green", "blue"][i % 3];
            let mut x = i as u64 + 1;
            let mut letter = || {
                x = x
                    .wrapping_mul(0x5851_F42D_4C95_7F2D)
                    .wrapping_add(0x1405_7B7E_F767_814F);
                char::from(b'a' + (x >> 33) as u8 % 26)
            };
            let note: String = (0..letters).map(|_| letter()).collect();
            format!("{{{i}, \"{color}\", {}, \"{note}\"}}", i * 2)
        })
        .collect();
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": format!(
            "let Source = #table(type table [Id = Int64.Type, Color = text, Amount = Int64.Type, Note = text], {{{}}}) in Source",
            data.join(", ")
        )}),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
}

fn row(v: &Value) -> Value {
    v["results"][0]["rows"][0].clone()
}

#[test]
fn the_first_query_reads_the_backup_file_open_decompressed() {
    let dir = TempDir::new("open-seed");
    let path = dir.join("seed.pbix");
    build(&path, 300);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(super::seed_state(&s), (true, false), "file.open keeps its backup");
    let seeded = row(&run(&mut s, "dax.evaluate", json!({"query": QUERY})));
    assert_eq!(super::seed_state(&s), (false, true), "the store took it over");
    assert_eq!(seeded, json!({"[s]": 89700, "[n]": 300, "[c]": 3}));

    // the same answers when the part is decompressed again (no backup handed over)
    let mut fresh = Session::new();
    run(&mut fresh, "file.open", json!({"path": path}));
    fresh.preview.lock().seeded = None;
    assert_eq!(
        row(&run(&mut fresh, "dax.evaluate", json!({"query": QUERY}))),
        seeded
    );
    assert_eq!(super::seed_state(&fresh), (false, true));
}

/// A backup recorded for other bytes than the session's `DataModel` part is never read.
#[test]
fn a_backup_for_another_part_is_ignored() {
    let dir = TempDir::new("open-seed-other");
    let path = dir.join("seed.pbix");
    build(&path, 300);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    // garbage under the identity of other bytes: reading it would fail
    s.preview.seed_backup(
        &bicraft_opc::Part::new("DataModel", b"not the DataModel part".to_vec(), true),
        vec![0u8; 64],
    );
    let v = run(&mut s, "dax.evaluate", json!({"query": QUERY}));
    assert_eq!(row(&v), json!({"[s]": 89700, "[n]": 300, "[c]": 3}));
    assert_eq!(super::seed_state(&s), (false, true));
}

/// Opening another file replaces the handed-over backup: the second file's data is read.
#[test]
fn opening_another_file_reads_its_own_data() {
    let dir = TempDir::new("open-seed-two");
    let (a, b) = (dir.join("a.pbix"), dir.join("b.pbix"));
    build(&a, 300);
    build(&b, 30);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": a}));
    run(&mut s, "file.open", json!({"path": b}));
    let v = run(&mut s, "dax.evaluate", json!({"query": QUERY}));
    assert_eq!(row(&v), json!({"[s]": 870, "[n]": 30, "[c]": 3}));
    run(&mut s, "file.open", json!({"path": a}));
    let v = run(&mut s, "dax.evaluate", json!({"query": QUERY}));
    assert_eq!(row(&v), json!({"[s]": 89700, "[n]": 300, "[c]": 3}));
}

/// Where the store of the session's stored data keeps its backup.
fn backing(s: &Session) -> &'static str {
    let st = s.preview.lock();
    match &st.store {
        Some(Ok(store)) => store.backing().0,
        other => panic!("no store: {}", other.is_some()),
    }
}

/// A `DataModel` that may be held whole nowhere, as one over 4 GiB, is opened, asked, edited, refreshed and
/// saved by its blocks, with a memory limit too (G830).
#[test]
fn a_part_too_large_to_hold_is_read_and_written_by_blocks() {
    struct Lowered;
    impl Drop for Lowered {
        fn drop(&mut self) {
            super::set_ranged_min(super::RANGED_FROM);
            super::HELD_MOST.with(|m| m.set(bicraft_opc::MAX_PART_BYTES));
        }
    }
    let dir = TempDir::new("open-too-large");
    let path = dir.join("seed.pbix");
    build(&path, 3_000);
    let want = {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        run(&mut s, "dax.evaluate", json!({"query": QUERY}))["results"].clone()
    };
    super::set_ranged_min(0);
    super::HELD_MOST.with(|m| m.set(0));
    let _lowered = Lowered;
    let open = |path: &Path| {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        s
    };
    for limit in [None, Some(64usize << 20)] {
        let mut s = Session::new();
        if let Some(budget) = limit {
            run(&mut s, "dax.memory", json!({"budget": budget}));
        }
        run(&mut s, "file.open", json!({"path": path}));
        let asked = |s: &mut Session| run(s, "dax.evaluate", json!({"query": QUERY}))["results"].clone();
        assert_eq!(asked(&mut s), want, "{limit:?}");
        let name = format!("N{}", limit.unwrap_or(0));
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": "COUNTROWS(Sales)"}),
        );
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": format!("C{name}"), "data_type": "double", "expression": "Sales[Amount] * 2"}),
        );
        run(&mut s, "file.save", json!({"backup": false}));
        run(&mut s, "model.refresh", json!({"backup": false}));
        assert_eq!(asked(&mut s), want, "{limit:?}, saved");
        let mut again = open(&path);
        assert_eq!(asked(&mut again), want, "{limit:?}, opened again");
        let sum = json!({"query": format!("EVALUATE ROW(\"n\", [{name}], \"d\", SUM(Sales[C{name}]) - 2 * SUM(Sales[Amount]))")});
        let rows = run(&mut again, "dax.evaluate", sum)["results"][0]["rows"].clone();
        assert_eq!(rows[0]["[n]"], 3_000, "{rows}");
        assert!(rows[0]["[d]"].as_f64().unwrap().abs() < 1e-6, "{rows}");
    }
}

/// A large file's `DataModel` stays compressed and every column read from it is the one the whole
/// backup holds; a memory budget set later writes it decompressed to its temporary file.
#[test]
fn a_compressed_backup_gives_the_same_columns() {
    let dir = TempDir::new("open-ranged");
    let path = dir.join("seed.pbix");
    std::fs::write(&path, many_blocks(CompressionMode::Balanced)).unwrap();
    let all = json!({"query": "EVALUATE Sales ORDER BY Sales[Id]"});
    let mut whole = Session::new();
    run(&mut whole, "file.open", json!({"path": path}));
    let want = run(&mut whole, "dax.evaluate", all.clone());
    assert_eq!(backing(&whole), "memory");

    super::set_ranged_min(0);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    super::set_ranged_min(super::RANGED_FROM);
    assert_eq!(
        super::seed_state(&s),
        (true, false),
        "file.open hands its store over"
    );
    assert_eq!(
        run(&mut s, "dax.evaluate", all.clone())["results"],
        want["results"]
    );
    assert_eq!(backing(&s), "compressed");
    assert_eq!(
        run(&mut s, "model.summary", json!({})),
        run(&mut whole, "model.summary", json!({})),
        "the same model"
    );
    {
        let st = s.preview.lock();
        let Some(Ok(store)) = &st.store else {
            panic!("no store")
        };
        store.spill(dir.path()).unwrap();
        assert_eq!(store.backing().0, "file");
    }
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(run(&mut s, "dax.evaluate", all)["results"], want["results"]);
}

/// A PBIX whose `DataModel` is in chunks of 64 KiB, the smallest: many blocks, of which opening the
/// file reads some. `mode`: [`CompressionMode::Fast`] as BIcraft writes them, each on its own and with its checksum, or
/// [`CompressionMode::Balanced`], which says none.
fn many_blocks(mode: CompressionMode) -> Vec<u8> {
    static FILES: [std::sync::OnceLock<Vec<u8>>; 2] = [const { std::sync::OnceLock::new() }; 2];
    let make = || {
        let dir = TempDir::new("open-ranged-file");
        let path = dir.join("first.pbix");
        build(&path, 60_000);
        in_small_chunks(&path, mode)
    };
    FILES[usize::from(mode == CompressionMode::Fast)]
        .once(make)
        .clone()
}

/// The PBIX at `path`, its `DataModel` in chunks of 64 KiB.
pub(super) fn in_small_chunks(path: &Path, mode: CompressionMode) -> Vec<u8> {
    let mut package = bicraft_opc::Package::open(path).unwrap();
    let part = package.get("DataModel").unwrap().data.clone();
    let abf = bicraft_xpress9::decompress_datamodel(&part, super::MAX_BACKUP_BYTES).unwrap();
    let mut like = bicraft_xpress9::inspect_datamodel(&part).unwrap();
    for chunk in &mut like.chunks {
        chunk.uncompressed_size = 64 << 10;
    }
    like.chunks.push(like.chunks[0].clone());
    let plan = FramingPlan::new(Some(&like)).with_mode(mode);
    let part = bicraft_xpress9::datamodel::compress_with_plan(&abf, &plan).unwrap();
    package.put("DataModel", part, true);
    package.to_bytes().unwrap()
}

/// Damage in what opening reads is said in the same words whichever way the part is read; damage
/// in a column alone is said by the query that reads it, in the decoder's words.
#[test]
fn a_damaged_part_is_an_error_read_by_ranges() {
    let dir = TempDir::new("open-ranged-bad");
    let sound = bicraft_opc::Package::read_bytes(&many_blocks(CompressionMode::Fast)).unwrap();
    let len = sound.get("DataModel").unwrap().data.len();
    let (mut at_open, mut at_query) = (0, 0);
    // the file's bytes differ a little from one build to the next, so where 16 places fall does too:
    // go on until both kinds are seen
    for i in 0..96 {
        if i >= 16 && at_open > 0 && at_query > 0 {
            break;
        }
        let mut package = sound.clone();
        let mut data = package.get("DataModel").unwrap().data.clone();
        let place = if i < 16 {
            i * (len - 120) / 15
        } else {
            (i - 16) * (len - 120) / 80 + 37
        };
        data[110 + place.min(len - 120)] ^= 0x55;
        package.put("DataModel", data, true);
        let bad = dir.join(format!("bad-{i}.pbix"));
        std::fs::write(&bad, package.to_bytes().unwrap()).unwrap();
        let [whole, ranged] = [super::RANGED_FROM, 0].map(|min| {
            super::set_ranged_min(min);
            let mut s = Session::new();
            let opened = s.execute("file.open", &json!({"path": bad}));
            super::set_ranged_min(super::RANGED_FROM);
            opened.and_then(|_| s.execute("dax.evaluate", &json!({"query": "EVALUATE Sales"})))
        });
        let (Err(whole), Err(ranged)) = (whole, ranged) else {
            continue;
        };
        if whole == ranged {
            at_open += 1;
        } else {
            let said = ranged.rsplit("XPress9: ").next().unwrap_or(&ranged);
            assert!(whole.contains(said), "damage {i}: {ranged}\nread whole: {whole}");
            at_query += 1;
        }
    }
    assert!(
        at_open > 0 && at_query > 0,
        "{at_open} at opening, {at_query} at the query"
    );
}

/// Damage anywhere in a part left in its file, whose blocks do not say that they are right, is an error of every question, those that do not read the
/// damaged bytes too, the first and the next ones: their columns are scanned while the part is
/// checked, and nothing made of them is given or kept.
#[test]
fn no_answer_leaves_a_file_damaged_elsewhere() {
    let dir = TempDir::new("open-left-bad");
    let sound = bicraft_opc::Package::read_bytes(&many_blocks(CompressionMode::Balanced)).unwrap();
    let part = sound.get("DataModel").unwrap().data.clone();
    let questions = [
        "EVALUATE ROW(\"c\", DISTINCTCOUNT(Sales[Color]))",
        "EVALUATE ROW(\"n\", COUNTROWS(Sales))",
        "EVALUATE SUMMARIZECOLUMNS(Sales[Color], \"s\", SUM(Sales[Amount]))",
    ];
    let mut opened = 0;
    for i in 1..12 {
        let mut package = sound.clone();
        let mut data = part.clone();
        // (one byte: the package's own CRC-32 is that of the sound part)
        data[part.len() * i / 12] ^= 0x04;
        package.put("DataModel", part.clone(), true);
        let mut file = package.to_bytes().unwrap();
        let at = file.windows(200).position(|w| w == &part[..200]).unwrap();
        file[at..at + part.len()].copy_from_slice(&data);
        let bad = dir.join(format!("bad-{i}.pbix"));
        std::fs::write(&bad, file).unwrap();
        super::set_ranged_min(0);
        let mut s = Session::new();
        let open = s.execute("file.open", &json!({"path": bad}));
        super::set_ranged_min(super::RANGED_FROM);
        if open.is_err() || !s.model.as_ref().is_some_and(|m| !m.tables.is_empty()) {
            continue;
        }
        opened += 1;
        for q in questions.iter().chain(&questions) {
            let said = s.execute("dax.evaluate", &json!({ "query": q }));
            let said = said.map(|v| panic!("damage {i}, {q}: {v}")).unwrap_err();
            assert!(said.contains("CRC-32"), "damage {i}, {q}: {said}");
        }
    }
    // (how many: where each damage falls depends on the names drawn for the file)
    assert!(opened > 0);
}

/// A file as BIcraft saves it answers before the whole of it was checked: damaged anywhere, it gives the sound file's
/// value or an error, the first time and the next ones.
#[test]
fn a_damaged_file_that_answers_first_gives_no_other_value() {
    let dir = TempDir::new("open-first-bad");
    let path = dir.join("sound.pbix");
    // (several blocks of 2 MiB: opening the file reads the first and the last, a question others)
    build_with(&path, 60_000, 160);
    let sound = bicraft_opc::Package::open(&path).unwrap();
    let part = sound.get("DataModel").unwrap().data.clone();
    let ask = |path: &Path| {
        super::set_ranged_min(0);
        let mut s = Session::new();
        let open = s.execute("file.open", &json!({"path": path}));
        super::set_ranged_min(super::RANGED_FROM);
        // (the texts are in the blocks between, which the other question does not read)
        let texts = "EVALUATE ROW(\"n\", MAX(Sales[Note]))";
        let mut one = |q: &str| s.execute("dax.evaluate", &json!({"query": q})).map(|v| row(&v));
        open.map(|_| [QUERY, texts, QUERY, texts].map(&mut one))
    };
    let right = ask(&path).unwrap().map(Result::unwrap);
    let (mut refused, mut answered) = (0, 0);
    for i in 1..24 {
        let mut package = sound.clone();
        let mut data = part.clone();
        // (one byte: the package's own CRC-32 is that of the sound part)
        data[part.len() * i / 24] ^= 0x04;
        package.put("DataModel", part.clone(), true);
        let mut file = package.to_bytes().unwrap();
        let at = file.windows(200).position(|w| w == &part[..200]).unwrap();
        file[at..at + part.len()].copy_from_slice(&data);
        let bad = dir.join(format!("bad-{i}.pbix"));
        std::fs::write(&bad, file).unwrap();
        // (or the file is not opened)
        for (said, right) in ask(&bad).into_iter().flatten().zip(&right) {
            match said {
                Ok(value) => {
                    assert_eq!(value, *right, "damage {i}");
                    answered += 1;
                }
                Err(_) => refused += 1,
            }
        }
    }
    assert!(refused > 0 && answered > 0, "{refused} {answered}");
}

/// A large `DataModel` left in its file: saved to the same file, it is read where it now is; the
/// file changed by another program, or damaged, gives an error and no value, and no save.
#[test]
fn a_part_left_in_the_file_follows_it_or_fails() {
    let dir = TempDir::new("open-left");
    let path = dir.join("seed.pbix");
    std::fs::write(&path, many_blocks(CompressionMode::Balanced)).unwrap();
    let open = |path: &Path| {
        super::set_ranged_min(0);
        let mut s = Session::new();
        let opened = s.execute("file.open", &json!({"path": path}));
        super::set_ranged_min(super::RANGED_FROM);
        opened.map(|_| s)
    };
    let deferred = |s: &Session| match &s.source {
        Some(crate::Source::Package { package, .. }) => package.get("DataModel").unwrap().is_deferred(),
        _ => panic!("no package"),
    };
    let sum = json!({"query": "EVALUATE ROW(\"s\", SUM(Sales[Amount]))"});
    let count = json!({"query": "EVALUATE ROW(\"c\", DISTINCTCOUNT(Sales[Color]))"});
    let mut s = open(&path).unwrap();
    assert!(deferred(&s));
    let want = row(&run(&mut s, "dax.evaluate", sum.clone()));
    // the report alone edited: the part is copied, elsewhere in the new file
    run(&mut s, "page.add", json!({"display_name": "A page more"}));
    run(&mut s, "file.save", json!({}));
    assert!(deferred(&s));
    assert_eq!(
        row(&run(&mut s, "dax.evaluate", count.clone())),
        json!({"[c]": 3})
    );

    // another program writes the file: one byte of the part, the same size, the same time
    let place = |path: &Path| {
        let p = bicraft_opc::Package::open_deferring(path, &Default::default(), &["DataModel"]).unwrap();
        let d = p.get("DataModel").unwrap().deferred.clone().unwrap();
        usize::try_from(d.data_offset + d.size / 2).unwrap()
    };
    let mut s = open(&path).unwrap();
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&path).unwrap();
    let from = place(&path);
    for b in &mut bytes[from - 40_000..from + 40_000] {
        *b ^= 0x10;
    }
    std::fs::write(&path, &bytes).unwrap();
    let f = std::fs::File::options().write(true).open(&path).unwrap();
    f.set_modified(time).unwrap();
    drop(f);
    // (what was read before is still right)
    match s.execute("dax.evaluate", &sum) {
        Ok(v) => assert_eq!(row(&v), want),
        Err(said) => assert!(said.contains("changed") || said.contains("CRC"), "{said}"),
    }
    run(&mut s, "page.add", json!({"display_name": "Another"}));
    assert!(s.execute("file.save", &json!({})).is_err());
    assert!(
        s.execute("file.save_as", &json!({"path": dir.join("copy.pbix")}))
            .is_err()
    );

    // damaged before it is opened: said then, or by the first query
    let said = open(&path)
        .and_then(|mut s| s.execute("dax.evaluate", &sum))
        .unwrap_err();
    assert!(said.contains("CRC"), "{said}");
    assert_eq!(want, json!({"[s]": 59_999u64 * 60_000}));
}

/// Another program replaces a file whose rows were left in it, and both changed the same measure: what the
/// refusal tells to do is possible. The rows this session read are gone with the file it opened: those
/// of the file as it is now are written, and the save says so.
#[test]
fn edits_over_a_large_file_that_was_replaced_can_be_saved() {
    let dir = TempDir::new("open-replaced");
    let path = dir.join("shop.pbix");
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let set = |s: &mut Session, dax: &str| {
        run(
            s,
            "measure.set",
            json!({"table": "Sales", "name": "Total", "expression": dax}),
        );
    };
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Product,Amount\nA,1\nB,2\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "0"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "file.save_as", json!({"path": path}));
    super::set_ranged_min(0);
    let open = |p: &std::path::Path| {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": p}));
        s
    };
    let rows = |s: &mut Session| {
        run(
            s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"n\", SUM(Sales[Amount]))"}),
        )["results"][0]["rows"][0]["[n]"]
            .clone()
    };
    for (to, other) in [("other.pbix", "20"), ("shop.pbix", "30")] {
        let mut mine = open(&path);
        set(&mut mine, "1");
        let mut theirs = open(&path);
        set(&mut theirs, other);
        run(&mut theirs, "file.save", json!({}));
        let e = mine.execute("file.take_changes", &json!({})).unwrap_err();
        assert!(e.contains("both changed the same thing"), "{e}");
        let saved = match to {
            "shop.pbix" => run(&mut mine, "file.save", json!({"overwrite": true})),
            _ => run(&mut mine, "file.save_as", json!({"path": dir.join(to)})),
        };
        assert!(saved["warnings"].to_string().contains("rows"), "{saved}");
        assert!(!mine.dirty);
        assert_eq!(rows(&mut mine), 3);
        let mut again = open(&dir.join(to));
        assert_eq!(
            again.model.as_ref().unwrap().tables[0].measures[0].expression,
            "1"
        );
        assert_eq!(rows(&mut again), 3);
    }
    super::set_ranged_min(super::RANGED_FROM);
}
