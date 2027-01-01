//! `cargo xtask engine-test`: a few of the engine's own tests, without building the others (docs/dev/checks.md, "A few of the
//! engine's tests").
//!
//! Role: test rust-source
//!
//! The engine's unit tests are one binary: running one of them compiles all, with the library. This keeps a copy of
//! the workspace, `<target>/engine-test/tree`, in which each `#[test]` that is not asked for is `#[cfg(any())]`:
//! never compiled. So is the module of each file of tests that nothing kept takes a helper from. The rest is the same,
//! line for line. The files that did not change are not written again, so that cargo builds only what did.
//!
//! The copy has a build folder of its own, `<target>/engine-test/build`. In the workspace's, cargo takes the crates of
//! one for those of the other: it ran the tests of the last build, whichever it was, and said they passed.
//!
//! Two runs with one target folder take turns ([`turn`]): the second would write its sources under the first's tests.
//!
//! It is for the time of the work, never the gate: it says how many tests it left out, and which files that changed
//! have none.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, TryLockError};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "\
usage: cargo xtask engine-test [FILTER...] [--changed] [--memory SIZE] [--list]
  FILTER         the tests of the engine's files whose name holds it, and those whose own name does
  --changed      the tests of the engine's files that git says changed (without a FILTER, this is it)
  --memory SIZE  stop when the build and the tests take more, such as 6G (Linux, with systemd)
  --list         say which tests, and run nothing";

/// The engine's sources, in the workspace.
const ENGINE: &str = "crates/engine/src/";
/// What a test that is left out has instead of `#[test]`.
const OFF: &str = "#[cfg(any())]";

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    filters: Vec<String>,
    changed: bool,
    memory: Option<String>,
    list: bool,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--changed" => o.changed = true,
            "--list" => o.list = true,
            "--memory" => {
                let size = args.next().filter(|s| is_size(s));
                let size = size.ok_or_else(|| format!("--memory takes a size such as 6G\n{USAGE}"))?;
                o.memory = Some(size.clone());
            }
            f if f.starts_with('-') || f.is_empty() => return Err(format!("unknown option `{f}`\n{USAGE}")),
            f => o.filters.push(f.to_string()),
        }
    }
    o.changed |= o.filters.is_empty();
    Ok(o)
}

/// Whether `s` is a number of MiB or GiB: `800M`, `6G`.
fn is_size(s: &str) -> bool {
    s.strip_suffix(['M', 'G'])
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| n > 0)
}

/// Which tests are asked for.
#[derive(Debug, Default)]
struct Wanted {
    /// Parts of the name of a file or of a test.
    filters: Vec<String>,
    /// Whole names of files, as [`stem`] gives them.
    files: BTreeSet<String>,
}

impl Wanted {
    fn file(&self, stem: &str) -> bool {
        self.files.contains(stem) || self.filters.iter().any(|f| stem.contains(f.as_str()))
    }

    fn test(&self, name: &str) -> bool {
        self.filters.iter().any(|f| name.contains(f.as_str()))
    }
}

/// The name a source and its tests share: `save` for `save.rs` and `save_tests.rs`.
fn stem(path: &str) -> Option<&str> {
    let name = path.strip_prefix(ENGINE)?.strip_suffix(".rs")?;
    Some(name.strip_suffix("_tests").unwrap_or(name))
}

/// The files of tests that a source declares, by their [`stem`]: `#[path = "preview_eval_rels_tests.rs"]`.
fn declared<'a>(path: &'a str, source: &'a str) -> impl Iterator<Item = String> + 'a {
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    source.lines().filter_map(move |l| {
        let name = l.trim().strip_prefix("#[path = \"")?.strip_suffix("\"]")?;
        stem(&format!("{dir}/{name}")).map(String::from)
    })
}

/// The names of the tests' files of what `changed`: those that share its name, and those it declares.
fn tests_of(root: &Path, changed: &[String]) -> BTreeSet<String> {
    let mut of = BTreeSet::new();
    for path in changed {
        let Some(own) = stem(path) else { continue };
        of.insert(own.to_string());
        // (a file removed since has none)
        let source = std::fs::read_to_string(root.join(path)).unwrap_or_default();
        of.extend(declared(path, &source));
    }
    of
}

