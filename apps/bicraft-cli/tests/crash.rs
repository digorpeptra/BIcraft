//! Nothing is lost when the program is killed: `bicraft-cli mcp` and `bicraft-cli serve` edit, save
//! and refresh a project and a PBIX in a loop and are killed at a random moment. Afterwards the
//! file opens and is one whole save, the edits answered before the kill are in it or offered back,
//! and nothing temporary is left.
//!
//! A few rounds of each run with the other tests; `BICRAFT_CRASH_ROUNDS=200` runs more, and
//! `BICRAFT_CRASH_SEED=N` starts from the seed a failure printed.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use bicraft_engine::{RecoveryConfig, Session};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn number(var: &str, default: u64) -> u64 {
    bicraft_env::var(var)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// xorshift: the same delays for the same seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Edits that touch the model's files, the report's, and the names of both.
fn edits(from: u64, to: u64) -> Vec<(String, Value)> {
    let e = |id: &str, p: Value| (id.to_string(), p);
    vec![
        e(
            "table.rename",
            json!({"name": format!("B{from}"), "new_name": format!("B{to}")}),
        ),
        e(
            "measure.set",
            json!({"table": "A", "name": "Stamp", "expression": to.to_string()}),
        ),
        e("page.add", json!({"display_name": format!("P{to}")})),
        e("page.remove", json!({"page": format!("P{from}")})),
    ]
}

/// The save the open file holds: every part of it must be of the same one.
fn stamp(s: &Session) -> u64 {
    let m = s
        .model
        .as_ref()
        .unwrap_or_else(|| panic!("no model: {:?}", s.model_error));
    let r = s
        .report
        .as_ref()
        .unwrap_or_else(|| panic!("no report: {:?}", s.report_error));
    let tables: Vec<&str> = m.tables.iter().filter_map(|t| t.name.strip_prefix('B')).collect();
    let pages: Vec<&str> = r
        .pages
        .iter()
        .filter_map(|p| p.display_name.strip_prefix('P'))
        .collect();
    let measure = &m.tables.iter().find(|t| t.name == "A").unwrap().measures[0].expression;
    assert_eq!((tables.len(), pages.len()), (1, 1), "{tables:?} {pages:?}");
    assert!(
        tables[0] == measure && pages[0] == measure,
        "{tables:?} {pages:?} {measure}"
    );
    measure.parse().unwrap()
}

/// `dir/Shop.pbip` or `dir/Shop.pbix` at stamp 0.
fn start(dir: &Path, ext: &str) -> PathBuf {
    let mut s = Session::new();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("made"), "name": "Shop"}),
    );
    for t in ["A", "B0"] {
        run(
            &mut s,
            "table.import",
            json!({"name": t, "csv": "K,V\na,1\nb,2\n"}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "A", "name": "Stamp", "expression": "0"}),
    );
    // the blank page's name would read as a stamp
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(&mut s, "page.add", json!({"display_name": "P0"}));
    run(&mut s, "page.remove", json!({"page": first}));
    let path = dir.join(format!("work/Shop.{ext}"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "file.save_as", json!({"path": path}));
    assert_eq!(stamp(&s), 0);
    path
}

/// A running program that takes commands; `None` once it is gone.
trait Host {
    fn call(&mut self, tool: &str, args: Value) -> Option<Value>;
}

fn program() -> Command {
    let exe =
        bicraft_env::var("BICRAFT_CRASH_CLI").unwrap_or_else(|_| env!("CARGO_BIN_EXE_bicraft-cli").into());
    Command::new(exe)
}

struct Stdio1 {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Host for Stdio1 {
    fn call(&mut self, tool: &str, args: Value) -> Option<Value> {
        let m = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}});
        writeln!(self.stdin, "{m}").ok()?;
        let mut line = String::new();
        self.stdout.read_line(&mut line).ok()?;
        serde_json::from_str::<Value>(&line)
            .ok()
            .map(|v| v["result"].clone())
    }
}

fn mcp() -> (Kill, Stdio1) {
    mcp_with(None)
}

/// `temp`: the temporary folder the program has for its own, as in a container.
fn mcp_with(temp: Option<&Path>) -> (Kill, Stdio1) {
    let mut c = program()
        .envs(temp.map(|t| ("TMPDIR", t)))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut h = Stdio1 {
        stdin: c.stdin.take().unwrap(),
        stdout: BufReader::new(c.stdout.take().unwrap()),
    };
    writeln!(
        h.stdin,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
               "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}})
    )
    .unwrap();
    h.stdout.read_line(&mut String::new()).unwrap();
    writeln!(
        h.stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    )
    .unwrap();
    (Kill(c), h)
}

