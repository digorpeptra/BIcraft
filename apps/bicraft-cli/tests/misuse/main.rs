//! The command line used wrongly (docs/agents/cli.md): what it says, where, with which exit code, and what
//! it leaves on disk. Also the example and the completions of every subcommand.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

mod completions;
mod examples;
use crate::tempdir::TempDir;

const BIM: &str = r#"{"name":"M","model":{"tables":[{"name":"Sales",
    "columns":[{"name":"Amount","dataType":"double","sourceColumn":"Amount"}],
    "partitions":[{"name":"Sales","source":{"type":"calculated","expression":"DATATABLE(\"Amount\", DOUBLE, {{1}, {2}})"}}],
    "measures":[{"name":"Total","expression":"SUM(Sales[Amount])"}]}]}}"#;

pub(crate) struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

pub(crate) fn command(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"));
    // nothing of the machine's own settings is read or written
    c.current_dir(dir)
        .env("BICRAFT_SETUP_HOME", dir.join("home"))
        .stdin(Stdio::null());
    c
}

pub(crate) fn run(dir: &Path, args: &[&str]) -> Ran {
    let o = command(dir).args(args).output().unwrap();
    Ran {
        code: o.status.code().unwrap(),
        out: String::from_utf8(o.stdout).unwrap(),
        err: String::from_utf8(o.stderr).unwrap(),
    }
}

/// Every file under `dir` with its bytes.
fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let (mut stack, mut out) = (vec![dir.to_path_buf()], Vec::new());
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.push((p.clone(), Vec::new()));
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