/// The name of the function a line declares.
fn function(line: &str) -> Option<&str> {
    let (before, after) = line.split_once("fn ")?;
    let starts = before.split_whitespace().all(|w| {
        matches!(w, "pub" | "async" | "const" | "unsafe") || w.starts_with("pub(") || w.ends_with(')')
    });
    let end = after
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(after.len());
    starts
        .then(|| after.get(..end))
        .flatten()
        .filter(|n| !n.is_empty())
}

/// A source with the tests that are not `wanted` switched off.
#[derive(Debug, PartialEq, Eq)]
struct Cut {
    text: String,
    kept: Vec<String>,
    left_out: usize,
}

fn cut(source: &str, stem: &str, wanted: &Wanted) -> Cut {
    let whole = wanted.file(stem);
    let lines: Vec<&str> = source.split_inclusive('\n').collect();
    let mut out = Cut {
        text: String::with_capacity(source.len()),
        kept: Vec::new(),
        left_out: 0,
    };
    for (i, line) in lines.iter().enumerate() {
        if line.trim() != "#[test]" {
            out.text.push_str(line);
            continue;
        }
        let name = lines.iter().skip(i + 1).find_map(|l| function(l)).unwrap_or("?");
        if whole || wanted.test(name) {
            out.text.push_str(line);
            out.kept.push(name.to_string());
        } else {
            out.text.push_str(&line.replacen("#[test]", OFF, 1));
            out.left_out += 1;
        }
    }
    out
}

/// The files of the workspace, those not committed yet among them, as git knows them.
fn sources(root: &Path) -> Result<BTreeSet<String>, String> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git ls-files: {}", String::from_utf8_lossy(&out.stderr)));
    }
    let names = String::from_utf8(out.stdout).map_err(|e| format!("git ls-files: {e}"))?;
    let there = |n: &&str| !n.is_empty() && root.join(n).is_file();
    Ok(names.split('\0').filter(there).map(String::from).collect())
}

