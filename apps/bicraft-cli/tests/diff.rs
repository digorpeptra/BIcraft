//! End-to-end tests of `bicraft-cli diff`: the forms, exit codes, git's textconv and external-diff
//! calls, and `--git` on a throwaway repository (skipped when git is not installed).

use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

use crate::tempdir::TempDir;

const BIM_A: &str = r#"{"name":"M","model":{"tables":[{"name":"Sales",
    "columns":[{"name":"Amount","dataType":"double"}],
    "measures":[{"name":"Total","expression":"SUM(Sales[Amount])","lineageTag":"m1"}]}]}}"#;
const BIM_B: &str = r#"{"name":"M","model":{"tables":[{"name":"Sales",
    "columns":[{"name":"Amount","dataType":"double"}],
    "measures":[{"name":"Revenue","expression":"SUM ( Sales[Amount] ) // total","lineageTag":"m1"},
                {"name":"Double","expression":"[Revenue] * 2"}]}]}}"#;

fn bicraft(dir: Option<&Path>, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"));
    if let Some(d) = dir {
        c.current_dir(d);
    }
    c.args(args).output().unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

#[test]
fn forms_and_exit_codes() {
    let dir = TempDir::new("cli-diff-forms");
    let (a, b) = (dir.join("a.bim"), dir.join("b.bim"));
    std::fs::write(&a, BIM_A).unwrap();
    std::fs::write(&b, BIM_B).unwrap();
    let (sa, sb) = (a.to_str().unwrap(), b.to_str().unwrap());

    let o = bicraft(None, &["diff", sa, sb]);
    assert_eq!(o.status.code(), Some(0));
    let text = stdout(&o);
    assert!(
        text.contains("> measure 'Sales'[Revenue] (renamed from measure 'Sales'[Total], same lineage tag)"),
        "{text}"
    );
    assert!(
        text.contains("expression: whitespace, comments or case only"),
        "{text}"
    );
    assert!(text.contains("+ measure 'Sales'[Double]"), "{text}");
    assert!(!text.contains('\r'));

    assert_eq!(
        bicraft(None, &["diff", sa, sb, "--exit-code"]).status.code(),
        Some(1)
    );
    assert_eq!(
        bicraft(None, &["diff", sa, sa, "--exit-code"]).status.code(),
        Some(0)
    );
    let quiet = stdout(&bicraft(None, &["diff", sa, sb, "--ignore-whitespace"]));
    assert!(!quiet.contains("whitespace, comments"), "{quiet}");

    let j: Value = serde_json::from_str(&stdout(&bicraft(None, &["diff", sa, sb, "--json"]))).unwrap();
    assert_eq!(j["summary"]["renamed"], 1);
    assert_eq!(j["summary"]["added"], 1);
    assert_eq!(j["a"]["kind"], "bim");

    let md = stdout(&bicraft(None, &["diff", sa, sb, "--markdown"]));
    assert!(md.starts_with("### Power BI diff"), "{md}");

    // textconv: one file's canonical text
    let t = stdout(&bicraft(None, &["diff", "--textconv", sb]));
    assert!(
        t.contains("measure 'Sales'[Double]\n    expression:\n        [Revenue] * 2"),
        "{t}"
    );

    // git's external diff call; a deleted file is /dev/null; differences do not fail git
    let o = bicraft(
        None,
        &[
            "diff",
            "m.bim",
            sa,
            "0000",
            "100644",
            "/dev/null",
            "0000",
            "100644",
        ],
    );
    assert_eq!(o.status.code(), Some(0));
    let t = stdout(&o);
    assert!(
        t.starts_with("a: a/m.bim\nb: b/m.bim\n") && t.contains("- table 'Sales'"),
        "{t}"
    );

    // usage and unreadable files
    assert_eq!(bicraft(None, &["diff", sa]).status.code(), Some(2));
    assert_eq!(bicraft(None, &["diff", sa, sb, "--bogus"]).status.code(), Some(2));
    let missing = dir.join("missing.pbix");
    assert_eq!(
        bicraft(None, &["diff", sa, missing.to_str().unwrap()])
            .status
            .code(),
        Some(2)
    );
}

fn git(repo: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .current_dir(repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

#[test]
fn git_revisions_of_a_project() {
    let dir = TempDir::new("cli-diff-git");
    if git(&dir, &["init", "-q"]).is_none() {
        eprintln!("note: git is not available, skipped");
        return;
    }
    let bim = dir.join("source.bim");
    std::fs::write(&bim, BIM_A).unwrap();
    let o = bicraft(
        None,
        &[
            "new-project",
            dir.join("proj").to_str().unwrap(),
            "Shop",
            "--open",
            bim.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // a local cache must never be copied out
    std::fs::create_dir_all(dir.join("proj/.pbi")).unwrap();
    std::fs::write(dir.join("proj/.pbi/cache.abf"), b"not a backup").unwrap();
    git(&dir, &["add", "-A"]).unwrap();
    git(&dir, &["commit", "-q", "-m", "one"]).unwrap();
    let project = dir.join("proj/Shop.pbip");
    let o = bicraft(
        None,
        &[
            "run",
            "--open",
            project.to_str().unwrap(),
            "--cmd",
            r#"measure.set={"name":"Total","expression":"SUM(Sales[Amount]) * 2"}"#,
            "--save",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    git(&dir, &["commit", "-q", "-a", "-m", "two"]).unwrap();
    let status = git(&dir, &["status", "--porcelain"]).unwrap();

    // from the repository's sub-folder, a path relative to it
    let sub = dir.join("proj");
    let o = bicraft(
        Some(&sub),
        &["diff", "--git", "HEAD~1", "HEAD", "Shop.pbip", "--json"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let j: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(j["a"]["path"], "HEAD~1:proj/Shop.pbip", "{j}");
    let changes = j["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1, "{j}");
    assert_eq!(changes[0]["id"], "measure 'Sales'[Total]");

    // against the working tree: same as HEAD
    let o = bicraft(Some(&dir), &["diff", "--git", "HEAD", "proj", "--exit-code"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}{}",
        stdout(&o),
        String::from_utf8_lossy(&o.stderr)
    );
    // a project folder absent at a revision: everything added
    let o = bicraft(Some(&dir), &["diff", "--git", "HEAD", "HEAD", "nowhere"]);
    assert!(o.status.success());
    assert!(stdout(&o).contains("No differences."));
    // bad revisions are refused, options never pass through as revisions
    assert_eq!(
        bicraft(Some(&dir), &["diff", "--git", "nope", "HEAD", "proj"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        bicraft(Some(&dir), &["diff", "--git", "--", "-x", "HEAD", "proj"])
            .status
            .code(),
        Some(2)
    );
    // the repository is untouched
    assert_eq!(git(&dir, &["status", "--porcelain"]).unwrap(), status);
}

/// A table document, with `extra` measures after `Total` and `total` as its expression.
fn sales_tmdl(total: &str, extra: &[&str]) -> String {
    let mut s = format!("table Sales\n\tlineageTag: t1\n\n\tmeasure Total = {total}\n\t\tlineageTag: m1\n\n");
    for m in extra {
        s.push_str(&format!("\tmeasure {m} = 1\n\t\tlineageTag: {m}\n\n"));
    }
    s.push_str("\tcolumn Amount\n\t\tdataType: double\n\t\tlineageTag: c1\n\t\tsourceColumn: Amount\n");
    s
}

#[test]
fn merge_and_its_driver_exit_codes() {
    let dir = TempDir::new("cli-merge-forms");
    let write = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_string()
    };
    let base = write("base.tmdl", &sales_tmdl("SUM(Sales[Amount])", &[]));
    let ours = write("ours.tmdl", &sales_tmdl("SUM(Sales[Amount])", &["Margin"]));
    let theirs = write("theirs.tmdl", &sales_tmdl("SUM(Sales[Amount])", &["Profit"]));
    // to stdout, clean
    let o = bicraft(None, &["merge", &base, &ours, &theirs]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let text = stdout(&o);
    assert!(
        text.contains("\tmeasure Margin = 1") && text.contains("\tmeasure Profit = 1"),
        "{text}"
    );
    // a conflict: exit 1, listed on stderr, the report written
    let ours2 = write("ours2.tmdl", &sales_tmdl("1", &[]));
    let theirs2 = write("theirs2.tmdl", &sales_tmdl("2", &[]));
    let report = dir.join("report.json");
    let out = dir.join("out.tmdl");
    let o = bicraft(
        None,
        &[
            "merge",
            &base,
            &ours2,
            &theirs2,
            "-o",
            out.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ],
    );
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("CONFLICT (by object) in") && err.contains("measure Total: expression"),
        "{err}"
    );
    let r: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(r["conflicts"][0]["theirs"], "2");
    assert!(stdout(&o).is_empty());
    // the driver writes into %A and names the file by %P
    let a = write("merge_file_a", &sales_tmdl("SUM(Sales[Amount])", &["Margin"]));
    let o = bicraft(None, &["merge-driver", &base, &a, &theirs, "tables/Sales.tmdl"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let merged = std::fs::read_to_string(&a).unwrap();
    assert!(merged.contains("\tmeasure Profit = 1"), "{merged}");
    let a = write("merge_file_b", &sales_tmdl("1", &[]));
    let o = bicraft(None, &["merge-driver", &base, &a, &theirs2, "tables/Sales.tmdl"]);
    assert_eq!(o.status.code(), Some(1));
    // usage errors exit 2
    assert_eq!(bicraft(None, &["merge", &base]).status.code(), Some(2));
    assert_eq!(bicraft(None, &["merge-driver", &base]).status.code(), Some(2));
    // a file not merged by object: refused by `merge`, merged line by line by the driver
    let (nb, na, nt) = (
        write("b.txt", "a\nb\nc\n"),
        write("a.txt", "A\nb\nc\n"),
        write("t.txt", "a\nb\nC\n"),
    );
    assert_eq!(bicraft(None, &["merge", &nb, &na, &nt]).status.code(), Some(2));
    if git(&dir, &["--version"]).is_some() {
        let o = bicraft(None, &["merge-driver", &nb, &na, &nt, "notes.txt"]);
        assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(std::fs::read_to_string(&na).unwrap(), "A\nb\nC\n");
    }
}

#[test]
fn git_merges_two_branches_of_a_table_through_the_driver() {
    let dir = TempDir::new("cli-merge-git");
    if git(&dir, &["init", "-q", "-b", "main"]).is_none() {
        eprintln!("note: git is not available, skipped");
        return;
    }
    let table = dir.join("Sales.tmdl");
    std::fs::write(dir.join(".gitattributes"), "*.tmdl merge=bicraft\n").unwrap();
    std::fs::write(&table, sales_tmdl("SUM(Sales[Amount])", &[])).unwrap();
    git(&dir, &["add", "-A"]).unwrap();
    git(&dir, &["commit", "-q", "-m", "base"]).unwrap();
    git(&dir, &["checkout", "-q", "-b", "side"]).unwrap();
    std::fs::write(&table, sales_tmdl("SUM(Sales[Amount])", &["Profit"])).unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "profit"]).unwrap();
    git(&dir, &["checkout", "-q", "main"]).unwrap();
    std::fs::write(&table, sales_tmdl("SUM(Sales[Amount])", &["Margin"])).unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "margin"]).unwrap();
    // git's line merge conflicts on two measures added at the same place
    assert!(git(&dir, &["merge", "-q", "side", "-m", "m"]).is_none());
    git(&dir, &["merge", "--abort"]).unwrap();
    // the driver merges them by object
    let exe = env!("CARGO_BIN_EXE_bicraft-cli").replace('\\', "/");
    git(
        &dir,
        &[
            "config",
            "merge.bicraft.driver",
            &format!("\"{exe}\" merge-driver %O %A %B %P"),
        ],
    )
    .unwrap();
    assert!(git(&dir, &["merge", "-q", "side", "-m", "m"]).is_some());
    let merged = std::fs::read_to_string(&table).unwrap();
    assert!(
        merged.contains("\tmeasure Margin = 1") && merged.contains("\tmeasure Profit = 1"),
        "{merged}"
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]).as_deref(), Some(""));
    // a conflict stops the merge, with markers inside that measure only
    git(&dir, &["checkout", "-q", "side"]).unwrap();
    std::fs::write(&table, sales_tmdl("2", &["Profit"])).unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "two"]).unwrap();
    git(&dir, &["checkout", "-q", "main"]).unwrap();
    let main_text = std::fs::read_to_string(&table)
        .unwrap()
        .replace("measure Total = SUM(Sales[Amount])", "measure Total = 1");
    std::fs::write(&table, main_text).unwrap();
    git(&dir, &["commit", "-q", "-a", "-m", "one"]).unwrap();
    assert!(git(&dir, &["merge", "-q", "side", "-m", "m"]).is_none());
    let text = std::fs::read_to_string(&table).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let open = lines.iter().position(|l| l.starts_with("<<<<<<<")).unwrap();
    assert_eq!(lines.get(open + 1), Some(&"\tmeasure Total = 1"), "{text}");
    assert_eq!(lines.get(open + 3), Some(&"\tmeasure Total = 2"), "{text}");
}

/// Runs `cmds` (`ID={JSON}`) on the project and saves it; the commands' results.
fn edit(project: &Path, cmds: &[&str]) -> Value {
    let mut args = vec!["run", "--open", project.to_str().unwrap()];
    for c in cmds {
        args.extend(["--cmd", c]);
    }
    args.push("--save");
    let o = bicraft(None, &args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_str(&stdout(&o)).unwrap()
}

#[test]
fn two_branches_of_a_project_are_tried_then_merged_by_git() {
    let dir = TempDir::new("cli-merge-project");
    if git(&dir, &["init", "-q", "-b", "main"]).is_none() {
        eprintln!("note: git is not available, skipped");
        return;
    }
    let bim = dir.join("source.bim");
    std::fs::write(&bim, BIM_A).unwrap();
    let folder = dir.join("reports");
    let o = bicraft(
        None,
        &[
            "new-project",
            folder.to_str().unwrap(),
            "Shop",
            "--open",
            bim.to_str().unwrap(),
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let project = folder.join("Shop.pbip");
    let r = edit(
        &project,
        &[r#"visual.add={"page":"Page 1","visual_type":"card","x":10,"y":10,"width":200,"height":100}"#],
    );
    let name = r["results"][0]["visual"]
        .as_str()
        .or(r["results"][0]["name"].as_str())
        .unwrap_or_else(|| panic!("{r:#}"))
        .to_string();
    let place = |key: &str, to: u32| {
        format!(r#"visual.set_position={{"page":"Page 1","visual":"{name}","{key}":{to}}}"#)
    };
    // the lines of docs/diff.md, "Merge two branches"
    std::fs::write(
        dir.join(".gitattributes"),
        "*.tmdl merge=bicraft\n**/*.Report/**/*.json merge=bicraft\n",
    )
    .unwrap();
    let exe = env!("CARGO_BIN_EXE_bicraft-cli").replace('\\', "/");
    git(
        &dir,
        &[
            "config",
            "merge.bicraft.driver",
            &format!("\"{exe}\" merge-driver %O %A %B %P"),
        ],
    )
    .unwrap();
    let commit = |m: &str| {
        git(&dir, &["add", "-A"]).unwrap();
        git(&dir, &["commit", "-q", "-m", m]).unwrap();
    };
    commit("base");
    git(&dir, &["checkout", "-q", "-b", "side"]).unwrap();
    edit(
        &project,
        &[
            r#"measure.add={"table":"Sales","name":"Double","expression":"[Total] * 2"}"#,
            &place("x", 40),
        ],
    );
    commit("side");
    git(&dir, &["checkout", "-q", "main"]).unwrap();
    edit(
        &project,
        &[
            r#"measure.add={"table":"Sales","name":"Half","expression":"[Total] / 2"}"#,
            &place("y", 70),
        ],
    );
    commit("main");
    let status = || git(&dir, &["status", "--porcelain"]).unwrap();
    let tried = |args: &[&str]| {
        let mut all = vec!["merge", "--git", "main", "side", "reports/Shop.pbip"];
        all.extend(args);
        let o = bicraft(Some(&dir), &all);
        (
            o.status.code(),
            stdout(&o),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let (code, out, err) = tried(&[]);
    assert_eq!(code, Some(0), "{out}{err}");
    assert!(
        out.contains("changed  Shop.SemanticModel/definition/tables/Sales.tmdl")
            && out.contains("tried only"),
        "{out}"
    );
    assert_eq!(status(), "", "the repository is only read");
    // the same position on both branches, and a measure that reads one the other branch renamed
    edit(
        &project,
        &[
            &place("x", 90),
            r#"measure.rename={"name":"Total","new_name":"Revenue"}"#,
        ],
    );
    commit("main again");
    let (code, out, err) = tried(&["-o", "merged"]);
    assert_eq!(code, Some(1), "{out}{err}");
    for want in ["visual.json: position: x", "    ours:   90", "    theirs: 40"] {
        assert!(err.contains(want), "{want} in\n{err}");
    }
    assert!(!err.contains("ERROR after the merge"), "{err}");
    assert!(
        out.contains("followed: ours renamed measure 'Sales'[Total] to measure 'Sales'[Revenue]"),
        "{out}"
    );
    assert!(dir.join("merged/Shop.Report").is_dir());
    std::fs::remove_dir_all(dir.join("merged")).unwrap();
    let (code, out, _) = tried(&["--json", "--on-conflict", "ours"]);
    let j: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (code, &j["kind"], &j["clean"]),
        (Some(1), &Value::from("project"), &Value::from(false))
    );
    // git: the position is left between markers, on the two lines of `x`; the rest is merged
    assert!(git(&dir, &["merge", "-q", "side", "-m", "m"]).is_none());
    let mut visual = None;
    for line in status().lines() {
        let (state, path) = line.split_at(3);
        if state.trim() == "UU" {
            assert!(visual.is_none(), "{}", status());
            visual = Some(dir.join(path.trim_matches('"')));
        }
    }
    let visual = visual.unwrap_or_else(|| panic!("no conflict left: {}", status()));
    let text = std::fs::read_to_string(&visual).unwrap();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let open = lines.iter().position(|l| l.starts_with("<<<<<<<")).unwrap();
    assert_eq!(
        &lines[open..open + 5],
        &[
            "<<<<<<< ours",
            "\"x\": 90,",
            "=======",
            "\"x\": 40,",
            ">>>>>>> theirs"
        ],
        "{text}"
    );
    assert!(lines.contains(&"\"y\": 70,"), "{text}");
    // options never pass through as revisions
    assert_eq!(
        bicraft(Some(&dir), &["merge", "--git", "main", "nope", "reports"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        bicraft(Some(&dir), &["merge", "--git", "main", "side"])
            .status
            .code(),
        Some(2)
    );
}
