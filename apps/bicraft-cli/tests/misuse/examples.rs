//! The example of every subcommand (`bicraft-cli help`) runs as written.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::json;

use super::{TempDir, command, run};

/// The subcommands of the help, each with its example.
fn examples(dir: &Path) -> Vec<(String, String)> {
    let help = run(dir, &["help"]).out;
    let mut out = Vec::new();
    let mut name = String::new();
    for l in help.lines() {
        if let Some(form) = l.strip_prefix("  bicraft-cli ") {
            let words = form
                .split(' ')
                .take_while(|w| w.starts_with(|c: char| c.is_ascii_lowercase()) && !w.contains('|'));
            let of = words.collect::<Vec<_>>().join(" ");
            if of != name {
                assert!(
                    out.iter().any(|(n, _)| *n == name) || name.is_empty(),
                    "`{name}` has no example"
                );
                name = of;
            }
        } else if let Some(e) = l.trim_start().strip_prefix("Example: ") {
            out.push((name.clone(), e.to_string()));
        }
    }
    assert!(out.len() > 40, "the help lists the subcommands: {}", out.len());
    out
}

/// The words of a command line, `'…'` quoted.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, part) in line.split('\'').enumerate() {
        if i % 2 == 1 {
            // `'a'b` would be one word; no example has one
            out.push(part.to_string());
        } else {
            out.extend(part.split_whitespace().map(str::to_string));
        }
    }
    out
}