/// Writes `bytes` to `path`, unless it holds them: cargo builds again what has a new date.
fn put(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

/// Removes from `dir`, a folder of the copy `tree`, what is not in `files`: a source moved or removed since.
fn prune(tree: &Path, dir: &Path, files: &BTreeSet<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            prune(tree, &path, files)?;
            continue;
        }
        let name = path.strip_prefix(tree).unwrap_or(&path);
        if !files.contains(&name.to_string_lossy().replace('\\', "/")) {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The files of `sources`, each with the source that declares it and the name of its module there.
fn modules(sources: &BTreeMap<String, String>) -> BTreeMap<String, (String, String)> {
    let mut of = BTreeMap::new();
    for (parent, source) in sources {
        let dir = parent.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut named = None;
        for line in source.lines().map(str::trim) {
            if let Some(path) = line.strip_prefix("#[path = \"") {
                named = path.strip_suffix("\"]");
            } else if let Some(module) = module(line) {
                let file = named.take().map_or_else(|| format!("{module}.rs"), String::from);
                let file = format!("{dir}/{file}");
                if sources.contains_key(&file) {
                    of.insert(file, (parent.clone(), module.to_string()));
                }
            } else if !line.starts_with('#') {
                named = None;
            }
        }
    }
    of
}

/// The name of the module a line declares, in another file.
fn module(line: &str) -> Option<&str> {
    let (before, name) = line.strip_suffix(';')?.split_once("mod ")?;
    let word = name.chars().all(|c| c.is_alphanumeric() || c == '_');
    (word && (before.is_empty() || before.starts_with("pub"))).then_some(name)
}

/// The names of a source that a path holds, each with the one before it in the path (or nothing).
fn names(source: &str) -> BTreeSet<(&str, &str)> {
    let mut of = BTreeSet::new();
    for path in source.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')) {
        if path.contains("::") {
            let mut before = "";
            for name in path.split("::") {
                of.insert((before, name));
                before = name;
            }
        }
    }
    of
}

/// The tests' files to compile: those that hold a test of `kept`, and those whose helpers the rest takes, by the
/// paths it writes. One left out by mistake is an error of the compiler, never a test that passes.
fn needed(sources: &BTreeMap<String, String>, kept: &BTreeSet<String>) -> BTreeSet<String> {
    let modules = modules(sources);
    let mut by_name: BTreeMap<&str, Vec<(&String, &String)>> = BTreeMap::new();
    for (file, (parent, name)) in &modules {
        by_name.entry(name).or_default().push((file, parent));
    }
    let mut of: BTreeSet<String> = sources
        .keys()
        .filter(|f| kept.contains(*f) || !f.ends_with("_tests.rs"))
        .cloned()
        .collect();
    let mut left: Vec<String> = of.iter().cloned().collect();
    while let Some(file) = left.pop() {
        // the file and the modules it is in, one in another: what `super::super::name` may start from
        let mut up = vec![&file];
        while let Some((parent, _)) = up.last().and_then(|f| modules.get(*f)) {
            if up.contains(&parent) {
                break;
            }
            up.push(parent);
        }
        for (before, name) in sources.get(&file).map(|s| names(s)).unwrap_or_default() {
            for (other, parent) in by_name.get(name).into_iter().flatten() {
                let file_name = parent.rsplit('/').next().and_then(|n| n.strip_suffix(".rs"));
                // (a module may have another name than its file)
                let module_name = modules.get(*parent).map(|(_, name)| name.as_str());
                let through = [file_name, module_name].contains(&Some(before));
                let here = up.contains(parent) && matches!(before, "" | "self" | "super");
                if (here || through) && of.insert((*other).clone()) {
                    left.push((*other).clone());
                }
            }
        }
    }
    of
}

/// The engine's sources as the copy has them, the tests kept, each with its file's [`stem`], and how many tests were
/// left out.
struct Chosen {
    sources: BTreeMap<String, String>,
    kept: Vec<(String, String)>,
    left_out: usize,
}

fn choose(sources: &BTreeMap<String, String>, wanted: &Wanted) -> Chosen {
    let mut of = Chosen {
        sources: BTreeMap::new(),
        kept: Vec::new(),
        left_out: 0,
    };
    let mut holders = BTreeSet::new();
    for (name, source) in sources {
        let stem = stem(name).unwrap_or(name);
        let cut = cut(source, stem, wanted);
        if !cut.kept.is_empty() {
            holders.insert(name.clone());
        }
        of.left_out += cut.left_out;
        of.kept
            .extend(cut.kept.into_iter().map(|t| (stem.to_string(), t)));
        of.sources.insert(name.clone(), cut.text);
    }
    let needed = needed(sources, &holders);
    for (file, (parent, name)) in modules(sources) {
        if needed.contains(&file) || !file.ends_with("_tests.rs") {
            continue;
        }
        if let Some(source) = of.sources.get_mut(&parent) {
            *source = without(source, &name);
        }
    }
    of
}

/// `source` without the module `name`, declared on a line of its own: the lines keep their numbers.
fn without(source: &str, name: &str) -> String {
    let lines = source.split_inclusive('\n').map(|line| {
        if module(line.trim()) == Some(name) {
            format!("{OFF} {line}")
        } else {
            line.to_string()
        }
    });
    lines.collect()
}

/// The engine's sources among `files`.
fn engine(root: &Path, files: &BTreeSet<String>) -> Result<BTreeMap<String, String>, String> {
    let ours = files.iter().filter(|f| stem(f).is_some());
    ours.map(|f| {
        let text = std::fs::read_to_string(root.join(f)).map_err(|e| format!("{f}: {e}"))?;
        Ok((f.clone(), text))
    })
    .collect()
}

/// Makes `tree` the copy of `files`, with the engine's sources as `chosen`.
fn write(root: &Path, tree: &Path, files: &BTreeSet<String>, chosen: &Chosen) -> Result<(), String> {
    for name in files {
        let said = |e: std::io::Error| format!("{name}: {e}");
        let to = tree.join(name);
        match chosen.sources.get(name) {
            Some(text) => put(&to, text.as_bytes()),
            None => std::fs::read(root.join(name)).and_then(|bytes| put(&to, &bytes)),
        }
        .map_err(said)?;
    }
    prune(tree, tree, files).map_err(|e| format!("{}: {e}", tree.display()))
}

fn command(tree: &Path, target: &Path, memory: Option<&str>) -> Command {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut c = match memory {
        Some(size) => {
            let mut c = Command::new("systemd-run");
            c.args(["--user", "--scope", "--quiet", "--collect", "-p"])
                .arg(format!("MemoryMax={size}"))
                // (without it the build goes on in the swap, for hours)
                .args(["-p", "MemorySwapMax=0", "--"])
                .arg(cargo);
            c
        }
        None => Command::new(cargo),
    };
    c.args(["test", "-p", "bicraft-engine", "--lib"])
        // the build is what takes long here, not the few tests
        .args(["--config", "profile.dev.package.bicraft-engine.opt-level=0"])
        // in small parts: less is held at once
        .args(["--config", "profile.dev.package.bicraft-engine.codegen-units=64"])
        // (a test that fails still says its file and line)
        .args(["--config", "profile.dev.debug=false"])
        .current_dir(tree)
        .env("CARGO_TARGET_DIR", target);
    // what an incremental build keeps is read back by the next one, which then held more than a whole build
    c.env("CARGO_INCREMENTAL", "0");
    // the tests left out are what used many of the imports
    c.env("CARGO_BUILD_WARNINGS", "allow");
    crate::ci::test_env(&mut c);
    c
}

/// What to say of a run that failed. What the limit stops ends by a signal, without a code; a test that fails has one.
fn failure(status: &str, code: Option<i32>, memory: Option<&str>) -> String {
    match memory {
        Some(size) if code.is_none() => format!(
            "engine-test: stopped ({status}), most likely at the limit of {size}: no result. Fewer compilers at once \
             take less memory (CARGO_BUILD_JOBS=2, or 1)"
        ),
        _ => format!("engine-test: {status}"),
    }
}

/// The copy and its build, in the folder `own`, for this run alone until the file is closed; another run is waited for.
fn turn(own: &Path) -> Result<File, String> {
    let path = own.join("lock");
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(own).map_err(said)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(said)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            eprintln!("engine-test: waiting for another run in {}", own.display());
            file.lock().map_err(said)?;
        }
        Err(TryLockError::Error(e)) => return Err(said(e)),
    }
    Ok(file)
}

