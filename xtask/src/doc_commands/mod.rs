//! `cargo xtask doc-commands`: what the public documents say to run works. The `bicraft-cli` lines
//! and the MCP calls of the README, `docs/` and `skills/` are run on synthetic files in a temporary
//! folder, and the commands, options and parameters named in the text, in `bicraft-cli help` and in
//! each command's own documentation are checked against what the program accepts, and the buttons
//! named in the user guide against the interface (docs/dev/checks.md, "The documented commands").
//!
//! Role: validate command (cli, mcp)

mod extract;
mod fixture;
mod guide;
mod mcp;
mod run;
mod server;
mod shell;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use extract::{Item, Param, What};
use run::Runner;
use shell::Word;

const USAGE: &str = "\
usage: cargo xtask doc-commands [--bin PATH] [--only TEXT] [--list]

  --bin PATH   the bicraft-cli to check with (default: `cargo build -p bicraft-cli`)
  --only TEXT  the documents whose path holds TEXT
  --list       also print each example with what was done with it
";

/// An option no command has: a command that complains about it has accepted what came before.
const NO_SUCH: &str = "--no-such-option";
const NO_SUCH_PARAM: &str = "no_such_parameter";

/// Defects of the program this check found, each in its gap: a document may name the parameter, or
/// the command takes one that does not exist (`*`): the command, its `kind`, the parameter. An entry that no longer applies fails.
const KNOWN: &[(&str, &str, &str)] = &[
    ("source.navigate", "spark", "hierarchical"), // G476
    ("view.interact", "", "*"),                   // G476
];

/// Parameters whose value says which others a command takes.
const KINDS: &[&str] = &["kind", "action"];

/// Commands that serve until they are stopped.
const SERVES: &[&str] = &["view", "serve", "controller", "lsp"];

/// The table that holds every option of `bicraft-cli serve`.
const SETTINGS: &str = "docs/server/settings.md";

/// Pages a program writes from the registry.
const GENERATED: &[&str] = &["docs/agents/commands-ui.md", crate::command_reference::DOC];

/// Commands whose exit code 1 is an answer ("some are unused", "conflicts are left"), not a failure.
const VERDICTS: &[&str] = &["unused", "merge"];

/// Second words that are part of the command's name.
const SECOND: &[(&str, &[&str])] = &[
    ("env", &["apply", "check"]),
    ("serve", &["token", "create", "hash", "embed", "embed-secret"]),
    ("setup", &["doctor", "uninstall"]),
    ("sources", &["rebase"]),
    ("visual", &["build", "export", "new", "pack"]),
];

pub fn cmd(args: &[String]) -> Result<(), String> {
    let (mut bin, mut only, mut list) = (None, String::new(), false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--bin" => bin = Some(PathBuf::from(it.next().ok_or("--bin needs a path")?)),
            "--only" => only = it.next().ok_or("--only needs a text")?.replace('\\', "/"),
            "--list" => list = true,
            _ => return Err(format!("doc-commands: unknown argument `{a}`\n\n{USAGE}")),
        }
    }
    let bin = match bin {
        Some(b) => std::path::absolute(&b).map_err(|e| e.to_string())?,
        None => build()?,
    };
    let root = crate::root();
    let scratch = bicraft_env::scratch::Scratch::new("doc-commands").map_err(|e| e.to_string())?;
    let mut check = Check::new(bin, &scratch, list)?;
    let mut all = String::new();
    let phrases = guide::phrases(&root)?;
    if only.is_empty() {
        check.own_help();
        check.own_docs();
    }
    for doc in documents(&root)?.iter().filter(|d| d.contains(&only)) {
        let text = std::fs::read_to_string(root.join(doc)).map_err(|e| format!("{doc}: {e}"))?;
        // (the parameters page is the commands' own text, which `own_docs` checks)
        if doc != crate::command_reference::DOC {
            check.document(doc, &text)?;
        }
        if doc.starts_with(guide::PAGES) {
            for (line, name) in guide::unknown(&text, &phrases) {
                check
                    .problems
                    .push(format!("{doc}:{line}: the interface has no `{name}`"));
            }
        }
        if doc == SETTINGS {
            check.settings(&text);
        }
        // the generated pages hold every command by themselves
        if !GENERATED.contains(&doc.as_str()) {
            all += &text;
        }
    }
    if only.is_empty() {
        check.unwritten(&all);
    }
    check.report()
}

