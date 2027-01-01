//! `cargo xtask templates import|inspiration|thumbs|gallery|check`: the built-in report templates under
//! `crates/templates/templates/<id>/` (docs/dev/templates.md).
//!
//! - `import --from DIR [--from DIR]…` reads each template's engine command batches as the design
//!   step wrote them (`<Key>.commands.json`, then `<Key>.post.json`; `<Key>-fr…` for French) and
//!   writes `en.json` and `fr.json`: the commands in order, one per line, without the steps that
//!   write files (`project.new`, `theme.export`), and with each image the batches name by an
//!   absolute path (`page.format` backgrounds, `image.add`) copied into the template's folder and
//!   named by its file name. It refreshes the page names of `meta.json` and keeps its other fields.
//!   A template without a batch in those folders is left as it is.
//! - `inspiration` writes the Inspiration report from `examples/inspiration.json`
//!   (`inspiration.rs`).
//! - `thumbs` renders each template's first page (`thumb_page` of its `meta.json` for another) with BIcraft's own renderer at a quarter of its
//!   size, at the template's own `as_of` date, to `thumb.png` (English) and `thumb-fr.png`.
//! - `gallery` renders every English page of each template at full size, at its `as_of` date, to
//!   `docs/images/templates/<id>-<n>.png` (n from 1), the gallery of docs/templates.md.
//! - `visuals` draws the pictures of docs/visuals.md, at twice their size, to `docs/images/visuals/`.
//! - `check` replays every template in both languages through `template.new` and validates the
//!   result (`model.validate`), so an unknown command id or a failing step names the template.
//!
//! `thumbs`, `gallery`, `visuals` and `check` run the debug `bicraft-cli` binary, built first.
//!
//! Role: create report png (cli)

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Map, Value, json};

const USAGE: &str = "usage: cargo xtask templates import --from DIR [--from DIR]... | inspiration | thumbs | gallery | visuals | check";

/// Each template's id (its folder) and the file key of its batches in the design build.
pub const TEMPLATES: &[(&str, &str)] = &[
    ("retail", "RetailExecutive"),
    ("finance-pnl", "FinancePnL"),
    ("saas-metrics", "SaasMetrics"),
    ("sales-pipeline", "SalesPipeline"),
    ("supply-chain", "SupplyChain"),
    ("marketing-campaigns", "MarketingCampaigns"),
    ("people-analytics", "PeopleAnalytics"),
    ("care", "Care"),
    ("project-portfolio", "Portfolio"),
    ("plant", "Plant"),
    ("energy", "Energy"),
    ("charity", "Charity"),
    ("support", "Support"),
    ("cash-flow", "CashFlow"),
    // the showcase, written in their folders: no design batch
    ("coffee", "Coffee"),
    ("city-air", "CityAir"),
    ("marathon", "Marathon"),
    ("museum", "Museum"),
    ("annual-letter", "AnnualLetter"),
    // written by `inspiration`, not by the design step
    (crate::inspiration::ID, "Inspiration"),
];

/// The templates whose titles are in a serif.
const SERIF: &[&str] = &[crate::inspiration::ID, "museum", "annual-letter"];
/// Commands of a design batch that write files: left out of a template.
const DROPPED: &[&str] = &["project.new", "theme.export"];
/// Other layouts of a template's report, imported from `<Key>[-fr]-<variant>` batches.
const VARIANTS: &[&str] = &["phone"];
/// Parameters that name an image file to embed (`page.format`, `image.add`).
const IMAGE_PARAMS: &[&str] = &["background_image_path", "wallpaper_image_path", "path"];