/// How many tests passed and how many were ignored, when `line` is the one a test binary ends by.
fn counted(line: &str) -> Option<(u64, u64)> {
    let counts = line.trim().strip_prefix("test result: ok. ")?;
    let of = |what: &str| {
        let count = counts.split(';').find_map(|c| c.trim().strip_suffix(what));
        count.and_then(|n| n.trim().parse().ok()).unwrap_or(0)
    };
    Some((of(" passed"), of(" ignored")))
}

/// Runs the tests, shows what they write, and gives how many passed and how many were ignored.
fn run(mut command: Command, memory: Option<&str>) -> Result<(u64, u64), String> {
    let said = |e: std::io::Error| format!("engine-test: cannot run the tests: {e}");
    let mut child = command.stdout(Stdio::piped()).spawn().map_err(said)?;
    let (mut passed, mut ignored) = (0, 0);
    if let Some(out) = child.stdout.take() {
        let mut out = std::io::BufReader::new(out);
        let mut line = Vec::new();
        while out.read_until(b'\n', &mut line).map_err(said)? > 0 {
            // (a closed terminal does not stop the tests)
            let _ = std::io::stdout().write_all(&line);
            if let Some((p, i)) = counted(&String::from_utf8_lossy(&line)) {
                passed += p;
                ignored += i;
            }
            line.clear();
        }
    }
    let status = child.wait().map_err(said)?;
    if status.success() {
        Ok((passed, ignored))
    } else {
        Err(failure(&status.to_string(), status.code(), memory))
    }
}

