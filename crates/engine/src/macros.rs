//! The commands of macros (docs/macros.md): `macro.record` and `macro.stop` note what the user does
//! (`macro_record.rs`), `macro.save`, `macro.list`, `macro.get`, `macro.edit` and `macro.remove` keep
//! it as files (`macro_file.rs`), `macro.check` and `macro.run` play it (`macro_run.rs`).
//!
//! Role: load command
//!
//! A macro is the user's, not the report's: one JSON file each in the user's settings folder
//! (`macros`, or the folder `BICRAFT_MACROS_DIR` names), or in the `macros` folder of a server's
//! workspace, which its editors share. A file put there by hand is listed too. Nothing runs by
//! itself: a macro is played when `macro.run` names it. Three come with BIcraft.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::macro_file::{
    Ask, MAX_BYTES, MAX_TEXT, Macro, Step, Target, Where, allowed, check_answer, check_name, details, fits,
    given_by,
};
use crate::params::{allow, change_str, opt_bool, opt_str, str_param};
use crate::{Session, find_command, macro_record, macro_run};

/// Environment variable naming the macros' folder.
const DIR_ENV: &str = "BICRAFT_MACROS_DIR";
const FOLDER: &str = "macros";
/// Most files read in the folder.
const MAX_FILES: usize = 500;
/// The macros that come with BIcraft, recorded with it (`tests/commands/macro_tests.rs`).
const GIVEN: &[&str] = &[
    include_str!("macros/one-look-for-tables.json"),
    include_str!("macros/five-measures.json"),
    include_str!("macros/house-pages.json"),
];

/// A macro and where it is.
struct Kept {
    what: Macro,
    /// `None`: one of BIcraft's own.
    file: Option<PathBuf>,
}

/// Where this session's macros are.
fn folder(s: &Session) -> Result<PathBuf, String> {
    if let Some(c) = s.server_config() {
        return c
            .resolve(FOLDER)
            .map_err(|e| format!("the workspace's `{FOLDER}` folder: {e}"));
    }
    if let Some(base) = &s.kept_folder {
        return Ok(base.join(FOLDER));
    }
    if cfg!(test) {
        return Err("a test names its own folder (set_kept_folder)".into());
    }
    bicraft_env::app_subdir(bicraft_env::Folder::Config, FOLDER, DIR_ENV)
        .ok_or_else(|| format!("this user has no settings folder: name one in {DIR_ENV}"))
}

fn explain(path: &Path, e: &std::io::Error) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    format!("{}: {}", name.to_string_lossy(), bicraft_env::files::explain(e))
}

/// Reads a macro's file: a regular one, of a macro's size.
fn read(path: &Path) -> Result<Macro, String> {
    let meta = std::fs::metadata(path).map_err(|e| explain(path, &e))?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    let mut bytes = Vec::new();
    let most = u64::try_from(MAX_BYTES).unwrap_or(u64::MAX).saturating_add(1);
    std::fs::File::open(path)
        .and_then(|f| f.take(most).read_to_end(&mut bytes))
        .map_err(|e| explain(path, &e))?;
    Macro::from_bytes(&bytes)
}

/// The macros' files, in the order of their names.
fn files(s: &Session) -> Vec<PathBuf> {
    let Some(entries) = folder(s).ok().and_then(|d| std::fs::read_dir(d).ok()) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        // (a link would leave the folder)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
        .take(MAX_FILES)
        .collect();
    out.sort();
    out
}

