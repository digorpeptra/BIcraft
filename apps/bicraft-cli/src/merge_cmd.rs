//! `bicraft-cli merge` and `bicraft-cli merge-driver` (`docs/dev/diff.md`, "Merging branches"): the
//! three-way merge by object (`file.merge`) of a project or of one file, and its git merge-driver
//! form.
//! Role: merge pbip pbix tmdl tmsl report (cli)
//!
//! ```text
//! bicraft-cli merge BASE OURS THEIRS [-o OUT] [OPTIONS]     # three projects, packages or files
//! bicraft-cli merge --git OURS THEIRS PATH [-o OUT] [OPTIONS] # a project of two branches, tried
//! bicraft-cli merge-driver %O %A %B %P     # merge.<driver>.driver: the result goes into %A
//! OPTIONS: --on-conflict markers|ours|theirs, --report FILE, --path NAME, --json
//! ```
//!
//! They exit 0 when the merge is clean and 1 when conflicts are left, or when the merged model or
//! report has an error neither side had (git's contract for merge drivers); both are listed on
//! stderr. A file the driver cannot merge by object (another kind of file, or a version that does
//! not read) is merged line by line with `git merge-file`, so git still gets a result in `%A` with
//! its usual conflict markers. `--git` only reads the repository, as `diff --git` does.

use std::process::{Command, Stdio};

use bicraft_engine::Session;
use serde_json::{Map, Value, json};

use super::diff_cmd::{git_line, materialize, repo_path};
use super::{Failure, OK, USAGE_ERROR, print_json, usage};

/// Exit code when conflicts are left, as git expects from a merge driver.
const CONFLICTS: u8 = 1;

/// Longest value of a conflict shown (characters); the report holds them whole.
const MAX_SHOWN: usize = 160;

fn text<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// A conflict's value on one line.
fn shown(v: Option<&Value>) -> String {
    let full = match v {
        None | Some(Value::Null) => return "(none)".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    };
    let line = full.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(MAX_SHOWN) {
        Some((cut, _)) => format!("{}…", line.get(..cut).unwrap_or_default()),
        None => line,
    }
}

/// Lists the conflicts and the problems of a `file.merge` answer on stderr; the exit code.
fn report(name: &str, v: &Value) -> u8 {
    for c in list(v, "conflicts") {
        let file = match text(c, "file") {
            "" => name,
            f => f,
        };
        let at = match (text(c, "path"), text(c, "property")) {
            ("", p) => p.to_string(),
            (path, p) => format!("{path}: {p}"),
        };
        errln!("bicraft: CONFLICT (by object) in {file}: {at}");
        errln!("    ours:   {}", shown(c.get("ours")));
        errln!("    theirs: {}", shown(c.get("theirs")));
    }
    for p in list(v, "problems") {
        let level = text(p, "severity").to_uppercase();
        errln!(
            "bicraft: {level} after the merge: {}: {}",
            text(p, "object"),
            text(p, "message")
        );
        for r in list(p, "renamed") {
            errln!(
                "    {} renamed {} to {}",
                text(r, "by"),
                text(r, "from"),
                text(r, "to")
            );
        }
    }
    if v.get("clean").and_then(Value::as_bool) == Some(true) {
        OK
    } else {
        CONFLICTS
    }
}

