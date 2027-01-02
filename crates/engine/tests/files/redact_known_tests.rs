//! The redacted copy keeps what is known to be harmless and tells the rest (G876), judged on made-up secrets
//! in every place of a file (`redact_cases.rs`).

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_opc::Package;
use serde_json::{Value, json};

use super::cases::{Case, bytes_of, file, fresh, review};
use crate::redact::tests::{all_bytes, contains};
use crate::tempdir::TempDir;

/// The seed of the fresh draw.
const SEED: u64 = 2026_1226;

fn vectors(name: &str) -> PathBuf {
    Path::new(crate::ENGINE).join("tests/vectors/redact").join(name)
}

/// The cases kept in a file are those its generator gives: none was changed since. With
/// `BICRAFT_WRITE_REDACT_CASES` set, the files are written.
fn kept(name: &str, cases: Vec<Case>) -> Vec<Case> {
    let path = vectors(name);
    if bicraft_env::var_os("BICRAFT_WRITE_REDACT_CASES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, file(&cases)).unwrap();
    }
    let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    assert!(text == file(&cases), "{name} is not what its generator writes");
    cases
}

#[test]
fn the_cases_are_those_drawn() {
    assert_eq!(kept("review-cases.json", review()).len(), 390);
    assert_eq!(kept("fresh-draw.json", fresh(SEED)).len(), 250);
}

pub(super) fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The file the secrets are put in, before one is.
pub(super) fn base(town: &str) -> Value {
    let rows = format!(
        "#table(type table [Town = text], {{{{\"Oslo\"}}, {{\"{}\"}}}})",
        town.replace('"', "\"\"")
    );
    json!({"name": "Shop", "compatibilityLevel": 1601, "model": {
        "culture": "en-US",
        "tables": [{"name": "Visits",
            "columns": [{"name": "Town", "dataType": "string", "sourceColumn": "Town"}],
            "measures": [{"name": "Footfall", "expression": "COUNTROWS(Visits)"}],
            "partitions": [{"name": "Visits", "mode": "import", "source": {"type": "m", "expression": rows}}]}],
        "expressions": [{"name": "Quux", "kind": "m", "expression": "1"}]}})
}

/// Puts `value` at `pointer`, whose missing objects are made; `-` adds to a list.
fn put_at(doc: &mut Value, pointer: &str, value: Value) {
    let mut at = doc;
    let mut keys = pointer.trim_start_matches('/').split('/').peekable();
    while let Some(k) = keys.next() {
        if k == "-" {
            at.as_array_mut().unwrap().push(value);
            return;
        }
        if at.is_null() {
            *at = json!({});
        }
        at = match at {
            Value::Array(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => at.as_object_mut().unwrap().entry(k).or_insert(Value::Null),
        };
        if keys.peek() == Some(&"-") && at.is_null() {
            *at = json!([]);
        }
    }
    *at = value;
}

pub(super) fn files_under(dir: &Path) -> Vec<PathBuf> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// A `DataMashup` with `text` as one of its pieces.
fn mashup(piece: &str, text: &str) -> Vec<u8> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let of = |p: &str, plain: &str| {
        if p == piece {
            text.to_string()
        } else {
            plain.to_string()
        }
    };
    let zip = |parts: &[(&str, String)]| {
        let mut p = Package::default();
        for (n, t) in parts {
            p.put(n, t.as_bytes().to_vec(), false);
        }
        p.to_bytes().unwrap()
    };
    let types = ("[Content_Types].xml", "<Types/>".to_string());
    let mut content = vec![types.clone()];
    if piece == "content" {
        content.push(("Result.bin", text.to_string()));
    }
    let meta = MashupMetadata {
        xml: of(
            "metadata",
            "<LocalPackageMetadataFile><Items /></LocalPackageMetadataFile>",
        )
        .into_bytes(),
        content: zip(&content),
        tail: vec![],
    };
    DataMashup {
        package: zip(&[
            types,
            (
                "Config/Package.xml",
                "<Package><Culture>en-US</Culture></Package>".into(),
            ),
            (
                "Formulas/Section1.m",
                of("section", "section Section1;\r\n\r\nshared Quux = 1;\r\n"),
            ),
        ]),
        permissions: of("permissions", "<PermissionList />").into_bytes(),
        metadata: meta.to_bytes().unwrap(),
        bindings: of("bindings", "\u{7}\u{7}\u{7}\u{7}").into_bytes(),
        tail: vec![],
    }
    .to_bytes()
    .unwrap()
}