fn given() -> impl Iterator<Item = Macro> {
    GIVEN.iter().filter_map(|t| Macro::from_bytes(t.as_bytes()).ok())
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The macro called `name`: the user's own first.
fn find(s: &Session, name: &str) -> Result<Kept, String> {
    let mut names = Vec::new();
    for file in files(s) {
        if let Ok(what) = read(&file) {
            if same(&what.name, name) {
                return Ok(Kept {
                    what,
                    file: Some(file),
                });
            }
            names.push(what.name);
        }
    }
    for what in given() {
        if same(&what.name, name) {
            return Ok(Kept { what, file: None });
        }
        names.push(what.name);
    }
    Err(crate::not_found::with_names(
        format!("no macro named {}", crate::not_found::quoted(name)),
        name,
        "macros",
        names.iter().map(String::as_str),
    ))
}

/// The name of a new file for macro `name`: its letters and digits, and a mark of the whole name,
/// so that two names never give one file and none is a name the system keeps for itself.
fn file_name(name: &str) -> String {
    let mut stem = String::new();
    for c in name.chars().take(40) {
        if c.is_ascii_alphanumeric() {
            stem.push(c.to_ascii_lowercase());
        } else if !stem.ends_with('-') && !stem.is_empty() {
            stem.push('-');
        }
    }
    let mark = name
        .trim()
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("macro-{}-{:08x}.json", stem.trim_matches('-'), mark & 0xffff_ffff)
}

/// Writes `m` in the user's folder; `over`: the file it takes the place of.
fn write(s: &Session, m: &Macro, over: Option<&Path>) -> Result<PathBuf, String> {
    let bytes = m.bytes()?;
    // what is written is what can be read back
    Macro::from_bytes(&bytes)?;
    let dir = folder(s)?;
    let file = over.map_or_else(|| dir.join(file_name(&m.name)), Path::to_path_buf);
    bicraft_env::files::create_dirs(&dir)
        .and_then(|_made| {
            if s.server_config().is_some() {
                bicraft_env::files::replace(&file, &bytes)
            } else {
                bicraft_env::files::replace_private(&file, &bytes)
            }
        })
        .map_err(|e| explain(&file, &e))?;
    Ok(file)
}

/// Keeps `m`: over the user's macro of the same name when `replace` says so.
fn keep(s: &Session, m: &Macro, replace: bool) -> Result<PathBuf, String> {
    let own = find(s, &m.name).ok().and_then(|k| k.file);
    if own.is_some() && !replace {
        return Err(format!(
            "there is a macro named {} already: pass replace: true, or another name",
            crate::not_found::quoted(&m.name)
        ));
    }
    write(s, m, own.as_deref())
}

/// A file as this session's caller may know it.
fn shown(s: &Session, file: &Path) -> String {
    match s.server_config() {
        Some(c) => c.shown(file),
        None => file.display().to_string(),
    }
}

/// A macro given in the parameters, held to a file's size.
fn inline(v: &Value) -> Result<Macro, String> {
    let size = serde_json::to_vec(v).map_or(usize::MAX, |b| b.len());
    if size > MAX_BYTES {
        return Err(format!("the macro is larger than {} KB", MAX_BYTES / 1024));
    }
    Macro::parse(v)
}

/// The macro a command is given: `macro` itself, or the one called `name`.
fn asked(s: &Session, p: &Value) -> Result<Macro, String> {
    match p.get("macro").filter(|v| !v.is_null()) {
        Some(_) if opt_str(p, "name")?.is_some() => Err("pass `name` or `macro`, not both".into()),
        Some(m) => inline(m),
        None => Ok(find(s, str_param(p, "name")?)?.what),
    }
}

/// Longest value of a step given to be changed, in bytes of JSON.
const MAX_SHOWN: usize = 4_000;

/// A step as the list of steps shows it.
fn step_json(step: &Step, index: usize, ask: &[Ask]) -> Value {
    let label = find_command(&step.command).map_or(step.command.as_str(), |c| c.place.label);
    let details: Vec<Value> = details(&step.params, ask)
        .into_iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect();
    // each value as it is written, to be changed (a picture or a pasted visual is not read by people)
    let values: Vec<Value> = step
        .params
        .iter()
        .map(|(k, v)| {
            let mut one = json!({"name": k});
            if v.to_string().len() <= MAX_SHOWN {
                one["value"] = v.clone();
            }
            one
        })
        .collect();
    let choices: Vec<Value> = choices(step)
        .into_iter()
        .map(|t| match t {
            Some(t) => json!({"target": t.json(), "say": t.say()}),
            None => json!({"target": null, "say": "what was recorded"}),
        })
        .collect();
    json!({
        "step": index, "command": step.command, "label": label, "sentence": step.say(ask), "details": details,
        "values": values,
        "target": step.target.as_ref().map(Target::json), "targets": choices,
    })
}

/// The targets a step can take (`None`: the object it was recorded on), the one it has included.
fn choices(step: &Step) -> Vec<Option<Target>> {
    let Ok(cmd) = allowed(&step.command) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if step.target.is_none() || !step.recorded.is_empty() {
        out.push(None);
    }
    let of = match &step.target {
        Some(Target::Visuals { of, .. }) => of.clone(),
        _ => None,
    };
    let visuals = |of: Option<String>, on: Where| Target::Visuals { of, on };
    let mut all = vec![
        Target::Selected,
        Target::EachSelected,
        visuals(None, Where::CurrentPage),
        visuals(None, Where::EveryPage),
    ];
    if of.is_some() {
        all.extend([
            visuals(of.clone(), Where::CurrentPage),
            visuals(of, Where::EveryPage),
        ]);
    }
    all.extend([
        Target::CurrentPage,
        Target::EachPage,
        Target::Tables { name: "*".into() },
        Target::Fields {
            measures: false,
            table: "*".into(),
            name: "*".into(),
        },
        Target::Fields {
            measures: true,
            table: "*".into(),
            name: "*".into(),
        },
    ]);
    if let Some(t) = &step.target
        && !all.contains(t)
    {
        // a pattern of its own stands for the open one
        all.retain(|x| !matches!((x, t), (Target::Tables { .. }, Target::Tables { .. })));
        all.retain(|x| {
            !matches!((x, t), (Target::Fields { measures: a, .. }, Target::Fields { measures: b, .. }) if a == b)
        });
        all.push(t.clone());
    }
    let visual_step = fits(cmd, &Target::EachSelected);
    out.extend(
        all.into_iter()
            // a page would leave the step without its visual
            .filter(|t| {
                !(visual_step && matches!(t, Target::CurrentPage | Target::EachPage))
                    || step.target.as_ref() == Some(t)
            })
            .filter(|t| fits(cmd, t) && (step.makes.is_empty() || !t.many()))
            .map(Some),
    );
    out
}

fn macro_json(s: &Session, m: &Macro) -> Value {
    let steps: Vec<Value> = m
        .steps
        .iter()
        .enumerate()
        .map(|(i, x)| step_json(x, i.saturating_add(1), &m.ask))
        .collect();
    let ask: Vec<Value> = m
        .ask
        .iter()
        .map(|a| {
            let mut v = a.json();
            if let Some(o) = v.as_object_mut() {
                let fits = macro_run::default_fits(s, a);
                o.insert("fits".into(), json!(fits.is_ok()));
                if let Err(e) = fits {
                    o.insert("problem".into(), json!(e));
                }
            }
            v
        })
        .collect();
    json!({"name": m.name, "description": m.description, "macro": m.json(), "steps": steps, "ask": ask})
}

/// `macro.record`.
pub(crate) fn record(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    macro_record::start(s)
}

/// `macro.stop {name?, replace?}`.
pub(crate) fn stop(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "replace"])?;
    let replace = opt_bool(p, "replace")?.unwrap_or(false);
    let name = opt_str(p, "name")?.map(check_name).transpose()?;
    if let Some(n) = name
        && !replace
        && find(s, n).is_ok_and(|k| k.file.is_some())
    {
        // the recording goes on: nothing of it is lost
        return Err(format!(
            "there is a macro named {} already: pass replace: true, or another name",
            crate::not_found::quoted(n)
        ));
    }
    let recording = macro_record::take(s)?;
    let kept = recording.clone();
    let (m, left_out) = recording.finish(s.model.as_ref(), name.unwrap_or("Recorded macro"));
    let mut out = macro_json(s, &m);
    let saved = match name {
        Some(_) if !m.steps.is_empty() => match keep(s, &m, replace) {
            Ok(file) => Some(shown(s, &file)),
            Err(e) => {
                macro_record::put_back(s, kept);
                return Err(e);
            }
        },
        _ => None,
    };
    if let Some(o) = out.as_object_mut() {
        o.insert("left_out".into(), json!(left_out));
        o.insert("saved".into(), json!(saved.is_some()));
        o.insert("file".into(), json!(saved));
    }
    Ok(out)
}

