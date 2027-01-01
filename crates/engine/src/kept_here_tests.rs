//! What is kept on this computer, as one: each kind made, listed, removed and made again; one limit for all; and nothing
//! kept longer than what it came from.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use super::{FACTS_EXT, Home, Kind, MAX_AGE, Why, in_git, placed};
use crate::tempdir::TempDir;
use crate::{Session, SnapshotLimits};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A report with its data, a project without its own, and where their sessions keep things.
struct Place {
    dir: TempDir,
}

const TOTAL: &str = "EVALUATE SUMMARIZECOLUMNS(Sales[Category], \"t\", [Total])";

impl Place {
    fn new() -> Self {
        let dir = TempDir::new("kept-here");
        let at = Self { dir };
        let data = at.dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(at.csv(), "Id,Name\n1,x\n2,y\n").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        let f = std::fs::File::options().write(true).open(at.csv()).unwrap();
        f.set_modified(old).unwrap();

        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        let rows: Vec<String> = (0..3000)
            .map(|i| format!("{{{i}, \"{}\", {}}}", ["Wheels", "Toys", "Games"][i % 3], i % 97))
            .collect();
        let m = format!(
            "let Source = #table(type table [Id = Int64.Type, Category = text, Amount = Int64.Type], {{{}}}) in Source",
            rows.join(", ")
        );
        run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        );
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "columnChart", "x": 0, "y": 0, "width": 200, "height": 200,
                "fields": [{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "Sales[Total]"}]}),
        );
        run(&mut s, "file.save_as", json!({"path": at.report()}));

        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Files"}));
        let csv = at.csv().display().to_string().replace('\\', "/");
        let m = format!("Table.PromoteHeaders(Csv.Document(File.Contents(\"{csv}\")))");
        run(
            &mut s,
            "table.import",
            json!({"name": "A", "m": m, "data_root": data}),
        );
        let project = at.dir.join("project/Files.pbip");
        run(&mut s, "file.save_as", json!({"path": project, "cache": false}));
        at
    }

    fn csv(&self) -> PathBuf {
        self.dir.join("data/a.csv")
    }

    fn report(&self) -> PathBuf {
        self.dir.join("shop.pbix")
    }

    fn home(&self) -> Home {
        Home::in_folder(self.dir.join("kept"))
    }

    fn session(&self) -> Session {
        let mut s = Session::new();
        s.set_kept_folder(self.dir.join("kept"));
        s.kept_tables.always = true;
        s
    }

    /// Does what keeps something of `kind`.
    fn make(&self, kind: Kind) {
        let mut s = self.session();
        match kind {
            Kind::Tables => {
                let data = self.dir.join("data");
                let path = self.dir.join("project/Files.pbip");
                run(&mut s, "file.open", json!({"path": path, "data_root": data}));
                run(&mut s, "dax.evaluate", json!({"query": "EVALUATE A"}));
            }
            Kind::Aggregations => {
                crate::preview::set_test_aggregations(Some(true), Some(0), true);
                run(&mut s, "file.open", json!({"path": self.report()}));
                run(&mut s, "dax.aggregations", json!({"build": true}));
                crate::preview::set_test_aggregations(None, None, false);
            }
            Kind::LastState => {
                s.set_last_state();
                run(&mut s, "file.open", json!({"path": self.report()}));
                s.restore_last_state();
                s.snapshot_with(&SnapshotLimits {
                    data_budget_ms: 60_000,
                    last_state: true,
                    ..SnapshotLimits::default()
                });
                s.keep_last_state();
            }
            Kind::CheckedFiles => {
                crate::preview::set_ranged_min(0);
                run(&mut s, "file.open", json!({"path": self.report()}));
                run(&mut s, "dax.evaluate", json!({"query": TOTAL}));
                crate::preview::set_ranged_min(crate::preview::RANGED_FROM);
                // (written once the whole file was checked, by a thread nobody waits for)
                wait("the record", || self.count(kind) == 1);
            }
            Kind::Refreshes => {
                run(&mut s, "file.open", json!({"path": self.report()}));
                run(&mut s, "model.refresh", json!({}));
            }
        }
    }

    /// The files of `kind` on the disk.
    fn count(&self, kind: Kind) -> usize {
        let dir = self.home().place(kind).unwrap();
        Home::files(kind, &dir).filter(|f| !f.temporary).count()
    }

    fn counts(&self) -> [usize; 5] {
        Kind::ALL.map(|k| self.count(k))
    }
}