/// The base saved as a PBIX with its rows and as a project, once.
struct Bases {
    dir: TempDir,
    made: usize,
    /// What the answer lists of each kind of file before a secret is put in it.
    plain: std::collections::HashMap<String, Vec<String>>,
}

impl Bases {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        std::fs::create_dir_all(dir.join("p")).unwrap();
        let b = Bases {
            dir,
            made: 0,
            plain: std::collections::HashMap::new(),
        };
        b.save(&base("Rome"), &b.dir.join("base.pbix"));
        b.save(&base("Rome"), &b.dir.join("p/Shop.pbip"));
        b
    }

    fn save(&self, doc: &Value, to: &Path) {
        let bim = self.dir.join("base.bim");
        std::fs::write(&bim, doc.to_string()).unwrap();
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": bim}));
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        run(&mut s, "textbox.add", json!({"page": page, "text": "Town"}));
        run(&mut s, "file.save_as", json!({"path": to}));
    }

    /// What the answer lists of the file a case like `c` is put in, without it.
    fn plain(&mut self, c: &Case) -> Vec<String> {
        let (kind, at, text) = match c.kind.as_str() {
            "query" | "model" => ("query", "Quux", "1"),
            "rows" | "part" => ("rows", "Visits", "Rome"),
            "mashup" => ("mashup", "none", ""),
            _ => ("report", "/unused", "null"),
        };
        if !self.plain.contains_key(kind) {
            let clean = Case {
                id: "clean".into(),
                kind: kind.into(),
                at: at.into(),
                text: text.into(),
                forms: vec![],
                words: vec![],
            };
            let (src, out) = self.plant(&clean);
            let r = run(
                &mut Session::new(),
                "file.redact",
                json!({"path": src, "out": out}),
            );
            self.plain.insert(kind.into(), places(&r));
        }
        self.plain[kind].clone()
    }

    /// The file with the secret of `c`, and the path of its copy.
    fn plant(&mut self, c: &Case) -> (PathBuf, PathBuf) {
        self.made += 1;
        let dir = self.dir.join(format!("c{}", self.made));
        std::fs::create_dir_all(dir.join("red")).unwrap();
        let bim = |doc: &Value| {
            std::fs::write(dir.join("model.bim"), serde_json::to_string_pretty(doc).unwrap()).unwrap();
            (dir.join("model.bim"), dir.join("red/red.bim"))
        };
        match c.kind.as_str() {
            "query" => {
                let mut doc = base("Rome");
                doc["model"]["expressions"][0]["expression"] = json!(c.text);
                bim(&doc)
            }
            "model" => {
                let mut doc = base("Rome");
                put_at(&mut doc, &c.at, serde_json::from_str(&c.text).unwrap());
                bim(&doc)
            }
            "rows" => {
                self.save(&base(&c.text), &dir.join("a.pbix"));
                (dir.join("a.pbix"), dir.join("red/red.pbix"))
            }
            "part" | "mashup" => {
                let mut p = Package::open(&self.dir.join("base.pbix")).unwrap();
                match c.kind.as_str() {
                    "mashup" => p.put("DataMashup", mashup(&c.at, &c.text), false),
                    _ => p.put(&c.at, bytes_of(&c.text), false),
                };
                std::fs::write(dir.join("a.pbix"), p.to_bytes().unwrap()).unwrap();
                (dir.join("a.pbix"), dir.join("red/red.pbix"))
            }
            kind => {
                let from = self.dir.join("p");
                for f in files_under(&from) {
                    let to = dir.join(f.strip_prefix(&from).unwrap());
                    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                    std::fs::copy(&f, to).unwrap();
                }
                if kind == "file" {
                    let to = c.at.split('/').fold(dir.clone(), |d, p| d.join(p));
                    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                    std::fs::write(to, bytes_of(&c.text)).unwrap();
                } else {
                    let name = format!("{kind}.json");
                    let mut all = files_under(&dir);
                    all.retain(|f| f.file_name().unwrap().to_str() == Some(name.as_str()));
                    let mut doc: Value = serde_json::from_slice(&std::fs::read(&all[0]).unwrap()).unwrap();
                    put_at(&mut doc, &c.at, serde_json::from_str(&c.text).unwrap());
                    std::fs::write(&all[0], doc.to_string()).unwrap();
                }
                (dir.join("Shop.pbip"), dir.join("red/Red.pbip"))
            }
        }
    }
}