pub fn build() -> Result<PathBuf, String> {
    crate::run_cargo(&["build", "--locked", "-p", "bicraft-cli"])?;
    let meta = crate::metadata()?;
    let dir = meta
        .get("target_directory")
        .and_then(Value::as_str)
        .ok_or("cargo metadata: no target_directory")?;
    Ok(Path::new(dir)
        .join("debug")
        .join(format!("bicraft-cli{}", std::env::consts::EXE_SUFFIX)))
}

/// The documents a user reads. The plans, the gaps and the history tell what was, and are left out.
fn documents(root: &Path) -> Result<Vec<String>, String> {
    let mut out = vec!["README.md".to_owned()];
    let mut dirs = vec![root.join("docs"), root.join("skills")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let p = e.map_err(|e| e.to_string())?.path();
            let rel = p.strip_prefix(root).unwrap_or(&p);
            let rel = rel.to_string_lossy().replace('\\', "/");
            if p.is_dir() && rel != "docs/history" {
                dirs.push(p);
            } else if rel.ends_with(".md") && !rel.starts_with("docs/gaps") {
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

struct Check<'a> {
    run: Runner,
    scratch: &'a Path,
    mcp: mcp::Client,
    help: String,
    /// The parameters each engine command accepts, from its own refusal of another one.
    commands: BTreeMap<String, BTreeSet<String>>,
    /// Those of each MCP tool, from its schema.
    tools: BTreeMap<String, BTreeSet<String>>,
    /// Each command's own documentation.
    docs: BTreeMap<String, String>,
    /// The answers of [`Check::refused`].
    options: BTreeMap<(Vec<String>, String), bool>,
    /// The answers of [`Check::accepts`].
    params: BTreeMap<(String, String, String), bool>,
    problems: Vec<String>,
    list: bool,
    ran: usize,
    checked: usize,
    /// The server that the document's last `bicraft-cli serve` line started.
    served: Option<server::Served>,
    /// Examples not run, by what they need.
    left: BTreeMap<String, usize>,
}

impl<'a> Check<'a> {
    fn new(bin: PathBuf, scratch: &'a Path, list: bool) -> Result<Check<'a>, String> {
        let run = Runner {
            bin,
            home: scratch.join("home"),
        };
        let files = scratch.join("files");
        for d in [&run.home, &files] {
            std::fs::create_dir(d).map_err(|e| e.to_string())?;
        }
        fixture::write(&run, &files)?;
        let help = run.ok(&files, &["help"])?;
        let mcp_dir = scratch.join("mcp");
        copy(&files, &mcp_dir)?;
        let mut mcp = mcp::Client::start(run.command(&mcp_dir, &["mcp"]))?;
        let (commands, docs, unchecked) = registry(&mut mcp)?;
        let tools = tools(&mut mcp)?;
        Ok(Check {
            run,
            scratch,
            mcp,
            help,
            commands,
            tools,
            docs,
            options: BTreeMap::new(),
            params: BTreeMap::new(),
            problems: unchecked,
            list,
            ran: 0,
            checked: 0,
            served: None,
            left: BTreeMap::new(),
        })
    }

    /// Every option of `bicraft-cli help` is one its command accepts.
    fn own_help(&mut self) {
        for (cmd, options) in help_options(&self.help) {
            for o in options {
                self.checked += 1;
                if self.refused(&cmd, &o) {
                    self.problems
                        .push(format!("bicraft-cli help: `{}` refuses `{o}`", cmd.join(" ")));
                }
            }
        }
    }

    /// Every parameter in a command's own documentation is accepted, and each accepted one is there.
    fn own_docs(&mut self) {
        let docs = self.docs.clone();
        for (id, doc) in &docs {
            let written = doc.split_once('{').map(|(_, t)| extract::members(t));
            if let Err(e) = self.call(id, &written.unwrap_or_default()) {
                self.problems.push(format!("bicraft-cli describe {id}: {e}"));
            }
            // "as partition.set", "visual.format's settings": described there
            let others = docs.iter().filter(|(o, _)| has_word(doc, o));
            let there: Vec<&String> = others.map(|(_, d)| d).collect();
            for k in self.commands.get(id).into_iter().flatten() {
                if !has_word(doc, k) && !there.iter().any(|d| has_word(d, k)) {
                    self.problems.push(format!(
                        "bicraft-cli describe {id}: `{k}` is accepted and not described"
                    ));
                }
            }
        }
    }

    /// Every command of the engine and of `bicraft-cli` is in one of the documents.
    fn unwritten(&mut self, all: &str) {
        let ids = self.docs.keys().cloned();
        let own = help_options(&self.help).into_iter().map(|(c, _)| {
            let known = c.iter().skip(1).filter(|w| second(&c, w));
            let mut name = vec!["bicraft-cli".to_owned()];
            name.extend(c.first().cloned());
            name.extend(known.cloned());
            name.join(" ")
        });
        for name in ids.chain(own) {
            self.checked += 1;
            if !has_word(all, &name) {
                self.problems.push(format!("`{name}` is in no document"));
            }
        }
    }

    /// Every option of `bicraft-cli serve` is in the table of the settings.
    fn settings(&mut self, text: &str) {
        for o in missing_settings(&self.help, text) {
            self.problems
                .push(format!("{SETTINGS}: `{o}` of `bicraft-cli serve` is not there"));
        }
    }

    fn document(&mut self, doc: &str, text: &str) -> Result<(), String> {
        let items = extract::items(text);
        // a document's examples follow one another, in a folder of their own
        let dir = self.scratch.join("doc");
        let runs = items
            .iter()
            .any(|i| matches!(i.what, What::Cli { .. } | What::Curl { .. } | What::Steps(_)));
        if runs {
            copy(&self.scratch.join("files"), &dir)?;
            if doc.starts_with(guide::PAGES) {
                copy(&crate::root().join(guide::DATA), &dir)?;
            }
        }
        for i in &items {
            let done = match &i.what {
                What::Cli { text, output } => self.cli(&dir, i, text, output.as_deref()),
                What::Curl { text, answer } => self.curl(&dir, text, answer.as_deref()),
                What::Steps(v) => self.steps(&dir, i, v),
                What::CliMention(t) => self.mention(t),
                What::Call { id, params } => self.call(id, params),
            };
            if let Err(e) = &done {
                self.problems.push(format!("{doc}:{}: {e}", i.line));
            }
            if self.list
                && let What::Cli { text, .. } | What::Curl { text, .. } = &i.what
            {
                let what = done.unwrap_or("FAILED");
                println!("{doc}:{}: {what}: {}", i.line, text.replace('\n', " "));
            }
        }
        self.served = None;
        if runs {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        Ok(())
    }

    /// Whether `cmd` refuses the option `o` as one it does not have.
    fn refused(&mut self, cmd: &[String], o: &str) -> bool {
        let key = (cmd.to_vec(), o.to_owned());
        if let Some(r) = self.options.get(&key) {
            return *r;
        }
        // twice: some commands take their first word as a path, whatever it is
        let mut args: Vec<&str> = cmd.iter().map(String::as_str).collect();
        args.extend([o, o, NO_SUCH]);
        let refused = self
            .run
            .run(&self.scratch.join("home"), &args, true)
            .is_ok_and(|r| {
                let first = r.err.lines().next().unwrap_or_default();
                ["unknown option", "unknown argument", "unexpected argument"]
                    .iter()
                    .any(|e| first.contains(e))
                    && !first.contains(NO_SUCH)
                    && has_word(first, o)
            });
        self.options.insert(key, refused);
        refused
    }

    /// Checks the command and the options of a line, whatever its values are.
    fn line(&mut self, words: &[Word]) -> Result<Vec<String>, String> {
        let bare: Vec<String> = words
            .iter()
            .skip(1)
            .flat_map(|w| match w.quoted {
                true => vec![w.text.clone()],
                false => w
                    .text
                    .split(['[', ']', '|', '(', ')'])
                    .map(|p| p.trim_end_matches(['…', '.', ',']).to_owned())
                    .filter(|p| !p.is_empty())
                    .collect(),
            })
            .collect();
        let mut it = bare.iter();
        let Some(first) = it.next() else {
            return Ok(Vec::new());
        };
        if first.starts_with('-') || first == "help" {
            return Ok(vec![first.clone()]);
        }
        if first.starts_with(|c: char| !c.is_ascii_lowercase()) {
            return Ok(Vec::new()); // `bicraft-cli …`, `bicraft-cli METHOD`
        }
        if !self.help.contains(&format!("bicraft-cli {first}")) {
            return Err(format!("`bicraft-cli help` has no `{first}`"));
        }
        let mut cmd = vec![first.clone()];
        for w in it.take(2) {
            if second(&cmd, w) {
                cmd.push(w.clone());
            }
        }
        for o in bare.iter().filter(|w| w.starts_with("--") && w.len() > 2) {
            let o = o.split('=').next().unwrap_or(o);
            if self.refused(&cmd, o) {
                return Err(format!("`bicraft-cli {}` has no option `{o}`", cmd.join(" ")));
            }
        }
        Ok(cmd)
    }

    fn mention(&mut self, text: &str) -> Result<&'static str, String> {
        self.checked += 1;
        // a line cut in the text may end in a quote
        let words = shell::parse(text).map(|l| l.words).unwrap_or_default();
        self.line(&words).map(|_| "checked")
    }

    fn cli(
        &mut self,
        dir: &Path,
        item: &Item,
        text: &str,
        output: Option<&str>,
    ) -> Result<&'static str, String> {
        let line = shell::parse(text)?;
        let cmd = self.line(&line.words)?;
        if let Some(n) = &item.needs {
            let mut lacks = n.as_str();
            if n == "server" && cmd == ["serve"] {
                // the one before it goes first
                self.served = None;
                match server::arguments(&line.words) {
                    Ok(args) => {
                        self.served = Some(server::start(&self.run, dir, &args)?);
                        self.ran += 1;
                        return Ok("started");
                    }
                    Err(why) => lacks = why,
                }
            }
            return Ok(self.leave(lacks));
        }
        if synopsis(&line.words) {
            self.checked += 1;
            return Ok("checked");
        }
        let first = cmd.first().map_or("", String::as_str);
        let args: Vec<&str> = line
            .words
            .iter()
            .skip(1)
            .map(|w| w.text.as_str())
            // no browser for a check
            .filter(|a| !(SERVES.contains(&first) && *a == "--open"))
            .collect();
        let serves = SERVES.contains(&first) && cmd.len() == 1;
        let r = self.run.run(dir, &args, serves)?;
        self.ran += 1;
        let fine = match r.code {
            None | Some(0) => true,
            Some(1) => line.any_exit || VERDICTS.contains(&first) || args.contains(&"--exit-code"),
            Some(_) => line.any_exit,
        };
        if !fine {
            let said = r.err.trim();
            let said = if said.is_empty() { r.out.trim() } else { said };
            return Err(format!(
                "exit code {}: {}\n    {}",
                r.code.unwrap_or_default(),
                text.replace('\n', "\n    "),
                said.lines().take(6).collect::<Vec<_>>().join("\n    ")
            ));
        }
        if let Some(f) = &line.stdout {
            std::fs::write(dir.join(f), &r.out).map_err(|e| format!("{f}: {e}"))?;
        }
        if let Some(shown) = output {
            let gone = missing(shown, &format!("{}{}", r.out, r.err));
            if !gone.is_empty() {
                return Err(format!(
                    "the output shown has {} and `{text}` does not print it",
                    gone.join(", ")
                ));
            }
        }
        Ok(if serves { "started" } else { "run" })
    }

    fn leave(&mut self, needs: &str) -> &'static str {
        *self.left.entry(format!("needs {needs}")).or_default() += 1;
        "not run"
    }

    /// Sends the line to the server started before it in the document.
    fn curl(&mut self, dir: &Path, text: &str, answer: Option<&str>) -> Result<&'static str, String> {
        let Some(served) = self.served.as_ref().filter(|_| server::is_here(text)) else {
            return Ok(self.leave("a server on the network"));
        };
        let said = served.ask(dir, text).map_err(|e| format!("{text}\n    {e}"))?;
        self.ran += 1;
        let gone = answer.map_or_else(Vec::new, |a| missing(a, &said));
        match gone.is_empty() {
            true => Ok("run"),
            false => Err(format!(
                "the answer shown has {} and `{text}` does not give it: {said}",
                gone.join(", ")
            )),
        }
    }

    /// Runs the steps as one batch on the shop's project, opened again for each block.
    fn steps(&mut self, dir: &Path, item: &Item, v: &Value) -> Result<&'static str, String> {
        let steps = extract::steps(v).ok_or("the JSON of the call does not parse")?;
        if item.needs.is_some() || v.to_string().contains("\"<") {
            for (id, params) in &steps {
                let params = params.as_object().into_iter().flatten();
                let params: Vec<Param> = params
                    .map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned)))
                    .collect();
                self.call(id, &params)?;
            }
            return Ok("checked");
        }
        let file = dir.join("Sales.pbip");
        self.mcp
            .tool("open_file", json!({"path": file, "data_root": dir}))?;
        let batch = match v.get("commands") {
            Some(c) => json!({"commands": c}),
            None => json!({"commands": [v]}),
        };
        self.ran += 1;
        self.mcp.tool("batch", batch).map(|_| "run")
    }

    fn call(&mut self, id: &str, params: &[Param]) -> Result<&'static str, String> {
        let bad = if self.commands.contains_key(id) {
            let mut bad = None;
            for (k, _) in params {
                if !self.accepts(id, params, k)? {
                    bad = Some(k);
                    break;
                }
            }
            bad
        } else if let Some(accepted) = self.tools.get(id) {
            // `add_column` is also a step of the Power Query editor
            let step = self.docs.get("query.apply_step").is_some_and(|d| has_word(d, id));
            params
                .iter()
                .map(|(k, _)| k)
                .find(|k| !step && !accepted.contains(*k))
        } else {
            return Ok("not a command"); // a member of a snapshot, a function of a formula
        };
        self.checked += 1;
        match bad {
            Some(k) => Err(format!("`{id}` has no parameter `{k}`")),
            None => Ok("checked"),
        }
    }

    /// Whether the command `id` takes the parameter `k`. Some take more than their first refusal
    /// lists, or others for each `kind`, so it is asked with that parameter alone.
    fn accepts(&mut self, id: &str, params: &[Param], k: &str) -> Result<bool, String> {
        if self.commands.get(id).is_some_and(|a| a.contains(k)) {
            return Ok(true);
        }
        let kind = params
            .iter()
            .find(|(n, _)| KINDS.contains(&n.as_str()))
            .and_then(|(n, v)| Some((n.clone(), v.clone()?)));
        let of = kind.as_ref().map_or("", |(_, v)| v.as_str());
        let known = KNOWN.contains(&(id, of, k));
        let key = (id.to_owned(), of.to_owned(), k.to_owned());
        if let Some(a) = self.params.get(&key) {
            return Ok(*a);
        }
        // a parameter read apart from the others (`expected_expression`) is one only with a value
        let accepted = [Value::Null, json!("")].into_iter().any(|value| {
            let mut p = json!({k: value});
            if let (Some((n, v)), Some(o)) = (&kind, p.as_object_mut()) {
                o.insert(n.clone(), json!(v));
            }
            let said = self.mcp.tool("run_command", json!({"command": id, "params": p}));
            !said.is_err_and(|e| e.contains(&format!("unknown parameter `{k}`")))
        });
        if known && accepted {
            self.problems.push(format!(
                "`{id}` takes `{k}` now: drop it from `KNOWN` (xtask/src/doc_commands)"
            ));
        }
        self.params.insert(key, accepted || known);
        Ok(accepted || known)
    }

    fn report(mut self) -> Result<(), String> {
        self.problems.sort();
        self.problems.dedup();
        for p in &self.problems {
            println!("{p}");
        }
        let left: Vec<String> = self.left.iter().map(|(why, n)| format!("{n} {why}")).collect();
        println!(
            "doc-commands: {} example(s) run, {} mention(s) checked, not run: {}",
            self.ran,
            self.checked,
            if left.is_empty() {
                "none".to_owned()
            } else {
                left.join(", ")
            }
        );
        match self.problems.len() {
            0 => Ok(()),
            n => Err(format!("doc-commands: {n} problem(s)")),
        }
    }
}

