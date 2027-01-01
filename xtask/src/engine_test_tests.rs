use super::*;

const SOURCE: &str = "\
fn helper() {}

#[test]
fn a_page_is_added() {
    helper();
}

    #[test]
    #[ignore = \"slow\"]
    pub(crate) async fn a_page_is_removed() {}
";

fn wanted(filters: &[&str]) -> Wanted {
    Wanted {
        filters: filters.iter().map(|f| f.to_string()).collect(),
        ..Wanted::default()
    }
}

#[test]
fn a_test_not_asked_for_is_switched_off_and_nothing_else_moves() {
    let cut = cut(SOURCE, "pages", &wanted(&["removed"]));
    assert_eq!(cut.kept, ["a_page_is_removed"]);
    assert_eq!(cut.left_out, 1);
    let differ: Vec<_> = SOURCE
        .lines()
        .zip(cut.text.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(differ, [("#[test]", OFF)]);
    assert_eq!(SOURCE.lines().count(), cut.text.lines().count());
}

#[test]
fn the_name_of_a_file_keeps_all_its_tests() {
    let whole = cut(SOURCE, "pages", &wanted(&["page"]));
    assert_eq!((whole.text.as_str(), whole.left_out), (SOURCE, 0));
    // a file git says changed is taken by its whole name: `pages_more` did not change
    let files = Wanted {
        files: BTreeSet::from(["pages".to_string()]),
        ..Wanted::default()
    };
    assert_eq!(cut(SOURCE, "pages", &files).left_out, 0);
    assert_eq!(cut(SOURCE, "pages_more", &files).kept, [""; 0]);
}

#[test]
fn a_change_takes_the_tests_its_file_declares_under_other_names() {
    let dir = crate::tempdir::TempDir::new("engine-test");
    let source = "crates/engine/src/web/eval.rs";
    let text = "#[cfg(test)]\n#[path = \"eval_rels_tests.rs\"]\nmod rels;\n";
    put(&dir.path().join(source), text.as_bytes()).unwrap();
    let changed = [source.to_string(), "crates/dax/src/lexer.rs".to_string()];
    let of: Vec<_> = tests_of(dir.path(), &changed).into_iter().collect();
    assert_eq!(of, ["web/eval", "web/eval_rels"]);
}

#[test]
fn a_file_that_did_not_change_keeps_its_date_and_one_removed_goes() {
    let dir = crate::tempdir::TempDir::new("engine-test");
    let (same, gone) = (dir.path().join("a/same.rs"), dir.path().join("a/gone.rs"));
    put(&same, b"one").unwrap();
    put(&gone, b"two").unwrap();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    let file = std::fs::File::options().write(true).open(&same).unwrap();
    file.set_modified(old).unwrap();
    put(&same, b"one").unwrap();
    prune(dir.path(), dir.path(), &BTreeSet::from(["a/same.rs".to_string()])).unwrap();
    assert_eq!(same.metadata().unwrap().modified().unwrap(), old);
    assert!(!gone.exists());
    put(&same, b"three").unwrap();
    assert!(same.metadata().unwrap().modified().unwrap() > old);
}

#[test]
fn without_a_name_it_is_what_changed() {
    let of = |args: &[&str]| options(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    assert!(of(&[]).unwrap().changed);
    assert!(!of(&["save"]).unwrap().changed);
    assert!(of(&["save", "--changed"]).unwrap().changed);
    for wrong in [
        &["--memory"][..],
        &["--memory", "lots"],
        &["--memory", "0G"],
        &["--quick"],
    ] {
        assert!(of(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn a_run_stopped_by_the_limit_is_not_said_to_be_a_test_that_fails() {
    let of = |code, memory| failure("status", code, memory);
    assert!(of(None, Some("6G")).contains("limit of 6G"));
    assert!(!of(Some(101), Some("6G")).contains("limit"));
    assert!(!of(None, None).contains("limit"));
}

/// Sources of the engine, by their names in its folder.
fn engine_of(files: &[(&str, &str)]) -> BTreeMap<String, String> {
    let at = |(f, s): &(&str, &str)| (format!("{ENGINE}{f}"), s.to_string());
    files.iter().map(at).collect()
}

/// The files of tests that the copy of `files` compiles for the tests of `save`.
fn compiled(files: &[(&str, &str)]) -> Vec<String> {
    let sources = engine_of(files);
    let holders = BTreeSet::from([format!("{ENGINE}save_tests.rs")]);
    let needed = needed(&sources, &holders).into_iter();
    let name = |f: String| f.strip_prefix(ENGINE).map(String::from);
    needed
        .filter(|f| f.ends_with("_tests.rs"))
        .filter_map(name)
        .collect()
}

const SAVE: (&str, &str) = ("save.rs", "#[path = \"save_tests.rs\"]\nmod tests;\n");
const LOAD: (&str, &str) = ("load.rs", "#[path = \"load_tests.rs\"]\nmod checks;\n");

#[test]
fn a_file_of_tests_that_nothing_takes_from_is_not_compiled() {
    let sources = engine_of(&[SAVE, ("save_tests.rs", SOURCE), LOAD, ("load_tests.rs", SOURCE)]);
    let of = choose(&sources, &wanted(&["save"]));
    assert_eq!((of.kept.len(), of.left_out), (2, 2));
    let load = &of.sources["crates/engine/src/load.rs"];
    assert!(load.contains(&format!("{OFF} mod checks;")), "{load}");
    assert_eq!(load.lines().count(), LOAD.1.lines().count());
    assert_eq!(of.sources["crates/engine/src/save.rs"], SAVE.1);
}

#[test]
fn a_helper_is_found_by_each_way_to_write_its_path() {
    let load = ("load_tests.rs", "mod more_tests;\n");
    let more = ("more_tests.rs", "");
    let other = ("other_tests.rs", "");
    let lib = ("lib.rs", "mod save;\nmod load;\nmod other_tests;\n");
    let of =
        |source: &'static str| compiled(&[lib, SAVE, ("save_tests.rs", source), LOAD, load, more, other]);
    assert_eq!(of("fn nothing() {}"), ["save_tests.rs"]);
    // by the names of the modules, by that of a file, and up through the modules
    assert_eq!(
        of("use crate::load::checks::a;"),
        ["load_tests.rs", "save_tests.rs"]
    );
    assert!(of("use crate::load::checks::more_tests::a;").contains(&"more_tests.rs".to_string()));
    assert_eq!(
        of("use super::super::other_tests::a;"),
        ["other_tests.rs", "save_tests.rs"]
    );
}

#[test]
fn a_second_run_waits_until_the_first_one_ends() {
    let dir = crate::tempdir::TempDir::new("engine-test");
    let own = dir.path().join("engine-test");
    let first = turn(&own).unwrap();
    let (said, heard) = std::sync::mpsc::channel();
    let second = std::thread::spawn({
        let own = own.clone();
        move || {
            let turn = turn(&own);
            said.send(()).unwrap();
            turn.map(drop)
        }
    });
    let early = heard.recv_timeout(std::time::Duration::from_millis(200));
    assert!(early.is_err(), "the second run did not wait");
    drop(first);
    heard.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
    second.join().unwrap().unwrap();
}

#[test]
fn a_run_where_nothing_ran_is_no_success() {
    let line =
        "test result: ok. 14 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 3.00s\n";
    assert_eq!(counted(line), Some((14, 2)));
    assert_eq!(counted("test save::tests::saved ... ok"), None);
    assert!(ending(14, 2, 5).unwrap().contains("2 ignored"));
    assert!(ending(0, 2, 5).unwrap_err().contains("nothing ran"));
}

#[test]
fn a_file_that_changed_without_a_test_is_named() {
    let dir = crate::tempdir::TempDir::new("engine-test");
    let files = [
        ("alone.rs", "fn a() {}\n"),
        (
            "inside.rs",
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
        ),
        ("beside.rs", "#[path = \"beside_more_tests.rs\"]\nmod more;\n"),
        ("beside_more_tests.rs", SOURCE),
        ("chart.ts", ""),
    ];
    let sources = engine_of(&files);
    let mut changed: Vec<String> = sources.keys().cloned().collect();
    for (path, source) in &sources {
        put(&dir.path().join(path), source.as_bytes()).unwrap();
    }
    changed.extend(["crates/dax/src/lexer.rs", "crates/engine/src/removed.rs"].map(String::from));
    let sources = engine_of(&files[..4]);
    let named = untested(dir.path(), &changed, &sources);
    assert_eq!(
        named,
        ["crates/engine/src/alone.rs", "crates/engine/src/chart.ts"]
    );
}