struct Http(String);

impl Host for Http {
    fn call(&mut self, tool: &str, args: Value) -> Option<Value> {
        let version = bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args,
            "_meta": {"io.modelcontextprotocol/protocolVersion": version,
                      "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string();
        let mut s = TcpStream::connect(&self.0).ok()?;
        write!(
            s,
            "POST /w/work/mcp HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\
             Accept: application/json\r\nMCP-Protocol-Version: {version}\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: {tool}\r\nContent-Length: {}\r\n\r\n{body}",
            self.0,
            body.len()
        )
        .ok()?;
        let mut raw = String::new();
        s.read_to_string(&mut raw).ok()?;
        let (_, body) = raw.split_once("\r\n\r\n")?;
        serde_json::from_str::<Value>(body)
            .ok()
            .map(|v| v["result"].clone())
    }
}

fn serve(root: &Path) -> (Kill, Http) {
    let mut c = program()
        .args(["serve", "--listen", "127.0.0.1:0", "--recovery-dir"])
        .arg(root.join("recovery"))
        .arg("--root")
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(c.stderr.take().unwrap());
    let c = Kill(c);
    loop {
        let mut line = String::new();
        assert!(err.read_line(&mut line).unwrap() > 0, "the server did not start");
        if let Some((_, rest)) = line.split_once("http://") {
            let addr = rest.split('/').next().unwrap().trim().to_string();
            // read to its end, so the server never writes to a closed pipe
            std::thread::spawn(move || std::io::copy(&mut err, &mut std::io::sink()));
            return (c, Http(addr));
        }
    }
}

/// What was answered before the kill.
#[derive(Default, Debug)]
struct Answered {
    edited: u64,
    saved: u64,
}

/// Opens, then edits, saves and refreshes until the program is gone.
fn work(h: &mut dyn Host, path: &str, from: u64) -> Answered {
    let mut a = Answered {
        edited: from,
        saved: from,
    };
    let command = |h: &mut dyn Host, id: &str, p: Value| -> Option<()> {
        let r = h.call("run_command", json!({"command": id, "params": p}))?;
        assert_eq!(r["isError"], false, "{id}: {r}");
        Some(())
    };
    let mut go = || -> Option<()> {
        command(h, "file.open", json!({"path": path}))?;
        for k in from + 1.. {
            // P<n> is a display name: the delete names the page by it
            let steps: Vec<Value> = edits(k - 1, k)
                .into_iter()
                .map(|(command, params)| json!({"command": command, "params": params}))
                .collect();
            let r = h.call("batch", json!({"commands": steps, "atomic": true}))?;
            assert_eq!(r["isError"], false, "batch: {r}");
            a.edited = k;
            if k % 2 == 0 {
                command(h, "file.save", json!({}))?;
                a.saved = k;
            }
            if k % 4 == 0 {
                command(h, "model.refresh", json!({}))?;
            }
        }
        None
    };
    go();
    a
}

/// Everything under `dir` whose name says it is temporary, but what the next server removes (`lastopen.rs`).
fn left(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == ".workspace-open" {
            continue;
        }
        if name.contains("bicraft-tmp") || name.contains("bicraft-save") || name.ends_with(".tmp") {
            out.push(e.path());
        } else if e.path().is_dir() {
            out.extend(left(&e.path()));
        }
    }
    out
}

