//! What one caller may take of a server: the disk of its workspace and the time of its commands.
//! Each attack is run without its limit too, to see it succeed, and with an honest user beside it.

use std::sync::Mutex;

use bicraft_mcp::http::LogSink;

use super::*;

const MB: usize = 1 << 20;

/// Runs `test` again in a process of its own, where the files and expressions of the other attacks
/// take none of the memory; false there.
fn elsewhere(test: &str) -> bool {
    const ALONE: &str = "ATTACK_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return false;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("limits::{test}"), "--nocapture"])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
    true
}

/// What the files of workspace `a` take, and its recovery journals.
fn held(f: &Fixture, recovery: Option<&TempDir>) -> usize {
    let own = f.dir.path().join("a").display().to_string();
    let journals = recovery.map_or(0, |r| {
        std::fs::read_dir(r.path().join("a"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.metadata().map_or(0, |m| m.len()))
            .sum()
    });
    let files: u64 = everything(f)
        .iter()
        .filter(|(p, _)| p.starts_with(&own))
        .map(|(_, n)| n)
        .sum();
    usize::try_from(files + journals).unwrap()
}

fn with_quota(name: &str, quota: Option<usize>, recovery: Option<&TempDir>) -> (Fixture, Arc<Mutex<String>>) {
    let log = Arc::new(Mutex::new(String::new()));
    let sink = Arc::clone(&log);
    let f = fixture(
        name,
        HttpConfig {
            workspace_quota: quota.map(|q| q as u64),
            recovery_dir: recovery.map(|r| r.path().to_path_buf()),
            log_sink: Some(LogSink(Arc::new(move |l: &str| sink.lock().unwrap().push_str(l)))),
            ..HttpConfig::default()
        },
    );
    (f, log)
}

fn try_run(addr: SocketAddr, command: &str, params: Value) -> Value {
    call(
        addr,
        "",
        "run_command",
        json!({"command": command, "params": params}),
    )
}

/// Everything that writes into a workspace, over and over: uploads, archives that swell, exports,
/// copies, and edits left for recovery. Without a quota it goes on; with one it stops there.
#[test]
fn a_workspace_does_not_fill_the_disk() {
    if elsewhere("a_workspace_does_not_fill_the_disk") {
        return;
    }
    let quota = 4 * MB;
    let fill = |name: &str, limit: Option<usize>| {
        let recovery = TempDir::new(&format!("{name}-recovery"));
        let (f, log) = with_quota(name, limit, Some(&recovery));
        let a = f.addr;
        let noise: Vec<u8> = (0..MB as u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        run(a, "", "project.new", json!({"dir": "own", "name": "Own"}));
        let mut refused = Vec::new();
        let note = |what: &str, r: Response, refused: &mut Vec<String>| {
            if r.status == 507 {
                assert!(r.text().contains("--workspace-quota"), "{what}: {}", r.text());
                refused.push(what.to_string());
            } else {
                assert_eq!(r.status, 201, "{what}: {}", r.text());
            }
        };
        // more than fits in one upload is refused by its length, before a byte of it is read
        let head = format!(
            "PUT /w/a/files/whole.bin HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            64 * MB
        );
        if limit.is_some() {
            note("a large upload", send(a, head.as_bytes()), &mut refused);
        }
        // (a pattern, as zeros would be refused for their ratio)
        let swells: Vec<u8> = (0..3 * MB).map(|i| (i / 5 % 251) as u8).collect();
        let zip = zip_of(&[("big/a.txt", &swells[..]), ("big/b.txt", &swells[..])]);
        assert!(zip.len() < MB);
        let zipped = request(
            a,
            "POST",
            "/w/a/files/z",
            "Content-Type: application/zip\r\n",
            &zip,
        );
        note("an archive", zipped, &mut refused);
        for i in 0..6 {
            let r = request(a, "PUT", &format!("/w/a/files/f{i}.bin"), "", &noise);
            note("uploads", r, &mut refused);
        }
        // then what is left, in smaller and smaller pieces
        for n in [64 << 10, 4 << 10] {
            for i in 0..16 {
                let r = request(a, "PUT", &format!("/w/a/files/s{n}-{i}"), "", &noise[..n]);
                note("small uploads", r, &mut refused);
            }
        }
        // the open file can always be saved: that lets nothing else into its folders
        for i in 0..3 {
            run(a, "", "file.open", json!({"path": "own/Own.pbip"}));
            for (what, id, p) in [
                (
                    "an export into the open project",
                    "report.export_pdf",
                    json!({"out": format!("own/Own.SemanticModel/x{i}.pdf")}),
                ),
                (
                    "an export",
                    "report.export_pdf",
                    json!({"out": format!("x{i}.pdf")}),
                ),
                ("a copy", "file.save_as", json!({"path": format!("copy{i}.bim")})),
                (
                    "a new project",
                    "project.new",
                    json!({"dir": format!("p{i}"), "name": "P"}),
                ),
            ] {
                let r = try_run(a, id, p);
                if r["isError"] == true {
                    assert!(r.to_string().contains("--workspace-quota"), "{what}: {r}");
                    refused.push(what.to_string());
                }
            }
        }
        // an edit of a megabyte on each of several files, never saved
        for i in 0..3 {
            let _ = try_run(a, "file.open", json!({"path": "model.bim"}));
            let e = format!("\"{i}{}\"", "x".repeat(2 * MB));
            let _ = try_run(
                a,
                "measure.add",
                json!({"table": "Sales", "name": format!("L{i}"), "expression": e}),
            );
        }
        let held = held(&f, Some(&recovery));
        // nothing is left of what was refused
        let left = f.dir.path().join("a/.bicraft-tmp");
        assert_eq!(std::fs::read_dir(left).map_or(0, Iterator::count), 0);
        let log = log.lock().unwrap().clone();
        (held, refused, log)
    };
    let (free, refused, _) = fill("quota-none", None);
    assert!(free > 3 * quota, "{free}");
    assert!(refused.is_empty(), "{refused:?}");
    let (kept, refused, log) = fill("quota-attack", Some(quota));
    assert!(kept <= quota + 64 * 1024, "{kept} of {quota}: {refused:?}");
    for what in [
        "a large upload",
        "an archive",
        "uploads",
        "an export into the open project",
        "an export",
        "a copy",
        "a new project",
    ] {
        assert!(refused.iter().any(|r| r == what), "{what}: {refused:?}");
    }
    assert_eq!(log.matches("storage is full").count(), 1, "{log}");
}

/// The honest user's side of the quota: told before it is full, able to save the open file whatever
/// happens, to put a new version of a large file in place, and to go on once something is deleted.
#[test]
fn a_full_workspace_still_saves() {
    if elsewhere("a_full_workspace_still_saves") {
        return;
    }
    let (f, _) = with_quota("quota-honest", Some(4 * MB), None);
    let a = f.addr;
    run(a, "", "file.open", json!({"path": "model.bim"}));
    let put = |name: &str, n: usize, headers: &str| {
        request(a, "PUT", &format!("/w/a/files/{name}"), headers, &vec![b'x'; n])
    };
    let r = put("one.bin", 2 * MB, "").json();
    assert!(r.get("warning").is_none(), "{r}");
    let r = put("two.bin", MB * 3 / 2, "").json();
    assert!(r["warning"].as_str().unwrap().contains("nearly full"), "{r}");
    // a new version of a file takes the room of the old one
    let r = put("one.bin", 2 * MB, "Overwrite: T\r\n");
    assert_eq!(r.status, 200, "{}", r.text());
    // the open file grows past the quota
    run(
        a,
        "",
        "measure.add",
        json!({"table": "Sales", "name": "Long", "expression": format!("\"{}\"", "x".repeat(MB))}),
    );
    let r = run(a, "", "file.save", json!({}));
    assert!(r["warnings"].to_string().contains("storage is full"), "{r}");
    let saved = std::fs::read_to_string(f.dir.path().join("a/model.bim")).unwrap();
    assert!(saved.contains(&"x".repeat(MB)), "cut: {} bytes", saved.len());
    assert_eq!(put("three.bin", 10, "").status, 507);
    run(
        a,
        "",
        "measure.add",
        json!({"table": "Sales", "name": "Again", "expression": "1"}),
    );
    run(a, "", "file.save", json!({}));
    let list = request(a, "GET", "/w/a/files/", "", b"").json();
    assert!(
        list["storage"]["used"].as_u64() > list["storage"]["quota"].as_u64(),
        "{list}"
    );
    assert_eq!(request(a, "DELETE", "/w/a/files/two.bin", "", b"").status, 204);
    assert_eq!(put("three.bin", 10, "").status, 201);
}

/// A model whose every visual, measure and rule asks for more time than the server gives.
fn endless(a: SocketAddr) {
    let slow = |n: usize| {
        format!(
            "SUMX(GENERATESERIES(1, 100000), VAR a = [Value] RETURN SUMX(GENERATESERIES(1, 100000), MOD(a * [Value], 7) + {n}))"
        )
    };
    run(a, "", "project.new", json!({"dir": "p", "name": "Slow"}));
    let big = "let s = List.Generate(() => 0, each _ < 1000000000, each _ + 1) in #table({\"K\"}, {{List.Count(s)}})";
    run(a, "", "table.import", json!({"name": "T", "csv": "K\n1\n2\n3\n"}));
    run(
        a,
        "",
        "table.add",
        json!({"name": "Endless", "partition": {"source_type": "m", "expression": big}}),
    );
    run(
        a,
        "",
        "column.add",
        json!({"table": "Endless", "name": "K", "data_type": "int64"}),
    );
    for i in 0..12 {
        run(
            a,
            "",
            "measure.add",
            json!({"table": "T", "name": format!("M{i}"), "expression": slow(i)}),
        );
    }
    for p in 0..4 {
        run(a, "", "page.add", json!({"display_name": format!("Slow {p}")}));
        for v in 0..3 {
            let field = format!("[M{}]", p * 3 + v);
            run(
                a,
                "",
                "visual.add",
                json!({"page": format!("Slow {p}"), "visual_type": "tableEx", "x": 10 + v * 300, "y": 10, "width": 280, "height": 200,
                "fields": [{"role": "Values", "field": "T[K]"}, {"role": "Values", "field": field}]}),
            );
        }
    }
    run(a, "", "file.save", json!({}));
}

/// Work that goes on for ever, in a command of every kind, ends with the time the server gives: a
/// message that says so, no file half made, and the workspace answers the next caller.
#[test]
fn commands_without_end_end() {
    if elsewhere("commands_without_end_end") {
        return;
    }
    let f = fixture(
        "attack-time",
        HttpConfig {
            max_command_time: Duration::from_secs(2),
            max_refresh_time: Duration::from_secs(3),
            ..HttpConfig::default()
        },
    );
    let a = f.addr;
    endless(a);
    let before = everything(&f);
    for (id, p) in [
        ("report.export_pdf", json!({"out": "a.pdf"})),
        ("report.render", json!({"out": "pages"})),
        (
            "visual.export_data",
            json!({"page": "Slow 0", "visual": "", "out": "d.csv"}),
        ),
        ("model.refresh", json!({})),
        ("file.convert", json!({"from": "p/Slow.pbip", "to": "c.pbix"})),
    ] {
        let mut p = p;
        if let Some(v) = p.get_mut("visual") {
            let s = run(a, "", "report.summary", json!({}));
            let page = s["pages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["display_name"] == "Slow 0")
                .unwrap()
                .clone();
            *v = page["visuals"][0]["name"].clone();
        }
        let started = Instant::now();
        let r = try_run(a, id, p);
        let took = started.elapsed();
        assert!(took < Duration::from_secs(20), "{id}: {took:?}");
        assert_eq!(r["isError"], true, "{id}: {r}");
        assert!(r.to_string().contains("bicraft-cli serve --max-"), "{id}: {r}");
        assert_eq!(everything(&f), before, "{id}");
        // the workspace is free again
        run(a, "", "model.summary", json!({}));
    }
    // a batch has the time of one call, whatever its length
    let steps: Vec<Value> = (0..20)
        .map(|i| json!({"command": "dax.evaluate", "params": {"query": format!("EVALUATE ROW(\"x\", [M{}] + {i})", i % 12)}}))
        .collect();
    let started = Instant::now();
    let r = call(a, "", "batch", json!({"commands": steps, "atomic": false}));
    assert_eq!(r["isError"], true, "{r}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

/// What an honest user waits for is not stopped: a refresh longer than other commands may be, a
/// large report, and edits.
#[test]
fn long_work_within_its_time_is_done() {
    if elsewhere("long_work_within_its_time_is_done") {
        return;
    }
    let f = fixture(
        "honest-time",
        HttpConfig {
            max_command_time: Duration::from_millis(1500),
            max_refresh_time: Duration::from_secs(120),
            ..HttpConfig::default()
        },
    );
    let a = f.addr;
    run(a, "", "project.new", json!({"dir": "p", "name": "Long"}));
    run(
        a,
        "",
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({\"K\"}, {{1}})"}}),
    );
    run(
        a,
        "",
        "column.add",
        json!({"table": "T", "name": "K", "data_type": "int64"}),
    );
    // more and more short lists to read, until it takes longer than any other command may
    let long = [1_000u32, 4_000, 9_000].iter().any(|n| {
        let m = format!(
            "#table({{\"K\"}}, {{{{List.Sum(List.Transform({{1..1000}}, (o) => List.Count(List.Select({{1..{n}}}, each Number.Mod(_, 7) = 0))))}}}})"
        );
        run(a, "", "partition.set", json!({"table": "T", "expression": m}));
        run(a, "", "file.save", json!({}));
        let started = Instant::now();
        run(a, "", "model.refresh", json!({}));
        started.elapsed() > Duration::from_millis(1500)
    });
    assert!(long, "too quick to tell");
    let r = run(a, "", "dax.evaluate", json!({"query": "EVALUATE T"}));
    assert_eq!(r["results"][0]["row_count"], 1, "{r}");
}