pub fn cmd(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("import") => {
            let mut from = Vec::new();
            let mut it = args.iter().skip(1);
            while let Some(a) = it.next() {
                match a.as_str() {
                    "--from" => from.push(PathBuf::from(it.next().ok_or("--from needs a folder")?)),
                    other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
                }
            }
            if from.is_empty() {
                return Err(format!("import needs --from\n{USAGE}"));
            }
            import(&from)
        }
        Some("inspiration") => crate::inspiration::write(&crate::root()),
        Some("thumbs") => thumbs(),
        Some("gallery") => gallery(),
        Some("visuals") => visuals(),
        Some("check") => check(),
        _ => Err(USAGE.into()),
    }
}

fn dir() -> PathBuf {
    crate::root().join("crates/templates/templates")
}

pub(crate) fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The first of `dirs` holding `name`.
fn find(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

fn import(from: &[PathBuf]) -> Result<(), String> {
    for (id, key) in TEMPLATES {
        let out = dir().join(id);
        // a template the design step does not write (made or changed in its folder) stays as it is
        if find(from, &format!("{key}.commands.json")).is_none() && out.join("en.json").is_file() {
            eprintln!("{id}: no {key}.commands.json, kept");
            continue;
        }
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        // images are copied again from the batches: drop the old ones first
        for e in std::fs::read_dir(&out)
            .map_err(|e| format!("{}: {e}", out.display()))?
            .flatten()
        {
            let p = e.path();
            if p.extension()
                .is_some_and(|x| x == "svg" || x == "jpg" || x == "jpeg")
            {
                std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            }
        }
        let mut pages = Map::new();
        let mut model_name = String::new();
        let mut variants: Vec<&str> = Vec::new();
        for (lang, suffix) in [("en", ""), ("fr", "-fr")] {
            let base = format!("{key}{suffix}");
            let (names, model) = import_batch(from, &base, &out, &format!("{lang}.json"))?
                .ok_or_else(|| format!("{id}: {base}.commands.json not found"))?;
            pages.insert(lang.into(), Value::Array(names));
            if model_name.is_empty() {
                model_name = model;
            }
            // another layout of the same report (Care's phone pages): `<lang>-<variant>.json`
            for v in VARIANTS {
                let name = format!("{lang}-{v}.json");
                if import_batch(from, &format!("{base}-{v}"), &out, &name)?.is_some() {
                    if !variants.contains(v) {
                        variants.push(v);
                    }
                } else if out.join(&name).is_file() {
                    let p = out.join(&name);
                    std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                }
            }
        }
        let meta_path = out.join("meta.json");
        let mut meta = if meta_path.is_file() {
            read_json(&meta_path)?
        } else {
            // a first import: the names and description are to be written by hand
            json!({
                "id": id,
                "category": "operations",
                "as_of": "2026-11-30",
                "name": {"en": model_name, "fr": model_name},
                "description": {"en": "", "fr": ""},
            })
        };
        if let Some(m) = meta.as_object_mut() {
            m.insert("pages".into(), Value::Object(pages));
            m.insert("thumbnail".into(), json!("thumb.png"));
            m.insert("variants".into(), json!(variants));
        }
        let text = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
        write(&meta_path, format!("{text}\n").as_bytes())?;
    }
    eprintln!("next: cargo xtask templates thumbs, then cargo xtask templates check");
    Ok(())
}

/// Reads `<base>.commands.json` from the first folder of `from` holding it, then the
/// `<base>.post.json` beside it, and writes the template batch `out/<name>`. Returns the page
/// names and the model's name, or `None` when no folder has the batch.
fn import_batch(
    from: &[PathBuf],
    base: &str,
    out: &Path,
    name: &str,
) -> Result<Option<(Vec<Value>, String)>, String> {
    let Some(path) = find(from, &format!("{base}.commands.json")) else {
        return Ok(None);
    };
    let mut steps = match read_json(&path)? {
        Value::Array(a) => a,
        _ => return Err(format!("{}: not a JSON array", path.display())),
    };
    let post = path.with_file_name(format!("{base}.post.json"));
    if post.is_file() {
        match read_json(&post)? {
            Value::Array(a) => steps.extend(a),
            _ => return Err(format!("{}: not a JSON array", post.display())),
        }
    }
    // the project the design step saved: where the names of the visuals it added are found
    let report = steps.iter().find_map(|s| {
        if s.get("command")?.as_str()? != "project.new" {
            return None;
        }
        let p = s.get("params")?;
        let dir = p.get("dir")?.as_str()?;
        let name = p.get("name")?.as_str()?;
        Some(Path::new(dir).join(format!("{name}.Report")))
    });
    let mut pages = Vec::new();
    let mut model_name = String::new();
    let mut kept: Vec<Value> = Vec::new();
    for mut step in steps {
        let id = step
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if DROPPED.contains(&id.as_str()) {
            continue;
        }
        if let (Some(report), Some(p)) = (&report, step.get_mut("params").and_then(Value::as_object_mut)) {
            name_added_visual(p, report, &kept)?;
        }
        if let Some(p) = step.get_mut("params").and_then(Value::as_object_mut) {
            embed_images(p, out)?;
            if id == "model.new" && model_name.is_empty() {
                model_name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            }
            if id == "report.apply" {
                pages = p
                    .get("spec")
                    .and_then(|s| s.get("pages"))
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|pg| pg.get("display_name").cloned())
                            .collect()
                    })
                    .unwrap_or_default();
            }
        }
        kept.push(step);
    }
    let lines = kept
        .iter()
        .map(|s| serde_json::to_string(s).map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    let text = format!("[\n{}\n]\n", lines.join(",\n"));
    write(&out.join(name), text.as_bytes())?;
    eprintln!(
        "{}: {} commands from {}",
        out.join(name).display(),
        lines.len(),
        path.display()
    );
    Ok(Some((pages, model_name)))
}