type Registry = (
    BTreeMap<String, BTreeSet<String>>,
    BTreeMap<String, String>,
    Vec<String>,
);

/// Each command's accepted parameters (its refusal of one that does not exist lists them), its
/// documentation, and the commands that do not say.
fn registry(mcp: &mut mcp::Client) -> Result<Registry, String> {
    mcp.tool("open_file", json!({"path": "Sales.pbip"}))?;
    let report = mcp.tool("report_summary", json!({}))?;
    let named = |at: &str| report.pointer(at).cloned().unwrap_or(Value::Null);
    let (page, visual) = (named("/pages/1/name"), named("/pages/1/visuals/0/name"));
    let phone = json!({"page": page, "visual": visual, "x": 0, "y": 0, "width": 300, "height": 200});
    mcp.tool(
        "run_command",
        json!({"command": "visual.mobile", "params": phone}),
    )?;
    let list = mcp.tool("list_commands", json!({"detail": true}))?;
    let (mut accepted, mut docs, mut silent) = (BTreeMap::new(), BTreeMap::new(), Vec::new());
    for c in list
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let id = text("id");
        docs.insert(id.clone(), text("params"));
        let mut ask = |p: Value| mcp.tool("run_command", json!({"command": id, "params": p}));
        let mut said = ask(json!({NO_SUCH_PARAM: 1}));
        if !said.as_ref().is_err_and(|e| e.contains(NO_SUCH_PARAM)) {
            // those that look at what they are about first
            let about = json!({NO_SUCH_PARAM: 1, "page": page, "visual": visual, "action": "reset"});
            said = ask(about);
        }
        match said.as_ref().err().and_then(|e| e.split_once("(expected: ")) {
            Some((_, l)) => {
                let l = l.split(')').next().unwrap_or_default();
                let keys = l.split(", ").filter(|k| *k != "none").map(str::to_owned);
                accepted.insert(id, keys.collect());
            }
            None if KNOWN.contains(&(id.as_str(), "", "*")) => {}
            None => silent.push(format!(
                "bicraft-cli run --cmd {id}: an unknown parameter is not refused as one ({})",
                said.map_or_else(|e| e, |_| "it ran".to_owned())
            )),
        }
    }
    Ok((accepted, docs, silent))
}

