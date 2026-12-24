//! `file.open` hands the backup it decompressed (to read the model) to the first query, which
//! reads the stored data from it instead of decompressing the `DataModel` part again.

use std::path::Path;

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const QUERY: &str =
    "EVALUATE ROW(\"s\", SUM(Sales[Amount]), \"n\", COUNTROWS(Sales), \"c\", DISTINCTCOUNT(Sales[Color]))";

/// A PBIX with one 300-row table, saved at `path`.
fn build(path: &Path, rows: usize) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Seed"}));
    let data: Vec<String> = (0..rows)
        .map(|i| format!("{{{i}, \"{}\", {}}}", ["red", "green", "blue"][i % 3], i * 2))
        .collect();
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": format!(
            "let Source = #table(type table [Id = Int64.Type, Color = text, Amount = Int64.Type], {{{}}}) in Source",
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

/// A large file's `DataModel` stays compressed and every column read from it is the one the whole
/// backup holds; a memory budget set later writes it decompressed to its temporary file.
#[test]
fn a_compressed_backup_gives_the_same_columns() {
    let dir = TempDir::new("open-ranged");
    let path = dir.join("seed.pbix");
    std::fs::write(&path, many_blocks()).unwrap();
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
/// file reads some.
fn many_blocks() -> Vec<u8> {
    static FILE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let make = || {
        let dir = TempDir::new("open-ranged-file");
        let path = dir.join("first.pbix");
        build(&path, 60_000);
        let mut package = bicraft_opc::Package::open(&path).unwrap();
        let part = package.get("DataModel").unwrap().data.clone();
        let abf = bicraft_xpress9::decompress_datamodel(&part, super::MAX_BACKUP_BYTES).unwrap();
        let mut like = bicraft_xpress9::inspect_datamodel(&part).unwrap();
        like.chunks[0].uncompressed_size = 64 << 10;
        like.chunks.push(like.chunks[0].clone());
        let part = bicraft_xpress9::compress_datamodel(&abf, Some(&like)).unwrap();
        package.put("DataModel", part, true);
        package.to_bytes().unwrap()
    };
    FILE.get_or_init(make).clone()
}

/// Damage in what opening reads is said in the same words whichever way the part is read; damage
/// in a column alone is said by the query that reads it, in the decoder's words.
#[test]
fn a_damaged_part_is_an_error_read_by_ranges() {
    let dir = TempDir::new("open-ranged-bad");
    let sound = bicraft_opc::Package::read_bytes(&many_blocks()).unwrap();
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

/// A large `DataModel` left in its file: saved to the same file, it is read where it now is; the
/// file changed by another program, or damaged, gives an error and no value, and no save.
#[test]
fn a_part_left_in_the_file_follows_it_or_fails() {
    let dir = TempDir::new("open-left");
    let path = dir.join("seed.pbix");
    std::fs::write(&path, many_blocks()).unwrap();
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