/// What became of a secret.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    Gone,
    /// In the copy, and its place in what the answer lists.
    Listed,
    Silent,
    Refused(String),
}

/// The places an answer lists: what was kept and what was not checked.
fn places(answer: &Value) -> Vec<String> {
    ["kept", "unchecked"]
        .iter()
        .filter_map(|k| answer["check"][k].as_array())
        .flatten()
        .map(|e| {
            format!(
                "{}: {}",
                e["code"].as_str().unwrap(),
                e["place"].as_str().unwrap()
            )
        })
        .collect()
}

fn holds(copy: &Path, forms: &[String]) -> Option<String> {
    let folder = copy.extension().is_some_and(|e| e == "pbip");
    let all = all_bytes(if folder { copy.parent().unwrap() } else { copy });
    let name = |p: &Path| {
        p.strip_prefix(copy.parent().unwrap())
            .unwrap()
            .display()
            .to_string()
    };
    let names = files_under(copy.parent().unwrap())
        .iter()
        .map(|p| name(p))
        .collect::<Vec<_>>();
    let mut texts: Vec<(String, Vec<u8>)> = all;
    texts.push(("the names of files".into(), names.join("\n").into_bytes()));
    let parts: Vec<String> = texts.iter().map(|(n, _)| n.clone()).collect();
    texts.push((
        "the names of parts".into(),
        parts
            .join("\n")
            .replace(&copy.display().to_string(), "")
            .into_bytes(),
    ));
    for f in forms {
        let escaped = serde_json::to_string(f).unwrap();
        let escaped = escaped.trim_matches('"').to_string();
        for t in [f.clone(), escaped] {
            let wide: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
            for (what, bytes) in &texts {
                if contains(bytes, t.as_bytes()) || contains(bytes, &wide) {
                    return Some(what.clone());
                }
            }
        }
    }
    None
}

/// `plain`: with the texts and the pictures of the report replaced too.
fn judge(bases: &mut Bases, c: &Case, plain: bool) -> Fate {
    let (src, out) = bases.plant(c);
    let asked = json!({"path": src, "out": out, "texts": plain, "pictures": plain});
    let r = match Session::new().execute("file.redact", &asked) {
        Ok(r) => r,
        Err(e) => return Fate::Refused(e),
    };
    let Some(at) = holds(&out, &c.forms) else {
        return Fate::Gone;
    };
    let all = places(&r);
    let plain = bases.plain(c);
    // the name of an object: the names are listed whatever they are
    let is_name = c.forms.iter().any(|f| {
        [
            "name",
            "displayName",
            "displayFolder",
            "sourceColumn",
            "folder",
            "translatedCaption",
        ]
        .iter()
        .any(|k| c.text.contains(&format!("\"{k}\": \"{f}")))
    }) || matches!(
        c.at.as_str(),
        "/displayName" | "/model/tables/0/partitions/0/name" | "/model/tables/0/columns/0/displayFolder"
    ) || c.forms.iter().any(|f| c.at.contains(f));
    let counts = |p: &String| {
        !plain.contains(p)
            || p.starts_with("names: ") && is_name
            || p.starts_with("rows: ") && c.kind == "rows"
    };
    let said = |w: &String| {
        all.iter()
            .any(|p| counts(p) && p.to_lowercase().contains(&w.to_lowercase()))
    };
    if c.words.iter().any(said) {
        return Fate::Listed;
    }
    eprintln!("{} in {at}: {} listed {all:?}", c.id, c.text);
    Fate::Silent
}