/// A visual added by an earlier step (`textbox.add`, `image.add`…) has a name drawn at random
/// when it is created, so a later step cannot name it as the design run did: it names it
/// `@step:N`, the step that added it, which `template.new` replaces with that step's `visual`.
/// The step is found by the visual's page and position in the design run's saved project.
fn name_added_visual(p: &mut Map<String, Value>, report: &Path, kept: &[Value]) -> Result<(), String> {
    let Some(page) = p.get("page").and_then(Value::as_str).map(str::to_string) else {
        return Ok(());
    };
    name_in(p, &page, report, kept)
}

/// Every `visual` member of `o` and of the objects inside it (`visual.mobile {visuals}`).
fn name_in(o: &mut Map<String, Value>, page: &str, report: &Path, kept: &[Value]) -> Result<(), String> {
    if let Some(Value::String(v)) = o.get("visual")
        && let Some(step) = added_step(page, v, report, kept)?
    {
        o.insert("visual".into(), json!(step));
    }
    for (k, v) in o.iter_mut() {
        if k == "visual" {
            continue;
        }
        if let Value::Array(a) = v {
            for x in a.iter_mut() {
                if let Value::Object(inner) = x {
                    name_in(inner, page, report, kept)?;
                }
            }
        }
    }
    Ok(())
}

/// `@step:N` when visual `visual` of page `page` was added by step `N` of `kept`.
fn added_step(page: &str, visual: &str, report: &Path, kept: &[Value]) -> Result<Option<String>, String> {
    let pdir = report.join("definition").join("pages").join(page);
    let vfile = pdir.join("visuals").join(visual).join("visual.json");
    if !vfile.is_file() {
        return Ok(None);
    }
    let display = read_json(&pdir.join("page.json"))?
        .get("displayName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pos = read_json(&vfile)?.get("position").cloned().unwrap_or(Value::Null);
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64);
    let same = |q: &Value| {
        ["x", "y", "width", "height"]
            .iter()
            .all(|k| match (num(&pos, k), num(q, k)) {
                (Some(a), Some(b)) => (a - b).abs() < 0.51,
                _ => false,
            })
    };
    let hits: Vec<usize> = kept
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.get("command")
                .and_then(Value::as_str)
                .is_some_and(|c| c.ends_with(".add"))
                && s.get("params").is_some_and(|q| {
                    (q.get("page").and_then(Value::as_str) == Some(display.as_str())
                        || q.get("page").and_then(Value::as_str) == Some(page))
                        && same(q)
                })
        })
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [] => Ok(None),
        [i] => Ok(Some(format!("@step:{i}"))),
        _ => Err(format!(
            "visual {visual} of page {display}: several added visuals have its position"
        )),
    }
}

