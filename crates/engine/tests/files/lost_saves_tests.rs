//! No save goes over another program's: what one writes at each step of a save of this session's, or without its
//! file's size and time changing, is told at the save, and is still on the disk.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::*;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

const KINDS: [&str; 3] = ["pbip", "pbix", "bim"];

/// `dir/Shop.<ext>`: a table `T` with a measure `M` of `1`.
fn shop(dir: &Path, ext: &str) -> PathBuf {
    let mut s = Session::new();
    let made = dir.join("made");
    std::fs::create_dir_all(&made).unwrap();
    run(&mut s, "project.new", json!({"dir": made, "name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "T", "csv": "K,V\na,1\n"}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "M", "expression": "1"}),
    );
    run(&mut s, "file.save", json!({}));
    let path = dir.join(format!("Shop.{ext}"));
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

fn set(s: &mut Session, dax: &str) {
    run(
        s,
        "measure.set",
        json!({"table": "T", "name": "M", "expression": dax}),
    );
}

fn measure(s: &Session) -> String {
    let model = s.model.as_ref().unwrap_or_else(|| panic!("{:?}", s.model_error));
    let mut all = model.tables.iter().flat_map(|t| &t.measures);
    all.find(|m| m.name == "M").unwrap().expression.clone()
}

/// The files another program would replace to save the model alone.
fn model_files(path: &Path) -> Vec<PathBuf> {
    match path.extension().unwrap() == "pbip" {
        true => vec![path.with_file_name("Shop.SemanticModel/definition/tables/T.tmdl")],
        false => vec![path.to_path_buf()],
    }
}

/// What a program that waits for nobody does: the files of `from` over those of `to`, one by one.
fn put(from: &Path, to: &Path) {
    for (from, to) in model_files(from).iter().zip(model_files(to)) {
        std::fs::copy(from, to).unwrap();
    }
}

/// A copy of `path` in which another program gave the measure this formula.
fn theirs(dir: &Path, path: &Path, dax: &str) -> PathBuf {
    let ext = path.extension().unwrap().to_str().unwrap();
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let mut s = open(path);
    set(&mut s, dax);
    let to = other.join(format!("Shop.{ext}"));
    run(&mut s, "file.save_as", json!({"path": to}));
    to
}

/// G1299.
#[test]
fn what_another_program_saves_just_after_a_save_is_not_taken_for_ours() {
    for ext in KINDS {
        for id in ["file.save", "file.save_as", "model.refresh"] {
            // (a project's refresh writes none of the files that count)
            if id == "model.refresh" && ext != "pbix" {
                continue;
            }
            let dir = TempDir::new("lost-after");
            let first = shop(&dir, ext);
            let other = theirs(&dir, &first, "777");
            let mut s = open(&first);
            if id != "model.refresh" {
                set(&mut s, "2");
            }
            let path = match id {
                "file.save" | "model.refresh" => first,
                _ => dir.join("new").join(format!("Shop.{ext}")),
            };
            let to = path.clone();
            bicraft_env::pause::then("the project is let go, saved", move || put(&other, &to));
            let p = match id {
                "file.save_as" => json!({"path": path}),
                "model.refresh" => json!({"full": true}),
                _ => json!({}),
            };
            run(&mut s, id, p);
            set(&mut s, "3");
            let told = s.execute("file.save", &json!({})).unwrap_err();
            assert!(told.contains("changed on the disk"), "{ext} {id}: {told}");
            assert_eq!(measure(&open(&path)), "777", "{ext} {id}");
            assert_eq!(measure(&s), "3", "{ext} {id}");
        }
    }
}

/// The last look at the files is taken once all is written, however long that took.
#[test]
fn what_another_program_saves_while_a_save_is_written_is_kept() {
    for (ext, at) in [
        ("pbip", "the files are about to be replaced"),
        ("pbix", "the file is written, to be replaced"),
        ("bim", "the file is written, to be replaced"),
    ] {
        let dir = TempDir::new("lost-meanwhile");
        let path = shop(&dir, ext);
        let other = theirs(&dir, &path, "777");
        let mut s = open(&path);
        set(&mut s, "2");
        let to = path.clone();
        bicraft_env::pause::then(at, move || put(&other, &to));
        let told = s.execute("file.save", &json!({})).unwrap_err();
        assert!(told.contains("changed on the disk"), "{ext}: {told}");
        assert_eq!(measure(&open(&path)), "777", "{ext}");
        assert_eq!(measure(&s), "2", "{ext}");
    }
}

/// A text formula of `n` characters that nothing compresses, another one for each `seed`.
fn text(n: usize, seed: u64) -> String {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        char::from(b'a' + u8::try_from(x % 26).unwrap())
    };
    format!("\"{}\"", (0..n).map(|_| next()).collect::<String>())
}

/// `file` as long as `len` says: an archive takes a comment at its end.
fn lengthen(file: &Path, len: u64) {
    let mut bytes = std::fs::read(file).unwrap();
    let more = usize::try_from(len).unwrap() - bytes.len();
    if more > 0 {
        let at = bytes.len() - 2;
        bytes[at..].copy_from_slice(&u16::try_from(more).unwrap().to_le_bytes());
        bytes.resize(bytes.len() + more, b' ');
        std::fs::write(file, bytes).unwrap();
    }
}

/// A disk that counts in steps of two seconds, a client that gives a file the time it has elsewhere, a clock put
/// back: the size and the time are those the file had.
#[test]
fn a_file_changed_within_its_size_and_time_is_a_change() {
    for ext in KINDS {
        for saved in [false, true] {
            let dir = TempDir::new("lost-same-time");
            let path = shop(&dir, ext);
            let mut s = open(&path);
            set(&mut s, &text(900, 1));
            run(&mut s, "file.save", json!({}));
            if !saved {
                s = open(&path);
            }
            let dax = text(if ext == "pbix" { 100 } else { 900 }, 2);
            let other = theirs(&dir, &path, &dax);
            for (file, new) in model_files(&path).iter().zip(model_files(&other)) {
                let was = std::fs::metadata(file).unwrap();
                lengthen(&new, was.len());
                std::fs::copy(new, file).unwrap();
                let f = File::options().write(true).open(file).unwrap();
                f.set_modified(was.modified().unwrap()).unwrap();
                assert_eq!(f.metadata().unwrap().len(), was.len(), "{ext}");
            }
            set(&mut s, "3");
            let told = s.execute("file.save", &json!({})).unwrap_err();
            assert!(told.contains("changed on the disk"), "{ext}: {told}");
            assert_eq!(measure(&open(&path)), dax, "{ext}");
        }
    }
}

/// Saves in turn, each of them, are refused to nobody.
#[test]
fn a_session_knows_its_own_saves() {
    for ext in KINDS {
        let dir = TempDir::new("lost-own");
        let path = shop(&dir, ext);
        let mut s = open(&path);
        for n in 2..5 {
            set(&mut s, &n.to_string());
            if ext == "pbip" {
                run(&mut s, "page.add", json!({"display_name": format!("p{n}")}));
                let tabs = json!({"tabs": [{"name": format!("q{n}"), "text": "EVALUATE {1}"}]});
                run(&mut s, "dax.set_queries", tabs);
            }
            let p = if n == 3 {
                json!({"overwrite": true})
            } else {
                json!({})
            };
            run(&mut s, "file.save", p);
            assert_eq!(
                run(&mut s, "file.inspect", json!({}))["changed_on_disk"],
                false,
                "{ext}"
            );
        }
        let to = dir.join("again").join(format!("Shop.{ext}"));
        run(&mut s, "file.save_as", json!({"path": to}));
        assert_eq!(
            run(&mut s, "file.inspect", json!({}))["changed_on_disk"],
            false,
            "{ext}"
        );
        set(&mut s, "9");
        run(&mut s, "file.save", json!({}));
        assert_eq!(measure(&open(&to)), "9", "{ext}");
    }
}

/// G1051: the rows a refresh kept are those of a table renamed since.
#[test]
fn a_renamed_table_keeps_its_rows_when_its_project_is_opened_again() {
    let dir = TempDir::new("lost-renamed");
    let csv = dir.join("sales.csv");
    std::fs::write(&csv, "K,V\na,1\nb,2\n").unwrap();
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\"]), P = Table.PromoteHeaders(S) in P",
        csv.display()
    );
    let mut s = Session::new();
    run(&mut s, "project.new", json!({"dir": *dir, "name": "Shop"}));
    let tables = json!([{"name": "Sales", "m": m}]);
    run(
        &mut s,
        "source.load",
        json!({"tables": tables, "data_root": *dir}),
    );
    run(&mut s, "file.save", json!({}));
    let path = dir.join("Shop.pbip");
    let count = |s: &mut Session, t: &str| {
        let query = format!("EVALUATE ROW(\"n\", COUNTROWS('{t}'))");
        let v = s.execute("dax.evaluate", &json!({"query": query}));
        v.map(|v| v["results"][0]["rows"][0]["[n]"].clone())
    };
    let mut s = open(&path);
    run(&mut s, "model.refresh", json!({"data_root": *dir}));
    run(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "Orders"}),
    );
    run(&mut s, "file.save", json!({}));
    drop(s);
    std::fs::remove_file(&csv).unwrap();
    let mut s = open(&path);
    assert_eq!(count(&mut s, "Orders"), Ok(json!(2)));
}