fn wait(what: &str, done: impl Fn() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What `view.kept` says of each kind: whether it is kept, and its files.
fn said(v: &Value) -> [(bool, u64); 5] {
    let of = |i: usize| {
        let k = &v["kinds"][i];
        assert_eq!(k["kind"], super::KINDS[i]);
        assert_eq!(k["bytes"].as_u64().unwrap() > 0, k["files"].as_u64().unwrap() > 0);
        (k["keep"].as_bool().unwrap(), k["files"].as_u64().unwrap())
    };
    [of(0), of(1), of(2), of(3), of(4)]
}

#[test]
fn each_kind_is_made_listed_removed_and_made_again() {
    let at = Place::new();
    let mut s = at.session();
    assert_eq!(said(&run(&mut s, "view.kept", json!({}))), [(true, 0); 5]);
    for (i, kind) in Kind::ALL.into_iter().enumerate() {
        at.make(kind);
        let mut there = [(true, 0); 5];
        there[i] = (true, 1);
        let v = run(&mut s, "view.kept", json!({}));
        assert_eq!(said(&v), there, "{v}");
        assert_eq!(v["files"], 1, "{v}");

        let v = run(&mut s, "view.kept", json!({"kind": kind.id(), "forget": true}));
        assert_eq!(v["removed"]["files"], 1, "{v}");
        assert_eq!(said(&v), [(true, 0); 5], "{v}");
        at.make(kind);
        assert_eq!(at.count(kind), 1, "{kind:?} made again");

        // turned off: what there was goes, nothing comes
        let v = run(&mut s, "view.kept", json!({"kind": kind.id(), "keep": false}));
        assert_eq!(
            (v["removed"]["files"].as_u64(), said(&v)[i]),
            (Some(1), (false, 0)),
            "{v}"
        );
        assert_eq!(v["kinds"][i]["why_not"], "setting");
        if kind != Kind::CheckedFiles {
            at.make(kind);
            assert_eq!(at.count(kind), 0, "{kind:?} is off");
        }
        run(&mut s, "view.kept", json!({"kind": kind.id(), "keep": true}));
        at.make(kind);
        assert_eq!(at.count(kind), 1, "{kind:?} is on again");
        run(&mut s, "view.kept", json!({"forget": true}));
    }
}

#[test]
fn one_limit_for_all_and_the_oldest_go_first() {
    let dir = TempDir::new("kept-limit");
    let home = Home::in_folder(dir.path().to_path_buf());
    let now = SystemTime::now();
    let hour = Duration::from_secs(3600);
    let put = |kind: Kind, digit: &str, age: Duration, ext: &str| {
        let folder = home.place(kind).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let digits = if kind == Kind::Aggregations { 32 } else { 64 };
        let p = folder.join(format!("{}.{ext}", digit.repeat(digits)));
        std::fs::write(&p, vec![0u8; 300 << 10]).unwrap();
        let f = std::fs::File::options().append(true).open(&p).unwrap();
        f.set_modified(now - age).unwrap();
        p
    };
    let kept: Vec<PathBuf> = [
        (Kind::Tables, "a", 5),
        (Kind::LastState, "b", 4),
        (Kind::Aggregations, "c", 3),
        (Kind::CheckedFiles, "d", 2),
        (Kind::Tables, "e", 1),
    ]
    .iter()
    .map(|(k, d, age)| {
        // (the facts of columns are kept with the aggregations)
        let ext = if *k == Kind::Aggregations {
            FACTS_EXT
        } else {
            k.ext()
        };
        put(*k, d, hour * *age, ext)
    })
    .collect();
    let unused = put(Kind::Aggregations, "f", MAX_AGE + hour, "aggs");
    let (writing, left) = (
        put(Kind::Tables, "1", hour / 60, "tmp1-0"),
        put(Kind::LastState, "2", 48 * hour, "last.bicraft-tmp"),
    );
    let others = home.place(Kind::Tables).unwrap().join("mine.rows");
    std::fs::write(&others, vec![0u8; 300 << 10]).unwrap();
    let there = |paths: &[PathBuf]| paths.iter().map(|p| p.exists()).collect::<Vec<_>>();

    // the last written stays, were it the oldest; what is being written counts and stays
    let folders: Vec<_> = Kind::ALL.map(|k| (k, home.place(k).unwrap())).to_vec();
    home.trim(&folders, Some(&kept[0]), now);
    assert_eq!(there(&kept), [true; 5], "all within the limit");
    assert_eq!(there(&[unused, left, writing.clone()]), [false, false, true]);

    let mut s = Session::new();
    s.set_kept_folder(dir.path().to_path_buf());
    let v = run(&mut s, "view.kept", json!({"limit_mb": 1}));
    assert_eq!(there(&kept), [false, false, false, true, true], "{v}");
    assert_eq!((&v["limit_mb"], &v["limit_by"]), (&json!(1), &json!("setting")));
    assert!(v["bytes"].as_u64().unwrap() <= 1 << 21, "{v}");
    assert_eq!(there(&[writing, others]), [true, true]);
    for wrong in [json!(0), json!(-1), json!(1.5), json!("many")] {
        assert!(s.execute("view.kept", &json!({"limit_mb": wrong})).is_err());
    }
}

/// A report renamed, a source deleted, a right withdrawn: what was kept of them goes.
#[test]
fn nothing_outlives_what_it_came_from() {
    let at = Place::new();
    let made = |at: &Place| {
        for k in Kind::ALL {
            at.make(k);
        }
        assert_eq!(at.counts(), [1; 5]);
    };
    made(&at);
    at.home().sweep();
    assert_eq!(at.counts(), [1; 5], "the sources are there");

    // the report renamed: a record of a checked file holds nothing of it and stays
    let elsewhere = at.dir.join("renamed.pbix");
    std::fs::rename(at.report(), &elsewhere).unwrap();
    at.home().sweep();
    assert_eq!(at.counts(), [1, 0, 0, 1, 0]);
    std::fs::rename(&elsewhere, at.report()).unwrap();

    // the source of a table deleted
    let rows = std::fs::read(at.csv()).unwrap();
    std::fs::remove_file(at.csv()).unwrap();
    at.home().sweep();
    assert_eq!(at.count(Kind::Tables), 0);
    std::fs::write(at.csv(), rows).unwrap();

    // a window that opens is what removes them, without being asked
    at.make(Kind::LastState);
    std::fs::remove_file(at.report()).unwrap();
    let mut s = at.session();
    s.set_last_state();
    s.restore_last_state();
    wait("the last state to go", || at.count(Kind::LastState) == 0);
}

#[cfg(unix)]
#[test]
fn a_source_closed_to_this_user_takes_its_rows_with_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let at = Place::new();
    at.make(Kind::Tables);
    let folder = at.dir.join("data");
    let set = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    set(0o000);
    // (the administrator reads it all the same)
    let closed = std::fs::File::open(at.csv()).is_err();
    at.home().sweep();
    set(0o700);
    assert_eq!(at.count(Kind::Tables), usize::from(!closed));
}