/// `macro.list {}`.
pub(crate) fn list(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let line = |m: &Macro, file: Option<&Path>| {
        json!({
            "name": m.name, "description": m.description, "steps": m.steps.len(), "asks": m.ask.len(),
            "given": file.is_none(), "file": file.map(|f| shown(s, f)),
        })
    };
    let (mut macros, mut unread) = (Vec::new(), Vec::new());
    let mut names: Vec<String> = Vec::new();
    for file in files(s) {
        match read(&file) {
            // (two files of one name: the first is the one the name finds)
            Ok(m) if names.iter().any(|n| same(n, &m.name)) => {
                unread.push(
                    json!({"file": shown(s, &file), "error": "another file holds a macro of this name"}),
                );
            }
            Ok(m) => {
                macros.push(line(&m, Some(&file)));
                names.push(m.name);
            }
            Err(e) => unread.push(json!({"file": shown(s, &file), "error": e})),
        }
    }
    macros.extend(
        given()
            .filter(|m| !names.iter().any(|n| same(n, &m.name)))
            .map(|m| line(&m, None)),
    );
    let dir = folder(s);
    Ok(json!({
        "macros": macros,
        "unread": unread,
        "folder": dir.as_ref().ok().map(|d| shown(s, d)),
        "recording": macro_record::state(s),
    }))
}