/// G478: a command that leaves everything as it was leaves nothing to save.
#[test]
fn an_edit_that_changes_nothing_leaves_nothing_to_save() {
    let dir = TempDir::new("lost-same");
    for ext in KINDS {
        let mut s = open(&shop(&dir.join(ext), ext));
        set(&mut s, "1");
        assert!(!s.dirty, "{ext}");
        set(&mut s, "2");
        set(&mut s, "2");
        assert!(s.dirty, "{ext}");
    }
}

/// The copies kept for a recovery have the one name that BIcraft up to 0.14 takes (G538).
#[test]
fn a_recovery_copy_has_the_name_older_versions_read() {
    let dir = TempDir::new("lost-copies");
    let path = shop(&dir, "pbip");
    let recovery = dir.join("recovery");
    let mut s = Session::new();
    s.set_recovery(Some(RecoveryConfig::new(&recovery)));
    run(&mut s, "file.open", json!({"path": path}));
    for n in 2..5 {
        run(
            &mut s,
            "table.set_data",
            json!({"name": "T", "csv": format!("K,V\na,{n}\n")}),
        );
        let names = std::fs::read_dir(&recovery).unwrap().flatten();
        let names: Vec<String> = names
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let journal = names.iter().find(|n| n.ends_with(".jsonl")).unwrap();
        let copy = journal.replace(".jsonl", ".copy.json");
        assert_eq!(
            names.iter().filter(|n| n.contains("copy")).collect::<Vec<_>>(),
            [&copy]
        );
        // (Windows lets only its session read a journal)
        let mut text = String::new();
        let mut file = s.recovery_journal_file().unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_string(&mut text).unwrap();
        assert!(text.contains(&format!("\"copy\":\"{copy}\"")), "{text}");
    }
    drop(s);
    let mut s = Session::new();
    s.set_recovery(Some(RecoveryConfig::new(&recovery)));
    run(&mut s, "file.open", json!({"path": path}));
    let r = run(&mut s, "recovery.apply", json!({}));
    assert_eq!(r["complete"], true, "{r}");
}