/// Every made-up secret is gone from the copy, or its place is in what the copy's report lists.
#[test]
fn no_secret_stays_in_silence() {
    let mut bases = Bases::new("redact-known");
    let mut bad = Vec::new();
    for (name, cases) in [("review", review()), ("fresh", fresh(SEED))] {
        let mut count = std::collections::BTreeMap::new();
        for c in &cases {
            let mut fate = judge(&mut bases, c, false);
            let of_report = ["visual", "page", "report", "file", "part"].contains(&c.kind.as_str());
            if of_report && !matches!(fate, Fate::Silent | Fate::Refused(_)) {
                fate = judge(&mut bases, c, true);
            }
            let kind = match &fate {
                Fate::Refused(_) => "refused".to_string(),
                f => format!("{f:?}"),
            };
            let group = c.id.split('-').nth(1).unwrap().to_string();
            *count.entry((group, kind)).or_insert(0) += 1;
            if matches!(fate, Fate::Silent | Fate::Refused(_)) {
                bad.push(format!("{} {}: {fate:?} {}", c.id, c.at, c.text));
            }
        }
        eprintln!("{name}: {count:#?}");
    }
    assert!(bad.is_empty(), "{} of them:\n{}", bad.len(), bad.join("\n"));
}

/// The synthetic files of the repository, and the reports of the templates and of the corpus's recipes
/// written to `dir`.
fn ordinary(dir: &Path) -> Vec<PathBuf> {
    let root = Path::new(crate::ENGINE).join("../..");
    let mut out = Vec::new();
    for folder in [
        "crates/engine/tests",
        "crates/tmsl/tests",
        "crates/metadata/tests",
        "crates/dax/tests",
        "testsupport",
    ] {
        out.extend(files_under(&root.join(folder)).into_iter().filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
            ["bim", "pbix", "pbit", "pbip"].contains(&ext)
        }));
    }
    let list = run(
        &mut Session::new(),
        "template.list",
        json!({"lang": "en", "thumbnails": false}),
    );
    for t in list["templates"].as_array().unwrap() {
        let id = t["id"].as_str().unwrap();
        let to = dir.join(format!("{id}.pbix"));
        let mut s = Session::new();
        run(&mut s, "template.new", json!({"id": id, "lang": "en"}));
        run(&mut s, "file.save_as", json!({"path": to}));
        out.push(to);
    }
    for recipe in files_under(&root.join("corpus/recipes")) {
        let steps: Value = serde_json::from_slice(&std::fs::read(&recipe).unwrap()).unwrap();
        let mut s = Session::new();
        for step in steps.as_array().unwrap() {
            let id = step["command"].as_str().unwrap();
            let mut params = step["params"].clone();
            // (a project's folder is the recipe's)
            if params["dir"].is_string() {
                let to = dir.join(recipe.file_stem().unwrap());
                std::fs::create_dir_all(&to).unwrap();
                out.push(to.join(format!("{}.pbip", params["name"].as_str().unwrap())));
                params["dir"] = json!(to);
            }
            if let Some(name) = params["path"].as_str().map(str::to_string) {
                let to = dir.join(recipe.file_stem().unwrap()).join(name);
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                params["path"] = json!(to);
                if id == "file.save_as" {
                    out.push(to);
                }
            }
            // (a step for a file that Desktop saves in between says so)
            let _ = s.execute(id, &params);
        }
    }
    out.retain(|p| p.exists());
    out
}

/// What each measure of `path` gives, and the data of each visual.
pub(super) fn values(path: &Path) -> std::collections::BTreeMap<String, String> {
    let mut s = Session::new();
    let mut out = std::collections::BTreeMap::new();
    if s.execute("file.open", &json!({"path": path})).is_err() {
        return out;
    }
    let names: Vec<String> = s
        .model
        .iter()
        .flat_map(|m| &m.tables)
        .flat_map(|t| &t.measures)
        .map(|m| m.name.clone())
        .collect();
    for n in names {
        let q = format!("EVALUATE ROW(\"v\", [{}])", n.replace(']', "]]"));
        let said = match s.execute("dax.evaluate", &json!({"query": q})) {
            Ok(r) => r["results"].to_string(),
            Err(_) => "error".into(),
        };
        out.insert(format!("measure {n}"), said);
    }
    let visuals: Vec<(String, String)> = s
        .report
        .iter()
        .flat_map(|r| &r.pages)
        .flat_map(|p| p.visuals.iter().map(|v| (p.name.clone(), v.name.clone())))
        .collect();
    for (page, visual) in visuals {
        let p = json!({"page": page, "visual": visual, "format": "csv"});
        // (a text box has no data)
        if let Ok(r) = s.execute("visual.export_data", &p) {
            out.insert(format!("visual {page} {visual}"), r["data"].to_string());
        }
    }
    out
}