/// `macro.get {name | macro}`.
pub(crate) fn get(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "macro"])?;
    let m = asked(s, p)?;
    Ok(macro_json(s, &m))
}

/// `macro.save {macro | path, name?, replace?}`.
pub(crate) fn save(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["macro", "path", "name", "replace"])?;
    let mut m = match (
        p.get("macro").filter(|v| !v.is_null()),
        opt_str(p, "path")?.filter(|x| !x.is_empty()),
    ) {
        (Some(m), None) => inline(m)?,
        (None, Some(path)) => read(Path::new(path))?,
        _ => {
            return Err(
                "pass `macro` (what macro.stop or macro.get returned) or `path` (a macro's file)".into(),
            );
        }
    };
    if let Some(n) = opt_str(p, "name")? {
        m.name = check_name(n)?.to_string();
    }
    if m.steps.is_empty() {
        return Err("the macro has no step".into());
    }
    let file = keep(s, &m, opt_bool(p, "replace")?.unwrap_or(false))?;
    let mut out = macro_json(s, &m);
    if let Some(o) = out.as_object_mut() {
        o.insert("file".into(), json!(shown(s, &file)));
    }
    Ok(out)
}

/// `macro.remove {name}`.
pub(crate) fn remove(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name"])?;
    let k = find(s, str_param(p, "name")?)?;
    let file = k
        .file
        .ok_or("this macro comes with BIcraft: it cannot be removed")?;
    std::fs::remove_file(&file).map_err(|e| explain(&file, &e))?;
    Ok(json!({"removed": k.what.name}))
}

/// `macro.check {name | macro, page?, visuals?, values?, without?}`.
pub(crate) fn check(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "macro", "page", "visuals", "values", "without"])?;
    let m = asked(s, p)?;
    macro_run::check(s, &m, p)
}

/// `macro.run {name | macro, page?, visuals?, values?, without?}`.
pub(crate) fn run(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "macro", "page", "visuals", "values", "without"])?;
    let m = asked(s, p)?;
    macro_run::run(s, &m, p)
}

/// A whole number of `p`, from 1 to `max`.
fn place(p: &Value, key: &str, max: usize) -> Result<Option<usize>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=max).contains(n))
            .and_then(|n| n.checked_sub(1))
            .map(Some)
            .ok_or_else(|| format!("`{key}` is a whole number from 1 to {max}")),
    }
}

/// `macro.edit`: one change of a macro, checked whole before it is kept.
pub(crate) fn edit(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "macro",
            "step",
            "target",
            "set",
            "move_to",
            "remove",
            "question",
            "label",
            "default",
            "fixed",
            "new_name",
            "description",
        ],
    )?;
    let own = match p.get("macro").filter(|v| !v.is_null()) {
        Some(_) => None,
        None => {
            let k = find(s, str_param(p, "name")?)?;
            Some(
                k.file
                    .ok_or("this macro comes with BIcraft: save it under another name first (macro.save)")?,
            )
        }
    };
    let mut m = asked(s, p)?;
    let was = m.name.clone();
    if let Some(i) = place(p, "step", m.steps.len())? {
        edit_step(&mut m, i, p)?;
    } else if ["target", "set", "move_to", "remove"]
        .iter()
        .any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err("`step` says which step to change, from 1".into());
    }
    if let Some(id) = opt_str(p, "question")? {
        edit_question(&mut m, id, p)?;
    }
    if let Some(n) = opt_str(p, "new_name")? {
        m.name = check_name(n)?.to_string();
    }
    if let Some(d) = change_str(p, "description")? {
        m.description = d;
    }
    // questions no step asks any more go
    forget_unused(&mut m)?;
    let m = Macro::parse(&m.json())?;
    let mut out = macro_json(s, &m);
    if let Some(file) = own {
        if !same(&was, &m.name) && find(s, &m.name).is_ok_and(|k| k.file.is_some()) {
            return Err(format!(
                "there is a macro named {} already",
                crate::not_found::quoted(&m.name)
            ));
        }
        write(s, &m, Some(&file))?;
        if let Some(o) = out.as_object_mut() {
            o.insert("file".into(), json!(shown(s, &file)));
        }
    }
    Ok(out)
}