/// A disk unplugged says nothing of the files it holds.
#[cfg(windows)]
#[test]
fn a_drive_that_is_not_there_loses_nothing() {
    let free = ('D'..='Z')
        .rev()
        .map(|c| PathBuf::from(format!("{c}:\\")))
        .find(|d| !d.exists())
        .unwrap();
    assert!(!super::lost(&free.join("data").join("a.csv")));
}

/// A file known as checked stays known while it is opened, however long ago it was checked.
#[test]
fn a_record_read_is_a_record_used() {
    let at = Place::new();
    at.make(Kind::CheckedFiles);
    let dir = at.home().place(Kind::CheckedFiles).unwrap();
    let used = || Home::files(Kind::CheckedFiles, &dir).next().unwrap().used;
    let path = Home::files(Kind::CheckedFiles, &dir).next().unwrap().path;
    let long_ago = SystemTime::now() - (MAX_AGE - Duration::from_secs(3600));
    let f = std::fs::File::options().append(true).open(path).unwrap();
    f.set_modified(long_ago).unwrap();
    drop(f);
    at.make(Kind::CheckedFiles);
    assert!(used() > long_ago + Duration::from_secs(3600));
}

/// The sums of a report saved with other data go when those of now are kept.
#[test]
fn sums_of_data_replaced_since_go() {
    let at = Place::new();
    at.make(Kind::Aggregations);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": at.report()}));
    run(
        &mut s,
        "table.import",
        json!({"name": "More", "m": "#table(type table [N = Int64.Type], {{1}, {2}})"}),
    );
    run(&mut s, "file.save", json!({}));
    drop(s);
    let dir = at.home().place(Kind::Aggregations).unwrap();
    let names = || {
        Home::files(Kind::Aggregations, &dir)
            .map(|f| f.path)
            .collect::<Vec<_>>()
    };
    let before = names();
    at.make(Kind::Aggregations);
    let after = names();
    assert_eq!((before.len(), after.len()), (1, 1));
    assert_ne!(before, after);
}