/// `bicraft-cli merge BASE OURS THEIRS` and `bicraft-cli merge --git OURS THEIRS PATH`.
pub(crate) fn merge(args: &[String]) -> Result<u8, Failure> {
    let mut positional: Vec<&str> = Vec::new();
    let mut params = Map::new();
    let (mut git, mut as_json) = (false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let key = match a.as_str() {
            "-o" | "--out" => "out",
            "--report" => "report",
            "--path" => "path",
            "--on-conflict" => "on_conflict",
            "--git" => {
                git = true;
                continue;
            }
            "--json" => {
                as_json = true;
                continue;
            }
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
    let [one, two, three] = positional.as_slice() else {
        return Err(usage(if git {
            "merge --git needs OURS THEIRS PATH"
        } else {
            "merge needs BASE OURS THEIRS"
        }));
    };
    // the versions a revision held live until the merge is done
    let mut versions = None;
    let paths = if git {
        let (dir, paths) = revisions(one, two, three)?;
        versions = Some(dir);
        paths
    } else {
        [one, two, three].map(|p| p.to_string())
    };
    for (key, p) in ["base", "ours", "theirs"].into_iter().zip(&paths) {
        params.insert(key.into(), json!(p));
    }
    let name = params
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or(if git { three } else { two })
        .to_string();
    let v = Session::new()
        .execute("file.merge", &Value::Object(params))
        .map_err(|mut e| {
            // the engine says which side does not read, not which file it is
            for (side, file) in ["base", "ours", "theirs"].into_iter().zip(&paths) {
                e = e.replace(&format!(": {side}: "), &format!(": {side} {file}: "));
                if let Some(rest) = e.strip_prefix(&format!("{side} is ")) {
                    e = format!("{side} {file} is {rest}");
                }
                if git {
                    // the temporary copy is nobody's file: the project it is of is
                    e = e.replace(file.as_str(), three);
                }
            }
            let e = if git {
                e
            } else {
                crate::files::explain(&[one, two, three], e)
            };
            (USAGE_ERROR, e)
        })?;
    drop(versions);
    if as_json {
        print_json(&v);
    } else if let Some(text) = v.get("text").and_then(Value::as_str) {
        super::out::write(text.as_bytes());
    } else if ["project", "package"].contains(&text(&v, "kind")) {
        summary(&v);
    }
    Ok(report(&name, &v))
}

/// What the merge changes in ours' files, one line each, as `git merge` lists them.
fn summary(v: &Value) {
    let changes = list(v, "changes");
    for c in changes {
        outln!("{:>7}  {}", text(c, "change"), text(c, "file"));
    }
    for f in list(v, "followed") {
        outln!(
            "followed: {} renamed {} to {}",
            text(f, "by"),
            text(f, "from"),
            text(f, "to")
        );
    }
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    outln!(
        "{} to ours, {}, {}{}",
        count(changes.len(), "change"),
        count(list(v, "conflicts").len(), "conflict"),
        count(list(v, "problems").len(), "problem"),
        match (text(v, "out"), text(v, "not_written")) {
            ("", "") => " (tried only: -o OUT writes it)".to_string(),
            ("", why) => format!("; not written: {why}"),
            (out, _) => format!("; written to {out}"),
        }
    );
}

/// The project at `path` in the common ancestor of two revisions and in both, in a temporary
/// folder.
fn revisions(
    ours: &str,
    theirs: &str,
    path: &str,
) -> Result<(bicraft_env::scratch::Scratch, [String; 3]), Failure> {
    for r in [ours, theirs] {
        if r.starts_with('-') {
            return Err(usage(format!("`{r}` is not a revision")));
        }
    }
    let top = git_line(None, &["rev-parse", "--show-toplevel"])?;
    let prefix = git_line(None, &["rev-parse", "--show-prefix"])?;
    let full = repo_path(&top, &prefix, path)?;
    if full.is_empty() {
        return Err(usage("merge --git needs a PATH below the repository root"));
    }
    let base = git_line(None, &["merge-base", "--end-of-options", ours, theirs])
        .map_err(|_| usage(format!("`{ours}` and `{theirs}` have no common ancestor")))?;
    let dir = bicraft_env::scratch::Scratch::new("merge")
        .map_err(|e| (USAGE_ERROR, format!("cannot create a temporary folder: {e}")))?;
    let mut out = Vec::new();
    for (rev, name) in [(base.as_str(), "base"), (ours, "ours"), (theirs, "theirs")] {
        let at = materialize(top.as_ref(), rev, &full, &dir.join(name))?
            .ok_or_else(|| usage(format!("{path} does not exist at {rev}")))?;
        out.push(at.to_string_lossy().into_owned());
    }
    let paths = <[String; 3]>::try_from(out).map_err(|_| usage("merge --git reads three versions"))?;
    Ok((dir, paths))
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
        Ok(v) => Ok(report(name, &v)),
        Err(e) => {
            errln!("bicraft: {name}: {e}; merging it line by line");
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
