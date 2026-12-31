//! Two programs and Git on one file, in drawn orders, each stopped at drawn steps of its saves: no saved work is
//! lost, each refusal says why, and what was typed when a program was stopped is offered back.
//!
//! What is saved is counted in measures, each made once by one of them: the file holds all that was ever saved in it.
//! `BICRAFT_FUZZ_CASES=1000` runs a thousand sequences, `BICRAFT_FUZZ_SEED` starts from the one a failure names.
//!
//! A program is stopped by putting the folder back, once its save ended, as it was at the step. Git is played: it
//! waits for nobody, and takes a file away before it writes the new one.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::*;

/// The measures of a file or a session, by name.
type Work = BTreeSet<String>;

const STEP: &str = "a step of a save";
/// More steps than a save has.
const STEPS: u64 = 40;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

thread_local! {
    /// The sequence being tried, for a failure.
    static NOW: RefCell<String> = const { RefCell::new(String::new()) };
}

fn told() -> String {
    NOW.with(|n| n.borrow().clone())
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p)
        .unwrap_or_else(|e| panic!("{}: {id} {p}: {e}", told()))
}

fn work_of(s: &Session) -> Work {
    let model = s.model.as_ref().unwrap_or_else(|| panic!("{:?}", s.model_error));
    let of = |t: &bicraft_model::Table| t.measures.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    let work: Work = model.tables.iter().flat_map(of).collect();
    // a page goes with each of the measures of a project
    if let Some(r) = &s.report {
        for p in r.pages.iter().filter(|p| p.display_name.starts_with("page ")) {
            let of = p.display_name.trim_start_matches("page ");
            assert!(
                work.contains(of),
                "{}: the page of {of} without its measure: {work:?}",
                told()
            );
        }
    }
    work
}

/// A folder's files, with their times.
type Tree = Vec<(PathBuf, Vec<u8>, SystemTime)>;

/// `journal`: the one its session writes, which Windows lets nobody else read.
fn read_tree(dir: &Path, journal: Option<&File>, out: &mut Tree) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        match path.is_dir() {
            true => read_tree(&path, journal, out),
            false => {
                let time = e.metadata().unwrap().modified().unwrap();
                let bytes = match journal.filter(|_| path.extension().is_some_and(|x| x == "jsonl")) {
                    Some(mut file) => {
                        let mut bytes = Vec::new();
                        file.seek(SeekFrom::Start(0)).unwrap();
                        file.read_to_end(&mut bytes).unwrap();
                        bytes
                    }
                    None => std::fs::read(&path).unwrap(),
                };
                out.push((path, bytes, time));
            }
        }
    }
}

fn put_back(dirs: &[PathBuf], tree: &Tree) {
    for dir in dirs {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
    }
    for (path, bytes, time) in tree {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        let f = File::options().write(true).open(path).unwrap();
        f.set_modified(*time).unwrap();
    }
}

/// `act` comes at the `n`-th step from now.
fn at_step(n: u64, act: impl FnOnce() + 'static) {
    bicraft_env::pause::then(STEP, move || match n {
        0 => act(),
        n => at_step(n - 1, act),
    });
}

fn no_step() {
    bicraft_env::pause::then("never", || {});
}

/// Git brings the version of the table `G` with one more measure; `back`: the seconds its clock is behind.
fn git(path: &Path, name: &str, back: u64) {
    let file = path.with_file_name("Shop.SemanticModel/definition/tables/G.tmdl");
    let text = std::fs::read_to_string(&file).unwrap();
    let (head, tail) = text.split_once("\n\tcolumn ").unwrap();
    let new = format!("{head}\n\tmeasure {name} = 1\n\n\tcolumn {tail}");
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&file, new).unwrap();
    let f = File::options().write(true).open(&file).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(back))
        .unwrap();
}

struct Program {
    name: &'static str,
    session: Session,
    /// Typed and not saved.
    typed: Work,
    recovery: PathBuf,
}

impl Program {
    fn start(name: &'static str, dir: &Path, path: &Path) -> Self {
        let recovery = dir.join(format!("recovery-{name}"));
        let mut session = Session::new();
        session.set_recovery(Some(RecoveryConfig::new(&recovery)));
        run(&mut session, "file.open", json!({"path": path}));
        Self {
            name,
            session,
            typed: Work::new(),
            recovery,
        }
    }

    fn edit(&mut self, n: u64, pages: bool) {
        let name = format!("{}{n}", self.name);
        let add = json!({"table": self.name, "name": name, "expression": "1"});
        run(&mut self.session, "measure.add", add);
        if pages && n.is_multiple_of(3) {
            let page = json!({"display_name": format!("page {name}")});
            run(&mut self.session, "page.add", page);
        }
        self.typed.insert(name);
    }
}

/// `dir/work/Shop.<ext>` with a table for each program and for Git.
fn shop(dir: &Path, ext: &str) -> PathBuf {
    let mut s = Session::new();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("made"), "name": "Shop"}),
    );
    for t in ["a", "b", "G"] {
        run(&mut s, "table.import", json!({"name": t, "csv": "K,V\na,1\n"}));
    }
    let path = dir.join("work").join(format!("Shop.{ext}"));
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

#[derive(Default, Debug)]
struct Seen {
    saves: u64,
    refusals: u64,
    stops: u64,
    recovered: u64,
    gits: u64,
}