/// A folder with a project, a model file, a damaged package, a text named as a package, an empty
/// file and an output that must survive a failed run.
fn folder(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("cli-misuse-{name}"));
    std::fs::write(dir.join("m.bim"), BIM).unwrap();
    std::fs::write(dir.join("m2.bim"), BIM.replace("Total", "Sum")).unwrap();
    std::fs::write(
        dir.join("bicraft.tests.yaml"),
        "version: 1\ndax:\n  - {name: a, expression: '1', expect: 1}\n",
    )
    .unwrap();
    let r = run(&dir, &["new-project", ".", "p", "--open", "m.bim"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let r = run(&dir, &["convert", "p.pbip", "good.pbix"]);
    assert_eq!(r.code, 0, "{}", r.err);
    let good = std::fs::read(dir.join("good.pbix")).unwrap();
    std::fs::write(dir.join("cut.pbix"), &good[..good.len() / 2]).unwrap();
    std::fs::write(dir.join("text.pbix"), "not a package").unwrap();
    std::fs::write(dir.join("empty.pbix"), "").unwrap();
    std::fs::write(dir.join("photo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    std::fs::write(dir.join("kept"), "kept").unwrap();
    dir
}

/// The subcommands that read a file, `FILE` in its place.
const READERS: &[(&[&str], i32)] = &[
    (&["inspect", "FILE"], 2),
    (&["run", "--open", "FILE", "--cmd", "model.summary"], 2),
    (&["dax-query", "FILE", "EVALUATE Sales"], 2),
    (&["refresh", "FILE"], 2),
    (&["new-project", "new", "N", "--open", "FILE"], 2),
    (&["rdl", "FILE"], 2),
    (&["convert", "FILE", "out.pbix"], 1),
    (&["diff", "FILE", "m.bim", "--json"], 2),
    (&["merge", "FILE", "m.bim", "m2.bim", "-o", "out.bim"], 2),
    (&["import", "FILE", "p.pbip", "--measure", "Total", "--json"], 2),
    (&["import", "m.bim", "FILE", "--measure", "Total", "--json"], 2),
    (&["validate-dax", "1", "--model", "FILE"], 2),
    (&["validate-dax-query", "EVALUATE Sales", "--model", "FILE"], 2),
    (&["validate-m", "1", "--model", "FILE"], 2),
    (&["validate-model", "FILE"], 2),
    (&["analyze", "FILE"], 2),
    (&["usage", "FILE"], 2),
    (&["unused", "FILE", "--remove", "--save"], 2),
    (&["validate-report", "FILE"], 2),
    (&["test", "FILE", "--output", "out.xml"], 2),
    (&["sources", "FILE"], 2),
    (&["sources", "rebase", "FILE", "--server", "a=b"], 2),
    (&["env", "check", "FILE", "prod"], 2),
    (&["env", "apply", "FILE", "prod"], 2),
    (&["vpax", "FILE", "out.vpax"], 2),
    (&["redact", "FILE", "out.pbix"], 1),
    (&["render", "FILE", "--out", "out"], 2),
    (&["export-pdf", "FILE", "--out", "out.pdf"], 2),
    (&["visual", "build", "FILE", "--out", "out.js"], 1),
    (&["visual", "pack", "FILE", "--out", "out.pbiviz"], 1),
];

#[test]
fn a_file_that_cannot_be_read_is_named_and_nothing_is_written() {
    let dir = folder("files");
    let before = snapshot(&dir);
    std::thread::scope(|s| {
        for file in ["absent.pbix", "cut.pbix", "text.pbix", "empty.pbix", "photo.png"] {
            let dir = &dir;
            s.spawn(move || {
                for (args, code) in READERS {
                    let args: Vec<&str> = args.iter().map(|a| if *a == "FILE" { file } else { a }).collect();
                    let r = run(dir, &args);
                    assert_eq!(r.code, *code, "{args:?}: {}", r.err);
                    assert!(
                        r.err.starts_with("bicraft: ") && r.err.contains(file),
                        "{args:?}: {}",
                        r.err
                    );
                    assert!(r.out.is_empty(), "{args:?}: {}", r.out);
                }
            });
        }
    });
    assert!(snapshot(&dir) == before, "a failed run changed the folder");
}

/// A file of the current folder is named with or without `./`, for every subcommand that reads one:
/// `redact` refused its own project (G513).
#[test]
fn a_file_is_named_without_its_folder() {
    let ran = |prefix: &str| {
        let dir = folder("bare");
        let here = dir.path().canonicalize().unwrap().display().to_string();
        let mut out = Vec::new();
        for file in ["p.pbip", "good.pbix"] {
            let given = format!("{prefix}{file}");
            for (args, _) in READERS {
                let args: Vec<&str> = args
                    .iter()
                    .map(|a| match *a {
                        "FILE" => &given,
                        "out.pbix" if file == "p.pbip" && args.contains(&"redact") => "red.pbip",
                        a => a,
                    })
                    .collect();
                let r = run(&dir, &args);
                let plain = |t: &str| t.replace(&here, "HERE").replace("./", "");
                let line = args.join(" ").replace(&given, file);
                out.push((line, r.code, plain(&r.err)));
            }
        }
        out
    };
    let (bare, dotted) = std::thread::scope(|s| {
        let bare = s.spawn(|| ran(""));
        let dotted = ran("./");
        (bare.join().unwrap(), dotted)
    });
    assert_eq!(bare, dotted);
    let redacted = bare.iter().find(|r| r.0.starts_with("redact p.pbip")).unwrap();
    assert_eq!(redacted.1, 0, "{}", redacted.2);
}

#[test]
fn wrong_arguments_are_named_with_what_to_write() {
    let dir = folder("arguments");
    let before = snapshot(&dir);
    for (args, words) in [
        (
            &["convrt", "a", "b"][..],
            &["`convrt`", "`convert`", "bicraft-cli help"][..],
        ),
        (
            &["file.open"],
            &["engine command", "bicraft-cli run", "describe file.open"],
        ),
        (&["describe", "file.opne"], &["`file.opne`", "`file.open`"]),
        (&["run", "--cmd", "file.opne"], &["`file.opne`", "`file.open`"]),
        (&["run", "--cmd", "file.open={"], &["file.open", "JSON"]),
        (
            &["convert", "p.pbip"],
            &["IN and OUT", "bicraft-cli convert --help"],
        ),
        (
            &["convert", "p.pbip", "o.pbix", "--overwite"],
            &["`--overwite`", "`--overwrite`"],
        ),
        (
            &["inspect", "p.pbip", "m.bim"],
            &["`m.bim`", "bicraft-cli inspect --help"],
        ),
        (&["inspect", "--jsn"], &["`--jsn`"]),
        (&["render", "p.pbip", "--scale", "big"], &["--scale", "`big`"]),
        (
            &["serve", "--root", ".", "--listen", "here"],
            &["--listen", "`here`"],
        ),
        (&["env", "chek", "p.pbip", "prod"], &["`chek`", "`check`"]),
        (&["completions", "bsh"], &["`bsh`", "`bash`"]),
        (&["inspect", "god.pbix"], &["god.pbix", "`good.pbix`"]),
        (&["inspect", "cut.pbix"], &["cut.pbix", "cut short"]),
        (&["usage", "m.bim", "Totl"], &["`Totl`", "`Total`"]),
        (
            &["validate-dax", "1", "--model", "m.bim", "--table", "Salse"],
            &["`Salse`", "`Sales`"],
        ),
        (
            &["analyze", "m.bim", "--rule-id", "NUMERIC_COLUMN_SUMARIZE_BY"],
            &["`NUMERIC_COLUMN_SUMMARIZE_BY`"],
        ),
        (&["render", "p.pbip", "--page", "Pag 1"], &["`Pag 1`", "`Page 1`"]),
        (&["render", "p.pbip", "--scale", "NaN"], &["--scale", "`NaN`"]),
        (
            &["convert", "p.pbip", "good.pbix"],
            &["good.pbix", "`--overwrite`"],
        ),
        (
            &["run", "--cmd", "model.summary"],
            &["no model is open", "--open PATH"],
        ),
    ] {
        let r = run(&dir, args);
        // a command of `run` that fails exits 1 with its JSON answer, and so does a conversion
        let ran = args[0] == "run" && !args[2].ends_with('{');
        let failed = ran || args.ends_with(&["good.pbix"]) && args[0] == "convert";
        assert_eq!(r.code, if failed { 1 } else { 2 }, "{args:?}: {}", r.err);
        assert!(ran || r.out.is_empty(), "{args:?}: {}", r.out);
        for w in words {
            assert!(r.err.contains(w), "{args:?}: no {w} in {}", r.err);
        }
        assert!(
            r.err.lines().count() < 6,
            "{args:?}: short enough to be read: {}",
            r.err
        );
    }
    assert!(snapshot(&dir) == before, "a refused run changed the folder");
}

/// The same mistake is told in the same words by the engine (what the app shows), on the command line
/// and over MCP, with what to do next.
#[test]
fn a_mistake_is_told_the_same_everywhere() {
    use std::io::Write as _;
    let dir = folder("same");
    let good = dir.join("good.pbix").display().to_string();
    let cut = dir.join("cut.pbix").display().to_string();
    let missing = dir.join("god.pbix").display().to_string();
    let out = dir.join("none").join("x.csv").display().to_string();
    let cases = [
        (
            "table.get",
            serde_json::json!({"name": "Slaes"}),
            "did you mean `Sales`?",
        ),
        (
            "measure.get",
            serde_json::json!({"name": "Totl"}),
            "did you mean `Total`?",
        ),
        (
            "column.get",
            serde_json::json!({"table": "Sales", "name": "Amnt"}),
            "did you mean `Amount`?",
        ),
        (
            "table.get",
            serde_json::json!({"nam": "Sales"}),
            "did you mean `name`?",
        ),
        ("table.get", serde_json::json!({"name": 3}), "must be a string"),
        (
            "file.open",
            serde_json::json!({"path": missing}),
            "did you mean `",
        ),
        (
            "file.open",
            serde_json::json!({"path": cut}),
            "copy or download it again",
        ),
        (
            "theme.import",
            serde_json::json!({"path": out}),
            "no such file or folder",
        ),
    ];
    let mut engine = bicraft_engine::Session::new();
    engine
        .execute("file.open", &serde_json::json!({"path": good}))
        .unwrap();
    let mut mcp = command(&dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let ask = |id: usize, name: &str, p: &Value| {
        let call = serde_json::json!({"name": "run_command", "arguments": {"command": name, "params": p}});
        serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": call}).to_string()
    };
    let mut asked = ask(0, "file.open", &serde_json::json!({"path": good})) + "\n";
    for (i, (id, p, _)) in cases.iter().enumerate() {
        asked += &(ask(i + 1, id, p) + "\n");
    }
    mcp.stdin.take().unwrap().write_all(asked.as_bytes()).unwrap();
    let answers = String::from_utf8(mcp.wait_with_output().unwrap().stdout).unwrap();
    let answers: Vec<Value> = answers
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for (i, (id, p, words)) in cases.iter().enumerate() {
        let e = engine.execute(id, p).unwrap_err();
        assert!(e.contains(words) && !e.contains("os error"), "{id} {p}: {e}");
        let r = run(
            &dir,
            &["run", "--open", "good.pbix", "--cmd", &format!("{id}={p}")],
        );
        assert!(r.err.contains(&e), "{id} {p}: {} is not {e}", r.err);
        let answer = answers.iter().find(|a| a["id"] == i + 1).unwrap();
        assert_eq!(answer["result"]["structuredContent"]["error"], *e, "{answer}");
    }
}

/// The answers to `--json` (or JSON by nature) are one JSON document or nothing, on failure too.
/// An unknown command is answered in the command line's words, not with an MCP client's call.
#[test]
fn an_unknown_command_of_run_names_the_closest_ones() {
    let dir = folder("unknown");
    let r = run(&dir, &["run", "--open", "m.bim", "--cmd", "measure.ad={}"]);
    assert_eq!(r.code, 1, "{}", r.err);
    for said in [&r.err, &r.out] {
        assert!(
            said.contains("did you mean `measure.add`") && said.contains("bicraft-cli commands"),
            "{said}"
        );
        assert!(!said.contains("list_commands"), "{said}");
    }
}

#[test]
fn json_answers_stay_json() {
    let dir = folder("json");
    for args in [
        &[
            "run",
            "--open",
            "m.bim",
            "--cmd",
            "model.summary",
            "--cmd",
            "nope",
        ][..],
        &["run", "--cmd", "dax.validate={\"expression\": \"1 +\"}"],
        &["setup", "--json"],
        &["setup", "--client", "claude_code", "--json"],
        &["setup", "doctor", "--client", "codex", "--json"],
        &["import", "m.bim", "p.pbip", "--measure", "Nope", "--json"],
        &[
            "import",
            "m.bim",
            "p.pbip",
            "--measure",
            "Total",
            "--json",
            "--dry-run",
        ],
        &["diff", "m.bim", "p.pbip", "--json", "--exit-code"],
        &["test", "m.bim", "--format", "json"],
        &["unused", "m.bim"],
        &["validate-dax", "SUM(", "--model", "m.bim"],
    ] {
        let r = run(&dir, args);
        assert!(
            r.out.is_empty() || serde_json::from_str::<Value>(&r.out).is_ok(),
            "{args:?}: {}",
            r.out
        );
        assert!(
            !r.out.is_empty() || !r.err.is_empty(),
            "{args:?}: silent, exit {}",
            r.code
        );
    }
}

/// An output that exists is replaced only by a finished one: here the output cannot be written.
#[test]
fn an_output_that_cannot_be_written_is_said() {
    let dir = folder("outputs");
    for args in [
        &["convert", "p.pbip", "kept/out.pbix"][..],
        &["render", "p.pbip", "--out", "kept/pages"],
        &["export-pdf", "p.pbip", "--out", "kept/out.pdf"],
        &["test", "m.bim", "--output", "kept/out.xml"],
        &["merge", "m.bim", "m.bim", "m.bim", "-o", "kept/out.bim"],
        &["vpax", "good.pbix", "kept/out.vpax"],
        &["redact", "p.pbip", "kept/out.pbip"],
        &["visual", "new", "kept", "bullet"],
    ] {
        let r = run(&dir, args);
        assert!(r.code == 1 || r.code == 2, "{args:?}: {} {}", r.code, r.out);
        assert!(r.err.contains("kept"), "{args:?}: {}", r.err);
        assert_eq!(std::fs::read_to_string(dir.join("kept")).unwrap(), "kept");
    }
}

/// A reader that goes away (`| head`) and a closed stderr change neither the exit code nor what
/// the command does.
#[test]
fn closed_pipes_keep_the_verdict() {
    let dir = folder("pipes");
    let closed = |args: &[&str], both: bool| {
        let mut c = command(&dir);
        c.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        drop(child.stdout.take());
        let err = child.stderr.take().unwrap();
        let text = if both {
            String::new()
        } else {
            std::io::read_to_string(err).unwrap()
        };
        (child.wait().unwrap().code().unwrap(), text)
    };
    for (args, code) in [
        (&["commands"][..], 0),
        (&["help"], 0),
        (&["validate-dax", "Nope("], 1),
        (&["merge", "m.bim", "m.bim", "m.bim"], 0),
        (&["run", "--cmd", "nope"], 1),
        (&["inspect", "absent.pbix"], 2),
        (&["serve", "token", "embed-secret"], 0),
        (&["import", "m.bim", "p.pbip", "--measure", "Nope"], 2),
    ] {
        let (got, err) = closed(args, false);
        assert_eq!(got, code, "{args:?}: {err}");
        assert!(
            !err.contains("panicked") && !err.contains("internal error"),
            "{args:?}: {err}"
        );
        assert_eq!(closed(args, true).0, code, "{args:?}, stderr closed too");
    }
}

/// A full disk, stood in for by a limit on the size of files: the report that was there stays.
#[cfg(unix)]
#[test]
fn a_report_cut_short_leaves_the_one_before() {
    let dir = folder("full");
    std::fs::write(dir.join("out.xml"), "before").unwrap();
    let o = Command::new("bash")
        .current_dir(&dir)
        .args([
            "-c",
            "trap '' XFSZ; ulimit -f 0; exec \"$0\" test m.bim --format junit --output out.xml",
        ])
        .arg(env!("CARGO_BIN_EXE_bicraft-cli"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(std::fs::read_to_string(dir.join("out.xml")).unwrap(), "before");
    let left = std::fs::read_dir(&dir)
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("tmp"));
    assert_eq!(left.count(), 0, "no temporary file is left");
}