/// The ordinary files are copied, open again, and their measures give the same values.
#[test]
fn ordinary_files_keep_their_values() {
    let dir = TempDir::new("redact-known-ordinary");
    let files = ordinary(&dir);
    assert!(files.len() > 60, "{}", files.len());
    let (mut bad, mut compared, mut without, mut lists) = (Vec::new(), 0, 0, Vec::new());
    for (i, f) in files.iter().enumerate() {
        let ext = f.extension().unwrap().to_str().unwrap();
        let out = dir.join(format!("{i}/red.{ext}"));
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let before = values(f);
        let r = match Session::new().execute("file.redact", &json!({"path": f, "out": out})) {
            Ok(r) => r,
            // (a file without a model, or that does not open)
            Err(e) if before.is_empty() && !e.contains("copy") => continue,
            Err(e) => {
                bad.push(format!("{}: {e}", f.display()));
                continue;
            }
        };
        let after = values(&out);
        compared += before.len();
        without += before.values().filter(|v| *v == "error").count();
        for (what, v) in &before {
            // (without data a measure has no value; the copy's tables are empty)
            if v != "error" && after.get(what) != Some(v) {
                bad.push(format!(
                    "{} {what}: {v} became {:?}",
                    f.display(),
                    after.get(what)
                ));
            }
        }
        let mut codes = std::collections::BTreeMap::new();
        for p in places(&r) {
            *codes
                .entry(p.split(": ").next().unwrap().to_string())
                .or_insert(0) += 1;
        }
        lists.push(format!("{}: {codes:?}", f.file_name().unwrap().to_str().unwrap()));
        if codes.contains_key("part_unread")
            || codes.contains_key("part_unknown")
            || codes.contains_key("query_kept")
        {
            bad.push(format!("{}: {:?}", f.display(), places(&r)));
        }
    }
    eprintln!(
        "{} files, {compared} measures and visuals, {without} without a value in the source\n{}",
        files.len(),
        lists.join("\n")
    );
    assert!(bad.is_empty(), "{}:\n{}", bad.len(), bad.join("\n"));
}

/// The answer counts by kind what nobody checked, and both lists go from the rows to what tells least.
#[test]
fn what_nobody_checked_is_counted_by_kind_rows_first() {
    let dir = TempDir::new("redact-summary");
    let (from, file, copy) = (dir.join("in.bim"), dir.join("in.pbix"), dir.join("red.pbix"));
    let mut doc = base("Bergen");
    doc["model"]["tables"][0]["measures"][0]["expression"] =
        json!("IF(COUNTROWS(Visits) > 0, \"Zanzibar\", \"Quilmes\")");
    std::fs::write(&from, doc.to_string()).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": from}));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "file.save_as", json!({"path": file}));
    let r = run(&mut s, "file.redact", json!({"path": file, "out": copy}));
    let kinds: Vec<&str> = r["check"]["unchecked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["code"].as_str().unwrap())
        .collect();
    let summary: Vec<&str> = r["check"]["summary"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|k| {
            let n = k["count"].as_u64().unwrap() as usize;
            std::iter::repeat_n(k["code"].as_str().unwrap(), n)
        })
        .collect();
    assert_eq!(kinds, summary);
    let at = |code: &str| kinds.iter().position(|k| *k == code).unwrap_or(usize::MAX);
    assert!(
        at("rows") < at("formula_text") && at("formula_text") < kinds.len(),
        "{kinds:?}"
    );
}