/// Waits until no journal is locked: Windows frees the locks of a killed process a moment after
/// its end.
fn wait_unlocked(dir: &Path) {
    let since = Instant::now();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().extension().is_none_or(|x| x != "jsonl") {
            continue;
        }
        while std::fs::File::open(e.path()).is_ok_and(|f| f.try_lock().is_err()) {
            assert!(
                since.elapsed() < Duration::from_secs(20),
                "{} is locked",
                e.path().display()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn rounds(name: &str, ext: &str, server: bool) {
    let seed = number(
        "BICRAFT_CRASH_SEED",
        0x9e37_79b9_7f4a_7c15 ^ u64::from(std::process::id()),
    );
    let mut rng = Rng(seed.max(1));
    let dir = TempDir::new(name);
    let path = start(&dir, ext);
    let mut at = 0;
    let (mut saves, mut recovered) = (0, 0);
    for round in 0..number("BICRAFT_CRASH_ROUNDS", 8) {
        let ctx = format!("{name}: seed {seed}, round {round}");
        let (child, mut host): (Kill, Box<dyn Host>) = if server {
            let (c, h) = serve(&dir);
            (c, Box::new(h))
        } else {
            let (c, h) = mcp();
            (c, Box::new(h))
        };
        let shown = if server {
            format!("Shop.{ext}")
        } else {
            path.display().to_string()
        };
        let wait = Duration::from_micros(rng.below(400_000));
        let killer = std::thread::spawn(move || {
            std::thread::sleep(wait);
            drop(child);
        });
        let done = work(host.as_mut(), &shown, at);
        killer.join().unwrap();
        wait_unlocked(&dir.join("recovery/work"));

        let mut s = Session::new();
        let cfg = server.then(|| RecoveryConfig::new(dir.join("recovery/work")));
        s.set_recovery(cfg.clone());
        run(&mut s, "file.open", json!({"path": path}));
        let on_disk = stamp(&s);
        assert!(on_disk >= done.saved, "{ctx}: {done:?}, the file is at {on_disk}");
        assert_eq!(left(&dir), Vec::<PathBuf>::new(), "{ctx}");
        saves += u64::from(on_disk > at);
        if server {
            let list = run(&mut s, "recovery.list", json!({}));
            let offers = list["offers"].as_array().unwrap();
            assert!(offers.len() <= 1, "{ctx}: {list}");
            if let Some(o) = offers.first() {
                assert_eq!(o["recoverable"], true, "{ctx}: {o}");
                let r = run(&mut s, "recovery.apply", json!({}));
                assert_eq!(r["complete"], true, "{ctx}: {r}");
                recovered += 1;
            }
            assert!(
                stamp(&s) >= done.edited,
                "{ctx}: {done:?}, recovered {}: {list}",
                stamp(&s)
            );
            if s.dirty || s.report_dirty {
                run(&mut s, "file.save", json!({}));
            }
            let kept: Vec<_> = std::fs::read_dir(dir.join("recovery/work"))
                .into_iter()
                .flatten()
                .flatten()
                // a journal cut before its first line goes a minute later
                .filter(|e| e.metadata().is_ok_and(|m| m.len() > 0))
                .map(|e| e.path())
                .collect();
            assert!(kept.is_empty(), "{ctx}: {kept:?}");
        }
        at = stamp(&s);
    }
    eprintln!(
        "{name}: seed {seed}, {saves} rounds moved the file on, {recovered} recovered edits, stamp {at}"
    );
}

#[test]
fn a_killed_mcp_server_leaves_a_whole_project() {
    rounds("crash-mcp-pbip", "pbip", false);
}

#[test]
fn a_killed_mcp_server_leaves_a_whole_pbix() {
    rounds("crash-mcp-pbix", "pbix", false);
}

#[test]
fn a_killed_server_leaves_a_whole_project_and_every_edit() {
    rounds("crash-serve-pbip", "pbip", true);
}

#[test]
fn a_killed_server_leaves_a_whole_pbix_and_every_edit() {
    rounds("crash-serve-pbix", "pbix", true);
}

/// Two programs save the same file: each save is whole, and the one that comes second is told.
#[test]
fn two_programs_saving_one_project_never_lose_a_save() {
    // on Unix, each in a container of its own too: they share no lock, only the folder
    let apart: &[bool] = if cfg!(unix) { &[false, true] } else { &[false] };
    for (ext, apart) in ["pbip", "pbix"]
        .iter()
        .flat_map(|e| apart.iter().map(move |a| (*e, *a)))
    {
        let dir = TempDir::new("crash-two");
        let path = start(&dir, ext);
        let shown = path.display().to_string();
        let rounds = number("BICRAFT_CRASH_ROUNDS", 8).min(60);
        let one = |who: u64| {
            let temp = dir.join(format!("temp{who}"));
            std::fs::create_dir_all(&temp).unwrap();
            let (_child, mut h) = mcp_with(apart.then_some(&temp));
            let (mut saved, mut refused) = (0u64, 0u64);
            for _ in 0..rounds {
                let r = h
                    .call(
                        "run_command",
                        json!({"command": "file.open", "params": {"path": shown}}),
                    )
                    .unwrap();
                assert_eq!(r["isError"], false, "{who}: {r}");
                let r = h
                    .call("run_command", json!({"command": "model.summary", "params": {}}))
                    .unwrap();
                let tables = r["structuredContent"]["tables"].as_array().unwrap();
                let at: u64 = tables
                    .iter()
                    .find_map(|t| t["name"].as_str().unwrap().strip_prefix('B'))
                    .unwrap()
                    .parse()
                    .unwrap();
                for (command, params) in edits(at, at + 1) {
                    let r = h
                        .call("run_command", json!({"command": command, "params": params}))
                        .unwrap();
                    assert_eq!(r["isError"], false, "{who}: {r}");
                }
                let r = h
                    .call("run_command", json!({"command": "file.save", "params": {}}))
                    .unwrap();
                if r["isError"] == false {
                    saved += 1;
                } else {
                    let text = r.to_string();
                    assert!(text.contains("changed on the disk"), "{who}: {text}");
                    refused += 1;
                }
            }
            (saved, refused)
        };
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| one(1));
            let b = s.spawn(|| one(2));
            (a.join().unwrap(), b.join().unwrap())
        });
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        // each save answered is one step: none was written over
        assert_eq!(stamp(&s), a.0 + b.0, "{ext}, apart {apart}: {a:?} {b:?}");
        assert!(left(&dir).is_empty());
        eprintln!("{ext}, apart {apart}: (saved, refused) {a:?} {b:?}");
    }
}