/// What the examples name.
fn shop() -> TempDir {
    let dir = TempDir::new("cli-examples");
    let at = |f: &str| dir.join(f);
    for d in ["data", "workspaces/sales", "home"] {
        std::fs::create_dir_all(at(d)).unwrap();
    }
    std::fs::write(at("data/sales.csv"), "Amount\n1\n2\n").unwrap();
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\"]), \
         Rows = Table.PromoteHeaders(Source), Typed = Table.TransformColumnTypes(Rows, {{{{\"Amount\", type number}}}}) in Typed",
        at("data/sales.csv").display()
    );
    let bim = |measures: &[(&str, &str)]| {
        json!({"name": "Sales", "compatibilityLevel": 1550, "model": {"tables": [{"name": "Sales",
            "columns": [{"name": "Amount", "dataType": "double", "sourceColumn": "Amount", "summarizeBy": "none"}],
            "partitions": [{"name": "Sales", "mode": "import", "source": {"type": "m", "expression": m}}],
            "measures": measures.iter().map(|(n, e)| json!({"name": n, "expression": e, "formatString": "0.00"})).collect::<Vec<_>>(),
        }]}})
        .to_string()
    };
    let total = ("Total", "SUM ( Sales[Amount] )");
    let (profit, twice) = (("Profit", "[Total] * 0.2"), ("Twice", "[Total] * 2"));
    std::fs::write(at("model.bim"), bim(&[total])).unwrap();
    std::fs::write(at("model-new.bim"), bim(&[total, profit])).unwrap();
    std::fs::write(at("base.bim"), bim(&[total])).unwrap();
    std::fs::write(at("ours.bim"), bim(&[total, profit])).unwrap();
    std::fs::write(at("theirs.bim"), bim(&[total, twice])).unwrap();
    let rdl = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/rdl/tests/fixtures/sales-2016.rdl"
    );
    std::fs::copy(rdl, at("invoice.rdl")).unwrap();
    std::fs::write(
        at("bicraft.tests.yaml"),
        "version: 1\ndax:\n  - name: answer\n    expression: 6 * 7\n    expect: 42\n",
    )
    .unwrap();
    std::fs::write(
        at("bicraft.env.yaml"),
        format!(
            "version: 1\nprofiles:\n  prod:\n    paths:\n      '{}': '/srv/data'\n",
            at("data").display()
        ),
    )
    .unwrap();
    std::fs::write(at("embed.key"), "0123456789abcdef".repeat(4)).unwrap();
    std::fs::write(
        at("tokens.json"),
        json!({"tokens": [{"name": "ci", "sha256": "0123456789abcdef".repeat(4)}]}).to_string(),
    )
    .unwrap();
    std::fs::write(
        at("controller.json"),
        json!({"image": "i", "namespace": "bi", "defaultClass": "s", "classes": {"s": {"memoryLimitMiB": 448,
            "cpu": 1, "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "1Gi"}}})
        .to_string(),
    )
    .unwrap();
    for args in [
        &["new-project", ".", "sales", "--open", "model.bim"][..],
        &["convert", "sales.pbip", "sales.pbix", "--data-root", "data"],
        &["setup", "--client", "claude_code", "--yes"],
    ] {
        let r = run(&dir, args);
        assert_eq!(r.code, 0, "{args:?}: {}", r.err);
    }
    dir
}

/// Answers one control request, as the desktop app does.
fn app(dir: &Path) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    std::fs::write(
        dir.join("control.json"),
        json!({"addr": addr, "token": "t"}).to_string(),
    )
    .unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(s.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(line.contains("ui.screenshot"), "{line}");
        s.write_all(b"{\"id\": 1, \"ok\": true, \"result\": {\"png\": \"iVBORw0KGgo=\"}}\n")
            .unwrap();
    });
}

/// Starts a server and stops it once it said `ready` on stderr.
fn serves(mut c: Command, ready: &str) {
    let mut child = c.stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let mut err = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let wanted = ready.to_string();
    std::thread::spawn(move || {
        let (mut seen, mut buf) = (String::new(), [0u8; 4096]);
        while let Ok(n) = err.read(&mut buf) {
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
            if n == 0 || seen.contains(&wanted) {
                break;
            }
        }
        let _ = tx.send(seen);
    });
    let seen = rx.recv_timeout(Duration::from_secs(120));
    let _ = child.kill();
    let _ = child.wait();
    let seen = seen.expect("the server said nothing");
    assert!(seen.contains(ready), "{seen}");
}

#[test]
fn every_example_runs() {
    let dir = shop();
    for (name, line) in examples(&dir) {
        // what stands before a pipe writes the token on standard input
        let line = line.rsplit(" | ").next().unwrap_or(&line);
        let mut args = words(line);
        assert_eq!(args.remove(0), "bicraft-cli", "{line}");
        assert!(args.join(" ").starts_with(&name), "`{name}`: {line}");
        let mut c = command(&dir);
        c.args(&args)
            .env("BICRAFT_CONTROL_FILE", dir.join("control.json"))
            .env("POD_IP", "127.0.0.1");
        match name.as_str() {
            // the port of the example may be taken here: the last one given counts
            "serve" => serves(command_with(c, &["--listen", "127.0.0.1:0"]), "/healthz"),
            "controller" => serves(command_with(c, &["--listen", "127.0.0.1:0"]), "gateway on"),
            "view" => {
                let at = args
                    .iter()
                    .position(|a| a == "--port")
                    .expect("the example names a port");
                args[at + 1] = "0".into();
                let mut c = command(&dir);
                c.args(&args);
                serves(c, "watching sales.pbip");
            }
            _ => {
                if name == "ui" {
                    app(&dir);
                }
                if name == "serve token hash" {
                    std::fs::write(dir.join("token"), "0123456789abcdef".repeat(4)).unwrap();
                    c.stdin(std::fs::File::open(dir.join("token")).unwrap());
                }
                let o = c.output().unwrap();
                let err = String::from_utf8_lossy(&o.stderr);
                // a language server ends with 1 when its client leaves without a word
                let ok = if name == "lsp" { 1 } else { 0 };
                assert_eq!(
                    o.status.code(),
                    Some(ok),
                    "{line}: {err}{}",
                    String::from_utf8_lossy(&o.stdout)
                );
            }
        }
        // the output the example names is there
        if let Some(at) = args.iter().position(|a| a == "--out" || a == "--output") {
            assert!(dir.join(&args[at + 1]).exists(), "{line} wrote nothing");
        }
    }
}

fn command_with(mut c: Command, more: &[&str]) -> Command {
    c.args(more);
    c
}

/// Each subcommand answers `--help` with its own example, and `help NAME` is the same text.
#[test]
fn every_subcommand_has_its_help() {
    let dir = TempDir::new("cli-helps");
    let all = examples(&dir);
    std::thread::scope(|s| {
        for part in all.chunks(all.len().div_ceil(4)) {
            let dir = &dir;
            s.spawn(move || {
                for (name, example) in part.iter().filter(|(n, _)| n != "help") {
                    let mut args: Vec<&str> = name.split(' ').collect();
                    args.push("--help");
                    let r = run(dir, &args);
                    assert_eq!(r.code, 0, "{name}: {}", r.err);
                    assert!(
                        r.out.contains(example) && r.out.contains("Exit codes"),
                        "{name}: {}",
                        r.out
                    );
                    args.pop();
                    args.insert(0, "help");
                    assert_eq!(run(dir, &args).out, r.out, "{name}");
                }
            });
        }
    });
}
