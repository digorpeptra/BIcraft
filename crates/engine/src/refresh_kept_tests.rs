//! What a PBIX's refresh read, kept for the next session (refresh_kept.rs, gap G126): when a file opened again keeps its
//! tables, and everything that has their queries run again.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Entry, Record, SourceKind};
use crate::Session;
use crate::kept_here::{Home, Kind};
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A report whose table `A` reads `a.csv`, refreshed by a session that is over.
struct Place {
    dir: TempDir,
}

impl Place {
    fn new() -> Self {
        let at = Self {
            dir: TempDir::new("refresh-kept"),
        };
        std::fs::create_dir_all(at.dir.join("data")).unwrap();
        at.rows("Id\n1\n2\n");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        let csv = at.csv().display().to_string().replace('\\', "/");
        let m = format!("Table.PromoteHeaders(Csv.Document(File.Contents(\"{csv}\")))");
        run(
            &mut s,
            "table.import",
            json!({"name": "A", "m": m, "data_root": at.dir.join("data")}),
        );
        run(&mut s, "report.new", json!({}));
        run(&mut s, "file.save_as", json!({"path": at.report()}));
        let out = run(&mut at.open(), "model.refresh", json!({}));
        assert_eq!(out["reused"], json!([]), "{out}");
        at
    }

    fn csv(&self) -> PathBuf {
        self.dir.join("data/a.csv")
    }

    fn rows(&self, text: &str) {
        std::fs::write(self.csv(), text).unwrap();
    }

    fn report(&self) -> PathBuf {
        self.dir.join("shop.pbix")
    }

    fn open_at(&self, path: &Path) -> Session {
        let mut s = Session::new();
        s.set_kept_folder(self.dir.join("kept"));
        run(
            &mut s,
            "file.open",
            json!({"path": path, "data_root": self.dir.join("data")}),
        );
        s
    }

    fn open(&self) -> Session {
        self.open_at(&self.report())
    }

    /// The record on the disk.
    fn record(&self) -> Option<PathBuf> {
        let dir = Home::in_folder(self.dir.join("kept")).dir(Kind::Refreshes)?;
        let mut files = std::fs::read_dir(dir).ok()?.flatten().map(|f| f.path());
        files.find(|f| f.extension().is_some_and(|e| e == "reads"))
    }
}

/// Whether a refresh kept table `A` as it is stored.
fn reused(s: &mut Session, params: Value) -> bool {
    let out = run(s, "model.refresh", params);
    let kept = out["reused"] == json!(["A"]);
    assert_eq!(out["written"] == false, kept, "{out}");
    kept
}

fn count(s: &mut Session, table: &str) -> Value {
    let q = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"n\", COUNTROWS('{table}'))")}),
    );
    q["results"][0]["rows"][0]["[n]"].clone()
}

#[test]
fn a_report_opened_again_runs_only_the_queries_whose_files_changed() {
    let at = Place::new();
    assert!(reused(&mut at.open(), json!({})));
    assert!(!reused(&mut at.open(), json!({"full": true})));
    assert!(reused(&mut at.open(), json!({})), "kept by the full refresh too");
    at.rows("Id\n1\n2\n3\n");
    let mut s = at.open();
    assert!(!reused(&mut s, json!({})));
    assert_eq!(count(&mut s, "A"), json!(3));
    assert!(reused(&mut at.open(), json!({})));
}

/// The file replaced by another program, moved, or refreshed by another version: its queries run.
#[test]
fn a_file_that_is_not_the_one_refreshed_is_refreshed_whole() {
    let at = Place::new();
    let copy = at.dir.join("copy.pbix");
    std::fs::copy(at.report(), &copy).unwrap();
    assert!(!reused(&mut at.open_at(&copy), json!({})), "another path");

    // (the copy was refreshed later: another time, the same tables)
    std::fs::copy(&copy, at.report()).unwrap();
    assert!(!reused(&mut at.open(), json!({})), "another file");

    let file = super::place(&at.open(), &at.report()).unwrap().0;
    let mut r = Record::read(&file).unwrap();
    r.version = "0.0.1".into();
    std::fs::write(&file, r.bytes()).unwrap();
    assert!(!reused(&mut at.open(), json!({})), "another version");
    for wrong in [&b""[..], b"{", b"[]", b"{\"entries\": [1]}", &[0xff; 64]] {
        std::fs::write(&file, wrong).unwrap();
        assert!(!reused(&mut at.open(), json!({})), "{wrong:?}");
    }
}