fn edit_step(m: &mut Macro, i: usize, p: &Value) -> Result<(), String> {
    if opt_bool(p, "remove")? == Some(true) {
        m.steps.remove(i);
        return Ok(());
    }
    if let Some(t) = p.get("target") {
        let to = if t.is_null() {
            None
        } else {
            Some(Target::parse(t)?)
        };
        let step = m.steps.get_mut(i).ok_or("no such step")?;
        retarget(step, to)?;
    }
    if let Some(set) = p.get("set").filter(|v| !v.is_null()) {
        let set = set
            .as_object()
            .ok_or("`set` is {parameter: its new value, or null to leave it out}")?;
        let step = m.steps.get_mut(i).ok_or("no such step")?;
        set_values(step, set)?;
    }
    if let Some(to) = place(p, "move_to", m.steps.len())? {
        let step = m.steps.remove(i);
        m.steps.insert(to, step);
    }
    Ok(())
}

/// Gives parameters of a step other values. What the step is run on is changed by `target`; the macro is
/// checked whole afterwards.
fn set_values(step: &mut Step, set: &Map<String, Value>) -> Result<(), String> {
    let cmd = allowed(&step.command)?;
    let on = step.target.as_ref().map_or_else(Vec::new, |t| given_by(cmd, t));
    for (k, v) in set {
        if on.contains(&k.as_str()) {
            return Err(format!("`{k}` is what the step is run on: `target` changes it"));
        }
        if !cmd.form.iter().any(|p| p.name == k) && !step.params.contains_key(k) {
            let of: Vec<&str> = cmd.form.iter().map(|p| p.name).collect();
            return Err(format!(
                "`{}` takes no `{k}` (it takes: {})",
                step.command,
                of.join(", ")
            ));
        }
        if v.is_null() {
            step.params.shift_remove(k);
        } else {
            step.params.insert(k.clone(), v.clone());
        }
    }
    Ok(())
}

/// Runs a step on something else; `None`: on what it was recorded on.
fn retarget(step: &mut Step, to: Option<Target>) -> Result<(), String> {
    let cmd = allowed(&step.command)?;
    let Some(to) = to else {
        if step.target.is_some() && step.recorded.is_empty() {
            return Err("the step was recorded on several objects: choose a target".into());
        }
        step.params.append(&mut step.recorded);
        step.target = None;
        return Ok(());
    };
    if !fits(cmd, &to) {
        return Err(format!("`{}` cannot be run on {}", step.command, to.say()));
    }
    let own = given_by(cmd, &to);
    // what the target gives leaves the parameters, kept to go back to
    let mut all: Map<String, Value> = std::mem::take(&mut step.params);
    all.append(&mut step.recorded);
    for (k, v) in all {
        if own.contains(&k.as_str()) {
            step.recorded.insert(k, v);
        } else {
            step.params.insert(k, v);
        }
    }
    step.target = Some(to);
    Ok(())
}

fn edit_question(m: &mut Macro, id: &str, p: &Value) -> Result<(), String> {
    let at = m
        .ask
        .iter()
        .position(|a| a.id == id)
        .ok_or_else(|| format!("the macro asks no {}", crate::not_found::quoted(id)))?;
    let a = m.ask.get_mut(at).ok_or("no such question")?;
    if let Some(l) = change_str(p, "label")? {
        a.label = l.filter(|l| l.chars().count() <= MAX_TEXT);
    }
    if let Some(d) = p.get("default").filter(|d| !d.is_null()) {
        check_answer(a.kind, d)?;
        a.default = Some(d.clone());
    }
    if opt_bool(p, "fixed")? == Some(true) {
        let a = a.clone();
        macro_run::fix(m, &a)?;
        m.ask.remove(at);
    }
    Ok(())
}

fn forget_unused(m: &mut Macro) -> Result<(), String> {
    let mut used = std::collections::BTreeSet::new();
    for s in &m.steps {
        used.extend(s.places()?.into_iter().map(|p| p.id));
        // what was recorded comes back with its places
        let back = Step {
            params: s.recorded.clone(),
            ..s.clone()
        };
        used.extend(back.places()?.into_iter().map(|p| p.id));
    }
    m.ask.retain(|a| used.contains(&a.id));
    Ok(())
}