/// Copies each image a step names by path into `out` and names it by its file name.
fn embed_images(p: &mut Map<String, Value>, out: &Path) -> Result<(), String> {
    for key in IMAGE_PARAMS {
        let Some(src) = p.get(*key).and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let src = PathBuf::from(src.replace('\\', "/"));
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{}: no file name", src.display()))?;
        let bytes = std::fs::read(&src).map_err(|e| format!("{}: {e}", src.display()))?;
        let dest = out.join(&name);
        if dest.is_file() && std::fs::read(&dest).ok().as_deref() != Some(bytes.as_slice()) {
            return Err(format!("{}: two different images named {name}", out.display()));
        }
        write(&dest, &bytes)?;
        p.insert((*key).to_string(), json!(name));
    }
    Ok(())
}

/// The debug `bicraft` binary (bicraft-cli), built first.
fn cli() -> Result<PathBuf, String> {
    crate::run_cargo(&["build", "--quiet", "-p", "bicraft-cli"])?;
    let meta = crate::metadata()?;
    let target = meta
        .get("target_directory")
        .and_then(Value::as_str)
        .ok_or("cargo metadata: no target_directory")?;
    let bin = Path::new(target)
        .join("debug")
        .join(format!("bicraft-cli{}", std::env::consts::EXE_SUFFIX));
    if bin.is_file() {
        Ok(bin)
    } else {
        Err(format!("{} not found", bin.display()))
    }
}

/// Runs `steps` in one `bicraft run` and returns its JSON answer.
fn run(bin: &Path, steps: &Value, scratch: &Path) -> Result<Value, String> {
    let file = scratch.join("steps.json");
    write(&file, steps.to_string().as_bytes())?;
    let out = Command::new(bin)
        .arg("run")
        .arg("--file")
        .arg(&file)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("spawn {}: {e}", bin.display()))?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        format!(
            "bicraft run: {}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .next()
                .unwrap_or("no answer")
        )
    })?;
    if let Some(e) = v.get("error") {
        return Err(format!(
            "step {}: {e}",
            v.get("failed_index").unwrap_or(&Value::Null)
        ));
    }
    if !out.status.success() {
        return Err(format!("bicraft run exited with {}", out.status));
    }
    Ok(v)
}

fn scratch() -> Result<bicraft_env::scratch::Scratch, String> {
    bicraft_env::scratch::Scratch::new("templates").map_err(|e| format!("a temporary folder: {e}"))
}

fn as_of(id: &str) -> Result<String, String> {
    let meta = read_json(&dir().join(id).join("meta.json"))?;
    meta.get("as_of")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{id}/meta.json: no as_of"))
}

fn thumbs() -> Result<(), String> {
    let bin = cli()?;
    let tmp = scratch()?;
    for (id, _) in TEMPLATES {
        let meta = read_json(&dir().join(id).join("meta.json"))?;
        let page = meta.get("thumb_page").cloned().unwrap_or(json!(0));
        for (lang, file) in [("en", "thumb.png"), ("fr", "thumb-fr.png")] {
            let png = dir().join(id).join(file);
            let steps = json!([
                {"command": "template.new", "params": {"id": id, "lang": lang, "as_of": as_of(id)?}},
                {"command": "report.render", "params": {
                    "page": page, "out": png.display().to_string(), "scale": 0.25,
                    "system_fonts": false, "badges": false, "as_of": as_of(id)?,
                }},
            ]);
            run(&bin, &steps, &tmp).map_err(|e| format!("{id} ({lang}): {e}"))?;
            eprintln!("{}", png.display());
        }
    }
    Ok(())
}

