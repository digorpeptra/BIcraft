//! `bicraft-cli merge` and `bicraft-cli merge-driver` (`docs/diff.md`, "Merging branches"): the
//! three-way merge by object (`file.merge`) and its git merge-driver form.
//! Role: merge tmdl tmsl report (cli)
//!
//! ```text
//! bicraft-cli merge BASE OURS THEIRS [-o OUT] [--report FILE] [--path NAME]
//! bicraft-cli merge-driver %O %A %B %P     # merge.<driver>.driver: the result goes into %A
//! ```
//!
//! Both exit 0 when the merge is clean and 1 when conflicts are left (git's contract for merge
//! drivers); the conflicts are listed on stderr. A file the driver cannot merge by object (another
//! kind of file, or a version that does not read) is merged line by line with `git merge-file`, so
//! git still gets a result in `%A` with its usual conflict markers.

use std::process::{Command, Stdio};

use bicraft_engine::Session;
use serde_json::{Map, Value, json};

use super::{Failure, OK, USAGE_ERROR, usage};

/// Exit code when conflicts are left, as git expects from a merge driver.
const CONFLICTS: u8 = 1;

/// Lists the conflicts of a `file.merge` answer on stderr; whether there were any.
fn report_conflicts(name: &str, v: &Value) -> bool {
    let list = v
        .get("conflicts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for c in list {
        let field = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
        let at = match (field("path"), field("property")) {
            ("", p) => p.to_string(),
            (path, p) => format!("{path}: {p}"),
        };
        eprintln!("bicraft: CONFLICT (by object) in {name}: {at}");
    }
    !list.is_empty()
}

/// `bicraft-cli merge BASE OURS THEIRS [-o OUT] [--report FILE] [--path NAME]`.
pub(crate) fn merge(args: &[String]) -> Result<u8, Failure> {
    let mut positional: Vec<&str> = Vec::new();
    let mut params = Map::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let key = match a.as_str() {
            "-o" | "--out" => "out",
            "--report" => "report",
            "--path" => "path",
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(usage(format!("unknown option `{other}`")));
            }
            other => {
                positional.push(other);
                continue;
            }
        };
        let v = it.next().ok_or_else(|| usage(format!("{a} needs a value")))?;
        params.insert(key.into(), json!(v));
    }
    let [base, ours, theirs] = positional.as_slice() else {
        return Err(usage("merge needs BASE OURS THEIRS"));
    };
    params.insert("base".into(), json!(base));
    params.insert("ours".into(), json!(ours));
    params.insert("theirs".into(), json!(theirs));
    let name = params
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or(ours)
        .to_string();
    let v = Session::new()
        .execute("file.merge", &Value::Object(params))
        .map_err(|e| (USAGE_ERROR, e))?;
    if let Some(text) = v.get("text").and_then(Value::as_str) {
        use std::io::Write as _;
        if let Err(e) = std::io::stdout().write_all(text.as_bytes()) {
            return Err((USAGE_ERROR, format!("can't write to stdout: {e}")));
        }
    }
    Ok(if report_conflicts(&name, &v) {
        CONFLICTS
    } else {
        OK
    })
}

/// `bicraft-cli merge-driver %O %A %B [%P]`: merges into `%A`, as git's merge driver.
pub(crate) fn merge_driver(args: &[String]) -> Result<u8, Failure> {
    let (base, ours, theirs, name) = match args {
        [o, a, b] => (o, a, b, a),
        [o, a, b, p] => (o, a, b, p),
        _ => return Err(usage("merge-driver needs git's %O %A %B [%P]")),
    };
    let params = json!({"base": base, "ours": ours, "theirs": theirs, "path": name, "out": ours});
    match Session::new().execute("file.merge", &params) {
        Ok(v) => Ok(if report_conflicts(name, &v) { CONFLICTS } else { OK }),
        Err(e) => {
            eprintln!("bicraft: {name}: {e}; merging it line by line");
            line_merge(base, ours, theirs)
        }
    }
}

/// `git merge-file`: a line merge into `ours`, with git's conflict markers.
fn line_merge(base: &str, ours: &str, theirs: &str) -> Result<u8, Failure> {
    let status = Command::new("git")
        .args([
            "merge-file",
            "-L",
            "ours",
            "-L",
            "base",
            "-L",
            "theirs",
            "--",
            ours,
            base,
            theirs,
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .status()
        .map_err(|e| (USAGE_ERROR, format!("cannot run git merge-file: {e}")))?;
    match status.code() {
        Some(0) => Ok(OK),
        Some(n) if n > 0 => Ok(CONFLICTS),
        _ => Err((USAGE_ERROR, "git merge-file failed".into())),
    }
}