fn tools(mcp: &mut mcp::Client) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let list = mcp.request("tools/list", json!({}))?;
    Ok(list
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?.to_owned();
            let props = t.pointer("/inputSchema/properties")?.as_object()?;
            Some((name, props.keys().cloned().collect()))
        })
        .collect())
}

/// Whether `w` goes on the name of the command `cmd`: `serve token create`.
fn second(cmd: &[String], w: &str) -> bool {
    SECOND
        .iter()
        .any(|(c, s)| cmd.first().is_some_and(|f| f == c) && s.contains(&w))
}

/// The commands of `bicraft-cli help` with their options, one entry per form.
fn help_options(help: &str) -> Vec<(Vec<String>, BTreeSet<String>)> {
    let mut out: Vec<(Vec<String>, BTreeSet<String>)> = Vec::new();
    for l in help.lines().take_while(|l| !l.starts_with("Exit codes")) {
        let start = l.strip_prefix("  bicraft-cli ");
        if let Some(rest) = start {
            let cmd = rest
                .split_whitespace()
                .take_while(|w| w.starts_with(|c: char| c.is_ascii_lowercase()) && !w.contains('|'))
                .map(str::to_owned)
                .collect();
            out.push((cmd, BTreeSet::new()));
        }
        // a form goes on with what is in brackets, a name in capitals before it or not; the other lines
        // explain, and name options of other commands
        let l = l.trim_start();
        let goes_on = l.starts_with(['[', '('])
            || l.split_once(' ')
                .is_some_and(|(w, rest)| placeholder(w) && rest.starts_with('['));
        if let Some((_, options)) = out.last_mut().filter(|_| goes_on || start.is_some()) {
            options.extend(
                l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                    .filter(|w| w.starts_with("--") && w.len() > 2)
                    .map(str::to_owned),
            );
        }
    }
    out
}