fn gallery() -> Result<(), String> {
    let bin = cli()?;
    let tmp = scratch()?;
    let out = crate::root().join("docs").join("images").join("templates");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    // these name a serif, which the bundled fonts do not have: the machine's own draw it
    for (id, _) in TEMPLATES {
        let meta = read_json(&dir().join(id).join("meta.json"))?;
        let pages = meta
            .pointer("/pages/en")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let as_of = as_of(id)?;
        let mut steps =
            vec![json!({"command": "template.new", "params": {"id": id, "lang": "en", "as_of": as_of}})];
        for page in 0..pages {
            let png = out.join(format!("{id}-{}.png", page + 1));
            steps.push(json!({"command": "report.render", "params": {
                "page": page, "out": png.display().to_string(), "scale": 1,
                "system_fonts": SERIF.contains(id), "badges": false, "as_of": as_of,
            }}));
        }
        run(&bin, &Value::Array(steps), &tmp).map_err(|e| format!("{id}: {e}"))?;
        eprintln!("{id}: {pages} pages");
    }
    Ok(())
}

/// The pictures of docs/visuals.md, at twice their size, drawn from the Inspiration report's source.
fn visuals() -> Result<(), String> {
    let bin = cli()?;
    let tmp = scratch()?;
    let root = crate::root();
    let (steps, made) = crate::inspiration::pictures(&crate::inspiration::source(&root)?)?;
    let as_of = as_of(crate::inspiration::ID)?;
    let mut steps: Vec<Value> = steps.into_iter().map(by_reference).collect();
    for (file, page) in &made {
        let png = root.join("docs/images/visuals").join(format!("{file}.png"));
        steps.push(json!({"command": "report.render", "params": {
            "page": page, "out": png.display().to_string(), "scale": 2,
            "system_fonts": true, "badges": false, "as_of": as_of,
        }}));
    }
    run(&bin, &Value::Array(steps), &tmp)?;
    eprintln!("{} pictures", made.len());
    Ok(())
}

/// A template's step as `bicraft run` takes it: `@step:N` is `{"$ref": "N.visual"}`.
fn by_reference(v: Value) -> Value {
    match v {
        Value::String(s) => match s.strip_prefix("@step:") {
            Some(n) => json!({"$ref": format!("{n}.visual")}),
            None => Value::String(s),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(by_reference).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| (k, by_reference(x))).collect()),
        other => other,
    }
}

fn check() -> Result<(), String> {
    let bin = cli()?;
    let tmp = scratch()?;
    let mut failed = BTreeSet::new();
    for (id, _) in TEMPLATES {
        let meta = read_json(&dir().join(id).join("meta.json"))?;
        let mut layouts = vec![Value::Null];
        layouts.extend(
            meta.get("variants")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        for lang in ["en", "fr"] {
            for variant in &layouts {
                let what = match variant.as_str() {
                    Some(v) => format!("{id} ({lang}, {v})"),
                    None => format!("{id} ({lang})"),
                };
                let steps = json!([
                    {"command": "template.new", "params": {"id": id, "lang": lang, "variant": variant}},
                    {"command": "model.validate", "params": {}},
                ]);
                match run(&bin, &steps, &tmp) {
                    Ok(v) if v.pointer("/results/1/valid") == Some(&Value::Bool(true)) => {
                        eprintln!("{what}: ok");
                    }
                    Ok(_) => {
                        eprintln!("{what}: model.validate found problems");
                        failed.insert(what);
                    }
                    Err(e) => {
                        eprintln!("{what}: {e}");
                        failed.insert(what);
                    }
                }
            }
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "templates that do not replay: {}",
            failed.into_iter().collect::<Vec<_>>().join(", ")
        ))
    }
}