fn sequence(seed: u64, seen: &mut Seen) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let dir = TempDir::new("two-programs");
    let ext = ["pbip", "pbip", "pbip", "pbix", "bim"][rng.below(5) as usize];
    let path = shop(&dir, ext);
    let project = ext == "pbip";
    // all that was saved, by anybody
    let saved = Rc::new(RefCell::new(Work::new()));
    let mut programs = ["a", "b"].map(|n| Program::start(n, &dir, &path));
    NOW.with(|n| *n.borrow_mut() = format!("BICRAFT_FUZZ_SEED={seed}: {ext}"));
    let trace = |what: String| NOW.with(|n| n.borrow_mut().push_str(&format!(", {what}")));
    let mut n = 0u64;
    for _ in 0..12 {
        n += 1;
        let who = rng.below(2) as usize;
        match rng.below(8) {
            0..=2 => {
                trace(format!("{} types {n}", programs[who].name));
                programs[who].edit(n, project);
            }
            3 if project => {
                trace(format!("Git {n}"));
                seen.gits += 1;
                git(&path, &format!("g{n}"), rng.below(3) * 1000);
                saved.borrow_mut().insert(format!("g{n}"));
            }
            4 => {
                trace(format!("{} is stopped", programs[who].name));
                programs[who] = stopped(who, &dir, &path, &mut programs, seen);
            }
            _ => {
                let p = &mut programs[who];
                if p.typed.is_empty() {
                    p.edit(n, project);
                }
                let before = saved.borrow().clone();
                let step = rng.below(STEPS);
                let came = Rc::new(Cell::new(false));
                let kept: Rc<RefCell<Tree>> = Rc::default();
                // what a stop leaves as it is: the file's folder, and the program's own journal (the other
                // program goes on with its own)
                let its = [path.parent().unwrap().to_path_buf(), p.recovery.clone()];
                let what = rng.below(if project { 4 } else { 3 });
                match what {
                    0 => {
                        let (came, kept, its) = (Rc::clone(&came), Rc::clone(&kept), its.clone());
                        let journal = p.session.recovery_journal_file();
                        at_step(step, move || {
                            for dir in its.iter().filter(|d| d.is_dir()) {
                                read_tree(dir, journal.as_ref(), &mut kept.borrow_mut());
                            }
                            came.set(true);
                        });
                    }
                    3 => {
                        let (came, saved, path) = (Rc::clone(&came), Rc::clone(&saved), path.clone());
                        at_step(step, move || {
                            git(&path, &format!("g{n}"), 0);
                            saved.borrow_mut().insert(format!("g{n}"));
                            came.set(true);
                        });
                    }
                    _ => {}
                }
                let answer = p.session.execute("file.save", &json!({}));
                no_step();
                let at = match (came.get(), what) {
                    (true, 0) => format!(" and is stopped at {step}"),
                    (true, _) => format!(", Git at {step}"),
                    _ => String::new(),
                };
                trace(format!("{} saves{at}: {}", p.name, answer.is_ok()));
                if what == 0 && came.get() {
                    put_back(&its, &kept.borrow());
                    let new = stopped(who, &dir, &path, &mut programs, seen);
                    // the save is there whole, or not at all
                    let now = work_of(&open(&path));
                    let whole: Work = before.union(&programs[who].typed).cloned().collect();
                    assert!(now == before || now == whole, "{}: {before:?} {now:?}", told());
                    programs[who] = new;
                    *saved.borrow_mut() = now;
                    let all: Work = saved.borrow().union(&programs[who].typed).cloned().collect();
                    assert!(work_of(&programs[who].session).is_subset(&all), "{}", told());
                    continue;
                }
                match answer {
                    Ok(_) => {
                        seen.saves += 1;
                        saved.borrow_mut().append(&mut p.typed);
                    }
                    Err(why) => {
                        seen.refusals += 1;
                        assert!(why.contains("changed on the disk"), "{}: {why}", told());
                        // (nothing goes with the refusal, and both go together at the next save)
                        let took = p.session.execute("file.take_changes", &json!({}));
                        took.unwrap_or_else(|e| panic!("{}: {e}", told()));
                        let held = work_of(&p.session);
                        assert!(p.typed.is_subset(&held), "{}: {held:?}", told());
                    }
                }
            }
        }
        let now = work_of(&open(&path));
        assert_eq!(now, *saved.borrow(), "{}", told());
    }
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

/// The program `who`, stopped and started again: what it had typed is there, or in the file.
fn stopped(who: usize, dir: &Path, path: &Path, programs: &mut [Program; 2], seen: &mut Seen) -> Program {
    seen.stops += 1;
    let typed = programs[who].typed.clone();
    let name = programs[who].name;
    // its journal is let go, as the system does
    programs[who].session = Session::new();
    let mut new = Program::start(name, dir, path);
    let list = run(&mut new.session, "recovery.list", json!({}));
    if list["offers"].as_array().is_some_and(|o| !o.is_empty()) {
        let r = run(&mut new.session, "recovery.apply", json!({}));
        assert_eq!(r["complete"], true, "{}: {r}", told());
        seen.recovered += 1;
    }
    let held = work_of(&new.session);
    assert!(typed.is_subset(&held), "{}: {typed:?} {held:?} {list}", told());
    let file = work_of(&open(path));
    new.typed = typed.difference(&file).cloned().collect();
    let left = std::fs::read_dir(&new.recovery).into_iter().flatten().flatten();
    assert!(left.count() <= 4, "{}: journals stay", told());
    new
}

#[test]
fn no_order_of_two_programs_and_git_loses_what_was_saved() {
    let number = |var: &str| bicraft_env::var(var).ok().and_then(|v| v.parse::<u64>().ok());
    let mut seen = Seen::default();
    let first = number("BICRAFT_FUZZ_SEED");
    let cases = number("BICRAFT_FUZZ_CASES").unwrap_or(if first.is_some() { 1 } else { 40 });
    for case in 0..cases {
        sequence(first.unwrap_or(1).wrapping_add(case), &mut seen);
    }
    eprintln!("{cases} sequences: {seen:?}");
}