#[test]
fn a_server_or_a_portable_copy_keeps_nothing_unless_a_variable_names_a_folder() {
    let own = || Some(PathBuf::from("own"));
    let said = |t: &str| Some(OsString::from(t));
    assert_eq!(placed(None, false, false, own()), Ok("own".into()));
    assert_eq!(placed(None, true, false, own()), Err(Why::Server));
    assert_eq!(placed(None, false, true, own()), Err(Why::Portable));
    assert_eq!(placed(None, false, false, None), Err(Why::NoFolder));
    for (server, portable) in [(true, false), (false, true)] {
        assert_eq!(placed(said("there"), server, portable, own()), Ok("there".into()));
    }
    assert_eq!(placed(said("OFF"), false, false, own()), Err(Why::Variable));

    let dir = TempDir::new("kept-git");
    let deep = dir.join("a/b");
    assert!(!in_git(&deep));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    assert_eq!(placed(None, false, false, Some(deep)), Err(Why::Git));

    let mut s = Session::server(crate::ServerConfig::new(dir.path()).unwrap());
    s.set_kept_folder(dir.join("kept"));
    assert!(Kind::ALL.iter().all(|k| s.kept_home().dir(*k).is_none()));
    assert!(s.execute("view.kept", &json!({})).is_err());
}

/// The removal of a project's rows takes the values shown of them.
#[test]
fn the_rows_of_a_project_forgotten_take_what_was_made_of_them() {
    let at = Place::new();
    let project = at.dir.join("with-rows/Shop.pbip");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": at.report()}));
    run(&mut s, "file.save_as", json!({"path": project}));
    drop(s);
    let mut s = at.session();
    s.set_last_state();
    run(&mut s, "file.open", json!({"path": project}));
    s.keep_last_state();
    s.last_state.forget();
    let from = super::came_from(&s);
    assert!(
        from.len() > 1 && from.iter().all(|f| Path::new(f).is_absolute()),
        "{from:?}"
    );
    assert_eq!(at.count(Kind::LastState), 1);
    let data = from
        .iter()
        .find(|f| f.contains(".pbi") && !f.ends_with(".pbip"))
        .unwrap();
    std::fs::remove_file(data).unwrap();
    at.home().sweep();
    assert_eq!(at.count(Kind::LastState), 0);
}

/// 0.15.2 made the folder of the sums with the system's usual rights, open to a group where the mask is 002: nothing was
/// kept in it any more, without a word.
#[cfg(unix)]
#[test]
fn a_folder_an_older_version_left_open_to_a_group_is_closed_and_used() {
    use std::os::unix::fs::PermissionsExt as _;
    let at = Place::new();
    let dir = at.home().place(Kind::Aggregations).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    let planted = dir.join(format!("{}.aggs", "a".repeat(32)));
    std::fs::write(&planted, "of anybody").unwrap();
    at.make(Kind::Aggregations);
    assert!(at.count(Kind::Aggregations) > 0);
    assert!(super::private(&dir) && !planted.exists());
}

/// A folder that belongs to another user, who alone may write in it: what they left there is not read. (Only an
/// administrator may give a folder away: elsewhere the test stops there.)
#[cfg(unix)]
#[test]
fn a_folder_of_another_user_is_not_believed() {
    let dir = TempDir::new("kept-theirs");
    let own = dir.join("own");
    super::create_private(&own).unwrap();
    assert!(super::private(&own));
    if std::os::unix::fs::chown(&own, Some(54_321), None).is_err() {
        println!("skipped: this user may not give a folder to another");
        return;
    }
    assert!(!super::private(&own));
}

/// 0.15.2 kept the sums of the data in the folder of a portable copy, where no command of this version reaches them.
#[test]
fn what_an_older_version_kept_in_a_portable_copy_goes() {
    let dir = TempDir::new("kept-portable");
    let own = dir.join("cache/aggregations");
    std::fs::create_dir_all(&own).unwrap();
    let (sums, other) = (
        own.join(format!("{}.aggs", "a".repeat(32))),
        own.join("notes.txt"),
    );
    for f in [&sums, &other] {
        std::fs::write(f, "x").unwrap();
    }
    let leave = |why| Home::leave_nothing(Kind::Aggregations, why, Some(own.clone()));
    leave(Why::Server);
    assert!(sums.exists());
    leave(Why::Portable);
    assert!(!sums.exists() && other.exists());
}