/// Whether the words show a form and not a call: `[--open]`, `PATH`, `…`, `<file>`, `$dir`.
fn synopsis(words: &[Word]) -> bool {
    words.iter().filter(|w| !w.quoted).any(|w| {
        let t = w.text.as_str();
        t.contains(['…', '<', '$', '%', '[']) || t.contains("...") || placeholder(t)
    })
}

/// `PATH`, `REV1`, `DIR/OUT.pbix`: a name in capitals. `HEAD` is git's.
fn placeholder(w: &str) -> bool {
    w.split('/').any(|part| {
        let stem = part.split('.').next().unwrap_or_default();
        stem.len() > 1
            && stem != "HEAD"
            && stem.starts_with(|c: char| c.is_ascii_uppercase())
            && stem
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

/// What the output shown in a document has and the real one has not: the names of its JSON
/// members, or for text the first word of its lines.
fn missing(shown: &str, printed: &str) -> Vec<String> {
    let names = |s: &str| -> BTreeSet<String> {
        let mut parts = s.split('"');
        let mut out = BTreeSet::new();
        parts.next();
        while let (Some(name), Some(after)) = (parts.next(), parts.next()) {
            if after.trim_start().starts_with(':') {
                out.insert(format!("\"{name}\""));
            }
        }
        out
    };
    let words = |s: &str| -> BTreeSet<String> {
        s.lines()
            .filter_map(|l| l.split_whitespace().next())
            // a count is the model's
            .filter(|w| w.parse::<f64>().is_err())
            .map(str::to_owned)
            .collect()
    };
    let shown_names = names(shown);
    let (shown, printed) = match shown_names.is_empty() {
        false => (shown_names, names(printed)),
        true => (words(shown), words(printed)),
    };
    shown.difference(&printed).cloned().collect()
}

/// The options `help` gives `bicraft-cli serve` that no row of the table in `text` names.
fn missing_settings(help: &str, text: &str) -> Vec<String> {
    let rows: String = text
        .lines()
        .filter(|l| l.starts_with('|'))
        .flat_map(|l| [l, "\n"])
        .collect();
    help_options(help)
        .into_iter()
        .filter(|(cmd, _)| *cmd == ["serve"])
        .flat_map(|(_, options)| options)
        .filter(|o| !has_word(&rows, o))
        .collect()
}

/// Whether `text` holds `word` on its own.
fn has_word(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.match_indices(word).any(|(at, _)| {
        let before = text.get(..at).and_then(|t| t.chars().next_back());
        let after = text.get(at + word.len()..).and_then(|t| t.chars().next());
        !before.is_some_and(part) && !after.is_some_and(part)
    })
}

/// Copies a folder.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let e = |e: std::io::Error| format!("{}: {e}", from.display());
    std::fs::create_dir_all(to).map_err(e)?;
    for f in std::fs::read_dir(from).map_err(e)? {
        let f = f.map_err(e)?;
        let to = to.join(f.file_name());
        if f.path().is_dir() {
            copy(&f.path(), &to)?;
        } else {
            std::fs::copy(f.path(), to).map_err(e)?;
        }
    }
    Ok(())
}