/// A session that opened the file before another one refreshed it holds the older rows: the record of the new ones does
/// not make them current, nor does its save over the file.
#[test]
fn the_rows_of_an_older_session_are_not_taken_for_the_new_ones() {
    let at = Place::new();
    let mut older = at.open();
    at.rows("Id\n1\n2\n3\n");
    assert!(!reused(&mut at.open(), json!({})));
    let e = older
        .execute("model.refresh", &json!({}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("changed on the disk"), "{e}");

    run(&mut older, "page.add", json!({"display_name": "Notes"}));
    run(&mut older, "file.save", json!({"overwrite": true}));
    let mut s = at.open();
    assert_eq!(count(&mut s, "A"), json!(2), "the older rows are in the file");
    assert!(!reused(&mut s, json!({})));
    assert_eq!(count(&mut s, "A"), json!(3));
}

#[test]
fn a_save_of_the_report_alone_keeps_what_was_read_and_one_of_the_model_does_not() {
    let at = Place::new();
    let mut s = at.open();
    run(&mut s, "page.add", json!({"display_name": "Notes"}));
    let out = run(&mut s, "file.save", json!({}));
    assert_eq!(
        (&out["report_saved"], &out["model_saved"]),
        (&json!(true), &json!(false))
    );
    assert!(reused(&mut s, json!({})), "in the same session");
    assert!(reused(&mut at.open(), json!({})), "in the next");

    let mut s = at.open();
    run(
        &mut s,
        "measure.add",
        json!({"table": "A", "name": "Rows", "expression": "COUNTROWS(A)"}),
    );
    assert_eq!(run(&mut s, "file.save", json!({}))["model_saved"], true);
    assert!(!reused(&mut at.open(), json!({})));
}

#[test]
fn nothing_is_kept_when_the_user_says_so() {
    let at = Place::new();
    let mut s = at.open();
    run(&mut s, "view.kept", json!({"kind": "refreshes", "keep": false}));
    assert_eq!(at.record(), None);
    assert!(!reused(&mut s, json!({})));
    assert!(reused(&mut s, json!({})), "the session still knows");
    assert!(!reused(&mut at.open(), json!({})));
    assert_eq!(at.record(), None);
}

/// A record removed stays so when the session that knew it saves the report alone.
#[test]
fn a_save_does_not_write_again_a_record_the_user_removed() {
    for how in [json!({"forget": true}), json!({"keep": false})] {
        let at = Place::new();
        let mut s = at.open();
        // a refresh that reads the file again, so that the session itself knows what the table was read from
        at.rows("Id\n1\n2\n3\n");
        assert!(!reused(&mut s, json!({})));
        assert!(at.record().is_some());
        let mut p = how.clone();
        p["kind"] = json!("refreshes");
        run(&mut s, "view.kept", p);
        run(&mut s, "view.kept", json!({"kind": "refreshes", "keep": true}));
        assert_eq!(at.record(), None, "{how}");
        run(&mut s, "page.add", json!({"display_name": "Notes"}));
        assert_eq!(run(&mut s, "file.save", json!({}))["report_saved"], true);
        assert_eq!(at.record(), None, "{how}");
    }
}

/// A server keeps nothing of what a refresh read, whichever folder is named.
#[test]
fn a_server_keeps_no_record() {
    let at = Place::new();
    let read = super::entries(&at.open(), &at.report());
    assert_eq!(read.len(), 1);
    std::fs::remove_file(at.record().unwrap()).unwrap();
    let mut s = Session::server(crate::ServerConfig::new(at.dir.path()).unwrap());
    s.set_kept_folder(at.dir.join("kept"));
    super::remember(&mut s, &at.report(), read);
    assert_eq!(at.record(), None);
}

/// The record says which files, and nothing of what is in them or of the queries.
#[test]
fn a_record_holds_paths_and_no_content() {
    let at = Place::new();
    let file = at.record().unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("PromoteHeaders"), "{text}");
    let sources = super::sources_of(&file).unwrap();
    assert_eq!(sources.len(), 2, "{sources:?}");
    for (name, whole) in [("a.csv", at.csv()), ("shop.pbix", at.report())] {
        let of = sources.iter().find(|p| p.ends_with(name)).unwrap();
        assert_eq!(
            std::fs::canonicalize(of).unwrap(),
            std::fs::canonicalize(whole).unwrap()
        );
    }
}

/// A record for [`crate::fuzz`]: a table read from a file and a folder, another from nothing.
pub(crate) fn seed() -> Vec<u8> {
    let entry = |table: &str, sources: &[(SourceKind, &str)], said: &[&str]| Entry {
        table: table.to_string(),
        key: 0x0123_4567_89ab_cdef,
        sources: sources.iter().map(|(k, p)| (*k, PathBuf::from(p))).collect(),
        said: said.iter().map(ToString::to_string).collect(),
    };
    let from = [(SourceKind::File, "data/sales.csv"), (SourceKind::Folder, "data")];
    Record {
        version: "0.16.3".to_string(),
        path: "reports/shop.pbix".to_string(),
        file: 42,
        entries: vec![
            entry("Sales", &from, &["2 texts read as blank"]),
            entry("Targets", &[], &[]),
        ],
    }
    .bytes()
}