/// G840: two pages, and two visuals, that a Mac keeps in one folder: the report opens where they are two, and could
/// not be saved until its files were edited by hand.
#[cfg(not(target_os = "macos"))]
#[test]
fn two_names_of_one_folder_are_repaired_and_saved() {
    let dir = TempDir::new("lost-twins");
    let path = shop(&dir, "pbip");
    let mut s = open(&path);
    let first = s.report.as_ref().unwrap().pages[0].display_name.clone();
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    for x in [10, 200] {
        let at = json!({"page": "Second", "visual_type": "card", "x": x, "y": 10, "width": 100, "height": 80,
                        "fields": [{"role": "Values", "field": "T[M]"}]});
        run(&mut s, "visual.add", at);
    }
    let second = s.report.as_ref().unwrap().pages[1].name.clone();
    run(&mut s, "view.interact", json!({"action": "page", "page": second}));
    let visuals = s.report.as_ref().unwrap().pages[1].visuals.iter();
    let visuals: Vec<String> = visuals.map(|v| v.name.clone()).collect();
    let kept = json!({"display_name": "Kept", "current_page": true, "visuals": visuals});
    run(&mut s, "bookmark.capture", kept);
    run(&mut s, "file.save", json!({}));
    let r = s.report.as_ref().unwrap();
    let names = [
        (r.pages[0].name.clone(), "STRASSE"),
        (r.pages[1].name.clone(), "stra\u{df}e"),
        (visuals[0].clone(), "masse"),
        (visuals[1].clone(), "ma\u{df}e"),
    ];
    drop(s);
    let definition = path.with_file_name("Shop.Report").join("definition");
    let mut dirs = vec![definition];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let mut at = e.path();
            if at.is_dir() {
                let name = e.file_name().to_string_lossy().into_owned();
                if let Some((_, new)) = names.iter().find(|(old, _)| *old == name) {
                    let to = at.with_file_name(new);
                    std::fs::rename(&at, &to).unwrap();
                    at = to;
                }
                dirs.push(at);
            } else {
                let mut text = std::fs::read_to_string(&at).unwrap();
                for (old, new) in &names {
                    text = text.replace(old.as_str(), new);
                }
                std::fs::write(&at, text).unwrap();
            }
        }
    }

    let mut s = open(&path);
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "First"}),
    );
    let why = s.execute("file.save", &json!({})).unwrap_err();
    assert!(why.contains("report.repair"), "{why}");
    let told = run(&mut s, "report.validate", json!({})).to_string();
    assert_eq!(told.matches("keep one folder").count(), 2, "{told}");
    let fixed = run(&mut s, "report.repair", json!({}));
    assert_eq!(fixed["count"], 2, "{fixed}");
    run(&mut s, "file.save", json!({}));

    let mut s = open(&path);
    let r = s.report.clone().unwrap();
    assert_eq!(r.pages.len(), 2);
    assert_eq!(r.pages[1].visuals.len(), 2);
    let page = &r.pages[1].name;
    assert_ne!(page, "stra\u{df}e");
    let kept = r.bookmarks[0].document.to_string();
    assert!(
        kept.contains(&format!("\"{page}\"")) && !kept.contains("\"stra\u{df}e\""),
        "{kept}"
    );
    for v in &r.pages[1].visuals {
        assert!(kept.contains(&format!("\"{}\"", v.name)), "{kept}");
    }
    let told = run(&mut s, "report.validate", json!({})).to_string();
    assert!(!told.contains("keep one folder"), "{told}");
}