/// Two agents add to one file all day: each brings in what the other saved and saves again, and every
/// measure either was told is saved is in the file at the end.
#[test]
fn two_programs_taking_each_others_changes_end_with_all_of_them() {
    for ext in ["pbip", "pbix"] {
        let dir = TempDir::new("crash-take");
        let path = start(&dir, ext);
        let rounds = number("BICRAFT_CRASH_ROUNDS", 8).min(60);
        let one = |who: &str| {
            let (_child, mut h) = mcp();
            let mut call = |command: &str, params: Value| {
                let params = json!({"command": command, "params": params});
                h.call("run_command", params).unwrap()
            };
            let r = call("file.open", json!({"path": path}));
            assert_eq!(r["isError"], false, "{who}: {r}");
            let mut taken = 0u64;
            for i in 0..rounds {
                let name = format!("{who}{i}");
                let r = call(
                    "measure.add",
                    json!({"table": "A", "name": name, "expression": "1"}),
                );
                assert_eq!(r["isError"], false, "{who}: {r}");
                for tries in 0.. {
                    let r = call("file.save", json!({}));
                    if r["isError"] == false {
                        break;
                    }
                    assert!(r.to_string().contains("file.take_changes"), "{who}: {r}");
                    assert!(tries < 200, "{who}: never saved");
                    let r = call("file.take_changes", json!({}));
                    assert_eq!(r["isError"], false, "{who}: {r}");
                    taken += 1;
                }
            }
            taken
        };
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| one("First"));
            let b = s.spawn(|| one("Second"));
            (a.join().unwrap(), b.join().unwrap())
        });
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        let measures = s.model.iter().flat_map(|m| &m.tables).flat_map(|t| &t.measures);
        let names: Vec<&str> = measures.map(|m| m.name.as_str()).collect();
        for who in ["First", "Second"] {
            for i in 0..rounds {
                let name = format!("{who}{i}");
                assert!(names.contains(&name.as_str()), "{ext}: {name} is lost: {names:?}");
            }
        }
        assert!(left(&dir).is_empty());
        eprintln!("{ext}: changes taken {a} and {b} times");
    }
}