/// What to say once the tests ended well. That none ran is no success.
fn ending(passed: u64, ignored: u64, left_out: usize) -> Result<String, String> {
    if passed == 0 {
        return Err(format!(
            "engine-test: nothing ran: {ignored} of the tests chosen are ignored (`#[ignore]`), any other is for \
             another system"
        ));
    }
    let ignored = match ignored {
        0 => String::new(),
        n => format!(", {n} ignored"),
    };
    Ok(format!(
        "engine-test: {passed} passed{ignored}; {left_out} tests were left out: `cargo xtask ci` runs them all"
    ))
}

/// The files of the engine among `changed` that have no unit test: neither in them, nor in the files [`tests_of`] takes
/// for them. One removed is not named.
fn untested(root: &Path, changed: &[String], sources: &BTreeMap<String, String>) -> Vec<String> {
    let tested: BTreeSet<&str> = sources
        .iter()
        .filter(|(_, source)| source.lines().any(|l| l.trim() == "#[test]"))
        .filter_map(|(path, _)| stem(path))
        .collect();
    let has = |path: &String| {
        let of = tests_of(root, std::slice::from_ref(path));
        of.iter().any(|s| tested.contains(s.as_str()))
    };
    changed
        .iter()
        .filter(|path| path.starts_with(ENGINE) && root.join(path).is_file() && !has(path))
        .cloned()
        .collect()
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let o = options(args)?;
    if o.memory.is_some() && !cfg!(target_os = "linux") {
        return Err("engine-test: --memory needs Linux, with systemd".into());
    }
    let root = crate::root();
    let metadata = crate::metadata()?;
    let target = metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .ok_or("cargo metadata: no target_directory")?;
    let own = target.join("engine-test");
    // held until the tests end; the sources are read once it is this run's turn
    let _turn = if o.list { None } else { Some(turn(&own)?) };

    let mut wanted = Wanted {
        filters: o.filters,
        ..Wanted::default()
    };
    let changed = if o.changed {
        crate::first::changed_files(None)
            .ok_or("engine-test: git does not say what changed since main; name the tests")?
    } else {
        Vec::new()
    };
    wanted.files = tests_of(&root, &changed);
    let files = sources(&root)?;
    let engine = engine(&root, &files)?;
    let untested: String = untested(&root, &changed, &engine)
        .iter()
        .map(|f| format!("engine-test: changed, without a unit test: {f}\n"))
        .collect();
    print!("{untested}");

    let chosen = choose(&engine, &wanted);
    let (kept, left_out) = (&chosen.kept, chosen.left_out);
    if kept.is_empty() {
        return Err(format!(
            "engine-test: none of the {left_out} tests in {ENGINE} is of {}. The tests of crates/engine/tests are in \
             the package bicraft-engine-tests",
            if wanted.filters.is_empty() {
                "a file that changed".to_string()
            } else {
                format!("`{}`", wanted.filters.join("`, `"))
            }
        ));
    }
    let of: BTreeSet<&str> = kept.iter().map(|(f, _)| f.as_str()).collect();
    if o.list {
        for (file, test) in kept {
            println!("{file}: {test}");
        }
    }
    println!(
        "engine-test: {} of the engine's {} unit tests, in {} file(s)",
        kept.len(),
        kept.len() + left_out,
        of.len()
    );
    if o.list {
        return Ok(());
    }
    let tree = own.join("tree");
    write(&root, &tree, &files, &chosen)?;
    let command = command(&tree, &own.join("build"), o.memory.as_deref());
    let (passed, ignored) = run(command, o.memory.as_deref())?;
    // (said again: the build has written much since)
    print!("{untested}");
    println!("{}", ending(passed, ignored, left_out)?);
    Ok(())
}

#[cfg(test)]
#[path = "engine_test_tests.rs"]
mod tests;