/// G645: what BIcraft 0.9.0 saved wrongly is said when the file is opened, not only when it is validated.
#[test]
fn an_opening_names_the_groups_to_repair() {
    let dir = TempDir::new("lost-groups");
    let path = shop(&dir, "pbip");
    let mut s = open(&path);
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    for x in [300, 420] {
        let at = json!({"page": page, "visual_type": "card", "x": x, "y": 200, "width": 100, "height": 80});
        run(&mut s, "visual.add", at);
    }
    let visuals: Vec<String> = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .map(|v| v.name.clone())
        .collect();
    let made = json!({"page": page, "visuals": visuals, "display_name": "Figures"});
    run(&mut s, "visual.group", made);
    run(&mut s, "file.save", json!({}));
    let warned = |path: &Path| {
        let mut s = Session::new();
        let out = run(&mut s, "file.open", json!({"path": path}));
        out["warnings"].to_string()
    };
    assert!(!warned(&path).contains("report.repair"));

    // as 0.9.0 wrote them: the place on the page, where the format has it from the group's corner
    let r = s.report.as_ref().unwrap();
    let dir = path
        .with_file_name("Shop.Report/definition/pages")
        .join(&r.pages[0].name);
    for name in &visuals {
        let v = r.pages[0].visuals.iter().find(|v| v.name == *name).unwrap();
        let file = dir.join("visuals").join(name).join("visual.json");
        let mut json: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        json["position"]["x"] = json!(v.position.x);
        json["position"]["y"] = json!(v.position.y);
        std::fs::write(&file, json.to_string()).unwrap();
    }
    let said = warned(&path);
    assert!(
        said.contains("Figures") && said.contains("report.repair"),
        "{said}"
    );
    let mut s = open(&path);
    run(&mut s, "report.repair", json!({}));
    run(&mut s, "file.save", json!({}));
    assert!(!warned(&path).contains("report.repair"));
}