/// `BICRAFT_SMALL_DISK` names an empty folder on a small file system of its own (`mount -t tmpfs
/// -o size=24m tmpfs DIR`): it is filled up to a few KiB, then edits, a refresh and saves are tried.
#[test]
fn a_full_disk_leaves_the_old_file_and_keeps_the_edits() {
    let Ok(disk) = bicraft_env::var("BICRAFT_SMALL_DISK") else {
        eprintln!("skipped: BICRAFT_SMALL_DISK is not set");
        return;
    };
    let disk = Path::new(&disk);
    for ext in ["pbip", "pbix"] {
        let dir = disk.join(ext);
        std::fs::create_dir_all(&dir).unwrap();
        let path = start(&dir, ext);
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": path}));
            s
        };
        let (mut at, mut full, mut fitted) = (0, 0, 0);
        for kib in (0..200).step_by(4) {
            let filler = disk.join("filler");
            let mut f = std::fs::File::create(&filler).unwrap();
            while f.write_all(&[0; 4096]).is_ok() {}
            let len = f.metadata().unwrap().len();
            f.set_len(len.saturating_sub(kib * 1024)).unwrap();
            drop(f);

            let mut s = open();
            assert_eq!(stamp(&s), at, "{ext} {kib} KiB");
            for (id, p) in edits(at, at + 1) {
                run(&mut s, &id, p);
            }
            let said = |e: &str| assert!(e.contains("the disk is full"), "{ext} {kib} KiB: {e}");
            let saved = s.execute("file.save", &json!({}));
            match &saved {
                Ok(_) => {
                    at += 1;
                    fitted += 1;
                    if let Err(e) = s.execute("model.refresh", &json!({})) {
                        said(&e);
                    }
                }
                Err(e) => {
                    said(e);
                    assert!(e.contains("nothing was saved"), "{e}");
                    full += 1;
                }
            }
            assert_eq!(left(&dir), Vec::<PathBuf>::new(), "{ext} {kib} KiB");
            // the file on the disk is a whole one, and is still one with room again
            let mut other = Session::new();
            run(&mut other, "file.open", json!({"path": path}));
            assert_eq!(stamp(&other), at);
            std::fs::remove_file(&filler).unwrap();
            if saved.is_err() {
                // one more edit, now that there is room: all of them are recoverable
                run(
                    &mut s,
                    "measure.add",
                    json!({"table": "A", "name": "More", "expression": "1"}),
                );
                drop(s);
                let mut s = open();
                run(&mut s, "recovery.apply", json!({}));
                assert_eq!(stamp(&s), at + 1, "{ext} {kib} KiB");
                run(&mut s, "measure.remove", json!({"name": "More"}));
                run(&mut s, "file.save", json!({}));
                at += 1;
            }
        }
        eprintln!("{ext}: {full} saves met a full disk, {fitted} fitted");
        assert!(full > 0 && fitted > 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// A folder that becomes read-only (not tried as root, whom no folder refuses).
#[cfg(unix)]
#[test]
fn a_read_only_folder_refuses_the_save_and_loses_nothing() {
    use std::os::unix::fs::PermissionsExt as _;
    for ext in ["pbip", "pbix"] {
        let dir = TempDir::new("crash-readonly");
        let path = start(&dir, ext);
        let work = path.parent().unwrap();
        let mode = |m: u32| {
            fn all(d: &Path, m: u32) {
                for e in std::fs::read_dir(d).unwrap().flatten() {
                    if e.path().is_dir() {
                        all(&e.path(), m);
                    }
                }
                std::fs::set_permissions(d, std::fs::Permissions::from_mode(m)).unwrap();
            }
            all(work, m);
        };
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        for (id, p) in edits(0, 1) {
            run(&mut s, &id, p);
        }
        mode(0o555);
        if std::fs::write(work.join("probe"), "").is_ok() {
            eprintln!("skipped: this user writes to a read-only folder");
            mode(0o755);
            return;
        }
        let e = s.execute("file.save", &json!({})).unwrap_err();
        assert!(e.contains("read-only") && e.contains("nothing was saved"), "{e}");
        let mut other = Session::new();
        run(&mut other, "file.open", json!({"path": path}));
        assert_eq!(stamp(&other), 0);
        mode(0o755);
        run(&mut s, "file.save", json!({}));
        run(&mut other, "file.open", json!({"path": path}));
        assert_eq!(stamp(&other), 1);
    }
}

/// Every way in says what became of a save that was cut short: it is said once.
#[test]
fn an_interrupted_save_is_said_by_whichever_command_meets_it() {
    let dir = TempDir::new("cli-said");
    let path = start(&dir, "pbip");
    let folder = path.parent().unwrap();
    let shown = |p: &Path| p.display().to_string();
    let open = json!({"path": folder}).to_string();
    let copy = json!({"path": path, "out": dir.join("copy/Copy.pbip")}).to_string();
    let both = json!({"a": path, "b": path}).to_string();
    for (what, args) in [
        (
            "the folder opened",
            vec!["run".into(), "--cmd".into(), format!("file.open={open}")],
        ),
        (
            "a run on the project",
            vec!["run".into(), "--open".into(), shown(&path)],
        ),
        (
            "a comparison by command",
            vec!["run".into(), "--cmd".into(), format!("file.diff={both}")],
        ),
        (
            "a redacted copy",
            vec!["run".into(), "--cmd".into(), format!("file.redact={copy}")],
        ),
        ("a comparison", vec!["diff".into(), shown(&path), shown(&path)]),
        (
            "a merge",
            vec!["merge".into(), shown(&path), shown(&path), shown(&path)],
        ),
    ] {
        let staging = folder.join(".bicraft-save");
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("new-0"), "half").unwrap();
        let out = program().args(&args).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && said.contains("was interrupted"),
            "{what}: {said}"
        );
        assert!(!staging.exists());
    }
}
